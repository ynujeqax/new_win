//! Which columns of the Details page are shown and in which order. The name
//! always comes first, and the PID always stays.
use super::{sections::Section::Details, *};
use crate::workspace::{controls, window::Menu};
use std::{cell::RefCell, path::PathBuf};
use windows::Win32::UI::Controls::*;

/// The words of the saved note, in the order of `Section::columns`.
const KEYS: [&str; 16] = [
    "name", "pid", "state", "user", "cpu", "memory", "handles", "threads", "priority", "machine",
    "time", "read", "written", "started", "path", "about",
];
const WIDTHS: [i32; KEYS.len()] = [
    262, 80, 140, 164, 80, 136, 121, 118, 118, 109, 145, 160, 150, 150, 420, 278,
];
/// What the names and the usual values need in both languages, with the
/// numbers `TIGHT` from the edge of their column.
const LEAST: [i32; KEYS.len()] = [
    184, 66, 99, 137, 76, 88, 118, 85, 118, 109, 130, 145, 140, 140, 160, 134,
];
pub(super) const TIGHT: i32 = 18;
pub(super) const STATE: usize = 2;
pub(super) const USER: usize = 3;
pub(super) const PATH: usize = 14;
const PID: usize = 1;
/// What the process is, or which services run in it.
const ABOUT: usize = 15;
/// Nearly every process runs and is made for x64, so neither is among them. The
/// name of a suspended one says it.
const INITIAL: [usize; 9] = [0, PID, ABOUT, 3, 4, 5, 6, 7, 8];
const RESTORE: u16 = 100;
const LEFT: u16 = 101;
const RIGHT: u16 = 102;
const TREE: u16 = 103;
/// What the names in a tree get more, and what they need more.
const DEEPER: [i32; 2] = [96, 48];
/// The word of the note for the tree, which is no column.
const AS_TREE: &str = "tree";

/// The usual place among the other columns.
fn place(n: usize) -> usize {
    if n == ABOUT { 2 * PID + 1 } else { 2 * n }
}

/// Every column keeps what it needs and gives a part of the rest.
pub(super) fn narrow(widths: &mut [i32], least: &[i32], room: i32) {
    let [all, few] = [&*widths, least].map(|w| w.iter().sum::<i32>());
    for (width, least) in widths.iter_mut().zip(least) {
        *width = least + (*width - least) * (room - few).max(0) / (all - few).max(1);
    }
}

/// The columns on screen, from the left.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Fields(Vec<usize>);

impl Default for Fields {
    fn default() -> Self {
        Self(INITIAL.to_vec())
    }
}

impl Fields {
    pub(super) fn shown(&self) -> Vec<usize> {
        self.0.clone()
    }

    /// A column that comes back stands before the first later one.
    fn toggled(&self, n: usize) -> Self {
        let mut shown = self.shown();
        match shown.iter().position(|&s| s == n) {
            Some(at) => {
                shown.remove(at);
            }
            None => {
                let at = shown.iter().position(|&s| place(s) > place(n));
                shown.insert(at.unwrap_or(shown.len()), n);
            }
        }
        Self(shown)
    }

    /// Nothing where the column already stands there or must not move.
    fn moved(&self, from: usize, to: usize) -> Option<Self> {
        let mut shown = self.shown();
        let to = to.clamp(1, shown.len() - 1);
        if from == 0 || from >= shown.len() || from == to {
            return None;
        }
        let n = shown.remove(from);
        shown.insert(to, n);
        Some(Self(shown))
    }

    pub(super) fn tight(&self, width: i32, tree: bool) -> bool {
        let deeper = if tree { DEEPER[0] } else { 0 };
        width < deeper + self.0.iter().map(|&n| WIDTHS[n]).sum::<i32>()
    }

