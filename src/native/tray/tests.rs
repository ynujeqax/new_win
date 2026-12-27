//! Everything runs on its own desktop of Windows. Programs in use and their
//! Explorer are on another one, so they get and send nothing here.
use super::*;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc::Receiver,
    },
    thread,
    time::Duration,
};
use windows::Win32::System::Threading::GetCurrentThreadId;

#[link(name = "user32")]
unsafe extern "system" {
    fn CreateDesktopW(
        name: PCWSTR,
        device: PCWSTR,
        mode: *const u8,
        flags: u32,
        access: u32,
        security: *const u8,
    ) -> isize;
    fn SetThreadDesktop(desktop: isize) -> BOOL;
    fn CloseDesktop(desktop: isize) -> BOOL;
}

const CALLBACK: u32 = WM_APP + 7;
const PLACE: RECT = RECT {
    left: 100,
    top: 200,
    right: 142,
    bottom: 242,
};

thread_local! {static SEEN: RefCell<Vec<(u32, usize, isize)>> = const { RefCell::new(Vec::new()) };}

/// The program with an icon.
unsafe extern "system" fn program(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == CALLBACK || msg >= 0xc000 {
        SEEN.with_borrow_mut(|s| s.push((msg, w.0, l.0)));
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// A program that shows its icon whenever Explorer asks.
unsafe extern "system" fn late(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg != 0 && msg == RegisterWindowMessageW(w!("TaskbarCreated")) {
            tell(NIM_ADD, &icon(hwnd, 9, "Late"));
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}

thread_local! {static KEPT: RefCell<Vec<(u32, u32)>> = const { RefCell::new(Vec::new()) };}
static HEARD: Mutex<Vec<(u32, u32, String)>> = Mutex::new(Vec::new());

static CLOSED: AtomicBool = AtomicBool::new(false);

/// Explorer refuses a second copy of an icon.
unsafe extern "system" fn shell(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_USER + 5 {
        return LRESULT(42);
    }
    if msg == WM_CLOSE || msg == WM_SYSCOMMAND {
        CLOSED.store(true, Ordering::Relaxed);
        return LRESULT(0);
    }
    if msg != WM_COPYDATA {
        return unsafe { DefWindowProcW(hwnd, msg, w, l) };
    }
    let data = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
    let bytes =
        unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) };
    let Some((command, change)) = Data::read(bytes).filter(|_| data.dwData == 1) else {
        return LRESULT(0);
    };
    HEARD
        .lock()
        .unwrap()
        .push((command.0, change.id, change.tip.clone()));
    let own = (change.window as u32, change.id);
    KEPT.with_borrow_mut(|kept| {
        let known = kept.contains(&own);
        match command {
            NIM_ADD if known => return LRESULT(0),
            NIM_ADD => kept.push(own),
            NIM_DELETE => kept.retain(|k| *k != own),
            _ => {}
        }
        LRESULT(1)
    })
}

fn on(desktop: isize, work: impl FnOnce() + Send + 'static) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        assert!(unsafe { SetThreadDesktop(desktop) }.as_bool());
        work();
    })
}

fn pump() {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&msg);
        }
    }
}

fn until(what: &str, mut ready: impl FnMut() -> bool) {
    for _ in 0..400 {
        pump();
        if ready() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("{what}");
}

fn own_window(procedure: WNDPROC) -> HWND {
    let window = window(CLASS, Some(proc), None).unwrap();
    let procedure = procedure.unwrap() as *const () as isize;
    unsafe { SetWindowLongPtrW(window, GWLP_WNDPROC, procedure) };
    window
}

fn stop(thread: u32) {
    unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) }.unwrap();
}

fn heard() -> Vec<(u32, u32, String)> {
    std::mem::take(&mut HEARD.lock().unwrap())
}

fn icon(window: HWND, id: u32, tip: &str) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: id,
        uFlags: NIF_MESSAGE | NIF_TIP | NIF_ICON,
        uCallbackMessage: CALLBACK,
        hIcon: unsafe { LoadIconW(None, IDI_INFORMATION) }.unwrap(),
        ..Default::default()
    };
    for (to, from) in data.szTip.iter_mut().zip(tip.encode_utf16()) {
        *to = from;
    }
    data
}

