//! Smooth rounded edges and shadows. A window region has no partial pixels,
//! so the window keeps only its fully covered ones. A click-through layered
//! window right below draws the outline, its soft edge and the shadow.
use super::Surface;
use new_win::start::menu::pixels;
use std::cell::{Cell, RefCell};
use windows::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    UI::{Accessibility::*, Controls::DRAWITEMSTRUCT, Shell::*, WindowsAndMessaging::*},
};
use windows::core::BOOL;

mod rise;

const SUBCLASS: usize = 0x4a10;

#[derive(Clone, Copy, PartialEq)]
pub struct Shape {
    pub area: RECT,
    pub diameter: i32,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Depth {
    /// Windows, menus and panels.
    Window,
    /// Questions, over a window of the same kind.
    Dialog,
    /// Panels inside of a window.
    Inner,
}

/// Offset, blur and opacity of a shadow, as written in the design.
type Shadow = (i32, i32, f32);

impl Depth {
    fn shadows(self) -> &'static [Shadow] {
        match self {
            Self::Window => &[(25, 75, 0.32), (4, 16, 0.14)],
            Self::Dialog => &[(25, 75, 0.5), (4, 16, 0.14)],
            Self::Inner => &[(8, 24, 0.7)],
        }
    }
}

/// Space on the left, top, right and bottom that the shadows need.
const MARGINS: [i32; 4] = [84, 60, 84, 108];

#[derive(Default)]
struct State {
    hwnd: Cell<HWND>,
    shapes: RefCell<Vec<Shape>>,
    look: Cell<Option<(Depth, COLORREF)>>,
    /// One for each value of `Under`.
    shades: Cell<[Option<Shade>; 2]>,
    /// The bitmap must be drawn again before the next show.
    stale: Cell<bool>,
    /// The next bitmap, drawn before the window changes its size.
    next: RefCell<Option<Drawn>>,
    /// The window is still covered, but its shadow has to be ready with it.
    early: Cell<bool>,
    /// What the window shows, only during `backed`.
    page: Cell<HDC>,
    /// How far the shadow goes before its window, only during `lead` and
    /// `carry`.
    ahead: Cell<(i32, i32)>,
    /// The shadow has the next picture of the window, see `carry`.
    carries: Cell<bool>,
    /// Where the window comes from when it opens next, see `rise`.
    from: Cell<Option<i32>>,
    /// It is a panel, which also goes softly.
    panel: Cell<bool>,
    /// Windows shows live pictures in it, which it does not have itself.
    live: Cell<bool>,
    /// It is still coming.
    way: RefCell<Option<rise::Way>>,
    /// The page before this one, while it fades.
    old: RefCell<Option<rise::Old>>,
}

/// The colour that darkens a window and its share out of 255.
#[derive(Clone, Copy, PartialEq)]
pub struct Shade {
    pub over: COLORREF,
    pub share: u32,
    /// The rows from here on stay as they are.
    pub to: i32,
}

/// What a window is darkened for. Both can be there at once.
#[derive(Clone, Copy)]
pub enum Under {
    /// A card or a panel inside of it.
    Card,
    /// A window of its own.
    Question,
}

/// A bitmap of the halo and the shapes it is for.
struct Drawn {
    shapes: Vec<Shape>,
    look: (Depth, COLORREF),
    shades: [Option<Shade>; 2],
    image: Surface,
    size: (i32, i32),
}

/// Cut the window to the shapes, without an outline and a shadow.
pub fn clip(hwnd: HWND, shapes: &[Shape]) {
    cut(hwnd, unsafe { region(shapes) });
}

/// Cut a control inside of a window to a round shape. It draws its own edge, so
/// it also keeps the pixels that the edge covers only partly.
pub fn round(hwnd: HWND, size: (i32, i32), diameter: i32) {
    unsafe {
        let region = touched(&[Shape::all(size, diameter)], 0.0);
        // What it leaves is painted again by those below it.
        if SetWindowRgn(hwnd, Some(region), true) == 0 {
            let _ = DeleteObject(region.into());
        }
    }
}

fn cut(hwnd: HWND, region: HRGN) {
    unsafe {
        if !region.is_invalid() && SetWindowRgn(hwnd, Some(region), false) == 0 {
            let _ = DeleteObject(region.into());
        }
    }
}

/// Before the window goes `by` this far below a lid with its new shapes: leaves
/// only what the lid hides both in the old and in the new place.
pub fn tuck(hwnd: HWND, shapes: &[Shape], by: (i32, i32)) {
    unsafe {
        let (both, moved) = (region(shapes), region(shapes));
        let _ = OffsetRgn(moved, by.0, by.1);
        CombineRgn(Some(both), Some(both), Some(moved), RGN_AND);
        let _ = DeleteObject(moved.into());
        cut(hwnd, both);
    }
}

impl Shape {
    /// The whole window.
    pub fn all((right, bottom): (i32, i32), diameter: i32) -> Self {
        let area = RECT {
            left: 0,
            top: 0,
            right,
            bottom,
        };
        Self { area, diameter }
    }
}

/// Clip the window to the shapes and draw their outline and shadow around it.
/// Without a look, as in high contrast, only the clip remains.
pub fn shape(hwnd: HWND, shapes: &[Shape], look: Option<(Depth, COLORREF)>) {
    clip(hwnd, shapes);
    let Some(state) = state(hwnd, !shapes.is_empty() && look.is_some()) else {
        return;
    };
    let same = *state.shapes.borrow() == shapes && state.look.get() == look;
    if !same {
        state.shapes.replace(shapes.to_vec());
        state.look.set(look);
        state.stale.set(true);
    }
    follow(hwnd, state);
}

/// The usual outline.
pub const EDGE: COLORREF = crate::theme::rgb(0x494949);

/// A panel above the taskbar, rounded as a whole.
pub fn popup(hwnd: HWND, size: (i32, i32), diameter: i32) {
    edged(hwnd, size, diameter, (Depth::Window, EDGE));
}

