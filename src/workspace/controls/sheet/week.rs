//! When the computer was on during the last days: a strip of 24 hours for every
//! day, with the sleep and the failures on it.
use super::{listing::HEAD, *};
use crate::theme::{shade, sign};

/// From one day to the next, and the hours below them.
pub const STEP: i32 = 24;
const HOURS: i32 = 22;
/// The name of the day at the left, the time at the right.
const NAME: i32 = 92;
const TIME: i32 = 104;

pub struct Day {
    pub name: String,
    /// Parts of the day from 0 to 1, and whether the computer slept.
    pub spans: Vec<(f32, f32, bool)>,
    pub failures: Vec<f32>,
    pub time: String,
}

pub struct Week {
    pub title: &'static str,
    /// On, asleep and the failure.
    pub names: [&'static str; 3],
    pub days: Vec<Day>,
}

pub fn height(days: i32) -> i32 {
    HEAD + STEP * days + HOURS
}

impl Week {
    pub(super) fn paint(&self, pen: &Pen) {
        let t = pen.t;
        listing::title(pen, self.title);
        let (on, sleep) = match t.contrast {
            true => (t.text, t.selected),
            false => (rgb(sign::NOTE), t.edge(sign::NOTE << 8 | 0x59)),
        };
        let failed = pen.color(sign::DANGER);
        let (left, right) = (pen.px(NAME), pen.px(pen.width - TIME));
        let at = |part: f32| left + ((right - left) as f32 * part.clamp(0.0, 1.0)) as i32;
        // The names of the colours stand at the end of the heading.
        let mut end = right;
        for (n, name) in self.names.iter().enumerate().rev() {
            let wide = ink::measure(t.note, name).map_or(0, |(w, _)| w);
            let words = RECT {
                left: end - wide,
                right: end,
                ..pen.line(0, 0, 16)
            };
            pen.text(words, name, t.note, t.faint, DT_LEFT);
            let side = if n == 2 { 3 } else { 10 };
            let mark = RECT {
                left: words.left - pen.px(7 + side),
                right: words.left - pen.px(7),
                top: pen.px(11),
                bottom: pen.px(21),
            };
            let color = [on, sleep, failed][n];
            block(pen.dc, mark, pen.px(if n == 2 { 3 } else { 6 }), color);
            end = mark.left - pen.px(18);
        }

        let first = HEAD + STEP / 2 - 4;
        let last = HEAD + STEP * self.days.len() as i32;
        for part in 0..=4 {
            let x = at(part as f32 / 4.0);
            let line = RECT {
                left: x,
                right: x + 1,
                top: pen.px(HEAD - 6),
                bottom: pen.px(last),
            };
            block(pen.dc, line, 0, t.edge(shade::LINE));
            let hour = format!("{:02}:00", part * 6);
            let area = RECT {
                left: x - pen.px(30),
                right: x + pen.px(30),
                ..pen.line(0, 0, last + 11)
            };
            pen.text(area, &hour, t.tiny, t.faint, DT_CENTER);
        }
        for (n, day) in (0..).zip(&self.days) {
            let middle = first + STEP * n;
            let name = pen.line(0, NAME - 12, middle);
            pen.text(name, &day.name, t.note, t.faint, DT_LEFT);
            let strip = |from: f32, to: f32, half: i32| RECT {
                left: at(from),
                right: at(to).max(at(from) + pen.px(2)),
                top: pen.px(middle - half),
                bottom: pen.px(middle + half),
            };
            if !t.contrast {
                block(pen.dc, strip(0.0, 1.0, 5), pen.px(6), t.edge(0xffffff0a));
            }
            for &(from, to, asleep) in &day.spans {
                let color = if asleep { sleep } else { on };
                block(pen.dc, strip(from, to, 5), pen.px(6), color);
            }
            for &part in &day.failures {
                let x = at(part);
                let mark = RECT {
                    left: x - pen.px(2),
                    right: x + pen.px(1),
                    ..strip(0.0, 0.0, 9)
                };
                block(pen.dc, mark, pen.px(3), failed);
            }
            let time = pen.line(pen.width - TIME + 12, pen.width, middle);
            pen.text(time, &day.time, t.small, t.text, DT_RIGHT);
        }
    }
}
