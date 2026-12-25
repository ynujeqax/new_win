//! The time in front of the user as bars, one for every day or hour. A part of
//! the period without records is an empty place and not a bar of zero.
use super::*;
use crate::theme::{accented, shade, size};

#[derive(Debug, PartialEq)]
pub struct Days {
    pub title: String,
    /// The time of the whole period or of the chosen bar.
    pub total: String,
    /// At the other end of the heading.
    pub note: String,
    pub bars: Vec<Bar>,
    /// The values at the lines, from the upper edge down to zero.
    pub scale: Vec<String>,
    /// The width that they need.
    pub gutter: i32,
    pub chosen: Option<usize>,
    /// The bar under the mouse or reached with the arrow keys.
    pub cursor: Option<(usize, Option<Tip>)>,
}

#[derive(Debug, PartialEq)]
pub struct Bar {
    /// From 0 to 1. Missing without records.
    pub height: Option<f32>,
    pub value: String,
    /// Its name on the axis, empty where another one says enough.
    pub mark: String,
}

/// More about one bar, in a box beside it.
#[derive(Debug, PartialEq)]
pub struct Tip {
    pub title: String,
    pub total: String,
    pub rows: Vec<(String, String)>,
}

/// The canvas is so much wider than its content on both sides, which leaves a
/// place for the frame of the keyboard.
pub const MARGIN: i32 = 8;
/// From the edges of the canvas to the first and the last line of the scale.
const TOP: i32 = 55;
const BOTTOM: i32 = 31;
/// The middle of the heading.
const HEAD: i32 = 20;
/// Below this height the lines of the scale would touch their numbers.
pub const LOW: i32 = 170;

impl Days {
    /// Both ends of the bars.
    fn field(&self, width: i32) -> (i32, i32) {
        (MARGIN + self.gutter + 10, width - MARGIN)
    }

    /// The bar at a place of a canvas so wide, in the units of the layout.
    pub fn at(&self, x: i32, width: i32) -> Option<usize> {
        let (left, right) = self.field(width);
        ((left..right).contains(&x) && !self.bars.is_empty())
            .then(|| (x - left) as usize * self.bars.len() / (right - left) as usize)
    }

    pub(super) fn paint(&self, pen: &Pen, r: RECT) {
        let t = pen.t;
        let height = r.bottom * 96 / pen.dpi.max(1) as i32;
        self.heading(pen);
        let (left, right) = self.field(pen.width);
        let (top, bottom) = (TOP, height - BOTTOM);
        if self.bars.is_empty() || right - left < self.bars.len() as i32 || bottom - top < 20 {
            return;
        }
        let last = self.scale.len().saturating_sub(1).max(1) as i32;
        for (n, text) in (0..).zip(&self.scale) {
            let y = top + (bottom - top) * n / last;
            let line = if n == last {
                shade::STRONG_LINE
            } else {
                shade::LINE
            };
            pen.line_of(left, right, y, line);
            let words = pen.line(MARGIN, left - 10, y);
            pen.text(words, text, t.tiny, t.faint, DT_RIGHT);
        }

        let count = self.bars.len() as i32;
        let place = |n: i32| {
            let edge = |n| pen.px(left) + (pen.px(right) - pen.px(left)) * n / count;
            (edge(n), edge(n + 1))
        };
        let (floor, high) = (pen.px(bottom), pen.px(bottom - top));
        let step = (right - left) / count;
        let wide = pen.px((step * 62 / 100).clamp(3, 44));
        let hovered = self.cursor.as_ref().map(|(n, _)| *n as i32);
        let mut free = 0;
        for (n, bar) in (0..).zip(&self.bars) {
            let (from, to) = place(n);
            let middle = (from + to) / 2;
            let chosen = self.chosen == Some(n as usize);
            if hovered == Some(n) {
                let column = RECT {
                    left: from,
                    right: to,
                    top: pen.px(top - 6),
                    bottom: floor,
                };
                block(pen.dc, column, pen.px(8), t.fill(shade::HOVER));
            }
            if let Some(share) = bar.height {
                // Little time is still a mark, no records are none.
                let tall = ((high as f32 * share).round() as i32).max(pen.px(2));
                let body = RECT {
                    left: middle - wide / 2,
                    right: middle - wide / 2 + wide,
                    top: floor - tall,
                    bottom: floor,
                };
                let color = self.color(t, chosen, hovered == Some(n));
                let round = pen.px(6).min(wide).min(tall);
                block(pen.dc, body, round, color);
                // It stands on the line with straight corners.
                let foot = RECT {
                    top: floor - round / 2,
                    ..body
                };
                block(pen.dc, foot, 0, color);
                if step >= 84 {
                    let words = RECT {
                        left: from,
                        right: to,
                        top: body.top - pen.px(20),
                        bottom: body.top - pen.px(2),
                    };
                    let color = if chosen { t.text } else { t.muted };
                    pen.text(words, &bar.value, t.tiny, color, DT_CENTER);
                }
            }
            if !bar.mark.is_empty() {
                let half = ink::measure(t.tiny, &bar.mark).map_or(0, |(w, _)| w) / 2 + 2;
                if middle - half >= free && middle + half <= r.right {
                    let words = RECT {
                        left: middle - half,
                        right: middle + half,
                        ..pen.line(0, 0, bottom + 15)
                    };
                    pen.text(words, &bar.mark, t.tiny, t.faint, DT_CENTER);
                    free = middle + half + pen.px(8);
                }
            }
        }
        if let Some((n, Some(tip))) = &self.cursor {
            let (from, to) = place(*n as i32);
            tip.paint(pen, (from, to), r);
        }
    }

