//! What this computer is. No serial numbers or other identifiers are read.
use std::time::Duration;
use windows::{
    Win32::{
        Foundation::{ERROR_SUCCESS, HLOCAL},
        System::{Power::*, Registry::*, SystemInformation::*},
    },
    core::{HSTRING, Owned, PCWSTR},
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Machine {
    pub windows: Option<String>,
    /// For example "24H2 (26100.10253)".
    pub version: Option<String>,
    pub processor: Option<String>,
    pub logical_processors: usize,
    pub board: Option<String>,
    pub firmware: Option<String>,
    /// Installed modules, including the part reserved for hardware.
    pub installed_memory: Option<u64>,
    pub uptime: Duration,
    /// Of Windows itself, not of this program.
    pub architecture: Option<String>,
    /// For example "C:\Windows".
    pub folder: Option<String>,
    /// When this Windows was installed, in seconds since 1970.
    pub installed: Option<u64>,
    /// A shutdown keeps the kernel for a faster start, so the uptime goes on.
    pub fast_startup: Option<bool>,
    /// The name of the power plan.
    pub power_plan: Option<String>,
}

const VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
const PROCESSOR: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
const ENVIRONMENT: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
const BOARD: &str = r"HARDWARE\DESCRIPTION\System\BIOS";
const POWER: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Power";

pub(super) fn text(path: &str, name: &str) -> Option<String> {
    let mut data = [0u16; 512];
    let mut size = size_of_val(&data) as u32;
    let (path, name) = (HSTRING::from(path), HSTRING::from(name));
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(path.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if code != ERROR_SUCCESS {
        return None;
    }
    let value = String::from_utf16_lossy(&data[..size as usize / 2]);
    let value = value.trim_matches(['\0', ' ']);
    (!value.is_empty()).then(|| value.to_owned())
}

pub(super) fn number(path: &str, name: &str) -> Option<u32> {
    number_of(HKEY_LOCAL_MACHINE, path, name)
}

pub(super) fn number_of(root: HKEY, path: &str, name: &str) -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4;
    let (path, name) = (HSTRING::from(path), HSTRING::from(name));
    let code = unsafe {
        RegGetValueW(
            root,
            PCWSTR(path.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    (code == ERROR_SUCCESS).then_some(value)
}

/// Whether Windows may count which programs are opened. The user decides that
/// in its settings about privacy. Test builds do not depend on this computer.
pub fn counts_launches() -> bool {
    let key = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
    cfg!(any(test, feature = "test-profile"))
        || number_of(HKEY_CURRENT_USER, key, "Start_TrackProgs") != Some(0)
}

/// The registry still says Windows 10 on Windows 11.
fn product(name: String, build: Option<u32>) -> String {
    if build.is_some_and(|b| b >= 22_000) {
        name.replacen("Windows 10", "Windows 11", 1)
    } else {
        name
    }
}

fn pair(first: Option<String>, second: Option<String>) -> Option<String> {
    match (first, second) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (a, b) => a.or(b),
    }
}

pub(super) fn build() -> Option<u32> {
    text(VERSION, "CurrentBuildNumber")?.parse().ok()
}

/// Its name in the language of Windows.
fn power_plan() -> Option<String> {
    let mut plan = std::ptr::null_mut();
    unsafe { PowerGetActiveScheme(None, &mut plan) }.ok().ok()?;
    let plan = unsafe { Owned::new(HLOCAL(plan.cast())) };
    let mut name = [0u8; 512];
    let mut size = name.len() as u32;
    let to = Some(name.as_mut_ptr());
    unsafe { PowerReadFriendlyName(None, Some(plan.0.cast()), None, None, to, &mut size) }
        .ok()
        .ok()?;
    let (name, _) = name.get(..size as usize)?.as_chunks();
    let name: Vec<_> = name.iter().map(|b| u16::from_le_bytes(*b)).collect();
    let name = String::from_utf16_lossy(&name);
    let name = name.trim_matches(['\0', ' ']);
    (!name.is_empty()).then(|| name.to_owned())
}

/// The usual speed of the first processor, as Windows measured it at its start.
pub(super) fn megahertz() -> Option<u32> {
    number(PROCESSOR, "~MHz").filter(|&n| n > 0)
}

pub fn uptime() -> Duration {
    Duration::from_millis(unsafe { GetTickCount64() })
}

pub fn read() -> Machine {
    let build = text(VERSION, "CurrentBuildNumber");
    let exact = build.as_ref().map(|b| match number(VERSION, "UBR") {
        Some(revision) => format!("({b}.{revision})"),
        None => format!("({b})"),
    });
    let mut kilobytes = 0;
    let installed = unsafe { GetPhysicallyInstalledSystemMemory(&mut kilobytes) };
    Machine {
        windows: text(VERSION, "ProductName")
            .map(|name| product(name, build.and_then(|b| b.parse().ok()))),
        version: pair(text(VERSION, "DisplayVersion"), exact),
        processor: text(PROCESSOR, "ProcessorNameString"),
        logical_processors: std::thread::available_parallelism().map_or(0, usize::from),
        board: pair(
            text(BOARD, "BaseBoardManufacturer"),
            text(BOARD, "BaseBoardProduct"),
        ),
        firmware: text(BOARD, "BIOSVersion"),
        installed_memory: installed.is_ok().then_some(kilobytes * 1024),
        uptime: uptime(),
        architecture: text(ENVIRONMENT, "PROCESSOR_ARCHITECTURE")
            .map(|name| name.replace("AMD64", "x64")),
        folder: std::env::var("SystemRoot").ok(),
        installed: number(VERSION, "InstallDate").map(u64::from),
        fast_startup: number(POWER, "HiberbootEnabled").map(|n| n != 0),
        power_plan: power_plan(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_11_is_not_called_windows_10() {
        let name = || "Windows 10 Pro".to_owned();
        assert_eq!(product(name(), Some(26_100)), "Windows 11 Pro");
        assert_eq!(product(name(), Some(19_045)), "Windows 10 Pro");
        assert_eq!(pair(None, Some("x".into())), Some("x".into()));
        assert_eq!(pair(None, None), None);
    }

    #[test]
    fn this_computer_has_a_version_and_a_processor() {
        let machine = read();
        assert!(machine.windows.unwrap().starts_with("Windows"));
        assert!(machine.version.is_some() && machine.processor.is_some());
        assert!(machine.architecture.is_some() && machine.folder.is_some());
        assert!(machine.logical_processors > 0 && !machine.uptime.is_zero());
    }
}
