//! Copy and move files with progress, pauses and questions.
//!
//! A file is written under a temporary name next to its place and gets its own
//! name only when it is complete, so an interrupted copy never looks finished.
//! A source is removed only after its copy is complete and on the disk, and
//! only while it is still exactly the file that was copied.
mod check;
mod fetch;
mod pack;
mod record;
pub mod signal;
mod unpack;
use super::{
    operations::{Outcome, Source, same_folder},
    phone,
    undo::{Step, Undo, bytes, key, stamp},
};
use crate::{
    files::{FolderOrigin, labels::Shift},
    native::{
        archive::{Chosen, Fault},
        local::long,
    },
};
pub use pack::Pack;
pub use record::interrupted;
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    ffi::{OsStr, c_void},
    fs::{self, File, Metadata},
    io,
    os::windows::{
        fs::{FileTypeExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};
pub(super) use unpack::device;
use windows::{
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::Power::{
            ES_CONTINUOUS, ES_SYSTEM_REQUIRED, EXECUTION_STATE, SetThreadExecutionState,
        },
    },
    core::{BOOL, HRESULT},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The source was written to while it was being copied.
    Changed,
    /// The copy has other contents than its original.
    Differs,
    /// A folder cannot go into itself.
    Inside,
    /// The destination cannot keep everything the file contains.
    Streams,
    /// A name from an archive that Windows cannot have or that leads outside.
    Name,
    /// Links in an archive can lead anywhere, so they stay there.
    Link,
    Archive(Fault),
    Os(i32),
}

impl From<io::Error> for Problem {
    fn from(error: io::Error) -> Self {
        let code = error.raw_os_error().unwrap_or(ERROR_GEN_FAILURE.0 as i32);
        // A Win32 error inside an HRESULT.
        let win32 = code as u32 & 0xffff_0000 == 0x8007_0000;
        Self::Os(if win32 { code & 0xffff } else { code })
    }
}

impl From<Fault> for Problem {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::Os(code) => Self::Os(code),
            fault => Self::Archive(fault),
        }
    }
}

impl From<windows::core::Error> for Problem {
    fn from(error: windows::core::Error) -> Self {
        io::Error::from(error).into()
    }
}

