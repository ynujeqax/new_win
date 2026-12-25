//! What a person starts comes to the front. Windows lets a new program do that
//! itself, but the next click or key takes the right away, and a window that
//! opens after it would stay behind the one that covers the screen. The second
//! press of a double click would even bring the window below Start to the front.
use super::{visibility::Cover, *};

pub(super) const ARRIVE: usize = 14;
/// How long a window may take, and the next one after a splash.
const PATIENCE: Duration = Duration::from_secs(10);
/// A running program that may not come to the front flashes. Later it is more
/// likely a message than the answer to the start.
const ANSWER: Duration = Duration::from_secs(3);

pub(super) struct Arrival {
    since: Instant,
    /// Windows that were there before or have had their turn.
    known: Vec<HWND>,
    /// The only window that the next one may cover.
    behind: Option<HWND>,
    first: bool,
    /// Lies in the place of Start until a double click is over.
    cover: Option<(Cover, Instant)>,
}

#[derive(Debug, PartialEq)]
enum Step {
    Wait,
    Bring(HWND),
    End,
}

impl Arrival {
    fn new(known: Vec<HWND>, now: Instant) -> Self {
        Self {
            since: now,
            known,
            behind: None,
            first: true,
            cover: None,
        }
    }

    fn arrived(&mut self, window: HWND, now: Instant) {
        self.known.push(window);
        self.behind = Some(window);
        self.first = false;
        self.since = now;
    }

    fn answers(&self, now: Instant) -> bool {
        self.first && now.duration_since(self.since) <= ANSWER
    }

    /// `front` is None while Start is open and between two windows, `open` are
    /// the windows on the screen.
    fn step(&mut self, now: Instant, front: Option<HWND>, open: &[HWND]) -> Step {
        if now.duration_since(self.since) > PATIENCE {
            return Step::End;
        }
        let Some(front) = front else {
            return Step::Wait;
        };
        let new = |w: &HWND| open.contains(w) && !self.known.contains(w);
        if new(&front) {
            self.arrived(front, now);
            return Step::Wait;
        }
        let late = open.iter().copied().find(new);
        match self.behind {
            // The person has gone to another window, or not to a listed one.
            Some(behind) if behind != front && open.contains(&behind) => {
                if open.contains(&front) {
                    return Step::End;
                }
            }
            _ => self.behind = Some(front),
        }
        match late {
            Some(window) => {
                self.arrived(window, now);
                Step::Bring(window)
            }
            None => Step::Wait,
        }
    }
}

impl Bar {
    pub(super) fn expect(&mut self, win: &Window, open: Vec<HWND>) {
        let now = Instant::now();
        let mut arrival = Arrival::new(open, now);
        let mut place = RECT::default();
        if let Some(start) = keys::start()
            && unsafe { GetWindowRect(start, &mut place) }.is_ok()
        {
            let double = Duration::from_millis(unsafe { GetDoubleClickTime() }.into());
            arrival.cover = Cover::new(place).map(|cover| (cover, now + double));
        }
        self.arrival = Some(arrival);
        win.timer(ARRIVE, 50);
    }

    pub(super) fn arrive(&mut self, win: &Window) {
        let now = Instant::now();
        let step = self.arrival.as_mut().map_or(Step::End, |arrival| {
            arrival.cover.take_if(|(_, until)| *until <= now);
            match arrival.step(now, tasks::front(), &tasks::on_screen()) {
                Step::End if arrival.cover.is_some() => Step::Wait,
                step => step,
            }
        });
        match step {
            Step::Wait => {}
            Step::Bring(window) => tasks::bring(window),
            Step::End => {
                self.arrival = None;
                win.stop_timer(ARRIVE);
            }
        }
    }

    /// The program was already open and asks for the front.
    pub(super) fn answered(&mut self, window: HWND) {
        let now = Instant::now();
        if let Some(arrival) = self.arrival.as_mut().filter(|a| a.answers(now)) {
            arrival.arrived(window, now);
            tasks::bring(window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_started_program_covers_only_the_window_that_was_in_front() {
        let [browser, notes, splash, main, dialog] = [1, 2, 3, 4, 5].map(|n| HWND(n as *mut _));
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let fresh = || Arrival::new(vec![browser, notes], start);

        // It is late and stays behind. Each window is brought only once.
        let mut a = fresh();
        assert_eq!(a.step(at(50), None, &[browser, notes]), Step::Wait);
        assert_eq!(
            a.step(at(100), Some(browser), &[browser, notes]),
            Step::Wait
        );
        let open = [browser, notes, splash];
        assert_eq!(a.step(at(900), Some(browser), &open), Step::Bring(splash));
        assert!(!a.answers(at(901)));
        assert_eq!(a.step(at(950), Some(splash), &open), Step::Wait);
        // The splash gives way to the main window behind the browser.
        assert_eq!(
            a.step(at(8000), Some(browser), &[browser, notes]),
            Step::Wait
        );
        let open = [browser, notes, main];
        assert_eq!(a.step(at(9000), Some(browser), &open), Step::Bring(main));
        // Back to the browser by hand: nothing takes the front from it.
        assert_eq!(a.step(at(9500), Some(browser), &open), Step::End);

        // It has come itself, also with a question of its own.
        let mut a = fresh();
        assert_eq!(a.step(at(50), Some(main), &open), Step::Wait);
        assert_eq!(a.step(at(100), Some(dialog), &open), Step::Wait);

        // Another window was chosen in the meantime.
        let mut a = fresh();
        assert_eq!(a.step(at(50), Some(browser), &[browser, notes]), Step::Wait);
        assert_eq!(a.step(at(90), Some(notes), &open), Step::End);

        let mut a = fresh();
        assert!(a.answers(at(2900)) && !a.answers(at(3100)));
        assert_eq!(a.step(at(10_100), Some(browser), &open), Step::End);
    }
}
