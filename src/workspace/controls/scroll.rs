//! The thin scroll bars of the lists and of a text. The native ones still count
//! and answer the keyboard, the wheel and screen readers. The one at the right
//! lies past the visible part of the list, so the columns keep their width when
//! it comes and goes. The lower one never gets a place, see `across`.
use super::*;
use windows::{
    Win32::{
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::GetSystemMetricsForDpi,
            Input::KeyboardAndMouse::{
                ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
            },
        },
    },
    core::w,
};

/// The children of a list that draw the bars at the right and below.
const BAR: i32 = 0x5b;
const LOWER: i32 = 0x5c;
/// What the mouse can take. The bar inside it is thinner.
const WIDTH: i32 = 8;
const THIN: i32 = 3;
/// From both ends of the track, and the shortest bar.
const MARGIN: i32 = 4;
const SHORTEST: i32 = 28;
/// A held button goes on by pages, first after the longer pause.
const PAUSE: u32 = 300;
const REPEAT: u32 = 60;

#[derive(Clone, Copy, Default, PartialEq)]
struct Thumb {
    top: i32,
    height: i32,
}

/// What the native bar counts and the track that shows it.
#[derive(Clone, Copy)]
struct Track {
    position: i32,
    /// The last position.
    end: i32,
    room: i32,
    thumb: Thumb,
}

thread_local! {
    static SHOWN: RefCell<HashMap<isize, Thumb>> = RefCell::default();
    /// The bar under the mouse.
    static HOT: Cell<isize> = const { Cell::new(0) };
    /// From the top of the bar to the mouse that drags it.
    static GRAB: Cell<Option<i32>> = const { Cell::new(None) };
    static PAGING: Cell<Option<bool>> = const { Cell::new(None) };
    /// A list moves its rows and draws nothing.
    static STILL: Cell<bool> = const { Cell::new(false) };
}

impl Track {
    fn new(count: i32, page: i32, position: i32, height: i32, dpi: u32) -> Option<Self> {
        let margin = pixels(MARGIN, dpi);
        let track = height - 2 * margin;
        let end = count - page;
        if end <= 0 || page <= 0 || track < pixels(SHORTEST, dpi) {
            return None;
        }
        let share = i64::from(track) * i64::from(page) / i64::from(count);
        let height = (share as i32).max(pixels(SHORTEST, dpi));
        let room = (track - height).max(1);
        let position = position.clamp(0, end);
        let top = i64::from(room) * i64::from(position) / i64::from(end);
        let top = margin + top as i32;
        Some(Self {
            position,
            end,
            room,
            thumb: Thumb { top, height },
        })
    }

    fn read(list: HWND, height: i32, lower: bool) -> Option<Self> {
        let mut info = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            ..Default::default()
        };
        let native = if lower { SB_HORZ } else { SB_VERT };
        unsafe { GetScrollInfo(list, native, &mut info).ok()? };
        // A text field counts one pixel as visible until it has its lines. For
        // a short text it only turns its bar off and leaves the old numbers.
        if reader::is(list) {
            let mut native = SCROLLBARINFO {
                cbSize: size_of::<SCROLLBARINFO>() as u32,
                ..Default::default()
            };
            let known = unsafe { GetScrollBarInfo(list, OBJID_VSCROLL, &mut native) }.is_ok();
            let off = known && native.rgstate[0] & STATE_SYSTEM_UNAVAILABLE.0 != 0;
            if off || info.nPage == 1 {
                return None;
            }
        }
        let dpi = STATE.with_borrow(|s| s.dpi);
        let count = info.nMax - info.nMin + 1;
        Self::new(count, info.nPage as i32, info.nPos - info.nMin, height, dpi)
    }

    /// Of a bar that is on show.
    fn of(bar: HWND, list: HWND) -> Option<Self> {
        let (width, height) = size(bar);
        let lower = lower(bar);
        Self::read(list, if lower { width } else { height }, lower)
    }

    /// The position where the top of the bar would be at this place.
    fn at(&self, top: i32, dpi: u32) -> i32 {
        let top = i64::from((top - pixels(MARGIN, dpi)).clamp(0, self.room));
        ((top * i64::from(self.end) + i64::from(self.room) / 2) / i64::from(self.room)) as i32
    }
}

