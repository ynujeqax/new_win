//! Ordinary directory reads are shallow. Only an explicit tree search visits
//! subfolders. Navigation and history commit together after a successful read.
#[cfg(windows)]
pub mod bookmarks;
#[cfg(windows)]
pub mod changes;
pub mod columns;
#[cfg(windows)]
pub mod contents;
#[cfg(windows)]
pub(crate) mod directory;
pub mod difference;
pub mod document;
#[cfg(windows)]
pub mod labels;
#[cfg(windows)]
pub mod last;
#[cfg(windows)]
pub mod looks;
pub mod menu;
pub mod sizes;
pub mod split;
#[cfg(windows)]
pub mod transfer;
#[cfg(windows)]
pub mod tree;

use std::{
    cmp::Ordering,
    collections::VecDeque,
    ffi::OsString,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

#[derive(Debug)]
pub struct Entry {
    /// A single file name, or its relative path in an explicit tree search.
    /// The search key always comes from the final component alone.
    pub name: OsString,
    pub folder: bool,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub hidden: bool,
    /// Windows keeps it out of sight even where hidden items are shown, such as
    /// desktop.ini.
    pub system: bool,
    /// Those of the flags of Windows that its properties tell about.
    pub attributes: u32,
    pub link: bool,
    #[cfg(windows)]
    file_id: Option<[u8; 16]>,
    /// The folder it is really in, when that is not the one on screen.
    #[cfg(windows)]
    common: Option<Arc<Common>>,
    /// An item of the folder on screen has the same name.
    twin: bool,
    /// The Windows collation key, letters by language rules and digits by value,
    /// and after it the name in small letters. One piece of memory for both,
    /// because a folder can hold hundreds of thousands of files.
    keys: Box<[u8]>,
    /// Where the name in small letters begins.
    split: u32,
}

/// A folder whose items Windows shows in another one: the desktop that all
/// users share is a part of the desktop of each of them.
#[cfg(windows)]
#[derive(Debug)]
struct Common {
    path: PathBuf,
    origin: FolderOrigin,
}

impl Entry {
    /// Whether the same name stands for another content. Folders are not looked
    /// into. Some drives keep times only to two seconds.
    pub fn differs(&self, other: &Self) -> bool {
        let far = |a: SystemTime, b: SystemTime| {
            let apart = a.duration_since(b).or_else(|_| b.duration_since(a));
            apart.is_ok_and(|apart| apart > Duration::from_secs(2))
        };
        if self.folder || other.folder {
            return self.folder != other.folder;
        }
        self.size != other.size
            || match (self.modified, other.modified) {
                (Some(a), Some(b)) => far(a, b),
                (a, b) => a != b,
            }
    }

    pub fn is_named(&self, wanted: &Wanted) -> bool {
        wanted.is_in(self.key())
    }

    fn order(&self) -> &[u8] {
        &self.keys[..self.split as usize]
    }

    /// The name in small letters, by which Windows tells files apart.
    pub fn key(&self) -> &str {
        // Safety: a whole String was put there when the entry was made.
        unsafe { std::str::from_utf8_unchecked(&self.keys[self.split as usize..]) }
    }

    /// The name, where it is enough to find this item in the list again.
    pub fn known_as(&self) -> Option<&OsString> {
        (!self.twin).then_some(&self.name)
    }

    /// An object that is known only by its name, such as a deleted file.
    #[cfg(windows)]
    pub fn named(name: OsString, folder: bool, size: u64, modified: Option<SystemTime>) -> Self {
        let flags = if folder {
            windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY.0
        } else {
            0
        };
        Self::windows(name, flags, size, modified, None, None)
    }

    fn read(entry: fs::DirEntry) -> io::Result<Self> {
        let name = entry.file_name();
        let meta = entry.metadata()?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            Ok(Self::windows(
                name,
                meta.file_attributes(),
                meta.len(),
                meta.modified().ok(),
                meta.created().ok(),
                None,
            ))
        }
        #[cfg(not(windows))]
        {
            let folder = meta.is_dir();
            let link = meta.is_symlink();
            Ok(Self {
                folder,
                hidden: name.to_string_lossy().starts_with('.'),
                system: false,
                attributes: 0,
                link,
                twin: false,
                keys: name.to_string_lossy().to_lowercase().into_bytes().into(),
                split: 0,
                name,
                size: (!folder && !link).then_some(meta.len()),
                modified: meta.modified().ok(),
                created: meta.created().ok(),
            })
        }
    }

    /// The same object with the same data, possibly from another listing.
    #[cfg(windows)]
    pub fn unchanged(&self, other: &Self) -> bool {
        self.same_object(other) && self.size == other.size && self.modified == other.modified
    }

    /// Which object of the volume it is, if that is known.
    #[cfg(windows)]
    pub fn object(&self) -> Option<[u8; 16]> {
        self.file_id
    }

    /// The same object under the same name. Its contents can have changed.
    #[cfg(windows)]
    pub fn same_object(&self, other: &Self) -> bool {
        self.file_id.is_some() && self.file_id == other.file_id && self.name == other.name
    }

    pub fn extension(&self) -> &str {
        if self.folder {
            return "";
        }
        // The key is a single file name. A leading dot alone does not
        // introduce an extension.
        match self.key().rsplit_once('.') {
            Some((stem, suffix)) if !stem.is_empty() => suffix,
            _ => "",
        }
    }
}

#[derive(Default, Debug)]
pub struct Listing {
    pub entries: Vec<Entry>,
    pub skipped: usize,
    pub origin: FolderOrigin,
    #[cfg(windows)]
    pub changes: Option<changes::Changes>,
    /// The same for the folder whose items are shown here too.
    #[cfg(windows)]
    pub common: Option<changes::Changes>,
}

/// Ordinary navigation can list paths with no local ID (for example UNC).
/// A handoff or a tree search must never bind those results to a later ID.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FolderOrigin {
    /// A synthetic location without any directory data.
    #[default]
    Unread,
    Unverified,
    Local([u8; 24]),
}

#[cfg(windows)]
impl FolderOrigin {
    fn local(id: windows::Win32::Storage::FileSystem::FILE_ID_INFO) -> Self {
        let mut bytes = [0; 24];
        bytes[..8].copy_from_slice(&id.VolumeSerialNumber.to_le_bytes());
        bytes[8..].copy_from_slice(&id.FileId.Identifier);
        Self::Local(bytes)
    }

    pub fn read(path: &Path) -> Self {
        match crate::native::local::identify(path) {
            Ok((_, id, true)) => Self::local(id),
            _ => Self::Unverified,
        }
    }
}

/// Built-in image preview formats, keyed by a lowercase file extension.
pub(crate) enum ImageFormat {
    Png,
    Jpeg,
    Bmp,
    Gif,
    Tiff,
    Icon,
    WebP,
    Svg,
}

impl ImageFormat {
    pub(crate) fn from_extension(extension: &str) -> Option<Self> {
        match extension {
            "png" => Some(Self::Png),
            "jpg" | "jpeg" | "jfif" | "jpe" => Some(Self::Jpeg),
            "bmp" => Some(Self::Bmp),
            "gif" => Some(Self::Gif),
            "tif" | "tiff" => Some(Self::Tiff),
            "ico" => Some(Self::Icon),
            "webp" => Some(Self::WebP),
            "svg" => Some(Self::Svg),
            _ => None,
        }
    }
}

