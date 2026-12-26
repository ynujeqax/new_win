//! The Recycle Bin shown over the folder of a pane. Every change names the
//! exact items that were on screen when the user agreed to it.
use super::{
    browse::Command,
    model::{entry_icon, listed_name},
    *,
};
use crate::{
    theme::size,
    workspace::{
        chrome::{Area, Face},
        controls,
        window::Menu,
    },
};
use new_win::files::Entry;
use shell::{
    bin::{Deleted, conflicts, drive_missing, erase, list, missing_folders, restore},
    transfer::{Answer as Reaction, Choice, Conflict},
};
use std::{collections::HashSet, rc::Rc, thread::JoinHandle};
use windows::Win32::Foundation::POINT;

const NAMES: [(&str, &str); 4] = [
    ("Name", "Ім’я"),
    ("Deleted", "Видалено"),
    ("Original location", "Початкове місце"),
    ("Size", "Розмір"),
];
const LOCATION_COLUMN: usize = 2;
/// Only in the menu of an item.
const RESTORE_TO: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Restore,
    Erase,
}

/// Where the items go.
#[derive(Clone, Debug)]
enum Place {
    /// The old folders, if they are there.
    Old,
    /// The old folders, created again.
    Again,
    Other(PathBuf),
}

#[derive(Debug)]
enum Done {
    Listed,
    /// Nothing was restored: old folders do not exist, or not even their drive.
    Missing(Vec<Deleted>, bool),
    /// Nothing was restored: other items have the names.
    Taken(Vec<Deleted>, Vec<Conflict>, Place),
    Finished(Action, Vec<Deleted>, io::Result<usize>),
}

pub(super) struct Answer {
    done: Done,
    list: io::Result<(Vec<Deleted>, usize)>,
}

#[derive(Default)]
struct Contents {
    items: Vec<Deleted>,
    /// The same items for sorting, searching and icons.
    listing: Listing,
}

#[derive(Default)]
struct Table {
    all: Rc<Contents>,
    view: Vec<usize>,
    uk: bool,
}

impl Table {
    fn item(&self, row: usize) -> Option<&Deleted> {
        self.all.items.get(*self.view.get(row)?)
    }

    fn entry(&self, row: usize) -> Option<&Entry> {
        self.all.listing.entries.get(*self.view.get(row)?)
    }
}

impl Rows for Table {
    fn len(&self) -> usize {
        self.view.len()
    }
    fn multiple(&self) -> bool {
        true
    }
    fn is_folder(&self, row: usize) -> bool {
        self.item(row).is_some_and(|item| item.folder)
    }
    fn icon(&self, row: usize) -> Option<(&'static str, u32)> {
        self.entry(row).map(entry_icon)
    }
    fn value(&self, row: usize, column: usize) -> String {
        let Some(item) = self.item(row) else {
            return String::new();
        };
        match column {
            0 => self.entry(row).map_or_else(String::new, listed_name),
            1 => item
                .time
                .and_then(|time| local::short_date(time, self.uk))
                .unwrap_or_else(|| "—".into()),
            LOCATION_COLUMN => {
                let folder = item.back.parent().unwrap_or(Path::new(""));
                folder.to_string_lossy().into_owned()
            }
            _ => bytes(item.size, self.uk),
        }
    }
}

pub(super) struct Bin {
    table: Rc<Table>,
    skipped: usize,
    loaded: bool,
    failed: bool,
    sort: (usize, bool),
    message: String,
    /// Restored last, for "Show in folder".
    restored: Option<PathBuf>,
    job: Option<JoinHandle<()>>,
}

impl Default for Bin {
    fn default() -> Self {
        Self {
            table: Rc::default(),
            skipped: 0,
            loaded: false,
            failed: false,
            sort: (1, true),
            message: String::new(),
            restored: None,
            job: None,
        }
    }
}

/// Closing the window must not stop a deletion or a return halfway.
impl Drop for Bin {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            let _ = job.join();
        }
    }
}

pub(super) fn create(win: &mut Window) -> Result<()> {
    win.edit(
        BIN_FIND,
        (
            "Search Recycle Bin   ·   Ctrl F",
            "Пошук у Кошику   ·   Ctrl F",
        ),
        false,
    )?;
    for id in BIN_NAV..=BIN_SHOW {
        win.button(id, "")?;
    }
    win.list(BIN, &NAMES, &[3])?;
    win.name_table(BIN, ("Files in Recycle Bin", "Файли в Кошику"));
    Ok(())
}

