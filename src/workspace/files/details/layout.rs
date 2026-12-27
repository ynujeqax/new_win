//! Coordinates are logical pixels. Keep the native buttons alive while
//! switching rows, so a late image cannot steal focus or reset a scroll.
use super::*;
use crate::theme::size;

/// A row with a bar below its words, and one without it.
const PART: i32 = 40;
const ROW: i32 = size::NAV;
const TITLE: i32 = 26;
/// The title and the line of counts above the rows of a folder.
const COUNTED: i32 = 48;
/// A line of a text, and the edges of its card together.
const LINE: i32 = 18;
const CARD: i32 = 24;

/// The rows of a folder that is still read.
pub(super) const LATE_ROWS: usize = 3;

/// What is under the fields.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum End {
    #[default]
    Free,
    /// The file has a quick preview.
    View,
    /// The file could not be removed.
    Retry,
}

/// What the room below the fields is used for.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Fill {
    #[default]
    None,
    /// The kinds of files in the open folder, and its largest files. One of
    /// the kinds can be no button.
    Makeup {
        parts: usize,
        plain: Option<usize>,
        largest: usize,
    },
    /// The first rows of a chosen folder, and how many it has.
    Inside { rows: usize, all: usize },
    /// The same while the folder is read.
    Late,
    /// The first lines of a text.
    Lines(usize),
}

// Selection changes update native values every time. Move the controls
// only if the field list or scroll changed, or the window was laid out.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Shape {
    pub first: usize,
    pub chosen: bool,
    pub folder: bool,
    /// The file has a picture of its own, or it is being read.
    pub pictured: bool,
    pub end: End,
    pub fill: Fill,
    /// The widths of the two buttons with words.
    pub view: i32,
    pub all: i32,
    /// The width of the label with its arrow.
    pub label: i32,
    pub uk: bool,
    /// The last part says whether the value is still read.
    pub fields: [Option<(u16, &'static str, bool)>; (PICTURE - DETAIL_KEY) as usize],
}

impl Shape {
    pub(super) fn of(fields: &[Field]) -> Self {
        let shape = Self {
            fields: std::array::from_fn(|i| fields.get(i).map(|f| (f.id, f.title, f.waits))),
            ..Default::default()
        };
        debug_assert!(fields.len() <= shape.fields.len());
        shape
    }
}

/// How many of the known rows have a place where `fit` rows have room, and
/// whether a line below them tells about the others.
fn first_rows(fit: usize, known: usize, all: usize) -> (usize, bool) {
    if all <= known && all <= fit {
        (all, false)
    } else if fit < 2 {
        (0, false)
    } else {
        (known.min(fit - 1), true)
    }
}

struct Layout<'a> {
    win: &'a Window,
    used: [bool; PICTURE as usize],
    shape: Shape,
    /// The bars in the places of the values that are still read.
    bars: Vec<(u16, Bar)>,
    strength: u8,
}

