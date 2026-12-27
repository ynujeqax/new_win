//! The keyboard in a text that is only read. An arrow moves the text at once,
//! and the caret keeps its height. A page has no caret on show, as in a browser.
use super::*;
use windows::Win32::{
    System::Threading::GetCurrentThreadId,
    UI::Input::KeyboardAndMouse::{
        VIRTUAL_KEY, VK_DOWN, VK_END, VK_HOME, VK_MENU, VK_SHIFT, VK_UP,
    },
};

fn page(hwnd: HWND) -> bool {
    let look = SHOWN.with_borrow(|s| s.get(&(hwnd.0 as isize)).map(|s| s.look));
    look.is_some_and(is_page)
}

pub(super) fn is_page(look: Look) -> bool {
    matches!(look, Look::Page | Look::Prose)
}

/// Whether the caret belongs to this field, and whether it is on show.
fn caret(hwnd: HWND) -> Option<bool> {
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetGUIThreadInfo(GetCurrentThreadId(), &mut info) }.ok()?;
    (info.hwndCaret == hwnd).then_some(info.flags.contains(GUI_CARETBLINKING))
}

/// The field shows its caret again by itself, for example after a click.
pub(super) fn hide_caret(hwnd: HWND) {
    if page(hwnd) && caret(hwnd) == Some(true) {
        let _ = unsafe { HideCaret(Some(hwnd)) };
    }
}

/// Another text came into the field.
pub(super) fn turned(hwnd: HWND, before: Option<Look>) {
    if before.is_some_and(is_page) && !page(hwnd) && caret(hwnd) == Some(false) {
        let _ = unsafe { ShowCaret(Some(hwnd)) };
    }
    hide_caret(hwnd);
}

/// What an arrow, Home or End does. Nothing for all other keys.
pub(super) fn press(hwnd: HWND, key: WPARAM, native: impl Fn() -> LRESULT) -> Option<LRESULT> {
    let held = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.0.into()) < 0 };
    if [VK_CONTROL, VK_SHIFT, VK_MENU].into_iter().any(held) {
        return None;
    }
    let key = VIRTUAL_KEY(key.0 as u16);
    let end = i32::MAX;
    match key {
        VK_UP | VK_DOWN => Some(step(hwnd, native)),
        // There is no caret whose line could have an end.
        VK_HOME if page(hwnd) => {
            select(hwnd, Some((0, 0)));
            Some(LRESULT(0))
        }
        VK_END if page(hwnd) => {
            select(hwnd, Some((end, end)));
            let (mut top, _) = place(hwnd);
            top.y = top.y.min(lowest(hwnd));
            send(hwnd, EM_SETSCROLLPOS, 0, &raw const top as isize);
            Some(LRESULT(0))
        }
        _ => None,
    }
}

/// How far the text is scrolled, and where the caret is in the whole text.
fn place(hwnd: HWND) -> (POINT, i32) {
    let (mut top, mut at) = (POINT::default(), POINTL::default());
    let mut range = CHARRANGE::default();
    send(hwnd, EM_GETSCROLLPOS, 0, &raw mut top as isize);
    send(hwnd, EM_EXGETSEL, 0, &raw mut range as isize);
    let caret = range.cpMax as isize;
    send(hwnd, EM_POSFROMCHAR, &raw mut at as usize, caret);
    (top, top.y + at.y)
}

fn step(hwnd: HWND, native: impl Fn() -> LRESULT) -> LRESULT {
    let mut area = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut area) };
    let (top, caret) = place(hwnd);
    if !(0..area.bottom).contains(&(caret - top.y)) {
        // The mouse took the text away from the caret.
        select(hwnd, None);
    }
    let (top, before) = place(hwnd);
    let result = native();
    // The field itself goes only so far that the caret is on show.
    let (own, after) = place(hwnd);
    let wanted = top.y + after - before;
    let to = POINT {
        y: if after > before {
            wanted.min(lowest(hwnd)).max(own.y)
        } else {
            wanted.max(0).min(own.y)
        },
        ..top
    };
    send(hwnd, EM_SETSCROLLPOS, 0, &raw const to as isize);
    result
}

/// How far the text can be scrolled, as far as its lines are counted. The field
/// would go on into the emptiness.
fn lowest(hwnd: HWND) -> i32 {
    let mut info = SCROLLINFO {
        cbSize: size_of::<SCROLLINFO>() as u32,
        fMask: SIF_RANGE | SIF_PAGE,
        ..Default::default()
    };
    match unsafe { GetScrollInfo(hwnd, SB_VERT, &mut info) } {
        // One pixel is counted as visible before there are any lines.
        Ok(()) if info.nPage > 1 => info.nMax - info.nPage as i32,
        _ => 0,
    }
}
