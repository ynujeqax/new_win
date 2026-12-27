//! Passive, owner-bound windows shared by Start hints and drag previews.
use windows::{
    Win32::{
        Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::{Error, HSTRING, PCWSTR, Result},
};

pub fn create(owner: HWND, class: PCWSTR, paint: WNDPROC, title: &str) -> Result<HWND> {
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let spec = WNDCLASSW {
            hInstance: instance,
            lpszClassName: class,
            lpfnWndProc: paint,
            ..Default::default()
        };
        if RegisterClassW(&spec) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(Error::from_thread());
        }
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            class,
            &HSTRING::from(title),
            WS_POPUP | WS_DISABLED,
            0,
            0,
            1,
            1,
            Some(owner),
            None,
            Some(instance),
            None,
        )
    }
}

/// A hint: it comes and goes softly in its place.
pub fn show(hwnd: HWND, x: i32, y: i32, size: (i32, i32), diameter: i32) -> Result<()> {
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        super::halo::rise(hwnd, 0);
    }
    show_edged(hwnd, x, y, size, diameter, super::halo::EDGE)
}

/// `show` with an outline of another colour.
pub fn show_edged(
    hwnd: HWND,
    x: i32,
    y: i32,
    (w, h): (i32, i32),
    diameter: i32,
    edge: COLORREF,
) -> Result<()> {
    unsafe {
        if diameter > 0 {
            super::halo::edged(hwnd, (w, h), diameter, (super::halo::Depth::Window, edge));
        } else {
            super::halo::clip(hwnd, &[super::halo::Shape::all((w, h), 0)]);
        }
        let place = || {
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            SetWindowPos(hwnd, Some(HWND_TOP), x, y, w, h, flags)
        };
        if IsWindowVisible(hwnd).as_bool() {
            place()?;
            let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_UPDATENOW);
            return Ok(());
        }
        let mut placed = Ok(());
        super::halo::reveal(hwnd, || placed = place());
        placed
    }
}

pub fn move_to(hwnd: HWND, x: i32, y: i32) -> Result<()> {
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            x,
            y,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE,
        )
    }
}
