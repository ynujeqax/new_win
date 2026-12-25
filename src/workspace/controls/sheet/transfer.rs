//! A running transfer and one that has ended.
use super::*;
use crate::theme::size;

pub const MINT: u32 = 0x6be1bd;
pub const AMBER: u32 = 0xffca89;
const MUTED: u32 = 0xb7b7b7;
/// Height of a card with one row of paths, and what each other row changes.
const CARD: i32 = 231;
const PATH: i32 = 22;
const NO_PATH: i32 = 38;
const LINE: i32 = 82;
const PROBLEM: i32 = 22;

pub struct Card {
    /// From where and to where.
    pub names: [String; 2],
    pub note: String,
    /// The file that is being copied, or why nothing is.
    pub state: String,
    pub percent: String,
    /// It waits, and the state says for what.
    pub stopped: bool,
    /// Of ten thousand.
    pub share: u16,
    pub amount: String,
    pub pace: String,
    /// The folders around both ends. An empty one has nothing to add.
    pub paths: [String; 2],
    /// Both paths fit in one row.
    pub wide: bool,
    /// Space that the buttons take at the right.
    pub buttons: i32,
}

pub struct Line {
    pub glyph: &'static str,
    pub color: u32,
    pub title: String,
    pub note: String,
    pub path: String,
    pub time: String,
    /// Names and reasons.
    pub problems: Vec<(String, String)>,
    pub more: String,
    pub buttons: i32,
}

/// The end of a path says more than its beginning.
fn shorten(path: &str, fits: impl Fn(&str) -> bool) -> String {
    let mut text = path.to_owned();
    let mut rest = path;
    while !fits(&text) {
        let Some((_, tail)) = rest.split_once(" / ") else {
            break;
        };
        rest = tail;
        text = format!("… / {rest}");
    }
    text
}

impl Card {
    pub fn height(paths: &[String; 2], wide: bool) -> i32 {
        match paths.iter().filter(|path| !path.is_empty()).count() {
            0 => CARD - NO_PATH,
            2 if !wide => CARD + PATH,
            _ => CARD,
        }
    }

    pub(super) fn paint(&self, pen: &Pen, r: RECT) {
        let t = pen.t;
        let (fill, edge) = if t.contrast {
            (t.bg, t.text)
        } else {
            (rgb(0x1d1d1d), rgb(0x313131))
        };
        ink::framed(pen.dc, r, pen.px(24), fill, edge);
        let folder = RECT {
            left: pen.px(22),
            top: pen.px(23),
            right: pen.px(54),
            bottom: pen.px(55),
        };
        if t.contrast || !ink::brand(pen.dc, folder, true) {
            ink::folder(pen.dc, folder, true);
        }
        let end = pen.width - 22;
        let muted = pen.color(MUTED);
        let color = if self.stopped {
            pen.color(AMBER)
        } else {
            t.accent
        };
        // A window that is too low cuts the last lines off as a whole.
        let fits = |middle: i32| pen.px(middle + 19) <= r.bottom;
        // The paths move up a little before the last of them is cut.
        let low = r.bottom * 96 / pen.dpi.max(1) as i32;
        let paths = if self.wide { 202 } else { 196 };
        let paths = paths.min((low - 21).max(188));

        let heading = pen.line(67, end - self.buttons, 27);
        let arrow = pen.px(36);
        let free = heading.right - heading.left - arrow;
        let wide = |name: &str| ink::measure(t.heading, name).map_or(0, |(w, _)| w);
        // A long name leaves room for the other one.
        let first = wide(&self.names[0]).min((free - wide(&self.names[1])).max(free / 2));
        let from = RECT {
            right: heading.left + first,
            ..heading
        };
        pen.text(from, &self.names[0], t.heading, t.text, DT_LEFT);
        let mark = RECT {
            left: from.right,
            right: from.right + arrow,
            ..heading
        };
        pen.mark(mark, '\u{e72a}', 16, t.text);
        let to = RECT {
            left: mark.right,
            ..heading
        };
        pen.text(to, &self.names[1], t.heading, t.text, DT_LEFT);
        let r = pen.line(67, end - self.buttons, 51);
        pen.text(r, &self.note, t.note, muted, DT_LEFT);

        let row = pen.line(22, end, 101);
        pen.text(row, &self.percent, t.value, color, DT_RIGHT);
        let used = ink::measure(t.value, &self.percent).map_or(0, |(w, _)| w);
        let r = RECT {
            right: row.right - used - pen.px(16),
            ..row
        };
        let ink = if self.stopped { color } else { t.text };
        pen.text(r, &self.state, t.strong, ink, DT_LEFT);

        let mut bar = RECT {
            top: pen.px(128),
            bottom: pen.px(128 + size::SHARE),
            ..row
        };
        let round = pen.px(size::SHARE);
        ink::framed(pen.dc, bar, round, t.fill(0xffffff1a), t.edge(0xffffff00));
        bar.right = bar.left + (bar.right - bar.left) * i32::from(self.share) / 10_000;
        block(pen.dc, bar, round, color);

        if fits(161) {
            let row = pen.line(22, end, 161);
            pen.text(row, &self.amount, t.note, muted, DT_LEFT);
            pen.text(row, &self.pace, t.note, muted, DT_RIGHT);
        }

        let path = |text: &str, width: i32| {
            shorten(text, |text| {
                ink::measure(t.note, text).is_none_or(|(w, _)| w <= width)
            })
        };
        let row = pen.line(22, end, paths);
        let width = row.right - row.left;
        let [from, to] = &self.paths;
        if self.wide && fits(paths) {
            let room = if from.is_empty() || to.is_empty() {
                width
            } else {
                width / 2 - pen.px(12)
            };
            pen.text(row, &path(from, room), t.note, muted, DT_LEFT);
            pen.text(row, &path(to, room), t.note, muted, DT_RIGHT);
        } else if !self.wide {
            let all = self.paths.iter().filter(|path| !path.is_empty());
            for (n, text) in (0..).zip(all) {
                let middle = paths + n * PATH;
                if fits(middle) {
                    let row = pen.line(22, end, middle);
                    pen.text(row, &path(text, width), t.note, muted, DT_LEFT);
                }
            }
        }
    }
}

