//! What lies below a window that stays open, for its glass. The pictures are of
//! whole displays: on its way over them the window needs no other ones, and it
//! moves and gets another size as fast as over the wallpaper alone.
//!
//! A thread takes them when something below may have changed. The window shows
//! them on its own thread, so that all of it always has the same glass.
use super::glass;
use new_win::native::{
    beneath, displays,
    wallpaper::{CELL, Scene},
};
use std::{
    sync::{Condvar, Mutex, MutexGuard, Once, OnceLock},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::IntersectRect},
    System::Threading::*,
    UI::{Accessibility::*, WindowsAndMessaging::*},
};

/// A program that has just come to the front still paints itself.
const SETTLED: Duration = Duration::from_millis(80);
/// While a program is below the window, its picture may change at any time.
const SOON: Duration = Duration::from_secs(1);
const LATE: Duration = Duration::from_secs(4);
/// The pause is at least so many times longer than taking the picture.
const REST: u32 = 10;
/// The first page of a window waits so long for what is below it, not longer.
const FIRST: Duration = Duration::from_millis(60);
/// Twice the blur of the glass. What is further away changes nothing.
const REACH: i32 = 80;

#[derive(Default)]
struct Live {
    window: usize,
    message: u32,
    on: bool,
    /// The glass between the edges of the window and its page.
    margins: [i32; 4],
    dragged: bool,
    /// When to see whether other windows are below than those of `order`.
    due: Option<Instant>,
    order: (u64, bool),
    /// When to take a picture of the same ones, and the pause before it.
    again: Option<Instant>,
    pause: Duration,
    /// The pictures that the window has not shown yet.
    next: Option<Vec<Scene>>,
    /// Counts the returns from the taskbar.
    turn: u64,
    /// The thread has looked at least once.
    ready: bool,
}

impl Live {
    fn look(&mut self, at: Instant) {
        self.pause = SOON;
        self.due = Some(at);
        self.again = Some(at);
    }
}

fn live() -> MutexGuard<'static, Live> {
    static LIVE: OnceLock<Mutex<Live>> = OnceLock::new();
    let live = LIVE.get_or_init(Mutex::default);
    live.lock().unwrap_or_else(|e| e.into_inner())
}

static READY: Condvar = Condvar::new();

fn wake() -> Option<HANDLE> {
    static WAKE: OnceLock<Option<usize>> = OnceLock::new();
    let made = WAKE.get_or_init(|| {
        let event = unsafe { CreateEventW(None, false, false, None) };
        event.ok().map(|e| e.0 as usize)
    });
    made.map(|e| HANDLE(e as *mut _))
}

/// Looks as soon as the thread has time.
fn look_now(live: &mut Live) {
    live.look(Instant::now());
    if let Some(wake) = wake() {
        let _ = unsafe { SetEvent(wake) };
    }
}

/// Follows what is below the window from now on, or not any more. The window
/// gets the message when there is something new for `take`.
pub fn follow(window: HWND, message: u32, on: bool) {
    // Other tests open windows at the same time.
    if cfg!(test) {
        return;
    }
    let mut live = live();
    live.window = window.0 as usize;
    live.message = message;
    live.on = on;
    if !on {
        live.next = None;
        glass::put(window, Vec::new());
        return;
    }
    look_now(&mut live);
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let thread = std::thread::Builder::new().name("new_win.below".into());
        live.ready = thread.spawn(watch).is_err();
    });
}

/// The glass around the page of the window, nothing when it shows none.
pub fn around(margins: [i32; 4]) {
    if !cfg!(test) {
        live().margins = margins;
    }
}

/// The window has another place in the order or on the screen, or another size.
pub fn stir() {
    let mut live = live();
    // On its way over the displays it has the pictures of all of them.
    if live.on && !live.dragged {
        look_now(&mut live);
    }
}

pub fn drag(on: bool) {
    let mut live = live();
    live.dragged = on;
    if live.on {
        look_now(&mut live);
    }
}

/// Before the first page of the window is drawn.
pub fn first(window: HWND) {
    let live = live();
    if live.on {
        let wait = |live: &mut Live| !live.ready;
        let ready = READY.wait_timeout_while(live, FIRST, wait);
        drop(ready);
        take(window);
    }
}

/// Whether something new is there for the window.
pub fn waits() -> bool {
    live().next.is_some()
}

/// Puts the new pictures under the colours of the window.
pub fn take(window: HWND) {
    if let Some(scenes) = live().next.take() {
        glass::put(window, scenes);
    }
}

/// Before the window comes back to the screen. It waits no longer than for the
/// first page, and a late picture follows.
pub fn arrive(window: HWND) {
    {
        let mut live = live();
        if !live.on {
            return;
        }
        live.turn += 1;
        live.ready = false;
        look_now(&mut live);
    }
    first(window);
}