fn bar(list: HWND) -> Option<HWND> {
    unsafe { GetDlgItem(Some(list), BAR) }.ok()
}

fn lower(bar: HWND) -> bool {
    unsafe { GetDlgCtrlID(bar) == LOWER }
}

fn size(hwnd: HWND) -> (i32, i32) {
    let mut r = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut r) };
    (r.right, r.bottom)
}

/// Without the child the list keeps its native bar.
pub(super) fn attach(list: HWND) {
    unsafe {
        let instance = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).ok();
        let class = w!("new_win.Scroll");
        RegisterClassW(&WNDCLASSW {
            hInstance: instance.unwrap_or_default(),
            lpszClassName: class,
            lpfnWndProc: Some(procedure),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        });
        // The list moves its picture when it scrolls, but not the bar on it.
        let style = GetWindowLongPtrW(list, GWL_STYLE);
        SetWindowLongPtrW(list, GWL_STYLE, style | WS_CLIPCHILDREN.0 as isize);
        for id in [BAR, LOWER] {
            // A text breaks its lines.
            if id == LOWER && reader::is(list) {
                continue;
            }
            let _ = CreateWindowExW(
                WS_EX_NOPARENTNOTIFY,
                class,
                None,
                WS_CHILD,
                0,
                0,
                0,
                0,
                Some(list),
                Some(HMENU(id as isize as *mut _)),
                instance,
                None,
            );
        }
    }
}

/// Before a list divides its place. Without the style Windows leaves no room
/// for the lower bar and does not draw it, but goes on counting.
pub(super) fn across(list: HWND) {
    if native(list) {
        return;
    }
    unsafe {
        let style = GetWindowLongPtrW(list, GWL_STYLE);
        if style & WS_HSCROLL.0 as isize != 0 {
            SetWindowLongPtrW(list, GWL_STYLE, style & !(WS_HSCROLL.0 as isize));
        }
    }
}

/// High contrast has the bar of Windows in the colours of Windows.
pub(super) fn native(list: HWND) -> bool {
    high_contrast() || bar(list).is_none()
}

/// How far a list goes past its visible part, for its native bar.
pub(super) fn hidden(list: HWND) -> i32 {
    if native(list) {
        return 0;
    }
    unsafe { GetSystemMetricsForDpi(SM_CXVSCROLL, crate::theme::dpi(list)) }
}

/// A table is as wide as its pane, and the lines at the sides of the pane go
/// on past it.
fn rim(list: HWND) -> i32 {
    if native(list) || reader::is(list) || gallery::grid(list).is_some() {
        return 0;
    }
    pixels(1, crate::theme::dpi(list))
}

/// The visible width, which stays the same with the native bar and without it.
pub(super) fn width(list: HWND) -> i32 {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(list, &mut r) };
    (r.right - r.left - hidden(list)).max(0)
}

/// Every new size gets a place for the native bar, and only the part before it
/// shows. The shape comes first, or the bar would leave its picture there.
pub(super) fn widen(list: HWND, place: &mut WINDOWPOS) {
    if place.flags.contains(SWP_NOSIZE) || place.cx <= 0 {
        return;
    }
    let (extra, rim) = (hidden(list), rim(list));
    unsafe {
        let shape = (extra > 0).then(|| CreateRectRgn(rim, 0, place.cx - rim, place.cy));
        // Windows owns the region after that.
        if SetWindowRgn(list, shape, true) == 0
            && let Some(shape) = shape
        {
            let _ = DeleteObject(shape.into());
        }
    }
    place.cx += extra;
}

