//! The window under a point of the screen, and the process that a window is from.
use super::{foreground, tasks};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT},
        Graphics::Gdi::PtInRect,
        UI::{Input::KeyboardAndMouse::IsWindowEnabled, WindowsAndMessaging::*},
    },
    core::BOOL,
};

/// The window that a person sees at this point.
pub fn window_at(pt: POINT) -> HWND {
    let mut seen = unsafe { (pt, GetAncestor(WindowFromPoint(pt), GA_ROOT)) };
    // Windows looks through one that waits for an answer to its own question.
    unsafe {
        let _ = EnumWindows(Some(waiting), LPARAM(&raw mut seen as isize));
    }
    seen.1
}

/// Goes from the top down to the window that was found.
unsafe extern "system" fn waiting(window: HWND, data: LPARAM) -> BOOL {
    // EnumWindows calls this on the same thread, while `seen` waits above.
    let seen = unsafe { &mut *(data.0 as *mut (POINT, HWND)) };
    let mut area = RECT::default();
    let over = window == seen.1
        || unsafe {
            !IsWindowEnabled(window).as_bool()
                && tasks::listed(window)
                && GetWindowRect(window, &mut area).is_ok()
                && PtInRect(&area, seen.0).as_bool()
        };
    if over {
        seen.1 = window;
    }
    BOOL::from(!over)
}

/// The process that a person means with a window.
pub fn process_of(window: HWND) -> u32 {
    let mut class = [0u16; 32];
    let len = unsafe { GetClassNameW(window, &mut class) };
    let owner = tasks::pid(window);
    match String::from_utf16_lossy(&class[..len.max(0) as usize]).as_str() {
        foreground::FRAME => foreground::guest(window, owner),
        "Ghost" => tasks::behind(window).map_or(owner, tasks::pid),
        _ => owner,
    }
}

/// The same for a window of the list of open ones.
pub fn process_behind(task: &tasks::Task) -> u32 {
    process_of(HWND(task.target.handle as _))
}
