//! Tell that a folder has changed since a listing began. A mark is never
//! cleared by itself: the next listing starts its own watch.
use crate::native::local::long;
use std::{
    fmt,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    sync::{
        LazyLock, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Sender, channel},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{
            IO::{CancelIoEx, OVERLAPPED},
            Threading::{CreateEventW, WaitForSingleObject},
        },
    },
    core::{HSTRING, PCWSTR},
};

const DRIVE_REMOVABLE: u32 = 2;

/// How often a removable drive is read again.
const PAUSE: Duration = Duration::from_secs(3);

/// How long to wait for the start of a watch.
const PATIENCE: Duration = Duration::from_secs(2);

pub struct Changes(Mutex<State>);

static UNHELD: AtomicUsize = AtomicUsize::new(0);

/// While it lives, no new listing holds its folder, so any of them can be
/// moved or removed. The lists stay current like those of a removable drive.
pub struct Unheld(());

impl Unheld {
    pub fn begin() -> Self {
        UNHELD.fetch_add(1, Ordering::SeqCst);
        Self(())
    }
}

impl Drop for Unheld {
    fn drop(&mut self) {
        UNHELD.fetch_sub(1, Ordering::SeqCst);
    }
}

enum State {
    Watched(Handle),
    Released,
    /// Nothing is held. The folder is due for another reading at this time.
    Polled(Instant),
}

type Order = (HSTRING, Sender<Option<Handle>>);

/// Windows cancels a watch when the thread that asked for it ends. So one
/// thread that never ends asks for all of them.
static WATCHER: LazyLock<Sender<Order>> = LazyLock::new(|| {
    let (orders, inbox) = channel::<Order>();
    // Without the thread nothing can be sent, and nothing is watched.
    let _ = std::thread::Builder::new()
        .name("new_win.changes".into())
        .spawn(move || {
            for (path, answer) in inbox {
                // A late answer ends its watch.
                let _ = answer.send(Handle::open(&path).ok());
            }
        });
    orders
});

/// One request for the next change. It has an event of its own, because the
/// signal of the folder handle, which FindFirstChangeNotification waits for,
/// is lost when any program asks for the names of open handles.
struct Handle {
    folder: OwnedHandle,
    event: OwnedHandle,
    /// Windows writes here until the event is set.
    request: *mut Request,
}

#[derive(Default)]
struct Request {
    state: OVERLAPPED,
    /// What has changed does not matter, so a short list may overflow.
    list: [u32; 16],
}

// Kernel handles have no thread affinity, and nobody reads the request.
unsafe impl Send for Handle {}

impl Handle {
    fn open(path: &HSTRING) -> windows::core::Result<Self> {
        unsafe {
            let folder = CreateFileW(
                path,
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                None,
            )?;
            let folder = OwnedHandle::from_raw_handle(folder.0);
            let event = OwnedHandle::from_raw_handle(CreateEventW(None, true, false, None)?.0);
            let mut request = Box::<Request>::default();
            request.state.hEvent = HANDLE(event.as_raw_handle());
            let request = Box::into_raw(request);
            let started = ReadDirectoryChangesW(
                HANDLE(folder.as_raw_handle()),
                (&raw mut (*request).list).cast(),
                size_of::<[u32; 16]>() as u32,
                false,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_ATTRIBUTES
                    | FILE_NOTIFY_CHANGE_SIZE
                    | FILE_NOTIFY_CHANGE_LAST_WRITE,
                None,
                Some(&raw mut (*request).state),
                None,
            );
            if let Err(error) = started {
                drop(Box::from_raw(request));
                return Err(error);
            }
            Ok(Self {
                folder,
                event,
                request,
            })
        }
    }

    fn signaled(&self, wait: Duration) -> bool {
        let event = HANDLE(self.event.as_raw_handle());
        unsafe { WaitForSingleObject(event, wait.as_millis() as u32) == WAIT_OBJECT_0 }
    }
}

