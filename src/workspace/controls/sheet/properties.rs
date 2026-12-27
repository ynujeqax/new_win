//! The card with all that is known about an item, over its folder. It has the
//! look of the quick look, but only as much height as its facts need.
use super::*;
use crate::{
    theme::{corner, rgba, shade, size},
    workspace::{
        chrome::{Shown, emblem, file_caption},
        controls::picture::{self, Layout, TOP},
    },
};
use std::{cell::Cell, rc::Weak};

const WIDTH: i32 = 560;
/// To the edges of the window.
const MARGIN: i32 = 16;
/// The height of a card with every group. A window is divided by it, so the
/// top of the card stays where it is while its facts come and go.
const USUAL: i32 = 620;

/// The name with its picture, down to the line under it.
const HEAD: i32 = 86;
/// The least of a card: both lines, the head and the commands.
const AROUND: i32 = HEAD + 1 + 1 + size::TOOLS;
const EDGE: i32 = size::INNER;
const SIGN: i32 = 50;
const NAME: i32 = EDGE + SIGN + 14;
/// Where the values start.
const VALUE: i32 = 162;

/// One fact, and what every other line of a long value adds to it.
pub const STEP: i32 = 29;
const LINE: i32 = 18;
/// A longer value is cut in its middle.
const LINES: i32 = 3;
const HEADING: i32 = 26;

