//! Connect a running window to the application Windows knows it by, for its
//! icon and for starting another copy.
use super::*;
use crate::native::tasks::{AppKey, pins::Pin};
use std::path::Path;
use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, PROPERTYKEY, WPARAM},
        Storage::Packaging::Appx::GetApplicationUserModelId,
        System::{
            Com::StructuredStorage::PropVariantToStringAlloc,
            Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
        UI::{Shell::PropertiesSystem::*, WindowsAndMessaging::*},
    },
    core::{GUID, HSTRING, Interface, PWSTR},
};

const APP_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};
const LINK_TARGET: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25),
    pid: 2,
};

const LINK_ARGUMENTS: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x436f2667_14e2_4feb_b30a_146c53b5b674),
    pid: 100,
};

/// The ID an application gave to this window. Store apps always have one.
pub fn window_app_id(window: HWND) -> Option<String> {
    let _sta = Apartment::enter().ok()?;
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(window).ok()?;
        let value = store.GetValue(&APP_ID).ok()?;
        take_string(PropVariantToStringAlloc(&value).ok()?).ok()?
    }
    .into_string()
    .ok()
    .filter(|id| !id.is_empty())
}

pub(super) fn target(item: &IShellItem) -> Option<PathBuf> {
    let item: IShellItem2 = item.cast().ok()?;
    unsafe { take_string(item.GetString(&LINK_TARGET).ok()?).ok() }.map(PathBuf::from)
}

/// The program behind a shortcut file. The shortcut is only read.
pub(in crate::native) fn shortcut(path: &Path) -> Option<PathBuf> {
    let _sta = Apartment::enter().ok()?;
    target(&unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None) }.ok()?)
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

/// Prefer the registered application, so its own start options apply. A
/// program without an unambiguous entry is started from its own file, as the
/// Windows taskbar does.
fn registered(id: Option<&str>, image: Option<&Path>) -> Result<Option<IShellItem>> {
    let items = items()?;
    let mut by_target = Vec::new();
    while let Some(item) = next(&items)? {
        if id.is_some() && label(&item, SIGDN_DESKTOPABSOLUTEPARSING).ok().as_deref() == id {
            return Ok(Some(item));
        }
        if image
            .zip(target(&item))
            .is_some_and(|(a, b)| same_path(a, &b))
        {
            by_target.push(item);
        }
    }
    Ok(by_target.pop().filter(|_| by_target.is_empty()))
}

pub fn launch_again(window: HWND, image: Option<&Path>) -> Result<()> {
    start(window_app_id(window).as_deref(), image)
}

fn package_app_id(window: HWND) -> Option<String> {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    app_id(pid)
}

/// The ID of the package that owns the process. Other programs have none.
pub(in crate::native) fn app_id(pid: u32) -> Option<String> {
    let mut text = [0u16; 512];
    let mut length = text.len() as u32;
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let found = GetApplicationUserModelId(process, &mut length, Some(PWSTR(text.as_mut_ptr())));
        let _ = CloseHandle(process);
        found.ok().ok()?;
    }
    let end = (length as usize).checked_sub(1)?;
    String::from_utf16(text.get(..end)?).ok()
}

/// What the taskbar keeps to start this program once it is closed. A window can
/// carry the ID of one document or site, so a file never takes its ID.
pub fn pin(window: HWND, app: AppKey) -> Option<Pin> {
    let _sta = Apartment::enter().ok()?;
    let id = match &app {
        AppKey::App(id) => Some(id.clone()),
        _ => package_app_id(window),
    };
    let image = match &app {
        AppKey::Image(path) => Some(path.as_path()),
        _ => None,
    };
    let item = registered(id.as_deref(), image).ok()?;
    let read = |kind| item.as_ref().and_then(|item| label(item, kind).ok());
    let stem = || Some(image?.file_stem()?.to_string_lossy().into_owned());
    let pin = Pin {
        id: read(SIGDN_DESKTOPABSOLUTEPARSING).unwrap_or_default(),
        name: read(SIGDN_NORMALDISPLAY)
            .or_else(|| crate::native::version::program_name(image?))
            .or_else(stem)?,
        app,
    };
    pin.valid().then_some(pin)
}

pub(super) fn named(part: Option<&std::ffi::OsStr>, text: &str) -> bool {
    part.is_some_and(|p| p.eq_ignore_ascii_case(text))
}

fn program(path: &Path) -> bool {
    path.is_absolute() && named(path.extension(), "exe") && path.is_file()
}

pub(super) fn link_arguments(item: &IShellItem) -> Option<String> {
    let link: IShellItem2 = item.cast().ok()?;
    let text = unsafe { take_string(link.GetString(&LINK_ARGUMENTS).ok()?) }.ok()?;
    (!text.is_empty()).then(|| text.to_string_lossy().into_owned())
}