impl Problem {
    pub fn is(&self, codes: &[WIN32_ERROR]) -> bool {
        matches!(self, Self::Os(code) if codes.iter().any(|c| c.0 as i32 == *code))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Task {
    /// Copies or moves files.
    #[default]
    Files,
    /// Takes files out of an archive, which is the only source.
    Extract,
    /// Puts files into a new archive.
    Pack,
    /// Copies files from a phone.
    Phone,
    /// Compares files that were copied before.
    Check,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clash {
    Files,
    /// The contents would be merged.
    Folders,
    /// A file and a folder: neither can take the place of the other.
    Mixed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Both,
    /// Merges two folders.
    Replace,
    Skip,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub path: PathBuf,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub clash: Clash,
    pub incoming: Facts,
    pub existing: Facts,
    /// Conflicts of the same kind that are still ahead.
    pub following: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Obstacle {
    Space { need: u64, free: u64 },
    DestinationGone,
    SourceGone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Preparing,
    Running,
    Paused,
    Asking(Conflict),
    Blocked(Obstacle),
    Ended,
}

#[derive(Clone, Debug)]
pub enum Answer {
    Conflict { choice: Choice, all: bool },
    Retry,
    Folder(PathBuf),
}

/// What a window shows.
#[derive(Clone, Debug)]
pub struct Status {
    pub phase: Phase,
    /// Asked for, but the current step has not reached a safe place yet.
    pub pausing: bool,
    pub cancelled: bool,
    pub destination: PathBuf,
    pub current: String,
    pub bytes: u64,
    pub total: u64,
    pub files: usize,
    pub count: usize,
    pub skipped: usize,
    /// Copied, but the original could not be removed.
    pub left: Vec<(PathBuf, Problem)>,
    pub failed: Vec<(PathBuf, Problem)>,
    /// Every question and obstacle has its own number.
    pub question: u32,
}

struct Shared {
    status: Status,
    /// It ends now, but its record stays for another time.
    suspended: bool,
    pause: bool,
    answer: Option<Answer>,
}

pub struct Transfer {
    /// Also contents of an archive, out of an unfinished folder.
    pub moving: bool,
    pub task: Task,
    pack: Option<Pack>,
    pub sources: Vec<PathBuf>,
    secret: Mutex<Option<String>>,
    /// What comes out of the archive when it is not everything.
    chosen: Option<Chosen>,
    /// The folder for the record, see `recorded`.
    records: Option<PathBuf>,
    /// When it was cut off, if it comes from a record.
    pub interrupted: Option<SystemTime>,
    id: u64,
    shared: Mutex<Shared>,
    wake: Condvar,
    plan: Mutex<Plan>,
    #[cfg(test)]
    fault: Mutex<Option<WIN32_ERROR>>,
}

/// Transfers of this process that have not ended.
static RUNNING: Mutex<Vec<Weak<Transfer>>> = Mutex::new(Vec::new());

fn running() -> MutexGuard<'static, Vec<Weak<Transfer>>> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Windows is about to end this process. Unfinished files are removed first,
/// the rest can go on after the next start.
pub fn end_session() {
    let all: Vec<_> = running().iter().filter_map(Weak::upgrade).collect();
    stop(&all, Duration::from_secs(4));
}

fn stop(all: &[Arc<Transfer>], limit: Duration) {
    all.iter().for_each(|transfer| transfer.suspend());
    let start = Instant::now();
    while start.elapsed() < limit && all.iter().any(|t| t.shared().status.phase != Phase::Ended) {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The computer does not fall asleep while files are on their way. Counts for
/// the calling thread and returns what it asked for before.
fn stay_awake(awake: bool) -> EXECUTION_STATE {
    let state = if awake {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    unsafe { SetThreadExecutionState(state) }
}

/// The user cancelled the transfer.
struct Stopped;

enum Halt {
    Stopped,
    Failed(Problem),
    /// Another item has taken the name since it was found free.
    Taken,
}

impl<E: Into<Problem>> From<E> for Halt {
    fn from(error: E) -> Self {
        Self::Failed(error.into())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum State {
    Waiting,
    /// The folder is in place. Its contents may not be.
    Open,
    Done,
    Skipped,
    Left(Problem),
    Failed(Problem),
}

/// Works on every file system, unlike the 128-bit identity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Mark {
    volume: u32,
    id: u64,
    size: u64,
    written: u64,
}

impl Mark {
    fn of(file: &File) -> io::Result<Self> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info)? };
        let pair = |high: u32, low: u32| u64::from(high) << 32 | u64::from(low);
        Ok(Self {
            volume: info.dwVolumeSerialNumber,
            id: pair(info.nFileIndexHigh, info.nFileIndexLow),
            size: pair(info.nFileSizeHigh, info.nFileSizeLow),
            written: pair(
                info.ftLastWriteTime.dwHighDateTime,
                info.ftLastWriteTime.dwLowDateTime,
            ),
        })
    }

    fn read(path: &Path) -> io::Result<Self> {
        Self::of(&open(
            path,
            FILE_READ_ATTRIBUTES.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        )?)
    }

    fn same(&self, other: &Self) -> bool {
        (self.volume, self.id) == (other.volume, other.id)
    }

    /// The contents of a folder may change, those of a file may not.
    fn still(&self, other: &Self, folder: bool) -> bool {
        self.same(other) && (folder || self == other)
    }
}

/// The object itself, also when it is a link.
fn open(path: &Path, access: u32, share: FILE_SHARE_MODE) -> io::Result<File> {
    File::options()
        .access_mode(access)
        .share_mode(share.0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)
}

#[derive(Clone)]
struct Node {
    source: PathBuf,
    parent: Option<usize>,
    folder: bool,
    link: bool,
    size: u64,
    /// The contents of the folder are in the plan.
    listed: bool,
    state: State,
    to: Option<PathBuf>,
    /// Nothing had this name before.
    fresh: bool,
    /// When the contents of the folder last changed, before this transfer.
    written: u64,
    /// Moved as it is, with everything inside.
    renamed: bool,
    noted: bool,
    /// It is on a phone, and its source is only for the user to read.
    away: Option<phone::Node>,
}

impl Node {
    fn new(source: PathBuf, parent: Option<usize>, data: &Metadata) -> Self {
        let kind = data.file_type();
        let link = kind.is_symlink();
        Self {
            source,
            parent,
            folder: kind.is_dir() || kind.is_symlink_dir(),
            link,
            size: if kind.is_file() { data.len() } else { 0 },
            listed: false,
            state: State::Waiting,
            to: None,
            fresh: false,
            written: 0,
            renamed: false,
            noted: false,
            away: None,
        }
    }

    fn name(&self) -> &OsStr {
        self.source.file_name().unwrap_or_default()
    }

    /// Windows leaves out a dot or a space at the end of a name, so it would
    /// read the neighbour that has none.
    fn misread(&self) -> bool {
        let end = self.name().as_encoded_bytes().last();
        self.away.is_none() && matches!(end, Some(b'.' | b' '))
    }

    fn mark(&self) -> io::Result<Mark> {
        match &self.away {
            Some(_) => Ok(Mark {
                size: self.size,
                ..Default::default()
            }),
            None => Mark::read(&self.source),
        }
    }

    /// A folder whose contents are copied one by one.
    fn branches(&self) -> bool {
        self.folder && !self.link
    }
}

#[derive(Default)]
struct Plan {
    sources: Vec<Source>,
    nodes: Vec<Node>,
    folder: PathBuf,
    /// The destination folder that the user chose, not another one that has
    /// the same path later.
    place: Option<Mark>,
    /// Where each chosen item was. Same order as the first nodes.
    homes: Vec<Mark>,
    rules: [Option<Choice>; 3],
    /// Files and new folders that this transfer has put in place.
    placed: HashSet<String>,
    /// Labels can follow files on this volume.
    follows: bool,
    /// The destination keeps named streams.
    streams: bool,
    /// The largest file that the destination can hold.
    largest: Option<u64>,
    incomplete: bool,
    shifts: Vec<Shift>,
    /// The topmost folder made for the contents of an archive.
    made: Option<PathBuf>,
    /// What stays in the archive, by the names there.
    refused: Vec<(PathBuf, Problem)>,
    /// The archive could not be read to its end.
    torn: Option<(PathBuf, Problem)>,
    /// The finished archive.
    packed: Option<PathBuf>,
    /// The device, and what was chosen there until the work begins.
    phone: Option<(phone::Id, Vec<Node>)>,
    record: Option<record::Record>,
    /// From the record of an interrupted transfer: its sources, the places of
    /// its folders and new names, and whether a window has told about it.
    awaited: Vec<(Mark, PathBuf)>,
    known: record::Known,
    shown: bool,
    /// Those that it was about to remove, as it had moved their contents.
    emptied: HashSet<PathBuf>,
    /// Its unfinished files could not be looked for.
    unclean: bool,
}

impl Transfer {
    pub fn new(sources: Vec<Source>, folder: PathBuf, moving: bool) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
        let time = since.map_or(0, |t| t.as_nanos() as u64);
        Self {
            moving,
            task: Task::Files,
            pack: None,
            secret: Mutex::default(),
            chosen: None,
            records: None,
            interrupted: None,
            sources: sources.iter().map(|s| s.path().to_owned()).collect(),
            id: time ^ u64::from(std::process::id()) << 40 ^ NEXT.fetch_add(1, Ordering::Relaxed),
            shared: Mutex::new(Shared {
                status: Status {
                    phase: Phase::Preparing,
                    pausing: false,
                    cancelled: false,
                    destination: folder.clone(),
                    current: String::new(),
                    bytes: 0,
                    total: 0,
                    files: 0,
                    count: 0,
                    skipped: 0,
                    left: Vec::new(),
                    failed: Vec::new(),
                    question: 0,
                },
                suspended: false,
                pause: false,
                answer: None,
            }),
            wake: Condvar::new(),
            plan: Mutex::new(Plan {
                sources,
                folder,
                ..Default::default()
            }),
            #[cfg(test)]
            fault: Mutex::default(),
        }
    }

    fn unpacks(&self) -> bool {
        self.task == Task::Extract
    }

    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn status(&self) -> Status {
        self.shared().status.clone()
    }

    pub fn pause(&self, pause: bool) {
        let mut shared = self.shared();
        shared.pause = pause;
        shared.status.pausing = pause && shared.status.phase == Phase::Running;
        self.wake.notify_all();
    }

    pub fn cancel(&self) {
        let mut shared = self.shared();
        if shared.status.phase != Phase::Ended {
            shared.status.cancelled = true;
            self.wake.notify_all();
        }
    }

    /// Stops like a cancelled one, but can go on after another start.
    pub fn suspend(&self) {
        self.shared().suspended = true;
        self.cancel();
    }

    /// `question` tells which one was on screen.
    pub fn answer(&self, question: u32, answer: Answer) {
        let mut shared = self.shared();
        let fits = match (&shared.status.phase, &answer) {
            (Phase::Asking(asked), Answer::Conflict { choice, .. }) => {
                asked.clash != Clash::Mixed || *choice != Choice::Replace
            }
            (Phase::Blocked(_), Answer::Retry | Answer::Folder(_)) => true,
            _ => false,
        };
        if fits && question == shared.status.question {
            shared.answer = Some(answer);
            shared.status.phase = Phase::Running;
            self.wake.notify_all();
        }
    }

    /// Waits here while the transfer is paused.
    fn gate(&self) -> Result<(), Stopped> {
        let mut shared = self.shared();
        while shared.pause && !shared.status.cancelled {
            shared.status.phase = Phase::Paused;
            shared.status.pausing = false;
            stay_awake(false);
            shared = self.wake.wait(shared).unwrap_or_else(|e| e.into_inner());
            stay_awake(true);
        }
        if shared.status.cancelled {
            return Err(Stopped);
        }
        if shared.status.phase == Phase::Paused {
            shared.status.phase = Phase::Running;
        }
        Ok(())
    }

    fn ask(&self, phase: Phase) -> Result<Answer, Stopped> {
        let mut shared = self.shared();
        shared.status.phase = phase;
        shared.status.question += 1;
        shared.answer = None;
        loop {
            if shared.status.cancelled {
                return Err(Stopped);
            }
            if let Some(answer) = shared.answer.take() {
                return Ok(answer);
            }
            stay_awake(false);
            shared = self.wake.wait(shared).unwrap_or_else(|e| e.into_inner());
            stay_awake(true);
        }
    }

    /// Only what failed is tried again. Call `run` after it.
    pub fn retry(&self) {
        let mut plan = self.plan.lock().unwrap_or_else(|e| e.into_inner());
        for node in &mut plan.nodes {
            if matches!(node.state, State::Failed(_)) {
                node.state = State::Waiting;
            }
        }
        let mut shared = self.shared();
        shared.pause = false;
        let status = &mut shared.status;
        status.phase = Phase::Preparing;
        status.cancelled = false;
        status.failed.clear();
    }

    /// Windows can ask for permission where this program has none.
    pub fn needs_windows(&self) -> bool {
        if self.task != Task::Files {
            return false;
        }
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        let denied = |path: &PathBuf| {
            open(path, DELETE.0, share).is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied)
        };
        if self.moving && self.sources.iter().any(denied) {
            return true;
        }
        let folder = self.shared().status.destination.clone();
        let path = folder.join(format!("~{:x}.partial", self.id));
        let probe = File::options()
            .access_mode(FILE_GENERIC_WRITE.0 | DELETE.0)
            .create_new(true)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
            .open(path);
        probe.is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied)
    }

    /// Runs on a worker until everything is done or the user cancels.
    pub fn run(self: &Arc<Self>) -> (io::Result<Outcome>, Undo) {
        running().push(Arc::downgrade(self));
        let mut plan = self.plan.lock().unwrap_or_else(|e| e.into_inner());
        stay_awake(true);
        let result = self.work(&mut plan);
        if let Some(made) = &plan.made {
            unpack::unmake(&plan.folder, made);
            // The way to the result ends where something still is.
            if !plan.folder.exists()
                && let Some(above) = made.parent()
            {
                self.shared().status.destination = above.to_owned();
            }
        }
        if plan.unclean {
            // The disk was away at the beginning.
            let _ = self.clean(&plan);
        }
        if !self.shared().suspended {
            self.forget(&mut plan);
        }
        stay_awake(false);
        running().retain(|other| !std::ptr::eq(other.as_ptr(), Arc::as_ptr(self)));
        let undo = note(&mut plan, self.moving && !self.unpacks());
        let mut shared = self.shared();
        shared.status.phase = Phase::Ended;
        shared.status.pausing = false;
        shared.status.current.clear();
        let status = &mut shared.status;
        summarize(status, &plan);
        let whole = !status.cancelled
            && status.skipped == 0
            && status.failed.is_empty()
            && status.left.is_empty();
        let result = result.map(|()| {
            if whole {
                Outcome::Done
            } else {
                Outcome::Partial
            }
        });
        (result, undo)
    }

    fn work(&self, plan: &mut Plan) -> io::Result<()> {
        if let Some(pack) = &self.pack {
            return self.bundle(plan, pack);
        }
        if self.task == Task::Check {
            let _ = self.compare(plan);
            return Ok(());
        }
        let mut _staging = None;
        // One connection for all of it.
        let _session = plan.phone.is_some().then(phone::session);
        if !plan.awaited.is_empty() {
            plan.unclean = self.clean(plan).is_err();
            settle(plan);
            if self.recover(plan).is_err() {
                return Ok(());
            }
            for i in 0..plan.homes.len() {
                let away = plan.place.is_some_and(|p| p.volume != plan.homes[i].volume);
                if plan.nodes[i].state == State::Waiting
                    && (!self.moving || away)
                    && self.list(plan, i).is_err()
                {
                    return Ok(());
                }
            }
        } else if plan.nodes.is_empty() {
            if self.unpacks() {
                let Some(staging) = self.contents(plan)? else {
                    return Ok(());
                };
                let found = fs::read_dir(&staging.0)?;
                plan.sources = found
                    .map(|entry| Ok(Source::Named(entry?.path())))
                    .collect::<io::Result<_>>()?;
                _staging = Some(staging);
            }
            if plan.phone.is_some() {
                plan.made = unpack::make_place(&plan.folder)?;
            }
            let place = Mark::read(&plan.folder)?;
            plan.place = Some(place);
            if let Some((_, chosen)) = &mut plan.phone {
                plan.nodes = std::mem::take(chosen);
                plan.homes = vec![Mark::default(); plan.nodes.len()];
            }
            let sources = std::mem::take(&mut plan.sources);
            for source in &sources {
                source.verify()?;
            }
            for source in sources {
                let path = source.path().to_owned();
                if self.moving && same_folder(&path, &plan.folder) {
                    continue;
                }
                // Both or nothing: they are read by the same number later.
                let (home, data) = (Mark::read(&path)?, path.symlink_metadata()?);
                plan.homes.push(home);
                plan.nodes.push(Node::new(path, None, &data));
            }
            settle(plan);
            for i in 0..plan.homes.len() {
                // A move inside one volume takes a folder as it is.
                if (!self.moving || self.unpacks() || plan.homes[i].volume != place.volume)
                    && self.list(plan, i).is_err()
                {
                    return Ok(());
                }
            }
        }
        {
            let mut shared = self.shared();
            summarize(&mut shared.status, plan);
            if self.unpacks() {
                // All of it is written. Only the names are left.
                shared.status.bytes = shared.status.total;
            }
            shared.status.phase = Phase::Running;
        }
        if plan.record.is_none() {
            self.save(plan);
        }
        let _ = self.items(plan);
        self.close_folders(plan);
        Ok(())
    }

    /// Adds everything inside a folder to the plan.
    fn list(&self, plan: &mut Plan, from: usize) -> Result<(), Stopped> {
        let mut queue = vec![from];
        let before = plan.nodes.len();
        let mut shown = Instant::now();
        while let Some(i) = queue.pop() {
            let node = &plan.nodes[i];
            if !node.branches() || node.listed || node.misread() {
                continue;
            }
            self.gate()?;
            let read = || -> io::Result<Vec<Node>> {
                let node = &plan.nodes[i];
                if let Some(item) = &node.away {
                    let all = phone::read(&item.id, || self.gate().is_ok())?;
                    let all = all.unwrap_or_default().into_iter();
                    return Ok(all
                        .map(|item| Node::fetched(&node.source, Some(i), item))
                        .collect());
                }
                fs::read_dir(&node.source)?
                    .map(|entry| {
                        let entry = entry?;
                        Ok(Node::new(entry.path(), Some(i), &entry.metadata()?))
                    })
                    .collect()
            };
            match read() {
                Ok(found) => {
                    plan.nodes[i].listed = true;
                    let first = plan.nodes.len();
                    plan.nodes.extend(found);
                    queue.extend(first..plan.nodes.len());
                    // It goes through the whole plan, so not for each folder.
                    if shown.elapsed() > Duration::from_millis(200) {
                        summarize(&mut self.shared().status, plan);
                        shown = Instant::now();
                    }
                }
                Err(error) => plan.nodes[i].state = State::Failed(error.into()),
            }
        }
        if plan.nodes.len() > before {
            summarize(&mut self.shared().status, plan);
        }
        Ok(())
    }

    fn items(&self, plan: &mut Plan) -> Result<(), Stopped> {
        let mut i = 0;
        while i < plan.nodes.len() {
            if plan.nodes[i].state != State::Waiting {
                i += 1;
                continue;
            }
            self.gate()?;
            let parent = plan.nodes[i].parent.map(|p| &plan.nodes[p].state);
            if let Some(state) = parent.filter(|state| **state != State::Open) {
                plan.nodes[i].state = state.clone();
                continue;
            }
            self.shared().status.current = plan.nodes[i].name().to_string_lossy().into_owned();
            let state = match self.item(plan, i) {
                Ok(state) => state,
                Err(Halt::Stopped) => return Err(Stopped),
                Err(Halt::Taken) => {
                    // An answer for all others must not repeat the same work
                    // for ever when something keeps changing the file there.
                    plan.rules = [None; 3];
                    continue;
                }
                Err(Halt::Failed(problem)) => match obstacle(plan, i, &problem) {
                    None => State::Failed(problem),
                    Some(found) => {
                        summarize(&mut self.shared().status, plan);
                        if self.overcome(plan, i, found)? {
                            i = 0;
                        }
                        continue;
                    }
                },
            };
            plan.nodes[i].state = state;
            let node = &plan.nodes[i];
            if let Some(to) = &node.to
                && (node.fresh || !node.branches())
            {
                plan.placed.insert(key(to));
            }
            count(&mut self.shared().status, &plan.nodes[i]);
        }
        Ok(())
    }

    /// Returns true when the rest goes to another folder.
    fn overcome(&self, plan: &mut Plan, i: usize, mut found: Obstacle) -> Result<bool, Stopped> {
        loop {
            match self.ask(Phase::Blocked(found))? {
                Answer::Folder(folder) => {
                    let Ok(place) = Mark::read(&folder) else {
                        continue;
                    };
                    redirect(plan, folder.clone(), place);
                    self.save(plan);
                    self.shared().status.destination = folder;
                    return Ok(true);
                }
                _ => match missing(plan, i) {
                    Some(still) => found = still,
                    None => return Ok(false),
                },
            }
        }
    }

    fn item(&self, plan: &mut Plan, i: usize) -> Result<State, Halt> {
        if !plan
            .place
            .is_some_and(|p| Mark::read(&plan.folder).is_ok_and(|now| now.same(&p)))
        {
            return Err(Halt::Failed(Problem::Os(ERROR_PATH_NOT_FOUND.0 as i32)));
        }
        let node = &plan.nodes[i];
        let (source, folder) = (node.source.clone(), node.folder);
        let away = node.away.as_ref();
        if node.misread() || away.is_some_and(|item| !unpack::allowed(&item.name)) {
            return Ok(State::Failed(Problem::Name));
        }
        let away = away.is_some();
        let parent = match node.parent {
            Some(p) => plan.nodes[p].to.clone().ok_or(Problem::Changed)?,
            None => plan.folder.clone(),
        };
        if !away && node.parent.is_none() && node.branches() && contains(&source, &parent)? {
            return Ok(State::Failed(Problem::Inside));
        }
        // Made earlier, but its contents could not be read or were cancelled.
        if node.branches() && node.to.as_ref().is_some_and(|to| to.is_dir()) {
            return self.enter(plan, i);
        }
        let mark = node.mark()?;
        let known = plan.known.get(&source).cloned();
        // Inside a folder that it made everything is its own.
        let inside = self.interrupted.is_some() && plan.within(i);
        let ours = known.as_ref().map(|(_, new)| *new);
        let ours = ours.or(inside.then_some(true));
        let mut target = known.map_or_else(|| parent.join(node.name()), |(to, _)| to);
        let mut over = None;
        if let Some(there) = existing(&target)? {
            let itself = Mark::read(&target)?.same(&mark);
            if itself && self.moving {
                return Ok(State::Skipped);
            }
            // The choice was made before the interruption.
            if let Some(new) = ours
                && node.branches()
                && there.is_dir()
                && !there.is_symlink()
            {
                plan.nodes[i].fresh = new;
                plan.nodes[i].to = Some(target);
                return self.enter(plan, i);
            }
            if self.interrupted.is_some()
                && !self.moving
                && !itself
                && !folder
                && !node.link
                && there.is_file()
                && there.len() == mark.size
                // The size and the date can be on the disk without the contents.
                && self.same_contents(&source, &target)?
            {
                plan.nodes[i].to = Some(target);
                return Ok(State::Done);
            }
            let choice = if itself {
                Choice::Both
            } else {
                let clash = match (node.branches(), there.is_dir() && !there.is_symlink()) {
                    (true, true) => Clash::Folders,
                    (false, false) if !folder && !there.file_type().is_symlink_dir() => {
                        Clash::Files
                    }
                    _ => Clash::Mixed,
                };
                let shown = Mark::read(&target)?;
                let choice = self.choose(plan, i, clash, &target, &there)?;
                over = Some(shown);
                choice
            };
            match choice {
                Choice::Skip => return Ok(State::Skipped),
                Choice::Replace => {}
                Choice::Both => {
                    over = None;
                    target = free_name(&target, folder)?;
                }
            }
        }
        // An answer can take hours.
        if let Some(shown) = over
            && existing(&target)?.is_some()
            && !Mark::read(&target)?.still(&shown, folder)
        {
            return Err(Halt::Taken);
        }
        if plan.notable(i, &target) {
            plan.remember(&source, &target, over.is_none());
        }
        let node = &mut plan.nodes[i];
        node.fresh = over.is_none();
        if node.branches() && over.is_some() {
            node.to = Some(target);
            return self.enter(plan, i);
        }
        if self.unpacks() && over.is_some() && !folder {
            // The old contents go away for good.
            File::options().write(true).open(&source)?.sync_all()?;
        }
        if self.moving {
            // On one volume a file has either the old name or the new one.
            match rename(&source, &target, over.is_some(), false) {
                Ok(()) => {
                    node.to = Some(target);
                    node.renamed = true;
                    // Its contents went along.
                    if node.listed {
                        let mut inside = vec![false; plan.nodes.len()];
                        inside[i] = true;
                        for j in i + 1..plan.nodes.len() {
                            if plan.nodes[j].parent.is_some_and(|p| inside[p]) {
                                plan.nodes[j].state = State::Done;
                                plan.nodes[j].renamed = true;
                                inside[j] = true;
                            }
                        }
                    }
                    return Ok(State::Done);
                }
                Err(error) => {
                    let problem = Problem::from(error);
                    if over.is_none() && problem.is(&[ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS]) {
                        return Err(Halt::Taken);
                    }
                    if !problem.is(&[ERROR_NOT_SAME_DEVICE]) {
                        return Err(Halt::Failed(problem));
                    }
                }
            }
        }
        if folder {
            if away {
                match fs::create_dir(&target) {
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(Halt::Taken),
                    result => result?,
                }
            } else {
                make_folder(&source, &target, plan.nodes[i].link)?;
            }
            plan.nodes[i].to = Some(target.clone());
            if plan.nodes[i].branches() {
                plan.nodes[i].written = mark.written;
                return self.enter(plan, i);
            }
        } else {
            self.copy(plan, i, &mark, &target, over)?;
            plan.nodes[i].to = Some(target.clone());
        }
        // What is copied stays where it is, so nothing follows it.
        let follows = self.moving && plan.follows;
        let before = follows.then(|| stamp(&source).ok()).flatten();
        let state = match self.moving.then(|| remove(&source, &mark)) {
            Some(Err(problem)) => State::Left(problem),
            _ => State::Done,
        };
        let gone = self.moving && state == State::Done;
        plan.follow(before.filter(|_| gone), &target);
        Ok(state)
    }

    /// The folder exists. A merged one may not have been listed yet.
    fn enter(&self, plan: &mut Plan, i: usize) -> Result<State, Halt> {
        self.list(plan, i).map_err(|_| Halt::Stopped)?;
        Ok(match &plan.nodes[i].state {
            State::Failed(problem) => State::Failed(problem.clone()),
            _ => State::Open,
        })
    }

    fn choose(
        &self,
        plan: &mut Plan,
        i: usize,
        clash: Clash,
        target: &Path,
        there: &Metadata,
    ) -> Result<Choice, Halt> {
        if let Some(choice) = plan.rules[clash as usize] {
            // Two chosen files can have one name. After a move the first one
            // is nowhere else.
            if clash == Clash::Files && choice == Choice::Replace && plan.brought(target) {
                return Ok(Choice::Both);
            }
            return Ok(choice);
        }
        let facts = |path: &Path, data: &Metadata| Facts {
            path: path.to_owned(),
            size: data.len(),
            modified: data.modified().ok(),
        };
        let node = &plan.nodes[i];
        let conflict = Conflict {
            clash,
            incoming: match &node.away {
                Some(item) => Facts {
                    path: node.source.clone(),
                    size: node.size,
                    modified: item.modified,
                },
                None => facts(&node.source, &node.source.symlink_metadata()?),
            },
            existing: facts(target, there),
            following: following(plan, i, clash),
        };
        let answer = self.ask(Phase::Asking(conflict));
        let Answer::Conflict { choice, all } = answer.map_err(|_| Halt::Stopped)? else {
            return Err(Halt::Taken);
        };
        if all {
            plan.rules[clash as usize] = Some(choice);
        }
        Ok(choice)
    }

    fn copy(
        &self,
        plan: &Plan,
        i: usize,
        mark: &Mark,
        target: &Path,
        over: Option<Mark>,
    ) -> Result<(), Halt> {
        let node = &plan.nodes[i];
        // Windows would report a full disk, however much space there is.
        if plan.largest.is_some_and(|largest| node.size > largest) {
            return Err(Halt::Failed(Problem::Os(ERROR_FILE_TOO_LARGE.0 as i32)));
        }
        if self.moving && !plan.streams && !node.link && has_streams(&node.source)? {
            return Err(Halt::Failed(Problem::Streams));
        }
        let partial = target.with_file_name(format!("~{:x}-{i}.partial", self.id));
        let written = Written(&partial);
        let base = self.shared().status.bytes;
        let result = match &node.away {
            Some(item) => self.receive(item, &partial, base, over.is_some()),
            None => self.write(&node.source, &partial, base, self.moving || over.is_some()),
        };
        if result.is_err() {
            self.shared().status.bytes = base;
        }
        result?;
        let copy = partial.symlink_metadata()?;
        if node.away.is_none() && (node.mark()? != *mark || !node.link && copy.len() != mark.size) {
            self.shared().status.bytes = base;
            return Err(Halt::Failed(Problem::Changed));
        }
        if let Some(shown) = over
            && existing(target)?.is_some()
            && Mark::read(target)? != shown
        {
            self.shared().status.bytes = base;
            return Err(Halt::Taken);
        }
        // Only a move deletes the source next, so only then the new name must
        // be on the disk before. Waiting for the disk after each of thousands
        // of small files would take a quarter of the time.
        if let Err(error) = rename(&partial, target, over.is_some(), self.moving) {
            self.shared().status.bytes = base;
            let problem = Problem::from(error);
            if over.is_none() && problem.is(&[ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS]) {
                return Err(Halt::Taken);
            }
            return Err(Halt::Failed(problem));
        }
        std::mem::forget(written);
        Ok(())
    }

    fn write(&self, from: &Path, to: &Path, base: u64, flush: bool) -> Result<(), Halt> {
        #[cfg(test)]
        if let Some(code) = self.fault.lock().unwrap().take() {
            return Err(match code {
                ERROR_ALREADY_EXISTS => Halt::Taken,
                _ => Halt::Failed(Problem::Os(code.0 as i32)),
            });
        }
        let context = Progress {
            transfer: self,
            base,
            flush,
            failed: Cell::new(None),
        };
        let parameters = COPYFILE2_EXTENDED_PARAMETERS {
            dwSize: size_of::<COPYFILE2_EXTENDED_PARAMETERS>() as u32,
            dwCopyFlags: COPY_FILE_FAIL_IF_EXISTS | COPY_FILE_COPY_SYMLINK,
            pfCancel: std::ptr::null_mut::<BOOL>(),
            pProgressRoutine: Some(progress),
            pvCallbackContext: (&raw const context).cast_mut().cast(),
        };
        let result = unsafe { CopyFile2(&long(from), &long(to), Some(&parameters)) };
        if let Some(code) = context.failed.take() {
            return Err(windows::core::Error::from_hresult(code).into());
        }
        if self.shared().status.cancelled {
            return Err(Halt::Stopped);
        }
        Ok(result?)
    }

    /// Contents always come after their folder, so this goes backwards.
    fn close_folders(&self, plan: &mut Plan) {
        let mut whole = vec![true; plan.nodes.len()];
        for i in (0..plan.nodes.len()).rev() {
            if plan.nodes[i].state == State::Open && whole[i] {
                let source = plan.nodes[i].source.clone();
                let follows = self.moving && plan.follows;
                let before = follows.then(|| stamp(&source).ok()).flatten();
                if self.moving && plan.nodes[i].parent.is_none() {
                    plan.emptied(&source);
                }
                let state = match self.moving.then(|| remove_folder(&source)) {
                    Some(Err(problem)) => State::Left(problem),
                    _ => State::Done,
                };
                if plan.nodes[i].fresh
                    && let Some(to) = plan.nodes[i].to.clone()
                {
                    let gone = self.moving && state == State::Done;
                    plan.follow(before.filter(|_| gone), &to);
                    date(&to, plan.nodes[i].written);
                }
                plan.nodes[i].state = state;
            }
            if let Some(parent) = plan.nodes[i].parent {
                whole[parent] &= plan.nodes[i].state == State::Done;
            }
        }
    }
}

impl Plan {
    /// Whether it came with this transfer, by itself or inside a folder.
    fn brought(&self, path: &Path) -> bool {
        path.ancestors()
            .take_while(|p| *p != self.folder)
            .any(|p| self.placed.contains(&key(p)))
    }

    fn follow(&mut self, from: Option<(u64, [u8; 16])>, to: &Path) {
        if self.follows
            && let Ok(to) = stamp(to)
        {
            self.shifts.push(Shift {
                from: from.map(bytes),
                to: bytes(to),
            });
        }
    }
}

/// Removes the unfinished file, whatever ended the copy.
struct Written<'a>(&'a Path);

impl Drop for Written<'_> {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_file(self.0)
            && error.kind() == io::ErrorKind::PermissionDenied
            && let Ok(data) = self.0.symlink_metadata()
        {
            // The attributes of a read-only file are copied as well.
            let mut rights = data.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            rights.set_readonly(false);
            let _ = fs::set_permissions(self.0, rights);
            let _ = fs::remove_file(self.0);
        }
    }
}

