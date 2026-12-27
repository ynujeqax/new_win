//! Notification icons of other programs. Windows has no list of them: a program
//! sends each change to the first window of the class `Shell_TrayWnd`. A hidden
//! window of that class stands above the one of Explorer, notes the change and
//! passes the same message on. So Explorer knows every icon too, and nothing is
//! lost when this process ends.
use super::{
    machine,
    processes::{self, Held},
    tasks,
};
use crate::taskbar::tray::{Arrangement, Store};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock,
        mpsc::{Sender, channel},
    },
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::{BITMAP, DeleteObject, GetBitmapBits, GetObjectW},
        System::{DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{BOOL, GUID, HSTRING, PCWSTR, Result, w},
};

/// The message has no documented form. Another build may be added only after a
/// check on it.
const BUILD: u32 = 26_100;
const CLASS: PCWSTR = w!("Shell_TrayWnd");
/// Icons of one process. Some that watch sensors have dozens.
const MOST: usize = 200;
const AREA: PCWSTR = w!("TrayNotifyWnd");
/// A hung Explorer must not stop the programs that report an icon.
const PATIENCE: u32 = 3000;

mod own;
pub mod stock;
pub mod strip;
pub use own::Own;

/// The sound and the network of Windows, by their fixed marks in its files. The
/// bar has its own buttons for them. It has none for a battery, so that icon
/// stays.
const DOUBLES: [GUID; 2] = [
    GUID::from_u128(0x7820ae73_23e3_4229_82c1_e41cb67d5b9c),
    GUID::from_u128(0x7820ae74_23e3_4229_82c1_e41cb67d5b9c),
];

/// An own copy of the picture and a digest of its pixels.
pub struct Image(isize, u64);
impl Image {
    fn copy(icon: u32) -> Option<Arc<Self>> {
        let icon = HICON(icon as usize as *mut _);
        let copy = unsafe { CopyIcon(icon) }.ok()?;
        Some(Arc::new(Self(copy.0 as isize, digest(copy))))
    }
    pub fn handle(&self) -> HICON {
        HICON(self.0 as *mut _)
    }
}
impl Drop for Image {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.handle());
        }
    }
}

/// Programs send the same picture again and again, each time as another icon.
fn digest(icon: HICON) -> u64 {
    let mut hash = DefaultHasher::new();
    unsafe {
        let mut info = ICONINFO::default();
        if GetIconInfo(icon, &mut info).is_err() {
            return 0;
        }
        for part in [info.hbmColor, info.hbmMask] {
            let mut bitmap = BITMAP::default();
            let size = size_of::<BITMAP>() as i32;
            let to = (&mut bitmap as *mut BITMAP).cast();
            if GetObjectW(part.into(), size, Some(to)) != 0 {
                let length = bitmap.bmWidthBytes * bitmap.bmHeight;
                let mut bits = vec![0u8; length as usize];
                GetBitmapBits(part, length, bits.as_mut_ptr().cast());
                (bitmap.bmWidth, bits).hash(&mut hash);
            }
            let _ = DeleteObject(part.into());
        }
    }
    hash.finish()
}

#[derive(Clone)]
pub struct Icon {
    /// Unique while this process runs.
    pub serial: u64,
    /// The same after a restart of the program.
    pub key: String,
    pub tip: String,
    pub image: Option<Arc<Image>>,
    owner: tasks::Target,
    window: usize,
    id: u32,
    guid: GUID,
    /// Zero until the program says how to report a click.
    message: u32,
    version: u32,
    hidden: bool,
}

impl PartialEq for Icon {
    fn eq(&self, other: &Self) -> bool {
        let image = |icon: &Self| icon.image.as_ref().map(Arc::as_ptr);
        self.serial == other.serial
            && self.key == other.key
            && self.tip == other.tip
            && image(self) == image(other)
    }
}

/// `NOTIFYICONDATA` as it travels between processes, with 32-bit handles.
#[derive(Clone, Default)]
struct Data {
    window: usize,
    id: u32,
    flags: NOTIFY_ICON_DATA_FLAGS,
    message: u32,
    icon: u32,
    tip: String,
    state: u32,
    mask: u32,
    version: u32,
    guid: GUID,
}