fn tell(command: NOTIFY_ICON_MESSAGE, data: &NOTIFYICONDATAW) -> bool {
    unsafe { Shell_NotifyIconW(command, data) }.as_bool()
}

fn callbacks() -> Vec<(usize, isize)> {
    pump();
    SEEN.with_borrow_mut(|s| {
        let all = std::mem::take(s);
        all.into_iter()
            .filter(|s| s.0 == CALLBACK)
            .map(|s| (s.1, s.2))
            .collect()
    })
}

fn story(tray: Tray, start: impl FnOnce() -> Receiver<bool>) {
    // An own class: the common one belongs to the bars.
    let owner = unsafe {
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        SetWindowLongPtrW(window, GWLP_WNDPROC, program as *const () as isize);
        window
    };
    let mut first = icon(owner, 7, "Before");
    assert!(tell(NIM_ADD, &first));
    assert_eq!(heard(), [(NIM_ADD.0, 7, "Before".to_owned())]);
    assert!(!tray.running() && tray.icons().0.is_empty());

    assert_eq!(start().recv(), Ok(true));
    // The program hears that it has to report its icon again.
    until("no request for icons", || {
        SEEN.with_borrow(|s| s.iter().any(|m| m.0 >= 0xc000))
    });
    assert!(tell(NIM_ADD, &first));
    assert_eq!(
        heard(),
        [
            (NIM_ADD.0, 7, "Before".to_owned()),
            (NIM_MODIFY.0, 7, "Before".to_owned())
        ]
    );
    let (icons, pinned) = tray.icons();
    assert_eq!((icons.len(), pinned), (1, 0));
    let exe = std::env::current_exe().unwrap();
    assert_eq!(icons[0].key, format!("{}|7", exe.display()).to_lowercase());
    assert!(icons[0].image.is_some());

    // The bar has an own button for the sound. Explorer still gets the icon.
    let mut sound = icon(owner, 100, "Speakers");
    sound.uFlags |= NIF_GUID;
    sound.guidItem = DOUBLES[0];
    assert!(tell(NIM_ADD, &sound));
    assert_eq!(heard(), [(NIM_ADD.0, 100, "Speakers".to_owned())]);
    assert_eq!(tray.icons().0.len(), 1);
    assert!(tell(NIM_DELETE, &sound));
    heard();

    // An old kind of icon, then the newest one.
    let serial = icons[0].serial;
    let at = POINT { x: 120, y: 220 };
    assert_eq!(tray.press(serial, Press::Double, at, PLACE), Ok(()));
    assert_eq!(callbacks(), [(7, 0x203), (7, 0x202)]);
    first.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    assert!(tell(NIM_SETVERSION, &first));
    assert_eq!(tray.press(serial, Press::Left, at, PLACE), Ok(()));
    assert_eq!(tray.press(serial, Press::Menu, at, PLACE), Ok(()));
    let point = 220 << 16 | 120;
    let event = |code| (point, 7 << 16 | code);
    assert_eq!(
        callbacks(),
        [0x201, 0x202, 0x400, 0x7b].map(|code| event(code as isize))
    );
    // Its menu asks where the icon is.
    let whose = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: owner,
        uID: 7,
        ..Default::default()
    };
    assert_eq!(unsafe { Shell_NotifyIconGetRect(&whose) }.unwrap(), PLACE);

    first = icon(owner, 7, "After");
    assert!(tell(NIM_MODIFY, &first));
    assert_eq!(tray.icons().0[0].tip, "After");
    // The same picture under another handle is no change, another one is.
    let known = tray.icons().0;
    let picture = unsafe { CopyIcon(first.hIcon) }.unwrap();
    first.hIcon = picture;
    assert!(tell(NIM_MODIFY, &first));
    assert!(tray.icons().0 == known);
    first.hIcon = unsafe { LoadIconW(None, IDI_ERROR) }.unwrap();
    assert!(tell(NIM_MODIFY, &first));
    assert!(tray.icons().0 != known);
    unsafe { DestroyIcon(picture) }.unwrap();
    let mut second = icon(owner, 8, "Quiet");
    second.uFlags |= NIF_STATE;
    second.dwState = NIS_HIDDEN;
    second.dwStateMask = NIS_HIDDEN;
    assert!(tell(NIM_ADD, &second));
    assert_eq!(tray.icons().0.len(), 1);
    second.dwState = NOTIFY_ICON_STATE(0);
    assert!(tell(NIM_MODIFY, &second));
    let (icons, _) = tray.icons();
    assert_eq!(icons.len(), 2);
    tray.put(icons[1].serial, true, None);
    let (icons, pinned) = tray.icons();
    assert_eq!((icons[0].tip.as_str(), pinned), ("Quiet", 1));

    let front = unsafe { FindWindowW(CLASS, None) }.unwrap();
    let sent = unsafe { SendMessageW(front, WM_USER + 5, None, None) };
    assert_eq!(sent.0, 42);
    assert!(!unsafe { IsWindowVisible(front) }.as_bool());
    // Explorer would ask whether to turn Windows off.
    unsafe {
        SendMessageW(front, WM_CLOSE, None, None);
        SendMessageW(front, WM_SYSCOMMAND, Some(WPARAM(SC_CLOSE as usize)), None);
        assert!(IsWindow(Some(front)).as_bool());
    }
    assert!(!CLOSED.load(Ordering::Relaxed));

    assert!(tell(NIM_DELETE, &second));
    assert_eq!(tray.icons().0.len(), 1);

    // Explorer starts again above the host. The programs answer to it, so the
    // host asks them once more. When the host is above, nothing is missed.
    let created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    let asked = || {
        pump();
        let seen = SEEN.with_borrow_mut(std::mem::take);
        seen.iter().any(|m| m.0 == created)
    };
    let again = own_window(Some(shell));
    asked();
    unsafe {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        SetWindowPos(again, Some(HWND_TOPMOST), 0, 0, 0, 0, flags).unwrap();
        SendMessageW(front, created, None, None);
        assert_eq!(FindWindowW(CLASS, None).unwrap(), front);
        assert!(asked());
        SendMessageW(front, created, None, None);
        assert!(!asked());

        // Explorer goes above without a word, and an icon comes just then. Its
        // program is asked again, the one with a known icon is not.
        let late = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        SetWindowLongPtrW(late, GWLP_WNDPROC, self::late as *const () as isize);
        SetWindowPos(again, Some(HWND_TOPMOST), 0, 0, 0, 0, flags).unwrap();
        assert!(tell(NIM_ADD, &icon(late, 9, "Late")));
        assert_eq!(tray.icons().0.len(), 1);
        until("an icon stays lost", || tray.icons().0.len() == 2);
        assert!(!asked());
        DestroyWindow(late).unwrap();
        until("the late icon stays", || tray.icons().0.len() == 1);
        DestroyWindow(again).unwrap();
    }

    // The icon of new_win itself. A click brings a minimized window back.
    heard();
    let target = unsafe {
        let (class, style) = (w!("STATIC"), WS_OVERLAPPEDWINDOW | WS_VISIBLE);
        let (x, side, ex) = (0, 100, WINDOW_EX_STYLE(0));
        CreateWindowExW(
            ex, class, None, style, x, x, side, side, None, None, None, None,
        )
    }
    .unwrap();
    let picture = unsafe { CopyIcon(LoadIconW(None, IDI_ERROR).unwrap()) }.unwrap();
    let own = Own::new(target, picture, "Task Manager").unwrap();
    let named = |tip: &str| {
        let (icons, _) = tray.icons();
        icons.iter().find(|i| i.tip == tip).map(|i| i.serial)
    };
    let first = named("Task Manager").unwrap();
    own.rename("Диспетчер завдань");
    assert_eq!(named("Диспетчер завдань"), Some(first));
    unsafe {
        let _ = ShowWindow(target, SW_MINIMIZE);
        assert!(IsIconic(target).as_bool());
    }
    assert_eq!(tray.press(first, Press::Left, at, PLACE), Ok(()));
    until("the window stays minimized", || {
        !unsafe { IsIconic(target) }.as_bool()
    });
    drop(own);
    assert_eq!(tray.icons().0.len(), 1);
    assert_eq!(heard().last().unwrap().0, NIM_DELETE.0);
    unsafe { DestroyWindow(target) }.unwrap();
    unsafe { DestroyWindow(owner) }.unwrap();
    assert_eq!(
        tray.press(serial, Press::Left, at, PLACE),
        Err(Refusal::Gone)
    );
    until("a dead icon stays", || tray.icons().0.is_empty());
}

