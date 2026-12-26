//! The pictures of a moving GIF or WebP file take turns on the card. They are
//! drawn on a thread, and nothing runs while the window is minimized.
use super::*;
use crate::surface::clock;
use local::image::Frame;
use std::{
    sync::mpsc::{Receiver, TryRecvError},
    time::{Duration, Instant},
};

/// The pictures that come, and when the next of them has its turn.
pub(super) struct Film(Receiver<Frame>, Instant);

/// One that is late is looked for again after this.
const LATE: Duration = Duration::from_millis(10);
const RESTS: Duration = Duration::from_millis(500);

impl Files {
    /// Windows can forbid everything that moves by itself.
    pub(super) fn begin_film(&mut self, win: &Window) {
        if clock::moves() {
            self.play_film(win);
        }
    }

    pub(in crate::workspace::files) fn play_film(&mut self, win: &Window) {
        if let Some(Preview::Picture(s)) = &mut self.preview {
            s.film = s.canvas.play().map(|frames| Film(frames, Instant::now()));
            self.advance_film(win);
        }
    }

    pub(in crate::workspace::files) fn advance_film(&mut self, win: &Window) {
        let state = match &mut self.preview {
            Some(Preview::Picture(state)) => Some(state),
            _ => None,
        };
        let Some((s, Film(frames, due))) = state.and_then(|s| Some((&s.canvas, s.film.as_mut()?)))
        else {
            return win.stop_timer(FILM_TIMER);
        };
        let wait = if win.minimized() {
            RESTS
        } else {
            match frames.try_recv() {
                Ok(frame) => {
                    // What was late does not make the rest of the film late.
                    let now = Instant::now();
                    *due = (*due + frame.stays).max(now);
                    let before = s.image_area();
                    if s.advance(frame) && s.image_area() == before {
                        repaint(win, before);
                    } else {
                        win.repaint(PICTURE);
                    }
                    *due - now
                }
                Err(TryRecvError::Empty) => LATE,
                // The last picture stays.
                Err(TryRecvError::Disconnected) => return win.stop_timer(FILM_TIMER),
            }
        };
        win.timer(FILM_TIMER, wait.max(LATE).as_millis() as u32);
    }
}