/// A picture of the window does not know the shape of the list, and Windows
/// draws the native bars past any clip. So the list is drawn aside.
pub(super) fn print(list: HWND, dc: HDC, draw: impl FnOnce(HDC) -> LRESULT) -> LRESULT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(list, &mut r);
        let (whole, high) = (r.right - r.left, r.bottom - r.top);
        let aside = CreateCompatibleDC(Some(dc));
        let bitmap = CreateCompatibleBitmap(dc, whole.max(1), high.max(1));
        let old = SelectObject(aside, bitmap.into());
        let result = draw(if old.is_invalid() { dc } else { aside });
        if !old.is_invalid() {
            let rim = rim(list);
            let wide = width(list) - 2 * rim;
            let _ = BitBlt(dc, rim, 0, wide, high, Some(aside), rim, 0, SRCCOPY);
            SelectObject(aside, old);
        }
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(aside);
        result
    }
}

/// Keeps what `draw` puts on a page to the visible part of the list, and adds
/// the bars to it when it has drawn the rest.
pub(super) fn within(list: HWND, dc: HDC, draw: impl FnOnce() -> bool) -> bool {
    let rim = rim(list);
    unsafe {
        let saved = SaveDC(dc);
        IntersectClipRect(dc, rim, 0, width(list) - rim, size(list).1);
        let drawn = draw();
        let lower = GetDlgItem(Some(list), LOWER).ok();
        for bar in bar(list).into_iter().chain(lower) {
            if drawn && IsWindowVisible(bar).as_bool() {
                let mut at = [POINT::default()];
                MapWindowPoints(Some(bar), Some(list), &mut at);
                let inner = SaveDC(dc);
                let _ = OffsetViewportOrgEx(dc, at[0].x, at[0].y, None);
                paint(bar, dc);
                let _ = RestoreDC(dc, inner);
            }
        }
        let _ = RestoreDC(dc, saved);
        drawn
    }
}

/// The frame of a chosen row is whole beside the bar.
fn aside(list: HWND, wide: i32) -> i32 {
    let id = unsafe { GetDlgCtrlID(list) } as u16;
    let inset = STATE.with_borrow(|s| s.grids.get(&id).map(|g| pixels(g.inset, s.dpi)));
    inset.map_or(wide - rim(list), |inset| wide.min(inset))
}

/// Puts the bars where the list is now. A picture of the list is made before
/// its page is on the display, so for one the bars are not painted at once.
pub(super) fn follow(list: HWND, picture: bool) {
    let (width, height) = (width(list), size(list).1);
    let wide = pixels(WIDTH, STATE.with_borrow(|s| s.dpi));
    let table = !reader::is(list) && gallery::grid(list).is_none();
    let top = if table { size(header(list)).1 } else { 0 };
    if let Some(bar) = bar(list) {
        let wide = if table { aside(list, wide) } else { wide };
        let place = (width - wide, top, wide, height - top);
        show(list, bar, place, true, picture);
    }
    if let Ok(bar) = unsafe { GetDlgItem(Some(list), LOWER) } {
        // The corner belongs to the other bar.
        let place = (0, height - wide, width - wide, wide);
        show(list, bar, place, table, picture);
    }
}

