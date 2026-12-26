//! The saved lists share one protected snapshot per window. Never probe
//! a target to draw or filter a list. Only an explicit open follows a link,
//! and Home, which counts what is in pinned folders on fixed disks.
mod availability;
mod menu;
pub(super) use menu::MenuHit;
mod reorder;
#[cfg(test)]
mod tests;
pub(super) mod view;
use super::*;
use crate::workspace::window::Menu;
use new_win::{
    files::FolderOrigin,
    files::bookmarks::{
        Bookmarks,
        Collection::{self, *},
        Conflict, Link, Standard, Store,
    },
    native::dialog,
    start::paths::Query,
};
use std::{
    rc::{Rc, Weak},
    thread::JoinHandle,
    time::SystemTime,
};
use windows::Win32::Foundation::POINT;

type Message = (&'static str, &'static str);
const BUSY: Message = ("Updating saved locations…", "Оновлення збережених місць…");
const UNAVAILABLE: Message = (
    "Choose a regular file or folder on a local drive.",
    "Виберіть звичайний файл або папку на локальному диску.",
);
const WRITE_FAILED: Message = (
    "Could not save locations. Refresh and try again.",
    "Не вдалося зберегти місця. Оновіть список і повторіть.",
);
const CONFLICT: Message = (
    "List changed in another window. Refresh with F5.",
    "Список змінився в іншому вікні. Оновіть його клавішею F5.",
);

#[derive(Default)]
pub(super) struct State {
    page_load: bool,
    drag: Option<reorder::Drag>,
    probe: Option<availability::Probe>,
    reports: std::collections::HashMap<PathBuf, availability::Report>,
    data: Option<Arc<Bookmarks>>,
    /// The last list that was read. The sidebar keeps it after a failure.
    known: Arc<Bookmarks>,
    /// The file on disk that was read last.
    seen: Option<(SystemTime, u64)>,
    reading: bool,
    visible: Vec<usize>,
    filter: String,
    task: Option<JoinHandle<()>>,
    origin: Weak<Directory>,
    /// What the status line says when the change is saved.
    note: Option<Message>,
    removing: Option<Collection>,
    #[cfg(test)]
    pub(super) store: Option<Store>,
    error: Option<Message>,
}

impl State {
    /// Keeps the last list when a change of it failed.
    pub(super) fn links(&self, page: CollectionPage) -> &[Link] {
        self.data.as_ref().map_or(&[], |data| {
            data.items(match page {
                CollectionPage::Home => Pinned,
                CollectionPage::Favorites => Favorites,
                CollectionPage::Label(_) => return &[],
            })
        })
    }

    /// The folders of the sidebar.
    pub(super) fn pins(&self) -> &Arc<Bookmarks> {
        &self.known
    }

    pub(super) fn offer(&mut self, standard: &[Link]) {
        Arc::make_mut(&mut self.known).offer(standard);
    }

    pub(super) fn busy(&self) -> bool {
        self.task.is_some()
    }

    #[cfg(test)]
    pub(super) fn use_store(&mut self, profile: PathBuf) {
        self.store = Some(Store(profile));
    }

    #[cfg(test)]
    pub(super) fn waits(&self) -> bool {
        self.busy() || self.reading
    }

    pub(super) fn page_status(&self, win: &Window) -> Option<&'static str> {
        let message = if self.busy() { BUSY } else { self.error? };
        Some(win.tr(message.0, message.1))
    }
}

impl Drop for State {
    fn drop(&mut self) {
        // An accepted write must finish even when the last tab closes.
        if let Some(task) = self.task.take() {
            let _ = task.join();
        }
    }
}

enum Request {
    Load,
    Add(Collection, Source),
    /// Folders dropped before the pin with this number.
    Pin(Vec<PathBuf>, usize),
    Restore,
    Edit(Arc<Bookmarks>, Collection, Link, Option<usize>),
}

enum Source {
    Picked(PathBuf),
    Current(PathBuf, FolderOrigin),
    Selected(local::Listed),
}

