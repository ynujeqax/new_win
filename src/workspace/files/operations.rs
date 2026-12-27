//! Change the selected files. Windows performs the work on its own thread and
//! owns every progress, conflict and confirmation dialog.
use super::{bin::noun, model::entry_icon, *};
use crate::{
    clipboard::{self, Loose},
    message::{
        choice::{self, Choice as Question, Detail, Side, Style},
        rename as names,
    },
    workspace::{controls, window::Menu},
};
use new_win::{files::labels::Key, native::tasks::kept as notice};
use shell::{
    operations::{
        Change, Outcome, Source, change, create_folder, file_name, gather, kept, shared_badly,
    },
    rename,
    templates::Template,
    undo::{Kind, Undo, undo},
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    thread::JoinHandle,
};
use windows::Win32::{Foundation::HWND, Storage::FileSystem::FILE_ID_INFO};

pub(super) const CUT: u16 = 900;
pub(super) const COPY: u16 = CUT + 1;
pub(super) const PASTE: u16 = COPY + 1;
pub(super) const RENAME: u16 = PASTE + 1;
pub(super) const RECYCLE: u16 = RENAME + 1;
pub(super) const DELETE: u16 = RECYCLE + 1;
/// The button with a folder and kinds of files.
pub(super) const CREATE: u16 = DELETE + 1;
pub(super) const NEW_FOLDER: u16 = CREATE + 1;
pub(super) const EXTRACT: u16 = NEW_FOLDER + 1;
pub(super) const PACK: u16 = EXTRACT + 1;
pub(super) const UNDO: u16 = PACK + 1;
pub(super) const SHOW_ITEM: u16 = UNDO + 1;
/// The field over a name in the list.
pub(super) const NAME: u16 = SHOW_ITEM + 1;
pub(super) const OPEN_OUTSIDE: u16 = NAME + 1;
/// The chosen items go to the pane that F6 would open.
pub(super) const COPY_ACROSS: u16 = OPEN_OUTSIDE + 1;
pub(super) const MOVE_ACROSS: u16 = COPY_ACROSS + 1;
/// The chosen items go into a new folder beside them.
pub(super) const GATHER: u16 = MOVE_ACROSS + 1;
/// Selects what the next pane does not have.
pub(super) const DIFFERENT: u16 = GATHER + 1;
pub(super) const REDO: u16 = DIFFERENT + 1;
/// Selects all copies of a file but one.
pub(super) const EXTRA: u16 = REDO + 1;

thread_local! {
    /// The state of the clipboard after the cut, and what was cut.
    static CUT_NOW: RefCell<Option<(u32, HashSet<Key>)>> = const { RefCell::new(None) };
}

pub(super) fn is_cut(key: impl FnOnce() -> Option<Key>) -> bool {
    CUT_NOW.with_borrow(|cut| {
        let cut = cut.as_ref();
        cut.is_some_and(|(_, keys)| key().is_some_and(|key| keys.contains(&key)))
    })
}

/// Results from subfolders can hold a folder and also what is inside it. The
/// contents go together with their folder.
fn without_contents(sources: Vec<Source>) -> Vec<Source> {
    let folder = |source: &Source| match source {
        Source::Found(item) if item.is_directory() => Some(item.path().to_owned()),
        _ => None,
    };
    let folders: HashSet<PathBuf> = sources.iter().filter_map(folder).collect();
    let inside = |source: &Source| {
        let mut above = source.path().ancestors().skip(1);
        above.any(|path| folders.contains(path))
    };
    match folders.is_empty() {
        true => sources,
        false => sources.into_iter().filter(|s| !inside(s)).collect(),
    }
}

/// The first line is the title of the question.
fn delete_question(win: &Window, sources: &[Source], folders: bool) -> String {
    let title = format!(
        "{} {}?",
        win.tr("Permanently delete", "Видалити назавжди"),
        noun(win, sources.len())
    );
    let name = match sources {
        [one] => {
            let name = one.path().file_name().unwrap_or_default();
            format!("{}\n", name.to_string_lossy())
        }
        _ => String::new(),
    };
    let inside = if folders {
        win.tr(
            "Everything inside folders is deleted too. ",
            "Усе всередині папок теж буде видалено. ",
        )
    } else {
        ""
    };
    let warning = win.tr(
        "The Recycle Bin is not used, so this cannot be undone.",
        "Кошик не використовується, тож цю дію не можна скасувати.",
    );
    format!("{title}\n{name}{inside}{warning}")
}

#[derive(Default)]
pub(super) struct Operations {
    jobs: Vec<JoinHandle<()>>,
    /// Folders are not watched while Windows may need to rename or remove one.
    holding: usize,
    naming: Option<Source>,
    /// A new folder gets its name as soon as it appears in the list.
    created: Option<OsString>,
    /// Changes made in this window, the latest one last.
    done: Vec<Done>,
    /// What takes back the last Ctrl+Z, until something else is changed.
    undone: Vec<Done>,
    pub(super) offer: Option<offer::Offer>,
    kept: Option<Kept>,
}

/// A file that was not removed while the user looks for the program that has
/// it. Only the user repeats the action.
pub(super) struct Kept {
    /// The folder or search on screen at that time.
    folder: PathBuf,
    source: Source,
    action: Change,
    pub(super) free: bool,
    checking: bool,
    /// The window tells Task Manager about it as long as this lives.
    window: HWND,
    file: Option<FILE_ID_INFO>,
}

impl Drop for Kept {
    fn drop(&mut self) {
        notice::publish(self.window, None);
    }
}

pub(super) enum Done {
    Files(Undo),
    Labels(Vec<new_win::files::labels::Change>),
}

impl Operations {
    pub(super) fn idle(&self) -> bool {
        self.holding == 0 && self.naming.is_none()
    }

    #[cfg(test)]
    pub(super) fn settled(&self) -> bool {
        self.jobs.iter().all(JoinHandle::is_finished)
    }

    /// The change that Ctrl+Y makes again.
    fn redo_name(&self, win: &Window) -> Option<String> {
        let (name, n) = match self.undone.last()? {
            Done::Files(back) => {
                // This is how it goes back, so a deletion looks like new items.
                let name = match back.kind() {
                    Some(Kind::Moved) => win.tr("Redo move", "Повторити переміщення"),
                    Some(Kind::Renamed) => win.tr("Redo rename", "Повторити перейменування"),
                    Some(Kind::Created) => win.tr("Redo deletion", "Повторити видалення"),
                    Some(Kind::Recycled) => win.tr("Redo creation", "Повторити створення"),
                    None => win.tr("Redo last change", "Повторити останню зміну"),
                };
                (name, back.len())
            }
            Done::Labels(changes) => (
                win.tr("Redo label change", "Повторити зміну мітки"),
                changes.len(),
            ),
        };
        Some(counted(name, n))
    }

    /// The change that Ctrl+Z takes back now.
    fn undo_name(&self, win: &Window) -> String {
        let (name, n) = match self.done.last() {
            Some(Done::Files(undo)) => {
                let name = match undo.kind() {
                    Some(Kind::Moved) => win.tr("Undo move", "Скасувати переміщення"),
                    Some(Kind::Renamed) => win.tr("Undo rename", "Скасувати перейменування"),
                    Some(Kind::Created) => win.tr("Undo creation", "Скасувати створення"),
                    Some(Kind::Recycled) => win.tr("Undo deletion", "Скасувати видалення"),
                    None => win.tr("Undo last change", "Скасувати останню зміну"),
                };
                (name, undo.len())
            }
            Some(Done::Labels(changes)) => (
                win.tr("Undo label change", "Скасувати зміну мітки"),
                changes.len(),
            ),
            None => (win.tr("Undo", "Скасувати"), 0),
        };
        counted(name, n)
    }

    /// Whether Ctrl+Z would bring back one file of this folder.
    pub(super) fn recycled_last(&self, folder: &Path) -> bool {
        let Some(Done::Files(undo)) = self.done.last() else {
            return false;
        };
        undo.recycled()
            .is_some_and(|(path, count)| count == 1 && path.parent() == Some(folder))
    }

    pub(super) fn remember(&mut self, done: Done) {
        self.offer = None;
        self.undone.clear();
        self.done.push(done);
    }

