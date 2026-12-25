//! Folders that other programs open. While the taskbar runs, their class of the
//! current user leads to Files, and afterwards it is what it was before. The
//! commands are volatile: they vanish with the session even when nobody is left
//! to take them back, so a missing program can never keep folders closed.
use super::startup::{Key, check, create, keys, open, put, string, text, values};
use std::io;
use windows::{Win32::System::Registry::*, core::HSTRING};

const CLASSES: &str = if cfg!(any(test, feature = "test-profile")) {
    r"Software\new_win-test-profile\Classes"
} else {
    r"Software\Classes"
};
const FOLDER: &str = "Directory";
const KINDS: [&str; 2] = [FOLDER, "Drive"];
const VERBS: [&str; 2] = ["open", "explore"];
/// On a command: it is ours. Beside the default command: what it was before.
const MARK: &str = "new_win";

/// Folders lead to Files until this is dropped.
pub struct Claim(());

impl Claim {
    /// None when another program has these folders. It keeps them.
    pub fn new() -> io::Result<Option<Self>> {
        let program = std::env::current_exe()?;
        let program = program.to_str().ok_or(io::ErrorKind::InvalidFilename)?;
        let command = format!("\"{program}\" --files \"%1\"");
        Ok(claim(CLASSES, &command)?.then_some(Self(())))
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let _ = release();
    }
}

/// Also takes back what a taskbar that failed has left.
pub fn release() -> io::Result<()> {
    restore(CLASSES)
}

/// Whether another program opens folders for this user.
pub fn taken() -> bool {
    foreign(CLASSES).unwrap_or(false)
}

fn value(key: &Key, name: &str) -> io::Result<Option<(REG_VALUE_TYPE, Vec<u8>)>> {
    let found = values(key)?.into_iter().find(|(n, ..)| n == name);
    Ok(found.map(|(_, kind, data)| (kind, data)))
}

fn commands(classes: &str) -> Vec<String> {
    let of = |kind| VERBS.map(|verb| format!(r"{classes}\{kind}\shell\{verb}"));
    KINDS.into_iter().flat_map(of).collect()
}

fn ours(path: &str) -> io::Result<Option<bool>> {
    let Some(key) = open(HKEY_CURRENT_USER, path)? else {
        return Ok(None);
    };
    Ok(Some(value(&key, MARK)?.is_some()))
}

fn foreign(classes: &str) -> io::Result<bool> {
    for path in commands(classes) {
        if ours(&path)? == Some(false) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn claim(classes: &str, command: &str) -> io::Result<bool> {
    restore(classes)?;
    if foreign(classes)? {
        return Ok(false);
    }
    let result = write(classes, command);
    if result.is_err() {
        let _ = restore(classes);
    }
    result.map(|()| true)
}

fn write(classes: &str, command: &str) -> io::Result<()> {
    let shell = |kind| {
        // Other programs add their own commands here, so this key must stay.
        create(&format!(r"{classes}\{kind}\shell"), REG_OPTION_NON_VOLATILE)
    };
    for kind in KINDS {
        shell(kind)?;
    }
    for path in commands(classes) {
        let key = create(&path, REG_OPTION_VOLATILE)?;
        put(&key, MARK, REG_SZ, &text(""))?;
        if path.ends_with("explore") {
            // Programs use this name, a menu does not show it.
            put(&key, "ProgrammaticAccessOnly", REG_SZ, &text(""))?;
        }
        let key = create(&format!(r"{path}\command"), REG_OPTION_VOLATILE)?;
        put(&key, "", REG_SZ, &text(command))?;
    }
    // A drive keeps its default command: a locked one asks for its password.
    let shell = shell(FOLDER)?;
    let (kind, data) = value(&shell, "")?.unwrap_or((REG_NONE, Vec::new()));
    put(&shell, MARK, kind, &data)?;
    put(&shell, "", REG_SZ, &text(VERBS[0]))
}

fn restore(classes: &str) -> io::Result<()> {
    for path in commands(classes) {
        if ours(&path)? == Some(true) {
            check(unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(&path)) })?;
        }
    }
    for kind in KINDS {
        let path = format!(r"{classes}\{kind}");
        let inner = format!(r"{path}\shell");
        if let Some(shell) = open(HKEY_CURRENT_USER, &inner)?
            && let Some((kind, data)) = value(&shell, MARK)?
        {
            let delete = |name: &str| {
                let (path, name) = (HSTRING::from(&inner), HSTRING::from(name));
                check(unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &path, &name) })
            };
            // Another program could have set its own since.
            let now = value(&shell, "")?;
            if now.is_some_and(|(_, data)| string(&data) == VERBS[0]) {
                if kind == REG_NONE {
                    delete("")?;
                } else {
                    put(&create(&inner, REG_OPTION_NON_VOLATILE)?, "", kind, &data)?;
                }
            }
            delete(MARK)?;
        }
        for path in [inner, path] {
            let empty = match open(HKEY_CURRENT_USER, &path)? {
                Some(key) => values(&key)?.is_empty() && keys(&key).is_empty(),
                None => false,
            };
            if empty {
                check(unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(&path)) })?;
            }
        }
    }
    Ok(())
}