pub(super) fn title(win: &Window) -> &'static str {
    win.tr("Recycle Bin", "Кошик")
}

pub(super) fn noun(win: &Window, count: usize) -> String {
    let word = win.noun(
        count as u64,
        ["item", "items"],
        ["об’єкт", "об’єкти", "об’єктів"],
    );
    format!("{count} {word}")
}

impl Files {
    pub(super) fn bin_shown(&self) -> bool {
        matches!(self.preview, Some(Preview::Bin))
    }

    /// Nothing is in the bin, so the page has no commands, no search and no
    /// columns. Before the first reading nobody knows.
    pub(super) fn bin_bare(&self) -> bool {
        let bin = &self.bin;
        bin.loaded && !bin.failed && bin.skipped == 0 && bin.table.all.items.is_empty()
    }

    /// Such a page has something to say in the strip at the bottom only after
    /// a change.
    pub(super) fn bin_quiet(&self) -> bool {
        self.bin_bare() && self.bin.message.is_empty()
    }

    pub(super) fn show_bin(&mut self, win: &Window) {
        if !self.bin_shown() {
            self.finish_filter(win);
            self.stop_size(win);
            win.turn_page();
            self.end_preview(win);
            self.preview = Some(Preview::Bin);
            self.bin.message.clear();
            self.bin.restored = None;
            self.bin_rows(win, &[], None);
            self.layout(win);
        }
        win.focus(BIN);
        self.submit_bin(win, || Done::Listed);
        if new_win::native::tasks::held(win.handle) {
            self.settle(win, READING, |f, _| f.bin.job.is_some());
        }
    }

    /// Every answer brings the list as it is after the work.
    fn submit_bin(&mut self, win: &Window, work: impl FnOnce() -> Done + Send + 'static) {
        if self.bin.job.is_some() {
            return;
        }
        // Tests bring their own items and never read the real bin.
        if cfg!(test) {
            return;
        }
        match self.jobs.tracked(move || {
            let done = work();
            Reply::Bin(Box::new(Answer { done, list: list() }))
        }) {
            Ok(job) => self.bin.job = Some(job),
            Err(_) => {
                win.error(win.tr("Could not start the operation", "Не вдалося розпочати дію"))
            }
        }
        self.bin_detail(win);
    }

    pub(super) fn bin_ready(&mut self, win: &Window, answer: Answer) {
        if let Some(job) = self.bin.job.take() {
            let _ = job.join();
        }
        let kept: Vec<_> = self
            .bin_selected(win)
            .iter()
            .map(|i| i.bin.clone())
            .collect();
        let focus = Selection::read(win.child(BIN)).focus;
        self.bin.failed = answer.list.is_err();
        if let Ok((items, skipped)) = answer.list {
            let entries = items.iter().map(|item| {
                let name = item.back.file_name().unwrap_or_default();
                Entry::named(name.to_owned(), item.folder, item.size, item.time)
            });
            let listing = Listing {
                entries: entries.collect(),
                ..Default::default()
            };
            self.bin.table = Rc::new(Table {
                all: Rc::new(Contents { items, listing }),
                ..Default::default()
            });
            self.bin.skipped = skipped;
            self.bin.loaded = true;
        }
        if self.bin_bare() {
            // The field of the search goes away with its words.
            win.text(BIN_FIND, "");
        }
        self.bin_rows(win, &kept, focus);
        match answer.done {
            Done::Listed => {}
            Done::Missing(items, drive) => {
                if self.bin_shown() {
                    self.layout(win);
                }
                if drive {
                    let count = noun(win, items.len());
                    let text = win.tr(
                        "The drive is not connected\nChoose another folder. Everything goes there: ",
                        "Диск не підключено\nВиберіть іншу папку. До неї потрапить усе: ",
                    );
                    let action = win.tr("Choose folder…", "Вибрати папку…");
                    let text = format!("{text}{count}.");
                    if self.bin_shown() && win.confirm_action(&text, action, false) {
                        self.restore_elsewhere(win, items);
                    }
                } else {
                    // The folders where the items were are made again.
                    self.start_restore(win, items, Place::Again, None);
                }
                return;
            }
            Done::Taken(items, taken, place) => {
                if !self.bin_shown() {
                    return;
                }
                self.layout(win);
                let ask = |conflict: &Conflict| self.ask_conflict(win, conflict, true);
                if let Some((items, replace)) = decide(items, &taken, ask) {
                    self.start_restore(win, items, place, Some(replace));
                }
                return;
            }
            Done::Finished(action, items, result) => self.bin_finished(win, action, items, result),
        }
        if self.bin_shown() {
            self.layout(win);
        }
    }