    /// The changes that Ctrl+Z takes, or those of Ctrl+Y.
    fn stack(&mut self, redo: bool) -> &mut Vec<Done> {
        if redo {
            &mut self.undone
        } else {
            &mut self.done
        }
    }
}

fn counted(name: &str, n: usize) -> String {
    match n {
        0 | 1 => name.to_owned(),
        n => format!("{name} ({n})"),
    }
}

/// Closing the window must not stop a copy halfway.
impl Drop for Operations {
    fn drop(&mut self) {
        for job in self.jobs.drain(..) {
            let _ = job.join();
        }
    }
}

pub(super) struct Finished {
    folder: PathBuf,
    held: bool,
    reveal: Option<String>,
    name_it: bool,
    /// Files that were cut can be pasted once.
    cut: Option<u32>,
    result: io::Result<Outcome>,
    /// What became of items that were changed together.
    group: Option<(Together, rename::Report)>,
    /// None after Ctrl+Z and Ctrl+Y.
    undo: Option<Undo>,
    turned: Option<Turned>,
    pub(super) labels: Option<labels::Update>,
    /// A file that another program kept from being removed, or the item that
    /// did not get its new name.
    refused: Option<(Source, Change)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Together {
    Renamed,
    /// Pictures got a copy in another format or size.
    Copied,
}

/// After Ctrl+Z or Ctrl+Y.
struct Turned {
    redo: bool,
    /// What it has left as it was. The same keys try it again.
    left: Option<Undo>,
    /// What takes it back.
    back: Undo,
}

impl Finished {
    /// Pictures in `folder` or below it got copies, the last one with the name
    /// `reveal`.
    pub(super) fn copied(
        folder: PathBuf,
        report: rename::Report,
        reveal: Option<String>,
        undo: Undo,
    ) -> Self {
        let result = Ok(match report.failed.is_empty() {
            true => Outcome::Done,
            false => Outcome::Partial,
        });
        Self {
            reveal,
            group: Some((Together::Copied, report)),
            ..Self::transfer(folder, None, (result, undo), None)
        }
    }

    /// What became of one new file.
    pub(super) fn created(folder: PathBuf, made: io::Result<PathBuf>) -> Self {
        let done = match made {
            Ok(path) => (Ok(Outcome::Done), Undo::created(path)),
            Err(error) => (Err(error), Undo::default()),
        };
        Self::transfer(folder, None, done, None)
    }

    pub(super) fn transfer(
        folder: PathBuf,
        cut: Option<u32>,
        (result, undo): (io::Result<Outcome>, Undo),
        labels: Option<labels::Update>,
    ) -> Self {
        Self {
            folder,
            held: false,
            reveal: None,
            name_it: false,
            cut,
            result,
            group: None,
            undo: Some(undo),
            turned: None,
            labels,
            refused: None,
        }
    }

    /// Selects the new item in the folder on screen.
    pub(super) fn revealing(mut self, name: Option<String>) -> Self {
        self.reveal = name;
        self
    }

    pub(super) fn failed(&self) -> bool {
        self.result.is_err()
    }
}

impl Files {
    pub(super) fn sources(&mut self, win: &Window) -> Option<Vec<Source>> {
        if self.preview.is_some() || self.pane().is_page() || !self.pane().ready() {
            return None;
        }
        if !self.pane().grouped() {
            if !self.settle_selection(win) {
                return None;
            }
            let pane = self.pane();
            return Some(vec![pane.source(pane.selected()?)?]);
        }
        if !self.group_matches(win) {
            return None;
        }
        let pane = self.pane();
        let rows = pane.selection.rows.iter();
        let sources: Option<Vec<_>> = rows.map(|&row| pane.source(row)).collect();
        sources.map(without_contents)
    }

    // shortcut: new names for several items are checked against one folder,
    // so results of a search are renamed one by one.
    pub(super) fn can_rename(&self) -> bool {
        let pane = self.pane();
        let common = |&row: &usize| pane.view.entry(row).is_some_and(|e| e.is_common());
        !pane.grouped() || !pane.depth.active() && !pane.selection.rows.iter().any(common)
    }

    /// The folder on screen, unless another one has taken its place.
    fn destination(&self) -> Option<PathBuf> {
        self.folder_of(self.pane())
    }

    /// The number of the pane that F6 would open, and its folder.
    pub(super) fn across(&self) -> Option<(usize, PathBuf)> {
        let tab = self.tab();
        let rank = tab.active_number() % tab.panes.len();
        let folder = self.folder_of(&tab.panes[tab.visual_order()[rank]])?;
        // The only pane, and one with the same folder, are not another place.
        (self.pane().location.folder() != Some(&folder)).then_some((rank + 1, folder))
    }

    fn folder_of(&self, pane: &Pane) -> Option<PathBuf> {
        let folder = pane.location.folder()?;
        let origin = pane.location.listing.origin;
        (self.preview.is_none()
            && pane.ready()
            && folder.is_absolute()
            && (!matches!(origin, new_win::files::FolderOrigin::Local(_))
                || new_win::files::FolderOrigin::read(folder) == origin))
            .then(|| folder.to_owned())
    }

    pub(super) fn change_commands(&self, win: &Window, menu: &mut Menu, single: bool, labels: u16) {
        menu.action(CUT, win.tr("Cut\tCtrl+X", "Вирізати\tCtrl+X"))
            .mark("\u{e8c6}");
        menu.action(COPY, win.tr("Copy\tCtrl+C", "Копіювати\tCtrl+C"))
            .mark("\u{e8c8}");
        let path = if single {
            win.tr("Copy path\tCtrl+Shift+C", "Копіювати шлях\tCtrl+Shift+C")
        } else {
            win.tr("Copy paths\tCtrl+Shift+C", "Копіювати шляхи\tCtrl+Shift+C")
        };
        menu.action(context::COPY_PATH, path).mark("\u{e71b}");
        let name = if single {
            win.tr("Rename\tF2", "Перейменувати\tF2")
        } else {
            win.tr("Rename…\tF2", "Перейменувати…\tF2")
        };
        menu.option(RENAME, name, false, self.can_rename())
            .mark("\u{e70f}");
        if !single {
            menu.action(
                GATHER,
                win.tr("Move to a new folder", "Перемістити в нову папку"),
            )
            .mark("\u{e8f4}");
        }
        if self.tab().panes.len() > 1 {
            let across = self.across();
            let place = across.as_ref().map_or_else(
                || win.tr("another pane", "іншу панель").to_owned(),
                |(n, folder)| {
                    let name = folder.file_name().unwrap_or(folder.as_os_str());
                    format!("{} {n}: {}", win.tr("pane", "панель"), name.display())
                },
            );
            for (id, name, key, mark) in [
                (
                    COPY_ACROSS,
                    win.tr("Copy to", "Копіювати в"),
                    "F5",
                    "\u{e8c8}",
                ),
                (
                    MOVE_ACROSS,
                    win.tr("Move to", "Перемістити в"),
                    "F6",
                    "\u{e72a}",
                ),
            ] {
                let name = format!("{name} {place}\tCtrl+{key}");
                menu.option(id, &name, false, across.is_some()).mark(mark);
            }
        }
        menu.action(
            RECYCLE,
            win.tr("Move to Recycle Bin\tDel", "Перемістити до Кошика\tDel"),
        )
        .mark("\u{e74d}")
        .danger();
        // Another bin as its mark would look like the row above.
        menu.action(
            DELETE,
            win.tr(
                "Delete permanently\tShift+Del",
                "Видалити назавжди\tShift+Del",
            ),
        )
        .mark("\u{e711}")
        .danger();
        menu.separator();
        self.label_command(win, menu, labels);
        if single && self.is_archive() {
            menu.action(EXTRACT, win.tr("Extract…", "Розпакувати…"))
                .mark("\u{e838}");
        }
        menu.action(PACK, win.tr("Create archive…", "Створити архів…"))
            .mark("\u{f012}");
        self.copies_command(win, menu);
        self.share_command(win, menu);
        menu.separator();
    }

