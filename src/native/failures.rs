//! What failed on this computer in the last 30 days, as the logs of Windows
//! tell. Only the time, the code and the name of the program are read.
use super::events::{self, Value};
use windows::{
    Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::SystemTimeToFileTime,
    },
    core::{Result, w},
};

const STARTS: &str = "*[System[TimeCreated[timediff(@SystemTime) <= 2592000000] and ((Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41) or (Provider[@Name='EventLog'] and EventID=6008))]]";
const PROGRAMS: &str = "*[System[TimeCreated[timediff(@SystemTime) <= 2592000000] and ((Provider[@Name='Application Error'] and EventID=1000) or (Provider[@Name='Application Hang'] and EventID=1002))]]";
const CHECKS: &str = "*[System[TimeCreated[timediff(@SystemTime) <= 2592000000] and Provider[@Name='Microsoft-Windows-MemoryDiagnostics-Results'] and (EventID=1101 or EventID=1102 or EventID=1201 or EventID=1202)]]";
/// Windows writes both notes about one failure in the first minutes of a start.
const TOGETHER: f64 = 600.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// Windows stopped itself with this code.
    BlueScreen(u32),
    /// It was gone without a word: the power, the reset button or a deep hang.
    Stopped,
    Crash(String),
    Hang(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub kind: Kind,
    /// Seconds since 1970.
    pub at: f64,
    /// When Windows ran again. None for programs and for an unknown end.
    pub until: Option<f64>,
}

/// Windows can check the memory at a start of the computer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MemoryCheck {
    /// Seconds since 1970.
    pub at: f64,
    /// It found no errors.
    pub good: bool,
}

/// The last one of the same 30 days.
pub fn memory_check() -> Option<MemoryCheck> {
    let paths = [
        w!("Event/System/EventID"),
        w!("Event/System/TimeCreated/@SystemTime"),
    ];
    let notes = events::read("System", CHECKS, &paths, usize::MAX).ok()?;
    notes.iter().rev().find_map(|note| check(note))
}

fn check(note: &[Option<Value>]) -> Option<MemoryCheck> {
    let [Some(id), Some(at)] = note else {
        return None;
    };
    Some(MemoryCheck {
        at: at.time()?,
        good: matches!(id.number()?, 1101 | 1201),
    })
}

impl Failure {
    /// Whether Windows itself went down.
    pub fn stops(&self) -> bool {
        matches!(self.kind, Kind::BlueScreen(_) | Kind::Stopped)
    }
}

/// From the earliest to the latest. A log that cannot be read is an error, so
/// nobody takes it for a month without failures.
pub fn read() -> Result<Vec<Failure>> {
    let paths = [
        w!("Event/System/EventID"),
        w!("Event/System/TimeCreated/@SystemTime"),
        w!("Event/EventData/Data[@Name='BugcheckCode']"),
        w!("Event/EventData/Binary"),
    ];
    let mut found = stops(&events::read("System", STARTS, &paths, usize::MAX)?);
    let paths = [
        w!("Event/System/EventID"),
        w!("Event/System/TimeCreated/@SystemTime"),
        // The first of several words without names.
        w!("Event/EventData/Data"),
        w!("Event/EventData/Data[@Name='AppName']"),
    ];
    let programs = events::read("Application", PROGRAMS, &paths, usize::MAX)?;
    found.extend(programs.iter().filter_map(|v| program(v)));
    found.sort_by(|a, b| a.at.total_cmp(&b.at));
    Ok(found)
}

/// The note 41 has the code, the note 6008 has the time of the failure.
fn stops(notes: &[Vec<Option<Value>>]) -> Vec<Failure> {
    let of = |wanted: u32| {
        notes.iter().filter_map(move |note| {
            let [Some(id), Some(at), code, words] = note.as_slice() else {
                return None;
            };
            (id.number()? == wanted).then_some((at.time()?, code, words))
        })
    };
    of(41)
        .map(|(start, code, _)| {
            let last = of(6008)
                .filter(|(at, ..)| (at - start).abs() < TOGETHER)
                // The computer can fail again within these minutes.
                .min_by(|(a, ..), (b, ..)| (a - start).abs().total_cmp(&(b - start).abs()))
                .and_then(|(.., words)| match words {
                    Some(Value::Bytes(bytes)) => moment(bytes),
                    _ => None,
                })
                .filter(|last| *last < start);
            Failure {
                kind: match code.as_ref().and_then(Value::number) {
                    Some(code) if code != 0 => Kind::BlueScreen(code),
                    _ => Kind::Stopped,
                },
                at: last.unwrap_or(start),
                until: last.map(|_| start),
            }
        })
        .collect()
}