    fn restore_elsewhere(&mut self, win: &Window, items: Vec<Deleted>) {
        if cfg!(test) {
            return;
        }
        match new_win::native::dialog::search_folder(win.handle, win.uk()) {
            Ok(Some(folder)) => self.start_restore(win, items, Place::Other(folder), None),
            Ok(None) => {}
            Err(_) => win.error(win.tr(
                "Could not open the folder selection",
                "Не вдалося відкрити вибір папки",
            )),
        }
    }

    fn bin_finished(
        &mut self,
        win: &Window,
        action: Action,
        items: Vec<Deleted>,
        result: io::Result<usize>,
    ) {
        self.refresh_branches();
        self.drives.stale = true;
        let failed = result.is_err();
        let total = items.len();
        let done = *result.as_ref().unwrap_or(&0);
        self.bin.restored = None;
        if action == Action::Restore && done > 0 {
            self.bin.restored = items
                .into_iter()
                .find(|i| i.bin.symlink_metadata().is_err() && i.back.symlink_metadata().is_ok())
                .map(|i| i.back);
        }
        self.bin.message = match (&result, action) {
            (Err(e), _) if e.kind() == io::ErrorKind::InvalidData => win
                .tr(
                    "The Recycle Bin has changed. Nothing was done. Check the list and repeat.",
                    "Вміст Кошика змінився. Нічого не зроблено. Перегляньте список і повторіть.",
                )
                .into(),
            (Err(e), Action::Restore) => {
                format!(
                    "{} {}",
                    win.tr("Could not restore.", "Не вдалося відновити."),
                    win.why(e)
                )
            }
            (Err(e), Action::Erase) => {
                format!(
                    "{} {}",
                    win.tr("Could not delete.", "Не вдалося видалити."),
                    win.why(e)
                )
            }
            (Ok(_), _) if done < total => {
                let verb = match action {
                    Action::Restore => win.tr("Restored", "Відновлено"),
                    Action::Erase => win.tr("Deleted", "Видалено"),
                };
                let rest = win.tr("The rest stay in the bin.", "Решта лишилася в Кошику.");
                format!("{verb} {done} {} {total}. {rest}", win.tr("of", "із"))
            }
            (Ok(_), Action::Restore) => {
                format!("{}: {}", win.tr("Restored", "Відновлено"), noun(win, done))
            }
            (Ok(_), Action::Erase) => format!(
                "{}: {}",
                win.tr("Deleted permanently", "Видалено назавжди"),
                noun(win, done)
            ),
        };
        if failed && !self.bin_shown() {
            win.error(&self.bin.message);
        }
    }

    /// Filter and sort again. Selected items are found by their place in the bin.
    fn bin_rows(&mut self, win: &Window, kept: &[PathBuf], focus: Option<usize>) {
        let kept: HashSet<_> = kept.iter().collect();
        let all = self.bin.table.all.clone();
        let (column, descending) = self.bin.sort;
        let sort = Sort {
            column: [Column::Name, Column::Modified, Column::Name, Column::Size][column],
            descending,
        };
        let sizes = |i: usize| all.items.get(i).map(|item| item.size);
        let query = win.value(BIN_FIND);
        let mut view = all.listing.view_with_sizes(&query, true, sort, sizes);
        if column == LOCATION_COLUMN {
            let place = |&i: &usize| {
                let parent = all.items[i].back.parent();
                parent.map(|p| p.to_string_lossy().to_lowercase())
            };
            view.sort_by_cached_key(place);
            if descending {
                view.reverse();
            }
        }
        let table = Rc::new(Table {
            all,
            view,
            uk: win.uk(),
        });
        let rows: Vec<_> = (0..table.len())
            .filter(|&row| table.item(row).is_some_and(|i| kept.contains(&i.bin)))
            .collect();
        let last = table.len().checked_sub(1);
        let focus = rows.first().copied().or(focus).or(last.map(|_| 0));
        let focus = focus.zip(last).map(|(row, last)| row.min(last));
        let selection = Selection {
            rows,
            focus,
            mark: focus,
        };
        self.bin.table = table.clone();
        controls::table(win.child(BIN), BIN, table, &selection, focus.is_some());
        controls::sorted(win.child(BIN), BIN, column, descending);
    }

