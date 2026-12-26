//! What one confirmed process is: how it was started, by whom, and who made it.
use super::{
    details, process_control as control,
    processes::{self, OwnedHandle, Process},
    signature::{self, Signature},
    version,
};
use std::{io, path::Path};
use windows::{
    Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation},
    Win32::{
        Foundation::{HANDLE, NTSTATUS, UNICODE_STRING},
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::Threading::{OpenProcessToken, PROCESS_ACCESS_RIGHTS},
    },
};

/// A missing value could not be read, often for want of rights.
#[derive(Clone, Debug)]
pub struct About {
    /// Can hold private arguments. Show it, never store it.
    pub command: Option<String>,
    /// The process that started this one, if it still runs.
    pub parent: Option<Process>,
    pub user: Option<String>,
    pub handles: Option<u32>,
    pub signature: Option<Signature>,
    pub version: Option<String>,
    pub architecture: Option<&'static str>,
    pub elevated: Option<bool>,
    pub priority: Option<control::Priority>,
    /// The processors it may use and those that exist, one bit each.
    pub processors: Option<(usize, usize)>,
    pub efficiency: Option<bool>,
}

/// Windows answers many questions with a record that starts with a text.
pub(super) fn record_text(
    query: impl Fn(*mut std::ffi::c_void, u32, &mut u32) -> NTSTATUS,
) -> Option<String> {
    const LIMIT: usize = 1 << 17;
    let mut size = 0;
    unsafe {
        let _ = query(std::ptr::null_mut(), 0, &mut size);
        if !(size_of::<UNICODE_STRING>()..LIMIT).contains(&(size as usize)) {
            return None;
        }
        // The text follows the record that points to it.
        let mut data = vec![0u64; (size as usize).div_ceil(8)];
        let start = data.as_mut_ptr();
        let room = size;
        query(start.cast(), room, &mut size).ok().ok()?;
        let text = &*start.cast::<UNICODE_STRING>();
        let offset = (text.Buffer.0 as usize).checked_sub(start as usize)?;
        let bytes = usize::from(text.Length);
        if offset % 2 != 0 || offset + bytes > data.len() * 8 {
            return None;
        }
        let text = std::slice::from_raw_parts(text.Buffer.0, bytes / 2);
        Some(String::from_utf16_lossy(text))
    }
}

pub(super) fn command_line(process: &OwnedHandle) -> Option<String> {
    let class = ProcessCommandLineInformation;
    record_text(|data, size, needed| unsafe {
        NtQueryInformationProcess(process.0, class, data, size, needed)
    })
}

/// Only the program file and nothing after it.
fn bare(command: &str) -> bool {
    let command = command.trim();
    match command.strip_prefix('"') {
        Some(quoted) => quoted
            .split_once('"')
            .is_some_and(|(_, rest)| rest.is_empty()),
        None => {
            let end = command.to_ascii_lowercase().find(".exe");
            end.is_some_and(|at| at + 4 == command.len())
        }
    }
}

/// Whether the process was started without any arguments.
pub fn plain_start(pid: u32, started: u64) -> bool {
    control::open(pid, started, PROCESS_ACCESS_RIGHTS(0))
        .ok()
        .and_then(|process| command_line(&process))
        .is_some_and(|command| bare(&command))
}

fn elevated(process: &OwnedHandle) -> Option<bool> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process.0, TOKEN_QUERY, &mut token).ok()?;
        let token = OwnedHandle(token);
        let mut value = TOKEN_ELEVATION::default();
        let mut size = size_of_val(&value) as u32;
        let to = Some((&raw mut value).cast());
        GetTokenInformation(token.0, TokenElevation, to, size, &mut size).ok()?;
        Some(value.TokenIsElevated != 0)
    }
}

/// A number alone can belong to a later process, so the parent must be older.
fn parent(nodes: &[control::Node], own: (u32, u64)) -> Option<&control::Node> {
    let own = nodes.iter().find(|n| (n.pid, n.started) == own)?;
    nodes
        .iter()
        .find(|n| n.pid == own.parent && n.pid != own.pid && n.started <= own.started)
}

fn running(node: &control::Node) -> Option<Process> {
    let (started, image) = processes::identity(node.pid)?;
    (started == node.started).then(|| Process {
        pid: node.pid,
        started: Some(started),
        name: node.name.clone(),
        image,
        cpu_ticks: None,
        working_set: None,
        handles: None,
        bytes: None,
        efficient: false,
        threads: 0,
    })
}

/// Reads the whole program file for the signature, so call it from a worker.
pub fn read(pid: u32, started: u64, image: Option<&Path>) -> io::Result<About> {
    // Everything about the process comes from this one handle.
    let process = control::open(pid, started, PROCESS_ACCESS_RIGHTS(0))?;
    Ok(About {
        command: command_line(&process),
        parent: control::nodes()
            .ok()
            .and_then(|nodes| running(parent(&nodes, (pid, started))?)),
        user: details::owners().ok().and_then(|mut all| all.remove(&pid)),
        handles: details::handles(&process),
        signature: image.map(signature::read),
        version: image.and_then(version::number),
        architecture: details::architecture(&process),
        elevated: elevated(&process),
        priority: control::read_priority(&process).ok(),
        processors: control::read_processors(&process).ok(),
        efficiency: control::read_efficiency(&process).ok(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_process_with_the_old_number_is_not_the_parent() {
        let node = |pid, parent, started| control::Node {
            pid,
            parent,
            started,
            name: format!("{pid}.exe"),
        };
        let nodes = [
            node(1, 0, 10),
            node(2, 1, 20),
            node(3, 4, 20),
            node(4, 1, 30),
        ];
        assert_eq!(parent(&nodes, (2, 20)), Some(&nodes[0]));
        assert_eq!(parent(&nodes, (3, 20)), None);
        assert_eq!(parent(&nodes, (2, 21)), None);
    }

    #[test]
    fn only_a_command_without_arguments_can_be_repeated() {
        for yes in [r#""C:\Program Files\a.exe" "#, r"C:\Program Files\a.EXE"] {
            assert!(bare(yes), "{yes}");
        }
        for no in [
            r#""C:\a.exe" run"#,
            r"C:\a.exe C:\b.exe",
            r#""C:\a.exe"#,
            "a",
            "",
        ] {
            assert!(!bare(no), "{no}");
        }
    }

    #[test]
    fn this_test_knows_its_command_line_rights_and_processors() {
        let pid = std::process::id();
        let (started, image) = processes::identity(pid).unwrap();
        let about = read(pid, started, image.as_deref()).unwrap();
        let name = image.as_ref().unwrap().file_stem().unwrap();
        assert!(about.command.unwrap().contains(name.to_str().unwrap()));
        assert!(about.elevated.is_some() && about.architecture.is_some());
        assert!(about.user.is_some() && about.handles.is_some_and(|n| n > 0));
        assert!(about.parent.is_none_or(|p| p.pid != pid));
        assert!(about.processors.is_some_and(|(own, all)| own & !all == 0));
        assert!(about.priority.is_some() && about.efficiency.is_some());
        assert!(read(pid, started + 1, image.as_deref()).is_err());
    }
}
