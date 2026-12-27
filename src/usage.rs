//! How long programs were used, in sums per hour for the last 30 days. Window
//! titles, documents and addresses are never stored. The file is encrypted for
//! this Windows user.
use crate::{native::details::Transfer, storage};
use std::{
    collections::{BTreeMap, HashMap},
    ffi::OsStr,
    io,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const DAYS: u64 = 30;
/// Below the size limit of the file even with long paths. The oldest go first.
const ROWS: usize = 40_000;

pub type Store = storage::Shared<History>;

impl storage::Saved for History {
    const FILE: storage::PrivateStore<Self> = storage::PrivateStore {
        name: "usage.v1",
        lock: "usage.lock",
        limit: 16 * 1024 * 1024,
        encode,
        decode,
    };
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub focus: Duration,
    pub processor: Duration,
    pub read: u64,
    pub written: u64,
}

impl Totals {
    fn add(&mut self, other: Self) {
        self.focus += other.focus;
        self.processor += other.processor;
        self.read = self.read.saturating_add(other.read);
        self.written = self.written.saturating_add(other.written);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    pub paused: bool,
    /// Hours since 1970 and the path of the program. A month has thousands of
    /// rows with a few paths, so all rows and copies of the history share them.
    hours: BTreeMap<(u64, Arc<Path>), Totals>,
    /// The last place of every program that moves with its version: the hour,
    /// the version and the path, by the path without the version.
    places: HashMap<String, (u64, Vec<u64>, PathBuf)>,
}

/// The version in the name of a folder: "Name_1.2.3.0_x64__publisher" of a
/// Store app, "app-1.2.3" of an updater, or nothing but the version.
fn version(folder: &str, store: bool) -> Option<&str> {
    let text = if store {
        let mut parts = folder.split('_');
        let text = parts.nth(1)?;
        (parts.count() == 3).then_some(text)?
    } else {
        folder.strip_prefix("app-").unwrap_or(folder)
    };
    let number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    (text.split('.').count() >= 3 && text.split('.').all(number)).then_some(text)
}

/// The path without the version in it, and that version. None for a program
/// that stays at its place.
fn versionless(program: &OsStr) -> Option<(String, Vec<u64>)> {
    let (mut place, mut numbers) = (String::new(), Vec::new());
    let mut store = false;
    for folder in program.to_str()?.split('\\') {
        if let Some(text) = version(folder, store) {
            numbers.extend(text.split('.').filter_map(|n| n.parse::<u64>().ok()));
            // No name of a file has this sign.
            place += &folder.replace(text, "*");
        } else {
            place += folder;
        }
        place.push('\\');
        store = folder.eq_ignore_ascii_case("WindowsApps");
    }
    (!numbers.is_empty()).then_some((place, numbers))
}

/// Whether two paths differ at most in the version of the program.
pub fn same(a: &Path, b: &Path) -> bool {
    let place = |path: &Path| versionless(path.as_os_str()).map(|(place, _)| place);
    a == b || place(a).is_some_and(|a| place(b) == Some(a))
}

pub fn hour() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |d| d.as_secs() / 3600)
}

impl History {
    pub fn new(paused: bool) -> Self {
        Self {
            paused,
            ..Default::default()
        }
    }

    // shortcut: a sample belongs to the hour in which it ends, split it when
    // samples become longer than a few seconds.
    pub fn record(&mut self, hour: u64, program: &Path, mut more: Totals) {
        // The file keeps whole microseconds and must give back the same sums.
        for time in [&mut more.focus, &mut more.processor] {
            *time = Duration::from_micros(time.as_micros() as u64);
        }
        if self.paused || more == Totals::default() {
            return;
        }
        let mut key = (hour, Arc::from(program));
        if !self.hours.contains_key(&key) {
            // Mostly it was in use an hour ago as well.
            let known = self.hours.keys().rev().find(|(_, path)| *path == key.1);
            if let Some((_, path)) = known {
                key.1 = path.clone();
            }
        }
        self.hours.entry(key).or_default().add(more);
        self.place(hour, program.as_os_str());
    }

    /// Two versions can run in the same hour, the higher one is the newer.
    fn place(&mut self, hour: u64, program: &OsStr) {
        if let Some((place, version)) = versionless(program) {
            let here = (hour, version, program.into());
            let last = self.places.entry(place).or_default();
            if *last < here {
                *last = here;
            }
        }
    }

