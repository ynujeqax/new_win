//! Moves the curves of the last minute without steps. A new reading stands just
//! outside of the right edge at first and comes in until the next one is there.
//! So the line is late by one reading, but it shows only what was measured.
use super::*;
use crate::workspace::controls;

pub(super) const TIMER: usize = 0x4e57_0102;
/// No more often than this, in milliseconds.
const FRAME: u32 = 16;
/// Seconds on the time axis.
const MINUTE: f32 = 60.0;
/// A longer step is a pause, after which nothing slides in.
const PAUSE: Duration = Duration::from_secs(7);

#[derive(Default)]
pub(super) struct Glide {
    /// How far the curves are still to go, as a part of the time axis.
    late: Rc<Cell<f32>>,
    /// The same when they started, when that was and how long they take.
    from: Cell<Option<(f32, Instant, Duration)>>,
}

impl Glide {
    pub(super) fn late(&self) -> Rc<Cell<f32>> {
        self.late.clone()
    }

    pub(super) fn now(&self) -> f32 {
        self.late.get()
    }

    fn stop(&self) {
        self.late.set(0.0);
        self.from.set(None);
    }

    /// A reading has come so long after the last one.
    fn start(&self, step: Duration, now: Instant) {
        self.tick(now);
        let part = step.as_secs_f32() / MINUTE;
        // A reading that comes early finds the curves on their way.
        let late = part + self.late.get().min(part / 2.0);
        self.late.set(late);
        self.from.set(Some((late, now, step)));
    }

    /// The time that the curves need for such a part of the axis.
    fn time(&self, part: f32) -> Option<Duration> {
        let (late, _, long) = self.from.get()?;
        let time = long.as_secs_f32() * part / late;
        Duration::try_from_secs_f32(time).ok()
    }

    /// Whether there is still something to move.
    fn tick(&self, now: Instant) -> bool {
        let Some((late, start, long)) = self.from.get() else {
            return false;
        };
        let done = now.saturating_duration_since(start).as_secs_f32() / long.as_secs_f32();
        self.late.set((late * (1.0 - done)).max(0.0));
        done < 1.0
    }
}

impl Manager {
    /// The charts of the last minute on the open page.
    fn gliding(&self, win: &Window) -> Vec<u16> {
        let ids: Vec<u16> = match self.sections.shown {
            Some(Section::Performance) if self.timeline.period.is_none() => {
                performance::blocks().collect()
            }
            Some(section) if band::resource(section).is_some() => vec![performance::FIRST],
            _ => Vec::new(),
        };
        let shown = ids.into_iter().filter(|&id| win.placed(id).is_some());
        shown.collect()
    }

    /// The curves have a new end. It comes in during the time that the next
    /// reading takes.
    pub(super) fn start_glide(&self, win: &Window, step: Option<Duration>) {
        let board = &self.performance.board;
        if board.pinned() {
            return;
        }
        let charts = self.gliding(win);
        let wide = charts.iter().filter_map(|&id| win.placed(id));
        let wide = wide.map(|r| win.px(r[2])).max().unwrap_or(0);
        let step = step.filter(|step| !step.is_zero() && *step <= PAUSE);
        match step.filter(|_| wide > 0 && !sight::unseen(win) && win.animations()) {
            Some(step) => {
                board.glide.start(step, Instant::now());
                // The charts have their pictures only after the first drawing.
                win.timer(TIMER, FRAME);
            }
            None => {
                board.glide.stop();
                win.stop_timer(TIMER);
            }
        }
    }

    pub(super) fn glide(&self, win: &Window) {
        let board = &self.performance.board;
        let charts = self.gliding(win);
        // A pinned point keeps the curves where they are.
        if board.pinned() || charts.is_empty() || sight::unseen(win) {
            return win.stop_timer(TIMER);
        }
        let before = board.glide.now();
        let on = board.glide.tick(Instant::now());
        // The point stays under the mouse while the curve goes on below it.
        if board.under_mouse() {
            board.mark(win);
            self.follow_side(win);
        }
        let steps = charts
            .into_iter()
            .filter_map(|id| controls::glide(id, win.child(id), before));
        // Nothing wakes up before a curve gets to another pixel.
        let next = steps.reduce(f32::min).filter(|_| on);
        match next.and_then(|part| board.glide.time(part)) {
            Some(pause) => win.timer(TIMER, (pause.as_millis() as u32 + 1).max(FRAME)),
            None => win.stop_timer(TIMER),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_curve_arrives_when_the_next_reading_comes() {
        let glide = Glide::default();
        let (start, second) = (Instant::now(), Duration::from_secs(1));
        let near = |late: f32| assert!((glide.now() - late / 60.0).abs() < 1e-6);
        glide.start(second, start);
        near(1.0);
        assert!(glide.tick(start + second / 4));
        near(0.75);
        // The next one is a little early, and the curve goes on from its place.
        let next = start + second * 9 / 10;
        assert!(glide.tick(next));
        near(0.1);
        glide.start(second * 9 / 10, next);
        near(1.0);
        // A late one finds it waiting at its place, never beyond it.
        assert!(!glide.tick(next + second * 2));
        near(0.0);
    }
}
