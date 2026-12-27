mod association;
pub mod bin;
mod closed;
pub mod commands;
mod offers;
pub mod operations;
pub mod phone;
pub mod rename;
pub(super) mod running;
pub mod share;
pub(super) mod signin;
mod source;
pub mod templates;
pub mod transfer;
pub mod undo;
use crate::{files::bookmarks::Standard, start::App};
pub use association::{FileOpen, associated_app, choose_application, open_associated};
pub use closed::pin_entry;
pub use offers::{About, Offer, about};
pub(super) use running::app_id;
pub use running::{launch_again, launch_pin, opener, pin, pin_icon, window_app_id, window_icon};
pub use source::{
    Source, can_elevate, elevate_item, elevate_listed, launch_elevated, run_elevated, source,
};
use std::{
    collections::HashSet,
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::{E_FAIL, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, HANDLE},
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{Error, HRESULT, PCWSTR, PWSTR, Result},
};

/// The crate has it only in the feature for web addresses.
const E_PENDING: HRESULT = HRESULT(0x8000_000A_u32 as i32);

/// Not on a server, which would be asked as soon as the path is used.
pub(crate) fn on_a_drive(path: &std::path::Path) -> bool {
    use std::path::{Component, Prefix};
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
}

/// Never hand an apartment-bound interface to another thread.
pub(super) struct Apartment(std::marker::PhantomData<*mut ()>);

impl Apartment {
    pub(super) fn enter() -> Result<Self> {
        #[cfg(test)]
        keep_com();
        // S_FALSE also acquires a reference, released by Drop.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        Ok(Self(std::marker::PhantomData))
    }
}
/// The program keeps COM in its first thread until the end. Without one here,
/// the last test to leave COM unloads libraries whose own threads still run.
#[cfg(test)]
fn keep_com() {
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, MSG};
    static KEPT: std::sync::Once = std::sync::Once::new();
    KEPT.call_once(|| {
        let (ready, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            let entered = CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok();
            ready.send(entered).unwrap();
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                DispatchMessageW(&message);
            }
        });
        wait.recv().unwrap().unwrap();
    });
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

/// Only called with null-terminated strings allocated by Shell COM methods.
pub(super) unsafe fn take_string(value: PWSTR) -> Result<OsString> {
    if value.is_null() {
        return Err(Error::from_hresult(E_FAIL));
    }
    unsafe {
        let s = OsString::from_wide(value.as_wide());
        CoTaskMemFree(Some(value.as_ptr().cast()));
        Ok(s)
    }
}

pub(crate) fn folder(id: &windows::core::GUID) -> Result<PathBuf> {
    let _sta = Apartment::enter()?;
    let path = unsafe { take_string(SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None)?)? };
    Ok(PathBuf::from(path))
}

#[cfg(feature = "test-profile")]
pub fn data_dir() -> Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name("test-profile"))
}

#[cfg(not(feature = "test-profile"))]
pub fn data_dir() -> Result<PathBuf> {
    Ok(folder(&FOLDERID_LocalAppData)?.join("new_win"))
}

pub fn profile() -> Result<PathBuf> {
    folder(&FOLDERID_Profile)
}

/// Where a folder of Windows is now, with the user's actual redirections.
pub fn standard(standard: Standard) -> Option<PathBuf> {
    let id = match standard {
        Standard::User => FOLDERID_Profile,
        Standard::Desktop => FOLDERID_Desktop,
        Standard::Downloads => FOLDERID_Downloads,
        Standard::Documents => FOLDERID_Documents,
        Standard::Pictures => FOLDERID_Pictures,
        Standard::Music => FOLDERID_Music,
        Standard::Videos => FOLDERID_Videos,
    };
    folder(&id).ok()
}

/// A folder whose items Windows shows in this one. The desktop has the items
/// of the user and those that programs put there for everybody.
pub fn shown_with(path: &Path) -> Option<PathBuf> {
    let key = |a: &Path| a.to_string_lossy().to_lowercase();
    let own = key(&standard(Standard::Desktop)?);
    if own != key(path) {
        return None;
    }
    folder(&FOLDERID_PublicDesktop)
        .ok()
        .filter(|common| key(common) != own)
}