    pub(super) fn folder_changes(&self, win: &Window, menu: &mut Menu) {
        menu.option(
            PASTE,
            win.tr("Paste\tCtrl+V", "Вставити\tCtrl+V"),
            false,
            clipboard::has_files() || clipboard::has_loose(),
        )
        .mark("\u{e77f}");
        menu.option(
            UNDO,
            &format!("{}\tCtrl+Z", self.operations.undo_name(win)),
            false,
            !self.operations.done.is_empty(),
        )
        .mark("\u{e7a7}");
        if let Some(name) = self.operations.redo_name(win) {
            let name = format!("{name}\tCtrl+Y");
            menu.option(REDO, &name, false, true).mark("\u{e7a6}");
        }
    }

    pub(super) fn change_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> bool {
        if self.preview.is_some()
            || self.pane().is_page()
            || matches!(id, ADDRESS | FIND | PREVIEW | PROPERTIES)
        {
            return false;
        }
        let command = match (key, mods.ctrl, mods.shift, mods.alt) {
            (VK_C, true, true, false) => {
                self.copy_chosen_path(win);
                return true;
            }
            (VK_X, true, false, false) => CUT,
            (VK_C, true, false, false) => COPY,
            (VK_V, true, false, false) => PASTE,
            (VK_F2, false, false, false) => RENAME,
            (VK_DELETE, false, false, false) => RECYCLE,
            (VK_DELETE, false, true, false) => DELETE,
            (VK_N, true, true, false) => NEW_FOLDER,
            (VK_Z, true, false, false) => UNDO,
            (VK_Y, true, false, false) | (VK_Z, true, true, false) => REDO,
            (VK_F5, true, false, false) if self.tab().panes.len() > 1 => COPY_ACROSS,
            (VK_F6, true, false, false) if self.tab().panes.len() > 1 => MOVE_ACROSS,
            _ => return false,
        };
        self.change_files(win, command);
        true
    }

    pub(super) fn change_files(&mut self, win: &Window, command: u16) {
        match command {
            PASTE => return self.paste(win),
            NEW_FOLDER => return self.new_folder(win),
            UNDO | REDO => return self.turn_last(win, command == REDO),
            _ => {}
        }
        let Some(mut sources) = self.sources(win) else {
            return;
        };
        match command {
            CUT | COPY => {
                let paths: Vec<_> = sources.iter().map(Source::path).collect();
                if clipboard::copy_files(win.handle, &paths, command == CUT).is_err() {
                    win.error(win.tr(
                        "Could not copy to the clipboard. Try again.",
                        "Не вдалося записати в буфер обміну. Спробуйте ще раз.",
                    ));
                } else if command == CUT {
                    let keys = self.label_keys().unwrap_or_default();
                    self.show_cut(
                        win,
                        Some((clipboard::sequence(), keys.into_iter().collect())),
                    );
                } else {
                    self.show_cut(win, None);
                }
            }
            RENAME if sources.len() == 1 => {
                let source = sources.remove(0);
                let name = source.path().file_name().map(|n| n.to_owned());
                if let Some(name) = name.as_deref().and_then(|n| n.to_str()) {
                    self.edit_name(win, source, name);
                }
            }
            RENAME if self.can_rename() => self.rename_group(win, sources),
            COPY_ACROSS | MOVE_ACROSS => {
                if let Some((_, folder)) = self.across() {
                    let paths = sources.iter().map(|s| s.path().to_owned()).collect();
                    self.receive_files(win, paths, folder, command == MOVE_ACROSS, None);
                }
            }
            GATHER => self.gather(win, sources),
            PACK => self.pack(win, sources),
            EXTRACT if sources.len() == 1 => {
                let path = sources.remove(0).path().to_owned();
                self.extract(win, path);
            }
            RECYCLE | DELETE => {
                let action = if command == RECYCLE {
                    Change::Recycle
                } else if self.confirm_delete(win, &sources) {
                    Change::Delete
                } else {
                    return;
                };
                self.submit_change(win, sources, action, None, None);
            }
            _ => {}
        }
    }

    fn confirm_delete(&self, win: &Window, sources: &[Source]) -> bool {
        let pane = self.pane();
        let rows = pane.selection.rows.iter().copied().chain(pane.selected());
        let folders = rows.into_iter().any(|row| pane.view.is_folder(row));
        let text = delete_question(win, sources, folders);
        let action = win.tr("Delete permanently", "Видалити назавжди");
        win.confirm_erase(&text, action)
    }

    pub(super) fn show_cut(&self, win: &Window, cut: Option<(u32, HashSet<Key>)>) {
        let old = CUT_NOW.replace(cut);
        if old.is_some() || CUT_NOW.with_borrow(Option::is_some) {
            (LIST..LABEL).for_each(|id| win.repaint(id));
        }
    }

    /// Anything new in the clipboard, or the paste itself, ends the cut.
    pub(super) fn check_cut(&self, win: &Window) {
        let old = CUT_NOW.with_borrow(|cut| cut.as_ref().map(|c| c.0));
        if old.is_some_and(|sequence| sequence != clipboard::sequence()) {
            self.show_cut(win, None);
        }
    }

    fn paste(&mut self, win: &Window) {
        let Some(folder) = self.destination() else {
            return;
        };
        // The names of copied files are often there as words too.
        let done = if clipboard::has_files() {
            clipboard::read_files(win.handle).map(|(paths, cut)| {
                self.receive_files(win, paths, folder, cut, cut.then(clipboard::sequence));
            })
        } else if clipboard::has_loose() {
            clipboard::read_loose(win.handle).map(|loose| self.paste_loose(win, folder, loose))
        } else {
            // An empty clipboard is simply nothing to paste.
            Ok(())
        };
        if done.is_err() {
            win.error(win.tr(
                "Another program is using the clipboard. Try again.",
                "Буфер обміну зайнятий іншою програмою. Спробуйте ще раз.",
            ));
        }
    }

    /// Words and pictures become a new file.
    fn paste_loose(&mut self, win: &Window, folder: PathBuf, loose: Loose) {
        let name = match &loose {
            Loose::Text(text) if text.is_empty() => return,
            Loose::Text(_) => win.tr("Pasted text", "Вставлений текст"),
            Loose::Png(_) | Loose::Dib(_) => win.tr("Pasted picture", "Вставлене зображення"),
        };
        self.create(win, folder, move |parent| {
            let file = match loose {
                Loose::Text(text) => Template::with("txt", text),
                Loose::Png(png) => Template::with("png", png),
                Loose::Dib(dib) => Template::with("png", local::image::png(&dib)?),
            };
            file.create(parent, name)
        });
    }

    pub(super) fn receive_files(
        &mut self,
        win: &Window,
        paths: Vec<PathBuf>,
        folder: PathBuf,
        moving: bool,
        cut: Option<u32>,
    ) {
        if paths.is_empty() || moving && !self.accepts_loss(win, &paths, &folder) {
            return;
        }
        self.start_transfer(win, paths, folder, moving, cut);
    }

    fn new_folder(&mut self, win: &Window) {
        let Some(folder) = self.destination() else {
            return;
        };
        let name = win.tr("New folder", "Нова папка");
        self.create(win, folder, move |parent| create_folder(parent, name));
    }

    fn gather(&mut self, win: &Window, sources: Vec<Source>) {
        let Some(folder) = self.destination() else {
            return;
        };
        let name = win.tr("New folder", "Нова папка");
        self.operations.kept = None;
        self.release_folders();
        let store = self.label_store();
        let started = self.submit(win, move || {
            let (result, reveal, undo) = gather(&sources, &folder, name);
            Reply::Changed(Box::new(Finished {
                name_it: reveal.is_some(),
                labels: labels::Update::follow(store.as_ref(), &undo.shifts),
                folder,
                held: true,
                reveal,
                cut: None,
                result,
                group: None,
                undo: Some(undo),
                turned: None,
                refused: None,
            }))
        });
        self.operations.holding += usize::from(started);
    }

    pub(super) fn new_file(&mut self, win: &Window, kind: Template) {
        let Some(folder) = self.destination() else {
            return;
        };
        let name = win.tr("New file", "Новий файл");
        self.create(win, folder, move |parent| kind.create(parent, name));
    }

