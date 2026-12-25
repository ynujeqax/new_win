//! What the firmware says about this computer. Its tables come from the maker of
//! the board, so every length in them is checked. Serial numbers, asset tags and
//! the identifier of the computer are never read.
use crate::taskbar::calendar::Date;
use windows::Win32::System::SystemInformation::{FIRMWARE_TABLE_PROVIDER, GetSystemFirmwareTable};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Module {
    pub maker: Option<String>,
    pub kind: Option<&'static str>,
    pub form: Option<&'static str>,
    pub size: u64,
    /// Million transfers per second.
    pub speed: Option<u16>,
}

/// A module of memory with what only a list of the hardware shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stick {
    pub module: Module,
    /// The name that its maker sells it by.
    pub part: Option<String>,
    /// What it is made for, when it runs slower now.
    pub rated: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    Desktop,
    Mini,
    AllInOne,
    Laptop,
    Tablet,
    Server,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Firmware {
    pub case: Option<Case>,
    /// The name of a computer that was sold as a whole.
    pub model: Option<String>,
    pub date: Option<Date>,
    pub socket: Option<String>,
    /// The most memory that the board takes.
    pub limit: Option<u64>,
    /// An empty slot, or one whose size is not known, has no module.
    pub slots: Vec<Option<Stick>>,
}

/// One record of the tables.
struct Record<'a> {
    kind: u8,
    data: &'a [u8],
    strings: &'a [u8],
}

impl Record<'_> {
    fn byte(&self, at: usize) -> Option<u8> {
        self.data.get(at).copied()
    }

    fn word(&self, at: usize) -> Option<u16> {
        let bytes = self.data.get(at..at + 2)?;
        Some(u16::from_le_bytes(bytes.try_into().ok()?))
    }

    fn long(&self, at: usize) -> Option<u32> {
        Some(u32::from(self.word(at + 2)?) << 16 | u32::from(self.word(at)?))
    }

    /// The string whose number stands at this place, unless it is a filler.
    fn text(&self, at: usize) -> Option<String> {
        let n = usize::from(self.byte(at)?).checked_sub(1)?;
        let raw = self.strings.split(|b| *b == 0).nth(n)?;
        let text = String::from_utf8_lossy(raw).trim().to_owned();
        const FILLERS: [&str; 9] = [
            "unknown",
            "undefined",
            "default string",
            "not specified",
            "not available",
            "none",
            "n/a",
            "system product name",
            "system manufacturer",
        ];
        let low = text.to_lowercase();
        let filler = FILLERS.contains(&&*low) || low.starts_with("to be filled");
        (!text.is_empty() && !filler).then_some(text)
    }
}

/// A broken record ends the list.
fn records(mut table: &[u8]) -> Vec<Record<'_>> {
    let mut found = Vec::new();
    while let [kind, length, ..] = *table {
        let length = usize::from(length);
        if length < 4 || length > table.len() {
            break;
        }
        let (data, rest) = table.split_at(length);
        // The strings of a record end with an empty string.
        let end = rest.windows(2).position(|w| w == [0, 0]);
        let strings = &rest[..end.unwrap_or(rest.len())];
        table = end.map_or(&[], |end| &rest[end + 2..]);
        found.push(Record {
            kind,
            data,
            strings,
        });
    }
    found
}

