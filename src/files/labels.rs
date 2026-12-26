//! Colour labels of files and folders on this computer. A label belongs to an
//! object by its volume and file ID, so it survives a new name and another
//! folder, while a copy or a replacement starts without one. The files
//! themselves are never changed.
use super::{Entry, FolderOrigin};
use crate::{
    native::local::Volume,
    start::paths::Item,
    storage::{PrivateStore, damaged},
};
use std::{
    collections::BTreeMap,
    fmt::Write,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use windows::Win32::Storage::FileSystem::{FILE_ID_128, FILE_ID_INFO};

/// Volume serial number and file ID.
pub type Key = [u8; 24];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Label {
    Approved,
    Review,
    Draft,
    Source,
}

impl Label {
    pub const ALL: [Self; 4] = [Self::Approved, Self::Review, Self::Draft, Self::Source];

    pub fn color(self) -> u32 {
        match self {
            Self::Approved => 0x6be1bd,
            Self::Review => 0xffca89,
            Self::Draft => 0xbdb0ff,
            Self::Source => 0x83ccff,
        }
    }
}

pub fn key(id: FILE_ID_INFO) -> Key {
    let FolderOrigin::Local(key) = FolderOrigin::local(id) else {
        unreachable!()
    };
    key
}

/// Links and volumes without stable identities have no labels.
pub fn key_of(entry: &Entry, origin: FolderOrigin) -> Option<Key> {
    entry.identity(origin).filter(|_| !entry.link).map(key)
}

/// Opens the object. None where there is no stable identity.
pub fn key_at(path: &Path) -> Option<Key> {
    let (_, id, _) = crate::native::local::identify(path).ok()?;
    Some(key(id))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub key: Key,
    pub from: Option<Label>,
    pub to: Option<Label>,
}

impl Change {
    /// What takes this change back.
    pub fn reversed(&self) -> Self {
        Self {
            key: self.key,
            from: self.to,
            to: self.from,
        }
    }
}

/// One object that an operation wrote. `from` is the object that it was
/// before and that no longer exists, or None for a new copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shift {
    pub from: Option<Key>,
    pub to: Key,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Labels(BTreeMap<Key, Label>);

impl Labels {
    pub const LIMIT: usize = 20_000;

    pub fn get(&self, key: &Key) -> Option<Label> {
        self.0.get(key).copied()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Which labels some object has, in the order of `Label::ALL`.
    pub fn used(&self) -> [bool; Label::ALL.len()] {
        let mut used = [false; Label::ALL.len()];
        for &label in self.0.values() {
            used[label as usize] = true;
            if used == [true; Label::ALL.len()] {
                break;
            }
        }
        used
    }

    fn put(&mut self, key: Key, label: Option<Label>) {
        match label {
            Some(label) => self.0.insert(key, label),
            None => self.0.remove(&key),
        };
    }

    /// Returns what really changed, for undo.
    fn set(&mut self, keys: &[Key], to: Option<Label>) -> Vec<Change> {
        let mut changes = Vec::new();
        for &key in keys {
            let from = self.get(&key);
            if from != to {
                self.put(key, to);
                changes.push(Change { key, from, to });
            }
        }
        changes
    }

    /// Labels that were changed again since stay. Returns how many.
    fn revert(&mut self, changes: &[Change]) -> usize {
        let mut kept = 0;
        for change in changes {
            if self.get(&change.key) == change.to {
                self.put(change.key, change.from);
            } else {
                kept += 1;
            }
        }
        kept
    }

    /// Returns how many replaced objects lost their label.
    fn follow(&mut self, shifts: &[Shift]) -> usize {
        let mut lost = 0;
        for shift in shifts.iter().filter(|s| s.from != Some(s.to)) {
            let label = shift.from.and_then(|from| self.0.remove(&from));
            lost += usize::from(label.is_none() && self.0.contains_key(&shift.to));
            self.put(shift.to, label);
        }
        lost
    }
}

const HEADER: &str = "new_win.labels.v1";
const FILE: PrivateStore<Labels> = PrivateStore {
    name: "labels.v1",
    lock: "labels.lock",
    limit: 2 * 1024 * 1024,
    encode,
    decode,
};

fn encode(data: &Labels) -> String {
    let mut text = format!("{HEADER}\t{}\n", data.0.len());
    for (key, &label) in &data.0 {
        for byte in key {
            write!(text, "{byte:02x}").unwrap();
        }
        writeln!(text, "\t{}", label as u8).unwrap();
    }
    text
}

fn decode(bytes: &[u8]) -> io::Result<Labels> {
    let invalid = ErrorKind::InvalidData;
    let text = std::str::from_utf8(bytes).map_err(|_| invalid)?;
    let mut data = Labels::default();
    for line in text.lines().skip(1) {
        let (hex, label) = line.split_once('\t').ok_or(invalid)?;
        let mut key = Key::default();
        for (i, byte) in key.iter_mut().enumerate() {
            let pair = hex.get(i * 2..i * 2 + 2).ok_or(invalid)?;
            *byte = u8::from_str_radix(pair, 16).map_err(|_| invalid)?;
        }
        let label = label.parse::<usize>().map_err(|_| invalid)?;
        data.0.insert(key, *Label::ALL.get(label).ok_or(invalid)?);
    }
    // Also checks the header, the count and the order.
    if data.0.len() > Labels::LIMIT || encode(&data) != text {
        return Err(invalid.into());
    }
    Ok(data)
}

#[derive(Clone)]
pub struct Store(pub PathBuf);

impl Store {
    pub fn load(&self) -> io::Result<Labels> {
        FILE.load(&self.0)
    }

    /// Whether reading can succeed a moment later.
    pub fn waits(error: &io::Error) -> bool {
        !damaged(error)
    }

    /// Tells whether another window has written since. None without a file.
    pub fn stamp(&self) -> Option<(SystemTime, u64)> {
        let meta = self.0.join(FILE.name).metadata().ok()?;
        Some((meta.modified().ok()?, meta.len()))
    }

    /// Always works on the latest data, so windows never undo each other.
    fn edit<T>(&self, edit: impl Fn(&mut Labels) -> T) -> io::Result<T> {
        let mut tries = 0;
        loop {
            let before = match self.load() {
                Err(e) if damaged(&e) => {
                    FILE.set_aside(&self.0)?;
                    Labels::default()
                }
                labels => labels?,
            };
            let mut next = before.clone();
            let result = edit(&mut next);
            if next == before {
                return Ok(result);
            }
            match FILE.save(&self.0, &before, &next) {
                Ok(()) => return Ok(result),
                Err(e) if e.kind() == ErrorKind::WouldBlock && tries < 50 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(e),
            }
        }
    }

    pub fn set(&self, keys: &[Key], to: Option<Label>) -> io::Result<Vec<Change>> {
        self.edit(|labels| labels.set(keys, to))
    }

    pub fn revert(&self, changes: &[Change]) -> io::Result<usize> {
        self.edit(|labels| labels.revert(changes))
    }

    pub fn follow(&self, shifts: &[Shift]) -> io::Result<usize> {
        if shifts.is_empty() {
            return Ok(0);
        }
        self.edit(|labels| labels.follow(shifts))
    }
}

/// Where everything with one label is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// By name, folders first.
    pub items: Vec<Item>,
    /// Deleted, or on a disk that is not connected.
    pub missing: usize,
}

impl Labels {
    pub fn find(&self, label: Label, cancelled: impl Fn() -> bool) -> Found {
        let mut found = Found::default();
        let wanted = || self.0.iter().filter(|&(_, &l)| l == label);
        if wanted().next().is_none() {
            return found;
        }
        let volumes = Volume::all();
        for (key, _) in wanted() {
            if cancelled() {
                break;
            }
            let id = FILE_ID_INFO {
                VolumeSerialNumber: u64::from_le_bytes(key[..8].try_into().unwrap()),
                FileId: FILE_ID_128 {
                    Identifier: key[8..].try_into().unwrap(),
                },
            };
            let place = volumes
                .iter()
                .filter(|v| v.serial == id.VolumeSerialNumber)
                .find_map(|v| v.find(id).ok());
            match place {
                Some((path, folder)) => found.items.push(Item::from_listing(path, id, folder)),
                None => found.missing += 1,
            }
        }
        found.items.sort_by_cached_key(|item| {
            let name = item.path().file_name().unwrap_or_default();
            (
                !item.is_directory(),
                name.to_string_lossy().to_lowercase(),
                item.path().to_owned(),
            )
        });
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Label::*;
    use std::fs;

    fn key(n: u8) -> Key {
        [n; 24]
    }

    #[test]
    fn undo_keeps_later_changes_and_the_file_round_trips() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-labels-{}", std::process::id()));
        let store = Store(root.clone());
        assert!(store.load()?.is_empty() && store.stamp().is_none());
        store.set(&[key(1)], Some(Draft))?;
        let changes = store.set(&[key(1), key(2), key(3)], Some(Approved))?;
        assert_eq!(changes.len(), 3);
        // The current label again changes nothing.
        assert!(store.set(&[key(1)], Some(Approved))?.is_empty());
        store.set(&[key(2)], Some(Review))?;
        assert_eq!(store.revert(&changes)?, 1);
        let labels = store.load()?;
        let found = [1, 2, 3].map(|n| labels.get(&key(n)));
        assert_eq!(found, [Some(Draft), Some(Review), None]);
        assert!(store.stamp().is_some());

        // A damaged file does not take the labels away for good.
        let (file, aside) = (root.join(FILE.name), root.join("labels.v1.damaged"));
        fs::write(&file, "damaged")?;
        assert!(store.load().is_err());
        store.set(&[key(4)], Some(Draft))?;
        assert_eq!(store.load()?.get(&key(4)), Some(Draft));
        assert_eq!(fs::read_to_string(aside)?, "damaged");

        let text = encode(&labels);
        assert_eq!(decode(text.as_bytes())?, labels);
        for bad in [
            text.replace("v1", "v2"),
            text.replace("\t2\n", "\t9\n"),
            text.lines().next().unwrap().to_owned(),
            String::new(),
        ] {
            assert!(decode(bad.as_bytes()).is_err(), "{bad:?}");
        }
        fs::remove_dir_all(root)
    }

    #[test]
    fn labelled_objects_are_found_where_they_are_now() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-find-{}", std::process::id()));
        fs::create_dir_all(root.join("Later"))?;
        for name in ["b.txt", "gone.txt", "other.txt"] {
            fs::write(root.join(name), name)?;
        }
        let at = |name: &str| key_at(&root.join(name)).unwrap();
        let mut labels = Labels::default();
        labels.set(&[at("b.txt"), at("Later"), at("gone.txt")], Some(Draft));
        labels.set(&[at("other.txt")], Some(Review));
        fs::rename(root.join("b.txt"), root.join(r"Later\a.txt"))?;
        fs::remove_file(root.join("gone.txt"))?;
        let found = labels.find(Draft, || false);
        let paths: Vec<_> = found.items.iter().map(Item::path).collect();
        // The path of the temporary folder can be a short one.
        assert!(paths.len() == 2 && paths[0].ends_with("Later"), "{paths:?}");
        assert!(paths[1].ends_with(r"Later\a.txt") && found.missing == 1);
        assert!(found.items.iter().all(|item| item.verify().is_ok()));
        assert_eq!(labels.find(Source, || false), Found::default());
        fs::remove_dir_all(root)
    }

    #[test]
    fn a_moved_object_takes_its_label_and_a_copy_has_none() {
        let mut labels = Labels::default();
        labels.set(&[key(1)], Some(Source));
        labels.set(&[key(2)], Some(Draft));
        let shift = |from: Option<u8>, to| Shift {
            from: from.map(key),
            to: key(to),
        };
        // The same volume keeps the ID. Another one gives a new ID.
        assert_eq!(labels.follow(&[shift(Some(1), 1), shift(Some(1), 5)]), 0);
        assert_eq!(
            (labels.get(&key(1)), labels.get(&key(5))),
            (None, Some(Source))
        );
        // A copy over a labelled file and a new copy.
        assert_eq!(labels.follow(&[shift(None, 2), shift(None, 7)]), 1);
        assert_eq!((labels.get(&key(2)), labels.get(&key(7))), (None, None));
    }
}
