//! List ordinary top-level windows on the current desktop. A task handle is
//! only an observation. Recheck its owner before every activation.
pub mod buttons;
pub mod kept;
pub mod pins;
mod startup;
pub mod tab_pipe;
use super::processes::{self, Held};
pub use startup::Startup;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::PathBuf,
    sync::{Mutex, OnceLock, PoisonError},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Dwm::*,
            Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow},
        },
        System::{
            DataExchange::{GlobalAddAtomW, GlobalDeleteAtom, GlobalGetAtomNameW},
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            Threading::*,
        },
        UI::{Input::KeyboardAndMouse::IsWindowEnabled, WindowsAndMessaging::*},
    },
    core::{BOOL, HSTRING, PCWSTR, Result, s, w},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Bar,
    Files,
    Manager,
    Start,
}
impl Surface {
    pub fn class(self) -> PCWSTR {
        match self {
            Self::Bar => w!("new_win.Taskbar"),
            Self::Files => w!("new_win.Files"),
            Self::Manager => w!("new_win.Manager"),
            Self::Start => w!("new_win.Start"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    pub(super) handle: usize,
    pub(super) pid: u32,
    started: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AppKey {
    Files,
    Manager,
    Image(PathBuf),
    /// A Store app. Its windows belong to a host shared with other apps.
    App(String),
    Window(Target),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub target: Target,
    pub app: AppKey,
    pub title: String,
    pub active: bool,
}

pub(super) fn pid(window: HWND) -> u32 {
    let mut owner = 0;
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut owner));
    }
    owner
}

const HELD: PCWSTR = w!("new_win.Held");
const HIDES: PCWSTR = w!("new_win.Hides");

/// Marks a bar that hides itself with the height that it takes while it is
/// there.
pub fn hides(bar: HWND, height: Option<i32>) {
    unsafe {
        let _ = match height {
            Some(height) => SetPropW(bar, HIDES, Some(HANDLE(height as _))),
            None => RemovePropW(bar, HIDES).map(drop),
        };
    }
}

fn hiding(bar: HWND) -> Option<i32> {
    let height = unsafe { GetPropW(bar, HIDES) };
    (!height.is_invalid()).then_some(height.0 as i32)
}

/// Marks a window of ours that draws its next page aside. Until then Windows
/// says that it is hidden.
pub fn hold(window: HWND, on: bool) {
    unsafe {
        if on {
            let _ = SetPropW(window, HELD, Some(HANDLE(1 as _)));
        } else {
            let _ = RemovePropW(window, HELD);
        }
    }
}

pub fn held(window: HWND) -> bool {
    !unsafe { GetPropW(window, HELD) }.is_invalid()
}

pub fn shown(window: HWND) -> bool {
    unsafe { IsWindowVisible(window) }.as_bool() || held(window)
}

/// Has a taskbar button on its own virtual desktop.
pub(super) fn listed(window: HWND) -> bool {
    unsafe {
        if !shown(window) || GetShellWindow() == window {
            return false;
        }
        let flags = WINDOW_EX_STYLE(GetWindowLongW(window, GWL_EXSTYLE) as u32);
        if !flags.contains(WS_EX_APPWINDOW)
            && (flags.contains(WS_EX_TOOLWINDOW)
                || flags.contains(WS_EX_NOACTIVATE)
                || GetWindow(window, GW_OWNER).is_ok())
        {
            return false;
        }
    }
    true
}

fn visible(window: HWND) -> bool {
    if !listed(window) {
        return false;
    }
    let mut cloaked = 0u32;
    unsafe {
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
    }
    cloaked == 0
}

/// Windows puts a picture of its own, the "Ghost", in the place of a window
/// that does not answer. Only this function without a description leads back,
/// so a Windows without it gives no owner.
pub(super) fn behind(ghost: HWND) -> Option<HWND> {
    type Behind = unsafe extern "system" fn(HWND) -> HWND;
    let window = unsafe {
        let user = GetModuleHandleW(w!("user32.dll")).ok()?;
        let known = GetProcAddress(user, s!("HungWindowFromGhostWindow"))?;
        std::mem::transmute::<unsafe extern "system" fn() -> isize, Behind>(known)(ghost)
    };
    (!window.is_invalid() && window != ghost).then_some(window)
}

impl Target {
    pub fn capture(window: HWND) -> Option<Self> {
        let pid = pid(window);
        if pid == 0 {
            return None;
        }
        Some(Self {
            handle: window.0 as usize,
            pid,
            started: processes::started(pid),
        })
    }