// Only below their own temporary keys, never in the classes of the user.
#[cfg(test)]
mod tests {
    use super::*;
    use windows::{
        Win32::UI::Shell::{
            ASSOCCLASS_FOLDER, ASSOCCLASS_PROGID_KEY, ASSOCF_NONE, ASSOCIATIONELEMENT,
            ASSOCSTR_COMMAND, AssocCreateForClasses, AssocQueryStringByKeyW, IQueryAssociations,
        },
        core::{PCWSTR, PWSTR},
    };

    fn within(name: &str, work: impl FnOnce(&str) -> io::Result<()>) -> io::Result<()> {
        let root = format!(r"Software\new_win-test-{name}-{}", std::process::id());
        create(&root, REG_OPTION_NON_VOLATILE)?;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&root)));
        check(unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(&root)) })?;
        result.unwrap()
    }

    type Value = (String, u32, Vec<u8>);

    /// All keys and values below a key.
    fn tree(path: &str) -> io::Result<Vec<(String, Vec<Value>)>> {
        let Some(key) = open(HKEY_CURRENT_USER, path)? else {
            return Ok(Vec::new());
        };
        let own = values(&key)?.into_iter().map(|(n, k, d)| (n, k.0, d));
        let mut all = vec![(path.to_owned(), own.collect())];
        for name in keys(&key) {
            all.extend(tree(&format!(r"{path}\{name}"))?);
        }
        Ok(all)
    }

    /// The answer of Windows itself. None is its default command.
    fn asked(classes: &str, kind: &str, verb: Option<&str>) -> Option<String> {
        let path = HSTRING::from(format!(r"{classes}\{kind}"));
        let verb = verb.map(HSTRING::from);
        let verb = verb.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
        let mut key = HKEY::default();
        let mut buffer = [0u16; 512];
        let mut len = buffer.len() as u32;
        unsafe {
            RegOpenKeyExW(HKEY_CURRENT_USER, &path, None, KEY_READ, &mut key)
                .ok()
                .ok()?;
            let out = Some(PWSTR(buffer.as_mut_ptr()));
            let (all, what) = (ASSOCF_NONE, ASSOCSTR_COMMAND);
            let found = AssocQueryStringByKeyW(all, what, key, verb, out, &mut len);
            let _ = RegCloseKey(key);
            found.ok().ok()?;
        }
        Some(String::from_utf16_lossy(&buffer[..len as usize - 1]))
    }

    /// What Windows starts on a double click. It asks the class of the item
    /// first and then the one of all folders, where Explorer is.
    fn opened(classes: &str, kind: &str) -> io::Result<String> {
        let path = HSTRING::from(format!(r"{classes}\{kind}"));
        let mut key = HKEY::default();
        let mut buffer = [0u16; 512];
        let mut len = buffer.len() as u32;
        unsafe {
            let _ = RegOpenKeyExW(HKEY_CURRENT_USER, &path, None, KEY_READ, &mut key);
            let class = |ac, key| ASSOCIATIONELEMENT {
                ac,
                hkClass: key,
                ..Default::default()
            };
            let all = [
                class(ASSOCCLASS_PROGID_KEY, key),
                class(ASSOCCLASS_FOLDER, HKEY::default()),
            ];
            let asked = &all[usize::from(key.is_invalid())..];
            let out = Some(PWSTR(buffer.as_mut_ptr()));
            let found = AssocCreateForClasses(asked).and_then(|query: IQueryAssociations| {
                query.GetString(ASSOCF_NONE, ASSOCSTR_COMMAND, None, out, &mut len)
            });
            let _ = RegCloseKey(key);
            found?;
        }
        Ok(String::from_utf16_lossy(&buffer[..len as usize - 1]))
    }

    /// This is what the end of a session does to volatile keys.
    fn lose(classes: &str) -> io::Result<()> {
        commands(classes).iter().try_for_each(|path| {
            check(unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(path)) })
        })
    }

    const COMMAND: &str = "\"C:\\Програми\\new_win.exe\" --files \"%1\"";

    fn shell(classes: &str, default: Option<&str>) -> io::Result<()> {
        let path = format!(r"{classes}\{FOLDER}\shell");
        let key = create(&path, REG_OPTION_NON_VOLATILE)?;
        if let Some(default) = default {
            put(&key, "", REG_SZ, &text(default))?;
        }
        let other = create(&format!(r"{path}\editor\command"), REG_OPTION_NON_VOLATILE)?;
        put(&other, "", REG_SZ, &text("editor.exe \"%1\""))
    }

    #[test]
    fn folders_lead_to_files_and_then_are_as_they_were() -> io::Result<()> {
        for (n, default) in [None, Some(None), Some(Some("none")), Some(Some("editor"))]
            .into_iter()
            .enumerate()
        {
            within(&format!("folders-{n}"), |classes| {
                if let Some(default) = default {
                    shell(classes, default)?;
                }
                let before = tree(classes)?;
                restore(classes)?;
                assert_eq!(tree(classes)?, before, "nothing of ours");
                assert!(claim(classes, COMMAND)?);
                for verb in [None, Some("open"), Some("explore")] {
                    assert_eq!(asked(classes, FOLDER, verb).as_deref(), Some(COMMAND));
                }
                assert_eq!(
                    asked(classes, "Drive", Some("open")).as_deref(),
                    Some(COMMAND)
                );
                // Once more, as after a failure of the first taskbar.
                assert!(claim(classes, COMMAND)? && !foreign(classes)?);
                restore(classes)?;
                assert_eq!(tree(classes)?, before);
                Ok(())
            })?;
        }
        Ok(())
    }

    #[test]
    fn after_a_lost_session_folders_open_as_usual() -> io::Result<()> {
        for (n, default) in [None, Some("none")].into_iter().enumerate() {
            within(&format!("folders-lost-{n}"), |classes| {
                if default.is_some() {
                    shell(classes, default)?;
                }
                let before = tree(classes)?;
                let usual = KINDS.map(|kind| opened(classes, kind).unwrap());
                assert!(
                    usual
                        .iter()
                        .all(|c| c.to_lowercase().contains("explorer.exe"))
                );
                // The power fails, and then new_win does not start for a while.
                assert!(claim(classes, COMMAND)?);
                assert_eq!(opened(classes, FOLDER)?, COMMAND);
                lose(classes)?;
                assert_ne!(tree(classes)?, before);
                assert_eq!(asked(classes, FOLDER, None), None, "not the first command");
                assert_eq!(KINDS.map(|kind| opened(classes, kind).unwrap()), usual);
                // The next taskbar takes the folders again, also after two failures.
                for _ in 0..2 {
                    assert!(claim(classes, COMMAND)?);
                    assert_eq!(opened(classes, FOLDER)?, COMMAND);
                    lose(classes)?;
                }
                // Or it leaves them to Explorer, and nothing stays behind.
                restore(classes)?;
                assert_eq!(tree(classes)?, before);
                Ok(())
            })?;
        }
        Ok(())
    }

    #[test]
    fn another_program_keeps_its_folders() -> io::Result<()> {
        within("folders-other", |classes| {
            shell(classes, Some("open"))?;
            let path = format!(r"{classes}\{FOLDER}\shell\open\command");
            let key = create(&path, REG_OPTION_NON_VOLATILE)?;
            put(&key, "", REG_SZ, &text("other.exe \"%1\""))?;
            let before = tree(classes)?;
            assert!(foreign(classes)? && !claim(classes, COMMAND)?);
            restore(classes)?;
            assert_eq!(tree(classes)?, before);
            Ok(())
        })
    }

    #[test]
    fn a_new_default_of_another_program_stays() -> io::Result<()> {
        within("folders-changed", |classes| {
            shell(classes, None)?;
            assert!(claim(classes, COMMAND)?);
            shell(classes, Some("editor"))?;
            restore(classes)?;
            let found = asked(classes, FOLDER, None);
            assert_eq!(found.as_deref(), Some("editor.exe \"%1\""));
            Ok(())
        })
    }
}
