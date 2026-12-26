//! Only files that have a copy, each beside its copies. Sizes tell most files
//! apart, then the ends of files, and only what is left is read as a whole.
use super::*;
use new_win::files::Entry;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Mutex, Weak,
        atomic::{AtomicUsize, Ordering},
    },
    time::SystemTime,
};

type Digest = [u8; 32];
/// Files as they were when they were read: the digest of the ends and of the
/// whole file. After a change only new files are read.
type Known = Mutex<HashMap<PathBuf, (u64, Option<SystemTime>, [Option<Digest>; 2])>>;

pub(super) enum News {
    /// How many files of how many are compared.
    Seen(usize, usize),
    Found {
        /// Rows with the same contents, most wasted space first.
        groups: Vec<Vec<usize>>,
        skipped: usize,
    },
}

#[derive(Default)]
pub(super) struct Same {
    /// The number of its group for every row of the listing.
    groups: HashMap<usize, u32>,
    listing: Weak<Listing>,
    /// What the last search was about: the listing, hidden and system files.
    asked: Option<(Weak<Listing>, bool, bool)>,
    /// What all copies but one of each file take.
    spare: u64,
    seen: (usize, usize),
    skipped: usize,
    reading: Option<Token>,
    known: Arc<Known>,
}

impl Drop for Same {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Same {
    fn stop(&mut self) {
        if let Some(token) = self.reading.take() {
            token.store(true, Ordering::Relaxed);
        }
    }

    pub(super) fn reading(&self) -> bool {
        self.reading.is_some()
    }

    /// For another pane with the same files. One that still reads belongs only
    /// to its own pane.
    pub(super) fn duplicate(&self) -> Option<Box<Self>> {
        (!self.reading()).then(|| {
            Box::new(Self {
                groups: self.groups.clone(),
                listing: self.listing.clone(),
                asked: self.asked.clone(),
                spare: self.spare,
                seen: self.seen,
                skipped: self.skipped,
                reading: None,
                known: self.known.clone(),
            })
        })
    }

    /// Leaves the rows with copies, the groups one after another.
    pub(super) fn arrange(&self, listing: &Arc<Listing>, rows: &mut Vec<usize>) {
        if !self.listing.ptr_eq(&Arc::downgrade(listing)) {
            return rows.clear();
        }
        rows.retain(|row| self.groups.contains_key(row));
        rows.sort_by_key(|row| self.groups[row]);
    }

    fn take(&mut self, listing: &Listing, groups: Vec<Vec<usize>>) {
        let size = |row: usize| listing.entries[row].size.unwrap_or(0);
        self.spare = groups
            .iter()
            .map(|group| size(group[0]) * (group.len() as u64 - 1))
            .sum();
        self.groups = (0..)
            .zip(groups)
            .flat_map(|(n, group)| group.into_iter().map(move |row| (row, n)))
            .collect();
    }