const DESKTOP: &str = "NEW_WIN_TEST_STRIP";

fn desktop(name: &str) -> isize {
    let name = HSTRING::from(name);
    let none = std::ptr::null();
    let desktop =
        unsafe { CreateDesktopW(PCWSTR(name.as_ptr()), PCWSTR::null(), none, 0, 0x1ff, none) };
    assert_ne!(desktop, 0);
    desktop
}

/// A bar in another process that ends without any cleaning.
fn lost_bar(name: &str) {
    use std::os::windows::process::CommandExt;
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;
    let test = "native::tray::tests::a_strip_of_a_lost_bar";
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--include-ignored"])
        .env(DESKTOP, name)
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(77));
}

fn strip_data(window: HWND) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: window,
        uCallbackMessage: WM_APP + 14,
        uEdge: ABE_BOTTOM,
        ..Default::default()
    }
}

/// Only a part of the tests below: this process ends at once.
#[test]
#[ignore = "started by other tests"]
fn a_strip_of_a_lost_bar() {
    use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    let Ok(name) = std::env::var(DESKTOP) else {
        return;
    };
    unsafe {
        if !name.is_empty() {
            assert!(SetThreadDesktop(desktop(&name)).as_bool());
        }
        let bar = window(tasks::Surface::Bar.class(), Some(proc), None).unwrap();
        let mut data = strip_data(bar);
        assert_ne!(SHAppBarMessage(ABM_NEW, &mut data), 0);
        let screen = GetSystemMetrics(SM_CYSCREEN);
        data.rc = RECT {
            left: 0,
            top: screen - 60,
            right: GetSystemMetrics(SM_CXSCREEN),
            bottom: screen,
        };
        SHAppBarMessage(ABM_QUERYPOS, &mut data);
        data.rc.top = data.rc.bottom - 60;
        SHAppBarMessage(ABM_SETPOS, &mut data);
        strip::keep(bar);
        let _ = TerminateProcess(GetCurrentProcess(), 77);
    }
}