/// Pictures of the displays, none when only the desktop is below the window.
/// Where nobody `needs` a new one, the last one stays.
fn look(window: HWND, needs: impl Fn(&RECT) -> bool, last: &[Scene]) -> Vec<Scene> {
    let desktop = glass::desktop();
    let of = |all: &[Scene], area| all.iter().find(|s| s.area == area).cloned();
    let mut program = false;
    let displays = displays::list().unwrap_or_default();
    let scenes = displays.iter().filter_map(|display| {
        let area = display.bounds;
        let kept = of(last, area).filter(|_| !needs(&area));
        let seen = kept.or_else(|| beneath::far_behind(window, area, &desktop));
        program |= seen.is_some();
        seen.or_else(|| of(&desktop, area))
    });
    let scenes: Vec<_> = scenes.collect();
    if program { scenes } else { Vec::new() }
}

fn grown(r: RECT, by: i32) -> RECT {
    RECT {
        left: r.left - by,
        top: r.top - by,
        right: r.right + by,
        bottom: r.bottom + by,
    }
}

/// Near the edges of a window and not below its page alone.
fn beside(r: &RECT, outer: &RECT, page: &RECT) -> bool {
    let near = r.right > outer.left && r.left < outer.right;
    let near = near && r.bottom > outer.top && r.top < outer.bottom;
    let across = r.left >= page.left && r.right <= page.right;
    near && !(across && r.top >= page.top && r.bottom <= page.bottom)
}

/// Whether the glass looks different over the other pictures where it is `seen`.
/// It is so soft that only the averages of large squares count.
fn differs(old: &[Scene], new: &[Scene], seen: impl Fn(&RECT) -> bool) -> bool {
    const SIDE: usize = 8;
    let sum = |scene: &Scene, (x, y): (usize, usize)| {
        let mut sum = [0u32; 4];
        for row in y..(y + SIDE).min(scene.height) {
            for column in x..(x + SIDE).min(scene.width) {
                let pixel = scene.pixels[row * scene.width + column].to_be_bytes();
                (1..4).for_each(|i| sum[i] += u32::from(pixel[i]));
                sum[0] += 1;
            }
        }
        sum
    };
    old.len() != new.len()
        || old.iter().zip(new).any(|(old, new)| {
            let square = |(x, y): (usize, usize)| {
                let left = new.area.left + (x * CELL) as i32;
                let top = new.area.top + (y * CELL) as i32;
                RECT {
                    left,
                    top,
                    right: left + (SIDE * CELL) as i32,
                    bottom: top + (SIDE * CELL) as i32,
                }
            };
            let rows = (0..new.height).step_by(SIDE);
            let mut all = rows.flat_map(|y| (0..new.width).step_by(SIDE).map(move |x| (x, y)));
            old.area != new.area
                || all.any(|at| {
                    let far =
                        |a: [u32; 4], b: [u32; 4]| (1..4).any(|i| a[i].abs_diff(b[i]) >= 6 * a[0]);
                    seen(&square(at)) && far(sum(old, at), sum(new, at))
                })
        })
}

#[derive(Clone, Copy, PartialEq)]
enum Sight {
    /// Not on the screen.
    Away,
    /// Maximised, so it has no glass until it gets another size.
    Flat,
    /// Below another window.
    Covered,
    Seen,
}

fn sight(window: HWND, margins: [i32; 4]) -> (Sight, RECT) {
    let (mut place, mut cloaked) = (RECT::default(), 0u32);
    unsafe {
        let known = GetWindowRect(window, &mut place).is_ok();
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        let there = IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool();
        if !known || !there || cloaked != 0 {
            return (Sight::Away, place);
        }
        let flat = IsZoomed(window).as_bool() || margins == [0; 4];
        let sight = match flat {
            true => Sight::Flat,
            false if beneath::covered(window, place) => Sight::Covered,
            false => Sight::Seen,
        };
        (sight, place)
    }
}

unsafe extern "system" fn moved(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    live().look(Instant::now() + SETTLED);
}

