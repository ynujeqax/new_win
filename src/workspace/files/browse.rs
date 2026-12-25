//! The contents of an archive shown over the folder of a pane. Its names are
//! foreign text: nothing is started from here and no name is used as a path.
use super::{
    archive::{Asked, Step, beside, contents, explain},
    model::{entry_icon, file_kind},
    *,
};
use crate::{
    message::{self, Mark, Message, extract},
    theme::size,
    workspace::{
        chrome::{Area, Face, PARTS, Text},
        controls::{self, Button},
        window::Menu,
    },
};
use new_win::{
    files::Entry,
    native::archive::{self, Checked, Chosen, Fault, Kind, List, Lock, Summary, parts},
};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};
use windows::Win32::Foundation::POINT;

const NAMES: [(&str, &str); 4] = [
    ("Name", "Ім’я"),
    ("Modified", "Змінено"),
    ("Type", "Тип"),
    ("Size", "Розмір"),
];
const TYPE_COLUMN: usize = 2;

#[derive(Debug)]
pub(super) enum Done {
    /// With the size of the archive itself.
    Listed(archive::Result<List>, u64),
    /// The password works. A check may have been waiting for it.
    Opened(String, bool, archive::Result<()>),
    Checked(archive::Result<Option<Checked>>),
}

enum What {
    Reading,
    Opening,
    Checking { read: Arc<AtomicU64>, total: u64 },
}

struct Job {
    token: Token,
    what: What,
}

struct Names {
    list: List,
    /// The names again, always with the same slashes.
    paths: Vec<String>,
}

struct Row {
    size: Option<u64>,
    locked: bool,
    failed: bool,
}

/// One folder of the archive.
#[derive(Default)]
struct Level {
    /// For sorting, searching and icons.
    listing: Listing,
    rows: Vec<Row>,
}

impl Level {
    /// Many archives name no folders, so they are found by their contents.
    fn read(names: &Names, place: &str, failed: &HashSet<String>) -> Self {
        let mut found = Self::default();
        let mut folders: HashMap<_, usize> = HashMap::new();
        for (entry, path) in names.list.entries.iter().zip(&names.paths) {
            let rest = if place.is_empty() {
                Some(&**path)
            } else {
                path.strip_prefix(place).and_then(|r| r.strip_prefix('/'))
            };
            let Some(rest) = rest.filter(|rest| !rest.is_empty()) else {
                continue;
            };
            let (name, inner) = match rest.split_once('/') {
                Some((name, _)) => (name, true),
                None => (rest, false),
            };
            let folder = inner || entry.kind == Kind::Folder;
            let bad = failed.contains(path);
            let time = entry.modified.filter(|_| !inner);
            if folder {
                if let Some(&n) = folders.get(name) {
                    let row: &mut Row = &mut found.rows[n];
                    row.failed |= bad;
                    let old: &mut Option<_> = &mut found.listing.entries[n].modified;
                    *old = time.or(*old);
                    continue;
                }
                folders.insert(name, found.rows.len());
            }
            let size = entry.size.filter(|_| !folder);
            let mut item = Entry::named(name.into(), folder, size.unwrap_or(0), time);
            item.link = entry.kind == Kind::Other;
            found.listing.entries.push(item);
            found.rows.push(Row {
                size,
                locked: entry.locked && !inner,
                failed: bad,
            });
        }
        found
    }
}

#[derive(Default)]
struct Table {
    all: Rc<Level>,
    view: Vec<usize>,
    uk: bool,
    /// The locks have their own place between the date and the type.
    wide: Cell<bool>,
}

impl Table {
    fn row(&self, row: usize) -> Option<(&Entry, &Row)> {
        let n = *self.view.get(row)?;
        Some((self.all.listing.entries.get(n)?, self.all.rows.get(n)?))
    }

    fn name(&self, row: usize) -> Option<String> {
        let name = &self.row(row)?.0.name;
        Some(name.to_string_lossy().into_owned())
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
        self.row(row).is_some_and(|(entry, _)| entry.folder)
    }
    fn icon(&self, row: usize) -> Option<(&'static str, u32)> {
        let (entry, row) = self.row(row)?;
        Some(if row.failed {
            ("\u{e7ba}", 0xffca89)
        } else {
            entry_icon(entry)
        })
    }
    fn mark(&self, row: usize, column: usize) -> Option<&'static str> {
        let row = self.row(row).filter(|_| column == TYPE_COLUMN)?.1;
        if row.failed {
            return Some("\u{e7ba}");
        }
        (row.locked && !self.wide.get()).then_some("\u{e1f6}")
    }
    fn locked(&self, row: usize, column: usize) -> bool {
        column + 1 == TYPE_COLUMN && self.wide.get() && self.row(row).is_some_and(|r| r.1.locked)
    }
    fn value(&self, row: usize, column: usize) -> String {
        let Some((entry, row)) = self.row(row) else {
            return String::new();
        };
        let tr = |en: &str, uk: &str| if self.uk { uk } else { en }.to_owned();
        match column {
            0 => entry.name.to_string_lossy().into_owned(),
            1 => entry
                .modified
                .and_then(|time| local::short_date(time, self.uk))
                .unwrap_or_else(|| "—".into()),
            TYPE_COLUMN if row.failed && entry.folder => tr("Has damaged files", "Має пошкоджені"),
            TYPE_COLUMN if row.failed => tr("Damaged", "Пошкоджено"),
            TYPE_COLUMN if entry.link => tr("Link", "Посилання"),
            TYPE_COLUMN if entry.folder => tr("Folder", "Папка"),
            TYPE_COLUMN => file_kind(entry, self.uk),
            _ => row.size.map_or("—".into(), |size| bytes(size, self.uk)),
        }
    }
}