impl Layout<'_> {
    fn put(&mut self, id: u16, [x, y, w, h]: [i32; 4]) {
        self.used[id as usize] = true;
        self.win.place(id, x, y, w, h);
    }

    fn label(&mut self, id: u16, kind: Text, rect: [i32; 4]) {
        self.win.lettering(id, kind);
        self.put(id, rect);
    }

    fn late(&mut self, id: u16, bar: Bar, rect: [i32; 4]) {
        self.bars.push((id, bar));
        self.label(id, Text::Waits(bar, self.strength), rect);
    }

    /// A value, or a bar in its place. The bars are not all as wide, so they
    /// look like values.
    fn value(&mut self, field: &Field, kind: Text, bar: fn(i32) -> Bar, rect: [i32; 4]) {
        if field.waits {
            let wide = [58, 44, 66, 82][field.id as usize % 4];
            self.late(field.id, bar(wide), rect);
        } else {
            self.label(field.id, kind, rect);
        }
    }

    /// The label as a button. Its arrow ends in line with the values above it.
    fn choice(&mut self, [x, y, w]: [i32; 3], high: i32) {
        let wide = self.shape.label.min(w - 119 + 16);
        self.put(DETAIL_LABEL, [x + w + 8 - wide, y, wide, high]);
    }

    /// The name with what the file is below it.
    fn name(&mut self, x: i32, y: i32, width: i32) {
        self.label(INFO, Text::SideName, [x, y, width, 24]);
        self.label(INFO + 1, Text::SideKind, [x, y + 26, width, 19]);
    }

    fn side(&mut self, panel: &Panel, side: Side, fields: &[Field]) {
        let win = self.win;
        let shape = self.shape;
        let x = side.x + size::DETAILS;
        let w = side.w - 2 * size::DETAILS;
        let header = side.y + 12;
        let top = side.y + 50;
        let bottom = side.y + side.h;
        self.label(DETAIL_TITLE, Text::SideTitle, [x, header, w - 100, 26]);
        self.put(DETAIL_CLOSE, [x + w - 20, header, 26, 26]);
        let end = match shape.end {
            End::Free => size::DETAILS,
            End::View => {
                let y = bottom - size::DETAILS - size::BUTTON;
                self.put(DETAIL_VIEW, [x, y, shape.view, size::BUTTON]);
                size::DETAILS + size::BUTTON + size::GAP
            }
            End::Retry => {
                let wide = if win.uk() { 154 } else { 138 };
                self.put(DETAIL_RETRY, [x + w - 9 - wide, bottom - 57, wide, 30]);
                self.put(DETAIL_STATE, [x, bottom - 66, w, 48]);
                74
            }
        };
        let end = bottom - end;
        // A low panel scrolls the label with the other fields. It has the same
        // head for every file, whatever stands at its end.
        let low = side.h < 414;
        let apart = !low && fields.last().is_some_and(|f| f.id == DETAIL_LABEL);
        let (fields, label) = fields.split_at(fields.len() - usize::from(apart));
        let below = if apart { 56 } else { 0 };
        let start = if !shape.chosen {
            self.name(x, top, w);
            top + 59
        } else if low || !shape.pictured {
            self.put(DETAIL_THUMB, [x, top, 50, 50]);
            self.name(x + 64, top + 2, w - 64 - 34);
            self.put(DETAIL_ALL, [x + w - 22, top - 1, 30, 30]);
            if low {
                top + 59
            } else {
                // The mark of a folder has no plate, so its words end lower.
                let rule = top + if shape.folder { 64 } else { 67 };
                self.label(DETAIL_RULE, Text::SideRule, [x, rule, w, 1]);
                top + 77
            }
        } else {
            // By the usual number of fields, so it is the same for all files.
            let rows = fields.len().max(USUAL) as i32;
            let edge = (end - top - 90 - 29 * rows - below).clamp(112, w);
            self.put(DETAIL_THUMB, [x, top, w, edge]);
            self.name(x, top + edge + 17, w - 34);
            self.put(DETAIL_ALL, [x + w - 22, top + edge + 14, 30, 30]);
            self.label(DETAIL_RULE, Text::SideRule, [x, top + edge + 77, w, 1]);
            top + edge + 90
        };

        let capacity = ((end - below - start) / 29).max(1) as usize;
        let limit = fields.len().saturating_sub(capacity);
        let first = panel.first.get().min(limit);
        panel.last.set(limit);
        panel.first.set(first);
        if limit > 0 {
            self.put(DETAIL_UP, [x + w - 84, header, 26, 26]);
            self.put(DETAIL_DOWN, [x + w - 54, header, 26, 26]);
            let prev = first > 0;
            let next = first < limit;
            let focus = win.focused();
            win.enable(DETAIL_UP, prev);
            win.enable(DETAIL_DOWN, next);
            if focus == DETAIL_UP && !prev {
                win.focus(DETAIL_DOWN);
            } else if focus == DETAIL_DOWN && !next {
                win.focus(DETAIL_UP);
            }
        }
        for (n, field) in fields.iter().skip(first).take(capacity).enumerate() {
            let y = start + n as i32 * 29;
            if field.title.is_empty() {
                self.label(field.id, Text::SideKind, [x, y, w, 25]);
                continue;
            }
            let key = DETAIL_KEY + n as u16;
            win.text(key, field.title);
            self.label(key, Text::SideKey, [x, y, 114, 25]);
            if field.id == DETAIL_LABEL {
                self.choice([x, y - 1, w], 27);
                continue;
            }
            let style = if field.id == DETAIL_PATH {
                Text::SideLocation
            } else {
                Text::SideValue
            };
            self.value(field, style, Bar::End, [x + 119, y, w - 119, 25]);
        }
        let mut y = start + 29 * fields.len().min(capacity) as i32;
        if let Some(field) = label.first() {
            let key = DETAIL_KEY + fields.len() as u16;
            win.text(key, field.title);
            self.label(DETAIL_LINE, Text::SideRule, [x, y + 10, w, 1]);
            self.label(key, Text::SideKey, [x, y + 24, 114, 25]);
            self.choice([x, y + 22, w], 29);
            y += 51;
        }
        // Fields that have to be scrolled leave no room.
        if limit == 0 {
            let gap = if shape.chosen { size::INNER } else { 0 };
            self.fill([x, y + gap, w], end);
        }
    }

    /// The last thing of the panel, so that nothing below it moves when a file
    /// has been read. A part that does not fit completely is left out.
    fn fill(&mut self, [x, mut y, w]: [i32; 3], end: i32) {
        // The words of a row stand in line with everything else.
        let row = |y: i32, h: i32| [x - 8, y, w + 16, h];
        match self.shape.fill {
            Fill::None => {}
            Fill::Makeup {
                parts,
                plain,
                largest,
            } => {
                let high = TITLE + parts as i32 * PART;
                if parts > 0 && y + high <= end {
                    self.label(DETAIL_PARTS, Text::SideTitle, [x, y, w, TITLE]);
                    for n in 0..parts {
                        let id = match plain == Some(n) {
                            true => DETAIL_ROW,
                            false => DETAIL_PART + n as u16,
                        };
                        self.put(id, row(y + TITLE + n as i32 * PART, PART));
                    }
                    y += high + 24;
                }
                if largest > 0 && y + TITLE + largest as i32 * ROW <= end {
                    self.label(DETAIL_LARGEST, Text::SideTitle, [x, y, w, TITLE]);
                    for n in 0..largest as i32 {
                        self.put(DETAIL_LARGE + n as u16, row(y + TITLE + n * ROW, ROW));
                    }
                }
            }
            Fill::Late if y + COUNTED <= end => {
                self.label(DETAIL_INSIDE, Text::SideTitle, [x, y, w, 24]);
                self.late(DETAIL_COUNTS, Bar::Start(72), [x, y + 24, w, 19]);
                y += COUNTED;
                let room = ((end - y) / ROW) as usize;
                for (n, wide) in (0..room as i32).zip([96, 132, 84]) {
                    self.late(DETAIL_ROW + n as u16, Bar::Row(wide), row(y + n * ROW, ROW));
                }
            }
            Fill::Late => {}
            Fill::Inside { rows, all } => {
                if y + COUNTED > end {
                    return;
                }
                self.label(DETAIL_INSIDE, Text::SideTitle, [x, y, w, 24]);
                self.label(DETAIL_COUNTS, Text::SideKind, [x, y + 24, w, 19]);
                y += COUNTED;
                let (shown, more) = first_rows(((end - y) / ROW) as usize, rows, all);
                for n in 0..shown as i32 {
                    self.put(DETAIL_ROW + n as u16, row(y + n * ROW, ROW));
                }
                if more {
                    let n = all - shown;
                    let text = match self.win.uk() {
                        true => format!("Ще {n}"),
                        false => format!("{n} more"),
                    };
                    self.win.text(DETAIL_MORE, &text);
                    let area = [x + 24, y + shown as i32 * ROW, w - 24, 26];
                    self.label(DETAIL_MORE, Text::SideKey, area);
                }
            }
            Fill::Lines(lines) if end - y >= 90 => {
                let lines = (lines as i32).min((end - y - CARD) / LINE);
                let area = [x, y, w, lines * LINE + CARD];
                self.label(DETAIL_TEXT, Text::SideLines, area);
            }
            Fill::Lines(_) => {}
        }
    }

    /// An open folder without a choice looks the same as a chosen file.
    fn bottom(&mut self, a: Area, fields: &[Field]) {
        let left = a.x + 16;
        let right = a.x + a.width - 16;
        let y = a.h - 88;
        let win = self.win;
        let shape = self.shape;
        win.lettering(STATUS, Text::SideNote);
        self.put(DETAIL_THUMB, [left, y + 14, 50, 50]);
        let retry = shape.end == End::Retry;
        let wide = match retry {
            true => 190,
            false if shape.chosen => shape.all,
            false => 0,
        };
        if retry {
            self.put(DETAIL_RETRY, [right - wide, y + 21, wide, 36]);
        } else if shape.chosen {
            self.put(DETAIL_ALL, [right - wide, y + 23, wide, size::BUTTON]);
        }
        let end = right - if wide > 0 { wide + 12 } else { 0 };
        let name = left + 65;
        let second = |usual| if retry { DETAIL_STATE } else { usual };
        let least = match shape.chosen {
            true => FIELDS_WIDTH,
            false => FOLDER_WIDTH,
        };
        if a.width < least {
            // Of a file its size, of a folder all that it has.
            let line = second(INFO + if shape.chosen { 2 } else { 1 });
            let length = (a.width - 132 - wide).clamp(120, 260);
            let status = name + length + 12;
            self.label(INFO, Text::SideTitle, [name, y + 19, length, 22]);
            let place = [name, y + 41, length, 18];
            match fields.iter().find(|f| f.id == line) {
                Some(field) => self.value(field, Text::SideKind, Bar::Start, place),
                None => self.label(line, Text::SideKind, place),
            }
            win.place(STATUS, status, y + 13, end - status, 52);
            return;
        }
        self.label(INFO, Text::SideTitle, [name, y + 19, 135, 22]);
        self.label(second(INFO + 1), Text::SideKind, [name, y + 41, 135, 18]);
        self.label(DETAIL_RULE, Text::SideRule, [a.x + 232, y + 16, 1, 46]);
        let start = a.x + 266;
        let slots = ((end - 118 - start) / 152).clamp(1, 5) as usize;
        let mut next = start;
        // The label has the last place. The list shows it as well.
        let label = fields.last().filter(|f| f.id == DETAIL_LABEL && slots > 1);
        let others = slots - usize::from(label.is_some());
        let own = fields.iter().filter(|f| f.id != DETAIL_LABEL).take(others);
        for (n, field) in own.chain(label).enumerate() {
            if field.title.is_empty() {
                self.label(field.id, Text::SideNote, [next, y + 18, 144, 43]);
                next += 152;
                continue;
            }
            let id = DETAIL_KEY + n as u16;
            win.text(id, field.title);
            self.label(id, Text::Hint, [next, y + 16, 144, 22]);
            if field.id == DETAIL_LABEL {
                self.put(field.id, [next - 6, y + 38, shape.label.min(150), 23]);
            } else {
                self.value(field, Text::Fact, Bar::Start, [next, y + 38, 144, 23]);
            }
            next += 152;
        }
        win.place(STATUS, next, y + 13, end - next, 52);
    }
}

