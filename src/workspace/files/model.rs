mod selection;

use super::super::controls::{Rows, Selection};
use super::labels::{self, Label};
use super::search::Depth;
use new_win::files::split::{Divider, Splits};
use new_win::{
    files::{
        Column, Entry, FolderOrigin, FolderPosition, KindFilter, Listing, Location, Move, RowGroup,
        RowPosition, Sort, looks::Look, transfer,
    },
    native::{local, shell::operations::Source},
};
use std::{
    borrow::Cow,
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::SystemTime,
};

pub type Token = Arc<AtomicBool>;
pub fn cancelled(t: &Token) -> bool {
    t.load(Ordering::Relaxed)
}
pub fn cancel(t: &mut Option<Token>) {
    if let Some(old) = t.take() {
        old.store(true, Ordering::Relaxed);
    }
}

pub fn bytes(n: u64, uk: bool) -> String {
    display_bytes(n, false, uk)
}

pub fn lower_bound(n: u64, uk: bool) -> String {
    display_bytes(n, true, uk)
}

fn display_bytes(n: u64, lower_bound: bool, uk: bool) -> String {
    let units = if uk {
        ["Б", "КБ", "МБ", "ГБ", "ТБ", "ПБ", "ЕБ"]
    } else {
        ["B", "KB", "MB", "GB", "TB", "PB", "EB"]
    };
    if n < 1024 {
        return crate::workspace::amount(uk, format!("{n} {}", units[0]));
    }
    let mut scale = 1u64;
    // The binary scale with the unit names that Windows shows for files.
    for unit in &units[1..] {
        scale *= 1024;
        if n / scale < 1024 {
            // A rounded-up value is not a valid lower bound for a partial scan.
            let bias = if lower_bound { 0 } else { scale / 2 };
            let tenths = ((n % scale) * 10 + bias) / scale;
            let whole = n / scale + tenths / 10;
            let text = match tenths % 10 {
                0 => format!("{whole} {unit}"),
                part => format!("{whole}.{part} {unit}"),
            };
            return crate::workspace::amount(uk, text);
        }
    }
    format!("{n} {}", units[0])
}

#[derive(Clone, Copy)]
pub enum Measurement {
    Ready(local::Size, SystemTime),
    /// The folder has changed since.
    Old(local::Size, SystemTime),
    Stopped,
    Busy,
    Unavailable,
}