/// Match directory metadata only. A suffix is a display category, never
/// authorization to decode, execute or follow an entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KindFilter {
    #[default]
    All,
    Folders,
    Files,
    Images,
    Documents,
    Audio,
    Video,
    Archives,
}

impl KindFilter {
    /// The narrowest category that describes this entry.
    pub fn of(item: &Entry) -> Self {
        if item.folder {
            return Self::Folders;
        }
        Self::named(item.extension())
    }

    /// The kind of a file with this ending, in small letters.
    pub(crate) fn named(ending: &str) -> Self {
        [
            Self::Images,
            Self::Audio,
            Self::Video,
            Self::Archives,
            Self::Documents,
        ]
        .into_iter()
        .find(|kind| kind.names(ending))
        .unwrap_or(Self::Files)
    }

    // Stable order in tab frames and in the menu.
    pub const OPTIONS: [Self; 8] = [
        Self::All,
        Self::Folders,
        Self::Files,
        Self::Images,
        Self::Documents,
        Self::Audio,
        Self::Video,
        Self::Archives,
    ];

    pub fn matches(self, item: &Entry) -> bool {
        match self {
            Self::All => true,
            Self::Folders => item.folder,
            Self::Files => !item.folder,
            _ => self.names(item.extension()),
        }
    }

    /// Whether files with this ending are of this kind.
    fn names(self, ending: &str) -> bool {
        match self {
            Self::All | Self::Folders | Self::Files => false,
            Self::Images => {
                ImageFormat::from_extension(ending).is_some()
                    || matches!(ending, "heic" | "heif" | "avif" | "jxl")
            }
            Self::Documents => matches!(
                ending,
                "pdf"
                    | "txt"
                    | "md"
                    | "rtf"
                    | "doc"
                    | "docx"
                    | "xls"
                    | "xlsx"
                    | "ppt"
                    | "pptx"
                    | "odt"
                    | "ods"
                    | "odp"
                    | "csv"
            ),
            Self::Audio => matches!(
                ending,
                "mp3" | "wav" | "flac" | "ogg" | "aac" | "m4a" | "opus" | "wma"
            ),
            Self::Video => matches!(
                ending,
                "mp4" | "mkv" | "webm" | "avi" | "mov" | "wmv" | "m4v" | "mpeg" | "mpg"
            ),
            Self::Archives => matches!(
                ending,
                "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2" | "tgz" | "zst"
            ),
        }
    }
}

/// What is typed to find a name. Every word of it is somewhere in the name, in
/// any order. A word with * or ? describes the whole name, as in "*.txt".
pub struct Wanted(Vec<String>);

impl Wanted {
    pub fn new(text: &str) -> Self {
        let words = text.split_whitespace();
        Self(words.map(str::to_lowercase).collect())
    }

    /// For a search inside files: "*.rs main" is "main" in files with this
    /// ending, and "*.rs" alone has no words to look for. Any other star can be
    /// a part of the words, as in "int *p".
    pub fn inside(text: &str) -> (Self, String) {
        let ending = |word: &&str| word.starts_with("*.");
        let (endings, words): (Vec<_>, Vec<_>) = text.split_whitespace().partition(ending);
        if endings.is_empty() {
            return (Self(Vec::new()), text.trim().to_owned());
        }
        (Self::new(&endings.join(" ")), words.join(" "))
    }

    /// `name` is in small letters already.
    pub fn is_in(&self, name: &str) -> bool {
        self.0.iter().all(|word| match word.contains(['*', '?']) {
            true => like(name, word),
            false => name.contains(word.as_str()),
        })
    }
}

fn like(name: &str, pattern: &str) -> bool {
    let (mut name, mut pattern) = (name.chars(), pattern.chars());
    // After the last star, and the place in the name where it may end.
    let mut star = None;
    loop {
        match pattern.next() {
            Some('*') => {
                star = Some((pattern.clone(), name.clone()));
                continue;
            }
            Some(wanted) => {
                if name.next().is_some_and(|c| wanted == '?' || c == wanted) {
                    continue;
                }
            }
            None if name.as_str().is_empty() => return true,
            None => {}
        }
        // The star takes one more letter.
        let Some((after, end)) = &mut star else {
            return false;
        };
        if end.next().is_none() {
            return false;
        }
        (pattern, name) = (after.clone(), end.clone());
    }
}

/// Random presses of a test stay in the folder that the test gave.
#[cfg(feature = "test-profile")]
fn outside(root: &Path, path: &Path) -> bool {
    // The real names, so that neither `..` nor a link leads out.
    !matches!((fs::canonicalize(root), fs::canonicalize(path)), (Ok(root), Ok(path)) if path.starts_with(&root))
}

