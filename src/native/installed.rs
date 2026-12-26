//! The list that Windows keeps for removing programs: what was installed last,
//! and what removes a program. Only `Removal::start` starts something.
use super::{clock, run};
use crate::taskbar::calendar::Date;
use std::path::{Path, PathBuf};
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, FILETIME, HWND},
        System::Registry::*,
        UI::Shell::*,
    },
    core::{Error, HSTRING, Owned, PCWSTR, PWSTR, Result, w},
};

const LISTS: [(HKEY, &str); 3] = [
    (
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
    ),
    (
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    ),
    (
        HKEY_CURRENT_USER,
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
    ),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub name: String,
    /// Windows keeps no hour.
    pub on: Date,
}

pub(super) struct Key(Owned<HKEY>);

impl Key {
    pub(super) fn open(root: HKEY, path: &HSTRING) -> Option<Self> {
        let mut key = HKEY::default();
        let code = unsafe { RegOpenKeyExW(root, path, None, KEY_READ, &mut key) };
        (code == ERROR_SUCCESS).then(|| Self(unsafe { Owned::new(key) }))
    }

    pub(super) fn names(&self) -> impl Iterator<Item = String> {
        (0..).map_while(|n| {
            let mut name = [0u16; 256];
            let mut length = name.len() as u32;
            let to = Some(PWSTR(name.as_mut_ptr()));
            let code =
                unsafe { RegEnumKeyExW(*self.0, n, to, &mut length, None, None, None, None) };
            (code == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&name[..length as usize]))
        })
    }

    fn text(&self, name: PCWSTR) -> Option<String> {
        let mut data = [0u16; 512];
        let mut size = size_of_val(&data) as u32;
        let to = Some(data.as_mut_ptr().cast());
        let kind = RRF_RT_REG_SZ;
        let code = unsafe {
            RegGetValueW(
                *self.0,
                PCWSTR::null(),
                name,
                kind,
                None,
                to,
                Some(&mut size),
            )
        };
        let text = String::from_utf16_lossy(data.get(..size as usize / 2)?);
        let text = text.trim_matches(['\0', ' ']);
        (code == ERROR_SUCCESS && !text.is_empty()).then(|| text.to_owned())
    }

    /// A time that is kept as one number.
    pub(super) fn moment(&self, name: PCWSTR) -> Option<u64> {
        let (mut value, mut size) = (0u64, 8);
        let to = Some((&raw mut value).cast());
        let (key, kind) = (*self.0, RRF_RT_REG_QWORD);
        let code =
            unsafe { RegGetValueW(key, PCWSTR::null(), name, kind, None, to, Some(&mut size)) };
        (code == ERROR_SUCCESS).then_some(value)
    }

    fn is_set(&self, name: PCWSTR) -> bool {
        let (mut value, mut size) = (0u32, 4);
        let to = Some((&raw mut value).cast());
        let kind = RRF_RT_REG_DWORD;
        let code = unsafe {
            RegGetValueW(
                *self.0,
                PCWSTR::null(),
                name,
                kind,
                None,
                to,
                Some(&mut size),
            )
        };
        code == ERROR_SUCCESS && value != 0
    }

    /// The last change of the entry, for programs that did not say the day.
    fn changed(&self) -> Option<Date> {
        let mut time = FILETIME::default();
        let code = unsafe {
            RegQueryInfoKeyW(
                *self.0,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(&mut time),
            )
        };
        if code != ERROR_SUCCESS {
            return None;
        }
        clock::date(super::events::seconds(time) as u64)
    }
}

/// What removes a program, as its installer has written it down.
#[derive(Clone, Debug, PartialEq)]
pub struct Removal {
    pub name: String,
    command: String,
}

/// An entry of the list with the places that tell whose it is.
struct Entry {
    removal: Removal,
    icon: Option<PathBuf>,
    folders: Vec<PathBuf>,
}

/// To compare paths as Windows does.
fn lower(path: impl AsRef<Path>) -> PathBuf {
    path.as_ref().to_string_lossy().to_lowercase().into()
}