    /// Makes one item, and then its name can be typed in the list.
    fn create(
        &mut self,
        win: &Window,
        parent: PathBuf,
        make: impl FnOnce(&Path) -> io::Result<String> + Send + 'static,
    ) {
        self.submit(win, move || {
            let created = make(&parent);
            Reply::Changed(Box::new(Finished {
                held: false,
                name_it: created.is_ok(),
                reveal: created.as_ref().ok().cloned(),
                cut: None,
                undo: created
                    .as_ref()
                    .ok()
                    .map(|name| Undo::created(parent.join(name))),
                turned: None,
                labels: None,
                refused: None,
                group: None,
                result: created.map(|_| Outcome::Done),
                folder: parent,
            }))
        });
    }

    pub(super) fn submit_change(
        &mut self,
        win: &Window,
        sources: Vec<Source>,
        action: Change,
        reveal: Option<String>,
        cut: Option<u32>,
    ) {
        let held = !matches!(action, Change::Copy(_));
        if held {
            self.operations.kept = None;
            self.release_folders();
        }
        let folder = self.pane().location.path.clone();
        let store = self.label_store();
        let removing = matches!(action, Change::Recycle | Change::Delete);
        let spared = if removing {
            self.pane().spared()
        } else {
            Default::default()
        };
        let started = self.submit(win, move || {
            let (result, undo) = match spared.holds() {
                true => change(&sources, &action),
                false => (Err(io::ErrorKind::InvalidData.into()), Undo::default()),
            };
            let refused = removing && result.as_ref().is_err_and(shared_badly)
                || matches!(action, Change::Rename(_))
                    && undo.is_empty()
                    && !undo.incomplete
                    && sources.iter().all(|s| kept(s).is_ok());
            Reply::Changed(Box::new(Finished {
                refused: sources
                    .into_iter()
                    .next()
                    .filter(|_| refused)
                    .map(|s| (s, action)),
                labels: labels::Update::follow(store.as_ref(), &undo.shifts),
                folder,
                held,
                reveal,
                name_it: false,
                cut,
                result,
                group: None,
                undo: Some(undo),
                turned: None,
            }))
        });
        self.operations.holding += usize::from(started && held);
    }

    /// The names are chosen for all of them at once.
    fn rename_group(&mut self, win: &Window, sources: Vec<Source>) {
        let entries = &self.pane().location.listing.entries;
        let old: Vec<_> = sources.iter().map(|s| s.path().file_name()).collect();
        let mut items = Vec::with_capacity(old.len());
        let mut icons = Vec::with_capacity(old.len());
        let by_name: HashMap<_, _> = entries.iter().map(|e| (e.name.as_os_str(), e)).collect();
        for name in old.into_iter().flatten() {
            let Some(entry) = by_name.get(name) else {
                return;
            };
            items.push((name.to_string_lossy().into_owned(), entry.folder));
            icons.push(entry_icon(entry));
        }
        let mut taken: HashSet<_> = entries
            .iter()
            .map(|entry| rename::key(&entry.name.to_string_lossy()))
            .collect();
        for (name, _) in &items {
            taken.remove(&rename::key(name));
        }
        let count = items.len();
        let noun = win.noun(
            count as u64,
            ["item", "items"],
            ["об’єкт", "об’єкти", "об’єктів"],
        );
        let question = names::Question {
            title: &format!("{} {count} {noun}", win.tr("Rename", "Перейменувати")),
            items: &items,
            icons: &icons,
            taken: &taken,
        };
        win.finish_page();
        match names::show(win.handle, win.uk(), &question) {
            Ok(Some(new)) => self.start_renaming(win, sources, new),
            Ok(None) => {}
            Err(error) => win.error(&error.message()),
        }
    }

    fn start_renaming(&mut self, win: &Window, sources: Vec<Source>, new: Vec<String>) {
        let folder = self.pane().location.path.clone();
        self.release_folders();
        let store = self.label_store();
        let started = self.submit(win, move || {
            let (report, undo) = rename::rename(&folder, &sources, &new);
            let outcome = if report.failed.is_empty() {
                Outcome::Done
            } else {
                Outcome::Partial
            };
            let kept = |source: &Source| {
                let name = source.path().file_name().unwrap_or_default();
                let mut failed = report.failed.iter();
                failed.any(|(old, _)| *old == name.to_string_lossy())
            };
            let first = sources.iter().position(|source| !kept(source));
            let reveal = first.filter(|_| report.done > 0);
            Reply::Changed(Box::new(Finished {
                labels: labels::Update::follow(store.as_ref(), &undo.shifts),
                folder,
                held: true,
                reveal: reveal.map(|n| new[n].clone()),
                name_it: false,
                cut: None,
                result: Ok(outcome),
                refused: None,
                group: Some((Together::Renamed, report)),
                undo: Some(undo),
                turned: None,
            }))
        });
        self.operations.holding += usize::from(started);
    }

    /// Tells which items of a group are as they were, and why.
    fn not_changed(&self, win: &Window, what: Together, report: &rename::Report) {
        const SHOWN: usize = 5;
        let title = match (what, report.done > 0) {
            (Together::Renamed, true) => {
                win.tr("Some items were not renamed", "Перейменовано не все")
            }
            (Together::Renamed, false) => win.tr("Nothing was renamed", "Нічого не перейменовано"),
            (Together::Copied, true) => win.tr(
                "Some pictures have no copy",
                "Копії зроблено не з усіх зображень",
            ),
            (Together::Copied, false) => win.tr("No copy was made", "Копію не зроблено"),
        };
        let mut text = title.to_owned();
        for (name, error) in report.failed.iter().take(SHOWN) {
            let reason = match (error.kind(), error.raw_os_error()) {
                (io::ErrorKind::AlreadyExists, _) => {
                    win.tr("another item has the new name", "нове ім’я вже зайняте")
                }
                (io::ErrorKind::NotFound | io::ErrorKind::InvalidData, _) => win.tr(
                    "the item changed or is unavailable",
                    "об’єкт змінився або недоступний",
                ),
                // Sharing and lock violations.
                (_, Some(32 | 33)) => {
                    win.tr("open in another program", "відкрито в іншій програмі")
                }
                (io::ErrorKind::Unsupported, _) if what == Together::Copied => win.tr(
                    "the picture cannot be read",
                    "зображення не вдалося прочитати",
                ),
                (io::ErrorKind::PermissionDenied, _) => win.tr("no permission", "немає дозволу"),
                _ => "",
            };
            text += &if reason.is_empty() {
                format!("\n{name}: {}", win.why(error))
            } else {
                format!("\n{name}: {reason}")
            };
        }
        if let Some(more @ 1..) = report.failed.len().checked_sub(SHOWN) {
            text += &format!("\n{} {more}", win.tr("and more:", "та ще:"));
        }
        win.error(&text);
    }

    /// A source may be a parent of a folder open in any tab.
    pub(super) fn release_folders(&self) {
        for pane in self.tabs.iter().flat_map(|t| &t.panes) {
            if let Some(changes) = &pane.location.listing.changes {
                changes.release();
            }
        }
    }

    /// Ctrl+Z takes the last change back, Ctrl+Y makes it again.
    fn turn_last(&mut self, win: &Window, redo: bool) {
        // A running operation will be the latest one when it ends.
        if self.operations.jobs.iter().any(|job| !job.is_finished()) {
            return;
        }
        if self.queue.active() > 0 {
            let text = win.tr(
                "Available when all transfers have ended",
                "Це можна зробити, коли завершаться всі операції",
            );
            self.pane_mut().message = text.into();
            return self.detail(win);
        }
        let Some(last) = self.operations.stack(redo).pop() else {
            return;
        };
        self.end_offer(win);
        let last = match last {
            Done::Files(last) => last,
            Done::Labels(changes) => {
                let back = changes.iter().map(|change| change.reversed()).collect();
                self.operations.stack(!redo).push(Done::Labels(back));
                return self.undo_labels(win, changes);
            }
        };
        // One item comes back selected.
        let reveal = last
            .recycled()
            .filter(|(path, count)| {
                *count == 1 && path.parent() == Some(&self.pane().location.path)
            })
            .and_then(|(path, _)| Some(path.file_name()?.to_str()?.to_owned()));
        self.release_folders();
        let folder = self.pane().location.path.clone();
        let store = self.label_store();
        let started = self.submit(win, move || {
            let (result, mut back) = undo(&last);
            let labels = labels::Update::follow(store.as_ref(), &std::mem::take(&mut back.shifts));
            Reply::Changed(Box::new(Finished {
                folder,
                held: true,
                reveal,
                name_it: false,
                cut: None,
                turned: Some(Turned {
                    redo,
                    left: last.again(&result),
                    back,
                }),
                result,
                group: None,
                refused: None,
                undo: None,
                labels,
            }))
        });
        self.operations.holding += usize::from(started);
    }