struct Progress<'a> {
    transfer: &'a Transfer,
    base: u64,
    flush: bool,
    failed: Cell<Option<HRESULT>>,
}

unsafe extern "system" fn progress(
    message: *const COPYFILE2_MESSAGE,
    context: *const c_void,
) -> COPYFILE2_MESSAGE_ACTION {
    let (message, context) = unsafe { (&*message, &*context.cast::<Progress>()) };
    let done = match message.Type {
        COPYFILE2_CALLBACK_CHUNK_FINISHED => unsafe {
            message.Info.ChunkFinished.uliTotalBytesTransferred
        },
        COPYFILE2_CALLBACK_STREAM_FINISHED => {
            let stream = unsafe { message.Info.StreamFinished };
            if context.flush
                && let Err(error) = unsafe { FlushFileBuffers(stream.hDestinationFile) }
            {
                context.failed.set(Some(error.code()));
                return COPYFILE2_PROGRESS_CANCEL;
            }
            stream.uliTotalBytesTransferred
        }
        _ => return COPYFILE2_PROGRESS_CONTINUE,
    };
    context.transfer.shared().status.bytes = context.base + done;
    match context.transfer.gate() {
        Ok(()) => COPYFILE2_PROGRESS_CONTINUE,
        Err(Stopped) => COPYFILE2_PROGRESS_CANCEL,
    }
}

