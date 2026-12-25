//! The panel about the users of one file.
use super::*;
use crate::workspace::chrome::file_caption;

/// The checked file: a picture of it, its name and what kind of file it is.
pub struct File {
    pub picture: Option<Rc<Surface>>,
    /// The picture is the content of the file, not an icon.
    pub cover: bool,
    pub name: String,
    pub about: String,
}

impl File {
    pub(super) fn paint(&self, pen: &Pen) {
        let t = pen.t;
        let side = pen.px(76);
        let frame = RECT {
            right: side,
            bottom: side,
            ..Default::default()
        };
        let shown = self.cover
            && self
                .picture
                .as_ref()
                .is_some_and(|p| ink::picture(pen.dc, frame, pen.px(18), p, true));
        if !shown {
            let (fill, edge) = if t.contrast {
                (t.bg, t.text)
            } else {
                (rgb(0x252525), rgb(0x2d2d2d))
            };
            ink::framed(pen.dc, frame, pen.px(18), fill, edge);
            let inner = RECT {
                left: pen.px(14),
                top: pen.px(14),
                right: side - pen.px(14),
                bottom: side - pen.px(14),
            };
            match &self.picture {
                Some(icon) if !self.cover => icon.centred(pen.dc, inner),
                _ => {
                    let color = pen.color(0xc0c0c0);
                    pen.text(frame, "\u{e8a5}", t.large_symbol, color, DT_CENTER);
                }
            }
        }
        let name = pen.line(90, pen.width, 13);
        let fits = |text: &str| {
            ink::measure(t.bold, text).is_none_or(|(w, _)| w <= name.right - name.left)
        };
        let short = file_caption(&self.name, fits);
        let text = short.as_deref().unwrap_or(&self.name);
        pen.text(name, text, t.bold, t.text, DT_LEFT);
        let about = pen.line(90, pen.width, 36);
        pen.text(about, &self.about, t.note, t.faint, DT_LEFT);
    }
}

/// The distance between the middles of two facts.
pub const FACT: i32 = 32;

pub(super) fn pairs(pen: &Pen, rows: &[(&'static str, String)]) {
    for (n, (name, value)) in (0..).zip(rows) {
        fact(pen, FACT / 2 + n * FACT, name, value);
    }
}

fn fact(pen: &Pen, middle: i32, name: &str, value: &str) {
    let t = pen.t;
    let r = pen.line(0, pen.width, middle);
    pen.text(r, name, t.note, t.faint, DT_LEFT);
    let used = ink::measure(t.note, name).map_or(0, |(w, _)| w);
    let value_at = RECT {
        left: r.left + used + pen.px(16),
        ..r
    };
    pen.text(value_at, value, t.small, t.text, DT_RIGHT);
}

/// The one process that the panel is about, when all of them are in the table
/// beside it.
pub struct Chosen {
    pub icon: Option<Rc<Surface>>,
    pub glyph: (&'static str, u32),
    pub name: String,
    pub about: String,
}

impl Chosen {
    pub(super) fn paint(&self, pen: &Pen, height: i32) {
        let t = pen.t;
        let middle = height / 2;
        let icon = RECT {
            top: pen.px(middle - 16),
            bottom: pen.px(middle + 16),
            ..pen.line(0, 32, 0)
        };
        match &self.icon {
            Some(picture) => picture.centred(pen.dc, icon),
            None => {
                let (glyph, color) = self.glyph;
                pen.text(icon, glyph, t.large_symbol, pen.color(color), DT_CENTER);
            }
        }
        // Without a second line the name is beside the middle of the picture.
        let up = if self.about.is_empty() { 0 } else { 10 };
        let name = pen.line(46, pen.width, middle - up);
        pen.text(name, &self.name, t.heading, t.text, DT_LEFT);
        let about = pen.line(46, pen.width, middle + 13);
        pen.text(about, &self.about, t.note, pen.color(0xc0c0c0), DT_LEFT);
    }
}

/// Why there is no list, in the middle of its place.
pub struct Blank {
    pub mark: &'static str,
    pub color: u32,
    pub title: String,
    pub text: String,
}

impl Blank {
    pub(super) fn paint(&self, pen: &Pen, height: i32) {
        let t = pen.t;
        let mut middle = 14;
        if height >= 170 {
            if let Some(mark) = self.mark.chars().next() {
                let area = RECT {
                    top: pen.px(34),
                    bottom: pen.px(72),
                    ..pen.line(0, pen.width, 0)
                };
                pen.mark(area, mark, 37, pen.color(self.color));
            }
            middle = 112;
        }
        let title = pen.line(0, pen.width, middle);
        pen.text(title, &self.title, t.heading, t.text, DT_CENTER);
        let text = RECT {
            top: pen.px(middle + 22),
            bottom: pen.px(height),
            ..title
        };
        let align = DT_CENTER | DT_WORDBREAK | DT_NOPREFIX | DT_END_ELLIPSIS;
        ink::text(pen.dc, text, &self.text, t.body, t.muted, align);
    }
}

/// A command beside the main one.
pub(super) fn plain(pen: &Pen, r: RECT, mark: &str, name: &str, hot: bool, off: bool) {
    use crate::theme::shade;
    let t = pen.t;
    let color = if off { t.disabled(t.muted) } else { t.text };
    let fill = t.fill(if hot && !off {
        shade::BUTTON_EDGE
    } else {
        shade::BUTTON
    });
    ink::framed(pen.dc, r, pen.px(16), fill, t.edge(shade::BUTTON_EDGE));
    setting::command(pen, r, mark, name, (t.small, color));
}

/// The one command that the panel is about.
pub(super) fn primary(pen: &Pen, r: RECT, mark: &str, name: &str, hot: bool, off: bool) {
    let t = pen.t;
    let (fill, edge, color) = match (t.contrast, off) {
        (true, true) => (t.bg, t.disabled(t.muted), t.disabled(t.muted)),
        (true, false) => (t.accent, t.text, t.selected_text),
        (false, true) => {
            let fill = rgb(0x252525);
            (fill, fill, t.disabled(rgb(0x8a8a8a)))
        }
        (false, false) => {
            let fill = if hot {
                ink::blend(t.accent, rgb(0xffffff), 60)
            } else {
                t.accent
            };
            (fill, fill, rgb(0x1c1c1c))
        }
    };
    ink::framed(pen.dc, r, pen.px(16), fill, edge);
    setting::command(pen, r, mark, name, (t.strong, color));
}