    pub(super) fn bin_filter(&mut self, win: &Window) {
        let kept: Vec<_> = self
            .bin_selected(win)
            .iter()
            .map(|i| i.bin.clone())
            .collect();
        self.bin_rows(win, &kept, None);
        self.layout(win);
    }

    pub(super) fn bin_column(&mut self, win: &Window, column: usize) {
        if column >= NAMES.len() {
            return;
        }
        let descending = match self.bin.sort {
            (old, descending) if old == column => !descending,
            _ => matches!(column, 1 | 3),
        };
        self.bin.sort = (column, descending);
        self.bin_filter(win);
    }

    fn bin_selected(&self, win: &Window) -> Vec<Deleted> {
        let rows = Selection::read(win.child(BIN)).rows;
        rows.into_iter()
            .filter_map(|row| self.bin.table.item(row).cloned())
            .collect()
    }

    pub(super) fn bin_selection(&mut self, win: &Window) {
        controls::finish_selection(win.child(BIN));
        self.bin.message.clear();
        self.bin_detail(win);
    }

    pub(super) fn bin_action(&mut self, win: &Window, id: u16) {
        if !self.bin_shown() || self.bin.job.is_some() {
            return;
        }
        match id {
            BIN_REFRESH => {
                self.bin.message.clear();
                self.submit_bin(win, || Done::Listed);
            }
            BIN_SHOW => self.show_restored(win),
            BIN_RESTORE => {
                let items = self.bin_selected(win);
                self.start_restore(win, items, Place::Old, None);
            }
            BIN_ALL => {
                let items = self.bin.table.all.items.clone();
                let text = restore_question(win, &items);
                let action = win.tr("Restore all", "Відновити все");
                if !items.is_empty() && win.confirm_action(&text, action, false) {
                    self.start_restore(win, items, Place::Old, None);
                }
            }
            // The whole bin, whatever the search shows.
            BIN_ERASE | BIN_EMPTY => {
                let items = if id == BIN_ERASE {
                    self.bin_selected(win)
                } else {
                    self.bin.table.all.items.clone()
                };
                if items.is_empty() {
                    return;
                }
                let text = erase_question(win, &items, id == BIN_EMPTY);
                let action = if id == BIN_ERASE {
                    win.tr("Delete permanently", "Видалити назавжди")
                } else {
                    win.tr("Empty Recycle Bin", "Очистити Кошик")
                };
                if win.confirm_erase(&text, action) {
                    self.submit_bin(win, move || {
                        let result = erase(&items);
                        Done::Finished(Action::Erase, items, result)
                    });
                }
            }
            _ => {}
        }
    }

    /// `replace` holds the answers about the names that are taken.
    fn start_restore(
        &mut self,
        win: &Window,
        mut items: Vec<Deleted>,
        place: Place,
        replace: Option<Vec<PathBuf>>,
    ) {
        if items.is_empty() {
            return;
        }
        self.submit_bin(win, move || {
            let to = match &place {
                Place::Other(folder) => Some(folder.as_path()),
                _ => None,
            };
            if matches!(place, Place::Old) {
                let drive = drive_missing(&items);
                if drive || missing_folders(&items) > 0 {
                    return Done::Missing(items, drive);
                }
            }
            let taken = conflicts(&items, to);
            if !taken.is_empty() && replace.is_none() {
                return Done::Taken(items, taken, place);
            }
            let result = restore(&mut items, to, &replace.unwrap_or_default());
            Done::Finished(Action::Restore, items, result)
        });
    }

