//! A value of a button that goes to its new place instead of jumping there.
use super::*;
use crate::surface::clock::{self, Clock};
use std::time::{Duration, Instant};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};

const TIME: Duration = Duration::from_millis(120);
const STEP: u32 = WM_APP + 59;
const SUBCLASS: usize = 0x5d;

#[derive(Default)]
struct Way {
    /// Another name on the same button is another thing.
    name: String,
    from: f32,
    to: f32,
    going: Option<(Instant, Clock)>,
}

impl Way {
    fn now(&self) -> f32 {
        let Some((start, _)) = &self.going else {
            return self.to;
        };
        let left = 1.0 - start.elapsed().as_secs_f32() / TIME.as_secs_f32();
        self.to + (self.from - self.to) * left.max(0.0).powi(3)
    }
}

thread_local! {
    static WAYS: RefCell<HashMap<isize, Way>> = RefCell::default();
}

/// Where the value is now. The button is drawn again until it is there.
pub fn value(hwnd: HWND, name: &str, to: f32) -> f32 {
    if hwnd.is_invalid() || !clock::moves() {
        return to;
    }
    WAYS.with_borrow_mut(|all| {
        let way = all.entry(hwnd.0 as isize).or_insert_with(|| {
            let _ = unsafe { SetWindowSubclass(hwnd, Some(proc), SUBCLASS, 0) };
            Way {
                name: name.into(),
                to,
                ..Default::default()
            }
        });
        if way.name != name {
            (way.name, way.to, way.going) = (name.into(), to, None);
        }
        if way.to != to {
            (way.from, way.to) = (way.now(), to);
            // The last clock ends before the next one begins.
            way.going = None;
            let clock = Clock::new(hwnd, STEP, SUBCLASS);
            way.going = clock.map(|clock| (Instant::now(), clock));
        }
        let now = way.now();
        if now == to && way.going.take().is_some() {
            let _ = unsafe { KillTimer(Some(hwnd), SUBCLASS) };
        }
        now
    })
}

/// Where a light stands that goes from one end to the other and back, from 0
/// to 1. It stays in the middle when nothing may move.
pub fn along(since: Duration) -> f32 {
    if !clock::moves() {
        return 0.5;
    }
    (1.0 - (since.as_secs_f32() * std::f32::consts::TAU / 1.6).cos()) / 2.0
}

unsafe extern "system" fn proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let step = msg == STEP || msg == WM_TIMER && w.0 == SUBCLASS;
    if step {
        WAYS.with_borrow(|all| {
            let way = all.get(&(hwnd.0 as isize));
            if let Some((_, clock)) = way.and_then(|way| way.going.as_ref()) {
                clock.answer();
            }
        });
    }
    unsafe {
        if step {
            // Once is enough. Nobody asks a hidden button for its value, so the
            // timer would go on for ever.
            if msg == WM_TIMER {
                let _ = KillTimer(Some(hwnd), SUBCLASS);
            }
            let _ = InvalidateRect(Some(hwnd), None, false);
            return LRESULT(0);
        }
        if msg == WM_NCDESTROY {
            WAYS.with_borrow_mut(|all| all.remove(&(hwnd.0 as isize)));
            let _ = RemoveWindowSubclass(hwnd, Some(proc), SUBCLASS);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}