/// The folders of Windows without verifying their contents, then the drives.
/// Drive letters are enumerated without querying media, labels or free space.
pub fn places() -> Vec<(&'static str, &'static str, &'static str, PathBuf)> {
    let mut rows: Vec<_> = Standard::ALL
        .into_iter()
        .filter_map(|folder| {
            let (en, uk) = folder.names();
            Some((en, uk, folder.glyph(), standard(folder)?))
        })
        .collect();
    let mask = unsafe { windows::Win32::Storage::FileSystem::GetLogicalDrives() };
    for n in 0..26 {
        if mask & (1 << n) != 0 {
            let path = PathBuf::from(format!("{}:\\", char::from(b'A' + n)));
            rows.push(("", "", "\u{eda2}", path))
        }
    }
    rows
}

/// A test build writes down which file it would open. Windows shows its choice
/// of a program on the screen of the user, also for a window on a desktop that
/// is never shown.
#[cfg(feature = "test-profile")]
fn only_noted(path: &std::path::Path) -> bool {
    use std::io::Write;
    if let Ok(folder) = data_dir() {
        let list = std::fs::File::options()
            .append(true)
            .create(true)
            .open(folder.join("opened.txt"));
        let _ = list.and_then(|mut list| writeln!(list, "{}", path.display()));
    }
    true
}

#[cfg(not(feature = "test-profile"))]
fn only_noted(_: &std::path::Path) -> bool {
    false
}

/// Verify the selected row and retain the guard across shell dispatch.
pub fn open_listed(target: &super::local::Listed) -> std::io::Result<()> {
    target.handoff(open_file)?.map_err(Into::into)
}

pub fn open_file(path: &std::path::Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    if !path.is_absolute() || !path.is_file() || path.as_os_str().encode_wide().any(|ch| ch == 0) {
        return Err(Error::from_hresult(ERROR_FILE_NOT_FOUND.to_hresult()));
    }
    if only_noted(path) {
        return Ok(());
    }
    let _sta = Apartment::enter()?;
    let raw = windows::core::HSTRING::from(path.as_os_str());
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(&raw, None)? };
    open(&item)
}

fn label(item: &IShellItem, kind: SIGDN) -> Result<String> {
    // Invalid UTF-16 in an identifier must not collapse two unrelated entries.
    unsafe { take_string(item.GetDisplayName(kind)?)? }
        .into_string()
        .map_err(|_| Error::from_hresult(E_FAIL))
}

fn items() -> Result<IEnumShellItems> {
    unsafe {
        let folder: IShellItem =
            SHCreateItemInKnownFolder(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, PCWSTR::null())?;
        folder.BindToHandler(None, &BHID_EnumItems)
    }
}

fn next(items: &IEnumShellItems) -> Result<Option<IShellItem>> {
    let mut slot = [None];
    let mut fetched = 0;
    // The bindings treat S_FALSE as success. Check the count at end of enumeration.
    unsafe {
        items.Next(&mut slot, Some(&mut fetched))?;
    }
    match (fetched, slot[0].take()) {
        (0, None) => Ok(None),
        (1, Some(item)) => Ok(Some(item)),
        _ => Err(Error::from_hresult(E_FAIL)),
    }
}

#[derive(Debug)]
pub struct Catalog {
    pub apps: Vec<App>,
    pub skipped: usize,
}

pub fn scan() -> Result<Catalog> {
    let _sta = Apartment::enter()?;
    let items = items()?;
    let mut seen = HashSet::new();
    let mut catalog = Catalog {
        apps: Vec::new(),
        skipped: 0,
    };
    while let Some(item) = next(&items)? {
        let (Ok(id), Ok(name)) = (
            label(&item, SIGDN_DESKTOPABSOLUTEPARSING),
            label(&item, SIGDN_NORMALDISPLAY),
        ) else {
            catalog.skipped += 1;
            continue;
        };
        let app = App { id, name };
        if !app.valid() {
            catalog.skipped += 1;
        } else if seen.insert(app.id.clone()) {
            catalog.apps.push(app);
        }
    }
    Ok(catalog)
}

fn find(app: &App) -> Result<IShellItem> {
    let items = items()?;
    while let Some(item) = next(&items)? {
        if label(&item, SIGDN_DESKTOPABSOLUTEPARSING).as_ref().ok() == Some(&app.id)
            && label(&item, SIGDN_NORMALDISPLAY).as_ref().ok() == Some(&app.name)
        {
            return Ok(item);
        }
    }
    Err(Error::from_hresult(ERROR_FILE_NOT_FOUND.to_hresult()))
}

fn open(item: &IShellItem) -> Result<()> {
    open_with_flags(item, 0)
}

