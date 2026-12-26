//! Archives through the library behind the `tar` command of Windows. Its
//! interface is the public one of libarchive, but Windows does not document
//! that the file is there, so everything about it stays in this module and a
//! missing library is an ordinary answer. Nothing here writes extracted files:
//! names and contents of an archive are foreign data and the caller decides.
use std::{
    collections::HashSet,
    ffi::{CStr, CString, OsStr, c_char, c_int, c_void},
    fmt,
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, Instant, SystemTime},
};
use windows::{
    Win32::{
        Foundation::HMODULE,
        Globalization::{GetLocaleInfoW, GetOEMCP, LOCALE_IDEFAULTCODEPAGE, LOCALE_RETURN_NUMBER},
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        UI::Input::KeyboardAndMouse::{GetKeyboardLayoutList, HKL},
    },
    core::{PCSTR, w},
};

mod rar;

const END: c_int = 1;
/// Warnings still leave a usable result.
const WARN: c_int = -20;
const FATAL: c_int = -30;
const BLOCK: usize = 256 * 1024;
/// How many damaged files are passed by.
pub const REPEATS: usize = 20;
/// More names than this are not shown.
const NAMES: usize = 500_000;
const FILE: u32 = 0o100000;
const FOLDER: u32 = 0o040000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// This Windows has no library for archives.
    Missing,
    /// Not an archive, or one of an unknown kind.
    Unknown,
    /// A password is needed, or this one is wrong.
    Password,
    /// Protected in a way that the library cannot open.
    Locked,
    /// Packed in a way that the library cannot read.
    Unsupported,
    Damaged,
    Os(i32),
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl From<io::Error> for Fault {
    fn from(error: io::Error) -> Self {
        error.raw_os_error().map_or(Self::Damaged, Self::Os)
    }
}

pub type Result<T> = std::result::Result<T, Fault>;

type Raw = *mut c_void;

macro_rules! library {
    ($($field:ident = $name:literal ($($argument:ty),*) $(-> $result:ty)?;)*) => {
        struct Library {
            $($field: unsafe extern "C" fn($($argument),*) $(-> $result)?,)*
        }

        impl Library {
            unsafe fn load(module: HMODULE) -> Option<Self> {
                unsafe {
                    Some(Self {
                        $($field: std::mem::transmute::<
                            unsafe extern "system" fn() -> isize,
                            unsafe extern "C" fn($($argument),*) $(-> $result)?,
                        >(GetProcAddress(
                            module,
                            PCSTR(concat!($name, "\0").as_ptr()),
                        )?),)*
                    })
                }
            }
        }
    };
}

library! {
    error_text = "archive_error_string"(Raw) -> *const c_char;
    format = "archive_format"(Raw) -> c_int;
    read_new = "archive_read_new"() -> Raw;
    read_free = "archive_read_free"(Raw) -> c_int;
    read_zip = "archive_read_support_format_zip"(Raw) -> c_int;
    read_7zip = "archive_read_support_format_7zip"(Raw) -> c_int;
    read_rar = "archive_read_support_format_rar"(Raw) -> c_int;
    read_rar5 = "archive_read_support_format_rar5"(Raw) -> c_int;
    read_tar = "archive_read_support_format_tar"(Raw) -> c_int;
    read_gzip = "archive_read_support_filter_gzip"(Raw) -> c_int;
    read_bzip2 = "archive_read_support_filter_bzip2"(Raw) -> c_int;
    read_xz = "archive_read_support_filter_xz"(Raw) -> c_int;
    read_zstd = "archive_read_support_filter_zstd"(Raw) -> c_int;
    read_password = "archive_read_add_passphrase"(Raw, *const c_char) -> c_int;
    read_options = "archive_read_set_options"(Raw, *const c_char) -> c_int;
    read_seek = "archive_read_set_seek_callback"(Raw, SeekIn) -> c_int;
    read_open = "archive_read_open"(Raw, *mut Stream, *const c_void, ReadIn, *const c_void) -> c_int;
    read_next = "archive_read_next_header"(Raw, *mut Raw) -> c_int;
    read_data = "archive_read_data"(Raw, *mut c_void, usize) -> isize;
    entry_name = "archive_entry_pathname_w"(Raw) -> *const u16;
    entry_bytes = "archive_entry_pathname"(Raw) -> *const c_char;
    entry_kind = "archive_entry_filetype"(Raw) -> u16;
    entry_hard_link = "archive_entry_hardlink_w"(Raw) -> *const u16;
    entry_size = "archive_entry_size"(Raw) -> i64;
    entry_has_size = "archive_entry_size_is_set"(Raw) -> c_int;
    entry_time = "archive_entry_mtime"(Raw) -> i64;
    entry_has_time = "archive_entry_mtime_is_set"(Raw) -> c_int;
    entry_locked = "archive_entry_is_data_encrypted"(Raw) -> c_int;
    entry_new = "archive_entry_new"() -> Raw;
    entry_free = "archive_entry_free"(Raw);
    set_name = "archive_entry_copy_pathname_w"(Raw, *const u16);
    set_kind = "archive_entry_set_filetype"(Raw, u32);
    set_rights = "archive_entry_set_perm"(Raw, u16);
    set_size = "archive_entry_set_size"(Raw, i64);
    set_time = "archive_entry_set_mtime"(Raw, i64, i32);
    write_new = "archive_write_new"() -> Raw;
    write_free = "archive_write_free"(Raw) -> c_int;
    write_close = "archive_write_close"(Raw) -> c_int;
    write_zip = "archive_write_set_format_zip"(Raw) -> c_int;
    write_7zip = "archive_write_set_format_7zip"(Raw) -> c_int;
    write_tar = "archive_write_set_format_pax_restricted"(Raw) -> c_int;
    write_gzip = "archive_write_add_filter_gzip"(Raw) -> c_int;
    write_xz = "archive_write_add_filter_xz"(Raw) -> c_int;
    write_options = "archive_write_set_options"(Raw, *const c_char) -> c_int;
    write_password = "archive_write_set_passphrase"(Raw, *const c_char) -> c_int;
    write_tail = "archive_write_set_bytes_in_last_block"(Raw, c_int) -> c_int;
    write_open = "archive_write_open"(Raw, *mut Stream, *const c_void, WriteOut, *const c_void) -> c_int;
    write_header = "archive_write_header"(Raw, Raw) -> c_int;
    write_data = "archive_write_data"(Raw, *const c_void, usize) -> isize;
}