/// Draws the shadow for the next `reshape`, which then only has to show it.
pub fn prepare(hwnd: HWND, shapes: &[Shape]) {
    if let Some(state) = state(hwnd, false)
        && let Some(look) = state.look.get()
    {
        let dpi = crate::theme::dpi(hwnd);
        state
            .next
            .replace(render(shapes, look, state.shades.get(), dpi));
    }
}

/// The halo draws the soft half of the outline, so it gets as dark as the rest
/// of the window. Returns what was there before.
pub fn shade(hwnd: HWND, under: Under, shade: Option<Shade>) -> Option<Shade> {
    let state = state(hwnd, shade.is_some())?;
    let mut shades = state.shades.get();
    let before = std::mem::replace(&mut shades[under as usize], shade);
    if before != shade {
        state.shades.set(shades);
        state.stale.set(true);
        follow(hwnd, state);
    }
    before
}

/// The window is about to take these shapes together with another place. Its
/// shadow then goes there with the new picture, not first with the old one.
pub fn expect(hwnd: HWND, shapes: &[Shape]) {
    if let Some(state) = state(hwnd, false)
        && *state.shapes.borrow() != shapes
    {
        state.shapes.replace(shapes.to_vec());
        state.stale.set(true);
    }
}

/// Right before a lid covers the next place of the window: the shadow goes there
/// first, and nothing of the window sticks out. The window then goes `by` this
/// far and takes these shapes.
pub fn lead(hwnd: HWND, shapes: &[Shape], by: (i32, i32)) {
    expect(hwnd, shapes);
    let state = state(hwnd, false);
    if let Some(state) = state {
        state.ahead.set(by);
        // This takes most of the time, so it comes first.
        follow(hwnd, state);
    }
    tuck(hwnd, shapes, by);
    if let Some(state) = state {
        state.ahead.set((0, 0));
    }
}

/// Shows the window as it is going to be, `by` this far from its place and with
/// these shapes: a new shadow has its `picture`, and the window with the old one
/// leaves the screen in the same frame. It changes there until `put`. False if
/// the window has no shadow.
pub fn carry(hwnd: HWND, shapes: &[Shape], by: (i32, i32), picture: HDC) -> bool {
    let Some(state) = state(hwnd, false) else {
        return false;
    };
    let before = state.hwnd.get();
    let there = !before.is_invalid() && unsafe { IsWindowVisible(before) }.as_bool();
    // Live pictures are only in the window itself.
    if !there || state.live.get() || hidden(hwnd, false) {
        return false;
    }
    expect(hwnd, shapes);
    state.hwnd.set(HWND::default());
    state.stale.set(true);
    state.ahead.set(by);
    state.early.set(true);
    backed(hwnd, picture, || follow(hwnd, state));
    state.early.set(false);
    state.ahead.set((0, 0));
    let next = state.hwnd.get();
    let ready = !next.is_invalid() && unsafe { IsWindowVisible(next) }.as_bool();
    if ready {
        state.carries.set(true);
        unsafe {
            // A whole frame of the screen is left for the three of them.
            let _ = GdiFlush();
            let _ = DwmFlush();
        }
        cloak(before, true);
        cloak(hwnd, true);
        cloak(next, false);
    } else {
        state.hwnd.set(before);
        state.stale.set(true);
    }
    let _ = unsafe { DestroyWindow(if ready { before } else { next }) };
    ready
}

/// The window itself is in its new place and painted.
pub fn put(hwnd: HWND) {
    cloak(hwnd, false);
    if let Some(state) = state(hwnd, false) {
        state.carries.set(false);
    }
}

/// The display can take a window and its shadow one picture apart. While `work`
/// draws the shadow, it gets the `page` of the window below the window, so no
/// gap opens between them on the way.
pub fn backed(hwnd: HWND, page: HDC, work: impl FnOnce()) {
    let state = state(hwnd, false);
    if let Some(state) = state {
        state.page.set(page);
    }
    work();
    if let Some(state) = state {
        state.page.set(HDC::default());
    }
}

/// Draws the shadow again, with a page below the window or without it.
pub fn redraw(hwnd: HWND) {
    if let Some(state) = state(hwnd, false) {
        state.stale.set(true);
        follow(hwnd, state);
    }
}

/// Other shapes with the outline and the shadow that the window has.
pub fn reshape(hwnd: HWND, shapes: &[Shape]) {
    shape(hwnd, shapes, state(hwnd, false).and_then(|s| s.look.get()));
}

/// A picture over a window that changes. It lets the pointer through.
pub struct Lid(pub(crate) HWND);
impl Lid {
    /// `picture` is what the window will look like in its new `place`.
    pub fn new(owner: HWND, picture: HDC, place: RECT, shapes: &[Shape]) -> Option<Self> {
        Self::part(owner, picture, POINT::default(), place, shapes)
    }