/// The file of an icon like `"C:\a b\c.exe",0`.
fn icon(text: &str) -> PathBuf {
    let number = |end: &str| end.trim().parse::<i32>().is_ok();
    let file = match text.rsplit_once(',') {
        Some((file, end)) if number(end) => file,
        _ => text,
    };
    lower(file.trim().trim_matches('"'))
}

impl Entry {
    fn read(key: &Key, id: &str) -> Option<Self> {
        let hidden = key.is_set(w!("SystemComponent")) || key.is_set(w!("NoRemove"));
        if hidden || key.text(w!("ParentKeyName")).is_some() {
            return None;
        }
        // The command of these often only changes the program.
        let command = match key.is_set(w!("WindowsInstaller")) && id.starts_with('{') {
            true => format!("msiexec.exe /x{id}"),
            false => key.text(w!("UninstallString"))?,
        };
        let place = key.text(w!("InstallLocation"));
        let place = place.map(|place| lower(place.trim_matches('"')));
        let own = run::program(&command).and_then(|file| Some(lower(file.parent()?)));
        Some(Self {
            icon: key.text(w!("DisplayIcon")).map(|text| icon(&text)),
            folders: place.into_iter().chain(own).collect(),
            removal: Removal {
                name: key.text(w!("DisplayName"))?,
                command,
            },
        })
    }

    /// How surely this entry is the one of the file. `shared` holds folders of
    /// many programs.
    fn nearness(&self, file: &Path, shared: &[PathBuf]) -> Option<usize> {
        if self.icon.as_deref() == Some(file) {
            return Some(usize::MAX);
        }
        let own = |folder: &&PathBuf| {
            file.starts_with(folder)
                && folder.components().count() > 2
                && !shared.iter().any(|all| all.starts_with(folder))
        };
        let depth = |folder: &PathBuf| folder.components().count();
        self.folders.iter().filter(own).map(depth).max()
    }
}

/// None when two entries fit equally well: nobody removes the wrong program.
fn nearest(entries: Vec<Entry>, file: &Path, shared: &[PathBuf]) -> Option<Removal> {
    let file = lower(file);
    let near = |entry: Entry| Some((entry.nearness(&file, shared)?, entry.removal));
    let found: Vec<_> = entries.into_iter().filter_map(near).collect();
    let best = found.iter().map(|(near, _)| *near).max()?;
    let mut best = found.into_iter().filter(|(near, _)| *near == best);
    let (_, first) = best.next()?;
    best.all(|(_, other)| other.command == first.command)
        .then_some(first)
}

/// What removes the program with this file.
pub fn removal(file: &Path) -> Option<Removal> {
    let known = [
        FOLDERID_ProgramFilesX64,
        FOLDERID_ProgramFilesX86,
        FOLDERID_ProgramFilesCommonX64,
        FOLDERID_ProgramFilesCommonX86,
        FOLDERID_ProgramData,
        FOLDERID_Windows,
        FOLDERID_System,
        FOLDERID_SystemX86,
        FOLDERID_LocalAppData,
        FOLDERID_RoamingAppData,
        FOLDERID_UserProgramFiles,
        FOLDERID_Desktop,
        FOLDERID_Downloads,
    ];
    let shared = known.iter().filter_map(|id| super::shell::folder(id).ok());
    let shared: Vec<_> = shared.map(lower).collect();
    let entries = LISTS.into_iter().flat_map(|(root, path)| {
        let list = Key::open(root, &path.into());
        let names: Vec<_> = list.iter().flat_map(Key::names).collect();
        names.into_iter().filter_map(move |id| {
            Entry::read(&Key::open(root, &format!(r"{path}\{id}").into())?, &id)
        })
    });
    nearest(entries.collect(), file, &shared)
}

impl Removal {
    /// The program that removes it asks for the rights it needs. When the user
    /// says no to Windows, that is an error too, see `run::refused`.
    pub fn start(&self, owner: usize) -> Result<()> {
        let missing = || Error::from(ERROR_FILE_NOT_FOUND);
        let file = run::program(&self.command).ok_or_else(missing)?;
        let text = run::expanded(&self.command)?;
        let (_, arguments) = run::split(&text, Path::is_file).ok_or_else(missing)?;
        run::execute(
            HWND(owner as *mut _),
            &HSTRING::from(file.as_path()),
            &HSTRING::from(arguments),
            &HSTRING::from(file.parent().unwrap_or(&file)),
            false,
        )
    }
}

