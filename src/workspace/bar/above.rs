//! A picture that stays above all windows. It is dragged at any place, the
//! wheel makes it larger or smaller, and a menu has the rest.
use super::*;
use crate::{
    clipboard::list::{Content, Picture},
    popup::{self, Place, Row},
    surface::{Surface as Pixels, halo, whole},
    theme::{self, rgba},
    workspace::{controls, window::emit},
};
use new_win::{
    native::{displays, local::image::Bitmap},
    start::menu::pixels,
};
use std::cell::{Cell, RefCell};
use windows::{
    Win32::{
        Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW, UI::Controls::WM_MOUSELEAVE,
    },
    core::{Error, w},
};

/// The sign for a picture that stays above all windows.
pub(super) const SIGN: &str = "\u{ee49}";
/// No button of the bar or of a panel has these numbers.
pub(super) const COPY: u16 = 61_000;
pub(super) const SAVE: u16 = COPY + 1;
const ACTUAL: u16 = COPY + 2;
const REMOVE: u16 = COPY + 3;
const DRAW: u16 = COPY + 4;
/// The longer side for a worker that reads it.
pub(super) const EDGE: u32 = 4096;
/// The corners take nothing away that matters.
const ROUND: i32 = 12;
/// The cross in the corner: its side and its distance from the edges.
const CROSS: (i32, i32) = (26, 6);
/// From the edges of the screen, as the card has it.
const AWAY: i32 = 12;
/// One notch of the wheel.
const NOTCH: f64 = 1.1;
/// Every next one comes a little beside the one before.
const BESIDE: i32 = 28;

struct Above {
    /// In its own size and in halves of it, down to a small one.
    arts: Vec<Pixels>,
    picture: Picture,
    name: String,
    uk: bool,
    /// The window in front before this one had the keyboard.
    front: Cell<HWND>,
    /// The pointer and the window where the button was pressed.
    press: Cell<Option<(POINT, POINT)>>,
    /// The pointer is over the picture, and over the cross.
    over: Cell<(bool, bool)>,
    wheel: Cell<i32>,
}

thread_local! {
    static ALL: RefCell<HashMap<isize, Rc<Above>>> = RefCell::default();
    /// The one whose menu or key was used last.
    static ASKED: RefCell<Option<(isize, Rc<Above>)>> = const { RefCell::new(None) };
}

fn above(hwnd: HWND) -> Option<Rc<Above>> {
    ALL.with_borrow(|all| all.get(&(hwnd.0 as isize)).cloned())
}

/// Read on a worker thread.
pub(super) fn read(picture: &Picture) -> Option<Bitmap> {
    new_win::native::local::image::of_png(&picture.png, EDGE).ok()
}

/// Half of the size, every pixel the middle of four.
fn halved(from: &Pixels) -> Option<Pixels> {
    let (w, h) = from.size();
    let mut half = Pixels::new(w / 2, h / 2)?;
    let (source, wide, _) = from.pixels();
    let rows = source.chunks_exact(2 * wide as usize);
    for (row, two) in half.pixels_mut().chunks_exact_mut(w as usize / 2).zip(rows) {
        let (above, below) = two.split_at(wide as usize);
        let (above, below) = (above.as_chunks::<2>().0, below.as_chunks::<2>().0);
        for (pixel, (a, b)) in row.iter_mut().zip(above.iter().zip(below)) {
            // Two of the four bytes in each sum, with room between them.
            let sum = |by: u32| -> u32 {
                let part = |pixel: &u32| pixel >> by & 0x00ff_00ff;
                let all = a.iter().chain(b).map(part).sum::<u32>();
                (all + 0x0002_0002) >> 2 & 0x00ff_00ff
            };
            *pixel = sum(0) | sum(8) << 8;
        }
    }
    Some(half)
}

/// A picture that is drawn smaller than half of its size would lose lines.
fn halves(art: Pixels) -> Vec<Pixels> {
    let mut all = vec![art];
    while let Some(last) = all.last()
        && last.size().0.min(last.size().1) > 160
        && let Some(next) = halved(last)
    {
        all.push(next);
    }
    all
}

/// The picture once more in this size, with nothing that lets light through.
pub(super) fn shown(full: &Pixels, (w, h): (i32, i32), ground: COLORREF) -> Option<Pixels> {
    let mut small = None;
    loop {
        let from = small.as_ref().unwrap_or(full);
        if from.size().0 / 2 < w || from.size().1 / 2 < h {
            break;
        }
        small = Some(halved(from)?);
    }
    let to = Pixels::new(w, h)?;
    let all = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    let from = small.as_ref().unwrap_or(full);
    crate::ink::rounded(to.destination(), all, 0, ground);
    crate::ink::picture(to.destination(), all, 0, from, true).then_some(to)
}

