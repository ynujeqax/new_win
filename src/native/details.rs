//! What the plain process list does not carry: owner, handles, priority and
//! architecture. Anything Windows keeps from this user stays None.
use super::{
    pause,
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
    /// The owner, or the account of the services in it.
    pub user: Option<String>,
    pub priority: Option<Priority>,
    pub architecture: Option<&'static str>,
    /// The services that run in this process.
    pub services: Vec<String>,
}

/// The accounts of Windows itself are called as the services call them, in every
/// language of Windows.
fn account(sid: PSID) -> Option<String> {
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
}

pub fn transfers() -> io::Result<Vec<Transfer>> {
    let (all, system) = processes::read(|_| true)?;
    Ok(all
        .into_iter()
        .map(|p| Transfer {
            paused: system.paused.contains(&p.pid),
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

pub fn list() -> io::Result<(Vec<Detail>, processes::System)> {
    // Without the owners the rest is still worth showing.
    let owners = owners().unwrap_or_default();
    let mut hosted = services::hosted().unwrap_or_default();
    let mut bases = HashMap::new();
    pause::each(|p, _| {
        bases.insert(pause::number(p), p.BasePriority);
    })?;
    let (rows, system) = processes::read(|_| true)?;
    let rows = rows
        .into_iter()
        .map(|process| {
            let handle = process.started.and_then(|started| {
                process_control::open(process.pid, started, PROCESS_ACCESS_RIGHTS(0)).ok()
            });
            let handle = handle.as_ref();
            let host = hosted.remove(&process.pid).unwrap_or_default();
            // Without the name of the computer or of Windows, as the owners.
            let account = host.account.as_deref().and_then(|a| a.rsplit('\\').next());
            Detail {
                user: owners
                    .get(&process.pid)
                    .cloned()
                    .or_else(|| account.map(str::to_owned)),
                services: host.titles,
                priority: handle
                    .and_then(|h| process_control::read_priority(h).ok())
                    .or_else(|| bases.get(&process.pid).map(|base| class(*base))),
                architecture: handle
                    .and_then(architecture)
                    .or_else(|| built_for(process.image.as_deref()?)),
                process,
            }
        })
        .collect();
    Ok((rows, system))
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
        let own = all.iter().find(|d| d.process.pid == std::process::id());
        let own = own.unwrap();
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
