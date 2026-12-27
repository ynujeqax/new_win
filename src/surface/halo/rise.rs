//! A panel that opens comes from the side where it belongs. On the way its
//! shadow carries a picture of it. So the window is painted only once, has the
//! keyboard from the first moment, and nothing but two numbers changes.
//! A page that takes the place of another one is there at once below a picture
//! of the old one, which fades. A panel that closes leaves its picture in the
//! shadow, and both fade together.
use super::*;
use crate::surface::clock::{Clock, moves};
use std::time::{Duration, Instant};

/// One more picture of the way. It is posted to the window, so it never comes
/// between two steps of something else.
pub(super) const STEP: u32 = WM_APP + 56;
/// Ends the way when no steps come.
pub(super) const LATE: usize = SUBCLASS + 1;
const LONG: Duration = Duration::from_millis(130);
/// The part of the way after which nothing shines through any more.
const SOLID: f32 = 0.6;
const FADE: Duration = Duration::from_millis(110);
/// The first step of an old page is so far on its way that it can be seen: it
/// answers a press.
const HEAD: Duration = Duration::from_millis(10);
pub(super) struct Way {
    clock: Clock,
    start: Instant,
    /// Where it starts, seen from its place, in pixels of the display.
    from: i32,
    /// The place of the shadow, and that of the window.
    at: (i32, i32),
    window: RECT,
}

/// The picture of the old page, and since when it fades.
pub(super) struct Old {
    clock: Clock,
    lid: Lid,
    start: Option<Instant>,
    window: RECT,
}

/// What is left of the distance after such a time, and the opacity.
fn after(from: i32, time: Duration) -> Option<(i32, u8)> {
    let done = time.as_secs_f32() / LONG.as_secs_f32();
    let left = |done: f32, power| (1.0 - done).max(0.0).powi(power);
    let solid = 1.0 - left((done + 0.05) / SOLID, 2);
    (done < 1.0).then(|| {
        let far = (from as f32 * left(done, 3)).round() as i32;
        (far, (255.0 * solid) as u8)
    })
}

/// The opacity of an old page after such a time.
fn faded(time: Duration) -> Option<u8> {
    let left = 1.0 - time.as_secs_f32() / FADE.as_secs_f32();
    (left > 0.0).then_some((255.0 * left * left) as u8)
}

pub(super) fn place(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.ok().map(|()| r)
}

/// The shadow is ready with the picture, and both it and the window are still
/// covered.
pub(super) fn start(hwnd: HWND, state: &State, from: i32) -> bool {
    let shadow = state.hwnd.get();
    let shown = !shadow.is_invalid() && unsafe { IsWindowVisible(shadow) }.as_bool();
    let (true, Some(window), Some(at)) = (shown, place(hwnd), place(shadow)) else {
        return false;
    };
    let Some(clock) = Clock::new(hwnd, STEP, LATE) else {
        return false;
    };
    let way = Way {
        clock,
        start: Instant::now(),
        from,
        at: (at.left, at.top),
        window,
    };
    state.way.replace(Some(way));
    step(hwnd, state);
    cloak(shadow, false);
    true
}

/// Whether the window comes and is where it was when it started.
pub(super) fn coming(hwnd: HWND, state: &State) -> bool {
    let way = state.way.borrow();
    way.as_ref().is_some_and(|w| place(hwnd) == Some(w.window))
}

