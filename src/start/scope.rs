//! Private, explicitly chosen local search roots. No preference export,
//! default scan, or implicit reauthorization when a folder is replaced.
mod store;
use super::paths::{Issue, Item, Query};
use crate::native::local::equal_name;
use std::{os::windows::ffi::OsStrExt, path::Path};
pub use store::Store;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Include,
    Exclude,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub mode: Mode,
    pub folder: Item,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    AlreadyListed,
    Excluded,
    NotDirectory,
    Full,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scope {
    rules: Vec<Rule>,
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().collect()
}

// Paths here have passed the fixed-drive grammar, including separator and
// dot-component checks. Never treat "Private2" as a child of "Private".
fn beneath(path: &[u16], folder: &[u16]) -> bool {
    let Some(prefix) = path.get(..folder.len()) else {
        return false;
    };
    let slash = b'\\' as u16;
    (path.len() == folder.len() || folder.last() == Some(&slash) || path[folder.len()] == slash)
        && equal_name(prefix, folder)
}

impl Scope {
    pub const LIMIT: usize = 32;

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    pub fn roots(&self) -> impl Iterator<Item = &Item> {
        self.rules
            .iter()
            .filter(|r| r.mode == Mode::Include)
            .map(|r| &r.folder)
    }

    fn exclusions(&self) -> impl Iterator<Item = &Item> {
        self.rules
            .iter()
            .filter(|r| r.mode == Mode::Exclude)
            .map(|r| &r.folder)
    }

    fn blocked(&self, path: &Path) -> bool {
        if self.exclusions().next().is_none() {
            return false;
        }
        let path = wide(path);
        self.exclusions().any(|e| beneath(&path, &wide(e.path())))
    }

    // One immutable rule set per scan. Check the path before opening a child
    // and the identity afterwards, including exclusions renamed on disk.
    pub(crate) fn child_checker(
        &self,
        include_hidden: bool,
    ) -> impl Fn(&std::fs::DirEntry) -> Result<Item, Issue> {
        let check = self.checker();
        move |child| check(&child.path(), &|| Item::enumerated(child, include_hidden))
    }

    /// The same for a child that is identified in another way.
    pub(crate) fn checker(
        &self,
    ) -> impl Fn(&Path, &dyn Fn() -> Result<Item, Issue>) -> Result<Item, Issue> {
        let excluded: Vec<_> = self
            .exclusions()
            .map(|e| (wide(e.path()), e.id()))
            .collect();
        move |path, identify| {
            if !excluded.is_empty() {
                let path = wide(path);
                if excluded.iter().any(|(name, _)| beneath(&path, name)) {
                    return Err(Issue::Excluded);
                }
            }
            let item = identify()?;
            if excluded.iter().any(|(_, id)| *id == item.id()) {
                return Err(Issue::Excluded);
            }
            Ok(item)
        }
    }

    pub fn add(&mut self, mode: Mode, folder: Item) -> Result<(), Conflict> {
        if !folder.is_directory() {
            return Err(Conflict::NotDirectory);
        }
        let path = wide(folder.path());
        if mode == Mode::Include
            && (self.blocked(folder.path()) || self.exclusions().any(|e| e.id() == folder.id()))
        {
            return Err(Conflict::Excluded);
        }
        if self.rules.iter().any(|r| {
            let other = wide(r.folder.path());
            r.mode == mode
                && (r.folder.id() == folder.id()
                    || (path.len() == other.len() && beneath(&path, &other)))
        }) {
            return Err(Conflict::AlreadyListed);
        }
        // Excluding a root is one change. Removing that exclusion later cannot
        // silently resurrect a previously listed root below it.
        if mode == Mode::Exclude {
            self.rules.retain(|r| {
                r.mode == Mode::Exclude
                    || (folder.id() != r.folder.id() && !beneath(&wide(r.folder.path()), &path))
            });
        }
        if self.rules.len() >= Self::LIMIT {
            return Err(Conflict::Full);
        }
        self.rules.push(Rule { mode, folder });
        Ok(())
    }

    pub fn remove(&mut self, rule: &Rule) -> bool {
        let Some(i) = self.rules.iter().position(|r| r == rule) else {
            return false;
        };
        self.rules.remove(i);
        true
    }

    /// An explicit path may be outside the configured scan roots. Exclusions
    /// always apply, including aliases and the previous location of a folder.
    pub fn resolve(&self, query: Query) -> Result<Item, Issue> {
        if self.exclusions().next().is_none() {
            return query.resolve();
        }
        if self.blocked(query.path()) {
            return Err(Issue::Excluded);
        }
        let ids: Vec<_> = self.exclusions().map(Item::id).collect();
        let item = query.resolve_excluding(&ids)?;
        if self.blocked(item.path()) {
            return Err(Issue::Excluded);
        }
        Ok(item)
    }

    pub fn verify(&self, item: &Item) -> Result<(), Issue> {
        if self.exclusions().next().is_none() {
            return item.verify();
        }
        let query =
            Query::parse(item.path().to_str().ok_or(Issue::Invalid)?)?.ok_or(Issue::Invalid)?;
        if self.resolve(query)? != *item {
            return Err(Issue::Changed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
