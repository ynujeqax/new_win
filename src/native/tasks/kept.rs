//! A Files window that could not remove a file, because a program uses it,
//! says so with a property. Task Manager then knows where to return to. Only
//! that window knows the operation, and only the user repeats it there.
use super::{Surface, each_window, foreground, own_image};
use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, WPARAM},
        Storage::FileSystem::FILE_ID_INFO,
        UI::WindowsAndMessaging::*,
    },
    core::{PCWSTR, w},
};

const NAME: PCWSTR = w!("new_win.KeptFile");
/// The user came back to this Files window after a check of the file `lParam`.
/// 1: nobody was found. 0: there are users or the check was incomplete.
pub const RETURN: u32 = WM_APP + 49;

/// One number for a file. It never decides what is removed.
pub fn key(file: &FILE_ID_INFO) -> isize {
    let id = u128::from_le_bytes(file.FileId.Identifier);
    let mixed = file.VolumeSerialNumber.rotate_left(17) ^ id as u64 ^ (id >> 64) as u64;
    // A property without a value is the same as no property.
    mixed.max(1) as isize
}

/// None when the operation is forgotten.
pub fn publish(window: HWND, file: Option<&FILE_ID_INFO>) {
    unsafe {
        match file {
            Some(file) => {
                let _ = SetPropW(window, NAME, Some(HANDLE(key(file) as *mut _)));
            }
            None => {
                let _ = RemovePropW(window, NAME);
            }
        }
    }
}

/// The Files window that waits for this file.
pub fn holder(file: &FILE_ID_INFO) -> Option<HWND> {
    let key = key(file);
    each_window(Surface::Files.class(), &own_image()?, |window| {
        unsafe { GetPropW(window, NAME) }.0 as isize == key
    })
}

/// Tells the window about the check. None when it waits no more.
pub fn answer(file: &FILE_ID_INFO, free: bool) -> Option<HWND> {
    let window = holder(file)?;
    let (free, file) = (WPARAM(free.into()), LPARAM(key(file)));
    unsafe { PostMessageW(Some(window), RETURN, free, file) }.ok()?;
    Some(window)
}

pub fn raise(window: HWND) -> bool {
    foreground(window)
}
