//! Takes the colour of any point of the screen. A still picture of all displays
//! lies over them, so nothing below answers to the mouse, and a loupe shows the
//! pixels around the pointer.
use super::{flyout::Art, *};
use crate::{
    clipboard::list::Content,
    surface::{Surface as Pixels, halo},
    theme::{corner, rgba},
    workspace::{controls, window::emit},
};
use new_win::{
    native::displays,
    start::{colors::hex, menu::pixels},
};
use std::cell::{Cell, RefCell};
use windows::{
    Win32::{Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW},
    core::{Error, w},
};

pub(super) const SIGN: &str = "\u{ef3c}";
/// No button of the bar or of a panel has this number.
pub(super) const TAKE: u16 = 60_900;
/// A panel that closes is still on the screen for a moment.
pub(super) const PICK: usize = 25;
/// Pixels across the loupe, one of them in its middle.
const CELLS: i32 = 13;
const CELL: i32 = 10;
const PAD: i32 = 8;
const FOOT: i32 = 32;
/// From the pointer to the loupe.
const AWAY: i32 = 22;

struct Dropper {
    screen: Pixels,
    /// The same with the loupe on it, for one copy to the window.
    ready: Pixels,
    /// The displays, seen from the corner of the picture.
    displays: Vec<RECT>,
    dpi: u32,
    /// The window in front before.
    front: HWND,
    at: Cell<POINT>,
    pressed: Cell<bool>,
}

thread_local! {
    static OPEN: RefCell<Option<(HWND, Rc<Dropper>)>> = const { RefCell::new(None) };
    static TAKEN: Cell<Option<[u8; 3]>> = const { Cell::new(None) };
}

fn dropper(hwnd: HWND) -> Option<Rc<Dropper>> {
    let open = OPEN.with_borrow(|open| open.clone());
    open.filter(|(window, _)| *window == hwnd)
        .map(|(_, one)| one)
}

/// It lies over the whole screen now.
pub(super) fn open() -> bool {
    OPEN.with_borrow(|open| open.is_some())
}

/// What is on the screen now. No test looks at it.
fn picture(area: RECT) -> Option<Pixels> {
    let (w, h) = (area.right - area.left, area.bottom - area.top);
    let mut picture = Pixels::new(w, h)?;
    if cfg!(any(test, feature = "test-profile")) {
        let file = std::env::var_os("NEW_WIN_TEST_WALLPAPER");
        let bytes = file.and_then(|file| std::fs::read(file).ok());
        let image = bytes.and_then(|b| new_win::native::local::image::of_png(&b, 8192).ok());
        if let Some(image) = image.and_then(|image| Pixels::from_image(&image)) {
            let all = RECT {
                right: w,
                bottom: h,
                ..Default::default()
            };
            image.blend_fit(picture.destination(), all);
        }
    } else {
        unsafe {
            let from = GetDC(None);
            let (x, y) = (area.left, area.top);
            let done = BitBlt(picture.destination(), 0, 0, w, h, Some(from), x, y, SRCCOPY);
            ReleaseDC(None, from);
            done.ok()?;
        }
    }
    for pixel in picture.pixels_mut() {
        *pixel |= 0xff00_0000;
    }
    Some(picture)
}

fn within(r: &RECT, p: POINT) -> bool {
    (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y)
}