    pub fn window(&self) -> Option<HWND> {
        self.existing().filter(|&w| visible(w))
    }

    /// The same window even while another virtual desktop hides it.
    pub fn existing(&self) -> Option<HWND> {
        let window = HWND(self.handle as *mut _);
        if self.pid == 0 || pid(window) != self.pid {
            return None;
        }
        (processes::started(self.pid)? == self.started?).then_some(window)
    }

    /// Only for the explicit close button on a preview. Let the target
    /// handle unsaved documents and decide whether it can close.
    pub fn request_close(&self) -> bool {
        let Some(window) = self.window() else {
            return false;
        };
        unsafe {
            // It already asks something. Another request would ask twice.
            if !IsWindowEnabled(window).as_bool() {
                return foreground(window);
            }
            // As the close button does. Some programs ask about unsaved work
            // only then, and quit silently after a bare WM_CLOSE.
            let close = WPARAM(SC_CLOSE as usize);
            PostMessageW(Some(window), WM_SYSCOMMAND, close, LPARAM(0)).is_ok()
        }
    }

    /// The window that the user works in, also when a dialog of it is in front.
    pub fn front() -> Option<Self> {
        let window = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) };
        Self::capture(window).filter(|front| front.window().is_some())
    }

    /// Whether it stays above the windows of all programs.
    pub fn above(&self) -> bool {
        self.existing().is_some_and(|window| {
            let style = unsafe { GetWindowLongW(window, GWL_EXSTYLE) } as u32;
            WINDOW_EX_STYLE(style).contains(WS_EX_TOPMOST)
        })
    }

    /// Windows refuses for a program that runs as administrator.
    pub fn keep_above(&self, on: bool) -> bool {
        let place = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
        // A program that does not answer must not hold the bar.
        let still = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        self.window().is_some_and(|window| {
            unsafe { SetWindowPos(window, Some(place), 0, 0, 0, 0, still) }.is_ok()
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// The window that really does not answer, with the file of its process.
    /// None as long as the owner is not certain, for a host of other programs
    /// and for what Windows and new_win need themselves.
    pub fn hung(&self) -> Option<(Self, PathBuf)> {
        let mut window = self.existing()?;
        if class(window) == "Ghost" {
            window = behind(window)?;
        }
        if !unsafe { IsHungAppWindow(window) }.as_bool() {
            return None;
        }
        let target = Self::capture(window)?;
        let (started, image) = processes::identity(target.pid)?;
        let image = image.filter(|_| target.started == Some(started))?;
        let host = image.file_name()?;
        let host = host.eq_ignore_ascii_case("ApplicationFrameHost.exe");
        let needed = [std::process::id(), pid(unsafe { GetShellWindow() })];
        (!host && !needed.contains(&target.pid)).then_some((target, image))
    }

    /// Ends the process of the window without asking it.
    pub fn end(&self) -> std::io::Result<()> {
        let started = self.started.ok_or(std::io::ErrorKind::NotFound)?;
        processes::terminate(self.pid, started)
    }

    /// Still on the screen, and whether it accepts input. A window behind its
    /// own question does not.
    pub fn answers(&self) -> Option<bool> {
        let window = self.window()?;
        Some(unsafe { IsWindowEnabled(window) }.as_bool())
    }

    pub fn activate(&self, minimize: bool) -> bool {
        let Some(window) = self.window() else {
            return false;
        };
        unsafe {
            if minimize
                && !IsIconic(window).as_bool()
                && WINDOW_STYLE(GetWindowLongW(window, GWL_STYLE) as u32).contains(WS_MINIMIZEBOX)
            {
                return ShowWindowAsync(window, SW_MINIMIZE).as_bool();
            }
            foreground(window)
        }
    }
}

pub(super) fn foreground(window: HWND) -> bool {
    unsafe {
        if IsIconic(window).as_bool() && !ShowWindowAsync(window, SW_RESTORE).as_bool() {
            return false;
        }
        let popup = GetLastActivePopup(window);
        let target =
            if popup != window && IsWindowVisible(popup).as_bool() && pid(popup) == pid(window) {
                popup
            } else {
                window
            };
        SetForegroundWindow(target).as_bool()
    }
}

// Ask Windows for both paths through the same API. Launchers may give
// current_exe() a differently spelled or verbatim path.
fn own_image() -> Option<&'static PathBuf> {
    static OWN: OnceLock<PathBuf> = OnceLock::new();
    if OWN.get().is_none() {
        let _ = OWN.set(processes::identity(std::process::id())?.1?);
    }
    OWN.get()
}

/// A hint only. Receivers reload the validated store, never settings from a message.
pub const REVEAL_BAR: u32 = WM_APP + 43;
/// A timer of so many seconds.
pub const COUNT_DOWN: u32 = WM_APP + 60;
pub const SETTINGS_CHANGED: u32 = WM_APP + 42;
pub const LOCATIONS_CHANGED: u32 = WM_APP + 46;
pub const PINS_CHANGED: u32 = WM_APP + 47;
/// Start has added a reminder.
pub const REMINDERS_CHANGED: u32 = WM_APP + 61;
/// Start is about to come (0) and is there with the next frame (1).
pub const WITH_START: u32 = WM_APP + 55;
/// See `starting`.
pub const STARTING: u32 = WM_APP + 54;
/// Shows a Start that was prepared before.
pub const OPEN_START: u32 = WM_APP + 50;
pub const STATUS_CLASS: PCWSTR = w!("new_win.Taskbar.Status");

fn each_window(class: PCWSTR, mut accept: impl FnMut(HWND) -> bool) -> Option<HWND> {
    let mut after = None;
    let mut seen = HashSet::new();
    while let Ok(hwnd) = unsafe { FindWindowExW(None, after, class, None) } {
        if !seen.insert(hwnd.0 as usize) {
            break;
        }
        after = Some(hwnd);
        let own = own_image().is_some_and(|own| {
            processes::identity(pid(hwnd)).is_some_and(|(_, image)| image.as_ref() == Some(own))
        });
        if own && accept(hwnd) {
            return Some(hwnd);
        }
    }
    None
}

pub fn notify_settings() {
    notify(
        SETTINGS_CHANGED,
        &[
            Surface::Bar.class(),
            STATUS_CLASS,
            Surface::Files.class(),
            Surface::Manager.class(),
            Surface::Start.class(),
        ],
    );
}

pub fn notify_locations() {
    notify(LOCATIONS_CHANGED, &[Surface::Files.class()]);
}

/// Start has changed the programs pinned to the taskbar.
pub fn notify_pins() {
    notify(PINS_CHANGED, &[Surface::Bar.class()]);
}

pub fn notify_reminders() {
    notify(REMINDERS_CHANGED, &[Surface::Bar.class()]);
}

fn notify(message: u32, classes: &[PCWSTR]) {
    for &class in classes {
        each_window(class, |hwnd| {
            unsafe {
                let _ = PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(0));
            }
            false
        });
    }
}

