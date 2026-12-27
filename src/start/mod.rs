//! Behavior shared by keyboard, pointer and accessibility actions.
pub mod appearance;
pub mod calculation;
#[cfg(windows)]
pub mod cities;
pub mod colors;
pub mod commands;
#[cfg(windows)]
pub mod dates;
pub mod groups;
pub mod history;
pub mod menu;
#[cfg(windows)]
pub mod names;
#[cfg(windows)]
pub mod often;
#[cfg(windows)]
pub mod paths;
#[cfg(windows)]
pub mod reminders;
pub mod reorder;
#[cfg(windows)]
pub mod scope;
pub mod search;
pub mod settings;
pub mod timer;
pub mod web;

use commands::Command;
use settings::Language;

/// The only IDs that do not come from Windows. A path follows the first one,
/// a page or a tool of Windows the second one.
const FOLDER: &str = "new_win.folder:";
const COMMAND: &str = "new_win.command:";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct App {
    /// Opaque, case-preserving ID supplied by Windows. Never interpreted as a command.
    pub id: String,
    pub name: String,
}

impl App {
    /// A pin that opens a folder in Files. None for a network address, which
    /// would be asked for before the user opens it.
    pub fn for_folder(path: &std::path::Path) -> Option<Self> {
        let text = path.to_str()?;
        let name = path
            .file_name()
            .map_or(text.into(), |n| n.to_string_lossy());
        let app = Self {
            id: format!("{FOLDER}{text}"),
            name: name.into_owned(),
        };
        (app.valid() && app.folder().is_some()).then_some(app)
    }

    pub fn folder(&self) -> Option<&std::path::Path> {
        let path = self.id.strip_prefix(FOLDER)?;
        matches!(path.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic())
            .then_some(path.as_ref())
    }

    /// A pin of a page or a tool of Windows. None for what Start has to ask
    /// about or to do itself, and for what is only run by its full name.
    pub fn for_command(command: Command) -> Option<Self> {
        let app = Self {
            id: format!("{COMMAND}{command:?}"),
            name: command.name(Language::English).into(),
        };
        let opens = command.settings_uri().is_some()
            || matches!(
                command,
                Command::Processes
                    | Command::Files
                    | Command::Devices
                    | Command::Credentials
                    | Command::SystemInformation
            );
        (opens && app.command().is_some()).then_some(app)
    }

    pub fn command(&self) -> Option<Command> {
        Command::known(self.id.strip_prefix(COMMAND)?)
    }

    /// Programs and folders are called what they are, a command has a name in
    /// both languages.
    pub fn label(&self, lang: Language) -> &str {
        self.command().map_or(&self.name, |cmd| cmd.name(lang))
    }

    pub fn valid(&self) -> bool {
        [(&self.id, 32768), (&self.name, 4096)]
            .into_iter()
            .all(|(s, limit)| {
                !s.trim().is_empty() && s.len() <= limit && !s.chars().any(char::is_control)
            })
    }
}

#[cfg(test)]
#[test]
fn only_a_folder_of_this_computer_becomes_a_pin() {
    use std::path::Path;
    for (path, name) in [(r"C:\Users\Demo\My files", "My files"), (r"D:\", r"D:\")] {
        let app = App::for_folder(Path::new(path)).unwrap();
        assert_eq!((app.folder(), &*app.name), (Some(Path::new(path)), name));
        assert!(search::Index::default().available(&app));
    }
    for path in [r"\\server\share", "folder", r"C:folder", "", "C:\\a\tb"] {
        assert!(App::for_folder(Path::new(path)).is_none(), "{path}");
    }
    let program = App {
        id: r"C:\Tools\test.exe".into(),
        name: "Test".into(),
    };
    assert!(program.folder().is_none() && !search::Index::default().available(&program));
}

#[cfg(test)]
#[test]
fn a_page_of_windows_becomes_a_pin_but_no_question_does() {
    for command in [
        Command::Display,
        Command::Processes,
        Command::Files,
        Command::Devices,
        Command::Credentials,
        Command::SystemInformation,
    ] {
        let app = App::for_command(command).unwrap();
        assert!(app.valid() && app.folder().is_none());
        assert_eq!(app.command(), Some(command));
        assert!(search::Index::default().available(&app));
    }
    let app = App::for_command(Command::Display).unwrap();
    assert_eq!(app.id, "new_win.command:Display");
    assert_eq!(app.label(Language::English), "Display");
    assert_eq!(app.label(Language::Ukrainian), "Дисплей");
    for command in [Command::ShutDown, Command::Restart, Command::Winver] {
        assert!(App::for_command(command).is_none());
    }
    // From a newer new_win.
    let unknown = App {
        id: "new_win.command:Weather".into(),
        name: "Weather".into(),
    };
    assert_eq!(unknown.label(Language::Ukrainian), "Weather");
    assert!(!search::Index::default().available(&unknown));
}