fn open_with_flags(item: &IShellItem, flags: u32) -> Result<()> {
    // Windows receives only the PIDL obtained from the fresh shell item.
    // No command interpreter, user arguments, elevation verb or unchecked path.
    unsafe {
        let id = SHGetIDListFromObject(item)?;
        let mut request = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_IDLIST | SEE_MASK_NOASYNC | flags,
            nShow: SW_SHOWNORMAL.0,
            lpIDList: id.cast(),
            ..Default::default()
        };
        super::tasks::starting();
        let result = ShellExecuteExW(&mut request);
        CoTaskMemFree(Some(id.cast()));
        result
    }
}

// Entry points below accept typed destinations only. They never forward
// free-form editor text as a ShellExecute target or argument string.
pub fn open_uri(uri: &str) -> Result<()> {
    let _sta = Apartment::enter()?;
    let link = windows::core::HSTRING::from(uri);
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC,
        lpVerb: windows::core::w!("open"),
        lpFile: PCWSTR(link.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    super::tasks::starting();
    unsafe { ShellExecuteExW(&mut request) }
}

pub fn toggle_desktop() -> Result<()> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CoCreateInstance,
    };
    let _sta = Apartment::enter()?;
    unsafe {
        let shell: IShellDispatch4 =
            CoCreateInstance(&Shell, None, CLSCTX_LOCAL_SERVER | CLSCTX_INPROC_SERVER)?;
        shell.ToggleDesktop()
    }
}

pub fn run_command(command: crate::start::commands::Command) -> bool {
    use crate::start::commands::Command;
    let start = |path: PathBuf, args: &[&str]| {
        super::tasks::starting();
        let mut process = std::process::Command::new(path);
        process.args(args).spawn().is_ok()
    };
    let system =
        |name: &str, args: &[&str]| system_file(name).is_some_and(|path| start(path, args));
    match command {
        Command::Processes | Command::Files => {
            let flag = if command == Command::Processes {
                "--processes"
            } else {
                "--files"
            };
            super::tasks::starting();
            super::again::start(&[flag.as_ref()]).is_ok()
        }
        Command::Winver => winver_path().is_some_and(|path| start(path, &[])),
        Command::Devices => run_tool(Tool::Devices),
        Command::Credentials => system("control.exe", &["/name", "Microsoft.CredentialManager"]),
        Command::SystemInformation => system("msinfo32.exe", &[]),
        Command::Calculator => system("calc.exe", &[]),
        page => page.settings_uri().is_some_and(|uri| open_uri(uri).is_ok()),
    }
}

/// The pages of Windows that Task Manager leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Startup,
    Security,
    Updates,
    Programs,
    Accounts,
}

pub fn open_page(page: Page) -> bool {
    let uri = match page {
        Page::Startup => "ms-settings:startupapps",
        Page::Security => "windowsdefender:",
        Page::Updates => "ms-settings:windowsupdate",
        Page::Programs => "ms-settings:appsfeatures",
        Page::Accounts => "ms-settings:otherusers",
    };
    open_uri(uri).is_ok()
}

/// Programs of Windows in the menu of the Start button and in the Task Manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Events,
    Devices,
    Disks,
    Computer,
    Terminal,
    ElevatedTerminal,
    Services,
    /// The check of the memory, which asks when to restart.
    Memory,
}

impl Tool {
    pub const ALL: [Self; 8] = [
        Self::Events,
        Self::Devices,
        Self::Disks,
        Self::Computer,
        Self::Terminal,
        Self::ElevatedTerminal,
        Self::Services,
        Self::Memory,
    ];
}

/// Windows Terminal, which is not a part of every Windows. The file is a link
/// that only the system itself can follow.
fn terminal() -> Option<PathBuf> {
    let path = folder(&FOLDERID_LocalAppData)
        .ok()?
        .join(r"Microsoft\WindowsApps\wt.exe");
    std::fs::symlink_metadata(&path).is_ok().then_some(path)
}

pub fn has_terminal() -> bool {
    terminal().is_some()
}

fn tool_path(tool: Tool) -> Option<PathBuf> {
    match tool {
        Tool::Events => system_file("eventvwr.msc"),
        Tool::Devices => system_file("devmgmt.msc"),
        Tool::Disks => system_file("diskmgmt.msc"),
        Tool::Computer => system_file("compmgmt.msc"),
        Tool::Services => system_file("services.msc"),
        Tool::Memory => system_file("MdSched.exe"),
        Tool::Terminal | Tool::ElevatedTerminal => {
            terminal().or_else(|| system_file(r"WindowsPowerShell\v1.0\powershell.exe"))
        }
    }
}