/// `lasting` waits until the disk has the new name. An antivirus or an indexer
/// keeps a file only for a moment, so like Windows itself this tries again.
pub(super) fn rename(from: &Path, to: &Path, replace: bool, lasting: bool) -> io::Result<()> {
    let mut flags = MOVE_FILE_FLAGS::default();
    if replace {
        flags |= MOVEFILE_REPLACE_EXISTING;
    }
    if lasting {
        flags |= MOVEFILE_WRITE_THROUGH;
    }
    let mut pauses = [50, 150, 300].into_iter();
    loop {
        // Without MOVEFILE_COPY_ALLOWED this never copies behind our back.
        let Err(error) = (unsafe { MoveFileExW(&long(from), &long(to), flags) }) else {
            return Ok(());
        };
        let is = |code: WIN32_ERROR| error.code() == code.to_hresult();
        let shared = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        let kept = is(ERROR_SHARING_VIOLATION)
            || is(ERROR_LOCK_VIOLATION)
            // Also said about a folder with an open file in it. Without the
            // permission there is nothing to wait for.
            || is(ERROR_ACCESS_DENIED) && from.is_dir() && open(from, DELETE.0, shared).is_ok();
        match pauses.next().filter(|_| kept) {
            Some(pause) => std::thread::sleep(Duration::from_millis(pause)),
            None => return Err(error.into()),
        }
    }
}

