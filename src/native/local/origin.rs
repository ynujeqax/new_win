//! Whether a file is the one that somebody wanted to download: where it came
//! from, and its checksum.
use super::*;
use std::io::Read;
use windows::{Win32::Security::Cryptography::*, core::Owned};

/// Windows keeps beside a downloaded file where it came from.
const ZONE: &str = ":Zone.Identifier";
/// The internet. Bigger numbers are trusted even less.
const INTERNET: u32 = 3;

fn note(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(ZONE);
    name.into()
}

/// The name of the site, or nothing when only the internet is known.
fn site(note: &str) -> Option<String> {
    let value = |key: &str| {
        let mut lines = note.lines().filter_map(|line| line.split_once('='));
        let (_, value) = lines.find(|(name, _)| name.trim().eq_ignore_ascii_case(key))?;
        Some(value.trim())
    };
    let zone = value("ZoneId")?.parse::<u32>().ok()?;
    if zone < INTERNET {
        return None;
    }
    let host = |address: &str| {
        let (_, rest) = address.split_once("://")?;
        let host = rest.split(['/', '?', '#', '\\']).next()?;
        let host = host.rsplit('@').next()?.split(':').next()?;
        let good = |c: char| c.is_alphanumeric() || matches!(c, '.' | '-');
        (!host.is_empty() && host.len() <= 253 && host.chars().all(good)).then(|| host.to_owned())
    };
    let named = value("HostUrl").and_then(host);
    Some(
        named
            .or_else(|| value("ReferrerUrl").and_then(host))
            .unwrap_or_default(),
    )
}

/// None for a file of this computer.
pub fn origin(path: &Path) -> Option<String> {
    let mut text = Vec::new();
    let file = File::open(note(path)).ok()?;
    file.take(0x1_0000).read_to_end(&mut text).ok()?;
    site(&String::from_utf8_lossy(&text))
}

/// Windows no longer warns about this file. Its contents stay the same.
pub fn trust(item: &crate::start::paths::Item) -> io::Result<()> {
    item.verify().map_err(|_| io::ErrorKind::InvalidData)?;
    match std::fs::remove_file(note(item.path())) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// SHA-256 of the whole file as it is written on sites. `told` hears how many
/// bytes were read and says whether to go on.
pub fn checksum(
    item: &crate::start::paths::Item,
    told: impl FnMut(u64) -> bool,
) -> io::Result<String> {
    let hash = read_item(item, |file| hash(file, told))?;
    Ok(hash.map(|byte| format!("{byte:02x}")).concat())
}

/// At each end of a file, enough to tell most files of one size apart.
pub const END: u64 = 64 << 10;

/// SHA-256 of a file that is on this computer. With `ends`, only of its first
/// and last part.
pub fn digest(path: &Path, ends: bool, go: impl Fn() -> bool) -> io::Result<[u8; 32]> {
    let mut file = contents::open(path)?;
    if !ends || file.metadata()?.len() <= 2 * END {
        return hash(file, |_| go());
    }
    let mut first = vec![0; END as usize];
    file.read_exact(&mut first)?;
    io::Seek::seek(&mut file, io::SeekFrom::End(-(END as i64)))?;
    hash(first.chain(file), |_| go())
}

pub(crate) fn hash(mut from: impl Read, mut told: impl FnMut(u64) -> bool) -> io::Result<[u8; 32]> {
    let mut part = vec![0; 1 << 20];
    let mut hash = [0; 32];
    let mut read = 0;
    unsafe {
        let mut made = BCRYPT_HASH_HANDLE::default();
        BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut made, None, None, 0).ok()?;
        let made = Owned::new(made);
        loop {
            if !told(read) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            match from.read(&mut part)? {
                0 => break,
                n => {
                    BCryptHashData(*made, &part[..n], 0).ok()?;
                    read += n as u64;
                }
            }
        }
        BCryptFinishHash(*made, &mut hash, 0).ok()?;
    }
    Ok(hash)
}

/// Whether the text has this sum. None if it has no sum at all.
pub fn same_sum(sum: &str, text: &str) -> Option<bool> {
    let mut sums = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| word.len() == 64 && word.bytes().all(|b| b.is_ascii_hexdigit()))
        .peekable();
    sums.peek()?;
    Some(sums.any(|word| word.eq_ignore_ascii_case(sum)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_downloaded_file_names_its_site_until_it_is_trusted() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-origin-{}", std::process::id()));
        fs::create_dir_all(&root)?;
        let path = root.join("a.txt");
        fs::write(&path, "abc")?;
        assert_eq!(origin(&path), None);
        let text = "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://a.example/x\r\n";
        let host = "HostUrl=https://me:secret@files.example.org:8443/a.txt?b=1\r\n";
        fs::write(note(&path), format!("{text}{host}"))?;
        assert_eq!(origin(&path).as_deref(), Some("files.example.org"));
        fs::write(note(&path), text)?;
        assert_eq!(origin(&path).as_deref(), Some("a.example"));
        assert_eq!(
            site("ZoneId=3\nHostUrl=about:internet").as_deref(),
            Some("")
        );
        assert_eq!(site("ZoneId=1\nHostUrl=https://home"), None);
        assert_eq!(site("HostUrl=https://home"), None);

        let item = crate::start::paths::Query::parse(path.to_str().unwrap());
        let item = item.unwrap().unwrap().resolve().unwrap();
        // The known sum of these three letters.
        let known = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let sum = checksum(&item, |_| true)?;
        assert_eq!(sum, known);
        let stopped = checksum(&item, |_| false).unwrap_err();
        assert_eq!(stopped.kind(), io::ErrorKind::Interrupted);
        let copied = format!("SHA256: {}  a.txt", known.to_uppercase());
        assert_eq!(same_sum(&sum, &copied), Some(true));
        assert_eq!(same_sum(&sum, &known.replace('b', "c")), Some(false));
        assert_eq!(same_sum(&sum, "abc"), None);

        trust(&item)?;
        assert!(origin(&path).is_none() && fs::read(&path)? == b"abc");
        trust(&item)?;
        fs::remove_dir_all(root)
    }
}
