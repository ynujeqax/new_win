//! Portable, versioned settings only. No profile directory, DPAPI file, log,
//! cached catalog or tokens are copied. Imported app IDs remain opaque, except
//! that none can be a path to a server.
use super::*;
use crate::{
    native::{
        shell::on_a_drive,
        tasks::{
            AppKey,
            pins::{self, Pins},
        },
    },
    storage::{PrivateStore, Saved, Shared},
};

const HEADER: &str = "new_win.preferences\t1\n";
/// The programs of the taskbar come first, then the same text as in version 1.
const WITH_TASKBAR: &str = "new_win.preferences\t2\n";
const LIMIT: u64 = MAX_BYTES + Pins::FILE.limit + HEADER.len() as u64;

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Config {
    pub settings: Settings,
    /// Programs pinned to the taskbar. Files of version 1 say nothing of them.
    pub taskbar: Option<Pins>,
}

impl Config {
    fn encode(&self) -> io::Result<String> {
        let settings = encode(&self.settings)?;
        Ok(match &self.taskbar {
            Some(pins) => format!("{WITH_TASKBAR}{}{settings}", (Pins::FILE.encode)(pins)),
            None => format!("{HEADER}{settings}"),
        })
    }

    fn decode(bytes: &[u8]) -> io::Result<Self> {
        if let Some(body) = bytes.strip_prefix(HEADER.as_bytes()) {
            return Ok(Self {
                settings: decode(body)?,
                taskbar: None,
            });
        }
        if let Some(body) = bytes.strip_prefix(WITH_TASKBAR.as_bytes()) {
            // No line of the taskbar list starts like this.
            const START: &[u8] = b"\nnew_win.start\t";
            let end = body.windows(START.len()).position(|part| part == START);
            let (pins, settings) = body.split_at(end.ok_or(ErrorKind::InvalidData)? + 1);
            return Ok(Self {
                settings: decode(settings)?,
                taskbar: Some((Pins::FILE.decode)(pins)?),
            });
        }
        let kind = if bytes.starts_with(b"new_win.preferences\t") {
            ErrorKind::Unsupported
        } else {
            ErrorKind::InvalidData
        };
        Err(kind.into())
    }
}

/// What an import has replaced. Private like the list of the taskbar itself.
impl Saved for Config {
    const FILE: PrivateStore<Self> = PrivateStore {
        name: "replaced.v1",
        lock: "replaced.lock",
        limit: LIMIT,
        // An empty text is refused before anything is written.
        encode: |config| config.encode().unwrap_or_default(),
        decode: Config::decode,
    };
}

#[derive(Debug)]
struct DuplicateGroupName;

impl std::fmt::Display for DuplicateGroupName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("duplicate Start group name")
    }
}

impl std::error::Error for DuplicateGroupName {}

pub fn is_duplicate_group_name(error: &io::Error) -> bool {
    error.kind() == ErrorKind::InvalidData
        && error
            .get_ref()
            .is_some_and(|cause| cause.is::<DuplicateGroupName>())
}

// Keep old local profiles and backups editable. Only portable files require
// unique group names. App labels can repeat, including after ungrouping.
fn check_group_names(settings: &Settings) -> io::Result<()> {
    let mut names = HashSet::new();
    for group in settings.pins.iter().filter_map(Pin::group) {
        if !names.insert(group.name.to_lowercase()) {
            return Err(io::Error::new(ErrorKind::InvalidData, DuplicateGroupName));
        }
    }
    Ok(())
}

fn valid_location(path: &Path) -> bool {
    path.is_absolute()
        && path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("newwin"))
        && path
            .file_name()
            .is_some_and(|name| !name.as_encoded_bytes().contains(&b':'))
}

pub fn export(path: &Path, config: &Config) -> io::Result<()> {
    if !valid_location(path) {
        return Err(ErrorKind::InvalidInput.into());
    }
    let contents = config.encode()?;
    check_group_names(&config.settings)?;
    replace(path, contents.as_bytes())
}