impl Source {
    fn resolve(self) -> std::result::Result<Item, Message> {
        let path = match &self {
            Self::Picked(path) | Self::Current(path, _) => path.as_path(),
            Self::Selected(row) => row.path(),
        };
        let item = Query::parse(path.to_str().ok_or(UNAVAILABLE)?)
            .ok()
            .flatten()
            .and_then(|q| q.resolve().ok())
            .ok_or(UNAVAILABLE)?;
        let matches = match &self {
            // A file can be a favorite. The list of pins refuses it itself.
            Self::Picked(_) => item.path() == path,
            Self::Current(_, origin) => origin.identifies_at(path, &item),
            Self::Selected(row) => row.item().as_ref() == Some(&item) && row.verify().is_ok(),
        };
        if !matches {
            return Err(NEEDS_REFRESH);
        }
        Ok(item)
    }
}

pub(super) type Outcome = std::result::Result<(Arc<Bookmarks>, Option<Collection>), Message>;

fn refused(conflict: Conflict) -> Message {
    match conflict {
        Conflict::Changed => (
            "A different item was saved at this path. Remove the old link first.",
            "За цим шляхом збережено інший об’єкт. Спершу приберіть старе посилання.",
        ),
        Conflict::Duplicate => ("Already in this list.", "Уже є в цьому списку."),
        Conflict::Full => ("The list is full.", "Список заповнений."),
        Conflict::NotDirectory => UNAVAILABLE,
    }
}

/// `standard` are the folders of Windows, which are pinned until the user
/// changes that. A list on disk without them has never been changed.
fn execute(store: &Store, standard: &[Link], request: Request) -> Outcome {
    let raw = store.load().map_err(|_| {
        (
            "Cannot read saved locations. Retry with F5.",
            "Не вдалося прочитати збережені місця. Повторіть клавішею F5.",
        )
    })?;
    let mut next = raw.clone();
    next.offer(standard);
    // A folder of Windows stays one when it is pinned by its path.
    let link = |source: Source| -> std::result::Result<Link, Message> {
        let link = Link::from(source.resolve()?);
        let own = standard.iter().find(|folder| folder.same_place(&link));
        Ok(own.cloned().unwrap_or(link))
    };
    let added = match request {
        Request::Load => return Ok((Arc::new(next), None)),
        Request::Add(Pinned, source) => {
            next.add(Pinned, link(source)?).map_err(refused)?;
            Some(Pinned)
        }
        Request::Add(group, source) => {
            next.add(group, source.resolve()?).map_err(refused)?;
            Some(group)
        }
        Request::Pin(folders, mut gap) => {
            for path in folders {
                let link = link(Source::Picked(path))?;
                next.pin_at(link.clone(), gap).map_err(refused)?;
                let place = next.items(Pinned).iter().position(|pin| *pin == link);
                gap = place.map_or(gap, |n| n + 1);
            }
            Some(Pinned)
        }
        Request::Restore => {
            next.restore(standard);
            None
        }
        Request::Edit(before, group, link, to) => {
            if *before != next {
                return Err(CONFLICT);
            }
            let changed = match to {
                Some(index) => next.move_to(group, &link, index),
                None => next.remove(group, &link),
            };
            if !changed {
                return Err(CONFLICT);
            }
            None
        }
    };
    if next == raw {
        return Ok((Arc::new(next), added));
    }
    store.save(&raw, &next).map_err(|e| {
        if e.kind() == io::ErrorKind::WouldBlock {
            CONFLICT
        } else {
            WRITE_FAILED
        }
    })?;
    Ok((Arc::new(next), added))
}

/// A change of the pins from the sidebar. What it was made from tells
/// whether the list is still the same.
pub(super) enum Edit {
    Pin(Vec<PathBuf>, usize),
    Restore,
    Move(Arc<Bookmarks>, Link, usize),
    Remove(Arc<Bookmarks>, Collection, Link),
}

