//! What the plain process list does not carry: owner, handles, priority and
//! architecture. Anything Windows keeps from this user stays None.
use super::{
    about, pause,
    process_control::{self, Priority},
    processes::{self, OwnedHandle, Process},
    services,
};
use std::{
    collections::{BTreeMap, HashMap},
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Security::{
            GetLengthSid, IsWellKnownSid, LookupAccountSidW, PSID, SID_NAME_USE,
            WinLocalServiceSid, WinLocalSystemSid, WinNetworkServiceSid,
        },
        System::{RemoteDesktop::*, SystemInformation::*, Threading::*},
    },
    core::PWSTR,
};

#[derive(Clone, Debug)]
pub struct Detail {
    pub process: Process,
    /// The process that started this one, while it still runs.
    pub parent: Option<(u32, u64)>,
    /// The owner, or the account of the services in it.
    pub user: Option<String>,
    pub priority: Option<Priority>,
    pub architecture: Option<&'static str>,
    /// The services that run in this process.
    pub services: Vec<String>,
}

/// The accounts of Windows itself are called as the services call them, in every
/// language of Windows.
pub(super) fn account(sid: PSID) -> Option<String> {
    let own = [
        (WinLocalSystemSid, "LocalSystem"),
        (WinLocalServiceSid, "LocalService"),
        (WinNetworkServiceSid, "NetworkService"),
    ];
    let own = own
        .into_iter()
        .find(|(kind, _)| unsafe { IsWellKnownSid(sid, *kind) }.as_bool());
    if let Some((_, name)) = own {
        return Some(name.into());
    }
    let (mut name, mut domain) = ([0; 257], [0; 257]);
    let (mut name_len, mut domain_len) = (name.len() as u32, domain.len() as u32);
    let mut kind = SID_NAME_USE::default();
    unsafe {
        LookupAccountSidW(
            None,
            sid,
            Some(PWSTR(name.as_mut_ptr())),
            &mut name_len,
            Some(PWSTR(domain.as_mut_ptr())),
            &mut domain_len,
            &mut kind,
        )
    }
    .ok()?;
    Some(String::from_utf16_lossy(&name[..name_len as usize]))
}

/// Without administrator rights Windows names only the owner of the processes
/// that this user could open anyway.
pub(super) fn owners() -> io::Result<HashMap<u32, String>> {
    let mut first = std::ptr::null_mut();
    let mut count = 0;
    let mut names: HashMap<Vec<u8>, Option<String>> = HashMap::new();
    let mut owners = HashMap::new();
    unsafe {
        WTSEnumerateProcessesW(None, 0, 1, &mut first, &mut count)?;
        for item in std::slice::from_raw_parts(first, count as usize) {
            let sid = item.pUserSid;
            if sid.is_invalid() {
                continue;
            }
            let bytes = std::slice::from_raw_parts(sid.0 as *const u8, GetLengthSid(sid) as usize);
            let name = names.entry(bytes.to_vec()).or_insert_with(|| account(sid));
            if let Some(name) = name {
                owners.insert(item.ProcessId, name.clone());
            }
        }
        WTSFreeMemory(first.cast());
    }
    Ok(owners)
}

pub(super) fn handles(process: &OwnedHandle) -> Option<u32> {
    let mut count = 0;
    unsafe { GetProcessHandleCount(process.0, &mut count) }.ok()?;
    Some(count)
}

/// Everything a process has read and written since its start.
#[derive(Clone, Debug)]
pub struct Transfer {
    pub pid: u32,
    pub started: Option<u64>,
    pub name: String,
    pub image: Option<PathBuf>,
    pub cpu_ticks: Option<u64>,
    /// Read and written bytes of files, network and devices together.
    pub bytes: Option<[u64; 2]>,
    /// Held, so it does not run.
    pub paused: bool,
    /// The session of the person that it works for.
    pub session: Option<u32>,
}

pub fn transfers() -> io::Result<Vec<Transfer>> {
    let (all, system) = processes::read_plain()?;
    Ok(all
        .into_iter()
        .map(|p| Transfer {
            paused: system.paused.contains(&p.pid),
            session: system.sessions.get(&p.pid).copied(),
            pid: p.pid,
            started: p.started,
            name: p.name,
            image: p.image,
            cpu_ticks: p.cpu_ticks,
            bytes: p.bytes,
        })
        .collect())
}

pub(super) fn architecture(process: &OwnedHandle) -> Option<&'static str> {
    let mut info = PROCESS_MACHINE_INFORMATION::default();
    unsafe {
        GetProcessInformation(
            process.0,
            ProcessMachineTypeInfo,
            (&mut info as *mut PROCESS_MACHINE_INFORMATION).cast(),
            size_of::<PROCESS_MACHINE_INFORMATION>() as u32,
        )
    }
    .ok()?;
    machine(info.ProcessMachine)
}

