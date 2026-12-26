//! Starts this program once more. The standard library would give the new
//! process every handle that can be inherited. Windows itself opens some of
//! those for its caches, and every Start prepares the next one, so each of
//! them would hold those of all before it.
use std::{ffi::OsStr, io, os::windows::ffi::OsStrExt};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::Threading::{
            CreateProcessW, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOW,
        },
    },
    core::{HSTRING, PCWSTR, PWSTR},
};

pub fn start(arguments: &[&OsStr]) -> io::Result<()> {
    let program = std::env::current_exe()?;
    let mut line = line(program.as_os_str(), arguments);
    let start = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut made = PROCESS_INFORMATION::default();
    unsafe {
        CreateProcessW(
            &HSTRING::from(program.as_path()),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            PROCESS_CREATION_FLAGS::default(),
            None,
            PCWSTR::null(),
            &start,
            &mut made,
        )?;
        let close = |handle: HANDLE| CloseHandle(handle);
        let _ = (close(made.hThread), close(made.hProcess));
    }
    Ok(())
}

/// Every argument in quotation marks, so that its end is certain. A backslash
/// is special only before a quotation mark.
fn line(program: &OsStr, arguments: &[&OsStr]) -> Vec<u16> {
    const MARK: u16 = b'"' as u16;
    const SLASH: u16 = b'\\' as u16;
    let mut line = Vec::new();
    for argument in [&program].into_iter().chain(arguments) {
        line.push(MARK);
        let mut slashes = 0;
        for unit in argument.encode_wide() {
            if unit == MARK {
                line.extend(std::iter::repeat_n(SLASH, slashes + 1));
            }
            slashes = if unit == SLASH { slashes + 1 } else { 0 };
            line.push(unit);
        }
        line.extend(std::iter::repeat_n(SLASH, slashes));
        line.extend([MARK, b' ' as u16]);
    }
    line.push(0);
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::{
        Foundation::{HLOCAL, LocalFree},
        UI::Shell::CommandLineToArgvW,
    };

    #[test]
    fn arguments_arrive_as_they_were() {
        let sent = [
            "--files",
            r"C:\",
            r"D:\My files\",
            r"\\server\share\a b",
            "",
            r#"a "b" \"c\\"#,
            "Звіт за рік.txt",
        ];
        let arguments: Vec<_> = sent.iter().map(OsStr::new).collect();
        let line = line(OsStr::new(r"C:\Program Files\new_win.exe"), &arguments);
        let mut count = 0;
        let found: Vec<String> = unsafe {
            let list = CommandLineToArgvW(PCWSTR(line.as_ptr()), &mut count);
            let found = std::slice::from_raw_parts(list, count as usize).iter();
            let found = found.map(|text| text.to_string().unwrap()).collect();
            LocalFree(Some(HLOCAL(list.cast())));
            found
        };
        assert_eq!(found[0], r"C:\Program Files\new_win.exe");
        assert_eq!(found[1..], sent);
    }
}