impl Listing {
    pub fn read(path: &Path, cancelled: impl Fn() -> bool) -> io::Result<Self> {
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        #[cfg(feature = "test-profile")]
        if let Some(root) = std::env::var_os("NEW_WIN_TEST_ROOT") {
            use std::io::Write;
            let out = outside(root.as_ref(), path);
            let list = std::env::current_exe()?
                .with_file_name("test-profile")
                .join("folders.txt");
            let word = if out { "refused" } else { "read" };
            let mut list = fs::File::options().append(true).create(true).open(list)?;
            writeln!(list, "{word} {}", path.display())?;
            if out {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
        Self {
            #[cfg(windows)]
            origin: FolderOrigin::read(path),
            ..Self::default()
        }
        .read_entries(path, cancelled)
    }

    fn read_entries(mut self, path: &Path, cancelled: impl Fn() -> bool) -> io::Result<Self> {
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        #[cfg(windows)]
        {
            // Start before reading, so no change can slip in between.
            self.changes = changes::Changes::watch(path);
        }
        #[cfg(windows)]
        let batch = directory::read(path, self.origin, &cancelled)?;
        #[cfg(not(windows))]
        let batch: Option<Vec<Entry>> = None;
        if let Some(rows) = batch {
            self.entries = rows;
        } else {
            for item in fs::read_dir(path)? {
                if cancelled() {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                #[cfg(windows)]
                let entry = item.and_then(|e| directory::fallback(e, self.origin));
                #[cfg(not(windows))]
                let entry = item.and_then(Entry::read);
                match entry {
                    Ok(e) => self.entries.push(e),
                    Err(_) => self.skipped += 1,
                }
            }
        }
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        #[cfg(windows)]
        if matches!(self.origin, FolderOrigin::Local(_)) && self.origin != FolderOrigin::read(path)
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        #[cfg(windows)]
        if let Some(common) = crate::native::shell::shown_with(path) {
            self = self.with_common(&common, cancelled)?;
        }
        Ok(self)
    }

    /// Add the items of another folder. It may be missing or closed to this
    /// user: the folder itself is shown all the same.
    #[cfg(windows)]
    pub fn with_common(mut self, path: &Path, cancelled: impl Fn() -> bool) -> io::Result<Self> {
        let found = Self {
            origin: FolderOrigin::read(path),
            ..Self::default()
        }
        .read_entries(path, cancelled);
        match found {
            Ok(found) => {
                self.skipped += found.skipped;
                self.common = found.changes;
                let place = Arc::new(Common {
                    path: path.to_owned(),
                    origin: found.origin,
                });
                self.add_common(&place, found.entries);
                Ok(self)
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Err(e),
            Err(_) => Ok(self),
        }
    }

    #[cfg(windows)]
    fn add_common(&mut self, place: &Arc<Common>, entries: Vec<Entry>) {
        let own: std::collections::HashSet<_> =
            self.entries.iter().map(|e| e.key().to_owned()).collect();
        self.entries.extend(entries.into_iter().map(|e| Entry {
            twin: own.contains(e.key()),
            common: Some(place.clone()),
            ..e
        }));
    }

    /// Something in the folder changed after this listing began.
    #[cfg(windows)]
    pub fn changed(&self) -> bool {
        let watches = [&self.changes, &self.common];
        watches.into_iter().flatten().any(|c| c.seen())
    }

    /// Stay instead of a later listing if that one found nothing new.
    #[cfg(windows)]
    pub fn renew(&self, later: &Self) -> bool {
        let (Some(changes), Some(next)) = (&self.changes, &later.changes) else {
            return false;
        };
        if self.common.is_some() != later.common.is_some() || !self.same(later) {
            return false;
        }
        changes.renew(next);
        if let (Some(common), Some(next)) = (&self.common, &later.common) {
            common.renew(next);
        }
        true
    }

    /// Another reading of the folder found nothing new.
    #[cfg(windows)]
    pub fn same(&self, other: &Self) -> bool {
        let flags = |e: &Entry| (e.folder, e.hidden, e.system, e.link, e.attributes);
        let shown = |e: &Entry| (flags(e), e.size, e.modified, e.created);
        self.origin == other.origin
            && self.skipped == other.skipped
            && self.entries.len() == other.entries.len()
            && self
                .entries
                .iter()
                .zip(&other.entries)
                .all(|(a, b)| a.name == b.name && a.file_id == b.file_id && shown(a) == shown(b))
    }

    pub fn view(&self, filter: &str, show_hidden: bool, sort: Sort) -> Vec<usize> {
        self.view_with_sizes(filter, show_hidden, sort, |_| None)
    }

    /// Folder measurements are scoped to indices in this listing only.
    pub fn view_with_sizes(
        &self,
        filter: &str,
        show_hidden: bool,
        sort: Sort,
        folder_size: impl Fn(usize) -> Option<u64>,
    ) -> Vec<usize> {
        self.filtered_view(filter, KindFilter::All, show_hidden, sort, folder_size)
    }

    pub fn filtered_view(
        &self,
        filter: &str,
        kind: KindFilter,
        show_hidden: bool,
        sort: Sort,
        folder_size: impl Fn(usize) -> Option<u64>,
    ) -> Vec<usize> {
        let wanted = Wanted::new(filter);
        let shown = |_, item: &Entry| {
            (show_hidden || !item.hidden) && item.is_named(&wanted) && kind.matches(item)
        };
        self.chosen_view(shown, sort, folder_size)
    }

    /// The numbers of those entries that `shown` takes, in the order of `sort`.
    pub fn chosen_view(
        &self,
        shown: impl Fn(usize, &Entry) -> bool,
        sort: Sort,
        folder_size: impl Fn(usize) -> Option<u64>,
    ) -> Vec<usize> {
        let entries = self.entries.iter().enumerate();
        let mut out: Vec<_> = entries
            .filter(|(i, item)| shown(*i, item))
            .map(|(i, _)| i)
            .collect();
        out.sort_unstable_by(|&i, &j| self.compare(i, j, sort, &folder_size));
        // It stays for as long as the folder is on show.
        out.shrink_to_fit();
        out
    }

    /// Only one key has changed. Locate its new position by binary search,
    /// shifting the intervening indices once without sorting the list again.
    pub fn reposition(
        &self,
        rows: &mut [usize],
        row: usize,
        sort: Sort,
        folder_size: impl Fn(usize) -> Option<u64>,
    ) -> usize {
        let Some(&item) = rows.get(row) else {
            return row;
        };
        let before = |&i: &usize| self.compare(i, item, sort, &folder_size).is_lt();
        let pos = rows[..row].partition_point(before);
        if pos < row {
            rows[pos..=row].rotate_right(1);
            pos
        } else {
            let pos = row + rows[row + 1..].partition_point(before);
            rows[row..=pos].rotate_left(1);
            pos
        }
    }

    fn compare(
        &self,
        i: usize,
        j: usize,
        sort: Sort,
        folder_size: &impl Fn(usize) -> Option<u64>,
    ) -> Ordering {
        let (a, b) = (&self.entries[i], &self.entries[j]);
        b.folder
            .cmp(&a.folder)
            .then_with(|| sort.compare(a, b, || (folder_size(i), folder_size(j))))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Column {
    #[default]
    Name,
    Kind,
    Size,
    Modified,
    Created,
    /// Labels are not a part of a listing. Its owner puts them in order.
    Label,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sort {
    pub column: Column,
    pub descending: bool,
}

impl Sort {
    fn direction(self, order: Ordering) -> Ordering {
        if self.descending {
            order.reverse()
        } else {
            order
        }
    }

    fn known_first<T: Ord>(self, a: Option<T>, b: Option<T>) -> Ordering {
        match (a, b) {
            (Some(a), Some(b)) => self.direction(a.cmp(&b)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        }
    }

    fn compare(
        self,
        a: &Entry,
        b: &Entry,
        folder_sizes: impl FnOnce() -> (Option<u64>, Option<u64>),
    ) -> Ordering {
        let by_name = || {
            a.order()
                .cmp(b.order())
                .then_with(|| a.key().cmp(b.key()))
                .then_with(|| a.name.cmp(&b.name))
        };
        match self.column {
            Column::Name => return self.direction(by_name()),
            Column::Kind => self.known_first(
                Some(a.extension()).filter(|s| !s.is_empty()),
                Some(b.extension()).filter(|s| !s.is_empty()),
            ),
            Column::Size if a.folder => {
                let (left, right) = folder_sizes();
                self.known_first(left, right)
            }
            Column::Size => self.known_first(a.size, b.size),
            Column::Modified => self.known_first(a.modified, b.modified),
            Column::Created => self.known_first(a.created, b.created),
            Column::Label => Ordering::Equal,
        }
        .then_with(by_name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Open,
    Back,
    Forward,
    Refresh,
}

/// A history entry retains names and scroll position, never a stale directory listing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderPosition {
    pub filter: String,
    pub kind: KindFilter,
    #[cfg(windows)]
    pub label: Option<labels::Label>,
    pub before_filter: Option<Box<RowPosition>>,
    pub rows: RowPosition,
    /// Local navigation may repeat a user-initiated scan. Tab messages
    /// never carry this permission or any of the nested paths.
    #[cfg(windows)]
    pub subfolders: Option<Box<tree::Position>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowPosition {
    /// Exactly one selected row. Never an arbitrary member of a group.
    pub selected: Option<OsString>,
    pub group: Option<Arc<RowGroup>>,
    pub first: Option<OsString>,
    pub offset: usize,
    /// In-memory focus key for collection pages. Never used as a path or sent to a peer.
    pub home_focus: Option<String>,
}

/// A group belongs to a single directory visit. Shift and keyboard focus
/// may point at unselected rows after Ctrl+click or Ctrl+arrow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowGroup {
    pub names: Vec<OsString>,
    pub focus: Option<OsString>,
    pub mark: Option<OsString>,
}

impl RowGroup {
    fn storage(&self) -> usize {
        size_of::<Self>()
            + self.names.capacity() * size_of::<OsString>()
            + self
                .names
                .iter()
                .chain(&self.focus)
                .chain(&self.mark)
                .map(OsString::capacity)
                .sum::<usize>()
    }
}

/// Collection pages have no filesystem path. History must distinguish them
/// even when neither page has any visible rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Favorites,
    /// Everything with one label, wherever it is.
    Label(labels::Label),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Destination {
    Folder(PathBuf),
    Page(Page),
}

impl Destination {
    fn folder(&self) -> Option<&Path> {
        match self {
            Self::Folder(path) => Some(path),
            Self::Page(_) => None,
        }
    }

    fn page(&self) -> Option<Page> {
        match self {
            Self::Folder(_) => None,
            Self::Page(page) => Some(*page),
        }
    }
}

#[derive(Debug, Clone)]
struct Visit {
    target: Destination,
    position: FolderPosition,
    origin: FolderOrigin,
}

impl FolderPosition {
    fn restored(mut self, from: FolderOrigin, to: FolderOrigin) -> Self {
        // A replacement folder may share the address and even all row names.
        // Keep the visible query, never reselect or recurse on its behalf.
        // A legacy visit has no ID (Unread). It cannot establish that the
        // folder now at this address still owns the earlier selection.
        if from != to {
            self.rows = RowPosition::default();
            self.before_filter = None;
            #[cfg(windows)]
            {
                self.subfolders = None;
            }
        }
        self
    }
}

#[derive(Debug, Clone)]
pub struct Location {
    /// Current path for folder views. Use folder() for general navigation.
    pub path: PathBuf,
    page: Option<Page>,
    pub listing: Arc<Listing>,
    back: VecDeque<Visit>,
    forward: Vec<Visit>,
}

const HISTORY_LIMIT: usize = 128;
// Do not keep 128 copies of a Ctrl+A in a very large directory. Expiring a
// group's names never substitutes indices or removes the navigation entry.
const GROUP_HISTORY_BYTES: usize = 8 * 1024 * 1024;

impl Location {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            page: None,
            listing: Arc::default(),
            back: VecDeque::new(),
            forward: Vec::new(),
        }
    }

    pub fn home() -> Self {
        Self::for_page(Page::Home)
    }

    fn for_page(page: Page) -> Self {
        Self {
            page: Some(page),
            ..Self::new(PathBuf::new())
        }
    }

    pub fn folder(&self) -> Option<&Path> {
        self.page.is_none().then_some(self.path.as_path())
    }

    pub fn page(&self) -> Option<Page> {
        self.page
    }

    /// An unverified initial location is a placeholder, not a visit.
    pub fn clear_history(&mut self) {
        self.back.clear();
        self.forward.clear();
    }

    pub fn leads_home(&self, movement: Move) -> bool {
        self.next_page(movement) == Some(Page::Home)
    }

    pub fn next_page(&self, movement: Move) -> Option<Page> {
        let visit = match movement {
            Move::Back => self.back.back()?,
            Move::Forward => self.forward.last()?,
            _ => return None,
        };
        visit.target.page()
    }

    /// Whether there is somewhere to go back, or forward if false.
    pub fn leads(&self, back: bool) -> bool {
        !match back {
            true => self.back.is_empty(),
            false => self.forward.is_empty(),
        }
    }

    pub fn back(&self) -> Option<&Path> {
        self.back.back()?.target.folder()
    }
    pub fn forward(&self) -> Option<&Path> {
        self.forward.last()?.target.folder()
    }

    pub fn commit(&mut self, movement: Move, path: PathBuf, entries: Listing) -> bool {
        self.commit_with_position(movement, path, entries, FolderPosition::default())
            .is_some()
    }

    /// Validate the destination before changing either stack. A rejected
    /// reply cannot consume the next visit, even when paths occur repeatedly.
    pub fn commit_with_position(
        &mut self,
        movement: Move,
        path: PathBuf,
        entries: Listing,
        position: FolderPosition,
    ) -> Option<FolderPosition> {
        self.commit_target(movement, Destination::Folder(path), entries, position)
    }

    pub fn visit_home(
        &mut self,
        movement: Move,
        position: FolderPosition,
    ) -> Option<FolderPosition> {
        self.visit_page(movement, Page::Home, position)
    }

    pub fn visit_page(
        &mut self,
        movement: Move,
        page: Page,
        position: FolderPosition,
    ) -> Option<FolderPosition> {
        self.commit_target(
            movement,
            Destination::Page(page),
            Listing::default(),
            position,
        )
    }

    fn commit_target(
        &mut self,
        movement: Move,
        target: Destination,
        entries: Listing,
        position: FolderPosition,
    ) -> Option<FolderPosition> {
        let visit = match movement {
            Move::Refresh | Move::Open
                if target.page() == self.page && target.folder() == self.folder() =>
            {
                let restored = position.restored(self.listing.origin, entries.origin);
                self.listing = Arc::new(entries);
                return Some(restored);
            }
            Move::Back if self.back.back()?.target == target => self.back.pop_back(),
            Move::Forward if self.forward.last()?.target == target => self.forward.pop(),
            Move::Open => {
                self.forward.clear();
                None
            }
            _ => return None,
        };
        let restore = visit.map_or_else(FolderPosition::default, |v| {
            v.position.restored(v.origin, entries.origin)
        });
        let previous = Visit {
            target: match self.page {
                Some(page) => Destination::Page(page),
                None => Destination::Folder(std::mem::take(&mut self.path)),
            },
            position,
            origin: self.listing.origin,
        };
        self.page = target.page();
        self.path = match target {
            Destination::Folder(path) => path,
            Destination::Page(_) => PathBuf::new(),
        };
        if movement == Move::Back {
            self.forward.push(previous);
        } else {
            self.back.push_back(previous);
            if self.back.len() > HISTORY_LIMIT {
                self.back.pop_front();
            }
        }
        self.trim_group_history(movement);
        self.listing = Arc::new(entries);
        Some(restore)
    }

    fn trim_group_history(&mut self, movement: Move) {
        let mut budget = GROUP_HISTORY_BYTES;
        let mut retain = |v: &mut Visit| {
            let pos = &mut v.position;
            for rows in std::iter::once(&mut pos.rows).chain(pos.before_filter.as_deref_mut()) {
                if let Some(group) = &rows.group {
                    if let Some(left) = budget.checked_sub(group.storage()) {
                        budget = left;
                    } else {
                        rows.group = None;
                    }
                }
            }
        };
        let back = self.back.iter_mut().rev();
        let forward = self.forward.iter_mut().rev();
        if movement == Move::Back {
            forward.chain(back).for_each(&mut retain);
        } else {
            back.chain(forward).for_each(&mut retain);
        }
    }
}

/// Older Ukrainian text files carry no mark of their encoding. Latin letters
/// and digits read the same in every Windows code page.
#[cfg(windows)]
fn legacy_text(bytes: &[u8], page: u32) -> io::Result<String> {
    use windows::Win32::Globalization::{MB_ERR_INVALID_CHARS, MultiByteToWideChar};
    let mut wide = vec![0; bytes.len()];
    let len = unsafe { MultiByteToWideChar(page, MB_ERR_INVALID_CHARS, bytes, Some(&mut wide)) };
    if len <= 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    String::from_utf16(&wide[..len as usize]).map_err(|_| io::ErrorKind::InvalidData.into())
}

#[cfg(not(windows))]
fn legacy_text(_: &[u8], _: u32) -> io::Result<String> {
    Err(io::ErrorKind::InvalidData.into())
}

/// Logs often keep colour codes meant for a terminal. Show the words alone.
fn without_terminal_codes(text: String) -> String {
    if !text.contains('\x1b') {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                chars.find(|c| ('@'..='~').contains(c));
            }
            Some(']') => {
                let mut last = ' ';
                chars.find(|&c| {
                    let end = c == '\x07' || (last == '\x1b' && c == '\\');
                    last = c;
                    end
                });
            }
            _ => {}
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Mark,
    Utf16Little,
    Utf16Big,
    /// A code page of Windows.
    Page(u32),
}

impl Encoding {
    /// Offered when nothing in the file tells its encoding. The first one is
    /// tried without asking.
    pub const GUESSES: [Self; 5] = [
        Self::Page(1251),
        Self::Page(21866),
        Self::Page(866),
        Self::Page(1250),
        Self::Page(1252),
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Mark => "UTF-8 BOM",
            Self::Utf16Little => "UTF-16 LE",
            Self::Utf16Big => "UTF-16 BE",
            Self::Page(21866) => "KOI8-U",
            Self::Page(866) => "CP866",
            Self::Page(1250) => "Windows-1250",
            Self::Page(1252) => "Windows-1252",
            Self::Page(_) => "Windows-1251",
        }
    }

    /// Bytes that were a guess, read in the encoding a person has chosen.
    /// What it has no letter for becomes a visible sign.
    pub fn read(self, bytes: &[u8]) -> io::Result<String> {
        let Self::Page(page) = self else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let text = without_terminal_codes(legacy_text(bytes, page)?);
        Ok(text.replace(unprintable, "\u{fffd}"))
    }
}

fn unprintable(c: char) -> bool {
    c.is_control() && !matches!(c, '\n' | '\t' | '\r' | '\x0c')
}

/// The most bytes of a text that a preview has.
pub const PREVIEW: usize = 64 * 1024;

/// The beginning of a text file or of a document.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub text: String,
    /// None for the words of a document.
    pub encoding: Option<Encoding>,
    /// The file goes on.
    pub more: bool,
    /// The bytes, only when the encoding is a guess.
    pub guessed: Option<Vec<u8>>,
}

/// The kind of the error alone does not tell it from a file that has changed.
#[derive(Debug)]
pub struct NotText;

impl std::fmt::Display for NotText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not a text")
    }
}
impl std::error::Error for NotText {}

/// Decode only a bounded prefix. Do not load an external viewer or execute file content.
pub fn text_preview(reader: impl Read) -> io::Result<Text> {
    text_part(reader, PREVIEW)
}

/// The same with no more than so many bytes, an even number.
pub fn text_part(reader: impl Read, most: usize) -> io::Result<Text> {
    let mut bytes = Vec::new();
    reader.take(most as u64 + 1).read_to_end(&mut bytes)?;
    let more = bytes.len() > most;
    bytes.truncate(most);
    let foreign = || io::Error::new(io::ErrorKind::InvalidData, NotText);
    let mut guessed = None;
    let (text, encoding) = if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let little = bytes[0] == 0xff;
        if bytes.len() % 2 != 0 {
            return Err(foreign());
        }
        let words = bytes[2..].as_chunks::<2>().0.iter().map(|v| {
            if little {
                u16::from_le_bytes([v[0], v[1]])
            } else {
                u16::from_be_bytes([v[0], v[1]])
            }
        });
        let mut words: Vec<_> = words.collect();
        if more && matches!(words.last(), Some(0xd800..=0xdbff)) {
            words.pop();
        }
        let text = String::from_utf16(&words).map_err(|_| foreign())?;
        let encoding = if little {
            Encoding::Utf16Little
        } else {
            Encoding::Utf16Big
        };
        (text, encoding)
    } else {
        let marked = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]);
        let slice = marked.unwrap_or(&bytes);
        let encoding = if marked.is_some() {
            Encoding::Utf8Mark
        } else {
            Encoding::Utf8
        };
        match std::str::from_utf8(slice) {
            Ok(s) => (s.to_owned(), encoding),
            Err(e) if more && e.error_len().is_none() => {
                let whole = String::from_utf8_lossy(&slice[..e.valid_up_to()]);
                (whole.into_owned(), encoding)
            }
            Err(_) => {
                let text = legacy_text(slice, 1251).map_err(|_| foreign())?;
                guessed = Some(slice.to_vec());
                (text, Encoding::GUESSES[0])
            }
        }
    };
    let text = without_terminal_codes(text);
    if text.contains(unprintable) {
        return Err(foreign());
    }
    Ok(Text {
        text,
        encoding: Some(encoding),
        more,
        guessed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_found_by_its_words_and_by_a_pattern() {
        let found = |text: &str, name: &str| Wanted::new(text).is_in(name);
        for text in [
            "",
            " ",
            "звіт",
            "2026 ЗВІТ",
            "річний звіт",
            "*.txt",
            "зв*",
            "*2026*",
            "*",
            "**",
            "звіт *.TXT",
            "?віт*.t?t",
            "*т*t",
        ] {
            assert!(found(text, "звіт річний 2026.txt"), "{text}");
        }
        for text in ["звіти", "звіт 2025", "*.tx", "віт*", "?", "txt*", "*.txt?"] {
            assert!(!found(text, "звіт річний 2026.txt"), "{text}");
        }
        assert!(found("a*b*c", "aXbXbYc") && !found("a*b*c", "acb"));
        for (text, words, ending) in [
            (" річний  звіт ", "річний  звіт", false),
            ("звіт *.TXT", "звіт", true),
            ("*.txt", "", true),
            ("int *p", "int *p", false),
        ] {
            let (files, rest) = Wanted::inside(text);
            assert_eq!((&*rest, !files.is_in("a.rs")), (words, ending));
            assert!(files.is_in("a.txt"));
        }
    }

    #[test]
    fn updating_one_folder_matches_a_full_sort_in_both_directions() {
        let listing = Listing {
            entries: (0..45)
                .map(|n| Entry {
                    name: format!("item-{n:02}").into(),
                    folder: n % 5 != 0,
                    size: (n % 5 == 0).then_some(n),
                    modified: None,
                    created: None,
                    hidden: false,
                    system: false,
                    attributes: 0,
                    link: false,
                    #[cfg(windows)]
                    file_id: None,
                    #[cfg(windows)]
                    common: None,
                    twin: false,
                    keys: format!("item-{n:02}").into_bytes().into(),
                    split: 0,
                })
                .collect(),
            ..Default::default()
        };
        for descending in [true, false] {
            let sort = Sort {
                column: Column::Size,
                descending,
            };
            let mut rows = listing.view("", false, sort);
            let mut sizes = [None; 45];
            for step in 0..180 {
                let index = step * 17 % 45;
                if !listing.entries[index].folder {
                    continue;
                }
                sizes[index] = (step % 4 != 1).then_some((step % 7) as u64);
                let old = rows.iter().position(|&i| i == index).unwrap();
                let new = listing.reposition(&mut rows, old, sort, |i| sizes[i]);
                assert_eq!(rows[new], index);
                assert_eq!(rows, listing.view_with_sizes("", false, sort, |i| sizes[i]));
            }
        }
    }

    #[test]
    fn file_name_suffix_agrees_with_path_for_dotfiles_and_unicode() {
        for name in [
            "README",
            ".gitignore",
            "..ENV",
            ".env.LOCAL",
            "report.",
            "a..b",
            "світ.ЗВІТ",
            "файл.🧭",
            "backup.tar.gz",
            "звіт．txt",
            "x.İ",
            "x.ß",
        ] {
            let mut entry = Entry {
                name: name.into(),
                folder: false,
                size: None,
                modified: None,
                created: None,
                hidden: false,
                system: false,
                attributes: 0,
                link: false,
                #[cfg(windows)]
                file_id: None,
                #[cfg(windows)]
                common: None,
                twin: false,
                keys: name.to_lowercase().into_bytes().into(),
                split: 0,
            };
            let expected = Path::new(entry.key()).extension().unwrap_or_default();
            assert_eq!(entry.extension(), expected, "{name}");
            entry.folder = true;
            assert_eq!(entry.extension(), "");
        }
    }

    #[test]
    fn image_filter_keeps_all_jpeg_suffixes_and_other_image_types() {
        let entry = |name: &str, folder| Entry {
            name: name.into(),
            keys: name.to_lowercase().into_bytes().into(),
            split: 0,
            folder,
            size: None,
            modified: None,
            created: None,
            hidden: false,
            system: false,
            attributes: 0,
            link: false,
            #[cfg(windows)]
            file_id: None,
            #[cfg(windows)]
            common: None,
            twin: false,
        };
        let listing = Listing {
            entries: vec![
                entry("a.JfIf", false),
                entry("b.JPE", false),
                entry("c.jpeg", false),
                entry("d.jpg", false),
                entry("e.jpg.bak", false),
                entry("f.jpe", true),
                entry(".jfif", false),
            ],
            ..Default::default()
        };
        let images =
            |text| listing.filtered_view(text, KindFilter::Images, true, Sort::default(), |_| None);
        assert_eq!(images(""), [0, 1, 2, 3]);
        assert_eq!(images(" jpe "), [1, 2]);
        for ext in [
            "png", "bmp", "gif", "tif", "tiff", "webp", "heic", "heif", "avif", "svg", "ico", "jxl",
        ] {
            assert!(
                KindFilter::Images.matches(&entry(&format!("x.{ext}"), false)),
                "{ext}"
            );
        }
    }

    #[test]
    fn large_directory_orders_and_filters_one_hundred_thousand_entries() {
        use std::time::Instant;
        let listing = Listing {
            entries: (0..100_000)
                .map(|i: usize| {
                    // A permutation so each ordering starts from unsorted input.
                    let n = (i as u64 * 71_317 % 100_000) as usize;
                    let suffix = ["", ".TXT", ".md", ".tar.gz", ".Світ"][n % 5];
                    let name = format!("Звіт-{n:05}{suffix}");
                    Entry {
                        folder: n.is_multiple_of(10),
                        hidden: n.is_multiple_of(20),
                        system: false,
                        attributes: 0,
                        link: false,
                        #[cfg(windows)]
                        file_id: None,
                        #[cfg(windows)]
                        common: None,
                        twin: false,
                        size: (!n.is_multiple_of(10)).then_some(n as u64),
                        modified: None,
                        created: None,
                        keys: name.to_lowercase().into_bytes().into(),
                        split: 0,
                        name: name.into(),
                    }
                })
                .collect(),
            ..Default::default()
        };
        let start = Instant::now();
        let names = listing.view("", true, Sort::default());
        let by_name = start.elapsed();
        assert_eq!(names.len(), 100_000);
        assert_eq!(listing.entries[names[0]].name, "Звіт-00000");
        assert_eq!(listing.entries[names[9999]].name, "Звіт-99990");
        assert_eq!(listing.entries[names[10_000]].name, "Звіт-00001.TXT");
        let sort = Sort {
            column: Column::Kind,
            descending: false,
        };
        let start = Instant::now();
        let types = listing.view("", false, sort);
        let by_type = start.elapsed();
        assert_eq!(types.len(), 95_000);
        for (range, expected) in [
            (0..5000, ""),
            (5000..25_000, "gz"),
            (25_000..45_000, "md"),
            (45_000..65_000, "txt"),
            (65_000..85_000, "світ"),
            (85_000..95_000, ""),
        ] {
            let group = &types[range];
            assert!(
                group
                    .iter()
                    .all(|&i| listing.entries[i].extension() == expected
                        && !listing.entries[i].hidden)
            );
            assert!(
                group
                    .windows(2)
                    .all(|pair| listing.entries[pair[0]].name < listing.entries[pair[1]].name)
            );
        }
        let start = Instant::now();
        let subset = listing.view("  ЗВІТ-0  ", false, sort);
        let filtered = start.elapsed();
        assert_eq!(subset.len(), 9500);
        assert!(
            subset.into_iter().eq(types
                .into_iter()
                .filter(|&i| listing.entries[i].key().starts_with("звіт-0")))
        );
        eprintln!(
            "100k name={by_name:?} type={by_type:?} filter={filtered:?} entry={} B",
            std::mem::size_of::<Entry>()
        );
    }

    #[test]
    fn names_sort_by_number_value_and_ukrainian_alphabet() {
        let names = [
            "file1.txt",
            "file2.txt",
            "file10.txt",
            "абетка",
            "галка",
            "ґанок",
            "дуб",
            "єнот",
            "ірис",
            "їжак",
            "яблуко",
        ];
        let listing = Listing {
            entries: names
                .iter()
                .rev()
                .map(|n| Entry::windows((*n).into(), 0, 0, None, None, None))
                .collect(),
            ..Listing::default()
        };
        let sorted: Vec<_> = listing
            .view("", true, Sort::default())
            .into_iter()
            .map(|i| listing.entries[i].name.to_str().unwrap())
            .collect();
        assert_eq!(sorted, names);
    }

    #[test]
    fn missing_values_stay_last_and_equal_values_keep_name_order() {
        let entry = |name: &str, size: Option<u64>| Entry {
            name: name.into(),
            folder: false,
            size,
            modified: size.map(|n| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(n)),
            created: size.map(|n| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(n)),
            hidden: false,
            system: false,
            attributes: 0,
            link: false,
            #[cfg(windows)]
            file_id: None,
            #[cfg(windows)]
            common: None,
            twin: false,
            keys: name.to_lowercase().into_bytes().into(),
            split: 0,
        };
        let listing = Listing {
            entries: vec![
                entry("a", None),
                entry("d.txt", Some(0)),
                entry("b.zip", Some(4)),
                entry("C.TXT", Some(0)),
                entry("e", None),
            ],
            ..Default::default()
        };
        let order = |column, descending| listing.view("", false, Sort { column, descending });
        for column in [
            Column::Kind,
            Column::Modified,
            Column::Created,
            Column::Size,
        ] {
            assert_eq!(order(column, false), [3, 1, 2, 0, 4], "{column:?}");
            assert_eq!(order(column, true), [2, 3, 1, 0, 4], "{column:?}");
        }
        assert_eq!(order(Column::Name, false), [0, 2, 3, 1, 4]);
        assert_eq!(order(Column::Name, true), [4, 1, 3, 2, 0]);
    }
    #[cfg(feature = "test-profile")]
    #[test]
    fn a_test_with_a_folder_does_not_leave_it() -> io::Result<()> {
        let base = std::env::temp_dir().join(format!("nw-root-{}", std::process::id()));
        let root = base.join("root");
        fs::create_dir_all(root.join("inner"))?;
        fs::create_dir_all(base.join("root beside"))?;
        for (path, out) in [
            (root.clone(), false),
            (root.join("inner"), false),
            (root.join(r"inner\.."), false),
            (root.join(".."), true),
            (base.join("root beside"), true),
            (root.join("missing"), true),
            (r"C:\".into(), true),
        ] {
            assert_eq!(outside(&root, &path), out, "{}", path.display());
        }
        fs::remove_dir_all(base)
    }
    #[test]
    fn cancelled_read_skips_even_an_unavailable_or_empty_folder() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("nw-cancel-{}", std::process::id()));
        assert_eq!(
            Listing::read(&path, || true).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        fs::create_dir(&path)?;
        let result = Listing::read(&path, || true);
        fs::remove_dir(path)?;
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        Ok(())
    }

    #[test]
    fn read_is_shallow_and_selection_is_an_index_into_original_entries() -> io::Result<()> {
        let base = std::env::temp_dir().join(format!("new_win-read-{}", std::process::id()));
        fs::create_dir(&base)?;
        let child = base.join("Дані");
        fs::create_dir(&child)?;
        fs::write(child.join("nested.txt"), b"1234")?;
        fs::write(base.join("звіт.TXT"), b"12")?;
        fs::write(base.join("a.md"), b"123")?;
        let found = Listing::read(&base, || false)?;
        assert_eq!(found.entries.len(), 3);
        assert_eq!(found.skipped, 0);
        let items = found.view(
            "",
            false,
            Sort {
                column: Column::Size,
                descending: true,
            },
        );
        assert!(found.entries[items[0]].folder);
        assert_eq!(found.entries[items[0]].size, None);
        assert_eq!(found.entries[items[1]].size, Some(3));
        assert_eq!(found.view(" ЗВІТ ", false, Sort::default()), vec![items[2]]);
        assert!(found.view("nested", true, Sort::default()).is_empty());
        assert_eq!(
            Listing::read(&base, || true).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert!(Listing::read(&base.join("absent"), || false).is_err());
        for file in [
            child.join("nested.txt"),
            base.join("звіт.TXT"),
            base.join("a.md"),
        ] {
            fs::remove_file(file)?;
        }
        fs::remove_dir(child)?;
        fs::remove_dir(base)
    }

    #[cfg(windows)]
    #[test]
    fn the_shared_desktop_adds_its_items_and_each_keeps_its_own_place() -> io::Result<()> {
        let base = std::env::temp_dir().join(format!("new_win-common-{}", std::process::id()));
        let (own, common) = (base.join("own"), base.join("common"));
        fs::create_dir_all(&own)?;
        fs::create_dir_all(common.join("Games"))?;
        for path in [own.join("a.lnk"), own.join("both.lnk")] {
            fs::write(path, b"own")?;
        }
        for path in [common.join("Both.lnk"), common.join("z.lnk")] {
            fs::write(path, b"common")?;
        }
        let read = || Listing::read(&own, || false)?.with_common(&common, || false);
        let list = read()?;
        let shown = list.view("", false, Sort::default());
        let shown: Vec<_> = shown.iter().map(|&i| &list.entries[i]).collect();
        let names: Vec<_> = shown.iter().map(|e| e.name.to_str().unwrap()).collect();
        assert_eq!(names.len(), 5);
        assert_eq!((names[0], names[1], names[4]), ("Games", "a.lnk", "z.lnk"));
        for (n, entry) in list.entries.iter().enumerate() {
            let folder = if entry.is_common() { &common } else { &own };
            assert_eq!(entry.path(&own), folder.join(&entry.name));
            // The file itself is found there, not one of the same name.
            let listed = crate::native::local::Listed::new(&own, &list, n).unwrap();
            assert_eq!(listed.path(), entry.path(&own));
            listed.verify()?;
            // A name that two items have does not tell which one was chosen.
            let twin = entry.is_common() && entry.name == "Both.lnk";
            assert_eq!(entry.known_as().is_none(), twin, "{:?}", entry.name);
        }

        assert!(!list.changed());
        fs::write(common.join("new.lnk"), b"x")?;
        let noticed = (0..40).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(25));
            list.changed()
        });
        assert!(noticed);
        assert!(!list.renew(&read()?));
        let later = read()?;
        assert!(later.renew(&read()?) && !later.changed());

        // Without the second folder the first one is shown as before.
        let alone = Listing::read(&own, || false)?.with_common(&base.join("no"), || false)?;
        assert_eq!((alone.entries.len(), alone.skipped), (2, 0));
        let stopped = Listing::read(&own, || false)?.with_common(&common, || true);
        assert_eq!(stopped.unwrap_err().kind(), io::ErrorKind::Interrupted);
        drop((list, later, alone));
        fs::remove_dir_all(base)
    }

