//! The wheel takes a list to its new place softly. The list is there at once
//! and counts, answers and selects from there. Only a picture of its rows,
//! which lies over them, still moves.
use super::*;
use crate::{
    ink::{Stage, stage},
    surface::clock::{Clock, moves},
};
use std::time::{Duration, Instant};
use windows::{Win32::System::LibraryLoader::GetModuleHandleW, core::w};

const LONG: Duration = Duration::from_millis(120);
const STEP: u32 = WM_APP + 57;
const LATE: usize = 1;
/// The child of a list that shows the pictures.
const PICTURE: i32 = 0x5d;

struct Drift {
    /// None when the rows are in place. The pictures stay for the next turn of
    /// the wheel, until the timer `LATE`.
    clock: Option<Clock>,
    start: Instant,
    /// What the display had before, and what the list has now.
    old: Rc<Stage>,
    new: Rc<Stage>,
    /// The part of the list with its rows.
    area: RECT,
    /// How far the new rows are from their place, below it or above, and how
    /// far they were when it began.
    left: i32,
    way: i32,
    /// The list has painted itself below the picture, so it can look different.
    stale: bool,
}

thread_local! {
    /// By the list. More than one moves only for a moment.
    static DRIFTS: RefCell<HashMap<isize, Drift>> = RefCell::default();
    /// The list is scrolled by the wheel now.
    static WHEEL: Cell<bool> = const { Cell::new(false) };
}

fn after(way: i32, time: Duration) -> i32 {
    let left = 1.0 - (time.as_secs_f32() / LONG.as_secs_f32()).min(1.0);
    (way as f32 * left.powi(3)).round() as i32
}

/// Where the old rows are shown, and from where the new ones: above or below
/// them, with no gap and nothing twice.
fn parts(left: i32, way: i32, high: i32) -> [(i32, i32); 2] {
    if left == 0 {
        [(0, 0), (0, high)]
    } else if way > 0 {
        [(0, left), (left, high)]
    } else {
        [(left - way, high), (0, left - way)]
    }
}

/// How far the first row is beside the left edge and above the upper one.
fn position(list: HWND) -> Option<(i32, i32)> {
    let mut r = RECT::default();
    (send(list, LVM_GETITEMRECT, 0, &raw mut r as isize) != 0).then_some((-r.left, -r.top))
}

fn rows(list: HWND) -> RECT {
    let mut r = RECT::default();
    let _ = unsafe { GetClientRect(list, &mut r) };
    r.right = r.right.min(scroll::width(list));
    if gallery::grid(list).is_none() {
        let mut head = RECT::default();
        let _ = unsafe { GetClientRect(header(list), &mut head) };
        r.top = head.bottom;
    }
    r
}

fn picture(list: HWND) -> Option<HWND> {
    if let Ok(picture) = unsafe { GetDlgItem(Some(list), PICTURE) } {
        return Some(picture);
    }
    unsafe {
        let instance = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).ok();
        let class = w!("new_win.Drift");
        RegisterClassW(&WNDCLASSW {
            hInstance: instance.unwrap_or_default(),
            lpszClassName: class,
            lpfnWndProc: Some(procedure),
            ..Default::default()
        });
        CreateWindowExW(
            WS_EX_NOPARENTNOTIFY,
            class,
            None,
            WS_CHILD | WS_CLIPSIBLINGS,
            0,
            0,
            0,
            0,
            Some(list),
            Some(HMENU(PICTURE as isize as *mut _)),
            instance,
            None,
        )
        .ok()
    }
}