/// The name of a fact and its value. Without a name it is a quiet remark, and
/// without a value a place for what is still being read.
pub type Fact = (&'static str, String);

/// Facts of one sort. A group of one line needs no heading.
pub struct Group {
    pub title: &'static str,
    pub facts: Vec<Fact>,
}

enum Part {
    Rule,
    Heading(&'static str),
    Fact {
        name: &'static str,
        value: String,
        lines: i32,
    },
}

/// The groups one below another, all in logical units.
pub struct Body {
    parts: Vec<(i32, Part)>,
    height: i32,
}

/// A path can go on in the next line after each of its folders.
fn breakable(path: &str) -> String {
    path.replace('\\', "\\\u{200b}")
}

/// A path loses folders from its middle, everything else loses letters.
fn shorten(text: &str, fits: impl Fn(&str) -> bool) -> Option<String> {
    if fits(text) {
        return None;
    }
    let (start, path) = text.split_at(text.len() - text.trim_start_matches('\\').len());
    let names: Vec<_> = path.split('\\').collect();
    let with = |head: usize, tail: usize| {
        if head + tail >= names.len() {
            return None;
        }
        let [head, tail] = [&names[..head], &names[names.len() - tail..]].map(|n| n.join("\\"));
        Some(format!("{start}{head}\\…\\{tail}")).filter(|short| fits(short))
    };
    let mut best = with(1, 1).or_else(|| file_caption(text, &fits))?;
    let (mut head, mut tail) = (1, 1);
    // Both ends take one folder after another while there is room.
    loop {
        let before = head + tail;
        if let Some(short) = with(head, tail + 1) {
            (best, tail) = (short, tail + 1);
        }
        if let Some(short) = with(head + 1, tail) {
            (best, head) = (short, head + 1);
        }
        if head + tail == before {
            return Some(best);
        }
    }
}

/// The value as it is drawn between both edges, and its number of lines.
fn wrap(value: String, left: i32, right: i32) -> (String, i32) {
    let lines = |text: &str| {
        themed(|t, dpi, _| {
            let (room, line) = (pixels(right, dpi) - pixels(left, dpi), pixels(LINE, dpi));
            // The same width can be a pixel less at another place.
            let room = room - 1;
            // Without a measure the line ends with an ellipsis.
            ink::paragraph_height(t.small, &breakable(text), room, line)
                .map_or(1, |height| (height + line / 2) / line.max(1))
        })
    };
    let short = shorten(&value, |text| lines(text) <= LINES).unwrap_or(value);
    match lines(&short) {
        0 | 1 => (short, 1),
        n => (breakable(&short), n),
    }
}

impl Body {
    pub fn new(groups: Vec<Group>, width: i32) -> Self {
        let mut parts = Vec::new();
        let mut y = 0;
        for group in groups {
            if y > 0 {
                parts.push((y, Part::Rule));
            }
            if group.title.is_empty() {
                y += 9;
            } else {
                parts.push((y + 13, Part::Heading(group.title)));
                y += 13 + HEADING;
            }
            for (name, value) in group.facts {
                let left = if name.is_empty() { EDGE } else { VALUE };
                let (value, lines) = wrap(value, left, width - EDGE);
                parts.push((y, Part::Fact { name, value, lines }));
                y += STEP + (lines - 1) * LINE;
            }
            y += 9;
        }
        Self { parts, height: y }
    }
}

/// As thick everywhere, also between two whole pixels.
fn rule(pen: &Pen, r: RECT) {
    let bottom = r.top + pen.px(1);
    block(pen.dc, RECT { bottom, ..r }, 0, pen.t.edge(shade::LINE));
}

pub struct Card {
    pub layout: Layout,
    pub name: String,
    pub kind: String,
    pub picture: (Shown, Weak<Surface>),
    /// Without a picture.
    pub mark: (&'static str, u32),
    pub body: Body,
    /// How far the body is scrolled.
    pub offset: i32,
    /// The darker window around the card.
    pub behind: Option<Rc<Surface>>,
    /// The focus has been on another control. It starts here, where it needs
    /// no mark.
    pub left: Rc<Cell<bool>>,
}

impl Card {
    /// How wide a card is in a window of this width.
    pub fn width(window: i32) -> i32 {
        (window - 2 * MARGIN).clamp(1, WIDTH)
    }

    pub fn layout((w, h): (i32, i32), dpi: u32, body: &Body) -> Layout {
        let width = Self::width(w);
        let room = h - TOP - 2 * MARGIN;
        let y = TOP + MARGIN + (room - USUAL).max(0) / 2;
        let most = (h - MARGIN - y).max(AROUND + 1);
        Layout {
            x: (w - width) / 2,
            y,
            width,
            height: (AROUND + body.height).min(most),
            side: 0,
            dpi,
            full: false,
        }
    }

    /// How much of the body is on show, and how far it can be scrolled.
    pub fn room(layout: Layout, body: &Body) -> (i32, i32) {
        let room = layout.height - AROUND;
        (room, (body.height - room).max(0))
    }

    /// The top of the commands under the facts.
    pub fn foot(layout: Layout) -> i32 {
        layout.y + layout.height - size::TOOLS + (size::TOOLS - size::BUTTON) / 2
    }

    /// `marked` is a focus that the keyboard has moved.
    pub(super) fn paint(&self, pen: &Pen, r: RECT, focused: bool, marked: bool) {
        let (t, l) = (pen.t, self.layout);
        if !focused {
            self.left.set(true);
        }
        let ground = if t.contrast { t.bg } else { rgb(picture::CARD) };
        let line = |y| rule(pen, l.rect(0, y, l.width, 1));
        picture::around(pen.dc, r, self.behind.as_deref(), t, l.dpi);
        block(pen.dc, l.body(), pen.px(corner::SHEET), ground);
        self.head(pen);
        line(HEAD);
        let (room, limit) = Self::room(l, &self.body);
        // What is scrolled away ends at both lines.
        let body = l.rect(0, HEAD + 1, l.width, room);
        ink::together(pen.dc, body, || self.facts(pen, room));
        if limit > 0 {
            let track = room - 12;
            let high = (track * room / self.body.height).clamp(size::THUMB.min(track), track);
            let y = HEAD + 1 + 6 + (track - high) * self.offset / limit;
            let thumb = l.rect(l.width - 9, y, size::SCROLL, high);
            block(pen.dc, thumb, pen.px(size::SCROLL), t.edge(shade::THUMB));
        }
        line(l.height - size::TOOLS - 1);
        picture::outline(pen.dc, l, t, marked && self.left.get());
    }

    fn head(&self, pen: &Pen) {
        let (t, l) = (pen.t, self.layout);
        let picture = self.picture.1.upgrade();
        let shown = (self.picture.0, picture.as_deref());
        let sign = l.rect(EDGE, EDGE, SIGN, SIGN);
        let round = pen.px(corner::CELL);
        emblem(pen.dc, sign, round, shown, self.mark, "", (t, l.dpi));
        // The button that closes the card stands at the end of this line.
        let name = l.rect(NAME, 19, l.width - NAME - 52, 24);
        let room = name.right - name.left;
        let fits = |text: &str| ink::measure(t.name, text).is_none_or(|(w, _)| w <= room);
        let short = file_caption(&self.name, fits);
        let text = short.as_deref().unwrap_or(&self.name);
        pen.text(name, text, t.name, t.text, DT_LEFT);
        let kind = l.rect(NAME, 45, l.width - NAME - EDGE, 20);
        pen.text(kind, &self.kind, t.note, t.muted, DT_LEFT);
    }

    fn facts(&self, pen: &Pen, room: i32) {
        let (t, l) = (pen.t, self.layout);
        let right = l.width - EDGE;
        let area = |x, y, right, high| l.rect(x, HEAD + 1 + y, right - x, high);
        for (y, part) in &self.body.parts {
            let y = y - self.offset;
            match part {
                _ if y >= room => break,
                Part::Rule => rule(pen, area(EDGE, y, right, 1)),
                Part::Heading(title) => {
                    let r = area(EDGE, y, right, HEADING);
                    pen.text(r, title, t.bold, t.text, DT_LEFT);
                }
                Part::Fact { name, value, lines } => {
                    let r = area(EDGE, y, VALUE - 8, STEP);
                    pen.text(r, name, t.note, t.faint, DT_LEFT);
                    let (left, ink) = match name.is_empty() {
                        true => (EDGE, t.muted),
                        false => (VALUE, t.text),
                    };
                    if value.is_empty() && t.contrast {
                        pen.text(area(left, y, right, STEP), "…", t.small, ink, DT_LEFT);
                    } else if value.is_empty() {
                        // It is still read. The bars are not all as wide.
                        let wide = 64 + name.len() as i32 % 5 * 14;
                        let bar = l.rect(left, HEAD + 1 + y + (STEP - 8) / 2, wide, 8);
                        ink::rounded(pen.dc, bar, pen.px(8), rgba(0xffffff1c));
                    } else if *lines > 1 {
                        let top = y + (STEP - LINE + 1) / 2;
                        let r = area(left, top, right, lines * LINE);
                        ink::paragraph(pen.dc, r, value, t.small, ink, pen.px(LINE), 0);
                    } else {
                        pen.text(area(left, y, right, STEP), value, t.small, ink, DT_LEFT);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::{Surface, window::Window};

    #[test]
    fn a_long_path_takes_its_lines_and_is_cut_only_in_its_middle() {
        let win = Window::isolated(Surface::Files).unwrap();
        win.resize_hidden(1184, 896).unwrap();
        let fact = |value: &str| vec![("Location", value.to_owned()), ("Next", "1".into())];
        let path = |folders| format!("C:\\{}end", "Folder of files\\".repeat(folders));
        for (folders, lines, whole) in [(1, 1, true), (6, 2, true), (60, LINES, false)] {
            let facts = fact(&path(folders));
            let body = Body::new(
                vec![Group {
                    title: "General",
                    facts,
                }],
                WIDTH,
            );
            let [
                _,
                (
                    first,
                    Part::Fact {
                        value, lines: n, ..
                    },
                ),
                (next, _),
            ] = &body.parts[..]
            else {
                panic!()
            };
            assert_eq!(*n, lines, "{value}");
            assert_eq!(*next, first + STEP + (n - 1) * LINE);
            assert_eq!(body.height, next + STEP + 9);
            let value = value.replace('\u{200b}', "");
            assert_eq!(value == path(folders), whole);
            assert!(value.starts_with("C:") && value.ends_with("end"));
            assert_eq!(value.matches('…').count(), usize::from(!whole), "{value}");
            // Whole folders are left out, and as many stay before as after.
            if let Some((head, tail)) = value.split_once("\\…\\") {
                let [head, tail] = [head, tail].map(|end| end.matches("Folder of files").count());
                assert!(head > 0 && head.abs_diff(tail) <= 1, "{value}");
            } else {
                assert!(whole, "{value}");
            }
        }
    }

    #[test]
    fn a_path_gives_up_folders_and_only_then_letters() {
        let cut = |path: &str, most: usize| shorten(path, |t| t.chars().count() <= most);
        assert_eq!(cut(r"C:\one\two", 10), None);
        let long = r"C:\one\two\a very long folder\last";
        assert_eq!(cut(long, 20).unwrap(), r"C:\one\two\…\last");
        assert_eq!(cut(long, 9).unwrap(), r"C:\…\last");
        assert_eq!(
            cut(r"\\server\share\one\two", 17).unwrap(),
            r"\\server\…\two"
        );
        // There is no room for the last folder.
        let short = cut(long, 8).unwrap();
        assert!(
            short.starts_with(r"C:\") && short.ends_with("st"),
            "{short}"
        );
        assert_eq!(cut("abcdefghijkl", 6).unwrap().matches('…').count(), 1);
    }
}