    /// The same for a picture in which the window begins at `from`.
    pub fn part(
        owner: HWND,
        picture: HDC,
        from: POINT,
        place: RECT,
        shapes: &[Shape],
    ) -> Option<Self> {
        let (cx, cy) = (place.right - place.left, place.bottom - place.top);
        let lid = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                windows::core::w!("STATIC"),
                None,
                WS_POPUP | WS_DISABLED,
                place.left,
                place.top,
                cx,
                cy,
                Some(owner),
                None,
                None,
                None,
            )
        };
        let lid = Self(lid.ok()?);
        clip(lid.0, shapes);
        let opaque = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            ..Default::default()
        };
        let at = (place.left, place.top);
        layer(lid.0, picture, from, at, (cx, cy), opaque).then_some(lid)
    }

    pub fn show(&self) {
        let _ = unsafe { ShowWindow(self.0, SW_SHOWNOACTIVATE) };
    }
}
impl Drop for Lid {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

fn layer(
    hwnd: HWND,
    image: HDC,
    from: POINT,
    (x, y): (i32, i32),
    (cx, cy): (i32, i32),
    blend: BLENDFUNCTION,
) -> bool {
    unsafe {
        UpdateLayeredWindow(
            hwnd,
            None,
            Some(&POINT { x, y }),
            Some(&SIZE { cx, cy }),
            Some(image),
            Some(&from),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
    }
    .is_ok()
}

/// The outline and the shadow of a panel inside of a window. The panel is cut
/// with `clip`, and what lies below it draws this over itself.
pub struct Cast {
    pixels: Vec<u32>,
    size: (i32, i32),
    /// Where the corner of the panel is in the picture.
    from: (i32, i32),
}
impl Cast {
    pub fn new((w, h): (i32, i32), diameter: i32, look: (Depth, COLORREF), dpi: u32) -> Self {
        let [left, top, right, bottom] = MARGINS.map(|v| pixels(v, dpi));
        let (size, from) = ((left + w + right, top + h + bottom), (left, top));
        let mut pixels = vec![0; (size.0 * size.1) as usize];
        let shape = [Shape::all((w, h), diameter)];
        paint(&mut pixels, size, from, &shape, look.0, |_| look.1, dpi);
        Self { pixels, size, from }
    }

    /// One row of what lies below. It starts at `x`, `y` from the corner of the
    /// panel.
    pub fn over(&self, row: &mut [u32], (x, y): (i32, i32)) {
        let (x, y, w) = (x + self.from.0, y + self.from.1, self.size.0);
        if !(0..self.size.1).contains(&y) || x >= w {
            return;
        }
        let line = &self.pixels[(y * w + x.max(0)) as usize..((y + 1) * w) as usize];
        for (to, from) in row.iter_mut().skip((-x).max(0) as usize).zip(line) {
            let (top, clear) = (from.to_be_bytes(), 255 - (from >> 24));
            let below = to.to_be_bytes();
            let mix = |i: usize| u32::from(top[i]) + (u32::from(below[i]) * clear + 127) / 255;
            *to = u32::from_be_bytes(std::array::from_fn(|i| mix(i).min(255) as u8));
        }
    }
}

/// `popup` with another shadow and an outline of another colour.
pub fn edged(hwnd: HWND, size: (i32, i32), diameter: i32, look: (Depth, COLORREF)) {
    let look = (!crate::theme::Theme::high_contrast()).then_some(look);
    shape(hwnd, &[Shape::all(size, diameter)], look);
}

/// The whole window without rounding, for a maximized one.
pub fn clear(hwnd: HWND) {
    unsafe {
        SetWindowRgn(hwnd, None, false);
    }
    if let Some(state) = state(hwnd, false) {
        state.shapes.borrow_mut().clear();
        follow(hwnd, state);
    }
}

thread_local! {
    // Virtual desktops hide windows without a message to them.
    static CLOAK: Hook = Hook(unsafe {
        SetWinEventHook(
            EVENT_OBJECT_CLOAKED,
            EVENT_OBJECT_UNCLOAKED,
            None,
            Some(cloaked),
            std::process::id(),
            windows::Win32::System::Threading::GetCurrentThreadId(),
            WINEVENT_OUTOFCONTEXT,
        )
    });
}
struct Hook(HWINEVENTHOOK);
impl Drop for Hook {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWinEvent(self.0);
        }
    }
}

unsafe extern "system" fn cloaked(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object == OBJID_WINDOW.0
        && let Some(state) = state(hwnd, false)
    {
        follow(hwnd, state);
    }
}

fn state(hwnd: HWND, create: bool) -> Option<&'static State> {
    let mut data = 0;
    unsafe {
        if !GetWindowSubclass(hwnd, Some(watch), SUBCLASS, Some(&mut data)).as_bool() {
            if !create {
                return None;
            }
            data = Box::into_raw(Box::<State>::default()) as usize;
            if !SetWindowSubclass(hwnd, Some(watch), SUBCLASS, data).as_bool() {
                drop(Box::from_raw(data as *mut State));
                return None;
            }
            CLOAK.with(|_| {});
        }
        // Freed only in WM_NCDESTROY, on this same thread.
        Some(&*(data as *const State))
    }
}

unsafe extern "system" fn watch(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(watch), SUBCLASS);
            let state = Box::from_raw(data as *mut State);
            if !state.hwnd.get().is_invalid() {
                let _ = DestroyWindow(state.hwnd.get());
            }
            return DefSubclassProc(hwnd, msg, w, l);
        }
        if msg == WM_CTLCOLORBTN {
            return super::unfilled();
        }
        if msg == WM_DRAWITEM
            && l.0 != 0
            && super::whole::button(hwnd, &*(l.0 as *const DRAWITEMSTRUCT))
        {
            return LRESULT(1);
        }
        let late = msg == WM_TIMER && w.0 == rise::LATE;
        if (late || msg == rise::STEP)
            && let Some(state) = state(hwnd, false)
        {
            match late {
                true => rise::late(hwnd, state),
                false => rise::step(hwnd, state),
            }
            return LRESULT(0);
        }
        if msg == WM_WINDOWPOSCHANGING
            && l.0 != 0
            && (*(l.0 as *const WINDOWPOS)).flags.contains(SWP_HIDEWINDOW)
            && let Some(state) = state(hwnd, false).filter(|s| s.panel.get())
        {
            rise::fade(hwnd, state);
        }
        let result = DefSubclassProc(hwnd, msg, w, l);
        // The call above may have destroyed the window and its state.
        if msg == WM_WINDOWPOSCHANGED
            && let Some(state) = state(hwnd, false)
        {
            follow(hwnd, state);
        }
        result
    }
}

/// Shows a window with everything in it already painted. `show` makes it
/// visible and gives it the focus while the screen still leaves it out.
pub fn reveal(hwnd: HWND, show: impl FnOnce()) {
    cover(hwnd, true);
    show();
    uncover(hwnd);
}

/// The same for a window that takes the place of the `last` one, which leaves
/// the screen in the same frame.
pub fn reveal_instead(hwnd: HWND, last: HWND, show: impl FnOnce()) {
    cover(hwnd, true);
    show();
    uncover_with(hwnd, || cover(last, true));
}

/// A picture of the window fades when it closes, as it does after `rise`.
pub fn goes_softly(hwnd: HWND) {
    if let Some(state) = state(hwnd, true) {
        state.panel.set(true);
    }
}