fn library() -> Result<&'static Library> {
    static LIBRARY: OnceLock<Option<Library>> = OnceLock::new();
    LIBRARY
        .get_or_init(|| unsafe {
            // Never from the folder of the program or the current one.
            let flags = LOAD_LIBRARY_SEARCH_SYSTEM32;
            let module = LoadLibraryExW(w!("archiveint.dll"), None, flags).ok()?;
            Library::load(module)
        })
        .as_ref()
        .ok_or(Fault::Missing)
}

impl Library {
    /// The library tells most reasons only in words.
    unsafe fn fault(&self, raw: Raw) -> Fault {
        let text = unsafe { (self.error_text)(raw) };
        let text = if text.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .to_ascii_lowercase()
        };
        let has = |words: &[&str]| words.iter().any(|word| text.contains(word));
        if has(&["passphrase"]) {
            Fault::Password
        } else if has(&["encrypt", "crypto"]) {
            Fault::Locked
        } else if has(&["unrecognized archive"]) {
            Fault::Unknown
        } else if has(&["unsupported", "not supported"]) {
            Fault::Unsupported
        } else {
            Fault::Damaged
        }
    }
}

/// The file of an archive. The library could open it by itself, but then every
/// program started meanwhile would get it too and keep it open.
struct Stream {
    file: File,
    buffer: Vec<u8>,
    /// Why the file could not be read or written.
    error: Option<Fault>,
    /// Nothing is read after that.
    until: Option<Instant>,
}

type ReadIn = unsafe extern "C" fn(Raw, *mut Stream, *mut *const c_void) -> isize;
type SeekIn = unsafe extern "C" fn(Raw, *mut Stream, i64, c_int) -> i64;
type WriteOut = unsafe extern "C" fn(Raw, *mut Stream, *const c_void, usize) -> isize;

impl Stream {
    /// Lives until the library has let go of it.
    fn new(file: File, buffer: usize) -> *mut Self {
        Box::into_raw(Box::new(Self {
            file,
            buffer: vec![0; buffer],
            error: None,
            until: None,
        }))
    }

    fn told<T>(&mut self, result: io::Result<T>) -> Option<T> {
        result.map_err(|e| self.error = Some(e.into())).ok()
    }

    unsafe extern "C" fn read(_: Raw, stream: *mut Self, data: *mut *const c_void) -> isize {
        let stream = unsafe { &mut *stream };
        if stream.until.is_some_and(|until| Instant::now() > until) {
            return -1;
        }
        let result = stream.file.read(&mut stream.buffer);
        unsafe { *data = stream.buffer.as_ptr().cast() };
        stream.told(result).map_or(-1, |n| n as isize)
    }

    unsafe extern "C" fn seek(_: Raw, stream: *mut Self, offset: i64, from: c_int) -> i64 {
        let stream = unsafe { &mut *stream };
        let to = match from {
            0 => SeekFrom::Start(offset.max(0) as u64),
            1 => SeekFrom::Current(offset),
            _ => SeekFrom::End(offset),
        };
        // A damaged archive can ask for a place before the file.
        stream.file.seek(to).map_or(FATAL.into(), |at| at as i64)
    }

    unsafe extern "C" fn write(_: Raw, stream: *mut Self, data: *const c_void, n: usize) -> isize {
        let stream = unsafe { &mut *stream };
        let data = unsafe { std::slice::from_raw_parts(data.cast(), n) };
        let result = stream.file.write_all(data);
        stream.told(result).map_or(-1, |()| n as isize)
    }
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

/// The code page that older programs used for names. English Windows says
/// little about it, so there the keyboards of the user tell the language.
fn console_page() -> u32 {
    const ENGLISH: u32 = 437;
    unsafe {
        let system = GetOEMCP();
        if system != ENGLISH {
            return system;
        }
        let mut keyboards = [HKL::default(); 16];
        let count = GetKeyboardLayoutList(Some(&mut keyboards)).max(0) as usize;
        let page = |keyboard: &HKL| {
            let mut page = 0u32;
            let data = std::slice::from_raw_parts_mut((&raw mut page).cast::<u16>(), 2);
            let language = keyboard.0 as usize as u32 & 0xffff;
            let kind = LOCALE_IDEFAULTCODEPAGE | LOCALE_RETURN_NUMBER;
            (GetLocaleInfoW(language, kind, Some(data)) > 0 && page > 1).then_some(page)
        };
        let mut pages = keyboards.iter().take(count).filter_map(page);
        pages.find(|page| *page != ENGLISH).unwrap_or(system)
    }
}
fn password(text: &str) -> Result<CString> {
    CString::new(text).map_err(|_| Fault::Password)
}

unsafe fn text(from: *const u16) -> Option<String> {
    if from.is_null() {
        return None;
    }
    let length = (0..).take_while(|&n| unsafe { *from.add(n) } != 0).count();
    let units = unsafe { std::slice::from_raw_parts(from, length) };
    Some(String::from_utf16_lossy(units))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
    /// A link, a device or anything else that is not plain contents.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// As it is written in the archive. Not a safe path.
    pub name: String,
    pub kind: Kind,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    /// The contents need a password.
    pub locked: bool,
}

/// Goes through an archive from its beginning to its end.
pub struct Reader {
    library: &'static Library,
    raw: Raw,
    stream: *mut Stream,
    /// Nothing can be read any more.
    broken: bool,
    path: PathBuf,
    /// How many entries were met.
    met: usize,
    /// Of what was read from this entry.
    crc: u32,
    /// What it has to be, for a RAR.
    sums: Option<Vec<Option<u32>>>,
}

// The library keeps no state for a thread, one worker at a time uses it.
unsafe impl Send for Reader {}

impl Drop for Reader {
    fn drop(&mut self) {
        unsafe {
            (self.library.read_free)(self.raw);
            drop(Box::from_raw(self.stream));
        }
    }
}

impl Reader {
    pub fn open(path: &Path, secret: Option<&str>) -> Result<Self> {
        let library = library()?;
        let file = File::open(path)?;
        let l = library;
        unsafe {
            let raw = (l.read_new)();
            if raw.is_null() {
                return Err(Fault::Missing);
            }
            let reader = Self {
                library,
                raw,
                stream: Stream::new(file, BLOCK),
                broken: false,
                path: path.to_owned(),
                met: 0,
                crc: 0,
                sums: None,
            };
            // Only what is wanted. Others could name files outside the archive
            // or start programs. A missing kind is reported when it is met.
            for support in [
                l.read_zip,
                l.read_7zip,
                l.read_rar,
                l.read_rar5,
                l.read_tar,
                l.read_gzip,
                l.read_bzip2,
                l.read_xz,
                l.read_zstd,
            ] {
                support(raw);
            }
            // Names that do not tell how they are written.
            let console = format!("CP{}", console_page());
            for option in [
                format!("zip:hdrcharset={console}"),
                format!("rar:hdrcharset={console}"),
                "tar:hdrcharset=UTF-8".into(),
            ] {
                // Without it such names are only harder to read.
                (l.read_options)(raw, password(&option)?.as_ptr());
            }
            if let Some(secret) = secret.filter(|s| !s.is_empty()) {
                (l.read_password)(raw, password(secret)?.as_ptr());
            }
            (l.read_seek)(raw, Stream::seek);
            let none = std::ptr::null();
            if (l.read_open)(raw, reader.stream, none, Stream::read, none) < WARN {
                return Err(reader.fault());
            }
            Ok(reader)
        }
    }