impl Measurement {
    fn exact(&self) -> Option<u64> {
        match self {
            Self::Ready(size, _) | Self::Old(size, _) => size.exact_bytes(),
            Self::Unavailable | Self::Stopped | Self::Busy => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct GroupSummary {
    pub folders: usize,
    pub known: usize,
    pub bytes: u128,
    pub mixed: bool,
}

thread_local! {
    /// The folders that Windows keeps for this user, with their marks.
    static KNOWN: RefCell<Vec<(PathBuf, &'static str)>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn know(places: &[super::Place]) {
    let known = places.iter().filter_map(|(name, .., path)| {
        let folder = new_win::files::bookmarks::Standard::named(name)?;
        Some((path.clone(), folder.glyph()))
    });
    KNOWN.set(known.collect());
}

/// The mark of a folder, its own when it is a known one.
pub(super) fn folder_mark(folder: &Path) -> (&'static str, u32) {
    let own = KNOWN.with_borrow(|known| known.iter().find(|(path, _)| path == folder).map(|k| k.1));
    (own.unwrap_or("\u{e8b7}"), 0xffae38)
}

/// The names of those that lie in this folder.
fn known_in(folder: &Path) -> Vec<(OsString, &'static str)> {
    KNOWN.with_borrow(|known| {
        let here = known
            .iter()
            .filter(|(path, _)| path.parent() == Some(folder));
        here.filter_map(|(path, glyph)| Some((path.file_name()?.to_owned(), *glyph)))
            .collect()
    })
}

// The original listing is immutable. Each pane has its own measurements
// keyed by source index, independent of sorting, filtering and display names.
#[derive(Clone, Default)]
pub struct Directory {
    pub(super) links: Vec<super::home::Row>,
    multiple: bool,
    entries: Arc<Listing>,
    indices: RefCell<Rc<Vec<usize>>>,
    sizes: RefCell<HashMap<usize, Measurement>>,
    pub(super) thumbnails: RefCell<super::gallery::Cache>,
    scan: Cell<Option<usize>>,
    folder: Cell<&'static str>,
    /// Some file here has a label, so the list has a column for it.
    pub(super) labelled: Cell<bool>,
    /// The folder that was read, also for results from its subfolders.
    origin: FolderOrigin,
    known: Vec<(OsString, &'static str)>,
}

impl Directory {
    pub(super) fn listing(&self) -> &Arc<Listing> {
        &self.entries
    }
    pub(super) fn key(&self, row: usize) -> Option<new_win::files::labels::Key> {
        new_win::files::labels::key_of(self.entry(row)?, self.origin)
    }
    pub(super) fn origin(&self) -> FolderOrigin {
        self.origin
    }
    pub(super) fn label(&self, row: usize) -> Option<Label> {
        labels::of(self.entry(row)?, self.origin)
    }
    pub fn set_folder_label(&self, text: &'static str) {
        self.folder.set(text);
    }
    fn uk(&self) -> bool {
        self.folder.get() == "Папка"
    }
    pub fn entry(&self, row: usize) -> Option<&Entry> {
        self.entries.entries.get(self.index(row)?)
    }
    pub(super) fn index(&self, row: usize) -> Option<usize> {
        self.indices.borrow().get(row).copied()
    }

    /// A usual folder shows its first picture in the gallery. One with a sign
    /// of its own keeps the sign. A sound shows the picture of its album, a
    /// video one of its own, a document its first page.
    pub(super) fn takes_cover(&self, row: usize) -> bool {
        self.entry(row).is_some_and(|e| {
            let same = |known: &(OsString, _)| known.0.eq_ignore_ascii_case(&e.name);
            let path = Path::new(&e.name);
            let inside = || local::media::kind(path).is_some() || local::pdf::supported(path);
            !e.link
                && match e.folder {
                    true => !self.known.iter().any(same),
                    false => inside(),
                }
        })
    }

    // Reordering uses Rc::make_mut, so a weak observer also detects the
    // case where the directory survives but its display indices change.
    pub(super) fn row_order(&self) -> std::rc::Weak<Vec<usize>> {
        Rc::downgrade(&self.indices.borrow())
    }
    pub(super) fn measured(&self, row: usize) -> Option<Measurement> {
        self.sizes.borrow().get(&self.index(row)?).copied()
    }
    fn size_cell(&self, row: usize) -> String {
        let Some(index) = self.index(row) else {
            return String::new();
        };
        if self.scan.get() == Some(index) {
            return "…".into();
        }
        let amount = |size: &local::Size| {
            if size.exact_bytes().is_some() {
                bytes(size.bytes, self.uk())
            } else {
                format!("≥ {}", lower_bound(size.bytes, self.uk()))
            }
        };
        match self.sizes.borrow().get(&index) {
            Some(Measurement::Ready(size, _)) => amount(size),
            Some(Measurement::Old(size, _)) => format!("~ {}", amount(size)),
            Some(Measurement::Unavailable) => "×".into(),
            Some(Measurement::Stopped) => "■".into(),
            Some(Measurement::Busy) => "↻".into(),
            None => "—".into(),
        }
    }
}

/// The name in a list. Like Windows, it never shows the ending of a shortcut.
/// Everything else needs the real name.
pub(super) fn is_sound(entry: &Entry) -> bool {
    !entry.folder && !entry.link && local::media::is_sound(Path::new(&entry.name))
}

pub(super) fn listed_name(entry: &Entry) -> String {
    let name = entry.name.to_string_lossy();
    match name.rsplit_once('.') {
        Some((stem, _)) if entry.extension() == "lnk" => stem.to_owned(),
        _ => name.into_owned(),
    }
}

/// "PNG image" describes a file by its name only, never by its content.
pub(super) fn file_kind(entry: &Entry, uk: bool) -> String {
    // The programs and formats that have a name of their own.
    let own = match entry.extension() {
        "blend" => ("Blender scene", "Сцена Blender"),
        "fig" => ("Figma design", "Макет Figma"),
        "md" => ("Markdown", "Markdown"),
        "csv" => ("CSV file", "Файл CSV"),
        "hdr" => ("HDR image", "Зображення HDR"),
        "ini" | "toml" | "yaml" | "yml" => ("Configuration", "Конфігурація"),
        "lnk" => ("Shortcut", "Ярлик"),
        "url" => ("Web shortcut", "Ярлик сайту"),
        "exe" => ("Program", "Програма"),
        "msi" => ("Installer", "Інсталятор"),
        _ => ("", ""),
    };
    if !own.0.is_empty() {
        return if uk { own.1 } else { own.0 }.into();
    }
    let ext = entry.extension().to_uppercase();
    let (en, name) = match KindFilter::of(entry) {
        KindFilter::Images => ("image", "Зображення"),
        KindFilter::Audio => ("audio", "Аудіо"),
        KindFilter::Video => ("video", "Відео"),
        KindFilter::Archives => ("archive", "Архів"),
        KindFilter::Documents => ("document", "Документ"),
        _ if ext.is_empty() => return if uk { "Файл" } else { "File" }.into(),
        _ => ("file", "Файл"),
    };
    if uk {
        format!("{name} {ext}")
    } else {
        format!("{ext} {en}")
    }
}

pub(super) fn entry_icon(entry: &Entry) -> (&'static str, u32) {
    match KindFilter::of(entry) {
        KindFilter::Folders => ("\u{e8b7}", 0xffae38),
        KindFilter::Images => ("\u{eb9f}", 0x83ccff),
        KindFilter::Audio => ("\u{e8d6}", 0xbdb0ff),
        KindFilter::Video => ("\u{e714}", 0xffca89),
        KindFilter::Archives => ("\u{e7b8}", 0xffca89),
        KindFilter::Documents => match entry.extension() {
            "csv" | "xls" | "xlsx" | "ods" => ("\u{e80a}", 0x6be1bd),
            _ => ("\u{e8a5}", 0xdfdfdf),
        },
        _ => match entry.extension() {
            "exe" | "msi" | "bat" | "cmd" | "lnk" => ("\u{ecaa}", 0x83ccff),
            "rs" | "js" | "ts" | "py" | "c" | "cpp" | "h" | "cs" | "java" | "go" | "html"
            | "css" | "json" | "toml" | "yml" | "yaml" | "xml" | "ini" | "ps1" | "sh" => {
                ("\u{e943}", 0xbdb0ff)
            }
            _ => ("\u{e7c3}", 0xc0c0c0),
        },
    }
}

impl Rows for Directory {
    fn thumbnail(&self, row: usize) -> Option<Rc<crate::surface::Surface>> {
        if self.is_folder(row) {
            return None;
        }
        self.thumbnails.borrow().get(self.index(row)?)
    }
    fn paper(&self, row: usize) -> bool {
        self.entry(row)
            .is_some_and(|e| local::pdf::supported(Path::new(&e.name)))
    }
    fn cover(&self, row: usize) -> Option<Rc<crate::surface::Surface>> {
        if !self.takes_cover(row) {
            return None;
        }
        self.thumbnails.borrow().get(self.index(row)?)
    }
    fn sign(&self, row: usize, tile: bool) -> Option<Rc<crate::surface::Surface>> {
        super::gallery::sign(self.entry(row)?, self.origin, tile)
    }
    fn cut(&self, row: usize) -> bool {
        super::operations::is_cut(|| self.key(row))
    }
    fn dot(&self, row: usize) -> Option<(usize, u32)> {
        Some((4, self.label(row)?.color()))
    }
    fn is_folder(&self, row: usize) -> bool {
        self.entry(row).is_some_and(|e| e.folder)
    }

    fn icon(&self, row: usize) -> Option<(&'static str, u32)> {
        if let Some(link) = self.links.get(row) {
            return Some((link.glyph(), 0xdfdfdf));
        }
        let entry = self.entry(row)?;
        let (glyph, tint) = entry_icon(entry);
        let same =
            |known: &&(OsString, _)| entry.folder && known.0.eq_ignore_ascii_case(&entry.name);
        let known = self.known.iter().find(same);
        Some((known.map_or(glyph, |known| known.1), tint))
    }

    fn multiple(&self) -> bool {
        self.multiple
    }

    fn len(&self) -> usize {
        self.links.len() + self.indices.borrow().len()
    }
    fn value(&self, row: usize, column: usize) -> String {
        if let Some(link) = self.links.get(row) {
            return link.value(column);
        }
        let Some(e) = self.entry(row) else {
            return String::new();
        };
        match column {
            0 => listed_name(e),
            1 => {
                if e.folder {
                    self.folder.get().to_owned()
                } else {
                    file_kind(e, self.uk())
                }
            }
            2 if e.folder => self.size_cell(row),
            2 => e
                .size
                .map(|n| bytes(n, self.uk()))
                .unwrap_or_else(|| "—".into()),
            3 | 5 => if column == 3 { e.modified } else { e.created }
                .and_then(|time| local::short_date(time, self.uk()))
                .unwrap_or_else(|| "—".into()),
            4 => self
                .label(row)
                .map_or_else(String::new, |label| labels::name(label, self.uk()).into()),
            _ => String::new(),
        }
    }
}

// Track edits for this request even if the debounce timer has already fired
// or another pane owns the shared edit controls when the reply arrives.
#[derive(Default)]
pub struct PendingRead {
    token: Token,
    departure: FolderPosition,
    pub reveal: Option<OsString>,
    /// Open the item that is revealed.
    pub open: bool,
    pub checked: bool,
    pub address_edited: bool,
    pub filter_edited: bool,
    /// How another folder is shown.
    pub look: Option<Look>,
}

impl PendingRead {
    pub fn token(&self) -> Token {
        self.token.clone()
    }

    pub fn matches(&self, token: &Token) -> bool {
        Arc::ptr_eq(&self.token, token)
    }
}

#[derive(Clone, Copy, Default)]
enum SizeOrder {
    #[default]
    Current,
    One(usize),
    Several,
}

pub struct Pane {
    pub location: Location,
    // A failed initial checked request has no trusted directory to transfer.
    pub loaded: bool,
    pub unavailable: bool,
    pub(super) initial_checked: Option<(super::reads::Expected, Option<OsString>)>,
    pub draft: Option<String>,
    pub view: Rc<Directory>,
    pub(super) selection: Selection,
    summary: OnceCell<GroupSummary>,
    pub top: usize,
    pub filter: String,
    pub kind: KindFilter,
    pub label: Option<Label>,
    pub(super) depth: Depth,
    /// Contents of files are searched as well as names.
    pub(super) inside: Option<Box<super::inside::Inside>>,
    /// Only files with the same contents are shown.
    pub(super) same: Option<Box<super::same::Same>>,
    pub(super) before_filter: Option<Box<RowPosition>>,
    pub searching: bool,
    pub sort: Sort,
    size_order: SizeOrder,
    pub hidden: bool,
    /// Protected files of Windows are shown too, once hidden ones are.
    pub system: bool,
    pub gallery: bool,
    pub pending: Option<PendingRead>,
    pub message: String,
}

impl Pane {
    pub fn new(path: PathBuf, folder: &'static str) -> Self {
        Self {
            location: Location::new(path),
            loaded: false,
            unavailable: false,
            initial_checked: None,
            draft: None,
            view: Rc::new(Directory {
                folder: folder.into(),
                ..Default::default()
            }),
            selection: Selection::default(),
            summary: OnceCell::new(),
            top: 0,
            filter: String::new(),
            kind: KindFilter::All,
            label: None,
            depth: Depth::Here,
            inside: None,
            same: None,
            before_filter: None,
            searching: false,
            sort: Sort::default(),
            size_order: SizeOrder::Current,
            hidden: false,
            system: false,
            gallery: false,
            pending: None,
            message: String::new(),
        }
    }

    pub fn duplicate(&self) -> Self {
        let view = (*self.view).clone();
        view.scan.set(None);
        view.thumbnails.take();
        let inside = self.inside.as_ref().map(|inside| inside.duplicate());
        let same = self.same.as_ref().map(|same| same.duplicate());
        // Without them the rows would be a part of the folder that nothing tells of.
        let less = matches!(inside, Some(None)) || matches!(same, Some(None));
        let mut pane = Self {
            location: self.location.clone(),
            loaded: self.loaded,
            unavailable: self.unavailable,
            initial_checked: self.initial_checked.clone(),
            draft: None,
            view: Rc::new(view),
            selection: self.selection.clone(),
            summary: self.summary.clone(),
            top: self.top,
            filter: self.filter.clone(),
            kind: self.kind,
            label: self.label,
            depth: self.depth.duplicate(),
            inside: inside.flatten(),
            same: same.flatten(),
            before_filter: self.before_filter.clone(),
            searching: self.searching,
            sort: self.sort,
            size_order: self.size_order,
            hidden: self.hidden,
            system: self.system,
            gallery: self.gallery,
            pending: None,
            message: String::new(),
        };
        if less {
            pane.rebuild();
        }
        pane
    }

    pub fn address(&self) -> Cow<'_, str> {
        match &self.draft {
            Some(text) => Cow::Borrowed(text),
            None => self.location.path.to_string_lossy(),
        }
    }

    pub fn is_page(&self) -> bool {
        self.location.folder().is_none()
    }

    /// A failed F5 may leave a useful snapshot on screen, but its paths
    /// cannot be used for actions until the directory was read again.
    pub(super) fn ready(&self) -> bool {
        self.loaded && !self.unavailable && self.pending.is_none() && !self.depth.waiting()
    }

    pub(super) fn mark_loaded(&mut self) {
        if self.initial_checked.take().is_some() {
            self.location.clear_history();
        }
        self.loaded = true;
        self.unavailable = false;
        self.depth = Depth::Here;
        if self.is_page() {
            self.inside = None;
            self.same = None;
        }
    }

    pub fn set_page_rows(&mut self, rows: Vec<super::home::Row>) {
        let selected = self.selected().and_then(|i| self.view.links.get(i));
        self.select_one(selected.and_then(|old| {
            let same = rows.iter().position(|r| r.target == old.target);
            // A recent file that was saved anew is found by its path.
            let anew = |r: &super::home::Row| {
                r.is_recent() && old.is_recent() && r.target.path() == old.target.path()
            };
            same.or_else(|| rows.iter().position(anew))
        }));
        self.view = Rc::new(Directory {
            links: rows,
            folder: self.view.folder.clone(),
            ..Default::default()
        });
        self.size_order = SizeOrder::Current;
    }

    pub fn begin_read(&mut self) -> Token {
        self.cancel_read();
        let read = PendingRead {
            departure: self.position(),
            ..Default::default()
        };
        let token = read.token.clone();
        self.pending = Some(read);
        token
    }

    pub fn cancel_read(&mut self) {
        if let Some(read) = self.pending.take() {
            read.token.store(true, Ordering::Relaxed);
        }
    }

    pub(super) fn position(&self) -> FolderPosition {
        let subfolders = self.search_position();
        FolderPosition {
            filter: self.filter.clone(),
            kind: self.kind,
            label: self.label,
            before_filter: self.before_filter.clone(),
            rows: if subfolders.is_some() && self.filtered() {
                RowPosition {
                    offset: self.top,
                    ..Default::default()
                }
            } else {
                self.row_position()
            },
            subfolders,
        }
    }

    pub(super) fn filtered(&self) -> bool {
        self.kind != KindFilter::All
            || self.label.is_some()
            || self.same.is_some()
            || !self.filter.trim().is_empty()
    }

    pub(super) fn edit_filter(
        &mut self,
        filter: String,
        kind: KindFilter,
        label: Option<Label>,
        top: usize,
    ) -> bool {
        let was_filtered = self.filtered();
        let changed =
            self.kind != kind || self.label != label || self.filter.trim() != filter.trim();
        self.kind = kind;
        self.label = label;
        self.filter = filter;
        if !was_filtered && self.filtered() {
            self.top = top;
            self.before_filter = Some(Box::new(self.row_position()));
        }
        changed
    }

    pub(super) fn toggle_same(&mut self) {
        let was_filtered = self.filtered();
        self.same = match self.same {
            Some(_) => None,
            None => Some(Box::default()),
        };
        if !was_filtered {
            self.before_filter = Some(Box::new(self.row_position()));
        }
    }

    pub(super) fn take_unfiltered_rows(&mut self) -> Option<Box<RowPosition>> {
        if self.filtered() {
            return None;
        }
        self.before_filter.take()
    }

    pub fn commit(
        &mut self,
        read: PendingRead,
        movement: Move,
        path: PathBuf,
        listing: Listing,
    ) -> bool {
        let same = self.location.folder() == Some(path.as_path());
        let look = read.look.filter(|_| !same || !self.loaded);
        let departure = if same {
            self.position()
        } else {
            read.departure
        };
        let Some(restore) = self
            .location
            .commit_with_position(movement, path, listing, departure)
        else {
            return false;
        };
        if let Some(look) = look {
            (self.sort, self.gallery) = (look.sort, look.gallery);
        }
        self.mark_loaded();
        if movement != Move::Refresh && !read.address_edited {
            self.draft = None;
        }
        self.message.clear();
        if !same {
            // An edit during navigation belongs to the new directory, but
            // its original selection belongs only to the departure visit.
            self.before_filter = None;
            self.inside = None;
            self.same = None;
        }
        if let Some(name) = read.reveal {
            // A saved file can be outside the previous folder's filter. A
            // new edit made while resolving that file always takes priority.
            if movement == Move::Open && !read.filter_edited {
                self.filter.clear();
                self.kind = KindFilter::All;
                self.label = None;
                self.searching = false;
            }
            if !self.filtered() {
                self.before_filter = None;
            }
            // External selection belongs only to this initial read. Never
            // open the item or substitute a similarly named neighbour.
            let entries = &self.location.listing.entries;
            if let Some(entry) = entries.iter().find(|e| e.name == name) {
                self.hidden |= entry.hidden;
                self.system |= entry.system;
            }
            self.rebuild_at(Some(name), None, 0);
            self.top = self.selected().unwrap_or(0);
        } else if !same && read.filter_edited {
            self.rebuild_at(None, None, 0);
        } else {
            self.filter = restore.filter;
            self.kind = restore.kind;
            self.label = restore.label;
            self.before_filter = restore.before_filter;
            if let Some(pos) = restore.subfolders {
                self.depth = Depth::request(Some(pos));
            }
            if !same {
                self.searching = self.draft.is_none() && !self.filter.is_empty();
            }
            self.rebuild_position(restore.rows);
        }
        true
    }

    /// A quiet refresh of the same folder. Measurements and thumbnails of
    /// untouched items survive, unlike after an explicit F5. The size of a
    /// changed folder stays with a mark.
    pub(super) fn replace_listing(&mut self, path: PathBuf, listing: Listing) {
        let old = self.view.clone();
        let message = std::mem::take(&mut self.message);
        if !self.commit(PendingRead::default(), Move::Refresh, path, listing) {
            return;
        }
        self.message = message;
        let listing = self.view.entries.clone();
        let entries = &listing.entries;
        let kept = |i: usize| {
            let before = old.entries.entries.get(i)?;
            around(i, entries.len()).find(|&n| entries[n].unchanged(before))
        };
        // A file that has changed is read again only with F5, or a log that is
        // written all the time would never let the search end.
        if let Some(inside) = &mut self.inside {
            inside.follow(&old.entries, &listing, kept);
            self.found_more();
        }
        if let Some(same) = &mut self.same {
            same.follow(&old.entries, &listing, &self.location.path);
            self.found_more();
        }
        let sizes: HashMap<_, _> = old
            .sizes
            .borrow()
            .iter()
            .filter_map(|(&i, size)| {
                if let Some(same) = kept(i) {
                    return Some((same, *size));
                }
                let (Measurement::Ready(size, time) | Measurement::Old(size, time)) = *size else {
                    return None;
                };
                let before = old.entries.entries.get(i)?;
                let changed = |e: &Entry| e.folder && !e.link && e.same_object(before);
                Some((
                    around(i, entries.len()).find(|&n| changed(&entries[n]))?,
                    Measurement::Old(size, time),
                ))
            })
            .collect();
        // The cover of a changed folder stays until it is read again.
        let covered = |i: usize| {
            let before = old.entries.entries.get(i).filter(|e| e.folder)?;
            around(i, entries.len()).find(|&n| entries[n].same_object(before))
        };
        *self.view.thumbnails.borrow_mut() = old.thumbnails.borrow().carried(kept, covered);
        let resort = self.sort.column == Column::Size && !sizes.is_empty();
        *self.view.sizes.borrow_mut() = sizes;
        if resort {
            self.rebuild_view(None, true);
        }
    }

    pub fn entry(&self) -> Option<&Entry> {
        self.view.entry(self.selected()?)
    }
    pub fn path(&self) -> Option<PathBuf> {
        Some(self.entry()?.path(&self.location.path))
    }
    pub(super) fn listed(&self) -> Option<local::Listed> {
        self.listed_row(self.selected()?)
    }
    pub(super) fn listed_row(&self, row: usize) -> Option<local::Listed> {
        if !self.view.multiple || !Arc::ptr_eq(&self.view.entries, &self.location.listing) {
            return None;
        }
        local::Listed::new(
            &self.location.path,
            &self.location.listing,
            self.view.index(row)?,
        )
    }
    /// What an operation takes from this row.
    pub(super) fn source(&self, row: usize) -> Option<Source> {
        match self.found(self.view.index(row)?) {
            Some(item) => Some(Source::Found(item.clone())),
            None => self.listed_row(row).map(Source::Listed),
        }
    }
    pub fn measurement(&self) -> Option<Measurement> {
        let index = self.view.index(self.selected()?)?;
        self.view.sizes.borrow().get(&index).copied()
    }
    pub fn measuring(&self) -> bool {
        self.view.scan.get().is_some()
    }
    /// The selected folder, not another one on screen.
    pub fn measuring_selected(&self) -> bool {
        let selected = self.selected().and_then(|row| self.view.index(row));
        selected.is_some() && self.view.scan.get() == selected
    }
    pub fn begin_size(&self) {
        self.begin_size_of(self.selected());
    }
    pub(super) fn begin_size_of(&self, row: Option<usize>) {
        self.view.scan.set(row.and_then(|row| self.view.index(row)));
    }
    pub(super) fn is_folder(&self, row: usize) -> bool {
        self.view.entry(row).is_some_and(|e| e.folder && !e.link)
    }
    /// A folder whose size is not known, or not any more.
    pub(super) fn wants_size(&self, row: usize) -> bool {
        self.is_folder(row)
            && self.view.index(row).is_some_and(|index| {
                let sizes = self.view.sizes.borrow();
                matches!(sizes.get(&index), None | Some(Measurement::Old(..)))
            })
    }
    /// The name of the folder that is measured now.
    pub(super) fn scanned(&self) -> Option<OsString> {
        let entry = self.view.entries.entries.get(self.view.scan.get()?)?;
        entry.known_as().cloned()
    }
    /// The folder with this name in the list.
    pub(super) fn folder_row(&self, name: &OsStr) -> Option<usize> {
        (0..self.view.len()).find(|&row| {
            let known = self.view.entry(row).and_then(|e| e.known_as());
            self.is_folder(row) && known.is_some_and(|known| known == name)
        })
    }
    pub fn cancel_size(&self) {
        self.view.scan.set(None);
    }
    pub fn finish_size(&mut self, result: Measurement) {
        let Some(index) = self.view.scan.take() else {
            return;
        };
        let row = self.view.indices.borrow().iter().position(|&i| i == index);
        let Some(row) = row else {
            return;
        };
        self.summary.take();
        let mut sizes = self.view.sizes.borrow_mut();
        let old = sizes.insert(index, result);
        if self.sort.column == Column::Size
            && old.as_ref().and_then(Measurement::exact) != result.exact()
        {
            self.size_order = match self.size_order {
                SizeOrder::Current => SizeOrder::One(row),
                SizeOrder::One(n) if n == row => SizeOrder::One(row),
                _ => SizeOrder::Several,
            };
        }
    }

    pub fn order_pending(&self) -> bool {
        !matches!(self.size_order, SizeOrder::Current)
    }

    pub fn apply_size_order(&mut self, top: usize, page: usize) {
        self.top = top;
        let old = self.selection.focus;
        match std::mem::take(&mut self.size_order) {
            SizeOrder::Current => return,
            SizeOrder::One(row) => {
                let sizes = self.view.sizes.borrow();
                let mut indices = self.view.indices.borrow_mut();
                let next = self.view.entries.reposition(
                    Rc::make_mut(&mut *indices).as_mut_slice(),
                    row,
                    self.sort,
                    |i| sizes.get(&i).and_then(Measurement::exact),
                );
                let remap = |n| moved_index(n, row, next);
                for i in &mut self.selection.rows {
                    *i = remap(*i);
                }
                self.selection.rows.sort_unstable();
                self.selection.focus = self.selection.focus.map(remap);
                self.selection.mark = self.selection.mark.map(remap);
                self.top = moved_index(top, row, next);
            }
            SizeOrder::Several => self.rebuild_view(None, true),
        }
        // Preserve the keyboard selection's height only when it was visible.
        if let (Some(before), Some(after)) = (old, self.selection.focus)
            && (top..top + page).contains(&before)
        {
            self.top = after.saturating_sub(before - top);
        }
    }
    /// Labels have changed. Returns whether the list has other rows now.
    pub(super) fn relabel(&mut self) -> bool {
        self.find_labels();
        if self.is_page() || self.label.is_none() && self.sort.column != Column::Label {
            return false;
        }
        let row = self
            .selection
            .focus
            .filter(|_| self.entry().is_some() || self.grouped());
        self.rebuild_view(None, true);
        // An item that no longer matches gives its place to a neighbour.
        if let Some(row) = row
            && self.selection.rows.is_empty()
            && self.view.len() > 0
        {
            self.select_one(Some(row.min(self.view.len() - 1)));
        }
        true
    }

    /// By all files that the folder shows, whatever the filter leaves of them.
    /// Otherwise the column would come and go with every letter.
    fn find_labels(&self) {
        let view = &self.view;
        let shown = |e: &&Entry| (self.hidden || !e.hidden) && (self.system || !e.system);
        let mut entries = view.entries.entries.iter().filter(shown);
        let some = !labels::used().is_empty();
        let some = some && entries.any(|e| labels::of(e, view.origin).is_some());
        view.labelled.set(some);
    }

    /// Other files can belong to the list now. What is on the screen stays there.
    pub(super) fn found_more(&mut self) {
        self.rebuild_view(None, true);
    }

    pub fn rebuild(&mut self) {
        self.rebuild_view(None, false);
    }

    pub(super) fn rebuild_at(
        &mut self,
        selected: Option<OsString>,
        first: Option<OsString>,
        offset: usize,
    ) {
        self.rebuild_position(RowPosition {
            selected,
            first,
            offset,
            ..Default::default()
        });
    }

    fn rebuild_position(&mut self, pos: RowPosition) {
        self.rebuild_view(Some(pos), false);
    }

    fn rebuild_view(&mut self, restore: Option<RowPosition>, keep_top: bool) {
        let restore = self.take_unfiltered_rows().map(|rows| *rows).or(restore);
        self.size_order = SizeOrder::Current;
        let entries = self.current_listing().clone();
        let same_listing = Arc::ptr_eq(&entries, &self.view.entries);
        let sizes = if same_listing {
            self.view.sizes.take()
        } else {
            HashMap::new()
        };
        let wanted = new_win::files::Wanted::new(&self.filter);
        let inside = self.inside.as_deref().filter(|i| i.about(&entries));
        let holds = |i| inside.is_some_and(|inside| inside.found.contains(&i));
        let shown = |i: usize, e: &Entry| {
            (self.hidden || !e.hidden) && self.kind.matches(e) && (e.is_named(&wanted) || holds(i))
        };
        let size = |i| sizes.get(&i).and_then(Measurement::exact);
        let mut indices = entries.chosen_view(shown, self.sort, size);
        if !self.system {
            indices.retain(|&i| !entries.entries[i].system);
        }
        let origin = self.location.listing.origin;
        let label = |i: usize| labels::of(&entries.entries[i], origin);
        if self.label.is_some() {
            indices.retain(|&i| label(i) == self.label);
        }
        if self.sort.column == Column::Label {
            let last = Label::ALL.len();
            indices.sort_by_cached_key(|&i| {
                let rank = label(i).map(|label| label as usize);
                let place = match (rank, self.sort.descending) {
                    (Some(n), true) => last - n,
                    (Some(n), false) => n,
                    (None, _) => last + 1,
                };
                (!entries.entries[i].folder, place)
            });
        }
        if let Some(same) = &self.same {
            same.arrange(&entries, &mut indices);
        }
        let find = |name: &OsString| {
            indices
                .iter()
                .position(|&i| entries.entries[i].known_as() == Some(name))
        };
        // An index is only a scroll fallback. Never transfer selection to
        // the replacement row when a selected name has disappeared.
        let multiple = !self.is_page();
        let remap = restore.is_none() && multiple && same_listing;
        let pos = restore.unwrap_or_else(|| RowPosition {
            selected: self.entry().and_then(Entry::known_as).cloned(),
            first: if keep_top {
                self.view.entry(self.top).and_then(Entry::known_as).cloned()
            } else {
                None
            },
            offset: if keep_top { self.top } else { 0 },
            ..Default::default()
        });
        let selection = if remap {
            self.remap_selection(&indices)
        } else if multiple && let Some(group) = pos.group {
            selection::restore_group(&indices, &entries, &group, find)
        } else {
            Selection::single(pos.selected.as_ref().and_then(find))
        };
        self.set_selection(selection);
        self.top = if self.is_page() {
            pos.offset
        } else {
            pos.first
                .as_ref()
                .and_then(find)
                .unwrap_or_else(|| pos.offset.min(indices.len().saturating_sub(1)))
        };
        self.view = Rc::new(Directory {
            links: Vec::new(),
            multiple,
            entries,
            indices: Rc::new(indices).into(),
            sizes: sizes.into(),
            thumbnails: if same_listing {
                self.view.thumbnails.take().into()
            } else {
                Default::default()
            },
            scan: if same_listing {
                self.view.scan.clone()
            } else {
                Cell::default()
            },
            folder: self.view.folder.clone(),
            labelled: Cell::default(),
            origin,
            known: if self.depth.active() {
                Vec::new()
            } else {
                known_in(&self.location.path)
            },
        });
        self.find_labels();
    }
}

/// All numbers below `count`, the nearest first. A folder that has changed keeps
/// most of its order, so what was in this place is not far.
fn around(place: usize, count: usize) -> impl Iterator<Item = usize> {
    let place = place.min(count);
    let below = move |step: usize| place.checked_sub(step + 1);
    (0..count)
        .flat_map(move |step| [Some(place + step).filter(|&n| n < count), below(step)])
        .flatten()
}

/// The same permutation applies to a sorted row or a moved tab.
pub(super) fn moved_index(n: usize, before: usize, after: usize) -> usize {
    if n == before {
        after
    } else if (after..before).contains(&n) {
        n + 1
    } else if (before..=after).contains(&n) {
        n - 1
    } else {
        n
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        self.cancel_read();
    }
}

/// Column-major order. A second split divides only the selected column.
pub struct Tab {
    pub panes: Vec<Pane>,
    pub active: usize,
    pub zoomed: bool,
    pub splits: Splits,
    pub(super) left: usize,
}

impl Tab {
    pub fn new(pane: Pane) -> Self {
        Self {
            panes: vec![pane],
            active: 0,
            zoomed: false,
            splits: Splits::default(),
            left: 1,
        }
    }
    pub fn pane(&self) -> &Pane {
        &self.panes[self.active]
    }
    pub fn pane_mut(&mut self) -> &mut Pane {
        &mut self.panes[self.active]
    }

    pub fn snapshot(&self) -> transfer::State {
        transfer::State {
            left: self.left,
            active: self.active,
            zoomed: self.zoomed,
            splits: self.splits,
            panes: self
                .panes
                .iter()
                .map(|p| transfer::Panel {
                    location: p.location.clone(),
                    position: p.position(),
                    draft: p.draft.clone(),
                    searching: p.searching,
                    hidden: p.hidden,
                    system: p.system,
                    gallery: p.gallery,
                    sort: p.sort,
                })
                .collect(),
        }
    }

    /// Only the places of its panes and the way to them. The lists of a tab that
    /// is closed must not stay in memory.
    pub fn bare(self, folder: &'static str) -> Self {
        let bare = |mut pane: Pane| {
            let mut bare = Pane::new(PathBuf::new(), folder);
            bare.location = std::mem::replace(&mut pane.location, Location::home());
            bare.location.listing = Arc::default();
            bare.sort = pane.sort;
            bare.hidden = pane.hidden;
            bare.system = pane.system;
            bare.gallery = pane.gallery;
            bare
        };
        Self {
            panes: self.panes.into_iter().map(bare).collect(),
            ..self
        }
    }

    // Navigation always commits a fresh Arc, even on F5 at the same path.
    pub fn unchanged(&self, state: &transfer::State) -> bool {
        self.active == state.active
            && self.left == state.left
            && self.zoomed == state.zoomed
            && self.splits == state.splits
            && self.panes.len() == state.panes.len()
            && self.panes.iter().zip(&state.panes).all(|(p, saved)| {
                Arc::ptr_eq(&p.location.listing, &saved.location.listing)
                    && p.position() == saved.position
                    && p.draft == saved.draft
                    && p.searching == saved.searching
                    && p.hidden == saved.hidden
                    && p.system == saved.system
                    && p.gallery == saved.gallery
                    && p.sort == saved.sort
            })
    }

    pub fn restore(state: transfer::State, folder: &'static str) -> Self {
        let panes = state
            .panes
            .into_iter()
            .map(|saved| {
                let mut pane = Pane::new(PathBuf::new(), folder);
                pane.location = saved.location;
                pane.loaded = true;
                pane.draft = saved.draft;
                pane.searching = saved.searching;
                pane.hidden = saved.hidden;
                pane.system = saved.system;
                pane.gallery = saved.gallery;
                pane.sort = saved.sort;
                let pos = saved.position;
                pane.filter = pos.filter;
                pane.kind = pos.kind;
                pane.label = pos.label;
                pane.before_filter = pos.before_filter;
                pane.rebuild_position(pos.rows);
                pane
            })
            .collect();
        Self {
            panes,
            left: state.left,
            active: state.active,
            zoomed: state.zoomed,
            splits: state.splits,
        }
    }
    // Storage follows columns. Only a split left column puts the lower
    // left entry before the upper right entry in storage.
    pub fn visual_order(&self) -> &'static [usize] {
        let order = if self.left == 2 {
            &[0, 2, 1, 3]
        } else {
            &[0, 1, 2, 3]
        };
        &order[..self.panes.len()]
    }
    pub fn active_number(&self) -> usize {
        // Both orders are their own inverse.
        self.visual_order()[self.active] + 1
    }
    pub fn can_split(&self) -> bool {
        if self.pane().pending.is_some() || self.pane().depth.waiting() {
            return false;
        }
        if self.active < self.left {
            self.left == 1
        } else {
            self.panes.len() - self.left == 1
        }
    }
    /// The same folders side by side, without the wait to read them.
    pub fn duplicate(&self) -> Self {
        Self {
            panes: self.panes.iter().map(Pane::duplicate).collect(),
            ..*self
        }
    }
    pub fn split(&mut self) {
        if self.can_split() {
            self.insert_after_active(self.pane().duplicate());
        }
    }
    pub fn open_pane(&mut self, pane: Pane) {
        if self.can_split() {
            self.insert_after_active(pane);
            self.active += 1;
        }
    }
    fn insert_after_active(&mut self, new: Pane) {
        if self.panes.len() > 1 && self.active < self.left {
            self.left += 1;
        }
        self.panes.insert(self.active + 1, new);
        self.zoomed = false;
    }
    pub fn close_pane(&mut self) {
        if self.panes.len() <= 1 {
            return;
        }
        if self.active < self.left {
            self.left -= 1;
        }
        self.panes.remove(self.active);
        self.zoomed = false;
        self.active = self.active.min(self.panes.len() - 1);
        if self.left == 0 || self.panes.len() == self.left {
            self.left = 1;
            // A surviving stack becomes two new columns, or one full pane.
            self.splits = Splits::default();
        } else {
            self.splits.retain_visible(self.panes.len(), self.left);
        }
    }
    pub fn has_divider(&self, d: Divider) -> bool {
        d.present(self.panes.len(), self.left)
    }

    pub fn bounds(&self, index: usize, width: i32, height: i32) -> (i32, i32, i32, i32) {
        if self.panes.len() == 1 {
            return (0, 0, width, height);
        }
        let middle = self.splits.position(Divider::Columns, width);
        let right = middle + Divider::Columns.gap();
        let (x, w, row, rows) = if index < self.left {
            (0, middle, index, self.left)
        } else {
            (
                right,
                width - right,
                index - self.left,
                self.panes.len() - self.left,
            )
        };
        if rows == 1 {
            return (x, 0, w, height);
        }
        let d = if index < self.left {
            Divider::Left
        } else {
            Divider::Right
        };
        let top = self.splits.position(d, height);
        if row == 0 {
            (x, 0, w, top)
        } else {
            let y = top + d.gap();
            (x, y, w, height - y)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_folder_that_windows_keeps_has_a_mark_of_its_own() -> std::io::Result<()> {
        use std::fs;
        let root = std::env::temp_dir().join(format!("new_win-known-{}", std::process::id()));
        fs::create_dir_all(root.join("music"))?;
        fs::create_dir_all(root.join("Other").join("Music"))?;
        fs::write(root.join("Downloads"), "a file with the name of a folder")?;
        let place = |name, path| (name, "", "", path);
        know(&[
            place("Music", root.join("Music")),
            place("Downloads", root.join("Downloads")),
        ]);
        let marks = |folder: PathBuf| -> std::io::Result<Vec<_>> {
            let mut p = Pane::new(folder.clone(), "Folder");
            let listing = Listing::read(&folder, || false)?;
            assert!(p.location.commit(Move::Refresh, folder, listing));
            p.rebuild();
            let row = |n| Some((p.view.value(n, 0), p.view.icon(n)?.0));
            Ok((0..p.view.len()).filter_map(row).collect())
        };
        let (here, inside) = (marks(root.clone())?, marks(root.join("Other"))?);
        let of = |name: &str| here.iter().find(|row| row.0 == name).map(|row| row.1);
        assert_eq!(of("music"), Some("\u{e8d6}"));
        assert_eq!(of("Other"), Some("\u{e8b7}"));
        assert_ne!(of("Downloads"), Some("\u{e896}"));
        assert_eq!(inside, [("Music".into(), "\u{e8b7}")]);
        assert_eq!(folder_mark(&root.join("Music")).0, "\u{e8d6}");
        assert_eq!(folder_mark(&root).0, "\u{e8b7}");
        fs::remove_dir_all(root)
    }

    #[test]
    fn deferred_size_updates_follow_selection_and_partial_results_are_not_sorted_as_exact()
    -> std::io::Result<()> {
        use std::fs;
        let root = std::env::temp_dir().join(format!("new_win-order-{}", std::process::id()));
        fs::create_dir(&root)?;
        for name in ["a", "b", "c", "d"] {
            fs::create_dir(root.join(name))?;
        }
        let mut p = Pane::new(root.clone(), "Folder");
        p.sort = Sort {
            column: Column::Size,
            descending: true,
        };
        let listing = Listing::read(&root, || false)?;
        assert!(p.location.commit(Move::Refresh, root.clone(), listing));
        p.rebuild();
        let record = |p: &mut Pane, row, bytes, skipped| {
            p.select_one(Some(row));
            p.begin_size();
            p.finish_size(Measurement::Ready(
                local::Size {
                    bytes,
                    skipped,
                    ..Default::default()
                },
                SystemTime::UNIX_EPOCH,
            ));
        };
        record(&mut p, 1, 3, 0);
        record(&mut p, 2, 2047, 1);
        record(&mut p, 3, 9, 0);
        assert!(p.order_pending());
        assert_eq!(p.view.value(2, 2), "≥ 1.9 KB");
        assert_eq!(p.view.value(3, 0), "d");
        p.select_one(Some(0));
        p.apply_size_order(0, 3);
        assert_eq!(p.path(), Some(root.join("a")));
        assert_eq!(p.selected(), Some(2));
        assert!(!p.order_pending());
        assert_eq!(p.view.value(0, 0), "d");
        assert_eq!(p.view.value(1, 0), "b");
        assert_eq!(p.view.value(3, 0), "c");
        record(&mut p, 0, 8, 1);
        p.select_one(Some(1));
        p.apply_size_order(1, 2);
        assert_eq!(p.selected(), Some(0));
        assert_eq!(p.top, 0);
        assert_eq!(p.view.value(3, 0), "d");
        p.begin_size();
        assert!(!p.duplicate().measuring());
        p.finish_size(Measurement::Unavailable);
        p.apply_size_order(0, 4);
        assert_eq!(p.view.value(1, 2), "×");
        assert_eq!(p.path(), Some(root.join("b")));
        for name in ["a", "b", "c", "d"] {
            fs::remove_dir(root.join(name))?;
        }
        fs::remove_dir(root)
    }

    #[test]
    fn a_shortcut_loses_its_ending_only_on_the_screen() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("new_win-endings-{}", std::process::id()));
        std::fs::create_dir_all(root.join("folder.lnk"))?;
        for name in [
            "Telegram.LNK",
            "a.b.lnk",
            "notes.txt",
            ".lnk",
            "App.lnk",
            "App (2).lnk",
        ] {
            std::fs::write(root.join(name), b"x")?;
        }
        let mut p = Pane::new(root.clone(), "Folder");
        let listing = Listing::read(&root, || false)?;
        assert!(p.location.commit(Move::Refresh, root.clone(), listing));
        p.rebuild();
        let names: Vec<_> = (0..p.view.len()).map(|n| p.view.value(n, 0)).collect();
        // The order is that of the names on the screen.
        assert_eq!(
            names,
            [
                "folder.lnk",
                ".lnk",
                "a.b",
                "App",
                "App (2)",
                "notes.txt",
                "Telegram"
            ]
        );
        // The search still knows the whole name, and so does every command.
        p.edit_filter("m.lnk".into(), KindFilter::All, None, 0);
        p.rebuild();
        assert_eq!(p.view.len(), 1);
        p.select_one(Some(0));
        assert_eq!(p.path(), Some(root.join("Telegram.LNK")));
        drop(p);
        std::fs::remove_dir_all(root)
    }

    #[test]
    fn a_choice_on_the_desktop_never_passes_to_a_file_of_the_same_name() -> std::io::Result<()> {
        use std::fs;
        let base = std::env::temp_dir().join(format!("new_win-twins-{}", std::process::id()));
        let (own, common) = (base.join("own"), base.join("common"));
        for (folder, name) in [
            (&own, "both.lnk"),
            (&common, "both.lnk"),
            (&common, "z.lnk"),
        ] {
            fs::create_dir_all(folder)?;
            fs::write(folder.join(name), b"x")?;
        }
        let read = || Listing::read(&own, || false)?.with_common(&common, || false);
        let mut p = Pane::new(own.clone(), "Folder");
        assert!(p.location.commit(Move::Refresh, own.clone(), read()?));
        p.rebuild();
        let row = |p: &Pane, path: PathBuf| {
            let at = |n: &usize| p.view.entry(*n).unwrap().path(&own) == path;
            (0..p.view.len()).find(at)
        };
        let (mine, twin) = (own.join("both.lnk"), common.join("both.lnk"));
        for (chosen, kept) in [
            (&mine, Some(&mine)),
            (&twin, None),
            (&common.join("z.lnk"), Some(&common.join("z.lnk"))),
        ] {
            p.select_one(row(&p, chosen.clone()));
            assert_eq!(p.path().as_ref(), Some(chosen));
            assert_eq!(p.listed().unwrap().path(), chosen);
            p.replace_listing(own.clone(), read()?);
            assert_eq!(p.path().as_ref(), kept, "{chosen:?}");
        }
        drop(p);
        fs::remove_dir_all(base)
    }

    #[test]
    fn selection_and_scroll_follow_rows_crossed_by_a_move() {
        for before in 0..8 {
            for after in 0..8 {
                let mut order = (0..8).collect::<Vec<_>>();
                let moved = order.remove(before);
                order.insert(after, moved);
                for (new, &old) in order.iter().enumerate() {
                    assert_eq!(moved_index(old, before, after), new);
                }
            }
        }
    }

    #[test]
    fn partial_sizes_never_round_up_or_become_exact() {
        assert_eq!(bytes(1536, true), "1,5\u{a0}КБ");
        for (n, bound) in [(0, "0 B"), (2047, "1.9 KB"), (u64::MAX, "15.9 EB")] {
            assert_eq!(lower_bound(n, false), bound);
        }
        assert_eq!(bytes(2047, false), "2 KB");
        assert_eq!(
            (bytes(5, true), bytes(2047, true)),
            ("5\u{a0}Б".into(), "2\u{a0}КБ".into())
        );
        assert_eq!(bytes(u64::MAX, false), "16 EB");
        let mut size = local::Size::default();
        assert_eq!(size.exact_bytes(), Some(0));
        size.skipped = 1;
        assert_eq!(size.exact_bytes(), None);
        size.skipped = 0;
        size.partial = true;
        assert_eq!(size.exact_bytes(), None);
    }
    #[test]
    fn closing_a_stack_resets_only_its_own_divider() {
        for closing in 0..4 {
            let mut tab = Tab::new(Pane::new("a".into(), "Folder"));
            tab.split();
            tab.split();
            tab.active = 2;
            tab.split();
            tab.splits.resize(Divider::Columns, 1010, 411);
            tab.splits.resize(Divider::Left, 809, 271);
            tab.splits.resize(Divider::Right, 809, 441);
            assert_eq!(tab.bounds(1, 1010, 809), (0, 280, 411, 529));
            assert_eq!(tab.bounds(3, 1010, 809), (421, 450, 589, 359));
            let mut expected = tab.splits;
            tab.active = closing;
            tab.close_pane();
            expected.reset(if closing < 2 {
                Divider::Left
            } else {
                Divider::Right
            });
            assert_eq!(tab.splits, expected);
            tab.active = if closing < 2 { 0 } else { 2 };
            tab.split();
            assert_eq!(tab.splits, expected);
            tab.close_pane();
            tab.close_pane();
            assert_eq!(tab.panes.len(), 2);
            assert_eq!(tab.splits, Splits::default());
        }
    }

    #[test]
    fn four_panes_have_distinct_histories_and_fill_odd_bounds() {
        let mut t = Tab::new(Pane::new("a".into(), "Folder"));
        t.split();
        assert_eq!(t.active, 0);
        t.active = 1;
        t.pane_mut().location.path = "b".into();
        t.split();
        assert_eq!(t.active, 1);
        t.active = 2;
        t.pane_mut().location.path = "c".into();
        assert!(!t.can_split());
        assert_eq!(t.bounds(0, 1001, 503), (0, 0, 495, 503));
        assert_eq!(t.bounds(2, 1001, 503), (505, 256, 496, 247));
        t.active = 0;
        t.split();
        assert_eq!(t.active, 0);
        t.active = 1;
        t.split();
        assert_eq!(t.panes.len(), 4);
        assert_eq!(t.bounds(1, 1001, 503), (0, 256, 495, 247));
        assert_eq!(t.panes[2].location.path, PathBuf::from("b"));
        t.close_pane();
        t.active = 0;
        t.close_pane();
        assert_eq!(t.bounds(1, 1001, 503), (505, 0, 496, 503));
        assert_eq!(t.pane().location.path, PathBuf::from("b"));
        t.close_pane();
        t.close_pane();
        assert_eq!(t.pane().location.path, PathBuf::from("c"));
        assert_eq!(t.panes.len(), 1);
    }
}