fn show(list: HWND, bar: HWND, place: (i32, i32, i32, i32), wanted: bool, picture: bool) {
    let (left, top, wide, high) = place;
    let lower = lower(bar);
    let track = (wanted && !high_contrast())
        .then(|| Track::read(list, if lower { wide } else { high }, lower))
        .flatten();
    let old = SHOWN.with_borrow_mut(|s| match &track {
        Some(track) => s.insert(bar.0 as isize, track.thumb),
        None => s.remove(&(bar.0 as isize)),
    });
    // The display still has the old page, and the next one comes as a whole.
    let ahead = crate::workspace::window::ahead();
    let quiet = SWP_NOACTIVATE
        | if ahead {
            SWP_NOREDRAW
        } else {
            Default::default()
        };
    let Some(track) = track else {
        if old.is_some() {
            let flags = quiet | SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER;
            let _ = unsafe { SetWindowPos(bar, None, 0, 0, 0, 0, flags) };
        }
        return;
    };
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(bar, &mut r);
        let mut at = POINT {
            x: r.left,
            y: r.top,
        };
        let _ = ScreenToClient(list, &mut at);
        let now = (at.x, at.y, r.right - r.left, r.bottom - r.top);
        if old.is_none() || now != place {
            let flags = quiet | SWP_SHOWWINDOW | SWP_NOCOPYBITS;
            let _ = SetWindowPos(bar, Some(HWND_TOP), left, top, wide, high, flags);
        } else if old == Some(track.thumb) {
            return;
        }
        if ahead {
            return;
        }
        let _ = InvalidateRect(Some(bar), None, false);
        if !picture {
            let _ = UpdateWindow(bar);
        }
    }
}

/// The list would move its pixels and draw only what comes into view. A row
/// without room at the lower edge is left empty, so it would stay torn.
pub(super) fn begins(list: HWND) {
    // The message would show a hidden list.
    if unsafe { IsWindowVisible(list) }.as_bool() {
        STILL.set(true);
        // The list itself moves the pixels in spite of the message.
        unsafe { DefWindowProcW(list, WM_SETREDRAW, WPARAM(0), LPARAM(0)) };
    }
}

/// After a key the list has moved its pixels without a word. A whole row can
/// have got to the lower edge, and the one left empty there can be whole now.
pub(super) fn torn(list: HWND, before: usize) {
    if gallery::grid(list).is_some() {
        return;
    }
    let page = send(list, LVM_GETCOUNTPERPAGE, 0, 0).max(0) as usize;
    for first in [before, first_row(list)] {
        if let Some(r) = row_bounds(list, first + page) {
            let _ = unsafe { InvalidateRect(Some(list), Some(&r), false) };
        }
    }
}

/// The mouse stays, so another row is under it. Windows would tell that a few
/// frames later.
fn stay_under_mouse(list: HWND) {
    let id = unsafe { GetDlgCtrlID(list) } as u16;
    if STATE.with_borrow(|s| s.hot.is_some_and(|hot| hot.0 == id))
        && let Ok(owner) = unsafe { GetParent(list) }
    {
        hot_row(owner, row_at_cursor(list).map(|row| (id, row)));
    }
}

pub(super) fn ends(list: HWND, aside: bool) {
    if STILL.take() {
        unsafe { DefWindowProcW(list, WM_SETREDRAW, WPARAM(1), LPARAM(0)) };
        if !drift::covered() {
            let _ = unsafe { InvalidateRect(Some(list), None, false) };
        }
        // It moved with the columns and took its old picture along.
        if aside {
            repaint_header(list);
        }
    }
    // A list that draws nothing counts as hidden and has no row there.
    stay_under_mouse(list);
}

fn scroll(list: HWND, by: i32, lower: bool) {
    if by == 0 {
        return;
    }
    if lower {
        send(list, LVM_SCROLL, by as usize, 0);
        let _ = unsafe { UpdateWindow(list) };
        return;
    }
    if reader::is(list) {
        reader::scroll_by(list, by);
        return;
    }
    // A table counts rows, a gallery counts pixels.
    let step = if gallery::grid(list).is_some() {
        1
    } else {
        row_bounds(list, first_row(list)).map_or(1, |r| r.bottom - r.top)
    };
    send(list, LVM_SCROLL, 0, by as isize * step as isize);
    let _ = unsafe { UpdateWindow(list) };
}