/// The part of its own size, so that it is inside of both and not too small.
fn part(own: (i32, i32), most: (i32, i32), least: i32, wanted: f64) -> f64 {
    let (w, h) = (f64::from(own.0.max(1)), f64::from(own.1.max(1)));
    let top = (f64::from(most.0) / w).min(f64::from(most.1) / h);
    // Nothing is made smaller than this, but a small picture can be it.
    let low = (f64::from(least) / w.max(h)).min(1.0).min(top);
    wanted.clamp(low, top.min(4.0).max(low))
}

fn sized(own: (i32, i32), part: f64) -> (i32, i32) {
    let side = |n: i32| ((f64::from(n) * part).round() as i32).max(1);
    (side(own.0), side(own.1))
}

fn place(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut r) };
    r
}

fn work(hwnd: HWND) -> RECT {
    displays::work_of(hwnd).unwrap_or_else(|_| place(hwnd))
}

fn dpi(hwnd: HWND) -> u32 {
    theme::dpi(hwnd)
}

fn cross(hwnd: HWND, w: i32) -> RECT {
    let (side, away) = (pixels(CROSS.0, dpi(hwnd)), pixels(CROSS.1, dpi(hwnd)));
    RECT {
        left: w - away - side,
        top: away,
        right: w - away,
        bottom: away + side,
    }
}

fn within(r: &RECT, p: POINT) -> bool {
    (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y)
}

/// A client point of a message of the mouse.
fn point(l: LPARAM) -> POINT {
    POINT {
        x: i32::from(l.0 as i16),
        y: i32::from((l.0 >> 16) as i16),
    }
}

impl Above {
    fn draw(&self, hwnd: HWND, dc: HDC) {
        let (w, h) = whole::size(hwnd);
        let all = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        controls::themed(|t, _, _| {
            // Below a picture with parts that let light through.
            crate::ink::rounded(dc, all, 0, t.panel);
            let fits = self.arts.iter().rposition(|art| art.size().0 >= w);
            let art = &self.arts[fits.unwrap_or(0)];
            if !crate::ink::picture(dc, all, 0, art, true) {
                art.blend_fit(dc, all);
            }
            let dpi = dpi(hwnd);
            let (over, on) = self.over.get();
            if over && w > pixels(3 * CROSS.0, dpi) {
                let place = cross(hwnd, w);
                let round = pixels(crate::theme::corner::CELL, dpi);
                let (fill, ink) = match t.contrast {
                    true if on => (t.selected, t.selected_text),
                    true => (t.bg, t.text),
                    false => (rgba(if on { 0x3a3a3af2 } else { 0x202020d9 }), t.text),
                };
                crate::ink::framed(dc, place, round, fill, t.edge(0xffffff30));
                let mark = (t.symbol, pixels(14, dpi));
                crate::ink::mark(dc, place, "\u{e711}", mark, ink, DT_CENTER);
            }
        });
    }

    /// Another size, while this point of the window stays where it is.
    fn scale(&self, hwnd: HWND, change: impl FnOnce(f64) -> f64, around: Option<POINT>) {
        let now = place(hwnd);
        let area = work(hwnd);
        let own = self.arts[0].size();
        let (w, h) = (now.right - now.left, now.bottom - now.top);
        let before = f64::from(w) / f64::from(own.0.max(1));
        let most = (area.right - area.left, area.bottom - area.top);
        let next = part(own, most, pixels(80, dpi(hwnd)), change(before));
        let size = sized(own, next);
        if size == (w, h) {
            return;
        }
        let p = around.unwrap_or(POINT { x: w / 2, y: h / 2 });
        let shift = |at: i32, old: i32, new: i32| {
            (f64::from(at) * (1.0 - f64::from(new) / f64::from(old.max(1)))).round() as i32
        };
        let left = now.left + shift(p.x, w, size.0);
        let top = now.top + shift(p.y, h, size.1);
        let to = inside(
            RECT {
                left,
                top,
                right: left + size.0,
                bottom: top + size.1,
            },
            area,
        );
        let shape = halo::Shape::all(size, pixels(ROUND, dpi(hwnd)));
        whole::resize(hwnd, to, &[shape]);
    }