    pub(super) fn widths(&self, width: i32, tree: bool) -> Vec<i32> {
        let mut widths: Vec<_> = self.0.iter().map(|&n| WIDTHS[n]).collect();
        // Windows needs less room at the edges than the design has.
        let edge = if controls::high_contrast() { 2 } else { 0 };
        let mut least: Vec<_> = self.0.iter().map(|&n| LEAST[n] - edge).collect();
        if tree {
            widths[0] += DEEPER[0];
            least[0] += DEEPER[1];
        }
        let (room, all) = (width, widths.iter().sum::<i32>());
        if room >= all {
            widen(&mut widths, room);
        } else if room >= least.iter().sum() {
            narrow(&mut widths, &least, room);
        } else {
            // Otherwise the table scrolls, and none of its first columns is cut.
            let mut sum = 0;
            let whole = least.iter().take_while(|w| {
                sum += **w;
                sum <= room
            });
            let (first, rest) = widths.split_at_mut(whole.count().max(1));
            narrow(first, &least[..first.len()], room);
            let spare = room - first.iter().sum::<i32>();
            first[first.len() - 1] += spare.max(0);
            rest.copy_from_slice(&least[first.len()..]);
        }
        widths
    }

    fn text(&self) -> String {
        let keys: Vec<_> = self.0.iter().map(|&n| KEYS[n]).collect();
        keys.join(" ")
    }

    /// A damaged note means the usual columns, a word of a later version nothing.
    fn parse(text: &str) -> Self {
        let mut shown = vec![0];
        for word in text.split_whitespace() {
            let n = KEYS.iter().position(|k| *k == word);
            shown.extend(n.filter(|n| !shown.contains(n)));
        }
        if !shown.contains(&PID) {
            return Self::default();
        }
        Self(shown)
    }
}

const NOTE: &str = "manager-columns.txt";

/// The width of a table in the design. There the last column takes what is left.
pub(super) const USUAL: i32 = 1356;

/// A wider table gives every column its part, so no name is cut beside an empty
/// place.
pub(super) fn widen(widths: &mut [i32], room: i32) {
    let all: i32 = widths.iter().sum();
    let spare = room - all.max(USUAL);
    if spare > 0 && all > 0 {
        widths.iter_mut().for_each(|w| *w += *w * spare / all);
    }
    let rest = room - widths.iter().sum::<i32>();
    if let Some(last) = widths.iter_mut().rfind(|w| **w > 0) {
        *last += rest;
    }
}

pub(super) fn note(name: &str) -> Option<PathBuf> {
    let folder = new_win::native::shell::data_dir().ok()?;
    Some(folder.join(name))
}

/// Remembers a harmless choice about the look of a page.
pub(super) fn keep(win: &Window, name: &str, text: &str) {
    if !cfg!(test)
        && let Some(path) = note(name)
        && let Err(error) = std::fs::write(path, text)
    {
        let title = win.tr("Could not save the choice.", "Не вдалося зберегти вибір.");
        win.error(&format!("{title}\n\n{}", win.why(&error)));
    }
}

#[derive(Default)]
pub(super) struct Columns {
    pub(super) fields: Fields,
    /// What the table has now, and whether its names are Ukrainian.
    applied: RefCell<Option<(Fields, bool)>>,
}

impl Manager {
    pub(super) fn start_columns(&mut self) {
        let text = note(NOTE).and_then(|path| std::fs::read_to_string(path).ok());
        if let Some(text) = text {
            self.sections.columns.fields = Fields::parse(&text);
            if text.split_whitespace().any(|word| word == AS_TREE) {
                self.sections.start_as_tree();
            }
        }
    }

    fn keep_columns(&self, win: &Window, fields: &Fields) {
        let mut text = fields.text();
        if self.as_tree() {
            text = format!("{text} {AS_TREE}");
        }
        keep(win, NOTE, &text);
    }

    /// Give the table the chosen columns. A new language names all of them.
    pub(super) fn apply_columns(&self, win: &Window) {
        let columns = &self.sections.columns;
        let next = Some((columns.fields.clone(), win.uk()));
        if *columns.applied.borrow() == next {
            return;
        }
        columns.applied.replace(next);
        let shown = columns.fields.shown();
        let list = win.child(Details.list());
        let send = |hwnd, msg, n: usize, data: isize| unsafe {
            SendMessageW(hwnd, msg, Some(WPARAM(n)), Some(LPARAM(data))).0
        };
        let header = HWND(send(list, LVM_GETHEADER, 0, 0) as *mut _);
        let count = send(header, HDM_GETITEMCOUNT, 0, 0) as usize;
        for n in (shown.len()..count).rev() {
            send(list, LVM_DELETECOLUMN, n, 0);
        }
        for n in count..shown.len() {
            let empty = LVCOLUMNW::default();
            send(list, LVM_INSERTCOLUMNW, n, &raw const empty as isize);
        }
        let (captions, numeric) = Details.columns();
        let names: Vec<_> = shown
            .iter()
            .map(|&n| win.tr(captions[n].0, captions[n].1))
            .collect();
        let numeric: Vec<_> = (0..shown.len())
            .filter(|&n| numeric.contains(&shown[n]))
            .collect();
        controls::columns(list, &names, &numeric, false);
    }