    pub(super) fn submit(
        &mut self,
        win: &Window,
        work: impl FnOnce() -> Reply + Send + 'static,
    ) -> bool {
        self.operations.jobs.retain(|job| !job.is_finished());
        match self.jobs.tracked(work) {
            Ok(job) => {
                self.operations.jobs.push(job);
                true
            }
            Err(_) => {
                win.error(win.tr("Could not start the operation", "Не вдалося розпочати дію"));
                false
            }
        }
    }

    pub(super) fn changed(&mut self, win: &Window, mut done: Finished) {
        let labels = done.labels.take();
        self.operations.holding -= usize::from(done.held);
        self.refresh_branches();
        if let Some(sequence) = done.cut
            && matches!(done.result, Ok(Outcome::Done))
            && clipboard::sequence() == sequence
        {
            clipboard::clear(win.handle);
        }
        let here = self.pane().location.folder() == Some(done.folder.as_path())
            && self.pane().ready()
            && self.preview.is_none()
            && self.operations.naming.is_none();
        let failed = done.result.is_err();
        let turned = done.turned.is_some();
        let removed = done.undo.as_ref().is_some_and(|undo| !undo.is_empty());
        // The user can say no in the window of Windows as well.
        let unnamed = match &done.refused {
            Some((source, Change::Rename(name))) => Some((source.clone(), name.clone())),
            _ => None,
        };
        if let Some(undo) = done.undo {
            if !undo.is_empty() {
                let text = done.group.as_ref().map(|(what, report)| {
                    let n = report.done;
                    match (what, win.uk()) {
                        (Together::Renamed, true) => format!("Перейменовано: {n}"),
                        (Together::Copied, true) if n == 1 => "Копію створено".into(),
                        (Together::Copied, true) => format!("Створено копій: {n}"),
                        (Together::Renamed, false) => format!(
                            "{n} {} renamed",
                            win.noun(n as u64, ["item", "items"], [""; 3])
                        ),
                        (Together::Copied, false) if n == 1 => "Copy created".into(),
                        (Together::Copied, false) => format!("{n} copies created"),
                    }
                });
                self.end_offer(win);
                self.offer_recycled(win, &undo);
                if let Some(text) = text {
                    self.offer(win, crate::workspace::chrome::Offer::Renamed, "", text);
                }
                self.operations.undone.clear();
                self.operations.done.push(Done::Files(undo));
            } else if undo.incomplete {
                // Ctrl+Z must not quietly take back an older change instead.
                self.operations.undone.clear();
                self.operations.done.clear();
                self.end_offer(win);
            }
        }
        if let Some(Turned { redo, left, back }) = done.turned {
            if !back.is_empty() {
                self.operations.stack(!redo).push(Done::Files(back));
            }
            let left = left.map(Done::Files);
            self.operations.stack(redo).extend(left);
        }
        if self.watch.follow {
            if turned {
                self.watch.back = done.reveal;
            } else if !removed {
                self.forget_remark(win);
            }
            // The next look at the folder would come only in a moment.
            self.watch.due = None;
            self.watch_timer(win);
        } else if here && unnamed.is_none() {
            if self.pane().depth.active() {
                self.action(win, REFRESH);
            } else if let Some(name) = done.reveal.filter(|_| !failed) {
                self.operations.created = done.name_it.then(|| name.clone().into());
                self.start_read(win, done.folder, Move::Refresh, None);
                if let Some(read) = &mut self.pane_mut().pending {
                    read.reveal = Some(name.into());
                }
            } else {
                match &self.pane().location.listing.changes {
                    Some(changes) => changes.expect(),
                    None => self.action(win, REFRESH),
                }
            }
        }
        if let Some(update) = labels {
            self.labels_ready(win, update);
        }
        if let Some((what, report)) = done.group.filter(|(_, report)| !report.failed.is_empty()) {
            self.not_changed(win, what, &report);
        }
        if let Some((source, action)) = done.refused.filter(|_| unnamed.is_none()) {
            return self.file_in_use(win, source, action);
        }
        if let Err(error) = done.result {
            let text = match error.kind() {
                io::ErrorKind::AlreadyExists if turned => win.tr(
                    "Nothing was done: another item now has this name. A deleted item can be restored in the Recycle Bin.",
                    "Нічого не зроблено: це ім’я вже має інший об’єкт. Видалений об’єкт можна відновити в Кошику.",
                ),
                io::ErrorKind::NotFound | io::ErrorKind::InvalidData => win.tr(
                    "An item changed or is unavailable. Nothing was done.",
                    "Об’єкт змінився або недоступний. Нічого не зроблено.",
                ),
                io::ErrorKind::PermissionDenied => win.tr(
                    "You have no permission to do this here",
                    "Тут немає дозволу на цю дію",
                ),
                _ => win.tr(
                    "Windows could not finish the operation",
                    "Windows не змогла завершити дію",
                ),
            };
            win.error(&format!("{text}\n\n{}", win.why(&error)));
        }
        // What was typed is not lost, unless the user went on to something else.
        if let Some((source, name)) = unnamed.filter(|_| here)
            && self.pane().path().is_some_and(|p| p == source.path())
            && !self.pane().grouped()
        {
            self.edit_name(win, source, &name);
        }
    }

    /// Nothing is repeated or closed without the user.
    fn file_in_use(&mut self, win: &Window, source: Source, action: Change) {
        self.operations.kept = None;
        let path = source.path();
        let size = path.symlink_metadata().map_or(0, |m| m.len());
        let name = path.file_name().unwrap_or_default().to_owned();
        let failed = if matches!(action, Change::Delete) {
            win.tr(
                "Windows couldn’t delete this file.",
                "Windows не змогла видалити цей файл.",
            )
        } else {
            win.tr(
                "Windows couldn’t move this file to the Recycle Bin.",
                "Windows не змогла перемістити цей файл до Кошика.",
            )
        };
        let close = win.tr(
            "Close the app using it, then try again.",
            "Закрийте програму, яка його використовує, і повторіть.",
        );
        win.finish_page();
        let answer = choice::show(
            win.handle,
            &Question {
                title: win.tr("File in use", "Файл використовується"),
                glyph: "\u{e1f6}",
                lines: vec![failed.into(), close.into()],
                detail: Detail::File(Side {
                    title: name.to_string_lossy().into_owned(),
                    path: path.to_owned(),
                    icon: entry_icon(&new_win::files::Entry::named(name, false, size, None)),
                    lines: vec![
                        queue::crumbs(path.parent().unwrap_or(path)),
                        model::bytes(size, win.uk()),
                    ],
                }),
                check: None,
                leave: win.tr("Cancel", "Скасувати"),
                close: win.tr("Close", "Закрити"),
                buttons: &[
                    (win.tr("Try again", "Повторити"), Style::Plain),
                    (win.tr("Find processes", "Знайти процеси"), Style::Main),
                ],
                sign: "\u{e773}",
            },
        );
        match answer {
            // The same file is checked again before anything happens to it.
            Some((0, _)) => self.submit_change(win, vec![source], action, None, None),
            Some(_) => {
                match source.clone() {
                    Source::Listed(target) => self.launch_listed(win, target),
                    Source::Found(item) => {
                        self.submit_open(win, move || crate::workspace::diagnose(&item));
                    }
                    Source::Named(_) => {}
                }
                self.keep(win, source, action);
            }
            None => {}
        }
        self.detail(win);
    }

    fn keep(&mut self, win: &Window, source: Source, action: Change) {
        // The old notice has to go before the new one comes.
        self.operations.kept = None;
        let file = match &source {
            Source::Listed(target) => target.item().map(|item| item.id()),
            Source::Found(item) => Some(item.id()),
            Source::Named(_) => None,
        };
        notice::publish(win.handle, file.as_ref());
        self.operations.kept = Some(Kept {
            window: win.handle,
            file,
            folder: self.pane().location.path.clone(),
            source,
            action,
            free: false,
            checking: false,
        });
        self.detail(win);
    }

