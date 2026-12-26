//! An inventory with query and wait access only. Ending a process is a separate
//! explicit request. Never silently turn
//! an inaccessible measurement into a zero or use a bare PID for identity.
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};
use windows::{
    Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS},
    Win32::{
        Foundation::*,
        Storage::FileSystem::QueryDosDeviceW,
        System::{Threading::*, WindowsProgramming::SYSTEM_PROCESS_INFORMATION},
    },
    core::{BOOL, PCWSTR, PWSTR, Result},
};

pub struct OwnedHandle(pub(crate) HANDLE);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    pub threads: u32,
    pub started: Option<u64>,
    pub cpu_ticks: Option<u64>,
    pub working_set: Option<usize>,
    pub handles: Option<u32>,
    /// Read and written since the start: files, network and devices together.
    pub bytes: Option<[u64; 2]>,
    /// Windows runs it slowly to save power.
    pub efficient: bool,
    pub image: Option<PathBuf>,
}

pub fn ticks(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

pub(super) fn process_times(handle: HANDLE) -> Option<[FILETIME; 4]> {
    let [mut created, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
    unsafe { GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut user) }.ok()?;
    Some([created, exit, kernel, user])
}

fn times(handle: HANDLE) -> Option<(u64, u64)> {
    let [created, _, kernel, user] = process_times(handle)?;
    // An exited process can return 259 (STILL_ACTIVE). Only a nonsignaled
    // process object confirms it is still running. Never wait on the UI thread.
    if unsafe { WaitForSingleObject(handle, 0) } != WAIT_TIMEOUT {
        return None;
    }
    Some((ticks(created), ticks(kernel).saturating_add(ticks(user))))
}

fn query(pid: u32) -> Option<OwnedHandle> {
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    unsafe { OpenProcess(access, false, pid) }
        .ok()
        .map(OwnedHandle)
}

fn image(handle: HANDLE) -> Option<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    let read = |text: &mut [u16]| -> Result<PathBuf> {
        let mut size = text.len() as u32;
        unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(text.as_mut_ptr()),
                &mut size,
            )?;
        }
        Ok(OsString::from_wide(&text[..size as usize]).into())
    };
    // Keep the common path on the stack, retry only when it did not fit.
    match read(&mut [0; 1024]) {
        Err(e) if e.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() => {
            read(&mut vec![0; 32768]).ok()
        }
        result => result.ok(),
    }
}

pub fn identity(pid: u32) -> Option<(u64, Option<PathBuf>)> {
    Held::new(pid).map(|process| (process.started, process.image))
}

/// The same without the file, which takes most of the time.
pub(super) fn started(pid: u32) -> Option<u64> {
    Some(times(query(pid)?.0)?.0)
}

/// The identity of a process that somebody asks for again and again. While it is
/// held, Windows gives the number of the process to no other one.
pub(super) struct Held {
    handle: OwnedHandle,
    pub started: u64,
    pub image: Option<PathBuf>,
}

// A handle belongs to the whole program.
unsafe impl Send for Held {}

impl Held {
    pub fn new(pid: u32) -> Option<Self> {
        let handle = query(pid)?;
        Some(Self {
            started: times(handle.0)?.0,
            image: image(handle.0),
            handle,
        })
    }

    pub fn runs(&self) -> bool {
        unsafe { WaitForSingleObject(self.handle.0, 0) == WAIT_TIMEOUT }
    }

    /// Set when the process ends.
    pub fn end(&self) -> HANDLE {
        self.handle.0
    }
}

/// Windows itself stops together with such a process.
pub(super) fn critical(handle: &OwnedHandle) -> Result<bool> {
    let mut critical = BOOL::default();
    unsafe { IsProcessCritical(handle.0, &mut critical)? };
    Ok(critical.as_bool())
}