impl Files {
    pub(super) fn edit_pins(&mut self, win: &Window, edit: Edit) {
        if self.saved.busy() {
            return;
        }
        self.saved.note = None;
        self.saved.origin = Rc::downgrade(&self.pane().view);
        let request = match edit {
            Edit::Pin(folders, gap) => Request::Pin(folders, gap),
            Edit::Restore => {
                self.saved.note = Some(("Default folders are back.", "Типові папки повернуто."));
                Request::Restore
            }
            Edit::Move(list, link, to) => Request::Edit(list, Pinned, link, Some(to)),
            Edit::Remove(list, group, link) => {
                self.saved.note = Some(match group {
                    Pinned => (
                        "Unpinned. The folder itself stays where it was.",
                        "Відкріплено. Сама папка лишилася на місці.",
                    ),
                    Favorites => ("Removed from Favorites", "Прибрано з обраного"),
                });
                Request::Edit(list, group, link, None)
            }
        };
        self.submit_saved(win, request);
    }

    pub(super) fn saved_control(&self) -> Option<u16> {
        self.saved_group().map(|group| match group {
            Pinned => PINNED,
            Favorites => FAVORITES,
        })
    }

    pub(super) fn saved_group(&self) -> Option<Collection> {
        match self.preview {
            Some(Preview::Saved(group)) => Some(group),
            _ => None,
        }
    }

    fn submit_saved(&mut self, win: &Window, request: Request) {
        if self.saved.task.is_some() {
            return;
        }
        self.saved.error = None;
        let store = self.link_store();
        let standard = self.standard();
        match self.jobs.tracked(move || {
            let result = store
                .ok_or(("Profile unavailable.", "Профіль недоступний."))
                .and_then(|store| execute(&store, &standard, request));
            Reply::Saved(result)
        }) {
            Ok(task) => self.saved.task = Some(task),
            Err(_) => self.saved_ready(
                win,
                Err(("Could not start the task.", "Не вдалося почати дію.")),
            ),
        }
        if self.saved_group().is_some() {
            self.saved_detail(win);
        }
    }

    fn link_store(&self) -> Option<Store> {
        #[cfg(test)]
        return self.saved.store.clone();
        #[cfg(not(test))]
        shell::data_dir().ok().map(Store)
    }

    /// The folders of Windows that this user has.
    pub(super) fn standard(&self) -> Vec<Link> {
        let known =
            |place: &Place| Some(Link::Standard(Standard::named(place.0)?, place.3.clone()));
        self.places.iter().filter_map(known).collect()
    }

    /// The sidebar of a new window shows the pins from the start.
    pub(super) fn first_links(&mut self, win: &Window) {
        self.saved.offer(&self.standard());
        if let Some(store) = self.link_store() {
            self.saved.seen = store.stamp();
            self.load_collections(win, false);
        }
    }

    /// Another window may have changed the lists. False when they have to be
    /// looked at once more.
    pub(super) fn check_links(&mut self) -> bool {
        if self.saved.reading || self.saved.busy() {
            return false;
        }
        let Some(store) = self.link_store() else {
            return false;
        };
        let stamp = store.stamp();
        if stamp == self.saved.seen {
            return true;
        }
        let standard = self.standard();
        self.saved.reading = self
            .jobs
            .submit(move || Reply::Links(execute(&store, &standard, Request::Load)));
        if self.saved.reading {
            self.saved.seen = stamp;
        }
        self.saved.reading
    }

    pub(super) fn links_ready(&mut self, win: &Window, result: Outcome) {
        self.saved.reading = false;
        if self.saved.busy() {
            // The answer for the newer change tells how things are.
            self.saved.seen = None;
            self.watch.settings.links = true;
        } else if let Ok((data, _)) = result
            && self.saved.data.as_ref() != Some(&data)
        {
            self.saved_ready(win, Ok((data, None)));
        }
    }

    pub(super) fn load_collections(&mut self, win: &Window, refresh: bool) {
        if !self.saved.busy()
            && (refresh || self.saved.data.is_none() && self.saved.error.is_none())
        {
            self.saved.page_load = true;
            self.submit_saved(win, Request::Load);
        }
    }

    pub(super) fn pin_from_home(&mut self, win: &Window) {
        self.pick_saved(win, Pinned);
    }

    pub(super) fn pick_favorite(&mut self, win: &Window) {
        self.pick_saved(win, Favorites);
    }