/// Beside the pointer, on the side where the display has room.
fn beside(at: POINT, (w, h): (i32, i32), away: i32, area: RECT) -> RECT {
    let start = |at: i32, size: i32, end: i32| match at + away + size > end {
        true => at - away - size,
        false => at + away,
    };
    let (left, top) = (start(at.x, w, area.right), start(at.y, h, area.bottom));
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

impl Dropper {
    fn colour(&self, at: POINT) -> Option<[u8; 3]> {
        let (w, h) = self.screen.size();
        let inside = (0..w).contains(&at.x) && (0..h).contains(&at.y);
        let place = inside.then_some((at.y * w + at.x) as usize)?;
        let [_, r, g, b] = self.screen.pixels().0[place].to_be_bytes();
        Some([r, g, b])
    }

    fn loupe(&self) -> RECT {
        let px = |v| pixels(v, self.dpi);
        let side = CELLS * px(CELL) + 2 * px(PAD);
        let at = self.at.get();
        let display = self.displays.iter().find(|r| within(r, at));
        let (w, h) = self.screen.size();
        let area = display.copied().unwrap_or(RECT {
            right: w,
            bottom: h,
            ..Default::default()
        });
        beside(at, (side, side + px(FOOT)), px(AWAY), area)
    }

    /// Puts the loupe on what is there already.
    fn draw(&self, dc: HDC) {
        let px = |v| pixels(v, self.dpi);
        let (at, place) = (self.at.get(), self.loupe());
        let Some(colour) = self.colour(at) else {
            return;
        };
        let side = CELLS * px(CELL);
        let Some(mut grid) = Pixels::new(side, side) else {
            return;
        };
        controls::themed(|t, _, _| {
            let none = t.panel.0.swap_bytes() >> 8 | 0xff00_0000;
            for (n, pixel) in grid.pixels_mut().iter_mut().enumerate() {
                let cell = |n: i32| n / px(CELL) - CELLS / 2;
                let (x, y) = (cell(n as i32 % side), cell(n as i32 / side));
                let here = self.colour(POINT {
                    x: at.x + x,
                    y: at.y + y,
                });
                *pixel = here.map_or(none, |[r, g, b]| u32::from_be_bytes([255, r, g, b]));
            }
            let round = px(corner::CARD);
            crate::ink::framed(dc, place, round, t.panel, t.edge(0xffffff30));
            let (left, top) = (place.left + px(PAD), place.top + px(PAD));
            let large = RECT {
                left,
                top,
                right: left + side,
                bottom: top + side,
            };
            crate::ink::picture(dc, large, round - 2 * px(PAD) + px(4), &grid, true);
            // Light in dark, so that it is seen on every colour.
            let middle = CELLS / 2 * px(CELL);
            for (out, color) in [(px(2), 0x000000b0), (px(1), 0xffffffff)] {
                let frame = RECT {
                    left: left + middle - out,
                    top: top + middle - out,
                    right: left + middle + px(CELL) + out,
                    bottom: top + middle + px(CELL) + out,
                };
                crate::ink::ring(dc, frame, px(4), px(1), rgba(color));
            }
            let (mark, low) = (px(16), large.bottom + (px(FOOT) + px(PAD) - px(16)) / 2);
            let swatch = RECT {
                left: left + px(4),
                top: low,
                right: left + px(4) + mark,
                bottom: low + mark,
            };
            let [r, g, b] = colour.map(u32::from);
            let fill = rgba(r << 24 | g << 16 | b << 8 | 0xff);
            crate::ink::framed(dc, swatch, px(corner::CELL) / 2, fill, t.edge(0xffffff30));
            let words = RECT {
                left: swatch.right + px(8),
                top: large.bottom,
                right: large.right,
                bottom: place.bottom,
            };
            let align = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_LEFT;
            crate::ink::text(dc, words, &hex(colour), t.strong, t.text, align);
        });
    }

    fn paint(&self, hwnd: HWND) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let r = ps.rcPaint;
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let (all, still) = (self.ready.destination(), self.screen.destination());
            let _ = BitBlt(
                all,
                r.left,
                r.top,
                w,
                h,
                Some(still),
                r.left,
                r.top,
                SRCCOPY,
            );
            self.draw(all);
            crate::ink::settle(all);
            let _ = BitBlt(dc, r.left, r.top, w, h, Some(all), r.left, r.top, SRCCOPY);
            let _ = EndPaint(hwnd, &ps);
        }
    }

    fn go(&self, hwnd: HWND, to: POINT) {
        if to == self.at.get() {
            return;
        }
        let before = self.loupe();
        self.at.set(to);
        for r in [before, self.loupe()] {
            let _ = unsafe { InvalidateRect(Some(hwnd), Some(&r), false) };
        }
    }
}