#[derive(Default)]
pub(super) struct Page {
    path: PathBuf,
    size: u64,
    /// Everything in the archive, counted once for the status.
    whole: Summary,
    names: Option<Rc<Names>>,
    fault: Option<Fault>,
    /// The folder on screen, names between slashes.
    place: String,
    table: Rc<Table>,
    sort: (usize, bool),
    /// Only until the page is closed.
    secret: Option<String>,
    /// Files that did not pass the check.
    failed: HashSet<String>,
    message: String,
    job: Option<Job>,
}

impl Page {
    fn name(&self) -> String {
        let name = self.path.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    fn lock(&self) -> Lock {
        match (&self.names, &self.secret) {
            (Some(names), secret) if names.list.lock == Lock::Closed || secret.is_none() => {
                names.list.lock
            }
            (None, _) if self.fault == Some(Fault::Locked) => Lock::Closed,
            _ => Lock::None,
        }
    }

    fn summary(&self, chosen: Option<&Chosen>) -> Summary {
        let mut found = Summary::default();
        let Some(names) = &self.names else {
            return found;
        };
        found.more = !names.list.whole;
        for entry in &names.list.entries {
            if entry.kind == Kind::File && chosen.is_none_or(|c| c.takes(&entry.name)) {
                found.files += 1;
                found.size = found.size.saturating_add(entry.size.unwrap_or(0));
                found.locked |= entry.locked && self.secret.is_none();
            }
        }
        found
    }

    /// The path of the archive goes on with the folder inside.
    fn address(&self) -> PathBuf {
        let mut path = self.path.clone();
        path.extend(parts(&self.place));
        path
    }
}

/// Work without a page has no use.
impl Drop for Job {
    fn drop(&mut self) {
        self.token.store(true, Ordering::Relaxed);
    }
}

/// A button in the second line of a page.
pub(super) struct Command<'a> {
    pub id: u16,
    pub mark: &'static str,
    pub name: &'a str,
    /// The main one of the page.
    pub main: bool,
    /// A line stands before it.
    pub apart: bool,
}

/// `explain` as a sentence of its own.
fn sentence(win: &Window, fault: &Fault) -> String {
    let text = explain(win, fault);
    let mut rest = text.trim_end_matches('.').chars();
    let first = rest.next().into_iter().flat_map(char::to_uppercase);
    first.chain(rest).collect()
}

pub(super) fn create(win: &mut Window) -> Result<()> {
    win.button(ARC_UP, "")?;
    win.button(ARC_REFRESH, "")?;
    win.edit(ARC_FIND, ("Search", "Пошук"), false)?;
    for id in [ARC_ALL, ARC_SOME, ARC_CHECK, ARC_ENTER] {
        win.button(id, "")?;
    }
    for (id, kind) in [(ARC_LOCK, Text::Strip), (ARC_NOTE, Text::StripNote)] {
        win.label(id)?;
        win.lettering(id, kind);
    }
    win.list(ARC, &NAMES, &[3])?;
    win.name_table(ARC, ("Files in the archive", "Файли в архіві"));
    Ok(())
}

impl Files {
    pub(super) fn archive_shown(&self) -> bool {
        matches!(self.preview, Some(Preview::Archive))
    }

    pub(super) fn archive_name(&self) -> String {
        self.browse.name()
    }

    pub(super) fn archive_address(&self) -> String {
        self.browse.address().to_string_lossy().into_owned()
    }

    pub(super) fn show_archive(&mut self, win: &Window, path: PathBuf) {
        self.finish_filter(win);
        self.stop_size(win);
        win.turn_page();
        self.end_preview(win);
        self.preview = Some(Preview::Archive);
        self.browse = Page {
            path,
            ..Default::default()
        };
        self.browse_place(win, String::new(), &[]);
        win.focus(ARC);
        self.browse_read(win);
        if new_win::native::tasks::held(win.handle) {
            self.settle(win, READING, |f, _| f.browse.job.is_some());
        }
    }

    pub(super) fn close_archive(&mut self, win: &Window) {
        self.browse = Page::default();
        win.text(ARC_FIND, "");
        self.sync(win);
    }