/// A handle to exactly the process that was shown. The number alone may already
/// belong to another program. One that has ended is not found.
pub(super) fn open(
    pid: u32,
    started: u64,
    access: PROCESS_ACCESS_RIGHTS,
) -> io::Result<OwnedHandle> {
    let access = access | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    let handle = match unsafe { OpenProcess(access, false, pid) } {
        Ok(handle) => OwnedHandle(handle),
        // No process has this number now.
        Err(e) if e.code() == ERROR_INVALID_PARAMETER.to_hresult() => {
            return Err(io::ErrorKind::NotFound.into());
        }
        Err(e) => return Err(e.into()),
    };
    let now = times(handle.0).ok_or(io::ErrorKind::NotFound)?;
    if now.0 != started {
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok(handle)
}

/// A process that is just ending refuses everything for a moment.
const LAST_MOMENT: u32 = 200;

/// End exactly the process that was shown. One that has already ended is what
/// the user wanted.
pub fn terminate(pid: u32, started: u64) -> io::Result<()> {
    if pid == std::process::id() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let handle = match open(pid, started, PROCESS_TERMINATE) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        handle => handle?,
    };
    if critical(&handle)? {
        return Err(io::ErrorKind::Unsupported.into());
    }
    unsafe {
        match TerminateProcess(handle.0, 1) {
            Err(_) if WaitForSingleObject(handle.0, LAST_MOMENT) == WAIT_OBJECT_0 => Ok(()),
            result => Ok(result?),
        }
    }
}

/// Held only for the instance currently shown in process properties.
/// Poll the original object, even when its PID is no longer in the list.
pub struct InstanceWatch(OwnedHandle);

#[derive(Debug, PartialEq, Eq)]
pub enum Lifetime {
    Running,
    Exited(Option<u64>),
    Unknown,
}

impl InstanceWatch {
    pub fn open(pid: u32, started: u64) -> Option<Self> {
        let handle = query(pid)?;
        (ticks(process_times(handle.0)?[0]) == started).then_some(Self(handle))
    }

    pub fn poll(&self) -> Lifetime {
        let handle = self.0.0;
        match unsafe { WaitForSingleObject(handle, 0) } {
            WAIT_TIMEOUT => Lifetime::Running,
            WAIT_OBJECT_0 => {
                // The exit field is defined only after the process has exited.
                let at = process_times(handle)
                    .map(|t| ticks(t[1]))
                    .filter(|t| *t > 0);
                Lifetime::Exited(at)
            }
            _ => Lifetime::Unknown,
        }
    }
}

/// Paths of the programs that run now, or when nobody could tell one. Windows
/// takes longer to tell them than everything else, and a process keeps the one
/// it was started from.
static IMAGES: Mutex<BTreeMap<(u32, u64), std::result::Result<PathBuf, Instant>>> =
    Mutex::new(BTreeMap::new());
/// Parts of Windows have no path at all. They are asked again only so often.
const AGAIN: Duration = Duration::from_secs(60);

/// The path of a program that this user may not open. It begins with a device.
fn device_image(pid: u32) -> Option<String> {
    #[repr(C)]
    struct Request {
        pid: usize,
        name: UNICODE_STRING,
    }
    const PROCESS_ID_INFORMATION: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(88);
    let mut text = [0u16; 1024];
    let mut request = Request {
        pid: pid as usize,
        name: UNICODE_STRING {
            Length: 0,
            MaximumLength: size_of_val(&text) as u16,
            Buffer: PWSTR(text.as_mut_ptr()),
        },
    };
    unsafe {
        NtQuerySystemInformation(
            PROCESS_ID_INFORMATION,
            (&raw mut request).cast(),
            size_of::<Request>() as u32,
            std::ptr::null_mut(),
        )
    }
    .ok()
    .ok()?;
    let length = usize::from(request.name.Length) / 2;
    (length > 0).then(|| String::from_utf16(text.get(..length)?).ok())?
}

