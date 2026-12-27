//! Shared limits for background work on the local file system.
pub mod contents;
pub mod image;
mod listed;
pub mod media;
pub mod origin;
pub mod pdf;
pub mod space;
mod stream;
mod volume;
use super::{clock, session_mutex::SessionMutex};
use crate::{files::directory, taskbar::calendar::Date};
pub use listed::Listed;
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
pub use volume::{volume_name, volume_space};
use windows::{
    Win32::{
        Foundation::*,
        Globalization::*,
        Storage::FileSystem::*,
        System::{SystemInformation::GetLocalTime, Time::*, WindowsProgramming::DRIVE_FIXED},
    },
    core::{HSTRING, PCWSTR},
};
const SKIP: u32 = FILE_ATTRIBUTE_REPARSE_POINT.0
    | FILE_ATTRIBUTE_OFFLINE.0
    | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;

fn searchable(meta: &fs::Metadata, include_hidden: bool) -> bool {
    searched(meta.file_attributes(), include_hidden)
}

/// Whether a search takes an entry with these attributes.
pub(crate) fn searched(flags: u32, include_hidden: bool) -> bool {
    flags & (SKIP | FILE_ATTRIBUTE_SYSTEM.0) == 0
        && (include_hidden || flags & FILE_ATTRIBUTE_HIDDEN.0 == 0)
}

/// Only for immediate entries of a directory verified before and after
/// enumeration. Don't reopen the entire ancestor chain for every sibling.
pub(crate) fn child_identity(
    child: &fs::DirEntry,
    include_hidden: bool,
) -> io::Result<Option<(FILE_ID_INFO, bool)>> {
    let meta = child.metadata()?;
    if !searchable(&meta, include_hidden) || !(meta.is_dir() || meta.is_file()) {
        return Ok(None);
    }
    let (_, id, actual) = open_identity(&child.path(), meta.is_dir())?;
    if !searchable(&actual, include_hidden) {
        return Ok(None);
    }
    Ok(Some((id, actual.is_dir())))
}

/// A sort key whose byte order matches the order of names in Windows for
/// people: "file2" before "file10", "ґ" after "г".
pub(crate) fn name_order(name: &OsStr) -> Vec<u8> {
    let name: Vec<u16> = name.encode_wide().collect();
    let flags = LCMAP_SORTKEY | (NORM_IGNORECASE | SORT_DIGITSASNUMBERS | SORT_STRINGSORT).0;
    let mut key = [0u16; 2048];
    // Ukrainian rules order Latin names like English ones and keep і before
    // ї, which other locales mix. Sort keys are measured in bytes, so
    // the stated capacity is half of the buffer. A failure returns an empty
    // key and leaves the caller's plain comparison.
    let len = unsafe {
        LCMapStringEx(
            windows::core::w!("uk-UA"),
            flags,
            &name,
            Some(&mut key),
            None,
            None,
            LPARAM(0),
        )
    };
    let len = len.max(0) as usize;
    let words = &key[..len.div_ceil(2).min(key.len())];
    let mut bytes = Vec::with_capacity(2 * words.len());
    for word in words {
        bytes.extend_from_slice(&word.to_ne_bytes());
    }
    bytes.truncate(len);
    bytes
}

pub(crate) fn equal_name(first: &[u16], second: &[u16]) -> bool {
    unsafe { CompareStringOrdinal(first, second, true) == CSTR_EQUAL }
}

#[derive(Debug)]
pub(crate) struct Excluded;

impl std::fmt::Display for Excluded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("excluded from local search")
    }
}
impl std::error::Error for Excluded {}

/// The flags of a file or folder itself, never of what a link leads to. Asked
/// for every folder above a file, so they are read without opening it.
fn attributes(path: &Path) -> io::Result<u32> {
    // Longer paths need a prefix, which the standard library adds.
    const SHORT: usize = 240;
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut flags = INVALID_FILE_ATTRIBUTES;
    if name.len() <= SHORT {
        flags = unsafe { GetFileAttributesW(PCWSTR(name.as_ptr())) };
    }
    if flags == INVALID_FILE_ATTRIBUTES {
        // The long way also finds the reason.
        return Ok(fs::symlink_metadata(path)?.file_attributes());
    }
    Ok(flags)
}

