//! What is inside the pinned folders: how many items, and the newest files.
//! One worker per window lists them one after another, and only on disks that
//! stay in the computer. Home keeps the last answers until the next ones come.
use super::*;
use new_win::files::{Entry, FolderOrigin};
use std::{collections::HashMap, sync::atomic::Ordering, time::SystemTime};

/// Home never shows more of them, however much room there is.
pub(super) const NEWEST: usize = 8;

#[derive(Debug, PartialEq)]
pub(crate) struct Recent {
    pub(super) item: Item,
    pub(super) modified: SystemTime,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Contents {
    pub(super) count: usize,
    /// The latest first.
    pub(super) newest: Vec<Recent>,
}

/// One folder that has been read, or nothing after the last of them.
pub(crate) type Answer = Option<(PathBuf, Option<Contents>)>;

impl Contents {
    fn read(path: &Path, token: &Token) -> Option<Self> {
        // Any other disk can be asleep or away, also one behind a link.
        if !matches!(FolderOrigin::read(path), FolderOrigin::Local(_)) {
            return None;
        }
        let listing = Listing::read(path, || cancelled(token)).ok()?;
        Some(Self::of(path, &listing))
    }

    fn of(path: &Path, listing: &Listing) -> Self {
        let mut count = 0;
        let mut files = Vec::new();
        for (n, entry) in listing.entries.iter().enumerate() {
            if entry.hidden || entry.system {
                continue;
            }
            count += 1;
            if let Some(modified) = entry.modified.filter(|_| is_work(entry)) {
                files.push((modified, n));
            }
        }
        files.sort_unstable_by(|a, b| b.cmp(a));
        let newest = files.into_iter().filter_map(|(modified, n)| {
            let item = local::Listed::new(path, listing, n)?.item()?;
            Some(Recent { item, modified })
        });
        Self {
            count,
            newest: newest.take(NEWEST).collect(),
        }
    }
}

/// A file somebody could have worked on. Programs write their settings to
/// names with a dot in front, some of them every minute.
fn is_work(entry: &Entry) -> bool {
    let own = entry.name.as_encoded_bytes().starts_with(b".");
    !entry.folder && !entry.link && !own && !matches!(entry.extension(), "lnk" | "ini")
}

#[derive(Default)]
pub(crate) struct Folders {
    /// Nothing is known about a folder on another kind of disk.
    known: HashMap<PathBuf, Option<Contents>>,
    /// All of them were read once. The newest file is unknown before that.
    whole: bool,
    /// The answers can be old.
    stale: bool,
    /// Another program was in front, and files change mostly there.
    pub(crate) away: bool,
    job: Option<Token>,
    /// Tests count the jobs of a window, so most of them do without this one.
    #[cfg(test)]
    pub(crate) live: bool,
}

impl Folders {
    pub(crate) fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub(in crate::workspace::files) fn expire(&mut self) {
        if let Some(job) = &self.job {
            job.store(true, Ordering::Relaxed);
        }
        self.stale = true;
    }

    /// Nothing for a folder that has not been read yet.
    pub(super) fn get(&self, path: &Path) -> Option<Option<&Contents>> {
        self.known.get(path).map(Option::as_ref)
    }

    /// The newest files of these folders, each with the folder it is in.
    pub(super) fn newest<'a>(&'a self, pins: &'a [Link]) -> Vec<(&'a Recent, &'a Link)> {
        if !self.whole {
            return Vec::new();
        }
        let mut found: Vec<_> = pins
            .iter()
            .filter_map(|pin| Some((pin, self.get(pin.path())??)))
            .flat_map(|(pin, inside)| inside.newest.iter().map(move |file| (file, pin)))
            .collect();
        found.sort_by_key(|(file, _)| std::cmp::Reverse(file.modified));
        found.truncate(NEWEST);
        found
    }
}

impl Drop for Folders {
    fn drop(&mut self) {
        cancel(&mut self.job);
    }
}

impl Files {
    pub(in crate::workspace::files) fn watch_home(&mut self, win: &Window) {
        if !sizes::in_front(win) {
            self.folders.away = true;
        } else if self.folders.away && self.can_replace_list(win) {
            self.folders.away = false;
            self.renew_folders();
        }
    }