/// None for a record that is too short to say anything.
fn slot(record: &Record) -> Option<Option<Stick>> {
    let size = match record.word(12)? {
        0 | 0xffff => return Some(None),
        0x7fff => u64::from(record.long(28)? & 0x7fff_ffff) << 20,
        n if n & 0x8000 != 0 => u64::from(n & 0x7fff) << 10,
        n => u64::from(n) << 20,
    };
    let known = |at| record.word(at).filter(|n| !matches!(n, 0 | 0xffff));
    let (now, rated) = (known(32), known(21));
    Some(Some(Stick {
        module: Module {
            maker: record.text(23),
            form: match record.byte(14) {
                Some(0x09) => Some("DIMM"),
                Some(0x0d) => Some("SODIMM"),
                _ => None,
            },
            kind: match record.byte(18) {
                Some(0x18) => Some("DDR3"),
                Some(0x1a) => Some("DDR4"),
                Some(0x1e) => Some("LPDDR4"),
                Some(0x22) => Some("DDR5"),
                Some(0x23) => Some("LPDDR5"),
                _ => None,
            },
            size,
            // The speed in use, or else the rated one.
            speed: now.or(rated),
        },
        part: record.text(26),
        rated: rated.filter(|&rated| now.is_some_and(|now| now < rated)),
    }))
}

/// "09/12/2025", as every table has it since the year 2000.
fn date(text: &str) -> Option<Date> {
    let mut parts = text.split('/').map(|part| part.trim().parse::<u16>().ok());
    let (month, day, year) = (parts.next()??, parts.next()??, parts.next()??);
    Date::new(year, month, day).filter(|_| parts.next().is_none())
}

fn socket(record: &Record) -> Option<String> {
    let known = match record.byte(25) {
        Some(0x31) => Some("AM4"),
        Some(0x32) => Some("LGA1151"),
        Some(0x3e) => Some("LGA1200"),
        Some(0x40) => Some("LGA1700"),
        Some(0x49) => Some("AM5"),
        Some(0x55) => Some("LGA1851"),
        _ => None,
    };
    // Some boards write the name of a part on their drawings here.
    let named = |name: &String| {
        ["AM", "LGA", "BGA", "FP", "SP"]
            .iter()
            .any(|s| name.starts_with(s))
    };
    known
        .map(str::to_owned)
        .or_else(|| record.text(4).filter(named))
}

fn case(kind: u8) -> Option<Case> {
    // The highest bit tells about a lock.
    Some(match kind & 0x7f {
        3..=7 | 15 | 24 => Case::Desktop,
        8..=10 | 14 | 31 | 32 => Case::Laptop,
        11 | 30 => Case::Tablet,
        13 => Case::AllInOne,
        17 | 23 | 28 | 29 => Case::Server,
        35 | 36 => Case::Mini,
        _ => return None,
    })
}

fn read_in(table: &[u8]) -> Firmware {
    let mut found = Firmware::default();
    for record in records(table) {
        match record.kind {
            0 => found.date = record.text(8).as_deref().and_then(date),
            1 => {
                found.model = record.text(5).map(|name| match record.text(4) {
                    // Many makers begin the name with their own.
                    Some(maker) if !name.starts_with(&maker) => format!("{maker} {name}"),
                    _ => name,
                });
            }
            // A second one is a module or a dock.
            3 if found.case.is_none() => found.case = record.byte(5).and_then(case),
            4 if found.socket.is_none() => found.socket = socket(&record),
            // Only the memory of the system, not the one of a card.
            16 if record.byte(5) == Some(3) => {
                let bytes = match record.long(7) {
                    Some(0x8000_0000) => record
                        .long(15)
                        .zip(record.long(19))
                        .map(|(low, high)| u64::from(high) << 32 | u64::from(low)),
                    kilobytes => kilobytes.map(|n| u64::from(n) << 10),
                };
                let sum = found.limit.unwrap_or(0).checked_add(bytes.unwrap_or(0));
                found.limit = sum.filter(|&n| n > 0);
            }
            17 => found.slots.extend(slot(&record)),
            _ => {}
        }
    }
    found
}

pub fn read() -> Firmware {
    let provider = FIRMWARE_TABLE_PROVIDER(u32::from_be_bytes(*b"RSMB"));
    let size = unsafe { GetSystemFirmwareTable(provider, 0, None) };
    let mut data = vec![0; size as usize];
    let written = unsafe { GetSystemFirmwareTable(provider, 0, Some(&mut data)) } as usize;
    if written > data.len() {
        return Firmware::default();
    }
    // Eight bytes of version and length come before the records.
    data.get(8..written).map(read_in).unwrap_or_default()
}