#[test]
fn the_next_bar_gives_back_the_strip_of_a_lost_one() {
    thread_local! {static ASKED: RefCell<Vec<(u32, u32)>> = const { RefCell::new(Vec::new()) };}
    /// Explorer. The window and the command are at fixed places.
    unsafe extern "system" fn shell(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg != WM_COPYDATA {
            return unsafe { DefWindowProcW(hwnd, msg, w, l) };
        }
        let data = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
        let size = data.cbData as usize;
        let bytes = unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), size) };
        let asked = (number(bytes, 40).unwrap(), number(bytes, 4).unwrap());
        ASKED.with_borrow_mut(|a| a.push(asked));
        LRESULT(1)
    }
    let name = format!("new_win.strip.{}", std::process::id());
    let handle = desktop(&name);
    let done = on(handle, move || {
        let shell = own_window(Some(shell));
        let child = {
            let name = name.clone();
            thread::spawn(move || lost_bar(&name))
        };
        until("the other bar goes on", || child.is_finished());
        child.join().unwrap();
        let asked = || ASKED.with_borrow_mut(std::mem::take);
        let first = asked();
        assert_eq!(first[0].0, ABM_NEW);
        let lost = first[0].1;

        // A bar that lives keeps its strip.
        let bar = window(tasks::Surface::Bar.class(), Some(proc), None).unwrap();
        strip::clear();
        assert_eq!(asked(), [(ABM_REMOVE, lost)]);
        strip::keep(bar);
        strip::clear();
        assert_eq!(asked(), []);
        // One that closes needs no help.
        strip::forget(bar);
        unsafe { DestroyWindow(bar) }.unwrap();
        strip::clear();
        assert_eq!(asked(), []);
        unsafe { DestroyWindow(shell) }.unwrap();
    })
    .join();
    let _ = unsafe { CloseDesktop(handle) };
    if let Err(panic) = done {
        std::panic::resume_unwind(panic);
    }
}