/// A matching class name alone is insufficient for inter-component routing.
pub fn own_window(surface: Surface) -> Option<HWND> {
    each_window(surface.class(), |_| true)
}

/// What the running processes of this program show. They all share one file.
pub fn own_parts() -> Vec<(u32, Surface)> {
    let mut parts = Vec::new();
    // The bar keeps a Start ready, so it goes first.
    for part in [
        Surface::Bar,
        Surface::Files,
        Surface::Manager,
        Surface::Start,
    ] {
        each_window(part.class(), |hwnd| {
            parts.push((pid(hwnd), part));
            false
        });
    }
    parts
}

/// Puts the bars on the display of a window that is about to cover it below that
/// window. They notice a full screen themselves, but only some frames later.
pub fn bars_below(hwnd: HWND) {
    let display = |h| unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
    for class in [Surface::Bar.class(), STATUS_CLASS] {
        each_window(class, |bar| {
            if display(bar) == display(hwnd) {
                let still = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS;
                let _ = unsafe { SetWindowPos(bar, Some(hwnd), 0, 0, 0, 0, still) };
            }
            false
        });
    }
}

/// Asks the bar to count down so many seconds. False without a bar.
pub fn start_timer(seconds: u32, name: &str) -> bool {
    own_window(Surface::Bar).is_some_and(|bar| {
        // The bar may run in another process, which can read an atom.
        // Windows takes at most 255 letters.
        let name: String = name.chars().take(100).collect();
        let atom = match name.is_empty() {
            true => 0,
            false => unsafe { GlobalAddAtomW(&HSTRING::from(name)) },
        };
        let (seconds, atom) = (WPARAM(seconds as usize), LPARAM(atom as isize));
        unsafe { PostMessageW(Some(bar), COUNT_DOWN, seconds, atom) }.is_ok()
    })
}