fn watch() {
    // Without these the glass would follow the other windows only later.
    let other = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    for event in [
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_MOVESIZEEND,
        EVENT_SYSTEM_MINIMIZESTART,
    ] {
        unsafe { SetWinEventHook(event, event, None, Some(moved), 0, 0, other) };
    }
    let wake: Vec<_> = wake().into_iter().collect();
    loop {
        let due = {
            let live = live();
            live.due.filter(|_| live.on)
        };
        let now = Instant::now();
        if due.is_some_and(|due| due <= now) {
            check();
            continue;
        }
        let wait = due.map_or(INFINITE, |due| (due - now).as_millis() as u32 + 1);
        unsafe {
            MsgWaitForMultipleObjectsEx(Some(&wake), wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
    }
}

/// Looks once and tells the window when that changes its glass.
fn check() {
    let (window, margins, all, first, before, turn) = {
        let mut live = live();
        live.due = None;
        let window = HWND(live.window as *mut _);
        let again = live.again.take_if(|again| *again <= Instant::now());
        let order = live.order;
        let before = again.is_none().then_some(order);
        let first = !live.ready;
        let all = first || live.dragged;
        (window, live.margins, all, first, before, live.turn)
    };
    let (sight, place) = sight(window, margins);
    // It looks again before it comes back.
    if sight == Sight::Away && !first {
        return;
    }
    let reach = REACH * crate::theme::dpi(window) as i32 / 96;
    let outer = grown(place, reach);
    let next = |live: &mut Live| {
        if sight != Sight::Flat {
            live.due.get_or_insert(Instant::now() + SOON);
        }
    };
    // A window that was covered has not looked for a while.
    let order = (beneath::order(window, outer), sight == Sight::Seen);
    if before == Some(order) && !first {
        return next(&mut live());
    }
    // A window that is not on the screen yet has no place in the order.
    let after = if first { HWND::default() } else { window };
    let last = glass::shown(window);
    let last = last.as_deref().unwrap_or_default();
    let near = |r: &RECT| unsafe { IntersectRect(&mut RECT::default(), r, &outer) }.as_bool();
    let began = Instant::now();
    let scenes = look(after, |display| all || near(display), last);
    let [left, top, right, bottom] = margins;
    let page = RECT {
        left: place.left + left + reach,
        top: place.top + top + reach,
        right: place.right - right - reach,
        bottom: place.bottom - bottom - reach,
    };
    let new = first || differs(last, &scenes, |r| all || beside(r, &outer, &page));
    let took = began.elapsed();
    let came = first && self::sight(window, margins).0 != Sight::Away;
    let mut live = live();
    // Somebody waits for a newer picture.
    if live.turn != turn {
        return look_now(&mut live);
    }
    live.ready = true;
    READY.notify_all();
    // The window came to the screen meanwhile and can be in the picture.
    if came {
        return look_now(&mut live);
    }
    live.order = order;
    live.pause = match new {
        true => SOON,
        false => (live.pause * 2).min(LATE),
    };
    // A busy computer gets fewer pictures.
    live.pause = live.pause.max(took * REST);
    if !scenes.is_empty() && sight == Sight::Seen && live.again.is_none() {
        live.again = Some(Instant::now() + live.pause);
    }
    next(&mut live);
    if new {
        live.next = Some(scenes);
        let _ = unsafe { PostMessageW(Some(window), live.message, WPARAM(1), LPARAM(0)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    fn scene(color: impl Fn(usize, usize) -> u32) -> Scene {
        let (width, height) = (240, 135);
        Scene {
            area: rect(0, 0, 1920, 1080),
            width,
            height,
            pixels: (0..width * height)
                .map(|n| color(n % width, n / width))
                .collect(),
        }
    }

    #[test]
    fn only_a_change_that_is_seen_through_the_glass_counts() {
        // The window with the reach of its glass, and its page without it.
        let (outer, page) = (rect(220, 120, 1580, 1000), rect(600, 330, 1330, 800));
        let near = |r: &RECT| beside(r, &outer, &page);
        let grey = || [scene(|_, _| 0x808080)];
        let spot = |left: usize, top: usize, side: usize, color: u32| {
            let inside = move |x, y| x / side == left / side && y / side == top / side;
            [scene(
                move |x, y| if inside(x, y) { color } else { 0x808080 },
            )]
        };
        assert!(!differs(&grey(), &grey(), |_| true));
        // A video below the page, and one far away from the window.
        for (left, top) in [(120, 72), (8, 8)] {
            let video = spot(left, top, 8, 0x2040ff);
            assert!(!differs(&grey(), &video, near), "{left} {top}");
            // On its way the window comes there.
            assert!(differs(&grey(), &video, |_| true), "{left} {top}");
        }
        // Below the side of the window, but a caret there is too small.
        assert!(differs(&grey(), &spot(40, 64, 8, 0x2040ff), near));
        assert!(!differs(&grey(), &spot(40, 64, 1, 0xa0a0a0), near));
        assert!(!differs(&grey(), &[scene(|_, _| 0x848484)], near));
        assert!(differs(&grey(), &[scene(|_, _| 0x888888)], near));
        // Only the desktop is below now, or another display is there.
        assert!(differs(&grey(), &[], near) && !differs(&[], &[], near));
        let mut other = grey();
        other[0].area.right = 2560;
        assert!(differs(&grey(), &other, near));
    }
}