    #[test]
    fn history_is_isolated_per_split_and_invalidated_by_new_navigation() {
        let mut pane = Location::new("one".into());
        let change = |p: &mut Location, m, path: &str| p.commit(m, path.into(), Listing::default());
        assert!(change(&mut pane, Move::Open, "two"));
        let other = pane.clone();
        assert!(!change(&mut pane, Move::Back, "old"));
        assert!(!change(&mut pane, Move::Refresh, "old"));
        assert!(change(&mut pane, Move::Back, "one"));
        assert_eq!(pane.forward(), Some(Path::new("two")));
        assert!(change(&mut pane, Move::Forward, "two"));
        assert!(change(&mut pane, Move::Back, "one"));
        assert!(change(&mut pane, Move::Open, "three"));
        assert_eq!(pane.forward(), None);
        assert_eq!(other.path, Path::new("two"));
        assert_eq!(other.back(), Some(Path::new("one")));
    }

    #[test]
    fn each_visit_keeps_a_distinct_position_without_consuming_stale_replies() {
        let mut location = Location::new("A".into());
        let position = |n: usize| FolderPosition {
            filter: format!("filter {n}"),
            rows: RowPosition {
                selected: Some(format!("item {n}").into()),
                group: None,
                first: Some(format!("top {n}").into()),
                offset: n,
                home_focus: None,
            },
            ..Default::default()
        };
        let mut go = |movement, path: &str, n| {
            location.commit_with_position(movement, path.into(), Listing::default(), position(n))
        };
        assert_eq!(go(Move::Open, "B", 1), Some(FolderPosition::default()));
        assert_eq!(go(Move::Open, "A", 2), Some(FolderPosition::default()));
        assert_eq!(go(Move::Back, "wrong", 9), None);
        assert_eq!(go(Move::Back, "B", 3), Some(position(2)));
        assert_eq!(go(Move::Refresh, "B", 4), Some(position(4)));
        assert_eq!(go(Move::Back, "A", 4), Some(position(1)));
        assert_eq!(go(Move::Forward, "B", 5), Some(position(4)));
        assert_eq!(go(Move::Forward, "A", 6), Some(position(3)));
        assert_eq!(go(Move::Back, "B", 7), Some(position(6)));
        assert_eq!(go(Move::Open, "C", 8), Some(FolderPosition::default()));
        assert_eq!(go(Move::Forward, "A", 9), None);
        assert_eq!(go(Move::Back, "B", 10), Some(position(8)));
    }

