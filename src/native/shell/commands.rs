//! Commands that installed programs add to the menus of folders and files.
//! Only plain command lines from the registry are read, so no code of another
//! program runs inside this one. Nothing in the registry is changed.
use crate::native::{run, startup, version};
use std::path::{Path, PathBuf};
use windows::{
    Win32::{
        Foundation::HWND,
        System::Registry::HKEY_CLASSES_ROOT,
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{HSTRING, PCWSTR},
};

/// What a menu belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The folder on show.
    Current,
    /// A chosen folder.
    Folder,
    File,
}

impl Place {
    pub const ALL: [Self; 3] = [Self::Current, Self::Folder, Self::File];

    fn key(self) -> &'static str {
        match self {
            Self::Current => r"Directory\Background\shell",
            Self::Folder => r"Directory\shell",
            Self::File => r"*\shell",
        }
    }
}

/// The key of our own command, which no path can be equal to.
const TERMINAL: &str = "terminal";
/// More than any menu needs.
const MOST: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    /// The program and its name of the command. The title is not enough,
    /// because two programs can use the same one.
    pub key: String,
    /// As the program calls it. Empty for the terminal.
    pub title: String,
    pub program: PathBuf,
    pub app: String,
    /// The arguments in every place.
    lines: [Option<String>; 3],
}

impl Command {
    pub fn is_terminal(&self) -> bool {
        self.key == TERMINAL
    }

    pub fn is_for(&self, place: Place) -> bool {
        self.lines[place as usize].is_some()
    }

