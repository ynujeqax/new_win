//! What takes the room in a folder: its whole tree by size. What is too small
//! to be seen in a picture of the tree is only counted.
use super::*;
use crate::files::{KindFilter, directory};
use std::{
    path::PathBuf,
    sync::{
        Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

/// What a file is for, as its ending tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    Video,
    Images,
    Audio,
    Documents,
    Archives,
    Programs,
    Other,
}

impl Use {
    pub const ALL: [Self; 7] = [
        Self::Video,
        Self::Images,
        Self::Audio,
        Self::Documents,
        Self::Archives,
        Self::Programs,
        Self::Other,
    ];

    fn of(name: &[u16]) -> Self {
        const MOST: usize = 8;
        let dot = name.iter().rposition(|&c| c == u16::from(b'.'));
        let ending = dot.map_or(&[][..], |dot| &name[dot + 1..]);
        let mut small = [0; MOST];
        if ending.is_empty() || ending.len() > MOST {
            return Self::Other;
        }
        for (to, &c) in small.iter_mut().zip(ending) {
            let Ok(c) = u8::try_from(c) else {
                return Self::Other;
            };
            *to = c.to_ascii_lowercase();
        }
        let Ok(ending) = std::str::from_utf8(&small[..ending.len()]) else {
            return Self::Other;
        };
        match KindFilter::named(ending) {
            KindFilter::Video => Self::Video,
            KindFilter::Images => Self::Images,
            KindFilter::Audio => Self::Audio,
            KindFilter::Documents => Self::Documents,
            KindFilter::Archives => Self::Archives,
            _ if matches!(
                ending,
                "exe" | "dll" | "msi" | "sys" | "msix" | "appx" | "ocx"
            ) =>
            {
                Self::Programs
            }
            _ => Self::Other,
        }
    }
}

/// How much of a folder each use takes, in the order of `Use::ALL`.
pub type Shares = [u64; Use::ALL.len()];

#[derive(Debug)]
pub struct Node {
    pub name: OsString,
    pub bytes: u64,
    pub what: What,
}

#[derive(Debug)]
pub enum What {
    File(Use),
    Folder(Box<Inside>),
}

#[derive(Debug, Default)]
pub struct Inside {
    /// In the folder and in all folders of it.
    pub files: u64,
    pub shares: Shares,
    /// The largest first. The small ones are left out.
    pub all: Vec<Node>,
}

impl Node {
    pub fn inside(&self) -> Option<&Inside> {
        match &self.what {
            What::Folder(inside) => Some(inside),
            What::File(_) => None,
        }
    }
}

#[derive(Debug)]
pub struct Space {
    pub root: Node,
    /// Folders without access, links and files that are only in the cloud.
    pub skipped: u64,
}

/// A part of all that is kept has this many equal ones. On a map of a large
/// window that is less than two pixels, so a small folder of it can still be
/// opened as a map of its own.
const FINE: u64 = 200_000;
/// Files of one folder. A map has no room for more.
const MOST: usize = 2_000;

#[derive(Default)]
struct Folder {
    parent: usize,
    name: OsString,
    bytes: u64,
    files: u64,
    shares: Shares,
    large: Vec<Node>,
    skipped: u64,
    children: Vec<OsString>,
}

#[derive(Default)]
struct Work {
    /// The place in `folders` and the path.
    waiting: Vec<(usize, PathBuf)>,
    folders: Vec<Folder>,
    busy: usize,
    bytes: u64,
    failed: Option<io::Error>,
}

fn lock(work: &Mutex<Work>) -> MutexGuard<'_, Work> {
    work.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The whole tree, without a limit in time. `seen` counts its files on the way.
/// Never follows junctions, offline items or links to folders, as `size`.
pub fn space(
    path: &Path,
    seen: &AtomicU64,
    cancel: impl Fn() -> bool + Sync,
) -> io::Result<Space> {
    validate(path, true)?;
    let name = path.file_name().unwrap_or(path.as_os_str()).to_owned();
    let root = Folder {
        name,
        ..Default::default()
    };
    let work = Mutex::new(Work {
        waiting: vec![(0, path.to_owned())],
        folders: vec![root],
        ..Default::default()
    });
    let more = Condvar::new();
    let hands = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 4));
    std::thread::scope(|scope| {
        for _ in 1..hands {
            let help = || help(&work, &more, seen, &cancel);
            let _ = std::thread::Builder::new().spawn_scoped(scope, help);
        }
        help(&work, &more, seen, &cancel);
    });
    let work = work.into_inner().unwrap_or_else(PoisonError::into_inner);
    match work.failed {
        Some(error) => Err(error),
        None => Ok(grown(work.folders, work.bytes)),
    }
}