#[test]
fn an_order_for_a_strip_reaches_explorer_with_its_place() {
    unsafe extern "system" fn shell(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg != WM_COPYDATA {
            return unsafe { DefWindowProcW(hwnd, msg, w, l) };
        }
        let data = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
        let bytes = unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), 64) };
        assert_eq!((data.dwData, data.cbData), (0, 64));
        assert_eq!((number(bytes, 0), number(bytes, 40)), (Some(40), Some(3)));
        let memory = u64::from_le_bytes(bytes[48..56].try_into().unwrap());
        let memory = HANDLE(memory as usize as *mut _);
        unsafe {
            let shared = SHLockShared(memory, number(bytes, 56).unwrap());
            let place = shared.byte_add(16).cast::<RECT>();
            // Another bar is below.
            (*place).top -= 40;
            (*place).bottom -= 40;
            SHUnlockShared(shared).unwrap();
        }
        LRESULT(1)
    }
    let name = format!("new_win.order.{}", std::process::id());
    let handle = desktop(&name);
    let done = on(handle, || {
        let shell = own_window(Some(shell));
        let mut data = strip_data(shell);
        (data.rc.right, data.rc.top, data.rc.bottom) = (2560, 1392, 1440);
        assert!(strip::order(shell, ABM_SETPOS, &mut data));
        assert_eq!(
            (data.rc.right, data.rc.top, data.rc.bottom),
            (2560, 1352, 1400)
        );
        unsafe { DestroyWindow(shell) }.unwrap();
    })
    .join();
    let _ = unsafe { CloseDesktop(handle) };
    if let Err(panic) = done {
        std::panic::resume_unwind(panic);
    }
}

/// Only a part of the test below: it waits until its parent lets it go.
#[test]
#[ignore = "part of the_bar_of_windows_is_away_until_the_own_one_ends"]
fn somebody_who_waits() {
    let _ = std::io::stdin().read_line(&mut String::new());
}

