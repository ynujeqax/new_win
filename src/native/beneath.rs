//! What lies below the glass of a window, as small as the glass needs it.
//!
//! No picture taken from another program is right for all of them. PrintWindow
//! makes the program paint itself again and waits until it does, and a copy from
//! its window is empty where the graphics card draws, as in every browser. So a
//! cloaked window of our own shows live thumbnails of the others, and only that
//! one is pictured. The other programs get no message, and nobody waits for them.
use super::wallpaper::{CELL, Scene};
use std::hash::{Hash, Hasher};
#[cfg(test)]
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, w},
};

// The crate has it only together with the printing of XPS.
windows::core::link!("user32.dll" "system" fn PrintWindow(window: HWND, to: HDC, flags: u32) -> BOOL);
/// Also what the graphics card draws, and that is what a thumbnail is.
const PW_RENDERFULLCONTENT: u32 = 2;

/// A window that a person sees somewhere in the area.
struct Cover {
    window: HWND,
    frame: RECT,
    /// None when every pixel of the window has its own.
    alpha: Option<u8>,
}

impl Cover {
    fn hides(&self, area: &RECT) -> bool {
        let frame = &self.frame;
        self.alpha == Some(255)
            && (frame.left <= area.left && frame.right >= area.right)
            && (frame.top <= area.top && frame.bottom >= area.bottom)
    }

    /// How much of the light from below is left at a point, of 255. `pixel` is
    /// what all windows give there on a black ground.
    fn passes(&self, x: i32, y: i32, pixel: u32) -> u32 {
        let frame = &self.frame;
        let inside = (frame.left..frame.right).contains(&x);
        if !inside || !(frame.top..frame.bottom).contains(&y) {
            return 255;
        }
        match self.alpha {
            Some(alpha) => u32::from(255 - alpha),
            // Black is a place that the window has left free.
            None if pixel & 0xffffff == 0 => 255,
            None => 0,
        }
    }
}

struct Search {
    /// Only what comes after this window counts.
    after: Option<HWND>,
    /// Only what comes before this window counts.
    until: Option<HWND>,
    area: RECT,
    found: Vec<Cover>,
}

/// The windows in the area from top to bottom, down to the first one that hides
/// all others. Asks only Windows, never the programs.
fn covers(after: Option<HWND>, until: Option<HWND>, area: RECT) -> Vec<Cover> {
    let mut search = Search {
        after,
        until,
        area,
        found: Vec::new(),
    };
    // It also "fails" when `next` has seen enough.
    let _ = unsafe { EnumWindows(Some(next), LPARAM(&raw mut search as isize)) };
    search.found
}

unsafe extern "system" fn next(window: HWND, context: LPARAM) -> BOOL {
    // EnumWindows calls this on the same thread, while `search` waits above.
    let search = unsafe { &mut *(context.0 as *mut Search) };
    if search.until == Some(window) {
        return BOOL(0);
    }
    if let Some(after) = search.after {
        if after == window {
            search.after = None;
        }
        return BOOL(1);
    }
    // Other tests have windows at the same time.
    #[cfg(test)]
    if unsafe { GetWindowThreadProcessId(window, None) } != unsafe { GetCurrentThreadId() } {
        return BOOL(1);
    }
    let Some(cover) = cover(window, &search.area) else {
        return BOOL(1);
    };
    // Of a window below a large one only what is seen beside that counts.
    let mut seen = RECT::default();
    let _ = unsafe { IntersectRect(&mut seen, &cover.frame, &search.area) };
    if search.found.iter().any(|upper| upper.hides(&seen)) {
        return BOOL(1);
    }
    let last = cover.hides(&search.area);
    search.found.push(cover);
    BOOL::from(!last)
}

/// Another number means that other windows are below this one in the area, or
/// the same ones at other places. It takes no picture.
pub fn order(window: HWND, area: RECT) -> u64 {
    let mut hash = std::hash::DefaultHasher::new();
    for Cover {
        window,
        frame,
        alpha,
    } in covers(Some(window), None, area)
    {
        let place = [frame.left, frame.top, frame.right, frame.bottom];
        (window.0 as usize, place, alpha).hash(&mut hash);
    }
    hash.finish()
}

/// Whether another window lies over the whole area of this one.
pub fn covered(window: HWND, area: RECT) -> bool {
    let above = covers(None, Some(window), area);
    above.last().is_some_and(|cover| cover.hides(&area))
}

