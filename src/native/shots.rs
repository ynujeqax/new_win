//! Pictures of the screen: which copied picture is one, and the files that are
//! made of them.
use std::{
    fs::{self, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use windows::Win32::{
    System::{DataExchange::GetClipboardOwner, SystemInformation::GetTickCount64},
    UI::Shell::FOLDERID_Screenshots,
};

/// When the keys for a picture of the screen were pressed.
static PRESSED: AtomicU64 = AtomicU64::new(0);
/// Somebody chooses the part of the screen for so long.
const CHOICE: u64 = 60_000;
const DAY: Duration = Duration::from_secs(86_400);

pub(super) fn pressed() {
    PRESSED.store(unsafe { GetTickCount64() }, Ordering::Relaxed);
}

/// Whether the picture that was just copied shows the screen. `file` is the one
/// that came with it. Only for a picture, and only once for the same keys.
pub fn fresh(file: Option<&Path>) -> bool {
    let since = PRESSED.swap(0, Ordering::Relaxed);
    let asked = since != 0 && unsafe { GetTickCount64() }.saturating_sub(since) < CHOICE;
    let owner = unsafe { GetClipboardOwner() }.unwrap_or_default();
    asked
        || file.is_some_and(clipping)
        || takes(&super::processes::identity(super::tasks::pid(owner)).and_then(|p| p.1))
}

/// Windows keeps its pictures of the screen in a folder of its own and copies
/// them from there, as a file and as a picture at once.
fn clipping(file: &Path) -> bool {
    let folder = file.parent().and_then(Path::file_name);
    folder.is_some_and(|name| name.eq_ignore_ascii_case("ScreenClip"))
}

/// The programs of Windows that take pictures of the screen.
fn takes(image: &Option<PathBuf>) -> bool {
    let name = image.as_ref().and_then(|image| image.file_stem());
    ["ScreenClippingHost", "SnippingTool", "ScreenSketch"]
        .iter()
        .any(|own| name.is_some_and(|name| name.eq_ignore_ascii_case(own)))
}

/// A file that another program can take. It stays for a day, because nobody
/// says when that program has read it.
pub fn aside(name: &str, png: &[u8]) -> io::Result<PathBuf> {
    let folder = std::env::temp_dir().join("new_win screenshots");
    aside_in(&folder, name, png)
}

fn aside_in(folder: &Path, name: &str, png: &[u8]) -> io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    for old in fs::read_dir(folder)?.flatten() {
        let changed = old.metadata().and_then(|about| about.modified());
        let age = changed.ok().and_then(|at| at.elapsed().ok());
        if age.is_some_and(|age| age > DAY) && old.path().extension().is_some_and(|e| e == "png") {
            let _ = fs::remove_file(old.path());
        }
    }
    let path = folder.join(name);
    fs::write(&path, png)?;
    Ok(path)
}

/// Into the folder of Windows for them.
pub fn save(name: &str, png: &[u8]) -> io::Result<()> {
    save_in(&super::shell::folder(&FOLDERID_Screenshots)?, name, png)
}

/// Never over another file.
fn save_in(folder: &Path, name: &str, png: &[u8]) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let stem = name.trim_end_matches(".png");
    let more = (2..100).map(|n| format!("{stem} ({n}).png"));
    for name in std::iter::once(name.to_owned()).chain(more) {
        let path = folder.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                return file.write_all(png).inspect_err(|_| {
                    let _ = fs::remove_file(&path);
                });
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_programs_of_windows_take_pictures_of_the_screen() {
        let of = |path: &str| takes(&Some(path.into()));
        assert!(of(r"C:\Windows\SystemApps\Core\screenclippinghost.exe"));
        assert!(of(r"C:\Windows\System32\SnippingTool.exe"));
        assert!(!of(r"C:\Programs\firefox.exe") && !takes(&None));
        let state = Path::new(r"C:\Users\a\AppData\Local\Packages\Core\TempState");
        assert!(clipping(&state.join(r"ScreenClip\{7834D219}.png")));
        assert!(!clipping(&state.join("ScreenClip.png")) && !clipping(Path::new("a.png")));
    }

    #[test]
    fn a_saved_picture_replaces_no_file_and_old_copies_go() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("new_win-shots-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        save_in(&root, "a.png", b"one")?;
        save_in(&root, "a.png", b"two")?;
        assert_eq!(fs::read(root.join("a.png"))?, b"one");
        assert_eq!(fs::read(root.join("a (2).png"))?, b"two");
        let long_ago = std::time::SystemTime::now() - 2 * DAY;
        fs::write(root.join("b.txt"), "")?;
        for name in ["a.png", "b.txt"] {
            let file = OpenOptions::new().write(true).open(root.join(name))?;
            file.set_modified(long_ago)?;
        }
        let path = aside_in(&root, "c.png", b"three")?;
        assert_eq!(fs::read(path)?, b"three");
        let left = |name| root.join(name).exists();
        assert!(!left("a.png") && left("a (2).png") && left("b.txt"));
        fs::remove_dir_all(&root)
    }
}
