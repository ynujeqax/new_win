//! Opens what the user typed in the "Run new task" window. This is the only
//! place where free text becomes a program: no command interpreter is involved
//! and nothing is stored.
use std::path::{Component, Path, PathBuf, Prefix, PrefixComponent};
use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, ERROR_CANCELLED, HWND},
        System::Environment::ExpandEnvironmentStringsW,
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{Error, HSTRING, PCWSTR, Result, w},
};

/// The target and its arguments. A path with spaces is never cut at a space
/// that only looks like its end: "C:\Program Files\a.exe" must not start
/// "C:\Program.exe".
pub(super) fn split(text: &str, is_file: impl Fn(&Path) -> bool) -> Option<(&str, &str)> {
    let text = text.trim();
    if text.is_empty() || text.contains('\0') {
        return None;
    }
    if let Some(rest) = text.strip_prefix('"') {
        let (file, arguments) = rest.split_once('"').unwrap_or((rest, ""));
        return (!file.trim().is_empty()).then_some((file, arguments.trim()));
    }
    if Path::new(text).is_absolute() {
        let spaces = text.match_indices(' ').map(|(n, _)| n);
        let ends: Vec<_> = spaces.chain([text.len()]).collect();
        let end = ends
            .into_iter()
            .rev()
            .find(|&end| is_file(Path::new(&text[..end])))
            .unwrap_or(text.len());
        return Some((&text[..end], text[end..].trim()));
    }
    // An address or a shell folder, for example "shell:Common Startup".
    let address = text
        .split_once(':')
        .is_some_and(|(scheme, _)| !scheme.contains([' ', '\\', '/']));
    if address {
        return Some((text, ""));
    }
    let (file, arguments) = text.split_once(' ').unwrap_or((text, ""));
    Some((file, arguments.trim()))
}

pub fn ready(text: &str) -> bool {
    split(text, |_| false).is_some()
}

/// The user refused the elevation. Nothing was started.
pub fn refused(error: &Error) -> bool {
    error.code() == ERROR_CANCELLED.to_hresult()
}

pub(super) fn expanded(text: &str) -> Result<String> {
    let source = HSTRING::from(text);
    let mut data = vec![0; 32_768];
    let n = unsafe { ExpandEnvironmentStringsW(&source, Some(&mut data)) } as usize;
    if n == 0 {
        return Err(Error::from_thread());
    }
    let data = data.get(..n - 1).ok_or_else(|| Error::from(E_INVALIDARG))?;
    Ok(String::from_utf16_lossy(data))
}

/// The existing file that a command line starts. Nothing is started here.
pub(super) fn program(command: &str) -> Option<PathBuf> {
    let text = expanded(command).ok()?;
    let (file, _) = split(&text, Path::is_file)?;
    let path = PathBuf::from(file);
    if path.is_absolute() {
        return path.is_file().then_some(path);
    }
    // shortcut: a bare name is looked for only where Windows keeps its own
    // programs, not in PATH. Add it when such an entry appears.
    let windows = PathBuf::from(expanded("%SystemRoot%").ok()?);
    let name = Path::new(path.file_name().filter(|name| *name == file)?);
    let name = match name.extension() {
        Some(_) => name.to_owned(),
        None => name.with_extension("exe"),
    };
    let folders = [windows.join("System32"), windows];
    let mut paths = folders.iter().map(|folder| folder.join(&name));
    paths.find(|path| path.is_file())
}

/// The program that a typed name means, such as "cmd" or "code .", and what
/// follows the name. Only the folders of Windows and of PATH are looked into:
/// a file of the open folder could pretend to be a part of Windows.
pub fn known(text: &str) -> Option<(PathBuf, String)> {
    let text = expanded(text).ok()?;
    let (name, arguments) = split(&text, |_| false)?;
    if Path::new(name).file_name()? != name {
        return None;
    }
    let windows = PathBuf::from(expanded("%SystemRoot%").ok()?);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let folders = [windows.join("System32"), windows]
        .into_iter()
        .chain(std::env::split_paths(&path).filter(|folder| on_disk(folder)));
    let kinds = [".exe", ".com", ".cmd", ".bat"];
    let lower = name.to_lowercase();
    let whole = kinds.iter().any(|kind| lower.ends_with(kind));
    let endings: &[&str] = if whole { &[""] } else { &kinds };
    for folder in folders {
        for ending in endings {
            let file = folder.join(format!("{name}{ending}"));
            // The link of Windows Terminal can be followed only by the system.
            if file.symlink_metadata().is_ok_and(|about| !about.is_dir()) {
                return Some((file, arguments.to_owned()));
            }
        }
    }
    None
}

/// A folder in the network could hold the window for long.
fn on_disk(folder: &Path) -> bool {
    let first = folder.components().next();
    let disk = |prefix: PrefixComponent| matches!(prefix.kind(), Prefix::Disk(_));
    folder.is_absolute() && matches!(first, Some(Component::Prefix(prefix)) if disk(prefix))
}