    /// The kept file, while it is the selected one.
    pub(super) fn kept_here(&self) -> Option<&Kept> {
        let kept = self.operations.kept.as_ref()?;
        let same = self.pane().path().is_some_and(|p| p == kept.source.path());
        (same && !self.pane().grouped()).then_some(kept)
    }

    /// The user comes back from the program that had the file.
    pub(super) fn check_kept(&mut self, win: &Window) {
        // Every place that showed the file has moved on.
        let mut panes = self.tabs.iter().flat_map(|tab| &tab.panes);
        let folder = self.operations.kept.as_ref().map(|k| &k.folder);
        if folder.is_some_and(|f| panes.all(|p| p.location.path != *f)) {
            self.operations.kept = None;
        }
        if self.kept_here().is_none_or(|kept| kept.checking) {
            return;
        }
        let source = self.operations.kept.as_ref().map(|k| k.source.clone());
        let Some(source) = source else { return };
        let started = self.submit(win, move || {
            Reply::Kept(source.path().to_owned(), kept(&source))
        });
        if let Some(kept) = &mut self.operations.kept {
            kept.checking = started;
        }
    }

    pub(super) fn show_kept(&mut self, win: &Window, path: &Path, found: io::Result<bool>) {
        let state = &mut self.operations.kept;
        let Some(kept) = state.as_mut().filter(|k| k.source.path() == path) else {
            return;
        };
        kept.checking = false;
        match found {
            Ok(busy) => kept.free = !busy,
            // Another file has this name now. The old action is not for it.
            Err(_) => *state = None,
        }
        self.detail(win);
    }

    pub(super) fn retry_kept(&mut self, win: &Window) {
        // Some time has passed since the first question.
        let sure = self.kept_here().is_some_and(|kept| {
            !matches!(kept.action, Change::Delete)
                || self.confirm_delete(win, std::slice::from_ref(&kept.source))
        });
        if sure
            && self.kept_here().is_some()
            && let Some(kept) = self.operations.kept.take()
        {
            let (source, action) = (kept.source.clone(), kept.action.clone());
            drop(kept);
            self.submit_change(win, vec![source], action, None, None);
            self.detail(win);
        }
    }

    /// Shows the place of the kept file and looks at it again. Any program can
    /// send this, so it changes nothing else.
    pub(super) fn returned(&mut self, win: &Window, key: isize) {
        let kept = self.operations.kept.as_ref();
        let Some(kept) = kept.filter(|k| k.file.is_some_and(|f| notice::key(&f) == key)) else {
            return;
        };
        let shows = |tab: &Tab| {
            tab.panes
                .iter()
                .position(|p| p.location.path == kept.folder)
        };
        let found = shows(self.tab()).map(|n| (self.active, n)).or_else(|| {
            let mut tabs = self.tabs.iter().enumerate();
            tabs.find_map(|(i, tab)| Some((i, shows(tab)?)))
        });
        if let Some((tab, pane)) = found.filter(|_| self.operations.naming.is_none()) {
            if tab != self.active {
                self.finish_filter(win);
                self.stop_size(win);
                self.end_preview(win);
                self.active = tab;
                self.show_tab(win);
            }
            self.activate_pane(win, pane);
        }
        self.check_kept(win);
    }

    /// Called after every folder read.
    pub(super) fn name_created(&mut self, win: &Window) {
        if self.pane().pending.is_some() {
            return;
        }
        let Some(name) = self.operations.created.take() else {
            return;
        };
        if self.pane().entry().is_some_and(|e| e.name == name) {
            win.focus(self.content_focus());
            self.change_files(win, RENAME);
        }
    }

    fn edit_name(&mut self, win: &Window, source: Source, text: &str) {
        let (list, Some(row)) = (self.list(), self.pane().selected()) else {
            return;
        };
        // Keep the extension out of the way, as Windows does.
        let stem = if self.pane().entry().is_some_and(|e| e.folder) {
            text.len()
        } else {
            text.rfind('.').filter(|&at| at > 0).unwrap_or(text.len())
        };
        if win.edit_row(NAME, list, row, text, text[..stem].encode_utf16().count()) {
            self.operations.naming = Some(source);
        }
    }

    #[cfg(test)]
    fn naming(&self) -> bool {
        self.operations.naming.is_some()
    }

    pub(super) fn name_moved(&self, win: &Window) -> bool {
        controls::naming_moved(win.child(self.list()))
    }

    pub(super) fn cancel_name(&mut self, win: &Window) {
        if self.operations.naming.take().is_some() {
            let focused = win.focused() == NAME;
            controls::end_naming(win.handle);
            win.hide(NAME);
            if focused {
                win.focus(self.list());
            }
        }
    }

    pub(super) fn name_key(&mut self, win: &Window, key: VIRTUAL_KEY) -> bool {
        match key {
            VK_RETURN => self.finish_name(win, true),
            VK_TAB => self.finish_name(win, false),
            VK_ESCAPE => self.cancel_name(win),
            _ => return false,
        }
        true
    }

    /// Leaving the field accepts a good name, like Explorer.
    pub(super) fn finish_name(&mut self, win: &Window, explain: bool) {
        if controls::composing(NAME) {
            return;
        }
        let Some(source) = self.operations.naming.clone() else {
            return;
        };
        let text = win.value(NAME);
        self.cancel_name(win);
        let Some(name) = file_name(&text) else {
            if explain {
                win.error(win.tr(
                    "A name cannot be empty, end with a dot or contain \\ / : * ? \" < > |",
                    "Ім’я не може бути порожнім, закінчуватися крапкою чи містити \\ / : * ? \" < > |",
                ));
                self.edit_name(win, source, &text);
            }
            return;
        };
        let old = source.path().file_name().unwrap_or_default();
        if old == name {
            return;
        }
        let old = old.to_string_lossy().into_owned();
        let same = |entry: &new_win::files::Entry| {
            let there = entry.name.to_string_lossy();
            there != old && rename::key(&there) == rename::key(name)
        };
        let here = source.path().parent() == self.pane().location.folder();
        if here && self.pane().location.listing.entries.iter().any(same) {
            if explain {
                win.error(win.tr(
                    "Another item here already has this name. Choose a different one.",
                    "Тут уже є об’єкт із таким ім’ям. Виберіть інше.",
                ));
                self.edit_name(win, source, &text);
            }
            return;
        }
        let (name, reveal) = (name.to_owned(), Some(name.to_owned()));
        self.submit_change(win, vec![source], Change::Rename(name), reveal, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Duration};
    use windows::Win32::{
        Foundation::{POINT, RECT},
        Graphics::Gdi::ScreenToClient,
        UI::{Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::GetWindowRect},
    };

    #[test]
    fn a_group_gets_new_names_and_ctrl_z_brings_the_old_ones() -> Result<()> {
        let root = std::env::temp_dir().join(format!("nw-group-{}", std::process::id()));
        let _swept = shell::bin::Swept::new(&root);
        fs::create_dir_all(&root).unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            fs::write(root.join(name), name).unwrap();
        }
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1060, 650)?;
        let mut files = Files::new(&mut win, root.clone(), vec![])?;
        files.sync(&win);
        files.initial_read(&win, None, None);
        settle(&mut files, &win, |f| f.pane().ready());
        Selection::select_all(win.child(LIST));
        files.select(&win, LIST);
        assert!(files.pane().grouped() && win.tab_stop(RENAME));
        let question = delete_question(&win, &files.sources(&win).unwrap(), false);
        assert!(question.starts_with("Permanently delete 3 items?\nThe Recycle Bin is not"));
        // Without an answer nothing is deleted.
        files.change_files(&win, DELETE);
        assert_eq!(files.operations.holding, 0);
        // Cut rows are faded until the clipboard changes. The clipboard
        // itself is only read here.
        let keys: HashSet<_> = files.label_keys().unwrap().into_iter().collect();
        let now = clipboard::sequence();
        files.show_cut(&win, Some((now, keys.clone())));
        assert!((0..3).all(|row| files.pane().view.cut(row)));
        files.show_cut(&win, Some((now.wrapping_sub(1), keys)));
        files.check_cut(&win);
        assert!(!files.pane().view.cut(0));
        let sources = files.sources(&win).unwrap();
        // The question has no answer in tests.
        files.change_files(&win, RENAME);
        assert!(!files.naming() && files.operations.holding == 0);
        let new = ["n01.txt", "n02.txt", "n03.txt"].map(String::from).to_vec();
        files.start_renaming(&win, sources, new);
        settle(&mut files, &win, |f| {
            f.pane().ready() && f.pane().entry().is_some_and(|e| e.name == "n01.txt")
        });
        assert_eq!(fs::read_to_string(root.join("n03.txt")).unwrap(), "c.txt");
        assert_eq!(win.value(OFFER), "3 items renamed");
        assert!(win.tab_stop(OFFER_UNDO));
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        assert!(files.change_key(&win, VK_Z, LIST, ctrl));
        settle(&mut files, &win, |f| f.operations.holding == 0);
        assert!(root.join("a.txt").exists() && !root.join("n01.txt").exists());

