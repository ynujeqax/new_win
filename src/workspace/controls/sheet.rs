//! Painted parts of the process page on owner-drawn buttons. The button text
//! says everything that is shown, so nothing exists only as a picture.
use super::*;
use crate::{
    ink, message,
    surface::Surface,
    theme::rgb,
    workspace::chrome::{block, label, panel},
};

pub mod beside;
pub mod days;
pub mod entry;
pub mod file;
pub mod foot;
pub mod listing;
pub mod most;
pub mod properties;
pub mod session;
pub mod setting;
pub mod transfer;
pub mod week;

pub enum Sheet {
    /// The icon of a program, or a common mark while it is not known.
    Picture(Option<Rc<Surface>>),
    Tab(bool),
    Process(Process),
    /// The name of the system with its version.
    Edition(String),
    Listing(listing::Listing),
    /// A row of a list of actions, after its mark.
    Action(char),
    Week(week::Week),
    /// A resource of a process, which opens its page.
    Figure(Tile),
    /// A line of the panel beside the charts.
    Most(most::Most),
    Setting(setting::Setting),
    Transfer(transfer::Card),
    /// A transfer that has ended.
    Ended(transfer::Line),
    /// The mark of a command that removes something, and whether it stands on
    /// the side panel.
    Danger(&'static str, bool),
    /// The rest is on the side panel too.
    Primary(&'static str),
    Plain(&'static str),
    File(file::File),
    /// Advice in a frame, which leaves this much for a button at its right end.
    Advice(i32),
    /// A few facts, each with its name on the left.
    Pairs(Vec<(&'static str, String)>),
    Chosen(file::Chosen),
    Blank(file::Blank),
    /// The heading of a table on the page.
    Title,
    /// The quiet line under the title of a page.
    Note {
        /// What stands at the other end and how much lower.
        end: Option<(String, i32)>,
    },
    /// A remark below a table, after its mark.
    Remark(&'static str),
    /// The same under the title of a page, with a mark that has a colour.
    Verdict(&'static str, u32),
    Entry(entry::Entry),
    Foot(foot::Foot),
    Session(session::Session),
    Beside(beside::Beside),
    Place(beside::Place),
    Days(days::Days),
    Properties(properties::Card),
}

impl Sheet {
    /// How far the ground under the pointer stays from the left, the top, the
    /// right and the bottom edge. Nothing for what has none.
    #[cfg(test)]
    pub(super) fn lit(&self) -> Option<[i32; 4]> {
        Some(match self {
            Self::Action(_) | Self::Place(_) => [0, 1, 0, 1],
            Self::Most(most::Most::Program(..)) => [0, 1, 0, 1],
            Self::Setting(_) => [0, 4, 0, 4],
            Self::Ended(line) => [0, 4, line.buttons, 5],
            Self::Figure(_)
            | Self::Session(_)
            | Self::Danger(..)
            | Self::Primary(_)
            | Self::Plain(_) => [0; 4],
            _ => return None,
        })
    }

    /// What a card with facts has no room for on a canvas of this size.
    /// Nothing for the other parts.
    pub(super) fn cut(&self, t: &Theme, dpi: u32, (w, h): (i32, i32)) -> Option<Option<String>> {
        let Self::Entry(entry) = self else {
            return None;
        };
        let pen = Pen {
            dc: HDC::default(),
            t,
            dpi,
            width: w * 96 / dpi.max(1) as i32,
            base: panel(t),
        };
        Some(entry.cut(&pen, h))
    }

    /// Whether both look the same. A page sets them again with every reading,
    /// and they rarely change.
    pub(super) fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Foot(a), Self::Foot(b)) => a == b,
            (Self::Beside(a), Self::Beside(b)) => a == b,
            (Self::Place(a), Self::Place(b)) => a == b,
            (Self::Days(a), Self::Days(b)) => a == b,
            (Self::Entry(a), Self::Entry(b)) => a == b,
            (Self::Most(a), Self::Most(b)) => a == b,
            (Self::Note { end: a }, Self::Note { end: b }) => a == b,
            (Self::Verdict(a, b), Self::Verdict(c, d)) => (a, b) == (c, d),
            _ => false,
        }
    }
}

pub struct Tile {
    pub icon: char,
    pub color: u32,
    pub name: &'static str,
    pub value: String,
}

pub struct Process {
    pub titles: [&'static str; 3],
    pub program: Vec<(&'static str, String)>,
    /// What `rows` gave for them.
    pub rows: (i32, i32),
    /// The mark, the words and their colour.
    pub signature: (char, &'static str, u32),
    /// The first half stands on the left, the rest on the right.
    pub facts: Vec<(&'static str, String)>,
    pub file: Option<Held>,
}

/// The file that led to this process, in a block below the resources.
pub struct Held {
    pub name: String,
    pub note: &'static str,
    pub picture: Option<Rc<crate::surface::Surface>>,
}

/// Top and height of that block.
pub const HELD: (i32, i32) = (640, 69);

/// The middle of the first row and the distance to the next one. The page puts
/// its buttons at the ends of these rows.
const ROWS: (i32, i32) = (85, 48);
const DENSE: (i32, i32) = (66, 36);

/// The rows of a drawing with so many of them. A lower one has them closer
/// together, and the lowest has no room for what follows them.
pub fn rows(count: usize, height: i32) -> Option<(i32, i32)> {
    let fits = |(first, step): (i32, i32), rest| first + count as i32 * step + rest <= height;
    let dense = || fits(DENSE, 148).then_some(DENSE);
    fits(ROWS, 207).then_some(ROWS).or_else(dense)
}
/// The ends of the rows leave this much on both sides.
const LEFT: i32 = 8;
/// How many resources of a process have a tile.
pub const FIGURES: i32 = 5;

/// Where the resources start under so many rows. A lower window keeps what
/// cannot be seen in the process list.
pub fn resources(rows: usize, height: i32) -> Option<i32> {
    let y = ROWS.0 + rows as i32 * ROWS.1 + 218;
    (y + 168 <= height).then_some(y)
}

/// Between two of them.
const GAP: i32 = 18;

/// The left edge and the width of one of them.
pub fn column(n: i32, width: i32) -> (i32, i32) {
    let step = (width - 2 * LEFT + 7) / FIGURES;
    (LEFT + n * step, step - GAP)
}
/// The row whose value is a command.
const COMMAND: usize = 1;
const VALUE: i32 = 204;
const BUTTON: i32 = 50;

struct Pen<'a> {
    dc: HDC,
    t: &'a Theme,
    dpi: u32,
    width: i32,
    /// What it stands on.
    base: COLORREF,
}

impl Pen<'_> {
    fn px(&self, v: i32) -> i32 {
        pixels(v, self.dpi)
    }

    fn color(&self, value: u32) -> COLORREF {
        if self.t.contrast {
            self.t.text
        } else {
            rgb(value)
        }
    }

    /// A box around the middle of a line, all without the scale of the display.
    fn line(&self, left: i32, right: i32, middle: i32) -> RECT {
        RECT {
            left: self.px(left),
            right: self.px(right),
            top: self.px(middle - 13),
            bottom: self.px(middle + 13),
        }
    }

    fn text(&self, r: RECT, text: &str, font: HFONT, color: COLORREF, align: DRAW_TEXT_FORMAT) {
        label(self.dc, r, text, font, color, align);
    }

    /// An icon of this side in the middle of a box.
    fn mark(&self, r: RECT, glyph: char, side: i32, color: COLORREF) {
        let mut text = [0; 4];
        let glyph = glyph.encode_utf8(&mut text);
        let look = (self.t.symbol, self.px(side));
        ink::mark(self.dc, r, glyph, look, color, DT_CENTER);
    }

    fn rule(&self, left: i32, right: i32, y: i32) {
        self.line_of(left, right, y, crate::theme::shade::LINE);
    }

    fn line_of(&self, left: i32, right: i32, y: i32, color: u32) {
        let r = RECT {
            left: self.px(left),
            right: self.px(right),
            top: self.px(y),
            bottom: self.px(y) + 1,
        };
        block(self.dc, r, 0, self.t.edge(color));
    }
}

impl Process {
    fn paint(&self, pen: &Pen, height: i32) {
        let t = pen.t;
        let right = pen.width - LEFT;
        let title = |text: &str, middle| {
            let r = pen.line(LEFT, right, middle);
            pen.text(r, text, t.bold, t.text, DT_LEFT);
        };
        // The first title, the space before and after the second, and the facts.
        let [top, before, after, fact] = if self.rows == ROWS {
            [38, 17, 45, 36]
        } else {
            [28, 8, 34, 28]
        };
        title(self.titles[0], top);
        let (mut y, step) = self.rows;
        for (n, (name, value)) in self.program.iter().enumerate() {
            let r = pen.line(LEFT, VALUE - 10, y);
            pen.text(r, name, t.body, t.faint, DT_LEFT);
            let r = pen.line(VALUE, right - BUTTON, y);
            // The dash for no command is the same as in the other rows.
            let code = n == COMMAND && value != "—";
            let font = if code { t.mono } else { t.body };
            pen.text(r, value, font, t.text, DT_LEFT);
            pen.rule(LEFT, right, y + step / 2 - 1);
            y += step;
        }

        y += before;
        title(self.titles[1], y);
        let (glyph, words, color) = self.signature;
        let color = pen.color(color);
        let mark = pen.line(VALUE, VALUE + 26, y);
        pen.mark(mark, glyph, 19, color);
        let r = pen.line(VALUE + 32, right, y);
        pen.text(r, words, t.strong, color, DT_LEFT);

        y += after;
        let half = self.facts.len().div_ceil(2);
        let middle = LEFT + (right - LEFT) * 579 / 1308;
        for (n, (name, value)) in self.facts.iter().enumerate() {
            let (from, to) = if n < half {
                (LEFT, middle)
            } else {
                (middle + if pen.width < 700 { 40 } else { 100 }, right - 4)
            };
            let row = (n % half) as i32;
            let r = pen.line(from, to, y + fact * row);
            pen.text(r, name, t.body, t.faint, DT_LEFT);
            let used = ink::measure(t.body, name).map_or(0, |(w, _)| w);
            let r = RECT {
                left: r.left + used + pen.px(12),
                ..r
            };
            pen.text(r, value, t.strong, t.text, DT_RIGHT);
            if row + 1 < half as i32 {
                pen.line_of(from, to, y + fact * row + fact / 2, 0xffffff0f);
            }
        }

        let Some(y) = resources(self.program.len(), height) else {
            return;
        };
        pen.rule(LEFT, right, y);
        title(self.titles[2], y + 40);
        for n in 1..FIGURES {
            let (x, _) = column(n, pen.width);
            let line = RECT {
                left: pen.px(x),
                right: pen.px(x) + 1,
                top: pen.px(y + 76),
                bottom: pen.px(y + 146),
            };
            block(pen.dc, line, 0, t.edge(crate::theme::shade::STRONG_LINE));
        }

        if let Some(file) = &self.file {
            let (top, high) = HELD;
            let frame = RECT {
                left: pen.px(LEFT - 1),
                right: pen.px(right + 1),
                top: pen.px(top),
                bottom: pen.px(top + high),
            };
            ink::framed(
                pen.dc,
                frame,
                pen.px(20),
                t.edge(0xffcc8009),
                t.edge(0xffcc8030),
            );
            let picture = RECT {
                left: pen.px(20),
                right: pen.px(65),
                top: pen.px(top + 12),
                bottom: pen.px(top + 57),
            };
            let drawn = file.picture.as_ref();
            if !drawn.is_some_and(|image| ink::picture(pen.dc, picture, pen.px(14), image, true)) {
                pen.mark(picture, '\u{e8a5}', 24, t.muted);
            }
            let line = |middle| pen.line(81, right - 220, top + middle);
            pen.text(line(24), &file.name, t.value, t.text, DT_LEFT);
            pen.text(line(45), file.note, t.note, t.muted, DT_LEFT);
        }
    }
}

/// A low one has the version beside the name.
fn edition(pen: &Pen, height: i32, name: &str, version: &str) {
    let t = pen.t;
    let first = pen.line(0, pen.width, 17);
    let area = RECT {
        top: first.top - pen.px(4),
        bottom: first.bottom + pen.px(4),
        ..first
    };
    pen.text(area, name, t.edition, t.text, DT_LEFT);
    let mut below = pen.line(0, pen.width, 48);
    if height < 48 {
        let used = ink::measure(t.edition, name).map_or(0, |(w, _)| w);
        below = RECT {
            left: used + pen.px(20),
            ..pen.line(0, pen.width, 19)
        };
    }
    pen.text(below, version, t.body, t.muted, DT_LEFT);
}

impl Tile {
    fn figure(&self, pen: &Pen, r: RECT, hot: bool) {
        let t = pen.t;
        if hot {
            let fill = if t.contrast { t.hover } else { rgb(0x252525) };
            block(pen.dc, r, pen.px(16), fill);
        }
        let (ink, quiet, tint) = match (t.contrast, hot) {
            (true, true) => (t.selected_text, t.selected_text, t.selected_text),
            (true, false) => (t.text, t.text, t.text),
            _ => (t.text, t.muted, rgb(self.color)),
        };
        // A narrow window keeps the words and the number.
        let (narrow, bare) = (pen.width < 150, pen.width < 110);
        let end = pen.width - if narrow { 2 } else { 34 };
        // It starts after the line between two of them.
        if !bare {
            pen.mark(pen.line(12, 32, 21), self.icon, 16, tint);
        }
        let left = match (narrow, bare) {
            (_, true) => 15,
            (true, _) => 36,
            _ => 42,
        };
        let name = pen.line(left, end, 21);
        pen.text(name, self.name, t.note, quiet, DT_LEFT);
        let mut value = pen.line(15, end, if narrow { 51 } else { 57 });
        (value.top, value.bottom) = (value.top - pen.px(3), value.bottom + pen.px(3));
        let font = if narrow { t.heading } else { t.reading };
        pen.text(value, &self.value, font, ink, DT_LEFT);
        if !narrow {
            let arrow = pen.line(pen.width - 33, pen.width - 13, 50);
            pen.mark(arrow, '\u{e76c}', 16, quiet);
        }
    }
}

impl Sheet {
    pub(super) fn paint(
        &self,
        info: &DRAWITEMSTRUCT,
        name: &str,
        t: &Theme,
        dpi: u32,
        hot: bool,
        focus: bool,
    ) {
        let r = info.rcItem;
        let off = info.itemState.0 & ODS_DISABLED.0 != 0;
        message::buffered(info.hDC, (r.right, r.bottom), |dc| {
            ink::together(dc, r, || {
                let logical = |v: i32| v * 96 / dpi.max(1) as i32;
                let base = match self {
                    Self::Most(_)
                    | Self::Danger(_, true)
                    | Self::Primary(_)
                    | Self::Plain(_)
                    | Self::File(_)
                    | Self::Pairs(_)
                    | Self::Chosen(_)
                    | Self::Blank(_)
                        if !t.contrast =>
                    {
                        rgb(0x1d1d1d)
                    }
                    _ => panel(t),
                };
                let pen = Pen {
                    dc,
                    t,
                    dpi,
                    width: logical(r.right),
                    base,
                };
                block(dc, r, 0, base);
                match self {
                    Self::Picture(Some(image)) => {
                        ink::picture(dc, r, pen.px(8), image, false);
                    }
                    Self::Picture(None) => {
                        let color = pen.color(0xc0c0c0);
                        pen.text(r, "\u{ecaa}", t.symbol, color, DT_CENTER);
                    }
                    Self::Tab(active) => {
                        let (font, color) = match active {
                            true => (t.value, t.accent),
                            false if hot => (t.body, t.text),
                            false => (t.body, t.muted),
                        };
                        // The words stand a little above the middle.
                        let words = RECT {
                            bottom: r.bottom - pen.px(2),
                            ..r
                        };
                        pen.text(words, name, font, color, DT_CENTER);
                        if *active {
                            let wide = ink::measure(font, name).map_or(r.right, |(w, _)| w);
                            let left = (r.right - wide).max(0) / 2;
                            let line = RECT {
                                left,
                                right: r.right - left,
                                top: r.bottom - pen.px(2),
                                bottom: r.bottom,
                            };
                            block(dc, line, pen.px(2), t.accent);
                        }
                    }
                    Self::Process(process) => process.paint(&pen, logical(r.bottom)),
                    Self::Edition(version) => edition(&pen, logical(r.bottom), name, version),
                    Self::Listing(listing) => listing.paint(&pen),
                    Self::Action(mark) => listing::action(&pen, r, *mark, name, hot),
                    Self::Week(week) => week.paint(&pen),
                    Self::Figure(tile) => tile.figure(&pen, r, hot),
                    Self::Most(line) => line.paint(&pen, r, name, hot),
                    Self::Setting(line) => line.paint(info, &pen, hot, off),
                    Self::Transfer(card) => card.paint(&pen, r),
                    Self::Ended(line) => line.paint(&pen, r, hot),
                    Self::Danger(mark, _) => setting::danger(&pen, r, mark, name, hot, off),
                    Self::Primary(mark) => file::primary(&pen, r, mark, name, hot, off),
                    Self::Plain(mark) => file::plain(&pen, r, mark, name, hot, off),
                    Self::File(file) => file.paint(&pen),
                    Self::Pairs(rows) => file::pairs(&pen, rows),
                    Self::Chosen(chosen) => chosen.paint(&pen, logical(r.bottom)),
                    Self::Blank(blank) => blank.paint(&pen, logical(r.bottom)),
                    Self::Title => {
                        let line = pen.line(2, pen.width, 16);
                        pen.text(line, name, t.heading, t.text, DT_LEFT);
                    }
                    Self::Note { end } => {
                        let line = |lower: i32| RECT {
                            top: pen.px(lower),
                            bottom: pen.px(20 + lower),
                            right: r.right - pen.px(5),
                            ..r
                        };
                        pen.text(line(0), name, t.body, t.faint, DT_LEFT);
                        if let Some((end, lower)) = end {
                            pen.text(line(*lower), end, t.note, t.faint, DT_RIGHT);
                        }
                    }
                    Self::Advice(button) => {
                        ink::framed(dc, r, pen.px(18), t.edge(0xffffff06), t.edge(0xffffff13));
                        let color = pen.color(0xffca89);
                        pen.mark(pen.line(12, 32, 27), '\u{e946}', 16, color);
                        let line = pen.line(40, pen.width - button, 27);
                        let room = line.right - line.left;
                        if ink::measure(t.body, name).is_none_or(|(w, _)| w <= room) {
                            pen.text(line, name, t.body, t.soft, DT_LEFT);
                        } else {
                            let step = pen.px(18);
                            let high = ink::paragraph_height(t.body, name, room, step);
                            let area = RECT {
                                top: (r.bottom - high.unwrap_or(step)).max(0) / 2,
                                bottom: r.bottom,
                                ..line
                            };
                            ink::paragraph(dc, area, name, t.body, t.soft, step, 0);
                        }
                    }
                    Self::Remark(mark) => {
                        let mut line = r;
                        if !mark.is_empty() {
                            line.left = pen.px(25);
                            let mark_area = RECT {
                                right: pen.px(16),
                                ..r
                            };
                            let look = (t.small_symbol, pen.px(15));
                            ink::mark(dc, mark_area, mark, look, t.muted, DT_CENTER);
                        }
                        pen.text(line, name, t.note, t.faint, DT_LEFT);
                    }
                    Self::Verdict(mark, color) => {
                        let glyph = mark.chars().next().unwrap_or(' ');
                        pen.mark(pen.line(0, 16, 10), glyph, 15, pen.color(*color));
                        pen.text(pen.line(23, pen.width, 10), name, t.body, t.muted, DT_LEFT);
                    }
                    Self::Entry(entry) => entry.paint(&pen, r),
                    Self::Foot(foot) => foot.paint(&pen, r, name),
                    Self::Session(session) => session.paint(&pen, r, hot),
                    Self::Beside(beside) => beside.paint(&pen, logical(r.bottom)),
                    Self::Place(place) => place.paint(&pen, logical(r.bottom), hot),
                    Self::Days(days) => days.paint(&pen, r),
                    Self::Properties(card) => {
                        let focused = info.itemState.0 & ODS_FOCUS.0 != 0;
                        // The card has an outline of its own.
                        return card.paint(&pen, r, focused, focus);
                    }
                }
                if focus {
                    ink::ring(dc, r, pen.px(12), pen.px(2), t.accent);
                    if let Self::Primary(_) = self {
                        // The button has the colour of the ring.
                        let inside = pen.px(2);
                        let gap = RECT {
                            left: r.left + inside,
                            top: r.top + inside,
                            right: r.right - inside,
                            bottom: r.bottom - inside,
                        };
                        ink::ring(dc, gap, pen.px(12), pen.px(2), t.bg);
                    }
                }
            })
        });
    }
}