fn cover(window: HWND, area: &RECT) -> Option<Cover> {
    unsafe {
        if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
            return None;
        }
        let style = WINDOW_EX_STYLE(GetWindowLongW(window, GWL_EXSTYLE) as u32);
        // The mouse goes through a shadow, a light or a sign over other programs.
        if style.contains(WS_EX_TRANSPARENT) {
            return None;
        }
        let (mut cloaked, mut frame) = (0u32, RECT::default());
        // Without the invisible edges for the mouse.
        let (kind, size) = (DWMWA_EXTENDED_FRAME_BOUNDS, size_of::<RECT>() as u32);
        DwmGetWindowAttribute(window, kind, (&raw mut frame).cast(), size).ok()?;
        if !IntersectRect(&mut RECT::default(), &frame, area).as_bool() {
            return None;
        }
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        let mut class = [0; 64];
        let len = GetClassNameW(window, &mut class).max(0) as usize;
        if cloaked != 0 || !counts(&String::from_utf16_lossy(&class[..len])) {
            return None;
        }
        let mut alpha = Some(255);
        if style.contains(WS_EX_LAYERED) {
            let (mut value, mut how) = (0, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
            let one =
                GetLayeredWindowAttributes(window, None, Some(&mut value), Some(&mut how)).is_ok();
            // A thumbnail would show the colour that stands for a hole.
            if one && (how.contains(LWA_COLORKEY) || how.contains(LWA_ALPHA) && value < 2) {
                return None;
            }
            alpha = match one {
                true if how.contains(LWA_ALPHA) => Some(value),
                true => alpha,
                false => None,
            };
        }
        Some(Cover {
            window,
            frame,
            alpha,
        })
    }
}

/// The desktop and the taskbars are no programs. Of new_win only the windows of
/// Files and Manager are, all others lie over them for a moment.
fn counts(class: &str) -> bool {
    match class {
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" => false,
        "new_win.Files" | "new_win.Manager" => true,
        _ => !class.starts_with("new_win."),
    }
}

/// The size of the picture when so many pixels of the screen are one of it.
fn size(area: &RECT, part: i32) -> Option<(i32, i32)> {
    let side = |a: i32, b: i32| {
        let length = b.checked_sub(a).filter(|n| (1..=32_768).contains(n));
        length.map(|n| (n + part - 1) / part)
    };
    let (w, h) = (side(area.left, area.right)?, side(area.top, area.bottom)?);
    (i64::from(w) * i64::from(h) <= 16_777_216).then_some((w, h))
}

/// Memory that Windows draws into, black at first.
struct Picture {
    dc: HDC,
    bitmap: HBITMAP,
    prior: HGDIOBJ,
    bits: *const u32,
    width: usize,
    height: usize,
}

impl Picture {
    fn new((w, h): (i32, i32)) -> Option<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return None;
            }
            let mut bits = std::ptr::null_mut();
            let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(dc);
                return None;
            };
            let prior = SelectObject(dc, bitmap.into());
            if prior.is_invalid() || bits.is_null() {
                let _ = DeleteDC(dc);
                let _ = DeleteObject(bitmap.into());
                return None;
            }
            Some(Self {
                dc,
                bitmap,
                prior,
                bits: bits.cast(),
                width: w as usize,
                height: h as usize,
            })
        }
    }

    fn pixels(&self) -> &[u32] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts(self.bits, self.width * self.height)
        }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.prior);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

unsafe extern "system" fn proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(window, msg, w, l) }
}

/// The window with the thumbnails. It is cloaked before it is shown, so nobody
/// ever sees it, and it belongs to the thread that makes it.
struct Stage {
    window: HWND,
    thumbnails: Vec<isize>,
}