/// Does what the wheel asks for and lets the rows follow.
pub(super) fn wheel(list: HWND, scroll: impl FnOnce() -> LRESULT) -> LRESULT {
    let shown = unsafe { IsWindowVisible(list) }.as_bool() && moves();
    let before = position(list).filter(|_| shown);
    let cover = before.and_then(|before| Some((before, cover(list)?)));
    WHEEL.set(cover.is_some());
    let result = scroll();
    WHEEL.set(false);
    match cover {
        Some(((beside, above), mut drift)) => {
            let (x, y) = position(list).unwrap_or((beside, above));
            let by = y - above;
            if x != beside {
                stop(list);
                return result;
            }
            // The end of the list was there already.
            if by == 0 && drift.left == 0 {
                uncover(list);
                return result;
            }
            let page = drift.area.bottom - drift.area.top;
            drift.left = (drift.left + by).clamp(-page, page);
            drift.way = drift.left;
            begin(list, drift, by);
        }
        None if shown => stop(list),
        None => {}
    }
    result
}

/// What the display has now stays there, moved or not, while the list below
/// goes to its new place.
fn cover(list: HWND) -> Option<Drift> {
    let area = rows(list);
    let window = picture(list)?;
    let before = DRIFTS.with_borrow_mut(|d| d.remove(&(list.0 as isize)));
    let mut drift = match before.filter(|d| d.area == area) {
        Some(before) => before,
        None => Drift {
            old: stage((area.right, area.bottom))?,
            new: stage((area.right, area.bottom))?,
            clock: None,
            start: Instant::now(),
            area,
            left: 0,
            way: 0,
            stale: false,
        },
    };
    let moving = drift.clock.is_some();
    if !drift.clock.as_ref().is_some_and(Clock::fresh) {
        // Its timer goes only together with a picture that is there.
        drift.clock = Some(Clock::new(window, STEP, LATE)?);
    }
    // What waits to be painted is not on any picture yet.
    drift.stale |= unsafe { GetUpdateRect(list, None, false) }.as_bool();
    unsafe {
        let dc = GetDCEx(Some(list), None, DCX_CACHE);
        let old = drift.old.dc();
        let _ = BitBlt(old, 0, 0, area.right, area.bottom, Some(dc), 0, 0, SRCCOPY);
        ReleaseDC(Some(list), dc);
        if !moving {
            let new = drift.new.dc();
            let _ = BitBlt(new, 0, 0, area.right, area.bottom, Some(old), 0, 0, SRCCOPY);
        }
        // Below the bars, which show the new place at once.
        let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOREDRAW;
        let (wide, high) = (area.right - area.left, area.bottom - area.top);
        let (x, y) = (area.left, area.top);
        let _ = SetWindowPos(window, Some(HWND_BOTTOM), x, y, wide, high, flags);
    }
    Some(drift)
}

fn begin(list: HWND, mut drift: Drift, by: i32) {
    if drift.way == 0 {
        return stop(list);
    }
    if drift.stale || !add(list, &drift, by) {
        let whole = (PRF_CLIENT | PRF_ERASEBKGND) as isize;
        send(list, WM_PRINT, drift.new.dc().0 as usize, whole);
    }
    drift.stale = false;
    drift.start = Instant::now();
    DRIFTS.with_borrow_mut(|d| d.insert(list.0 as isize, drift));
    // The rows are painted when the picture goes.
    let _ = unsafe { ValidateRect(Some(list), None) };
    scroll::follow(list, false);
}

/// Moves the picture of a table to the new place and draws only the rows that
/// come into view or changed on the way. False when that needs a whole one.
fn add(list: HWND, drift: &Drift, by: i32) -> bool {
    let (area, dc) = (drift.area, drift.new.dc());
    let row = row_bounds(list, first_row(list)).map_or(0, |r| r.bottom - r.top);
    if gallery::grid(list).is_some() || row <= 0 || by.abs() + row >= area.bottom - area.top {
        return false;
    }
    // A row without room at the lower edge is empty, and it moves too.
    let (mut come, mut edge) = (area, area);
    edge.top = area.bottom - row;
    if by > 0 {
        edge.top -= by;
        come.bottom = area.top;
    } else {
        come.bottom = area.top - by;
    }
    // The row that was under the mouse and the one that is there now.
    let mut changed = RECT::default();
    unsafe {
        let _ = GetUpdateRect(list, Some(&mut changed), false);
        let (wide, high) = (area.right - area.left, area.bottom - area.top);
        let from = Some(dc);
        let _ = BitBlt(
            dc,
            area.left,
            area.top - by,
            wide,
            high,
            from,
            area.left,
            area.top,
            SRCCOPY,
        );
        for part in [come, edge, changed] {
            let saved = SaveDC(dc);
            IntersectClipRect(dc, area.left, area.top, area.right, area.bottom);
            let seen = IntersectClipRect(dc, part.left, part.top, part.right, part.bottom);
            if seen != NULLREGION {
                crate::ink::together(dc, part, || draw_rows(list, dc, part));
            }
            let _ = RestoreDC(dc, saved);
        }
    }
    true
}