    fn pick_saved(&mut self, win: &Window, group: Collection) {
        if self.saved.busy() {
            return;
        }
        let picked = match group {
            Pinned => dialog::search_folder(win.handle, win.uk()),
            Favorites => dialog::favorite(win.handle, win.uk()),
        };
        match picked {
            Ok(Some(path)) => {
                self.pane_mut().message.clear();
                self.saved.origin = Rc::downgrade(&self.pane().view);
                self.submit_saved(win, Request::Add(group, Source::Picked(path)));
                self.detail(win);
            }
            Ok(None) => {}
            Err(e) => win.error(&win.why(&e.into())),
        }
    }

    pub(super) fn saved_ready(&mut self, win: &Window, result: Outcome) {
        let page_load = std::mem::take(&mut self.saved.page_load);
        // Initial focus is provisional until the first pin snapshot arrives.
        // Later refreshes preserve the item even if no arrow key was pressed.
        let focused = self.saved.data.is_some() && self.remember_focused_card(win);
        if let Some(task) = self.saved.task.take() {
            let _ = task.join();
        }
        let mut selected = self.selected_saved(win).map(|(_, item)| item.clone());
        let origin = std::mem::take(&mut self.saved.origin);
        let removing = self.saved.removing.take();
        let note = self.saved.note.take();
        let mut moved = false;
        match result {
            Ok((data, added)) => {
                moved = self.saved.known.items(Pinned) != data.items(Pinned);
                self.saved.known = data.clone();
                // Only our successful removal advances selection. A reload with
                // a missing identity must not target its new occupant.
                if let Some(group) = removing
                    && self.saved_group() == Some(group)
                    && let Some(item) = &selected
                    && !data.items(group).contains(item)
                    && let Some(row) = win.selection(SAVED)
                    && let Some(old) = &self.saved.data
                {
                    let next = self
                        .saved
                        .visible
                        .get(row + 1)
                        .or_else(|| self.saved.visible.get(row.saturating_sub(1)));
                    selected = next.and_then(|&i| old.items(group).get(i)).cloned();
                }
                self.saved.data = Some(data);
                self.saved.error = None;
                if let Some(group) = added
                    && self.preview.is_none()
                    && origin.ptr_eq(&Rc::downgrade(&self.pane().view))
                    && self.pane().pending.is_none()
                {
                    self.pane_mut().message = match group {
                        Pinned => win.tr("Folder pinned", "Папку закріплено"),
                        Favorites => win.tr("Added to Favorites", "Додано до обраного"),
                    }
                    .into();
                    self.detail(win);
                }
                if let Some((en, uk)) = note
                    && self.preview.is_none()
                    && self.pane().pending.is_none()
                {
                    self.pane_mut().message = win.tr(en, uk).into();
                    self.detail(win);
                }
            }
            Err(message) => {
                // A rejected add (e.g. a duplicate) doesn't invalidate the
                // snapshot already shown on Home. Explicit loads and edits
                // still discard it on failure.
                if !self.pane().is_page() || !origin.ptr_eq(&Rc::downgrade(&self.pane().view)) {
                    self.saved.data = None;
                }
                self.saved.error = Some(message);
                if self.saved_group().is_none() && !page_load && !self.pane().is_page() {
                    win.error(win.tr(message.0, message.1));
                    // Told once. The next page reads the lists again.
                    self.saved.error = None;
                }
                // The list on disk is another one than on screen.
                self.saved.seen = None;
                self.watch.settings.links = true;
            }
        }
        self.saved_rows(win, selected.as_ref());
        self.refresh_page_rows(win);
        if moved && !self.pane().is_page() {
            self.layout(win);
        }
        if focused && self.pane().selected().is_none() {
            // Enter must not activate the new occupant of a removed card.
            win.focus(FIND);
        }
    }

    pub(super) fn edit_page(&mut self, win: &Window) {
        self.show_saved(
            win,
            if self.pane().is_home() {
                PINNED
            } else {
                FAVORITES
            },
        );
    }