/// A day as "20261219".
fn day(text: &str) -> Option<Date> {
    if text.len() != 8 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let part = |from, to| text[from..to].parse::<u16>().ok();
    Date::new(part(0, 4)?, part(4, 6)?, part(6, 8)?)
}

/// The latest first, every name once. Parts of Windows and updates of other
/// programs are left out, as in the settings of Windows.
pub fn latest(most: usize) -> Vec<Program> {
    let mut found = Vec::new();
    for (root, path) in LISTS {
        let Some(list) = Key::open(root, &path.into()) else {
            continue;
        };
        for name in list.names() {
            let Some(entry) = Key::open(root, &format!(r"{path}\{name}").into()) else {
                continue;
            };
            if entry.is_set(w!("SystemComponent")) || entry.text(w!("ParentKeyName")).is_some() {
                continue;
            }
            let on = entry.text(w!("InstallDate")).and_then(|text| day(&text));
            if let (Some(name), Some(on)) = (
                entry.text(w!("DisplayName")),
                on.or_else(|| entry.changed()),
            ) {
                found.push(Program { name, on });
            }
        }
    }
    order(found, most)
}

fn order(mut found: Vec<Program>, most: usize) -> Vec<Program> {
    found.sort_by(|a, b| b.on.cmp(&a.on).then_with(|| a.name.cmp(&b.name)));
    let mut seen = std::collections::HashSet::new();
    found.retain(|p| seen.insert(p.name.to_lowercase()));
    found.truncate(most);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_is_read_only_from_eight_digits() {
        assert_eq!(day("20261219"), Date::new(2026, 12, 19));
        for text in ["", "2026-12-19", "20261340", "1/2/2026"] {
            assert_eq!(day(text), None, "{text}");
        }
    }

    #[test]
    fn only_the_entry_that_surely_belongs_to_a_program_removes_it() {
        let entry = |name: &str, picture: Option<&str>, folders: &[&str]| Entry {
            removal: Removal {
                name: name.into(),
                command: format!("{name}.exe"),
            },
            icon: picture.map(icon),
            folders: folders.iter().map(lower).collect(),
        };
        let shared = [lower(r"C:\Program Files"), lower(r"C:\Windows\System32")];
        let find = |file: &str, entries| {
            let found = nearest(entries, Path::new(file), &shared);
            found.map(|found| found.name)
        };
        let all = || {
            vec![
                entry("everything", None, &[r"C:\", r"C:\Program Files", r"D:\"]),
                entry("suite", None, &[r"C:\Program Files\Suite\"]),
                entry("part", None, &[r"C:\Program Files\Suite\Part"]),
                entry("icon", Some("\"D:\\Ігри\\Гра.exe\",0"), &[]),
                entry("twin", None, &[r"D:\Twins"]),
                entry("other", None, &[r"D:\Twins"]),
            ]
        };
        let suite = find(r"c:\program files\suite\bin\a.exe", all());
        assert_eq!(suite.as_deref(), Some("suite"));
        let part = find(r"C:\Program Files\Suite\Part\b.exe", all());
        assert_eq!(part.as_deref(), Some("part"));
        assert_eq!(find(r"D:\ігри\гра.exe", all()).as_deref(), Some("icon"));
        for nobody in [
            r"C:\Program Files\Suites\a.exe",
            r"D:\Twins\a.exe",
            r"D:\Ігри\Інша.exe",
            r"C:\Windows\System32\notepad.exe",
        ] {
            assert_eq!(find(nobody, all()), None, "{nobody}");
        }
        assert_eq!(removal(Path::new(r"C:\Windows\System32\cmd.exe")), None);
    }

    #[test]
    fn the_latest_programs_come_first_and_once() {
        let program = |name: &str, day| Program {
            name: name.into(),
            on: Date::new(2026, 12, day).unwrap(),
        };
        let found = vec![
            program("Old", 1),
            program("git", 5),
            program("Git", 9),
            program("New", 10),
        ];
        let names: Vec<_> = order(found, 2).into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["New", "Git"]);
        assert!(latest(5).len() <= 5);
    }
}