fn number(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn guid(bytes: &[u8], at: usize) -> Option<GUID> {
    let raw = bytes.get(at..at + 16)?;
    let half = |n: usize| u16::from_le_bytes([raw[n], raw[n + 1]]);
    Some(GUID::from_values(
        number(raw, 0)?,
        half(4),
        half(6),
        raw[8..].try_into().ok()?,
    ))
}

impl Data {
    /// The signature and the command come first.
    fn read(bytes: &[u8]) -> Option<(NOTIFY_ICON_MESSAGE, Self)> {
        let at = |n: usize| number(bytes, 8 + n);
        let flags = NOTIFY_ICON_DATA_FLAGS(at(12)?);
        let tip: Vec<u16> = bytes
            .get(32..288)?
            .as_chunks()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .take_while(|&c| c != 0)
            .collect();
        let guid = guid(bytes, 8 + 936)?;
        let data = Self {
            window: at(4)? as usize,
            id: at(8)?,
            flags,
            message: at(16)?,
            icon: at(20)?,
            tip: String::from_utf16_lossy(&tip),
            state: at(280)?,
            mask: at(284)?,
            version: at(800)?,
            guid: if flags.contains(NIF_GUID) {
                guid
            } else {
                GUID::zeroed()
            },
        };
        Some((NOTIFY_ICON_MESSAGE(number(bytes, 4)?), data))
    }

    fn of(&self, icon: &Icon) -> bool {
        if self.guid != GUID::zeroed() && self.guid == icon.guid {
            return true;
        }
        self.window != 0 && (self.window, self.id) == (icon.window, icon.id)
    }
}

#[derive(Default)]
struct State {
    icons: Vec<Icon>,
    last: u64,
    /// Where a program can put its menu.
    places: HashMap<u64, RECT>,
    listeners: Vec<(usize, u32)>,
    running: bool,
    arrangement: Arrangement,
    store: Option<Store>,
}

impl State {
    /// Whether the icon is known after the change, and whether anything visible
    /// is different.
    fn apply(&mut self, command: NOTIFY_ICON_MESSAGE, data: &Data) -> (bool, bool) {
        let found = self.icons.iter().position(|icon| data.of(icon));
        let changed = match (command, found) {
            (NIM_DELETE, Some(n)) => {
                let icon = self.icons.remove(n);
                self.places.remove(&icon.serial);
                true
            }
            (NIM_SETVERSION, Some(n)) => {
                if data.version <= NOTIFYICON_VERSION_4 {
                    self.icons[n].version = data.version;
                }
                false
            }
            // An icon can be new here even if the program only changes it.
            (NIM_ADD | NIM_MODIFY, _) => {
                let before = found.map(|n| self.icons[n].clone());
                let Some(icon) = self.updated(before.clone(), data) else {
                    return (false, false);
                };
                // A program with a fault would take all pictures of Windows.
                let own = |other: &&Icon| other.owner.pid == icon.owner.pid;
                if found.is_none() && self.icons.iter().filter(own).count() >= MOST {
                    return (false, false);
                }
                let changed = before
                    .as_ref()
                    .is_none_or(|b| *b != icon || b.hidden != icon.hidden);
                match found {
                    Some(n) => self.icons[n] = icon,
                    None => self.icons.push(icon),
                }
                return (true, changed);
            }
            _ => false,
        };
        (found.is_some(), changed)
    }

    fn updated(&mut self, before: Option<Icon>, data: &Data) -> Option<Icon> {
        let window = HWND(data.window as *mut _);
        let mut icon = match before {
            Some(icon) if data.window == 0 || data.window == icon.window => icon,
            // The program started again before its old window was missed.
            before => {
                let owner = tasks::Target::capture(window)?;
                let image = processes::identity(owner.pid).and_then(|p| p.1);
                let key = if data.guid != GUID::zeroed() {
                    format!("{:?}", data.guid)
                } else if let Some(path) = image {
                    format!("{}|{}", path.display(), data.id).to_lowercase()
                } else {
                    format!("{:x}|{}", data.window, data.id)
                };
                let serial = before.as_ref().map_or_else(
                    || {
                        self.last += 1;
                        self.last
                    },
                    |b| b.serial,
                );
                Icon {
                    serial,
                    key,
                    tip: before.as_ref().map(|b| b.tip.clone()).unwrap_or_default(),
                    image: before.and_then(|b| b.image),
                    owner,
                    window: data.window,
                    id: data.id,
                    guid: data.guid,
                    message: 0,
                    version: 0,
                    hidden: false,
                }
            }
        };
        if data.flags.contains(NIF_MESSAGE) {
            icon.message = data.message;
        }
        if data.flags.contains(NIF_TIP) {
            icon.tip = data.tip.clone();
        }
        if data.flags.contains(NIF_STATE) && data.mask & NIS_HIDDEN.0 != 0 {
            icon.hidden = data.state & NIS_HIDDEN.0 != 0;
        }
        if data.flags.contains(NIF_ICON) {
            icon.image = match data.icon {
                0 => None,
                // Keep the last good picture if this one is already gone.
                raw => {
                    let old = icon.image;
                    let new = Image::copy(raw);
                    let same = old.as_ref().map(|i| i.1) == new.as_ref().map(|i| i.1);
                    if same { old } else { new.or(old) }
                }
            };
        }
        Some(icon)
    }

    fn purge(&mut self) -> bool {
        let count = self.icons.len();
        self.icons.retain(|icon| icon.owner.existing().is_some());
        let icons = &self.icons;
        self.places
            .retain(|serial, _| icons.iter().any(|i| i.serial == *serial));
        count != self.icons.len()
    }

    fn notify(&mut self) {
        self.listeners.retain(|&(window, message)| {
            let window = HWND(window as *mut _);
            unsafe { PostMessageW(Some(window), message, WPARAM(0), LPARAM(0)) }.is_ok()
        });
    }
}

/// What the user did with an icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Left,
    Double,
    Right,
    /// Enter or Space.
    Key,
    /// Shift+F10 or the menu key.
    Menu,
}

