//! Programs that Windows starts at sign-in. Switching one off uses the same
//! record as the Windows Task Manager and never removes the program's entry.
use std::{
    io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, WIN32_ERROR},
        System::Registry::*,
        UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup},
    },
    core::{HSTRING, PWSTR},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    UserRun,
    MachineRun,
    MachineRun32,
    UserFolder,
    MachineFolder,
    /// An app from a package. Only Windows itself can switch it.
    Store,
    UserTask,
    MachineTask,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub source: Source,
    /// The value name or the file name. Together with the source it is unique.
    pub name: String,
    /// Windows knows an app from a package by this name.
    pub title: Option<String>,
    pub command: String,
    /// The existing file it starts, for a shortcut its target.
    pub program: Option<PathBuf>,
    pub enabled: bool,
    /// A task that also starts at other times. Its switch is one for all of them.
    pub more: bool,
}

impl Entry {
    /// The key, the folder or the package that keeps the entry.
    pub fn place(&self) -> String {
        let (root, path) = match self.source {
            Source::UserRun => ("HKEY_CURRENT_USER", RUN),
            Source::MachineRun => ("HKEY_LOCAL_MACHINE", RUN),
            Source::MachineRun32 => ("HKEY_LOCAL_MACHINE", RUN32),
            Source::UserFolder | Source::MachineFolder => {
                let folder = std::path::Path::new(&self.command).parent();
                return folder.map_or_else(String::new, |f| f.display().to_string());
            }
            Source::Store => {
                let package = self.name.split('\\').next();
                return package.unwrap_or_default().into();
            }
            Source::UserTask | Source::MachineTask => return self.name.clone(),
        };
        format!(r"{root}\{path}")
    }
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

impl Source {
    /// The tasks of everybody come together with those of the user.
    pub const ALL: [Self; 7] = [
        Self::UserRun,
        Self::MachineRun,
        Self::MachineRun32,
        Self::UserFolder,
        Self::MachineFolder,
        Self::Store,
        Self::UserTask,
    ];

    /// Entries for all users can only be switched by an administrator.
    pub fn everyone(self) -> bool {
        matches!(
            self,
            Self::MachineRun | Self::MachineRun32 | Self::MachineFolder | Self::MachineTask
        )
    }

    fn root(self) -> HKEY {
        if self.everyone() {
            HKEY_LOCAL_MACHINE
        } else {
            HKEY_CURRENT_USER
        }
    }

    /// None where Windows keeps the state in another way.
    fn approved(self) -> Option<String> {
        let leaf = match self {
            Self::UserRun | Self::MachineRun => "Run",
            Self::MachineRun32 => "Run32",
            Self::UserFolder | Self::MachineFolder => "StartupFolder",
            Self::Store | Self::UserTask | Self::MachineTask => return None,
        };
        Some(format!(r"{APPROVED}\{leaf}"))
    }
}

pub(super) struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

pub(super) fn check(code: WIN32_ERROR) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code.0 as i32))
    }
}

/// A missing key simply has no values.
pub(super) fn open(root: HKEY, path: &str) -> io::Result<Option<Key>> {
    let mut key = HKEY::default();
    // Name both views explicitly instead of relying on redirection.
    let access = KEY_QUERY_VALUE | KEY_ENUMERATE_SUB_KEYS | KEY_WOW64_64KEY;
    match unsafe { RegOpenKeyExW(root, &HSTRING::from(path), None, access, &mut key) } {
        ERROR_FILE_NOT_FOUND => Ok(None),
        code => check(code).map(|()| Some(Key(key))),
    }
}

/// The names of the keys inside. A failure ends the list.
pub(super) fn keys(key: &Key) -> Vec<String> {
    let next = |index| {
        // The longest name of a key has 255 characters.
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        let text = Some(PWSTR(name.as_mut_ptr()));
        let code = unsafe { RegEnumKeyExW(key.0, index, text, &mut len, None, None, None, None) };
        (code == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&name[..len as usize]))
    };
    (0..).map_while(next).collect()
}