/// The window that was in front before gets the keyboard back.
fn close(hwnd: HWND) {
    let Some(one) = dropper(hwnd) else {
        return;
    };
    OPEN.set(None);
    unsafe {
        if GetForegroundWindow() == hwnd {
            bring(one.front);
        }
        let _ = DestroyWindow(hwnd);
    }
}

fn take(hwnd: HWND, one: &Dropper) {
    if let Some(colour) = one.colour(one.at.get()) {
        TAKEN.set(Some(colour));
        emit(Event::Button(TAKE));
    }
    close(hwnd);
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let other = || unsafe { DefWindowProcW(hwnd, msg, w, l) };
    let Some(one) = dropper(hwnd) else {
        return other();
    };
    let point = POINT {
        x: i32::from(l.0 as i16),
        y: i32::from((l.0 >> 16) as i16),
    };
    match msg {
        WM_PAINT => one.paint(hwnd),
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEMOVE => one.go(hwnd, point),
        // The end of the click must not reach what is below.
        WM_LBUTTONDOWN => {
            one.go(hwnd, point);
            one.pressed.set(true);
        }
        WM_LBUTTONUP if one.pressed.get() => take(hwnd, &one),
        WM_RBUTTONUP | WM_DISPLAYCHANGE | WM_CLOSE => close(hwnd),
        WM_ACTIVATE if w.0 as u32 & 0xffff == WA_INACTIVE => unsafe {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        },
        _ => return other(),
    }
    LRESULT(0)
}

/// The keys while it is open. False when it has no keyboard.
pub(super) fn key(key: VIRTUAL_KEY, mods: Modifiers) -> bool {
    let hwnd = unsafe { GetFocus() };
    let Some(one) = dropper(hwnd) else {
        return false;
    };
    let step = if mods.shift { 10 } else { 1 };
    let (x, y) = match key {
        VK_ESCAPE => {
            close(hwnd);
            return true;
        }
        VK_RETURN | VK_SPACE => {
            take(hwnd, &one);
            return true;
        }
        VK_LEFT => (-step, 0),
        VK_RIGHT => (step, 0),
        VK_UP => (0, -step),
        VK_DOWN => (0, step),
        _ => return key != VK_F4,
    };
    let (now, (w, h)) = (one.at.get(), one.screen.size());
    let to = POINT {
        x: (now.x + x).clamp(0, w - 1),
        y: (now.y + y).clamp(0, h - 1),
    };
    one.go(hwnd, to);
    // The next move of the mouse goes on from there.
    if !cfg!(any(test, feature = "test-profile")) {
        let mut on = to;
        let _ = unsafe { ClientToScreen(hwnd, &mut on) };
        let _ = unsafe { SetCursorPos(on.x, on.y) };
    }
    true
}

fn show(win: &Window, front: HWND) -> Result<()> {
    let all = unsafe {
        let of = |n| GetSystemMetrics(n);
        let (left, top) = (of(SM_XVIRTUALSCREEN), of(SM_YVIRTUALSCREEN));
        RECT {
            left,
            top,
            right: left + of(SM_CXVIRTUALSCREEN),
            bottom: top + of(SM_CYVIRTUALSCREEN),
        }
    };
    let (w, h) = (all.right - all.left, all.bottom - all.top);
    let screen = picture(all).ok_or_else(Error::empty)?;
    let ready = Pixels::new(w, h).ok_or_else(Error::empty)?;
    let displays = displays::list()?.into_iter().map(|d| RECT {
        left: d.bounds.left - all.left,
        top: d.bounds.top - all.top,
        right: d.bounds.right - all.left,
        bottom: d.bounds.bottom - all.top,
    });
    let title = win.tr("Color from the screen", "Колір з екрана");
    unsafe {
        let class = w!("new_win.Dropper");
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let spec = WNDCLASSW {
            hCursor: LoadCursorW(None, IDC_CROSS)?,
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassW(&spec) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(Error::from_thread());
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class,
            &HSTRING::from(title),
            WS_POPUP,
            all.left,
            all.top,
            w,
            h,
            None,
            None,
            Some(instance),
            None,
        )?;
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let _ = ScreenToClient(hwnd, &mut at);
        let one = Dropper {
            screen,
            ready,
            displays: displays.collect(),
            dpi: win.dpi(),
            front,
            at: Cell::new(at),
            pressed: Cell::new(false),
        };
        OPEN.set(Some((hwnd, Rc::new(one))));
        if !cfg!(test) {
            // Nobody sees it before its first picture.
            halo::cover(hwnd, true);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = UpdateWindow(hwnd);
            halo::cover(hwnd, false);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
        }
    }
    Ok(())
}