/// The devices behind the letters of drives.
fn drives() -> Vec<(String, char)> {
    let device = |letter: char| {
        let mut text = [0; 512];
        let drive = [letter as u16, u16::from(b':'), 0];
        let size = unsafe { QueryDosDeviceW(PCWSTR(drive.as_ptr()), Some(&mut text)) };
        let device = text.get(..size as usize)?.split(|c| *c == 0).next()?;
        (!device.is_empty()).then(|| (String::from_utf16_lossy(device) + r"\", letter))
    };
    ('A'..='Z').filter_map(device).collect()
}

fn on_drive(path: &str, drives: &[(String, char)]) -> Option<PathBuf> {
    let (rest, letter) = drives
        .iter()
        .find_map(|(device, letter)| Some((path.strip_prefix(device.as_str())?, letter)))?;
    Some(format!(r"{letter}:\{rest}").into())
}

pub fn snapshot() -> io::Result<Vec<Process>> {
    snapshot_where(|_| true)
}

pub fn snapshot_where(include: impl Fn(u32) -> bool) -> io::Result<Vec<Process>> {
    Ok(read(include)?.0)
}

fn name(process: &SYSTEM_PROCESS_INFORMATION) -> String {
    let name = process.ImageName;
    if name.Buffer.is_null() {
        return String::new();
    }
    let len = usize::from(name.Length) / 2;
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(name.Buffer.0, len) })
}

/// Only what the processes are called, without a look at each of them.
pub fn names() -> io::Result<HashMap<u32, String>> {
    let mut names = HashMap::new();
    super::pause::each(|process, _| {
        names.insert(super::pause::number(process), name(process));
    })?;
    Ok(names)
}

/// The requested processes and the whole computer at one moment. Windows gives
/// the numbers of all processes in one answer, also of those that this user may
/// not open. Only the program and its economy need a look at each of them.
pub fn read(include: impl Fn(u32) -> bool) -> io::Result<(Vec<Process>, System)> {
    read_with(include, true, |_| (), |_, _| ())
}

/// The same for somebody who does not need to know which ones save energy. A
/// process is opened only once then, for its program.
pub fn read_plain() -> io::Result<(Vec<Process>, System)> {
    read_with(|_| true, false, |_| (), |_, _| ())
}