impl Line {
    pub fn height(problems: usize, more: bool) -> i32 {
        let rows = problems as i32 + i32::from(more);
        LINE + rows * PROBLEM + if rows > 0 { 6 } else { 0 }
    }

    /// The second line: the note, and the path or its end.
    pub fn facts(&self, path: &str) -> String {
        let parts = [&*self.note, path].into_iter();
        let parts: Vec<_> = parts.filter(|part| !part.is_empty()).collect();
        parts.join("   ·   ")
    }

    pub(super) fn paint(&self, pen: &Pen, r: RECT, hot: bool) {
        let t = pen.t;
        if hot {
            // The buttons over the row have a light of their own.
            let area = RECT {
                top: pen.px(4),
                right: r.right - pen.px(self.buttons),
                bottom: r.bottom - pen.px(5),
                ..r
            };
            block(pen.dc, area, pen.px(16), t.hover);
        }
        let end = pen.width - 8 - self.buttons;
        let muted = pen.color(MUTED);
        let mark = pen.line(2, 28, 41);
        let color = pen.color(self.color);
        pen.text(mark, self.glyph, t.symbol, color, DT_CENTER);
        let time = pen.line(41, end, 41);
        pen.text(time, &self.time, t.small, muted, DT_RIGHT);
        let used = ink::measure(t.small, &self.time).map_or(0, |(w, _)| w);
        let right = time.right - used - pen.px(16);
        let room = |middle| RECT {
            right,
            ..pen.line(41, end, middle)
        };
        pen.text(room(32), &self.title, t.medium, t.text, DT_LEFT);
        let row = room(54);
        let path = shorten(&self.path, |path| {
            let wide = ink::measure(t.small, &self.facts(path));
            wide.is_none_or(|(w, _)| w <= row.right - row.left)
        });
        pen.text(row, &self.facts(&path), t.small, muted, DT_LEFT);
        let mut y = 81;
        for (name, reason) in &self.problems {
            let row = pen.line(41, pen.width - 8, y);
            let half = (row.right - row.left) / 2;
            let used = ink::measure(t.small, name).map_or(0, |(w, _)| w).min(half);
            let r = RECT {
                right: row.left + used,
                ..row
            };
            pen.text(r, name, t.small, t.text, DT_LEFT);
            let r = RECT {
                left: r.right + pen.px(12),
                ..row
            };
            pen.text(r, reason, t.small, muted, DT_LEFT);
            y += PROBLEM;
        }
        if !self.more.is_empty() {
            let row = pen.line(41, pen.width - 8, y);
            pen.text(row, &self.more, t.small, muted, DT_LEFT);
        }
        let height = r.bottom * 96 / pen.dpi.max(1) as i32;
        pen.rule(0, pen.width, height - 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_path_keeps_its_end() {
        let path = "D: / Projects / Orbit / Renders";
        assert_eq!(shorten(path, |_| true), path);
        assert_eq!(shorten(path, |t| t.len() < 24), "… / Orbit / Renders");
        assert_eq!(shorten(path, |_| false), "… / Renders");
    }

    #[test]
    fn a_card_is_as_high_as_its_paths_need() {
        let paths = |from: &str, to: &str| [from.to_owned(), to.to_owned()];
        let (two, one) = (paths("C: / a", "D: / b"), paths("C: / a", ""));
        assert_eq!(Card::height(&two, true), Card::height(&one, true));
        assert_eq!(Card::height(&two, false), Card::height(&one, false) + PATH);
        assert!(Card::height(&paths("", ""), true) < Card::height(&one, true));
    }
}
