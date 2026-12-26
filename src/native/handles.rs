//! What a confirmed process has open. Only copies of its handles are looked at,
//! nothing of the process itself is changed or closed.
use super::{
    about::record_text,
    process_control as control,
    processes::{self, OwnedHandle},
};
use std::{
    io,
    path::Path,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Wdk::{
        Foundation::{NtQueryObject, OBJECT_INFORMATION_CLASS, ObjectTypeInformation},
        System::Threading::{NtQueryInformationProcess, ProcessHandleInformation},
    },
    Win32::{
        Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, STATUS_INFO_LENGTH_MISMATCH},
        Storage::FileSystem::{
            FILE_NAME_NORMALIZED, FILE_STANDARD_INFO, FILE_TYPE_DISK, FILE_TYPE_PIPE,
            FileStandardInfo, GetFileInformationByHandleEx, GetFileType, GetFinalPathNameByHandleW,
        },
        System::Threading::{
            GetCurrentProcess, GetProcessId, GetProcessIdOfThread, GetThreadId, PROCESS_DUP_HANDLE,
            PROCESS_QUERY_INFORMATION,
        },
    },
};

const OBJECT_NAME: OBJECT_INFORMATION_CLASS = OBJECT_INFORMATION_CLASS(1);
/// After this time the next objects are read without waiting for this one, and
/// that many may be left behind. In the end they all get one more chance.
const QUICK: Duration = Duration::from_millis(30);
const STUCK: usize = 32;
const WAIT: Duration = Duration::from_millis(500);

/// In the order of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    File,
    Folder,
    Pipe,
    Device,
    Key,
    Section,
    Process,
    Thread,
    Other,
}

