//! A window on its way over the desktop. To paint every control on the glass for
//! each step takes longer than a picture of the display lasts. So the glass goes
//! under a copy of them, and they are painted again once at the end.
use super::paint::{Ground, ground};
use crate::{
    surface::{
        Surface,
        glass::{Fine, fine},
        halo, live,
    },
    workspace::window,
};
use std::cell::{Cell, RefCell};
use windows::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::IsIconic};

struct Strip {
    place: RECT,
    /// What is above the glass.
    above: Vec<Fine>,
    image: Surface,
}

thread_local! {
    static DRAGGED: Cell<bool> = const { Cell::new(false) };
    /// The glass was moved without the controls.
    static LOOSE: Cell<bool> = const { Cell::new(false) };
    static STRIPS: RefCell<Vec<Strip>> = const { RefCell::new(Vec::new()) };
}

/// Something was painted, so the copy is old.
pub fn forget() {
    STRIPS.with_borrow_mut(Vec::clear);
}

pub fn dragged() -> bool {
    DRAGGED.get()
}

pub fn drag(hwnd: HWND, on: bool) {
    DRAGGED.set(on);
    super::paint::forget_layers(hwnd);
    forget();
    // The page stays below its window until it stands still.
    if on {
        with_dc(hwnd, |dc| halo::backed(hwnd, dc, || halo::redraw(hwnd)));
    } else {
        halo::redraw(hwnd);
    }
    if !on && LOOSE.take() {
        repaint(hwnd);
    }
}

/// The window stands at another place of the screen. The glass around the work
/// area stays where the desktop is.
pub fn moved(hwnd: HWND) {
    // A minimized window is far away, but its picture stays.
    if unsafe { IsIconic(hwnd) }.as_bool() {
        return;
    }
    let to = window::corner(hwnd);
    if ground(|g| g.at == to) != Some(false) {
        super::stands(to);
    } else if !DRAGGED.get() {
        super::stands(to);
        repaint(hwnd);
    } else {
        slide(hwnd, || super::stands(to));
    }
}

/// Changes the glass, but not what is on it.
fn slide(hwnd: HWND, change: impl FnOnce()) {
    LOOSE.set(true);
    // The copy needs the glass that was painted.
    if STRIPS.with_borrow(Vec::is_empty) {
        let _ = unsafe { UpdateWindow(hwnd) };
        let strips = ground(|g| {
            let all = g.strips().into_iter();
            all.filter_map(|place| Strip::copy(hwnd, g, place))
                .collect()
        });
        STRIPS.set(strips.unwrap_or_default());
    }
    change();
    ground(|g| STRIPS.with_borrow_mut(|all| all.iter_mut().for_each(|s| s.show(hwnd, g))));
}

/// The desktop or what is below the window has another picture. Only what lies
/// on the glass is painted, all of it at once.
pub fn relit(hwnd: HWND) {
    if DRAGGED.get() {
        return slide(hwnd, || live::take(hwnd));
    }
    live::take(hwnd);
    if unsafe { IsIconic(hwnd) }.as_bool() {
        // It comes back from there and is painted then.
        super::stands((-32000, -32000));
    } else if let Some([first, rest @ ..]) = ground(Ground::strips) {
        unsafe {
            let all = CreateRectRgnIndirect(&first);
            for strip in rest {
                let strip = CreateRectRgnIndirect(&strip);
                CombineRgn(Some(all), Some(all), Some(strip), RGN_OR);
                let _ = DeleteObject(strip.into());
            }
            let now = RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW;
            let _ = RedrawWindow(Some(hwnd), None, Some(all), now);
            let _ = DeleteObject(all.into());
        }
    }
}

fn repaint(hwnd: HWND) {
    let strips = ground(Ground::strips);
    // Each one alone, or the page between them would be painted too.
    let now = RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW;
    for strip in strips.iter().flatten() {
        let _ = unsafe { RedrawWindow(Some(hwnd), Some(strip), None, now) };
    }
}

/// With the pixels of the controls in it, unlike the one for painting.
fn with_dc(hwnd: HWND, work: impl FnOnce(HDC)) {
    unsafe {
        let dc = GetDCEx(Some(hwnd), None, DCX_CACHE);
        work(dc);
        ReleaseDC(Some(hwnd), dc);
    }
}

