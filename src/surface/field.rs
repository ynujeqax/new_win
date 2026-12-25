//! What a press does in every text field of the program.
use std::cell::Cell;
use windows::Win32::{
    Foundation::*,
    UI::{
        Controls::{EM_GETSEL, EM_SETSEL},
        Input::KeyboardAndMouse::{GetFocus, SetFocus},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

thread_local! {
    /// The press that is not over yet came to a field without the focus.
    static ENTERED: Cell<bool> = const { Cell::new(false) };
}

/// The first click in a field takes its whole text, as in the address bar of a
/// browser: a paste replaces it, a copy has all of it. A drag still takes a
/// part, and the next click sets the caret.
pub fn take_whole(field: HWND) {
    let _ = unsafe { SetWindowSubclass(field, Some(proc), 0, 0) };
}

unsafe extern "system" fn proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        let focused = || GetFocus() == hwnd;
        let all = || DefSubclassProc(hwnd, EM_SETSEL, WPARAM(0), LPARAM(-1));
        match msg {
            // A click that also brings the window to the front gets the focus
            // back before the press arrives.
            WM_MOUSEACTIVATE => ENTERED.set(!focused()),
            WM_LBUTTONDOWN if !focused() => ENTERED.set(true),
            WM_LBUTTONUP if ENTERED.take() && focused() => {
                let result = DefSubclassProc(hwnd, msg, w, l);
                let (mut from, mut to) = (0u32, 0u32);
                let ends = (WPARAM(&raw mut from as usize), LPARAM(&raw mut to as isize));
                DefSubclassProc(hwnd, EM_GETSEL, ends.0, ends.1);
                if from == to {
                    all();
                }
                return result;
            }
            WM_CONTEXTMENU if ENTERED.take() || !focused() => {
                let _ = SetFocus(Some(hwnd));
                all();
            }
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(hwnd, Some(proc), id);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}
