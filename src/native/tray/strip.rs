//! Explorer keeps a strip of the screen for each bar. A bar that crashed or was
//! ended by force cannot give it back, so its window is noted at Explorer. The
//! next bar gives the strip back in its name. The notes end with Explorer, as
//! the strips do.
use super::*;

/// More displays than anyone has, and room for bars that are gone.
const NOTES: u32 = 16;
static TURN: Mutex<()> = Mutex::new(());

fn note(n: u32) -> HSTRING {
    HSTRING::from(format!("new_win.Strip.{n}"))
}

fn each(mut work: impl FnMut(HWND, &HSTRING, HWND) -> bool) {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let Some(explorer) = explorer(None) else {
        return;
    };
    for name in (0..NOTES).map(note) {
        let bar = HWND(unsafe { GetPropW(explorer, &name) }.0);
        if work(explorer, &name, bar) {
            return;
        }
    }
}

/// The handle of a window that is gone can belong to another window now.
fn alive(bar: HWND) -> bool {
    let mut class = [0; 64];
    let length = unsafe { GetClassNameW(bar, &mut class) } as usize;
    let bars = tasks::Surface::Bar.class();
    class[..length] == *unsafe { bars.as_wide() }
}

/// What `SHAppBarMessage` sends to the first window of the class.
#[repr(C)]
struct Order {
    size: u32,
    window: u32,
    callback: u32,
    edge: u32,
    place: RECT,
    more: i64,
    command: u32,
    memory: u64,
    process: u32,
}
/// The part of the order that is also in the shared memory.
const SHARED: usize = std::mem::offset_of!(Order, command);

/// Ask Explorer for a strip. It reads the place from memory shared with the
/// process of the first window of its class. For a bar beside the hidden window
/// of the icons that is its own process: Explorer cannot open the memory, says
/// yes and does nothing. Then the order goes to the window of Explorer itself.
pub fn ask(command: u32, data: &mut APPBARDATA) -> bool {
    if !shared().running() {
        return unsafe { SHAppBarMessage(command, data) } != 0;
    }
    explorer(None).is_some_and(|explorer| order(explorer, command, data))
}

pub(super) fn order(explorer: HWND, command: u32, data: &mut APPBARDATA) -> bool {
    let process = tasks::pid(explorer);
    let mut order = Order {
        size: SHARED as u32,
        window: data.hWnd.0 as usize as u32,
        callback: data.uCallbackMessage,
        edge: data.uEdge,
        place: data.rc,
        more: data.lParam.0 as i64,
        command,
        memory: 0,
        process,
    };
    unsafe {
        let start = (&raw const order).cast();
        let memory = SHAllocShared(Some(start), SHARED as u32, process);
        if memory.is_invalid() {
            return false;
        }
        order.memory = memory.0 as usize as u64;
        let message = COPYDATASTRUCT {
            dwData: 0,
            cbData: size_of::<Order>() as u32,
            lpData: (&raw mut order).cast(),
        };
        let mut answer = 0;
        let sent = SendMessageTimeoutW(
            explorer,
            WM_COPYDATA,
            WPARAM(data.hWnd.0 as usize),
            LPARAM(&raw const message as isize),
            SMTO_NORMAL | SMTO_ABORTIFHUNG,
            PATIENCE,
            Some(&mut answer),
        );
        let given = SHLockShared(memory, process);
        if !given.is_null() {
            data.rc = given
                .byte_add(std::mem::offset_of!(Order, place))
                .cast::<RECT>()
                .read_unaligned();
            let _ = SHUnlockShared(given);
        }
        let _ = SHFreeShared(memory, process);
        sent.0 != 0 && answer != 0 && !given.is_null()
    }
}

/// The bar has a strip now.
pub fn keep(bar: HWND) {
    each(|explorer, name, noted| {
        let free = !alive(noted);
        if free {
            let _ = unsafe { SetPropW(explorer, name, Some(HANDLE(bar.0))) };
        }
        free
    });
}

/// The bar has given its strip back.
pub fn forget(bar: HWND) {
    each(|explorer, name, noted| {
        if noted == bar {
            let _ = unsafe { RemovePropW(explorer, name) };
        }
        noted == bar
    });
}

/// Where a hidden bar of Explorer waits for the mouse on this display.
pub fn waiting(display: RECT) -> Option<RECT> {
    let mut found = None;
    for bar in stock::bars() {
        let (mut r, mut part) = (RECT::default(), RECT::default());
        let seen = unsafe {
            IsWindowVisible(bar).as_bool()
                && GetWindowRect(bar, &mut r).is_ok()
                && windows::Win32::Graphics::Gdi::IntersectRect(&mut part, &r, &display).as_bool()
        };
        // Only an edge of it stays on the screen.
        if seen && (part.bottom - part.top) * 4 < r.bottom - r.top {
            found = Some(part);
        }
    }
    found
}

/// Whether a bar of Explorer is above this one. At the edge of the screen it
/// waits for the mouse and would then come up over the own bar.
pub fn beneath(bar: HWND) -> bool {
    let above = |w: &HWND| unsafe { GetWindow(*w, GW_HWNDPREV) }.ok();
    std::iter::successors(above(&bar), above).any(|window| {
        stock::is_bar(window)
            && unsafe { IsWindowVisible(window) }.as_bool()
            && tasks::pid(window) != std::process::id()
    })
}

/// Give back the strips of the bars that are gone.
pub fn clear() {
    each(|explorer, name, noted| {
        if !noted.is_invalid() && !alive(noted) {
            let mut data = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                hWnd: noted,
                ..Default::default()
            };
            unsafe {
                SHAppBarMessage(ABM_REMOVE, &mut data);
                let _ = RemovePropW(explorer, name);
            }
        }
        false
    });
}