impl Press {
    fn events(self, version: u32) -> &'static [u32] {
        const SELECT: u32 = NIN_SELECT;
        const KEY: u32 = NIN_SELECT | NINF_KEY;
        match (self, version >= NOTIFYICON_VERSION) {
            (Press::Left, true) => &[WM_LBUTTONDOWN, WM_LBUTTONUP, SELECT],
            (Press::Double, true) => &[WM_LBUTTONDBLCLK, WM_LBUTTONUP, SELECT],
            (Press::Right, true) => &[WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU],
            (Press::Key, true) => &[KEY],
            (Press::Menu, true) => &[WM_CONTEXTMENU],
            (Press::Left | Press::Key, false) => &[WM_LBUTTONDOWN, WM_LBUTTONUP],
            (Press::Double, false) => &[WM_LBUTTONDBLCLK, WM_LBUTTONUP],
            (Press::Right | Press::Menu, false) => &[WM_RBUTTONDOWN, WM_RBUTTONUP],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The program has closed.
    Gone,
    Hung,
    /// It has not said how to report a click.
    Silent,
}

#[derive(Clone, Default)]
pub struct Tray(Arc<Mutex<State>>);

/// Whether a test build was not asked to receive icons. Then it also leaves the
/// programs in use alone and sees only icons that change by themselves.
fn quiet() -> bool {
    cfg!(feature = "test-profile") && std::env::var_os("NEW_WIN_TEST_TRAY").is_none()
}

/// One list for the bars on all displays.
pub fn shared() -> &'static Tray {
    static TRAY: OnceLock<Tray> = OnceLock::new();
    TRAY.get_or_init(Tray::default)
}

impl Tray {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Begin to receive icons. Without this the list stays empty.
    pub fn start(&self) -> bool {
        // A test build must not stand between the programs in use and Explorer.
        if quiet() || machine::build() != Some(BUILD) {
            return false;
        }
        let tray = self.clone();
        let (ready, started) = channel();
        let thread = std::thread::Builder::new().name("new_win.tray".into());
        thread.spawn(move || tray.serve(ready)).is_ok() && started.recv() == Ok(true)
    }