        // All of them go into a new folder, which then asks for its name.
        files.action(&win, REFRESH);
        settle(&mut files, &win, |f| {
            f.pane().ready() && f.pane().view.value(0, 0) == "a.txt"
        });
        Selection::select_all(win.child(LIST));
        files.select(&win, LIST);
        files.action(&win, GATHER);
        settle(&mut files, &win, Files::naming);
        assert_eq!(win.value(NAME), "New folder");
        assert!(files.name_key(&win, VK_ESCAPE));
        assert_eq!(files.pane().view.len(), 1);
        let inside = root.join(r"New folder\c.txt");
        assert!(inside.exists() && files.operations.redo_name(&win).is_none());
        assert!(files.change_key(&win, VK_Z, LIST, ctrl));
        settle(&mut files, &win, |f| f.operations.holding == 0);
        assert!(root.join("c.txt").exists() && !root.join("New folder").exists());
        // Ctrl+Y makes it again, and then Ctrl+Z works as before.
        assert!(files.operations.redo_name(&win).is_some());
        for (key, there) in [(VK_Y, true), (VK_Z, false), (VK_Y, true)] {
            assert!(files.change_key(&win, key, LIST, ctrl));
            settle(&mut files, &win, |f| f.operations.holding == 0);
            assert_eq!(inside.exists(), there);
        }
        assert!(files.operations.undone.is_empty());
        drop(files);
        fs::remove_dir_all(root).unwrap();
        Ok(())
    }

    fn settle(files: &mut Files, win: &Window, done: impl Fn(&Files) -> bool) {
        for _ in 0..200 {
            files.ready(win);
            if done(files) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the operation did not finish");
    }

    #[test]
    fn a_deleted_folder_is_named_together_with_what_is_inside() -> Result<()> {
        let win = Window::isolated(Surface::Files)?;
        let text = delete_question(&win, &[Source::Named(r"C:\a\Old".into())], true);
        assert!(text.starts_with("Permanently delete 1 item?\nOld\nEverything inside"));
        Ok(())
    }

    #[test]
    fn a_file_in_use_stays_and_nothing_can_be_undone() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let root = std::env::temp_dir().join(format!("nw-kept-{}", std::process::id()));
        let _swept = shell::bin::Swept::new(&root);
        fs::create_dir_all(&root).unwrap();
        let path = root.join("a.txt");
        fs::write(&path, "a").unwrap();
        let held = fs::File::options().read(true).share_mode(1).open(&path);
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1584, 960)?;
        let mut files = Files::new(&mut win, root.clone(), vec![])?;
        files.sync(&win);
        files.initial_read(&win, None, None);
        settle(&mut files, &win, |f| f.pane().ready());
        win.rows(LIST, files.pane().view.clone(), Some(0), true);
        files.select(&win, LIST);
        // The question has no answer in tests.
        files.change_files(&win, RECYCLE);
        assert_eq!(files.operations.holding, 1);
        settle(&mut files, &win, |f| f.operations.holding == 0);
        assert!(path.exists() && files.operations.done.is_empty());

        // The user looked for the program and came back.
        let source = files.sources(&win).unwrap().remove(0);
        files.keep(&win, source.clone(), Change::Delete);
        // Permanent deletion asks once more, and tests have no answer.
        files.retry_kept(&win);
        assert!(files.operations.holding == 0 && files.kept_here().is_some());
        files.keep(&win, source.clone(), Change::Recycle);
        assert_eq!(win.value(DETAIL_STATE), "Still in use");
        assert!(win.tab_stop(DETAIL_RETRY) && win.placed(DETAIL_VIEW).is_none());
        // A second refusal is explained again and forgets the first one.
        files.event(&win, Event::Button(DETAIL_RETRY))?;
        assert!(files.operations.holding == 1 && files.operations.kept.is_none());
        settle(&mut files, &win, |f| f.operations.holding == 0);
        assert!(path.exists() && win.placed(DETAIL_RETRY).is_none());
        files.keep(&win, source, Change::Delete);
        let id = files.operations.kept.as_ref().unwrap().file.unwrap();
        assert_eq!(notice::holder(&id), Some(win.handle));
        drop(held);
        // Task Manager returns to the tab with the file.
        files.action(&win, ADD_TAB);
        assert!(files.active == 1 && files.kept_here().is_none());
        files.event(&win, Event::Returned(notice::key(&id) ^ 2))?;
        assert_eq!(files.active, 1);
        files.event(&win, Event::Returned(notice::key(&id)))?;
        assert_eq!(files.active, 0);
        settle(&mut files, &win, |f| f.kept_here().is_some_and(|k| k.free));
        assert_eq!(win.value(DETAIL_STATE), "Not in use");
        assert!(path.exists());
        // With several panes the state is under the name in the bottom strip.
        files.action(&win, SPLIT);
        files.activate_pane(&win, 0);
        settle(&mut files, &win, |f| f.pane().ready());
        let [x, y, ..] = win.placed(INFO).unwrap();
        let [left, top, ..] = win.placed(DETAIL_STATE).unwrap();
        assert_eq!((left, top), (x, y + 22));
        // The words fit in the button, and the name stays before it.
        win.test_language(new_win::start::settings::Language::Ukrainian);
        for width in [700, 1584] {
            win.resize_hidden(width, 700)?;
            files.layout(&win);
            let [x, _, wide, _] = win.placed(DETAIL_RETRY).unwrap();
            let [left, _, name, _] = win.placed(INFO).unwrap();
            assert!(left + name < x);
            let theme = crate::theme::Theme::new(96);
            let text = win.value(DETAIL_RETRY);
            let needed = crate::ink::measure(theme.bold, &text).unwrap().0;
            assert!(needed + 16 <= wide, "{needed} in {wide}");
        }
        win.test_language(new_win::start::settings::Language::English);
        assert!(win.placed(INFO + 1).is_none() && win.tab_stop(DETAIL_RETRY));

        // Coming back without Task Manager looks at the file as well.
        files.operations.kept.as_mut().unwrap().free = false;
        files.event(&win, Event::Focus(LIST))?;
        settle(&mut files, &win, |f| f.kept_here().is_some_and(|k| k.free));

