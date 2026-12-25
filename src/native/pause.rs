//! Hold one confirmed process and let it go on. A held process keeps its files
//! and its memory, and it stays held after this program has gone.
use super::{
    process_control as control,
    processes::{self, OwnedHandle},
};
use std::{collections::HashSet, io, time::Duration};
use windows::{
    Wdk::System::{
        SystemInformation::{NtQuerySystemInformation, SystemProcessInformation},
        Threading::{NtQueryInformationThread, ThreadSuspendCount},
    },
    Win32::{
        Foundation::{HANDLE, NTSTATUS, STATUS_INFO_LENGTH_MISMATCH},
        System::{
            Threading::{
                OpenThread, PROCESS_SUSPEND_RESUME, SuspendThread,
                THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
            },
            WindowsProgramming::{SYSTEM_PROCESS_INFORMATION, SYSTEM_THREAD_INFORMATION},
        },
    },
};

windows::core::link!("ntdll.dll" "system" fn NtSuspendProcess(process: HANDLE) -> NTSTATUS);
windows::core::link!("ntdll.dll" "system" fn NtResumeProcess(process: HANDLE) -> NTSTATUS);

/// Numbers that Windows uses for a waiting thread and for a suspended one.
const WAITING: u32 = 5;
const SUSPENDED: u32 = 5;
/// A thread that reads a console or a pipe keeps this reason while it is held.
const READING: u32 = 0;
/// The screen, the input or the desktop would stop together with these.
const NEEDED: [&str; 4] = ["dwm.exe", "explorer.exe", "ctfmon.exe", "fontdrvhost.exe"];

/// Every process with its threads at one moment. The name in the first part
/// lives only as long as the call.
pub(super) fn each(
    mut found: impl FnMut(&SYSTEM_PROCESS_INFORMATION, &[SYSTEM_THREAD_INFORMATION]),
) -> io::Result<()> {
    let mut data = vec![0u64; 1 << 16];
    loop {
        let size = size_of_val(&data[..]) as u32;
        let mut needed = 0;
        let start = data.as_mut_ptr().cast();
        let status =
            unsafe { NtQuerySystemInformation(SystemProcessInformation, start, size, &mut needed) };
        if status == STATUS_INFO_LENGTH_MISMATCH && data.len() < 1 << 23 {
            // More can start between the two calls.
            data.resize(data.len().max(needed as usize / 8) * 5 / 4, 0);
            continue;
        }
        status.ok()?;
        break;
    }
    let bytes = size_of_val(&data[..]);
    let start = data.as_ptr().cast::<u8>();
    let mut at = 0;
    while at + size_of::<SYSTEM_PROCESS_INFORMATION>() <= bytes {
        let process = unsafe { &*start.add(at).cast::<SYSTEM_PROCESS_INFORMATION>() };
        let threads = at + size_of::<SYSTEM_PROCESS_INFORMATION>();
        let count = process.NumberOfThreads as usize;
        if threads + count * size_of::<SYSTEM_THREAD_INFORMATION>() <= bytes {
            let first = unsafe { start.add(threads) }.cast::<SYSTEM_THREAD_INFORMATION>();
            let threads = unsafe { std::slice::from_raw_parts(first, count) };
            found(process, threads);
        }
        if process.NextEntryOffset == 0 {
            break;
        }
        at += process.NextEntryOffset as usize;
    }
    Ok(())
}

/// Collects the processes that have no thread left to run.
#[derive(Default)]
pub(super) struct Held {
    found: HashSet<u32>,
    unsure: Vec<(u32, Vec<u32>)>,
}

impl Held {
    pub(super) fn add(&mut self, pid: u32, threads: &[SYSTEM_THREAD_INFORMATION]) {
        let held = |t: &SYSTEM_THREAD_INFORMATION, reason| {
            (t.ThreadState, t.WaitReason) == (WAITING, reason)
        };
        if threads.is_empty() {
            return;
        }
        if threads.iter().all(|t| held(t, SUSPENDED)) {
            self.found.insert(pid);
        } else if threads
            .iter()
            .all(|t| held(t, SUSPENDED) || held(t, READING))
        {
            self.unsure.push((pid, ids(threads)));
        }
    }

    pub(super) fn all(mut self) -> HashSet<u32> {
        for (pid, ids) in self.unsure {
            let known = counts(&ids);
            if known.len() == ids.len() && known.iter().all(|t| t.1 > 0) {
                self.found.insert(pid);
            }
        }
        self.found
    }
}

pub(super) fn number(process: &SYSTEM_PROCESS_INFORMATION) -> u32 {
    process.UniqueProcessId.0 as usize as u32
}

fn paused() -> io::Result<HashSet<u32>> {
    let mut held = Held::default();
    each(|process, threads| held.add(number(process), threads))?;
    Ok(held.all())
}

fn ids(threads: &[SYSTEM_THREAD_INFORMATION]) -> Vec<u32> {
    threads
        .iter()
        .map(|t| t.ClientId.UniqueThread.0 as usize as u32)
        .collect()
}

/// How many times each thread is held. This is exact at once, while its state
/// comes later or not at all. A thread that has just ended or belongs to
/// Windows is left out.
fn counts(ids: &[u32]) -> Vec<(OwnedHandle, u32)> {
    let count = |&id| {
        let access = THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION;
        let thread = OwnedHandle(unsafe { OpenThread(access, false, id) }.ok()?);
        let mut count = 0u32;
        let status = unsafe {
            NtQueryInformationThread(
                thread.0,
                ThreadSuspendCount,
                (&raw mut count).cast(),
                size_of::<u32>() as u32,
                std::ptr::null_mut(),
            )
        };
        status.is_ok().then_some((thread, count))
    };
    ids.iter().filter_map(count).collect()
}