    fn show_restored(&mut self, win: &Window) {
        let Some(path) = self.bin.restored.take() else {
            return;
        };
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return;
        };
        self.read(win, folder.to_owned(), Move::Open);
        if let Some(read) = &mut self.pane_mut().pending {
            read.reveal = Some(name.to_owned());
        }
        win.focus(self.content_focus());
    }

    pub(super) fn bin_detail(&self, win: &Window) {
        let selected = Selection::read(win.child(BIN)).rows.len();
        let total = self.bin.table.all.items.len();
        let shown = self.bin.table.len();
        let idle = self.bin.job.is_none();
        for (id, enabled) in [
            (BIN_REFRESH, idle),
            (BIN_RESTORE, idle && selected > 0),
            (BIN_ERASE, idle && selected > 0),
            (BIN_ALL, idle && total > 0),
            (BIN_EMPTY, idle && total > 0),
            (BIN_SHOW, idle),
        ] {
            win.enable(id, enabled);
        }
        let status = if !idle {
            win.tr("Working…", "Виконується…").to_owned()
        } else if !self.bin.message.is_empty() {
            self.bin.message.clone()
        } else if self.bin.failed {
            win.tr(
                "Could not read the Recycle Bin. Retry with F5.",
                "Не вдалося прочитати Кошик. Повторіть клавішею F5.",
            )
            .to_owned()
        } else if self.bin_bare() {
            String::new()
        } else {
            let mut text = if shown == total {
                noun(win, total)
            } else {
                format!("{shown} {} {total}", win.tr("of", "із"))
            };
            if selected > 0 {
                text += &format!("   ·   {selected} {}", win.tr("selected", "вибрано"));
            }
            if self.bin.skipped > 0 {
                let unknown = win.tr("unavailable", "недоступні");
                text += &format!("   ·   {} {unknown}", self.bin.skipped);
            }
            text
        };
        win.text(STATUS, &status);
    }

    pub(super) fn bin_layout(&self, win: &Window, a: Area) {
        Self::hide_browsing(win);
        let bare = self.bin_bare();
        let right = a.x + a.width - 16;
        let search = (a.width * 2 / 7).clamp(200, 274);
        let end = if bare { right } else { right - search - 9 };
        let refresh = win.tr("Refresh · F5", "Оновити · F5");
        win.tool(BIN_REFRESH, Face::Icon, "\u{e72c}", refresh, false);
        let left = end - size::TOOL;
        win.place(BIN_REFRESH, left, 67, size::TOOL, size::TOOL);
        Self::page_title(win, a, title(win), left);
        if bare {
            return self.bin_strip(win, a);
        }
        win.field(BIN_FIND, [right - search, 66, search, 32], "\u{e721}");
        let commands = [
            (
                BIN_RESTORE,
                "\u{e7a7}",
                win.tr("Restore items", "Відновити вибрані"),
            ),
            (
                BIN_ERASE,
                "\u{e711}",
                win.tr("Delete permanently", "Видалити назавжди"),
            ),
            (BIN_ALL, "\u{f006}", win.tr("Restore all", "Відновити все")),
            (
                BIN_EMPTY,
                "\u{e74d}",
                win.tr("Empty Recycle Bin", "Очистити Кошик"),
            ),
        ];
        // First what is selected, then the whole bin.
        let commands = commands.map(|(id, mark, name)| Command {
            id,
            mark,
            name,
            main: id == BIN_RESTORE,
            apart: id == BIN_ALL,
        });
        // The way to what came back always has room for its mark, so the
        // others stay as they are when it appears.
        let room = Area {
            width: a.width - size::FIELD - size::FRAMES,
            ..a
        };
        let end = Self::command_row(win, room, &commands);
        if self.bin.restored.is_some() {
            let name = win.tr("Show in folder", "Показати в папці");
            let width = controls::command_width(name, true);
            let words = right - width >= end + size::FRAMES;
            let (width, height) = if words {
                (width, size::BUTTON)
            } else {
                (size::FIELD, size::FIELD)
            };
            let command = Command {
                id: BIN_SHOW,
                mark: "\u{e8b7}",
                name,
                main: false,
                apart: false,
            };
            Self::command(win, &command, words);
            win.place(BIN_SHOW, right - width, 114, width, height);
        } else {
            win.hide(BIN_SHOW);
        }
        let empty = self.bin.table.len() == 0;
        let height = a.h - 203;
        win.place(BIN, a.x, 157, a.width, if empty { 40 } else { height });
        let (time, size) = if a.width >= 900 {
            (220, 118)
        } else {
            (150, 90)
        };
        let width = columns::width_of(win, BIN).unwrap_or(a.width);
        let free = (width - time - size).max(200);
        win.widths(BIN, &[free * 48 / 100, time, free - free * 48 / 100, size]);
    }

    /// The list keeps the focus, but nothing of it is seen.
    fn bin_strip(&self, win: &Window, a: Area) {
        win.place(BIN, a.x, 111, a.width, 1);
        let focused = win.focused();
        let gone = [BIN_FIND].into_iter().chain(BIN_RESTORE..=BIN_EMPTY);
        for id in gone {
            if focused == id {
                win.focus(BIN);
            }
            win.hide(id);
        }
        if self.bin.restored.is_none() {
            win.hide(BIN_SHOW);
        }
    }

    /// The list keeps its header and the focus above the message.
    pub(super) fn bin_empty(&self, win: &Window, a: Area) {
        if self.bin.table.len() > 0 || !self.bin.loaded && !self.bin.failed {
            return;
        }
        let (mark, heading, note) = if self.bin.failed {
            (
                "\u{e7ba}",
                win.tr("Recycle Bin unavailable", "Кошик недоступний"),
                win.tr("Press F5 to try again", "Натисніть F5, щоб повторити"),
            )
        } else if !self.bin.table.all.items.is_empty() {
            (
                "\u{f002}",
                win.tr("No matches", "Збігів немає"),
                win.tr(
                    "Press Esc to clear the search",
                    "Натисніть Esc, щоб очистити пошук",
                ),
            )
        } else if self.bin.skipped > 0 {
            (
                "\u{e7ba}",
                win.tr("Some items are unavailable", "Деякі об’єкти недоступні"),
                win.tr("Press F5 to try again", "Натисніть F5, щоб повторити"),
            )
        } else {
            (
                "\u{e74d}",
                win.tr("Recycle Bin is empty", "Кошик порожній"),
                win.tr(
                    "Files that you delete will appear here",
                    "Тут з’являться файли, які ви видалите",
                ),
            )
        };
        let bare = self.bin_bare();
        let (top, foot) = match bare {
            true if self.bin_quiet() => (111, size::EDGE),
            true => (111, 46),
            false => (197, 46),
        };
        let area = [a.x, top, a.width, a.h - foot - top];
        // The last item came back, and its folder is the next thing to see.
        let back = bare && self.bin.restored.is_some();
        let below = empty::notice(win, area, mark, [heading, note], back);
        if back {
            let name = win.tr("Show in folder", "Показати в папці");
            let width = controls::command_width(name, true);
            let left = a.x + (a.width - width) / 2;
            win.tool(BIN_SHOW, Face::Tool, "\u{e8b7}", name, true);
            win.place(BIN_SHOW, left, below, width, size::BUTTON);
        }
    }

    pub(super) fn bin_menu(&mut self, win: &Window, pt: Option<POINT>) -> Result<()> {
        let row = match pt {
            Some(pt) => win.row_at(BIN, pt),
            None => Selection::context_row(win.child(BIN)),
        };
        let items = self.bin_selected(win);
        let Some(at) = pt.or_else(|| win.row_anchor(BIN, row)) else {
            return Ok(());
        };
        if row.is_none() || items.is_empty() {
            return Ok(());
        }
        let idle = self.bin.job.is_none();
        let mut menu = Menu::default();
        let restore = win.tr("Restore items", "Відновити вибрані");
        menu.option(BIN_RESTORE, restore, false, idle)
            .mark("\u{e7a7}");
        let elsewhere = win.tr("Restore to…", "Відновити в…");
        menu.option(RESTORE_TO, elsewhere, false, idle)
            .mark("\u{e8b7}");
        if items.len() == 1 {
            menu.action(
                context::COPY_PATH,
                win.tr("Copy original path", "Копіювати початковий шлях"),
            )
            .mark("\u{e71b}");
        }
        menu.separator();
        let erase = win.tr("Delete permanently\tDel", "Видалити назавжди\tDel");
        menu.option(BIN_ERASE, erase, false, idle)
            .mark("\u{e711}")
            .danger();
        let id = menu.at(win, at)?;
        // The list can have been read again while the menu was open.
        if id == 0 || self.bin_selected(win) != items {
            return Ok(());
        }
        if id == context::COPY_PATH {
            context::copy_path(win, &items[0].back);
        } else if id == RESTORE_TO {
            self.restore_elsewhere(win, items);
        } else {
            self.bin_action(win, id);
        }
        Ok(())
    }

    pub(super) fn bin_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> Option<bool> {
        let Modifiers { ctrl, alt, .. } = mods;
        match key {
            VK_ESCAPE if !win.value(BIN_FIND).is_empty() => {
                win.text(BIN_FIND, "");
                self.bin_filter(win);
                win.focus(BIN);
            }
            VK_ESCAPE => self.leave_page(win),
            VK_LEFT if alt => self.leave_page(win),
            VK_BACK if id == BIN => self.leave_page(win),
            VK_F if ctrl && self.bin_bare() => {}
            VK_F if ctrl => win.select_all(BIN_FIND),
            VK_F5 => self.bin_action(win, BIN_REFRESH),
            VK_A if ctrl && id == BIN => {
                Selection::select_all(win.child(BIN));
                self.bin_selection(win);
            }
            VK_RETURN if id == BIN_FIND => win.focus(BIN),
            VK_RETURN if id == BIN => {}
            VK_DELETE if id == BIN && !ctrl && !alt => self.bin_action(win, BIN_ERASE),
            VK_SPACE | VK_BACK | VK_RETURN => return Some(false),
            VK_H if ctrl => return Some(true),
            _ => return None,
        }
        Some(true)
    }
}