/// The same for somebody who wants to know more: what Windows says about each
/// of the processes, and a handle to those that this user may open.
pub(super) fn read_with(
    include: impl Fn(u32) -> bool,
    economy: bool,
    mut listed: impl FnMut(&SYSTEM_PROCESS_INFORMATION),
    mut opened: impl FnMut(&Process, &OwnedHandle),
) -> io::Result<(Vec<Process>, System)> {
    let mut rows = Vec::new();
    let mut held = super::pause::Held::default();
    let mut sessions = HashMap::new();
    let mut count = 0;
    super::pause::each(|process, threads| {
        let pid = super::pause::number(process);
        // The first one stands for the time when nothing runs.
        if pid == 0 {
            return;
        }
        count += 1;
        held.add(pid, threads);
        sessions.insert(pid, process.SessionId);
        if !include(pid) {
            return;
        }
        listed(process);
        // Two parts of the answer that have no names in the headers: the times
        // follow four other numbers, the bytes three counts.
        let part = |at: usize| {
            let bytes = &process.Reserved1[at..at + 8];
            u64::from_ne_bytes(bytes.try_into().unwrap())
        };
        let bytes = [3, 4].map(|n| process.Reserved7[n] as u64);
        rows.push(Process {
            pid,
            name: name(process),
            threads: process.NumberOfThreads,
            started: Some(part(24)).filter(|t| *t > 0),
            cpu_ticks: Some(part(32).saturating_add(part(40))),
            working_set: Some(process.WorkingSetSize),
            handles: Some(process.HandleCount),
            bytes: Some(bytes),
            efficient: false,
            image: None,
        });
    })?;
    let system = System {
        sessions,
        ..System::now(held.all(), count)
    };
    let mut images = IMAGES.lock().unwrap_or_else(|e| e.into_inner());
    let drives = std::cell::LazyCell::new(drives);
    for row in &mut rows {
        let Some(started) = row.started else {
            continue;
        };
        let key = (row.pid, started);
        let known = images.get(&key);
        let ask = known.is_none_or(|k| k.as_ref().is_err_and(|at| at.elapsed() >= AGAIN));
        let known = known.and_then(|k| k.as_ref().ok()).cloned();
        let runs = row.threads > 0;
        // Without threads it has ended or is a part of Windows.
        let handle = (economy || ask || !runs).then(|| query(row.pid));
        let Some(handle) = handle.flatten() else {
            row.image = known.or_else(|| {
                let path = ask.then(|| device_image(row.pid)).flatten()?;
                let path = on_drive(&path, &drives)?;
                // The number may already belong to another process.
                let same = path.file_name()?.to_string_lossy();
                same.eq_ignore_ascii_case(&row.name).then_some(path)
            });
            if ask {
                images.insert(key, row.image.clone().ok_or_else(Instant::now));
            }
            continue;
        };
        match times(handle.0) {
            Some((start, _)) if start == started => {
                row.image = known.or_else(|| ask.then(|| image(handle.0)).flatten());
                row.efficient = super::process_control::read_efficiency(&handle).unwrap_or(false);
                if ask {
                    images.insert(key, row.image.clone().ok_or_else(Instant::now));
                }
                opened(row, &handle);
            }
            // It has ended, only somebody still holds it.
            _ => {
                row.started = None;
                row.cpu_ticks = None;
                row.working_set = None;
                row.handles = None;
                row.bytes = None;
            }
        }
    }
    rows.sort_by_key(|p| p.pid);
    // The paths of ended processes go away with a new list of all.
    if rows.len() == count {
        images.retain(|key, _| {
            rows.binary_search_by_key(&key.0, |p| p.pid)
                .is_ok_and(|n| rows[n].started == Some(key.1))
        });
    }
    Ok((rows, system))
}

#[derive(Clone, Debug, Default)]
pub struct System {
    pub total_ticks: Option<u64>,
    pub idle_ticks: Option<u64>,
    pub memory: Option<(u64, u64)>,
    /// How many processes there are.
    pub count: usize,
    /// The processes that are held and do not run.
    pub paused: HashSet<u32>,
    /// The session that each process belongs to.
    pub sessions: HashMap<u32, u32>,
    /// Those with a window, and whether one of their windows does not answer.
    /// Empty where nobody asked.
    pub windows: HashMap<u32, bool>,
}

