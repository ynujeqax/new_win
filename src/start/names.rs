//! In-memory names from explicitly authorized directories. A snapshot carries
//! no permission to act on a result. Both the root and item must still match.
use super::{
    paths::{Issue, Item},
    scope::Scope,
    search::{self, Match, Reason},
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    sync::Arc,
    time::{Duration, Instant},
};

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
        let checked_child = scope.child_checker(false);
        let mut queue: VecDeque<_> = scope
            .roots()
            .map(|item| Candidate {
                root: Arc::new(item.clone()),
                item: item.clone(),
            })
            .collect();
        let mut visited = HashSet::new();
        while let Some(folder) = queue.pop_front() {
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
            if folder.verify(scope).is_err() {
                index.partial = true;
                continue;
            }
            let path = folder.item.path();
            let Ok(dir) = fs::read_dir(path) else {
                index.partial = true;
                continue;
            };
            visited.insert(identity(&folder.item));
            let before = index.entries.len();
            let queued = queue.len();
            if folder.item == *folder.root {
                index.add(folder.clone());
            }
            for child in dir {
                if cancel() {
                    return None;
                }
                if remaining == 0 || expired() {
                    index.partial = true;
                    break;
                }
                remaining -= 1;
                let child = match child.map_err(Issue::from).and_then(|c| checked_child(&c)) {
                    Ok(item) => item,
                    Err(Issue::Excluded) => continue,
                    Err(_) => {
                        index.partial = true;
                        continue;
                    }
                };
                let target = Candidate {
                    root: folder.root.clone(),
                    item: child,
                };
                if target.item.is_directory() {
                    queue.push_back(target.clone());
                }
                index.add(target);
            }
            // A replaced directory cannot supply names or more work.
            if folder.verify(scope).is_err() {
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
            let order = crate::native::local::name_order(name.as_ref());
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