/// The items to restore and the files they take the place of. Closing any
/// question cancels everything.
fn decide(
    mut items: Vec<Deleted>,
    taken: &[Conflict],
    mut ask: impl FnMut(&Conflict) -> Option<Reaction>,
) -> Option<(Vec<Deleted>, Vec<PathBuf>)> {
    let mut replace = Vec::new();
    let mut rules = Vec::new();
    for conflict in taken {
        let rule = rules.iter().find(|(clash, _)| *clash == conflict.clash);
        let choice = match rule {
            Some(&(_, choice)) => choice,
            None => {
                let Reaction::Conflict { choice, all } = ask(conflict)? else {
                    return None;
                };
                if all {
                    rules.push((conflict.clash, choice));
                }
                choice
            }
        };
        match choice {
            Choice::Both => {}
            Choice::Replace => replace.push(conflict.existing.path.clone()),
            Choice::Skip => items.retain(|item| item.bin != conflict.incoming.path),
        }
    }
    Some((items, replace))
}

/// What a command for the whole bin takes, whatever the search shows.
fn whole(win: &Window, items: &[Deleted]) -> String {
    let size = bytes(items.iter().map(|i| i.size).sum(), win.uk());
    let count = noun(win, items.len());
    if win.uk() {
        format!("У Кошику {count}, {size}. Пошук на це не впливає.")
    } else {
        format!("The Recycle Bin holds {count}, {size}. The search does not limit this.")
    }
}

