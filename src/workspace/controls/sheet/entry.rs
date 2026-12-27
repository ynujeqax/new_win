//! What a table does not say about its chosen line, and below that the heading
//! of the next table.
use super::*;
use crate::theme::{shade, size};

/// The heading with the space above and below it.
pub const HEADING: i32 = size::SECTION + 30;
const STEP: i32 = 29;

/// The room for one more line of a long value.
pub const LINE: i32 = 17;

#[derive(PartialEq)]
pub struct Entry {
    /// The last one takes several lines where the frame is higher than its rows.
    /// One without a name is a note in the place of the facts.
    pub facts: Vec<(&'static str, String)>,
    /// Where the second one begins beside the first, in line with a column.
    /// Without it they stand one below the other.
    pub second: Option<i32>,
    pub title: Option<&'static str>,
}

/// The frame with two facts, on one line or on two.
pub const fn high(beside: bool) -> i32 {
    24 + if beside { STEP } else { 2 * STEP }
}

/// Where a fact stands.
struct Place {
    name: RECT,
    value: RECT,
    wrapped: bool,
    cut: bool,
}

impl Entry {
    /// The lower edge of the frame. Without a heading below it the frame takes
    /// the whole canvas, which is so high.
    fn bottom(&self, pen: &Pen, height: i32) -> i32 {
        match self.title {
            Some(_) => pen.px(high(self.second.is_some())),
            None => height,
        }
    }

    fn places(&self, pen: &Pen, height: i32) -> Vec<Place> {
        let small = pen.t.small;
        let names = self.facts.iter();
        let names = names.filter_map(|(name, _)| ink::measure(pen.t.note, name));
        let widest = names.map(|(w, _)| w).max().unwrap_or(0);
        let widest = if widest > 0 { widest + pen.px(24) } else { 0 };
        let place = |(n, (_, value)): (i32, &(_, String))| {
            let (left, right) = (size::INNER, pen.width - size::INNER);
            let (left, right, row) = match self.second {
                None => (left, right, n),
                Some(second) if n == 0 => (left, second - 24, 0),
                Some(second) => (second, right, 0),
            };
            let name = pen.line(left, right, 12 + STEP / 2 + STEP * row);
            let mut line = RECT {
                left: name.left + widest,
                ..name
            };
            let room = line.right - line.left;
            let (wide, tall) = ink::measure(small, value).unwrap_or_default();
            let mut cut = wide > room;
            let last = n + 1 == self.facts.len() as i32;
            let bottom = self.bottom(pen, height) - pen.px(12);
            let wrapped = cut && last && bottom - line.bottom >= pen.px(LINE);
            if wrapped {
                // The first of its lines stays beside the name.
                line.top = (line.top + line.bottom - tall) / 2;
                line.bottom = bottom;
                let all = ink::paragraph_height(small, value, room, tall);
                cut = all.is_some_and(|all| all > line.bottom - line.top);
            }
            Place {
                name,
                value: line,
                wrapped,
                cut,
            }
        };
        (0..).zip(&self.facts).map(place).collect()
    }

    /// The facts that are cut short on a canvas of this height.
    pub(super) fn cut(&self, pen: &Pen, height: i32) -> Option<String> {
        let places = self.places(pen, height);
        let cut = self.facts.iter().zip(places).filter(|(_, p)| p.cut);
        let words: Vec<_> = cut
            .map(|((name, value), _)| format!("{name}: {value}"))
            .collect();
        (!words.is_empty()).then(|| words.join("  ·  "))
    }

    pub(super) fn paint(&self, pen: &Pen, r: RECT) {
        let t = pen.t;
        if !self.facts.is_empty() {
            let bottom = self.bottom(pen, r.bottom);
            let frame = RECT { bottom, ..r };
            let (fill, edge) = match t.contrast {
                true => (t.bg, t.text),
                false => (t.edge(shade::CARD), t.edge(shade::CARD_EDGE)),
            };
            ink::framed(pen.dc, frame, pen.px(22), fill, edge);
        }
        let places = self.places(pen, r.bottom);
        for (n, ((name, value), place)) in self.facts.iter().zip(places).enumerate() {
            pen.text(place.name, name, t.note, t.faint, DT_LEFT);
            if place.wrapped {
                let align = DT_LEFT | DT_WORDBREAK | DT_NOPREFIX | DT_END_ELLIPSIS;
                ink::text(pen.dc, place.value, value, t.small, t.text, align);
            } else {
                // The end of the place of an entry is its name.
                let align = if n == 0 { DT_LEFT } else { DT_PATH_ELLIPSIS };
                let color = if name.is_empty() { t.faint } else { t.text };
                pen.text(place.value, value, t.small, color, align);
            }
        }
        if let Some(title) = self.title {
            let high = high(self.second.is_some());
            let top = if self.facts.is_empty() { 0 } else { high };
            let line = pen.line(0, pen.width, top + size::SECTION + 10);
            pen.text(line, title, t.heading, t.text, DT_LEFT);
        }
    }
}