impl Bar {
    pub(super) fn pick_color(&mut self, win: &Window) {
        if open() {
            return;
        }
        self.remember_front(win);
        if self.panel().is_some() || self.popup.is_some() {
            self.hide_panel(win);
            self.dismiss(win);
            return win.timer(PICK, 200);
        }
        self.color_picker(win);
    }

    pub(super) fn color_picker(&mut self, win: &Window) {
        win.stop_timer(PICK);
        if !open() && show(win, self.front).is_err() {
            self.command_error(win);
        }
    }

    pub(super) fn color_taken(&mut self, win: &Window) {
        let Some(colour) = TAKEN.take() else {
            return;
        };
        let content = Content::Text(hex(colour), Vec::new());
        if cfg!(any(test, feature = "test-profile")) {
            return self.color_copied(win, colour, true);
        }
        let owner = win.handle.0 as usize;
        let write = move || {
            let owner = HWND(owner as *mut _);
            crate::clipboard::list::write(owner, &content, false).is_ok()
        };
        if !self.jobs.submit(move || Reply::Color(colour, write())) {
            self.command_error(win);
        }
    }

    pub(super) fn color_copied(&mut self, win: &Window, colour: [u8; 3], done: bool) {
        if !done {
            return self.command_error(win);
        }
        let [r, g, b] = colour.map(u32::from);
        let side = win.px(20);
        let art = Pixels::lifted((side, side), |dc| {
            let all = RECT {
                right: side,
                bottom: side,
                ..Default::default()
            };
            let fill = rgba(r << 24 | g << 16 | b << 8 | 0xff);
            crate::ink::framed(dc, all, win.px(corner::CELL), fill, rgba(0xffffff30));
        });
        let text = win.tr("Copied", "Скопійовано");
        let text = format!("{text} {}", hex(colour));
        self.say_with(win, SIGN, &text, art.map(|art| Art(Rc::new(art))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loupe_stays_on_the_display_of_the_pointer() {
        let area = RECT {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1080,
        };
        let place = |x, y| {
            let r = beside(POINT { x, y }, (146, 178), 22, area);
            (r.left, r.top, r.right, r.bottom)
        };
        assert_eq!(place(1930, 10), (1952, 32, 2098, 210));
        assert_eq!(place(3800, 1070), (3632, 870, 3778, 1048));
    }

    #[test]
    fn a_click_copies_the_colour_under_the_pointer() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        bar.pick_color(&win);
        let (hwnd, one) = OPEN.with_borrow(|open| open.clone()).unwrap();
        assert!(open());
        let mut screen = Pixels::new(4, 4).unwrap();
        screen.pixels_mut()[4 + 2] = 0xff8a_7cff;
        let one = Rc::new(Dropper {
            screen,
            ready: Pixels::new(4, 4).unwrap(),
            displays: one.displays.clone(),
            front: HWND::default(),
            at: Cell::new(POINT { x: 2, y: 1 }),
            pressed: Cell::new(false),
            ..*one
        });
        assert_eq!(one.colour(POINT { x: 4, y: 0 }), None);
        OPEN.set(Some((hwnd, one.clone())));
        take(hwnd, &one);
        assert!(!open());
        assert_eq!(TAKEN.get(), Some([0x8a, 0x7c, 0xff]));
        bar.color_taken(&win);
        assert!(bar.loud_over(flyout::LOW));
        Ok(())
    }
}
