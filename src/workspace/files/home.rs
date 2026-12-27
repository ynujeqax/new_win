//! Home and Favorites contain links. Only explicit activation opens a folder
//! or reveals an original file. Home alone looks into the pinned folders, on
//! a worker, to tell how much is there and what is new.
use super::labels::Label;
use super::*;
use new_win::files::{Location, Wanted, bookmarks::Link};
use std::{borrow::Cow, time::SystemTime};
mod cards;
mod folders;
mod grid;
mod pictures;
mod recent;
mod space;
pub(super) use cards::Cards;
pub(super) use folders::{Answer, Folders};
pub(super) use pictures::Pictures;
pub(super) use space::{Capacities, Readings};

#[derive(Clone, PartialEq)]
pub(super) enum Target {
    Link(Link),
    Drive(PathBuf),
    /// A file that has changed not long ago.
    Recent(Link),
}

impl Target {
    pub(super) fn focus_key(&self) -> String {
        match self {
            Self::Link(item) | Self::Recent(item) => item.stamp(),
            Self::Drive(path) => path.to_string_lossy().into_owned(),
        }
    }

    pub(super) fn path(&self) -> &Path {
        match self {
            Self::Link(item) | Self::Recent(item) => item.path(),
            Self::Drive(path) => path,
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Row {
    pub target: Target,
    pub(super) name: String,
    kind: &'static str,
    /// Of a recent file: the name of its folder and the time.
    change: Option<(String, SystemTime)>,
}

/// Windows may have no place for one of its folders.
fn has_place(link: &Link) -> bool {
    !link.path().as_os_str().is_empty()
}

impl Row {
    pub(super) fn file(&self) -> Option<&Item> {
        match &self.target {
            Target::Link(link) if !link.is_directory() => link.item(),
            Target::Recent(link) => link.item(),
            _ => None,
        }
    }

    pub(super) fn is_recent(&self) -> bool {
        matches!(self.target, Target::Recent(_))
    }

    fn matches(&self, filter: &Wanted) -> bool {
        filter.is_in(&self.name.to_lowercase())
    }

    pub(super) fn is_drive(&self) -> bool {
        matches!(self.target, Target::Drive(_))
    }

    /// The folder or the drive that it leads to.
    pub(super) fn place(&self) -> Option<&Path> {
        (self.is_drive() || self.folder()).then(|| self.target.path())
    }

    fn folder(&self) -> bool {
        matches!(&self.target,Target::Link(item) if item.is_directory())
    }

    pub(super) fn glyph(&self) -> &'static str {
        match &self.target {
            Target::Drive(_) => "\u{eda2}",
            Target::Link(item) if item.is_directory() => {
                item.standard().map_or("\u{e8b7}", |folder| folder.glyph())
            }
            Target::Link(_) | Target::Recent(_) => "\u{e7c3}",
        }
    }

    pub(super) fn value(&self, column: usize) -> String {
        match column {
            0 => self.name.clone(),
            1 => self.kind.to_owned(),
            _ => String::new(),
        }
    }
}

impl Pane {
    pub(super) fn is_home(&self) -> bool {
        self.location.page() == Some(CollectionPage::Home)
    }

    /// The page that collects one label from all folders.
    pub(super) fn label_page(&self) -> Option<Label> {
        match self.location.page() {
            Some(CollectionPage::Label(label)) => Some(label),
            _ => None,
        }
    }

    pub(super) fn is_favorites(&self) -> bool {
        self.location.page() == Some(CollectionPage::Favorites)
    }

    pub(super) fn location_icon(&self) -> &'static str {
        match self.location.page() {
            Some(CollectionPage::Favorites) => "\u{e734}",
            Some(CollectionPage::Home) => "\u{e80f}",
            Some(CollectionPage::Label(_)) => "\u{e8ec}",
            None if self.on_drive_root() => "\u{eda2}",
            None => "\u{e8b7}",
        }
    }

    /// The drive itself is open, and not one of its folders.
    pub(super) fn on_drive_root(&self) -> bool {
        let path = &self.location.path;
        matches!(path.as_os_str().as_encoded_bytes(), [_, b':', b'\\'])
    }

    fn page_title(&self, win: &Window) -> &'static str {
        if let Some(label) = self.label_page() {
            labels::name(label, win.uk())
        } else if self.is_favorites() {
            win.tr("Favorites", "Обране")
        } else {
            win.tr("Home", "Головна")
        }
    }

    pub(super) fn home(win: &Window) -> Self {
        let mut pane = Self::new(PathBuf::new(), win.tr("Folder", "Папка"));
        pane.location = Location::home();
        pane.loaded = true;
        pane
    }

    pub(super) fn display_path(&self, win: &Window) -> Cow<'_, str> {
        if self.is_page() {
            Cow::Borrowed(self.page_title(win))
        } else {
            self.location.path.to_string_lossy()
        }
    }

    pub(super) fn display_address(&self, win: &Window) -> Cow<'_, str> {
        if self.is_page() && self.draft.is_none() {
            self.display_path(win)
        } else {
            self.address()
        }
    }

    pub(super) fn tab_name(&self, win: &Window) -> Cow<'_, str> {
        if let Some(name) = self.location.path.file_name() {
            name.to_string_lossy()
        } else {
            self.display_path(win)
        }
    }
}

