//! Manual order and stable references for Files. Loading, moving and
//! removing a reference never touches its target, even when offline.
use crate::{
    native::shell,
    start::paths::{Issue, Item, Query},
    storage::PrivateStore,
};
use std::{
    fmt::Write,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    time::SystemTime,
};

/// A folder that Windows gives to every user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standard {
    User,
    Desktop,
    Downloads,
    Documents,
    Pictures,
    Music,
    Videos,
}

impl Standard {
    pub const ALL: [Self; 7] = [
        Self::User,
        Self::Desktop,
        Self::Downloads,
        Self::Documents,
        Self::Pictures,
        Self::Music,
        Self::Videos,
    ];

    /// In English and in Ukrainian. The first one is also its name on disk.
    pub fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::User => ("User folder", "Папка користувача"),
            Self::Desktop => ("Desktop", "Робочий стіл"),
            Self::Downloads => ("Downloads", "Завантаження"),
            Self::Documents => ("Documents", "Документи"),
            Self::Pictures => ("Pictures", "Зображення"),
            Self::Music => ("Music", "Музика"),
            Self::Videos => ("Videos", "Відео"),
        }
    }

    /// The one with this name in either language.
    pub fn called(name: &str) -> Option<Self> {
        let name = name.trim().to_lowercase();
        let has = |(en, uk): (&str, &str)| [en, uk].iter().any(|n| n.to_lowercase() == name);
        Self::ALL.into_iter().find(|folder| has(folder.names()))
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Self::User => "\u{e77b}",
            Self::Desktop => "\u{e7f4}",
            Self::Downloads => "\u{e896}",
            Self::Documents => "\u{e8a5}",
            Self::Pictures => "\u{eb9f}",
            Self::Music => "\u{e8d6}",
            Self::Videos => "\u{e714}",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.names().0 == name)
    }
}

/// One line of a saved list.
#[derive(Clone, Debug)]
pub enum Link {
    /// Where the folder is now. Windows knows it even after a move.
    Standard(Standard, PathBuf),
    Item(Item),
}

impl PartialEq for Link {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Standard(a, _), Self::Standard(b, _)) => a == b,
            (Self::Item(a), Self::Item(b)) => a == b,
            _ => false,
        }
    }
}

impl PartialEq<Item> for Link {
    fn eq(&self, other: &Item) -> bool {
        self.item() == Some(other)
    }
}

impl From<Item> for Link {
    fn from(item: Item) -> Self {
        Self::Item(item)
    }
}

impl Link {
    pub fn path(&self) -> &Path {
        match self {
            Self::Standard(_, path) => path,
            Self::Item(item) => item.path(),
        }
    }

    pub fn item(&self) -> Option<&Item> {
        match self {
            Self::Standard(..) => None,
            Self::Item(item) => Some(item),
        }
    }

    pub fn standard(&self) -> Option<Standard> {
        match self {
            Self::Standard(standard, _) => Some(*standard),
            Self::Item(_) => None,
        }
    }

    pub fn is_directory(&self) -> bool {
        self.item().is_none_or(Item::is_directory)
    }

    pub fn stamp(&self) -> String {
        match self {
            Self::Standard(standard, _) => format!("{STANDARD}\t{}", standard.names().0),
            Self::Item(item) => item.stamp(),
        }
    }

    /// Another folder at a saved path. It must not silently take its place.
    fn replaces(&self, saved: &Self) -> bool {
        match (self, saved) {
            (Self::Item(new), Self::Item(old)) => new.path() == old.path() && new != old,
            _ => false,
        }
    }

    pub fn verify(&self) -> Result<(), Issue> {
        match self {
            Self::Standard(_, path) if path.is_dir() => Ok(()),
            Self::Standard(..) => Err(Issue::Missing),
            Self::Item(item) => item.verify(),
        }
    }

    /// What is at the path of a folder of Windows at the moment.
    pub fn resolve(&self) -> Option<Item> {
        match self {
            Self::Standard(_, path) => Query::parse(path.to_str()?).ok()??.resolve().ok(),
            Self::Item(item) => Some(item.clone()),
        }
    }