fn make_folder(source: &Path, target: &Path, link: bool) -> Result<(), Halt> {
    // The template also passes on the icon and the target of a link.
    let made = unsafe { CreateDirectoryExW(&long(source), &long(target), None) };
    let Err(error) = made else { return Ok(()) };
    let problem = Problem::from(error);
    if problem.is(&[ERROR_ALREADY_EXISTS]) {
        return Err(Halt::Taken);
    }
    if link {
        return Err(Halt::Failed(problem));
    }
    match fs::create_dir(target) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(Halt::Taken),
        result => Ok(result?),
    }
}

/// A new folder keeps the date of its source, as files do. Without it the
/// folder is as good.
fn date(folder: &Path, written: u64) {
    let shared = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    if written > 0
        && let Ok(folder) = open(folder, FILE_WRITE_ATTRIBUTES.0, shared)
    {
        let written = FILETIME {
            dwLowDateTime: written as u32,
            dwHighDateTime: (written >> 32) as u32,
        };
        let folder = HANDLE(folder.as_raw_handle());
        let _ = unsafe { SetFileTime(folder, None, None, Some(&written)) };
    }
}

/// Deletes exactly the file that was copied. Nobody may be writing to it.
fn remove(path: &Path, mark: &Mark) -> Result<(), Problem> {
    let file = open(path, DELETE.0 | FILE_READ_ATTRIBUTES.0, FILE_SHARE_READ)?;
    if Mark::of(&file)? != *mark {
        return Err(Problem::Changed);
    }
    let handle = HANDLE(file.as_raw_handle());
    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_INFO_EX_FLAGS(
            FILE_DISPOSITION_FLAG_DELETE.0
                | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0
                | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0,
        ),
    };
    let size = size_of_val(&info) as u32;
    let new = unsafe {
        SetFileInformationByHandle(
            handle,
            FileDispositionInfoEx,
            (&raw const info).cast(),
            size,
        )
    };
    if new.is_ok() {
        return Ok(());
    }
    // Only NTFS knows the newer request.
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    let size = size_of_val(&info) as u32;
    unsafe {
        SetFileInformationByHandle(handle, FileDispositionInfo, (&raw const info).cast(), size)?;
    }
    Ok(())
}