/// The name of a timer that came with `COUNT_DOWN`.
pub fn timer_name(atom: LPARAM) -> String {
    let mut text = [0; 256];
    // Smaller numbers are no names but numbers.
    let atom = u16::try_from(atom.0).ok().filter(|&atom| atom >= 0xc000);
    let Some(atom) = atom else {
        return String::new();
    };
    unsafe {
        let len = GlobalGetAtomNameW(atom, &mut text) as usize;
        GlobalDeleteAtom(atom);
        String::from_utf16_lossy(&text[..len])
    }
}

/// Start calls a bar that has hidden itself, so that it is painted in time.
pub fn call_bar() {
    if let Some(bar) = own_window(Surface::Bar).filter(|&bar| hiding(bar).is_some()) {
        let _ = unsafe { PostMessageW(Some(bar), WITH_START, WPARAM(0), LPARAM(0)) };
    }
}

/// Puts the bar that was called on the screen at once.
pub fn show_bar() {
    let Some(bar) = own_window(Surface::Bar).filter(|&bar| hiding(bar).is_some()) else {
        return;
    };
    let (now, zero) = (WPARAM(1), LPARAM(0));
    let mut there = 0;
    unsafe {
        let how = SMTO_ABORTIFHUNG;
        SendMessageTimeoutW(bar, WITH_START, now, zero, how, 50, Some(&mut there));
        if there == 0 {
            // It comes as soon as it is ready.
            let _ = PostMessageW(Some(bar), WITH_START, now, zero);
        }
    }
}

/// Call it before a program starts at the wish of the person. The bar then
/// brings its window to the front if Windows does not.
pub fn starting() {
    if let Some(bar) = own_window(Surface::Bar) {
        let (zero, how) = (WPARAM(0), SMTO_ABORTIFHUNG);
        // The bar notes what is open now, so the start waits for it.
        unsafe { SendMessageTimeoutW(bar, STARTING, zero, LPARAM(0), how, 200, None) };
    }
}

pub fn bring(window: HWND) {
    super::keys::allow_front();
    foreground(window);
}

/// The window in front. None while it is Start or a panel of this process, and
/// while Windows changes from one window to another.
pub fn front() -> Option<HWND> {
    let window = unsafe { GetForegroundWindow() };
    let main = match listed(window) {
        true => window,
        false => unsafe { GetAncestor(window, GA_ROOTOWNER) },
    };
    let own = pid(main) == std::process::id() || OWN_SHELL.contains(&class(main).as_str());
    (!main.is_invalid() && !own).then_some(main)
}

/// Windows with a button on the bar that are not minimized.
pub fn on_screen() -> Vec<HWND> {
    let mut found = every(None).map_or(Vec::new(), |w| w.handles);
    found.retain(|&(window, _)| {
        let class = class(window);
        let ready = unsafe { !IsIconic(window).as_bool() && GetWindowTextLengthW(window) > 0 };
        ready && !SHELL.contains(&class.as_str()) && !OWN_SHELL.contains(&class.as_str())
    });
    found.into_iter().map(|(window, _)| window).collect()
}

/// Whether a window stands in this place of the screen. Its shadow and the
/// edge for resizing are no part of it.
pub fn taken(place: RECT) -> bool {
    on_screen().into_iter().any(|window| {
        let mut area = RECT::default();
        let size = size_of::<RECT>() as u32;
        let kind = DWMWA_EXTENDED_FRAME_BOUNDS;
        unsafe { DwmGetWindowAttribute(window, kind, (&raw mut area).cast(), size) }.is_ok()
            && meets(area, place)
    })
}