/// From now on the window can change below a picture of what it shows, or below
/// this one of its `page`. The picture leaves out the `card`.
pub(super) fn keep(hwnd: HWND, state: &State, page: Option<HDC>, card: Option<Shape>) {
    state.old.replace(None);
    let Some(window) = place(hwnd) else { return };
    let mut lid = None;
    with_dc(hwnd, |shown| {
        let mut shapes = state.shapes.borrow().clone();
        // The frame of a maximized window reaches past its display, to the one
        // beside it. The page does not, and only the page is in the picture.
        let (mut area, mut at) = (RECT::default(), POINT::default());
        unsafe {
            let _ = GetClientRect(hwnd, &mut area);
            let _ = ClientToScreen(hwnd, &mut at);
        }
        if shapes.is_empty() {
            shapes.push(Shape { area, diameter: 0 });
        }
        let _ = unsafe { OffsetRect(&mut area, at.x, at.y) };
        lid = Lid::new(hwnd, page.unwrap_or(shown), area, &shapes);
        if let (Some(lid), Some(card)) = (&lid, card) {
            unsafe {
                let (all, hole) = (region(&shapes), region(&[card]));
                CombineRgn(Some(all), Some(all), Some(hole), RGN_DIFF);
                let _ = DeleteObject(hole.into());
                cut(lid.0, all);
            }
        }
    });
    if let Some(lid) = lid
        && let Some(clock) = Clock::new(hwnd, STEP, LATE)
    {
        lid.show();
        let start = None;
        state.old.replace(Some(Old {
            clock,
            lid,
            start,
            window,
        }));
    }
}

pub(super) fn step(hwnd: HWND, state: &State) {
    let next = state.way.borrow().as_ref().map(|way| {
        way.clock.answer();
        let next = after(way.from, way.start.elapsed());
        next.map(|(far, solid)| ((way.at.0, way.at.1 + far), solid))
    });
    match next {
        Some(Some((at, solid))) => blend(state.hwnd.get(), Some(at), AC_SRC_ALPHA, solid),
        Some(None) => end(hwnd, state),
        None => {}
    }
    let gone = state.old.borrow_mut().as_mut().is_some_and(|old| {
        old.clock.answer();
        let start = *old.start.get_or_insert_with(Instant::now);
        let solid = faded(HEAD + start.elapsed()).filter(|_| place(hwnd) == Some(old.window));
        if let Some(solid) = solid {
            blend(old.lid.0, None, 0, solid);
        }
        solid.is_none()
    });
    if gone {
        state.old.replace(None);
    }
    if state.way.borrow().is_none() && state.old.borrow().is_none() {
        let _ = unsafe { KillTimer(Some(hwnd), LATE) };
    }
}

/// The steps did not come.
pub(super) fn late(hwnd: HWND, state: &State) {
    state.old.replace(None);
    end(hwnd, state);
    step(hwnd, state);
}

/// The window itself stands in its place now.
pub(super) fn end(hwnd: HWND, state: &State) {
    if leave(state) {
        cloak(hwnd, false);
    }
}

/// The shadow is as usual again, and the window stays covered.
pub(super) fn leave(state: &State) -> bool {
    let Some(way) = state.way.take() else {
        return false;
    };
    blend(state.hwnd.get(), Some(way.at), AC_SRC_ALPHA, 255);
    true
}

thread_local! {
    /// The shadows of panels that are gone, with their pictures.
    static GONE: RefCell<Vec<(HWND, Clock, Instant)>> = const { RefCell::new(Vec::new()) };
}

/// Right before the panel is hidden or destroyed, or gets another size.
pub(super) fn fade(hwnd: HWND, state: &State) -> Option<HWND> {
    let shadow = state.hwnd.get();
    let shown = !shadow.is_invalid() && unsafe { IsWindowVisible(shadow) }.as_bool();
    if !shown || state.way.borrow().is_some() || !moves() || hidden(hwnd, false) {
        return None;
    }
    let clock = Clock::new(shadow, STEP, LATE)?;
    // It stays below the bar that it would darken.
    let below = place(shadow).and_then(|r| bar(hwnd, r));
    state.stale.set(true);
    with_dc(hwnd, |page| {
        if state.live.get()
            && let Some(r) = place(hwnd)
        {
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            unsafe {
                let screen = GetDC(None);
                let _ = BitBlt(page, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY);
                ReleaseDC(None, screen);
            }
        }
        backed(hwnd, page, || follow(hwnd, state));
    });
    // The next time the panel gets another shadow.
    state.hwnd.set(HWND::default());
    GONE.with_borrow_mut(|gone| gone.push((shadow, clock, Instant::now())));
    let still = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    unsafe {
        let _ = SetWindowSubclass(shadow, Some(fading), SUBCLASS, 0);
        // The window that is active next comes to the front and would cover it.
        let above = below.unwrap_or(HWND_TOPMOST);
        let _ = SetWindowPos(shadow, Some(above), 0, 0, 0, 0, still);
    }
    Some(shadow)
}