    /// The thread of the hidden window. It says first whether it could start.
    fn serve(self, ready: Sender<bool>) {
        let host = Host::new(self.clone()).ok();
        let window = host.as_ref().map(|h| h.window);
        HOST.set(host);
        self.state().running = window.is_some();
        let _ = ready.send(window.is_some());
        let Some(window) = window else {
            return;
        };
        announce(Vec::new());
        let mut msg = MSG::default();
        unsafe {
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                DispatchMessageW(&msg);
            }
            let _ = DestroyWindow(window);
        }
        let mut state = self.state();
        state.running = false;
        state.icons.clear();
        state.notify();
    }

    pub fn running(&self) -> bool {
        self.state().running
    }

    /// The window gets the message after each visible change.
    pub fn listen(&self, window: HWND, message: u32) {
        self.state().listeners.push((window.0 as usize, message));
    }

    /// The icons in their order. The first ones, up to the number, are on the bar.
    pub fn icons(&self) -> (Vec<Icon>, usize) {
        let state = self.state();
        let seen = |i: &&Icon| !i.hidden && !DOUBLES.contains(&i.guid);
        let shown: Vec<_> = state.icons.iter().filter(seen).collect();
        let keys: Vec<_> = shown.iter().map(|i| i.key.as_str()).collect();
        let (bar, hidden) = state.arrangement.split(&keys);
        let count = bar.len();
        let all = bar.into_iter().chain(hidden);
        (all.map(|n| shown[n].clone()).collect(), count)
    }

    /// Read where the user has put the icons. A worker calls this.
    pub fn open(&self, folder: PathBuf) -> io::Result<()> {
        let store = Store::new(folder);
        let arrangement = store.load()?;
        let mut state = self.state();
        state.arrangement = arrangement;
        state.store = Some(store);
        state.notify();
        Ok(())
    }

    /// Put an icon before another one or last, on the bar or among the hidden.
    pub fn put(&self, serial: u64, pinned: bool, before: Option<u64>) {
        let mut state = self.state();
        let state = &mut *state;
        let key = |of| {
            let icon = state.icons.iter().find(|i| i.serial == of)?;
            Some(icon.key.as_str())
        };
        let Some(own) = key(serial) else {
            return;
        };
        let keys: Vec<_> = state.icons.iter().map(|i| i.key.as_str()).collect();
        let old = state.arrangement.clone();
        state
            .arrangement
            .put(&keys, own, pinned, before.and_then(key));
        if state.arrangement != old {
            state.notify();
        }
    }

    /// Write the arrangement. A worker calls this.
    pub fn save(&self) -> io::Result<()> {
        // The last of several workers must write the newest state.
        static TURN: Mutex<()> = Mutex::new(());
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let (store, next) = {
            let state = self.state();
            (state.store.clone(), state.arrangement.clone())
        };
        store.ok_or(io::ErrorKind::NotFound)?.save(&next)
    }

    /// Tell the program what happened. `at` is the pointer or the middle of the
    /// icon, `place` is the icon, both on the screen.
    pub fn press(
        &self,
        serial: u64,
        press: Press,
        at: POINT,
        place: RECT,
    ) -> std::result::Result<(), Refusal> {
        let mut state = self.state();
        let icon = state.icons.iter().find(|i| i.serial == serial);
        let icon = icon.ok_or(Refusal::Gone)?.clone();
        let window = icon.owner.existing().ok_or(Refusal::Gone)?;
        if icon.message == 0 {
            return Err(Refusal::Silent);
        }
        state.places.insert(serial, place);
        drop(state);
        if unsafe { IsHungAppWindow(window) }.as_bool() {
            return Err(Refusal::Hung);
        }
        // Its window or menu may come to the front.
        let _ = unsafe { AllowSetForegroundWindow(icon.owner.pid) };
        for &event in press.events(icon.version) {
            let (w, l) = if icon.version >= NOTIFYICON_VERSION_4 {
                let point = (at.y as u32 & 0xffff) << 16 | at.x as u32 & 0xffff;
                (point, event | (icon.id & 0xffff) << 16)
            } else {
                (icon.id, event)
            };
            // Does not wait for the program.
            unsafe {
                let _ = SendNotifyMessageW(
                    window,
                    icon.message,
                    WPARAM(w as usize),
                    LPARAM(l as i32 as isize),
                );
            }
        }
        Ok(())
    }

    /// Whether the window belongs to the program of the icon.
    pub fn owns(&self, serial: u64, window: HWND) -> bool {
        let state = self.state();
        let icon = state.icons.iter().find(|i| i.serial == serial);
        icon.is_some_and(|i| tasks::pid(window) == i.owner.pid)
    }

    /// Whether the program shows a menu of Windows now.
    pub fn in_menu(&self, serial: u64) -> bool {
        let window = {
            let state = self.state();
            let icon = state.icons.iter().find(|i| i.serial == serial);
            icon.and_then(|i| i.owner.existing())
        };
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        window.is_some_and(|window| unsafe {
            GetGUIThreadInfo(GetWindowThreadProcessId(window, None), &mut info).is_ok()
        }) && info.flags.0 & (GUI_INMENUMODE | GUI_POPUPMENUMODE).0 != 0
    }
}

