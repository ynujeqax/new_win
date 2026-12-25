//! One line of a settings page. The whole line is the button.
use super::*;
use crate::theme::shade;

pub struct Setting {
    pub icon: char,
    pub name: String,
    pub note: String,
    pub end: End,
    /// Nothing follows in its group.
    pub last: bool,
}

pub enum End {
    Switch(bool),
    Choice(String),
}

/// The width of the field of a choice.
const FIELD: i32 = 168;
/// From both ends of the button to the icon and to the field. Only the light
/// under the mouse is wider.
pub const EDGE: i32 = 10;
/// Where the words begin, and their distance from the field.
const WORDS: (i32, i32) = (EDGE + 43, 16);

/// What a line of this width leaves for its explanation.
#[cfg(test)]
pub fn note_room(width: i32) -> i32 {
    width - EDGE - FIELD - WORDS.0 - WORDS.1
}

impl Setting {
    pub(super) fn paint(&self, pen: &Pen, r: RECT, hot: bool, off: bool) {
        let t = pen.t;
        let height = r.bottom * 96 / pen.dpi.max(1) as i32;
        let (middle, right) = (height / 2, pen.width - EDGE);
        let text = if off { t.disabled(t.muted) } else { t.text };
        let quiet = match off {
            true => t.disabled(rgb(0x838383)),
            false => t.faint,
        };
        if hot && !off && !t.contrast {
            let line = RECT {
                bottom: r.bottom - pen.px(4),
                top: pen.px(4),
                ..r
            };
            block(pen.dc, line, pen.px(20), ink::blend(panel(t), t.text, 8));
        }
        if !self.last {
            pen.rule(EDGE, right, height - 1);
        }
        // The rule belongs to the line above the next one.
        let middle = middle - 2;
        let (icon, side, left) = (EDGE, 18, WORDS.0);
        let color = if off { text } else { t.muted };
        let mark = pen.line(icon, icon + side, middle);
        pen.mark(mark, self.icon, side, color);

        let field = match &self.end {
            End::Switch(_) => 32,
            End::Choice(_) => FIELD,
        };
        // A low line keeps its two texts together, away from the rules.
        let (up, down) = if height < 46 { (8, 9) } else { (10, 11) };
        let end = right - field - WORDS.1;
        // Two lines need 40. A screen reader still hears the note.
        let short = height < 40;
        let name = pen.line(left, end, if short { middle } else { middle - up });
        pen.text(name, &self.name, t.medium, text, DT_LEFT);
        if !short {
            let note = pen.line(left, end, middle + down);
            pen.text(note, &self.note, t.body, quiet, DT_LEFT);
        }

        // Fields of low lines must not touch.
        let half = 16.min(middle - 3);
        let field = RECT {
            left: pen.px(right - field),
            right: pen.px(right),
            top: pen.px(middle - half),
            bottom: pen.px(middle + half + 1),
        };
        match &self.end {
            End::Choice(value) => {
                let (fill, edge) = if t.contrast {
                    (t.bg, t.text)
                } else {
                    let share = if hot && !off {
                        0xffffff19
                    } else {
                        shade::BUTTON
                    };
                    (t.edge(share), t.edge(shade::BUTTON_EDGE))
                };
                ink::framed(pen.dc, field, pen.px(16), fill, edge);
                let wide = ink::measure(t.small, value).map_or(0, |(w, _)| w);
                let room = field.right - field.left - wide - pen.px(23);
                let left = field.left + room.max(0) / 2;
                let mark = RECT {
                    left,
                    right: left + pen.px(16),
                    ..field
                };
                pen.mark(mark, '\u{e70d}', 16, text);
                let value_at = RECT {
                    left: mark.right + pen.px(7),
                    ..field
                };
                pen.text(value_at, value, t.small, text, DT_LEFT);
            }
            End::Switch(on) => {
                let top = pen.px(middle - 9);
                let track = RECT {
                    top,
                    bottom: top + pen.px(18),
                    ..field
                };
                let edge = if off { quiet } else { t.accent };
                let (fill, edge, knob) = match on {
                    true if off || t.contrast => (edge, edge, panel(t)),
                    true => (edge, edge, rgb(0x222222)),
                    false if t.contrast => (t.bg, t.text, quiet),
                    false => (t.edge(0xffffff15), t.edge(0xffffff45), quiet),
                };
                ink::framed(pen.dc, track, pen.px(18), fill, edge);
                let left = if *on {
                    track.right - pen.px(15)
                } else {
                    track.left + pen.px(3)
                };
                let knob_at = RECT {
                    left,
                    right: left + pen.px(12),
                    top: top + pen.px(3),
                    bottom: top + pen.px(15),
                };
                block(pen.dc, knob_at, pen.px(12), knob);
            }
        }
    }
}

/// A command that removes something, with its mark.
pub(super) fn danger(pen: &Pen, r: RECT, mark: &str, name: &str, hot: bool, off: bool) {
    let t = pen.t;
    let color = if off {
        t.disabled(t.muted)
    } else {
        pen.color(0xff96a0)
    };
    let (fill, edge) = if t.contrast {
        (t.bg, color)
    } else if off {
        // Only a command that works is red.
        (pen.base, t.edge(crate::theme::shade::BUTTON_EDGE))
    } else {
        let fill = ink::blend(pen.base, rgb(0xff6575), if hot { 34 } else { 13 });
        (fill, ink::blend(pen.base, rgb(0xff929d), 68))
    };
    ink::framed(pen.dc, r, pen.px(16), fill, edge);
    command(pen, r, mark, name, (t.small, color));
}

/// A centred name with its mark, when it has one.
pub(super) fn command(
    pen: &Pen,
    r: RECT,
    mark: &str,
    name: &str,
    (font, color): (HFONT, COLORREF),
) {
    let room = if mark.is_empty() { 0 } else { pen.px(23) };
    let wide = ink::measure(font, name).map_or(0, |(w, _)| w);
    let left = ((r.right - wide - room) / 2).max(pen.px(8));
    let icon = RECT {
        left,
        right: left + pen.px(16),
        ..r
    };
    if let Some(mark) = mark.chars().next() {
        pen.mark(icon, mark, 16, color);
    }
    let text = RECT {
        left: left + room,
        right: r.right - pen.px(4),
        ..r
    };
    pen.text(text, name, font, color, DT_LEFT);
}