    /// To the next name of a packed archive can be gigabytes. The time counts
    /// from the first one, whatever a slow drive needed until then.
    fn limit(&mut self, time: Duration) {
        if self.met == 1 {
            unsafe { (*self.stream).until = Instant::now().checked_add(time) };
        }
    }

    fn fault(&self) -> Fault {
        let error = unsafe { (*self.stream).error.clone() };
        error.unwrap_or_else(|| unsafe { self.library.fault(self.raw) })
    }

    /// The next one. The entry before it need not be read to its end.
    pub fn entry(&mut self) -> Result<Option<Entry>> {
        if self.broken {
            return Err(Fault::Damaged);
        }
        let l = self.library;
        unsafe {
            let mut entry = std::ptr::null_mut();
            let code = (l.read_next)(self.raw, &mut entry);
            if code == END {
                return Ok(None);
            }
            if code < WARN || entry.is_null() {
                self.broken = true;
                return Err(self.fault());
            }
            self.met += 1;
            self.crc = 0;
            let name = text((l.entry_name)(entry)).or_else(|| {
                let bytes = (l.entry_bytes)(entry);
                (!bytes.is_null()).then(|| CStr::from_ptr(bytes).to_string_lossy().into())
            });
            let link = !(l.entry_hard_link)(entry).is_null();
            let time = (l.entry_has_time)(entry) != 0;
            let time = time.then(|| (l.entry_time)(entry)).filter(|t| *t > 0);
            Ok(Some(Entry {
                name: name.unwrap_or_default(),
                kind: match u32::from((l.entry_kind)(entry)) {
                    FILE if !link => Kind::File,
                    FOLDER => Kind::Folder,
                    _ => Kind::Other,
                },
                size: ((l.entry_has_size)(entry) != 0).then(|| (l.entry_size)(entry).max(0) as u64),
                modified: time.and_then(|t| {
                    SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(t as u64))
                }),
                locked: (l.entry_locked)(entry) == 1,
            }))
        }
    }

    /// Contents of the current entry. Zero at the end.
    pub fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let l = self.library;
        unsafe {
            let n = (l.read_data)(self.raw, buffer.as_mut_ptr().cast(), buffer.len());
            if n < 0 {
                self.broken |= n <= FATAL as isize;
                return Err(self.fault());
            }
            let n = n as usize;
            if self.is_rar() {
                self.crc = rar::crc(self.crc, &buffer[..n]);
                if n == 0 && self.sum().is_some_and(|sum| sum != self.crc) {
                    return Err(Fault::Damaged);
                }
            }
            Ok(n)
        }
    }

    /// The checksum of this entry, when nobody else compares it.
    fn sum(&mut self) -> Option<u32> {
        if !self.is_rar() {
            return None;
        }
        let sums = self.sums.get_or_insert_with(|| rar::sums(&self.path));
        *sums.get(self.met.checked_sub(1)?)?
    }

    fn is_rar(&self) -> bool {
        let format = unsafe { (self.library.format)(self.raw) } & 0xff_0000;
        matches!(format, 0xd_0000 | 0x10_0000)
    }

    /// Nothing more comes out of this reader.
    pub fn is_broken(&self) -> bool {
        self.broken
    }

    /// The names can be read without the contents.
    fn has_index(&self) -> bool {
        unsafe { (self.library.format)(self.raw) & 0xff_0000 != 0x3_0000 }
    }
}

/// Longest first, so that nothing is left of "name.tar.gz".
const ENDINGS: [&str; 13] = [
    ".tar.zst", ".tar.bz2", ".tar.gz", ".tar.xz", ".tzst", ".tbz2", ".tgz", ".txz", ".tbz", ".zip",
    ".rar", ".tar", ".7z",
];