pub fn run_tool(tool: Tool) -> bool {
    let run = |path: PathBuf| {
        let _sta = Apartment::enter()?;
        let text = format!("\"{}\"", path.display());
        super::run::open(Default::default(), &text, tool == Tool::ElevatedTerminal)
    };
    // A refused elevation is an answer, not a failure.
    tool_path(tool)
        .is_some_and(|path| run(path).map_or_else(|e| super::run::refused(&e), |()| true))
}

fn winver_path() -> Option<PathBuf> {
    system_file("winver.exe")
}

fn system_file(name: &str) -> Option<PathBuf> {
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut dir = [0u16; 1024];
    let len = unsafe { GetSystemDirectoryW(Some(&mut dir)) } as usize;
    if len == 0 || len >= dir.len() {
        return None;
    }
    let path = PathBuf::from(OsString::from_wide(&dir[..len])).join(name);
    (path.is_absolute() && path.is_file()).then_some(path)
}

#[cfg(test)]
#[test]
fn version_command_uses_an_absolute_windows_binary_without_running_it() {
    let exe = winver_path().unwrap();
    assert!(exe.is_absolute() && exe.ends_with("winver.exe"));
    for tool in Tool::ALL {
        assert!(tool_path(tool).unwrap().is_absolute(), "{tool:?}");
    }
    for name in ["control.exe", "msinfo32.exe", "calc.exe"] {
        assert!(system_file(name).unwrap().is_absolute(), "{name}");
    }
    assert!(system_file("no such file.msc").is_none());
}

pub fn search_web(search: &crate::start::web::WebSearch) -> Result<()> {
    open_uri(search.url())
}

pub fn launch(app: &App) -> Result<()> {
    if let Some(folder) = app.folder() {
        if !folder.is_dir() {
            return Err(ERROR_PATH_NOT_FOUND.into());
        }
        super::tasks::starting();
        super::again::start(&["--files".as_ref(), folder.as_os_str()])?;
        return Ok(());
    }
    if let Some(command) = app.command() {
        return if run_command(command) {
            Ok(())
        } else {
            Err(ERROR_FILE_NOT_FOUND.into())
        };
    }
    let _sta = Apartment::enter()?;
    let item = find(app)?;
    open(&item)
}

/// A single owned GDI bitmap, moved to the UI thread after creation. It is never
/// selected into a DC while changing threads or shared across threads.
pub struct Icon {
    handle: isize,
    width: i32,
    height: i32,
    _exclusive: std::marker::PhantomData<std::cell::Cell<()>>,
}
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::DeleteObject(self.bitmap().into());
        }
    }
}

impl Icon {
    pub fn bitmap(&self) -> windows::Win32::Graphics::Gdi::HBITMAP {
        windows::Win32::Graphics::Gdi::HBITMAP(self.handle as *mut _)
    }
    pub fn size(&self) -> (i32, i32) {
        (self.width, self.height)
    }