    /// The menu comes back after each choice, so several columns take one visit.
    pub(super) fn choose_columns(&mut self, win: &Window, button: u16) -> Result<()> {
        loop {
            let fields = self.sections.columns.fields.clone();
            let captions = Details.columns().0;
            let mut menu = Menu::default();
            menu.title(win.tr("Columns", "Колонки"));
            for (n, (en, uk)) in captions.iter().enumerate().skip(PID + 1) {
                menu.option(n as u16, win.tr(en, uk), fields.0.contains(&n), true);
            }
            // The same as dragging a header, for the column that sorts the table.
            let sorted = self.sorted_details().0;
            let at = fields.0.iter().position(|&n| n == sorted).unwrap_or(0);
            let name = win.tr(captions[sorted].0, captions[sorted].1);
            menu.separator();
            menu.title(win.tr("Sorted column", "Колонка сортування"));
            let title = format!("{name}: {}", win.tr("move left", "ліворуч"));
            menu.option(LEFT, &title, false, at > 1);
            let title = format!("{name}: {}", win.tr("move right", "праворуч"));
            menu.option(RIGHT, &title, false, at > 0 && at + 1 < fields.0.len());
            menu.separator();
            let title = win.tr("Show as a tree", "Показувати деревом");
            menu.option(TREE, title, self.as_tree(), true);
            let title = win.tr("Restore initial columns", "Відновити початкові");
            menu.option(RESTORE, title, false, fields != Fields::default());
            let next = match menu.show(win, button)? {
                0 => return Ok(()),
                TREE => {
                    self.set_tree(win, !self.as_tree());
                    self.keep_columns(win, &fields);
                    continue;
                }
                RESTORE => Fields::default(),
                LEFT => fields.moved(at, at - 1).unwrap_or(fields),
                RIGHT => fields.moved(at, at + 1).unwrap_or(fields),
                n => fields.toggled(usize::from(n)),
            };
            self.keep_columns(win, &next);
            self.set_columns(win, next);
        }
    }

    pub(super) fn move_column(&mut self, win: &Window, from: usize, to: usize) {
        if let Some(next) = self.sections.columns.fields.moved(from, to) {
            self.keep_columns(win, &next);
            self.set_columns(win, next);
        }
    }

