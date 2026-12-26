//! Virtual desktops. Windows documents only which desktop a window is on.
//! Listing, switching and changing desktops needs an internal interface of
//! Explorer, so everything that uses it stays in this file and runs only on
//! the one Windows build whose layout was checked. Anywhere else `read`
//! fails and the taskbar keeps its menu of system commands.
use super::{
    shell::Apartment,
    tasks::{self, Target},
};
use std::{
    ffi::c_void,
    mem::transmute_copy,
    path::PathBuf,
    sync::{LazyLock, Mutex},
    time::{Duration, SystemTime},
};
use windows::{
    Win32::{
        Foundation::{E_FAIL, E_NOTIMPL, HANDLE, HWND, LPARAM, RECT, WAIT_OBJECT_0},
        Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        System::{
            Com::{CLSCTX_ALL, CLSCTX_LOCAL_SERVER, CoCreateInstance, IServiceProvider},
            Registry::*,
            Threading::{CreateEventW, SetEvent, WaitForSingleObject},
        },
        UI::{
            Shell::{Common::IObjectArray, IVirtualDesktopManager, VirtualDesktopManager},
            WindowsAndMessaging::{
                EnumChildWindows, EnumWindows, GetClassNameW, GetForegroundWindow, GetShellWindow,
                GetWindowDisplayAffinity, GetWindowTextW, IsIconic, IsWindowVisible,
                SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetForegroundWindow,
                SystemParametersInfoW,
            },
        },
    },
    core::{
        BOOL, Error, GUID, HRESULT, HSTRING, IUnknown, IUnknown_Vtbl, Interface, Owned, PCWSTR,
        Result, w,
    },
};

/// Explorer renumbers this interface between releases, sometimes without a
/// new identifier. Another build may be added only after a check on it.
const BUILD: u32 = 26_100;
const SHELL: GUID = GUID::from_u128(0xC2F03A33_21F5_47FA_B4BB_156362A2F239);
const SERVICE: GUID = GUID::from_u128(0xC5E0CDCA_7B6E_41B2_9FC4_D93975CC467B);
/// More than anyone uses. The panel numbers its cards within this limit.
pub const LIMIT: usize = 60;
const WINDOWS: usize = 24;
const PLACE: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops");

#[allow(non_snake_case, dead_code)]
mod raw {
    use super::*;

    #[windows::core::interface("3F07F4BE-B107-441A-AF0F-39D82529072C")]
    pub unsafe trait Desktop: IUnknown {
        pub fn IsViewVisible(&self, view: *mut c_void, visible: *mut BOOL) -> HRESULT;
        pub fn GetId(&self, id: *mut GUID) -> HRESULT;
        pub fn GetName(&self, name: *mut *mut c_void) -> HRESULT;
        pub fn GetWallpaperPath(&self, path: *mut *mut c_void) -> HRESULT;
        pub fn IsRemote(&self, remote: *mut BOOL) -> HRESULT;
    }

    // Methods after the last one used here are left out.
    #[windows::core::interface("53F5CA0B-158F-4124-900C-057158060B27")]
    pub unsafe trait Manager: IUnknown {
        pub fn GetCount(&self, count: *mut u32) -> HRESULT;
        pub fn MoveViewToDesktop(&self, view: *mut c_void, desktop: *mut c_void) -> HRESULT;
        pub fn CanViewMoveDesktops(&self, view: *mut c_void, can: *mut BOOL) -> HRESULT;
        pub fn GetCurrentDesktop(&self, desktop: *mut *mut c_void) -> HRESULT;
        pub fn GetDesktops(&self, desktops: *mut *mut c_void) -> HRESULT;
        pub fn GetAdjacentDesktop(
            &self,
            from: *mut c_void,
            direction: i32,
            desktop: *mut *mut c_void,
        ) -> HRESULT;
        pub fn SwitchDesktop(&self, desktop: *mut c_void) -> HRESULT;
        pub fn SwitchDesktopAndMoveForegroundView(&self, desktop: *mut c_void) -> HRESULT;
        pub fn CreateDesktop(&self, desktop: *mut *mut c_void) -> HRESULT;
        pub fn MoveDesktop(&self, desktop: *mut c_void, index: i32) -> HRESULT;
        pub fn RemoveDesktop(&self, desktop: *mut c_void, fallback: *mut c_void) -> HRESULT;
        pub fn FindDesktop(&self, id: *const GUID, desktop: *mut *mut c_void) -> HRESULT;
        pub fn GetDesktopSwitchIncludeExcludeViews(
            &self,
            desktop: *mut c_void,
            include: *mut *mut c_void,
            exclude: *mut *mut c_void,
        ) -> HRESULT;
        pub fn SetDesktopName(&self, desktop: *mut c_void, name: *mut c_void) -> HRESULT;
    }

