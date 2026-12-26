//! Whether anybody can see the window. While it is on another desktop of
//! Windows, or while the display is off, the pages rest as in a minimized one.
//! The last minute is still measured, so its charts have no holes afterwards.
use super::*;
use std::cell::Cell;
use windows::Win32::{
    Foundation::*,
    Graphics::Dwm::{DWM_CLOAKED_SHELL, DWMWA_CLOAKED, DwmGetWindowAttribute},
    System::{
        Power::{POWERBROADCAST_SETTING, RegisterPowerSettingNotification},
        SystemServices::GUID_SESSION_DISPLAY_STATUS,
        Threading::GetCurrentThreadId,
    },
    UI::{Accessibility::*, Shell::*},
};

thread_local! {
    static DARK: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn unseen(win: &Window) -> bool {
    // Measurements run on a desktop that is never shown, and are about a window
    // that somebody sees.
    if cfg!(all(feature = "test-profile", not(test)))
        && std::env::var_os("NEW_WIN_TEST_UNSEEN").is_none()
    {
        return win.minimized();
    }
    let mut cloak = 0u32;
    unsafe {
        let _ = DwmGetWindowAttribute(win.handle, DWMWA_CLOAKED, (&raw mut cloak).cast(), 4);
    }
    win.minimized() || DARK.get() || cloak & DWM_CLOAKED_SHELL != 0
}

/// Without these notices the pages go on as if somebody looked, or come back up
/// to a second late. All of them end with the process, as this window does.
pub(super) fn listen(win: &Window) {
    unsafe {
        let _ = SetWindowSubclass(win.handle, Some(notice), 1, 0);
        let (to, what) = (HANDLE(win.handle.0), &GUID_SESSION_DISPLAY_STATUS);
        let _ = RegisterPowerSettingNotification(to, what, DEVICE_NOTIFY_WINDOW_HANDLE);
        SetWinEventHook(
            EVENT_OBJECT_UNCLOAKED,
            EVENT_OBJECT_UNCLOAKED,
            None,
            Some(uncloaked),
            std::process::id(),
            GetCurrentThreadId(),
            WINEVENT_OUTOFCONTEXT,
        );
    }
}

/// The next tick comes at once.
fn hurry(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_TIMER, WPARAM(TICK), LPARAM(0));
    }
}

unsafe extern "system" fn uncloaked(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object == OBJID_WINDOW.0 && tasks::own_window(Surface::Manager) == Some(hwnd) {
        hurry(hwnd);
    }
}

unsafe extern "system" fn notice(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_POWERBROADCAST && w.0 as u32 == PBT_POWERSETTINGCHANGE && l.0 != 0 {
            let about = &*(l.0 as *const POWERBROADCAST_SETTING);
            if about.PowerSetting == GUID_SESSION_DISPLAY_STATUS {
                // Zero is off, the others are on and dimmed.
                let dark = about.Data[0] == 0;
                if DARK.replace(dark) && !dark {
                    hurry(hwnd);
                }
            }
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_rests_in_the_dark_and_goes_on_at_once() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.open_section(&win, Section::Services);
        m.settle(&win, Duration::from_secs(20));
        let mut tick = |dark| -> Result<_> {
            DARK.set(dark);
            m.event(&win, Event::Timer(TICK))?;
            let measured = m.performance.reading;
            let read = m.sections.reads(Section::Services);
            m.settle(&win, Duration::from_secs(20));
            while m.performance.reading {
                m.ready(&win);
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(performance::SHORT);
            Ok((measured, read))
        };
        // The charts need every moment, the services only one that is seen.
        assert_eq!(tick(false)?, (true, true));
        assert_eq!(tick(true)?, (true, false));
        assert_eq!(tick(true)?, (true, false));
        assert_eq!(tick(false)?, (true, true));
        Ok(())
    }
}