fn meets(a: RECT, b: RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

pub fn show_own(surface: Surface) -> bool {
    own_window(surface).is_some_and(foreground)
}

/// Start can be ready and hidden. It takes the foreground itself then. False
/// when it is just closing, so that nobody waits for a window that goes away.
pub fn open_start(start: HWND) -> bool {
    unsafe {
        if IsWindowVisible(start).as_bool() {
            foreground(start);
            return true;
        }
        let _ = AllowSetForegroundWindow(pid(start));
        let mut taken = 0;
        let (zero, none) = (WPARAM(0), LPARAM(0));
        let how = SMTO_ABORTIFHUNG;
        SendMessageTimeoutW(start, OPEN_START, zero, none, how, 200, Some(&mut taken));
        taken != 0
    }
}

/// Waits for the end of the taskbar and tells whether it should come back.
/// None when it does not run.
pub fn bar_end() -> Option<impl FnOnce() -> bool + Send + 'static> {
    // Only the bar of another test can be in this process.
    let owner = Some(pid(own_window(Surface::Bar)?)).filter(|&p| p != std::process::id())?;
    let process = unsafe {
        let access = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
        let handle = OpenProcess(access, false, owner).ok()?;
        OwnedHandle::from_raw_handle(handle.0)
    };
    Some(move || unsafe {
        let process = HANDLE(process.as_raw_handle());
        WaitForSingleObject(process, INFINITE);
        let mut code = 0;
        GetExitCodeProcess(process, &mut code).is_ok()
            && processes::process_times(process).is_some_and(|[from, to, ..]| {
                let lived = processes::ticks(to).saturating_sub(processes::ticks(from));
                failed(code, lived)
            })
    })
}

/// Not when it was closed or ended by someone. A bar that fails soon after
/// its start would only fail again, so it stays away, as Windows does it.
fn failed(code: u32, lived: u64) -> bool {
    const PANIC: u32 = 101;
    let crash = code >= 0xc000_0000 && code != u32::MAX;
    (crash || code == PANIC) && lived >= 60 * 10_000_000
}

/// The part of the main display for windows. A bar that hides itself takes
/// nothing from them.
pub fn free_area() -> Result<RECT> {
    work_area(own_window(Surface::Bar).is_none_or(|bar| hiding(bar).is_none()))
}

pub fn work_area(avoid_bar: bool) -> Result<RECT> {
    let mut area = RECT::default();
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut area as *mut RECT).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?;
        if avoid_bar && let Some(bar) = own_window(Surface::Bar) {
            let mut rect = RECT::default();
            if let Some(height) = hiding(bar) {
                // It is on its way or comes with Start.
                area.bottom -= height;
            } else if IsWindowVisible(bar).as_bool()
                && !IsIconic(bar).as_bool()
                && GetWindowRect(bar, &mut rect).is_ok()
                && rect.bottom == area.bottom
                && rect.top > area.top
            {
                area.bottom = rect.top;
            }
        }
    }
    Ok(area)
}

const SHELL: [&str; 4] = [
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Progman",
    "WorkerW",
];
const OWN_SHELL: [&str; 4] = [
    "new_win.Start",
    "new_win.Taskbar",
    "new_win.Taskbar.Status",
    "new_win.Thumbnails",
];

fn class(window: HWND) -> String {
    let mut class = [0u16; 256];
    let n = unsafe { GetClassNameW(window, &mut class) };
    String::from_utf16_lossy(&class[..n as usize])
}

/// The part of a work area that is left for menus and questions. Windows does
/// not count a bar that hides itself, but while it is there it covers them.
pub fn above_bars(mut work: RECT) -> RECT {
    for class in [Surface::Bar.class(), STATUS_CLASS] {
        each_window(class, |bar| {
            let mut place = RECT::default();
            let there =
                unsafe { IsWindowVisible(bar).as_bool() && GetWindowRect(bar, &mut place).is_ok() };
            if there {
                work = above(work, place, hiding(bar));
            }
            false
        });
    }
    work
}

/// `height` is what a bar on its way in or out takes in its place.
fn above(work: RECT, bar: RECT, height: Option<i32>) -> RECT {
    let beside = bar.right <= work.left || bar.left >= work.right;
    if beside || bar.top > work.bottom || bar.bottom < work.bottom {
        return work;
    }
    let top = height.map_or(bar.top, |height| work.bottom - height);
    RECT {
        bottom: top.max(work.top),
        ..work
    }
}

struct Windows {
    process: Option<u32>,
    handles: Vec<(HWND, u32)>,
}