    fn find_places(&mut self) {
        // The hours go up, so the last one of every path stays.
        let last: HashMap<_, _> = self
            .hours
            .keys()
            .map(|(h, p)| (p.as_os_str(), *h))
            .collect();
        let last: Vec<_> = last.into_iter().map(|(p, h)| (h, p.to_owned())).collect();
        self.places.clear();
        for (hour, program) in last {
            self.place(hour, &program);
        }
    }

    pub fn expire(&mut self, now: u64, days: u64) {
        // A clock that was wrong for a while must not leave rows for ever. When
        // most rows are ahead of it, it is wrong now and they are right.
        let ahead = |hour: u64| hour > now + 24;
        let count = self.hours.keys().filter(|(hour, _)| ahead(*hour)).count();
        let late = count * 2 > self.hours.len();
        self.hours
            .retain(|(hour, _), _| *hour + days * 24 > now && (late || !ahead(*hour)));
        while self.hours.len() > ROWS {
            self.hours.pop_first();
        }
        self.find_places();
    }

    pub fn is_empty(&self) -> bool {
        self.hours.is_empty()
    }

    /// Sums of these hours since 1970. An update that moves a program does not
    /// make it another one: all its versions stand under the newest path.
    pub fn totals(&self, hours: Range<u64>) -> Vec<(PathBuf, Totals)> {
        // A month has tens of thousands of rows, and to compare paths part by
        // part takes ten times as long as this.
        let mut sums: HashMap<&OsStr, Totals> = HashMap::new();
        let edge = |hour| (hour, Arc::from(Path::new("")));
        let rows = self.hours.range(edge(hours.start)..edge(hours.end));
        for ((_, program), totals) in rows {
            sums.entry(program.as_os_str()).or_default().add(*totals);
        }
        let newest = |program: &OsStr| {
            let known = versionless(program).and_then(|(place, _)| self.places.get(&place));
            known.map_or_else(|| program.into(), |(.., path)| path.clone())
        };
        let sums = sums.into_iter().map(|(p, t)| (newest(p), t));
        let mut sums: Vec<(PathBuf, Totals)> = sums.collect();
        sums.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        sums.dedup_by(|next, kept| {
            let same = next.0 == kept.0;
            if same {
                kept.1.add(next.1);
            }
            same
        });
        sums
    }

    /// The first hour with records.
    pub fn first(&self) -> Option<u64> {
        self.hours.first_key_value().map(|((hour, _), _)| *hour)
    }
}

fn encode(data: &History) -> String {
    use std::fmt::Write;
    let mut text = format!("usage.v1\t{}\n", u8::from(data.paused));
    for ((hour, program), t) in &data.hours {
        // A path that cannot be written as text has no row.
        let Some(program) = program.to_str() else {
            continue;
        };
        let _ = writeln!(
            text,
            "{hour}\t{}\t{}\t{}\t{}\t{program}",
            t.focus.as_micros(),
            t.processor.as_micros(),
            t.read,
            t.written
        );
    }
    text
}

fn decode(bytes: &[u8]) -> io::Result<History> {
    let parse = || {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut lines = text.strip_suffix('\n')?.split('\n');
        let paused = match lines.next()? {
            "usage.v1\t0" => false,
            "usage.v1\t1" => true,
            _ => return None,
        };
        let mut data = History {
            paused,
            ..Default::default()
        };
        let mut paths: HashMap<&str, Arc<Path>> = HashMap::new();
        for line in lines {
            let mut parts = line.splitn(6, '\t');
            let mut number = || parts.next()?.parse::<u64>().ok();
            let hour = number()?;
            let totals = Totals {
                focus: Duration::from_micros(number()?),
                processor: Duration::from_micros(number()?),
                read: number()?,
                written: number()?,
            };
            let text = parts.next()?;
            let program = paths.entry(text).or_insert_with(|| Path::new(text).into());
            let key = (hour, program.clone());
            if !program.is_absolute() || data.hours.insert(key, totals).is_some() {
                return None;
            }
        }
        data.find_places();
        Some(data)
    };
    parse().ok_or_else(|| io::ErrorKind::InvalidData.into())
}

/// Turns the counters of running processes into what they used since the last
/// sample. A process seen for the first time counts from its start only when it
/// started after that sample.
#[derive(Default)]
pub struct Tracker {
    last: HashMap<(u32, u64), Totals>,
    at: Option<u64>,
}

