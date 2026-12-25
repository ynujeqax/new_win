//! A one-file, read-only diagnostic. Restart Manager reports associations,
//! not the outcome of any attempted file operation. Never stop or restart an app.
pub mod rights;

use std::{io, os::windows::ffi::OsStrExt, path::Path};
use windows::{
    Win32::{Foundation::*, Storage::FileSystem::*, System::RestartManager::*},
    core::{PCWSTR, PWSTR},
};

#[derive(Debug, PartialEq, Eq)]
pub struct FileUser {
    pub pid: u32,
    /// Creation time in Windows FILETIME units, kept with the PID.
    pub started: u64,
    pub application: String,
    pub service: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub users: Vec<FileUser>,
    /// A non-zero reason is an additional limitation on what Restart Manager can report.
    pub reboot_reasons: u32,
}

fn check(code: WIN32_ERROR) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code.0 as i32))
    }
}

struct Session(u32);
impl Session {
    fn new() -> io::Result<Self> {
        let mut handle = 0;
        let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
        check(unsafe { RmStartSession(&mut handle, None, PWSTR(key.as_mut_ptr())) })?;
        Ok(Self(handle))
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let _ = RmEndSession(self.0);
        }
    }
}

fn field(text: &[u16]) -> String {
    let n = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..n]).replace(char::is_control, " ")
}

fn query(session: &Session) -> io::Result<Report> {
    let mut buffer = Vec::new();
    for _ in 0..6 {
        let mut needed = 0;
        let mut count = buffer.len() as u32;
        let mut reasons = 0;
        let result = unsafe {
            RmGetList(
                session.0,
                &mut needed,
                &mut count,
                if buffer.is_empty() {
                    None
                } else {
                    Some(buffer.as_mut_ptr())
                },
                &mut reasons,
            )
        };
        if result == ERROR_MORE_DATA {
            // Another app may open the file between sizing and filling the buffer.
            if needed > 16_384 {
                return Err(io::ErrorKind::OutOfMemory.into());
            }
            buffer.resize(needed as usize, RM_PROCESS_INFO::default());
            continue;
        }
        check(result)?;
        if count as usize > buffer.len() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let users = buffer[..count as usize]
            .iter()
            .map(|row| {
                let time = row.Process.ProcessStartTime;
                FileUser {
                    pid: row.Process.dwProcessId,
                    started: (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime),
                    application: field(&row.strAppName),
                    service: field(&row.strServiceShortName),
                }
            })
            .collect();
        return Ok(Report {
            users,
            reboot_reasons: reasons,
        });
    }
    Err(io::Error::new(
        io::ErrorKind::WouldBlock,
        "file users changed during inspection",
    ))
}

fn identity(path: &Path) -> io::Result<FILE_ID_INFO> {
    let (_, info, folder) = super::local::identify(path)?;
    if folder {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(info)
}

/// Inspect one explicitly requested local file. Never infer that an empty report
/// grants permission to retry, delete, or close anything.
pub fn inspect(path: &Path) -> io::Result<Report> {
    inspect_with_identity(path).map(|(_, report)| report)
}

/// Keep the file identity checked on both sides of this exact query.
/// Reopening the path later could identify a different file.
pub fn inspect_with_identity(path: &Path) -> io::Result<(FILE_ID_INFO, Report)> {
    inspect_matching(path, None)
}

/// A diagnostic request cannot be redirected by reusing a file name.
pub fn inspect_item(item: &crate::start::paths::Item) -> io::Result<(FILE_ID_INFO, Report)> {
    if item.is_directory() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    inspect_matching(item.path(), Some(item.id()))
}

fn inspect_matching(
    path: &Path,
    expected: Option<FILE_ID_INFO>,
) -> io::Result<(FILE_ID_INFO, Report)> {
    let path = std::path::absolute(path)?;
    let before = identity(&path)?;
    if expected.is_some_and(|id| id != before) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let session = Session::new()?;
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    check(unsafe { RmRegisterResources(session.0, Some(&[PCWSTR(wide.as_ptr())]), None, None) })?;
    let result = query(&session)?;
    drop(session);
    if identity(&path)? != before {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "file changed during inspection",
        ));
    }
    Ok((before, result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs::File, os::windows::fs::OpenOptionsExt};

    #[test]
    fn reject_unc_and_devices_without_opening() {
        for path in [
            r"\\server\share\item",
            r"\\?\C:\item",
            r"\\.\PhysicalDrive0",
            r"C:relative",
        ] {
            assert!(crate::native::local::validate_file(Path::new(path)).is_err());
        }
    }

    #[test]
    #[ignore = "requires Windows Restart Manager"]
    fn inspect_sharing_modes() -> io::Result<()> {
        use std::{fs, io::Write};
        let path =
            std::env::temp_dir().join(format!("new-win-{}-діагностика.tmp", std::process::id()));
        let mut file = File::create_new(&path)?;
        file.write_all(b"fixture")?;
        drop(file);
        let result = check_fixture(&path);
        let after = fs::read(&path)?;
        fs::remove_file(&path)?;
        assert_eq!(after, b"fixture");
        result
    }

    fn check_fixture(path: &Path) -> io::Result<()> {
        assert!(inspect(path.parent().unwrap()).is_err());
        let pid = std::process::id();
        let original = identity(path)?;
        let item = crate::start::paths::Query::parse(path.to_str().unwrap())
            .unwrap()
            .unwrap()
            .resolve()
            .unwrap();
        for share in [
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        ] {
            let handle = File::options().read(true).share_mode(share.0).open(path)?;
            let (file, report) = inspect_with_identity(path)?;
            assert_eq!(file, original);
            let (checked, diagnostic) = inspect_item(&item)?;
            assert_eq!(checked, original);
            if !share.contains(FILE_SHARE_DELETE) {
                assert!(
                    diagnostic
                        .users
                        .iter()
                        .any(|user| user.pid == pid && user.started != 0)
                );
            }
            let found = report.users.iter().find(|u| u.pid == pid);
            println!(
                "share_delete={} found={} limitations={}",
                share.contains(FILE_SHARE_DELETE),
                found.is_some(),
                report.reboot_reasons
            );
            if !share.contains(FILE_SHARE_DELETE) {
                assert!(found.is_some_and(|user| user.started != 0));
            }
            drop(handle);
        }
        assert!(inspect(path)?.users.iter().all(|user| user.pid != pid));
        Ok(())
    }
}
