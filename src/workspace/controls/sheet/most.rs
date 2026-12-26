//! The panel that says which programs use the most, line by line.
use super::*;
use crate::theme::{corner, row, shade, size};

/// The text of the button is the words of the line, its label for a program.
pub enum Most {
    /// The name of the panel.
    Title,
    /// What the programs below it share, with the mark of the resource. Without
    /// a colour it is no resource of its own.
    Section(char, Option<u32>),
    /// Its icon, or a common mark while it is not known, and what it uses.
    Program(Option<Rc<Surface>>, String),
    /// Said instead of programs or below them.
    Note,
}

impl PartialEq for Most {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Title, Self::Title) | (Self::Note, Self::Note) => true,
            (Self::Section(a, b), Self::Section(c, d)) => (a, b) == (c, d),
            (Self::Program(a, b), Self::Program(c, d)) => {
                let icon = |i: &Option<Rc<Surface>>| i.as_ref().map(Rc::as_ptr);
                icon(a) == icon(c) && b == d
            }
            _ => false,
        }
    }
}

/// The words of the panel start here, and its values end as far from the edge.
const LEFT: i32 = 10;
/// The words after an icon.
const NAME: i32 = 36;

impl Most {
    pub(super) fn paint(&self, pen: &Pen, r: RECT, name: &str, hot: bool) {
        let t = pen.t;
        let middle = r.bottom * 96 / pen.dpi.max(1) as i32 / 2;
        let line = |left| pen.line(left, pen.width - LEFT, middle);
        let icon = RECT {
            top: pen.px(middle - 8),
            bottom: pen.px(middle - 8) + pen.px(16),
            right: pen.px(LEFT) + pen.px(16),
            ..pen.line(LEFT, LEFT, middle)
        };
        match self {
            Self::Title => pen.text(line(LEFT), name, t.heading, t.text, DT_LEFT),
            Self::Section(mark, color) => {
                let color = color.map_or(t.muted, |color| pen.color(color));
                pen.mark(icon, *mark, 16, color);
                pen.text(line(NAME), name, t.bold, t.text, DT_LEFT);
            }
            Self::Program(image, value) => {
                let mut ink = t.text;
                if hot {
                    let fill = if t.contrast {
                        ink = t.selected_text;
                        t.hover
                    } else {
                        t.fill(shade::HOVER)
                    };
                    block(pen.dc, row(r, pen.dpi), pen.px(corner::ROW), fill);
                }
                match image {
                    Some(image) => image.icon(pen.dc, icon),
                    None => pen.mark(icon, '\u{ecaa}', 16, if hot { ink } else { t.muted }),
                }
                let mut words = line(NAME);
                pen.text(words, value, t.small, ink, DT_RIGHT);
                let used = ink::measure(t.small, value).map_or(0, |(w, _)| w + 2);
                words.right -= used + pen.px(size::GAP);
                pen.text(words, name, t.body, ink, DT_LEFT);
            }
            Self::Note => pen.text(line(LEFT), name, t.note, t.muted, DT_LEFT),
        }
    }
}