/// The name of an archive without its ending. None for other files.
pub fn stem(name: &str) -> Option<&str> {
    let before = |ending: &&str| {
        let at = name.len().checked_sub(ending.len()).filter(|at| *at > 0)?;
        let tail = name.get(at..)?;
        tail.eq_ignore_ascii_case(ending).then_some(&name[..at])
    };
    ENDINGS.iter().find_map(before)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub files: usize,
    pub size: u64,
    /// The names go on, but reading them all takes too long.
    pub more: bool,
    /// A password is needed.
    pub locked: bool,
}

/// What a question about an archive tells. Call it from a worker.
pub fn inspect(path: &Path, limit: Duration, stop: impl Fn() -> bool) -> Result<Summary> {
    let mut reader = Reader::open(path, None)?;
    let mut found = Summary::default();
    loop {
        match reader.entry() {
            Ok(Some(entry)) => {
                // Tar has its names between the contents.
                if !reader.has_index() {
                    reader.limit(limit);
                }
                found.locked |= entry.locked;
                if entry.kind == Kind::File {
                    found.files += 1;
                    found.size = found.size.saturating_add(entry.size.unwrap_or(0));
                }
            }
            Ok(None) => break,
            // Even the names are protected.
            Err(Fault::Password) => found.locked = true,
            Err(Fault::Damaged) if reader.met > 0 => found.more = true,
            Err(fault) => return Err(fault),
        }
        found.more |= stop();
        if found.more || reader.is_broken() {
            break;
        }
    }
    // A password would be of no use for some kinds.
    if found.locked && unlock(path, "") == Err(Fault::Locked) {
        return Err(Fault::Locked);
    }
    Ok(found)
}

/// Reads the smallest protected file, which proves the password.
pub fn unlock(path: &Path, secret: &str) -> Result<()> {
    let mut smallest = None;
    let mut reader = Reader::open(path, Some(secret))?;
    let mut n = 0;
    while let Some(entry) = reader.entry()? {
        let size = entry.size.unwrap_or(u64::MAX);
        if entry.locked
            && entry.kind == Kind::File
            && size > 0
            && smallest.is_none_or(|(_, least)| size < least)
        {
            smallest = Some((n, size));
        }
        n += 1;
    }
    let Some((wanted, _)) = smallest else {
        return Ok(());
    };
    let mut reader = Reader::open(path, Some(secret))?;
    for _ in 0..=wanted {
        reader.entry()?;
    }
    let mut buffer = vec![0; BLOCK];
    while reader.read(&mut buffer)? > 0 {}
    Ok(())
}

/// The folders and the last name, however they are written.
pub fn parts(name: &str) -> impl Iterator<Item = &str> {
    name.split(['/', '\\'])
        .filter(|part| !matches!(*part, "" | "."))
}

/// Some items of one folder of an archive, with everything inside them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chosen {
    /// Empty for the top of the archive, otherwise names between slashes.
    pub folder: String,
    pub names: HashSet<String>,
}

impl Chosen {
    pub fn takes(&self, name: &str) -> bool {
        let mut rest = parts(name);
        parts(&self.folder).all(|part| rest.next() == Some(part))
            && rest.next().is_some_and(|part| self.names.contains(part))
    }

