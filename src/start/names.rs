//! In-memory names from explicitly authorized directories. A snapshot carries
//! no permission to act on a result. Both the root and item must still match.
use super::{
    paths::{Issue, Item},
    scope::Scope,
    search::{self, Match, Reason},
};
use crate::{files::directory, native::local};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::OsString,
    fs, io,
    os::windows::ffi::OsStringExt,
    sync::Arc,
    time::{Duration, Instant},
};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ID_INFO};

mod labels;

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    root: Arc<Item>,
    item: Item,
}

impl Candidate {
    pub fn item(&self) -> &Item {
        &self.item
    }

    pub fn verify(&self, scope: &Scope) -> Result<(), Issue> {
        if !scope.roots().any(|r| r == self.root.as_ref()) {
            return Err(Issue::Excluded);
        }
        scope.verify(&self.root)?;
        if self.item != *self.root {
            scope.verify(&self.item)?;
        }
        Ok(())
    }
}

#[derive(Debug)]
struct Entry {
    target: Candidate,
    folded: String,
    order: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct Index {
    entries: Vec<Entry>,
    // Presentation changes as siblings appear or disappear. It must never
    // participate in Candidate equality, which restores the user's selection.
    labels: HashMap<Identity, String>,
    partial: bool,
}

type Identity = (u64, [u8; 16]);

fn identity(item: &Item) -> Identity {
    let id = item.id();
    (id.VolumeSerialNumber, id.FileId.Identifier)
}

impl Index {
    pub fn scan(scope: &Scope, cancel: impl Fn() -> bool) -> Option<Self> {
        let start = Instant::now();
        Self::collect(scope, cancel, 20_000, || {
            start.elapsed() >= Duration::from_secs(5)
        })
    }

    fn collect(
        scope: &Scope,
        cancel: impl Fn() -> bool,
        mut remaining: usize,
        expired: impl Fn() -> bool,
    ) -> Option<Self> {
        let mut index = Self::default();
        let checked = scope.checker();
        let opened = scope.child_checker(false);
        // Each folder with its place on the volume. A root does not know it yet.
        let mut queue: VecDeque<_> = scope
            .roots()
            .map(|item| {
                let target = Candidate {
                    root: Arc::new(item.clone()),
                    item: item.clone(),
                };
                (target, None)
            })
            .collect();
        let mut visited = HashSet::new();
        while let Some((folder, place)) = queue.pop_front() {
            if cancel() {
                return None;
            }
            if expired() || remaining == 0 {
                index.partial = true;
                break;
            }
            if visited.contains(&identity(&folder.item)) {
                continue;
            }
            // A root is checked from its drive down. The others came from the
            // listing of a checked folder, and their identity is known.
            let is_root = place.is_none();
            let open = || {
                if is_root {
                    folder
                        .verify(scope)
                        .map_err(|_| io::ErrorKind::InvalidData)?;
                }
                let handle = directory::open_item(&folder.item)?;
                let place = place.map_or_else(|| local::path_on_volume(&handle), Ok)?;
                Ok::<_, io::Error>((handle, place))
            };
            let Ok((handle, place)) = open() else {
                index.partial = true;
                continue;
            };
            visited.insert(identity(&folder.item));
            let before = index.entries.len();
            let queued = queue.len();
            if folder.item == *folder.root {
                index.add(folder.clone());
            }
            let mut take = |child: Result<Item, Issue>| {
                if cancel() || remaining == 0 || expired() {
                    return Err(io::Error::from(io::ErrorKind::Interrupted));
                }
                remaining -= 1;
                let item = match child {
                    Ok(item) => item,
                    Err(Issue::Excluded) => return Ok(()),
                    Err(_) => {
                        index.partial = true;
                        return Ok(());
                    }
                };
                let target = Candidate {
                    root: folder.root.clone(),
                    item,
                };
                if target.item.is_directory() {
                    let name = target.item.path().file_name().unwrap_or_default();
                    queue.push_back((target.clone(), Some(place.join(name))));
                }
                index.add(target);
                Ok(())
            };
            // The listing already has the identity of every child. To open each
            // of them would take most of the time.
            let read = directory::each(&handle, |row, name| {
                let path = folder.item.path().join(OsString::from_wide(name));
                take(checked(&path, &|| {
                    if !local::searched(row.FileAttributes, false) {
                        return Err(Issue::Excluded);
                    }
                    if row.FileId.Identifier == [0; 16] {
                        return Err(Issue::Unsupported);
                    }
                    let id = FILE_ID_INFO {
                        VolumeSerialNumber: folder.item.id().VolumeSerialNumber,
                        FileId: row.FileId,
                    };
                    let directory = row.FileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
                    Item::listed(path.clone(), id, directory)
                }))
            });
            let read = match read {
                // A driver without such listings.
                Ok(false) => fs::read_dir(folder.item.path()).and_then(|mut all| {
                    all.try_for_each(|child| {
                        take(child.map_err(Issue::from).and_then(|c| opened(&c)))
                    })
                }),
                other => other.map(|_| ()),
            };
            if cancel() {
                return None;
            }
            index.partial |= read.is_err();
            // A replaced directory cannot supply names or more work. To ask
            // where the open one is costs far less than a walk from the drive.
            let stays = local::path_on_volume(&handle).is_ok_and(|now| now == place)
                && (!is_root || folder.verify(scope).is_ok());
            if !stays {
                index.entries.truncate(before);
                queue.truncate(queued);
                index.partial = true;
            }
        }
        if cancel() {
            return None;
        }
        index.entries.sort_unstable_by(|a, b| {
            let key = |e: &Entry| !e.target.item.is_directory();
            key(a)
                .cmp(&key(b))
                .then_with(|| a.order.cmp(&b.order))
                .then_with(|| a.folded.cmp(&b.folded))
                .then_with(|| a.target.item.path().cmp(b.target.item.path()))
                .then_with(|| a.target.root.path().cmp(b.target.root.path()))
        });
        // Pick one stable spelling for overlapping roots and hard links.
        visited.clear();
        index
            .entries
            .retain(|e| visited.insert(identity(&e.target.item)));
        if cancel() {
            return None;
        }
        index.labels = labels::build(&index.entries);
        (!cancel()).then_some(index)
    }

    fn add(&mut self, target: Candidate) {
        if let Some(name) = target.item.path().file_name().and_then(|s| s.to_str()) {
            let folded = search::fold(name);
            let order = local::name_order(name.as_ref());
            self.entries.push(Entry {
                target,
                folded,
                order,
            });
        }
    }

    pub fn partial(&self) -> bool {
        self.partial
    }

    pub fn get(&self, index: usize) -> Option<&Candidate> {
        self.entries.get(index).map(|e| &e.target)
    }

    /// A distinguishing location for names that occur more than once.
    pub fn location(&self, target: &Candidate) -> Option<&str> {
        self.labels
            .get(&identity(target.item()))
            .map(String::as_str)
    }

    pub fn matches(&self, text: &str) -> impl Iterator<Item = Match> {
        let q = search::fold(text);
        self.entries
            .iter()
            .enumerate()
            .filter_map(move |(index, e)| {
                Some(Match {
                    index,
                    reason: Reason::Literal,
                    score: search::direct(&e.folded, &q)?,
                })
            })
    }
}

#[cfg(test)]
mod tests;
