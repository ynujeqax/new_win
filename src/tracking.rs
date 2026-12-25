//! How often Task Manager refreshes and what its history keeps. Whether anything
//! is recorded at all belongs to the app history file, see `usage::History`.
use crate::storage::{PrivateStore, Saved, Shared, acquire};
use std::{
    fs::File,
    io,
    path::Path,
    time::{Duration, Instant},
};

/// Seconds between two readings of the open page. Zero waits for a command.
pub const INTERVALS: [u64; 4] = [1, 2, 5, 0];
/// The first one is the longest, nothing is ever kept for longer.
pub const DAYS: [u64; 3] = [30, 7, 1];

pub type Store = Shared<Tracking>;

/// What goes on while Task Manager is closed. The numbers are in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Background {
    Off = 0,
    Adaptive = 1,
    /// Only the loads that the taskbar measures anyway to show them.
    Widgets = 2,
}

impl Background {
    pub const ALL: [Self; 3] = [Self::Adaptive, Self::Widgets, Self::Off];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tracking {
    pub refresh: u64,
    pub days: u64,
    /// Sums for each program, beside the load of the whole computer.
    pub programs: bool,
    pub background: Background,
    /// An icon in the notification area while Task Manager runs.
    pub icon: bool,
    /// The window stays above all others.
    pub top: bool,
    /// The page that a new window begins with. Zero is the list of processes.
    pub page: u8,
}

pub const PAGES: u8 = 12;

impl Default for Tracking {
    fn default() -> Self {
        Self {
            refresh: INTERVALS[0],
            days: DAYS[0],
            programs: true,
            background: Background::Adaptive,
            icon: false,
            top: false,
            page: 0,
        }
    }
}

impl Saved for Tracking {
    const FILE: PrivateStore<Self> = PrivateStore {
        name: "tracking.v1",
        lock: "tracking.lock",
        limit: 4096,
        encode,
        decode,
    };
}

fn encode(data: &Tracking) -> String {
    let programs = u8::from(data.programs);
    let more = [
        data.background as u8,
        data.icon.into(),
        data.top.into(),
        data.page,
    ];
    // Written only when chosen, so that an earlier version still reads the file.
    let chosen = more.iter().rposition(|&n| n > 0).map_or(0, |n| n + 1);
    let more: String = more[..chosen].iter().map(|n| format!("\t{n}")).collect();
    let (refresh, days) = (data.refresh, data.days);
    format!("tracking.v1\t{refresh}\t{days}\t{programs}{more}\n")
}

fn decode(bytes: &[u8]) -> io::Result<Tracking> {
    let parse = || {
        let text = std::str::from_utf8(bytes).ok()?.strip_suffix('\n')?;
        let mut parts = text.strip_prefix("tracking.v1\t")?.split('\t');
        let one_of = |part: Option<&str>, known: &[u64]| {
            let n: u64 = part?.parse().ok()?;
            known.contains(&n).then_some(n)
        };
        let flag = |part: Option<&str>| one_of(part.or(Some("0")), &[0, 1]).map(|n| n == 1);
        let data = Tracking {
            refresh: one_of(parts.next(), &INTERVALS)?,
            days: one_of(parts.next(), &DAYS)?,
            programs: one_of(parts.next(), &[0, 1])? == 1,
            background: match parts.next() {
                None | Some("0") => Background::Off,
                Some("1") => Background::Adaptive,
                Some("2") => Background::Widgets,
                _ => return None,
            },
            icon: flag(parts.next())?,
            top: flag(parts.next())?,
            page: match parts.next() {
                None => 0,
                Some(page) => page.parse().ok().filter(|&n| n < PAGES)?,
            },
        };
        // Everything has one spelling. Another one was not written here.
        (encode(&data).as_bytes() == bytes).then_some(data)
    };
    parse().ok_or_else(|| io::ErrorKind::InvalidData.into())
}

/// Whoever holds this writes the history. It goes with its holder, even after a
/// crash.
pub struct Lease(#[allow(dead_code)] File);

impl Lease {
    /// `WouldBlock` while someone else has it.
    pub fn take(directory: &Path) -> io::Result<Self> {
        acquire(directory, "history.lock").map(Self)
    }

    /// The other side gives it back within a moment.
    pub fn wait(directory: &Path, longest: Duration) -> io::Result<Self> {
        let start = Instant::now();
        loop {
            match Self::take(directory) {
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock && start.elapsed() < longest =>
                {
                    std::thread::sleep(Duration::from_millis(50));
                }
                result => return result,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_gives_back_the_same_choice_and_an_unknown_one_is_refused() {
        for refresh in INTERVALS {
            for days in DAYS {
                let data = Tracking {
                    refresh,
                    days,
                    programs: days == 7,
                    background: Background::ALL[refresh as usize % 3],
                    icon: refresh == 5 || days == 7,
                    top: refresh == 2,
                    page: if days == 1 { PAGES - 1 } else { 0 },
                };
                assert_eq!(decode(encode(&data).as_bytes()).unwrap(), data);
            }
        }
        for text in [
            "",
            "tracking.v1\t1\t30\t1",
            "tracking.v1\t3\t30\t1\n",
            "tracking.v1\t1\t365\t1\n",
            "tracking.v1\t1\t30\t2\n",
            "tracking.v1\t1\t30\t1\t0\n",
            "tracking.v1\t1\t30\t1\t0\t0\n",
            "tracking.v1\t1\t30\t1\t3\n",
            "tracking.v1\t1\t30\t1\t1\t1\t2\n",
            "tracking.v1\t1\t30\t1\t1\t1\t1\t0\n",
            "tracking.v1\t1\t30\t1\t1\t1\t1\t12\n",
            "tracking.v1\t1\t30\t1\t1\t1\t1\t1\t1\n",
            "tracking.v2\t1\t30\t1\n",
        ] {
            assert!(decode(text.as_bytes()).is_err(), "{text:?}");
        }
    }
}
