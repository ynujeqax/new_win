//! A short-lived catalogue for one explicit search. It never replaces the
//! shallow folder listing and contains no file contents or followable links.
use super::*;
use crate::{
    native::local,
    start::{
        paths::{Issue, Item, Query},
        scope::Scope,
    },
};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Anchor {
    name: OsString,
    stamp: String,
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Position {
    pub selected: Option<Anchor>,
    pub first: Option<Anchor>,
    pub offset: usize,
}

#[derive(Debug)]
pub struct Tree {
    entries: Arc<Listing>,
    targets: Vec<Item>,
    pub limited: bool,
}

impl Tree {
    pub fn listing(&self) -> &Arc<Listing> {
        &self.entries
    }

    pub fn item(&self, source: usize) -> Option<&Item> {
        self.targets.get(source)
    }

    pub fn anchor(&self, source: usize) -> Option<Anchor> {
        Some(Anchor {
            name: self.entries.entries.get(source)?.name.clone(),
            stamp: self.item(source)?.stamp(),
        })
    }

    pub fn restore(&self, anchor: Anchor) -> Option<OsString> {
        let n = self
            .entries
            .entries
            .iter()
            .position(|e| e.name == anchor.name)?;
        (self.item(n)?.stamp() == anchor.stamp).then_some(anchor.name)
    }

    pub fn scan(
        path: &Path,
        origin: FolderOrigin,
        hidden: bool,
        scope: &Scope,
        cancelled: impl Fn() -> bool,
    ) -> io::Result<Self> {
        let start = Instant::now();
        let expired = || start.elapsed() >= Duration::from_secs(20);
        let mut left = 200_000;
        let found = Self::collect(path, origin, hidden, scope, &cancelled, left, expired)?;
        let Some(common) = crate::native::shell::shown_with(path) else {
            return Ok(found);
        };
        left -= found.targets.len();
        let origin = FolderOrigin::read(&common);
        match Self::collect(&common, origin, hidden, scope, &cancelled, left, expired) {
            Ok(more) => Ok(found.with_common(common, origin, more)),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Err(e),
            // It may be missing or left out of the search.
            Err(_) => Ok(found),
        }
    }

    /// The results from a folder whose items are shown in this one.
    fn with_common(self, path: PathBuf, origin: FolderOrigin, more: Self) -> Self {
        let mut listing = Arc::into_inner(self.entries).unwrap_or_default();
        let other = Arc::into_inner(more.entries).unwrap_or_default();
        listing.skipped += other.skipped;
        listing.add_common(&Arc::new(Common { path, origin }), other.entries);
        let mut targets = self.targets;
        targets.extend(more.targets);
        Self {
            entries: Arc::new(listing),
            targets,
            limited: self.limited || more.limited,
        }
    }

    fn collect(
        path: &Path,
        origin: FolderOrigin,
        hidden: bool,
        scope: &Scope,
        cancelled: impl Fn() -> bool,
        mut remaining: usize,
        expired: impl Fn() -> bool,
    ) -> io::Result<Self> {
        let check = || {
            if cancelled() {
                Err(io::Error::from(io::ErrorKind::Interrupted))
            } else {
                Ok(())
            }
        };
        check()?;
        let FolderOrigin::Local(_) = origin else {
            return Err(io::ErrorKind::Unsupported.into());
        };
        let query = path
            .to_str()
            .and_then(|s| Query::parse(s).ok().flatten())
            .ok_or(io::ErrorKind::Unsupported)?;
        let root = scope.resolve(query).map_err(|e| match e {
            Issue::Excluded => io::ErrorKind::PermissionDenied,
            _ => io::ErrorKind::InvalidData,
        })?;
        if !root.is_directory() || FolderOrigin::local(root.id()) != origin {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let place = local::path_on_volume(&directory::open_item(&root)?)?;
        let mut queue = VecDeque::from([root.clone()]);
        let checked = scope.checker();
        let opened = scope.child_checker(hidden);
        let mut listing = Listing::default();
        let mut targets = Vec::new();
        let mut limited = false;
        while let Some(folder) = queue.pop_front() {
            check()?;
            if remaining == 0 || expired() {
                limited = true;
                break;
            }
            // Its identity is known, so whatever leads here now, this is the
            // folder that was found, on the same volume.
            let handle = match directory::open_item(&folder) {
                Ok(handle) => handle,
                Err(e) if folder == root => return Err(e),
                Err(_) => {
                    listing.skipped += 1;
                    continue;
                }
            };
            let before = targets.len();
            let queued = queue.len();
            let mut add = |entry: io::Result<Entry>, item: Result<Item, Issue>| {
                check()?;
                if remaining == 0 || expired() {
                    limited = true;
                    return Err(io::Error::from(io::ErrorKind::Interrupted));
                }
                remaining -= 1;
                let (mut entry, item) = match (entry, item) {
                    (Ok(entry), _) if entry.hidden && !hidden => return Ok(()),
                    (Ok(entry), Ok(item)) if entry.folder == item.is_directory() && !entry.link => {
                        (entry, item)
                    }
                    _ => {
                        listing.skipped += 1;
                        return Ok(());
                    }
                };
                let relative = item
                    .path()
                    .strip_prefix(root.path())
                    .map_err(|_| io::ErrorKind::InvalidData)?;
                entry.name = relative.as_os_str().to_owned();
                entry.file_id = Some(item.id().FileId.Identifier);
                if entry.folder {
                    queue.push_back(item.clone());
                }
                listing.entries.push(entry);
                targets.push(item);
                Ok(())
            };
            let origin = FolderOrigin::local(folder.id());
            // The listing already has the identity of every child. Opening
            // each of them would take most of the time of a search.
            let read = directory::each(&handle, |row, name| {
                let entry = directory::entry(row, name)?;
                let path = folder.path().join(&entry.name);
                let item = checked(&path, &|| {
                    if !local::searched(row.FileAttributes, hidden) {
                        return Err(Issue::Excluded);
                    }
                    let id = entry.identity(origin).ok_or(Issue::Unsupported)?;
                    Item::listed(path.clone(), id, entry.folder)
                });
                add(Ok(entry), item)
            });
            let read = match read {
                // A driver without such listings.
                Ok(false) => fs::read_dir(folder.path()).and_then(|mut all| {
                    all.try_for_each(|child| match child {
                        Ok(child) => {
                            let item = opened(&child);
                            add(Entry::read(child), item)
                        }
                        Err(e) => add(Err(e), Err(Issue::Invalid)),
                    })
                }),
                other => other.map(|_| ()),
            };
            check()?;
            if read.is_err() && !limited {
                listing.skipped += 1;
            }
            // Discard both names and queued descendants if the parent moved.
            // Asking where the open folder is costs far less than a walk from
            // the drive down to it.
            let stays = folder.path().strip_prefix(root.path()).is_ok_and(|inside| {
                local::path_on_volume(&handle).is_ok_and(|now| now == place.join(inside))
            });
            if !stays {
                if folder == root {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                listing.entries.truncate(before);
                targets.truncate(before);
                queue.truncate(queued);
                listing.skipped += 1;
            }
            if limited {
                break;
            }
        }
        check()?;
        scope
            .verify(&root)
            .map_err(|_| io::ErrorKind::InvalidData)?;
        Ok(Self {
            entries: Arc::new(listing),
            targets,
            limited,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};

    #[test]
    fn tree_matches_leaf_names_and_keeps_repeated_names_distinct() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-tree-{}", std::process::id()));
        fs::create_dir(&root)?;
        for folder in ["Бета", "Alpha", "Orbit"] {
            fs::create_dir(root.join(folder))?;
        }
        for path in [
            r"Alpha\orbit.JPG",
            r"Бета\orbit.JPG",
            r"Orbit\else.jpg",
            "orbit.txt",
        ] {
            fs::write(root.join(path), b"test")?;
        }
        for (name, attr) in [
            ("secret.jpg", FILE_ATTRIBUTE_HIDDEN),
            ("system.jpg", FILE_ATTRIBUTE_SYSTEM),
        ] {
            fs::File::options()
                .write(true)
                .create_new(true)
                .attributes(attr.0)
                .open(root.join(name))?;
        }
        let shallow = Listing::read(&root, || false)?;
        let scope = Scope::default();
        let tree = Tree::scan(&root, shallow.origin, false, &scope, || false)?;
        assert!(!tree.limited);
        let entries = tree.listing();
        let hits = entries.filtered_view(
            " ORBIT ",
            KindFilter::Images,
            false,
            Sort::default(),
            |_| None,
        );
        assert_eq!(entries.entries.len(), 7);
        assert_eq!(hits.len(), 2);
        for (n, name) in hits
            .into_iter()
            .zip([r"Alpha\orbit.JPG", r"Бета\orbit.JPG"])
        {
            assert_eq!(entries.entries[n].name, name);
            assert_eq!(tree.item(n).unwrap().path(), root.join(name));
            assert_eq!(entries.entries[n].extension(), "jpg");
        }
        let hidden = Tree::scan(&root, shallow.origin, true, &scope, || false)?;
        assert_eq!(hidden.listing().entries.len(), 8);
        assert_eq!(hidden.listing().skipped, 1);
        assert_eq!(shallow.entries.len(), 6);
        for name in [
            r"Alpha\orbit.JPG",
            r"Бета\orbit.JPG",
            r"Orbit\else.jpg",
            "orbit.txt",
            "secret.jpg",
            "system.jpg",
        ] {
            fs::remove_file(root.join(name))?;
        }
        for folder in ["Бета", "Alpha", "Orbit"] {
            fs::remove_dir(root.join(folder))?;
        }
        fs::remove_dir(root)
    }

    #[test]
    fn results_from_the_shared_desktop_keep_their_own_paths() -> io::Result<()> {
        let base = std::env::temp_dir().join(format!("nw-tree-common-{}", std::process::id()));
        let (own, common) = (base.join("own"), base.join("common"));
        fs::create_dir_all(&own)?;
        fs::create_dir_all(common.join("Games"))?;
        fs::write(own.join("a.lnk"), b"x")?;
        fs::write(common.join(r"Games\a.lnk"), b"x")?;
        let scan = |path: &Path| {
            let origin = FolderOrigin::read(path);
            Tree::scan(path, origin, false, &Scope::default(), || false)
        };
        let origin = FolderOrigin::read(&common);
        let tree = scan(&own)?.with_common(common.clone(), origin, scan(&common)?);
        let entries = &tree.listing().entries;
        assert_eq!(entries.len(), 3);
        for (n, entry) in entries.iter().enumerate() {
            let item = tree.item(n).unwrap();
            assert_eq!(item.path(), entry.path(&own));
            assert_eq!(entry.identity(FolderOrigin::read(&own)), Some(item.id()));
        }
        fs::remove_dir_all(base)
    }

    #[test]
    fn excluded_ancestor_original_path_and_renamed_folder_stay_out_of_results() -> io::Result<()> {
        use crate::start::scope::Mode;
        let root = std::env::temp_dir().join(format!("nw-tree-rules-{}", std::process::id()));
        let excluded = root.join("Private");
        let sibling = root.join("Private2");
        let moved = root.join("Moved");
        fs::create_dir(&root)?;
        fs::create_dir(&excluded)?;
        fs::create_dir(excluded.join("inside"))?;
        fs::create_dir(&sibling)?;
        let mut scope = Scope::default();
        let query = Query::parse(excluded.to_str().unwrap()).unwrap().unwrap();
        scope.add(Mode::Exclude, query.resolve().unwrap()).unwrap();
        fs::rename(&excluded, &moved)?;
        fs::create_dir(&excluded)?;
        for dir in [&excluded, &moved, &sibling] {
            fs::write(dir.join("sample.txt"), "data")?;
        }
        let origin = FolderOrigin::read(&root);
        let tree = Tree::scan(&root, origin, true, &scope, || false)?;
        assert_eq!(tree.listing().skipped, 2);
        assert_eq!(tree.listing().entries.len(), 2);
        assert!(
            tree.targets
                .iter()
                .all(|item| item.path().starts_with(&sibling))
        );
        for dir in [&excluded, &moved, &moved.join("inside")] {
            let err =
                Tree::scan(dir, FolderOrigin::read(dir), false, &scope, || false).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        }
        fs::remove_dir(moved.join("inside"))?;
        for dir in [excluded, moved, sibling] {
            fs::remove_file(dir.join("sample.txt"))?;
            fs::remove_dir(dir)?;
        }
        fs::remove_dir(root)
    }

    #[test]
    fn a_folder_that_moves_during_the_search_gives_no_results() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-tree-moved-{}", std::process::id()));
        fs::create_dir(&root)?;
        for folder in ["A", "B"] {
            fs::create_dir(root.join(folder))?;
            fs::write(root.join(folder).join("sample.txt"), "data")?;
        }
        let calls = std::cell::Cell::new(0);
        let hook = || {
            calls.set(calls.get() + 1);
            // The root, its two folders, then A and the file in it.
            if calls.get() == 5 {
                fs::rename(root.join("A"), root.join("C")).unwrap();
            }
            false
        };
        let origin = FolderOrigin::read(&root);
        let scope = Scope::default();
        let tree = Tree::collect(&root, origin, false, &scope, || false, 100, hook)?;
        let names = tree.listing().entries.iter().map(|e| e.name.clone());
        assert_eq!(names.collect::<Vec<_>>(), ["A", "B", r"B\sample.txt"]);
        assert_eq!(tree.listing().skipped, 1);
        for folder in ["B", "C"] {
            fs::remove_file(root.join(folder).join("sample.txt"))?;
            fs::remove_dir(root.join(folder))?;
        }
        fs::remove_dir(root)
    }

    #[test]
    fn tree_budgets_and_cancellation_are_explicit() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-tree-limits-{}", std::process::id()));
        let scope = Scope::default();
        assert_eq!(
            Tree::scan(&root, FolderOrigin::Unread, false, &scope, || true)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        fs::create_dir(&root)?;
        for name in ["A", "B"] {
            fs::write(root.join(name), b"test")?;
        }
        let origin = FolderOrigin::read(&root);
        let partial = Tree::collect(&root, origin, false, &scope, || false, 1, || false)?;
        assert!(partial.limited && partial.listing().entries.len() == 1);
        let expired = Tree::collect(&root, origin, false, &scope, || false, 100, || true)?;
        assert!(expired.limited && expired.listing().entries.is_empty());
        let calls = std::cell::Cell::new(0);
        let result = Tree::scan(&root, origin, false, &scope, || {
            calls.set(calls.get() + 1);
            calls.get() >= 4
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        for name in ["A", "B"] {
            fs::remove_file(root.join(name))?;
        }
        fs::remove_dir(root)
    }
}