    /// The folder was read again. Files that are still there stay on the list
    /// until all of them are compared anew.
    pub(super) fn follow(&mut self, old: &Arc<Listing>, new: &Arc<Listing>, folder: &Path) {
        if !self.listing.ptr_eq(&Arc::downgrade(old)) {
            return;
        }
        let places: HashMap<PathBuf, (u32, &Entry)> = self
            .groups
            .iter()
            .map(|(&row, &group)| (&old.entries[row], group))
            .map(|(entry, group)| (entry.path(folder), (group, entry)))
            .collect();
        let sizes: HashSet<_> = places.values().map(|(_, entry)| entry.size).collect();
        let mut groups: std::collections::BTreeMap<u32, Vec<usize>> = Default::default();
        for (row, entry) in new.entries.iter().enumerate() {
            if sizes.contains(&entry.size)
                && let Some((group, before)) = places.get(&entry.path(folder))
                && (entry.size, entry.modified) == (before.size, before.modified)
            {
                groups.entry(*group).or_default().push(row);
            }
        }
        // The last one of several copies is no copy any more.
        groups.retain(|_, group| group.len() > 1);
        self.take(new, groups.into_values().collect());
        self.listing = Arc::downgrade(new);
    }
}

/// Files that are to go although a copy of each stays: these and those of every
/// group, as the list has them. A list with subfolders does not notice what
/// happens to them.
#[derive(Default)]
pub(super) struct Spared(Vec<[Vec<Then>; 2]>);

/// A file with its size and time in the list.
type Then = (PathBuf, Option<u64>, Option<SystemTime>);

impl Spared {
    /// Whether every file that goes is the same as then and still has a copy.
    pub(super) fn holds(&self) -> bool {
        let same = |(path, size, time): &Then| {
            let there = path.symlink_metadata();
            there.is_ok_and(|m| Some(m.len()) == *size && m.modified().ok() == *time)
        };
        let mut groups = self.0.iter();
        groups.all(|[go, stay]| go.iter().all(same) && stay.iter().any(same))
    }
}

/// Splits every group into smaller ones whose rows have the same key.
fn split<K: Eq + std::hash::Hash>(
    groups: Vec<Vec<usize>>,
    key: impl Fn(usize) -> Option<K>,
) -> Vec<Vec<usize>> {
    let parts = groups.into_iter().flat_map(|group| {
        let mut parts: HashMap<K, Vec<usize>> = HashMap::new();
        for row in group {
            if let Some(key) = key(row) {
                parts.entry(key).or_default().push(row);
            }
        }
        parts.into_values()
    });
    parts.filter(|group| group.len() > 1).collect()
}

fn find(
    listing: &Listing,
    folder: &Path,
    rows: Vec<usize>,
    known: &Known,
    token: &Token,
    tell: impl Fn(News) + Sync,
) -> News {
    let size = |row: usize| listing.entries[row].size.unwrap_or(0);
    let lock = || known.lock().unwrap_or_else(|e| e.into_inner());
    let mut groups = split(vec![rows], |row| Some(size(row)));
    let skipped = AtomicUsize::new(0);
    for (part, ends) in [true, false].into_iter().enumerate() {
        // The ends of a small file are all of it.
        let whole = |row: usize| size(row) <= 2 * local::origin::END;
        let rows: Vec<usize> = groups.iter().flatten().copied().collect();
        let rows: Vec<usize> = rows.into_iter().filter(|&r| ends || !whole(r)).collect();
        let digests = Mutex::new(HashMap::new());
        let read = |row: usize| {
            let entry = &listing.entries[row];
            let path = entry.path(folder);
            let seen = (size(row), entry.modified);
            let old = lock()
                .get(&path)
                .filter(|k| (k.0, k.1) == seen)
                .map(|k| k.2);
            let mut both = old.unwrap_or_default();
            if both[part].is_none() {
                both[part] = local::origin::digest(&path, ends, || !cancelled(token)).ok();
                lock().insert(path, (seen.0, seen.1, both));
            }
            match both[part] {
                Some(digest) => {
                    let mut digests = digests.lock().unwrap_or_else(|e| e.into_inner());
                    digests.insert(row, digest);
                }
                None => {
                    skipped.fetch_add(1, Ordering::Relaxed);
                }
            }
        };
        let all = rows.len();
        inside::each(&rows, token, read, |seen| tell(News::Seen(seen, all)));
        let digests = digests.into_inner().unwrap_or_else(|e| e.into_inner());
        groups = split(groups, |row| match digests.get(&row) {
            Some(digest) => Some(*digest),
            None => (!ends && whole(row)).then_some([0; 32]),
        });
    }
    // One file under several names has no copy, and it takes its space once.
    groups.retain_mut(|group| {
        let mut objects = HashSet::new();
        group.sort_unstable();
        let object = |row: usize| listing.entries[row].object();
        group.retain(|&row| object(row).is_none_or(|id| objects.insert(id)));
        group.len() > 1
    });
    groups.sort_by_key(|group| {
        let spare = size(group[0]) * (group.len() as u64 - 1);
        (std::cmp::Reverse(spare), group[0])
    });
    News::Found {
        groups,
        skipped: skipped.into_inner(),
    }
}

impl Pane {
    pub(super) fn same_status(&self, win: &Window) -> Option<String> {
        let same = self.same.as_ref()?;
        if same.reading() && self.view.len() == 0 {
            let (seen, all) = same.seen;
            let text = win.tr("Comparing files", "Порівнюю файли");
            return Some(match all {
                0 => format!("{text}…"),
                _ => format!("{text}: {seen} {} {all}", win.tr("of", "із")),
            });
        }
        let mut text = format!(
            "{} {}   ·   {} {}",
            win.tr("Same files:", "Однакових файлів:"),
            self.view.len(),
            win.tr("Extra copies take", "Зайві копії займають"),
            bytes(same.spare, win.uk()),
        );
        if same.skipped > 0 {
            let skipped = win.tr("Could not read", "Не прочитано");
            text += &format!("   ·   {skipped} {}", same.skipped);
        }
        Some(text + &self.unsearched(win))
    }
}

impl Pane {
    /// Where all files of a group are chosen, none was meant to stay.
    pub(super) fn spared(&self) -> Spared {
        let Some(same) = &self.same else {
            return Spared::default();
        };
        let rows = self.selection.rows.iter().copied().chain(self.selected());
        let chosen: HashSet<_> = rows.filter_map(|row| self.view.index(row)).collect();
        let entries = &self.current_listing().entries;
        let mut groups: HashMap<u32, [Vec<_>; 2]> = HashMap::new();
        for (row, group) in &same.groups {
            let entry = &entries[*row];
            let path = entry.path(&self.location.path);
            let part = usize::from(!chosen.contains(row));
            let file = (path, entry.size, entry.modified);
            groups.entry(*group).or_default()[part].push(file);
        }
        let mut groups: Vec<_> = groups.into_values().collect();
        groups.retain(|group| group.iter().all(|part| !part.is_empty()));
        Spared(groups)
    }
}

impl Files {
    pub(super) fn toggle_same(&mut self, win: &Window) {
        self.finish_filter(win);
        let pane = self.pane();
        if pane.is_page() || self.preview.is_some() || !pane.ready() {
            return;
        }
        self.stop_size(win);
        let id = self.list();
        let pane = self.pane_mut();
        pane.message.clear();
        pane.top = win.first_row(id);
        pane.toggle_same();
        pane.rebuild();
        pane.render_table(win, id);
        self.layout(win);
        self.dispatch_same(win, self.tab().active);
    }

