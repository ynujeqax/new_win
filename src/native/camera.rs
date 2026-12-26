//! The programs that use a camera now. Windows writes that down for its own
//! settings. Nothing here opens a camera.
use super::{desktops::Watch, installed::Key, processes, version};
use std::path::Path;
use windows::{
    Win32::System::Registry::HKEY_CURRENT_USER,
    core::{HSTRING, PCWSTR, w},
};

const PLACE: &str =
    r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam";

/// Hears when a program takes a camera or gives it back.
pub fn watch() -> Option<Watch> {
    let place = HSTRING::from(PLACE);
    Watch::new(HKEY_CURRENT_USER, PCWSTR(place.as_ptr()))
}

/// A program that took a camera then and has not given it back.
struct Taken {
    /// The family of a package, or a path with `#` between its parts.
    program: String,
    packaged: bool,
    since: u64,
}

fn taken() -> Vec<Taken> {
    let mut found = Vec::new();
    for (place, packaged) in [
        (PLACE.into(), true),
        (format!(r"{PLACE}\NonPackaged"), false),
    ] {
        let Some(list) = Key::open(HKEY_CURRENT_USER, &HSTRING::from(&place)) else {
            continue;
        };
        found.extend(list.names().filter_map(|program| {
            let entry = HSTRING::from(format!(r"{place}\{program}"));
            let entry = Key::open(HKEY_CURRENT_USER, &entry)?;
            let since = entry.moment(w!("LastUsedTimeStart")).filter(|&t| t != 0)?;
            (entry.moment(w!("LastUsedTimeStop")) == Some(0)).then_some(Taken {
                program,
                packaged,
                since,
            })
        }));
    }
    found
}

impl Taken {
    /// Nobody writes down the end of a program that was ended by force, and it
    /// can run again since then. So this process has to be older than the use.
    fn by(&self, image: &Path, started: u64) -> bool {
        if started > self.since {
            return false;
        }
        if !self.packaged {
            let path = self.program.replace('#', r"\");
            return image.as_os_str().eq_ignore_ascii_case(path);
        }
        // The folder has the version between the name and the publisher.
        let Some((name, publisher)) = self.program.rsplit_once('_') else {
            return false;
        };
        image.iter().any(|part| {
            let rest = part.to_str().and_then(|part| part.strip_prefix(name));
            rest.is_some_and(|rest| {
                rest.starts_with('_') && rest.ends_with(&format!("_{publisher}"))
            })
        })
    }
}

/// What these programs are called.
pub fn viewers() -> Vec<String> {
    let taken = taken();
    if taken.is_empty() {
        return Vec::new();
    }
    let running = processes::names().unwrap_or_default().into_keys();
    let mut names: Vec<_> = running
        .filter_map(|pid| {
            let (started, image) = processes::identity(pid)?;
            let image = image.filter(|image| taken.iter().any(|t| t.by(image, started)))?;
            version::program_name(&image)
                .or_else(|| Some(image.file_stem()?.to_string_lossy().into_owned()))
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_process_from_before_the_use_still_has_the_camera() {
        let taken = |program: &str, packaged| Taken {
            program: program.into(),
            packaged,
            since: 100,
        };
        let zoom = Path::new(r"C:\Program Files\Zoom\bin\Zoom.exe");
        let plain = taken("C:#Program Files#Zoom#bin#zoom.exe", false);
        assert!(plain.by(zoom, 100) && plain.by(zoom, 7));
        assert!(!plain.by(zoom, 101), "started again after it was ended");
        assert!(!plain.by(Path::new(r"D:\Zoom.exe"), 7));
        let app = r"C:\Program Files\WindowsApps\Microsoft.WindowsCamera_2024.1_x64__8wekyb3d8bbwe";
        let app = Path::new(app).join("WindowsCamera.exe");
        assert!(taken("Microsoft.WindowsCamera_8wekyb3d8bbwe", true).by(&app, 7));
        for other in [
            "Microsoft.Windows_8wekyb3d8bbwe",
            "Microsoft.WindowsCamera_x",
            "x",
        ] {
            assert!(!taken(other, true).by(&app, 7), "{other}");
        }
    }
}