impl Stage {
    fn new(area: &RECT, (w, h): (i32, i32)) -> Option<Self> {
        unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
            let class = w!("new_win.Beneath");
            // It fails when the class is known. Then the window can be made.
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance,
                lpszClassName: class,
                ..Default::default()
            });
            let window = CreateWindowExW(
                // Without a surface of its own the ground is always black.
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
                class,
                None,
                WS_POPUP,
                area.left,
                area.top,
                w,
                h,
                None,
                None,
                Some(instance),
                None,
            )
            .ok()?;
            let stage = Self {
                window,
                thumbnails: Vec::new(),
            };
            let on = BOOL(1);
            DwmSetWindowAttribute(window, DWMWA_CLOAK, (&raw const on).cast(), 4).ok()?;
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            Some(stage)
        }
    }

    /// Lays a window over those from before, in its place on the screen.
    fn add(&mut self, cover: &Cover, area: &RECT, part: i32) -> bool {
        unsafe {
            let Ok(thumbnail) = DwmRegisterThumbnail(self.window, cover.window) else {
                return false;
            };
            self.thumbnails.push(thumbnail);
            // The whole window goes to its place, and the stage cuts it. A part
            // would have to be named in the pixels of the program, which are
            // others when Windows enlarges it.
            let frame = &cover.frame;
            // To the first pixel with its middle inside, as `fill` counts them.
            let at = |v: i32| (v + part - 1 - part / 2).div_euclid(part);
            let place = RECT {
                left: at(frame.left - area.left),
                top: at(frame.top - area.top),
                right: at(frame.right - area.left),
                bottom: at(frame.bottom - area.top),
            };
            let look = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
                rcDestination: place,
                opacity: cover.alpha.unwrap_or(255),
                fVisible: true.into(),
                ..Default::default()
            };
            DwmUpdateThumbnailProperties(thumbnail, &look).is_ok()
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        unsafe {
            for &thumbnail in &self.thumbnails {
                let _ = DwmUnregisterThumbnail(thumbnail);
            }
            let _ = DestroyWindow(self.window);
        }
    }
}

/// The average of every cell. Every pixel counts, so that thin lines of a text
/// do not come and go. It takes 0.04 ms for a bar and 0.13 ms for Start.
fn shrink(area: RECT, picture: &Picture, part: i32) -> Scene {
    let cell = CELL / part as usize;
    let width = picture.width.div_ceil(cell);
    let mut pixels = Vec::with_capacity(width * picture.height.div_ceil(cell));
    let mut sums = vec![[0u32; 2]; width];
    for band in picture.pixels().chunks(picture.width * cell) {
        sums.fill([0; 2]);
        for row in band.chunks_exact(picture.width) {
            for (sum, some) in sums.iter_mut().zip(row.chunks(cell)) {
                for pixel in some {
                    // Red and blue together: 64 times 255 fits in half a number.
                    sum[0] += pixel & 0xff00ff;
                    sum[1] += pixel >> 8 & 0xff;
                }
            }
        }
        let rows = band.len() / picture.width;
        pixels.extend(sums.iter().enumerate().map(|(n, &[both, green])| {
            // The last cells can be cut by the edge.
            let count = (rows * cell.min(picture.width - n * cell)) as u32;
            let even = |sum: u32| (sum + count / 2) / count;
            even(both >> 16) << 16 | even(green) << 8 | even(both & 0xffff)
        }));
    }
    Scene {
        area,
        width,
        height: picture.height.div_ceil(cell),
        pixels,
    }
}

/// The colour of the wallpaper at a point, or of the nearest display to it.
fn ground(desktop: &[Scene], x: i32, y: i32) -> u32 {
    let away = |v: i32, from: i32, to: i32| (from - v).max(v - to + 1).max(0);
    let scene = desktop.iter().min_by_key(|scene| {
        let r = scene.area;
        away(x, r.left, r.right) + away(y, r.top, r.bottom)
    });
    let cell = |v: i32, from: i32, to: i32| (v.clamp(from, to - 1) - from) as usize / CELL;
    scene.map_or(0, |s| {
        let r = s.area;
        s.pixels[cell(y, r.top, r.bottom) * s.width + cell(x, r.left, r.right)]
    })
}

