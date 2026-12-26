//! What lies below the bar, for the glass that new_win makes itself.
use super::*;
use crate::surface::glass;
use new_win::native::{beneath, wallpaper::Scene};
use std::cell::Cell;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};

pub(super) const LOOK: usize = 15;
/// A program that has just come to the front still paints itself.
const SETTLED: u32 = 80;
/// While a program is below the bar, its picture may change at any time.
const SOON: Duration = Duration::from_secs(1);
const LATE: Duration = Duration::from_secs(4);
/// The pause is at least so many times longer than taking the picture.
const REST: u32 = 10;

thread_local! {static BAR: Cell<HWND> = Cell::default();}

#[derive(Default)]
pub(super) struct Below {
    /// Since when.
    looking: Option<Instant>,
    /// When to look again at a program that is there.
    next: Option<(Instant, Duration)>,
}

/// The windows come and go without any notice for a bar. Without these hooks
/// the glass follows them only when the bar appears.
pub(super) fn listen(win: &Window) {
    BAR.set(win.handle);
    let own = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    for event in [
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_MOVESIZEEND,
        EVENT_SYSTEM_MINIMIZESTART,
    ] {
        unsafe { SetWinEventHook(event, event, None, Some(moved), 0, 0, own) };
    }
}

unsafe extern "system" fn moved(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    unsafe { SetTimer(Some(BAR.get()), LOOK, SETTLED, None) };
}

/// The bar in its place, also while it moves over the edge.
fn place(win: &Window) -> Option<RECT> {
    let mut now = RECT::default();
    unsafe { GetWindowRect(win.handle, &mut now) }.ok()?;
    let bottom = win.bounds.get().bottom;
    let top = bottom - (now.bottom - now.top);
    Some(RECT { top, bottom, ..now })
}

impl Bar {
    /// Before the bar comes to the screen.
    pub(super) fn look_first(&mut self, win: &Window) {
        if paint::own()
            && let Some(area) = place(win)
        {
            let there = glass::arrive(win.handle, area);
            self.below.next = there.then(|| (Instant::now() + SOON, SOON));
        }
    }

    /// While the bar is on the screen.
    pub(super) fn look(&mut self, win: &Window) {
        if !paint::own()
            || self.below.looking.is_some()
            || self.hidden()
            || self.visibility.covered()
        {
            return;
        }
        let Some(area) = place(win) else { return };
        let (bar, desktop) = (win.handle.0 as usize, glass::desktop());
        let look = move || Reply::Below(beneath::behind(HWND(bar as *mut _), area, &desktop));
        self.below.looking = self.jobs.submit(look).then(Instant::now);
    }

    pub(super) fn look_later(&mut self, win: &Window) {
        if self.below.next.is_some_and(|(at, _)| at <= Instant::now()) {
            self.look(win);
        }
    }

    pub(super) fn looked(&mut self, win: &Window, scene: Option<Scene>) {
        let began = self.below.looking.take();
        // The bar can be away by now. It looks again before it comes back.
        if self.hidden() {
            return;
        }
        let there = scene.is_some();
        let changed = glass::look(win.handle, scene);
        let pause = match self.below.next {
            Some((_, pause)) if !changed => (pause * 2).min(LATE),
            _ => SOON,
        };
        // A busy computer gets fewer pictures.
        let pause = pause.max(began.map_or(Duration::ZERO, |at| at.elapsed() * REST));
        self.below.next = there.then(|| (Instant::now() + pause, pause));
        if changed {
            let all = RDW_INVALIDATE | RDW_ALLCHILDREN;
            let _ = unsafe { RedrawWindow(Some(win.handle), None, None, all) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_takes_the_colour_of_the_program_below_it_and_rests_while_that_stays() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        paint::material(&win);
        if !paint::own() {
            // Windows makes the glass here, or nobody.
            return Ok(());
        }
        let area = place(&win).unwrap();
        let (w, h) = (area.right - area.left, area.bottom - area.top);
        let color = || {
            let image = crate::surface::Surface::new(w, h).unwrap();
            paint::background(win.handle, image.destination());
            image.sample(w / 2, h / 2)
        };
        let below = |color| {
            let cells = |length: i32| (length as usize).div_ceil(8);
            Scene {
                area,
                width: cells(w),
                height: cells(h),
                pixels: vec![color; cells(w) * cells(h)],
            }
        };
        let desktop = color();
        bar.looked(&win, Some(below(0xff0000)));
        let red = color();
        assert!(red >> 16 & 255 > (red & 255) + 20, "{red:x}");
        // Nothing changes there, so the bar looks ever later.
        for pause in [2, 4, 4] {
            bar.looked(&win, Some(below(0xff0000)));
            assert_eq!(bar.below.next.unwrap().1, Duration::from_secs(pause));
        }
        bar.looked(&win, Some(below(0x0000ff)));
        assert_eq!(bar.below.next.unwrap().1, SOON);
        let blue = color();
        assert!(blue & 255 > (blue >> 16 & 255) + 20, "{blue:x}");
        bar.looked(&win, None);
        assert_eq!(color(), desktop);
        assert!(bar.below.next.is_none());
        Ok(())
    }
}
