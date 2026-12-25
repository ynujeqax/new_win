//! What a disk knows about its own wear, and how much waits in the Recycle Bin
//! of a volume. Nothing here needs administrator rights or changes anything.
use std::os::windows::io::AsRawHandle;
use windows::{
    Win32::{
        Foundation::HANDLE,
        System::{IO::DeviceIoControl, Ioctl::*},
        UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW},
    },
    core::HSTRING,
};

/// The record that an NVMe disk keeps of itself. Other kinds have none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Health {
    /// The part of the endurance that is left, in percent.
    pub left: u8,
    /// The disk itself warns: it is worn out, too hot or can lose data.
    pub failing: bool,
    /// Bytes since the disk was made.
    pub written: u64,
    pub hours: u64,
}

/// The number of this record in the standard of NVMe, and its length.
const RECORD: u32 = 2;
const LENGTH: usize = 512;
/// Two numbers stand before the description of a protocol.
const HEAD: usize = 8;
const ABOUT: usize = size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>();
const ROOM: usize = HEAD + ABOUT + LENGTH;

fn number(bytes: &[u8], at: usize) -> Option<usize> {
    let part = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(part.try_into().ok()?) as usize)
}

/// The driver says where in the answer the record begins and how long it is.
fn record(answer: &[u8]) -> Option<&[u8]> {
    let (start, length) = (number(answer, HEAD + 16)?, number(answer, HEAD + 20)?);
    if start < ABOUT || length < LENGTH {
        return None;
    }
    let from = HEAD.checked_add(start)?;
    answer.get(from..from.checked_add(LENGTH)?)
}

fn parse(record: &[u8]) -> Option<Health> {
    let long = |at: usize| {
        let part = record.get(at..at + 16)?;
        let value = u128::from_le_bytes(part.try_into().ok()?);
        Some(u64::try_from(value).unwrap_or(u64::MAX))
    };
    let [warning, spare, least, used] = [0, 3, 4, 5].map(|at| record.get(at).copied());
    let (written, hours) = (long(48)?, long(128)?);
    // A driver that does not know the record can leave it empty.
    if written == 0 && hours == 0 {
        return None;
    }
    Some(Health {
        // The count goes on past the end of the promised endurance.
        left: 100u8.saturating_sub(used?),
        failing: warning? != 0 || spare? < least?,
        // The disk counts in thousands of its 512-byte blocks.
        written: written.saturating_mul(512_000),
        hours,
    })
}

pub fn health(disk: u32) -> Option<Health> {
    let file = super::hardware::device(&format!(r"\\.\PhysicalDrive{disk}")).ok()?;
    // Four-byte cells keep the structures aligned.
    let mut cells = [0u32; ROOM / 4];
    cells[..8].copy_from_slice(&[
        StorageDeviceProtocolSpecificProperty.0 as u32,
        PropertyStandardQuery.0 as u32,
        ProtocolTypeNvme.0 as u32,
        NVMeDataTypeLogPage.0 as u32,
        RECORD,
        0,
        ABOUT as u32,
        LENGTH as u32,
    ]);
    let question = cells;
    let mut written = 0;
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(question.as_ptr().cast()),
            ROOM as u32,
            Some(cells.as_mut_ptr().cast()),
            ROOM as u32,
            Some(&mut written),
            None,
        )
    }
    .ok()?;
    let bytes: Vec<u8> = cells.iter().flat_map(|n| n.to_ne_bytes()).collect();
    parse(record(bytes.get(..written as usize)?)?)
}

/// Bytes in the Recycle Bin of this user on a volume such as "C:".
pub fn discarded(letter: &str) -> Option<u64> {
    let mut found = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    unsafe { SHQueryRecycleBinW(&HSTRING::from(format!(r"{letter}\")), &mut found) }.ok()?;
    // The structure is packed.
    u64::try_from({ found.i64Size }).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> [u8; LENGTH] {
        let mut record = [0; LENGTH];
        (record[3], record[4], record[5]) = (100, 10, 1);
        record[48..56].copy_from_slice(&40_446_408u64.to_le_bytes());
        record[128..136].copy_from_slice(&2075u64.to_le_bytes());
        record
    }

    #[test]
    fn the_record_of_a_disk_becomes_health_bytes_and_hours() {
        let health = parse(&sample()).unwrap();
        let expected = Health {
            left: 99,
            failing: false,
            written: 20_708_560_896_000,
            hours: 2075,
        };
        assert_eq!(health, expected);
        // More than all of the endurance is used.
        let mut worn = sample();
        worn[5] = 130;
        assert_eq!(parse(&worn).unwrap().left, 0);
        // Any warning of the disk, and too few spare blocks.
        for (at, value) in [(0, 4), (3, 9)] {
            let mut bad = sample();
            bad[at] = value;
            assert!(parse(&bad).unwrap().failing);
        }
        let mut large = sample();
        large[48..64].fill(255);
        assert_eq!(parse(&large).unwrap().written, u64::MAX);
        assert_eq!(parse(&[0; LENGTH]), None);
        assert_eq!(parse(&sample()[..100]), None);
    }

    #[test]
    fn an_answer_with_other_offsets_or_lengths_is_refused() {
        let answer = |start: u32, length: u32, room: usize| {
            let mut bytes = vec![0; room];
            bytes[24..28].copy_from_slice(&start.to_le_bytes());
            bytes[28..32].copy_from_slice(&length.to_le_bytes());
            bytes
        };
        let (about, length) = (ABOUT as u32, LENGTH as u32);
        assert!(record(&answer(about, length, ROOM)).is_some());
        assert!(record(&answer(about, length, ROOM - 1)).is_none());
        assert!(record(&answer(about + 4, length, ROOM)).is_none());
        assert!(record(&answer(u32::MAX, length, ROOM)).is_none());
        assert!(record(&answer(4, length, ROOM)).is_none());
        assert!(record(&answer(about, 100, ROOM)).is_none());
        assert!(record(&[0; 20]).is_none());
    }

    #[test]
    fn a_disk_that_does_not_exist_has_no_health_and_no_bin() {
        assert_eq!(health(9999), None);
        assert_eq!(discarded("?:"), None);
    }
}