/// Lays the wallpaper below the windows, which stand on black. It is so soft
/// that one point of it is enough for a cell.
fn fill(scene: &mut Scene, picture: &Picture, covers: &[Cover], desktop: &[Scene], part: i32) {
    let (area, pixels) = (scene.area, picture.pixels());
    for (n, cell) in scene.pixels.iter_mut().enumerate() {
        let left = area.left + (n % scene.width * CELL) as i32;
        let top = area.top + (n / scene.width * CELL) as i32;
        let place = RECT {
            left,
            top,
            right: area.right.min(left + CELL as i32),
            bottom: area.bottom.min(top + CELL as i32),
        };
        if covers.iter().any(|cover| cover.hides(&place)) {
            continue;
        }
        let (mut free, mut count) = (0, 0);
        for y in (place.top..place.bottom).step_by(part as usize) {
            for x in (place.left..place.right).step_by(part as usize) {
                let (row, column) = ((y - area.top) / part, (x - area.left) / part);
                let pixel = pixels[row as usize * picture.width + column as usize];
                let x = (x + part / 2).min(place.right - 1);
                let y = (y + part / 2).min(place.bottom - 1);
                let through = |light, c: &Cover| light * c.passes(x, y, pixel) / 255;
                free += covers.iter().fold(255, through);
                count += 255;
            }
        }
        let below = ground(desktop, (left + place.right) / 2, (top + place.bottom) / 2);
        let [_, own @ ..] = cell.to_be_bytes();
        let [_, below @ ..] = below.to_be_bytes();
        let [r, g, b] = std::array::from_fn(|i| {
            let light = (u32::from(below[i]) * free + count / 2) / count;
            (u32::from(own[i]) + light).min(255) as u8
        });
        *cell = u32::from_be_bytes([0, r, g, b]);
    }
}

/// The windows below `window` in the area, also while `window` is there itself.
/// A hidden window can have a place far below, so an empty handle means all
/// windows. `desktop` is the wallpaper, for the places without a window. None
/// when no window is there or Windows gives no picture.
///
/// It waits about 10 ms for the next frame, so it belongs on a worker thread.
pub fn behind(window: HWND, area: RECT, desktop: &[Scene]) -> Option<Scene> {
    picture(window, area, desktop, 1)
}

/// The same for a whole display. Windows makes the picture small, so there are
/// 16 times fewer pixels to bring back from the graphics card.
pub fn far_behind(window: HWND, area: RECT, desktop: &[Scene]) -> Option<Scene> {
    picture(window, area, desktop, 4)
}

