//! Change how one confirmed process runs. The identity is checked on the same
//! handle that carries the command. Nothing here outlives the process.
pub(super) use super::processes::open;
use super::processes::{self, OwnedHandle};
use std::{collections::HashMap, io};
use windows::Win32::System::{Diagnostics::ToolHelp::*, Threading::*};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    Realtime,
    High,
    AboveNormal,
    Normal,
    BelowNormal,
    Low,
}

impl Priority {
    pub const ALL: [(Self, PROCESS_CREATION_FLAGS); 6] = [
        (Self::Realtime, REALTIME_PRIORITY_CLASS),
        (Self::High, HIGH_PRIORITY_CLASS),
        (Self::AboveNormal, ABOVE_NORMAL_PRIORITY_CLASS),
        (Self::Normal, NORMAL_PRIORITY_CLASS),
        (Self::BelowNormal, BELOW_NORMAL_PRIORITY_CLASS),
        (Self::Low, IDLE_PRIORITY_CLASS),
    ];
}

pub(super) fn read_priority(handle: &OwnedHandle) -> io::Result<Priority> {
    let class = unsafe { GetPriorityClass(handle.0) };
    Priority::ALL
        .iter()
        .find(|(_, flag)| flag.0 == class)
        .map(|(priority, _)| *priority)
        .ok_or_else(io::Error::last_os_error)
}

pub fn priority(pid: u32, started: u64) -> io::Result<Priority> {
    read_priority(&open(pid, started, PROCESS_ACCESS_RIGHTS(0))?)
}

/// Returns what Windows really applied. Without the right to it, real time
/// quietly becomes high.
pub fn set_priority(pid: u32, started: u64, to: Priority) -> io::Result<Priority> {
    let handle = open(pid, started, PROCESS_SET_INFORMATION)?;
    let class = Priority::ALL.iter().find(|(p, _)| *p == to).unwrap().1;
    unsafe { SetPriorityClass(handle.0, class)? };
    read_priority(&handle)
}

/// The processors the process may use and those that exist, one bit each.
pub fn processors(pid: u32, started: u64) -> io::Result<(usize, usize)> {
    read_processors(&open(pid, started, PROCESS_ACCESS_RIGHTS(0))?)
}

pub(super) fn read_processors(handle: &OwnedHandle) -> io::Result<(usize, usize)> {
    let (mut own, mut all) = (0, 0);
    unsafe { GetProcessAffinityMask(handle.0, &mut own, &mut all)? };
    // shortcut: one processor group, add groups for more than 64 processors
    if own == 0 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok((own, all))
}

pub fn set_processors(pid: u32, started: u64, mask: usize) -> io::Result<usize> {
    let handle = open(pid, started, PROCESS_SET_INFORMATION)?;
    let (_, all) = read_processors(&handle)?;
    if mask == 0 || mask & !all != 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    unsafe { SetProcessAffinityMask(handle.0, mask)? };
    Ok(read_processors(&handle)?.0)
}

pub(super) fn read_efficiency(handle: &OwnedHandle) -> io::Result<bool> {
    let mut state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ..Default::default()
    };
    unsafe {
        GetProcessInformation(
            handle.0,
            ProcessPowerThrottling,
            (&raw mut state).cast(),
            size_of_val(&state) as u32,
        )?;
    }
    Ok(state.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0)
}

pub fn efficiency(pid: u32, started: u64) -> io::Result<bool> {
    read_efficiency(&open(pid, started, PROCESS_ACCESS_RIGHTS(0))?)
}

/// Switching it off returns the decision to Windows.
pub fn set_efficiency(pid: u32, started: u64, on: bool) -> io::Result<bool> {
    let handle = open(pid, started, PROCESS_SET_INFORMATION)?;
    let speed = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
    let mask = if on { speed } else { 0 };
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: mask,
        StateMask: mask,
    };
    unsafe {
        SetProcessInformation(
            handle.0,
            ProcessPowerThrottling,
            (&raw const state).cast(),
            size_of_val(&state) as u32,
        )?;
    }
    read_efficiency(&handle)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub pid: u32,
    pub parent: u32,
    pub started: u64,
    pub name: String,
}

/// Every process whose start time this user can read.
pub fn nodes() -> io::Result<Vec<Node>> {
    let mut nodes = Vec::new();
    unsafe {
        let list = OwnedHandle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        Process32FirstW(list.0, &mut entry)?;
        loop {
            if let Some((started, _)) = processes::identity(entry.th32ProcessID) {
                let end = entry.szExeFile.iter().position(|&c| c == 0);
                let name = &entry.szExeFile[..end.unwrap_or(entry.szExeFile.len())];
                nodes.push(Node {
                    pid: entry.th32ProcessID,
                    parent: entry.th32ParentProcessID,
                    started,
                    name: String::from_utf16_lossy(name),
                });
            }
            if Process32NextW(list.0, &mut entry).is_err() {
                return Ok(nodes);
            }
        }
    }
}