impl Files {
    pub(super) fn visit_page(&mut self, win: &Window, movement: Move, page: CollectionPage) {
        self.finish_filter(win);
        self.stop_size(win);
        self.end_preview(win);
        if self.pane().location.page() == Some(page) && movement == Move::Open {
            self.reload_page(win);
            win.focus(self.content_focus());
            return;
        }
        let top = if self.cards_visible() {
            self.pane().top
        } else {
            win.first_row(self.list())
        };
        win.turn_softly();
        let p = self.pane_mut();
        p.top = top;
        let Some(restore) = p.location.visit_page(movement, page, p.position()) else {
            return;
        };
        p.cancel_read();
        p.mark_loaded();
        p.draft = None;
        p.message.clear();
        p.filter = restore.filter;
        p.kind = KindFilter::All;
        p.label = None;
        p.before_filter = restore.before_filter;
        p.searching = !p.filter.is_empty();
        p.top = restore.rows.offset;
        p.select_one(None);
        if page == CollectionPage::Home {
            self.folders.expire();
        }
        self.load_collections(win, false);
        self.find_labelled(true);
        self.fill_pages(win, Some(self.tab().active));
        self.restore_card(win, restore.rows.home_focus);
        self.sync(win);
        self.layout(win);
        win.focus(self.content_focus());
        self.await_page(win);
    }

    pub(super) fn prepare_pages(&mut self, win: &Window) {
        if self.tab().panes.iter().any(Pane::is_page) {
            self.load_collections(win, false);
            self.find_labelled(false);
            // The native controls still belong to the previous tab.
            self.fill_pages(win, None);
        }
    }

    pub(super) fn reload_page(&mut self, win: &Window) {
        // The numbers would go and come back one after another.
        win.turn_page();
        self.finish_filter(win);
        self.pane_mut().cancel_read();
        self.pane_mut().message.clear();
        if !self.cards_visible() {
            self.pane_mut().top = win.first_row(self.list());
        }
        if self.pane().is_home() {
            self.places = shell::places();
            self.capacities.invalidate();
            self.folders.expire();
            self.pictures.clear();
            self.read_names();
        }
        self.load_collections(win, true);
        self.find_labelled(true);
        self.refresh_page_rows(win);
        self.await_page(win);
    }

    pub(super) fn refresh_page_rows(&mut self, win: &Window) {
        // A refresh in another pane must not scroll this pane back to its
        // position when it was first shown.
        for (index, p) in self.tab_mut().panes.iter_mut().enumerate() {
            let id = LIST + index as u16;
            if p.is_page() && !p.view.links.is_empty() && win.tab_stop(id) {
                p.top = win.first_row(id);
            }
        }
        self.fill_pages(win, None);
        if self.pane().is_page() {
            self.layout(win);
        }
    }

    pub(super) fn filter_page(&mut self, win: &Window) {
        let restore = self.pane_mut().take_unfiltered_rows();
        self.pane_mut().top = restore.as_ref().map_or(0, |r| r.offset);
        self.fill_pages(win, Some(self.tab().active));
        if let Some(rows) = restore {
            self.restore_card(win, rows.home_focus);
        }
        self.layout(win);
    }

    pub(super) fn restore_card(&mut self, win: &Window, key: Option<String>) {
        let pane = self.pane_mut();
        pane.select_one(key.and_then(|key| {
            pane.view
                .links
                .iter()
                .position(|row| row.target.focus_key() == key)
        }));
        self.pane().render_table(win, self.list());
    }