    fn set_columns(&mut self, win: &Window, next: Fields) {
        self.sections.columns.fields = next;
        self.sort_by_shown();
        self.layout(win);
        self.render_details(win);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(count: usize) -> Fields {
        Fields((0..count).collect())
    }

    #[test]
    fn a_note_gives_back_its_columns_and_a_damaged_one_the_usual() {
        for shown in [first(2), first(KEYS.len()), Fields(vec![0, 10, 8, 1])] {
            assert_eq!(Fields::parse(&shown.text()), shown);
        }
        assert_eq!(Fields::parse("cpu pid cpu name later").0, [0, 4, 1]);
        for text in ["", "cpu", "\u{fffd}\0"] {
            assert_eq!(Fields::parse(text), Fields::default());
        }
    }

    #[test]
    fn the_columns_fill_the_table_or_scroll() {
        for count in [2, INITIAL.len(), KEYS.len()] {
            for width in [640, 1050, 1358, 2300] {
                let widths = first(count).widths(width, count == INITIAL.len());
                let sum: i32 = widths.iter().sum();
                assert_eq!(widths.len(), count);
                assert!(sum <= width || widths.len() > 8, "{sum} of {width}");
                assert!(widths.iter().all(|w| *w >= 60));
                // The edge of the window never cuts a column.
                let ends = widths.iter().scan(0, |end, w| {
                    *end += w;
                    Some(*end)
                });
                assert!(sum < width || ends.into_iter().any(|end| end == width));
            }
        }
    }

    #[test]
    fn the_narrowest_column_has_room_for_its_name() {
        let theme = crate::theme::Theme::new(96);
        let (captions, numeric) = Details.columns();
        for (n, (en, uk)) in captions.iter().enumerate() {
            // Above numbers the mark of the order stands before the name.
            let before = if numeric.contains(&n) { 20 } else { 9 };
            for name in [en, uk] {
                let (wide, _) = crate::ink::measure(theme.small, name).unwrap();
                let need = before + wide + TIGHT;
                assert!(need <= LEAST[n], "{name}: {need} of {}", LEAST[n]);
                assert!(LEAST[n] <= WIDTHS[n], "{name}");
            }
        }
    }

    #[test]
    fn a_wide_table_gives_every_column_its_part() {
        let usual = [340, 113, 0, 245];
        let mut widths = usual;
        widen(&mut widths, USUAL);
        assert_eq!(widths, [340, 113, 0, 1356 - 453]);
        widths = usual;
        widen(&mut widths, 2 * USUAL);
        assert!(widths[0] > 340 && widths[1] > 113 && widths[2] == 0);
        assert_eq!(widths.iter().sum::<i32>(), 2 * USUAL);
    }

    #[test]
    fn hidden_columns_leave_the_table_and_its_order() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 800)?;
        m.open_section(&win, Details);
        let list = win.child(Details.list());
        let count = || unsafe {
            let header = SendMessageW(list, LVM_GETHEADER, None, None).0;
            SendMessageW(HWND(header as *mut _), HDM_GETITEMCOUNT, None, None).0
        };
        assert_eq!(count(), 9);
        // The fifth column on screen is CPU, also after another one has gone.
        assert_eq!(m.sorted_details(), (4, true));
        m.set_columns(&win, Fields::default().toggled(ABOUT));
        assert_eq!((count(), m.sorted_details()), (8, (4, true)));
        m.section_column(&win, Details, 3);
        assert_eq!(m.sorted_details(), (4, false));
        // Without its column the order would have no visible reason.
        m.set_columns(&win, first(2).toggled(14));
        assert_eq!((count(), m.sorted_details()), (3, (0, false)));
        m.set_columns(&win, first(KEYS.len()));
        assert_eq!(count(), KEYS.len() as isize);
        Ok(())
    }

    #[test]
    fn a_dragged_header_moves_its_column_but_never_the_name() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 800)?;
        m.open_section(&win, Details);
        let header = controls::header(win.child(Details.list()));
        let middle = |n: usize| {
            let mut r = RECT::default();
            controls::send(header, HDM_GETITEMRECT, n, &raw mut r as isize);
            (r.left + r.right) / 2
        };
        let drag = |m: &mut Manager, from: i32, to: i32| {
            let at = |x: i32| (20 << 16 | x) as isize;
            controls::send(header, WM_LBUTTONDOWN, 1, at(from));
            for x in [(from + to) / 2, to] {
                controls::send(header, WM_MOUSEMOVE, 1, at(x));
            }
            controls::send(header, WM_LBUTTONUP, 0, at(to));
            win.take_events()
                .into_iter()
                .try_for_each(|e| m.event(&win, e))
        };
        // CPU goes between the PID and the description.
        drag(&mut m, middle(4), middle(2) - 20)?;
        let shown = |m: &Manager| m.sections.columns.fields.shown();
        assert_eq!(shown(&m)[..5], [0, 1, 4, ABOUT, 3]);
        assert_eq!(m.sorted_details(), (4, true));
        // To the right the others move up.
        drag(&mut m, middle(2), middle(4) + 20)?;
        assert_eq!(shown(&m), Fields::default().0);
        drag(&mut m, middle(0), middle(3))?;
        drag(&mut m, middle(1), middle(0) - 40)?;
        assert_eq!(shown(&m), Fields::default().0);
        // A hidden column comes back beside its usual neighbours.
        let moved = Fields::default().moved(4, 1).unwrap().toggled(ABOUT);
        assert_eq!(moved.0[..4], [0, 4, 1, 3]);
        assert_eq!(moved.toggled(ABOUT).0[..4], [0, ABOUT, 4, 1]);
        assert_eq!(moved.toggled(STATE).0[..3], [0, STATE, 4]);
        Ok(())
    }
}