fn machine(kind: IMAGE_FILE_MACHINE) -> Option<&'static str> {
    match kind {
        IMAGE_FILE_MACHINE_AMD64 => Some("x64"),
        IMAGE_FILE_MACHINE_I386 => Some("x86"),
        IMAGE_FILE_MACHINE_ARM64 => Some("ARM64"),
        _ => None,
    }
}

/// The class whose processes begin with this priority. Windows tells the number
/// also for a process that this user may not open.
fn class(base: i32) -> Priority {
    match base {
        ..=4 => Priority::Low,
        5..=6 => Priority::BelowNormal,
        7..=9 => Priority::Normal,
        10..=12 => Priority::AboveNormal,
        13..=15 => Priority::High,
        16.. => Priority::Realtime,
    }
}

/// What a program file was built for. Files of running programs do not change.
fn built_for(image: &Path) -> Option<&'static str> {
    static KNOWN: Mutex<BTreeMap<PathBuf, Option<&'static str>>> = Mutex::new(BTreeMap::new());
    let read = || -> io::Result<u16> {
        let mut file = File::open(image)?;
        let mut offset = [0; 4];
        file.seek(SeekFrom::Start(0x3c))?;
        file.read_exact(&mut offset)?;
        let mut header = [0; 6];
        file.seek(SeekFrom::Start(u32::from_le_bytes(offset).into()))?;
        file.read_exact(&mut header)?;
        match &header {
            [b'P', b'E', 0, 0, machine @ ..] => Ok(u16::from_le_bytes(*machine)),
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    };
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = known.get(image) {
        return *found;
    }
    let found = read().ok().and_then(|n| machine(IMAGE_FILE_MACHINE(n)));
    known.insert(image.into(), found);
    found
}