/// Takes folders until none is left, together with other threads.
fn help(work: &Mutex<Work>, more: &Condvar, seen: &AtomicU64, cancel: &(impl Fn() -> bool + Sync)) {
    let mut now = lock(work);
    loop {
        if now.failed.is_some() {
            return;
        }
        let Some((at, path)) = now.waiting.pop() else {
            if now.busy == 0 {
                more.notify_all();
                return;
            }
            now = more.wait(now).unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        now.busy += 1;
        let least = now.bytes / FINE;
        drop(now);
        let read = look(&path, least, cancel);
        now = lock(work);
        now.busy -= 1;
        match read {
            Ok(mut found) => {
                seen.fetch_add(found.files, Relaxed);
                now.bytes += found.bytes;
                for name in std::mem::take(&mut found.children) {
                    let place = now.folders.len();
                    now.waiting.push((place, path.join(&name)));
                    now.folders.push(Folder {
                        parent: at,
                        name,
                        ..Default::default()
                    });
                }
                let folder = &mut now.folders[at];
                (found.parent, found.name) = (folder.parent, std::mem::take(&mut folder.name));
                *folder = found;
            }
            // Without the first folder there is nothing to show.
            Err(error) if at == 0 || error.kind() == io::ErrorKind::Interrupted => {
                now.failed = Some(error);
            }
            Err(_) => now.folders[at].skipped = 1,
        }
        more.notify_all();
    }
}

/// One folder without the folders in it. Only files of `least` bytes and more
/// keep their names.
fn look(path: &Path, least: u64, cancel: &impl Fn() -> bool) -> io::Result<Folder> {
    let mut found = Folder::default();
    let mut add = |flags: u32, length: u64, name: &[u16]| {
        if cancel() {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        if flags & SKIP != 0 {
            found.skipped += 1;
        } else if flags & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
            found.children.push(OsString::from_wide(name));
        } else {
            let of = Use::of(name);
            found.files += 1;
            found.bytes += length;
            found.shares[of as usize] += length;
            if length > least {
                found.large.push(Node {
                    name: OsString::from_wide(name),
                    bytes: length,
                    what: What::File(of),
                });
            }
        }
        Ok(())
    };
    if cancel() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let handle = directory::open(path)?;
    // Something else can have taken its place.
    if handle.metadata()?.file_attributes() & SKIP != 0 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let known = directory::each(&handle, |row, name| {
        let length = u64::try_from(row.EndOfFile).map_err(|_| io::ErrorKind::InvalidData)?;
        add(row.FileAttributes, length, name)
    })?;
    if !known {
        // This driver has no such records.
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let name: Vec<u16> = entry.file_name().encode_wide().collect();
            add(meta.file_attributes(), meta.len(), &name)?;
        }
    }
    if found.large.len() > MOST {
        found.large.sort_unstable_by(larger);
        found.large.truncate(MOST);
        found.large.shrink_to_fit();
    }
    Ok(found)
}

fn larger(a: &Node, b: &Node) -> std::cmp::Ordering {
    b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name))
}

/// Every folder comes after the one that it is in, so from the end each has
/// all of its own when its turn comes.
fn grown(mut folders: Vec<Folder>, bytes: u64) -> Space {
    let least = bytes / FINE;
    let mut skipped = 0;
    loop {
        let Some(folder) = folders.pop() else {
            unreachable!("the first folder ends the loop");
        };
        skipped += folder.skipped;
        let mut all = folder.large;
        all.retain(|node| node.bytes > least);
        all.sort_unstable_by(larger);
        all.shrink_to_fit();
        let inside = Inside {
            files: folder.files,
            shares: folder.shares,
            all,
        };
        let Some(parent) = folders.get_mut(folder.parent) else {
            let root = Node {
                name: folder.name,
                bytes: folder.bytes,
                what: What::Folder(Box::new(inside)),
            };
            return Space { root, skipped };
        };
        parent.bytes += folder.bytes;
        parent.files += inside.files;
        for (all, own) in parent.shares.iter_mut().zip(inside.shares) {
            *all += own;
        }
        if folder.bytes > least {
            parent.large.push(Node {
                name: folder.name,
                bytes: folder.bytes,
                what: What::Folder(Box::new(inside)),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_has_the_sums_of_all_and_only_what_can_be_seen() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-space-{}", std::process::id()));
        let deep = root.join("Фільми").join("old");
        fs::create_dir_all(&deep)?;
        fs::create_dir(root.join("empty"))?;
        let put = |path: PathBuf, size: usize| fs::write(path, vec![1; size]);
        put(root.join("Фільми").join("a.MKV"), 500_000)?;
        put(deep.join("b.mp4"), 300_000)?;
        put(deep.join("tiny.txt"), 3)?;
        put(root.join("c.zip"), 600_000)?;
        put(root.join("name"), 1_000)?;
        let seen = AtomicU64::new(0);
        let found = space(&root, &seen, || false)?;
        let usual = size(&root, || false)?;
        assert_eq!(found.root.bytes, usual.bytes);
        assert_eq!(found.root.name, root.file_name().unwrap());
        assert_eq!((found.skipped, seen.load(Relaxed)), (0, 5));
        let all = found.root.inside().unwrap();
        assert_eq!(all.files, usual.files as u64);
        assert_eq!(all.shares, [800_000, 0, 0, 3, 600_000, 0, 1_000]);
        let names = |inside: &Inside| {
            let names = inside.all.iter().map(|n| n.name.to_string_lossy());
            names.collect::<Vec<_>>().join(" ")
        };
        // An empty folder and three bytes would not be seen.
        assert_eq!(names(all), "Фільми c.zip name");
        let films = all.all[0].inside().unwrap();
        assert_eq!((films.files, names(films)), (3, "a.MKV old".into()));
        let old = films.all[1].inside().unwrap();
        assert_eq!((old.files, names(old)), (2, "b.mp4".into()));
        assert!(matches!(films.all[0].what, What::File(Use::Video)));

        let stopped = space(&root, &seen, || true).unwrap_err();
        assert_eq!(stopped.kind(), io::ErrorKind::Interrupted);
        assert!(space(&root.join("c.zip"), &seen, || false).is_err());
        fs::remove_dir_all(root)
    }

    #[test]
    fn the_use_of_a_file_is_known_by_its_ending() {
        let of = |name: &str| Use::of(&name.encode_utf16().collect::<Vec<_>>());
        assert_eq!(of("a.b.JPG"), Use::Images);
        assert_eq!(of("song.flac"), Use::Audio);
        assert_eq!(of("report.Docx"), Use::Documents);
        assert_eq!(of("setup.exe"), Use::Programs);
        for other in ["exe", "a.", "", ".", "a.звіт", "a.verylongending"] {
            assert_eq!(of(other), Use::Other, "{other}");
        }
    }
}
