//! What a Files window tells other windows and the taskbar about its
//! transfers. It lives as a property of the window, so it goes with it.
use super::Task;
use crate::native::tasks::Surface;
use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::*,
    },
    core::{HSTRING, PCWSTR, w},
};

const NAME: PCWSTR = w!("new_win.Transfers");
/// A hidden label inside the window. Its text can be read from another
/// process without waiting for this one.
const LABEL: PCWSTR = w!("new_win.Transfers.Details");
/// Files windows take it as a request to pause (1) or resume (0).
pub const PAUSE: u32 = WM_APP + 47;
/// Files windows take it as a request to show the page of transfers.
pub const SHOW: u32 = WM_APP + 48;
/// More are only counted.
const DESCRIBED: usize = 8;
const PAUSED: usize = 1 << 16;
const ASKING: usize = 1 << 17;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Signal {
    /// Unfinished transfers, at least one.
    pub active: u8,
    /// How much of all of them is done, of ten thousand.
    pub share: u16,
    /// Nothing moves until the user resumes it.
    pub paused: bool,
    /// The user has to choose something.
    pub asking: bool,
}

/// One unfinished transfer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detail {
    /// Tells more than `moving`, which is false for archives.
    pub task: Task,
    pub moving: bool,
    /// Files and folders, zero until they are counted.
    pub items: usize,
    /// Names of the folders without their paths.
    pub from: String,
    pub to: String,
}

impl Signal {
    fn pack(self) -> usize {
        usize::from(self.active.max(1)) << 24
            | usize::from(self.share.min(10_000))
            | if self.paused { PAUSED } else { 0 }
            | if self.asking { ASKING } else { 0 }
    }

    /// Any program can set a property, so nothing here is taken for granted.
    fn unpack(value: usize) -> Option<Self> {
        let active = (value >> 24) as u8;
        (active > 0).then_some(Self {
            active,
            share: (value as u16).min(10_000),
            paused: value & PAUSED != 0,
            asking: value & ASKING != 0,
        })
    }
}

pub fn publish(window: HWND, signal: Option<Signal>) {
    unsafe {
        match signal {
            Some(signal) => {
                let _ = SetPropW(window, NAME, Some(HANDLE(signal.pack() as *mut _)));
            }
            None => {
                let _ = RemovePropW(window, NAME);
            }
        }
    }
}

pub fn read(window: HWND) -> Option<Signal> {
    Signal::unpack(unsafe { GetPropW(window, NAME) }.0 as usize)
}

/// Tells what the transfers of this window do.
pub fn describe(window: HWND, details: &[Detail]) {
    let text: String = details
        .iter()
        .take(DESCRIBED)
        .map(|d| {
            let (moving, task) = (u8::from(d.moving), d.task as u8);
            format!("{moving}|{}|{}|{}|{task}\n", d.items, d.from, d.to)
        })
        .collect();
    unsafe {
        let mut label = HWND(GetPropW(window, LABEL).0);
        if label.is_invalid() {
            let made = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                WS_CHILD,
                0,
                0,
                0,
                0,
                Some(window),
                None,
                None,
                None,
            );
            let Ok(made) = made else { return };
            label = made;
            let _ = SetPropW(window, LABEL, Some(HANDLE(label.0)));
        }
        let _ = SetWindowTextW(label, &HSTRING::from(text));
    }
}

/// The first unfinished transfers of a window, in the order of their start.
/// Empty when the window tells nothing.
pub fn details(window: HWND) -> Vec<Detail> {
    let mut text = vec![0; 8192];
    let len = unsafe {
        let label = HWND(GetPropW(window, LABEL).0);
        if label.is_invalid() || GetParent(label).ok() != Some(window) {
            return Vec::new();
        }
        InternalGetWindowText(label, &mut text)
    };
    let text = String::from_utf16_lossy(&text[..len.max(0) as usize]);
    let one = |line: &str| {
        // Names of folders cannot have this sign.
        let mut parts = line.split('|');
        Some(Detail {
            moving: parts.next()? == "1",
            items: parts.next()?.parse().ok()?,
            from: parts.next()?.into(),
            to: parts.next()?.into(),
            task: match parts.next() {
                Some("1") => Task::Extract,
                Some("2") => Task::Pack,
                Some("4") => Task::Check,
                _ => Task::Files,
            },
        })
    };
    text.lines().filter_map(one).take(DESCRIBED).collect()
}

/// Asks a window to pause or resume all its transfers. It answers later with
/// its signal. Transfers that wait for a choice go on waiting.
pub fn pause(window: HWND, pause: bool) {
    let _ = unsafe { PostMessageW(Some(window), PAUSE, WPARAM(pause.into()), LPARAM(0)) };
}

/// Files windows with unfinished transfers, also those the user has closed.
pub fn windows() -> Vec<(HWND, Signal)> {
    let mut found = Vec::new();
    let mut last = None;
    // The order can change meanwhile, so the walk has a limit.
    for _ in 0..256 {
        let next = unsafe { FindWindowExW(None, last, Surface::Files.class(), None) };
        let Ok(window) = next else { break };
        found.extend(read(window).map(|signal| (window, signal)));
        last = Some(window);
    }
    found
}

/// Shows a window of another process again, with the page of transfers.
pub fn bring_back(window: HWND) {
    unsafe {
        let command = if IsIconic(window).as_bool() {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        let _ = PostMessageW(Some(window), SHOW, WPARAM(0), LPARAM(0));
        let _ = ShowWindowAsync(window, command);
        let _ = SetForegroundWindow(window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_can_be_read_until_the_transfers_end() {
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        }
        .unwrap();
        assert!(details(window).is_empty());
        let one = |items, from: &str| Detail {
            moving: items == 2,
            task: if items == 2 {
                Task::Pack
            } else {
                Task::Extract
            },
            items,
            from: from.into(),
            to: "Доставка".into(),
        };
        let all = [one(6, "Renders & more"), one(2, "D:")];
        describe(window, &all);
        assert_eq!(details(window), all);
        describe(window, &[]);
        assert!(details(window).is_empty());
        unsafe { DestroyWindow(window) }.unwrap();
    }

    #[test]
    fn a_signal_survives_the_way_and_foreign_values_do_no_harm() {
        let signal = Signal {
            active: 3,
            share: 6_412,
            paused: false,
            asking: true,
        };
        assert_eq!(Signal::unpack(signal.pack()), Some(signal));
        assert_eq!(Signal::unpack(0), None);
        assert_eq!(Signal::unpack(usize::MAX).unwrap().share, 10_000);
    }
}
