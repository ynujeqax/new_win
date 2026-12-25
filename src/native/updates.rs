//! When Windows itself was last updated, and whether it waits for a restart to
//! finish. The date that Windows Update keeps also moves with every app of the
//! Store, so the installed packages of Windows are asked. Nothing is started.
use super::{events, installed::Key, machine::number};
use windows::Win32::{Foundation::FILETIME, System::Registry::HKEY_LOCAL_MACHINE};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Updates {
    /// In seconds since 1970. None when no update is known.
    pub last: Option<u64>,
    /// An update is ready and waits for a restart.
    pub restart: bool,
}

const PACKAGES: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\Packages";
/// These keys exist only while a restart is needed.
const WAITING: [&str; 2] = [
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired",
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending",
];

/// The other packages are the parts of Windows and its languages.
fn is_update(package: &str) -> bool {
    package.starts_with("Package_for_")
}

/// When this package was installed. One that a later package replaced, or that
/// is not in use yet, does not count.
fn installed(package: &str) -> Option<u64> {
    const INSTALLED: u32 = 0x70;
    let path = format!(r"{PACKAGES}\{package}");
    let of = |name| number(&path, name);
    let time = FILETIME {
        dwLowDateTime: of("InstallTimeLow")?,
        dwHighDateTime: of("InstallTimeHigh")?,
    };
    let at = events::seconds(time);
    (of("CurrentState")? == INSTALLED && at > 0.0).then_some(at as u64)
}

pub fn read() -> Updates {
    let exists = |path: &str| Key::open(HKEY_LOCAL_MACHINE, &path.into()).is_some();
    let packages = Key::open(HKEY_LOCAL_MACHINE, &PACKAGES.into());
    let last = packages.and_then(|key| {
        let names = key.names().filter(|name| is_update(name));
        names.filter_map(|name| installed(&name)).max()
    });
    Updates {
        last,
        restart: WAITING.into_iter().any(exists),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_of_windows_is_no_update() {
        assert!(is_update(
            "Package_for_RollupFix~31bf3856ad364e35~amd64~~26100.10253.1.1"
        ));
        assert!(!is_update(
            "Microsoft-Windows-Foundation-Package~31bf3856ad364e35~amd64~~10.0.26100.1"
        ));
    }

    #[test]
    fn the_last_update_of_this_computer_is_in_the_past() {
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        assert!(read().last.is_none_or(|at| at <= now));
    }
}