/// Taken out as a copy, because almost every call here can lead to the window
/// procedure again.
#[derive(Clone)]
struct Host {
    tray: Tray,
    window: HWND,
    area: HWND,
    created: u32,
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
    /// The window of Explorer.
    static NEXT: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static TICKS: Cell<u32> = const { Cell::new(0) };
    /// How many ticks are left until the missing programs are asked again.
    static CALM: Cell<u32> = const { Cell::new(0) };
}

/// Another program can own such a window too, for example a second new_win. Two
/// of them would pass a message to each other for ever. While Explorer starts
/// there is no shell window yet, so its file has to tell.
fn is_explorer(pid: u32) -> bool {
    /// The last one that was, which is asked about all the time.
    static KNOWN: Mutex<Option<(u32, Held)>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if known
        .as_ref()
        .is_some_and(|(p, held)| *p == pid && held.runs())
    {
        return true;
    }
    let Some(held) = Held::new(pid) else {
        return false;
    };
    let windows = std::env::var_os("SystemRoot").map(PathBuf::from);
    let found = held
        .image
        .as_ref()
        .zip(windows)
        .is_some_and(|(file, windows)| {
            file.as_os_str()
                .eq_ignore_ascii_case(windows.join("explorer.exe"))
        });
    if found {
        *known = Some((pid, held));
    }
    found
}

/// The window of Explorer, never the one of new_win.
fn explorer(own: Option<HWND>) -> Option<HWND> {
    let mut after = None;
    while let Ok(found) = unsafe { FindWindowExW(None, after, CLASS, None) } {
        if Some(found) != own && (cfg!(test) || is_explorer(tasks::pid(found))) {
            return Some(found);
        }
        after = Some(found);
    }
    None
}

/// The message that Explorer sends to every window once its bar is ready.
/// A window of an administrator would not get it from Explorer.
pub fn hear_explorer(window: HWND) -> u32 {
    unsafe {
        let message = RegisterWindowMessageW(w!("TaskbarCreated"));
        let _ = ChangeWindowMessageFilterEx(window, message, MSGFLT_ALLOW, None);
        message
    }
}

fn host() -> Option<Host> {
    HOST.with_borrow(Clone::clone)
}

fn window(class: PCWSTR, procedure: WNDPROC, parent: Option<HWND>) -> Result<HWND> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let spec = WNDCLASSW {
            lpfnWndProc: procedure,
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassW(&spec) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(windows::core::Error::from_thread());
        }
        let style = if parent.is_some() { WS_CHILD } else { WS_POPUP };
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            None,
            style,
            0,
            0,
            0,
            0,
            parent,
            None,
            Some(instance),
            None,
        )
    }
}

