//! The program that owns the active window, and those that have one at all.
//! Titles are not read.
use super::{processes, tasks};
use std::{collections::HashMap, path::PathBuf};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM},
        Graphics::Dwm::{DWM_CLOAKED_SHELL, DWMWA_CLOAKED, DwmGetWindowAttribute},
        UI::WindowsAndMessaging::*,
    },
    core::BOOL,
};

/// The frame of a Store app belongs to Windows, its content to the app.
const FRAME: &str = "ApplicationFrameWindow";

fn owner(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

unsafe extern "system" fn hosted(window: HWND, data: LPARAM) -> BOOL {
    let pair = unsafe { &mut *(data.0 as *mut (u32, u32)) };
    pair.1 = owner(window);
    // Stop at the first window that does not belong to the host.
    BOOL::from(pair.1 == pair.0)
}

fn guest(frame: HWND, host: u32) -> u32 {
    let mut pair = (host, host);
    unsafe {
        let _ = EnumChildWindows(Some(frame), Some(hosted), LPARAM(&raw mut pair as isize));
    }
    pair.1
}

/// None while the computer is locked or when nothing is active.
pub fn program() -> Option<PathBuf> {
    let window = unsafe { GetForegroundWindow() };
    if window.is_invalid() {
        return None;
    }
    let pid = owner(window);
    let image = processes::identity(pid)?.1?;
    let named = |name: &str| {
        image
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
    };
    if named("LockApp.exe") {
        return None;
    }
    if named("ApplicationFrameHost.exe") {
        return processes::identity(guest(window, pid))?.1;
    }
    Some(image)
}

/// The processes with a window that a person can switch to, and whether Windows
/// has waited too long for one of them to answer.
pub fn windows() -> HashMap<u32, bool> {
    let mut found = HashMap::new();
    unsafe {
        let _ = EnumWindows(Some(with_window), LPARAM(&raw mut found as isize));
    }
    found
}

unsafe extern "system" fn with_window(window: HWND, context: LPARAM) -> BOOL {
    // EnumWindows calls this on the same thread, while `found` waits above.
    let found = unsafe { &mut *(context.0 as *mut HashMap<u32, bool>) };
    let mut class = [0u16; 64];
    let len = unsafe { GetClassNameW(window, &mut class) };
    let class = String::from_utf16_lossy(&class[..len.max(0) as usize]);
    let mut cloaked = 0u32;
    unsafe {
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
    }
    // A Store app that waits in the background keeps a window that nobody sees.
    // The window of another program may only be on another desktop.
    let store = matches!(&*class, FRAME | "Windows.UI.Core.CoreWindow");
    let away = cloaked == DWM_CLOAKED_SHELL && !store;
    // Windows puts a Ghost of its own over a window that does not answer.
    let system = matches!(
        &*class,
        "Ghost" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Progman" | "WorkerW"
    );
    if (cloaked == 0 || away) && !system && tasks::listed(window) {
        let owner = owner(window);
        let owner = if class == FRAME {
            guest(window, owner)
        } else {
            owner
        };
        *found.entry(owner).or_default() |= unsafe { IsHungAppWindow(window) }.as_bool();
    }
    BOOL(1)
}

#[cfg(test)]
#[test]
fn an_active_program_has_a_window() {
    // A locked or remote desktop has none.
    let active = unsafe { GetForegroundWindow() };
    if !active.is_invalid() && tasks::listed(active) {
        let windows = windows();
        assert!(!windows.is_empty() && !windows.contains_key(&0));
    }
}

#[cfg(test)]
#[test]
fn an_active_program_has_a_full_path() {
    // A locked or remote desktop has none.
    if let Some(path) = program() {
        assert!(path.is_absolute());
    }
}