/// `part` pixels of the screen in a row are one of the picture.
fn picture(window: HWND, area: RECT, desktop: &[Scene], part: i32) -> Option<Scene> {
    let size = size(&area, part)?;
    let after = (!window.is_invalid()).then_some(window);
    let mut covers = covers(after, None, area);
    if covers.is_empty() {
        return None;
    }
    let mut stage = Stage::new(&area, size)?;
    // The last thumbnail lies on top.
    covers.reverse();
    covers.retain(|cover| stage.add(cover, &area, part));
    let picture = Picture::new(size)?;
    let done = unsafe { PrintWindow(stage.window, picture.dc, PW_RENDERFULLCONTENT) };
    if covers.is_empty() || !done.as_bool() {
        return None;
    }
    let mut scene = shrink(area, &picture, part);
    if !covers.iter().any(|cover| cover.hides(&area)) {
        fill(&mut scene, &picture, &covers, desktop, part);
    }
    Some(scene)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::PCWSTR;

    const RED: u32 = 0xc02010;
    const GREEN: u32 = 0x10a030;
    const BLUE: u32 = 0x2040d0;
    const WALL: u32 = 0x405060;

    unsafe extern "system" fn paint(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            if msg != WM_ERASEBKGND {
                return DefWindowProcW(window, msg, w, l);
            }
            let [_, r, g, b] = (GetWindowLongPtrW(window, GWLP_USERDATA) as u32).to_be_bytes();
            let brush = CreateSolidBrush(COLORREF(u32::from_be_bytes([0, b, g, r])));
            let mut all = RECT::default();
            let _ = GetClientRect(window, &mut all);
            FillRect(HDC(w.0 as *mut _), &all, brush);
            let _ = DeleteObject(brush.into());
            LRESULT(1)
        }
    }

    struct Program(HWND);

    impl Drop for Program {
        fn drop(&mut self) {
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }

    /// A window over all others, of one colour. Windows has no picture of what
    /// lies beyond the screen.
    fn program(class: PCWSTR, style: WINDOW_EX_STYLE, place: RECT, color: u32) -> Program {
        unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(paint),
                hInstance: instance,
                lpszClassName: class,
                ..Default::default()
            });
            let window = CreateWindowExW(
                style | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class,
                None,
                WS_POPUP,
                place.left,
                place.top,
                place.right - place.left,
                place.bottom - place.top,
                None,
                None,
                Some(instance),
                None,
            );
            let window = Program(window.unwrap());
            SetWindowLongPtrW(window.0, GWLP_USERDATA, color as isize);
            let _ = ShowWindow(window.0, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(window.0);
            let _ = GdiFlush();
            window
        }
    }

    fn plain(place: RECT, color: u32) -> Program {
        program(w!("beneath.test"), WINDOW_EX_STYLE(0), place, color)
    }

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    fn wall(area: RECT) -> Scene {
        let cells = |a: i32, b: i32| ((b - a) as usize).div_ceil(CELL);
        let (width, height) = (cells(area.left, area.right), cells(area.top, area.bottom));
        Scene {
            area,
            width,
            height,
            pixels: vec![WALL; width * height],
        }
    }

    /// A new window is black until Windows has a picture of it.
    fn look(window: HWND, area: RECT, desktop: &[Scene]) -> Option<Scene> {
        for _ in 0..200 {
            let scene = behind(window, area, desktop)?;
            if !scene.pixels.contains(&0) {
                return Some(scene);
            }
        }
        panic!("still black");
    }

    const ALL: HWND = HWND(std::ptr::null_mut());

    #[test]
    fn the_windows_below_are_seen_in_their_order_and_the_wallpaper_between_them() {
        // Not a multiple of the cells, and below zero.
        let area = rect(-21, 205, -21 + 163, 205 + 45);
        let desktop = [wall(rect(-50, 0, 500, 400))];
        assert_eq!(look(ALL, area, &desktop), None);
        // It begins at the sixth cell and ends in the middle of the eleventh.
        let low = plain(rect(-21 + 40, 100, -21 + 84, 300), RED);
        let high = plain(rect(-21 + 64, 205 + 16, -21 + 72, 300), GREEN);
        let own = plain(area, BLUE);
        let scene = look(own.0, area, &desktop).unwrap();
        assert_eq!((scene.width, scene.height), (21, 6));
        assert_eq!(scene.area, area);
        let half: [u8; 4] = std::array::from_fn(|i| {
            let [a, b] = [RED, WALL].map(|c| u16::from(c.to_be_bytes()[i]));
            ((a + b) / 2) as u8
        });
        for (n, &pixel) in scene.pixels.iter().enumerate() {
            let expected = match (n % 21, n / 21) {
                (8, 2..) => GREEN,
                (5..10, _) => RED,
                (10, _) => u32::from_be_bytes(half),
                _ => WALL,
            };
            let far = |i: usize| pixel.to_be_bytes()[i].abs_diff(expected.to_be_bytes()[i]);
            assert!(
                (0..4).all(|i| far(i) <= 1),
                "{n}: {pixel:06x} {expected:06x}"
            );
        }
        // The upper one of the two sees only the lower one.
        let scene = look(high.0, area, &desktop).unwrap();
        assert_eq!((scene.pixels[50], scene.pixels[0]), (RED, WALL));
        // Nothing lies below the last one.
        assert_eq!(look(low.0, area, &desktop), None);
        // The first three columns lie beyond the screen.
        let scene = behind(ALL, area, &desktop).unwrap();
        let on_screen = |row: &[u32]| row[3..].iter().all(|&p| p == BLUE);
        assert!(
            scene
                .pixels
                .as_chunks::<21>()
                .0
                .iter()
                .all(|row| on_screen(row))
        );
        assert_eq!(look(ALL, rect(0, 0, 0, 9), &desktop), None);
    }

    #[test]
    fn a_small_picture_of_a_display_shows_the_same_as_a_full_one() {
        let area = rect(1240, 320, 1240 + 322, 320 + 130);
        let desktop = [wall(rect(0, 0, 2600, 1000))];
        // One of them begins and ends inside of a cell.
        let low = plain(rect(1240 + 43, 100, 1240 + 203, 900), RED);
        let high = plain(rect(1240 + 120, 320 + 64, 1700, 900), GREEN);
        let own = plain(area, BLUE);
        let far = |a: u32, b: u32| {
            let (a, b) = (a.to_be_bytes(), b.to_be_bytes());
            (0..4).map(|i| a[i].abs_diff(b[i])).max().unwrap()
        };
        look(own.0, area, &desktop).unwrap();
        let near = behind(own.0, area, &desktop).unwrap();
        let small = far_behind(own.0, area, &desktop).unwrap();
        assert_eq!((small.width, small.height), (near.width, near.height));
        assert_eq!(small.area, area);
        for (n, (&a, &b)) in small.pixels.iter().zip(&near.pixels).enumerate() {
            // An edge can be two pixels of the screen away.
            let edge = matches!(n % near.width, 5 | 25);
            assert!(
                far(a, b) <= if edge { 48 } else { 2 },
                "{n}: {a:06x} {b:06x}"
            );
        }
        // Only another place, order or number of windows changes the number.
        let order_now = || order(own.0, area);
        let before = order_now();
        assert_eq!(order_now(), before);
        let (up, still) = (HWND_TOP, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        unsafe { SetWindowPos(low.0, Some(high.0), 0, 0, 0, 0, still) }.unwrap();
        assert_eq!(order_now(), before);
        unsafe { SetWindowPos(high.0, Some(low.0), 0, 0, 0, 0, still) }.unwrap();
        assert_ne!(order_now(), before);
        assert!(!covered(own.0, area) && covered(low.0, area));
        unsafe { SetWindowPos(low.0, Some(up), 0, 0, 0, 0, still) }.unwrap();
        assert!(!covered(own.0, area));
        drop((low, high));
        assert_eq!(order_now(), order(own.0, rect(0, 0, 1, 1)));
        assert_eq!(far_behind(own.0, area, &desktop), None);
    }

    #[test]
    fn what_nobody_sees_and_what_only_lies_over_programs_is_left_out() {
        let area = rect(300, 200, 300 + 80, 200 + 40);
        let below = plain(area, RED);
        let hidden = plain(area, GREEN);
        let small = plain(area, GREEN);
        let _panel = program(w!("new_win.Thumbnails"), WINDOW_EX_STYLE(0), area, GREEN);
        let _shadow = program(
            w!("beneath.test"),
            WS_EX_TRANSPARENT | WS_EX_LAYERED,
            area,
            GREEN,
        );
        let cover = program(w!("beneath.test"), WS_EX_LAYERED, area, BLUE);
        let cloaked = plain(area, GREEN);
        unsafe {
            let _ = ShowWindow(hidden.0, SW_HIDE);
            let _ = ShowWindow(small.0, SW_SHOWMINNOACTIVE);
            SetLayeredWindowAttributes(cover.0, COLORREF(0), 1, LWA_ALPHA).unwrap();
            let on = BOOL(1);
            DwmSetWindowAttribute(cloaked.0, DWMWA_CLOAK, (&raw const on).cast(), 4).unwrap();
        }
        let now = || look(ALL, area, &[wall(area)]).unwrap().pixels;
        let pixels = now();
        assert!(pixels.iter().all(|&p| p == RED), "{pixels:x?}");
        // A quarter of it, and of what is below. Then of the wallpaper.
        unsafe { SetLayeredWindowAttributes(cover.0, COLORREF(0), 64, LWA_ALPHA) }.unwrap();
        let mixed = |below: u32| {
            let far = |(a, b): (u8, u8), v: u8| {
                let mixed = (u32::from(a) * 191 + u32::from(b) * 64) / 255;
                mixed.abs_diff(u32::from(v)) <= 2
            };
            let (below, over) = (below.to_be_bytes(), BLUE.to_be_bytes());
            let pixels = now();
            pixels.iter().all(|p| {
                let p = p.to_be_bytes();
                (1..4).all(|i| far((below[i], over[i]), p[i]))
            })
        };
        assert!(mixed(RED), "{:06x}", now()[0]);
        drop(below);
        assert!(mixed(WALL), "{:06x}", now()[0]);
        assert!(counts("new_win.Files") && counts("new_win.Manager") && counts("Chrome"));
        for own in [
            "new_win.Taskbar",
            "new_win.Start",
            "new_win.Flyout",
            "WorkerW",
        ] {
            assert!(!counts(own), "{own}");
        }
    }

    #[test]
    fn a_window_with_holes_shows_the_wallpaper_in_them() {
        let area = rect(900, 200, 900 + 64, 200 + 32);
        let window = program(w!("beneath.holes"), WS_EX_LAYERED, area, 0);
        // The left half is red, the right half is not there.
        let picture = Picture::new((64, 32)).unwrap();
        unsafe {
            let pixels = std::slice::from_raw_parts_mut(picture.bits.cast_mut(), 64 * 32);
            for row in pixels.as_chunks_mut::<64>().0 {
                row[..32].fill(0xff000000 | RED);
            }
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
                ..Default::default()
            };
            let (size, from) = (SIZE { cx: 64, cy: 32 }, POINT::default());
            UpdateLayeredWindow(
                window.0,
                None,
                None,
                Some(&size),
                Some(picture.dc),
                Some(&from),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .unwrap();
        }
        let scene = look(ALL, area, &[wall(area)]).unwrap();
        for (n, &pixel) in scene.pixels.iter().enumerate() {
            assert_eq!(pixel, if n % 8 < 4 { RED } else { WALL }, "{n}");
        }
    }

    #[test]
    fn many_looks_leave_nothing_behind() {
        use windows::Win32::System::Threading::*;
        let area = rect(400, 200, 400 + 320, 200 + 48);
        let window = plain(area, GREEN);
        let objects = || {
            let of = |kind| unsafe { GetGuiResources(GetCurrentProcess(), kind) };
            (of(GR_GDIOBJECTS), of(GR_USEROBJECTS))
        };
        look(ALL, area, &[]).unwrap();
        let before = objects();
        for _ in 0..200 {
            let scene = behind(ALL, area, &[]).unwrap();
            assert!(scene.pixels.iter().all(|&p| p == GREEN), "{scene:x?}");
        }
        let after = objects();
        // Other tests have windows at the same time, but not one for each look.
        assert!(
            after.0 < before.0 + 100 && after.1 < before.1 + 100,
            "{before:?} {after:?}"
        );
        drop(window);
    }

    /// For the desktop in use: it opens a window of its own there for a moment,
    /// without the keyboard, and pictures nothing outside of it.
    #[test]
    #[ignore = "needs the screen"]
    fn nobody_sees_that_a_window_is_looked_through() {
        let area = rect(400, 300, 400 + 640, 300 + 700);
        let window = program(w!("beneath.test"), WS_EX_TOPMOST, area, RED);
        let first = std::time::Instant::now();
        look(ALL, area, &[]).unwrap();
        println!("first picture after {:?}", first.elapsed());
        let screen = |picture: &Picture| unsafe {
            let from = GetDC(None);
            let (w, h) = (picture.width as i32, picture.height as i32);
            BitBlt(picture.dc, 0, 0, w, h, Some(from), 400, 300, SRCCOPY).unwrap();
            ReleaseDC(None, from);
        };
        let done = std::sync::atomic::AtomicBool::new(false);
        let seen = std::thread::scope(|scope| {
            let watch = scope.spawn(|| {
                let picture = Picture::new((640, 700)).unwrap();
                let (mut taken, mut other) = (0, 0);
                while !done.load(std::sync::atomic::Ordering::Relaxed) {
                    screen(&picture);
                    taken += 1;
                    other += usize::from(picture.pixels().iter().any(|p| p & 0xffffff != RED));
                }
                (taken, other)
            });
            let mut times = Vec::new();
            for _ in 0..60 {
                let start = std::time::Instant::now();
                let scene = behind(ALL, area, &[]).unwrap();
                times.push(start.elapsed());
                assert!(scene.pixels.iter().all(|&p| p == RED), "{scene:x?}");
            }
            done.store(true, std::sync::atomic::Ordering::Relaxed);
            times.sort();
            println!("{:?} in the middle, {:?} at most", times[30], times[59]);
            watch.join().unwrap()
        });
        println!(
            "{} pictures of the screen, {} with another colour",
            seen.0, seen.1
        );
        assert_eq!(seen.1, 0);
        drop(window);
    }

    #[test]
    fn cells_are_the_averages_of_their_pixels_also_at_the_edges() {
        let picture = Picture::new((19, 10)).unwrap();
        let pixels = unsafe { std::slice::from_raw_parts_mut(picture.bits.cast_mut(), 190) };
        for (n, pixel) in pixels.iter_mut().enumerate() {
            let (x, y) = (n % 19, n / 19);
            *pixel = match (x, y) {
                (0..8, 0..8) => 0xffffffff,
                (8..16, 0..8) if (x + y) % 2 == 0 => 0xff00fe,
                (16.., 8..) => 0x102030,
                (18, _) => 0x000300,
                _ => 0,
            };
        }
        let scene = shrink(rect(3, 5, 22, 15), &picture, 1);
        assert_eq!((scene.width, scene.height), (3, 2));
        assert_eq!(scene.pixels, [0xffffff, 0x80007f, 0x000100, 0, 0, 0x102030]);
    }
}