    fn browse_job(
        &mut self,
        win: &Window,
        what: What,
        work: impl FnOnce(&Token) -> Done + Send + 'static,
    ) {
        self.browse.job = None;
        let token = Token::default();
        let own = token.clone();
        self.browse.message.clear();
        self.browse.job = Some(Job { token, what });
        self.submit_archive(win, move || {
            let done = work(&own);
            Step::Page(own, done)
        });
        self.browse_detail(win);
    }

    fn browse_read(&mut self, win: &Window) {
        let path = self.browse.path.clone();
        self.browse_job(win, What::Reading, move |token| {
            let size = path.metadata().map_or(0, |data| data.len());
            Done::Listed(archive::list(&path, || !cancelled(token)), size)
        });
    }

    pub(super) fn browse_ready(&mut self, win: &Window, token: &Token, done: Done) {
        // An answer for a page that was closed or asked for something else.
        let current = self.browse.job.as_ref();
        if !current.is_some_and(|job| Arc::ptr_eq(&job.token, token)) {
            return;
        }
        self.browse.job = None;
        match done {
            Done::Listed(result, size) => {
                let kept = self.browse_selected(win);
                self.browse.size = size;
                self.browse.failed.clear();
                self.browse.fault = result.as_ref().err().cloned();
                self.browse.names = result.ok().map(|list| {
                    let join = |name: &str| parts(name).collect::<Vec<_>>().join("/");
                    let paths = list.entries.iter().map(|e| join(&e.name)).collect();
                    Rc::new(Names { list, paths })
                });
                self.browse.whole = self.browse.summary(None);
                let mut place = self.browse.place.clone();
                if self.browse_level(&place).rows.is_empty() {
                    place.clear();
                }
                self.browse_place(win, place, &kept);
            }
            Done::Opened(secret, check, Ok(())) => {
                self.browse.secret = Some(secret);
                self.browse.message = win.tr("Password accepted", "Пароль прийнято").into();
                self.layout(win);
                if check {
                    self.browse_check(win);
                } else {
                    win.focus(ARC);
                }
            }
            Done::Opened(_, check, Err(Fault::Password)) => {
                let failure = win.tr(
                    "Could not open the archive with this password",
                    "Не вдалося відкрити архів із цим паролем",
                );
                self.browse_password(win, failure, check);
            }
            Done::Opened(_, _, Err(fault)) | Done::Checked(Err(fault)) => {
                self.browse.message = format!("{}: {}", self.browse.name(), explain(win, &fault));
            }
            Done::Checked(Ok(None)) => {}
            Done::Checked(Ok(Some(found))) => {
                win.stop_timer(ARCHIVE_TIMER);
                self.browse_checked(win, &found);
            }
        }
        self.browse_detail(win);
    }

    fn browse_level(&self, place: &str) -> Level {
        let names = self.browse.names.as_ref();
        names.map_or_else(Level::default, |names| {
            Level::read(names, place, &self.browse.failed)
        })
    }

    /// Shows a folder of the archive with these names selected.
    fn browse_place(&mut self, win: &Window, place: String, kept: &[String]) {
        win.turn_page();
        let all = Rc::new(self.browse_level(&place));
        self.browse.place = place;
        self.browse.table = Rc::new(Table {
            all,
            wide: self.browse.table.wide.clone(),
            ..Default::default()
        });
        self.browse_rows(win, kept);
        self.sync(win);
        self.layout(win);
    }

    fn browse_rows(&mut self, win: &Window, kept: &[String]) {
        let all = self.browse.table.all.clone();
        let (column, descending) = self.browse.sort;
        let sort = Sort {
            column: [Column::Name, Column::Modified, Column::Kind, Column::Size][column],
            descending,
        };
        let sizes = |n: usize| all.rows.get(n).and_then(|row| row.size);
        let query = win.value(ARC_FIND);
        let view = all.listing.view_with_sizes(&query, true, sort, sizes);
        let table = Rc::new(Table {
            all,
            view,
            uk: win.uk(),
            wide: self.browse.table.wide.clone(),
        });
        let rows: Vec<_> = (0..table.len())
            .filter(|&row| table.name(row).is_some_and(|name| kept.contains(&name)))
            .collect();
        let focus = rows.first().copied().or((table.len() > 0).then_some(0));
        let selection = Selection {
            rows,
            focus,
            mark: focus,
        };
        self.browse.table = table.clone();
        let list = win.child(ARC);
        controls::table(list, ARC, table, &selection, focus.is_some());
        controls::sorted(list, ARC, column, descending);
    }

    pub(super) fn browse_filter(&mut self, win: &Window) {
        let kept = self.browse_selected(win);
        self.browse_rows(win, &kept);
        self.layout(win);
    }

    pub(super) fn browse_column(&mut self, win: &Window, column: usize) {
        if column >= NAMES.len() {
            return;
        }
        let descending = match self.browse.sort {
            (old, descending) if old == column => !descending,
            _ => matches!(column, 1 | 3),
        };
        self.browse.sort = (column, descending);
        self.browse_filter(win);
    }