    pub(super) fn remove_page_link(&mut self, win: &Window) {
        if self.saved.busy()
            || self.preview.is_some()
            || self.filter_pending
            || self.pane().pending.is_some()
        {
            return;
        }
        let (Some(data), Some(item)) = (&self.saved.data, self.page_pin()) else {
            return;
        };
        let group = match self.pane().location.page() {
            Some(CollectionPage::Home) => Pinned,
            Some(CollectionPage::Favorites) => Favorites,
            Some(CollectionPage::Label(_)) | None => return,
        };
        if !data.items(group).contains(item) {
            return;
        }
        // Preserve missing links as valid edit targets. This operation
        // updates the collection only, using its existing snapshot check.
        self.submit_saved(win, Request::Edit(data.clone(), group, item.clone(), None));
        self.detail(win);
    }

    pub(super) fn show_saved(&mut self, win: &Window, id: u16) {
        self.finish_filter(win);
        self.stop_size(win);
        win.turn_page();
        self.end_preview(win);
        self.preview = Some(Preview::Saved(if id == PINNED {
            Pinned
        } else {
            Favorites
        }));
        // Reuse the visible snapshot until the load finishes. The async reply
        // can restore a selection only if that exact item still exists.
        let same_group = match id {
            PINNED => self.pane().is_home(),
            FAVORITES => self.pane().is_favorites(),
            _ => false,
        };
        let data = self.saved.data.as_ref().zip(self.saved_group());
        let list = data.map_or(&[][..], |(data, group)| data.items(group));
        // A recent file on Home is in no list.
        let chosen = |link: &&Link| same_group && list.contains(link);
        let selected = self.page_pin().filter(chosen);
        // The buttons are about a line from the start.
        let selected = selected.or_else(|| list.first()).cloned();
        self.saved_rows(win, selected.as_ref());
        self.layout(win);
        // The rows came before the list had its height.
        if let Some(row) = win.selection(SAVED) {
            win.restore_first_row(SAVED, 0);
            win.reveal_row(SAVED, row);
        }
        win.focus(SAVED);
        self.submit_saved(win, Request::Load);
        if new_win::native::tasks::held(win.handle) {
            self.settle(win, READING, |f, _| f.saved.busy());
        }
    }

    pub(super) fn save_commands(&self, win: &Window, menu: &mut Menu, current: bool) {
        let p = self.pane();
        if p.is_page() || self.saved.task.is_some() || !p.ready() || self.preview.is_some() {
            return;
        }
        let saved = |group, path: &Path| self.saved.known.link_of(group, path).is_some();
        if current {
            if saved(Pinned, &p.location.path) {
                menu.action(
                    DROP_CURRENT,
                    win.tr(
                        "Unpin current folder",
                        "Відкріпити поточну папку від бічної панелі",
                    ),
                )
                .mark("\u{e77a}");
            } else {
                menu.action(
                    SAVE_CURRENT,
                    win.tr(
                        "Pin current folder",
                        "Закріпити поточну папку в бічній панелі",
                    ),
                )
                .mark("\u{e718}");
            }
            self.start_command(win, menu, &p.location.path);
        } else if let Some(entry) = p.entry().filter(|e| !e.link && p.search_item().is_none())
            && let Some(path) = p.path()
        {
            if entry.folder {
                if saved(Pinned, &path) {
                    let text = win.tr("Unpin folder", "Відкріпити від бічної панелі");
                    menu.action(DROP_FOLDER, text).mark("\u{e77a}");
                } else {
                    let text = win.tr("Pin folder", "Закріпити в бічній панелі");
                    menu.action(SAVE_FOLDER, text).mark("\u{e718}");
                }
                self.start_command(win, menu, &path);
            }
            if saved(Favorites, &path) {
                let text = win.tr("Remove from Favorites", "Прибрати з обраного");
                menu.action(DROP_ITEM, text).mark("\u{e738}");
            } else {
                let text = win.tr("Add to Favorites", "Додати до обраного");
                menu.action(SAVE_ITEM, text).mark("\u{e734}");
            }
        }
    }

