//! The two lines of plain text around a page.
use super::*;
use crate::theme::shade;

/// Stands between two parts of the line below a page.
pub const PART: &str = "  |  ";

/// The line below a page. Its parts are the text of the control.
#[derive(PartialEq, Eq)]
pub struct Foot {
    /// The first part says that the page follows the computer.
    pub live: bool,
    /// The last part stands at the right end, after this mark.
    pub end: Option<&'static str>,
}

impl Foot {
    pub(super) fn paint(&self, pen: &Pen, r: RECT, name: &str) {
        let t = pen.t;
        let line = |left, right| RECT { left, right, ..r };
        let width = |text: &str| ink::measure(t.note, text).map_or(0, |(w, _)| w);
        let mut parts: Vec<_> = name.split(PART).collect();
        let mut limit = r.right;
        if let Some(mark) = self.end.filter(|_| parts.len() > 1) {
            let text = parts.pop().unwrap_or_default();
            let left = r.right - width(text) - pen.px(1);
            // The parts on the left say more, this one goes first.
            let before: i32 = parts.iter().map(|p| width(p) + pen.px(23)).sum();
            if before + pen.px(40) < left {
                pen.text(line(left, r.right), text, t.note, t.muted, DT_LEFT);
                let icon = line(left - pen.px(20), left - pen.px(6));
                let look = (t.small_symbol, pen.px(14));
                ink::mark(pen.dc, icon, mark, look, t.muted, DT_CENTER);
                limit = icon.left - pen.px(12);
            }
        }
        let mut left = 0;
        for (n, part) in parts.iter().enumerate() {
            let mut color = t.muted;
            if n == 0 && self.live {
                color = pen.color(0x6be1bd);
                let top = (r.bottom - pen.px(6)) / 2;
                let dot = RECT {
                    left: pen.px(1),
                    top,
                    right: pen.px(7),
                    bottom: top + pen.px(6),
                };
                block(pen.dc, dot, pen.px(6), color);
                left = pen.px(16);
            } else if n > 0 {
                let x = left + pen.px(12);
                let rule = RECT {
                    left: x,
                    right: x + pen.px(1),
                    top: (r.bottom - pen.px(12)) / 2,
                    bottom: (r.bottom + pen.px(12)) / 2,
                };
                if rule.right < limit {
                    block(pen.dc, rule, 0, t.edge(shade::STRONG_LINE));
                }
                left = x + pen.px(13);
            }
            pen.text(line(left, limit), part, t.note, color, DT_LEFT);
            left += width(part);
        }
    }
}