/// Functions outside the standard library need the prefix for long paths.
pub(crate) fn long(path: &Path) -> HSTRING {
    let text = path.as_os_str();
    let known = path.to_string_lossy();
    if text.encode_wide().count() < 240 || known.starts_with(r"\\?\") {
        return text.into();
    }
    let mut full = OsString::from(r"\\?\");
    match known.strip_prefix(r"\\") {
        Some(_) => {
            full.push("UNC");
            // One of the two leading separators stays.
            let share: Vec<u16> = text.encode_wide().skip(1).collect();
            full.push(OsString::from_wide(&share));
        }
        None => full.push(text),
    }
    full.as_os_str().into()
}

fn local_metadata(path: &Path, excluded: &[FILE_ID_INFO]) -> io::Result<fs::Metadata> {
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return Err(io::ErrorKind::Unsupported.into());
    };
    if !matches!(components.next(), Some(Component::RootDir)) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    if unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } != DRIVE_FIXED {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let mut current = PathBuf::from(format!(r"{}:\", char::from(letter)));
    for part in components {
        let Component::Normal(name) = part else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        if name.encode_wide().any(|c| c == 0 || c == b':' as u16) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        // Reject a renamed or aliased excluded folder before touching a child.
        if !excluded.is_empty() {
            let (file, id, _) = open_identity(&current, true)?;
            if excluded.contains(&id) {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, Excluded));
            }
            // A reused excluded path has a new ID. Do not descend through
            // a short-name alias that could bypass the lexical path check.
            if let Some(typed) = current.file_name() {
                let actual = leaf_name(&file)?;
                if actual != typed
                    && !equal_name(
                        &actual.encode_wide().collect::<Vec<_>>(),
                        &typed.encode_wide().collect::<Vec<_>>(),
                    )
                {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
            }
        }
        current.push(name);
        if attributes(&current)? & SKIP != 0 {
            return Err(io::ErrorKind::Unsupported.into());
        }
    }
    let meta = fs::symlink_metadata(path)?;
    if meta.file_attributes() & SKIP != 0 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok(meta)
}

fn validate(path: &Path, folder: bool) -> io::Result<()> {
    let meta = local_metadata(path, &[])?;
    if (folder && !meta.is_dir()) || (!folder && !meta.is_file()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(())
}

pub fn validate_file(path: &Path) -> io::Result<()> {
    validate(path, false)
}

/// Metadata only. Never keep this handle across a Restart Manager query.
pub(crate) fn identify(path: &Path) -> io::Result<(File, FILE_ID_INFO, bool)> {
    identify_excluding(path, &[])
}

pub(crate) fn identify_excluding(
    path: &Path,
    excluded: &[FILE_ID_INFO],
) -> io::Result<(File, FILE_ID_INFO, bool)> {
    let meta = local_metadata(path, excluded)?;
    let folder = meta.is_dir();
    if !folder && !meta.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let (file, id, _) = open_identity(path, folder)?;
    if excluded.contains(&id) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, Excluded));
    }
    Ok((file, id, folder))
}

fn open_identity(path: &Path, folder: bool) -> io::Result<(File, FILE_ID_INFO, fs::Metadata)> {
    let mut flags = FILE_FLAG_OPEN_REPARSE_POINT;
    if folder {
        flags |= FILE_FLAG_BACKUP_SEMANTICS;
    }
    let file = File::options()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .custom_flags(flags.0)
        .open(path)?;
    identity_from_handle(file, folder)
}

/// During an explicit handoff to Windows, deny ordinary renames of the leaf
/// until dispatch returns. Other readers and writers remain allowed.
pub(super) fn hold_file(path: &Path, expected: FILE_ID_INFO) -> io::Result<File> {
    match read_expected(path, expected, FILE_SHARE_READ | FILE_SHARE_WRITE) {
        // Another program keeps the file to itself, so its name is safe too.
        // Let the associated program decide what it can do with the file.
        Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0 as i32) => {
            let (file, id, _) = open_identity(path, false)?;
            if id != expected || path.file_name() != Some(leaf_name(&file)?.as_os_str()) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Ok(file)
        }
        result => result,
    }
}

