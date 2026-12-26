//! The tabs of the windows that were closed last. Another window can open them
//! again.
use crate::storage::{PrivateStore, Saved, Shared, in_use};
use std::{
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    time::Duration,
};

/// So many windows and tabs of one are kept, the newest ones.
const WINDOWS: usize = 8;
const TABS: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    /// The one that was on the screen.
    pub front: bool,
    /// How many of the panes are on the left side.
    pub left: usize,
    /// Their folders. One without a path is a page of Files.
    pub panes: Vec<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Windows(Vec<Vec<Tab>>);

const HEADER: &str = "new_win.tabs.v1";

impl Saved for Windows {
    const FILE: PrivateStore<Self> = PrivateStore {
        name: "tabs.v1",
        lock: "tabs.lock",
        limit: 1024 * 1024,
        encode,
        decode,
    };
}

/// A window begins with an empty line. No name of a file has a tab or a new line.
fn encode(data: &Windows) -> String {
    let mut text = format!("{HEADER}\n");
    for window in &data.0 {
        text.push('\n');
        for tab in window {
            text += &format!("{}{}", if tab.front { "*" } else { "" }, tab.left);
            for pane in &tab.panes {
                text.push('\t');
                text += &pane.to_string_lossy();
            }
            text.push('\n');
        }
    }
    text
}

fn decode(bytes: &[u8]) -> io::Result<Windows> {
    let pane = |text: &str| {
        let path = PathBuf::from(text);
        (path.as_os_str().is_empty() || path.is_absolute()).then_some(path)
    };
    let tab = |line: &str| {
        let mut parts = line.split('\t');
        let left = parts.next()?;
        let tab = Tab {
            front: left.starts_with('*'),
            left: left.trim_start_matches('*').parse().ok()?,
            panes: parts.map(pane).collect::<Option<_>>()?,
        };
        matches!(
            (tab.panes.len(), tab.left),
            (1 | 2, 1) | (3, 1 | 2) | (4, 2)
        )
        .then_some(tab)
    };
    let read = |text: &str| {
        let mut windows = Vec::new();
        for line in text.lines().skip(1) {
            if line.is_empty() {
                windows.push(Vec::new());
            } else {
                windows.last_mut()?.push(tab(line)?);
            }
        }
        let fits =
            windows.len() <= WINDOWS && windows.iter().all(|w| (1..=TABS).contains(&w.len()));
        let windows = Windows(windows);
        // Also checks the header and that nothing was left out.
        (fits && encode(&windows) == text).then_some(windows)
    };
    let text = std::str::from_utf8(bytes).ok();
    text.and_then(read).ok_or(ErrorKind::InvalidData.into())
}

/// Whether there is something to take.
pub fn any(directory: &Path) -> bool {
    fs::exists(directory.join(Windows::FILE.name)).unwrap_or(false)
}

/// Several windows can close at once, so a file in use is asked for again.
pub fn keep(directory: &Path, mut tabs: Vec<Tab>) -> io::Result<()> {
    tabs.truncate(TABS);
    let mut tries = 0;
    loop {
        match add(directory, &tabs) {
            Err(e) if tries < 50 && in_use(&e) => std::thread::sleep(Duration::from_millis(10)),
            done => return done,
        }
        tries += 1;
    }
}

fn add(directory: &Path, tabs: &[Tab]) -> io::Result<()> {
    let file = Shared::<Windows>::new(directory.to_owned());
    file.change(|windows| {
        // After the end of a session a window can still be asked to close.
        if windows.0.last().is_none_or(|last| last != tabs) {
            windows.0.push(tabs.to_owned());
        }
        let old = windows.0.len().saturating_sub(WINDOWS);
        windows.0.drain(..old);
    })
    .map(drop)
}

/// The tabs of the newest window, which are then forgotten.
pub fn take(directory: &Path) -> io::Result<Vec<Tab>> {
    let file = Shared::<Windows>::new(directory.to_owned());
    let mut windows = file.load()?;
    let tabs = windows.0.pop().unwrap_or_default();
    // The last one also takes the file with it.
    if windows.0.is_empty() {
        file.clear(windows)?;
    } else {
        file.save(&windows)?;
    }
    Ok(tabs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(names: &[&str]) -> Tab {
        Tab {
            front: names.len() == 2,
            left: names.len().div_ceil(2),
            panes: names.iter().map(PathBuf::from).collect(),
        }
    }

    #[test]
    fn the_newest_window_comes_back_first_and_only_once() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-last-tabs-{}", std::process::id()));
        assert!(!any(&root) && take(&root)?.is_empty());
        let first = vec![tab(&[r"C:\"]), tab(&["", r"D:\Тека 🧭"])];
        let second = vec![tab(&[r"C:\a", r"\\server\share\b", r"C:\c"])];
        keep(&root, first.clone())?;
        keep(&root, second.clone())?;
        keep(&root, second.clone())?;
        assert!(any(&root));
        assert_eq!(take(&root)?, second);
        assert_eq!(take(&root)?, first);
        assert!(!any(&root));

        for n in 0..WINDOWS + 2 {
            keep(&root, vec![tab(&[&format!(r"C:\{n}")]); TABS + 1])?;
        }
        let newest = take(&root)?;
        assert_eq!(newest.len(), TABS);
        assert_eq!(newest[0], tab(&[&format!(r"C:\{}", WINDOWS + 1)]));

        fs::write(root.join(Windows::FILE.name), "damaged")?;
        assert!(take(&root).is_err());
        keep(&root, first.clone())?;
        assert_eq!(take(&root)?, first);

        // A file that somebody holds for a moment is not a damaged one.
        keep(&root, first.clone())?;
        let held = {
            use std::os::windows::fs::OpenOptionsExt;
            let file = root.join(Windows::FILE.name);
            fs::File::options().read(true).share_mode(0).open(file)?
        };
        assert!(add(&root, &second).is_err());
        drop(held);
        assert_eq!(take(&root)?, first);

        // Every window that closes at the same time is kept.
        let close = |n| {
            let root = root.clone();
            std::thread::spawn(move || keep(&root, vec![tab(&[&format!(r"C:\{n}")])]))
        };
        for window in [0, 1, 2, 3].map(close) {
            window.join().unwrap()?;
        }
        let mut kept: Vec<_> = (0..4).map_while(|_| take(&root).ok()).flatten().collect();
        kept.sort_by(|a, b| a.panes.cmp(&b.panes));
        assert_eq!(kept, [0, 1, 2, 3].map(|n| tab(&[&format!(r"C:\{n}")])));
        fs::remove_dir_all(root)
    }

    #[test]
    fn a_strange_file_is_refused() {
        for lines in ["1\tC:\\a", "\n", "\n1\ta", "\n3\tC:\\a", "\n1\tC:\\a\tx"] {
            let text = format!("{HEADER}\n{lines}\n");
            assert!(decode(text.as_bytes()).is_err(), "{lines}");
        }
    }
}