/// Starts what `known` has found, in this folder.
pub fn start(program: &Path, arguments: &str, folder: &Path) -> Result<()> {
    let _sta = super::shell::Apartment::enter()?;
    let file = HSTRING::from(program);
    let folder = HSTRING::from(folder);
    let started = execute(
        HWND::default(),
        &file,
        &HSTRING::from(arguments),
        &folder,
        false,
    );
    // A refused elevation is an answer, not a failure.
    started.or_else(|error| if refused(&error) { Ok(()) } else { Err(error) })
}

pub fn open(owner: HWND, text: &str, elevated: bool) -> Result<()> {
    let text = expanded(text)?;
    let (file, arguments) = split(&text, Path::is_file).ok_or_else(|| Error::from(E_INVALIDARG))?;
    let (file, arguments) = (HSTRING::from(file), HSTRING::from(arguments));
    // Programs start in the home folder and not beside this program.
    let home = HSTRING::from(std::env::home_dir().unwrap_or_default().as_path());
    execute(owner, &file, &arguments, &home, elevated)
}

pub(super) fn execute(
    owner: HWND,
    file: &HSTRING,
    arguments: &HSTRING,
    folder: &HSTRING,
    elevated: bool,
) -> Result<()> {
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        hwnd: owner,
        lpVerb: if elevated {
            w!("runas")
        } else {
            PCWSTR::null()
        },
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        lpDirectory: PCWSTR(folder.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    super::tasks::starting();
    unsafe { ShellExecuteExW(&mut request) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_of_a_command_line_is_an_existing_file() {
        for command in [
            r#""C:\Windows\explorer.exe" --tray "x""#,
            r"C:\Windows\explorer.exe -s",
            r"%windir%\explorer.exe",
            "explorer",
            "explorer.exe /x",
        ] {
            let found = program(command).unwrap();
            let same = found
                .as_os_str()
                .eq_ignore_ascii_case(r"C:\Windows\explorer.exe");
            assert!(same, "{command}");
        }
        for command in [
            r#""C:\missing\a.exe""#,
            r"sub\explorer.exe",
            "shell:Startup",
            "",
        ] {
            assert_eq!(program(command), None, "{command}");
        }
    }

    #[test]
    fn a_typed_name_is_looked_for_in_windows_and_in_path_only() {
        let system = PathBuf::from(expanded(r"%SystemRoot%\System32").unwrap());
        for (text, file, arguments) in [
            ("cmd", "cmd.exe", ""),
            (" CMD.exe  /k dir ", "CMD.exe", "/k dir"),
            (r#""ping" -n 1"#, "ping.exe", "-n 1"),
        ] {
            let found = known(text).unwrap();
            assert_eq!(found, (system.join(file), arguments.to_owned()));
        }
        let shell = known("powershell -NoLogo").unwrap().0;
        assert!(shell.ends_with(r"WindowsPowerShell\v1.0\powershell.exe"));
        for text in [
            "",
            "no such program 7431",
            r"System32\cmd",
            r".\cmd",
            "..",
            r"C:\Windows\System32\cmd.exe",
            "shell:Startup",
            "drivers",
        ] {
            assert_eq!(known(text), None, "{text}");
        }
        assert!(on_disk(Path::new(r"C:\Program Files\Git\cmd")));
        for folder in [
            r"\\server\share\bin",
            r"\\?\UNC\server\share",
            r"C:bin",
            r"\bin",
            ".",
        ] {
            assert!(!on_disk(Path::new(folder)), "{folder}");
        }
    }

    #[test]
    fn typed_text_becomes_a_target_and_arguments() {
        let known = |path: &Path| {
            [r"C:\Program.exe", r"C:\Program Files\a b.exe"]
                .iter()
                .any(|p| Path::new(p) == path)
        };
        for (text, expected) in [
            ("notepad", Some(("notepad", ""))),
            ("  notepad  my file.txt ", Some(("notepad", "my file.txt"))),
            (r#""C:\x y\a.exe" -n 1"#, Some((r"C:\x y\a.exe", "-n 1"))),
            (
                r"C:\Program Files\a b.exe --all",
                Some((r"C:\Program Files\a b.exe", "--all")),
            ),
            (
                r"C:\Program Files\missing.exe",
                Some((r"C:\Program Files\missing.exe", "")),
            ),
            (
                "https://example.com/a b",
                Some(("https://example.com/a b", "")),
            ),
            ("shell:Common Startup", Some(("shell:Common Startup", ""))),
            (r"cmd /c dir C:\", Some(("cmd", r"/c dir C:\"))),
            ("", None),
            ("   ", None),
            (r#""""#, None),
            ("a\0b", None),
        ] {
            assert_eq!(split(text, known), expected, "{text}");
        }
        assert!(ready("notepad") && !ready(" "));
    }

    #[test]
    fn a_missing_program_reports_an_error_and_variables_are_expanded() {
        let missing = r"%TEMP%\new_win no such program 7431.exe";
        assert!(!expanded(missing).unwrap().contains('%'));
        let error = open(HWND::default(), missing, false).unwrap_err();
        assert!(!refused(&error) && !error.message().is_empty());
        assert!(refused(&ERROR_CANCELLED.into()));
        assert!(open(HWND::default(), " ", false).is_err());
    }
}