fn restore_question(win: &Window, items: &[Deleted]) -> String {
    let title = win.tr("Restore everything?", "Відновити все?");
    let where_to = win.tr(
        "Everything goes back to the folders it was deleted from.",
        "Усе повернеться в папки, звідки його видалили.",
    );
    format!("{title}\n{}\n{where_to}", whole(win, items))
}

/// The first line is the title of the question.
fn erase_question(win: &Window, items: &[Deleted], all: bool) -> String {
    let size = bytes(items.iter().map(|i| i.size).sum(), win.uk());
    let count = noun(win, items.len());
    let title = if all {
        win.tr("Empty the Recycle Bin?", "Очистити Кошик?")
            .to_owned()
    } else {
        format!(
            "{} {count}?",
            win.tr("Permanently delete", "Видалити назавжди")
        )
    };
    let scope = match (all, items) {
        (true, _) => whole(win, items),
        (false, [item]) => {
            let name = item.back.file_name().unwrap_or_default();
            format!("{}, {size}.", name.to_string_lossy())
        }
        (false, _) => format!("{} {size}.", win.tr("Total size:", "Загальний розмір:")),
    };
    let warning = win.tr("This cannot be undone.", "Цю дію не можна скасувати.");
    format!("{title}\n{scope}\n{warning}")
}

#[cfg(test)]
mod tests;