fn read_expected(path: &Path, expected: FILE_ID_INFO, share: FILE_SHARE_MODE) -> io::Result<File> {
    let file = File::options()
        .read(true)
        .share_mode(share.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let (file, id, _) = identity_from_handle(file, false)?;
    if id != expected || path.file_name() != Some(leaf_name(&file)?.as_os_str()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(file)
}

pub(crate) fn identity_from_handle(
    file: File,
    folder: bool,
) -> io::Result<(File, FILE_ID_INFO, fs::Metadata)> {
    let actual = file.metadata()?;
    if actual.file_attributes() & SKIP != 0
        || (folder && !actual.is_dir())
        || (!folder && !actual.is_file())
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let info = handle_id(&file)?;
    Ok((file, info, actual))
}

fn handle_id(file: &File) -> io::Result<FILE_ID_INFO> {
    let mut info = FILE_ID_INFO::default();
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )?;
    }
    Ok(info)
}

/// Only the leaf spelling is used. A volume-relative name must never
/// replace the caller's drive or parent directory.
pub(crate) fn leaf_name(file: &File) -> io::Result<std::ffi::OsString> {
    path_on_volume(file)?
        .file_name()
        .map(ToOwned::to_owned)
        .ok_or_else(|| io::ErrorKind::InvalidData.into())
}

/// Where the open file or folder is now, without the letter of its drive.
pub(crate) fn path_on_volume(file: &File) -> io::Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let get = |out: &mut [u16]| -> io::Result<usize> {
        let n = unsafe {
            GetFinalPathNameByHandleW(HANDLE(file.as_raw_handle()), out, VOLUME_NAME_NONE)
        };
        if n == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(n as usize)
    };
    let mut local = [0u16; 1024];
    let len = get(&mut local)?;
    let mut long;
    let units = if len < local.len() {
        &local[..len]
    } else {
        // On insufficient capacity the count includes the null terminator.
        // Bound the retry if the name changes between the two calls.
        if len > 32768 {
            return Err(io::ErrorKind::Unsupported.into());
        }
        long = vec![0; len];
        let used = get(&mut long)?;
        if used >= long.len() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        &long[..used]
    };
    Ok(PathBuf::from(std::ffi::OsString::from_wide(units)))
}

/// A mounted disk that can find its files by their IDs.
pub(crate) struct Volume {
    root: PathBuf,
    handle: File,
    pub serial: u64,
}

impl Volume {
    pub fn all() -> Vec<Self> {
        let mask = unsafe { GetLogicalDrives() };
        (0..26)
            .filter(|n| mask & (1 << n) != 0)
            .filter_map(|n| {
                let root = PathBuf::from(format!("{}:\\", char::from(b'A' + n)));
                let (handle, id, _) = identify(&root).ok()?;
                let serial = id.VolumeSerialNumber;
                Some(Self {
                    root,
                    handle,
                    serial,
                })
            })
            .collect()
    }

    /// Where the object is now and whether it is a folder. Deleted objects
    /// that wait in the Recycle Bin are not found.
    pub fn find(&self, id: FILE_ID_INFO) -> io::Result<(PathBuf, bool)> {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        let asked = FILE_ID_DESCRIPTOR {
            dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
            Type: ExtendedFileIdType,
            Anonymous: FILE_ID_DESCRIPTOR_0 {
                ExtendedFileId: id.FileId,
            },
        };
        let file = unsafe {
            let handle = OpenFileById(
                HANDLE(self.handle.as_raw_handle()),
                &asked,
                FILE_READ_ATTRIBUTES.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            )?;
            File::from(OwnedHandle::from_raw_handle(handle.0))
        };
        if handle_id(&file)? != id {
            return Err(io::ErrorKind::NotFound.into());
        }
        let path = path_on_volume(&file)?;
        let inside = path
            .strip_prefix("\\")
            .map_err(|_| io::ErrorKind::InvalidData)?;
        let bin =
            |part: std::path::Component| part.as_os_str().eq_ignore_ascii_case("$RECYCLE.BIN");
        if inside.components().next().is_none_or(bin) {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok((self.root.join(inside), file.metadata()?.is_dir()))
    }
}

pub fn preview(path: &Path) -> io::Result<crate::files::Text> {
    validate_file(path)?;
    let file = File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_attributes() & SKIP != 0 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    crate::files::text_preview(file)
}

/// A damaged file may surprise the code that reads it. Then only this file
/// cannot be shown, and whoever waits for it still gets an answer.
pub fn guarded<T>(read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(read))
        .unwrap_or_else(|_| Err(io::ErrorKind::InvalidData.into()))
}