    /// The accent belongs to the chosen bar, the others are quieter.
    fn color(&self, t: &Theme, chosen: bool, hot: bool) -> COLORREF {
        if t.contrast {
            return if chosen { t.selected } else { t.text };
        }
        let share = match (chosen, hot) {
            (true, _) => 255,
            (_, true) => 190,
            _ if self.chosen.is_some() => 76,
            _ => 128,
        };
        ink::blend(panel(t), rgb(accented(crate::theme::LAVENDER)), share)
    }

    fn heading(&self, pen: &Pen) {
        let t = pen.t;
        let wide = |font, text: &str| {
            let (w, _) = ink::measure(font, text).unwrap_or_default();
            w * 96 / pen.dpi.max(1) as i32 + 2
        };
        let right = pen.width - MARGIN;
        let title = pen.line(MARGIN, right, HEAD);
        pen.text(title, &self.title, t.heading, t.text, DT_LEFT);
        let left = MARGIN + wide(t.heading, &self.title) + size::GAP;
        let total = pen.line(left, right, HEAD);
        // In the colour of the bar that it speaks of.
        let color = if self.chosen.is_some() {
            t.accent
        } else {
            t.muted
        };
        pen.text(total, &self.total, t.heading, color, DT_LEFT);
        // The remark gives way to the words before it.
        let left = left + wide(t.heading, &self.total) + size::GAP;
        if left + wide(t.note, &self.note) <= right {
            let note = pen.line(left, right, HEAD);
            pen.text(note, &self.note, t.note, t.faint, DT_RIGHT);
        }
    }
}

impl Tip {
    /// Beside its bar, on the side with more room, and never over the bar.
    fn paint(&self, pen: &Pen, (from, to): (i32, i32), r: RECT) {
        let t = pen.t;
        let wide = |font, text: &str| ink::measure(font, text).map_or(0, |(w, _)| w + 2);
        let gap = pen.px(24);
        let rows = self.rows.iter();
        let width = rows
            .map(|(name, value)| wide(t.note, name).min(pen.px(180)) + gap + wide(t.small, value))
            .fold(
                wide(t.caption, &self.title) + gap + wide(t.caption, &self.total),
                i32::max,
            )
            + pen.px(26);
        let more = if self.rows.is_empty() { 0 } else { 8 };
        let high = pen.px(36 + more + 20 * self.rows.len() as i32);
        let left = if from + to > r.right {
            from - pen.px(6) - width
        } else {
            to + pen.px(6)
        };
        let left = left.min(r.right - width).max(0);
        let top = pen.px(TOP - 6).min(r.bottom - high).max(0);
        let tile = RECT {
            left,
            top,
            right: left + width,
            bottom: top + high,
        };
        let (fill, edge) = match t.contrast {
            true => (t.bg, t.text),
            false => (rgb(0x2c2c2c), ink::blend(rgb(0x2c2c2c), t.text, 39)),
        };
        ink::framed(pen.dc, tile, pen.px(20), fill, edge);
        let line = |middle: i32| RECT {
            left: left + pen.px(13),
            right: tile.right - pen.px(13),
            top: top + pen.px(middle - 10),
            bottom: top + pen.px(middle + 10),
        };
        pen.text(line(18), &self.title, t.caption, t.text, DT_LEFT);
        pen.text(line(18), &self.total, t.caption, t.text, DT_RIGHT);
        for (n, (name, value)) in (0..).zip(&self.rows) {
            let row = line(44 + 20 * n);
            let words = RECT {
                right: row.right - wide(t.small, value) - pen.px(8),
                ..row
            };
            pen.text(words, name, t.note, t.muted, DT_LEFT);
            pen.text(row, value, t.small, t.soft, DT_RIGHT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_place_between_the_ends_belongs_to_a_bar() {
        let bar = || Bar {
            height: None,
            value: String::new(),
            mark: String::new(),
        };
        let days = Days {
            title: String::new(),
            total: String::new(),
            note: String::new(),
            bars: (0..30).map(|_| bar()).collect(),
            scale: Vec::new(),
            gutter: 40,
            chosen: None,
            cursor: None,
        };
        let (left, right) = days.field(1000);
        assert_eq!(days.at(left - 1, 1000), None);
        assert_eq!(days.at(left, 1000), Some(0));
        assert_eq!(days.at(right - 1, 1000), Some(29));
        assert_eq!(days.at(right, 1000), None);
        let found: Vec<_> = (left..right).filter_map(|x| days.at(x, 1000)).collect();
        assert_eq!(found.len() as i32, right - left);
        assert!(found.is_sorted());
    }
}
