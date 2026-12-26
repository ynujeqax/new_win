//! The libraries of Windows that load at their first call, see `LATE` in
//! build.rs. The helper of the linker looks into the folder of the program
//! first, and a program that was downloaded alone lies among files that nobody
//! has checked. So they come from Windows itself, as the other libraries do.
use std::ffi::c_void;
use windows::{
    Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExA},
    core::PCSTR,
};

/// `DelayLoadInfo` in delayimp.h, up to the name of the library.
#[repr(C)]
struct Load {
    size: u32,
    about: *const c_void,
    place: *const c_void,
    name: PCSTR,
}

/// `dliNotePreLoadLibrary`: what is returned here is taken as the library.
const BEFORE: u32 = 1;

unsafe extern "system" fn from_windows(step: u32, load: *const Load) -> *mut c_void {
    let found = (step == BEFORE)
        .then(|| unsafe { LoadLibraryExA((*load).name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) });
    found
        .and_then(|library| library.ok())
        .map_or(std::ptr::null_mut(), |library| library.0)
}

#[used]
#[unsafe(no_mangle)]
#[allow(non_upper_case_globals)]
static __pfnDliNotifyHook2: unsafe extern "system" fn(u32, *const Load) -> *mut c_void =
    from_windows;