impl Files {
    pub(super) fn place_details(&self, win: &Window, fields: &[Field], mut shape: Shape) {
        shape.first = self.panel.first.get();
        let old = self.panel.layout.get();
        if old == Some(shape) {
            return;
        }
        // The rows that move would be seen one after another.
        if old.is_some() {
            win.turn_page();
        }
        // The bars that are there already go on as they are.
        let since = self.panel.since.get().filter(|_| old.is_some());
        self.panel.since.set(since);
        let mut layout = Layout {
            win,
            used: [false; PICTURE as usize],
            shape,
            bars: Vec::new(),
            strength: self.panel.strength(win.animations() && !self.size_later()),
        };
        let area = self.area(win);
        if let Some(side) = self.side_panel(win) {
            layout.side(&self.panel, side, fields);
        } else {
            self.panel.first.set(0);
            self.panel.last.set(0);
            layout.bottom(area, fields);
        }
        shape.first = self.panel.first.get();
        self.panel.layout.set(Some(shape));
        self.panel.waits(win, layout.bars);
        let focus = win.focused();
        for id in (INFO..TAB).chain(DETAIL_CLOSE..PICTURE) {
            if !layout.used[id as usize] {
                if focus == id {
                    win.focus(self.content_focus());
                }
                win.hide(id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_of_a_folder_leave_a_line_for_the_others() {
        assert_eq!(first_rows(9, 6, 6), (6, false));
        assert_eq!(first_rows(9, 6, 340), (6, true));
        assert_eq!(first_rows(4, 6, 6), (3, true));
        assert_eq!(first_rows(3, 3, 3), (3, false));
        assert_eq!(first_rows(1, 3, 3), (0, false));
        assert_eq!(first_rows(0, 0, 0), (0, false));
    }
}