    /// The first icon of a program, the same picture that the shell gives. The
    /// shell would take six times as long for the first ones and keep 2.5 MB.
    /// None for an old icon, which has a mask in place of alpha.
    fn of_program(path: &Path, side: i32) -> Option<Self> {
        use windows::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};
        let name = windows::core::HSTRING::from(path);
        let mut icon = HICON::default();
        let mut parts = ICONINFO::default();
        unsafe {
            SHDefExtractIconW(&name, 0, 0, Some(&mut icon), None, side as u32)
                .ok()
                .ok()?;
            // Also a success when the file has none.
            if icon.is_invalid() {
                return None;
            }
            let known = GetIconInfo(icon, &mut parts);
            let _ = DestroyIcon(icon);
            known.ok()?;
            let colors = HANDLE(parts.hbmColor.0);
            let copy = CopyImage(colors, IMAGE_BITMAP, 0, 0, LR_CREATEDIBSECTION);
            let _ = DeleteObject(parts.hbmColor.into());
            let _ = DeleteObject(parts.hbmMask.into());
            let mut icon = Self::own(HBITMAP(copy.ok()?.0))?;
            let seen = icon.pixels()?.iter().any(|p| p >> 24 != 0);
            seen.then_some(icon)
        }
    }

    fn from_item(item: &IShellItem, side: i32, kind: SIIGBF) -> Option<Self> {
        use windows::{Win32::Foundation::SIZE, core::Interface};
        let factory: IShellItemImageFactory = item.cast().ok()?;
        unsafe {
            let size = SIZE { cx: side, cy: side };
            let mut tries = 0;
            // While another thread reads icons, Windows may answer "not yet".
            let bitmap = loop {
                match factory.GetImage(size, kind) {
                    Err(e) if e.code() == E_PENDING && tries < 20 => tries += 1,
                    result => break result.ok()?,
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            };
            Self::own(bitmap)
        }
    }

    /// Takes the bitmap and makes its colours ready for drawing.
    fn own(bitmap: windows::Win32::Graphics::Gdi::HBITMAP) -> Option<Self> {
        use windows::Win32::Graphics::Gdi::{BITMAP, GetObjectW};
        unsafe {
            let mut icon = Self {
                handle: bitmap.0 as isize,
                width: 0,
                height: 0,
                _exclusive: std::marker::PhantomData,
            };
            let mut info = BITMAP::default();
            if GetObjectW(
                bitmap.into(),
                size_of::<BITMAP>() as i32,
                Some((&mut info as *mut BITMAP).cast()),
            ) == 0
            {
                return None;
            }
            icon.width = info.bmWidth;
            icon.height = info.bmHeight;
            if icon.width <= 0 || icon.height <= 0 {
                return None;
            }
            if let Some(pixels) = icon.pixels() {
                premultiply(pixels);
            }
            Some(icon)
        }
    }

    fn pixels(&mut self) -> Option<&mut [u32]> {
        use windows::Win32::Graphics::Gdi::{BITMAP, GdiFlush, GetObjectW};
        let mut info = BITMAP::default();
        let size = size_of::<BITMAP>() as i32;
        unsafe {
            GetObjectW(self.bitmap().into(), size, Some((&raw mut info).cast()));
            let plain = info.bmBitsPixel == 32 && info.bmWidthBytes == self.width * 4;
            if info.bmBits.is_null() || !plain {
                return None;
            }
            let _ = GdiFlush();
            let count = self.width as usize * self.height as usize;
            Some(std::slice::from_raw_parts_mut(info.bmBits.cast(), count))
        }
    }

    /// A copy as a raw HICON that may change threads. The caller owns it.
    fn handle(&self) -> Option<isize> {
        use windows::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};
        unsafe {
            // The alpha decides, but an icon without a mask is refused.
            let mask = CreateBitmap(self.width, self.height, 1, 1, None);
            let icon = CreateIconIndirect(&ICONINFO {
                fIcon: true.into(),
                hbmMask: mask,
                hbmColor: self.bitmap(),
                ..Default::default()
            });
            let _ = DeleteObject(mask.into());
            icon.ok().map(|icon| icon.0 as isize)
        }
    }

    /// Some programs leave a wide margin around the picture. Next to the others
    /// it would look smaller, so it is taken from a larger copy without margins.
    fn filled(item: &IShellItem, side: i32) -> Option<Self> {
        let mut icon = Self::from_item(item, side, SIIGBF_ICONONLY)?;
        if (icon.width, icon.height) != (side, side) {
            return Some(icon);
        }
        let Some((_, _, seen)) = icon.pixels().and_then(|p| picture(p, side)) else {
            return Some(icon);
        };
        if seen < side - side / 32 {
            let larger = if seen * 2 >= side { 2 * side } else { 4 * side };
            let mut copy = Self::from_item(item, larger, SIIGBF_ICONONLY)?;
            if (copy.width, copy.height) == (larger, larger)
                && let Some(from) = copy.pixels()
                && let Some(place) = picture(from, larger)
                && let Some(to) = icon.pixels()
            {
                shrink(from, larger, place, to, side);
            }
        }
        Some(icon)
    }
}

/// The square around everything in an icon that can be seen: its corner, which
/// can be outside, and its side. A faint shadow does not count.
fn picture(pixels: &[u32], width: i32) -> Option<(i32, i32, i32)> {
    let (mut from, mut to) = ((width, width), (-1, -1));
    for (n, _) in pixels.iter().enumerate().filter(|p| *p.1 >> 24 > 24) {
        let (x, y) = (n as i32 % width, n as i32 / width);
        (from, to) = ((from.0.min(x), from.1.min(y)), (to.0.max(x), to.1.max(y)));
    }
    let (w, h) = (to.0 - from.0 + 1, to.1 - from.1 + 1);
    let side = w.max(h);
    (w > 0).then_some((from.0 - (side - w) / 2, from.1 - (side - h) / 2, side))
}