/// Memory slots. An empty one, or one whose size the firmware does not know, has
/// no module.
pub fn slots() -> Vec<Option<Module>> {
    let slots = read().slots.into_iter();
    slots.map(|stick| stick.map(|stick| stick.module)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module(size: u16, extended: u32) -> Vec<u8> {
        let mut record = vec![0u8; 34];
        record[0] = 17;
        record[1] = 34;
        record[12..14].copy_from_slice(&size.to_le_bytes());
        record[14] = 9;
        record[18] = 0x22;
        record[21..23].copy_from_slice(&6400u16.to_le_bytes());
        record[23] = 2;
        record[26] = 3;
        record[28..32].copy_from_slice(&extended.to_le_bytes());
        record[32..34].copy_from_slice(&6000u16.to_le_bytes());
        record.extend(b"DIMM 0\0Kingston\0KF560C30-16 \0\0");
        record
    }

    #[test]
    fn firmware_records_give_modules_and_broken_ones_end_the_list() {
        let mut table = vec![1, 4, 0, 0, 0, 0];
        table.extend(module(16_384, 0));
        table.extend(module(0, 0));
        table.extend(module(0x7fff, 65_536));
        let slots = read_in(&table).slots;
        assert_eq!(slots.len(), 3);
        assert_eq!(slots[1], None);
        let found: Vec<_> = slots.into_iter().flatten().collect();
        let first = &found[0].module;
        assert_eq!(first.form, Some("DIMM"));
        assert_eq!(first.size, 16 << 30);
        assert_eq!(first.maker.as_deref(), Some("Kingston"));
        assert_eq!((first.kind, first.speed), (Some("DDR5"), Some(6000)));
        assert_eq!(found[1].module.size, 64 << 30);
        assert_eq!(found[0].part.as_deref(), Some("KF560C30-16"));
        // It could run faster than it does.
        assert_eq!(found[0].rated, Some(6400));
        table.extend([17, 200, 0]);
        assert_eq!(read_in(&table).slots.len(), 3);
        assert!(read_in(&[17, 0, 0, 0]).slots.is_empty());
        // A record that ends before its own fields.
        assert!(read_in(&[17, 5, 0, 0, 0, 0, 0]).slots.is_empty());
    }

    #[test]
    fn the_board_the_case_and_the_socket_are_named_and_fillers_are_not() {
        let mut table = vec![0, 9, 0, 0, 1, 2, 0, 0, 3];
        table.extend(b"AMI\x001805\x0009/12/2025\0\0");
        table.extend([1, 6, 0, 0, 1, 2]);
        table.extend(b"System manufacturer\0System Product Name\0\0");
        table.extend([3, 6, 0, 0, 0, 0x83, 0, 0]);
        let mut chip = vec![0u8; 26];
        (chip[0], chip[1], chip[4], chip[25]) = (4, 26, 1, 0x49);
        table.extend(chip);
        table.extend(b"U3E1\0\0");
        let mut array = vec![0u8; 15];
        (array[0], array[1], array[5]) = (16, 15, 3);
        array[7..11].copy_from_slice(&(128u32 << 20).to_le_bytes());
        table.extend(array);
        table.extend([0, 0]);
        let found = read_in(&table);
        assert_eq!(found.date, Date::new(2025, 9, 12));
        assert_eq!((found.case, found.model), (Some(Case::Desktop), None));
        assert_eq!(found.socket.as_deref(), Some("AM5"));
        assert_eq!(found.limit, Some(128 << 30));
        for wrong in ["", "13/40/2025", "2025", "01/02/2025/3"] {
            assert_eq!(date(wrong), None, "{wrong}");
        }
        assert_eq!(read_in(&[]), Firmware::default());
    }
}