    /// Selects all but one of each group. The shortest name stays: "name (2)"
    /// and "name — copy" stand above "name", but they are the extra ones.
    pub(super) fn select_extra(&mut self, win: &Window) {
        self.finish_filter(win);
        let id = self.list();
        let pane = self.pane_mut();
        let Some(same) = pane.same.as_ref().filter(|_| pane.view.multiple()) else {
            return;
        };
        let group = |row: usize| same.groups.get(&pane.view.index(row)?);
        let length = |row: usize| pane.view.entry(row).map(|entry| entry.name.len());
        let mut stays: HashMap<_, usize> = HashMap::new();
        for row in 0..pane.view.len() {
            let best = stays.entry(group(row)).or_insert(row);
            if length(row) < length(*best) {
                *best = row;
            }
        }
        let extra = |&row: &usize| group(row).is_some() && stays.get(&group(row)) != Some(&row);
        let rows: Vec<_> = (0..pane.view.len()).filter(extra).collect();
        let focus = rows.first().copied();
        pane.set_selection(Selection {
            rows,
            focus,
            mark: focus,
        });
        pane.render_selection(win, id, true);
        self.stop_size(win);
        self.panel.reset();
        self.schedule_size(win);
        self.detail(win);
    }

    pub(super) fn dispatch_same(&mut self, win: &Window, n: usize) {
        let pane = &self.tab().panes[n];
        let Some(same) = pane.same.as_ref().filter(|_| pane.ready()) else {
            return;
        };
        let listing = pane.current_listing().clone();
        let (hidden, system) = (pane.hidden, pane.system);
        let now = Arc::downgrade(&listing);
        if let Some((asked, h, s)) = &same.asked
            && (*h, *s) == (hidden, system)
            && asked.ptr_eq(&now)
        {
            return;
        }
        let folder = pane.location.path.clone();
        let known = same.known.clone();
        let token = Token::default();
        let task = token.clone();
        let send = self.jobs.sender();
        let started = self.jobs.submit(move || {
            let compared = |e: &Entry| {
                !(e.folder || e.link || e.size.is_none_or(|size| size == 0))
                    && (hidden || !e.hidden)
                    && (system || !e.system)
            };
            let rows = (0..listing.entries.len()).filter(|&i| compared(&listing.entries[i]));
            let tell = |news| send(Reply::Same(task.clone(), news));
            let news = find(&listing, &folder, rows.collect(), &known, &task, tell);
            Reply::Same(task.clone(), news)
        });
        if let Some(same) = &mut self.tab_mut().panes[n].same {
            same.stop();
            same.asked = Some((now, hidden, system));
            same.seen = (0, 0);
            same.reading = started.then_some(token);
        }
        self.detail(win);
    }