    fn browse_selected(&self, win: &Window) -> Vec<String> {
        let rows = Selection::read(win.child(ARC)).rows;
        rows.into_iter()
            .filter_map(|row| self.browse.table.name(row))
            .collect()
    }

    pub(super) fn browse_selection(&mut self, win: &Window) {
        controls::finish_selection(win.child(ARC));
        self.browse.message.clear();
        self.browse_detail(win);
    }

    pub(super) fn browse_open(&mut self, win: &Window, row: usize) {
        let Some(name) = self.browse.table.name(row) else {
            return;
        };
        if !self.browse.table.is_folder(row) {
            self.browse.message = win
                .tr(
                    "Extract the file to open it",
                    "Щоб відкрити файл, спершу розпакуйте його",
                )
                .into();
            return self.browse_detail(win);
        }
        let place = if self.browse.place.is_empty() {
            name
        } else {
            format!("{}/{name}", self.browse.place)
        };
        win.text(ARC_FIND, "");
        self.browse.message.clear();
        self.browse_place(win, place, &[]);
        win.focus(ARC);
    }

    /// One folder up, and from the top back to the folder with the archive.
    fn browse_up(&mut self, win: &Window) {
        if self.browse.place.is_empty() {
            return self.leave_page(win);
        }
        let old = std::mem::take(&mut self.browse.place);
        let (place, name) = old.rsplit_once('/').unwrap_or(("", &old));
        win.text(ARC_FIND, "");
        self.browse.message.clear();
        self.browse_place(win, place.into(), &[name.into()]);
        win.focus(ARC);
    }

    /// A folder of the address: inside the archive or before it.
    pub(super) fn browse_address(&mut self, win: &Window, path: PathBuf) {
        if let Ok(rest) = path.strip_prefix(&self.browse.path) {
            let place = rest.to_string_lossy().replace('\\', "/");
            if place.is_empty() || !self.browse_level(&place).rows.is_empty() {
                win.text(ARC_FIND, "");
                self.browse_place(win, place, &[]);
                return win.focus(ARC);
            }
        }
        self.end_preview(win);
        if self.pane().location.folder() != Some(&*path) {
            self.read(win, path, Move::Open);
        }
        win.focus(self.content_focus());
    }

    pub(super) fn browse_action(&mut self, win: &Window, id: u16) {
        if !self.archive_shown() {
            return;
        }
        match id {
            ARC_UP => self.browse_up(win),
            ARC_REFRESH => self.browse_read(win),
            ARC_ALL => self.browse_unpack(win, None),
            ARC_SOME => {
                let names: HashSet<_> = self.browse_selected(win).into_iter().collect();
                if !names.is_empty() {
                    let folder = self.browse.place.clone();
                    self.browse_unpack(win, Some(Chosen { folder, names }));
                }
            }
            ARC_CHECK if self.browse_checking() => {
                self.browse.job = None;
                win.stop_timer(ARCHIVE_TIMER);
                let text = win.tr("The check was stopped", "Перевірку зупинено");
                self.browse.message = text.into();
                self.layout(win);
            }
            ARC_CHECK => self.browse_check(win),
            ARC_ENTER => self.browse_password(win, "", false),
            _ => {}
        }
    }

    fn browse_unpack(&mut self, win: &Window, chosen: Option<Chosen>) {
        let page = &self.browse;
        let Some(folder) = beside(&page.path) else {
            return;
        };
        if page.names.is_none() || page.lock() == Lock::Closed {
            return;
        }
        let asked = Asked {
            path: page.path.clone(),
            folder,
            summary: page.summary(chosen.as_ref()),
            secret: page.secret.clone(),
            chosen,
        };
        self.ask_archive(win, asked, "");
    }

    fn browse_password(&mut self, win: &Window, failure: &str, check: bool) {
        let about = contents(win, &self.browse.summary(None));
        let question = extract::Question {
            title: win.tr("Enter password", "Введіть пароль"),
            folder: None,
            phone: false,
            locked: true,
            failure,
            about: &|_| format!("{}   ·   {about}", self.browse.name()),
        };
        win.finish_page();
        let answer = match extract::show(win.handle, win.uk(), &question) {
            Ok(answer) => answer.and_then(|answer| answer.secret),
            Err(error) => return win.error(&error.message()),
        };
        let Some(secret) = answer else { return };
        let path = self.browse.path.clone();
        self.browse_job(win, What::Opening, move |_| {
            let result = archive::unlock(&path, &secret);
            Done::Opened(secret, check, result)
        });
    }

    fn browse_checking(&self) -> bool {
        let job = self.browse.job.as_ref();
        job.is_some_and(|job| matches!(job.what, What::Checking { .. }))
    }

