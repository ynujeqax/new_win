//! Puts new_win on a computer, renews it and takes it away again. The window of
//! the installer is in `src/setup.rs`. It runs as the user who opened it. Only
//! `place` and `remove` run once more as an administrator: new_win itself asks
//! for administrator rights, so nobody else may be able to replace its file.
use super::{
    folders, processes, run,
    shell::{
        self, folder as known,
        transfer::signal::{self, Detail, Signal},
    },
    startup,
    tasks::{self, Surface},
    tray::stock,
    version,
};
use crate::{
    start::settings::{Language, Store},
    storage,
};
use std::{
    collections::HashSet,
    fmt, fs, io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Component, Path, PathBuf, Prefix},
    process::Command,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash},
            DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
            SetFileSecurityW,
        },
        Storage::FileSystem::*,
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ},
            Registry::*,
            RemoteDesktop::ProcessIdToSessionId,
            SystemServices::FILE_PERSISTENT_ACLS,
            Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject},
            WindowsProgramming::DRIVE_FIXED,
        },
        UI::{
            Input::KeyboardAndMouse::IsWindowEnabled,
            Shell::*,
            WindowsAndMessaging::{FindWindowExW, PostMessageW, SW_SHOWNORMAL, WM_CLOSE},
        },
    },
    core::{HSTRING, Interface, Owned, PCWSTR, w},
};

/// A test build stays beside its own files and below its own keys.
const TEST: bool = cfg!(any(test, feature = "test-profile"));

const PROGRAM: &str = "new_win.exe";
pub const REMOVER: &str = "uninstall.exe";
const NOTICES: &str = "THIRD-PARTY.txt";
/// The program before the last update, for the case that the new one fails.
const BEFORE: &str = "new_win.before.exe";
const LINK: &str = "new_win.lnk";

/// The orders that the installer gives to itself as an administrator.
const PLACE: &str = "--place";
const REMOVE: &str = "--remove";
const RETURN: &str = "--return";

fn failure(code: WIN32_ERROR) -> io::Error {
    io::Error::from_raw_os_error(code.0 as i32)
}

/// The number of Windows, also from an error of COM.
pub fn code(error: &io::Error) -> WIN32_ERROR {
    WIN32_ERROR(match error.raw_os_error() {
        Some(code) if code as u32 >> 16 == 0x8007 => code as u32 & 0xffff,
        Some(code) if code != 0 => code as u32,
        _ => match error.kind() {
            io::ErrorKind::InvalidData => ERROR_INVALID_DATA.0,
            io::ErrorKind::WouldBlock => ERROR_BUSY.0,
            _ => ERROR_GEN_FAILURE.0,
        },
    })
}

/// What the installer carries behind its own code, see `tools/setup.ps1`.
pub struct Load {
    remover: Vec<u8>,
    program: Vec<u8>,
    notices: Vec<u8>,
}

const MARK: &[u8; 16] = b"new_win payload1";
/// Two lengths, the hash of everything before it and the mark.
const TAIL: usize = 8 + 8 + 32 + MARK.len();

impl Load {
    /// None for the program that stays to remove new_win: it carries nothing.
    pub fn read(file: &Path) -> io::Result<Option<Self>> {
        Self::parse(fs::read(file)?)
    }

    fn parse(mut bytes: Vec<u8>) -> io::Result<Option<Self>> {
        let Some((body, tail)) = bytes.split_last_chunk::<TAIL>() else {
            return Ok(None);
        };
        if !tail.ends_with(MARK) {
            return Ok(None);
        }
        let broken = || io::Error::from(io::ErrorKind::InvalidData);
        let length = |at: usize| {
            let bytes = tail[at..at + 8].try_into().expect("eight bytes");
            usize::try_from(u64::from_le_bytes(bytes)).map_err(|_| broken())
        };
        let (program, notices) = (length(0)?, length(8)?);
        let second = body.len().checked_sub(notices).ok_or_else(broken)?;
        let first = second.checked_sub(program).ok_or_else(broken)?;
        let hashed = &bytes[..bytes.len() - 32 - MARK.len()];
        let mut hash = [0; 32];
        unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, hashed, &mut hash) }
            .ok()
            .map_err(io::Error::from)?;
        if hash != tail[16..48] || program == 0 {
            return Err(broken());
        }
        bytes.truncate(second + notices);
        let notices = bytes.split_off(second);
        let program = bytes.split_off(first);
        Ok(Some(Self {
            remover: bytes,
            program,
            notices,
        }))
    }

    fn files(&self) -> [(&'static str, &[u8]); 3] {
        [
            (PROGRAM, &self.program),
            (REMOVER, &self.remover),
            (NOTICES, &self.notices),
        ]
    }

    /// What it takes on the disk.
    pub fn size(&self) -> usize {
        self.files().iter().map(|(_, data)| data.len()).sum()
    }
}