    pub(super) fn same_ready(&mut self, win: &Window, token: &Token, news: News) {
        let (active, shown) = (self.active, self.tab().active);
        let ours = |same: &Same| {
            let reading = same.reading.as_ref();
            reading.is_some_and(|reading| Arc::ptr_eq(reading, token))
        };
        let mut panes = self.tabs.iter_mut().enumerate().flat_map(|(t, tab)| {
            let panes = tab.panes.iter_mut().enumerate();
            panes.map(move |(i, pane)| (t, i, pane))
        });
        let Some((t, i, pane)) = panes.find(|(.., pane)| pane.same.as_deref().is_some_and(ours))
        else {
            return;
        };
        let listing = pane.current_listing().clone();
        let Some(same) = &mut pane.same else {
            return;
        };
        // The folder was read again meanwhile, and another search follows.
        let about = |asked: &(Weak<Listing>, bool, bool)| asked.0.ptr_eq(&Arc::downgrade(&listing));
        if !same.asked.as_ref().is_some_and(about) {
            return;
        }
        let id = LIST + i as u16;
        match news {
            News::Seen(seen, all) => same.seen = (seen, all),
            News::Found { groups, skipped } => {
                same.reading = None;
                same.skipped = skipped;
                same.listing = Arc::downgrade(&listing);
                same.take(&listing, groups);
                if t == active {
                    pane.top = win.first_row(id);
                }
                pane.found_more();
                if t == active {
                    pane.render_table(win, id);
                    self.layout(win);
                }
            }
        }
        if t == active && i == shown {
            self.detail(win);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn settle(f: &mut Files, win: &Window, done: impl Fn(&Files) -> bool) {
        for _ in 0..200 {
            f.ready(win);
            if done(f) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the files were not compared");
    }

    fn names(f: &Files) -> Vec<String> {
        let view = &f.pane().view;
        (0..view.len()).map(|row| view.value(row, 0)).collect()
    }

    #[test]
    fn copies_stand_together_and_all_but_one_can_be_selected() -> Result<()> {
        let root = std::env::temp_dir().join(format!("nw-same-{}", std::process::id()));
        fs::create_dir_all(root.join("more")).unwrap();
        // Large files differ only in the middle, where the first look does not reach.
        let large = |middle: u8| {
            let mut bytes = vec![7; 3 * local::origin::END as usize];
            let half = bytes.len() / 2;
            bytes[half] = middle;
            bytes
        };
        for (name, bytes) in [
            ("a.txt", b"one".to_vec()),
            ("b.txt", b"two".to_vec()),
            ("a — copy.txt", b"one".to_vec()),
            ("empty 1.txt", vec![]),
            ("empty 2.txt", vec![]),
            ("large 1.bin", large(1)),
            ("large 2.bin", large(2)),
            ("large 3.bin", large(1)),
            ("more/two.txt", b"two".to_vec()),
        ] {
            fs::write(root.join(name), bytes).unwrap();
        }
        // Another name of the same file takes no space.
        fs::hard_link(root.join("b.txt"), root.join("b too.txt")).unwrap();
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1200, 700)?;
        let mut f = Files::new(&mut win, root.clone(), vec![])?;
        f.search_store = Some(new_win::start::scope::Store(root.join("none")));
        f.sync(&win);
        f.initial_read(&win, None, None);
        settle(&mut f, &win, |f| f.pane().ready());
        let all = f.pane().view.len();
        let compared = |f: &Files| {
            let same = f.pane().same.as_ref();
            same.is_none_or(|same| !same.reading()) && f.pane().ready()
        };
        f.toggle_same(&win);
        assert!(f.empty_state(&win).is_none());
        settle(&mut f, &win, compared);
        let here = ["large 1.bin", "large 3.bin", "a — copy.txt", "a.txt"];
        assert_eq!(names(&f), here);
        let status = f.pane().same_status(&win).unwrap();
        assert!(
            status.starts_with("Same files: 4") && status.contains("192"),
            "{status}"
        );
        f.select_extra(&win);
        assert_eq!(f.pane().selection.rows, [1, 2]);
        // Another pane is about the same, and not a folder with fewer files.
        let other = f.pane().duplicate();
        assert!(other.view.len() == 4 && other.same_status(&win).is_some());
        f.toggle_same(&win);
        f.toggle_same(&win);
        let other = f.pane().duplicate();
        assert!(other.view.len() == all && other.same.is_none());
        settle(&mut f, &win, compared);

        // In the other order another copy is the first one.
        let sort = Sort {
            column: Column::Name,
            descending: true,
        };
        f.apply_sort(&win, sort);
        let back = ["large 3.bin", "large 1.bin", "a.txt", "a — copy.txt"];
        assert_eq!(names(&f), back);
        f.apply_sort(&win, Sort::default());

        // A deleted copy leaves together with the last one of its kind.
        fs::remove_file(root.join("a.txt")).unwrap();
        f.action(&win, REFRESH);
        settle(&mut f, &win, |f| f.pane().ready());
        settle(&mut f, &win, compared);
        assert_eq!(names(&f), here[..2]);

        // Copies in subfolders are found too.
        f.toggle_search(&win);
        settle(&mut f, &win, |f| f.pane().ready());
        settle(&mut f, &win, compared);
        assert_eq!(names(&f).len(), 4);

        // The copy that would stay is gone, and this list cannot know it.
        f.select_extra(&win);
        let pane = f.pane();
        let chosen = pane.selection.rows.iter();
        let chosen = chosen.map(|&row| pane.view.entry(row).unwrap().path(&root));
        let chosen: Vec<PathBuf> = chosen.collect();
        assert!(chosen.len() == 2 && pane.spared().holds());
        let stays = root.join("large 1.bin");
        assert!(!chosen.contains(&stays));
        fs::rename(&stays, root.join("gone")).unwrap();
        f.change_files(&win, operations::RECYCLE);
        settle(&mut f, &win, |f| f.operations.idle());
        assert!(chosen.iter().all(|path| path.exists()));
        settle(&mut f, &win, |f| f.pane().ready());
        fs::rename(root.join("gone"), &stays).unwrap();

        f.clear_filter(&win);
        settle(&mut f, &win, |f| f.pane().ready());
        assert!(f.pane().same.is_none());
        assert_eq!(f.pane().view.len(), all - 1);
        drop(f);
        fs::remove_dir_all(root).unwrap();
        Ok(())
    }
}
