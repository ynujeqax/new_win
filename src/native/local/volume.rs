//! Capacity for a visible drive card. Never enumerate the drive or follow a
//! mapped network path to obtain a summary.
use windows::{
    Win32::{
        Storage::FileSystem::{
            GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeInformationW,
            GetVolumeNameForVolumeMountPointW, QueryDosDeviceW,
        },
        System::{
            Diagnostics::Debug::{
                GetThreadErrorMode, SEM_FAILCRITICALERRORS, SetThreadErrorMode, THREAD_ERROR_MODE,
            },
            WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE},
        },
    },
    core::PCWSTR,
};

// Accept only direct disk volume mappings. In particular, don't treat SUBST,
// redirectors or a previous mapping in a MULTI_SZ as local storage.
fn direct_volume(target: &[u16]) -> bool {
    let Some(end) = target.iter().position(|&v| v == 0) else {
        return false;
    };
    let Ok(name) = String::from_utf16(&target[..end]) else {
        return false;
    };
    name.strip_prefix(r"\Device\HarddiskVolume")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
}

fn mapping(letter: u8) -> Option<[u16; 64]> {
    let device = [u16::from(letter), u16::from(b':'), 0];
    let mut target = [0; 512];
    let size = unsafe { QueryDosDeviceW(PCWSTR(device.as_ptr()), Some(&mut target)) };
    if !direct_volume(target.get(..size as usize)?) {
        return None;
    }
    let root = [device[0], device[1], u16::from(b'\\'), 0];
    let mut volume = [0; 64];
    unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(root.as_ptr()), &mut volume) }.ok()?;
    Some(volume)
}

/// A disk of the computer, a stick or a memory card.
fn attached(volume: PCWSTR) -> bool {
    let kind = unsafe { GetDriveTypeW(volume) };
    matches!(kind, DRIVE_FIXED | DRIVE_REMOVABLE)
}

fn query(letter: u8) -> Option<(u64, u64)> {
    let volume = mapping(letter)?;
    let name = PCWSTR(volume.as_ptr());
    if !attached(name) {
        return None;
    }
    let (mut available, mut total) = (0, 0);
    // Both counts refer to the caller, including any per-user quota.
    unsafe { GetDiskFreeSpaceExW(name, Some(&mut available), Some(&mut total), None) }.ok()?;
    (total != 0 && available <= total && mapping(letter)? == volume).then_some((available, total))
}

fn name(letter: u8) -> Option<String> {
    let volume = mapping(letter)?;
    let name = PCWSTR(volume.as_ptr());
    if !attached(name) {
        return None;
    }
    let mut label = [0; 261];
    unsafe { GetVolumeInformationW(name, Some(&mut label), None, None, None, None) }.ok()?;
    let end = label.iter().position(|&c| c == 0)?;
    let text = String::from_utf16_lossy(&label[..end]).trim().to_owned();
    (!text.is_empty() && mapping(letter)? == volume).then_some(text)
}

/// Available and total bytes for the current user on a local volume, also on a
/// stick or a card. Call on a worker thread. Unknown devices and failed queries
/// yield no estimate.
pub fn volume_space(letter: u8) -> Option<(u64, u64)> {
    quietly(letter, query)
}

/// The name the user gave to a local volume. Call on a worker thread.
pub fn volume_name(letter: u8) -> Option<String> {
    quietly(letter, name)
}

/// An empty card reader must not open a system message.
fn quietly<T>(letter: u8, ask: impl FnOnce(u8) -> Option<T>) -> Option<T> {
    if !letter.is_ascii_uppercase() {
        return None;
    }
    let old = THREAD_ERROR_MODE(unsafe { GetThreadErrorMode() });
    let quiet = THREAD_ERROR_MODE(old.0 | SEM_FAILCRITICALERRORS.0);
    unsafe { SetThreadErrorMode(quiet, None) }.ok()?;
    let result = ask(letter);
    let _ = unsafe { SetThreadErrorMode(old, None) };
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_only_the_current_direct_disk_mapping() {
        let check = |s: &str| direct_volume(&s.encode_utf16().collect::<Vec<_>>());
        assert!(check("\\Device\\HarddiskVolume12\0\0"));
        for mapping in [
            "\\Device\\Mup\\host\\folder\0\\Device\\HarddiskVolume1\0",
            "\\Device\\LanmanRedirector\\server\0",
            "\\??\\C:\\folder\0",
            "\\Device\\CdRom0\0",
            "\\Device\\HarddiskVolume\0",
            "\\Device\\HarddiskVolume1\\folder\0",
            "\\Device\\HarddiskVolume1",
            "",
        ] {
            assert!(!check(mapping));
        }
        assert_eq!(volume_space(b'\\'), None);
        assert_eq!(volume_space(0), None);
        assert_eq!(volume_name(b'c'), None);
    }

    #[test]
    #[ignore = "reads the capacity of the local temporary volume"]
    fn live_space_on_temp_volume() {
        use std::path::{Component, Prefix};
        let temp = std::env::temp_dir();
        let Some(Component::Prefix(p)) = temp.components().next() else {
            panic!()
        };
        let Prefix::Disk(letter) = p.kind() else {
            panic!()
        };
        let before = unsafe { GetThreadErrorMode() };
        let (free, total) = volume_space(letter).expect("local volume required");
        assert!(free <= total && total > 0);
        assert_eq!(before, unsafe { GetThreadErrorMode() });
    }
}