/// Keeps a window off the screen without hiding it: it can take the focus and
/// paint. Its shadow leaves the screen in the same frame.
pub fn cover(hwnd: HWND, on: bool) {
    let state = state(hwnd, false);
    if let Some(state) = state {
        rise::leave(state);
    }
    cloak(hwnd, on);
    if let Some(state) = state.filter(|_| on) {
        cloak(state.hwnd.get(), true);
    }
}

/// Together with a window Windows uncovers those that it owns. One that is
/// still on its way would stand in its place in front of its own picture.
pub fn coming(hwnd: HWND) {
    if rising(hwnd) {
        cloak(hwnd, true);
    }
}

fn cloak(hwnd: HWND, on: bool) {
    let on = BOOL::from(on);
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, (&raw const on).cast(), 4);
    }
}

/// The next time that the window appears it comes from so many logical pixels
/// below its place, or above it with a negative number.
pub fn rise(hwnd: HWND, from: i32) {
    if let Some(state) = state(hwnd, true) {
        state.from.set(Some(pixels(from, crate::theme::dpi(hwnd))));
        state.panel.set(true);
    }
}

/// The panel goes together with the live pictures that Windows shows in it.
pub fn live(hwnd: HWND) {
    if let Some(state) = state(hwnd, false) {
        state.live.set(true);
    }
}

/// A window with the frame of Windows gets what `dissolve` needs.
#[allow(dead_code)] // only the installer has such a window
pub fn soften(hwnd: HWND) {
    state(hwnd, true);
}

/// Whatever the window shows next comes through a picture of what it shows now.
#[allow(dead_code)] // only the installer
pub fn dissolve(hwnd: HWND) {
    fade_from(hwnd, None, None);
}

/// The same for a card that comes over what the window shows. It is there at
/// once, and the rest of the window changes around it.
pub fn dissolve_around(hwnd: HWND, card: Shape) {
    fade_from(hwnd, None, Some(card));
}

/// Whatever the window shows next comes through this picture of its page.
pub fn dissolve_from(hwnd: HWND, page: HDC) {
    fade_from(hwnd, Some(page), None);
}

fn fade_from(hwnd: HWND, page: Option<HDC>, card: Option<Shape>) {
    if let Some(state) = state(hwnd, false)
        && crate::surface::clock::moves()
        && !away(hwnd, false)
    {
        rise::keep(hwnd, state, page, card);
    }
}

/// The new page is there. It shines through at once, also when the window has
/// more to do before its next step.
pub fn dissolved(hwnd: HWND) {
    if let Some(state) = state(hwnd, false) {
        rise::step(hwnd, state);
    }
}

/// The new page is painted, and it takes the place of the picture at once: two
/// texts would lie one over the other for a moment.
#[allow(dead_code)] // only the installer builds its pages from new controls
pub fn turned(hwnd: HWND) {
    if let Some(state) = state(hwnd, false) {
        unsafe {
            let _ = GdiFlush();
            let _ = DwmFlush();
        }
        state.old.replace(None);
    }
}

/// A window that is still coming is there at once.
pub fn settle(hwnd: HWND) {
    if let Some(state) = state(hwnd, false) {
        rise::end(hwnd, state);
    }
}

/// Paints a covered window.
pub fn draw(hwnd: HWND) {
    draw_with(hwnd, || ());
}

/// `more` is ready in the same frame.
fn draw_with(hwnd: HWND, more: impl FnOnce()) {
    unsafe {
        let all = RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW;
        let _ = RedrawWindow(Some(hwnd), None, None, all);
        more();
        // The screen takes what was painted only with its next frame.
        let _ = GdiFlush();
        let _ = DwmFlush();
    }
}

/// Paints a covered window and puts it on the screen together with its shadow.
pub fn uncover(hwnd: HWND) {
    uncover_with(hwnd, || ());
}

/// `other` puts another window on the screen in the same frame.
pub fn uncover_with(hwnd: HWND, other: impl FnOnce()) {
    let state = state(hwnd, false);
    let from = state.and_then(|s| s.from.take());
    let from = from.filter(|_| crate::surface::clock::moves());
    draw_with(hwnd, || {
        if let Some(state) = state {
            state.early.set(true);
            if from.is_some() {
                state.stale.set(true);
                with_dc(hwnd, |page| backed(hwnd, page, || follow(hwnd, state)));
            } else {
                follow(hwnd, state);
            }
            state.early.set(false);
        }
    });
    other();
    if let (Some(state), Some(from)) = (state, from)
        && rise::start(hwnd, state, from)
    {
        return;
    }
    cover(hwnd, false);
    if let Some(state) = state {
        cover(state.hwnd.get(), false);
    }
}

/// Whether the window is kept off the screen and is painted later as a whole.
pub fn covered(hwnd: HWND) -> bool {
    let mut cloak = 0u32;
    let _ = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloak).cast(), 4) };
    let carried = || state(hwnd, false).is_some_and(|s| s.carries.get());
    cloak & DWM_CLOAKED_APP != 0 && !rising(hwnd) && !carried()
}

/// Whether the window is still on its way to its place.
pub fn rising(hwnd: HWND) -> bool {
    state(hwnd, false).is_some_and(|s| s.way.borrow().is_some())
}

/// Whether the window has no shadow now.
fn hidden(hwnd: HWND, early: bool) -> bool {
    away(hwnd, early) || unsafe { IsZoomed(hwnd) }.as_bool()
}

fn away(hwnd: HWND, early: bool) -> bool {
    let mut cloak = 0u32;
    unsafe {
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloak).cast(), 4);
        cloak != 0 && !early
            // A window that holds its page back only counts as hidden.
            || !new_win::native::tasks::shown(hwnd)
            || IsIconic(hwnd).as_bool()
    }
}

fn topmost(hwnd: HWND) -> bool {
    unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
}

/// Puts the shadow right under its window again. Windows lifts the owner of a
/// menu over it when a submenu opens.
pub fn lift(hwnd: HWND) {
    if let Some(state) = state(hwnd, false) {
        follow(hwnd, state);
    }
}