/// The entry in the list of installed programs.
fn entry() -> String {
    if cfg!(test) {
        format!(r"Software\new_win-test-setup-{}", std::process::id())
    } else if TEST {
        r"Software\new_win-test-profile\Uninstall".into()
    } else {
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall\new_win".into()
    }
}

/// Only an administrator can change the list for everybody.
const ROOT: HKEY = if TEST {
    HKEY_CURRENT_USER
} else {
    HKEY_LOCAL_MACHINE
};

fn known_as(what: &str) -> Option<String> {
    let key = startup::open(ROOT, &entry()).ok()??;
    let mut all = startup::values(&key).ok()?.into_iter();
    let (.., data) = all.find(|(name, ..)| name == what)?;
    Some(startup::string(&data))
}

/// The folder where new_win was installed, if it is still there.
pub fn installed() -> Option<PathBuf> {
    let folder = PathBuf::from(known_as("InstallLocation")?);
    Some(folder).filter(|folder| folder.is_dir())
}

/// The version that is there, with its three numbers.
pub fn version() -> Option<[u16; 3]> {
    numbers(&known_as("DisplayVersion")?)
}

/// The numbers of a version such as 2.3.0.
pub fn numbers(version: &str) -> Option<[u16; 3]> {
    let all = version.split('.').map(|part| part.parse().ok());
    all.collect::<Option<Vec<_>>>()?.try_into().ok()
}

pub fn same(one: &Path, other: &Path) -> bool {
    let key = |path: &Path| path.to_string_lossy().to_lowercase();
    key(one) == key(other)
}

fn renewed(folder: &Path) -> bool {
    installed().is_some_and(|own| same(&own, folder))
}

/// The usual place, where only administrators can change files.
pub fn usual() -> io::Result<PathBuf> {
    Ok(known(&FOLDERID_ProgramFiles)?.join("new_win"))
}

/// A folder of its own inside of the one that was chosen.
pub fn inside(folder: &Path) -> PathBuf {
    let named = folder.file_name().is_some_and(|name| {
        let name = name.to_string_lossy();
        name.eq_ignore_ascii_case("new_win")
    });
    if named {
        folder.into()
    } else {
        folder.join("new_win")
    }
}

/// Whether the folder lies where Windows itself keeps others from changing
/// programs. The error tells why new_win cannot go there at all.
pub fn check(folder: &Path) -> io::Result<bool> {
    let mut parts = folder.components();
    let disk = matches!(
        parts.next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_))
    );
    let plain = disk
        && parts.next() == Some(Component::RootDir)
        && parts.clone().next().is_some()
        && parts.all(|part| matches!(part, Component::Normal(_)));
    // It becomes a part of commands. Windows runs none that is longer than 260
    // at sign-in, and "%1" in it would be replaced.
    let text = folder
        .to_str()
        .filter(|text| text.encode_utf16().count() <= 200 && !text.contains('%'));
    let Some(text) =
        text.filter(|_| plain && std::path::absolute(folder).is_ok_and(|p| p == folder))
    else {
        return Err(failure(ERROR_BAD_PATHNAME));
    };
    let root = HSTRING::from(&text[..3]);
    let mut flags = 0;
    let fixed = unsafe {
        GetDriveTypeW(&root) == DRIVE_FIXED
            && GetVolumeInformationW(&root, None, None, None, Some(&mut flags), None).is_ok()
    };
    if !fixed || flags & FILE_PERSISTENT_ACLS == 0 {
        return Err(failure(ERROR_NOT_SUPPORTED));
    }
    let taken = match fs::read_dir(folder) {
        Ok(mut items) => items.next().is_some(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    if taken && !renewed(folder) {
        return Err(failure(ERROR_DIR_NOT_EMPTY));
    }
    let programs = known(&FOLDERID_ProgramFiles)?;
    Ok(folder
        .ancestors()
        .skip(1)
        .any(|above| same(above, &programs)))
}

/// Others can start what is in this folder but not change it, as it is in
/// "Program Files". A test runs without the rights to give a file away.
fn protect(folder: &Path) -> io::Result<()> {
    let (rights, parts) = if TEST {
        (
            w!(
                "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)(A;OICI;0x1200a9;;;AC)(A;OICI;FA;;;OW)"
            ),
            DACL_SECURITY_INFORMATION,
        )
    } else {
        (
            w!(
                "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)(A;OICI;0x1200a9;;;AC)"
            ),
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
        )
    };
    unsafe {
        let mut made = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            rights,
            SDDL_REVISION_1,
            &mut made,
            None,
        )?;
        let made = Owned::new(HLOCAL(made.0));
        let path = HSTRING::from(folder);
        SetFileSecurityW(&path, parts, PSECURITY_DESCRIPTOR(made.0)).ok()?;
    }
    Ok(())
}