    fn fill_pages(&mut self, win: &Window, only: Option<usize>) {
        let single = self.tab().panes.len() == 1;
        let (area, all, newest) = (self.area(win), self.home_cards(), self.newest_rows(win));
        for (index, p) in self.tabs[self.active].panes.iter_mut().enumerate() {
            let Some(page) = p.location.page() else {
                continue;
            };
            if only.is_some_and(|i| index != i) {
                continue;
            }
            let filter = Wanted::new(&p.filter);
            let drives = self
                .places
                .iter()
                .filter(|p| page == CollectionPage::Home && p.0.is_empty())
                .map(|p| Target::Drive(p.3.clone()));
            let links: Vec<Link> = match page {
                CollectionPage::Label(label) => {
                    let found = self.labels.links(label).iter();
                    found.cloned().map(Link::Item).collect()
                }
                _ => {
                    let links = self.saved.links(page).iter();
                    links.filter(|link| has_place(link)).cloned().collect()
                }
            };
            let mut rows: Vec<Row> = links
                .into_iter()
                .map(Target::Link)
                .chain(drives)
                .map(|target| {
                    let name = match &target {
                        Target::Link(link) | Target::Recent(link) => {
                            saved::view::link_name(win, link)
                        }
                        Target::Drive(path) => self.drives.title(win, path),
                    };
                    let kind = match target {
                        Target::Link(_) if page == CollectionPage::Home => {
                            win.tr("Pinned folder", "Закріплено")
                        }
                        Target::Link(ref item) if item.is_directory() => win.tr("Folder", "Папка"),
                        Target::Link(_) | Target::Recent(_) => win.tr("File", "Файл"),
                        Target::Drive(_) => win.tr("Drive", "Диск"),
                    };
                    Row {
                        name,
                        target,
                        kind,
                        change: None,
                    }
                })
                .filter(|row| row.matches(&filter))
                .collect();
            // The grouped view keeps the saved relative order inside each
            // section. The management table always retains the global order.
            if single && p.is_favorites() {
                rows.sort_by_key(|row| !row.folder());
            }
            if single && p.is_home() {
                let drives = rows.iter().filter(|row| row.is_drive()).count();
                let shown = [rows.len() - drives, drives];
                rows.extend(recent::below(&newest, area, all, shown, &filter));
            }
            p.set_page_rows(rows);
            if !self.saved.busy() {
                p.top = p.top.min(p.view.len().saturating_sub(1));
            }
            p.render_table(win, LIST + index as u16);
        }
    }

    /// The chosen file or folder of a page.
    pub(super) fn page_pin(&self) -> Option<&Link> {
        let pane = self.pane();
        match &pane.view.links.get(pane.selected()?)?.target {
            Target::Link(link) | Target::Recent(link) => Some(link),
            Target::Drive(_) => None,
        }
    }

    pub(super) fn page_link(&self) -> Option<&Item> {
        self.page_pin()?.item()
    }

    pub(super) fn open_page_item(&mut self, win: &Window) {
        let p = self.pane();
        let Some(row) = p.selected().and_then(|n| p.view.links.get(n)) else {
            return;
        };
        match row.target.clone() {
            Target::Drive(path) | Target::Link(Link::Standard(_, path)) => {
                self.read(win, path, Move::Open);
            }
            Target::Link(Link::Item(item)) | Target::Recent(Link::Item(item)) => {
                self.open_link(win, item);
            }
            // Only files are recent, and none of them is a folder of Windows.
            Target::Recent(Link::Standard(..)) => {}
        }
    }

    /// What the page waits for or could not do.
    pub(super) fn page_status(&self, win: &Window) -> Option<&'static str> {
        match self.pane().label_page() {
            Some(label) => (!self.labels.known(label))
                .then(|| win.tr("Looking for the files…", "Шукаю файли…")),
            None => self.saved.page_status(win),
        }
    }

    pub(super) fn page_detail(&self, win: &Window) {
        let pane = self.pane();
        let row = pane.selected().and_then(|n| pane.view.links.get(n));
        let path = row
            .map(|v| v.target.path().to_string_lossy())
            .unwrap_or_default();
        let name = row.map_or(pane.page_title(win), |v| v.name.as_str());
        let kind = match row {
            Some(row) => row.kind,
            None if pane.view.links.is_empty() => "",
            None => win.tr("Select a location", "Виберіть місце"),
        };
        for (id, text) in (INFO..TAB).zip([name, kind, path.as_ref(), "", "", ""]) {
            win.text(id, text);
        }
        let mut summary;
        let status = if let Some(message) = self.page_status(win) {
            message
        } else if !pane.message.is_empty() {
            pane.message.as_str()
        } else if !path.is_empty() && self.tab().panes.len() > 1 && self.metadata_visible(win) {
            summary = format!("{}   ·   {}", pane.page_title(win), pane.view.links.len());
            &summary
        } else if !path.is_empty() {
            path.as_ref()
        } else if pane.view.links.is_empty() && !pane.filter.trim().is_empty() {
            win.tr("No matching locations", "Немає відповідних місць")
        } else if pane.view.links.is_empty() {
            // The page says it already.
            ""
        } else if !pane.is_home() {
            let folders = pane.view.links.iter().filter(|row| row.folder()).count();
            let files = pane.view.links.len() - folders;
            let folder = ["folder", "folders"];
            let file = ["file", "files"];
            summary = format!(
                "{folders} {}    ·    {files} {}",
                win.noun(folders as u64, folder, ["папка", "папки", "папок"]),
                win.noun(files as u64, file, ["файл", "файли", "файлів"])
            );
            let missing = pane.label_page().map_or(0, |l| self.labels.missing(l));
            if missing > 0 {
                summary += &format!("    ·    {}  {missing}", win.tr("Not found", "Не знайдено"));
            }
            &summary
        } else if !pane.filter.trim().is_empty() {
            let (shown, all) = (pane.view.links.len(), self.home_total(win));
            summary = format!("{shown} {} {all}", win.tr("of", "з"));
            &summary
        } else {
            // The cards above can be counted at a glance.
            ""
        };
        win.text(STATUS, status);
        win.enable(HOME_ADD, !self.saved.busy() && pane.pending.is_none());
    }
}