impl Strip {
    fn copy(hwnd: HWND, ground: &Ground, place: RECT) -> Option<Self> {
        let (w, h) = (place.right - place.left, place.bottom - place.top);
        let mut image = Surface::new(w, h)?;
        with_dc(hwnd, |dc| unsafe {
            let (to, x, y) = (image.destination(), place.left, place.top);
            let _ = BitBlt(to, 0, 0, w, h, Some(dc), x, y, SRCCOPY);
            let _ = GdiFlush();
        });
        let mut above = Vec::with_capacity((w * h) as usize);
        let mut light = vec![0; w as usize];
        let mut bare = light.clone();
        image.rows((w, h), |row, y| {
            let at = (place.left, place.top + y);
            ground.glass(&mut light, std::iter::repeat([0; 4]), at);
            let first = above.len();
            above.extend(ground.tint(at).take(row.len()));
            ground.glass(&mut bare, above[first..].iter().copied(), at);
            for (n, &seen) in row.iter().enumerate() {
                let above = &mut above[first + n];
                if ground.solid((at.0 + n as i32, at.1), seen) {
                    *above = fine(seen | 0xff000000);
                } else if (seen ^ bare[n]) & 0xffffff != 0 {
                    *above = fine(lifted(seen, bare[n], light[n], above[0]));
                }
            }
        });
        Some(Self {
            place,
            above,
            image,
        })
    }

    fn show(&mut self, hwnd: HWND, ground: &Ground) {
        let RECT {
            left: x, top: y, ..
        } = self.place;
        let size @ (w, h) = (self.place.right - x, self.place.bottom - y);
        let mut rows = self.above.chunks_exact(w as usize);
        self.image.rows(size, |row, n| {
            if let Some(above) = rows.next() {
                ground.glass(row, above.iter().copied(), (x, y + n));
            }
        });
        let from = self.image.destination();
        with_dc(hwnd, |dc| {
            let _ = unsafe { BitBlt(dc, x, y, w, h, Some(from), 0, 0, SRCCOPY) };
        });
    }
}

/// What was drawn on the glass, without the light that comes through. Nothing
/// tells how opaque it is. The more it differs from the ground, the more it
/// hides, and with the same light the pixel is always the same as before.
fn lifted(seen: u32, bare: u32, light: u32, opacity: u16) -> u32 {
    let part = |color: u32| color.to_be_bytes().map(u32::from);
    let ([_, seen @ ..], [_, bare @ ..], [_, light @ ..]) = (part(seen), part(bare), part(light));
    let other = seen.iter().zip(bare).map(|(s, b)| s.abs_diff(b));
    let hides = (other.max().unwrap_or(0) * 3 / 2).min(255);
    let through = (255 - u32::from(opacity >> 8)) * (255 - hides) / 255;
    let own = |n: usize| seen[n].saturating_sub(light[n] * through / 255);
    (255 - through) << 24 | own(0) << 16 | own(1) << 8 | own(2)
}

#[cfg(test)]
#[test]
fn a_copy_over_the_same_light_is_the_same_picture() {
    let [opacity, grey, ..] = super::paint::tint(300);
    let over = |above: u32, light: u32| {
        let through = 255 - (above >> 24);
        [16, 8, 0].map(|s| (above >> s & 255) + (light >> s & 255) * through / 255)
    };
    let light = 0xff_60_38_74;
    let bare = over(
        (u32::from(opacity >> 8) << 24) | (u32::from(grey >> 8) * 0x010101),
        light,
    );
    let bare = bare[0] << 16 | bare[1] << 8 | bare[2];
    for seen in [0xf2f2f2, 0xaeaeae, 0xffb000, 0x3c3947, bare + 0x050505] {
        let above = lifted(seen, bare, light, opacity);
        let again = over(above, light);
        for (n, shift) in [16, 8, 0].into_iter().enumerate() {
            assert!(again[n].abs_diff(seen >> shift & 255) <= 1, "{seen:x}");
        }
    }
    // White words let nothing through, a quiet plate nearly all.
    assert_eq!(lifted(0xffffff, bare, light, opacity) >> 24, 255);
    let quiet = lifted(bare + 0x050505, bare, light, opacity);
    assert!(quiet >> 24 < u32::from(opacity >> 8) + 10);
}