        // Another file with the same name is not the one to delete, also when
        // Task Manager sends the user back to it.
        fs::write(root.join("b.tmp"), "another").unwrap();
        fs::rename(root.join("b.tmp"), &path).unwrap();
        files.event(&win, Event::Returned(notice::key(&id)))?;
        settle(&mut files, &win, |f| f.operations.kept.is_none());
        files.retry_kept(&win);
        assert_eq!(files.operations.holding, 0);
        assert!(notice::holder(&id).is_none());
        assert!(win.placed(DETAIL_RETRY).is_none() && win.placed(DETAIL_ALL).is_some());
        assert!(path.exists());
        drop(files);
        fs::remove_dir_all(root).unwrap();
        Ok(())
    }

    #[test]
    fn a_refusal_makes_nothing_and_keeps_the_typed_name() -> Result<()> {
        use std::os::windows::process::CommandExt;
        use windows::Win32::System::Threading::CREATE_NO_WINDOW;
        let root = std::env::temp_dir().join(format!("nw-refused-{}", std::process::id()));
        let _swept = shell::bin::Swept::new(&root);
        fs::create_dir_all(&root).unwrap();
        for name in ["a.txt", "b.txt"] {
            fs::write(root.join(name), name).unwrap();
        }
        let rights = |words: &[&str]| {
            let mut icacls = std::process::Command::new("icacls.exe");
            icacls.arg(&root).args(words).arg("/q");
            icacls.creation_flags(CREATE_NO_WINDOW.0);
            assert!(icacls.output().unwrap().status.success());
        };
        // Nobody can add files or folders.
        rights(&["/deny", "*S-1-1-0:(WD,AD)"]);
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1060, 650)?;
        let mut files = Files::new(&mut win, root.clone(), vec![])?;
        files.sync(&win);
        files.initial_read(&win, None, None);
        settle(&mut files, &win, |f| f.pane().ready());
        for file in [false, true] {
            if file {
                files.new_file(&win, Template::with("txt", b"text"));
            } else {
                files.change_files(&win, NEW_FOLDER);
            }
            settle(&mut files, &win, |f| f.operations.settled());
            assert!(!files.naming() && files.operations.done.is_empty());
            assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        }
        rights(&["/remove:d", "*S-1-1-0"]);

        // Windows asks about a rename in its own window, so here it only answers.
        win.rows(LIST, files.pane().view.clone(), Some(0), true);
        files.select(&win, LIST);
        let source = files.sources(&win).unwrap().remove(0);
        let answer = |result, source: &Source| Finished {
            folder: root.clone(),
            held: false,
            reveal: Some("new.txt".into()),
            name_it: false,
            cut: None,
            result,
            group: None,
            undo: Some(Undo::default()),
            turned: None,
            labels: None,
            refused: Some((source.clone(), Change::Rename("new.txt".into()))),
        };
        for result in [
            Ok(Outcome::Partial),
            Err(io::ErrorKind::PermissionDenied.into()),
        ] {
            files.changed(&win, answer(result, &source));
            assert!(files.naming() && files.pane().ready());
            assert_eq!(win.value(NAME), "new.txt");
            files.cancel_name(&win);
        }
        // The user is at another file already.
        win.rows(LIST, files.pane().view.clone(), Some(1), true);
        files.select(&win, LIST);
        files.changed(&win, answer(Ok(Outcome::Partial), &source));
        assert!(!files.naming());
        drop(files);
        fs::remove_dir_all(root).unwrap();
        Ok(())
    }

    #[test]
    fn a_new_folder_is_named_in_the_list_and_the_result_stays_selected() -> Result<()> {
        let root = std::env::temp_dir().join(format!("nw-naming-{}", std::process::id()));
        let _swept = shell::bin::Swept::new(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), "a").unwrap();
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1060, 650)?;
        let mut files = Files::new(&mut win, root.clone(), vec![])?;
        files.sync(&win);
        files.initial_read(&win, None, None);
        settle(&mut files, &win, |f| f.pane().ready());

        files.change_files(&win, NEW_FOLDER);
        settle(&mut files, &win, Files::naming);
        assert_eq!(win.value(NAME), "New folder");
        // The field is inside the frame that the row draws, in its middle.
        let frame = controls::name_frame(win.child(files.list()), 0).unwrap();
        let mut field = RECT::default();
        unsafe { GetWindowRect(win.child(NAME), &mut field)? };
        let mut corner = POINT {
            x: field.left,
            y: field.top,
        };
        unsafe {
            let _ = ScreenToClient(win.child(files.list()), &mut corner);
        }
        assert_eq!(corner.x - frame.left, win.px(6));
        let height = field.bottom - field.top;
        let below = frame.bottom - corner.y - height;
        assert!((corner.y - frame.top - below).abs() <= 1 && below > win.px(2));
        assert_eq!(files.operations.undo_name(&win), "Undo creation");
        win.text(NAME, "Звіти");
        assert!(files.name_key(&win, VK_RETURN));
        settle(&mut files, &win, |f| {
            f.pane().ready() && f.pane().entry().is_some_and(|e| e.name == "Звіти")
        });
        assert!(root.join("Звіти").is_dir());

        // A new file asks for its name the same way.
        files.new_file(&win, Template::with("txt", b"text"));
        settle(&mut files, &win, Files::naming);
        assert_eq!(win.value(NAME), "New file.txt");
        assert!(files.name_key(&win, VK_ESCAPE));
        assert_eq!(fs::read(root.join("New file.txt")).unwrap(), b"text");
        files.change_files(&win, UNDO);
        settle(&mut files, &win, |f| f.operations.holding == 0);
        assert!(!root.join("New file.txt").exists());
        assert_eq!(files.operations.undo_name(&win), "Undo rename");

        // Copied words become a file in the same way.
        files.paste_loose(&win, root.clone(), Loose::Text("Привіт\r\n".into()));
        settle(&mut files, &win, Files::naming);
        assert_eq!(win.value(NAME), "Pasted text.txt");
        assert!(files.name_key(&win, VK_ESCAPE));
        assert_eq!(
            fs::read(root.join("Pasted text.txt")).unwrap(),
            "Привіт\r\n".as_bytes()
        );
        files.change_files(&win, UNDO);
        settle(&mut files, &win, |f| f.operations.holding == 0);
        assert!(!root.join("Pasted text.txt").exists());

        // Only the name goes back. The folder was a separate change.
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        // While its first name is taken it stays, and so does the change.
        fs::create_dir(root.join("New folder")).unwrap();
        assert!(files.change_key(&win, VK_Z, LIST, ctrl));
        settle(&mut files, &win, |f| f.operations.holding == 0);
        assert!(root.join("Звіти").is_dir());
        assert_eq!(files.operations.undo_name(&win), "Undo rename");
        fs::remove_dir(root.join("New folder")).unwrap();
        assert!(files.change_key(&win, VK_Z, LIST, ctrl));
        settle(&mut files, &win, |f| f.operations.holding == 0);
        assert!(root.join("New folder").is_dir() && !root.join("Звіти").exists());
        assert_eq!(files.operations.done.len(), 1);
        fs::rename(root.join("New folder"), root.join("Звіти")).unwrap();
        files.action(&win, REFRESH);
        settle(&mut files, &win, |f| {
            f.pane().ready()
                && f.pane()
                    .location
                    .listing
                    .entries
                    .iter()
                    .any(|e| e.name == "Звіти")
        });
        let row = (0..2).find(|&n| {
            let entry = files.pane().view.entry(n);
            entry.is_some_and(|e| e.name == "Звіти")
        });
        win.rows(LIST, files.pane().view.clone(), row, true);
        files.select(&win, LIST);

        // A taken name keeps what was typed.
        files.change_files(&win, RENAME);
        win.text(NAME, "A.TXT");
        files.finish_name(&win, true);
        assert!(files.naming() && win.value(NAME) == "A.TXT");
        // The old field lost the focus to the message. That is told late.
        unsafe {
            SetFocus(Some(win.child(NAME)))?;
        }
        files.event(&win, Event::Blur(NAME))?;
        assert!(files.naming());
        files.cancel_name(&win);
        win.rows(LIST, files.pane().view.clone(), row.map(|n| 1 - n), true);
        files.select(&win, LIST);
        files.change_files(&win, RENAME);
        win.text(NAME, "a.md");
        files.finish_name(&win, true);
        // Another extension needs no question, Ctrl+Z takes it back.
        settle(&mut files, &win, |f| f.operations.holding == 0);
        assert!(!files.naming() && root.join("a.md").exists());
        assert!(files.change_key(&win, VK_Z, LIST, ctrl));
        settle(&mut files, &win, |f| f.operations.holding == 0);
        assert!(root.join("a.txt").exists() && !root.join("a.md").exists());

        files.change_files(&win, RENAME);
        win.text(NAME, "a/b");
        files.finish_name(&win, false);
        assert!(!files.naming());
        assert!(root.join("Звіти").is_dir() && root.join("a.txt").exists());

        // In the gallery the field stays while the tiles are painted again.
        files.action(&win, GALLERY);
        settle(&mut files, &win, |f| f.pane().gallery && f.pane().ready());
        files.change_files(&win, RENAME);
        files.event(&win, Event::GalleryViewport)?;
        assert!(files.naming());
        files.step_size(&win, false);
        files.event(&win, Event::GalleryViewport)?;
        assert!(!files.naming());
        drop(files);
        fs::remove_dir_all(root).unwrap();
        Ok(())
    }
}
