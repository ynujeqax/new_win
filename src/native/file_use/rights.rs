//! One check of a file with administrator rights. The window keeps the rights
//! of the user: Windows starts this program once more only for the answer. It
//! comes back through a pipe that trusts only these two processes.
use super::{FileUser, Report, inspect_with_identity};
use crate::native::{
    handles, run,
    shell::Apartment,
    tasks::tab_pipe::{NEXT, Wait, connect, listen, name},
};
use std::{
    ffi::OsString,
    fs::File,
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, WAIT_TIMEOUT},
        Storage::FileSystem::{FILE_ID_128, FILE_ID_INFO},
        System::Threading::{GetProcessId, WaitForSingleObject},
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{HSTRING, PCWSTR, w},
};

pub const ROUTE: &str = "--file-users";
const HEAD: &str = "new_win.users.v1";
const MAX_BYTES: usize = 4 * 1024 * 1024;
/// Every one of them is asked for all that it has open.
const LOOKED_AT: usize = 32;

#[derive(Debug, PartialEq)]
pub struct Found {
    pub file: FILE_ID_INFO,
    pub report: Report,
    /// The rights of the open handles, for each user of the file.
    pub access: Vec<Option<u32>>,
}

/// Shows the question of Windows and waits for the answer to it, so this is not
/// for the thread of a window. Only a refusal is `PermissionDenied`.
pub fn ask(owner: usize, path: &Path) -> io::Result<Found> {
    receive(|serial| launch(HWND(owner as *mut _), path, serial))
}

/// The other side. Without its partner nothing is looked at.
pub fn answer(server: u32, serial: u32, path: &Path) -> io::Result<()> {
    let pipe = connect(&name(server, serial), server)?;
    let (file, report) = inspect_with_identity(path)?;
    let full = std::fs::canonicalize(path).unwrap_or(path.to_owned());
    let rights = |user: &FileUser| handles::list(user.pid, user.started).ok()?.access(&full);
    let looked_at = report.users.iter().take(LOOKED_AT);
    let mut access: Vec<_> = looked_at.map(rights).collect();
    access.resize(report.users.len(), None);
    let text = encode(&Found {
        file,
        report,
        access,
    });
    let wait = Wait {
        until: Instant::now() + Duration::from_secs(10),
        cancelled: || false,
    };
    wait.write(&pipe, &(text.len() as u32).to_le_bytes())?;
    wait.write(&pipe, text.as_bytes())?;
    // What is not read yet would be lost with this process.
    wait.read(&pipe, &mut [0])
}

/// `start` gives the process that will answer and a way to see its end.
fn receive<E: Fn() -> bool>(start: impl FnOnce(u32) -> io::Result<(u32, E)>) -> io::Result<Found> {
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    let pipe = listen(serial).map_err(failed)?;
    let (pid, ended) = start(serial)?;
    read(&pipe, pid, ended).map_err(failed)
}

/// A stranger in the pipe is not an answer of the user.
fn failed(error: io::Error) -> io::Error {
    if error.kind() == io::ErrorKind::PermissionDenied {
        return io::ErrorKind::Interrupted.into();
    }
    error
}

fn read(pipe: &File, pid: u32, ended: impl Fn() -> bool) -> io::Result<Found> {
    let until = Instant::now() + Duration::from_secs(60);
    let wait = Wait {
        until,
        cancelled: ended,
    };
    wait.accept(pipe, pid)?;
    // It may end before its last words are read. Then the pipe breaks.
    let wait = Wait {
        until,
        cancelled: || false,
    };
    let mut size = [0; 4];
    wait.read(pipe, &mut size)?;
    let size = u32::from_le_bytes(size) as usize;
    if size > MAX_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut text = vec![0; size];
    wait.read(pipe, &mut text)?;
    // The answer is here even when the other side has gone already.
    let _ = wait.write(pipe, &[1]);
    decode(&text).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

fn launch(owner: HWND, path: &Path, serial: u32) -> io::Result<(u32, impl Fn() -> bool)> {
    let program = HSTRING::from(std::env::current_exe()?.as_path());
    // The name of a file has no quotes and does not end with a backslash.
    let mut line = OsString::from(format!("{ROUTE} {} {serial} \"", std::process::id()));
    line.push(std::path::absolute(path)?);
    line.push("\"");
    let line = HSTRING::from(line.as_os_str());
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOCLOSEPROCESS,
        hwnd: owner,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(line.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    let _sta = Apartment::enter().map_err(io::Error::other)?;
    if let Err(error) = unsafe { ShellExecuteExW(&mut request) } {
        return Err(if run::refused(&error) {
            io::ErrorKind::PermissionDenied.into()
        } else {
            error.into()
        });
    }
    if request.hProcess.is_invalid() {
        return Err(io::ErrorKind::NotFound.into());
    }
    let process = unsafe { OwnedHandle::from_raw_handle(request.hProcess.0) };
    let pid = unsafe { GetProcessId(request.hProcess) };
    let ended =
        move || unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), 0) != WAIT_TIMEOUT };
    Ok((pid, ended))
}