fn draw(window: HWND, list: HWND) {
    DRIFTS.with_borrow(|d| {
        let Some(d) = d.get(&(list.0 as isize)) else {
            return;
        };
        let high = d.area.bottom - d.area.top;
        let [old, new] = parts(d.left, d.way, high);
        // The first line of the old rows is `way` above that of the new ones.
        let layers = [(&d.old, old, d.left - d.way), (&d.new, new, d.left)];
        unsafe {
            let dc = GetDC(Some(window));
            for (page, (from, to), first) in layers {
                if to > from {
                    let (wide, y) = (d.area.right - d.area.left, d.area.top + from - first);
                    let page = Some(page.dc());
                    let _ = BitBlt(dc, 0, from, wide, to - from, page, d.area.left, y, SRCCOPY);
                }
            }
            ReleaseDC(Some(window), dc);
        }
    });
}

/// The rows are in place. The display has them already, and the list need not
/// paint them again.
fn arrive(window: HWND, list: HWND) {
    draw(window, list);
    hide(window);
    let stale = DRIFTS.with_borrow_mut(|d| {
        let d = d.get_mut(&(list.0 as isize))?;
        d.clock = None;
        Some(std::mem::take(&mut d.stale))
    });
    if stale != Some(false) {
        let _ = unsafe { InvalidateRect(Some(list), None, false) };
    }
}

/// The list paints itself.
pub(super) fn painted(list: HWND) {
    DRIFTS.with_borrow_mut(|d| {
        if let Some(d) = d.get_mut(&(list.0 as isize)) {
            d.stale = d.clock.is_some();
        }
    });
}

/// The list itself is seen again.
pub(super) fn stop(list: HWND) {
    DRIFTS.with_borrow_mut(|d| d.remove(&(list.0 as isize)));
    if uncover(list) {
        let _ = unsafe { InvalidateRect(Some(list), None, false) };
    }
}

/// The picture goes, and the display keeps what it showed. False without one.
fn uncover(list: HWND) -> bool {
    let Ok(window) = (unsafe { GetDlgItem(Some(list), PICTURE) }) else {
        return false;
    };
    let _ = unsafe { KillTimer(Some(window), LATE) };
    hide(window)
}

/// False when it was hidden already.
fn hide(window: HWND) -> bool {
    let shown = unsafe { GetWindowLongW(window, GWL_STYLE) } as u32 & WS_VISIBLE.0 != 0;
    if shown {
        let still = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW;
        let _ = unsafe { SetWindowPos(window, None, 0, 0, 0, 0, still | SWP_HIDEWINDOW) };
    }
    shown
}

/// Before anything else than the wheel moves the rows.
pub(super) fn begins(list: HWND) {
    if !WHEEL.get() {
        stop(list);
    }
}

/// The wheel moves the rows below a picture of them.
pub(super) fn covered() -> bool {
    WHEEL.get()
}