    fn menu(&self, hwnd: HWND, at: POINT) -> usize {
        let tr = |en, uk| if self.uk { uk } else { en };
        let row = |id: u16, text, mark| Row::command(id.into(), text, mark);
        let rows = vec![
            row(COPY, tr("Copy\tCtrl+C", "Копіювати\tCtrl+C"), "\u{e8c8}"),
            row(SAVE, tr("Save\tCtrl+S", "Зберегти\tCtrl+S"), "\u{e896}"),
            row(
                DRAW,
                tr("Draw on it\tCtrl+E", "Малювати на ньому\tCtrl+E"),
                marks::SIGN,
            ),
            row(
                ACTUAL,
                tr("Actual size\t0", "Справжній розмір\t0"),
                "\u{e740}",
            ),
            Row::line(),
            row(REMOVE, tr("Remove\tEsc", "Прибрати\tEsc"), "\u{e711}"),
        ];
        popup::show(hwnd, rows, Place::At(at), &popup::BAR).unwrap_or(0)
    }
}

/// Moved so that all of it is on the screen, as far as it fits.
fn inside(r: RECT, area: RECT) -> RECT {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let left = r.left.min(area.right - w).max(area.left);
    let top = r.top.min(area.bottom - h).max(area.top);
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

fn act(hwnd: HWND, one: &Rc<Above>, id: u16) {
    match id {
        COPY | SAVE | DRAW => {
            ASKED.set(Some((hwnd.0 as isize, one.clone())));
            emit(Event::Button(id));
        }
        ACTUAL => one.scale(hwnd, |_| 1.0, None),
        REMOVE => close(hwnd, one),
        _ => {}
    }
}

/// The window that was in front before gets the keyboard back.
fn close(hwnd: HWND, one: &Above) {
    unsafe {
        if GetForegroundWindow() == hwnd {
            bring(one.front.get());
        }
        let _ = DestroyWindow(hwnd);
    }
}

/// The same picture comes back with marks on it.
pub(super) fn leave(hwnd: HWND) {
    if let Some(one) = above(hwnd) {
        close(hwnd, &one);
    }
}

/// Every turn of the wheel that waits already belongs to the same step.
fn turned(hwnd: HWND, w: WPARAM) -> i32 {
    let by = |w: WPARAM| i32::from((w.0 >> 16) as i16);
    let mut all = by(w);
    let (mut next, wheel) = (MSG::default(), WM_MOUSEWHEEL);
    while unsafe { PeekMessageW(&mut next, Some(hwnd), wheel, wheel, PM_REMOVE) }.as_bool() {
        all += by(next.wParam);
    }
    all
}

fn shift(hwnd: HWND, x: i32, y: i32) {
    let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    let _ = unsafe { SetWindowPos(hwnd, None, x, y, 0, 0, flags) };
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let other = || unsafe { DefWindowProcW(hwnd, msg, w, l) };
    let Some(one) = above(hwnd) else {
        return other();
    };
    unsafe {
        match msg {
            WM_PAINT => return whole::paint(hwnd),
            WM_ERASEBKGND => return LRESULT(1),
            WM_PRINTCLIENT => {
                one.draw(hwnd, HDC(w.0 as *mut _));
                return whole::COMPLETE;
            }
            WM_MOUSEMOVE => {
                let mut now = POINT::default();
                let _ = GetCursorPos(&mut now);
                if let Some((from, at)) = one.press.get() {
                    shift(hwnd, at.x + now.x - from.x, at.y + now.y - from.y);
                }
                point_at(hwnd, &one, Some(point(l)));
            }
            WM_MOUSELEAVE => point_at(hwnd, &one, None),
            WM_LBUTTONDOWN => {
                let front = GetForegroundWindow();
                if front != hwnd {
                    one.front.set(front);
                }
                let _ = SetForegroundWindow(hwnd);
                let _ = SetFocus(Some(hwnd));
                point_at(hwnd, &one, Some(point(l)));
                if !one.over.get().1 {
                    let (mut now, r) = (POINT::default(), place(hwnd));
                    let _ = GetCursorPos(&mut now);
                    halo::settle(hwnd);
                    one.press.set(Some((
                        now,
                        POINT {
                            x: r.left,
                            y: r.top,
                        },
                    )));
                    SetCapture(hwnd);
                }
            }
            WM_LBUTTONUP => {
                let dragged = one.press.take().is_some();
                let _ = ReleaseCapture();
                if !dragged && one.over.get().1 {
                    close(hwnd, &one);
                }
            }
            WM_CAPTURECHANGED => one.press.set(None),
            WM_MOUSEWHEEL => {
                let turned = one.wheel.get() + turned(hwnd, w);
                one.wheel.set(turned % 120);
                let mut at = point(l);
                let _ = ScreenToClient(hwnd, &mut at);
                if turned / 120 != 0 {
                    one.scale(hwnd, |now| now * NOTCH.powi(turned / 120), Some(at));
                }
            }
            WM_CONTEXTMENU => {
                // (-1, -1) means the keyboard.
                let r = place(hwnd);
                let at = match l.0 as i32 {
                    -1 => POINT {
                        x: (r.left + r.right) / 2,
                        y: (r.top + r.bottom) / 2,
                    },
                    _ => point(l),
                };
                let id = one.menu(hwnd, at);
                act(hwnd, &one, id as u16);
            }
            // The display under it can be gone.
            WM_DISPLAYCHANGE => {
                let to = inside(place(hwnd), work(hwnd));
                shift(hwnd, to.left, to.top);
            }
            WM_NCDESTROY => {
                ALL.with_borrow_mut(|all| all.remove(&(hwnd.0 as isize)));
                return other();
            }
            _ => return other(),
        }
    }
    LRESULT(0)
}

/// Shows the cross while the pointer is over the picture.
fn point_at(hwnd: HWND, one: &Above, at: Option<POINT>) {
    let (w, _) = whole::size(hwnd);
    let now = match at {
        Some(p) => (true, within(&cross(hwnd, w), p)),
        None => (false, false),
    };
    let before = one.over.replace(now);
    if now.0 && !before.0 {
        let _ = unsafe {
            TrackMouseEvent(&mut TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            })
        };
    }
    if now != before {
        whole::refresh(hwnd);
    }
}