#[derive(Clone, Debug)]
pub struct Handle {
    pub value: usize,
    pub access: u32,
    pub kind: Kind,
    /// The name of the type in Windows.
    pub kind_name: String,
    /// A path or the name of an object. Many objects have none.
    pub name: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Handles {
    pub found: Vec<Handle>,
    /// Those that Windows does not let anybody look at, or not in time.
    pub unavailable: usize,
}

/// Whether a handle is one of this file.
pub fn of(path: &Path) -> impl Fn(&Handle) -> bool {
    let wanted = path.to_string_lossy().to_lowercase();
    let wanted = wanted.strip_prefix(r"\\?\").unwrap_or(&wanted).to_owned();
    move |h| h.kind == Kind::File && h.name.as_ref().is_some_and(|n| n.to_lowercase() == wanted)
}

impl Handles {
    /// The rights of every handle of this file together.
    pub fn access(&self, path: &Path) -> Option<u32> {
        let same = of(path);
        self.found
            .iter()
            .filter(|h| same(h))
            .map(|h| h.access)
            .reduce(|a, b| a | b)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Entry {
    value: usize,
    handles: usize,
    pointers: usize,
    access: u32,
    kind: u32,
    attributes: u32,
    reserved: u32,
}

fn snapshot(process: &OwnedHandle) -> io::Result<Vec<Entry>> {
    // The number of entries and a reserved word stand before the first one.
    const HEAD: usize = 2;
    const WORDS: usize = size_of::<Entry>() / 8;
    let mut data = vec![0u64; 1 << 13];
    loop {
        let size = size_of_val(&data[..]) as u32;
        let mut needed = 0;
        let status = unsafe {
            let class = ProcessHandleInformation;
            NtQueryInformationProcess(
                process.0,
                class,
                data.as_mut_ptr().cast(),
                size,
                &mut needed,
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH && data.len() < 1 << 23 {
            data.resize(data.len() * 2, 0);
            continue;
        }
        status.ok()?;
        let count = (data[0] as usize).min((data.len() - HEAD) / WORDS);
        let start = data[HEAD..].as_ptr().cast::<Entry>();
        return Ok(unsafe { std::slice::from_raw_parts(start, count) }.to_vec());
    }
}

fn object_text(object: &OwnedHandle, class: OBJECT_INFORMATION_CLASS) -> Option<String> {
    record_text(|data, size, needed| unsafe {
        NtQueryObject(Some(object.0), class, Some(data), size, Some(needed))
    })
    .filter(|text| !text.is_empty())
}

fn path(file: &OwnedHandle) -> Option<String> {
    let mut text = vec![0; 32768];
    let n = unsafe { GetFinalPathNameByHandleW(file.0, &mut text, FILE_NAME_NORMALIZED) } as usize;
    let text = String::from_utf16_lossy(text.get(..n).filter(|t| !t.is_empty())?);
    Some(usual(text))
}

/// Windows itself puts a prefix before a long path, but takes none back with it.
pub(crate) fn usual(path: String) -> String {
    match path.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned(),
    }
}

/// The names that programs use instead of the full names of the system.
fn short(name: String) -> String {
    for (long, short) in [
        (r"\REGISTRY\MACHINE", "HKLM"),
        (r"\REGISTRY\USER", "HKU"),
        (r"\BaseNamedObjects", "Global"),
    ] {
        if let Some(rest) = name.strip_prefix(long)
            && (rest.is_empty() || rest.starts_with('\\'))
        {
            return format!("{short}{rest}");
        }
    }
    let local = name
        .strip_prefix(r"\Sessions\")
        .and_then(|rest| rest.split_once(r"\BaseNamedObjects\"));
    match local {
        Some((session, rest)) if session.parse::<u32>().is_ok() => format!(r"Local\{rest}"),
        _ => name,
    }
}

fn process_name(pid: u32) -> String {
    let image = processes::identity(pid).and_then(|(_, image)| image);
    let name = image.as_ref().and_then(|path| path.file_name());
    match name {
        Some(name) => format!("{}, PID {pid}", name.to_string_lossy()),
        None => format!("PID {pid}"),
    }
}

/// Can wait forever: a file with an unfinished operation answers only after it.
fn describe(process: &OwnedHandle, entry: &Entry) -> Option<Handle> {
    let mut copy = HANDLE::default();
    let object = unsafe {
        let own = HANDLE(entry.value as *mut _);
        DuplicateHandle(
            process.0,
            own,
            GetCurrentProcess(),
            &mut copy,
            0,
            false,
            DUPLICATE_SAME_ACCESS,
        )
        .ok()?;
        OwnedHandle(copy)
    };
    // The type in the snapshot can be out of date: the number may belong to
    // another object by now.
    let kind_name = object_text(&object, ObjectTypeInformation)?;
    let (kind, name) = unsafe {
        match kind_name.as_str() {
            "File" => match GetFileType(object.0) {
                FILE_TYPE_DISK => {
                    let mut info = FILE_STANDARD_INFO::default();
                    let size = size_of_val(&info) as u32;
                    let out = (&raw mut info).cast();
                    let read =
                        GetFileInformationByHandleEx(object.0, FileStandardInfo, out, size).is_ok();
                    let folder = read && info.Directory;
                    let name = path(&object).or_else(|| object_text(&object, OBJECT_NAME));
                    (if folder { Kind::Folder } else { Kind::File }, name)
                }
                FILE_TYPE_PIPE => (Kind::Pipe, object_text(&object, OBJECT_NAME)),
                _ => (Kind::Device, object_text(&object, OBJECT_NAME)),
            },
            "Process" => {
                let pid = GetProcessId(object.0);
                (Kind::Process, (pid != 0).then(|| process_name(pid)))
            }
            "Thread" => {
                let (id, owner) = (GetThreadId(object.0), GetProcessIdOfThread(object.0));
                let name = (id != 0).then(|| format!("TID {id}, {}", process_name(owner)));
                (Kind::Thread, name)
            }
            other => {
                let kind = match other {
                    "Key" => Kind::Key,
                    "Section" => Kind::Section,
                    _ => Kind::Other,
                };
                (kind, object_text(&object, OBJECT_NAME).map(short))
            }
        }
    };
    Some(Handle {
        value: entry.value,
        access: entry.access,
        kind,
        kind_name,
        name,
    })
}

/// Files first, objects without a name last. Call it from a worker.
pub fn list(pid: u32, started: u64) -> io::Result<Handles> {
    let access = PROCESS_QUERY_INFORMATION | PROCESS_DUP_HANDLE;
    let entries: Arc<[Entry]> = snapshot(&control::open(pid, started, access)?)?.into();
    let mut found = Vec::with_capacity(entries.len());
    let (mut next, mut stuck) = (0, Vec::new());
    // An object that does not answer keeps its thread. The thread and its copy
    // of the handle go away with the answer, the rest is read by a new one.
    while next < entries.len() && stuck.len() < STUCK {
        // Short, so a late answer does not read the whole list once more.
        let (out, answers) = mpsc::sync_channel(64);
        let (from, all) = (next, entries.clone());
        thread::spawn(move || {
            let Ok(process) = control::open(pid, started, access) else {
                return;
            };
            for entry in &all[from..] {
                if out.send(describe(&process, entry)).is_err() {
                    return;
                }
            }
        });
        while next < entries.len() {
            match answers.recv_timeout(QUICK) {
                Ok(handle) => found.extend(handle),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    stuck.push(answers);
                    next += 1;
                    break;
                }
                // The process ended between the two readings.
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(io::ErrorKind::NotFound.into());
                }
            }
            next += 1;
        }
    }
    let until = Instant::now() + WAIT;
    for late in stuck {
        let left = until.saturating_duration_since(Instant::now());
        found.extend(late.recv_timeout(left).ok().flatten());
    }
    found.sort_by_cached_key(|h: &Handle| {
        let name = h.name.as_ref().map(|n| n.to_lowercase());
        (h.name.is_none(), h.kind, h.kind_name.clone(), name, h.value)
    });
    Ok(Handles {
        unavailable: entries.len() - found.len(),
        found,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::File,
        io::{Read, Write},
        os::windows::io::AsRawHandle,
    };

    #[test]
    fn system_names_become_the_usual_ones() {
        for (long, wanted) in [
            (r"\REGISTRY\MACHINE\SOFTWARE", r"HKLM\SOFTWARE"),
            (r"\REGISTRY\USER\S-1-5-21", r"HKU\S-1-5-21"),
            (r"\REGISTRY\MACHINERY", r"\REGISTRY\MACHINERY"),
            (r"\BaseNamedObjects\Ready", r"Global\Ready"),
            (r"\Sessions\1\BaseNamedObjects\Ready", r"Local\Ready"),
            (
                r"\Sessions\x\BaseNamedObjects\Ready",
                r"\Sessions\x\BaseNamedObjects\Ready",
            ),
            (r"\KnownDlls", r"\KnownDlls"),
        ] {
            assert_eq!(short(long.into()), wanted);
        }
    }

    /// Windows gives a free number to the next object of any type.
    #[test]
    fn the_type_is_the_one_of_each_object() {
        let pid = std::process::id();
        let started = processes::identity(pid).unwrap().0;
        let access = PROCESS_QUERY_INFORMATION | PROCESS_DUP_HANDLE;
        let process = control::open(pid, started, access).unwrap();
        let file = File::open(std::env::current_exe().unwrap()).unwrap();
        let kind = |value| {
            let entry = Entry {
                value,
                ..Default::default()
            };
            describe(&process, &entry).unwrap().kind
        };
        assert_eq!(kind(process.0.0 as usize), Kind::Process);
        assert_eq!(kind(file.as_raw_handle() as usize), Kind::File);
    }

    #[test]
    fn open_files_are_found_next_to_pipes_that_wait() {
        // A synchronous read holds a pipe until something arrives.
        let pipes = [(); 9].map(|_| {
            let (mut reader, writer) = io::pipe().unwrap();
            (
                thread::spawn(move || reader.read(&mut [0; 1]).unwrap()),
                writer,
            )
        });
        thread::sleep(Duration::from_millis(50));
        let path = std::env::temp_dir().join(format!("new-win-handles-{}.txt", std::process::id()));
        let file = File::create(&path).unwrap();

        let pid = std::process::id();
        let started = processes::identity(pid).unwrap().0;
        let all = list(pid, started);
        for (waiting, mut writer) in pipes {
            writer.write_all(&[1]).unwrap();
            waiting.join().unwrap();
        }
        let own = file.as_raw_handle() as usize;
        drop(file);
        std::fs::remove_file(&path).unwrap();

        let all = all.unwrap();
        let found = all.found.iter().find(|h| h.value == own).unwrap();
        let name = found.name.as_ref().unwrap();
        assert_eq!(found.kind, Kind::File);
        assert!(name.ends_with(&*path.file_name().unwrap().to_string_lossy()));
        assert!(
            name.as_bytes()[1] == b':' && found.access & 2 != 0,
            "{name}"
        );
        assert!(list(pid, started + 1).is_err());
    }
}