/// Before another page comes.
pub fn stop_all() {
    let lists: Vec<_> = DRIFTS.with_borrow(|d| d.keys().copied().collect());
    for list in lists {
        stop(HWND(list as _));
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let list = unsafe { GetParent(hwnd) }.unwrap_or_default();
    match msg {
        STEP => {
            let left = DRIFTS.with_borrow_mut(|d| {
                let d = d.get_mut(&(list.0 as isize))?;
                d.clock.as_ref()?.answer();
                let before = std::mem::replace(&mut d.left, after(d.way, d.start.elapsed()));
                (d.left != before).then_some(d.left)
            });
            match left {
                Some(0) => arrive(hwnd, list),
                Some(_) => draw(hwnd, list),
                None => {}
            }
        }
        WM_TIMER => stop(list),
        // The mouse belongs to the list.
        WM_NCHITTEST => return LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => unsafe {
            let _ = ValidateRect(Some(hwnd), None);
            draw(hwnd, list);
        },
        WM_NCDESTROY => {
            DRIFTS.with_borrow_mut(|d| d.remove(&(list.0 as isize)));
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::{Surface, window};

    #[test]
    fn a_moved_picture_with_the_new_rows_is_the_same_as_a_whole_one() {
        let work = || {
            let win = window::Window::isolated(Surface::Manager).unwrap();
            win.list(7, &[("Name", "Назва")], &[]).unwrap();
            win.place(7, 0, 0, 400, 300);
            win.widths(7, &[300]);
            let rows: Vec<_> = (0..200).map(|n| vec![n.to_string()]).collect();
            win.rows(7, Rc::new(rows), Some(2), true);
            win.unhide();
            let list = win.child(7);
            let area = super::rows(list);
            let page = || stage((area.right, area.bottom)).unwrap();
            let print = |page: &Stage| {
                let whole = (PRF_CLIENT | PRF_ERASEBKGND) as isize;
                send(list, WM_PRINT, page.dc().0 as usize, whole);
            };
            let drift = Drift {
                clock: None,
                start: Instant::now(),
                old: page(),
                new: page(),
                area,
                left: 0,
                way: 0,
                stale: false,
            };
            print(&drift.new);
            let row = row_bounds(list, 0).map(|r| r.bottom - r.top).unwrap();
            for (step, hot) in [(3, 5), (3, 8), (-2, 6), (1, 7), (-4, 3), (0, 4)] {
                let _ = unsafe { ValidateRect(Some(list), None) };
                WHEEL.set(true);
                send(list, LVM_SCROLL, 0, (step * row) as isize);
                WHEEL.set(false);
                hot_row(win.handle, Some((7, first_row(list) + hot)));
                assert!(add(list, &drift, step * row));
                let whole = page();
                print(&whole);
                // The bar lies over the picture, and the rim is not seen.
                for y in area.top..area.bottom {
                    for x in area.left + 1..area.right - 10 {
                        let [new, old] =
                            [&drift.new, &whole].map(|p| unsafe { GetPixel(p.dc(), x, y) });
                        assert_eq!(new, old, "{step} rows, {x}, {y}");
                    }
                }
            }
            // More than there is on show.
            assert!(!add(list, &drift, area.bottom));
        };
        std::thread::spawn(move || crate::message::tests::unseen(work))
            .join()
            .unwrap();
    }

    #[test]
    fn rows_only_come_closer_and_leave_no_gap() {
        for way in [300, -300, 35, -35] {
            let steps: Vec<_> = (0..=LONG.as_millis() as u64)
                .map(|n| after(way, Duration::from_millis(n)))
                .collect();
            assert_eq!((steps[0], steps[steps.len() - 1]), (way, 0));
            assert!(steps.is_sorted_by_key(|left| -left * way.signum()));
            for left in steps {
                let mut parts = parts(left, way, 700);
                parts.sort();
                let [(top, middle), (next, bottom)] = parts;
                assert_eq!((top, middle, bottom), (0, next, 700));
            }
        }
        // At the beginning only the old rows are seen, at the end the new ones.
        assert_eq!(parts(300, 300, 700)[0], (0, 300));
        assert_eq!(parts(-300, -300, 700)[0], (0, 700));
        assert_eq!(parts(0, 300, 700)[1], (0, 700));
        assert_eq!(parts(0, -300, 700)[1], (0, 700));
    }
}