    #[windows::core::interface("1841C6D7-4F9D-42C0-AF41-8747538F10E5")]
    pub unsafe trait Views: IUnknown {
        pub fn GetViews(&self, views: *mut *mut c_void) -> HRESULT;
        pub fn GetViewsByZOrder(&self, views: *mut *mut c_void) -> HRESULT;
        pub fn GetViewsByAppUserModelId(&self, id: *const u16, views: *mut *mut c_void) -> HRESULT;
        pub fn GetViewForHwnd(&self, hwnd: HWND, view: *mut *mut c_void) -> HRESULT;
    }
}

pub type Id = GUID;

#[derive(Clone, Debug, PartialEq)]
pub struct Miniature {
    pub target: Target,
    pub title: String,
    pub rect: RECT,
    pub minimized: bool,
    /// The program asks not to appear in screenshots.
    pub private: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Desktop {
    pub id: Id,
    /// Empty until the user names it.
    pub name: String,
    /// The date tells a new picture under the same name.
    pub wallpaper: Option<(PathBuf, SystemTime)>,
    /// The topmost window first.
    pub windows: Vec<Miniature>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub desktops: Vec<Desktop>,
    pub current: usize,
    /// Another program draws the background inside this window of Explorer,
    /// so the wallpaper file is not what the user sees.
    pub drawn: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Switch(Id),
    Create,
    Rename(Id, String),
    Move(Id, usize),
    /// The second desktop receives the windows of the first.
    Close(Id, Id),
    Bring(Target, Id),
}

/// `call` receives a slot for one interface that Explorer returns.
fn returned<T: Interface>(call: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<T> {
    let mut slot: Option<T> = None;
    call((&raw mut slot).cast()).ok()?;
    slot.ok_or_else(|| Error::from(E_FAIL))
}

fn string(call: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<String> {
    let mut text = HSTRING::new();
    call((&raw mut text).cast()).ok()?;
    Ok(text.to_string_lossy())
}

struct Shell {
    services: IServiceProvider,
    manager: raw::Manager,
}

impl Shell {
    fn open() -> Result<Self> {
        if super::machine::build() != Some(BUILD) {
            return Err(E_NOTIMPL.into());
        }
        unsafe {
            let services: IServiceProvider = CoCreateInstance(&SHELL, None, CLSCTX_LOCAL_SERVER)?;
            let manager = services.QueryService(&SERVICE)?;
            Ok(Self { services, manager })
        }
    }

    /// Three answers that must agree before anything is changed.
    fn desktops(&self) -> Result<(Vec<(Id, raw::Desktop)>, usize)> {
        unsafe {
            let mut count = 0;
            self.manager.GetCount(&mut count).ok()?;
            let array: IObjectArray = returned(|slot| self.manager.GetDesktops(slot))?;
            let now: raw::Desktop = returned(|slot| self.manager.GetCurrentDesktop(slot))?;
            let id = |desktop: &raw::Desktop| -> Result<Id> {
                let mut id = GUID::zeroed();
                desktop.GetId(&mut id).ok()?;
                Ok(id)
            };
            let listed = array.GetCount()?;
            if count != listed || !(1..=LIMIT as u32).contains(&count) {
                return Err(E_FAIL.into());
            }
            let mut desktops = Vec::with_capacity(count as usize);
            for n in 0..count {
                let desktop = array.GetAt(n)?;
                desktops.push((id(&desktop)?, desktop));
            }
            let now = id(&now)?;
            let current = desktops.iter().position(|(id, _)| *id == now);
            Ok((desktops, current.ok_or_else(|| Error::from(E_FAIL))?))
        }
    }

    fn find(&self, id: Id) -> Result<raw::Desktop> {
        let (desktops, _) = self.desktops()?;
        let found = desktops.into_iter().find(|(other, _)| *other == id);
        found.map(|v| v.1).ok_or_else(|| Error::from(E_FAIL))
    }

    fn apply(&self, change: &Change) -> Result<()> {
        unsafe {
            match change {
                Change::Switch(id) => self.manager.SwitchDesktop(self.find(*id)?.as_raw()).ok(),
                Change::Create => {
                    if self.desktops()?.0.len() >= LIMIT {
                        return Err(E_FAIL.into());
                    }
                    returned::<raw::Desktop>(|slot| self.manager.CreateDesktop(slot)).map(|_| ())
                }
                Change::Rename(id, name) => {
                    let name = HSTRING::from(name);
                    self.manager
                        .SetDesktopName(self.find(*id)?.as_raw(), transmute_copy(&name))
                        .ok()
                }
                Change::Move(id, index) => self
                    .manager
                    .MoveDesktop(self.find(*id)?.as_raw(), *index as i32)
                    .ok(),
                Change::Close(id, fallback) if id != fallback => self
                    .manager
                    .RemoveDesktop(self.find(*id)?.as_raw(), self.find(*fallback)?.as_raw())
                    .ok(),
                Change::Close(..) => Err(E_FAIL.into()),
                Change::Bring(target, id) => {
                    let desktop = self.find(*id)?;
                    let hwnd = target.existing().ok_or_else(|| Error::from(E_FAIL))?;
                    let views: raw::Views = self.services.QueryService(&raw::Views::IID)?;
                    let view: IUnknown = returned(|slot| views.GetViewForHwnd(hwnd, slot))?;
                    let mut can = BOOL(0);
                    self.manager
                        .CanViewMoveDesktops(view.as_raw(), &mut can)
                        .ok()?;
                    if !can.as_bool() {
                        return Err(E_FAIL.into());
                    }
                    self.manager
                        .MoveViewToDesktop(view.as_raw(), desktop.as_raw())
                        .ok()
                }
            }
        }
    }
}

fn wallpaper() -> PathBuf {
    let mut path = [0u16; 1024];
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            path.len() as u32,
            Some(path.as_mut_ptr().cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    let len = path.iter().position(|&c| c == 0).unwrap_or(0);
    match read {
        Ok(()) => PathBuf::from(String::from_utf16_lossy(&path[..len])),
        Err(_) => PathBuf::new(),
    }
}

unsafe extern "system" fn collect(window: HWND, out: LPARAM) -> BOOL {
    // The vector outlives the enumeration below.
    unsafe { &mut *(out.0 as *mut Vec<HWND>) }.push(window);
    BOOL(1)
}

/// Every window with a taskbar button on any desktop, the topmost first.
fn windows() -> Result<Vec<(Id, Miniature)>> {
    let mut all: Vec<HWND> = Vec::new();
    unsafe {
        let places: IVirtualDesktopManager =
            CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL)?;
        EnumWindows(Some(collect), LPARAM(&raw mut all as isize))?;
        let mut found = Vec::new();
        for window in all.into_iter().filter(|&w| tasks::listed(w)) {
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
            let Ok(id) = places.GetWindowDesktopId(window) else {
                continue;
            };
            let here = places
                .IsWindowOnCurrentVirtualDesktop(window)
                .is_ok_and(|v| v.as_bool());
            // Explorer cloaks what belongs to another desktop (2). On this
            // one a cloaked window is a suspended Store app.
            if id == GUID::zeroed() || cloaked & !2 != 0 || here && cloaked != 0 {
                continue;
            }
            // The content of a Store app is a second hidden window. Only its
            // frame belongs in the picture.
            let mut class = [0; 64];
            let len = GetClassNameW(window, &mut class).max(0) as usize;
            if String::from_utf16_lossy(&class[..len]) == "Windows.UI.Core.CoreWindow" {
                continue;
            }
            let Some(target) = Target::capture(window) else {
                continue;
            };
            let mut rect = RECT::default();
            let size = size_of::<RECT>() as u32;
            let bounds = (&raw mut rect).cast();
            if DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, bounds, size).is_err() {
                continue;
            }
            let mut title = [0; 256];
            let len = GetWindowTextW(window, &mut title).max(0) as usize;
            let mut affinity = 0;
            found.push((
                id,
                Miniature {
                    target,
                    title: String::from_utf16_lossy(&title[..len]),
                    rect,
                    minimized: IsIconic(window).as_bool(),
                    private: GetWindowDisplayAffinity(window, &mut affinity).is_ok()
                        && affinity != 0,
                },
            ));
        }
        Ok(found)
    }
}

fn drawn() -> Option<usize> {
    let mut parts: Vec<HWND> = Vec::new();
    unsafe {
        let shell = GetShellWindow();
        let _ = EnumChildWindows(Some(shell), Some(collect), LPARAM(&raw mut parts as isize));
        let owner = tasks::pid(shell);
        let foreign = parts
            .iter()
            .any(|&w| tasks::pid(w) != owner && IsWindowVisible(w).as_bool());
        foreign.then_some(shell.0 as usize)
    }
}

pub fn read() -> Result<Reading> {
    let _sta = Apartment::enter()?;
    let (desktops, current) = Shell::open()?.desktops()?;
    let mut windows = windows()?;
    let common = wallpaper();
    let desktops = desktops
        .iter()
        .map(|(id, desktop)| {
            let own = unsafe { string(|slot| desktop.GetWallpaperPath(slot)) };
            let path = own
                .ok()
                .filter(|p| !p.is_empty())
                .map_or_else(|| common.clone(), PathBuf::from);
            let date = std::fs::metadata(&path).and_then(|m| m.modified());
            Desktop {
                id: *id,
                name: unsafe { string(|slot| desktop.GetName(slot)) }.unwrap_or_default(),
                wallpaper: date.ok().map(|date| (path, date)),
                windows: windows
                    .extract_if(.., |(place, _)| place == id)
                    .map(|v| v.1)
                    .take(WINDOWS)
                    .collect(),
            }
        })
        .collect();
    Ok(Reading {
        desktops,
        current,
        drawn: drawn(),
    })
}

/// A place in the registry, such as the one where Explorer writes down its
/// desktops, and the event that Windows sets when something there changes.
pub(super) struct Watch(HKEY, Owned<HANDLE>);

// Neither belongs to a thread.
unsafe impl Send for Watch {}

impl Watch {
    pub(super) fn new(root: HKEY, path: PCWSTR) -> Option<Self> {
        let mut key = HKEY::default();
        let watch = unsafe {
            let event = Owned::new(CreateEventW(None, false, false, None).ok()?);
            let access = KEY_NOTIFY;
            let open = RegOpenKeyExW(root, path, None, access, &mut key);
            open.is_ok().then(|| Self(key, event))?
        };
        watch.wait().then_some(watch)
    }

    /// Windows tells about the next change only once.
    fn wait(&self) -> bool {
        let what = REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET;
        let what = what | REG_NOTIFY_THREAD_AGNOSTIC;
        unsafe { RegNotifyChangeKeyValue(self.0, true, what, Some(*self.1), true) }.is_ok()
    }

    /// Whether something has changed since the last call.
    pub(super) fn changed(&self) -> bool {
        let changed = unsafe { WaitForSingleObject(*self.1, 0) } == WAIT_OBJECT_0;
        // Without another notice, such as after the key was deleted, every call
        // says yes. To look needlessly is better than to miss a change.
        if changed && !self.wait() {
            let _ = unsafe { SetEvent(*self.1) };
        }
        changed
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

/// How many times Explorer has changed something about its desktops, as far as
/// anybody asked. Every display has a bar of its own, and a change is news for
/// each of them. Asking Explorer itself takes both programs much longer. None
/// where it writes nothing down.
pub fn changes() -> Option<u64> {
    static WATCH: LazyLock<Option<Mutex<(Watch, u64)>>> =
        LazyLock::new(|| Some(Mutex::new((Watch::new(HKEY_CURRENT_USER, PLACE)?, 0))));
    let mut watch = WATCH.as_ref()?.lock().ok()?;
    watch.1 += u64::from(watch.0.changed());
    Some(watch.1)
}

/// The number and the name of the current desktop for the taskbar button.
pub fn current() -> Result<(usize, String)> {
    let _sta = Apartment::enter()?;
    let (desktops, current) = Shell::open()?.desktops()?;
    let desktop = &desktops[current].1;
    Ok((current, unsafe { string(|slot| desktop.GetName(slot)) }?))
}

/// Explorer leaves the focus on the desktop that was left. Give it to the
/// topmost window of the new one, or to the empty desktop itself.
fn focus(id: Id) -> Result<()> {
    for _ in 0..20 {
        let windows = windows()?;
        let front = unsafe { GetForegroundWindow() };
        let mut own = windows.iter().filter(|(at, _)| *at == id).map(|v| &v.1);
        if own.clone().any(|w| w.target.existing() == Some(front)) {
            return Ok(());
        }
        match own.find(|w| !w.minimized) {
            // Windows of the new desktop appear a moment after the switch.
            Some(top) if top.target.activate(false) => return Ok(()),
            Some(_) => std::thread::sleep(Duration::from_millis(15)),
            None => unsafe {
                let _ = SetForegroundWindow(GetShellWindow());
                return Ok(());
            },
        }
    }
    Ok(())
}

pub fn change(change: &Change) -> Result<()> {
    let _sta = Apartment::enter()?;
    Shell::open()?.apply(change)?;
    if let Change::Switch(id) = change {
        let _ = focus(*id);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_agrees_with_the_documented_interface() {
        // Explorer may be missing on a build server or belong to another build.
        let Ok(reading) = read() else { return };
        assert!(reading.current < reading.desktops.len());
        let (index, name) = current().unwrap();
        assert_eq!(index, reading.current);
        assert_eq!(name, reading.desktops[index].name);
        let ids: std::collections::HashSet<_> =
            reading.desktops.iter().map(|d| d.id.to_u128()).collect();
        assert_eq!(ids.len(), reading.desktops.len());
        // An unknown desktop is refused before Explorer is asked to act.
        let unknown = GUID::from_u128(1);
        for bad in [
            Change::Switch(unknown),
            Change::Rename(unknown, "x".into()),
            Change::Move(unknown, 0),
            Change::Close(reading.desktops[0].id, reading.desktops[0].id),
        ] {
            assert!(change(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_change_of_the_registry_is_told_and_then_it_is_quiet() {
        let path = w!(r"Software\new_win.test.desktops");
        let mut key = HKEY::default();
        let created = unsafe { RegCreateKeyW(HKEY_CURRENT_USER, path, &mut key) };
        let below = |name: PCWSTR| unsafe { RegSetKeyValueW(key, name, w!("Name"), 4, None, 0) };
        assert!(created.is_ok());
        let watch = Watch::new(HKEY_CURRENT_USER, path).unwrap();
        let mut told = Vec::new();
        for name in [None, Some(w!("a")), None, Some(w!("b"))] {
            if let Some(name) = name {
                assert!(below(name).is_ok());
            }
            told.push(watch.changed());
            // A new key and its value are two changes.
            assert!((0..3).any(|_| !watch.changed()));
        }
        let _ = unsafe { RegCloseKey(key) };
        let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, path) };
        assert_eq!(told, [false, true, false, true]);
        // Nothing can be told about a place that is gone.
        assert!(watch.changed() && watch.changed());
    }

    /// Adds one desktop, uses it for a moment and removes only that one.
    #[test]
    #[ignore = "switches the visible desktop for about a second"]
    fn live_desktop_round_trip() {
        use std::{thread::sleep, time::Duration};
        let before = read().unwrap();
        let home = before.desktops[before.current].id;
        println!("before {before:#?}");
        change(&Change::Create).unwrap();
        let added = read().unwrap();
        assert_eq!(added.desktops.len(), before.desktops.len() + 1);
        assert_eq!(added.current, before.current);
        let new = added.desktops.last().unwrap().id;
        let result = std::panic::catch_unwind(|| {
            change(&Change::Rename(new, "Тест new_win".into())).unwrap();
            assert_eq!(
                read().unwrap().desktops.last().unwrap().name,
                "Тест new_win"
            );
            change(&Change::Move(new, 0)).unwrap();
            assert_eq!(read().unwrap().desktops[0].id, new);
            let own = std::process::Command::new("notepad.exe").spawn();
            let mut own = own.unwrap();
            sleep(Duration::from_millis(1500));
            let find = || {
                let r = read().unwrap();
                r.desktops.iter().find_map(|d| {
                    let w = d.windows.iter().find(|w| w.target.pid == own.id())?;
                    Some((d.id, w.clone()))
                })
            };
            let found = find();
            println!("own window {found:?}");
            if let Some((at, w)) = &found {
                assert_eq!(*at, home);
                change(&Change::Bring(w.target, new)).unwrap();
                sleep(Duration::from_millis(200));
                assert_eq!(find().unwrap().0, new);
            }
            let _ = own.kill();
            let _ = own.wait();
            let front = || unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as usize
            };
            let first = front();
            change(&Change::Switch(new)).unwrap();
            sleep(Duration::from_millis(700));
            println!("current {:?}, front {first:x} -> {:x}", current(), front());
            assert_eq!(current().unwrap().0, 0);
            change(&Change::Switch(home)).unwrap();
            sleep(Duration::from_millis(700));
            println!("front back {:x}", front());
        });
        change(&Change::Close(new, home)).unwrap();
        let after = read().unwrap();
        assert_eq!(after.current, before.current);
        assert_eq!(
            after.desktops.iter().map(|d| d.id).collect::<Vec<_>>(),
            before.desktops.iter().map(|d| d.id).collect::<Vec<_>>()
        );
        result.unwrap();
    }
}