/// Match the open handle before reading, then check that the path still
/// names that file before allowing the result to be displayed.
pub fn preview_item(item: &crate::start::paths::Item) -> io::Result<crate::files::Text> {
    text_item(item, crate::files::PREVIEW)
}

/// The same with no more than so many bytes of text.
pub fn text_item(item: &crate::start::paths::Item, most: usize) -> io::Result<crate::files::Text> {
    read_item(item, |file| words(item.path(), file, most))
}

/// The beginning of a text file, or the first words of a document.
fn words(path: &Path, file: &File, most: usize) -> io::Result<crate::files::Text> {
    match guarded(|| contents::beginning(path, most))? {
        Some(text) => Ok(text),
        None => crate::files::text_part(file, most),
    }
}

/// The names in an archive. A file that is only in the cloud stays there.
pub fn archive_item(
    item: &crate::start::paths::Item,
    limit: std::time::Duration,
    stop: impl Fn() -> bool,
) -> io::Result<Result<super::archive::Summary, super::archive::Fault>> {
    read_item(item, |_| {
        Ok(super::archive::inspect(item.path(), limit, stop))
    })
}

pub fn archive_names(
    item: &crate::start::paths::Item,
    limit: std::time::Duration,
    go: impl Fn() -> bool,
) -> io::Result<Result<super::archive::List, super::archive::Fault>> {
    read_item(item, |_| {
        Ok(super::archive::names(item.path(), Some(limit), go))
    })
}

fn read_item<T>(
    item: &crate::start::paths::Item,
    consume: impl FnOnce(&File) -> io::Result<T>,
) -> io::Result<T> {
    if item.is_directory() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    validate_file(item.path())?;
    let file = read_expected(
        item.path(),
        item.id(),
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
    )?;
    let result = consume(&file)?;
    item.verify().map_err(|_| io::ErrorKind::InvalidData)?;
    Ok(result)
}

const WINDOWS_EPOCH: u64 = 116444736000000000;

pub(crate) fn system_time(ticks: i64) -> Option<SystemTime> {
    let elapsed = u64::try_from(ticks).ok()?;
    UNIX_EPOCH
        .checked_sub(Duration::from_secs(WINDOWS_EPOCH / 10_000_000))?
        .checked_add(Duration::new(
            elapsed / 10_000_000,
            (elapsed % 10_000_000) as u32 * 100,
        ))
}

fn ticks(time: SystemTime) -> Option<u64> {
    match time.duration_since(UNIX_EPOCH) {
        Ok(delta) => WINDOWS_EPOCH.checked_add(u64::try_from(delta.as_nanos() / 100).ok()?),
        Err(err) => WINDOWS_EPOCH.checked_sub(u64::try_from(err.duration().as_nanos() / 100).ok()?),
    }
}

/// "Today, 15:10" or "Yesterday, 09:40" for recent files and "19 Dec 2026, 18:09"
/// for the others.
pub fn short_date(time: SystemTime, uk: bool) -> Option<String> {
    short_filetime(ticks(time)?, uk)
}