pub(super) fn values(key: &Key) -> io::Result<Vec<(String, REG_VALUE_TYPE, Vec<u8>)>> {
    let mut longest = 0;
    check(unsafe {
        RegQueryInfoKeyW(
            key.0,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(&mut longest),
            None,
            None,
        )
    })?;
    let mut all = Vec::new();
    for index in 0.. {
        let mut name = vec![0u16; 16_384];
        let mut name_len = name.len() as u32;
        let mut data = vec![0u8; longest as usize];
        let mut len = longest;
        let mut kind = 0;
        let code = unsafe {
            RegEnumValueW(
                key.0,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_len,
                None,
                Some(&mut kind),
                Some(data.as_mut_ptr()),
                Some(&mut len),
            )
        };
        if code == ERROR_NO_MORE_ITEMS {
            break;
        }
        check(code)?;
        data.truncate(len as usize);
        let name = String::from_utf16_lossy(&name[..name_len as usize]);
        all.push((name, REG_VALUE_TYPE(kind), data));
    }
    Ok(all)
}

pub(super) fn string(data: &[u8]) -> String {
    let units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|&c| c != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// Odd means switched off. A program without a record is on.
fn enabled(record: Option<&[u8]>) -> bool {
    record.and_then(|r| r.first()).is_none_or(|b| b & 1 == 0)
}

/// Twelve bytes: the state and the time of switching off.
fn record(on: bool, now: SystemTime) -> [u8; 12] {
    let mut data = [0; 12];
    data[0] = if on { 2 } else { 3 };
    if !on {
        let since = now.duration_since(UNIX_EPOCH).unwrap_or_default();
        let ticks = 116_444_736_000_000_000 + (since.as_nanos() / 100) as u64;
        data[4..].copy_from_slice(&ticks.to_le_bytes());
    }
    data
}

fn folder(source: Source) -> io::Result<PathBuf> {
    let id = if source.everyone() {
        &FOLDERID_CommonStartup
    } else {
        &FOLDERID_Startup
    };
    Ok(super::shell::folder(id)?)
}

fn programs(source: Source) -> io::Result<Vec<(String, String)>> {
    let path = match source {
        Source::UserRun | Source::MachineRun => RUN,
        Source::MachineRun32 => RUN32,
        Source::UserFolder | Source::MachineFolder => {
            let mut files = Vec::new();
            for file in std::fs::read_dir(folder(source)?)? {
                let file = file?;
                let name = file.file_name().to_string_lossy().into_owned();
                if file.file_type()?.is_file() && !name.eq_ignore_ascii_case("desktop.ini") {
                    files.push((name, file.path().to_string_lossy().into_owned()));
                }
            }
            return Ok(files);
        }
        // They have lists of their own, see `list`.
        Source::Store | Source::UserTask | Source::MachineTask => return Ok(Vec::new()),
    };
    let Some(key) = open(source.root(), path)? else {
        return Ok(Vec::new());
    };
    Ok(values(&key)?
        .into_iter()
        .filter(|(_, kind, _)| matches!(*kind, REG_SZ | REG_EXPAND_SZ))
        .map(|(name, _, data)| (name, string(&data)))
        .filter(|(_, command)| !command.trim().is_empty())
        .collect())
}

fn program(source: Source, command: &str) -> Option<PathBuf> {
    if !matches!(source, Source::UserFolder | Source::MachineFolder) {
        return super::run::program(command);
    }
    let file = PathBuf::from(command);
    if file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
    {
        return super::shell::running::shortcut(&file).filter(|path| path.is_file());
    }
    Some(file)
}

pub fn list(source: Source) -> io::Result<Vec<Entry>> {
    let Some(approved) = source.approved() else {
        return match source {
            Source::Store => super::shell::signin::entries(),
            _ => super::scheduled::entries(),
        };
    };
    let records = match open(source.root(), &approved)? {
        Some(key) => values(&key)?,
        None => Vec::new(),
    };
    Ok(programs(source)?
        .into_iter()
        .map(|(name, command)| Entry {
            program: program(source, &command),
            enabled: enabled(
                records
                    .iter()
                    .find(|(n, ..)| n.to_lowercase() == name.to_lowercase())
                    .map(|(_, _, data)| &data[..]),
            ),
            source,
            name,
            title: None,
            command,
            more: false,
        })
        .collect())
}

/// Takes effect at the next sign-in. Returns the entry as Windows now has it.
pub fn set_enabled(entry: &Entry, on: bool) -> io::Result<Entry> {
    if entry.source == Source::Store {
        return Err(io::ErrorKind::Unsupported.into());
    }
    // A test build lists the entries of the real Windows.
    if TEST {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let find = || -> io::Result<Entry> {
        list(entry.source)?
            .into_iter()
            .find(|e| e.name == entry.name && e.command == entry.command)
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    };
    // The row can be older than the entry it names.
    find()?;
    match entry.source.approved() {
        Some(approved) => write(entry.source.root(), &approved, &entry.name, on)?,
        None => super::scheduled::set_enabled(&entry.name, on)?,
    }
    find()
}

fn write(root: HKEY, path: &str, name: &str, on: bool) -> io::Result<()> {
    let data = record(on, SystemTime::now());
    set(root, path, name, REG_BINARY, &data)
}

fn set(root: HKEY, path: &str, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> io::Result<()> {
    put(
        &make(root, path, REG_OPTION_NON_VOLATILE)?,
        name,
        kind,
        data,
    )
}

fn make(root: HKEY, path: &str, options: REG_OPEN_CREATE_OPTIONS) -> io::Result<Key> {
    let mut key = HKEY::default();
    check(unsafe {
        RegCreateKeyExW(
            root,
            &HSTRING::from(path),
            None,
            None,
            options,
            KEY_SET_VALUE | KEY_QUERY_VALUE | KEY_WOW64_64KEY,
            None,
            &mut key,
            None,
        )
    })?;
    Ok(Key(key))
}

/// Opens a key of the current user or makes it.
pub(super) fn create(path: &str, options: REG_OPEN_CREATE_OPTIONS) -> io::Result<Key> {
    make(HKEY_CURRENT_USER, path, options)
}

pub(super) fn put(key: &Key, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> io::Result<()> {
    check(unsafe { RegSetValueExW(key.0, &HSTRING::from(name), None, kind, Some(data)) })
}

pub(super) fn text(value: &str) -> Vec<u8> {
    let units = value.encode_utf16().chain([0]);
    units.flat_map(u16::to_le_bytes).collect()
}

/// Our taskbar at sign-in is an ordinary entry of the current user, so both
/// Task Managers show it. Test builds use a key that Windows never reads.
const OWN: &str = "new_win";
const TEST: bool = cfg!(any(test, feature = "test-profile"));
const OWN_RUN: &str = if TEST {
    r"Software\new_win-test-profile\Run"
} else {
    RUN
};
const OWN_APPROVED: &str = if TEST {
    r"Software\new_win-test-profile\Approved"
} else {
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
};

fn own_command() -> io::Result<String> {
    command_of(&std::env::current_exe()?)
}

fn command_of(path: &Path) -> io::Result<String> {
    let path = path.to_str().ok_or(io::ErrorKind::InvalidFilename)?;
    let command = format!("\"{path}\" --taskbar");
    // Windows does not run longer commands from this key.
    if command.encode_utf16().count() > 260 {
        return Err(io::ErrorKind::InvalidFilename.into());
    }
    Ok(command)
}

/// Whether Windows will start the taskbar of this very program.
pub fn taskbar() -> io::Result<bool> {
    starts(OWN_RUN, OWN_APPROVED, &own_command()?)
}

pub fn set_taskbar(on: bool) -> io::Result<()> {
    set_starts(OWN_RUN, OWN_APPROVED, &own_command()?, on)
}

/// The installer is another program than the one that it asks about. True for
/// an entry of a copy at any place.
pub(super) fn any_taskbar() -> io::Result<bool> {
    let entry = own_value(OWN_RUN)?.is_some();
    Ok(entry && enabled(own_value(OWN_APPROVED)?.as_deref()))
}

/// None takes the entry away, whatever copy it starts.
pub(super) fn set_taskbar_of(program: Option<&Path>) -> io::Result<()> {
    let command = program.map(command_of).transpose()?;
    let on = command.is_some();
    set_starts(OWN_RUN, OWN_APPROVED, &command.unwrap_or_default(), on)
}

fn own_value(path: &str) -> io::Result<Option<Vec<u8>>> {
    let Some(key) = open(HKEY_CURRENT_USER, path)? else {
        return Ok(None);
    };
    Ok(values(&key)?
        .into_iter()
        .find(|(name, ..)| name.eq_ignore_ascii_case(OWN))
        .map(|(_, _, data)| data))
}

/// An entry left by a copy at another place does not count.
fn starts(run: &str, approved: &str, command: &str) -> io::Result<bool> {
    let same = own_value(run)?.is_some_and(|data| string(&data).eq_ignore_ascii_case(command));
    Ok(same && enabled(own_value(approved)?.as_deref()))
}

fn set_starts(run: &str, approved: &str, command: &str, on: bool) -> io::Result<()> {
    if on {
        set(HKEY_CURRENT_USER, run, OWN, REG_SZ, &text(command))?;
        // It could have been switched off in a Task Manager.
        return write(HKEY_CURRENT_USER, approved, OWN, true);
    }
    for path in [run, approved] {
        match unsafe {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(path), &HSTRING::from(OWN))
        } {
            ERROR_FILE_NOT_FOUND => {}
            code => check(code)?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_switches_the_program_and_nothing_else() {
        assert!(enabled(None) && enabled(Some(&[])));
        assert!(enabled(Some(&[2])) && enabled(Some(&[6])));
        assert!(!enabled(Some(&[3])) && !enabled(Some(&[7])));
        assert_eq!(record(true, SystemTime::now())[1..], [0; 11]);
        let off = record(false, UNIX_EPOCH);
        assert_eq!(off[..4], [3, 0, 0, 0]);
        assert_eq!(off[4..], 116_444_736_000_000_000u64.to_le_bytes());
    }

    // Writes only to its own temporary key, never to the real startup list.
    #[test]
    fn a_written_record_is_read_back() -> io::Result<()> {
        let path = format!(r"Software\new_win-test-{}", std::process::id());
        let read = || -> io::Result<bool> {
            let key = open(HKEY_CURRENT_USER, &path)?.unwrap();
            let all = values(&key)?;
            assert_eq!(all.len(), 1);
            assert_eq!((all[0].0.as_str(), all[0].2.len()), ("Програма", 12));
            Ok(enabled(Some(&all[0].2)))
        };
        write(HKEY_CURRENT_USER, &path, "Програма", false)?;
        let off = read();
        write(HKEY_CURRENT_USER, &path, "Програма", true)?;
        let on = read();
        check(unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(&path)) })?;
        assert!(!off? && on?);
        assert!(open(HKEY_CURRENT_USER, &path)?.is_none());
        Ok(())
    }

    // Only below its own temporary key, never in the real startup list.
    #[test]
    fn the_own_entry_is_added_switched_and_removed() -> io::Result<()> {
        let root = format!(r"Software\new_win-test-own-{}", std::process::id());
        let (run, approved) = (format!(r"{root}\Run"), format!(r"{root}\Approved"));
        let command = "\"C:\\Програми\\new_win.exe\" --taskbar";
        let now = || starts(&run, &approved, command);
        let steps = || -> io::Result<()> {
            assert!(!now()?);
            set_starts(&run, &approved, command, false)?;
            set_starts(&run, &approved, command, true)?;
            assert!(now()?);
            assert_eq!(string(&own_value(&run)?.unwrap()), command);
            write(HKEY_CURRENT_USER, &approved, OWN, false)?;
            assert!(!now()?, "switched off in a Task Manager");
            set_starts(&run, &approved, command, true)?;
            assert!(now()?);
            assert!(!starts(&run, &approved, "\"D:\\new_win.exe\" --taskbar")?);
            set_starts(&run, &approved, command, false)?;
            assert!(own_value(&run)?.is_none() && own_value(&approved)?.is_none());
            Ok(())
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(steps));
        check(unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(&root)) })?;
        result.unwrap()
    }

    #[test]
    fn an_app_from_a_package_is_never_switched_here() {
        let entry = Entry {
            source: Source::Store,
            name: r"Demo_1234\Task".into(),
            title: Some("Demo".into()),
            command: r"C:\Demo.exe".into(),
            program: None,
            enabled: false,
            more: false,
        };
        let refused = set_enabled(&entry, true).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::Unsupported);
        assert_eq!(entry.place(), "Demo_1234");
        assert!(!Source::Store.everyone());
    }

    #[test]
    fn every_source_of_this_computer_can_be_listed() {
        for source in Source::ALL {
            let entries = list(source).unwrap();
            let listed = |e: &Entry| match e.source {
                Source::MachineTask => Source::UserTask,
                source => source,
            };
            assert!(entries.iter().all(|e| listed(e) == source));
        }
    }
}
