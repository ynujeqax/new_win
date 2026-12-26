//! The program file behind an entry in the list of programs, for commands that
//! need the file and not the entry.
use super::{
    running::{entry, link_arguments, named, target},
    *,
};
use crate::native::run;
use windows::{Win32::Foundation::HWND, core::HSTRING};

#[derive(Clone, Default)]
pub struct Source {
    pub file: PathBuf,
    arguments: String,
}

impl Source {
    fn read(item: &IShellItem) -> Option<Self> {
        // A site has its address here.
        let file = target(item).filter(|path| path.is_absolute())?;
        let arguments = link_arguments(item).unwrap_or_default();
        Some(Self { file, arguments })
    }

    pub fn can_elevate(&self) -> bool {
        named(self.file.extension(), "exe")
    }
}

/// Reads only what Windows keeps in its list. The file may be gone or on a slow
/// disk, so it is not looked for here. Apps from packages have no such file.
pub fn source(app: &App) -> Option<Source> {
    let _sta = Apartment::enter().ok()?;
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(&entry(&app.id), None) }.ok()?;
    Source::read(&item)
}

/// Windows asks the user first. Its answer "no" is an error too, see
/// `run::refused`. The entry is read again, as for a usual start.
pub fn launch_elevated(owner: usize, app: &App) -> Result<()> {
    let _sta = Apartment::enter()?;
    let source = Source::read(&find(app)?)
        .filter(|source| source.can_elevate() && source.file.is_file())
        .ok_or_else(|| Error::from(ERROR_FILE_NOT_FOUND))?;
    let folder = source.file.parent().unwrap_or(&source.file);
    run::execute(
        HWND(owner as *mut _),
        &HSTRING::from(source.file.as_path()),
        &HSTRING::from(run::expanded(&source.arguments)?),
        &HSTRING::from(folder),
        true,
    )
}

/// The program of a button on the bar, without options and documents.
pub fn run_elevated(owner: usize, file: &std::path::Path) -> Result<()> {
    let _sta = Apartment::enter()?;
    run::execute(
        HWND(owner as *mut _),
        &HSTRING::from(file),
        &HSTRING::new(),
        &HSTRING::from(file.parent().unwrap_or(file)),
        true,
    )
}

/// Types whose "runas" Windows itself defines. For any other type the verb is
/// not asked for: a common change of the registry makes it take the ownership
/// of the file, for files of every type.
const ELEVATED: [&str; 5] = ["exe", "bat", "cmd", "msc", "cpl"];

/// What a start of this file with administrator rights would run. None for a
/// file that cannot be started so. A shortcut stands for its program.
fn elevated(path: &std::path::Path) -> Option<Source> {
    let mut found = Source {
        file: path.to_owned(),
        arguments: String::new(),
    };
    if named(path.extension(), "lnk") {
        let _sta = Apartment::enter().ok()?;
        let item = unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None) };
        found = Source::read(&item.ok()?)?;
        found.arguments = run::expanded(&found.arguments).ok()?;
    }
    let extension = found.file.extension()?.to_str()?;
    // Windows has no such command for these, but their installer takes a path.
    if extension.eq_ignore_ascii_case("msi") {
        return Some(Source {
            arguments: format!("/i \"{}\" {}", found.file.display(), found.arguments),
            file: system_file("msiexec.exe")?,
        });
    }
    let known = ELEVATED.iter().any(|e| extension.eq_ignore_ascii_case(e));
    known.then_some(found)
}

pub fn can_elevate(path: &std::path::Path) -> bool {
    elevated(path).is_some()
}

/// The user can say no to the question of Windows. That is no failure.
pub fn elevate_listed(owner: usize, target: &super::super::local::Listed) -> std::io::Result<()> {
    match target.handoff(|path| open_elevated(owner, path))? {
        Err(error) if run::refused(&error) => Ok(()),
        result => result.map_err(Into::into),
    }
}

pub fn elevate_item(owner: usize, item: &crate::start::paths::Item) -> FileOpen {
    association::dispatch(item, |path| open_elevated(owner, path))
}

fn open_elevated(owner: usize, path: &std::path::Path) -> Result<()> {
    if only_noted(path) {
        return Ok(());
    }
    let _sta = Apartment::enter()?;
    let source = elevated(path).ok_or_else(|| Error::from(ERROR_FILE_NOT_FOUND))?;
    run::execute(
        HWND(owner as *mut _),
        &HSTRING::from(source.file.as_path()),
        &HSTRING::from(source.arguments),
        &HSTRING::from(source.file.parent().unwrap_or(path)),
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_programs_and_installers_start_with_more_rights() {
        let source =
            |name: &str| elevated(std::path::Path::new(r"C:\Мої файли").join(name).as_path());
        for name in ["a.exe", "a.EXE", "a b.bat", "a.cmd"] {
            let found = source(name).unwrap();
            assert!(found.file.ends_with(name) && found.arguments.is_empty());
        }
        let package = source("a b.msi").unwrap();
        assert!(package.file.ends_with("msiexec.exe"));
        assert_eq!(package.arguments.trim(), r#"/i "C:\Мої файли\a b.msi""#);
        for name in [
            "a.txt",
            "a.png",
            "a.com",
            "a.ps1",
            "a.nw-unknown-type",
            "exe",
            "missing.lnk",
        ] {
            assert!(source(name).is_none(), "{name}");
        }
    }

    #[test]
    fn a_shortcut_starts_its_program_with_its_options() -> Result<()> {
        use windows::{Win32::System::Com::*, core::Interface};
        let _sta = Apartment::enter()?;
        let place = std::env::temp_dir().join(format!("nw-link-{}.lnk", std::process::id()));
        for (target, file) in [
            (r"C:\Windows\notepad.exe", Some("notepad.exe")),
            (r"C:\Windows\win.ini", None),
            (r"C:\Windows", None),
        ] {
            unsafe {
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                link.SetPath(&HSTRING::from(target))?;
                link.SetArguments(&HSTRING::from("/a \"b c\""))?;
                let store: IPersistFile = link.cast()?;
                store.Save(&HSTRING::from(place.as_path()), true)?;
            }
            let found = elevated(&place);
            assert_eq!(found.is_some(), file.is_some(), "{target}");
            if let (Some(found), Some(file)) = (found, file) {
                assert!(found.file.ends_with(file));
                assert_eq!(found.arguments, "/a \"b c\"");
            }
        }
        std::fs::remove_file(place)?;
        Ok(())
    }

    /// Only reads. Names of programs are private, so it prints numbers.
    #[test]
    #[ignore = "reads the installed programs"]
    fn live_programs_have_a_file_behind_their_entry() {
        let apps = scan().unwrap().apps;
        let (mut files, mut elevate, mut arguments, mut missing) = (0, 0, 0, 0);
        let mut slowest = std::time::Duration::ZERO;
        for app in &apps {
            let start = std::time::Instant::now();
            let found = source(app);
            slowest = slowest.max(start.elapsed());
            let Some(found) = found else { continue };
            assert!(!app.id.contains('!'));
            files += 1;
            elevate += usize::from(found.can_elevate());
            arguments += usize::from(!found.arguments.is_empty());
            missing += usize::from(!found.file.exists());
        }
        println!(
            "{} programs, {files} files, {elevate} can elevate",
            apps.len()
        );
        println!("{arguments} with arguments, {missing} missing, slowest {slowest:?}");
        assert!(elevate > 0);
    }
}