unsafe extern "system" fn collect(window: HWND, context: LPARAM) -> BOOL {
    // EnumWindows calls us synchronously on the same thread.
    let windows = unsafe { &mut *(context.0 as *mut Windows) };
    let owner = pid(window);
    if owner != 0
        && owner != std::process::id()
        && windows.process.is_none_or(|wanted| wanted == owner)
        && visible(window)
    {
        windows.handles.push((window, owner));
    }
    BOOL(1)
}

pub fn snapshot() -> Result<Vec<Task>> {
    snapshot_for(None)
}

/// Discover only this process instance. Target::activate revalidates the
/// window owner and creation time again after any user choice.
pub fn for_process(pid: u32, started: u64) -> Result<Vec<Task>> {
    if pid == 0 || pid == std::process::id() || started == 0 {
        return Ok(Vec::new());
    }
    snapshot_for(Some((pid, started)))
}

fn every(process: Option<u32>) -> Result<Windows> {
    let mut windows = Windows {
        process,
        handles: Vec::new(),
    };
    unsafe {
        EnumWindows(
            Some(collect),
            LPARAM(std::ptr::from_mut(&mut windows) as isize),
        )?;
    }
    Ok(windows)
}

/// The processes that had a window at the last look. The bar looks at all of
/// them again and again.
static OWNERS: Mutex<BTreeMap<u32, Option<Held>>> = Mutex::new(BTreeMap::new());

fn snapshot_for(instance: Option<(u32, u64)>) -> Result<Vec<Task>> {
    let windows = every(instance.map(|(pid, _)| pid))?;
    let known = || OWNERS.lock().unwrap_or_else(PoisonError::into_inner);
    let mut owners = std::mem::take(&mut *known());
    owners.retain(|pid, process| {
        process.as_ref().is_some_and(Held::runs) && windows.handles.iter().any(|w| w.1 == *pid)
    });
    if let Some((pid, started)) = instance {
        let process = owners.entry(pid).or_insert_with(|| Held::new(pid));
        if process.as_ref().is_none_or(|p| p.started != started) {
            return Ok(Vec::new());
        }
    }
    let this = own_image();
    let active = unsafe { GetForegroundWindow() };
    let mut result = Vec::new();
    for (window, owner) in windows.handles {
        let mut title = [0u16; 1024];
        let len = unsafe { GetWindowTextW(window, &mut title) };
        if len <= 0 || pid(window) != owner {
            continue;
        }
        let class = class(window);
        if SHELL.contains(&class.as_str()) {
            continue;
        }
        let process = owners.entry(owner).or_insert_with(|| Held::new(owner));
        let target = Target {
            handle: window.0 as usize,
            pid: owner,
            started: process.as_ref().map(|p| p.started),
        };
        let image = process.as_ref().and_then(|p| p.image.as_ref());
        let app = match image {
            Some(p) if Some(p) == this => match class.as_str() {
                own if OWN_SHELL.contains(&own) => continue,
                "new_win.Manager" => AppKey::Manager,
                "new_win.Files" => AppKey::Files,
                _ => AppKey::Window(target),
            },
            // The host identity alone does not identify the hosted app.
            Some(p)
                if !p
                    .file_name()
                    .is_some_and(|s| s.eq_ignore_ascii_case("ApplicationFrameHost.exe")) =>
            {
                AppKey::Image(p.clone())
            }
            Some(_) => {
                super::shell::window_app_id(window).map_or(AppKey::Window(target), AppKey::App)
            }
            None => AppKey::Window(target),
        };
        result.push(Task {
            target,
            app,
            title: String::from_utf16_lossy(&title[..len as usize]).replace(char::is_control, " "),
            active: window == active,
        });
    }
    *known() = owners;
    Ok(result)
}