/// The picture of the panel that closed last, while it is still there.
pub(super) fn last() -> Option<HWND> {
    GONE.with_borrow(|gone| gone.last().map(|g| g.0))
}

/// The panel has its new size, so its old picture can go. It lies above a
/// smaller one. Below a larger one it stays until nothing shines through, and
/// takes the clicks that the panel would get.
pub(super) fn part(old: HWND, hwnd: HWND, state: &State, larger: bool) {
    let (wait, above) = match larger {
        true => (LONG.mul_f32(SOLID), state.hwnd.get()),
        false => (Duration::ZERO, HWND_TOPMOST),
    };
    GONE.with_borrow_mut(|gone| {
        for (_, _, start) in gone.iter_mut().filter(|g| g.0 == old) {
            *start = Instant::now() + wait;
        }
    });
    let still = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    unsafe {
        if larger {
            let style = GetWindowLongW(old, GWL_EXSTYLE) & !(WS_EX_TRANSPARENT.0 as i32);
            SetWindowLongW(old, GWL_EXSTYLE, style);
        } else if let Some(r) = place(old)
            && let Some(bar) = bar(hwnd, r).and_then(place)
        {
            // Above the panel it is above the bar too, so that part is cut off.
            let all = CreateRectRgn(0, 0, r.right - r.left, r.bottom - r.top);
            let (x, y) = (bar.left - r.left, bar.top - r.top);
            let cut = CreateRectRgn(x, y, bar.right - r.left, bar.bottom - r.top);
            CombineRgn(Some(all), Some(all), Some(cut), RGN_DIFF);
            let _ = DeleteObject(cut.into());
            // Windows owns the region from now on.
            SetWindowRgn(old, Some(all), false);
        }
        let _ = SetWindowPos(old, Some(above), 0, 0, 0, 0, still);
    }
}

unsafe extern "system" fn fading(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let late = msg == WM_TIMER && w.0 == LATE;
    if msg == STEP || late {
        let solid = GONE.with_borrow(|gone| {
            let (_, clock, start) = gone.iter().find(|g| g.0 == hwnd)?;
            clock.answer();
            faded(start.elapsed()).filter(|_| !late)
        });
        match solid {
            Some(solid) => blend(hwnd, None, AC_SRC_ALPHA, solid),
            None => {
                let _ = unsafe { DestroyWindow(hwnd) };
            }
        }
        return LRESULT(0);
    }
    if msg == WM_NCDESTROY {
        GONE.with_borrow_mut(|gone| gone.retain(|g| g.0 != hwnd));
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(fading), SUBCLASS) };
    }
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

/// Another opacity and place for a picture that Windows has already.
fn blend(hwnd: HWND, at: Option<(i32, i32)>, format: u32, solid: u8) {
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        SourceConstantAlpha: solid,
        AlphaFormat: format as u8,
        ..Default::default()
    };
    let at = at.map(|(x, y)| POINT { x, y });
    let to = at.as_ref().map(std::ptr::from_ref);
    unsafe {
        let _ = UpdateLayeredWindow(
            hwnd,
            None,
            to,
            None,
            None,
            None,
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_only_comes_closer_and_an_old_page_only_fades() {
        let time = |all: Duration| (0..all.as_millis() as u64).map(Duration::from_millis);
        let steps: Vec<_> = time(LONG).map(|t| after(24, t).unwrap()).collect();
        assert_eq!(steps[0].0, 24);
        assert!(steps.is_sorted_by(|a, b| a.0 >= b.0 && a.1 <= b.1));
        assert_eq!(steps.last(), Some(&(0, 255)));
        assert_eq!(after(24, LONG), None);
        // A menu below its button comes from there.
        assert!(after(-8, Duration::ZERO).is_some_and(|(far, _)| far == -8));
        let old: Vec<_> = time(FADE).map(|t| faded(t).unwrap()).collect();
        assert!(old[0] == 255 && old.is_sorted_by(|a, b| a >= b));
        assert_eq!(faded(FADE), None);
    }
}
