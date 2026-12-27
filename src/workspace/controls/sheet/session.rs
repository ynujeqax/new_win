//! One session of Windows with its load, above the table of its programs.
use super::*;
use crate::theme::{accented_part, rgba};

#[derive(Default)]
pub struct Session {
    pub user: String,
    /// Who it is, since when, and what tells the session from others.
    pub place: String,
    /// The state, and whether somebody works in it now.
    pub state: Option<(&'static str, bool)>,
    pub facts: Vec<(&'static str, String)>,
    /// A click offers other sessions.
    pub choice: bool,
}

/// The place of one value.
const FACT: i32 = 169;

/// The least of it in a narrow window. The load, the memory and the GPU need
/// less than a speed, which comes after them.
const fn least(count: i32) -> i32 {
    if count > 3 { 120 } else { 95 }
}

impl Session {
    pub(super) fn paint(&self, pen: &Pen, r: RECT, hot: bool) {
        let t = pen.t;
        let (fill, edge) = match hot {
            true => (0xbdb0ff22, 0xbdb0ff30),
            false => (0xbdb0ff14, 0xbdb0ff1a),
        };
        let (fill, edge) = (t.fill(accented_part(fill)), t.edge(accented_part(edge)));
        ink::framed(pen.dc, r, pen.px(22), fill, edge);
        if self.user.is_empty() {
            return;
        }
        let quiet = pen.color(0xc0c0c0);
        // In a low window the number follows the name on the same line.
        let height = r.bottom * 96 / pen.dpi.max(1) as i32;
        let (middle, low) = (height / 2, height < 60);
        let wide = |font, text: &str| {
            let (w, _) = ink::measure(font, text).unwrap_or_default();
            w * 96 / pen.dpi.max(1) as i32 + 1
        };
        if self.choice {
            let chevron = RECT {
                top: pen.px(middle - 8),
                bottom: pen.px(middle + 8),
                ..pen.line(13, 29, 0)
            };
            let color = pen.color(0xdfdfdf);
            ink::mark(
                pen.dc,
                chevron,
                "\u{e70d}",
                (t.small_symbol, pen.px(15)),
                color,
                DT_CENTER,
            );
        }
        let side = if low { 28 } else { 38 };
        let start = if self.choice { 46 } else { 16 };
        let face = RECT {
            top: pen.px(middle - side / 2),
            bottom: pen.px(middle - side / 2 + side),
            ..pen.line(start, start + side, 0)
        };
        if t.contrast {
            ink::framed(pen.dc, face, pen.px(side), t.bg, t.text);
        } else {
            ink::portrait(pen.dc, face);
        }
        let first: String = self
            .user
            .chars()
            .take(1)
            .flat_map(char::to_uppercase)
            .collect();
        pen.text(face, &first, t.bold, t.text, DT_CENTER);

        let left = start + 17 + side;
        let names = [wide(t.bold, &self.user), wide(t.note, &self.place)];
        let badge = self.state.map_or(0, |(text, _)| wide(t.tiny, text) + 18);
        let words = if low {
            names[0] + 10 + names[1]
        } else {
            names[0].max(names[1])
        };
        // The badge keeps its place until a longer name needs it.
        let at = (left + words + 16).max(if low { 0 } else { 274 });
        let free = pen.width - 9 - at - badge - 16;
        let step = |n: i32| (free / n).min(FACT);
        let shown = (1..=self.facts.len() as i32)
            .rev()
            .find(|&n| step(n) >= least(n));
        let shown = shown.unwrap_or(0);
        let start = pen.width - 9 - shown * if shown > 0 { step(shown) } else { 0 };
        let at = at.min(start - 16 - badge);

        let end = at - 8;
        let name = pen.line(left, end, if low { middle } else { middle - 10 });
        pen.text(name, &self.user, t.bold, t.text, DT_LEFT);
        let place = if low {
            pen.line(left + names[0] + 10, end, middle)
        } else {
            pen.line(left, end, middle + 12)
        };
        pen.text(place, &self.place, t.note, pen.color(0xaeaeae), DT_LEFT);
        if let Some((text, active)) = self.state {
            let shade = if active { 0x6be1bd } else { 0xc0c0c0 };
            let color = pen.color(shade);
            let area = RECT {
                top: pen.px(middle - 10),
                bottom: pen.px(middle + 10),
                ..pen.line(at, at + badge, 0)
            };
            if !t.contrast {
                block(pen.dc, area, pen.px(12), rgba(shade << 8 | 0x19));
            }
            pen.text(area, text, t.tiny, color, DT_CENTER);
        }
        for (n, (name, value)) in (0..shown).zip(&self.facts) {
            let x = start + n * step(shown);
            let half = if low { 14 } else { 20 };
            let line = RECT {
                left: pen.px(x),
                right: pen.px(x) + 1,
                top: pen.px(middle - half),
                bottom: pen.px(middle + half),
            };
            let color = if t.contrast { t.text } else { rgba(0xffffff19) };
            block(pen.dc, line, 0, color);
            let (up, down) = if low { (9, 9) } else { (11, 12) };
            let room = x + step(shown) - 6;
            let label = pen.line(x + 16, room, middle - up);
            pen.text(label, name, t.note, quiet, DT_LEFT);
            pen.text(
                pen.line(x + 16, room, middle + down),
                value,
                t.bold,
                t.text,
                DT_LEFT,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_least_place_has_room_for_the_longest_value() {
        let theme = Theme::new(96);
        let wide = |font, text| ink::measure(font, text).unwrap().0;
        for text in ["100,0\u{a0}%", "≥\u{a0}123.4 GB", "≥\u{a0}123,4 ГБ"] {
            assert!(wide(theme.bold, text) + 22 <= least(3), "{text}");
        }
        for text in ["≥\u{a0}999.9 MB/s", "≥\u{a0}999,9 МБ/с"] {
            assert!(wide(theme.bold, text) + 22 <= least(4), "{text}");
        }
        for (count, name) in [(3, "Memory"), (3, "Пам’ять"), (4, "Ввід-вивід")] {
            assert!(wide(theme.note, name) + 22 <= least(count), "{name}");
        }
    }
}
