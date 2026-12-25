//! Ask the windows of a program to close one after another, as their own close
//! buttons do. A program may ask about unsaved work and may refuse.
use new_win::native::tasks::Target;
use std::time::{Duration, Instant};

/// A window that is still there after this time stays.
const TIME: Duration = Duration::from_secs(3);

pub struct Closing {
    rest: std::vec::IntoIter<Target>,
    asked: Target,
    since: Instant,
    /// The question of the program was brought to the front.
    shown: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Waiting,
    Closed,
    /// A window stays, or its question about unsaved work was declined.
    Stayed,
}

impl Closing {
    /// None when no window could be asked.
    pub fn start(targets: Vec<Target>) -> Option<Self> {
        Self::next(targets.into_iter())
    }

    fn next(mut rest: std::vec::IntoIter<Target>) -> Option<Self> {
        rest.find(Target::request_close).map(|asked| Self {
            rest,
            asked,
            since: Instant::now(),
            shown: false,
        })
    }

    pub fn step(&mut self) -> Step {
        match self.asked.answers() {
            None => match Self::next(std::mem::take(&mut self.rest)) {
                Some(next) => *self = next,
                None => return Step::Closed,
            },
            // The window waits behind its question, which may open in the
            // background.
            Some(false) => {
                self.since = Instant::now();
                if !std::mem::replace(&mut self.shown, true) {
                    self.asked.activate(false);
                }
            }
            Some(true) if self.since.elapsed() > TIME => return Step::Stayed,
            Some(true) => {}
        }
        Step::Waiting
    }
}
