//! Asks a window for a step with every picture of the display, as long as
//! something moves in it.
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::*, Graphics::Dwm::DwmFlush, UI::WindowsAndMessaging::*};
use windows::core::BOOL;

/// Longer than any movement lasts.
const LONGEST: Duration = Duration::from_secs(1);

pub struct Clock {
    shared: Arc<Shared>,
    start: Instant,
}

#[derive(Default)]
struct Shared {
    over: AtomicBool,
    /// The last question has no answer yet.
    asked: AtomicBool,
}

impl Clock {
    /// Posts `step` to the window. Its timer `late` tells that no steps came.
    pub fn new(hwnd: HWND, step: u32, late: usize) -> Option<Self> {
        let longest = LONGEST.as_millis() as u32;
        if unsafe { SetTimer(Some(hwnd), late, longest, None) } == 0 {
            return None;
        }
        let (shared, start) = (Arc::<Shared>::default(), Instant::now());
        let (clock, owner) = (shared.clone(), hwnd.0 as isize);
        let ask = move || {
            while !clock.over.load(Relaxed) && start.elapsed() < LONGEST {
                if unsafe { DwmFlush() }.is_err() {
                    std::thread::sleep(Duration::from_millis(8));
                }
                let owner = Some(HWND(owner as _));
                if !clock.asked.swap(true, Relaxed)
                    && unsafe { PostMessageW(owner, step, WPARAM(0), LPARAM(0)) }.is_err()
                {
                    break;
                }
            }
        };
        if std::thread::Builder::new().spawn(ask).is_err() {
            let _ = unsafe { KillTimer(Some(hwnd), late) };
            return None;
        }
        Some(Self { shared, start })
    }

    /// The step is there, so the next one can come.
    pub fn answer(&self) {
        self.shared.asked.store(false, Relaxed);
    }

    /// Whether it still goes on long enough for another movement.
    pub fn fresh(&self) -> bool {
        self.start.elapsed() < LONGEST / 2
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        self.shared.over.store(true, Relaxed);
    }
}

/// Whether Windows lets things move on the screen. The tests want everything
/// to be there at once.
pub fn moves() -> bool {
    let mut on = BOOL::default();
    let to = Some((&raw mut on).cast());
    let known =
        unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, to, Default::default()) };
    known.is_ok() && on.as_bool() && !cfg!(test)
}