fn waiting(stays: bool) -> std::io::Result<std::process::Child> {
    use std::{os::windows::process::CommandExt, process::Stdio};
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;
    let test = "native::tray::tests::somebody_who_waits";
    std::process::Command::new(std::env::current_exe()?)
        .args(["--exact", test, "--include-ignored"])
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(if stays { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::null())
        .spawn()
}

/// Explorer may show its bar at any time. The user has not set it to hide
/// itself, and finds it like that again.
#[test]
fn the_bar_of_windows_is_away_until_the_own_one_ends() {
    // The first bit is unknown to Explorer, so it cannot be its answer.
    const BEFORE: u32 = 0x40 | ABS_ALWAYSONTOP;
    static STATE: AtomicU32 = AtomicU32::new(BEFORE);
    unsafe extern "system" fn shell(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg != WM_COPYDATA {
            return unsafe { DefWindowProcW(hwnd, msg, w, l) };
        }
        let data = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
        let bytes = unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), 64) };
        match number(bytes, 40) {
            Some(ABM_GETSTATE) => return LRESULT(STATE.load(Ordering::Relaxed) as isize),
            Some(ABM_SETSTATE) => STATE.store(number(bytes, 32).unwrap(), Ordering::Relaxed),
            _ => {}
        }
        LRESULT(1)
    }
    let name = format!("new_win.stock.{}", std::process::id());
    let folder = std::env::temp_dir().join(&name);
    let handle = desktop(&name);
    let home = folder.clone();
    let done = on(handle, move || {
        let bars = [
            own_window(Some(shell)),
            window(w!("Shell_SecondaryTrayWnd"), Some(proc), None).unwrap(),
        ];
        let show = |bar| unsafe {
            let _ = ShowWindow(bar, SW_SHOWNA);
        };
        let seen = || bars.map(|bar| unsafe { IsWindowVisible(bar) }.as_bool());
        let state = || STATE.load(Ordering::Relaxed);
        let serve = |stays| {
            let (ready, started) = std::sync::mpsc::channel();
            let home = home.clone();
            let work = on(handle, move || {
                stock::serve(&home, || waiting(stays), &ready);
            });
            (work, started)
        };
        assert_eq!(stock::state(ABM_GETSTATE, 0), BEFORE);
        bars.into_iter().for_each(show);
        assert_eq!(seen(), [true; 2]);

        let (work, started) = serve(true);
        until("both are away", || seen() == [false; 2]);
        assert_eq!(state(), BEFORE | ABS_AUTOHIDE);
        for bar in bars {
            show(bar);
            until("it is away again", || seen() == [false; 2]);
        }
        stop(started.recv().unwrap());
        until("both are back", || seen() == [true; 2]);
        until("it has ended", || work.is_finished());
        work.join().unwrap();
        assert_eq!(state(), BEFORE);

        // Nobody would bring them back after a crash.
        let (work, _started) = serve(false);
        until("it gives up", || work.is_finished());
        work.join().unwrap();
        until("both are back again", || seen() == [true; 2]);
        assert_eq!(state(), BEFORE);

        // After a crash another process does it.
        stock::give_way(&home);
        bars.iter().for_each(|&bar| stock::show(bar, false));
        until("both are away before the crash", || seen() == [false; 2]);
        assert_eq!(state(), BEFORE | ABS_AUTOHIDE);
        stock::bring_back(&home);
        until("both are back after the crash", || seen() == [true; 2]);
        assert_eq!(state(), BEFORE);
        assert_eq!(std::fs::read_dir(&home).unwrap().count(), 0);
        for bar in bars {
            unsafe { DestroyWindow(bar) }.unwrap();
        }
    })
    .join();
    let _ = unsafe { CloseDesktop(handle) };
    let _ = std::fs::remove_dir_all(folder);
    if let Err(panic) = done {
        std::panic::resume_unwind(panic);
    }
}

/// The window of the icons stands before Explorer. Its own bar and the bar of
/// another program get their strips all the same.
#[test]
#[ignore = "moves the maximized windows of this desktop for a moment"]
fn live_strip_beside_the_window_of_the_icons() {
    let running = unsafe { FindWindowW(tasks::Surface::Bar.class(), None) };
    assert!(running.is_err(), "close new_win first");
    let bottom = || {
        thread::sleep(Duration::from_millis(300));
        tasks::work_area(false).unwrap().bottom
    };
    let before = bottom();
    let (id, window) = channel();
    let hosting = thread::spawn(move || {
        let host = Host::new(Tray::default()).unwrap();
        host.rise();
        HOST.set(Some(host.clone()));
        let thread = unsafe { GetCurrentThreadId() };
        id.send((thread, host.window.0 as usize)).unwrap();
        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
            unsafe { DispatchMessageW(&msg) };
        }
        HOST.set(None);
        unsafe { DestroyWindow(host.window) }.unwrap();
    });
    let (id, window) = window.recv().unwrap();
    let window = HWND(window as *mut _);
    assert_eq!(unsafe { FindWindowW(CLASS, None) }, Ok(window));
    let bar = self::window(tasks::Surface::Bar.class(), Some(proc), None).unwrap();
    let mut data = strip_data(bar);
    unsafe { SHAppBarMessage(ABM_NEW, &mut data) };
    data.rc = tasks::work_area(false).unwrap();
    data.rc.top = before - 60;
    let explorer = explorer(Some(window)).unwrap();
    let asked = strip::order(explorer, ABM_QUERYPOS, &mut data);
    data.rc.top = data.rc.bottom - 60;
    let set = strip::order(explorer, ABM_SETPOS, &mut data);
    let own = bottom();
    unsafe { SHAppBarMessage(ABM_REMOVE, &mut data) };
    let between = bottom();
    lost_bar("");
    let other = tasks::work_area(false).unwrap().bottom;
    strip::clear();
    let after = bottom();
    unsafe { DestroyWindow(bar) }.unwrap();
    stop(id);
    hosting.join().unwrap();
    assert!(asked && set);
    assert_eq!((own, between, after), (before - 60, before, before));
    println!("another program: {}", before - other);
}