/// As an administrator: the files and the entry in the list of programs.
pub fn place(folder: &Path, load: &Load) -> io::Result<()> {
    let own = check(folder)?;
    let renewed = renewed(folder);
    fs::create_dir_all(folder)?;
    let work = || {
        if !own {
            protect(folder)?;
            // Nobody has put a file there in between.
            check(folder)?;
        }
        let program = folder.join(PROGRAM);
        if program.exists() {
            fs::copy(&program, folder.join(BEFORE))?;
        }
        for (name, data) in load.files() {
            storage::replace(&folder.join(name), data)?;
        }
        enter(folder, load.size())
    };
    let result = work();
    if result.is_err() && !renewed {
        let _ = clear(folder);
    }
    result
}

/// As an administrator: the program before the update is the program again. The
/// folder comes from the list of programs and not from the one who asks.
fn put_back() -> io::Result<()> {
    let folder = installed().ok_or(io::ErrorKind::NotFound)?;
    let size = fs::metadata(folder.join(BEFORE))?.len();
    fs::rename(folder.join(BEFORE), folder.join(PROGRAM))?;
    enter(&folder, size as usize)
}

fn enter(folder: &Path, size: usize) -> io::Result<()> {
    let program = folder.join(PROGRAM);
    let number = version::number(&program).unwrap_or_default();
    let set = |name: &str, kind: REG_VALUE_TYPE, data: &[u8]| {
        let (key, name) = (HSTRING::from(entry()), HSTRING::from(name));
        let from = Some(data.as_ptr().cast());
        startup::check(unsafe {
            RegSetKeyValueW(ROOT, &key, &name, kind.0, from, data.len() as u32)
        })
    };
    for (name, value) in [
        ("DisplayName", "new_win".into()),
        (
            "DisplayVersion",
            number.strip_suffix(".0").unwrap_or(&number).into(),
        ),
        ("DisplayIcon", program.display().to_string()),
        ("InstallLocation", folder.display().to_string()),
        (
            "UninstallString",
            format!("\"{}\"", folder.join(REMOVER).display()),
        ),
    ] {
        set(name, REG_SZ, &startup::text(&value))?;
    }
    let size = (size / 1024) as u32;
    for (name, value) in [("EstimatedSize", size), ("NoModify", 1), ("NoRepair", 1)] {
        set(name, REG_DWORD, &value.to_le_bytes())?;
    }
    Ok(())
}