impl Tracker {
    /// `now` counts in the units of process start times.
    pub fn sample(&mut self, found: Vec<Transfer>, now: u64) -> Vec<(PathBuf, Totals)> {
        let mut used = Vec::new();
        let mut last = HashMap::new();
        for one in found {
            let (Some(started), Some(ticks), Some(program)) =
                (one.started, one.cpu_ticks, one.image)
            else {
                continue;
            };
            let [read, written] = one.bytes.unwrap_or_default();
            let total = Totals {
                focus: Duration::ZERO,
                // 100 ns each.
                processor: Duration::from_micros(ticks / 10),
                read,
                written,
            };
            let key = (one.pid, started);
            let before = match self.last.get(&key) {
                Some(before) => Some(*before),
                None if self.at.is_some_and(|at| started >= at) => Some(Totals::default()),
                None => None,
            };
            if let Some(before) = before {
                used.push((
                    program,
                    Totals {
                        focus: Duration::ZERO,
                        processor: total.processor.saturating_sub(before.processor),
                        read: read.saturating_sub(before.read),
                        written: written.saturating_sub(before.written),
                    },
                ));
            }
            last.insert(key, total);
        }
        self.last = last;
        self.at = Some(now);
        used
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn focus(seconds: u64) -> Totals {
        Totals {
            focus: Duration::from_secs(seconds),
            ..Default::default()
        }
    }

    #[test]
    fn sums_follow_the_period_and_old_hours_expire() {
        let (a, b) = (Path::new(r"C:\a.exe"), Path::new(r"C:\б в.exe"));
        let mut data = History::default();
        data.record(1000, a, focus(60));
        data.record(1023, a, focus(5));
        data.record(1023, a, focus(5));
        data.record(1024, b, focus(7));
        data.record(1024, b, Totals::default());
        let c = Path::new(r"C:\c.exe");
        data.record(
            900,
            c,
            Totals {
                focus: Duration::from_nanos(1_500_123_457),
                processor: Duration::from_nanos(15_625_100),
                ..Default::default()
            },
        );
        let rows = data.totals(1001..1025);
        assert_eq!(rows, [(a.to_owned(), focus(10)), (b.to_owned(), focus(7))]);
        assert_eq!(data.totals(1000..1025)[0].1, focus(70));
        // The end does not belong to the hours.
        assert_eq!(data.totals(1000..1024), [(a.to_owned(), focus(70))]);
        assert_eq!(decode(encode(&data).as_bytes()).unwrap(), data);
        assert_eq!(data.first(), Some(900));
        data.expire(1000 + 720, DAYS);
        assert_eq!(data.first(), Some(1023));
        // The clock went back by more than a day, and what it leaves goes when
        // it is right again.
        data.record(100, c, focus(1));
        let all = data.hours.len();
        data.expire(100, DAYS);
        assert_eq!(data.hours.len(), all);
        data.expire(1024, DAYS);
        assert_eq!((data.hours.len(), data.first()), (all - 1, Some(1023)));
        // It was far ahead for a while.
        data.record(9000, c, focus(1));
        data.expire(1024, DAYS);
        assert_eq!(data.hours.len(), all - 1);
        data.expire(1024 + 720, DAYS);
        assert!(data.is_empty());
        data.paused = true;
        data.record(900, a, focus(1));
        assert!(data.is_empty());
        assert!(decode(encode(&data).as_bytes()).unwrap().paused);
    }

    #[test]
    fn an_update_that_moves_a_program_does_not_split_its_time() {
        let store = |name: &str, version: &str| {
            let folder = format!("{name}_{version}_x64__pzs8sxrjxfjjc");
            PathBuf::from(format!(
                r"C:\Program Files\WindowsApps\{folder}\app\{name}.exe"
            ))
        };
        let chat = |version: &str| PathBuf::from(format!(r"C:\Chat\app-{version}\Chat.exe"));
        let view = |version: &str| PathBuf::from(format!(r"C:\View\{version}\view.exe"));
        let mut data = History::default();
        for (hour, program) in [
            (100, store("Claude", "9.1.0.0")),
            (101, store("Claude", "10.0.2.0")),
            // Both ran in the hour of the update.
            (101, store("Claude", "9.1.0.0")),
            (101, store("Other", "9.1.0.0")),
            (102, chat("1.0.9")),
            // Somebody went back to the older one.
            (103, chat("1.0.8")),
            (102, view("131.0.2903.86")),
            (104, view("132.0.1.5")),
        ] {
            data.record(hour, &program, focus(60));
        }
        // The path is the newest one also for a day before the update.
        let day = data.totals(100..101);
        assert_eq!(day, [(store("Claude", "10.0.2.0"), focus(60))]);
        let mut all = vec![
            (store("Claude", "10.0.2.0"), focus(180)),
            (store("Other", "9.1.0.0"), focus(60)),
            (chat("1.0.8"), focus(120)),
            (view("132.0.1.5"), focus(120)),
        ];
        all.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(data.totals(100..105), all);
        // The file still has every path, and gives the same sums back.
        assert_eq!(encode(&data).lines().count(), 1 + 8);
        let read = decode(encode(&data).as_bytes()).unwrap();
        assert_eq!(read, data);
        // A newest path from a clock that was wrong goes with its hour.
        data.record(900, &chat("7.0.0"), focus(1));
        data.expire(110, DAYS);
        assert_eq!(data, read);

        assert!(same(&chat("1.0.9"), &chat("2.0.0")));
        assert!(!same(
            &store("Claude", "1.0.0.0"),
            &store("Other", "1.0.0.0")
        ));
        // Only a version is left out, no other part of a folder.
        for (a, b) in [
            (r"C:\a\tool.exe", r"C:\b\tool.exe"),
            (r"C:\tool-1.2.3\tool.exe", r"C:\tool-1.2.4\tool.exe"),
            (r"C:\app-1.2\tool.exe", r"C:\app-1.3\tool.exe"),
            (r"C:\2025\tool.exe", r"C:\2026\tool.exe"),
            (r"C:\x_1.2.3.0_x64__id\a.exe", r"C:\x_1.2.4.0_x64__id\a.exe"),
        ] {
            assert!(!same(a.as_ref(), b.as_ref()), "{a}");
        }
    }

    #[test]
    fn damaged_text_is_refused() {
        for text in [
            "",
            "usage.v1\t0",
            "usage.v2\t0\n",
            "usage.v1\t0\n1\t2\t3\t4\t5\n",
            "usage.v1\t0\n1\t2\t3\t4\t5\ta.exe\n",
            "usage.v1\t0\n1\t2\t3\t4\t-5\tC:\\a.exe\n",
            "usage.v1\t0\n1\t2\t3\t4\t5\tC:\\a.exe\n1\t2\t3\t4\t5\tC:\\a.exe\n",
        ] {
            assert!(decode(text.as_bytes()).is_err(), "{text:?}");
        }
    }

    #[test]
    fn a_reused_number_never_inherits_counters() {
        let one = |pid, started, ticks, written| Transfer {
            pid,
            started: Some(started),
            name: String::new(),
            image: Some(PathBuf::from(format!(r"C:\{pid}.exe"))),
            cpu_ticks: Some(ticks),
            bytes: Some([0, written]),
            paused: false,
            session: None,
        };
        let mut tracker = Tracker::default();
        assert!(
            tracker
                .sample(vec![one(1, 5, 1000, 50), one(2, 5, 0, 0)], 100)
                .is_empty()
        );
        let used = tracker.sample(
            vec![
                one(1, 5, 21_000, 80),
                // Started after the first sample under the old number.
                one(2, 150, 10_000, 7),
                // Older, but not seen before: its past is unknown.
                one(3, 50, 90_000, 9),
            ],
            200,
        );
        let shown: Vec<_> = used
            .iter()
            .map(|(p, t)| (p.to_str().unwrap(), t.processor.as_micros(), t.written))
            .collect();
        assert_eq!(shown, [(r"C:\1.exe", 2000, 30), (r"C:\2.exe", 1000, 7)]);
    }

    #[test]
    #[ignore = "requires the Windows user DPAPI profile"]
    fn live_file_is_private_and_can_be_cleared_when_damaged() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("nw-usage-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let store = Store::new(dir.clone());
        let mut data = store.load()?;
        assert!(data.is_empty() && !data.paused);
        data.record(hour(), Path::new(r"C:\demo.exe"), focus(3));
        store.save(&data)?;
        let path = dir.join(<History as storage::Saved>::FILE.name);
        assert!(!fs::read(&path)?.windows(4).any(|w| w == b"demo"));
        assert_eq!(Store::new(dir.clone()).load()?, data);
        fs::write(&path, b"damaged")?;
        assert!(store.load().is_err() && store.save(&History::default()).is_err());
        assert!(store.clear(History::new(true))?.paused);
        assert!(Store::new(dir.clone()).load()?.paused);
        fs::remove_file(path)?;
        fs::remove_file(dir.join(<History as storage::Saved>::FILE.lock))?;
        fs::remove_dir(dir)
    }
}
