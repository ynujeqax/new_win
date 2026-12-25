//! The programs that were installed last, from the list that Windows keeps for
//! removing them. Nothing is started or changed.
use super::clock;
use crate::taskbar::calendar::Date;
use windows::{
    Win32::{
        Foundation::{ERROR_SUCCESS, FILETIME},
        System::Registry::*,
    },
    core::{HSTRING, Owned, PCWSTR, PWSTR, w},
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
