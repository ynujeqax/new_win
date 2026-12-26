//! Atomic single-file writes. A caller doing a read-modify-write keeps
//! the returned file alive across the full transaction.
use std::{
    fs::{self, File},
    io::{self, ErrorKind, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

/// User-only DPAPI files. Each format owns its name, limits and validation.
/// A stale window cannot replace a different or unreadable snapshot.
#[cfg(windows)]
pub struct PrivateStore<T> {
    pub name: &'static str,
    pub lock: &'static str,
    pub limit: u64,
    pub encode: fn(&T) -> String,
    pub decode: fn(&[u8]) -> io::Result<T>,
}

#[cfg(windows)]
impl<T: Default + PartialEq> PrivateStore<T> {
    pub fn load(&self, directory: &Path) -> io::Result<T> {
        use std::io::Read;
        let file = match File::open(directory.join(self.name)) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(T::default()),
            Err(e) => return Err(e),
        };
        let mut bytes = Vec::new();
        file.take(self.limit + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > self.limit {
            return Err(ErrorKind::InvalidData.into());
        }
        (self.decode)(&crate::native::account::unprotect(&bytes)?)
    }

    pub fn save(&self, directory: &Path, previous: &T, next: &T) -> io::Result<()> {
        let _lock = acquire(directory, self.lock)?;
        if self.load(directory)? != *previous {
            return Err(ErrorKind::WouldBlock.into());
        }
        // A path accepted by a window may exceed the on-disk format's
        // limits. Never replace a readable snapshot with one we cannot load.
        let plain = (self.encode)(next);
        if plain.len() as u64 > self.limit || (self.decode)(plain.as_bytes())? != *next {
            return Err(ErrorKind::InvalidData.into());
        }
        let data = crate::native::account::protect(plain.as_bytes())?;
        if data.len() as u64 > self.limit {
            return Err(ErrorKind::InvalidData.into());
        }
        replace(&directory.join(self.name), &data)
    }

    /// Puts a file that cannot be read out of the way, so that a new one can
    /// begin and nothing is lost for good.
    pub fn set_aside(&self, directory: &Path) -> io::Result<()> {
        let _lock = acquire(directory, self.lock)?;
        let aside = directory.join(format!("{}.damaged", self.name));
        fs::rename(directory.join(self.name), aside)
    }
}

/// Data that has one private file of its own.
#[cfg(windows)]
pub trait Saved: Clone + Default + PartialEq {
    const FILE: PrivateStore<Self>;
}

/// The folder and what its file held after the last successful access. Clones
/// share it, so a save from a worker and the last one on exit follow each other.
/// The number is the turn of the newest save.
#[cfg(windows)]
#[derive(Clone)]
pub struct Shared<T>(std::sync::Arc<(std::sync::Mutex<(std::path::PathBuf, T)>, AtomicU64)>);

#[cfg(windows)]
impl<T: Saved> Shared<T> {
    pub fn new(directory: std::path::PathBuf) -> Self {
        let state = std::sync::Mutex::new((directory, T::default()));
        Self(std::sync::Arc::new((state, AtomicU64::new(0))))
    }

    pub fn load(&self) -> io::Result<T> {
        let mut state = self.0.0.lock().map_err(|_| ErrorKind::Other)?;
        state.1 = T::FILE.load(&state.0)?;
        Ok(state.1.clone())
    }

    /// Writes what the file says after `edit`. A damaged one is set aside, but
    /// not one that another program holds or the disk does not give now.
    pub fn change(&self, edit: impl FnOnce(&mut T)) -> io::Result<T> {
        let mut data = match self.load() {
            Err(e) if damaged(&e) => {
                let mut state = self.0.0.lock().map_err(|_| ErrorKind::Other)?;
                T::FILE.set_aside(&state.0)?;
                state.1 = T::default();
                T::default()
            }
            data => data?,
        };
        edit(&mut data);
        self.save(&data)?;
        Ok(data)
    }

    /// Taken before a worker starts, see `save_in`.
    pub fn turn(&self) -> u64 {
        self.0.1.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn save(&self, next: &T) -> io::Result<()> {
        let saved = self.save_in(self.turn(), next);
        saved.map(|_| ()).map_err(|(error, _)| error)
    }

    /// A worker that comes after a newer save or a clearing leaves the file alone.
    /// That is false: the answer for the newer one tells how things are.
    /// A failure also says when the file was last written, see `written`.
    pub fn save_in(&self, turn: u64, next: &T) -> Result<bool, (io::Error, Option<u64>)> {
        self.write(turn, next)
            .map_err(|error| (error, self.written()))
    }

    fn write(&self, turn: u64, next: &T) -> io::Result<bool> {
        let mut state = self.0.0.lock().map_err(|_| ErrorKind::Other)?;
        if state.1 == *next {
            return Ok(true);
        }
        if self.0.1.load(Ordering::SeqCst) != turn {
            return Ok(false);
        }
        T::FILE.save(&state.0, &state.1, next)?;
        state.1 = next.clone();
        Ok(true)
    }

    /// What the file takes on the disk.
    pub fn size(&self) -> u64 {
        self.metadata().map_or(0, |m| m.len())
    }

    /// When the file was last written, in seconds since 1970.
    pub fn written(&self) -> Option<u64> {
        let time = self.metadata()?.modified().ok()?;
        let time = time.duration_since(std::time::UNIX_EPOCH);
        time.ok().map(|t| t.as_secs())
    }

    fn metadata(&self) -> Option<fs::Metadata> {
        let file = self.0.0.lock().ok()?.0.join(T::FILE.name);
        fs::metadata(file).ok()
    }

    /// Starts again with `next`. Also works when the file can no longer be read.
    pub fn clear(&self, next: T) -> io::Result<T> {
        let mut state = self.0.0.lock().map_err(|_| ErrorKind::Other)?;
        self.turn();
        {
            let _lock = acquire(&state.0, T::FILE.lock)?;
            match fs::remove_file(state.0.join(T::FILE.name)) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
                _ => state.1 = T::default(),
            }
        }
        if next != state.1 {
            T::FILE.save(&state.0, &state.1, &next)?;
            state.1 = next.clone();
        }
        Ok(next)
    }
}

/// Whether the same can succeed a moment later: another window writes now, or
/// Windows denies access to a file or a part of it that is open elsewhere.
#[cfg(windows)]
pub(crate) fn in_use(error: &io::Error) -> bool {
    error.kind() == ErrorKind::WouldBlock || matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

/// Whether the file itself has something else than expected, or this user can no
/// longer decrypt it. Windows gives a number to every failure of a disk.
#[cfg(windows)]
pub(crate) fn damaged(error: &io::Error) -> bool {
    let kinds = [ErrorKind::InvalidData, ErrorKind::Other];
    kinds.contains(&error.kind()) && error.raw_os_error().is_none()
}

pub(crate) fn acquire(directory: &Path, name: &str) -> io::Result<File> {
    fs::create_dir_all(directory)?;
    let lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join(name))?;
    lock.try_lock()?;
    Ok(lock)
}

pub(crate) fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let (temp, mut file) = loop {
        let n = SERIAL.fetch_add(1, Ordering::Relaxed);
        let temp = path.with_file_name(format!(".writing-{}-{n}.tmp", std::process::id()));
        match File::create_new(&temp) {
            Ok(file) => break (temp, file),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        // Only the temporary file we created is disposable.
        let _ = fs::remove_file(temp);
    }
    result
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::tracking::{Store, Tracking};
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn a_late_save_never_replaces_a_newer_one_and_a_failed_one_can_be_repeated() -> io::Result<()> {
        let folder = std::env::temp_dir().join(format!("nw-turns-{}", std::process::id()));
        let store = Store::new(folder.clone());
        let kept = |days| Tracking {
            days,
            ..Default::default()
        };
        assert_eq!(store.written(), None);
        let late = store.turn();
        store.save(&kept(7))?;
        assert!(matches!(store.save_in(late, &kept(1)), Ok(false)));
        assert_eq!(Store::new(folder.clone()).load()?, kept(7));
        let late = store.turn();
        store.clear(Tracking::default())?;
        assert!(matches!(store.save_in(late, &kept(7)), Ok(false)));
        assert_eq!(Store::new(folder.clone()).load()?, Tracking::default());

        // The file cannot be replaced while another program holds it.
        store.save(&kept(7))?;
        let written = store.written();
        let file = folder.join(<Tracking as Saved>::FILE.name);
        let held = File::options().read(true).share_mode(1).open(&file)?;
        let failed = store.save_in(store.turn(), &kept(1));
        assert_eq!(failed.unwrap_err().1, written);
        assert_eq!(fs::read_dir(&folder)?.count(), 2, "no temporary file stays");
        drop(held);
        store.save(&kept(1))?;
        assert_eq!(Store::new(folder.clone()).load()?, kept(1));
        assert!(written.is_some() && store.written() >= written);
        fs::remove_dir_all(folder)
    }
}