    fn browse_check(&mut self, win: &Window) {
        match self.browse.lock() {
            Lock::Closed => return,
            Lock::Password => return self.browse_password(win, "", true),
            Lock::None => {}
        }
        if self.browse.names.is_none() {
            return;
        }
        let read = Arc::new(AtomicU64::new(0));
        let what = What::Checking {
            read: read.clone(),
            total: self.browse.summary(None).size,
        };
        let (path, secret) = (self.browse.path.clone(), self.browse.secret.clone());
        self.browse_job(win, what, move |token| {
            let go = |n| {
                read.fetch_add(n, Ordering::Relaxed);
                !cancelled(token)
            };
            Done::Checked(archive::check(&path, secret.as_deref(), go))
        });
        win.timer(ARCHIVE_TIMER, 250);
        self.layout(win);
    }

    /// The status tells how far the check is.
    pub(super) fn browse_timer(&self, win: &Window) {
        if self.browse_checking() {
            self.browse_detail(win);
        } else {
            win.stop_timer(ARCHIVE_TIMER);
        }
    }

    fn browse_checked(&mut self, win: &Window, found: &Checked) {
        let join = |name: &str| parts(name).collect::<Vec<_>>().join("/");
        self.browse.failed = found.failed.iter().map(|(name, _)| join(name)).collect();
        let (kept, place) = (self.browse_selected(win), self.browse.place.clone());
        self.browse_place(win, place, &kept);
        let report = Report::new(win, &self.browse, found);
        self.browse.message = report.title.clone();
        self.browse_detail(win);
        let review = win.tr("Review files", "Показати файли");
        win.finish_page();
        let agreed = message::show(
            Some(win.handle),
            &Message {
                title: &report.title,
                body: &report.body,
                note: &report.note,
                mark: if report.note.is_empty() {
                    Mark::Information
                } else {
                    Mark::Warning
                },
                action: (!found.failed.is_empty()).then_some(message::Action {
                    label: review,
                    danger: false,
                }),
                dismiss: win.tr("Close", "Закрити"),
            },
        );
        if agreed {
            self.browse_review(win, &found.failed[0].0);
        }
    }

    /// Goes to the exact row.
    fn browse_review(&mut self, win: &Window, name: &str) {
        let all: Vec<_> = parts(name).collect();
        let Some((last, folders)) = all.split_last() else {
            return;
        };
        win.text(ARC_FIND, "");
        self.browse_place(win, folders.join("/"), &[last.to_string()]);
        win.focus(ARC);
    }

    pub(super) fn browse_size(&self, win: &Window) -> Option<(Text, String, i32)> {
        let page = &self.browse;
        if !self.archive_shown() || page.size == 0 {
            return None;
        }
        let whole = &page.whole;
        // The other end tells the number when all the files are on screen.
        let files = &page.table.all.listing.entries;
        let counted = page.place.is_empty() && files.iter().all(|entry| !entry.folder);
        let inside = if page.names.is_none() {
            None
        } else if whole.more || !counted {
            Some(contents(win, whole))
        } else {
            (whole.size > 0).then(|| bytes(whole.size, win.uk()))
        };
        let packed = win.tr("packed:", "в архіві");
        let packed = format!("{packed} {}", bytes(page.size, win.uk()));
        let text: Vec<_> = inside.into_iter().chain([packed]).collect();
        Some((Text::StatusEnd, text.join(PARTS), 330))
    }

    pub(super) fn browse_detail(&self, win: &Window) {
        if !self.archive_shown() {
            return;
        }
        let page = &self.browse;
        let selected = Selection::read(win.child(ARC)).rows.len();
        let (total, shown) = (page.table.all.rows.len(), page.table.len());
        let idle = page.job.is_none();
        let open = page.names.is_some() && page.lock() != Lock::Closed;
        for (id, enabled) in [
            (ARC_UP, true),
            (ARC_REFRESH, idle),
            (ARC_ALL, idle && open && total > 0),
            (ARC_SOME, idle && open && selected > 0),
            (ARC_CHECK, open && (idle || self.browse_checking())),
            (ARC_ENTER, idle),
        ] {
            win.enable(id, enabled);
        }
        let status = match page.job.as_ref().map(|job| &job.what) {
            Some(What::Reading) => win.tr("Reading the archive…", "Читаю архів…").into(),
            Some(What::Opening) => win.tr("Trying the password…", "Перевіряю пароль…").into(),
            Some(What::Checking { read, total }) => {
                let share = read.load(Ordering::Relaxed).min(*total) * 100;
                let share = share.checked_div(*total).unwrap_or(0);
                let text = win.tr("Checking the files…", "Перевіряю файли…");
                format!("{text}   {}", queue::percent(win, share))
            }
            None if !page.message.is_empty() => page.message.clone(),
            None if page.fault.is_some() => win
                .tr("The archive cannot be opened", "Архів не відкрито")
                .into(),
            None => {
                let noun = win.noun(
                    total as u64,
                    ["item", "items"],
                    ["об’єкт", "об’єкти", "об’єктів"],
                );
                let mut text = if shown == total {
                    format!("{total} {noun}")
                } else {
                    format!("{shown} {} {total}", win.tr("of", "із"))
                };
                if selected > 0 {
                    text += &format!("   ·   {selected} {}", win.tr("selected", "вибрано"));
                }
                if page.names.as_ref().is_some_and(|names| !names.list.whole) {
                    let note = win.tr("not all names could be read", "прочитано не всі імена");
                    text += &format!("   ·   {note}");
                }
                text
            }
        };
        if win.value(STATUS) != status {
            win.text(STATUS, &status);
        }
    }