impl Task {
    /// A window of Files is told from another one by its folder.
    pub fn label(&self) -> &str {
        let own = matches!(self.app, AppKey::Files | AppKey::Manager);
        let title = own.then(|| self.title.strip_prefix("new_win · "));
        let Some(title) = title.flatten() else {
            return &self.title;
        };
        let path = title.split_once(" · ").map_or(title, |(_, path)| path);
        let name = std::path::Path::new(path).file_name();
        name.and_then(|name| name.to_str()).unwrap_or(path)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub app: AppKey,
    /// Most recently activated first.
    pub windows: Vec<Task>,
}

/// Preserve button positions while the foreground and enumeration order change.
/// A pinned group stays without windows.
pub fn reconcile(groups: &mut Vec<Group>, tasks: Vec<Task>, pinned: impl Fn(&AppKey) -> bool) {
    let mut found: HashMap<AppKey, Vec<Task>> = HashMap::new();
    let existing: HashSet<_> = groups.iter().map(|g| g.app.clone()).collect();
    for task in tasks {
        if !found.contains_key(&task.app) && !existing.contains(&task.app) {
            groups.push(Group {
                app: task.app.clone(),
                windows: Vec::new(),
            });
        }
        found.entry(task.app.clone()).or_default().push(task);
    }
    groups.retain_mut(|group| {
        let Some(mut rows) = found.remove(&group.app) else {
            group.windows.clear();
            return pinned(&group.app);
        };
        if !group.windows.is_empty() {
            let order: HashMap<_, _> = group
                .windows
                .iter()
                .enumerate()
                .map(|(n, t)| (t.target, n))
                .collect();
            rows.sort_by_key(|t| {
                (
                    !t.active,
                    order.get(&t.target).copied().unwrap_or(usize::MAX),
                )
            });
        } else if let Some(n) = rows.iter().position(|t| t.active) {
            rows.swap(0, n);
        }
        group.windows = rows;
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menus_end_above_a_bar_that_hides_itself() {
        let rect = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let work = rect(0, 0, 2560, 1440);
        let left = |bar, height| above(work, bar, height).bottom;
        assert_eq!(left(rect(0, 1392, 2560, 1440), Some(48)), 1392);
        // On its way in, and as the last thing on the way out.
        assert_eq!(left(rect(0, 1420, 2560, 1468), Some(48)), 1392);
        assert_eq!(left(rect(0, 1440, 2560, 1488), Some(48)), 1392);
        // On the displays on the right, above and below.
        assert_eq!(left(rect(2560, 1392, 5120, 1440), Some(48)), 1440);
        assert_eq!(left(rect(0, -48, 2560, 0), Some(48)), 1440);
        assert_eq!(left(rect(0, 2832, 2560, 2880), Some(48)), 1440);
        // A window above the bar only touches its place.
        let bar = rect(0, 1392, 2560, 1440);
        assert!(!meets(rect(0, 0, 2560, 1392), bar));
        assert!(!meets(rect(2560, 0, 5120, 1440), bar));
        assert!(meets(rect(100, 900, 800, 1393), bar));
        // The area of Windows already ends above a bar that stays.
        let work = rect(0, 0, 2560, 1392);
        assert_eq!(above(work, rect(0, 1392, 2560, 1440), None), work);
    }

    #[test]
    fn only_a_taskbar_that_failed_after_a_while_comes_back() {
        let minute = 60 * 10_000_000;
        assert!(failed(0xc0000005, minute) && failed(101, minute));
        assert!(!failed(0xc0000005, minute - 1), "no loop");
        // Closed, ended in Task Manager and by a script.
        for code in [0, 1, u32::MAX] {
            assert!(!failed(code, 10 * minute));
        }
    }

    fn task(id: usize, active: bool, folder: bool) -> Task {
        let target = Target {
            handle: id,
            pid: 42,
            started: Some(7),
        };
        Task {
            target,
            app: if folder {
                AppKey::Files
            } else {
                AppKey::Window(target)
            },
            title: "Documents".into(),
            active,
        }
    }
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn live_process_windows() -> std::result::Result<(), Box<dyn std::error::Error>> {
        use std::{
            io::{BufRead, BufReader, Read, Write},
            process::{Command, Stdio},
            time::Duration,
        };
        const CHILD: &str = "NEW_WIN_WINDOW_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let mut handles = Vec::new();
            for (x, name) in [(40, w!("Window A")), (320, w!("Window B"))] {
                unsafe {
                    let h = CreateWindowExW(
                        WS_EX_APPWINDOW,
                        w!("STATIC"),
                        name,
                        WS_OVERLAPPEDWINDOW,
                        x,
                        40,
                        240,
                        120,
                        None,
                        None,
                        None,
                        None,
                    )?;
                    let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                    handles.push(h);
                }
            }
            // On an otherwise empty desktop the parent can reach EnumWindows
            // before the first HWND exists. Signal only once both are visible.
            std::io::stdout().write_all(b"\0")?;
            std::io::stdout().flush()?;
            // The child also exits on EOF if the parent test fails.
            let _ = std::io::stdin().read_exact(&mut [0]);
            for h in handles {
                unsafe { DestroyWindow(h)? };
            }
            return Ok(());
        }
        let mut child = Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "native::tasks::tests::live_process_windows",
            ])
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let stdout = child.stdout.take().unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut output = BufReader::new(stdout);
            let mut bytes = Vec::new();
            let ready = output
                .read_until(0, &mut bytes)
                .map(|_| bytes.ends_with(&[0]));
            let _ = send.send((output, ready));
        });
        // Keep stdout open for the child's test summary. A stalled startup
        // must not leave both processes waiting on their respective pipes.
        let (_output, ready) = receive.recv_timeout(Duration::from_secs(10))?;
        assert!(ready?, "child did not create both windows");
        let pid = child.id();
        let (started, _) = processes::identity(pid).unwrap();
        let mut list = Vec::new();
        for _ in 0..100 {
            list = for_process(pid, started)?;
            if list.len() == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        list.sort_by(|a, b| a.title.cmp(&b.title));
        assert_eq!(
            list.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
            ["Window A", "Window B"]
        );
        assert!(list.iter().all(|t| t.target.window().is_some()));
        assert!(for_process(pid, started + 1)?.is_empty());
        drop(child.stdin.take());
        assert!(child.wait()?.success());
        assert!(list.iter().all(|t| t.target.window().is_none()));
        Ok(())
    }

    #[test]
    fn current_image_matches_the_process_inventory() {
        let exe = own_image().expect("own process accessible");
        assert_eq!(
            exe.canonicalize().unwrap(),
            std::env::current_exe().unwrap().canonicalize().unwrap()
        );
    }
    #[test]
    fn separate_slots_keep_stable_positions_while_group_click_follows_mru() {
        use crate::taskbar::{Grouping, Options, layout::Words};
        let mut list = buttons::Buttons::default();
        let options = Options::default();
        list.update(vec![
            task(1, true, true),
            task(2, false, true),
            task(3, false, false),
        ]);
        let (_, grouped) = list.arrange(2560, options, 0, false, Words::default());
        assert_eq!(grouped.len(), 3);
        assert_eq!(grouped[1].app, AppKey::Manager);
        assert!(grouped[1].windows.is_empty());
        list.update(vec![
            task(3, false, false),
            task(2, true, true),
            task(1, false, true),
        ]);
        let (_, b) = list.arrange(2560, options, 0, true, Words::default());
        assert_eq!(b[0].windows[0].target.handle, 2);
        let individual = Options {
            grouping: Grouping::Never,
            ..options
        };
        let (_, b) = list.arrange(2560, individual, 0, true, Words::default());
        assert_eq!(b.len(), 4);
        assert_eq!(b[0].windows[0].target.handle, 1);
        assert_eq!(b[1].windows[0].target.handle, 2);
        assert!(b[1].windows[0].active);
        list.update(vec![task(3, true, false)]);
        let (_, b) = list.arrange(2560, individual, 0, false, Words::default());
        assert!(b[0].windows.is_empty());
        assert_eq!(b.len(), 3);
    }
    #[test]
    fn groups_keep_order_and_mru_without_grouping_by_title_or_handle_alone() {
        let mut groups = vec![];
        reconcile(
            &mut groups,
            vec![
                task(1, true, true),
                task(2, false, false),
                task(3, false, true),
            ],
            |_| false,
        );
        assert_eq!(groups.len(), 2);
        reconcile(
            &mut groups,
            vec![
                task(2, false, false),
                task(1, false, true),
                task(3, true, true),
            ],
            |_| false,
        );
        assert_eq!(groups[0].windows[0].target.handle, 3);
        reconcile(
            &mut groups,
            vec![task(1, false, true), task(3, false, true)],
            |_| false,
        );
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].windows[0].target.handle, 3);
        let mut reused = task(3, false, true);
        reused.target.started = Some(10);
        reconcile(&mut groups, vec![reused, task(1, false, true)], |_| false);
        assert_eq!(groups[0].windows[0].target.handle, 1);
        reconcile(&mut groups, vec![], |_| false);
        assert!(groups.is_empty());
    }
}
