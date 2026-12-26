//! A row about something that fills up, such as a volume: its name, what is
//! left of it, and a strip with the used part between two lines of words.
use super::*;
use crate::{
    ink,
    theme::{corner, rgb, shade, sign, size},
};

/// From the top of a row to the next one.
pub const ROW: i32 = 68;
/// From the edge of a row to its picture, and to its words.
const PICTURE: i32 = 12;
const WORDS: i32 = 44;
const TRAIL: i32 = 14;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Meter {
    pub icon: &'static str,
    pub name: String,
    /// What is left, across from the name.
    pub left: String,
    /// The most useful one first. Those without room are left out.
    pub notes: Vec<String>,
    /// The whole, across from the note.
    pub whole: String,
    /// Why this needs attention. It stands before the note.
    pub warning: Option<&'static str>,
    /// Thousandths in use, if that is known.
    pub used: Option<u16>,
}

/// The letter at the end tells one volume from another, so the words before it
/// give way.
fn shorten(name: &str, fits: impl Fn(&str) -> bool) -> String {
    if !fits(name)
        && let Some((words, letter)) = name.rfind(" (").map(|at| name.split_at(at))
    {
        let ends = words.char_indices().rev().filter(|(at, _)| *at > 0);
        let mut short = ends.map(|(at, _)| format!("{}…{letter}", words[..at].trim_end()));
        if let Some(short) = short.find(|text| fits(text)) {
            return short;
        }
    }
    name.into()
}

/// The used part of a whole as a round strip. High contrast gives the colours
/// of the place where it stands.
pub(super) fn strip(
    dc: HDC,
    r: RECT,
    share: f32,
    color: COLORREF,
    (t, place): (&Theme, [COLORREF; 2]),
) {
    let round = r.bottom - r.top;
    let (ground, edge) = if t.contrast {
        place.into()
    } else {
        let quiet = t.edge(0xffffff1a);
        (quiet, quiet)
    };
    ink::framed(dc, r, round, ground, edge);
    let wide = ((r.right - r.left) as f32 * share.clamp(0.0, 1.0)).round() as i32;
    if wide > 0 {
        // A little is still seen as a dot.
        let part = RECT {
            right: r.left + wide.max(round),
            ..r
        };
        ink::framed(dc, part, round, color, color);
    }
}

impl Meter {
    pub(super) fn paint(
        &self,
        dc: HDC,
        area: RECT,
        last: bool,
        (selected, hot, focused): (bool, bool, bool),
        t: &Theme,
        dpi: u32,
    ) {
        let px = |v| pixels(v, dpi);
        fill(dc, area, if t.contrast { t.bg } else { rgb(0x151515) });
        let row = RECT {
            top: area.top + px(2),
            bottom: area.bottom - px(3),
            ..area
        };
        let (ink, quiet) = match (t.contrast, selected) {
            (true, true) => (t.selected_text, t.selected_text),
            (true, false) => (t.text, t.text),
            _ => (t.text, t.faint),
        };
        if selected || hot {
            let color = match (selected, t.contrast) {
                (true, _) => t.selected,
                (_, true) => t.bg,
                _ => t.edge(shade::HOVER),
            };
            ink::framed(dc, row, px(corner::ROW), color, color);
        }
        if focused {
            ink::ring(dc, row, px(corner::ROW), px(2), t.accent);
        }
        if !last && !selected && !hot {
            let rule = RECT {
                left: row.left + px(WORDS),
                top: area.bottom - px(1),
                right: row.right - px(TRAIL),
                bottom: area.bottom,
            };
            ink::framed(dc, rule, 0, t.edge(shade::LINE), t.edge(shade::LINE));
        }
        let line = |middle: i32| RECT {
            left: row.left + px(WORDS),
            right: row.right - px(TRAIL),
            top: row.top + px(middle - 10),
            bottom: row.top + px(middle + 10),
        };
        let warning = if t.contrast { ink } else { rgb(sign::WARNING) };
        let picture = RECT {
            left: row.left + px(PICTURE),
            right: row.left + px(PICTURE + 20),
            ..line(17)
        };
        let soft = if t.contrast { ink } else { t.soft };
        ink::mark(dc, picture, self.icon, (t.symbol, px(18)), soft, DT_CENTER);
        let flat = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
        // The value stays whole, the words before it give way.
        let pair = |r: RECT, words: &str, value: &str, fonts: [HFONT; 2], colors: [COLORREF; 2]| {
            ink::text(dc, r, value, fonts[1], colors[1], flat | DT_RIGHT);
            let used = ink::measure(fonts[1], value).map_or(0, |(w, _)| w);
            let r = RECT {
                right: r.right - used - px(12),
                ..r
            };
            ink::text(dc, r, words, fonts[0], colors[0], flat);
        };
        let left = if self.warning.is_some() { warning } else { ink };
        let wide = |text: &str| ink::measure(t.strong, text).map_or(0, |(w, _)| w);
        let room = line(0).right - line(0).left - wide(&self.left) - px(12);
        pair(
            line(17),
            &shorten(&self.name, |text| wide(text) <= room),
            &self.left,
            [t.strong, t.strong],
            [ink, left],
        );
        if let Some(used) = self.used {
            let bar = RECT {
                top: row.top + px(32),
                bottom: row.top + px(32 + size::SHARE),
                ..line(0)
            };
            let color = match (t.contrast, self.warning) {
                (true, _) => ink,
                (_, Some(_)) => warning,
                _ => t.accent,
            };
            let ground = if selected { t.selected } else { t.bg };
            let share = f32::from(used) / 1000.0;
            strip(dc, bar, share, color, (t, [ground, ink]));
        }
        let mut below = line(49);
        if let Some(text) = self.warning {
            let mark = RECT {
                right: below.left + px(14),
                ..below
            };
            ink::mark(dc, mark, "\u{e7ba}", (t.symbol, px(14)), warning, DT_LEFT);
            below.left = mark.right + px(6);
            ink::text(dc, below, text, t.note, warning, flat);
            below.left += ink::measure(t.note, text).map_or(0, |(w, _)| w) + px(12);
        }
        // A part of a number would be wrong. The strip shows the same.
        let used = ink::measure(t.note, &self.whole).map_or(0, |(w, _)| w);
        let whole = match used <= below.right - below.left {
            true => self.whole.as_str(),
            false => "",
        };
        let room = below.right - below.left - used - px(12);
        let some = |n: usize| self.notes[..n].join("   ·   ");
        let fits = |n: &usize| ink::measure(t.note, &some(*n)).is_none_or(|(w, _)| w <= room);
        let note = (1..=self.notes.len())
            .rev()
            .find(fits)
            .map_or(String::new(), some);
        pair(below, &note, whole, [t.note, t.note], [quiet, quiet]);
    }
}

#[cfg(test)]
mod tests {
    use super::shorten;

    #[test]
    fn a_long_name_of_a_volume_keeps_its_letter() {
        let short = |name: &str, room: usize| shorten(name, |s| s.chars().count() <= room);
        assert_eq!(short("Локальний диск (C:)", 19), "Локальний диск (C:)");
        assert_eq!(short("Локальний диск (C:)", 18), "Локальний ди… (C:)");
        assert_eq!(short("Локальний диск (C:)", 15), "Локальний… (C:)");
        assert_eq!(short("Photos (old) (D:)", 14), "Photos (… (D:)");
        // Without a letter, or without any room, the end is cut as everywhere.
        assert_eq!(short("Disk 1", 3), "Disk 1");
        assert_eq!(short("Data (C:)", 3), "Data (C:)");
    }
}
