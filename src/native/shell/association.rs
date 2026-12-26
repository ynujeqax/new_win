//! Only explicit commands may launch an application. Pass the verified
//! filename directly to Windows without interpreting it as a command.
use super::*;
use crate::{
    native::local,
    start::paths::{Issue, Item},
};
use windows::Win32::Foundation::{ERROR_CANCELLED, ERROR_NO_ASSOCIATION};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOpen {
    Accepted,
    Cancelled,
    Unavailable(Issue),
    Failed,
}

pub fn open_associated(item: &Item) -> FileOpen {
    dispatch(item, |path| {
        if only_noted(path) {
            return Ok(());
        }
        let _sta = Apartment::enter()?;
        let raw = windows::core::HSTRING::from(path.as_os_str());
        let shell_item: IShellItem = unsafe { SHCreateItemFromParsingName(&raw, None)? };
        let result = open_with_flags(&shell_item, SEE_MASK_FLAG_NO_UI);
        if !missing_association(&result) {
            return result;
        }
        chooser(&raw)
    })
}

/// Always offer the chooser. Do not try the default handler first.
pub fn choose_application(item: &Item) -> FileOpen {
    dispatch(item, |path| {
        if only_noted(path) {
            return Ok(());
        }
        let _sta = Apartment::enter()?;
        chooser(&windows::core::HSTRING::from(path.as_os_str()))
    })
}

/// The name of the application that opens such files. Nothing is started and
/// the file is not read. Programs open themselves.
pub fn associated_app(path: &std::path::Path) -> Option<String> {
    const PROGRAMS: [&str; 7] = ["exe", "com", "scr", "bat", "cmd", "lnk", "url"];
    let extension = path.extension()?.to_str()?;
    if PROGRAMS.iter().any(|p| extension.eq_ignore_ascii_case(p)) {
        return None;
    }
    let _sta = Apartment::enter().ok()?;
    let flags = ASSOCF_INIT_IGNOREUNKNOWN | ASSOCF_VERIFY;
    let name = registered(extension, flags, ASSOCSTR_FRIENDLYAPPNAME)?;
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    (!name.trim().is_empty()).then_some(name)
}

fn registered(extension: &str, flags: ASSOCF, what: ASSOCSTR) -> Option<String> {
    let mut text = [0u16; 1024];
    let mut length = text.len() as u32;
    let found = unsafe {
        AssocQueryStringW(
            flags,
            what,
            &windows::core::HSTRING::from(format!(".{extension}")),
            PCWSTR::null(),
            Some(windows::core::PWSTR(text.as_mut_ptr())),
            &mut length,
        )
    };
    found.ok().ok()?;
    let end = text.iter().position(|&c| c == 0)?;
    Some(String::from_utf16_lossy(&text[..end]))
}

/// Whether the picture of such files is from an installed program. Windows has
/// a common one for the rest.
pub(super) fn has_program(extension: &str) -> bool {
    let Some(root) = std::env::var_os("SystemRoot") else {
        return false;
    };
    let root = root.to_string_lossy().to_lowercase();
    registered(extension, ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR_DEFAULTICON).is_some_and(|icon| {
        let place = icon.trim_start_matches('"').to_lowercase();
        !place.is_empty() && !place.starts_with('%') && !place.starts_with(&root)
    })
}

fn chooser(raw: &windows::core::HSTRING) -> Result<()> {
    let info = OPENASINFO {
        pcszFile: PCWSTR(raw.as_ptr()),
        pcszClass: PCWSTR::null(),
        oaifInFlags: OAIF_EXEC,
    };
    unsafe { SHOpenWithDialog(None, &info) }
}

fn missing_association(result: &Result<()>) -> bool {
    matches!(result, Err(e) if e.code() == ERROR_NO_ASSOCIATION.to_hresult())
}

pub(super) fn dispatch(
    item: &Item,
    handoff: impl FnOnce(&std::path::Path) -> Result<()>,
) -> FileOpen {
    if item.is_directory() {
        return FileOpen::Unavailable(Issue::Invalid);
    }
    if let Err(issue) = item.verify() {
        return FileOpen::Unavailable(issue);
    }
    let _guard = match local::hold_file(item.path(), item.id()) {
        Ok(guard) => guard,
        Err(error) => return FileOpen::Unavailable(error.into()),
    };
    match handoff(item.path()) {
        Ok(()) => FileOpen::Accepted,
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => FileOpen::Cancelled,
        Err(_) => FileOpen::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::start::paths::Query;
    use std::{fs, io};

    #[test]
    fn an_unknown_type_and_a_program_have_no_associated_app() {
        for name in ["a", "a.nw-unknown-type", "setup.exe", "run.CMD", "a.lnk"] {
            assert_eq!(associated_app(name.as_ref()), None, "{name}");
        }
        if let Some(name) = associated_app("a.txt".as_ref()) {
            assert!(!name.trim().is_empty() && !name.contains('\0'));
        }
    }

    #[test]
    fn only_missing_associations_offer_a_chooser() {
        assert!(!missing_association(&Ok(())));
        assert!(missing_association(&Err(Error::from_hresult(
            ERROR_NO_ASSOCIATION.to_hresult()
        ))));
        for code in [
            ERROR_CANCELLED.to_hresult(),
            E_FAIL,
            ERROR_FILE_NOT_FOUND.to_hresult(),
        ] {
            assert!(!missing_association(&Err(Error::from_hresult(code))));
        }
    }

    #[test]
    fn handoff_holds_only_the_verified_file_and_never_retargets() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("newwin-open-{}", std::process::id()));
        fs::create_dir(&root)?;
        let path = root.join("Україна & пробіл.txt");
        let copy = root.join("old.txt");
        fs::write(&path, b"sample")?;
        let resolve = |path: &std::path::Path| {
            Query::parse(path.to_str().unwrap())
                .unwrap()
                .unwrap()
                .resolve()
                .unwrap()
        };
        let item = resolve(&path);
        assert_eq!(
            dispatch(&resolve(&root), |_| panic!("folder")),
            FileOpen::Unavailable(Issue::Invalid)
        );
        assert_eq!(
            dispatch(&item, |selected| {
                assert_eq!(selected, path);
                assert!(fs::rename(&path, &copy).is_err());
                assert_eq!(fs::read(selected).unwrap(), b"sample");
                Ok(())
            }),
            FileOpen::Accepted
        );
        assert_eq!(
            dispatch(&item, |_| Err(Error::from_hresult(
                ERROR_CANCELLED.to_hresult()
            ))),
            FileOpen::Cancelled
        );
        assert_eq!(
            dispatch(&item, |_| Err(Error::from_hresult(E_FAIL))),
            FileOpen::Failed
        );
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _exclusive = fs::File::options().read(true).share_mode(0).open(&path)?;
            assert_eq!(dispatch(&item, |_| Ok(())), FileOpen::Accepted);
        }
        fs::rename(&path, &copy)?;
        fs::write(&path, b"replacement")?;
        assert_eq!(
            dispatch(&item, |_| panic!("replacement")),
            FileOpen::Unavailable(Issue::Changed)
        );
        fs::remove_file(path)?;
        assert_eq!(
            dispatch(&item, |_| panic!("missing")),
            FileOpen::Unavailable(Issue::Missing)
        );
        fs::remove_file(copy)?;
        fs::remove_dir(root)
    }
}