/// The names have no control characters, see `super::field`.
fn encode(found: &Found) -> String {
    let (volume, id) = (found.file.VolumeSerialNumber, found.file.FileId.Identifier);
    let id = u128::from_le_bytes(id);
    let mut text = format!("{HEAD}\t{volume}\t{id}\t{}\n", found.report.reboot_reasons);
    for (user, access) in found.report.users.iter().zip(&found.access) {
        let access = access.map_or("-".into(), |mask| mask.to_string());
        text += &format!(
            "{}\t{}\t{access}\t{}\t{}\n",
            user.pid, user.started, user.application, user.service
        );
    }
    text
}

fn decode(bytes: &[u8]) -> Option<Found> {
    let mut lines = std::str::from_utf8(bytes)
        .ok()?
        .strip_suffix('\n')?
        .split('\n');
    let head: Vec<_> = lines.next()?.split('\t').collect();
    let [HEAD, volume, id, reasons] = head[..] else {
        return None;
    };
    let mut found = Found {
        file: FILE_ID_INFO {
            VolumeSerialNumber: volume.parse().ok()?,
            FileId: FILE_ID_128 {
                Identifier: id.parse::<u128>().ok()?.to_le_bytes(),
            },
        },
        report: Report {
            users: Vec::new(),
            reboot_reasons: reasons.parse().ok()?,
        },
        access: Vec::new(),
    };
    for line in lines {
        let parts: Vec<_> = line.split('\t').collect();
        let [pid, started, access, application, service] = parts[..] else {
            return None;
        };
        found.report.users.push(FileUser {
            pid: pid.parse().ok()?,
            started: started.parse().ok()?,
            application: application.into(),
            service: service.into(),
        });
        found.access.push(match access {
            "-" => None,
            mask => Some(mask.parse().ok()?),
        });
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn the_answer_comes_only_whole_and_only_from_the_started_process() -> io::Result<()> {
        // This very process answers, so Windows asks nothing.
        let path = std::env::temp_dir().join(format!("new-win-права-{}", std::process::id()));
        std::fs::write(&path, b"fixture")?;
        let reader = std::fs::File::open(&path)?;
        let me = std::process::id();
        let mut other = None;
        let file = path.clone();
        let found = receive(|serial| {
            other = Some(std::thread::spawn(move || answer(me, serial, &file)));
            Ok((me, || false))
        })?;
        other.unwrap().join().unwrap()?;
        let mine = found.report.users.iter().position(|u| u.pid == me).unwrap();
        assert!(found.access[mine].unwrap() & 1 != 0);
        assert_eq!(found.file, inspect_with_identity(&path)?.0);
        assert_eq!(decode(encode(&found).as_bytes()), Some(found));
        drop(reader);
        std::fs::remove_file(path)?;

        // A stranger, refused, or ended without a word.
        let mut other = None;
        let stranger = receive(|serial| {
            let file = PathBuf::from(r"C:\Windows\explorer.exe");
            other = Some(std::thread::spawn(move || answer(me, serial, &file)));
            Ok((me + 1, || false))
        });
        assert_eq!(stranger.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert!(other.unwrap().join().unwrap().is_err());
        let refused =
            receive(|_| Err::<(u32, fn() -> bool), _>(io::ErrorKind::PermissionDenied.into()));
        assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        let gone = receive(|_| Ok((me, || true)));
        assert_eq!(gone.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert!(answer(me, u32::MAX, Path::new(r"C:\Windows\explorer.exe")).is_err());
        for text in [
            "",
            "new_win.users.v1\t1\t2\t3",
            "new_win.users.v2\t1\t2\t3\n",
            "new_win.users.v1\t1\t2\n",
            "new_win.users.v1\t1\t2\t3\n5\t6\t-\tname\n",
            "new_win.users.v1\t1\t2\t3\n5\t6\tx\tname\t\n",
        ] {
            assert_eq!(decode(text.as_bytes()), None, "{text:?}");
        }
        Ok(())
    }
}