/// The keys of the one that has the keyboard. False when none has it.
pub(super) fn key(key: VIRTUAL_KEY, mods: Modifiers) -> bool {
    let hwnd = unsafe { GetFocus() };
    let Some(one) = above(hwnd) else {
        return false;
    };
    let step = if mods.shift { 10 } else { 1 };
    let r = place(hwnd);
    match key {
        VK_ESCAPE | VK_DELETE => act(hwnd, &one, REMOVE),
        VK_C if mods.ctrl => act(hwnd, &one, COPY),
        VK_S if mods.ctrl => act(hwnd, &one, SAVE),
        VK_E if mods.ctrl => act(hwnd, &one, DRAW),
        VK_0 | VK_NUMPAD0 => act(hwnd, &one, ACTUAL),
        VK_ADD | VK_OEM_PLUS => one.scale(hwnd, |now| now * NOTCH, None),
        VK_SUBTRACT | VK_OEM_MINUS => one.scale(hwnd, |now| now / NOTCH, None),
        VK_LEFT => shift(hwnd, r.left - step, r.top),
        VK_RIGHT => shift(hwnd, r.left + step, r.top),
        VK_UP => shift(hwnd, r.left, r.top - step),
        VK_DOWN => shift(hwnd, r.left, r.top + step),
        // The keys of the menu and Alt + F4 are for Windows, and no other key
        // leads into the bar.
        _ => return !matches!(key, VK_APPS | VK_F10 | VK_F4),
    }
    true
}

/// Puts the picture where the card was, above the end of the bar.
fn show(win: &Window, picture: Picture, image: &Bitmap, name: String) -> Result<()> {
    let art = Pixels::from_image(image).ok_or_else(Error::empty)?;
    let area = win.bounds.get();
    let dpi = win.dpi();
    let (away, low) = (pixels(AWAY, dpi), pixels(AWAY + 48, dpi));
    // At first it leaves most of the screen free.
    let half = |a: i32, b: i32| (b - a) * 9 / 20;
    let most = (half(area.left, area.right), half(area.top, area.bottom));
    let size = sized(art.size(), part(art.size(), most, pixels(80, dpi), 1.0));
    let title = win.tr("Picture above all windows", "Зображення поверх вікон");
    unsafe {
        let class = w!("new_win.Above");
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let spec = WNDCLASSW {
            hCursor: LoadCursorW(None, IDC_SIZEALL)?,
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassW(&spec) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(Error::from_thread());
        }
        let others = ALL.with_borrow(|all| all.len() as i32) % 8;
        let beside = others * pixels(BESIDE, dpi);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class,
            &HSTRING::from(title),
            WS_POPUP,
            (area.right - away - size.0 - beside).max(area.left),
            (area.bottom - low - size.1 - beside).max(area.top),
            size.0,
            size.1,
            Some(win.handle),
            None,
            Some(instance),
            None,
        )?;
        let one = Rc::new(Above {
            arts: halves(art),
            picture,
            name,
            uk: win.uk(),
            front: Cell::default(),
            press: Cell::new(None),
            over: Cell::new((false, false)),
            wheel: Cell::new(0),
        });
        ALL.with_borrow_mut(|all| all.insert(hwnd.0 as isize, one));
        halo::popup(hwnd, size, pixels(ROUND, dpi));
        halo::rise(hwnd, 16);
        if !cfg!(test) {
            halo::reveal(hwnd, || {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            });
        }
    }
    Ok(())
}