    #[test]
    fn history_never_confuses_an_empty_folder_home_and_favorites() {
        let mut loc = Location::home();
        let pos = |offset| FolderPosition {
            rows: RowPosition {
                offset,
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            loc.visit_page(Move::Open, Page::Favorites, pos(1)),
            Some(pos(0))
        );
        assert!(loc.folder().is_none() && loc.leads_home(Move::Back));
        assert!(
            loc.visit_page(Move::Back, Page::Favorites, pos(2))
                .is_none()
        );
        assert!(!loc.commit(Move::Refresh, PathBuf::new(), Listing::default()));
        assert_eq!(loc.visit_home(Move::Back, pos(2)), Some(pos(1)));
        assert!(!loc.leads_home(Move::Forward));
        assert!(loc.visit_home(Move::Forward, pos(3)).is_none());
        assert!(!loc.commit(Move::Forward, PathBuf::new(), Listing::default()));
        assert_eq!(loc.next_page(Move::Forward), Some(Page::Favorites));
        assert_eq!(
            loc.visit_page(Move::Forward, Page::Favorites, pos(3)),
            Some(pos(2))
        );
        let mut copy = loc.clone();
        assert!(loc.commit(Move::Open, PathBuf::new(), Listing::default()));
        assert_eq!(loc.folder(), Some(Path::new("")));
        assert_eq!(loc.next_page(Move::Back), Some(Page::Favorites));
        assert_eq!(copy.visit_home(Move::Back, pos(4)), Some(pos(3)));
        assert!(copy.commit(Move::Open, "other".into(), Listing::default()));
        assert_eq!(copy.next_page(Move::Forward), None);
        assert_eq!(loc.next_page(Move::Back), Some(Page::Favorites));
    }

    #[test]
    fn home_has_distinct_visits_and_never_matches_a_folder_reply() {
        let mut loc = Location::home();
        let view = |n| FolderPosition {
            filter: format!("query {n}"),
            rows: RowPosition {
                offset: n,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(loc.folder().is_none());
        assert_eq!(loc.visit_home(Move::Open, view(1)), Some(view(1)));
        assert!(!loc.leads_home(Move::Back));
        assert!(!loc.commit(Move::Refresh, PathBuf::new(), Listing::default()));
        assert_eq!(
            loc.commit_with_position(Move::Open, "A".into(), Listing::default(), view(1)),
            Some(FolderPosition::default())
        );
        assert!(loc.leads_home(Move::Back));
        assert!(!loc.commit(Move::Back, PathBuf::new(), Listing::default()));
        assert!(!loc.commit(Move::Back, "B".into(), Listing::default()));
        assert_eq!(loc.folder(), Some(Path::new("A")));
        assert_eq!(loc.visit_home(Move::Back, view(2)), Some(view(1)));
        assert_eq!(loc.forward(), Some(Path::new("A")));
        assert_eq!(loc.visit_home(Move::Forward, view(3)), None);
        assert_eq!(
            loc.commit_with_position(Move::Forward, "A".into(), Listing::default(), view(3)),
            Some(view(2))
        );
        assert!(loc.visit_home(Move::Open, view(4)).is_some());
        assert_eq!(
            loc.commit_with_position(Move::Back, "A".into(), Listing::default(), view(5)),
            Some(view(4))
        );
        assert!(loc.leads_home(Move::Forward) && loc.leads_home(Move::Back));
        let mut split = loc.clone();
        assert_eq!(split.visit_home(Move::Back, view(6)), Some(view(3)));
        assert_eq!(loc.visit_home(Move::Forward, view(7)), Some(view(5)));
        assert!(split.commit(Move::Open, "B".into(), Listing::default()));
        assert!(split.forward().is_none() && !split.leads_home(Move::Forward));
        assert_eq!(loc.back(), Some(Path::new("A")));
    }

    #[test]
    fn large_groups_expire_without_erasing_a_visit_or_retargeting_selection() {
        let group = Arc::new(RowGroup {
            names: (0..10_000)
                .map(|i| format!("{}-{i}", "x".repeat(100)).into())
                .collect(),
            focus: None,
            mark: None,
        });
        let mut loc = Location::new("0".into());
        for n in 1..=12 {
            let mut pos = FolderPosition::default();
            pos.rows.offset = n;
            pos.rows.group = Some(group.clone());
            loc.commit_with_position(Move::Open, n.to_string().into(), Listing::default(), pos)
                .unwrap();
        }
        assert_eq!(loc.back.len(), 12);
        let stored: usize = loc
            .back
            .iter()
            .filter_map(|v| v.position.rows.group.as_ref())
            .map(|g| g.storage())
            .sum();
        assert!(stored <= GROUP_HISTORY_BYTES);
        assert!(loc.back.back().unwrap().position.rows.group.is_some());
        let oldest = &loc.back.front().unwrap().position.rows;
        assert_eq!(oldest.offset, 1);
        assert!(oldest.selected.is_none() && oldest.group.is_none());
    }

    #[test]
    fn history_keeps_only_the_last_128_visits() {
        let mut location = Location::new("0".into());
        for n in 1..=150 {
            assert!(location.commit(Move::Open, n.to_string().into(), Listing::default()));
        }
        for n in (22..150).rev() {
            assert!(location.commit(Move::Back, n.to_string().into(), Listing::default()));
        }
        assert_eq!(location.back(), None);
        assert_eq!(location.forward(), Some(Path::new("23")));
    }

    #[test]
    fn bounded_preview_accepts_utf_boms_and_never_inserts_partial_characters() {
        for (bytes, text, encoding) in [
            (&b"abc"[..], "abc", Encoding::Utf8),
            (b"\xef\xbb\xbfabc", "abc", Encoding::Utf8Mark),
            (&[255, 254, 0x14, 0x04], "Д", Encoding::Utf16Little),
            (&[254, 255, 0x04, 0x14], "Д", Encoding::Utf16Big),
        ] {
            let expected = Text {
                text: text.into(),
                encoding: Some(encoding),
                more: false,
                guessed: None,
            };
            assert_eq!(text_preview(bytes).unwrap(), expected);
        }
        let guess = text_preview(b"\xcf\xf0\xe8\xe2\xb3\xf2".as_slice()).unwrap();
        assert_eq!(guess.text, "Привіт");
        assert_eq!(guess.encoding.unwrap().name(), "Windows-1251");
        let bytes = guess.guessed.unwrap();
        assert_eq!(Encoding::Page(1250).read(&bytes).unwrap(), "Ďđčâłň");
        assert_eq!(Encoding::Page(21866).read(b"\xf0\xd2\xc9").unwrap(), "При");
        assert_eq!(Encoding::Page(1252).read(b"\x81a").unwrap(), "\u{fffd}a");
        assert!(Encoding::Utf8.read(&bytes).is_err());
        assert_eq!(
            text_preview(b"\x1b[1;32mok\x1b[0m\x1b]0;title\x07 done".as_slice())
                .unwrap()
                .text,
            "ok done"
        );
        for data in [&[0xff, 0xfe, 1][..], b"\x7fELF", b"a\0b", b"\xf1\0"] {
            let error = text_preview(data).unwrap_err();
            assert!(error.get_ref().is_some_and(|e| e.is::<NotText>()));
        }
        let mut value = "a".repeat(65535);
        value.push('ї');
        let preview = text_preview(value.as_bytes()).unwrap();
        assert!(preview.more && preview.guessed.is_none());
        assert_eq!(preview.text.len(), 65535);
    }
}