    /// The first line of a page with folders of its own: the way back and up,
    /// the address and the search.
    pub(super) fn page_bar(
        &self,
        win: &Window,
        a: Area,
        [up, again, find]: [u16; 3],
        mark: &'static str,
    ) {
        Self::page_back(win, a);
        // There are no pages after it. The button keeps its place, so the
        // others stay where they are in a folder.
        win.enable(NEXT, false);
        win.place(NEXT, a.x + 45, 67, size::TOOL, size::TOOL);
        for (id, mark, name, x) in [
            (up, "\u{e74a}", win.tr("Up · Alt+↑", "Вище · Alt+↑"), 79),
            (
                again,
                "\u{e72c}",
                win.tr("Refresh · F5", "Оновити · F5"),
                113,
            ),
        ] {
            win.tool(id, Face::Icon, mark, name, false);
            win.place(id, a.x + x, 67, size::TOOL, size::TOOL);
        }
        let search = (a.width * 2 / 7).clamp(200, 274);
        let left = a.x + a.width - 16 - search;
        win.field(find, [left, 66, search, 32], "\u{e721}");
        let start = a.x + 151;
        win.field(ADDRESS, [start, 66, left - 9 - start, 32], mark);
    }

    /// Where the way back stands in a folder.
    fn page_back(win: &Window, a: Area) {
        let back = win.tr("Back · Esc", "Назад · Esc");
        win.tool(PREVIEW_BUTTON, Face::Icon, "\u{e72b}", back, false);
        win.enable(PREVIEW_BUTTON, true);
        win.place(PREVIEW_BUTTON, a.x + 11, 67, size::TOOL, size::TOOL);
    }

    /// The first line of a page without an address: the way back and the
    /// title. What stands after them starts at `end`.
    pub(super) fn page_title(win: &Window, a: Area, title: &str, end: i32) {
        Self::page_back(win, a);
        win.text(PREVIEW_NAME, title);
        let left = a.x + 56;
        win.place(PREVIEW_NAME, left, 66, end - 12 - left, 32);
    }

    /// The commands of a page, all of them in frames. They are only marks when
    /// the words have no room. Returns where the last one ends.
    pub(super) fn command_row(win: &Window, a: Area, all: &[Command]) -> i32 {
        const Y: i32 = 114;
        let words = |c: &Command| controls::command_width(c.name, true);
        // The line has as much space on both sides.
        let gap = |c: &Command| size::FRAMES * if c.apart { 2 } else { 1 } + i32::from(c.apart);
        let (left, right) = (a.x + 16 - size::FRAMES, a.x + a.width - 16);
        let whole: i32 = all.iter().map(|c| gap(c) + words(c)).sum();
        let wide = left + whole <= right;
        let mut end = left;
        for c in all {
            if c.apart {
                win.rule([end + size::FRAMES, Y + 7, 1, 18]);
            }
            let x = end + gap(c);
            let (width, height) = if wide {
                (words(c), size::BUTTON)
            } else {
                (size::FIELD, size::FIELD)
            };
            Self::command(win, c, wide);
            win.place(c.id, x, Y, width, height);
            end = x + width;
        }
        end
    }

    /// One of them. Without its words it has the same frame around the mark.
    pub(super) fn command(win: &Window, c: &Command, words: bool) {
        win.draw_button(
            c.id,
            c.name,
            Button {
                label: if words { c.name.into() } else { String::new() },
                glyph: c.mark.into(),
                active: c.main,
                frame: Some(Face::Tool),
                ..Default::default()
            },
        );
    }

    pub(super) fn browse_layout(&self, win: &Window, a: Area) {
        Self::hide_browsing(win);
        let page = &self.browse;
        self.page_bar(win, a, [ARC_UP, ARC_REFRESH, ARC_FIND], "\u{e7b8}");
        let name = page.name();
        let here = parts(&page.place).last().unwrap_or(&name);
        let cue = format!("{} {here}{PARTS}Ctrl F", win.tr("Search", "Пошук:"));
        controls::cue(win.child(ARC_FIND), &cue);

        let (mark, check) = if self.browse_checking() {
            ("\u{e71a}", win.tr("Stop checking", "Зупинити перевірку"))
        } else {
            ("\u{e83d}", win.tr("Test archive", "Перевірити архів"))
        };
        let commands = [
            (
                ARC_ALL,
                "\u{f014}",
                win.tr("Extract all", "Розпакувати все"),
            ),
            (
                ARC_SOME,
                "\u{e838}",
                win.tr("Extract selected", "Розпакувати вибране"),
            ),
            (ARC_CHECK, mark, check),
        ];
        let commands = commands.map(|(id, mark, name)| Command {
            id,
            mark,
            name,
            main: id == ARC_ALL,
            apart: id == ARC_CHECK,
        });
        Self::command_row(win, a, &commands);

        let top = if self.browse_strip(win, a, page.lock()) {
            249
        } else {
            157
        };
        let empty = page.table.len() == 0;
        let height = a.h - 46 - top;
        win.place(ARC, a.x, top, a.width, if empty { 40 } else { height });
        let width = columns::width_of(win, ARC).unwrap_or(a.width);
        let [name, kind, size, time, _] = columns::unlabelled(width);
        page.table.wide.set(width >= 780);
        win.widths(ARC, &[name, time, kind, size]);
    }