    /// Takes the folder on screen or the chosen item off a list.
    pub(super) fn drop_saved(&mut self, win: &Window, id: u16) {
        let p = self.pane();
        let path = if id == DROP_CURRENT {
            p.location.folder().map(Path::to_owned)
        } else {
            p.path()
        };
        let group = if id == DROP_ITEM { Favorites } else { Pinned };
        let list = self.saved.known.clone();
        let link = path.and_then(|path| list.link_of(group, &path).cloned());
        if let Some(link) = link {
            self.edit_pins(win, Edit::Remove(list, group, link));
        }
    }

    pub(super) fn add_saved(&mut self, win: &Window, id: u16) {
        let p = self.pane();
        if self.saved.task.is_some()
            || p.is_page()
            || !p.ready()
            || self.preview.is_some()
            || self.filter_pending
        {
            return;
        }
        let (group, source) = if id == SAVE_CURRENT {
            (
                Pinned,
                Source::Current(p.location.path.clone(), p.location.listing.origin),
            )
        } else {
            let Some(entry) = p.entry() else { return };
            if p.search_item().is_some()
                || p.selected() != win.selection(self.list())
                || entry.link
                || (id == SAVE_FOLDER && !entry.folder)
            {
                return;
            }
            let Some(target) = p.listed() else { return };
            (
                if id == SAVE_FOLDER { Pinned } else { Favorites },
                Source::Selected(target),
            )
        };
        self.saved.origin = Rc::downgrade(&p.view);
        self.submit_saved(win, Request::Add(group, source));
    }

    fn selected_saved(&self, win: &Window) -> Option<(usize, &Link)> {
        let group = self.saved_group()?;
        let i = *self.saved.visible.get(win.selection(SAVED)?)?;
        Some((i, self.saved.data.as_ref()?.items(group).get(i)?))
    }

    pub(super) fn read_link(&mut self, win: &Window, item: Item) -> Option<Token> {
        let path = item.path();
        let (folder, select) = if item.is_directory() {
            (path.to_owned(), None)
        } else {
            let (parent, name) = (path.parent()?, path.file_name()?);
            (parent.to_owned(), Some(name.to_owned()))
        };
        self.start_read(win, folder, Move::Open, Some(reads::Expected::Item(item)));
        let read = self.pane_mut().pending.as_mut()?;
        read.reveal = select;
        Some(read.token())
    }

    fn open_saved(&mut self, win: &Window, link: Link) {
        let item = match &link {
            Link::Item(item) => item.clone(),
            Link::Standard(_, path) => return self.read(win, path.clone(), Move::Open),
        };
        if let Some(token) = self.read_link(win, item) {
            self.begin_probe(win, token, link, true);
        } else {
            self.saved.error = Some((
                "Could not start reading the folder.",
                "Не вдалося почати читання папки.",
            ));
            self.saved_detail(win);
        }
    }

    pub(super) fn saved_action(&mut self, win: &Window, id: u16) {
        let Some(group) = self.saved_group() else {
            return;
        };
        if self.saved.task.is_some() {
            return;
        }
        if id == SAVED_REFRESH {
            self.cancel_probe();
            self.saved.clear_reports();
            self.submit_saved(win, Request::Load);
            return;
        }
        if self.saved.probe.is_some() || win.value(SAVED_FIND) != self.saved.filter {
            return;
        }
        let Some((index, item)) = self.selected_saved(win) else {
            return;
        };
        let item = item.clone();
        if id == SAVED_CHECK {
            self.check_saved(win, item);
            return;
        }
        if id == SAVED_OPEN {
            self.open_saved(win, item);
            return;
        }
        let Some(data) = self.saved.data.clone() else {
            return;
        };
        let reorder = self.saved.filter.trim().is_empty();
        let to = match id {
            SAVED_UP if reorder && index > 0 => Some(index - 1),
            SAVED_DOWN if reorder && index + 1 < data.items(group).len() => Some(index + 1),
            SAVED_REMOVE => None,
            _ => return,
        };
        win.focus(SAVED);
        self.saved.removing = to.is_none().then_some(group);
        self.submit_saved(win, Request::Edit(data, group, item, to));
    }
}