fn month(names: &'static str, at: &SYSTEMTIME) -> Option<&'static str> {
    names.split(' ').nth(usize::from(at.wMonth).checked_sub(1)?)
}

/// "24 December 2026, 18:33:05", where there is room for all of it.
pub fn full_date(time: SystemTime, uk: bool) -> Option<String> {
    let at = local_time(ticks(time)?)?;
    let months = if uk {
        "січня лютого березня квітня травня червня липня серпня вересня жовтня листопада грудня"
    } else {
        "January February March April May June July August September October November December"
    };
    let month = month(months, &at)?;
    let time = clock::time_text(&at, true);
    Some(format!("{} {month} {}, {time}", at.wDay, at.wYear))
}

/// Like `short_date`, from the count of 100 ns since 1601. The months have the
/// names that Windows gives them, as in all other dates.
pub fn short_filetime(ticks: u64, uk: bool) -> Option<String> {
    let at = local_time(ticks)?;
    let date = |at: SYSTEMTIME| Date::new(at.wYear, at.wMonth, at.wDay);
    let day = date(at)?;
    let words = match (day.until(date(unsafe { GetLocalTime() })?), uk) {
        (0, true) => "Сьогодні".into(),
        (0, false) => "Today".into(),
        (1, true) => "Учора".into(),
        (1, false) => "Yesterday".into(),
        _ => clock::full_date(day, uk),
    };
    Some(format!("{words}, {}", clock::time_text(&at, false)))
}

fn local_time(ticks: u64) -> Option<SYSTEMTIME> {
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let [mut utc, mut local] = [SYSTEMTIME::default(); 2];
    unsafe {
        FileTimeToSystemTime(&ft, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some(local)
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Size {
    pub bytes: u64,
    /// The space the files take. Not every file system tells it.
    pub on_disk: Option<u64>,
    pub files: usize,
    pub skipped: usize,
    pub partial: bool,
}

/// The space of a compressed or a sparse file.
fn packed(path: &Path) -> Option<u64> {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut high = 0;
    unsafe {
        SetLastError(NO_ERROR);
        let low = GetCompressedFileSizeW(PCWSTR(path.as_ptr()), Some(&mut high));
        (low != u32::MAX || GetLastError() == NO_ERROR)
            .then_some(u64::from(high) << 32 | u64::from(low))
    }
}

impl Size {
    fn add(&mut self, bytes: u64, on_disk: Option<u64>) -> io::Result<()> {
        let sum = |a: u64, b| a.checked_add(b).ok_or(io::ErrorKind::InvalidData);
        self.bytes = sum(self.bytes, bytes)?;
        self.on_disk = match self.on_disk.zip(on_disk) {
            Some((all, one)) => Some(sum(all, one)?),
            None => None,
        };
        Ok(())
    }

    pub fn exact_bytes(self) -> Option<u64> {
        (!self.partial && self.skipped == 0).then_some(self.bytes)
    }
}

// Each Explorer window runs in its own process. Wait off the UI thread,
// with cancellation points and a separate budget for the actual traversal.
/// One folder may take this long. A new selection cancels it at once.
const SIZE_TIME: Duration = Duration::from_secs(10);
const SIZE_COUNT: usize = 1_000_000;
const SLOT_TIME: Duration = if cfg!(test) {
    Duration::from_secs(1)
} else {
    SIZE_TIME
};

fn size_slot(name: &str, cancel: &impl Fn() -> bool) -> io::Result<SessionMutex> {
    let start = Instant::now();
    loop {
        if cancel() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        match SessionMutex::acquire(name, 50) {
            Ok(guard) => return Ok(guard),
            Err(e) if e.code() == ERROR_TIMEOUT.to_hresult() => {
                if start.elapsed() >= SLOT_TIME {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
            }
            Err(e) => return Err(io::Error::other(e)),
        }
    }
}

/// One selected directory only. Limit automatic work in time and count. Never
/// follow junctions, offline items or directory symlinks.
pub fn size(path: &Path, cancel: impl Fn() -> bool) -> io::Result<Size> {
    let _slot = size_slot(r"Local\new_win.Files.measure", &cancel)?;
    let start = Instant::now();
    measure(path, cancel, || start.elapsed() >= SIZE_TIME)
}

fn measure(path: &Path, cancel: impl Fn() -> bool, expired: impl Fn() -> bool) -> io::Result<Size> {
    if cancel() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    validate(path, true)?;
    let mut pending = vec![path.to_owned()];
    let mut size = Size {
        on_disk: Some(0),
        ..Default::default()
    };
    let mut visited = 0usize;
    while let Some(folder) = pending.pop() {
        if cancel() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        // Empty directories and failing opens also consume the time budget.
        if visited >= SIZE_COUNT || expired() {
            size.partial = true;
            break;
        }
        let handle = match directory::open(&folder) {
            Ok(handle) => handle,
            Err(e) if folder == path => return Err(e),
            Err(_) => {
                size.skipped += 1;
                continue;
            }
        };
        if folder != path
            && !handle
                .metadata()
                .is_ok_and(|m| m.is_dir() && m.file_attributes() & SKIP == 0)
        {
            size.skipped += 1;
            continue;
        }
        let read = directory::each(&handle, |row, name| {
            if cancel() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if visited >= SIZE_COUNT || expired() {
                size.partial = true;
                return Err(io::ErrorKind::TimedOut.into());
            }
            visited += 1;
            let flags = row.FileAttributes;
            if flags & SKIP != 0 {
                size.skipped += 1;
            } else if flags & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
                pending.push(folder.join(OsString::from_wide(name)));
            } else {
                let length = |n: i64| u64::try_from(n).map_err(|_| io::ErrorKind::InvalidData);
                let mut taken = length(row.AllocationSize)?;
                // The record of the folder has their size before packing.
                if flags & (FILE_ATTRIBUTE_COMPRESSED | FILE_ATTRIBUTE_SPARSE_FILE).0 != 0 {
                    taken = packed(&folder.join(OsString::from_wide(name))).unwrap_or(taken);
                }
                size.files += 1;
                size.add(length(row.EndOfFile)?, Some(taken))?;
            }
            Ok(())
        });
        match read {
            Ok(true) => continue,
            Ok(false) => {}
            Err(_) if size.partial => return Ok(size),
            Err(e) if folder == path || e.kind() == io::ErrorKind::Interrupted => return Err(e),
            Err(_) => {
                size.skipped += 1;
                continue;
            }
        }
        // This driver has no such records.
        let entries = match fs::read_dir(&folder) {
            Ok(items) => items,
            Err(e) if folder == path => return Err(e),
            Err(_) => {
                size.skipped += 1;
                continue;
            }
        };
        for entry in entries {
            if cancel() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if visited >= SIZE_COUNT || expired() {
                size.partial = true;
                return Ok(size);
            }
            visited += 1;
            let Ok(entry) = entry else {
                size.skipped += 1;
                continue;
            };
            let Ok(meta) = entry.metadata() else {
                size.skipped += 1;
                continue;
            };
            if meta.file_attributes() & SKIP != 0 {
                size.skipped += 1;
            } else if meta.is_dir() {
                pending.push(entry.path());
            } else if meta.is_file() {
                size.files += 1;
                size.add(meta.len(), None)?;
            }
        }
    }
    Ok(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_that_fails_unexpectedly_only_loses_its_file() {
        let failed = guarded(|| -> io::Result<()> { panic!("this one is meant to fail") });
        assert_eq!(failed.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(guarded(|| Ok(1)).unwrap(), 1);
    }

    #[test]
    fn measurement_lock_also_covers_a_second_process() -> io::Result<()> {
        use std::process::{Command, id};
        const PARENT: &str = "NEW_WIN_MEASUREMENT_TEST_PARENT";
        let name = |pid: u32| format!(r"Local\new_win.test.process.measure.{pid}");
        if let Ok(pid) = std::env::var(PARENT) {
            let pid = pid.parse::<u32>().unwrap();
            let outcome = size_slot(&name(pid), &|| false).map(drop);
            assert_eq!(outcome.unwrap_err().kind(), io::ErrorKind::WouldBlock);
            return Ok(());
        }
        let _guard = size_slot(&name(id()), &|| false)?;
        let child = Command::new(std::env::current_exe()?)
            .arg("--exact")
            .arg(
                concat!(
                    module_path!(),
                    "::measurement_lock_also_covers_a_second_process"
                )
                .split_once("::")
                .unwrap()
                .1,
            )
            .env(PARENT, id().to_string())
            .output()?;
        assert!(child.status.success(), "{child:?}");
        assert!(
            String::from_utf8_lossy(&child.stdout).contains("1 passed"),
            "{child:?}"
        );
        Ok(())
    }

    #[test]
    fn a_waiting_scan_can_cancel_before_reading_the_filesystem() -> io::Result<()> {
        use std::cell::Cell;
        let name = format!(r"Local\new_win.test.measure.{}", std::process::id());
        let first = size_slot(&name, &|| false)?;
        let attempt = || {
            std::thread::scope(|scope| {
                scope
                    .spawn(|| {
                        let waited = Cell::new(false);
                        size_slot(&name, &|| waited.replace(true)).map(drop)
                    })
                    .join()
                    .unwrap()
            })
        };
        assert_eq!(attempt().unwrap_err().kind(), io::ErrorKind::Interrupted);
        drop(first);
        attempt()
    }
    #[test]
    fn a_month_has_the_short_name_that_windows_gives_it() {
        // Noon of 20 December 2024 in London.
        let at = 133_791_696_000_000_000;
        let [en, uk] = [false, true].map(|uk| short_filetime(at, uk).unwrap());
        assert!(en.starts_with("20 Dec 2024, "), "{en}");
        assert!(uk.starts_with("20 гру 2024, "), "{uk}");
    }

    #[test]
    fn a_day_ends_at_midnight_here_and_only_the_last_two_have_names() {
        let now = unsafe { GetLocalTime() };
        let today = Date::new(now.wYear, now.wMonth, now.wDay).unwrap();
        let begins = |days| clock::midnight(today.by(days).unwrap()).unwrap();
        let text = |seconds: u64, uk| {
            let ticks = WINDOWS_EPOCH + seconds * 10_000_000;
            short_filetime(ticks, uk).unwrap()
        };
        let (first, last) = (clock::at(0), clock::at(1439));
        assert_eq!(text(begins(0), true), format!("Сьогодні, {first}"));
        assert_eq!(text(begins(0) - 1, true), format!("Учора, {last}"));
        assert_eq!(text(begins(-1), false), format!("Yesterday, {first}"));
        for other in [begins(-1) - 1, begins(1)] {
            let year = clock::year(other).unwrap().to_string();
            assert!(text(other, true).contains(&year));
        }
    }

    #[test]
    fn size_and_preview_touch_only_disposable_local_files() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("new_win-size-{}", std::process::id()));
        fs::create_dir(&root)?;
        fs::create_dir(root.join("child"))?;
        let a = root.join("test.txt");
        let b = root.join("child").join("приклад.txt");
        fs::write(&a, b"abc")?;
        fs::write(&b, b"de")?;
        assert_eq!(preview(&b)?.text, "de");
        let result = size(&root, || false)?;
        assert_eq!(
            (result.files, result.bytes, result.skipped, result.partial),
            (2, 5, 0, false)
        );
        assert!(result.on_disk.is_some());
        // 64 KiB in whole clusters, and a sparse file without any.
        let big = root.join("child").join("big");
        fs::write(&big, vec![1u8; 65_536])?;
        let more = size(&root, || false)?;
        assert_eq!(more.bytes, 65_541);
        assert!(more.on_disk >= Some(65_536), "{more:?}");
        let file = File::options().write(true).truncate(true).open(&big)?;
        unsafe {
            windows::Win32::System::IO::DeviceIoControl(
                HANDLE(file.as_raw_handle()),
                windows::Win32::System::Ioctl::FSCTL_SET_SPARSE,
                None,
                0,
                None,
                0,
                None,
                None,
            )?;
        }
        file.set_len(16 << 20)?;
        drop(file);
        let sparse = size(&root, || false)?;
        assert_eq!(sparse.bytes, (16 << 20) + 5);
        assert!(sparse.on_disk < Some(1 << 20), "{sparse:?}");
        fs::remove_file(big)?;
        assert!(preview(&root).is_err());
        let empty = root.join("empty");
        fs::create_dir(&empty)?;
        let limited = measure(&empty, || false, || true)?;
        assert!(limited.partial);
        assert_eq!(limited.files, 0);
        assert!(!size(&empty, || false)?.partial);
        fs::remove_dir(empty)?;
        assert_eq!(
            size(&root, || true).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        fs::remove_file(a)?;
        fs::remove_file(b)?;
        fs::remove_dir(root.join("child"))?;
        fs::remove_dir(root)
    }
}
