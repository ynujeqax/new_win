//! The bar of Windows while the one of new_win runs. A bar that hides itself
//! comes up again whenever it gets the keyboard, for example after the last
//! window was minimised or the desktop was shown, and then stands over the own
//! one. A window that is hidden never gets it, so all bars of Explorer are
//! hidden. Explorer shows them again now and then, therefore they are watched.
//!
//! A bar that crashed cannot bring them back. Another process does it, see
//! `bring_back`, and without that process nothing is hidden.
use super::{processes::Held, *};
use std::{
    fs,
    os::windows::io::AsRawHandle,
    path::Path,
    process::Child,
    thread::JoinHandle,
    time::{Duration, Instant},
};
use windows::Win32::{
    System::Threading::GetCurrentThreadId,
    UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
};

/// How the bar of Windows was before, while it is changed. It outlives a crash
/// and a restart of Explorer or of the computer.
const NOTE: &str = "windows-bar.v1";
/// Notices a new Explorer.
const LOOK: u32 = 500;
/// Windows tells when Explorer shows a bar and when it or the other process
/// ends. This is only to be on the safe side.
const SELDOM: u32 = 2000;

/// All windows of the bars of Explorer, on every display.
pub(super) fn bars() -> Vec<HWND> {
    let mut found = Vec::new();
    for class in [CLASS, w!("Shell_SecondaryTrayWnd")] {
        let mut after = None;
        while let Ok(bar) = unsafe { FindWindowExW(None, after, class, None) } {
            after = Some(bar);
            found.push(bar);
        }
    }
    found.retain(|&bar| cfg!(test) || is_explorer(tasks::pid(bar)));
    found
}

pub(super) fn is_bar(window: HWND) -> bool {
    let mut class = [0; 32];
    let length = unsafe { GetClassNameW(window, &mut class) } as usize;
    matches!(
        String::from_utf16_lossy(&class[..length]).as_str(),
        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

/// Does not wait for Explorer, which may hang.
pub(super) fn show(bar: HWND, on: bool) {
    let how = if on { SW_SHOWNA } else { SW_HIDE };
    let _ = unsafe { ShowWindowAsync(bar, how) };
}

pub(super) fn state(command: u32, state: u32) -> u32 {
    let mut data = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        lParam: LPARAM(state as isize),
        ..Default::default()
    };
    unsafe { SHAppBarMessage(command, &mut data) as u32 }
}

/// Explorer keeps a strip of the screen free for a bar that does not hide
/// itself, also while its window is hidden. The own bar would stand above it.
/// shortcut: the setting is not followed if the user changes it in Windows
/// while the own bar runs, the next start puts that right.
pub(super) fn give_way(folder: &Path) {
    let before = state(ABM_GETSTATE, 0);
    if before & ABS_AUTOHIDE != 0 {
        return;
    }
    // Without the note nobody could take it back.
    let noted = fs::create_dir_all(folder)
        .and_then(|()| fs::write(folder.join(NOTE), before.to_string()))
        .is_ok();
    if noted {
        state(ABM_SETSTATE, before | ABS_AUTOHIDE);
    }
}

/// Show the bars of Windows as they were.
pub fn bring_back(folder: &Path) {
    let note = folder.join(NOTE);
    if let Ok(before) = fs::read_to_string(&note) {
        state(ABM_SETSTATE, before.trim().parse().unwrap_or(0));
        let _ = fs::remove_file(note);
    }
    for bar in bars() {
        show(bar, true);
    }
}

unsafe extern "system" fn shown(
    _: HWINEVENTHOOK,
    _: u32,
    window: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object == OBJID_WINDOW.0 && is_bar(window) {
        show(window, false);
    }
}

/// Follows the windows of one Explorer.
struct Watch {
    process: u32,
    held: Option<Held>,
    hook: HWINEVENTHOOK,
}
impl Watch {
    fn new(process: u32) -> Self {
        let event = EVENT_OBJECT_SHOW;
        let flags = WINEVENT_OUTOFCONTEXT;
        let hook = unsafe { SetWinEventHook(event, event, None, Some(shown), process, 0, flags) };
        Self {
            process,
            held: Held::new(process),
            hook,
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWinEvent(self.hook) };
    }
}

/// A test build leaves the bar of Windows alone, unless it was asked to hide it.
pub fn wanted() -> bool {
    !cfg!(feature = "test-profile") || std::env::var_os("NEW_WIN_TEST_STOCK").is_some()
}

/// The bars of Windows are hidden while this lives.
pub struct Away {
    thread: u32,
    work: Option<JoinHandle<()>>,
}

impl Away {
    /// `keeper` starts the process that waits for the end of this one. `None`
    /// if the bars of Windows stay as they are.
    pub fn new(
        folder: PathBuf,
        keeper: impl FnMut() -> io::Result<Child> + Send + 'static,
    ) -> Option<Self> {
        let (ready, started) = channel();
        let work = std::thread::Builder::new()
            .name("new_win.stock".into())
            .spawn(move || serve(&folder, keeper, &ready))
            .ok()?;
        let thread = started.recv().ok()?;
        Some(Self {
            thread,
            work: Some(work),
        })
    }
}
impl Drop for Away {
    fn drop(&mut self) {
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(work) = self.work.take() {
            let _ = work.join();
        }
    }
}

pub(super) fn serve(
    folder: &Path,
    mut keeper: impl FnMut() -> io::Result<Child>,
    ready: &Sender<u32>,
) {
    let Ok(mut kept) = keeper() else {
        return;
    };
    let mut since = Instant::now();
    let mut msg = MSG::default();
    unsafe {
        // The thread can be sent messages from now on.
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        if ready.send(GetCurrentThreadId()).is_err() {
            return;
        }
    }
    let mut watch: Option<Watch> = None;
    'work: loop {
        let process = explorer(None).map(tasks::pid);
        if watch.as_ref().map(|w| w.process) != process {
            watch = process.map(Watch::new);
            if watch.is_some() {
                give_way(folder);
            }
        }
        for bar in bars() {
            if unsafe { IsWindowVisible(bar) }.as_bool() {
                show(bar, false);
            }
        }
        if !matches!(kept.try_wait(), Ok(None)) {
            // One that cannot stay would only make the bars blink.
            if since.elapsed() < Duration::from_secs(10) {
                break;
            }
            match keeper() {
                Ok(next) => (kept, since) = (next, Instant::now()),
                Err(_) => break,
            }
        }
        let known = watch.as_ref().and_then(|w| w.held.as_ref());
        let known = known.filter(|explorer| explorer.runs());
        let pause = if known.is_some() { SELDOM } else { LOOK };
        let ends: Vec<_> = std::iter::once(HANDLE(kept.as_raw_handle()))
            .chain(known.map(Held::end))
            .collect();
        unsafe {
            MsgWaitForMultipleObjects(Some(&ends), false, pause, QS_ALLINPUT);
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'work;
                }
                DispatchMessageW(&msg);
            }
        }
    }
    drop(watch);
    bring_back(folder);
}