pub fn import(path: &Path) -> io::Result<Config> {
    if !valid_location(path) {
        return Err(ErrorKind::InvalidInput.into());
    }
    let file = File::open(path)?;
    let info = file.metadata()?;
    if !info.is_file() || info.len() > LIMIT {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut config = Config::decode(&bytes)?;
    check_group_names(&config.settings)?;
    if let Some(pins) = &mut config.taskbar {
        pins.0.retain(|pin| {
            let app = match &pin.app {
                AppKey::App(app) => app,
                _ => "",
            };
            pin.image().is_none_or(on_a_drive) && [&*pin.id, app].into_iter().all(local)
        });
    }
    config.settings.pins.retain_mut(|pin| match pin {
        Pin::App(app) => local(&app.id),
        Pin::Group(group) => {
            let empty = group.members.is_empty();
            group.members.retain(|app| local(&app.id));
            empty || !group.members.is_empty()
        }
    });
    Ok(config)
}

/// Icons are read at once. A file from elsewhere must not make this PC sign in
/// to a server, so an ID that is a path has to begin with a drive.
fn local(id: &str) -> bool {
    let path = Path::new(id.trim_start());
    matches!(
        path.components().next(),
        None | Some(std::path::Component::Normal(_))
    ) || on_a_drive(path)
}

impl Store {
    /// Everything that is saved now.
    pub fn config(&self) -> io::Result<Config> {
        Ok(Config {
            settings: self.load()?.settings,
            taskbar: Some(self.taskbar().load()?),
        })
    }

    fn taskbar(&self) -> pins::Store {
        Shared::new(self.0.clone())
    }

    pub(super) fn previous(&self) -> io::Result<Settings> {
        read(&self.0.join(BACKUP))
    }

    /// The configuration before the last change of the settings. The programs
    /// of the taskbar belong to it only when an import has replaced them.
    pub fn replaced(&self) -> io::Result<Config> {
        let settings = self.previous()?;
        // shortcut: later settings equal to the replaced ones bring that list
        // back too. The question before a change names the number of programs.
        let kept = Shared::<Config>::new(self.0.clone()).load().ok();
        let taskbar = kept
            .filter(|kept| kept.settings == settings)
            .and_then(|kept| kept.taskbar);
        Ok(Config { settings, taskbar })
    }

    /// Replaces both files or none.
    pub fn apply(&self, previous: &Snapshot, next: &Config) -> io::Result<Snapshot> {
        let bar = self.taskbar();
        let old = match &next.taskbar {
            Some(_) => Some(bar.load()?),
            None => None,
        };
        Shared::new(self.0.clone()).clear(Config {
            settings: previous.settings.clone(),
            taskbar: old.clone(),
        })?;
        if let Some(pins) = &next.taskbar {
            bar.save(pins)?;
        }
        let saved = self.save(previous, &next.settings);
        if let (Err(_), Some(old)) = (&saved, &old) {
            let _ = bar.save(old);
        }
        saved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };
    // Most cases here are about the settings alone, as in version 1.
    fn export(path: &Path, settings: &Settings) -> io::Result<()> {
        let config = Config {
            settings: settings.clone(),
            taskbar: None,
        };
        super::export(path, &config)
    }
    fn import(path: &Path) -> io::Result<Settings> {
        super::import(path).map(|config| config.settings)
    }

    #[test]
    fn the_taskbar_moves_with_the_settings_and_comes_back() -> io::Result<()> {
        use crate::native::tasks::pins::Pin as Program;
        let program = |file: &str| Program {
            app: AppKey::Image(file.into()),
            id: String::new(),
            name: "new_win.start".into(),
        };
        let dir = temp();
        let store = Store(dir.join("profile"));
        let path = dir.join("copy.newwin");
        let before = store.config()?;
        assert_eq!(before.taskbar, Some(Pins::default()));

        let local = program(r"C:\Tools\test.exe");
        let settings = transfer_settings("Work", "Home");
        let mut mixed = settings.clone();
        for id in [
            r"\\server\share\a.exe",
            "//server/share/b.exe",
            r"\\?\UNC\server\share\c.exe",
            r"\\.\UNC\server\share\d.exe",
        ] {
            let app = App {
                id: id.into(),
                name: "Remote".into(),
            };
            // One of them stands beside a program that stays.
            match &mut mixed.pins[0] {
                Pin::Group(group) if group.members.len() == 1 => group.members.push(app),
                _ => mixed.pins.push(Pin::App(app)),
            }
        }
        mixed.pins.push(Pin::Group(Group {
            id: 40,
            name: "Remote".into(),
            members: vec![App {
                id: r"\\server\share\e.exe".into(),
                name: "Remote".into(),
            }],
        }));
        let entry = |id: &str| Program {
            id: id.into(),
            ..local.clone()
        };
        let known = [
            r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\test.exe",
            r"C:\Tools\test.exe",
            "Demo.App_abc!App",
        ]
        .map(|id| Program {
            app: AppKey::App(id.into()),
            ..entry(id)
        });
        let remote = Program {
            app: AppKey::App(r"\\server\share\test.exe".into()),
            ..local.clone()
        };
        let mut programs = vec![
            local.clone(),
            program(r"\\server\share\test.exe"),
            Program {
                app: AppKey::Image(r"C:\Tools\other.exe".into()),
                ..entry(r"\\?\UNC\server\share\test.exe")
            },
            remote,
        ];
        programs.extend(known.clone());
        let next = Config {
            settings: mixed,
            taskbar: Some(Pins(programs)),
        };
        super::export(&path, &next)?;
        let read = super::import(&path)?;
        assert_eq!(read.settings, settings, "no network path");
        let kept = [vec![local], known.to_vec()].concat();
        assert_eq!(read.taskbar, Some(Pins(kept)), "no network path");

        // Another window has changed the settings, so the bar stays as it was.
        let first = store.load()?;
        let mut stale = first.clone();
        stale.settings.language = Language::Ukrainian;
        assert!(store.apply(&stale, &read).is_err());
        assert_eq!(store.config()?, before);

        let applied = store.apply(&first, &read)?;
        assert_eq!(store.config()?, read);
        assert_eq!(store.replaced()?, before);
        let applied = store.apply(&applied, &store.replaced()?)?;
        assert_eq!(store.config()?, before);
        assert_eq!(store.replaced()?, read);

        // After an ordinary save the way back does not touch the bar.
        let mut last = applied.settings.clone();
        last.language = Language::Ukrainian;
        let applied = store.save(&applied, &last)?;
        last.appearance.large = true;
        store.save(&applied, &last)?;
        assert_eq!(store.replaced()?.taskbar, None);

        let text = fs::read_to_string(&path)?;
        fs::write(&path, text.replace("image\t", "run\t"))?;
        assert_eq!(
            super::import(&path).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        fs::remove_dir_all(dir)
    }

    fn temp() -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let folder =
            std::env::temp_dir().join(format!("new_win-settings-{}-{nonce}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        folder
    }

    #[test]
    fn panel_cannot_replace_an_unknown_schema_even_if_the_body_looks_corrupt() -> io::Result<()> {
        let dir = temp();
        let store = Store(dir.clone());
        let original = Settings::default();
        let panel = crate::taskbar::Options {
            height: 56,
            ..original.taskbar
        };
        let known = encode(&original)?;
        for future in [
            b"new_win.start\t5\ten\t0".as_slice(),
            b"new_win.start\t6\t\xff\n",
            b"new_win.start\t123\ten\t0\n",
        ] {
            for name in [CURRENT, BACKUP] {
                fs::write(dir.join(CURRENT), &known)?;
                fs::write(dir.join(BACKUP), &known)?;
                fs::write(dir.join(name), future)?;
                let error = store.save_taskbar(original.taskbar, panel).unwrap_err();
                assert_eq!(error.kind(), ErrorKind::Unsupported, "{name}");
                for path in [CURRENT, BACKUP] {
                    let expected = if path == name {
                        future
                    } else {
                        known.as_bytes()
                    };
                    assert_eq!(fs::read(dir.join(path))?, expected, "{path}");
                }
            }
        }
        for file in [CURRENT, BACKUP, "start.lock"] {
            fs::remove_file(dir.join(file))?;
        }
        fs::remove_dir(dir)
    }

    #[test]
    fn transfer_moves_only_configuration_and_keeps_a_recoverable_previous_version() -> io::Result<()>
    {
        let dir = temp();
        let path = dir.join("мій профіль.newwin");
        let dir2 = dir.join("other");
        let store = Store(dir2.clone());
        let item = App {
            id: "test-id".into(),
            name: "Перша програма".into(),
        };
        let settings = Settings {
            language: Language::Ukrainian,
            taskbar: crate::taskbar::Options {
                height: 56,
                icon: 32,
                grouping: crate::taskbar::Grouping::WhenFull,
                ..Default::default()
            },
            appearance: Appearance {
                large: true,
                labels: false,
                accent: 2,
                opacity: 77,
                ..Default::default()
            },
            ..Default::default()
        }
        .create_group(&item, "Дім")
        .unwrap()
        .0;
        fs::write(dir.join("search.v1"), "secret search content")?;
        export(&path, &settings)?;
        assert!(!fs::read_to_string(&path)?.contains("secret"));
        let next = import(&path)?;
        assert_eq!(next, settings);
        let before = store.load()?;
        let applied = store.save(&before, &next)?;
        assert_eq!(store.load()?, applied);
        assert_eq!(store.previous()?, before.settings);
        store.save(&applied, &store.previous()?)?;
        assert_eq!(store.load()?.settings, before.settings);
        assert_eq!(
            fs::read_to_string(dir.join("search.v1"))?,
            "secret search content"
        );
        for file in [CURRENT, BACKUP, "start.lock"] {
            fs::remove_file(dir2.join(file))?
        }
        fs::remove_file(dir.join("search.v1"))?;
        fs::remove_file(path)?;
        fs::remove_dir(dir2)?;
        fs::remove_dir(dir)
    }

    #[test]
    fn migration_from_start_v3_and_interleaved_saves_keep_unrelated_choices() -> io::Result<()> {
        let folder = temp();
        let old = "new_win.start\t3\tuk\t1\nV\t48\t1\t1\t3\t70\nG\t42\t1\tWork\nA\tapp\tПерша\n";
        fs::write(folder.join("start.v3"), old)?;
        let store = Store(folder.clone());
        let original = store.load()?;
        assert_eq!(original.settings.taskbar, Default::default());
        let mut with_pin = original.settings.toggled(&App {
            id: "new".into(),
            name: "Друга".into(),
        });
        store.save(&original, &with_pin)?;
        let initial = original.settings.taskbar;
        with_pin.taskbar.height = 56;
        let saved = store.save_taskbar(initial, with_pin.taskbar)?;
        assert_eq!(saved.settings, with_pin);
        assert_eq!(store.load()?, saved);
        assert_eq!(
            store.save_taskbar(initial, initial).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        assert_eq!(fs::read_to_string(folder.join("start.v3"))?, old);
        assert_eq!(store.load()?.settings, with_pin);
        for file in [CURRENT, BACKUP, "start.lock", "start.v3"] {
            fs::remove_file(folder.join(file))?;
        }
        fs::remove_dir(folder)
    }

    const GROUP_COLLISIONS: [(&str, &str); 3] =
        [("Work", "work"), ("ПРОЄКТ", "проєкт"), ("Work", "Work")];

    fn transfer_settings(first: &str, second: &str) -> Settings {
        let app = |id: &str| App {
            id: id.into(),
            name: first.into(),
        };
        let group = |id, name: &str, member: &str| {
            Pin::Group(Group {
                id,
                name: name.into(),
                members: vec![app(member)],
            })
        };
        Settings {
            language: Language::Ukrainian,
            pins: vec![
                group(7, first, "one"),
                Pin::App(app("two")),
                Pin::App(app("three")),
                group(19, second, "four"),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn legacy_import_succeeds_after_renaming_only_the_duplicate_group() -> io::Result<()> {
        for (first, duplicate) in GROUP_COLLISIONS {
            let folder = temp();
            let path = folder.join("legacy.newwin");
            // Version 2 predates appearance and taskbar settings. Keep the wire format
            // independent of today's exporter, including the two same-named app pins.
            let legacy = |second: &str| {
                format!(
                    "new_win.preferences\t1\nnew_win.start\t2\tuk\t4\n\
                     G\t7\t1\t{first}\nA\tone\t{first}\n\
                     A\ttwo\t{first}\nA\tthree\t{first}\n\
                     G\t19\t1\t{second}\nA\tfour\t{first}\n"
                )
            };
            let original = legacy(duplicate);
            fs::write(&path, &original)?;
            let rejected = import(&path);
            let untouched = fs::read(&path)?;
            fs::write(&path, legacy("Home"))?;
            let repaired = import(&path);
            fs::remove_file(path)?;
            fs::remove_dir(folder)?;

            let error = rejected.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidData);
            assert!(is_duplicate_group_name(&error));
            assert_eq!(untouched, original.as_bytes());
            assert_eq!(repaired?, transfer_settings(first, "Home"));
        }
        Ok(())
    }

    #[test]
    fn duplicate_group_names_cannot_replace_an_existing_export() -> io::Result<()> {
        for (first, duplicate) in GROUP_COLLISIONS {
            let folder = temp();
            let path = folder.join("existing.newwin");
            let valid = transfer_settings(first, "Home");
            export(&path, &valid)?;
            let before = fs::read(&path)?;
            let rejected = export(&path, &transfer_settings(first, duplicate));
            let after = fs::read(&path)?;
            let restored = import(&path);
            fs::remove_file(path)?;
            fs::remove_dir(folder)?;

            let error = rejected.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidData);
            assert!(is_duplicate_group_name(&error));
            assert_eq!(after, before);
            assert_eq!(restored?, valid);
        }
        Ok(())
    }

    #[test]
    fn corrupt_future_oversize_and_other_formats_cannot_be_applied() -> io::Result<()> {
        let dir = temp();
        let path = dir.join("transfer.newwin");
        for data in [
            "",
            "new_win.preferences\t88\n",
            "new_win.preferences\t1\nnew_win.start\t3\ten\t0\nV\t32\t1\t1\t0\t255\n",
            "new_win.preferences\t1\nnew_win.start\t3\ten\t0\nV\t32\t1\t1\t0\t64\nrun\tcmd\n",
        ] {
            fs::write(&path, data)?;
            assert!(!is_duplicate_group_name(&import(&path).unwrap_err()));
        }
        File::create(&path)?.set_len(LIMIT + 1)?;
        assert_eq!(import(&path).unwrap_err().kind(), ErrorKind::InvalidData);
        assert!(export(&dir.join("demo.exe"), &Settings::default()).is_err());
        assert!(!valid_location(Path::new(r"C:\test:other.newwin")));
        assert!(!valid_location(Path::new("relative.newwin")));
        fs::remove_file(path)?;
        fs::remove_dir(dir)
    }

    #[test]
    fn an_open_start_menu_retains_newer_taskbar_options_but_import_stays_strict() -> io::Result<()>
    {
        let root = temp();
        let store = Store(root.clone());
        let before = store.load()?;
        let panel = crate::taskbar::Options {
            height: 56,
            ..Default::default()
        };
        let panel_only = store.save_taskbar(before.settings.taskbar, panel)?;
        let changed = Settings {
            language: Language::Ukrainian,
            ..before.settings.clone()
        };
        assert_eq!(
            store.save(&before, &changed).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        let merged = store.save_start(&before, &changed)?;
        assert_eq!(merged.settings.taskbar, panel);
        assert_eq!(merged.settings.language, Language::Ukrainian);
        assert_eq!(store.previous()?, panel_only.settings);
        assert_eq!(
            store.save_start(&before, &changed).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        assert_eq!(store.load()?, merged);
        for file in [CURRENT, BACKUP, "start.lock"] {
            fs::remove_file(root.join(file))?
        }
        fs::remove_dir(root)
    }
}