    /// Says what the password is needed for. False when nothing is locked.
    fn browse_strip(&self, win: &Window, a: Area, lock: Lock) -> bool {
        if lock == Lock::None {
            for id in [ARC_LOCK, ARC_NOTE, ARC_ENTER] {
                win.hide(id);
            }
            return false;
        }
        let (x, width) = (a.x + 16, a.width - 32);
        win.strip([x, 173, width, 62], "\u{e1f6}");
        let title = if lock == Lock::Closed {
            win.tr(
                "Windows cannot open this protection",
                "Windows не відкриває такий захист",
            )
        } else {
            win.tr(
                "Password required to extract",
                "Для розпакування потрібен пароль",
            )
        };
        win.text(ARC_LOCK, title);
        let note = if self.browse.names.is_some() {
            win.tr(
                "You can browse the filenames in this archive",
                "Імена файлів у цьому архіві можна переглядати",
            )
        } else {
            win.tr(
                "The filenames are protected too",
                "Імена файлів також захищено",
            )
        };
        win.text(ARC_NOTE, note);
        let mut room = width - 51 - 14;
        if lock == Lock::Password {
            let name = win.tr("Enter password", "Ввести пароль");
            let button = controls::command_width(name, true);
            win.tool(ARC_ENTER, Face::Strip, "\u{e8d7}", name, false);
            let left = x + width - 20 - button;
            win.place(ARC_ENTER, left, 188, button, size::BUTTON);
            room -= button + 16;
        } else {
            win.hide(ARC_ENTER);
        }
        win.place(ARC_LOCK, x + 51, 184, room, 22);
        win.place(ARC_NOTE, x + 51, 206, room, 20);
        true
    }

    pub(super) fn browse_empty(&self, win: &Window, a: Area) {
        let page = &self.browse;
        if page.table.len() > 0 || page.names.is_none() && page.fault.is_none() {
            return;
        }
        let reason;
        let (mark, heading, note) = if let Some(fault) = &page.fault {
            reason = sentence(win, fault);
            (
                "\u{e7ba}",
                win.tr("The archive cannot be opened", "Архів не відкрито"),
                &*reason,
            )
        } else if !page.table.all.rows.is_empty() {
            (
                "\u{f002}",
                win.tr("No matches", "Збігів немає"),
                win.tr(
                    "Press Esc to clear the search",
                    "Натисніть Esc, щоб очистити пошук",
                ),
            )
        } else {
            (
                "\u{e7b8}",
                win.tr("The archive is empty", "Архів порожній"),
                win.tr("There is nothing to extract", "Розпаковувати нічого"),
            )
        };
        let start = if page.lock() == Lock::None { 197 } else { 289 };
        let area = [a.x, start, a.width, a.h - 46 - start];
        empty::notice(win, area, mark, [heading, note], false);
    }

    pub(super) fn browse_menu(&mut self, win: &Window, pt: Option<POINT>) -> Result<()> {
        let row = match pt {
            Some(pt) => win.row_at(ARC, pt),
            None => Selection::context_row(win.child(ARC)),
        };
        let names = self.browse_selected(win);
        let Some(at) = pt.or_else(|| win.row_anchor(ARC, row)) else {
            return Ok(());
        };
        let idle = self.browse.job.is_none();
        let open = idle && self.browse.names.is_some() && self.browse.lock() != Lock::Closed;
        let chosen = row.filter(|_| !names.is_empty());
        let folder = chosen.filter(|&row| names.len() == 1 && self.browse.table.is_folder(row));
        let mut menu = Menu::default();
        if folder.is_some() {
            menu.action(OPEN_ITEM, win.tr("Open\tEnter", "Відкрити\tEnter"))
                .mark("\u{e8b7}");
        }
        if chosen.is_some() {
            let name = win.tr("Extract selected…", "Розпакувати вибране…");
            menu.option(ARC_SOME, name, false, open).mark("\u{e838}");
            menu.separator();
        }
        let name = win.tr("Extract all…", "Розпакувати все…");
        menu.option(ARC_ALL, name, false, open).mark("\u{f014}");
        let name = win.tr("Test archive", "Перевірити архів");
        menu.option(ARC_CHECK, name, false, open).mark("\u{e83d}");
        let place = self.browse.place.clone();
        let id = menu.at(win, at)?;
        // The list can have been read again while the menu was open.
        if id == 0 || self.browse.place != place || self.browse_selected(win) != names {
            return Ok(());
        }
        match folder {
            Some(row) if id == OPEN_ITEM => self.browse_open(win, row),
            _ => self.browse_action(win, id),
        }
        Ok(())
    }