/// The program of an entry that starts nothing but its own file.
pub(super) fn own_file(item: &IShellItem) -> Option<PathBuf> {
    // Such an entry is a site or a tool inside of another program.
    if link_arguments(item).is_some() {
        return None;
    }
    target(item).filter(|path| program(path))
}

/// The program that would open files dropped on its button, and its name.
/// Without a file of its own a program is not guessed.
pub fn opener(app: &AppKey) -> Option<(PathBuf, String)> {
    let image = match app {
        AppKey::Image(path) => path.clone(),
        AppKey::App(id) => {
            let _sta = Apartment::enter().ok()?;
            own_file(&registered(Some(id), None).ok()??)?
        }
        _ => return None,
    };
    if !program(&image) || named(image.file_name(), "explorer.exe") {
        return None;
    }
    let name = crate::native::version::program_name(&image)
        .or_else(|| Some(image.file_stem()?.to_string_lossy().into_owned()))?;
    Some((image, name))
}

pub fn launch_pin(pin: &Pin) -> Result<()> {
    if pin.id.is_empty() {
        // It had no entry of its own, so do not read the whole list again.
        return pin.image().map_or(start(None, None), open_file);
    }
    start(Some(&pin.id), pin.image())
}

fn start(id: Option<&str>, image: Option<&Path>) -> Result<()> {
    let _sta = Apartment::enter()?;
    if let Some(item) = registered(id, image)? {
        return open(&item);
    }
    match image {
        Some(path) => open_file(path),
        None => Err(Error::from_hresult(ERROR_FILE_NOT_FOUND.to_hresult())),
    }
}

/// A copy owned by the caller, as a raw HICON that may change threads.
/// Asks the window first, then its class, then the application file.
pub fn window_icon(window: HWND, image: Option<&Path>) -> Option<isize> {
    let copy = |icon: usize| {
        (icon != 0)
            .then(|| unsafe { CopyIcon(HICON(icon as *mut _)) }.ok())
            .flatten()
            .map(|icon| icon.0 as isize)
    };
    for size in [ICON_BIG, ICON_SMALL2] {
        let mut icon = 0;
        unsafe {
            SendMessageTimeoutW(
                window,
                WM_GETICON,
                WPARAM(size as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                100,
                Some(&mut icon),
            );
        }
        if let Some(icon) = copy(icon) {
            return Some(icon);
        }
    }
    for field in [GCLP_HICON, GCLP_HICONSM] {
        if let Some(icon) = copy(unsafe { GetClassLongPtrW(window, field) }) {
            return Some(icon);
        }
    }
    let _sta = Apartment::enter().ok()?;
    item_icon(&match image {
        Some(path) => HSTRING::from(path),
        None => entry(&window_app_id(window)?),
    })
}

pub(super) fn entry(id: &str) -> HSTRING {
    HSTRING::from(format!(r"shell:AppsFolder\{id}"))
}

/// The icon of a closed program, as `window_icon` returns it.
pub fn pin_icon(pin: &Pin) -> Option<isize> {
    let _sta = Apartment::enter().ok()?;
    let listed = (!pin.id.is_empty()).then(|| item_icon(&entry(&pin.id)));
    listed
        .flatten()
        .or_else(|| item_icon(&HSTRING::from(pin.image()?)))
}

/// Twice the usual size on the bar, so it also fits a larger bar or scale.
fn item_icon(name: &HSTRING) -> Option<isize> {
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(name, None) }.ok()?;
    Icon::filled(&item, 48)?.handle()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only reads. Names of open programs are private, so it prints numbers.
    #[test]
    #[ignore = "reads the programs that are open now"]
    fn live_open_programs_can_be_pinned() -> Result<()> {
        let (mut all, mut entries, mut openers) = (0, 0, 0);
        for task in crate::native::tasks::snapshot()? {
            if matches!(
                task.app,
                AppKey::Window(_) | AppKey::Files | AppKey::Manager
            ) {
                continue;
            }
            openers += usize::from(opener(&task.app).is_some());
            let window = task.target.window().expect("still open");
            let pin = pin(window, task.app).expect("can be pinned");
            assert!(pin_icon(&pin).is_some());
            all += 1;
            entries += usize::from(!pin.id.is_empty());
        }
        println!("{all} windows, {entries} with an entry in Windows, {openers} open files");
        Ok(())
    }

    #[test]
    #[ignore = "requires a Windows desktop profile"]
    fn live_desktop_programs_resolve_by_their_own_file() -> Result<()> {
        let _sta = Apartment::enter()?;
        let items = items()?;
        let (mut desktop, mut found) = (0, 0);
        while let Some(item) = next(&items)? {
            let Some(path) = target(&item).filter(|p| p.is_file()) else {
                continue;
            };
            desktop += 1;
            if registered(None, Some(&path))?.is_some() {
                found += 1;
            }
        }
        println!("{found} of {desktop} desktop programs have an unambiguous entry");
        assert!(found > 0);
        Ok(())
    }
}
