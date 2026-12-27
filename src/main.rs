#![windows_subsystem = "windows"]

#[cfg(windows)]
mod clipboard;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod failures;
#[cfg(test)]
mod grounds;
#[cfg(windows)]
mod ink;
#[cfg(windows)]
mod late;
#[cfg(windows)]
mod message;
#[cfg(windows)]
mod popup;
#[cfg(windows)]
mod surface;
#[cfg(windows)]
mod theme;

#[cfg(windows)]
mod workspace;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;
    use windows::{
        Win32::{
            System::Com::*,
            UI::{HiDpi::*, WindowsAndMessaging::*},
        },
        core::{HSTRING, w},
    };
    failures::watch();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() };
    let result = initialized.and_then(|()| {
        let result = workspace::run();
        ink::close();
        unsafe {
            CoUninitialize();
        }
        result
    });
    if let Err(error) = result {
        failures::ended(&error);
        let msg = HSTRING::from(format!(
            "new_win could not complete the request.\n{}",
            error
        ));
        unsafe {
            MessageBoxW(None, &msg, w!("new_win"), MB_ICONERROR);
        }
        return end(ExitCode::FAILURE, 1);
    }
    end(ExitCode::SUCCESS, 0)
}

/// Everything is closed and saved by now. In the usual end all libraries still
/// clean up without their threads, and the driver of a graphics card can fail at
/// that. It did after Windows had drawn two PDF documents.
#[cfg(windows)]
fn end(code: std::process::ExitCode, number: u32) -> std::process::ExitCode {
    use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    let _ = unsafe { TerminateProcess(GetCurrentProcess(), number) };
    code
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("new_win requires Windows 11.");
    std::process::ExitCode::FAILURE
}

#[cfg(all(windows, test))]
mod test_input;