    /// What comes out loses this beginning.
    pub fn base(&self) -> PathBuf {
        parts(&self.folder).collect()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lock {
    #[default]
    None,
    Password,
    /// No password would help, only the names can be read.
    Closed,
}

#[derive(Debug, Default)]
pub struct List {
    pub entries: Vec<Entry>,
    /// False when it is damaged further on or has too many names.
    pub whole: bool,
    pub lock: Lock,
    /// The archive keeps a sum of every file, so damage is noticed.
    pub sums: bool,
}

impl List {
    /// Of those files that `takes` lets through.
    pub fn summary(&self, takes: impl Fn(&Entry) -> bool) -> Summary {
        let mut found = Summary {
            more: !self.whole,
            ..Default::default()
        };
        let files = self.entries.iter().filter(|e| e.kind == Kind::File);
        for entry in files.filter(|e| takes(e)) {
            found.files += 1;
            found.size = found.size.saturating_add(entry.size.unwrap_or(0));
            found.locked |= entry.locked;
        }
        found
    }
}

/// All names, or those that can be read in such a time. Stops early when `go`
/// is false.
pub fn names(path: &Path, limit: Option<Duration>, go: impl Fn() -> bool) -> Result<List> {
    let mut reader = Reader::open(path, None)?;
    let mut found = List::default();
    while go() && found.entries.len() < NAMES {
        match reader.entry() {
            Ok(Some(entry)) => {
                if let Some(limit) = limit {
                    reader.limit(limit);
                }
                found.entries.push(entry);
            }
            Ok(None) => {
                found.whole = true;
                break;
            }
            Err(fault) if found.entries.is_empty() => return Err(fault),
            Err(_) => break,
        }
    }
    found.sums = reader.has_index();
    Ok(found)
}

/// All names, and whether a password opens the contents.
pub fn list(path: &Path, go: impl Fn() -> bool) -> Result<List> {
    let mut found = names(path, None, go)?;
    if found.entries.iter().any(|entry| entry.locked) {
        found.lock = match unlock(path, "") {
            Err(Fault::Locked) => Lock::Closed,
            _ => Lock::Password,
        };
    }
    Ok(found)
}

/// Opens it again behind the entries that were already read. Nothing when
/// that is not possible or `go` is false.
pub fn behind(
    path: &Path,
    secret: Option<&str>,
    seen: usize,
    go: impl Fn() -> bool,
) -> Option<Reader> {
    let mut reader = Reader::open(path, secret).ok()?;
    for _ in 0..seen {
        if !go() || !matches!(reader.entry(), Ok(Some(_))) {
            return None;
        }
    }
    Some(reader)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Checked {
    pub files: usize,
    /// By the names in the archive.
    pub failed: Vec<(String, Fault)>,
    /// What comes after this could not be read.
    pub torn: Option<Fault>,
    /// Files that were read, but have no sum to compare.
    pub unproven: usize,
}

/// Reads all files and writes nothing. `go` gets the bytes that were read and
/// ends the work with false, then there is no result.
pub fn check(
    path: &Path,
    secret: Option<&str>,
    go: impl Fn(u64) -> bool,
) -> Result<Option<Checked>> {
    let mut reader = Reader::open(path, secret)?;
    let mut found = Checked::default();
    let mut buffer = vec![0; BLOCK];
    let (mut seen, mut repeats) = (0, 0);
    loop {
        if !go(0) {
            return Ok(None);
        }
        let entry = match reader.entry() {
            Ok(Some(entry)) => entry,
            Ok(None) => return Ok(Some(found)),
            Err(fault) => {
                found.torn = Some(fault);
                return Ok(Some(found));
            }
        };
        seen += 1;
        if entry.kind == Kind::File {
            found.files += 1;
            let mut size = 0;
            let fault = loop {
                match reader.read(&mut buffer) {
                    Ok(0) => {
                        let wrong = entry.size.is_some_and(|told| told != size);
                        let unproven = size > 0 && reader.is_rar() && reader.sum().is_none();
                        found.unproven += usize::from(unproven);
                        break wrong.then_some(Fault::Damaged);
                    }
                    Ok(n) => {
                        size += n as u64;
                        if entry.size.is_some_and(|told| size > told) {
                            break Some(Fault::Damaged);
                        }
                        if !go(n as u64) {
                            return Ok(None);
                        }
                    }
                    Err(fault) => break Some(fault),
                }
            };
            found.failed.extend(fault.map(|fault| (entry.name, fault)));
        }
        if reader.is_broken() {
            // Files after a damaged one can still be whole.
            repeats += 1;
            let next = (repeats <= REPEATS).then(|| behind(path, secret, seen, || go(0)));
            match next.flatten() {
                Some(next) => reader = next,
                None if !go(0) => return Ok(None),
                None => {
                    found.torn = Some(Fault::Damaged);
                    return Ok(Some(found));
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Zip,
    SevenZip,
    Tar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    None,
    Standard,
    Smallest,
}

impl Format {
    /// Tar itself packs nothing, so its ending tells what is around it.
    pub fn ending(self, level: Level) -> &'static str {
        match (self, level) {
            (Self::Zip, _) => ".zip",
            (Self::SevenZip, _) => ".7z",
            (Self::Tar, Level::None) => ".tar",
            (Self::Tar, Level::Standard) => ".tar.gz",
            (Self::Tar, Level::Smallest) => ".tar.xz",
        }
    }

    /// Whether an archive of this kind can have a password.
    pub fn locks(self) -> bool {
        self == Self::Zip
    }
}

pub struct Writer {
    library: &'static Library,
    raw: Raw,
    stream: *mut Stream,
}

unsafe impl Send for Writer {}

impl Drop for Writer {
    fn drop(&mut self) {
        unsafe {
            (self.library.write_free)(self.raw);
            drop(Box::from_raw(self.stream));
        }
    }
}

impl Writer {
    /// Writes over an existing file. Only ZIP can have a password.
    pub fn create(path: &Path, format: Format, level: Level, secret: Option<&str>) -> Result<Self> {
        let library = library()?;
        let file = File::create(path)?;
        let l = library;
        unsafe {
            let raw = (l.write_new)();
            if raw.is_null() {
                return Err(Fault::Missing);
            }
            let writer = Self {
                library,
                raw,
                stream: Stream::new(file, 0),
            };
            let set = match format {
                Format::Zip => l.write_zip,
                Format::SevenZip => l.write_7zip,
                Format::Tar => l.write_tar,
            };
            writer.check(set(raw))?;
            if format == Format::Zip {
                writer.check((l.write_options)(raw, c"zip:hdrcharset=UTF-8".as_ptr()))?;
            }
            let options = match (format, level) {
                (Format::Zip, Level::None) => Some(c"zip:compression=store"),
                (Format::Zip, Level::Smallest) => Some(c"zip:compression-level=9"),
                (Format::SevenZip, Level::None) => Some(c"7zip:compression=store"),
                (Format::SevenZip, Level::Smallest) => Some(c"7zip:compression-level=9"),
                (Format::Tar, Level::Standard) => {
                    writer.check((l.write_gzip)(raw))?;
                    None
                }
                (Format::Tar, Level::Smallest) => {
                    writer.check((l.write_xz)(raw))?;
                    None
                }
                _ => None,
            };
            if let Some(options) = options {
                writer.check((l.write_options)(raw, options.as_ptr()))?;
            }
            if let Some(secret) = secret {
                if !format.locks() {
                    return Err(Fault::Unsupported);
                }
                // A weaker kind must never be used silently.
                writer.check((l.write_options)(raw, c"zip:encryption=aes256".as_ptr()))?;
                writer.check((l.write_password)(raw, password(secret)?.as_ptr()))?;
            }
            // Without zeros behind the end.
            writer.check((l.write_tail)(raw, 1))?;
            let none = std::ptr::null();
            writer.check((l.write_open)(
                raw,
                writer.stream,
                none,
                Stream::write,
                none,
            ))?;
            Ok(writer)
        }
    }

    fn check(&self, code: c_int) -> Result<()> {
        if code < WARN {
            return Err(self.fault());
        }
        Ok(())
    }

    /// A full disk is an error of Windows, not of the archive.
    fn fault(&self) -> Fault {
        let error = unsafe { (*self.stream).error.clone() };
        error.unwrap_or_else(|| unsafe { self.library.fault(self.raw) })
    }

    pub fn add(
        &mut self,
        name: &str,
        folder: bool,
        size: u64,
        modified: Option<SystemTime>,
    ) -> Result<()> {
        let l = self.library;
        unsafe {
            let entry = (l.entry_new)();
            if entry.is_null() {
                return Err(Fault::Missing);
            }
            (l.set_name)(entry, wide(OsStr::new(name)).as_ptr());
            (l.set_kind)(entry, if folder { FOLDER } else { FILE });
            (l.set_rights)(entry, if folder { 0o755 } else { 0o644 });
            (l.set_size)(entry, size as i64);
            if let Some(age) = modified.and_then(|m| m.duration_since(SystemTime::UNIX_EPOCH).ok())
            {
                (l.set_time)(entry, age.as_secs() as i64, 0);
            }
            let code = (l.write_header)(self.raw, entry);
            (l.entry_free)(entry);
            self.check(code)
        }
    }

    pub fn write(&mut self, mut data: &[u8]) -> Result<()> {
        while !data.is_empty() {
            let n =
                unsafe { (self.library.write_data)(self.raw, data.as_ptr().cast(), data.len()) };
            // Zero: more than the size that was announced.
            if n <= 0 {
                return Err(if n < 0 { self.fault() } else { Fault::Damaged });
            }
            data = &data[n as usize..];
        }
        Ok(())
    }

    /// Without this the archive has no end.
    pub fn finish(self) -> Result<()> {
        self.check(unsafe { (self.library.write_close)(self.raw) })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("new-win-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// Names that end with a slash are folders.
    pub(crate) fn pack(path: &Path, format: Format, secret: Option<&str>, all: &[(&str, &[u8])]) {
        // Tests change the headers of a plain tar.
        let level = match format {
            Format::Tar => Level::None,
            _ => Level::Standard,
        };
        let mut writer = Writer::create(path, format, level, secret).unwrap();
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        for (name, data) in all {
            let folder = name.ends_with('/');
            let size = data.len() as u64;
            writer.add(name, folder, size, Some(time)).unwrap();
            writer.write(data).unwrap();
        }
        writer.finish().unwrap();
    }

    pub(crate) fn read(path: &Path, secret: Option<&str>) -> Result<Vec<(Entry, Vec<u8>)>> {
        let mut reader = Reader::open(path, secret)?;
        let mut all = Vec::new();
        while let Some(entry) = reader.entry()? {
            let (mut data, mut part) = (Vec::new(), [0; 1000]);
            loop {
                match reader.read(&mut part)? {
                    0 => break,
                    n => data.extend(&part[..n]),
                }
            }
            all.push((entry, data));
        }
        Ok(all)
    }

    #[test]
    fn names_behind_a_large_file_are_waited_for_only_so_long() {
        let folder = folder("archive-limit");
        let path = folder.join("a.tar.gz");
        // Nothing that could be packed, more than is read at once.
        let mut seed = 1u32;
        let noise = std::iter::repeat_with(|| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        });
        let data: Vec<_> = noise.take(BLOCK * 4).collect();
        let mut writer = Writer::create(&path, Format::Tar, Level::Standard, None).unwrap();
        for (name, data) in [("a.bin", &data[..]), ("b.txt", b"b")] {
            writer.add(name, false, data.len() as u64, None).unwrap();
            writer.write(data).unwrap();
        }
        writer.finish().unwrap();
        for (limit, files) in [(Duration::ZERO, 1), (Duration::MAX, 2)] {
            let found = names(&path, Some(limit), || true).unwrap();
            assert_eq!((found.entries.len(), found.whole), (files, files == 2));
            let sum = inspect(&path, limit, || false).unwrap();
            assert_eq!((sum.files, sum.more), (files, files == 1));
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn every_kind_gives_back_names_and_contents() {
        let folder = folder("archive-kinds");
        let long = vec![7; 300_000];
        for (format, name) in [
            (Format::Zip, "a.zip"),
            (Format::SevenZip, "a.7z"),
            (Format::Tar, "a.tar"),
        ] {
            let path = folder.join(name);
            let all: [(&str, &[u8]); 3] = [
                ("Тека/", b""),
                ("Тека/Звіт їжак.txt", "вміст".as_bytes()),
                ("long.bin", &long),
            ];
            pack(&path, format, None, &all);
            let mut found = read(&path, None).unwrap();
            found.sort_by_key(|(e, _)| all.iter().position(|a| a.0 == e.name));
            assert_eq!(found.len(), 3, "{name}");
            for ((entry, data), (wanted, contents)) in found.iter().zip(all) {
                assert_eq!((&*entry.name, &**data), (wanted, contents));
                assert_eq!(entry.kind == Kind::Folder, wanted.ends_with('/'));
                assert!(!entry.locked && entry.modified.is_some());
            }
            let found = inspect(&path, Duration::MAX, || false).unwrap();
            assert_eq!((found.files, found.size, found.locked), (2, 300_010, false));
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Windows cannot make a RAR, so these two are put together by hand.
    // shortcut: files without compression, a packed one needs a sample of WinRAR.
    #[test]
    fn a_rar_of_both_kinds_gives_back_names_and_contents() {
        let crc = |data: &[u8]| rar::crc(0, data);
        assert_eq!(crc(b"123456789"), 0xcbf4_3926);
        let data = "вміст".as_bytes();
        let size = data.len() as u8;
        let old = |body: Vec<u8>| [&crc(&body).to_le_bytes()[..2], &body].concat();
        let four = {
            let name = b"notes.txt";
            let mut file = vec![0x74, 0, 0x80, 32 + name.len() as u8, 0];
            file.extend([size, 0, 0, 0, size, 0, 0, 0, 2]);
            file.extend(crc(data).to_le_bytes());
            // A time of DOS, the version, "stored", the length of the name.
            file.extend([
                0,
                0x60,
                0x98,
                0x5d,
                20,
                0x30,
                name.len() as u8,
                0,
                0x20,
                0,
                0,
                0,
            ]);
            file.extend(name);
            [
                b"Rar!\x1a\x07\x00".to_vec(),
                old([&[0x73, 0, 0, 13, 0][..], &[0; 6]].concat()),
                old(file),
                data.to_vec(),
                old(vec![0x7b, 0, 0x40, 7, 0]),
            ]
            .concat()
        };
        let new = |body: Vec<u8>| {
            let body = [&[body.len() as u8][..], &body].concat();
            [&crc(&body).to_le_bytes()[..], &body].concat()
        };
        let five = {
            let name = "Звіт їжак.txt".as_bytes();
            // The data follows, there is a time and a checksum.
            let mut file = vec![2, 2, size, 6, size, 0x20];
            file.extend(1_700_000_000u32.to_le_bytes());
            file.extend(crc(data).to_le_bytes());
            file.extend([0, 0, name.len() as u8]);
            file.extend(name);
            [
                b"Rar!\x1a\x07\x01\x00".to_vec(),
                new(vec![1, 0, 0]),
                new(file),
                data.to_vec(),
                new(vec![5, 0, 0]),
            ]
            .concat()
        };
        let folder = folder("archive-rar");
        for (bytes, name) in [(four, "notes.txt"), (five, "Звіт їжак.txt")] {
            let path = folder.join("a.rar");
            std::fs::write(&path, &bytes).unwrap();
            let found = read(&path, None).unwrap();
            assert_eq!(found.len(), 1, "{name}");
            assert_eq!((&*found[0].0.name, &*found[0].1), (name, data));
            assert!(!found[0].0.locked && found[0].0.modified.is_some());
            let sum = inspect(&path, Duration::MAX, || false).unwrap();
            assert_eq!((sum.files, sum.size), (1, u64::from(size)));
            let checked = |of| Checked { files: 1, ..of };
            let whole = check(&path, None, |_| true).unwrap().unwrap();
            assert_eq!(whole, checked(Checked::default()));
            // One changed byte of the contents is noticed.
            let at = bytes.windows(data.len()).position(|w| w == data).unwrap();
            let mut broken = bytes.clone();
            broken[at] ^= 1;
            std::fs::write(&path, broken).unwrap();
            assert_eq!(read(&path, None).err(), Some(Fault::Damaged), "{name}");
            let failed = vec![(name.to_owned(), Fault::Damaged)];
            let found = check(&path, None, |_| true).unwrap().unwrap();
            assert_eq!(
                found,
                checked(Checked {
                    failed,
                    ..Checked::default()
                })
            );
            // Any other damage ends the list and never the program.
            for at in 0..bytes.len() {
                let mut broken = bytes.clone();
                broken[at] = !broken[at];
                std::fs::write(&path, &broken).unwrap();
                rar::sums(&path);
                std::fs::write(&path, &bytes[..at]).unwrap();
                assert!(rar::sums(&path).len() <= 1);
            }
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_password_is_needed_and_has_to_be_right() {
        let folder = folder("archive-password");
        let path = folder.join("a.zip");
        let all: [(&str, &[u8]); 2] = [("big.txt", &[1; 9000]), ("small.txt", b"secret")];
        pack(&path, Format::Zip, Some("пароль 1"), &all);
        assert!(inspect(&path, Duration::MAX, || false).unwrap().locked);
        assert_eq!(unlock(&path, "пароль 1"), Ok(()));
        assert_eq!(unlock(&path, "wrong"), Err(Fault::Password));
        assert_eq!(unlock(&path, ""), Err(Fault::Password));
        // The names are not secret.
        let mut reader = Reader::open(&path, None).unwrap();
        assert_eq!(reader.entry().unwrap().unwrap().name, "big.txt");
        assert_eq!(reader.read(&mut [0; 10]), Err(Fault::Password));
        drop(reader);
        assert_eq!(read(&path, Some("пароль 1")).unwrap()[1].1, b"secret");
        let writer = Writer::create(
            &folder.join("a.7z"),
            Format::SevenZip,
            Level::None,
            Some("x"),
        );
        assert_eq!(writer.err(), Some(Fault::Unsupported));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_check_names_the_damaged_files_and_can_be_stopped() {
        let folder = folder("archive-check");
        let noise: Vec<u8> = (1..90_000u64)
            .map(|n| (n.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 51 ^ n >> 3) as u8)
            .collect();
        let all: [(&str, &[u8]); 4] = [
            ("one.txt", b"1"),
            ("set/bad.bin", &noise),
            ("empty/", b""),
            ("two.txt", b"2"),
        ];
        let path = folder.join("a.zip");
        pack(&path, Format::Zip, None, &all);
        let read = std::cell::Cell::new(0);
        let counted = |n| {
            read.set(read.get() + n);
            true
        };
        let good = check(&path, None, counted).unwrap().unwrap();
        assert_eq!((good.files, good.failed, good.torn), (3, vec![], None));
        assert_eq!(read.get(), noise.len() as u64 + 2);
        assert_eq!(check(&path, None, |n| n == 0), Ok(None));
        let mut data = std::fs::read(&path).unwrap();
        data[2000] ^= 255;
        std::fs::write(&path, &data).unwrap();
        let bad = check(&path, None, |_| true).unwrap().unwrap();
        assert_eq!(bad.failed, [("set/bad.bin".into(), Fault::Damaged)]);
        assert_eq!((bad.files, bad.torn), (3, None));
        // Checking changes nothing.
        assert_eq!(std::fs::read(&path).unwrap(), data);
        let locked = folder.join("b.zip");
        pack(&locked, Format::Zip, Some("right"), &all);
        let wrong = check(&locked, Some("no"), |_| true).unwrap().unwrap();
        assert_eq!(wrong.failed[0], ("one.txt".into(), Fault::Password));
        let right = check(&locked, Some("right"), |_| true).unwrap().unwrap();
        assert!(right.failed.is_empty() && right.torn.is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_list_has_names_without_a_password() {
        let folder = folder("archive-list");
        let path = folder.join("a.zip");
        let all: [(&str, &[u8]); 2] = [("set/a.txt", b"a"), ("b.txt", b"b")];
        pack(&path, Format::Zip, Some("right"), &all);
        let found = list(&path, || true).unwrap();
        assert!(found.whole && found.sums && found.lock == Lock::Password);
        assert_eq!(found.entries.len(), 2);
        assert!(!list(&path, || false).unwrap().whole);
        let path = folder.join("a.tar");
        pack(&path, Format::Tar, None, &all);
        let found = list(&path, || true).unwrap();
        assert!(found.whole && !found.sums && found.lock == Lock::None);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_choice_takes_whole_names_of_one_folder() {
        let chosen = |folder: &str, names: &[&str]| Chosen {
            folder: folder.into(),
            names: names.iter().map(|name| name.to_string()).collect(),
        };
        let top = chosen("", &["set", "a.txt"]);
        assert!(
            ["set/", "set/x/y", r"set\x", "./a.txt"]
                .iter()
                .all(|n| top.takes(n))
        );
        assert!(
            !["set2/x", "b/a.txt", "", "A.txt"]
                .iter()
                .any(|n| top.takes(n))
        );
        let deep = chosen("set/x", &["y"]);
        assert!(deep.takes("set/x/y/z") && !deep.takes("set/x") && !deep.takes("y"));
        assert_eq!(deep.base(), Path::new(r"set\x"));
    }

    /// Older programs write names in the code page of the console.
    #[test]
    fn a_name_without_unicode_is_still_readable() {
        use windows::Win32::Globalization::{MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
        let folder = folder("archive-names");
        let path = folder.join("a.zip");
        pack(&path, Format::Zip, None, &[("aaaa.txt", b"1")]);
        let mut bytes = std::fs::read(&path).unwrap();
        for at in 0..bytes.len() - 4 {
            if &bytes[at..at + 4] == b"aaaa" {
                bytes[at..at + 4].copy_from_slice(&[0x92, 0xa5, 0xaa, 0xe1]);
            }
        }
        std::fs::write(&path, bytes).unwrap();
        let mut wanted = [0; 4];
        let oem = &[0x92, 0xa5, 0xaa, 0xe1];
        unsafe {
            MultiByteToWideChar(
                console_page(),
                MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
                oem,
                Some(&mut wanted),
            )
        };
        let wanted = String::from_utf16_lossy(&wanted) + ".txt";
        assert_eq!(read(&path, None).unwrap()[0].0.name, wanted);
        // Programs from other systems write UTF-8 into tar without telling it.
        let path = folder.join("a.tar");
        pack(&path, Format::Tar, None, &[("aaaa.txt", b"1")]);
        let mut bytes = std::fs::read(&path).unwrap();
        let old: u32 = 4 * 0x61;
        let new: u32 = "їж".bytes().map(u32::from).sum();
        bytes[..4].copy_from_slice("їж".as_bytes());
        let sum = std::str::from_utf8(&bytes[148..154]).unwrap().trim();
        let sum = u32::from_str_radix(sum, 8).unwrap() + new - old;
        bytes[148..154].copy_from_slice(format!("{sum:06o}").as_bytes());
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(read(&path, None).unwrap()[0].0.name, "їж.txt");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_archive_is_known_by_its_ending() {
        assert_eq!(stem("Звіт.v2.ZIP"), Some("Звіт.v2"));
        assert_eq!(stem("a.tar.gz"), Some("a"));
        assert_eq!(
            [".zip", "zip", "a.gz", "a.zip.txt", "їж"].map(stem),
            [None; 5]
        );
    }

    #[test]
    fn damage_and_other_files_are_told_apart() {
        let folder = folder("archive-damage");
        let path = folder.join("a.zip");
        let noise: Vec<u8> = (0..90_000u64)
            .map(|n| {
                let n = (n + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
                ((n ^ n >> 31).wrapping_mul(0xbf58_476d_1ce4_e5b9) >> 56) as u8
            })
            .collect();
        pack(&path, Format::Zip, None, &[("noise.bin", &noise)]);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[40_000] ^= 255;
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(read(&path, None), Err(Fault::Damaged));
        std::fs::write(&path, b"This is only a text.").unwrap();
        assert_eq!(read(&path, None), Err(Fault::Unknown));
        let gone = read(&folder.join("none.zip"), None);
        assert_eq!(gone, Err(Fault::Os(2)));
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Handles of this process that lead to the file and go to started programs.
    fn inherited(path: &Path) -> usize {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{
            Foundation::{GetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT},
            Storage::FileSystem::{
                FILE_NAME_NORMALIZED, FILE_TYPE_DISK, GetFileType, GetFinalPathNameByHandleW,
            },
        };
        let name = |handle| {
            let mut text = [0u16; 1024];
            let n = unsafe { GetFinalPathNameByHandleW(handle, &mut text, FILE_NAME_NORMALIZED) };
            text[..(n as usize).min(1024)].to_vec()
        };
        let own = std::fs::File::open(path).unwrap();
        let own = name(HANDLE(own.as_raw_handle()));
        (4..0x4000usize)
            .step_by(4)
            .map(|n| HANDLE(n as *mut _))
            .filter(|&handle| {
                let mut flags = 0;
                unsafe { GetHandleInformation(handle, &mut flags) }.is_ok()
                    && flags & HANDLE_FLAG_INHERIT.0 != 0
                    && unsafe { GetFileType(handle) } == FILE_TYPE_DISK
                    && name(handle) == own
            })
            .count()
    }

    /// A program started meanwhile would keep the file open until it ends.
    #[test]
    fn started_programs_do_not_get_the_file() {
        let folder = folder("archive-inherit");
        let path = folder.join("a.zip");
        std::fs::write(&path, "").unwrap();
        let writer = Writer::create(&path, Format::Zip, Level::None, None).unwrap();
        assert_eq!(inherited(&path), 0);
        writer.finish().unwrap();
        pack(&path, Format::Zip, None, &[("a.txt", b"a")]);
        let reader = Reader::open(&path, None).unwrap();
        assert_eq!(inherited(&path), 0);
        drop(reader);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