/// The process and everything it started, parents first. A parent number is
/// only a number: Windows reuses it after the parent has gone, so a child must
/// be younger than its parent.
pub fn tree(nodes: &[Node], root: (u32, u64)) -> Vec<Node> {
    let mut children: HashMap<u32, Vec<&Node>> = HashMap::new();
    for node in nodes {
        children.entry(node.parent).or_default().push(node);
    }
    let mut found: Vec<&Node> = nodes
        .iter()
        .filter(|n| (n.pid, n.started) == root)
        .take(1)
        .collect();
    let mut next = 0;
    while let Some(&parent) = found.get(next) {
        next += 1;
        for child in children.get(&parent.pid).into_iter().flatten() {
            if child.started >= parent.started && !found.iter().any(|n| n.pid == child.pid) {
                found.push(child);
            }
        }
    }
    found.into_iter().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Child, Command, Stdio};
    use windows::Win32::Foundation::E_ACCESSDENIED;

    #[test]
    fn a_tree_skips_children_older_than_a_reused_number() {
        let node = |pid, parent, started| Node {
            pid,
            parent,
            started,
            name: String::new(),
        };
        let nodes = [
            node(10, 12, 100),
            node(11, 10, 110),
            node(12, 11, 120),
            node(13, 10, 50),
            node(15, 2, 130),
        ];
        let pids = |root| -> Vec<u32> { tree(&nodes, root).iter().map(|n| n.pid).collect() };
        // The numbers form a loop. It must end.
        assert_eq!(pids((10, 100)), [10, 11, 12]);
        assert_eq!(pids((12, 120)), [12]);
        assert!(pids((10, 99)).is_empty());
    }

    #[test]
    fn a_real_child_belongs_to_the_tree_of_this_test() {
        let mut child = child();
        let nodes = nodes().unwrap();
        let own = nodes.iter().find(|n| n.pid == std::process::id()).unwrap();
        let found = tree(&nodes, (own.pid, own.started));
        assert!(found[0] == *own && found.iter().any(|n| n.pid == child.id()));
        drop(child.stdin.take());
        child.wait().unwrap();
    }
    fn child() -> Child {
        // Waits for its input to close, so it ends with the test.
        Command::new(r"C:\Windows\System32\cmd.exe")
            .args(["/d", "/c", "set /p x="])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    }

    fn started(pid: u32) -> u64 {
        // An impossible time first: the wrong instance is always refused.
        let error = open(pid, 1, PROCESS_ACCESS_RIGHTS(0)).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        processes::identity(pid).unwrap().0
    }

    /// Leaves everyone only the right to look at the child.
    fn protect(child: &Child) {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{Foundation::HANDLE, Security::*};
        let mut everyone = [0u64; SECURITY_MAX_SID_SIZE as usize / 8 + 1];
        let mut size = size_of_val(&everyone) as u32;
        let everyone = PSID(everyone.as_mut_ptr().cast());
        let mut list = [0u64; 32];
        let bytes = size_of_val(&list) as u32;
        let list = list.as_mut_ptr().cast();
        let mut about = SECURITY_DESCRIPTOR::default();
        let about = PSECURITY_DESCRIPTOR((&raw mut about).cast());
        let look = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
        unsafe {
            CreateWellKnownSid(WinWorldSid, None, Some(everyone), &mut size).unwrap();
            InitializeAcl(list, bytes, ACL_REVISION).unwrap();
            AddAccessAllowedAce(list, ACL_REVISION, look.0, everyone).unwrap();
            InitializeSecurityDescriptor(about, 1).unwrap();
            SetSecurityDescriptorDacl(about, true, Some(list), false).unwrap();
            let child = HANDLE(child.as_raw_handle());
            SetKernelObjectSecurity(child, DACL_SECURITY_INFORMATION, about).unwrap();
        }
    }

    #[test]
    fn a_refusal_of_windows_leaves_the_process_as_it_was() {
        let mut child = child();
        let pid = child.id();
        let at = started(pid);
        assert!(set_efficiency(pid, at, true).unwrap());
        assert!(!set_efficiency(pid, at, false).unwrap());
        protect(&child);
        let error = set_efficiency(pid, at, true).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(E_ACCESSDENIED.0));
        assert!(!efficiency(pid, at).unwrap());
        let error = set_priority(pid, at, Priority::Low).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(E_ACCESSDENIED.0));
        assert_eq!(priority(pid, at).unwrap(), Priority::Normal);
        drop(child.stdin.take());
        child.wait().unwrap();
    }

    #[test]
    fn settings_apply_to_a_disposable_child_only() {
        let mut child = child();
        let pid = child.id();
        let at = started(pid);
        assert_eq!(
            set_priority(pid, at, Priority::BelowNormal).unwrap(),
            Priority::BelowNormal
        );
        assert_eq!(priority(pid, at).unwrap(), Priority::BelowNormal);
        assert!(set_priority(pid, at + 1, Priority::Low).is_err());
        assert_eq!(priority(pid, at).unwrap(), Priority::BelowNormal);

        let (_, all) = processors(pid, at).unwrap();
        assert_eq!(set_processors(pid, at, 1).unwrap(), 1);
        assert!(set_processors(pid, at, 0).is_err());
        assert!(set_processors(pid, at, !all).is_err());
        assert_eq!(processors(pid, at).unwrap(), (1, all));

        assert!(set_efficiency(pid, at, true).unwrap());
        assert!(!set_efficiency(pid, at, false).unwrap());
        drop(child.stdin.take());
        child.wait().unwrap();
    }
}
