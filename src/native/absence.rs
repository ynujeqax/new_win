//! When this computer was off or asleep, as the System log of Windows tells.
//! Every user may read that log.
use super::events;
use windows::core::{PCWSTR, Result, w};

/// The log keeps more than any history here.
const QUERY: &str = "*[System[TimeCreated[timediff(@SystemTime) <= 7776000000] and ((Provider[@Name='Microsoft-Windows-Kernel-General'] and (EventID=12 or EventID=13)) or (Provider[@Name='Microsoft-Windows-Kernel-Power'] and (EventID=42 or EventID=107 or EventID=506 or EventID=507)))]]";
const VALUES: [PCWSTR; 3] = [
    w!("Event/System/EventID"),
    w!("Event/System/TimeCreated/@SystemTime"),
    w!("Event/EventData/Data[@Name='TargetState']"),
];
/// The state of the power in which only the disk keeps the memory.
const HIBERNATED: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Off,
    Asleep,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Absence {
    pub kind: Kind,
    /// Seconds since 1970.
    pub from: f64,
    pub to: f64,
}

struct Note {
    id: u32,
    at: f64,
    state: Option<u32>,
}

/// The time of the oldest event that the log still has. Nobody can tell when
/// the computer was on before it.
pub fn since() -> Option<f64> {
    let first = events::read("System", "*", &VALUES[1..2], 1).ok()?;
    first.first()?.first()?.as_ref()?.time()
}

/// From the earliest to the latest.
pub fn read() -> Result<Vec<Absence>> {
    let notes = events::read("System", QUERY, &VALUES, usize::MAX)?;
    Ok(pair(notes.iter().filter_map(|v| note(v)).collect()))
}

fn note(values: &[Option<events::Value>]) -> Option<Note> {
    let [id, at, state] = values else { return None };
    Some(Note {
        id: id.as_ref()?.number()?,
        at: at.as_ref()?.time()?,
        state: state.as_ref().and_then(events::Value::number),
    })
}

/// A start without an earlier end follows a failure. Nothing tells when that
/// was, so such a time gets no name.
fn pair(notes: Vec<Note>) -> Vec<Absence> {
    let mut open = None;
    let mut found = Vec::new();
    for note in notes {
        match (note.id, note.state) {
            (13, _) => open = Some((Kind::Off, note.at)),
            (42, Some(HIBERNATED..)) => open = Some((Kind::Off, note.at)),
            (42 | 506, _) => open = Some((Kind::Asleep, note.at)),
            _ => {
                if let Some((kind, from)) = open.take().filter(|o| o.1 < note.at) {
                    let to = note.at;
                    found.push(Absence { kind, from, to });
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_end_and_the_next_start_belong_together() {
        let note = |(id, at, state)| Note { id, at, state };
        let notes = [
            // The computer failed before this start.
            (12, 5.0, None),
            (13, 10.0, None),
            (12, 20.0, None),
            (42, 30.0, Some(4)),
            (107, 40.0, None),
            (42, 50.0, Some(5)),
            (107, 60.0, None),
            (506, 70.0, None),
            (507, 80.0, None),
            (12, 90.0, None),
            // It goes off right now.
            (13, 95.0, None),
        ];
        let found = pair(notes.map(note).into());
        let found: Vec<_> = found.iter().map(|a| (a.kind, a.from, a.to)).collect();
        let expected = [
            (Kind::Off, 10.0, 20.0),
            (Kind::Asleep, 30.0, 40.0),
            (Kind::Off, 50.0, 60.0),
            (Kind::Asleep, 70.0, 80.0),
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn the_log_of_this_computer_can_be_read_without_rights() -> Result<()> {
        let found = read()?;
        let now = std::time::SystemTime::now();
        let now = now.duration_since(std::time::UNIX_EPOCH).unwrap();
        for pair in found.windows(2) {
            assert!(pair[0].to <= pair[1].from, "{pair:?}");
        }
        let ends = found
            .iter()
            .all(|a| a.from < a.to && a.to < now.as_secs_f64());
        assert!(ends, "{found:?}");
        Ok(())
    }
}