    pub fn same_place(&self, other: &Self) -> bool {
        if let (Some(a), Some(b)) = (self.item(), other.item()) {
            return a.id() == b.id();
        }
        let path = |link: &Self| link.path().as_os_str().to_ascii_lowercase();
        self == other || !path(self).is_empty() && path(self) == path(other)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Collection {
    Pinned,
    Favorites,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    NotDirectory,
    Duplicate,
    Changed,
    Full,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bookmarks {
    pinned: Vec<Link>,
    favorites: Vec<Link>,
    /// The folders of Windows were pinned once. After that the user decides.
    offered: bool,
}

impl Bookmarks {
    pub const LIMIT: usize = 256;

    pub fn items(&self, group: Collection) -> &[Link] {
        match group {
            Collection::Pinned => &self.pinned,
            Collection::Favorites => &self.favorites,
        }
    }

    fn list(&mut self, group: Collection) -> &mut Vec<Link> {
        match group {
            Collection::Pinned => &mut self.pinned,
            Collection::Favorites => &mut self.favorites,
        }
    }

    pub fn add(&mut self, group: Collection, link: impl Into<Link>) -> Result<(), Conflict> {
        let link = link.into();
        if group == Collection::Pinned && !link.is_directory() {
            return Err(Conflict::NotDirectory);
        }
        let list = self.list(group);
        if list.iter().any(|saved| link.replaces(saved)) {
            return Err(Conflict::Changed);
        }
        if list.iter().any(|saved| saved.same_place(&link)) {
            return Err(Conflict::Duplicate);
        }
        // The folders of Windows come on top of a full list.
        if list.iter().filter_map(Link::item).count() >= Self::LIMIT {
            return Err(Conflict::Full);
        }
        list.push(link);
        Ok(())
    }

    /// Pins a folder before the pin with this number. One that is pinned
    /// already moves there.
    pub fn pin_at(&mut self, link: Link, gap: usize) -> Result<(), Conflict> {
        let from = match self.pinned.iter().position(|pin| pin.same_place(&link)) {
            Some(from) if link.item().is_none() || self.pinned[from] == link => from,
            _ => {
                self.add(Collection::Pinned, link)?;
                self.pinned.len() - 1
            }
        };
        let link = self.pinned.remove(from);
        let to = gap - usize::from(gap > from);
        self.pinned.insert(to.min(self.pinned.len()), link);
        Ok(())
    }

    /// Puts the folders of Windows above the pins. Happens only once.
    pub fn offer(&mut self, folders: &[Link]) {
        if self.offered || folders.is_empty() {
            return;
        }
        self.offered = true;
        self.pinned
            .retain(|pin| !folders.iter().any(|folder| folder.same_place(pin)));
        self.pinned.splice(0..0, folders.iter().cloned());
    }

    /// What is saved about the file or folder at a path.
    pub fn link_of(&self, group: Collection, path: &Path) -> Option<&Link> {
        let here = |link: &&Link| {
            link.path()
                .as_os_str()
                .eq_ignore_ascii_case(path.as_os_str())
        };
        self.items(group).iter().find(here)
    }

    /// Whether some of these folders are not pinned.
    pub fn lacks(&self, folders: &[Link]) -> bool {
        folders.iter().any(|folder| !self.pinned.contains(folder))
    }

    /// Pins the folders of Windows that are missing below the others.
    pub fn restore(&mut self, folders: &[Link]) {
        for folder in folders {
            if !self.pinned.contains(folder) {
                self.pinned.retain(|pin| !folder.same_place(pin));
                self.pinned.push(folder.clone());
            }
        }
    }

    /// Match the displayed reference, never the current occupant of an old row.
    pub fn remove<T>(&mut self, group: Collection, expected: &T) -> bool
    where
        Link: PartialEq<T>,
    {
        let list = self.list(group);
        let Some(index) = list.iter().position(|link| link == expected) else {
            return false;
        };
        list.remove(index);
        true
    }

    pub fn move_to<T>(&mut self, group: Collection, expected: &T, to: usize) -> bool
    where
        Link: PartialEq<T>,
    {
        let list = self.list(group);
        let Some(from) = list.iter().position(|link| link == expected) else {
            return false;
        };
        if from == to || to >= list.len() {
            return false;
        }
        let link = list.remove(from);
        list.insert(to, link);
        true
    }
}

/// Before the folders of Windows could be unpinned.
const OLD_HEADER: &str = "new_win.bookmarks.v1";
const HEADER: &str = "new_win.bookmarks.v2";
const STANDARD: &str = "standard";
const FILE: PrivateStore<Bookmarks> = PrivateStore {
    name: "bookmarks.v1",
    lock: "bookmarks.lock",
    limit: 1024 * 1024,
    encode,
    decode,
};

fn encode(data: &Bookmarks) -> String {
    let header = if data.offered { HEADER } else { OLD_HEADER };
    let mut text = format!(
        "{header}\t{}\t{}\n",
        data.pinned.len(),
        data.favorites.len()
    );
    for link in data.pinned.iter().chain(&data.favorites) {
        match link {
            Link::Standard(..) => writeln!(text, "{}", link.stamp()),
            // Item paths are round-trippable UTF-8 without tab or line separators.
            Link::Item(item) => writeln!(text, "{}\t{}", item.stamp(), item.path().display()),
        }
        .unwrap();
    }
    text
}

fn decode(bytes: &[u8]) -> io::Result<Bookmarks> {
    let invalid = ErrorKind::InvalidData;
    let text = std::str::from_utf8(bytes).map_err(|_| invalid)?;
    let mut lines = text.lines();
    let mut header = lines.next().ok_or(invalid)?.split('\t');
    let mut data = Bookmarks {
        offered: match header.next() {
            Some(HEADER) => true,
            Some(OLD_HEADER) => false,
            _ => return Err(invalid.into()),
        },
        ..Default::default()
    };
    for group in [Collection::Pinned, Collection::Favorites] {
        let count = header
            .next()
            .ok_or(invalid)?
            .parse::<usize>()
            .map_err(|_| invalid)?;
        if count > Bookmarks::LIMIT + Standard::ALL.len() {
            return Err(invalid.into());
        }
        for _ in 0..count {
            let (stamp, path) = lines
                .next()
                .and_then(|s| s.split_once('\t'))
                .ok_or(invalid)?;
            if stamp != STANDARD {
                let link: Link = Item::from_request(Path::new(path), stamp)
                    .ok_or(invalid)?
                    .into();
                let list = data.list(group);
                // Windows can move a folder of its own onto a pinned one.
                let mut own = list.iter().filter(|saved| saved.item().is_some());
                if own.any(|saved| link.replaces(saved) || link.same_place(saved))
                    || group == Collection::Pinned && !link.is_directory()
                {
                    return Err(invalid.into());
                }
                list.push(link);
                continue;
            }
            let standard = Standard::named(path).ok_or(invalid)?;
            let path = shell::standard(standard).unwrap_or_default();
            let link = Link::Standard(standard, path);
            if group != Collection::Pinned || !data.offered || data.pinned.contains(&link) {
                return Err(invalid.into());
            }
            data.pinned.push(link);
        }
    }
    if encode(&data) != text {
        return Err(invalid.into());
    }
    Ok(data)
}

#[derive(Clone)]
pub struct Store(pub PathBuf);

impl Store {
    pub fn load(&self) -> io::Result<Bookmarks> {
        FILE.load(&self.0)
    }

    pub fn save(&self, previous: &Bookmarks, next: &Bookmarks) -> io::Result<()> {
        FILE.save(&self.0, previous, next)
    }

    /// Tells whether another window has written since. None without a file.
    pub fn stamp(&self) -> Option<(SystemTime, u64)> {
        let meta = self.0.join(FILE.name).metadata().ok()?;
        Some((meta.modified().ok()?, meta.len()))
    }
}

#[cfg(test)]
mod tests;