/// Only an empty folder: something can have been added to it meanwhile.
fn remove_folder(path: &Path) -> Result<(), Problem> {
    let Err(error) = fs::remove_dir(path) else {
        return Ok(());
    };
    let data = path.symlink_metadata()?;
    // Folders with their own icon are marked read-only.
    if error.kind() != io::ErrorKind::PermissionDenied || !data.permissions().readonly() {
        return Err(error.into());
    }
    let mut rights = data.permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    rights.set_readonly(false);
    fs::set_permissions(path, rights)?;
    fs::remove_dir(path).map_err(|error| {
        let _ = fs::set_permissions(path, data.permissions());
        error.into()
    })
}

fn existing(path: &Path) -> io::Result<Option<Metadata>> {
    match path.symlink_metadata() {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn contains(folder: &Path, inner: &Path) -> io::Result<bool> {
    Ok(inner.canonicalize()?.starts_with(folder.canonicalize()?))
}

/// "name (2).txt", as in a new folder with a name that is taken.
pub(super) fn free_name(path: &Path, folder: bool) -> io::Result<PathBuf> {
    another_name(path, folder, |path| Ok(existing(path)?.is_some()))
}

fn another_name(
    path: &Path,
    folder: bool,
    mut taken: impl FnMut(&Path) -> io::Result<bool>,
) -> io::Result<PathBuf> {
    let name = path.file_name().unwrap_or_default();
    let (stem, extension) = match (path.file_stem(), path.extension()) {
        (Some(stem), Some(extension)) if !folder => (stem, Some(extension)),
        _ => (name, None),
    };
    for n in 2..10_000 {
        let mut name = stem.to_owned();
        name.push(format!(" ({n})"));
        if let Some(extension) = extension {
            name.push(".");
            name.push(extension);
        }
        let path = path.with_file_name(name);
        if !taken(&path)? {
            return Ok(path);
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Data next to the contents, except the note about where a file came from.
fn has_streams(path: &Path) -> io::Result<bool> {
    let mut data = WIN32_FIND_STREAM_DATA::default();
    unsafe {
        let Ok(find) = FindFirstStreamW(
            &long(path),
            FindStreamInfoStandard,
            (&raw mut data).cast(),
            None,
        ) else {
            // The source keeps no streams at all.
            return Ok(false);
        };
        let mut found = false;
        loop {
            let end = data.cStreamName.iter().position(|&c| c == 0);
            let name = String::from_utf16_lossy(&data.cStreamName[..end.unwrap_or(0)]);
            found |= !matches!(&*name, "::$DATA" | ":Zone.Identifier:$DATA");
            if found || FindNextStreamW(find, (&raw mut data).cast()).is_err() {
                break;
            }
        }
        FindClose(find)?;
        Ok(found)
    }
}

/// Whether the volume keeps named streams, and the largest file it can hold.
fn abilities(folder: &Path) -> (bool, Option<u64>) {
    let read = || -> io::Result<(u32, String)> {
        let file = open(
            folder,
            FILE_READ_ATTRIBUTES.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
        )?;
        let (mut flags, mut name) = (0, [0; 32]);
        unsafe {
            GetVolumeInformationByHandleW(
                HANDLE(file.as_raw_handle()),
                None,
                None,
                None,
                Some(&mut flags),
                Some(&mut name),
            )?;
        }
        let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        Ok((flags, String::from_utf16_lossy(&name[..end])))
    };
    read().map_or((false, None), |(flags, name)| {
        let streams = windows::Win32::System::SystemServices::FILE_NAMED_STREAMS;
        (flags & streams != 0, largest_file(&name))
    })
}

fn largest_file(system: &str) -> Option<u64> {
    match system {
        "FAT32" => Some(u64::from(u32::MAX)),
        _ => None,
    }
}

fn free_space(folder: &Path) -> u64 {
    let mut free = 0;
    let read = unsafe { GetDiskFreeSpaceExW(&long(folder), Some(&mut free), None, None) };
    read.map_or(0, |()| free)
}

fn settle(plan: &mut Plan) {
    plan.follows = matches!(FolderOrigin::read(&plan.folder), FolderOrigin::Local(_));
    (plan.streams, plan.largest) = abilities(&plan.folder);
}

/// The rest goes to another folder. What is finished stays where it is.
fn redirect(plan: &mut Plan, folder: PathBuf, place: Mark) {
    plan.folder = folder;
    plan.place = Some(place);
    plan.rules = [None; 3];
    plan.known.clear();
    settle(plan);
    let mut unfinished = vec![false; plan.nodes.len()];
    for i in (0..plan.nodes.len()).rev() {
        let node = &mut plan.nodes[i];
        unfinished[i] |= node.state == State::Waiting;
        if !unfinished[i] {
            continue;
        }
        if matches!(node.state, State::Open | State::Waiting) && node.to.is_some() {
            node.state = State::Waiting;
            node.to = None;
            // One folder is now in two places.
            plan.incomplete = true;
        }
        if let Some(parent) = plan.nodes[i].parent {
            unfinished[parent] = true;
        }
    }
}

/// Problems with a whole disk or folder stop the transfer, not one file.
fn obstacle(plan: &Plan, i: usize, problem: &Problem) -> Option<Obstacle> {
    if problem.is(&[
        ERROR_DISK_FULL,
        ERROR_HANDLE_DISK_FULL,
        ERROR_DISK_QUOTA_EXCEEDED,
    ]) {
        let waiting = plan.nodes.iter().filter(|n| n.state == State::Waiting);
        return Some(Obstacle::Space {
            need: waiting.map(|n| n.size).sum(),
            free: free_space(&plan.folder),
        });
    }
    missing(plan, i)
}

/// The same letter or path is not enough: another disk can have it now.
fn missing(plan: &Plan, mut i: usize) -> Option<Obstacle> {
    let place = plan.place?;
    if !Mark::read(&plan.folder).is_ok_and(|now| now.same(&place)) {
        return Some(Obstacle::DestinationGone);
    }
    if let Some((device, _)) = &plan.phone {
        return (!phone::present(device)).then_some(Obstacle::SourceGone);
    }
    while let Some(parent) = plan.nodes[i].parent {
        i = parent;
    }
    let home = plan.nodes[i].source.parent()?;
    (!Mark::read(home).is_ok_and(|now| now.volume == plan.homes[i].volume))
        .then_some(Obstacle::SourceGone)
}

/// How many more questions of this kind wait, as far as a short look shows.
fn following(plan: &Plan, from: usize, clash: Clash) -> usize {
    let limit = Instant::now() + Duration::from_millis(500);
    let mut places: Vec<Option<PathBuf>> = plan.nodes.iter().map(|n| n.to.clone()).collect();
    let mut found = 0;
    for i in from + 1..plan.nodes.len() {
        let node = &plan.nodes[i];
        if node.state != State::Waiting {
            continue;
        }
        if Instant::now() > limit {
            break;
        }
        let parent = match node.parent {
            Some(p) => places[p].clone(),
            None => Some(plan.folder.clone()),
        };
        let Some(path) = parent.map(|p| p.join(node.name())) else {
            continue;
        };
        let Ok(there) = path.symlink_metadata() else {
            continue;
        };
        let kind = match (node.folder, there.is_dir()) {
            (true, true) => Clash::Folders,
            (false, false) => Clash::Files,
            _ => Clash::Mixed,
        };
        found += usize::from(kind == clash);
        if kind == Clash::Folders {
            places[i] = Some(path);
        }
    }
    found
}

fn count(status: &mut Status, node: &Node) {
    if node.folder && !node.link && !node.renamed {
        return;
    }
    status.files += usize::from(matches!(node.state, State::Done | State::Left(_)));
}

/// Exact numbers, counted again from the plan.
fn summarize(status: &mut Status, plan: &Plan) {
    // Folders count only where nothing else does.
    let counted = |n: &&Node| !n.branches() || !n.listed;
    let done = |n: &&Node| matches!(n.state, State::Done | State::Left(_));
    let nodes = || plan.nodes.iter().filter(counted);
    status.count = nodes().count();
    status.files = nodes().filter(done).count();
    status.total = nodes().map(|n| n.size).sum();
    status.bytes = nodes().filter(done).map(|n| n.size).sum();
    status.skipped = nodes().filter(|n| n.state == State::Skipped).count();
    status.count += plan.refused.len();
    status.left.clear();
    status.failed.clear();
    let refused = plan.torn.iter().chain(&plan.refused);
    status.failed.extend(refused.cloned());
    for node in &plan.nodes {
        let parent = node.parent.map(|p| &plan.nodes[p].state);
        if matches!(parent, Some(State::Failed(_))) {
            continue;
        }
        match &node.state {
            State::Left(problem) => status.left.push((node.source.clone(), problem.clone())),
            State::Failed(problem) => status.failed.push((node.source.clone(), problem.clone())),
            _ => {}
        }
    }
}

/// What Undo can take back since the last time.
fn note(plan: &mut Plan, moving: bool) -> Undo {
    let mut undo = Undo {
        incomplete: std::mem::take(&mut plan.incomplete),
        shifts: std::mem::take(&mut plan.shifts),
        ..Default::default()
    };
    if let Some(path) = plan.packed.take() {
        match stamp(&path) {
            Ok(stamp) => undo.steps.push(Step::Created { path, stamp }),
            Err(_) => undo.incomplete = true,
        }
        return undo;
    }
    if let Some(made) = plan.made.take()
        && plan.folder.starts_with(&made)
        && let Ok(stamp) = stamp(&made)
    {
        undo.steps.push(Step::Created { path: made, stamp });
        return undo;
    }
    for i in 0..plan.homes.len() {
        let node = &plan.nodes[i];
        let (Some(to), false) = (&node.to, node.noted) else {
            continue;
        };
        let whole = node.state == State::Done;
        // A copy can go away as it is. A move goes back only when it is whole.
        if !node.fresh || moving && !whole {
            undo.incomplete = true;
            continue;
        }
        let Ok(stamp) = stamp(to) else {
            undo.incomplete = true;
            continue;
        };
        undo.steps.push(if moving {
            Step::Moved {
                now: to.clone(),
                stamp,
                back: node.source.clone(),
            }
        } else {
            Step::Created {
                path: to.clone(),
                stamp,
            }
        });
        plan.nodes[i].noted = true;
    }
    undo
}

#[cfg(test)]
mod tests;