    pub(super) fn browse_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> Option<bool> {
        let Modifiers { ctrl, alt, .. } = mods;
        match key {
            VK_ESCAPE if id == ADDRESS => {
                self.sync(win);
                win.focus(ARC);
            }
            VK_ESCAPE if !win.value(ARC_FIND).is_empty() => {
                win.text(ARC_FIND, "");
                self.browse_filter(win);
                win.focus(ARC);
            }
            VK_ESCAPE if self.browse_checking() => self.browse_action(win, ARC_CHECK),
            VK_ESCAPE => self.leave_page(win),
            VK_UP | VK_LEFT if alt => self.browse_up(win),
            VK_BACK if id == ARC => self.browse_up(win),
            VK_F if ctrl => win.select_all(ARC_FIND),
            _ if asks_address(key, mods) => win.select_all(ADDRESS),
            VK_F5 => self.browse_action(win, ARC_REFRESH),
            VK_A if ctrl && id == ARC => {
                Selection::select_all(win.child(ARC));
                self.browse_selection(win);
            }
            VK_RETURN if id == ARC_FIND => win.focus(ARC),
            VK_RETURN if id == ADDRESS => {
                let path = typed_path(&win.value(ADDRESS));
                if !path.as_os_str().is_empty() {
                    self.browse_address(win, path);
                }
            }
            VK_RETURN if id == ARC => {
                if let [row] = Selection::read(win.child(ARC)).rows[..] {
                    self.browse_open(win, row);
                }
            }
            VK_SPACE | VK_BACK | VK_RETURN => return Some(false),
            VK_H if ctrl => return Some(true),
            _ => return None,
        }
        Some(true)
    }
}

/// What a check found, in words.
struct Report {
    title: String,
    body: String,
    /// Empty when nothing is wrong.
    note: String,
}

impl Report {
    fn new(win: &Window, page: &Page, found: &Checked) -> Self {
        let name = page.name();
        let bad = found.failed.len();
        let files = win.noun(
            found.files as u64,
            ["file", "files"],
            ["файл", "файли", "файлів"],
        );
        if bad == 0 && found.torn.is_none() {
            let sums = page.names.as_ref().is_some_and(|names| names.list.sums);
            let sums = sums && found.unproven == 0;
            let body = match (sums, win.uk()) {
                (true, false) => format!(
                    "{name} passed the integrity check: {} {files}.",
                    found.files
                ),
                (true, true) => {
                    format!("Перевірка цілості {name} успішна: {} {files}.", found.files)
                }
                (false, false) => format!(
                    "{name} can be read to its end: {} {files}. It has no checksums of files to compare, so changed contents would not be noticed.",
                    found.files
                ),
                (false, true) => format!(
                    "{name} читається до кінця: {} {files}. У ньому немає контрольних сум файлів, які можна звірити, тож змінений вміст лишився б непоміченим.",
                    found.files
                ),
            };
            let title = win.tr("No problems found", "Проблем не знайдено");
            return Self {
                title: title.into(),
                body,
                note: String::new(),
            };
        }
        let mut body = match (bad, win.uk()) {
            (0, false) => format!("{name} could not be read to its end."),
            (0, true) => format!("{name} не вдалося прочитати до кінця."),
            (1, false) => format!("One file in {name} failed the integrity check."),
            (1, true) => format!("Один файл у {name} не пройшов перевірку цілості."),
            (_, false) => format!("{bad} files in {name} failed the integrity check."),
            (_, true) => format!("У {name} не пройшли перевірку цілості файли: {bad}."),
        };
        if bad > 0 && found.torn.is_some() {
            body += win.tr(
                " The rest of the archive could not be read.",
                " Решту архіву прочитати не вдалося.",
            );
        }
        let first = match found.failed.first() {
            Some((first, _)) => parts(first).last().unwrap_or_default().to_owned(),
            None => explain(win, found.torn.as_ref().unwrap_or(&Fault::Damaged)),
        };
        let first = match bad {
            0 | 1 => first,
            _ if win.uk() => format!("{first} та ще {}", bad - 1),
            _ => format!("{first} and {} more", bad - 1),
        };
        let kept = win.tr(
            "The source archive was left unchanged.",
            "Сам архів не змінено.",
        );
        let title = win.tr("Archive check failed", "Архів має пошкодження");
        Self {
            title: title.into(),
            body,
            note: format!("{first}\n{kept}"),
        }
    }
}

#[cfg(test)]
mod tests;