/// Averages the square of the picture into an icon of the wanted side.
pub fn shrink(
    from: &[u32],
    width: i32,
    (left, top, len): (i32, i32, i32),
    to: &mut [u32],
    side: i32,
) {
    let step = len as f32 / side as f32;
    // The source pixels of one new pixel and how much of each belongs to it.
    let parts = |n: i32, start: i32| {
        let (a, b) = (n as f32 * step, (n + 1) as f32 * step);
        (a as i32..(b.ceil() as i32).min(len)).filter_map(move |p| {
            let part = b.min(p as f32 + 1.0) - a.max(p as f32);
            let at = p + start;
            (part > 0.0 && (0..width).contains(&at)).then_some((at, part))
        })
    };
    for (n, pixel) in to.iter_mut().enumerate() {
        let (x, y) = (n as i32 % side, n as i32 / side);
        let mut sum = [0.0; 4];
        for (sy, down) in parts(y, top) {
            for (sx, across) in parts(x, left) {
                let color = from[(sy * width + sx) as usize].to_be_bytes();
                (0..4).for_each(|i| sum[i] += f32::from(color[i]) * down * across);
            }
        }
        *pixel = u32::from_be_bytes(sum.map(|v| (v / (step * step)).round() as u8));
    }
}

/// Windows returns some icons with plain colours next to their alpha and some
/// old ones without alpha. Drawn as they are, both get coloured fringes.
fn premultiply(pixels: &mut [u32]) {
    if pixels.iter().all(|p| p >> 24 == 0) {
        pixels.iter_mut().for_each(|p| *p |= 0xff00_0000);
        return;
    }
    let over = |p: u32| [16, 8, 0].iter().any(|s| (p >> s) & 255 > p >> 24);
    if !pixels.iter().any(|&p| over(p)) {
        return;
    }
    for p in pixels {
        let alpha = *p >> 24;
        let part = |s: u32| ((((*p >> s) & 255) * alpha + 127) / 255) << s;
        *p = alpha << 24 | part(16) | part(8) | part(0);
    }
}

/// Icons of local program files, for lists. Run on a worker STA.
pub fn file_icons(paths: &[PathBuf], side: i32) -> Vec<(PathBuf, Option<Icon>)> {
    // Only the shell needs it, and most programs do without the shell.
    let sta = std::cell::LazyCell::new(Apartment::enter);
    paths
        .iter()
        .map(|path| {
            // The callers have a finer mark than the empty window of Windows.
            let program = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
            let side = side.clamp(16, 128);
            let shell = || unsafe {
                sta.as_ref().ok()?;
                let name = windows::core::HSTRING::from(path.as_path());
                let item: IShellItem = SHCreateItemFromParsingName(&name, None).ok()?;
                Icon::from_item(&item, side, SIIGBF_ICONONLY)
            };
            let icon = match program {
                true if has_icon(path) => Icon::of_program(path, side).or_else(shell),
                true => None,
                false => shell(),
            };
            (path.clone(), icon)
        })
        .collect()
}

/// The icons of programs and shortcuts, or of the programs that files belong
/// to. None where Windows has only a common one. Run on a worker STA.
pub fn program_icons(paths: &[PathBuf], side: i32) -> Vec<Option<Icon>> {
    let Ok(_sta) = Apartment::enter() else {
        return paths.iter().map(|_| None).collect();
    };
    let mut near = None;
    let icon = |path: &PathBuf| program_icon(path, side, &mut near);
    paths.iter().map(icon).collect()
}

/// `near` is the folder of the file before. A file is found from it a hundred
/// times faster than from its whole path.
fn program_icon(
    path: &std::path::Path,
    side: i32,
    near: &mut Option<(PathBuf, IShellItem)>,
) -> Option<Icon> {
    use std::os::windows::fs::MetadataExt;
    use windows::{
        Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            FILE_ATTRIBUTE_RECALL_ON_OPEN,
        },
        core::HSTRING,
    };
    if !on_a_drive(path) {
        return None;
    }
    let away = FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        | FILE_ATTRIBUTE_RECALL_ON_OPEN;
    // An icon is not worth a download.
    if path.symlink_metadata().ok()?.file_attributes() & away.0 != 0 {
        return None;
    }
    let own = match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "exe" | "scr" => has_icon(path),
        "lnk" | "url" => true,
        other => association::has_program(other),
    };
    if !own {
        return None;
    }
    let folder = path.parent()?;
    if near.as_ref().is_none_or(|(known, _)| known != folder) {
        let name = HSTRING::from(folder);
        let item = unsafe { SHCreateItemFromParsingName(&name, None).ok()? };
        *near = Some((folder.into(), item));
    }
    let (_, folder) = near.as_ref()?;
    let name = HSTRING::from(path.file_name()?);
    let item: IShellItem = unsafe { SHCreateItemFromRelativeName(folder, &name, None).ok()? };
    Icon::filled(&item, side)
}

