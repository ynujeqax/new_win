//! Only explicit choices are persisted. There is no query or launch log.
mod panel;
#[cfg(windows)]
pub mod transfer;
use super::{
    App,
    appearance::Appearance,
    groups::{Group, Pin, valid_name},
    web::Engine,
};
use crate::storage::{acquire, replace};
use std::{
    collections::HashSet,
    fs::File,
    io::{self, ErrorKind, Read},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Language {
    #[default]
    English,
    Ukrainian,
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Settings {
    pub language: Language,
    pub appearance: Appearance,
    pub taskbar: crate::taskbar::Options,
    pub pins: Vec<Pin>,
    /// Where the last search in the internet went.
    pub web: Option<Engine>,
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub settings: Settings,
    pub recovered: bool,
    /// Neither the settings nor their backup could be read.
    pub damaged: bool,
}

const CURRENT: &str = "preferences.v4";
const BACKUP: &str = "preferences.v4.bak";
const MAX_BYTES: u64 = 8 * 1024 * 1024;

fn validate(data: &Settings) -> io::Result<()> {
    if !data.appearance.valid() || !data.taskbar.valid() {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut seen = HashSet::new();
    let mut groups = HashSet::new();
    for pin in &data.pins {
        if let Pin::Group(g) = pin
            && (g.id == 0 || !groups.insert(g.id) || !valid_name(&g.name) || g.members.is_empty())
        {
            return Err(ErrorKind::InvalidData.into());
        }
        if !pin
            .members()
            .iter()
            .all(|app| app.valid() && seen.insert(&app.id))
        {
            return Err(ErrorKind::InvalidData.into());
        }
    }
    Ok(())
}

// The format has no escaping: control characters (including tabs and CR/LF)
// are rejected in every field. The count and final LF catch partial writes.
fn encode(data: &Settings) -> io::Result<String> {
    validate(data)?;
    let lang = match data.language {
        Language::English => "en",
        Language::Ukrainian => "uk",
    };
    let a = data.appearance;
    // Written only when changed, so that an earlier version still reads the file.
    let extra = match (a.glass, data.web) {
        (true, None) => String::new(),
        (glass, None) => format!("\t{}", u8::from(glass)),
        (glass, Some(web)) => format!("\t{}\t{}", u8::from(glass), web.name()),
    };
    let mut body = format!(
        "new_win.start\t4\t{lang}\t{}\nV\t{}\t{}\t{}\t{}\t{}{extra}\n",
        data.pins.len(),
        a.icon(),
        u8::from(a.compact),
        u8::from(a.labels),
        a.accent,
        a.opacity
    );
    body.push_str(&panel::encode(data.taskbar));
    for pin in &data.pins {
        if let Pin::Group(g) = pin {
            body.push_str(&format!("G\t{}\t{}\t{}\n", g.id, g.members.len(), g.name));
        }
        for app in pin.members() {
            body.push_str("A\t");
            body.push_str(&app.id);
            body.push('\t');
            body.push_str(&app.name);
            body.push('\n');
            if body.len() as u64 > MAX_BYTES {
                return Err(ErrorKind::InvalidData.into());
            }
        }
    }
    Ok(body)
}

fn flag(value: Option<&str>) -> io::Result<bool> {
    match value {
        Some("0") => Ok(false),
        Some("1") => Ok(true),
        _ => Err(ErrorKind::InvalidData.into()),
    }
}

// Identify the format before applying our encoding, size or final-LF rules.
// A newer writer may use a different body. Never recover over that file.
fn schema(bytes: &[u8]) -> io::Result<Option<u8>> {
    let Some(body) = bytes.strip_prefix(b"new_win.start\t") else {
        return Ok(None);
    };
    match body.split(|b| matches!(b, b'\t' | b'\n')).next() {
        Some([digit @ b'1'..=b'4']) => Ok(Some(*digit - b'0')),
        Some([]) | None => Ok(None),
        _ => Err(ErrorKind::Unsupported.into()),
    }
}

fn decode(bytes: &[u8]) -> io::Result<Settings> {
    let invalid = ErrorKind::InvalidData;
    let version = schema(bytes)?.ok_or(invalid)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(invalid.into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| invalid)?;
    let mut lines = text.strip_suffix('\n').ok_or(invalid)?.split('\n');
    let mut header = lines.next().ok_or(invalid)?.split('\t').skip(2);
    let language = match header.next() {
        Some("en") => Language::English,
        Some("uk") => Language::Ukrainian,
        _ => return Err(invalid.into()),
    };
    let count = header
        .next()
        .ok_or(invalid)?
        .parse::<usize>()
        .map_err(|_| invalid)?;
    if header.next().is_some() {
        return Err(invalid.into());
    }
    let mut web = None;
    let appearance = if version >= 3 {
        let mut fields = lines.next().ok_or(invalid)?.split('\t');
        if fields.next() != Some("V") {
            return Err(invalid.into());
        }
        let large = match fields.next() {
            Some("32") => false,
            Some("48") => true,
            _ => return Err(invalid.into()),
        };
        let result = Appearance {
            large,
            compact: flag(fields.next())?,
            labels: flag(fields.next())?,
            accent: fields.next().and_then(|v| v.parse().ok()).ok_or(invalid)?,
            opacity: fields.next().and_then(|v| v.parse().ok()).ok_or(invalid)?,
            glass: match fields.next() {
                None => true,
                glass => flag(glass)?,
            },
        };
        if let Some(name) = fields.next() {
            let known = Engine::ALL.into_iter().find(|e| e.name() == name);
            web = Some(known.ok_or(invalid)?);
        }
        if fields.next().is_some() {
            return Err(invalid.into());
        }
        result
    } else {
        Appearance::default()
    };
    let taskbar = if version == 4 {
        panel::decode(lines.next().ok_or(invalid)?)?
    } else {
        Default::default()
    };
    let mut pins = Vec::new();
    // Do not use the untrusted count to allocate.
    let app = |line: &str| -> io::Result<App> {
        let text = if version == 1 {
            line
        } else {
            line.strip_prefix("A\t").ok_or(invalid)?
        };
        let (id, name) = text.split_once('\t').ok_or(invalid)?;
        Ok(App {
            id: id.into(),
            name: name.into(),
        })
    };
    while let Some(line) = lines.next() {
        if version != 1
            && let Some(group) = line.strip_prefix("G\t")
        {
            let mut fields = group.split('\t');
            let id = fields.next().and_then(|n| n.parse().ok()).ok_or(invalid)?;
            let n = fields
                .next()
                .and_then(|n| n.parse::<usize>().ok())
                .ok_or(invalid)?;
            let name = fields.next().ok_or(invalid)?.to_owned();
            if fields.next().is_some() {
                return Err(invalid.into());
            }
            let mut members = Vec::new();
            for _ in 0..n {
                members.push(app(lines.next().ok_or(invalid)?)?);
            }
            pins.push(Pin::Group(Group { id, name, members }));
        } else {
            pins.push(Pin::App(app(line)?));
        }
    }
    let data = Settings {
        language,
        appearance,
        taskbar,
        pins,
        web,
    };
    if data.pins.len() != count {
        return Err(invalid.into());
    }
    validate(&data)?;
    Ok(data)
}

fn read(path: &Path) -> io::Result<Settings> {
    let mut data = Vec::new();
    File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut data)?;
    decode(&data)
}

fn check_backup(path: &Path) -> io::Result<()> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    // The magic, version and separator fit in this prefix for every known schema.
    let mut prefix = Vec::new();
    file.take(32).read_to_end(&mut prefix)?;
    schema(&prefix)?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Store(pub PathBuf);

impl Store {
    pub fn load(&self) -> io::Result<Snapshot> {
        for (current, backup) in [
            (CURRENT, BACKUP),
            ("start.v3", "start.v3.bak"),
            ("start.v2", "start.v2.bak"),
            ("start.v1", "start.v1.bak"),
        ] {
            match self.load_pair(current, backup) {
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) if e.kind() == ErrorKind::InvalidData => {
                    return Ok(Snapshot {
                        recovered: true,
                        damaged: true,
                        ..Snapshot::default()
                    });
                }
                result => return result,
            }
        }
        Ok(Snapshot::default())
    }

    fn load_pair(&self, current: &str, backup: &str) -> io::Result<Snapshot> {
        match read(&self.0.join(current)) {
            Ok(settings) => Ok(Snapshot {
                settings,
                recovered: false,
                damaged: false,
            }),
            Err(e) if matches!(e.kind(), ErrorKind::InvalidData | ErrorKind::NotFound) => {
                let settings = read(&self.0.join(backup)).map_err(|backup_error| {
                    if backup_error.kind() == ErrorKind::NotFound {
                        e
                    } else {
                        backup_error
                    }
                })?;
                Ok(Snapshot {
                    settings,
                    recovered: true,
                    damaged: false,
                })
            }
            Err(e) => Err(e),
        }
    }

    /// Start edits never include a panel change. Preserve a more recent panel
    /// preference without merging changes to pins, language or appearance.
    pub fn save_start(&self, previous: &Snapshot, next: &Settings) -> io::Result<Snapshot> {
        if previous.settings.taskbar != next.taskbar {
            return Err(ErrorKind::InvalidInput.into());
        }
        let lock = acquire(&self.0, "start.lock")?;
        let latest = self.load()?;
        let (before, now) = (&previous.settings, &latest.settings);
        if previous.recovered != latest.recovered
            || before.pins != now.pins
            || before.language != now.language
            || before.appearance != now.appearance
            || before.web != now.web
        {
            return Err(ErrorKind::WouldBlock.into());
        }
        let merged = Settings {
            taskbar: now.taskbar,
            ..next.clone()
        };
        self.write_locked(&lock, &latest, &merged)
    }
    pub fn save(&self, previous: &Snapshot, next: &Settings) -> io::Result<Snapshot> {
        let lock = acquire(&self.0, "start.lock")?;
        if self.load()? != *previous {
            return Err(io::Error::new(
                ErrorKind::WouldBlock,
                "settings changed in another window",
            ));
        }
        self.write_locked(&lock, previous, next)
    }
    fn write_locked(
        &self,
        _lock: &File,
        previous: &Snapshot,
        next: &Settings,
    ) -> io::Result<Snapshot> {
        let new_data = encode(next)?;
        let backup = self.0.join(BACKUP);
        if previous.damaged {
            // Neither copy can be read. Keep both aside before replacing them.
            for name in [CURRENT, BACKUP] {
                match std::fs::copy(self.0.join(name), self.0.join(format!("{name}.damaged"))) {
                    Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
            }
            replace(&backup, encode(&previous.settings)?.as_bytes())?;
        } else if !previous.recovered || !backup.try_exists()? {
            check_backup(&backup)?;
            replace(&backup, encode(&previous.settings)?.as_bytes())?;
        }
        replace(&self.0.join(CURRENT), new_data.as_bytes())?;
        Ok(Snapshot {
            settings: next.clone(),
            recovered: false,
            damaged: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn example() -> App {
        App {
            id: "example!id\\file|name".into(),
            name: "Калькулятор 💻".into(),
        }
    }

    #[test]
    fn rejects_malformed_and_future_versions() {
        for bad in [
            "",
            "new_win.start\t\ten\t0\n",
            "new_win.start\t1\ten\t1\n",
            "new_win.start\t1\tuk\t2\nA\tB\nA\tC\n",
            "new_win.start\t1\ten\t1\nx\tbad\tname\n",
            "new_win.start\t1\ten\t0",
        ] {
            assert_eq!(
                decode(bad.as_bytes()).unwrap_err().kind(),
                ErrorKind::InvalidData
            );
        }
        assert_eq!(
            decode(b"new_win.start\t99\ten\t0\n").unwrap_err().kind(),
            ErrorKind::Unsupported
        );
        let mut data = Settings::default().toggled(&example());
        let Pin::App(bad) = &mut data.pins[0] else {
            unreachable!()
        };
        bad.name.push('\0');
        assert!(encode(&data).is_err());
    }

    #[test]
    fn accepts_existing_v1_and_rejects_malformed_groups() {
        let settings = decode("new_win.start\t1\tuk\t2\none\tРаз\ntwo\tДва\n".as_bytes()).unwrap();
        let (data, id) = settings
            .create_group(&settings.pins[0].members()[0], "Мої програми")
            .unwrap();
        let data = data.add_to(id, settings.pins[1].members()).unwrap();
        let saved = encode(&data).unwrap();
        assert_eq!(decode(saved.as_bytes()).unwrap(), data);
        assert_eq!(data.ungroup(id).unwrap(), settings);
        for bad in [
            "G\t1\t0\tA\n",
            "G\t2\t2\tB\nA\tx\tX\n",
            "G\t1\t1\tB\nG\t2\t1\tC\nA\tx\tX\n",
            "G\t0\t1\tA\nA\tx\tX\n",
            "G\t1\t2\tB\nA\tx\tX\nA\tx\tY\n",
        ] {
            assert!(decode(format!("new_win.start\t2\tuk\t1\n{bad}").as_bytes()).is_err());
        }
    }

    #[test]
    fn appearance_is_atomic_and_older_revisions_keep_their_groups() {
        let mut settings =
            decode(b"new_win.start\t2\ten\t1\nG\t1\t1\tGroup\nA\tid\tApp\n").unwrap();
        assert_eq!(settings.appearance, Appearance::default());
        assert_eq!(settings.group(1).unwrap().members.len(), 1);
        settings.appearance = Appearance {
            large: true,
            compact: false,
            labels: false,
            opacity: 40,
            accent: 5,
            glass: false,
        };
        assert_eq!(
            decode(encode(&settings).unwrap().as_bytes()).unwrap(),
            settings
        );
        for row in [
            "V\t43\t0\t0\t1\t60",
            "V\t32\t2\t0\t0\t64",
            "V\t48\t0\t1\t6\t80",
            "V\t48\t0\t1\t1\t101",
            "V\t48\t0\t1\t1\t80\t2",
            "V\t48\t0\t1\t1\t80\t0\t0",
            "V\t48\t0\t1\t1\t80\tBing",
            "V\t48\t0\t1\t1\t80\t1\tBing\t1",
        ] {
            assert!(decode(format!("new_win.start\t3\ten\t0\n{row}\n").as_bytes()).is_err());
        }
        settings.appearance.opacity = 39;
        assert!(encode(&settings).is_err());
    }

    #[test]
    fn the_last_web_engine_is_kept_and_older_files_have_none() {
        let row = |s: &Settings| encode(s).unwrap().lines().nth(1).unwrap().to_owned();
        let mut settings = Settings::default();
        let plain = row(&settings);
        assert_eq!(plain.split('\t').count(), 6);
        let old = format!("new_win.start\t3\ten\t0\n{plain}\n");
        assert_eq!(decode(old.as_bytes()).unwrap().web, None);
        for engine in Engine::ALL {
            for glass in [true, false] {
                settings.web = Some(engine);
                settings.appearance.glass = glass;
                let saved = encode(&settings).unwrap();
                assert_eq!(decode(saved.as_bytes()).unwrap(), settings);
            }
        }
    }

    #[test]
    fn pin_order_and_identity_round_trip() {
        let first = example();
        let second = App {
            id: "another".into(),
            ..first.clone()
        };
        let mut data = Settings::default().toggled(&first).toggled(&second);
        data.language = Language::Ukrainian;
        assert_eq!(decode(encode(&data).unwrap().as_bytes()).unwrap(), data);
        let changed = data.reordered(&second, -1).unwrap();
        assert_eq!(
            changed.pins,
            [Pin::App(second.clone()), Pin::App(first.clone())]
        );
        assert_eq!(changed.toggled(&second).pins, [Pin::App(first)]);
        assert!(changed.reordered(&second, -1).is_none());
    }

    #[test]
    fn migration_keeps_legacy_and_recovers_latest_group_instead_of_downgrading() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "nw-migrate-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir)?;
        let old = "new_win.start\t1\tuk\t1\nlegacy\tКалькулятор\n";
        fs::write(dir.join("start.v1"), old)?;
        let store = Store(dir.clone());
        let source = store.load()?;
        assert_eq!(source.settings.language, Language::Ukrainian);
        assert!(!dir.join(CURRENT).exists());
        let app = &source.settings.pins[0].members()[0];
        let (group, id) = source.settings.create_group(app, "Робота").unwrap();
        let changed = store.save(&source, &group)?;
        assert_eq!(store.load()?, changed);
        let with_note = group.add_to(id, &[example()]).unwrap();
        store.save(&changed, &with_note)?;
        assert_eq!(Store(dir.clone()).load()?.settings, with_note);
        fs::remove_file(dir.join(CURRENT))?;
        let recovery = store.load()?;
        assert!(recovery.recovered);
        assert_eq!(recovery.settings, group);
        store.save(&recovery, &with_note)?;
        fs::write(dir.join(CURRENT), "bad")?;
        assert_eq!(store.load()?, recovery);
        assert_eq!(fs::read_to_string(dir.join("start.v1"))?, old);
        for file in [CURRENT, BACKUP, "start.v1", "start.lock"] {
            fs::remove_file(dir.join(file))?;
        }
        fs::remove_dir(dir)
    }

    #[test]
    fn legacy_group_collisions_survive_panel_edits_renaming_and_recovery() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("nw-legacy-groups-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let store = Store(dir.clone());
        let current = dir.join(CURRENT);
        let backup = dir.join(BACKUP);
        let profile = |height, second: &str| {
            format!(
                "new_win.start\t4\tuk\t2\nV\t48\t1\t1\t3\t70\n\
                 B\t{height}\t24\talways\tnone\t1\t1\t0\n\
                 G\t77\t1\tWork\nA\tone\tПерша\n\
                 G\t21\t2\t{second}\nA\ttwo\tДруга\nA\tthree\tТретя\n"
            )
        };
        fs::write(&current, profile(48, "work"))?;
        fs::write(&backup, encode(&Settings::default())?)?;
        let original = store.load()?;
        assert!(!original.recovered);
        assert_eq!(original.settings.group(77).unwrap().name, "Work");
        assert_eq!(original.settings.group(21).unwrap().name, "work");

        let mut options = original.settings.taskbar;
        options.height = 56;
        let panel = store.save_taskbar(original.settings.taskbar, options)?;
        assert_eq!(panel.settings.pins, original.settings.pins);
        assert_eq!(store.previous()?, original.settings);

        // A Start window opened before the panel edit must retain both changes.
        let renamed = original.settings.renamed(21, "Home").unwrap();
        store.save_start(&original, &renamed)?;
        let expected = decode(profile(56, "Home").as_bytes())?;
        assert_eq!(store.load()?.settings, expected);
        assert_eq!(store.previous()?, panel.settings);

        let prior = fs::read(&backup)?;
        fs::write(&current, "truncated")?;
        let recovered = store.load()?;
        assert!(recovered.recovered);
        assert_eq!(recovered.settings, panel.settings);
        store.save(&recovered, &recovered.settings)?;
        assert_eq!(store.load()?, panel);
        assert_eq!(fs::read(backup)?, prior);
        fs::remove_dir_all(dir)
    }

    #[test]
    fn restart_backup_corruption_and_stale_writer() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "nw-start-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir)?;
        let store = Store(dir.clone());
        let initial = store.load()?;
        assert_eq!(initial, Snapshot::default());
        assert_eq!(fs::read_dir(&dir)?.count(), 0);
        let pinned = initial.settings.toggled(&example());
        let first = store.save(&initial, &pinned)?;
        assert_eq!(Store(dir.clone()).load()?, first);
        let changed = store.save(&first, &Settings::default())?;
        assert!(store.save(&first, &pinned).is_err());
        assert_eq!(store.load()?, changed);

        fs::write(dir.join(CURRENT), "truncated")?;
        let recovered = store.load()?;
        assert!(recovered.recovered);
        assert_eq!(recovered.settings, pinned);
        store.save(&recovered, &pinned)?;
        assert_eq!(store.load()?, first);
        let future = "new_win.start\t9\ten\t0\n";
        fs::write(dir.join(CURRENT), future)?;
        assert!(store.save(&first, &Settings::default()).is_err());
        assert_eq!(fs::read_to_string(dir.join(CURRENT))?, future);
        fs::write(dir.join(CURRENT), "bad")?;
        fs::write(dir.join(BACKUP), "bad")?;
        // Without a readable copy, start over but never lose the files.
        let damaged = store.load()?;
        assert!(damaged.damaged);
        assert_eq!(damaged.settings, Settings::default());
        store.save(&damaged, &pinned)?;
        assert_eq!(store.load()?.settings, pinned);
        store.save(&store.load()?, &damaged.settings)?;
        assert_eq!(store.previous()?, pinned);
        for name in [CURRENT, BACKUP] {
            assert_eq!(
                fs::read_to_string(dir.join(format!("{name}.damaged")))?,
                "bad"
            );
        }
        fs::remove_dir_all(dir)
    }
}