    #[doc(hidden)]
    pub fn sample(key: &str, places: &[Place]) -> Self {
        let line = |place| places.contains(&place).then(|| r#""%1""#.to_owned());
        Self {
            key: key.into(),
            title: format!("Open with {key}"),
            program: PathBuf::from(format!(r"C:\missing\{key}.exe")),
            app: key.into(),
            lines: Place::ALL.map(line),
        }
    }

    /// `target` was checked by the caller. Its name reaches the program only
    /// as an argument, there is no command interpreter in between.
    pub fn run(&self, place: Place, target: &Path) -> std::io::Result<()> {
        let refuse = |text: String| Err(std::io::Error::other(text));
        // The link of the terminal can be followed only by the system.
        // Windows names the reason in the language of the user.
        self.program.symlink_metadata()?;
        let line = self.lines[place as usize].as_deref();
        let Some(arguments) = line.and_then(|line| arguments(line, place, target)) else {
            return refuse("The command has no arguments for this item.".into());
        };
        let file = HSTRING::from(self.program.as_path());
        let folder = HSTRING::from(folder(place, target));
        let arguments = HSTRING::from(arguments);
        let mut request = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            hwnd: HWND::default(),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(arguments.as_ptr()),
            lpDirectory: PCWSTR(folder.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let _sta = super::Apartment::enter().map_err(std::io::Error::other)?;
        crate::native::tasks::starting();
        match unsafe { ShellExecuteExW(&mut request) } {
            // A refused elevation is an answer, not a failure.
            Err(error) if !run::refused(&error) => refuse(error.message()),
            _ => Ok(()),
        }
    }
}

fn folder(place: Place, target: &Path) -> &Path {
    match place {
        Place::File => target.parent().unwrap_or(target),
        _ => target,
    }
}

/// Puts the item into the line. None when the line needs anything else.
fn arguments(line: &str, place: Place, target: &Path) -> Option<String> {
    let mut out = String::new();
    let mut rest = line.chars().peekable();
    while let Some(c) = rest.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let path = match rest.next()? {
            '1' | 'l' | 'L' | 'v' | 'V' => target,
            'w' | 'W' => folder(place, target),
            '*' | '2'..='9' => continue,
            '%' => {
                out.push('%');
                continue;
            }
            _ => return None,
        };
        let path = path.to_str()?;
        out.push_str(path);
        // "C:\" would turn the closing quote into a part of the name.
        if path.ends_with('\\') && rest.peek() == Some(&'"') {
            out.push('\\');
        }
    }
    Some(out)
}

/// "Open Git &GUI here" without the mark of its letter.
fn plain(title: &str) -> String {
    let mut out = String::new();
    let mut rest = title.chars();
    while let Some(c) = rest.next() {
        match c {
            '&' => out.extend(rest.next()),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.trim().chars().take(80).collect()
}

/// Any of these asks for something that only Explorer can decide, for a
/// component of the program, or keeps the command out of a usual menu.
const NOT_PLAIN: [&str; 12] = [
    "AppliesTo",
    "CommandStateHandler",
    "Extended",
    "ExtendedSubCommandsKey",
    "HasLUAShield",
    "HideBasedOnVelocityId",
    "LegacyDisable",
    "OnlyInBrowserWindow",
    "ProgrammaticAccessOnly",
    "ShowBasedOnVelocityId",
    "SubCommands",
    "SuppressionPolicy",
];

fn read(place: Place, verb: &str, windows: &Path) -> Option<Command> {
    let path = format!(r"{}\{verb}", place.key());
    let open = |path: &str| startup::open(HKEY_CLASSES_ROOT, path).ok()?;
    let values = |path: &str| startup::values(&open(path)?).ok();
    let about = values(&path)?;
    let has = |name: &str| about.iter().any(|v| v.0.eq_ignore_ascii_case(name));
    if verb.eq_ignore_ascii_case("runas") || NOT_PLAIN.iter().any(|name| has(name)) {
        return None;
    }
    let text = |values: &[(String, _, Vec<u8>)], name: &str| {
        let found = values.iter().find(|v| v.0.eq_ignore_ascii_case(name));
        found
            .map(|v| startup::string(&v.2))
            .filter(|text| !text.is_empty())
    };
    let title = text(&about, "MUIVerb").or_else(|| text(&about, ""))?;
    let title = match title.starts_with('@') {
        true => crate::native::input::loaded(&title)?,
        false => title,
    };
    let command = values(&format!(r"{path}\command"))?;
    if text(&command, "DelegateExecute").is_some() {
        return None;
    }
    let line = run::expanded(&text(&command, "")?).ok()?;
    let (program, line) = run::split(&line, Path::is_file)?;
    let program = PathBuf::from(program);
    let system = |path: &Path| {
        let (path, windows) = (path.to_str(), windows.to_str());
        path.zip(windows).is_none_or(|(path, windows)| {
            path.to_lowercase()
                .starts_with(&format!(r"{}\", windows.to_lowercase()))
        })
    };
    // Commands of Windows itself are not of an installed program.
    if !program.is_absolute() || !program.is_file() || system(&program) {
        return None;
    }
    arguments(line, place, Path::new(r"C:\a"))?;
    let title = plain(&title);
    let key = format!("{}|{verb}", program.display()).to_lowercase();
    if title.is_empty() || key.contains(char::is_control) {
        return None;
    }
    let mut lines = [const { None }; 3];
    lines[place as usize] = Some(line.to_owned());
    Some(Command {
        key,
        title,
        app: String::new(),
        program,
        lines,
    })
}

fn terminal() -> Option<Command> {
    let link = super::terminal();
    // The folder is not an argument: the terminal cuts it at a semicolon.
    let (line, app) = match link {
        Some(_) => ("-d .", "Windows Terminal"),
        None => ("", "Windows PowerShell"),
    };
    let powershell = || super::system_file(r"WindowsPowerShell\v1.0\powershell.exe");
    Some(Command {
        key: TERMINAL.into(),
        title: String::new(),
        program: link.or_else(powershell)?,
        app: app.into(),
        lines: [Some(line.into()), Some(line.into()), None],
    })
}

/// Reads the registry and the files of programs. Run on a worker.
pub fn list() -> Vec<Command> {
    let mut all: Vec<Command> = terminal().into_iter().collect();
    let Ok(windows) = run::expanded("%SystemRoot%") else {
        return all;
    };
    for place in Place::ALL {
        let key = startup::open(HKEY_CLASSES_ROOT, place.key()).ok().flatten();
        let verbs = key.map(|key| startup::keys(&key)).unwrap_or_default();
        for verb in verbs.iter().take(MOST) {
            let Some(mut found) = read(place, verb, Path::new(&windows)) else {
                continue;
            };
            let n = place as usize;
            if let Some(known) = all.iter_mut().find(|c| c.key == found.key) {
                known.lines[n] = found.lines[n].take();
                continue;
            }
            let stem = || found.program.file_stem().map(|s| s.to_string_lossy());
            found.app = version::program_name(&found.program)
                .or_else(|| stem().map(|s| s.into_owned()))
                .unwrap_or_default();
            all.push(found);
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_item_stays_one_argument() {
        let put = |line, place, target| arguments(line, place, Path::new(target));
        let folder = r"D:\Мої файли\a & b;c %1";
        assert_eq!(
            put(r#""--cd=%v.""#, Place::Current, folder).unwrap(),
            format!(r#""--cd={folder}.""#)
        );
        assert_eq!(
            put(r#""%1" /w "%W""#, Place::File, r"C:\x\y.txt").unwrap(),
            r#""C:\x\y.txt" /w "C:\x""#
        );
        // The quote after the root of a drive still closes the argument.
        let root = put(r#""%V" -n"#, Place::Current, r"C:\");
        assert_eq!(root.unwrap(), r#""C:\\" -n"#);
        assert_eq!(put("%V.", Place::Current, r"C:\").unwrap(), r"C:\.");
        assert_eq!(put("100%% %*", Place::File, "C:\\a").unwrap(), "100% ");
        for line in ["%s", "%i", "%"] {
            assert_eq!(put(line, Place::File, r"C:\a"), None, "{line}");
        }
    }

    #[test]
    fn a_program_that_is_gone_is_only_reported() {
        let folder = std::env::temp_dir();
        let gone = Command::sample("nobody", &[Place::File]);
        let error = gone.run(Place::File, &folder.join("a.txt")).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn titles_lose_the_marks_of_letters() {
        assert_eq!(plain("Open Git Ba&sh here"), "Open Git Bash here");
        assert_eq!(plain(" Find && replace\u{7}\n "), "Find & replace");
        assert_eq!(plain("&"), "");
    }

    #[test]
    fn listed_commands_are_of_existing_programs_outside_windows() {
        let all = list();
        for (n, command) in all.iter().enumerate() {
            assert!(all[..n].iter().all(|c| c.key != command.key));
            assert!(Place::ALL.iter().any(|&p| command.is_for(p)));
            assert!(!command.app.is_empty());
            assert!(command.is_terminal() || command.program.is_file());
        }
        assert!(all.iter().any(Command::is_terminal));
    }
}