impl System {
    fn now(paused: HashSet<u32>, count: usize) -> Self {
        use windows::Win32::System::SystemInformation::*;
        let mut system = Self {
            paused,
            count,
            ..Self::default()
        };
        let [mut idle, mut kernel, mut user] = [FILETIME::default(); 3];
        // GetSystemTimes includes idle in kernel time. On multi-group hosts it
        // covers only the caller's group, not all available CPUs.
        if unsafe { GetActiveProcessorGroupCount() } == 1
            && unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }
                .is_ok()
        {
            system.total_ticks = ticks(kernel).checked_add(ticks(user));
            system.idle_ticks = Some(ticks(idle));
        }
        let mut mem = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_ok() {
            system.memory = Some((mem.ullTotalPhys, mem.ullAvailPhys));
        }
        system
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_tracks_a_disposable_child_even_with_exit_code_259() -> std::io::Result<()> {
        use std::{
            io::Read,
            process::{Command, Stdio},
        };
        const CHILD: &str = "NEW_WIN_WATCH_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            // A closed pipe lets the child finish even if the parent fails.
            let _ = std::io::stdin().read_exact(&mut [0]);
            std::process::exit(259);
        }
        let mut child = Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "native::processes::tests::watch_tracks_a_disposable_child_even_with_exit_code_259",
            ])
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        let pid = child.id();
        let (started, _) = identity(pid).unwrap();
        assert!(InstanceWatch::open(pid, started + 1).is_none());
        let watch = InstanceWatch::open(pid, started).unwrap();
        assert_eq!(watch.poll(), Lifetime::Running);
        drop(child.stdin.take());
        assert_eq!(child.wait()?.code(), Some(259));
        let Lifetime::Exited(Some(at)) = watch.poll() else {
            panic!("missing exit time");
        };
        assert!(at >= started);
        assert_eq!(watch.poll(), Lifetime::Exited(Some(at)));
        // The watch keeps the terminated process object alive. An identity
        // lookup must not misread its application exit code as STILL_ACTIVE.
        assert_eq!(identity(pid), None);
        Ok(())
    }

    #[test]
    fn a_long_executable_path_keeps_its_identity() -> std::io::Result<()> {
        use std::{
            fs,
            io::Read,
            process::{Command, Stdio},
        };
        const CHILD: &str = "NEW_WIN_LONG_IMAGE_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let _ = std::io::stdin().read_exact(&mut [0]);
            return Ok(());
        }
        let root = std::env::temp_dir().join(format!("nw-long-image-{}", std::process::id()));
        fs::create_dir(&root)?;
        let mut path = root.clone();
        let mut dirs = vec![root];
        for n in 0..10 {
            path.push(format!("{n}-{}", "folder".repeat(17)));
            fs::create_dir(&path)?;
            dirs.push(path.clone());
        }
        path.push("fixture.exe");
        fs::copy(std::env::current_exe()?, &path)?;
        let expected = fs::canonicalize(&path)?;
        let result = Command::new(&expected)
            .args([
                "--exact",
                "native::processes::tests::a_long_executable_path_keeps_its_identity",
            ])
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .and_then(|mut child| {
                let actual = identity(child.id()).and_then(|(_, path)| path);
                drop(child.stdin.take());
                let exit = child.wait()?;
                Ok((actual.map(fs::canonicalize).transpose()?, exit))
            });
        fs::remove_file(&path)?;
        for dir in dirs.iter().rev() {
            fs::remove_dir(dir)?;
        }
        let (actual, exit) = result?;
        assert!(exit.success());
        assert_eq!(actual, Some(expected));
        Ok(())
    }

    #[test]
    fn terminate_ends_only_the_exact_instance() -> std::io::Result<()> {
        use std::process::{Command, Stdio};
        const CHILD: &str = "NEW_WIN_TERMINATE_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let _ = std::io::stdin().read_line(&mut String::new());
            return Ok(());
        }
        let mut child = Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "native::processes::tests::terminate_ends_only_the_exact_instance",
            ])
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        let pid = child.id();
        let (started, _) = identity(pid).unwrap();
        // The number belongs to another process now, so the one meant is gone.
        terminate(pid, started + 1)?;
        assert!(child.try_wait()?.is_none());
        terminate(pid, started)?;
        assert_eq!(child.wait()?.code(), Some(1));
        // Ended, while somebody still holds its handle, and gone for good.
        terminate(pid, started)?;
        drop(child);
        terminate(pid, started)?;
        let kind = |access| open(pid, started, access).err().map(|e| e.kind());
        let access = PROCESS_SET_INFORMATION;
        assert_eq!(kind(access), Some(std::io::ErrorKind::NotFound));
        assert!(terminate(std::process::id(), identity(std::process::id()).unwrap().0).is_err());
        Ok(())
    }

    #[test]
    fn one_answer_tells_the_same_as_a_look_at_each_process() -> io::Result<()> {
        let (rows, system) = read(|_| true)?;
        assert!(system.count == rows.len() && rows.is_sorted_by_key(|p| p.pid));
        assert!(rows.iter().all(|p| p.pid != 0 && !p.name.is_empty()));
        let mut checked = 0;
        for row in &rows {
            // The numbers of this user grow meanwhile, those of the start do not.
            let Some(handle) = query(row.pid) else {
                // The system itself may not be opened. One that had ended before
                // the answer has no times and no memory in it.
                let ended = row.started.is_none() && row.pid != 4;
                assert!(ended || row.working_set.is_some() && row.cpu_ticks.is_some());
                continue;
            };
            // One that ends here has no path any more, and then no times.
            let path = image(handle.0);
            let Some((started, cpu)) = times(handle.0) else {
                continue;
            };
            // One that is just ending loses its path before the rest.
            if row.started != Some(started) || path.is_none() && row.image.is_some() {
                continue;
            }
            assert!(row.cpu_ticks.is_some_and(|before| before <= cpu));
            assert_eq!(row.image, path, "{}", row.name);
            checked += 1;
        }
        assert!(checked > 5);
        // The second reading takes the paths that it already knows.
        let own = |rows: &[Process]| rows.iter().find(|p| p.pid == std::process::id()).cloned();
        let (before, now) = (own(&rows).unwrap(), own(&snapshot()?).unwrap());
        assert_eq!((before.started, before.image), (now.started, now.image));
        assert!(snapshot_where(|pid| pid == 4)?.len() == 1 && read(|_| false)?.1.count > 5);
        assert_eq!(names()?.get(&std::process::id()), Some(&now.name));
        // Without the economy only that is missing.
        let known: HashMap<_, _> = rows
            .iter()
            .map(|p| ((p.pid, p.started), &p.image))
            .collect();
        let plain = read_plain()?.0;
        for row in plain.iter().filter(|p| p.started.is_some()) {
            let before = known.get(&(row.pid, row.started));
            assert!(before.is_none_or(|before| **before == row.image), "{row:?}");
        }
        assert!(own(&plain).unwrap().bytes.is_some());
        Ok(())
    }

    #[test]
    fn a_program_that_may_not_be_opened_still_has_a_path() {
        let own = std::process::id();
        let path = on_drive(&device_image(own).unwrap(), &drives()).unwrap();
        assert_eq!(Some(path), identity(own).unwrap().1);
        assert_eq!(on_drive(r"\Device\Mup\host\folder\a.exe", &drives()), None);
        let disks = [(r"\Device\HarddiskVolume1\".into(), 'C')];
        let there = |path| on_drive(path, &disks);
        assert_eq!(there(r"\Device\HarddiskVolume12\a.exe"), None);
        let known = there(r"\Device\HarddiskVolume1\a.exe");
        assert_eq!(known, Some(r"C:\a.exe".into()));
    }

    #[test]
    fn an_ended_process_has_no_numbers_while_it_is_still_held() -> io::Result<()> {
        use std::process::{Command, Stdio};
        let mut child = Command::new(r"C:\Windows\System32\cmd.exe")
            .args(["/d", "/c", "set /p x="])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        let pid = child.id();
        let one = || Ok::<_, io::Error>(snapshot_where(|n| n == pid)?.pop());
        assert!(one()?.is_some_and(|p| p.started.is_some() && p.image.is_some()));
        drop(child.stdin.take());
        child.wait()?;
        // The child still holds its handle.
        assert!(one()?.is_none_or(|p| p.started.is_none() && p.working_set.is_none()));
        let plain = read_plain()?.0.into_iter().find(|p| p.pid == pid);
        assert!(plain.is_none_or(|p| p.started.is_none() && p.working_set.is_none()));
        Ok(())
    }

    #[test]
    fn current_process_has_stable_identity_without_elevation() -> io::Result<()> {
        let pid = std::process::id();
        let first = snapshot()?;
        let self_row = first.iter().find(|p| p.pid == pid).unwrap();
        let now = identity(pid).unwrap();
        assert_eq!(self_row.started, Some(now.0));
        assert_eq!(self_row.image, now.1);
        assert!(self_row.cpu_ticks.is_some());
        assert!(self_row.working_set.is_some_and(|v| v > 0));
        assert!(identity(0).is_none());
        Ok(())
    }
}
