//! The checksums of the files in a RAR. The library of Windows reads such an
//! archive but does not compare them, so damaged contents look whole.
// shortcut: only CRC-32 of a file in one volume, others stay unproven. WinRAR
// writes a BLAKE2 sum instead when it is asked to.
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

const TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut n = 0;
    while n < 256 {
        let mut value = n as u32;
        let mut bit = 0;
        while bit < 8 {
            value = value >> 1 ^ if value & 1 == 1 { 0xedb8_8320 } else { 0 };
            bit += 1;
        }
        table[n] = value;
        n += 1;
    }
    table
};

/// Goes on with the sum of what came before. The first one is zero.
pub(super) fn crc(before: u32, data: &[u8]) -> u32 {
    !data.iter().fold(!before, |sum, &byte| {
        sum >> 8 ^ TABLE[usize::from(sum as u8 ^ byte)]
    })
}

/// One for every file and folder, in their order. The list ends where the
/// headers cannot be followed.
pub(super) fn sums(path: &Path) -> Vec<Option<u32>> {
    let mut found = Vec::new();
    if let Ok(mut file) = File::open(path) {
        match take(&mut file, 0, 8).as_deref() {
            Some(b"Rar!\x1a\x07\x01\x00") => five(&mut file, &mut found),
            Some([b'R', b'a', b'r', b'!', 0x1a, 7, 0, _]) => four(&mut file, &mut found),
            _ => None,
        };
    }
    found
}

fn take(file: &mut File, at: u64, size: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut data = vec![0; usize::try_from(size).ok()?];
    file.read_exact(&mut data).ok()?;
    Some(data)
}

fn word(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn four(file: &mut File, found: &mut Vec<Option<u32>>) -> Option<()> {
    const FILE: u8 = 0x74;
    let mut at = 7u64;
    loop {
        let head = take(file, at, 7)?;
        let (kind, flags) = (head[2], u16::from_le_bytes([head[3], head[4]]));
        let size = u64::from(u16::from_le_bytes([head[5], head[6]]));
        // Behind the main header everything can be encrypted.
        if size < 7 || kind == 0x73 && flags & 0x80 != 0 {
            return None;
        }
        let head = take(file, at, size)?;
        let mut data = 0;
        if kind == FILE || flags & 0x8000 != 0 {
            data = u64::from(word(&head, 7)?);
        }
        if kind == FILE {
            if flags & 0x100 != 0 {
                data |= u64::from(word(&head, 32)?) << 32;
            }
            // Parts in other volumes have sums of their own.
            found.push(word(&head, 16).filter(|_| flags & 3 == 0));
        }
        at = at.checked_add(size)?.checked_add(data)?;
    }
}

fn five(file: &mut File, found: &mut Vec<Option<u32>>) -> Option<()> {
    let mut at = 8u64;
    loop {
        // A sum of the header, then its length in up to three bytes.
        let (start, mut n) = (take(file, at, 7)?, 4);
        let size = number(&start, &mut n)?;
        let from = at.checked_add(n as u64)?;
        let (head, mut n) = (take(file, from, size)?, 0);
        let mut next = || number(&head, &mut n);
        let (kind, flags) = (next()?, next()?);
        if flags & 1 != 0 {
            next()?;
        }
        let data = if flags & 2 != 0 { next()? } else { 0 };
        match kind {
            2 => {
                let (about, _size, _attributes) = (next()?, next()?, next()?);
                let sum = word(&head, if about & 2 != 0 { n + 4 } else { n });
                // Parts in other volumes have sums of their own.
                found.push(sum.filter(|_| about & 4 != 0 && flags & 0x18 == 0));
            }
            // Encrypted headers follow, or nothing.
            4 | 5 => return None,
            _ => {}
        }
        at = from.checked_add(size)?.checked_add(data)?;
    }
}

/// Seven bits in a byte, the lowest first.
fn number(data: &[u8], at: &mut usize) -> Option<u64> {
    let mut value = 0;
    for shift in (0..63).step_by(7) {
        let byte = *data.get(*at)?;
        *at += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}