fn gone(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Only the own files. Something else in the folder keeps the folder.
fn clear(folder: &Path) -> io::Result<()> {
    // The program first: while it runs nothing is taken away.
    for name in [PROGRAM, NOTICES, BEFORE] {
        gone(fs::remove_file(folder.join(name)))?;
    }
    let remover = folder.join(REMOVER);
    if fs::remove_file(&remover).is_err() && remover.exists() {
        step_aside(&remover)?;
    }
    let _ = fs::remove_dir(folder);
    Ok(())
}

/// Windows deletes no program that runs, but lets it move on the same disk. It
/// goes for good at the next start of Windows, under a name that no later
/// installation has.
fn step_aside(file: &Path) -> io::Result<()> {
    let name = format!(
        "new_win-removed-{}-{}.exe",
        std::process::id(),
        processes::identity(std::process::id()).map_or(0, |(started, _)| started)
    );
    let system = if TEST {
        std::env::temp_dir()
    } else {
        known(&FOLDERID_Windows)?.join("Temp")
    };
    // Another disk has no such folder of Windows.
    let beside = file.parent().and_then(Path::parent).unwrap_or(file);
    let next = system.join(&name);
    let next = match fs::rename(file, &next) {
        Ok(()) => next,
        Err(_) => {
            let next = beside.join(&name);
            fs::rename(file, &next)?;
            next
        }
    };
    let path = HSTRING::from(next.as_path());
    // Without this one small file stays, nothing else.
    let _ = unsafe { MoveFileExW(&path, None, MOVEFILE_DELAY_UNTIL_REBOOT) };
    Ok(())
}

/// As an administrator. The folder comes from the list of programs and not from
/// the one who asks.
pub fn remove() -> io::Result<()> {
    if let Some(folder) = installed() {
        clear(&folder)?;
    }
    let key = HSTRING::from(entry());
    match unsafe { RegDeleteTreeW(ROOT, &key) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        code => startup::check(code),
    }
}

/// Runs the installer again as an administrator, after the question of Windows,
/// and waits for it.
fn raised(owner: HWND, line: &str) -> io::Result<()> {
    let program = HSTRING::from(std::env::current_exe()?.as_path());
    let line = HSTRING::from(line);
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOCLOSEPROCESS,
        hwnd: owner,
        lpVerb: if TEST { w!("open") } else { w!("runas") },
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(line.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    let _sta = shell::Apartment::enter()?;
    unsafe {
        if let Err(error) = ShellExecuteExW(&mut request) {
            return Err(if run::refused(&error) {
                failure(ERROR_CANCELLED)
            } else {
                error.into()
            });
        }
        if request.hProcess.is_invalid() {
            return Err(failure(ERROR_GEN_FAILURE));
        }
        let process = OwnedHandle::from_raw_handle(request.hProcess.0);
        let process = HANDLE(process.as_raw_handle());
        WaitForSingleObject(process, INFINITE);
        let mut answer = ERROR_GEN_FAILURE.0;
        GetExitCodeProcess(process, &mut answer)?;
        startup::check(WIN32_ERROR(answer))
    }
}

pub fn ask_place(owner: HWND, folder: &Path) -> io::Result<()> {
    // A checked path has no quotation mark and no backslash at its end.
    raised(owner, &format!("{PLACE} \"{}\"", folder.display()))
}

pub fn ask_remove(owner: HWND) -> io::Result<()> {
    raised(owner, REMOVE)
}

pub fn ask_back(owner: HWND) -> io::Result<()> {
    raised(owner, RETURN)
}

/// Follows such an order. None when the arguments are not one.
pub fn obey(args: &[std::ffi::OsString]) -> Option<WIN32_ERROR> {
    let done = match args {
        [order, folder] if order == PLACE => std::env::current_exe()
            .and_then(|own| Load::read(&own))
            .and_then(|load| load.ok_or_else(|| failure(ERROR_INVALID_DATA)))
            .and_then(|load| place(Path::new(folder), &load)),
        [order] if order == REMOVE => remove(),
        [order] if order == RETURN => put_back(),
        _ => return None,
    };
    Some(done.map_or_else(|error| code(&error), |()| ERROR_SUCCESS))
}

/// The processes of new_win in this session that have to end before it can be
/// renewed or removed. One from its folder holds the file that changes. One from
/// another place only has to go when it has windows here: on another desktop of
/// Windows it is in nobody's way, and nobody can ask it to close.
fn running(folder: &Path) -> io::Result<Vec<u32>> {
    let session = |pid| {
        let mut session = 0;
        let known = unsafe { ProcessIdToSessionId(pid, &mut session) };
        known.is_ok().then_some(session)
    };
    let own = session(std::process::id());
    let whole = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.into());
    let folder = whole(folder);
    let mut found: Vec<_> = processes::names()?
        .into_iter()
        .filter(|(pid, name)| name.eq_ignore_ascii_case(PROGRAM) && session(*pid) == own)
        .map(|(pid, _)| pid)
        .collect();
    let seen = PARTS.into_iter().flat_map(|part| windows(part, &found));
    let seen: Vec<_> = seen.map(tasks::pid).collect();
    found.retain(|pid| match image(*pid).as_deref().and_then(Path::parent) {
        // A test never closes what the user runs.
        Some(home) => same(&whole(home), &folder) || !TEST && seen.contains(pid),
        // Windows does not tell, so it may be one from the folder.
        None => true,
    });
    Ok(found)
}

fn image(pid: u32) -> Option<PathBuf> {
    processes::identity(pid)?.1
}

/// Those that may refuse come first.
const PARTS: [Surface; 4] = [
    Surface::Files,
    Surface::Manager,
    Surface::Start,
    Surface::Bar,
];

/// Only the windows on the desktop of this process.
fn windows(part: Surface, owners: &[u32]) -> Vec<HWND> {
    let mut found = Vec::new();
    let mut after = None;
    while let Ok(window) = unsafe { FindWindowExW(None, after, part.class(), None) } {
        if found.contains(&window) {
            break;
        }
        after = Some(window);
        found.push(window);
    }
    found.retain(|&window| owners.contains(&tasks::pid(window)));
    found
}

/// What has not closed in time.
#[derive(Debug, PartialEq, Eq)]
pub enum Left {
    /// Files finishes its transfers first. This is one of them.
    Transfers(Signal, Option<Detail>),
    /// A part of new_win, and whether it waits for an answer.
    Window(Surface, bool),
    /// A process without such a window here.
    Process(u32),
}

impl Left {
    fn window(part: Surface, window: HWND) -> Self {
        match signal::read(window) {
            Some(told) => Self::Transfers(told, signal::details(window).into_iter().next()),
            None => Self::Window(part, !unsafe { IsWindowEnabled(window) }.as_bool()),
        }
    }

    pub fn of(error: &io::Error) -> Option<&Self> {
        error.get_ref()?.downcast_ref()
    }
}

impl std::error::Error for Left {}

impl fmt::Display for Left {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

/// Files finishes what it copies before it goes.
const PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 15 });