fn holds(pid: u32) -> io::Result<Vec<(OwnedHandle, u32)>> {
    let mut found = Vec::new();
    each(|process, threads| {
        if number(process) == pid {
            found = ids(threads);
        }
    })?;
    Ok(counts(&found))
}
/// Windows changes the state of the threads a little later than it answers.
fn settled(pid: u32, wanted: bool) -> io::Result<bool> {
    for _ in 0..5 {
        if paused()?.contains(&pid) == wanted {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(false)
}

/// Some programs hold a thread of their own, and a held process can still get a
/// new one. So neither one held thread nor one running thread decides.
fn mostly_held(threads: &[(OwnedHandle, u32)]) -> bool {
    let held = threads.iter().filter(|t| t.1 > 0).count();
    held > 0 && held * 2 >= threads.len()
}

fn open(pid: u32, started: u64) -> io::Result<OwnedHandle> {
    control::open(pid, started, PROCESS_SUSPEND_RESUME)
}

pub fn suspend(pid: u32, started: u64) -> io::Result<()> {
    let process = open(pid, started)?;
    let image = processes::identity(pid).and_then(|(_, image)| image);
    let name = image.as_ref().and_then(|p| p.file_name());
    // Without its name nobody can say what would stop.
    let name = name.ok_or(io::ErrorKind::PermissionDenied)?;
    let needed = NEEDED.iter().any(|n| name.eq_ignore_ascii_case(n));
    // The bar and the menu are other processes of the same program.
    let own = pid == std::process::id()
        || std::env::current_exe().is_ok_and(|own| image.as_deref() == Some(&own));
    if needed || own || processes::critical(&process)? {
        return Err(io::ErrorKind::Unsupported.into());
    }
    // Every call counts, and each one would need its own answer.
    if paused()?.contains(&pid) {
        return Ok(());
    }
    if !mostly_held(&holds(pid)?) {
        unsafe { NtSuspendProcess(process.0) }.ok()?;
    }
    // A thread that was just being created is missed by that call. Only what
    // still runs is held here, a second hold would outlast the answer.
    for _ in 0..20 {
        let mut running = holds(pid)?;
        running.retain(|t| t.1 == 0);
        if running.is_empty() {
            break;
        }
        for (thread, _) in running {
            unsafe { SuspendThread(thread.0) };
        }
    }
    settled(pid, true)?;
    Ok(())
}

/// Returns whether the process runs again. Windows itself holds store apps in
/// the background, those go on only when it decides so.
pub fn resume(pid: u32, started: u64) -> io::Result<bool> {
    let process = open(pid, started)?;
    // Another program may have held it more than once.
    for _ in 0..4 {
        unsafe { NtResumeProcess(process.0) }.ok()?;
        if !mostly_held(&holds(pid)?) {
            break;
        }
    }
    settled(pid, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Read,
        process::{Child, Command, Stdio},
    };
    use windows::Win32::System::Threading::ResumeThread;

    /// Waits for its input to close and never outlives the test.
    struct Held(Child);

    impl Held {
        fn start() -> (Self, u32, u64) {
            let child = Command::new(r"C:\Windows\System32\cmd.exe")
                .args(["/d", "/c", "set /p x=ready"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let pid = child.id();
            (Self(child), pid, processes::identity(pid).unwrap().0)
        }

        fn ends(mut self) -> bool {
            drop(self.0.stdin.take());
            (0..500).any(|_| {
                std::thread::sleep(Duration::from_millis(10));
                self.0.try_wait().unwrap().is_some()
            })
        }
    }

    impl Drop for Held {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn only_the_confirmed_child_is_held_and_goes_on() {
        let (mut child, pid, at) = Held::start();
        child
            .0
            .stdout
            .take()
            .unwrap()
            .read_exact(&mut [0; 5])
            .unwrap();
        let all = |n| holds(pid).unwrap().iter().all(|t| t.1 == n);
        assert!(suspend(pid, at + 1).is_err());
        assert!(!paused().unwrap().contains(&pid));
        suspend(pid, at).unwrap();
        // A second request does not need a second answer.
        suspend(pid, at).unwrap();
        assert!(paused().unwrap().contains(&pid) && all(1));
        // One thread goes on alone, as one that comes later does.
        unsafe { ResumeThread(holds(pid).unwrap()[0].0.0) };
        suspend(pid, at).unwrap();
        assert!(all(1));
        assert!(resume(pid, at + 1).is_err());
        assert!(resume(pid, at).unwrap() && all(0));
        // Another program holds it as well.
        suspend(pid, at).unwrap();
        let process = open(pid, at).unwrap();
        unsafe { NtSuspendProcess(process.0) }.ok().unwrap();
        assert!(all(2));
        assert!(resume(pid, at).unwrap() && all(0));
        assert!(child.ends());

        let own = std::process::id();
        let error = suspend(own, processes::identity(own).unwrap().0).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }

    #[test]
    fn a_program_that_still_starts_its_threads_goes_on_after_two_requests() {
        for _ in 0..20 {
            let (child, pid, at) = Held::start();
            suspend(pid, at).unwrap();
            suspend(pid, at).unwrap();
            assert!(holds(pid).unwrap().iter().all(|t| t.1 > 0));
            assert!(resume(pid, at).unwrap());
            assert!(child.ends());
        }
    }
}