/// Says how long Explorer keeps the strip on its own and that the strip is free
/// after the cleaning. It does nothing while new_win runs.
#[test]
#[ignore = "moves the maximized windows of this desktop for a moment"]
fn live_strip_of_a_lost_bar() {
    let running = unsafe { FindWindowW(tasks::Surface::Bar.class(), None) };
    assert!(running.is_err(), "close new_win first");
    let bottom = || tasks::work_area(false).unwrap().bottom;
    let before = bottom();
    lost_bar("");
    let start = std::time::Instant::now();
    let kept = bottom();
    while bottom() != before && start.elapsed().as_secs() < 15 {
        thread::sleep(Duration::from_millis(100));
    }
    println!("before {before}, after the loss {kept}, then {}", bottom());
    println!("waited {:?}", start.elapsed());
    strip::clear();
    thread::sleep(Duration::from_millis(500));
    assert_eq!(bottom(), before);
}

#[test]
fn a_program_with_a_fault_does_not_fill_the_list() {
    let class = w!("STATIC");
    let style = WS_POPUP;
    let window = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            class,
            style,
            0,
            0,
            1,
            1,
            None,
            None,
            None,
            None,
        )
    };
    let window = window.unwrap();
    let mut state = State::default();
    let ask = |id| Data {
        window: window.0 as usize,
        id,
        ..Default::default()
    };
    for id in 0..MOST as u32 {
        assert_eq!(state.apply(NIM_ADD, &ask(id)), (true, true));
    }
    assert_eq!(state.apply(NIM_ADD, &ask(9999)), (false, false));
    assert_eq!(state.icons.len(), MOST);
    // Those that are there still change and go.
    assert!(state.apply(NIM_MODIFY, &ask(0)).0 && state.apply(NIM_DELETE, &ask(0)).1);
    assert_eq!(state.apply(NIM_ADD, &ask(9999)), (true, true));
    let _ = unsafe { DestroyWindow(window) };
}

#[test]
fn only_explorer_receives_the_messages() {
    let shell = tasks::pid(unsafe { GetShellWindow() });
    assert!(shell == 0 || is_explorer(shell));
    assert!(!is_explorer(std::process::id()) && !is_explorer(0));
}

#[test]
fn icons_reach_the_bar_and_explorer_and_clicks_reach_the_program() {
    let name = windows::core::HSTRING::from(format!("new_win.test.{}", std::process::id()));
    let none = std::ptr::null();
    let desktop =
        unsafe { CreateDesktopW(PCWSTR(name.as_ptr()), PCWSTR::null(), none, 0, 0x1ff, none) };
    assert_ne!(desktop, 0);
    let (up, shell) = channel();
    let below = on(desktop, move || {
        let window = own_window(Some(self::shell));
        up.send(unsafe { GetCurrentThreadId() }).unwrap();
        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
            unsafe { DispatchMessageW(&msg) };
        }
        unsafe { DestroyWindow(window) }.unwrap();
    });
    let shell = shell.recv().unwrap();
    let tray = Tray::default();
    let (id, thread) = channel();
    let host = tray.clone();
    let seen = tray.clone();
    let done = on(desktop, move || {
        story(seen, move || {
            let (ready, started) = channel();
            on(desktop, move || {
                id.send(unsafe { GetCurrentThreadId() }).unwrap();
                host.serve(ready);
            });
            started
        });
    })
    .join();
    if let Ok(thread) = thread.recv() {
        stop(thread);
    }
    stop(shell);
    below.join().unwrap();
    until("the host goes on", || !tray.running());
    let _ = unsafe { CloseDesktop(desktop) };
    if let Err(panic) = done {
        std::panic::resume_unwind(panic);
    }
}