/// A program without a picture of its own gets a common one from Windows.
fn has_icon(program: &std::path::Path) -> bool {
    let name = windows::core::HSTRING::from(program);
    unsafe { ExtractIconExW(&name, -1, None, None, 0) > 0 }
}

/// Request only icons, from AppsFolder or of a file with a whole path, never
/// thumbnails. Run on a worker STA.
pub fn icons(ids: &[String], size: i32) -> Result<Vec<(String, Icon)>> {
    let _sta = Apartment::enter()?;
    let side = size.clamp(16, 128);
    let mut out = Vec::new();
    for id in ids {
        let app = App {
            id: id.clone(),
            name: String::new(),
        };
        // Twice as fast as a walk through all programs.
        let path = match app.folder() {
            Some(folder) => windows::core::HSTRING::from(folder),
            None if Path::new(id).is_absolute() => windows::core::HSTRING::from(id),
            None => windows::core::HSTRING::from(format!(r"shell:AppsFolder\{id}")),
        };
        let item = unsafe { SHCreateItemFromParsingName(&path, None) };
        let icon = item.ok().and_then(|item| Icon::filled(&item, side));
        out.extend(icon.map(|icon| (id.clone(), icon)));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Fails without the repeated question only in a fresh process, so run it
    /// alone after a change.
    #[test]
    fn icons_asked_for_on_two_threads_are_all_found() {
        let system = std::path::Path::new(r"C:\Windows\System32");
        let ask = |names: [&str; 3], side| {
            let paths = names.map(|name| system.join(name));
            file_icons(&paths, side)
        };
        let found = std::thread::scope(|s| {
            let other = s.spawn(|| ask(["cmd.exe", "notepad.exe", "mmc.exe"], 18));
            let mut found = ask(["taskmgr.exe", "charmap.exe", "calc.exe"], 32);
            found.extend(other.join().unwrap());
            found
        });
        let lost = found
            .iter()
            .filter(|(p, icon)| p.exists() && icon.is_none());
        assert_eq!(lost.count(), 0);
        // This program has none, so it does not get the common one either.
        let own = std::env::current_exe().unwrap();
        assert!(file_icons(&[own], 32)[0].1.is_none());
    }

    #[test]
    fn a_program_has_the_same_icon_without_the_shell() {
        let _sta = Apartment::enter().unwrap();
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        for name in ["regedit.exe", r"System32\cmd.exe", r"System32\mmc.exe"] {
            let path = system.join(name);
            let name = windows::core::HSTRING::from(path.as_path());
            for side in [18, 27, 32] {
                let item: IShellItem = unsafe { SHCreateItemFromParsingName(&name, None) }.unwrap();
                let shell = Icon::from_item(&item, side, SIIGBF_ICONONLY).unwrap();
                let own = Icon::of_program(&path, side).unwrap();
                assert_eq!(own.size(), (side, side));
                let [a, b] = [shell, own].map(|icon| rows(&icon));
                let apart = a.iter().zip(&b).map(|(a, b)| u64::from(a.abs_diff(*b)));
                // Rounding, in all bytes together.
                let apart = apart.sum::<u64>() as f64 / a.len() as f64;
                assert!(apart < 0.5, "{path:?} at {side}: {apart}");
            }
        }
    }

    /// The bytes of a picture from its upper row on.
    fn rows(icon: &Icon) -> Vec<u8> {
        use windows::Win32::Graphics::Gdi::*;
        let (w, h) = icon.size();
        let mut bytes = vec![0; (w * h * 4) as usize];
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let (dc, to) = (GetDC(None), Some(bytes.as_mut_ptr().cast()));
            let count = GetDIBits(
                dc,
                icon.bitmap(),
                0,
                h as u32,
                to,
                &mut info,
                DIB_RGB_COLORS,
            );
            ReleaseDC(None, dc);
            assert_eq!(count, h);
        }
        bytes
    }

    #[test]
    fn only_programs_give_their_icon_to_a_file() {
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let plain = std::env::temp_dir().join(format!("nw-{}.nw7431", std::process::id()));
        std::fs::write(&plain, "").unwrap();
        let files = [
            system.join("regedit.exe"),
            // Without a picture of its own, without a program, not there.
            std::env::current_exe().unwrap(),
            plain.clone(),
            system.join("no such 7431.exe"),
            // In another folder than the one before.
            system.join(r"System32\cmd.exe"),
        ];
        let icons = program_icons(&files, 48);
        std::fs::remove_file(plain).unwrap();
        let sizes = icons.iter().map(|icon| icon.as_ref().map(Icon::size));
        assert_eq!(
            sizes.collect::<Vec<_>>(),
            [Some((48, 48)), None, None, None, Some((48, 48))]
        );
        // Windows has a common picture for these.
        assert!(!association::has_program("txt") && !association::has_program("exe"));
    }

    #[test]
    fn a_pinned_folder_has_an_icon_until_it_is_gone() {
        let id = |path: &str| App::for_folder(path.as_ref()).unwrap().id;
        let ids = [id(r"C:\Windows"), id(r"C:\no such folder 7431")];
        let found = icons(&ids, 32).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, ids[0]);
    }

    #[test]
    fn a_small_picture_fills_its_icon() {
        // 44 of 64 pixels, with a faint shadow around them.
        let mut from = vec![0x0800_0000; 64 * 64];
        for y in 9..53 {
            from[y * 64 + 12..y * 64 + 12 + 40].fill(0xff20_4060);
        }
        assert_eq!(picture(&from, 64), Some((10, 9, 44)));
        let mut to = vec![0; 32 * 32];
        shrink(&from, 64, (10, 9, 44), &mut to, 32);
        assert!((0..32).all(|y| to[y * 32 + 16] == 0xff20_4060));
        assert!(to[16 * 32 + 2] == 0xff20_4060 && to[16 * 32] >> 24 < 24);
        assert_eq!(picture(&to, 32), Some((0, 0, 32)));
        assert_eq!(picture(&[0; 16], 4), None);
    }

    #[test]
    fn icon_colours_never_exceed_their_alpha() {
        let mut plain = [0x80ff_0040, 0x00ff_ffff, 0xff12_3456];
        premultiply(&mut plain);
        assert_eq!(plain, [0x8080_0020, 0, 0xff12_3456]);
        let ready = [0x8080_0020, 0, 0xff12_3456];
        let mut same = ready;
        premultiply(&mut same);
        assert_eq!(same, ready);
        let mut opaque = [0x0012_3456, 0];
        premultiply(&mut opaque);
        assert_eq!(opaque, [0xff12_3456, 0xff00_0000]);
    }

    #[test]
    #[ignore = "requires a Windows desktop profile"]
    fn live_catalog() -> Result<()> {
        let started = Instant::now();
        let catalog = scan()?;
        let elapsed = started.elapsed();
        let _sta = Apartment::enter()?;
        let unique = catalog.apps.iter().map(|a| &a.id).collect::<HashSet<_>>();
        assert_eq!(unique.len(), catalog.apps.len());
        assert!(!catalog.apps.is_empty());
        assert!(catalog.apps.iter().all(App::valid));
        let fresh = scan()?;
        let stable = fresh
            .apps
            .iter()
            .filter(|app| catalog.apps.contains(app))
            .count();
        println!(
            "AppsFolder: {} unique, {} skipped, {} stable, {:?}",
            unique.len(),
            catalog.skipped,
            stable,
            elapsed
        );
        assert_eq!(stable, catalog.apps.len());
        find(&catalog.apps[0])?;
        let ids = catalog
            .apps
            .iter()
            .map(|a| a.id.clone())
            .collect::<Vec<_>>();
        let cached = icons(&ids, 32)?;
        println!("Shell icons: {} of {}", cached.len(), ids.len());
        assert!(cached.iter().all(|(id, _)| ids.contains(id)));
        for (id, mut icon) in cached {
            let seen = icon.pixels().and_then(|p| picture(p, 32)).map(|p| p.2);
            assert!(seen >= Some(31), "{id}: {seen:?}");
        }
        let unknown = App {
            id: "not-an-installed-id".into(),
            name: "no match".into(),
        };
        assert_eq!(
            find(&unknown).err().unwrap().code(),
            ERROR_FILE_NOT_FOUND.to_hresult()
        );
        Ok(())
    }
}