/// The bytes hold the same moment twice, the second time in UTC.
fn moment(bytes: &[u8]) -> Option<f64> {
    let words: &[[u8; 2]; 8] = bytes.get(16..32)?.as_chunks().0.try_into().ok()?;
    let [year, month, weekday, day, hour, minute, second, thousandth] =
        words.map(u16::from_le_bytes);
    let time = SYSTEMTIME {
        wYear: year,
        wMonth: month,
        wDayOfWeek: weekday,
        wDay: day,
        wHour: hour,
        wMinute: minute,
        wSecond: second,
        wMilliseconds: thousandth,
    };
    let mut ticks = FILETIME::default();
    unsafe { SystemTimeToFileTime(&time, &mut ticks) }.ok()?;
    Some(events::seconds(ticks))
}

fn program(note: &[Option<Value>]) -> Option<Failure> {
    let [Some(id), Some(at), first, named] = note else {
        return None;
    };
    let Value::Text(name) = named.as_ref().or(first.as_ref())? else {
        return None;
    };
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let kind = match id.number()? {
        1000 => Kind::Crash(name.into()),
        _ => Kind::Hang(name.into()),
    };
    Some(Failure {
        kind,
        at: at.time()?,
        until: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_after_a_failure_tells_its_code_and_the_time_of_the_end() {
        let bytes: Vec<u8> = [
            [2026, 12, 4, 24, 3, 42, 21, 206],
            [2026, 12, 4, 24, 1, 42, 21, 206],
        ]
        .iter()
        .flatten()
        .flat_map(|n: &u16| n.to_le_bytes())
        .collect();
        let end = 1_798_076_541.206;
        let start = end + 22_471.0;
        let note = |id, at, code: Option<u32>, words: Option<&[u8]>| {
            vec![
                Some(Value::Number(id)),
                Some(Value::Time(at)),
                code.map(Value::Number),
                words.map(|b| Value::Bytes(b.to_vec())),
            ]
        };
        let found = stops(&[
            note(6008, start + 3.0, None, Some(&bytes)),
            note(41, start, Some(59), None),
            // Another start whose end nobody wrote down.
            note(41, start + 90_000.0, Some(0), None),
            note(6008, start + 90_002.0, None, Some(&bytes[..9])),
        ]);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].kind, Kind::BlueScreen(59));
        assert!((found[0].at - end).abs() < 0.01, "{}", found[0].at);
        assert_eq!(found[0].until, Some(start));
        let unknown = Failure {
            kind: Kind::Stopped,
            at: start + 90_000.0,
            until: None,
        };
        assert_eq!(found[1], unknown);

        // It failed once more five minutes after that start.
        let mut later = bytes.clone();
        let minute = |bytes: &mut [u8], n: u16| {
            bytes[26..28].copy_from_slice(&n.to_le_bytes());
        };
        minute(&mut later, 47);
        let found = stops(&[
            note(41, end + 60.0, Some(59), None),
            note(6008, end + 63.0, None, Some(&bytes)),
            note(41, end + 360.0, Some(0), None),
            note(6008, end + 363.0, None, Some(&later)),
        ]);
        let times = found.iter().map(|f| (f.at - end).round() as i64);
        assert_eq!(times.collect::<Vec<_>>(), [0, 300]);
    }

    #[test]
    fn the_logs_of_this_computer_can_be_read_without_rights() -> Result<()> {
        let found = read()?;
        assert!(found.is_sorted_by(|a, b| a.at <= b.at), "{found:?}");
        // The first word is also found in notes without names.
        let query = "*[System[Provider[@Name='EventLog'] and EventID=6009]]";
        let paths = [w!("Event/EventData/Data")];
        for note in events::read("System", query, &paths, 3)? {
            assert!(
                matches!(&note[0], Some(Value::Text(t)) if !t.is_empty()),
                "{note:?}"
            );
        }
        Ok(())
    }
}
