//! The rows of a list that reads as a sheet of data: what a thing is at the
//! left, then its facts in columns that have the same places in all rows.
use super::*;
use crate::{
    ink,
    theme::{corner, rgb, shade},
};

pub struct Spec {
    /// What it is, such as "Processor", and its own name.
    pub kind: &'static str,
    pub name: String,
    pub facts: Vec<Fact>,
}

pub struct Fact {
    pub name: &'static str,
    pub value: String,
    /// It could be better, and the value says so.
    pub warns: bool,
}

/// From the top of a row to the next one.
pub(super) const ROW: i32 = 80;
/// The left edges of the picture and of the names, as in the other tables.
const ICON: i32 = 24;
const NAME: i32 = 64;
/// Between two columns.
const SPACE: i32 = 12;

/// `cells` are the columns that have a width. The result has one bit for every
/// column whose text is cut short.
pub(super) fn draw(
    dc: HDC,
    area: RECT,
    (rows, row): (&dyn Rows, usize),
    cells: &[(usize, RECT)],
    (selected, hot, focused): (bool, bool, bool),
    (t, dpi): (&Theme, u32),
) -> u64 {
    let px = |v| pixels(v, dpi);
    fill(dc, area, rgb(0x151515));
    let card = RECT {
        left: area.left + px(6),
        top: area.top + px(2),
        right: area.right - px(6),
        bottom: area.bottom - px(3),
    };
    if selected || hot || focused {
        let color = if selected { t.selected } else { rgb(0x1a1a1a) };
        ink::framed(dc, card, px(corner::ROW), color, color);
        if focused {
            ink::ring(dc, card, px(corner::ROW), px(2), t.accent);
        }
    }
    if row + 1 < rows.len() {
        let rule = RECT {
            left: area.left + px(21),
            top: area.bottom - px(1),
            right: area.right - px(21),
            bottom: area.bottom,
        };
        fill(dc, rule, t.edge(shade::LINE));
    }
    let Some(spec) = rows.spec(row) else {
        return 0;
    };
    let middle = (card.top + card.bottom) / 2;
    let mut cut = 0;
    // A quiet line and a clear one under it.
    let mut pair = |n: usize, left, right, [above, below]: [&str; 2], font, color| {
        let line = |top, bottom| RECT {
            left,
            right,
            top: middle + px(top),
            bottom: middle + px(bottom),
        };
        let look = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
        ink::text(dc, line(-22, -3), above, t.note, t.faint, look);
        ink::text(dc, line(-1, 21), below, font, color, look);
        let wide = |font, text| ink::measure(font, text).map_or(0, |(w, _)| w);
        if wide(font, below).max(wide(t.note, above)) > right - left {
            cut |= 1 << n.min(63);
        }
    };
    for &(n, cell) in cells {
        let (left, right) = (area.left + cell.left, area.left + cell.right - px(SPACE));
        if n == 0 {
            if let Some((glyph, color)) = rows.icon(row) {
                let icon = RECT {
                    left: left + px(ICON),
                    right: left + px(ICON + 22),
                    ..card
                };
                let look = (t.large_symbol, px(22));
                ink::mark(dc, icon, glyph, look, rgb(color), DT_CENTER);
            }
            let names = [spec.kind, &spec.name];
            pair(n, left + px(NAME), right, names, t.bold, t.text);
        } else if let Some(fact) = spec.facts.get(n - 1) {
            let color = match fact.warns {
                true => rgb(crate::theme::sign::WARNING),
                false => t.text,
            };
            pair(n, left, right, [fact.name, &fact.value], t.small, color);
        }
    }
    // A narrow window has no place for some facts, the hint of the name has.
    let last = spec.facts.len();
    if (1..=last).any(|n| cells.iter().all(|(place, _)| *place != n)) {
        cut |= 1;
    }
    if rows.link(row).is_some() {
        let mark = RECT {
            left: card.right - px(34),
            right: card.right - px(18),
            ..card
        };
        ink::mark(dc, mark, "\u{e76c}", (t.symbol, px(16)), t.muted, DT_CENTER);
        // The hint of the arrow names the page.
        cut |= cells.last().map_or(0, |(n, _)| 1 << n.min(&63));
    }
    cut
}