/// Closes new_win as its own buttons do, so that it gives back the taskbar of
/// Windows and the folders before its file goes away. Answers with the program
/// whose taskbar has run, to start it again when nothing comes of the rest.
pub fn close(folder: &Path) -> io::Result<Option<PathBuf>> {
    let bars = windows(Surface::Bar, &running(folder)?);
    let bar = bars.first().and_then(|&bar| image(tasks::pid(bar)));
    // The windows that may refuse come first, while the taskbar still runs.
    leave_all(folder, &PARTS[..2], false)?;
    // Also what a taskbar that crashed has left. Without its file no folder
    // would open until the next sign-in.
    let closed = leave_all(folder, &PARTS, true).and_then(|()| folders::release());
    if let Err(error) = closed {
        // Nothing comes of the rest, so a taskbar that has closed returns.
        if let Some(program) = &bar
            && windows(Surface::Bar, &running(folder)?).is_empty()
        {
            let _ = start(program);
        }
        return Err(error);
    }
    if bar.is_some() && !TEST {
        stock::bring_back(&shell::data_dir()?);
    }
    Ok(bar)
}

/// Asks each window once and waits, with `all` for every process.
fn leave_all(folder: &Path, parts: &[Surface], all: bool) -> io::Result<()> {
    let until = Instant::now() + PATIENCE;
    let mut asked = HashSet::new();
    loop {
        let owners = running(folder)?;
        let of = |&part: &Surface| windows(part, &owners).into_iter().map(move |w| (part, w));
        let left: Vec<_> = parts.iter().flat_map(of).collect();
        let first = match (left.first(), owners.first()) {
            (Some(&(part, window)), _) => Left::window(part, window),
            (None, Some(&pid)) if all => Left::Process(pid),
            _ => return Ok(()),
        };
        if Instant::now() > until {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, first));
        }
        for (_, window) in left {
            // One that asks something already is off until it has its answer.
            if unsafe { IsWindowEnabled(window) }.as_bool() && asked.insert(window.0 as usize) {
                let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The taskbar starts other programs, so it must not have the rights of an
/// administrator. Explorer passes on its own, which has none.
pub fn start(program: &Path) -> io::Result<()> {
    let mut command = if unsafe { IsUserAnAdmin() }.as_bool() {
        let mut command = Command::new(known(&FOLDERID_Windows)?.join("explorer.exe"));
        command.arg(program);
        command
    } else {
        let mut command = Command::new(program);
        command.arg("--taskbar");
        command
    };
    // Nobody can remove a folder that a process works in.
    command.current_dir(shell::profile()?).spawn().map(|_| ())
}

pub fn start_in(folder: &Path) -> io::Result<()> {
    start(&folder.join(PROGRAM))
}

/// Whether the taskbar comes after its start and stays for a moment. One that
/// fails does so with its first picture.
pub fn stays(folder: &Path) -> io::Result<bool> {
    let until = Instant::now() + PATIENCE;
    let mut since = None;
    while Instant::now() < until {
        let bar = windows(Surface::Bar, &running(folder)?).first().copied();
        let bar = bar.map(tasks::pid);
        match since {
            Some((pid, seen)) if bar == Some(pid) => {
                if Instant::now() - seen > Duration::from_secs(3) {
                    return Ok(true);
                }
            }
            _ => since = bar.map(|pid| (pid, Instant::now())),
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(false)
}

fn data(folder: &Path) -> io::Result<PathBuf> {
    if TEST {
        return Ok(folder.join("test-profile"));
    }
    Ok(shell::data_dir()?)
}

/// In the menu "Start" and on the desktop of this user.
fn links(folder: &Path) -> io::Result<[PathBuf; 2]> {
    let places = if TEST {
        let data = data(folder)?;
        [data.join("menu"), data.join("desktop")]
    } else {
        [known(&FOLDERID_Programs)?, known(&FOLDERID_Desktop)?]
    };
    Ok(places.map(|place| place.join(LINK)))
}

fn make_link(link: &Path, program: &Path) -> io::Result<()> {
    if TEST && let Some(place) = link.parent() {
        fs::create_dir_all(place)?;
    }
    let _sta = shell::Apartment::enter()?;
    unsafe {
        let made: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        made.SetPath(&HSTRING::from(program))?;
        let file: IPersistFile = made.cast()?;
        file.Save(&HSTRING::from(link), true)?;
    }
    Ok(())
}

/// A shortcut of the same name that starts something else is not ours.
fn drop_link(link: &Path, program: &Path) -> io::Result<()> {
    if !link.exists() {
        return Ok(());
    }
    let mut path = [0; 1024];
    let _sta = shell::Apartment::enter()?;
    unsafe {
        let read: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let file: IPersistFile = read.cast()?;
        file.Load(&HSTRING::from(link), STGM_READ)?;
        read.GetPath(&mut path, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
    }
    let end = path.iter().position(|&c| c == 0).unwrap_or(0);
    if same(Path::new(&String::from_utf16_lossy(&path[..end])), program) {
        fs::remove_file(link)?;
    }
    Ok(())
}

/// What the user chooses in the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wishes {
    pub startup: bool,
    /// Folders that other programs open lead to Files.
    pub folders: bool,
    pub menu: bool,
    pub desktop: bool,
    /// Otherwise English, also on a Ukrainian Windows.
    pub ukrainian: bool,
}

impl Wishes {
    /// As it is now, or the usual choice for the first time.
    pub fn now(folder: &Path) -> Self {
        let settings = data(folder).and_then(|data| Store(data).load());
        let settings = settings.map(|found| found.settings).unwrap_or_default();
        let new = !renewed(folder);
        let [menu, desktop] = links(folder).map_or([false; 2], |all| all.map(|link| link.exists()));
        Self {
            startup: new || startup::any_taskbar().unwrap_or(false),
            folders: settings.taskbar.folders,
            menu: new || menu,
            desktop,
            ukrainian: settings.language == Language::Ukrainian,
        }
    }
}

/// The part that belongs to the user. Earlier settings stay.
pub fn settle(folder: &Path, wishes: Wishes) -> io::Result<()> {
    let program = folder.join(PROGRAM);
    startup::set_taskbar_of(wishes.startup.then_some(&program))?;
    remember(folder, wishes)?;
    for (link, on) in links(folder)?.iter().zip([wishes.menu, wishes.desktop]) {
        if on {
            make_link(link, &program)?;
        } else {
            drop_link(link, &program)?;
        }
    }
    Ok(())
}

fn remember(folder: &Path, wishes: Wishes) -> io::Result<()> {
    let store = Store(data(folder)?);
    let before = store.load()?;
    let mut next = before.settings.clone();
    next.taskbar.folders = wishes.folders;
    next.language = if wishes.ukrainian {
        Language::Ukrainian
    } else {
        Language::English
    };
    if next != before.settings {
        store.save(&before, &next)?;
    }
    Ok(())
}

/// Takes back what `settle` has done. `all` also takes the settings.
pub fn unsettle(folder: &Path, all: bool) -> io::Result<()> {
    startup::set_taskbar_of(None)?;
    for link in links(folder)? {
        drop_link(&link, &folder.join(PROGRAM))?;
    }
    if all {
        gone(fs::remove_dir_all(data(folder)?))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::windows::{fs::OpenOptionsExt, process::CommandExt},
        process::Stdio,
    };
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    fn packed(remover: &[u8], program: &[u8], notices: &[u8]) -> Vec<u8> {
        let mut all = [remover, program, notices].concat();
        for length in [program.len(), notices.len()] {
            all.extend((length as u64).to_le_bytes());
        }
        let mut hash = [0; 32];
        unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, &all, &mut hash) }.unwrap();
        all.extend(hash);
        all.extend(MARK);
        all
    }

    fn within(name: &str, work: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-setup-{name}-{}", std::process::id()));
        fs::create_dir(&root)?;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&root)));
        fs::remove_dir_all(&root)?;
        result.unwrap()
    }

    #[test]
    fn a_damaged_installer_is_noticed() {
        let good = packed(b"code", b"program", b"");
        let load = Load::parse(good.clone()).unwrap().unwrap();
        assert_eq!(
            load.files().map(|(_, data)| data),
            [&b"program"[..], b"code", b""]
        );
        assert_eq!(load.size(), 11);
        // Any byte before the mark, and lengths that lead out of the file.
        for at in 0..good.len() - MARK.len() {
            let mut bad = good.clone();
            bad[at] ^= 1;
            let error = Load::parse(bad).err().unwrap();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "byte {at}");
        }
        let mut long = good.clone();
        let at = good.len() - TAIL;
        long[at..at + 8].fill(0xff);
        assert!(Load::parse(long).is_err());
        // A file that was cut and the program that removes new_win.
        for plain in [&good[..good.len() - 1], b"code", b""] {
            assert!(Load::parse(plain.into()).unwrap().is_none());
        }
    }

    #[test]
    fn only_an_own_folder_on_a_disk_is_taken() -> io::Result<()> {
        within("check", |root| {
            assert!(!check(&root.join("new"))?, "others can change it");
            assert!(!check(root)?, "an empty one");
            fs::write(root.join("letter.txt"), "text")?;
            let refused = |path: &Path| code(&check(path).unwrap_err());
            assert_eq!(refused(root), ERROR_DIR_NOT_EMPTY);
            for bad in [
                "",
                "new_win",
                r"C:\",
                r"C:new_win",
                r"C:\a\..\b",
                r"C:\a%1",
                r"\\server\share\new_win",
                r"\\?\C:\new_win",
            ] {
                assert_eq!(refused(Path::new(bad)), ERROR_BAD_PATHNAME, "{bad}");
            }
            let long = format!(r"C:\{}", "a".repeat(200));
            assert_eq!(refused(Path::new(&long)), ERROR_BAD_PATHNAME);
            let programs = known(&FOLDERID_ProgramFiles)?;
            assert!(check(&programs.join("new_win-test-nothing"))?);
            assert!(!check(
                &programs.with_file_name("Program Files new_win-test")
            )?);
            assert_eq!(inside(Path::new(r"D:\")), Path::new(r"D:\new_win"));
            assert_eq!(inside(Path::new(r"D:\New_Win")), Path::new(r"D:\New_Win"));
            Ok(())
        })
    }

    #[test]
    fn it_comes_is_renewed_and_goes() -> io::Result<()> {
        within("cycle", |root| {
            let folder = root.join("Програми і & new_win");
            // A real program, so that its version can be read.
            let program = fs::read(known(&FOLDERID_System)?.join("where.exe"))?;
            let load = |program: &[u8]| Load::parse(packed(b"remover", program, b"notices"));
            place(&folder, &load(&program)?.unwrap())?;
            assert_eq!(installed(), Some(folder.clone()));
            assert_eq!(fs::read(folder.join(PROGRAM))?, program);
            assert_eq!(fs::read(folder.join(REMOVER))?, b"remover");
            let key = startup::open(ROOT, &entry())?.unwrap();
            let listed = startup::values(&key)?;
            let value = |name: &str| listed.iter().find(|(n, ..)| n == name).unwrap().2.clone();
            let listed = startup::string(&value("DisplayVersion"));
            assert!(listed.starts_with("10.0"));
            assert_eq!(numbers("2.3.0"), Some([2, 3, 0]));
            assert_eq!([numbers("2.3"), numbers("2.3.x")], [None; 2]);
            let command = format!("\"{}\"", folder.join(REMOVER).display());
            assert_eq!(startup::string(&value("UninstallString")), command);
            drop(key);

            let first = Wishes {
                startup: true,
                folders: true,
                menu: true,
                desktop: false,
                ukrainian: false,
            };
            // The links, without the shared key for the start with Windows.
            let [menu, desktop] = links(&folder)?;
            make_link(&menu, &folder.join(PROGRAM))?;
            assert_eq!(
                Wishes::now(&folder),
                Wishes {
                    startup: startup::any_taskbar()?,
                    ..first
                }
            );
            // One with the same name that leads to another program stays.
            make_link(&desktop, &root.join("other.exe"))?;
            drop_link(&desktop, &folder.join(PROGRAM))?;
            drop_link(&menu, &folder.join(PROGRAM))?;
            assert!(desktop.exists() && !menu.exists());

            // A new version, while something else is in the folder.
            fs::write(folder.join("letter.txt"), "text")?;
            place(&folder, &load(b"next")?.unwrap())?;
            assert_eq!(fs::read(folder.join(PROGRAM))?, b"next");
            // It did not start, so the one before is the program again.
            put_back()?;
            assert_eq!(fs::read(folder.join(PROGRAM))?, program);
            assert!(put_back().is_err() && folder.join(PROGRAM).exists());
            place(&folder, &load(b"next")?.unwrap())?;
            // The file in use stays, and so does everything beside it.
            let held = fs::File::options()
                .read(true)
                .share_mode(1)
                .open(folder.join(PROGRAM))?;
            assert!(remove().is_err() && place(&folder, &load(b"third")?.unwrap()).is_err());
            assert!(folder.join(REMOVER).exists() && installed().is_some());
            assert_eq!(fs::read(folder.join(PROGRAM))?, b"next");
            drop(held);

            remove()?;
            assert_eq!(installed(), None);
            assert!(startup::open(ROOT, &entry())?.is_none());
            let left: Vec<_> = fs::read_dir(&folder)?
                .flatten()
                .map(|e| e.file_name())
                .collect();
            assert_eq!(left, ["letter.txt", "test-profile"]);
            unsettle_files(&folder)
        })
    }

    #[test]
    fn only_what_holds_the_folder_is_waited_for_and_named() -> io::Result<()> {
        within("running", |root| {
            // It waits for its input and has no window that could be asked.
            let waits = known(&FOLDERID_System)?.join("sort.exe");
            let run = |name: &str| {
                let folder = root.join(name);
                fs::create_dir(&folder)?;
                fs::copy(&waits, folder.join(PROGRAM))?;
                let mut command = Command::new(folder.join(PROGRAM));
                command
                    .creation_flags(CREATE_NO_WINDOW.0)
                    .stdin(Stdio::piped());
                Ok::<_, io::Error>((folder, command.spawn()?))
            };
            let ((folder, mut own), (_, mut other)) = (run("Own")?, run("own copy")?);
            let left = || leave_all(&root.join("OWN"), &PARTS, true);
            assert_eq!(running(&folder)?, [own.id()]);
            let error = left().unwrap_err();
            assert_eq!(Left::of(&error), Some(&Left::Process(own.id())));
            assert_eq!(code(&error), ERROR_BUSY);
            drop(own.stdin.take());
            own.wait()?;
            // The copy from another place still runs and is in nobody's way.
            left()?;
            assert!(other.try_wait()?.is_none());
            drop(other.stdin.take());
            other.wait().map(|_| ())
        })
    }

    #[test]
    fn english_until_ukrainian_is_chosen_and_an_update_keeps_it() -> io::Result<()> {
        within("language", |root| {
            let first = Wishes::now(root);
            assert!(!first.ukrainian);
            for ukrainian in [false, true, false] {
                remember(root, Wishes { ukrainian, ..first })?;
                let update = Wishes::now(root);
                assert_eq!(update.ukrainian, ukrainian);
                remember(root, update)?;
                assert_eq!(Wishes::now(root), update);
            }
            Ok(())
        })
    }

    /// The settings go only when they are asked for.
    fn unsettle_files(folder: &Path) -> io::Result<()> {
        let data = data(folder)?;
        assert!(data.is_dir());
        gone(fs::remove_dir_all(&data))?;
        gone(fs::remove_dir_all(&data))
    }
}