impl Host {
    fn new(tray: Tray) -> Result<Self> {
        let window = window(CLASS, Some(proc), None)?;
        let host = Self {
            tray,
            window,
            area: self::window(AREA, Some(proc), Some(window))?,
            created: hear_explorer(window),
        };
        // Otherwise no icon of an ordinary program would reach this window or
        // Explorer while new_win runs as administrator.
        if unsafe { IsUserAnAdmin() }.as_bool() {
            unsafe { ChangeWindowMessageFilterEx(window, WM_COPYDATA, MSGFLT_ALLOW, None)? };
        }
        // Another window of this class may come above, for example when
        // Explorer starts again.
        if unsafe { SetTimer(Some(window), 1, 250, None) } == 0 {
            return Err(windows::core::Error::from_thread());
        }
        Ok(host)
    }

    fn explorer(&self) -> Option<HWND> {
        let next = NEXT.get();
        if unsafe { IsWindow(Some(next)) }.as_bool() {
            return Some(next);
        }
        let found = explorer(Some(self.window))?;
        NEXT.set(found);
        Some(found)
    }

    /// Stand above the window of Explorer. True if this one was below it.
    fn rise(&self) -> bool {
        unsafe {
            let below = FindWindowW(CLASS, None).ok() != Some(self.window);
            if below {
                let _ = SetWindowPos(
                    self.window,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            below
        }
    }

    /// Explorer has started again and asked every program for its icon. If its
    /// window was the first one, the answers have passed this one by.
    fn explorer_ready(&self) {
        if self.rise() {
            announce(Vec::new());
        }
        self.mimic();
    }

    fn tick(&self) {
        // Explorer goes above when the bar takes its place on the screen. A
        // program that answers just then has shown its icon only to Explorer.
        if self.rise() {
            CALM.set(2);
        } else if CALM.get() > 0 {
            CALM.set(CALM.get() - 1);
            if CALM.get() == 0 {
                let known = self.tray.state().icons.iter().map(|i| i.window).collect();
                announce(known);
            }
        }
        let ticks = TICKS.get();
        TICKS.set(ticks.wrapping_add(1));
        if ticks.is_multiple_of(8) {
            self.mimic();
            let mut state = self.tray.state();
            if state.purge() {
                state.notify();
            }
        }
    }

    /// Programs ask this window where the bar is and which window holds the
    /// buttons of Explorer.
    fn mimic(&self) {
        let Some(next) = self.explorer() else {
            return;
        };
        let place = |from: HWND, to: HWND| unsafe {
            let mut r = RECT::default();
            if GetWindowRect(from, &mut r).is_ok() {
                // The hidden windows have no frame, a child counts from its parent.
                let mut origin = RECT::default();
                if to != self.window {
                    let _ = GetWindowRect(self.window, &mut origin);
                }
                let _ = SetWindowPos(
                    to,
                    None,
                    r.left - origin.left,
                    r.top - origin.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        };
        place(next, self.window);
        unsafe {
            if let Ok(area) = FindWindowExW(Some(next), None, AREA, None) {
                place(area, self.area);
            }
            let name = w!("TaskbandHWND");
            let band = GetPropW(next, name);
            if !band.is_invalid() {
                let _ = SetPropW(self.window, name, Some(band));
            }
        }
    }
}

fn forward(msg: u32, w: WPARAM, l: LPARAM) -> Option<isize> {
    let next = host()?.explorer()?;
    let mut answer = 0;
    unsafe {
        if msg != WM_COPYDATA && !InSendMessage().as_bool() {
            let _ = PostMessageW(Some(next), msg, w, l);
            return Some(0);
        }
        let flags = SMTO_NORMAL | SMTO_ABORTIFHUNG;
        let sent = SendMessageTimeoutW(next, msg, w, l, flags, PATIENCE, Some(&mut answer));
        (sent.0 != 0).then_some(answer as isize)
    }
}

/// One change of an icon.
fn receive(w: WPARAM, data: &COPYDATASTRUCT, bytes: &[u8]) -> isize {
    let raw = |data: &COPYDATASTRUCT| LPARAM(data as *const _ as isize);
    let Some((command, change)) = Data::read(bytes) else {
        return forward(WM_COPYDATA, w, raw(data)).unwrap_or(0);
    };
    let known = host().is_some_and(|host| {
        let mut state = host.tray.state();
        let (known, changed) = state.apply(command, &change);
        if changed {
            state.notify();
        }
        known
    });
    match forward(WM_COPYDATA, w, raw(data)) {
        // Explorer kept the icon from before this process started.
        Some(0) if command == NIM_ADD && known => {
            let mut copy = bytes.to_vec();
            copy[4..8].copy_from_slice(&NIM_MODIFY.0.to_le_bytes());
            let again = COPYDATASTRUCT {
                lpData: copy.as_mut_ptr().cast(),
                ..*data
            };
            forward(WM_COPYDATA, w, raw(&again));
            1
        }
        Some(answer) => answer,
        None => isize::from(known),
    }
}

/// `Shell_NotifyIconGetRect` asks for the corner and then for the size.
fn place(bytes: &[u8]) -> Option<isize> {
    let (part, window, id) = (
        number(bytes, 4)?,
        number(bytes, 16)? as usize,
        number(bytes, 20)?,
    );
    let wanted = Data {
        window,
        id,
        guid: guid(bytes, 24)?,
        ..Default::default()
    };
    let host = host()?;
    let state = host.tray.state();
    let icon = state.icons.iter().find(|i| wanted.of(i))?;
    let r = state.places.get(&icon.serial)?;
    let (x, y) = match part {
        1 => (r.left, r.top),
        2 => (r.right - r.left, r.bottom - r.top),
        _ => return None,
    };
    Some(((y as u32 & 0xffff) << 16 | x as u32 & 0xffff) as isize)
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(host) = host().filter(|h| h.window == hwnd) else {
        return unsafe { DefWindowProcW(hwnd, msg, w, l) };
    };
    match msg {
        WM_COPYDATA if l.0 != 0 => {
            let data = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
            let bytes = if data.lpData.is_null() {
                &[]
            } else {
                unsafe { std::slice::from_raw_parts(data.lpData.cast(), data.cbData as usize) }
            };
            LRESULT(match data.dwData {
                1 => receive(w, data, bytes),
                3 => place(bytes)
                    .or_else(|| forward(msg, w, l))
                    .unwrap_or_default(),
                _ => forward(msg, w, l).unwrap_or_default(),
            })
        }
        WM_TIMER => {
            host.tick();
            LRESULT(0)
        }
        WM_WINDOWPOSCHANGING if l.0 != 0 => {
            // It never becomes visible.
            unsafe { (*(l.0 as *mut WINDOWPOS)).flags &= !SWP_SHOWWINDOW };
            LRESULT(0)
        }
        // A program that closes the windows of new_win means this one. The bar
        // of Explorer would answer with the dialog that turns Windows off.
        WM_CLOSE => LRESULT(0),
        WM_SYSCOMMAND if w.0 as u32 & 0xfff0 == SC_CLOSE => LRESULT(0),
        // Commands to the bar of Explorer. shortcut: registered messages stay
        // here, a broadcast has already reached Explorer on its own.
        WM_COMMAND | WM_SYSCOMMAND | WM_USER..0xc000 => {
            LRESULT(forward(msg, w, l).unwrap_or_default())
        }
        _ if msg == host.created && msg != 0 => {
            host.explorer_ready();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

/// Ask every program to report its icons again, as after a start of Explorer.
/// The windows whose icons are here already are left alone.
fn announce(known: Vec<usize>) {
    if cfg!(all(feature = "test-profile", not(test))) {
        return;
    }
    unsafe extern "system" fn tell(window: HWND, call: LPARAM) -> BOOL {
        let (message, known) = unsafe { &*(call.0 as *const (u32, Vec<usize>)) };
        // The own bars would think that Explorer forgot them.
        let own = tasks::pid(window) == std::process::id() && !cfg!(test);
        if !own && !known.contains(&(window.0 as usize)) {
            unsafe {
                let _ = SendNotifyMessageW(window, *message, WPARAM(0), LPARAM(0));
            }
        }
        true.into()
    }
    unsafe {
        let message = RegisterWindowMessageW(w!("TaskbarCreated"));
        if message != 0 {
            let call = (message, known);
            let _ = EnumWindows(Some(tell), LPARAM(&raw const call as isize));
        }
    }
}

#[cfg(test)]
mod tests;
