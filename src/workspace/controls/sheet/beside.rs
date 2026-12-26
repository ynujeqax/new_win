//! What stands beside a chart and beside a table: one answer about a device
//! with the facts under it, and a row that leads to a folder.
use super::*;
use crate::theme::{shade, size};

/// The middle of the title, of the first fact, and from one to the next.
const TITLE: i32 = 22;
const FIRST: i32 = 66;
const STEP: i32 = 29;
const TIGHT: i32 = 26;
/// The words end with the rule below them.
const TRAIL: i32 = 1;
/// Half of a line of a fact.
const HALF: i32 = 8;

#[derive(PartialEq)]
pub struct Beside {
    pub icon: char,
    pub title: String,
    /// How it is in a few words, with their colour.
    pub state: Option<(String, u32)>,
    /// The part of a whole that the state is about.
    pub share: Option<f32>,
    pub facts: Vec<(&'static str, String)>,
}

impl Beside {
    /// From the line at the left end to the words.
    pub const INDENT: i32 = 32;
    /// What the words leave on both sides together.
    pub const AROUND: i32 = Self::INDENT + TRAIL;

    pub(super) fn paint(&self, pen: &Pen, height: i32) {
        let t = pen.t;
        let edge = RECT {
            left: 0,
            right: 1,
            top: pen.px(4),
            bottom: pen.px(height),
        };
        block(pen.dc, edge, 0, t.edge(shade::LINE));
        let (left, right) = (Self::INDENT, pen.width - TRAIL);
        let mark = pen.line(left - 2, left + 18, TITLE);
        pen.mark(mark, self.icon, 18, t.soft);
        let mut title = pen.line(left + 30, right, TITLE);
        if let Some((text, color)) = &self.state {
            pen.text(title, text, t.strong, pen.color(*color), DT_RIGHT);
            let used = ink::measure(t.strong, text).map_or(0, |(w, _)| w);
            title.right -= used + pen.px(12);
        }
        pen.text(title, &self.title, t.bold, t.text, DT_LEFT);
        if let Some((share, (_, color))) = self.share.zip(self.state.as_ref()) {
            let whole = RECT {
                left: pen.px(left),
                right: pen.px(right),
                top: pen.px(TITLE + 17),
                bottom: pen.px(TITLE + 17 + size::SHARE),
            };
            meter::strip(pen.dc, whole, share, pen.color(*color), (t, [t.bg, t.text]));
        }
        // A low window keeps the first facts whole, a long list all of them.
        let room = |step| (height - FIRST - HALF) / step + 1;
        let long = self.facts.len() as i32 > room(STEP);
        let step = if height < 200 || long { TIGHT } else { STEP };
        for (n, (name, value)) in (0..room(step)).zip(&self.facts) {
            let r = pen.line(left, right, FIRST + step * n);
            pen.text(r, name, t.note, t.faint, DT_LEFT);
            let used = ink::measure(t.note, name).map_or(0, |(w, _)| w);
            let value_at = RECT {
                left: r.left + used + pen.px(12),
                ..r
            };
            pen.text(value_at, value, t.small, t.text, DT_RIGHT);
        }
    }
}

/// A folder and its size. A press opens it.
#[derive(PartialEq)]
pub struct Place {
    pub icon: char,
    pub name: String,
    pub size: String,
}

impl Place {
    pub(super) fn paint(&self, pen: &Pen, height: i32, hot: bool) {
        let t = pen.t;
        let middle = height / 2;
        if hot {
            let r = RECT {
                right: pen.px(pen.width),
                bottom: pen.px(height),
                ..Default::default()
            };
            let r = crate::theme::row(r, pen.dpi);
            block(pen.dc, r, pen.px(crate::theme::corner::ROW), t.hover);
        }
        // The same lines as in the rows of volumes above it.
        pen.mark(pen.line(12, 32, middle), self.icon, 16, t.soft);
        let r = pen.line(44, pen.width - 14, middle);
        pen.text(r, &self.size, t.small, t.text, DT_RIGHT);
        let used = ink::measure(t.small, &self.size).map_or(0, |(w, _)| w);
        let r = RECT {
            right: r.right - used - pen.px(12),
            ..r
        };
        pen.text(r, &self.name, t.body, t.text, DT_LEFT);
    }
}
