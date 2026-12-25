//! Leaves a line in the data folder when the program fails: the time, the
//! commit and the place in the code. The message of a panic can hold the name
//! of a file of the user, so it is left out.
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    panic::Location,
    path::{Path, PathBuf},
    sync::OnceLock,
};
use windows::{
    Win32::{
        Foundation::{HMODULE, MAX_PATH},
        System::{
            Diagnostics::Debug::{
                EXCEPTION_POINTERS, RtlCaptureStackBackTrace, SetUnhandledExceptionFilter,
            },
            LibraryLoader::{
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
                GetModuleHandleExW, GetModuleHandleW,
            },
            SystemInformation::GetLocalTime,
        },
    },
    core::{Error, PCWSTR},
};

const NAME: &str = "errors.log";
/// The file starts again after this, so it never grows without an end.
const LIMIT: u64 = 64 * 1024;
static FOLDER: OnceLock<PathBuf> = OnceLock::new();

pub fn watch() {
    let Ok(folder) = new_win::native::shell::data_dir() else {
        return;
    };
    let _ = FOLDER.set(folder);
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let place = info.location().map(place).unwrap_or_default();
        note(&format!("panic {place}"));
        usual(info);
    }));
    unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
    #[cfg(feature = "test-profile")]
    match std::env::var("NEW_WIN_TEST_FAILURE").as_deref() {
        Ok("panic") => panic!("a name that must not be written"),
        Ok("crash") => unsafe { std::ptr::null_mut::<u8>().write_volatile(1) },
        _ => {}
    }
}

pub fn ended(error: &Error) {
    note(&format!("error {:08X}", error.code().0));
}

fn note(what: &str) {
    if let Some(folder) = FOLDER.get() {
        let _ = write(folder, what);
    }
}

fn write(folder: &Path, what: &str) -> io::Result<()> {
    let t = unsafe { GetLocalTime() };
    let line = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {} {what}\n",
        t.wYear,
        t.wMonth,
        t.wDay,
        t.wHour,
        t.wMinute,
        t.wSecond,
        env!("NEW_WIN_COMMIT"),
    );
    fs::create_dir_all(folder)?;
    let path = folder.join(NAME);
    let full = fs::metadata(&path).is_ok_and(|m| m.len() > LIMIT);
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .append(!full)
        .truncate(full)
        .open(path)?;
    file.write_all(line.as_bytes())
}

/// Only this program has short paths. Others begin with the folders of the
/// computer that built it.
fn place(at: &Location) -> String {
    let file = Path::new(at.file());
    let file = if file.starts_with("src") {
        file
    } else {
        Path::new(file.file_name().unwrap_or_default())
    };
    format!("{}:{}", file.display(), at.line())
}

/// For example "d3d11.dll+4d4eb", or "new_win+1f0" whatever the file is called.
fn module(address: *const core::ffi::c_void) -> String {
    let mut found = HMODULE::default();
    let flags =
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    let known = unsafe { GetModuleHandleExW(flags, PCWSTR(address.cast()), &mut found) };
    if known.is_err() {
        return "unknown".into();
    }
    let offset = address as usize - found.0 as usize;
    if unsafe { GetModuleHandleW(None) }.is_ok_and(|own| own == found) {
        return format!("new_win+{offset:x}");
    }
    let mut path = [0; MAX_PATH as usize];
    let length = unsafe { GetModuleFileNameW(Some(found), &mut path) } as usize;
    let path = String::from_utf16_lossy(&path[..length]);
    let name = path.rsplit('\\').next().unwrap_or_default();
    format!("{name}+{offset:x}")
}

/// Windows ends the program after this, as it would without it.
unsafe extern "system" fn crashed(about: *const EXCEPTION_POINTERS) -> i32 {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let Some(record) = about.as_ref().and_then(|a| a.ExceptionRecord.as_ref()) else {
            return;
        };
        let mut line = format!(
            "crash {:08X} {} from",
            record.ExceptionCode.0,
            module(record.ExceptionAddress)
        );
        let mut frames = [std::ptr::null_mut(); 32];
        let count = RtlCaptureStackBackTrace(0, &mut frames, None);
        for &frame in &frames[..usize::from(count)] {
            line.push(' ');
            line.push_str(&module(frame));
        }
        note(&line);
    });
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_has_the_place_but_no_folder_and_the_file_stays_small() {
        let root = std::env::temp_dir().join(format!("nw-failures-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let here = place(Location::caller());
        assert!(here.starts_with(r"src\failures.rs:"), "{here}");

        let folder = root.join("profile");
        write(&folder, "panic one").unwrap();
        write(&folder, "error 80070057").unwrap();
        let path = folder.join(NAME);
        let text = fs::read_to_string(&path).unwrap();
        let ends: Vec<_> = text.lines().map(|l| l.split_at(20).1).collect();
        let commit = env!("NEW_WIN_COMMIT");
        assert_eq!(
            ends,
            [
                format!("{commit} panic one"),
                format!("{commit} error 80070057")
            ]
        );

        fs::write(&path, vec![b'x'; LIMIT as usize + 1]).unwrap();
        write(&folder, "panic two").unwrap();
        assert!(fs::read_to_string(&path).unwrap().ends_with("panic two\n"));
        assert!(fs::metadata(&path).unwrap().len() < 100);
        fs::remove_dir_all(&root).unwrap();

        let own = module(place as *const core::ffi::c_void);
        assert!(own.starts_with("new_win+"), "{own}");
    }
}