impl Changes {
    /// Never watch a removable drive: the open handle would block its safe
    /// removal. Its folder is read again from time to time instead. As in Explorer, a watched folder also keeps other programs
    /// from renaming the folders above it.
    pub(super) fn watch(path: &Path) -> Option<Self> {
        let root: Vec<u16> = path
            .ancestors()
            .last()?
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect();
        if UNHELD.load(Ordering::SeqCst) > 0
            || unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } == DRIVE_REMOVABLE
        {
            return Some(Self(Mutex::new(State::Polled(Instant::now() + PAUSE))));
        }
        let (answer, result) = channel();
        WATCHER.send((long(path), answer)).ok()?;
        let state = match result.recv_timeout(PATIENCE) {
            Ok(handle) => State::Watched(handle?),
            // The disk of another folder does not answer.
            Err(_) => State::Polled(Instant::now() + PAUSE),
        };
        Some(Self(Mutex::new(state)))
    }

    /// For a folder of the program itself on its own disk. Only a thread that
    /// stays may ask, because the watch ends with it.
    pub fn watch_here(path: &Path) -> Option<Self> {
        let handle = Handle::open(&long(path)).ok()?;
        Some(Self(Mutex::new(State::Watched(handle))))
    }

    pub fn seen(&self) -> bool {
        match &*self.slot() {
            State::Watched(h) => h.signaled(Duration::ZERO),
            State::Released => true,
            State::Polled(due) => Instant::now() >= *due,
        }
    }

    /// Let the folders above be renamed or removed. The listing counts as
    /// changed from now on.
    pub fn release(&self) {
        let mut state = self.slot();
        if matches!(*state, State::Watched(_)) {
            *state = State::Released;
        }
        drop(state);
        self.expect();
    }

    /// Something has probably changed. A watched folder tells by itself.
    pub fn expect(&self) {
        if let State::Polled(due) = &mut *self.slot() {
            *due = Instant::now();
        }
    }

    /// A later reading was the same, so its listing is dropped and this one
    /// stays with the watch that started before that reading.
    pub fn renew(&self, later: &Self) {
        let next = std::mem::replace(&mut *later.slot(), State::Released);
        *self.slot() = next;
    }

    fn slot(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl fmt::Debug for Changes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Changes")
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            // It fails when the change has already come.
            let folder = HANDLE(self.folder.as_raw_handle());
            let _ = CancelIoEx(folder, Some(&raw const (*self.request).state));
            // A disk that does not answer keeps the few bytes it may write to.
            if self.signaled(PATIENCE) {
                drop(Box::from_raw(self.request));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Listing;
    use std::{fs, io, thread::sleep};

    #[test]
    fn a_watch_outlives_the_thread_that_started_it() -> io::Result<()> {
        let top = std::env::temp_dir().join(format!("nw-watch-{}", std::process::id()));
        // Longer than most functions of Windows take without a prefix.
        let root = top.join("a".repeat(150)).join("b".repeat(150));
        for name in ["only", "folders"] {
            fs::create_dir_all(root.join(name))?;
        }
        let path = root.clone();
        let read = std::thread::spawn(move || Listing::read(&path, || false));
        let listing = read.join().unwrap()?;
        sleep(Duration::from_millis(100));
        assert!(!listing.changed(), "nothing has changed yet");
        fs::write(root.join("new.txt"), b"x")?;
        assert!((0..40).any(|_| {
            sleep(Duration::from_millis(25));
            listing.changed()
        }));
        // Any program can ask for the names of open handles.
        if let State::Watched(handle) = &*listing.changes.as_ref().unwrap().slot() {
            let folder = HANDLE(handle.folder.as_raw_handle());
            let mut name = [0; 300];
            let length =
                unsafe { GetFinalPathNameByHandleW(folder, &mut name, Default::default()) };
            assert!(length > 0);
        }
        assert!(listing.changed(), "the change is not forgotten");
        drop(listing);
        fs::remove_dir_all(top)
    }

    #[test]
    fn a_removable_folder_is_read_again_later_and_never_held() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-polled-{}", std::process::id()));
        fs::create_dir_all(&root)?;
        fs::write(root.join("a.txt"), b"x")?;
        let poll = || Changes(Mutex::new(State::Polled(Instant::now() + PAUSE)));
        let polled = poll();
        assert!(!polled.seen());
        polled.expect();
        assert!(polled.seen());
        polled.renew(&poll());
        assert!(!polled.seen());
        polled.release();
        assert!(polled.seen());

        let read = || Listing::read(&root, || false);
        let first = read()?;
        assert!(first.same(&read()?));
        fs::write(root.join("a.txt"), b"longer")?;
        assert!(!first.same(&read()?));
        let second = read()?;
        fs::rename(root.join("a.txt"), root.join("b.txt"))?;
        assert!(!second.same(&read()?));

        // A kept listing goes on noticing changes after its mark was used.
        let kept = read()?;
        let changes = kept.changes.as_ref().unwrap();
        changes.release();
        assert!(kept.changed());
        changes.renew(read()?.changes.as_ref().unwrap());
        assert!(!kept.changed());
        fs::write(root.join("c.txt"), b"x")?;
        assert!((0..40).any(|_| {
            sleep(Duration::from_millis(25));
            kept.changed()
        }));
        fs::remove_dir_all(root)
    }

    #[test]
    fn a_listing_notices_every_kind_of_change_in_its_own_folder_only() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-changes-{}", std::process::id()));
        let folder = root.join("folder");
        fs::create_dir_all(&folder)?;
        let file = folder.join("a.txt");
        let changed = |act: &dyn Fn() -> io::Result<()>| -> io::Result<bool> {
            let listing = Listing::read(&folder, || false)?;
            assert!(!listing.changed());
            act()?;
            // NTFS reports a write shortly after the handle is closed.
            for _ in 0..40 {
                if listing.changed() {
                    return Ok(true);
                }
                sleep(Duration::from_millis(25));
            }
            Ok(false)
        };
        assert!(!changed(&|| fs::write(root.join("outside"), b"x"))?);
        assert!(changed(&|| fs::write(&file, b"x"))?);
        assert!(changed(&|| fs::write(&file, b"longer"))?);
        assert!(changed(&|| fs::rename(&file, folder.join("b.txt")))?);
        assert!(changed(&|| fs::create_dir(folder.join("child")))?);
        assert!(changed(&|| fs::remove_file(folder.join("b.txt")))?);
        let child = folder.join("child");
        let listing = Listing::read(&child, || false)?;
        listing.changes.as_ref().unwrap().release();
        assert!(listing.changed());
        fs::rename(&folder, root.join("moved"))?;
        fs::remove_dir_all(root)
    }
}