/// The bar below this window that its shadow would darken. The shadow goes
/// under it.
fn bar(owner: HWND, shadow: RECT) -> Option<HWND> {
    let class = new_win::native::tasks::Surface::Bar.class();
    let mut next = owner;
    loop {
        next = unsafe { GetWindow(next, GW_HWNDNEXT) }.ok()?;
        if !topmost(next) {
            return None;
        }
        let (mut name, mut r) = ([0; 64], RECT::default());
        unsafe {
            let len = GetClassNameW(next, &mut name) as usize;
            // A bar that is hidden can stand below anything.
            if name[..len] == *class.as_wide()
                && IsWindowVisible(next).as_bool()
                && GetWindowRect(next, &mut r).is_ok()
                && IntersectRect(&mut RECT::default(), &r, &shadow).as_bool()
            {
                return Some(next);
            }
        }
    }
}

/// The window with everything in it, unlike the picture that a painter gets.
fn with_dc(hwnd: HWND, work: impl FnOnce(HDC)) {
    unsafe {
        let dc = GetDCEx(Some(hwnd), None, DCX_CACHE);
        work(dc);
        ReleaseDC(Some(hwnd), dc);
    }
}

fn follow(owner: HWND, state: &State) {
    if state.carries.get() {
        return;
    }
    let coming = rise::coming(owner, state)
        && !state.stale.get()
        && !hidden(owner, true)
        && state.look.get().is_some();
    if !coming {
        rise::end(owner, state);
    }
    let mut hwnd = state.hwnd.get();
    let look = state
        .look
        .get()
        .filter(|_| !state.shapes.borrow().is_empty());
    let (Some(look), false) = (look, hidden(owner, state.early.get() || coming)) else {
        if !hwnd.is_invalid() {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        return;
    };
    unsafe {
        if hwnd.is_invalid() {
            let Ok(created) = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                windows::core::w!("STATIC"),
                None,
                WS_POPUP | WS_DISABLED,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            ) else {
                return;
            };
            hwnd = created;
            state.hwnd.set(hwnd);
            state.stale.set(true);
        }
        let mut r = RECT::default();
        if GetWindowRect(owner, &mut r).is_err() {
            return;
        }
        let (dx, dy) = state.ahead.get();
        let _ = OffsetRect(&mut r, dx, dy);
        let dpi = crate::theme::dpi(owner);
        let [left, top, ..] = MARGINS.map(|v| pixels(v, dpi));
        let at = POINT {
            x: r.left - left,
            y: r.top - top,
        };
        if state.stale.get() {
            let shapes = state.shapes.borrow();
            let ready = state.next.take();
            let shades = state.shades.get();
            let ready =
                ready.filter(|d| d.shapes == *shapes && d.look == look && d.shades == shades);
            let mut drawn = ready.or_else(|| render(&shapes, look, shades, dpi));
            let page = state.page.get();
            if let Some(drawn) = drawn.as_mut().filter(|_| !page.is_invalid()) {
                drawn.back(page, (left, top));
            }
            if !drawn.is_some_and(|d| d.show(hwnd, at)) {
                let _ = ShowWindow(hwnd, SW_HIDE);
                return;
            }
            state.stale.set(false);
        }
        let flags = SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOOWNERZORDER;
        if topmost(owner) != topmost(hwnd) {
            let layer = if topmost(owner) {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            let _ = SetWindowPos(hwnd, Some(layer), 0, 0, 0, 0, flags | SWP_NOMOVE);
        }
        if state.early.get() {
            cover(hwnd, true);
        }
        let mut flags = flags | SWP_SHOWWINDOW;
        if coming {
            flags |= SWP_NOMOVE;
        }
        let [.., right, bottom] = MARGINS.map(|v| pixels(v, dpi));
        // The window can still have the size before this one.
        let shapes = state.shapes.borrow();
        let end = |side: fn(&RECT) -> i32| shapes.iter().map(|s| side(&s.area)).max();
        let shadow = RECT {
            left: at.x,
            top: at.y,
            right: r.left + end(|a| a.right).unwrap_or_default() + right,
            bottom: r.top + end(|a| a.bottom).unwrap_or_default() + bottom,
        };
        let above = bar(owner, shadow).unwrap_or(owner);
        let _ = SetWindowPos(hwnd, Some(above), at.x, at.y, 0, 0, flags);
    }
}

/// Part of a pixel that a rounded rectangle covers.
fn coverage(s: &Shape, x: i32, y: i32) -> f32 {
    let r = &s.area;
    if x < r.left || y < r.top || x >= r.right || y >= r.bottom {
        return 0.0;
    }
    let radius = s.diameter as f32 / 2.0;
    let depth = |near: i32, far: i32| radius - (near.min(far) as f32 + 0.5);
    let dx = depth(x - r.left, r.right - 1 - x);
    let dy = depth(y - r.top, r.bottom - 1 - y);
    if dx <= 0.0 || dy <= 0.0 {
        return 1.0;
    }
    (radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0)
}

/// No part of a pixel is left out.
const WHOLE: f32 = 1.0 - f32::EPSILON;

/// The columns at both ends of a row that are not covered by more than `least`
/// are symmetrical.
fn indent(s: &Shape, y: i32, least: f32) -> i32 {
    let half = (s.area.right - s.area.left) / 2;
    (0..half)
        .find(|n| coverage(s, s.area.left + n, y) > least)
        .unwrap_or(half)
}

/// Fully covered pixels. The halo draws the others.
unsafe fn region(shapes: &[Shape]) -> HRGN {
    unsafe { touched(shapes, WHOLE) }
}

unsafe fn touched(shapes: &[Shape], least: f32) -> HRGN {
    unsafe {
        let all = CreateRectRgn(0, 0, 0, 0);
        for s in shapes {
            let r = s.area;
            let curve = (s.diameter / 2 + 1).min((r.bottom - r.top) / 2).max(0);
            let add = |top: i32, bottom: i32, indent: i32| {
                let row = CreateRectRgn(r.left + indent, top, r.right - indent, bottom);
                CombineRgn(Some(all), Some(all), Some(row), RGN_OR);
                let _ = DeleteObject(row.into());
            };
            add(r.top + curve, r.bottom - curve, 0);
            for n in 0..curve {
                let indent = indent(s, r.top + n, least);
                add(r.top + n, r.top + n + 1, indent);
                add(r.bottom - n - 1, r.bottom - n, indent);
            }
        }
        all
    }
}

/// Share of a blurred edge on one axis, from 0 far outside to 1 inside.
fn blurred(at: f32, from: f32, to: f32, sigma: f32) -> f32 {
    let step = |x: f32| 1.0 / (1.0 + (-1.5976 * x - 0.07056 * x * x * x).exp());
    step((at - from) / sigma) - step((at - to) / sigma)
}

/// A blurred rectangle is a product of two curves, one for each axis.
type Curves = Vec<(Vec<f32>, Vec<f32>)>;

fn curves(
    (w, h): (i32, i32),
    (left, top): (i32, i32),
    shapes: &[Shape],
    depth: Depth,
    dpi: u32,
) -> Curves {
    let scale = dpi as f32 / 96.0;
    let mut curves = Vec::new();
    for s in shapes {
        for &(offset, blur, alpha) in depth.shadows() {
            let sigma = blur as f32 / 2.0 * scale;
            let offset = offset as f32 * scale;
            let axis = |n: i32, start: i32, from: i32, to: i32, move_by: f32| -> Vec<f32> {
                let (from, to) = (from as f32 + move_by, to as f32 + move_by);
                (0..n)
                    .map(|i| blurred((i - start) as f32 + 0.5, from, to, sigma))
                    .collect()
            };
            let across = axis(w, left, s.area.left, s.area.right, 0.0);
            let mut down = axis(h, top, s.area.top, s.area.bottom, offset);
            down.iter_mut().for_each(|v| *v *= alpha);
            curves.push((across, down));
        }
    }
    curves
}

/// The noise of a pixel is the same this far away in both directions.
const AGAIN: usize = 8;

/// One pixel of the outline and the shadow.
fn dot(curves: &Curves, line: COLORREF, cover: f32, x: usize, y: usize) -> u32 {
    let mut clear = 1.0;
    for (across, down) in curves {
        clear *= 1.0 - across[x] * down[y];
    }
    let shadow = (1.0 - clear) * (1.0 - cover);
    // Ordered noise hides the steps of a long dark gradient.
    let noise = ((x * 5 + y * 3) % AGAIN) as f32 / AGAIN as f32;
    let alpha = ((cover + shadow) * 255.0 + noise) as u32;
    let mix = |shift: u32| {
        let line = (line.0 >> shift & 255) as f32;
        ((line * cover + 3.0 * shadow + 0.5) as u32).min(alpha)
    };
    alpha.min(255) << 24 | mix(0) << 16 | mix(8) << 8 | mix(16)
}

fn paint(
    pixels_out: &mut [u32],
    (w, h): (i32, i32),
    (left, top): (i32, i32),
    shapes: &[Shape],
    depth: Depth,
    line: impl Fn(i32) -> COLORREF,
    dpi: u32,
) {
    let curves = curves((w, h), (left, top), shapes, depth, dpi);
    // Far from the corners a curve is level, so the pixels there repeat.
    type Curves = (Vec<f32>, Vec<f32>);
    let level = |of: fn(&Curves) -> &Vec<f32>, n: i32| -> Vec<bool> {
        let same = |n| curves.iter().all(|c| of(c)[n] == of(c)[n - AGAIN]);
        (0..n as usize).map(|n| n >= AGAIN && same(n)).collect()
    };
    let (columns, rows) = (level(|c| &c.0, w), level(|c| &c.1, h));
    let bare = |x: i32, y: i32| shapes.iter().all(|s| coverage(s, x, y) == 0.0);
    for y in 0..h {
        let (above, below) = pixels_out.split_at_mut((y * w) as usize);
        let higher = rows[y as usize].then(|| &above[above.len() - AGAIN * w as usize..]);
        let row = &mut below[..w as usize];
        let line = line(y - top);
        // Pixels without the outline up to this one.
        let mut run = 0;
        let mut x = 0;
        while x < w {
            let (px, py) = (x - left, y - top);
            let mut cover = 0.0f32;
            let mut skip = None;
            for s in shapes {
                let c = coverage(s, px, py);
                if c >= 1.0 {
                    // The window itself covers the rest of this row.
                    skip = Some((s.area.right - indent(s, py, WHOLE)).max(px + 1) + left);
                    break;
                }
                cover = cover.max(c);
            }
            if let Some(next) = skip {
                (x, run) = (next, 0);
                continue;
            }
            let n = x as usize;
            row[n] = if cover > 0.0 {
                run = 0;
                dot(&curves, line, cover, n, y as usize)
            } else {
                run += 1;
                match higher {
                    _ if run > AGAIN && columns[n] => row[n - AGAIN],
                    Some(higher) if bare(px, py - AGAIN as i32) => higher[n],
                    _ => dot(&curves, line, 0.0, n, y as usize),
                }
            };
            x += 1;
        }
    }
}

/// The shadow of a card inside a window of this size, without the card.
pub fn shadow(size: (i32, i32), card: Shape, dpi: u32) -> Option<Surface> {
    let mut image = Surface::new(size.0, size.1)?;
    let area = image.pixels_mut();
    let line = |_| COLORREF(0);
    paint(area, size, (0, 0), &[card], Depth::Window, line, dpi);
    Some(image)
}

fn render(
    shapes: &[Shape],
    look: (Depth, COLORREF),
    shades: [Option<Shade>; 2],
    dpi: u32,
) -> Option<Drawn> {
    let (depth, line) = look;
    let line = |y: i32| {
        let here = shades.iter().flatten().filter(|s| y < s.to);
        here.fold(line, |line, s| crate::ink::blend(line, s.over, s.share))
    };
    let [left, top, right, bottom] = MARGINS.map(|v| pixels(v, dpi));
    let end = |f: fn(&RECT) -> i32| shapes.iter().map(|s| f(&s.area)).max().unwrap_or(0);
    let size = (
        left + end(|r| r.right) + right,
        top + end(|r| r.bottom) + bottom,
    );
    // It holds exactly these pixels and starts cleared.
    let mut image = Surface::new(size.0, size.1)?;
    let area = image.pixels_mut();
    paint(area, size, (left, top), shapes, depth, line, dpi);
    Some(Drawn {
        shapes: shapes.to_vec(),
        look,
        shades,
        image,
        size,
    })
}

impl Drawn {
    /// The page of the window goes where the window itself will cover it.
    fn back(&mut self, page: HDC, (left, top): (i32, i32)) {
        let (w, h) = (self.size.0 - left, self.size.1 - top);
        unsafe {
            let inside = region(&self.shapes);
            let _ = OffsetRgn(inside, left, top);
            SelectClipRgn(self.image.dc, Some(inside));
            let _ = DeleteObject(inside.into());
            let _ = BitBlt(self.image.dc, left, top, w, h, Some(page), 0, 0, SRCCOPY);
            SelectClipRgn(self.image.dc, None);
            let _ = GdiFlush();
        }
        // GDI does not know that the page is opaque.
        let width = self.size.0 as usize;
        let pixels = self.image.pixels_mut();
        for s in &self.shapes {
            for y in s.area.top..s.area.bottom {
                let indent = indent(s, y, WHOLE);
                let row = (y + top) as usize * width;
                let [from, to] = [s.area.left + indent, s.area.right - indent]
                    .map(|x| row + (x + left) as usize);
                pixels[from..to].iter_mut().for_each(|p| *p |= 0xff000000);
            }
        }
    }

    fn show(&self, hwnd: HWND, at: POINT) -> bool {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        layer(
            hwnd,
            self.image.dc,
            POINT::default(),
            (at.x, at.y),
            self.size,
            blend,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;

    thread_local! {
        /// Whether the screen left the window out when its button was drawn.
        static DRAWN: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
    }

    fn covered(hwnd: HWND) -> bool {
        let mut cloak = 0u32;
        unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloak).cast(), 4) }.unwrap();
        cloak != 0
    }

    unsafe extern "system" fn owner(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg == WM_DRAWITEM {
            DRAWN.with_borrow_mut(|d| d.push(covered(hwnd)));
        }
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }

    #[test]
    fn a_page_below_its_window_ends_where_the_window_does() {
        let shape = [Shape::all((300, 200), 38)];
        let draw = || render(&shape, (Depth::Window, EDGE), [None; 2], 96).unwrap();
        let (mut plain, mut backed) = (draw(), draw());
        let mut page = Surface::new(300, 200).unwrap();
        page.pixels_mut().fill(0x123456);
        let from = (MARGINS[0], MARGINS[1]);
        backed.back(page.dc, from);
        let window = unsafe { region(&shape) };
        let width = plain.size.0;
        let both = plain
            .image
            .pixels_mut()
            .iter()
            .zip(backed.image.pixels_mut());
        for (n, (&plain, backed)) in (0..).zip(both) {
            let (x, y) = (n % width - from.0, n / width - from.1);
            let inside = unsafe { PtInRegion(window, x, y) }.as_bool();
            let wanted = if inside { 0xff123456 } else { plain };
            assert_eq!(*backed, wanted, "{x}, {y}");
        }
        let _ = unsafe { DeleteObject(window.into()) };
    }

    #[test]
    fn a_window_appears_only_with_its_button_and_shadow_ready() {
        let work = || unsafe {
            let class = w!("new_win.RevealTest");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(owner),
                lpszClassName: class,
                ..Default::default()
            });
            let make = |class, style, parent| {
                let ex = WINDOW_EX_STYLE::default();
                CreateWindowExW(
                    ex, class, None, style, 0, 0, 90, 60, parent, None, None, None,
                )
            };
            let hwnd = make(class, WS_POPUP | WS_CLIPCHILDREN, None).unwrap();
            let button = WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_OWNERDRAW as u32);
            make(w!("BUTTON"), button, Some(hwnd)).unwrap();
            popup(hwnd, (90, 60), 16);
            reveal(hwnd, || {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            });
            let brush = SendMessageW(hwnd, WM_CTLCOLORBTN, None, None);
            assert_eq!(brush, crate::surface::unfilled());
            assert!(!covered(hwnd));
            let shadow = state(hwnd, false).unwrap().hwnd.get();
            assert!(IsWindowVisible(shadow).as_bool() && !covered(shadow));
            // The next page is laid out while the old one stays on the screen.
            new_win::native::tasks::hold(hwnd, true);
            SendMessageW(hwnd, WM_SETREDRAW, Some(WPARAM(0)), None);
            popup(hwnd, (90, 60), 24);
            assert!(IsWindowVisible(shadow).as_bool(), "the shadow is gone");
            new_win::native::tasks::hold(hwnd, false);
            let _ = DestroyWindow(hwnd);
            assert_eq!(DRAWN.take(), [true]);
        };
        let run = move || crate::message::tests::unseen(work);
        std::thread::spawn(run).join().unwrap();
    }

    #[test]
    fn a_window_under_its_lid_shows_only_what_the_lid_hides() {
        let ex = WINDOW_EX_STYLE::default();
        let class = w!("STATIC");
        let hwnd = unsafe {
            CreateWindowExW(
                ex, class, None, WS_POPUP, 0, 73, 640, 424, None, None, None, None,
            )
        }
        .unwrap();
        let shape = |[left, top, right, bottom]: [i32; 4]| Shape {
            area: RECT {
                left,
                top,
                right,
                bottom,
            },
            diameter: 40,
        };
        // A panel opens above the window, which grows by 73 at the top.
        let shapes = [shape([0, 73, 640, 497]), shape([200, 0, 440, 143])];
        tuck(hwnd, &shapes, (0, -73));
        unsafe {
            let (mine, lid) = (CreateRectRgn(0, 0, 0, 0), region(&shapes));
            GetWindowRgn(hwnd, mine);
            for (x, y) in (0..640)
                .step_by(3)
                .flat_map(|x| (0..497).map(move |y| (x, y)))
            {
                if PtInRegion(mine, x, y).as_bool() {
                    assert!(PtInRegion(lid, x, y).as_bool(), "new place {x},{y}");
                    assert!(PtInRegion(lid, x, y + 73).as_bool(), "old place {x},{y}");
                }
            }
            assert!(PtInRegion(mine, 320, 300).as_bool());
            let _ = (DeleteObject(mine.into()), DeleteObject(lid.into()));
            let _ = DestroyWindow(hwnd);
        }
    }

    #[test]
    fn the_repeated_parts_of_a_shadow_are_the_same_as_computed_ones() {
        let shape = |[left, top, right, bottom]: [i32; 4], diameter| Shape {
            area: RECT {
                left,
                top,
                right,
                bottom,
            },
            diameter,
        };
        let line = COLORREF(0x544644);
        for (shapes, depth, dpi) in [
            (vec![shape([0, 0, 1200, 800], 38)], Depth::Window, 96),
            (vec![shape([0, 0, 1100, 900], 57)], Depth::Dialog, 144),
            (vec![shape([0, 0, 90, 60], 16)], Depth::Window, 96),
            (vec![shape([0, 0, 40, 420], 38)], Depth::Inner, 96),
            (
                vec![shape([0, 73, 900, 700], 38), shape([200, 0, 640, 143], 20)],
                Depth::Window,
                96,
            ),
        ] {
            let drawn = render(&shapes, (depth, line), [None; 2], dpi).unwrap();
            let [left, top, ..] = MARGINS.map(|v| pixels(v, dpi));
            let curves = curves(drawn.size, (left, top), &shapes, depth, dpi);
            let (area, ..) = drawn.image.pixels();
            for (n, &pixel) in area.iter().enumerate() {
                let (x, y) = (n % drawn.size.0 as usize, n / drawn.size.0 as usize);
                let part = |s| coverage(s, x as i32 - left, y as i32 - top);
                let cover = shapes.iter().map(part).fold(0.0, f32::max);
                // The window hides what is below it.
                if cover < 1.0 {
                    let wanted = dot(&curves, line, cover, x, y);
                    assert_eq!(pixel, wanted, "{x},{y} at {dpi}");
                }
            }
        }
    }

    #[test]
    fn the_corners_get_as_dark_as_the_window() {
        let shape = [Shape::all((300, 200), 38)];
        let shade = |to| Shade {
            over: COLORREF(0),
            share: 128,
            to,
        };
        let line = COLORREF(0xffffff);
        let draw = |shades| render(&shape, (Depth::Window, line), shades, 96).unwrap();
        let [left, top, ..] = MARGINS;
        // The brightest pixel of a corner, which only the outline can be.
        let corner = |drawn: &Drawn, y: i32| {
            let spots = (0..19).flat_map(|x| (y..y + 19).map(move |y| (left + x, top + y)));
            spots.map(|(x, y)| drawn.image.sample(x, y) & 255).max()
        };
        let plain = draw([None; 2]);
        let (upper, lower) = (corner(&plain, 0), corner(&plain, 181));
        assert!(upper > Some(200) && lower > Some(200));
        let half = draw([Some(shade(100)), None]);
        assert!((90..=130).contains(&corner(&half, 0).unwrap()));
        assert_eq!(corner(&half, 181), lower);
        let both = draw([Some(shade(100)), Some(shade(i32::MAX))]);
        assert!(corner(&both, 0).unwrap() < 70);
        assert!((90..=130).contains(&corner(&both, 181).unwrap()));
    }

    #[test]
    fn a_cast_shadow_leaves_the_panel_and_what_is_far_away_alone() {
        let (w, h) = (200, 120);
        let cast = Cast::new((w, h), 32, (Depth::Inner, COLORREF(0x544847)), 96);
        let at = |x: i32, y: i32| {
            let mut row = [0xff202020; 1];
            cast.over(&mut row, (x, y));
            row[0]
        };
        // Below the panel, on its corner, right beside it, and far from it.
        assert_eq!(at(w / 2, h / 2), 0xff202020);
        assert_ne!(at(4, 4), 0xff202020);
        assert!(at(w / 2, h) & 255 < 0x1a && at(-1, h / 2) & 255 < 0x1a);
        assert_eq!(at(-90, h / 2), 0xff202020);
        assert_eq!(at(w / 2, h + 200), 0xff202020);
        // A row that starts far to the left is the same as its single pixels.
        let mut row = [0xff202020; 500];
        cast.over(&mut row, (-150, 40));
        assert!((0..500).all(|n| row[n as usize] == at(n - 150, 40)));
    }

    #[test]
    fn the_region_and_the_halo_meet_without_a_gap_or_an_overlap() {
        for diameter in [24, 38, 57] {
            let shape = Shape {
                area: RECT {
                    left: 0,
                    top: 0,
                    right: 200,
                    bottom: 120,
                },
                diameter,
            };
            let (w, h, left, top) = (360, 280, 80, 60);
            let mut pixels = vec![0; (w * h) as usize];
            let look = (Depth::Window, COLORREF(0x5b4e4d));
            paint(
                &mut pixels,
                (w, h),
                (left, top),
                &[shape],
                look.0,
                |_| look.1,
                96,
            );
            let region = unsafe { region(&[shape]) };
            for y in 0..h {
                for x in 0..w {
                    let inside = unsafe { PtInRegion(region, x - left, y - top) }.as_bool();
                    let value = pixels[(y * w + x) as usize];
                    if inside {
                        assert_eq!(value, 0, "{diameter}: {x} {y}");
                    } else if (0..200).contains(&(x - left)) && (0..120).contains(&(y - top)) {
                        assert_ne!(value >> 24, 0, "{diameter}: {x} {y}");
                    }
                    let alpha = value >> 24;
                    assert!([0, 8, 16].iter().all(|s| (value >> s) & 255 <= alpha));
                }
            }
            unsafe {
                let _ = DeleteObject(region.into());
            }
        }
    }
}