/// One page towards the mouse. False when the bar is already there.
fn page(hwnd: HWND, list: HWND, y: i32) -> bool {
    let Some(track) = Track::of(hwnd, list) else {
        return false;
    };
    let Thumb { top, height } = track.thumb;
    let down = y >= top + height;
    if !down && y >= top || PAGING.get().is_some_and(|before| before != down) {
        return false;
    }
    PAGING.set(Some(down));
    // The codes are the same for the lower bar.
    let code = if down { SB_PAGEDOWN } else { SB_PAGEUP };
    let message = if lower(hwnd) { WM_HSCROLL } else { WM_VSCROLL };
    let go = || LRESULT(send(list, message, code.0 as usize, 0));
    if lower(hwnd) || reader::is(list) {
        go();
    } else {
        drift::wheel(list, go);
    }
    let _ = unsafe { UpdateWindow(list) };
    true
}

fn paint(hwnd: HWND, dc: HDC) {
    let Some(thumb) = SHOWN.with_borrow(|s| s.get(&(hwnd.0 as isize)).copied()) else {
        return;
    };
    let (right, bottom) = size(hwnd);
    let list = unsafe { GetParent(hwnd) }.unwrap_or_default();
    let id = unsafe { GetDlgCtrlID(list) } as u16;
    let lit = GRAB.get().is_some() || HOT.get() == hwnd.0 as isize;
    STATE.with_borrow(|s| {
        let Some(t) = &s.theme else { return };
        let area = RECT {
            right,
            bottom,
            ..Default::default()
        };
        let wide = pixels(if lit { THIN + 2 } else { THIN }, s.dpi);
        let lower = lower(hwnd);
        let side = if lower { bottom } else { right };
        let end = side - pixels(if lit { 1 } else { 2 }, s.dpi);
        let (from, to) = (thumb.top, thumb.top + thumb.height);
        let r = if lower {
            RECT {
                left: from,
                top: end - wide,
                right: to,
                bottom: end,
            }
        } else {
            RECT {
                left: end - wide,
                top: from,
                right: end,
                bottom: to,
            }
        };
        let color = if lit {
            0xffffff66
        } else {
            crate::theme::shade::THUMB
        };
        let below = reader::ground(list, t).unwrap_or_else(|| ground(s.cards.contains(&id)));
        crate::ink::together(dc, area, || {
            crate::ink::rounded(dc, area, 0, below);
            crate::ink::rounded(dc, r, wide, t.edge(color));
        });
    });
}

