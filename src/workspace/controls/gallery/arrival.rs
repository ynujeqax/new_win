//! A picture that has just been read comes to its tile softly. The wave of a
//! song grows in the same way, as the only row of its track.
use super::*;
use crate::surface::clock::{self, Clock};
use std::time::{Duration, Instant};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};

const TIME: Duration = Duration::from_millis(180);
const STEP: u32 = WM_APP + 61;
const SUBCLASS: usize = 0x5e;

#[derive(Default)]
struct Coming {
    rows: Vec<(usize, Instant)>,
    clock: Option<Clock>,
}

thread_local! {
    static COMING: RefCell<HashMap<isize, Coming>> = RefCell::default();
}

/// The tile is drawn again and again until the whole picture is there.
pub(in crate::workspace) fn arrive(hwnd: HWND, row: usize) {
    if clock::moves() && unsafe { IsWindowVisible(hwnd) }.as_bool() {
        COMING.with_borrow_mut(|all| {
            let coming = all.entry(hwnd.0 as isize).or_insert_with(|| {
                let _ = unsafe { SetWindowSubclass(hwnd, Some(proc), SUBCLASS, 0) };
                Coming::default()
            });
            if !coming.clock.as_ref().is_some_and(Clock::fresh) {
                // The last clock ends before the next one begins.
                coming.clock = None;
                coming.clock = Clock::new(hwnd, STEP, SUBCLASS);
            }
            coming.rows.retain(|(n, _)| *n != row);
            if coming.clock.is_some() {
                coming.rows.push((row, Instant::now()));
            }
        });
    }
    repaint(hwnd, row);
}

/// How much of the picture is there, from 0 to 1.
pub(in crate::workspace) fn share(hwnd: HWND, row: usize) -> f32 {
    COMING.with_borrow(|all| {
        let coming = all.get(&(hwnd.0 as isize));
        let found = coming.and_then(|c| c.rows.iter().find(|(n, _)| *n == row));
        found.map_or(1.0, |(_, start)| {
            let left = 1.0 - start.elapsed().as_secs_f32() / TIME.as_secs_f32();
            1.0 - left.max(0.0).powi(3)
        })
    })
}

unsafe extern "system" fn proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let late = msg == WM_TIMER && w.0 == SUBCLASS;
    unsafe {
        if msg == STEP || late {
            let rows = COMING.with_borrow_mut(|all| {
                let Some(coming) = all.get_mut(&(hwnd.0 as isize)) else {
                    return Vec::new();
                };
                let rows: Vec<_> = coming.rows.iter().map(|(row, _)| *row).collect();
                let going = |(_, start): &(usize, Instant)| !late && start.elapsed() < TIME;
                coming.rows.retain(going);
                if coming.rows.is_empty() {
                    coming.clock = None;
                    let _ = KillTimer(Some(hwnd), SUBCLASS);
                } else if let Some(clock) = &coming.clock {
                    clock.answer();
                }
                rows
            });
            for row in rows {
                repaint(hwnd, row);
            }
            return LRESULT(0);
        }
        if msg == WM_NCDESTROY {
            COMING.with_borrow_mut(|all| all.remove(&(hwnd.0 as isize)));
            let _ = RemoveWindowSubclass(hwnd, Some(proc), SUBCLASS);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}