/// What stays the same as long as a process runs: its owner and what it was
/// built for.
type Known = HashMap<(u32, Option<u64>), (Option<String>, Option<&'static str>)>;

pub fn list() -> io::Result<(Vec<Detail>, processes::System)> {
    // Windows needs longer to name the owners than for all the rest, so it is
    // asked when there is a new process, and sometimes about those without one.
    static KNOWN: Mutex<Option<(Instant, Known)>> = Mutex::new(None);
    const AGAIN: Duration = Duration::from_secs(60);
    let mut hosted = services::hosted().unwrap_or_default();
    let (mut bases, mut priorities) = (HashMap::new(), HashMap::new());
    let mut parents = HashMap::new();
    let mut built = HashMap::new();
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let (asked, mut before) = known
        .take()
        .map_or((None, Known::new()), |k| (Some(k.0), k.1));
    let (rows, system) = processes::read_with(
        |_| true,
        true,
        |p| {
            bases.insert(pause::number(p), p.BasePriority);
            // It has no name in the headers of Windows.
            parents.insert(pause::number(p), p.Reserved2 as usize as u32);
        },
        |process, handle| {
            if let Ok(priority) = process_control::read_priority(handle) {
                priorities.insert(process.pid, priority);
            }
            if !before.contains_key(&(process.pid, process.started)) {
                built.insert(process.pid, architecture(handle));
            }
        },
    )?;
    let key = |process: &Process| (process.pid, process.started);
    let asked = asked
        .filter(|at| at.elapsed() < AGAIN && rows.iter().all(|p| before.contains_key(&key(p))));
    // Without the owners the rest is still worth showing.
    let owners = asked.is_none().then(owners).transpose();
    let failed = owners.is_err();
    let owners = owners.ok().flatten().unwrap_or_default();
    let mut now = Known::with_capacity(rows.len());
    let starts: HashMap<_, _> = rows.iter().map(key).collect();
    let rows = rows
        .into_iter()
        .map(|process| {
            let (pid, key) = (process.pid, key(&process));
            // The number alone can belong to a later process by now.
            let parent = parents.get(&pid).and_then(|parent| {
                let started = (*starts.get(parent)?)?;
                (started < process.started?).then_some((*parent, started))
            });
            let host = hosted.remove(&pid).unwrap_or_default();
            // Without the name of the computer or of Windows, as the owners.
            let account = host.account.as_deref().and_then(|a| a.rsplit('\\').next());
            let (user, architecture) = before.remove(&key).unwrap_or_default();
            let user = user.or_else(|| owners.get(&pid).cloned());
            let architecture = architecture
                .or_else(|| built.remove(&pid)?)
                .or_else(|| built_for(process.image.as_deref()?));
            now.insert(key, (user.clone(), architecture));
            Detail {
                user: user.or_else(|| account.map(str::to_owned)),
                services: host.titles,
                priority: priorities
                    .remove(&pid)
                    .or_else(|| bases.get(&pid).map(|base| class(*base))),
                architecture,
                parent,
                process,
            }
        })
        .collect();
    if !failed {
        *known = Some((asked.unwrap_or_else(Instant::now), now));
    }
    Ok((rows, system))
}

/// How these processes were started. One that Windows keeps from this user has an
/// empty text. A command can hold private words: never store it.
pub fn commands(of: Vec<(u32, u64)>) -> Vec<((u32, u64), String)> {
    let read = |(pid, started)| {
        let process = process_control::open(pid, started, PROCESS_ACCESS_RIGHTS(0)).ok()?;
        about::command_line(&process)
    };
    of.into_iter()
        .map(|process| (process, read(process).unwrap_or_default()))
        .collect()
}

/// Open handles of one process.
pub fn handle_count(pid: u32, started: u64) -> Option<u32> {
    let process = process_control::open(pid, started, PROCESS_ACCESS_RIGHTS(0));
    handles(&process.ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_bytes_are_counted_for_this_test() {
        let own = || {
            let all = transfers().unwrap();
            let own = all.into_iter().find(|t| t.pid == std::process::id());
            own.unwrap().bytes.unwrap()
        };
        let before = own();
        let path = std::env::temp_dir().join(format!("new_win-io-{}", std::process::id()));
        std::fs::write(&path, vec![1; 1 << 20]).unwrap();
        let after = own();
        std::fs::remove_file(path).unwrap();
        assert!(after[1] - before[1] >= 1 << 20);
    }

    #[test]
    fn a_command_belongs_to_one_process_and_not_to_its_number() {
        let own = std::process::id();
        let (started, _) = processes::identity(own).unwrap();
        let found = commands(vec![(own, started), (own, started + 1)]);
        let program = std::env::current_exe().unwrap();
        let name = program.file_stem().unwrap().to_str().unwrap();
        assert!(found[0].1.contains(name), "{found:?}");
        assert!(found[1].1.is_empty());
    }

    #[test]
    fn an_account_of_windows_has_the_name_that_services_use() {
        use windows::Win32::Security::CreateWellKnownSid;
        for (kind, name) in [
            (WinLocalSystemSid, "LocalSystem"),
            (WinNetworkServiceSid, "NetworkService"),
        ] {
            let mut raw = [0_u8; 68];
            let mut size = raw.len() as u32;
            let sid = PSID(raw.as_mut_ptr().cast());
            unsafe { CreateWellKnownSid(kind, None, Some(sid), &mut size) }.unwrap();
            assert_eq!(account(sid).as_deref(), Some(name));
        }
    }

    #[test]
    fn this_test_has_an_owner_handles_priority_and_architecture() {
        let (all, _) = list().unwrap();
        // The second time the owners are known already.
        let (again, _) = list().unwrap();
        let about = |all: &[Detail]| -> HashMap<_, _> {
            let one = |d: &Detail| {
                let known = (d.user.clone(), d.architecture, d.services.clone());
                ((d.process.pid, d.process.started), known)
            };
            all.iter().map(one).collect()
        };
        let (first, second) = (about(&all), about(&again));
        for (process, known) in &second {
            let before = first.get(process);
            assert!(before.is_none_or(|before| before == known), "{known:?}");
        }
        let own = all.iter().find(|d| d.process.pid == std::process::id());
        let own = own.unwrap();
        // The test runner has started it and waits for it.
        let parent = own.parent.unwrap();
        let runs = |d: &Detail| (d.process.pid, d.process.started) == (parent.0, Some(parent.1));
        assert!(all.iter().any(runs));
        assert!(own.user.is_some() && own.priority.is_some());
        assert!(own.process.handles.is_some_and(|n| n > 0));
        let expected = if cfg!(target_arch = "x86_64") {
            "x64"
        } else {
            "ARM64"
        };
        assert_eq!(own.architecture, Some(expected));
        // The same from the file and from the number of Windows.
        assert_eq!(built_for(&std::env::current_exe().unwrap()), Some(expected));
        assert_eq!(built_for(Path::new(r"C:\Windows\win.ini")), None);
        let system = all.iter().find(|d| d.process.name == "csrss.exe").unwrap();
        assert_eq!(system.priority, Some(Priority::High));
        assert!(system.architecture.is_some());
        // Windows tells the account of every service, also without the rights
        // to open its process.
        let named = |d: &&Detail| d.user.is_some();
        let hosts = all.iter().filter(|d| d.process.name == "svchost.exe");
        assert!(hosts.clone().filter(named).count() * 2 > hosts.count());
    }
}