fn repaint(hwnd: HWND) {
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // Along the bar.
    let y = i32::from(if lower(hwnd) { l.0 } else { l.0 >> 16 } as i16);
    let list = unsafe { GetParent(hwnd) }.unwrap_or_default();
    match msg {
        WM_PAINT => unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            if !dc.is_invalid() {
                paint(hwnd, dc);
            }
            let _ = EndPaint(hwnd, &ps);
        },
        WM_PRINTCLIENT => paint(hwnd, HDC(w.0 as *mut _)),
        WM_ERASEBKGND => return LRESULT(1),
        // A screen reader asks, and Windows answers with the text of the bar.
        WM_GETOBJECT => unsafe {
            let name = match (STATE.with_borrow(|s| s.uk), lower(hwnd)) {
                (false, false) => w!("Scroll bar"),
                (false, true) => w!("Horizontal scroll bar"),
                (true, false) => w!("Смуга прокручування"),
                (true, true) => w!("Горизонтальна смуга прокручування"),
            };
            let _ = SetWindowTextW(hwnd, name);
            return DefWindowProcW(hwnd, msg, w, l);
        },
        // The menu of the folder must not open here.
        WM_RBUTTONUP | WM_CONTEXTMENU => {}
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let Some(track) = Track::of(hwnd, list) else {
                return LRESULT(0);
            };
            let Thumb { top, height } = track.thumb;
            unsafe { SetCapture(hwnd) };
            if (top..top + height).contains(&y) {
                GRAB.set(Some(y - top));
                repaint(hwnd);
            } else {
                PAGING.set(None);
                page(hwnd, list, y);
                unsafe { SetTimer(Some(hwnd), 1, PAUSE, None) };
            }
        }
        WM_MOUSEMOVE => {
            if HOT.replace(hwnd.0 as isize) != hwnd.0 as isize {
                let mut leave = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = unsafe { TrackMouseEvent(&mut leave) };
                repaint(hwnd);
            }
            if let Some(grab) = GRAB.get()
                && let Some(track) = Track::of(hwnd, list)
            {
                let dpi = STATE.with_borrow(|s| s.dpi);
                scroll(list, track.at(y - grab, dpi) - track.position, lower(hwnd));
            }
        }
        WM_TIMER => {
            let mut at = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut at);
                let _ = ScreenToClient(hwnd, &mut at);
                SetTimer(Some(hwnd), 1, REPEAT, None);
            }
            page(hwnd, list, if lower(hwnd) { at.x } else { at.y });
        }
        WM_LBUTTONUP => {
            let _ = unsafe { ReleaseCapture() };
        }
        WM_CAPTURECHANGED => {
            GRAB.set(None);
            PAGING.set(None);
            let _ = unsafe { KillTimer(Some(hwnd), 1) };
            repaint(hwnd);
        }
        WM_MOUSELEAVE => {
            HOT.set(0);
            repaint(hwnd);
        }
        WM_NCDESTROY => {
            SHOWN.with_borrow_mut(|s| s.remove(&(hwnd.0 as isize)));
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::{Surface, window};
    use new_win::start::settings::Language;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetDoubleClickTime, VK_END, VK_HOME, VK_NEXT,
    };

    #[test]
    fn the_bar_shows_the_place_in_a_list_of_any_length() {
        let track = |count, page, position| Track::new(count, page, position, 705, 96);
        // Everything fits.
        assert!(track(20, 20, 0).is_none());
        let half = track(40, 20, 0).unwrap();
        assert_eq!((half.thumb.top, half.thumb.height), (4, 348));
        for count in [40, 700, 50_000, 5_000_000] {
            let end = count - 20;
            let last = track(count, 20, end).unwrap();
            assert_eq!(last.thumb.top + last.thumb.height, 701);
            assert!(last.thumb.height >= SHORTEST);
            // Both ends can be reached, and nothing after them.
            assert_eq!((last.at(-50, 96), last.at(4, 96)), (0, 0));
            assert_eq!(
                (last.at(9_000, 96), last.at(last.thumb.top, 96)),
                (end, end)
            );
        }
        // No place for a bar.
        assert!(Track::new(100, 1, 0, 30, 96).is_none());
    }

    #[test]
    fn a_screen_reader_gets_the_name_of_the_bar_in_both_languages() {
        let win = window::Window::isolated(Surface::Files).unwrap();
        win.list(7, &[("Name", "Назва")], &[]).unwrap();
        let spoken = |bar| {
            let bar = unsafe { GetDlgItem(Some(win.child(7)), bar) }.unwrap();
            window::Window::test_spoken_by(bar).unwrap()[0].clone()
        };
        win.test_language(Language::Ukrainian);
        assert_eq!(spoken(BAR), "Смуга прокручування");
        assert_eq!(spoken(LOWER), "Горизонтальна смуга прокручування");
        win.test_language(Language::English);
        assert_eq!(spoken(BAR), "Scroll bar");
        assert_eq!(spoken(LOWER), "Horizontal scroll bar");
    }

    #[test]
    fn a_list_scrolled_after_a_click_does_not_go_back_to_the_row() {
        let work = || {
            let win = window::Window::isolated(Surface::Manager).unwrap();
            win.list(7, &[("Name", "Назва")], &[]).unwrap();
            win.place(7, 0, 0, 400, 300);
            win.widths(7, &[300]);
            let rows: Vec<_> = (0..200).map(|n| vec![n.to_string()]).collect();
            win.rows(7, std::rc::Rc::new(rows), Some(0), true);
            win.unhide();
            let list = win.child(7);
            let click = |row| {
                let r = row_bounds(list, row).unwrap();
                let at = LPARAM(((r.top + 3) << 16 | 60) as isize);
                let _ = unsafe { PostMessageW(Some(list), WM_LBUTTONUP, WPARAM(0), at) };
                send(list, WM_LBUTTONDOWN, 1, at.0);
                assert_eq!(selected(list), Some(row));
            };
            let wait = || {
                let time = u64::from(unsafe { GetDoubleClickTime() }) + 200;
                let end = std::time::Instant::now() + std::time::Duration::from_millis(time);
                let mut msg = MSG::default();
                while std::time::Instant::now() < end {
                    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                        unsafe { DispatchMessageW(&msg) };
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            };
            click(3);
            send(list, WM_MOUSEWHEEL, (-1200i32 << 16) as usize, 0);
            let top = first_row(list);
            assert!(top > 3);
            wait();
            assert_eq!(first_row(list), top);
            // A row that is cut by the lower edge still comes up as a whole.
            let cut = (top..)
                .find(|&row| row_bounds(list, row).unwrap().bottom > size(list).1)
                .unwrap();
            assert!(row_visible(list, cut));
            click(cut);
            wait();
            assert!(row_bounds(list, cut).unwrap().bottom <= size(list).1);
            // Unless the wheel left it there.
            click(cut - 1);
            send(list, WM_MOUSEWHEEL, (120i32 << 16) as usize, 0);
            let top = first_row(list);
            wait();
            assert_eq!(first_row(list), top);
        };
        // Windows brings back only a list that can be seen.
        std::thread::spawn(move || crate::message::tests::unseen(work))
            .join()
            .unwrap();
    }

    #[test]
    fn a_row_that_a_key_moves_to_the_lower_edge_is_left_empty() {
        let work = || {
            let win = window::Window::isolated(Surface::Manager).unwrap();
            win.list(7, &[("Name", "Назва")], &[]).unwrap();
            win.place(7, 0, 0, 400, 300);
            win.widths(7, &[300]);
            let rows: Vec<_> = (0..200).map(|n| vec![n.to_string()]).collect();
            win.rows(7, std::rc::Rc::new(rows), Some(0), true);
            win.unhide();
            let list = win.child(7);
            send(list, LVM_ENSUREVISIBLE, 100, 0);
            for row in [60, 59, 58, 0] {
                let _ = unsafe { UpdateWindow(list) };
                send(list, LVM_ENSUREVISIBLE, row, 0);
                assert_eq!(first_row(list), row);
                let last = row + send(list, LVM_GETCOUNTPERPAGE, 0, 0) as usize;
                let cut = row_bounds(list, last).unwrap();
                assert!(cut.top < size(list).1 && cut.bottom > size(list).1);
                // It is drawn again, although its pixels were there.
                let mut waits = RECT::default();
                let _ = unsafe { GetUpdateRect(list, Some(&mut waits), false) };
                assert_eq!(waits.bottom, size(list).1, "{row}");
            }
        };
        std::thread::spawn(move || crate::message::tests::unseen(work))
            .join()
            .unwrap();
    }

    #[test]
    fn the_row_left_empty_at_the_lower_edge_is_drawn_when_a_key_makes_it_whole() {
        let work = || {
            let win = window::Window::isolated(Surface::Manager).unwrap();
            win.list(7, &[("Name", "Назва")], &[]).unwrap();
            win.place(7, 0, 0, 400, 300);
            win.widths(7, &[300]);
            let rows: Vec<_> = (0..200).map(|n| vec![n.to_string()]).collect();
            win.rows(7, std::rc::Rc::new(rows), Some(0), true);
            win.unhide();
            let list = win.child(7);
            for by in [1, 3, 5] {
                let _ = unsafe { UpdateWindow(list) };
                let first = first_row(list);
                let cut = first + send(list, LVM_GETCOUNTPERPAGE, 0, 0) as usize;
                send(list, LVM_ENSUREVISIBLE, cut + by - 1, 0);
                assert_eq!(first_row(list), first + by);
                let whole = row_bounds(list, cut).unwrap();
                let mut waits = RECT::default();
                let _ = unsafe { GetUpdateRect(list, Some(&mut waits), false) };
                assert!(waits.top <= whole.top, "{by}: {} {}", waits.top, whole.top);
            }
        };
        std::thread::spawn(move || crate::message::tests::unseen(work))
            .join()
            .unwrap();
    }

    #[test]
    fn the_header_is_drawn_again_when_a_table_gets_or_loses_its_row() {
        let work = || {
            let win = window::Window::isolated(Surface::Manager).unwrap();
            win.list(7, &[("Name", "Назва")], &[]).unwrap();
            win.place(7, 0, 0, 400, 300);
            win.widths(7, &[300]);
            win.unhide();
            let head = header(win.child(7));
            let show = |row| {
                let rows: Vec<_> = (0..9).map(|n| vec![n.to_string()]).collect();
                win.rows(7, std::rc::Rc::new(rows), row, false);
            };
            show(None);
            for (row, waits) in [
                (None, false),
                (Some(0), true),
                (Some(1), false),
                (None, true),
            ] {
                let _ = unsafe { UpdateWindow(win.child(7)) };
                let _ = unsafe { UpdateWindow(head) };
                show(row);
                let drawn = unsafe { GetUpdateRect(head, None, false) }.as_bool();
                assert_eq!(drawn, waits, "{row:?}");
            }
        };
        std::thread::spawn(move || crate::message::tests::unseen(work))
            .join()
            .unwrap();
    }

    #[test]
    fn the_bar_begins_where_the_rows_end() -> windows::core::Result<()> {
        let win = window::Window::isolated(Surface::Manager)?;
        win.list(7, &[("Name", "Назва")], &[])?;
        win.place(7, 0, 0, 400, 300);
        let list = win.child(7);
        let left = || {
            let rows: Vec<_> = (0..200).map(|n| vec![n.to_string()]).collect();
            win.rows(7, std::rc::Rc::new(rows), Some(0), true);
            follow(list, false);
            let mut at = [POINT::default()];
            unsafe { MapWindowPoints(Some(bar(list).unwrap()), Some(list), &mut at) };
            width(list) - at[0].x
        };
        // The columns of a plain table go one pixel past it.
        assert_eq!(left(), 7);
        for (inset, wide) in [(6, 6), (7, 7), (16, 8)] {
            let grid = Grid {
                row: 40,
                inset,
                ..Default::default()
            };
            STATE.with_borrow_mut(|s| s.grids.insert(7, grid));
            assert_eq!(left(), wide);
        }
        Ok(())
    }

    #[test]
    fn a_key_moves_the_bar_together_with_the_rows() -> windows::core::Result<()> {
        let win = window::Window::isolated(Surface::Manager)?;
        win.list(7, &[("Name", "Назва")], &[])?;
        win.place(7, 0, 0, 400, 300);
        let rows: Vec<_> = (0..200).map(|n| vec![n.to_string()]).collect();
        win.rows(7, std::rc::Rc::new(rows), Some(0), true);
        let list = win.child(7);
        follow(list, false);
        let bar = bar(list).unwrap();
        let shown = || SHOWN.with_borrow(|s| s[&(bar.0 as isize)]);
        let start = shown();
        for (key, moved) in [(VK_END, true), (VK_HOME, false), (VK_NEXT, true)] {
            for _ in 0..2 {
                send(list, WM_KEYDOWN, key.0 as usize, 0);
            }
            assert_eq!(first_row(list) > 0, moved);
            assert_eq!(shown() != start, moved, "{key:?}");
            assert!(Track::of(bar, list).is_some_and(|t| t.thumb == shown()));
        }
        Ok(())
    }
}