    /// The old answers stay on screen until the new ones come.
    pub(in crate::workspace::files) fn renew_folders(&mut self) {
        if self.cards_visible() && self.pane().is_home() {
            self.folders.expire();
            self.read_folders();
        }
    }

    pub(super) fn read_folders(&mut self) {
        if self.folders.busy() || self.saved.busy() {
            return;
        }
        #[cfg(test)]
        if !self.folders.live {
            return;
        }
        let pins = self.saved.links(CollectionPage::Home).iter();
        let mut paths: Vec<_> = pins.map(|pin| pin.path().to_owned()).collect();
        // Windows may have no place for one of its folders.
        paths.retain(|path| !path.as_os_str().is_empty());
        let folders = &mut self.folders;
        folders.known.retain(|path, _| paths.contains(path));
        paths.retain(|path| folders.stale || !folders.known.contains_key(path));
        if paths.is_empty() {
            return;
        }
        let token = Token::default();
        let worker = token.clone();
        let send = self.jobs.sender();
        if self.jobs.submit(move || {
            for path in paths {
                if cancelled(&worker) {
                    break;
                }
                let inside = Contents::read(&path, &worker);
                send(Reply::Folder(worker.clone(), Some((path, inside))));
            }
            Reply::Folder(worker, None)
        }) {
            self.folders.job = Some(token);
            self.folders.stale = false;
        }
    }

    pub(crate) fn folder_ready(&mut self, win: &Window, token: &Token, answer: Answer) {
        let job = self.folders.job.as_ref();
        if !job.is_some_and(|job| Arc::ptr_eq(job, token)) {
            return;
        }
        let visible = self.cards_visible() && self.pane().is_home() && !win.minimized();
        let Some((path, inside)) = answer else {
            self.folders.job = None;
            self.folders.whole |= !cancelled(token);
            if visible {
                // The newest files come below the cards, and the pins may
                // have changed while this job was running.
                self.layout_cards(win, self.area(win));
                self.detail(win);
            }
            return;
        };
        if cancelled(token) {
            return;
        }
        self.folders.known.insert(path.clone(), inside);
        if visible {
            for (n, row) in self.visible_cards() {
                if row.target.path() == path {
                    self.draw_card(win, n, row);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Duration};
    use windows::{
        Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, SetFileAttributesW},
        core::HSTRING,
    };

    #[test]
    fn a_folder_counts_visible_items_and_offers_only_files_of_the_user() -> Result<()> {
        let root = std::env::temp_dir().join(format!("nw-inside-{}", std::process::id()));
        fs::create_dir_all(root.join("Folder"))?;
        let hour = |n: u64| SystemTime::UNIX_EPOCH + Duration::from_hours(400_000 + n);
        for n in 0..10 {
            let file = fs::File::create(root.join(format!("{n}.txt")))?;
            file.set_modified(hour(n))?;
        }
        // All of these are newer than the files above.
        for name in ["App.LNK", "setup.ini", "hidden.txt"] {
            fs::File::create(root.join(name))?;
        }
        let hidden = HSTRING::from(root.join("hidden.txt").as_path());
        unsafe { SetFileAttributesW(&hidden, FILE_ATTRIBUTE_HIDDEN) }?;
        let token = Token::default();
        let inside = Contents::read(&root, &token);
        let empty = Contents::read(&root.join("Folder"), &token);
        let missing = Contents::read(&root.join("missing"), &token);
        cancel(&mut Some(token.clone()));
        let stopped = Contents::read(&root, &token);
        fs::remove_dir_all(&root)?;

        let inside = inside.unwrap();
        assert_eq!(inside.count, 13);
        let names = inside.newest.iter().map(|file| file.item.path());
        let expected = (2..10).rev().map(|n| root.join(format!("{n}.txt")));
        assert!(names.eq(expected));
        assert_eq!(inside.newest[0].modified, hour(9));
        let empty = empty.unwrap();
        assert!(empty.count == 0 && empty.newest.is_empty());
        assert_eq!((missing, stopped), (None, None));
        Ok(())
    }
}