impl Bar {
    /// Reads the picture in its full size first.
    pub(super) fn keep_above(&mut self, win: &Window, picture: Picture, name: String) {
        self.hide_panel(win);
        let asked = self.jobs.submit(move || {
            let image = read(&picture);
            Reply::Above(picture, image, name)
        });
        if !asked {
            self.command_error(win);
        }
    }

    pub(super) fn above_ready(
        &mut self,
        win: &Window,
        picture: Picture,
        image: Option<Bitmap>,
        name: String,
    ) {
        let shown = image.map(|image| show(win, picture, &image, name));
        if !matches!(shown, Some(Ok(()))) {
            win.error(win.tr(
                "Could not show the picture above the windows.",
                "Не вдалося показати зображення поверх вікон.",
            ));
        }
    }

    /// The menu or a key of such a picture.
    pub(super) fn above_click(&mut self, win: &Window, id: u16) {
        let Some((from, one)) = ASKED.take() else {
            return;
        };
        match id {
            COPY => {
                self.copy_content(win, Content::Picture(one.picture.clone()));
            }
            DRAW => {
                let (picture, name) = (one.picture.clone(), one.name.clone());
                self.draw_on(win, picture, name, Some(HWND(from as *mut _)));
            }
            _ => {
                let (name, png) = (one.name.clone(), one.picture.png.clone());
                self.save_shot(win, name, png);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_stays_inside_of_the_screen_in_every_size() {
        let area = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        // Never larger than the screen and never lost.
        assert_eq!(part((1920, 1080), (1920, 1032), 80, 1.0), 1032.0 / 1080.0);
        assert_eq!(part((400, 300), (1920, 1032), 80, 0.01), 0.2);
        assert_eq!(part((400, 300), (1920, 1032), 80, 9.0), 1032.0 / 300.0);
        assert_eq!(part((40, 30), (1920, 1032), 80, 0.5), 1.0);
        assert_eq!(part((40, 30), (1920, 1032), 80, 9.0), 4.0);
        let r = RECT {
            left: 1800,
            top: -50,
            right: 2200,
            bottom: 250,
        };
        let now = inside(r, area);
        assert_eq!((now.left, now.top, now.right), (1520, 0, 1920));
    }

    #[test]
    fn a_half_keeps_the_middle_of_four_pixels() {
        let mut art = Pixels::new(5, 2).unwrap();
        let row = [0xff00_0000, 0xffff_ffff, 0xff10_2030, 0xff10_2030, 0];
        art.pixels_mut()[..5].copy_from_slice(&row);
        art.pixels_mut()[5..].copy_from_slice(&row);
        let half = halved(&art).unwrap();
        assert_eq!(half.size(), (2, 1));
        assert_eq!(half.pixels().0, [0xff80_8080, 0xff10_2030]);
    }

    #[test]
    fn it_grows_around_the_pointer_and_goes_with_escape() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.bounds.set(RECT {
            right: 1600,
            bottom: 900,
            ..Default::default()
        });
        let image = Bitmap {
            source: (400, 200),
            width: 400,
            height: 200,
            pixels: vec![255; 400 * 200 * 4],
        };
        let picture = Picture {
            png: vec![1].into(),
            size: (400, 200),
            small: None,
        };
        bar.above_ready(&win, picture, Some(image), "a.png".into());
        let hwnd = ALL.with_borrow(|all| HWND(*all.keys().next().unwrap() as *mut _));
        let one = above(hwnd).unwrap();
        let before = place(hwnd);
        assert_eq!(before.right - before.left, 400);
        assert_eq!(before.right, 1600 - win.px(AWAY));
        one.scale(hwnd, |now| now / 2.0, Some(POINT { x: 400, y: 0 }));
        let now = place(hwnd);
        assert_eq!((now.right - now.left, now.bottom - now.top), (200, 100));
        assert_eq!((now.right, now.top), (before.right, before.top));
        // The cross is there only for the pointer.
        point_at(hwnd, &one, Some(POINT { x: 5, y: 60 }));
        assert_eq!(one.over.get(), (true, false));
        let r = cross(hwnd, 200);
        point_at(
            hwnd,
            &one,
            Some(POINT {
                x: r.left + 2,
                y: r.top + 2,
            }),
        );
        assert_eq!(one.over.get(), (true, true));
        act(hwnd, &one, REMOVE);
        assert!(above(hwnd).is_none());
        Ok(())
    }
}
