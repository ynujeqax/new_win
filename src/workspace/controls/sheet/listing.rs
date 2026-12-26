//! A part of a page: its heading and the facts below it, a name at the left and
//! its value at the right. Also a row of a list of actions.
use super::*;
use crate::theme::{corner, row, shade, size};

/// The heading with the distance to the first line.
pub const HEAD: i32 = 32 + size::GAP;
/// From one line to the next.
pub const STEP: i32 = 29;

#[derive(PartialEq)]
pub struct Line {
    pub name: String,
    pub value: String,
    /// A mark before the name, in the colour of what it says.
    pub mark: Option<(char, u32)>,
    /// The colour of the value, when it tells a state.
    pub tone: Option<u32>,
}

#[derive(PartialEq)]
pub struct Listing {
    pub title: &'static str,
    pub lines: Vec<Line>,
    /// The names are what the part is about, their values only add to them.
    pub names: bool,
    /// Said instead of the lines when there are none.
    pub empty: &'static str,
}

pub fn height(lines: usize) -> i32 {
    HEAD + STEP * lines.max(1) as i32
}

pub(super) fn title(pen: &Pen, text: &str) {
    let t = pen.t;
    pen.text(pen.line(0, pen.width, 16), text, t.heading, t.text, DT_LEFT);
}

impl Listing {
    /// The same for a screen reader.
    pub fn words(&self) -> String {
        let mut text = self.title.to_owned();
        if self.lines.is_empty() {
            text += &format!("\r\n{}", self.empty);
        }
        for line in &self.lines {
            text += &match line.value.is_empty() {
                true => format!("\r\n{}", line.name),
                false => format!("\r\n{}: {}", line.name, line.value),
            };
        }
        text
    }

    pub(super) fn paint(&self, pen: &Pen) {
        let t = pen.t;
        title(pen, self.title);
        let first = HEAD + STEP / 2;
        if self.lines.is_empty() {
            let line = pen.line(0, pen.width, first);
            return pen.text(line, self.empty, t.body, t.muted, DT_LEFT);
        }
        // One left edge for all names. A line without a mark only counts others.
        let marks = self.lines.iter().any(|line| line.mark.is_some());
        let left = if marks { 26 } else { 0 };
        for (n, line) in (0..).zip(&self.lines) {
            let middle = first + STEP * n;
            let (name, value) = match self.names {
                true if marks && line.mark.is_none() => ((t.body, t.muted), (t.note, t.faint)),
                true => ((t.body, t.text), (t.note, t.faint)),
                false => ((t.note, t.faint), (t.small, t.text)),
            };
            if let Some((glyph, color)) = line.mark {
                pen.mark(pen.line(0, 16, middle), glyph, 16, pen.color(color));
            }
            let area = pen.line(left, pen.width, middle);
            // The value stays whole, a long name ends with dots.
            let used = ink::measure(value.0, &line.value).map_or(0, |(w, _)| w + pen.px(16));
            let names = RECT {
                right: area.right - used,
                ..area
            };
            pen.text(names, &line.name, name.0, name.1, DT_LEFT);
            let color = line.tone.map_or(value.1, |tone| pen.color(tone));
            pen.text(area, &line.value, value.0, color, DT_RIGHT);
        }
    }
}

/// An action as a row of a list: its mark at the left, the words beside it.
pub(super) fn action(pen: &Pen, r: RECT, mark: char, name: &str, hot: bool) {
    let t = pen.t;
    let ink = if hot && t.contrast {
        t.selected_text
    } else {
        t.text
    };
    if hot {
        let fill = if t.contrast {
            t.hover
        } else {
            t.fill(shade::HOVER)
        };
        block(pen.dc, row(r, pen.dpi), pen.px(corner::BUTTON), fill);
    }
    let middle = r.bottom * 96 / pen.dpi.max(1) as i32 / 2;
    let quiet = if t.contrast { ink } else { t.muted };
    pen.mark(pen.line(10, 26, middle), mark, 16, quiet);
    let words = pen.line(38, pen.width - 10, middle);
    pen.text(words, name, t.strong, ink, DT_LEFT);
}
