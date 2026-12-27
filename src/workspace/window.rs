//! Native event pump. WndProc never borrows a controller across a call into Windows.
mod language;
mod menu;
mod placement;
use super::{
    chrome,
    controls::{self, Button, Rows, send},
    manager,
};
use crate::ink::Stage;
use crate::message::{self, Mark, Message};
use crate::surface::{
    glass,
    halo::{self, Lid, Shape},
    live,
};
use language::{Caption, Captions, Preferences};
pub use menu::Menu;
use new_win::{
    native::{
        displays, shell,
        tasks::{self, Surface},
        tray::{hear_explorer, strip},
    },
    start::{
        menu::pixels,
        settings::{Language, Store},
    },
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    ffi::OsString,
    io,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IDataObject},
            LibraryLoader::{GetModuleHandleW, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
            Ole::{DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE},
            SystemInformation::GetLocalTime,
            SystemServices::*,
        },
        UI::{
            Accessibility::{
                CLSID_AccPropServices, HelpText_Property_GUID, IAccPropServices,
                PROPID_ACC_DESCRIPTION, PROPID_ACC_NAME, PROPID_ACC_ROLE, ROLE_SYSTEM_STATICTEXT,
            },
            Controls::*,
            Input::KeyboardAndMouse::*,
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, Error, HSTRING, Owned, PCWSTR, Result, w},
};

pub const WAKE: u32 = WM_APP + 12;
pub const PROCESSES: u32 = WM_APP + 13;
const EDGE_CHANGED: u32 = WM_APP + 14;
pub(super) const GLASS_CHANGED: u32 = WM_APP + 15;
const BACK_TIMER: usize = 0x6c1d;
/// The timer that asks Explorer again for the strip of the bar.
const EDGE_AGAIN: usize = 90;
thread_local! {
    static EVENTS:RefCell<Vec<Event>>=const {RefCell::new(Vec::new())};
    // Registered messages: a window changed, and the Windows shell restarted.
    static SHELL:Cell<(u32, u32)>=const {Cell::new((0, 0))};
    // The control that had the keyboard when the window became inactive.
    static FOCUS:Cell<isize>=const {Cell::new(0)};
    // The state and the size, as in WM_SIZE, that the last layout is for.
    static LAID:Cell<Option<(usize, isize)>>=const {Cell::new(None)};
    // The size that the frame gets next, while its page is made for it.
    static AHEAD:Cell<Option<(i32, i32)>>=const {Cell::new(None)};
    // Where a page is printed, as soon as its ground is there.
    static GROUND:Cell<HDC>=const {Cell::new(HDC(std::ptr::null_mut()))};
    // The controls that `over` draws, with the size of their round corners.
    static OVER:RefCell<BTreeMap<isize, i32>>=const {RefCell::new(BTreeMap::new())};
    static NEXT:RefCell<Option<Picture>>=const {RefCell::new(None)};
    /// The page can have changed since `NEXT` was drawn.
    static LATE:Cell<bool>=const {Cell::new(false)};
    /// The memory of the page before, while a border is dragged.
    static SPARE:RefCell<Option<Rc<Stage>>>=const {RefCell::new(None)};
    // The same page over the window until the window has it.
    static LID:RefCell<Option<Lid>>=const {RefCell::new(None)};
    // The window was minimized, and Windows still shows how it looked then.
    static BACK:Cell<bool>=const {Cell::new(false)};
    // The window covers the whole display or is about to.
    static FULL:Cell<bool>=const {Cell::new(false)};
    static SURFACE:Cell<Surface>=const {Cell::new(Surface::Bar)};
    // The last input came from the mouse, so focus marks are hidden.
    static MOUSE:Cell<bool>=const {Cell::new(false)};
    // Handles waiting events while Windows runs a loop of its own.
    static DRAGGING:Cell<Option<std::ptr::NonNull<dyn FnMut()>>>=const {Cell::new(None)};
}

pub enum Event {
    CaptureLost,
    Close,
    /// Windows is about to end this process without closing its windows.
    SessionEnds,
    Layout,
    Theme,
    EdgeChanged,
    ShellRestarted,
    WindowsChanged,
    /// A window flashes its button on the bar.
    Attention(HWND),
    /// Start opens and the bar comes with it.
    WithStart,
    /// A person starts something while these windows are on the screen.
    Starting(Vec<HWND>),
    Displays,
    Reveal,
    /// Start asks for a timer of so many seconds.
    CountDown(u32, String),
    /// There is something else in the clipboard.
    Copied,
    Navigation,
    Preferences,
    /// The desktop behind the window has another picture.
    Glass,
    LocationsChanged,
    PinsChanged,
    RemindersChanged,
    /// A letter for a panel of the bar without a field.
    Typed(u16),
    Dismiss(HWND),
    Scroll(HWND, i16),
    Button(u16),
    /// A button on the side of the mouse or a key of the keyboard goes back,
    /// or forward if false. The mouse is at this point of the screen.
    Travel(bool, Option<POINT>),
    Change(u16),
    Blur(u16),
    /// The keyboard has come to a field with text.
    Typing(u16),
    Focus(u16),
    Selection(u16),
    GalleryViewport,
    /// A folder in the address was clicked.
    Crumb(PathBuf),
    /// The arrow before this folder in the address was clicked, or the mark of
    /// the folders that did not fit. It is at this place of the screen.
    Beside(Option<PathBuf>, RECT),
    /// A link in a text was clicked.
    Link(u16, String),
    Column(u16, usize),
    /// The header of the first column was dragged to the place of the second.
    ColumnMoved(u16, usize, usize),
    /// The right edge of a column was dragged to this place of the header.
    ColumnEdge(u16, usize, i32),
    ColumnsSet,
    /// The right edge of a column was clicked twice.
    ColumnFit(u16, usize),
    BeginDrag(u16, usize),
    /// Starts a drag, which lasts until the user lets go.
    Drag(IDataObject),
    /// Dragged files stay over a folder or a tab.
    Dwell(Box<super::files::Over>),
    Dropped(Box<super::files::Dropped>),
    Open(u16, usize),
    Context(u16, Option<POINT>),
    Timer(usize),
    PauseTransfers(bool),
    ShowTransfers,
    /// Task Manager sends the user back to the file with this key.
    Returned(isize),
    Ready,
    TabInvite(usize, u32),
    Processes,
    Inspect(Option<manager::Request>),
}

#[derive(Clone, Copy, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Modifiers {
    fn current() -> Self {
        Self {
            ctrl: held(VK_CONTROL),
            alt: held(VK_MENU),
            shift: held(VK_SHIFT),
        }
    }

    pub fn plain(self) -> bool {
        !self.ctrl && !self.alt && !self.shift
    }
}

pub trait Screen {
    fn event(&mut self, win: &Window, e: Event) -> Result<()>;
    fn filter_pointer(&mut self, _win: &Window, _id: u16, _message: &MSG) -> bool {
        false
    }
    fn key_with_modifiers(
        &mut self,
        _win: &Window,
        _key: VIRTUAL_KEY,
        _id: u16,
        _mods: Modifiers,
    ) -> bool {
        false
    }
    // A synthetic plain key has no input queue. Native input tests enter
    // through Window::keyboard with the test thread's keyboard state.
    #[cfg(test)]
    fn key(&mut self, win: &Window, key: VIRTUAL_KEY, id: u16) -> bool {
        self.key_with_modifiers(win, key, id, Modifiers::default())
    }
    fn pointer(&mut self, _win: &Window, _id: u16, _msg: u32) {}
    /// A button that is pressed many times in a row. The second of two quick
    /// presses on any other one is left out: after "Close" or "Delete" it
    /// would meet the next item.
    fn repeats(&self, _id: u16) -> bool {
        false
    }
    /// False keeps the program running without its window.
    fn close(&mut self, _win: &Window) -> bool {
        true
    }
}

pub fn emit(e: Event) {
    EVENTS.with_borrow_mut(|q| {
        // Notifications carry no row. The controller reads the final control
        // state after dispatch, once even if focus and selection both changed.
        if !matches!((&e, q.last()), (Event::Selection(a), Some(Event::Selection(b))) if a == b)
            && !matches!(
                (&e, q.last()),
                (Event::GalleryViewport, Some(Event::GalleryViewport))
            )
        {
            q.push(e);
        }
    });
}
/// Windows runs a loop of its own while files are dragged, so a folder that
/// opens on the way would wait for its end. The drop target calls this often.
/// The same goes for a window that is moved or gets another size.
pub fn while_dragging() {
    // Taking the call out keeps a loop inside of it from entering again.
    if let Some(mut work) = DRAGGING.take() {
        unsafe { work.as_mut()() };
        DRAGGING.set(Some(work));
    }
}

fn drag_with(work: &mut dyn FnMut(), drag: impl FnOnce()) {
    let work = std::ptr::NonNull::from(work);
    // The pointer is dropped below, before the borrow ends.
    DRAGGING.set(Some(unsafe {
        std::mem::transmute::<std::ptr::NonNull<dyn FnMut() + '_>, std::ptr::NonNull<dyn FnMut()>>(
            work,
        )
    }));
    drag();
    DRAGGING.set(None);
}

/// The inside of the window, or what it is about to become.
pub(super) fn client(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    match AHEAD.get() {
        Some((w, h)) => (r.right, r.bottom) = (w, h),
        None => {
            let _ = unsafe { GetClientRect(hwnd, &mut r) };
        }
    }
    r
}

/// Where the inside begins on the screen.
pub(super) fn corner(hwnd: HWND) -> (i32, i32) {
    let mut at = POINT::default();
    let _ = unsafe { ClientToScreen(hwnd, &mut at) };
    (at.x, at.y)
}

/// What the display shows while the next page is made.
struct Display {
    size: (i32, i32),
    base: chrome::Base,
    /// The visible controls, the highest first.
    controls: Vec<(HWND, RECT, Option<controls::Seen>)>,
    /// What waited to be painted.
    waits: Vec<RECT>,
}

/// All of these rectangles together.
fn region(parts: &[RECT]) -> Owned<HRGN> {
    unsafe {
        let all = Owned::new(CreateRectRgn(0, 0, 0, 0));
        for part in parts {
            let part = Owned::new(CreateRectRgnIndirect(part));
            CombineRgn(Some(*all), Some(*all), Some(*part), RGN_OR);
        }
        all
    }
}

/// What happens to a card with the next page.
#[derive(Clone, Copy)]
enum Card {
    Comes(RECT),
    Goes,
}

/// A page that is drawn aside.
struct Picture {
    stage: Rc<Stage>,
    size: (i32, i32),
}

impl Picture {
    /// None without memory for it.
    fn new(size: (i32, i32)) -> Option<Self> {
        let spare = SPARE.take().filter(|stage| stage.fits(size));
        let stage = spare.or_else(|| crate::ink::stage(size))?;
        Some(Self { stage, size })
    }

    fn dc(&self) -> HDC {
        self.stage.dc()
    }

    /// Only the `part` of it that was drawn, if there is one.
    fn show(&self, hwnd: HWND, part: Option<HRGN>) -> bool {
        unsafe {
            let caret = HideCaret(None).is_ok();
            // Not clipped by the controls. One from before the drawing
            // can be out of date by now and would take the picture in vain.
            let target = GetDCEx(Some(hwnd), None, DCX_CACHE);
            SelectClipRgn(target, part);
            let (w, h) = self.size;
            let shown = BitBlt(target, 0, 0, w, h, Some(self.dc()), 0, 0, SRCCOPY).is_ok();
            ReleaseDC(Some(hwnd), target);
            if caret {
                let _ = ShowCaret(None);
            }
            chrome::shade(hwnd);
            shown
        }
    }

    /// The window takes the outline for this page.
    fn outline(&self, hwnd: HWND) {
        let page = if chrome::dragged() {
            self.dc()
        } else {
            HDC::default()
        };
        halo::backed(hwnd, page, || chrome::reshape(hwnd));
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // The next step of the border needs one of nearly the same size.
        if chrome::dragged() {
            SPARE.set(Some(self.stage.clone()));
        }
    }
}

/// Windows changes the size of the frame and only then says so. The display
/// would show the old page cut by the new edge until the new one is drawn.
fn size_ahead(hwnd: HWND, to: &RECT) {
    let (w, h) = (to.right - to.left, to.bottom - to.top);
    let next = Some((SIZE_RESTORED as usize, (h as isize) << 16 | w as isize));
    if LAID.replace(next) == next {
        return;
    }
    AHEAD.set(Some((w, h)));
    chrome::stands((to.left, to.top));
    emit(Event::Layout);
    while_dragging();
    let mut now = RECT::default();
    let known = unsafe { GetWindowRect(hwnd, &mut now) }.is_ok();
    let fits = w <= now.right - now.left && h <= now.bottom - now.top;
    // The left and the top border move the old page before the new one is in
    // the window, so its other side would shake. The lid costs time, so not
    // for the other borders.
    let by = (to.left - now.left, to.top - now.top);
    let moves = by != (0, 0);
    let lid = (known && moves).then(|| next_lid(hwnd, to)).flatten();
    let round = chrome::clip(hwnd).filter(|_| lid.is_some());
    if let Some(round) = round {
        halo::prepare(hwnd, &[round]);
    }
    // A whole frame of the display is left for the rest.
    let _ = unsafe { DwmFlush() };
    // A larger window has no place for the page yet. It keeps its outline
    // until the page is in it, see WM_SIZE.
    if lid.is_some() {
        if let Some(round) = round {
            NEXT.with_borrow(|page| {
                let page = page.as_ref().map(Picture::dc).unwrap_or_default();
                halo::backed(hwnd, page, || halo::lead(hwnd, &[round], by));
            });
        }
        put_lid(lid);
    } else if known && fits {
        NEXT.with_borrow(|page| {
            if let Some(page) = page {
                page.show(hwnd, None);
            }
            // The shadow is a window of its own and must not go before this one.
            match page {
                _ if moves => {}
                Some(page) => page.outline(hwnd),
                None => chrome::reshape(hwnd),
            }
        });
    }
    AHEAD.set(None);
}

/// Whether Windows lets a window grow out of its button on the taskbar.
fn grows() -> bool {
    let mut way = ANIMATIONINFO {
        cbSize: size_of::<ANIMATIONINFO>() as u32,
        ..Default::default()
    };
    let to = Some((&raw mut way).cast());
    unsafe { SystemParametersInfoW(SPI_GETANIMATION, way.cbSize, to, Default::default()) }.is_ok()
        && way.iMinAnimate != 0
}

/// The same for a window that takes another size at once: maximised, restored
/// or snapped. `to` is its next page on the display. One that was minimized has
/// nothing to show yet, and its controls would come one after another.
fn jump_ahead(hwnd: HWND, to: &RECT) {
    let handled = DRAGGING.take();
    DRAGGING.set(handled);
    let (w, h) = (to.right - to.left, to.bottom - to.top);
    let state = match unsafe { IsZoomed(hwnd) }.as_bool() {
        true => SIZE_MAXIMIZED,
        false => SIZE_RESTORED,
    };
    let next = (state as usize, (h as isize) << 16 | w as isize);
    let known = LAID.get();
    let back = known.is_some_and(|laid| laid.0 == SIZE_MINIMIZED as usize);
    let kept = unsafe { IsIconic(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() }
        || known.is_none_or(|laid| laid == next)
        || back && grows();
    if handled.is_none() || ahead() || kept {
        return;
    }
    LAID.set(Some(next));
    AHEAD.set(Some((w, h)));
    chrome::stands((to.left, to.top));
    emit(Event::Layout);
    while_dragging();
    let lid = next_lid(hwnd, to);
    AHEAD.set(None);
    let _ = unsafe { DwmFlush() };
    // Windows takes its old picture away only when the window has painted. The
    // timer comes after that.
    BACK.set(back && lid.is_some() && unsafe { SetTimer(Some(hwnd), BACK_TIMER, 15, None) } != 0);
    put_lid(lid);
}

/// Lists name today and yesterday, so an open window has to say them anew.
fn new_day(now: u16) -> bool {
    thread_local!(static DAY: Cell<u16> = const { Cell::new(0) });
    let before = DAY.replace(now);
    before != 0 && before != now
}

/// Lays the page out for the size that the window has now.
fn lay_out(hwnd: HWND) {
    emit(Event::Layout);
    while_dragging();
    // Snapping comes from another process. That alone does not end the wait for
    // a message, so the layout would wait too.
    let _ = unsafe { PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0)) };
}

/// A window that gets another size and another place in the order at once would
/// go over the lid of `jump_ahead`, so it takes its place in the order before.
/// Windows does both when it maximises a window that another one is above.
fn lift_ahead(hwnd: HWND, to: &mut WINDOWPOS) {
    let shown = unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() };
    if !shown || to.flags.contains(SWP_NOSIZE) || to.flags.contains(SWP_NOZORDER) {
        return;
    }
    let only = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | to.flags & SWP_NOOWNERZORDER;
    if unsafe { SetWindowPos(hwnd, Some(to.hwndInsertAfter), 0, 0, 0, 0, only) }.is_ok() {
        to.flags |= SWP_NOZORDER;
    }
}

/// The next page, ready to lie over the window at the place `to`.
fn next_lid(hwnd: HWND, to: &RECT) -> Option<Lid> {
    NEXT.with_borrow(|page| {
        let page = page.as_ref()?;
        let round = chrome::clip(hwnd);
        let shape = round.unwrap_or_else(|| Shape::all(page.size, 0));
        Lid::new(hwnd, page.dc(), *to, &[shape])
    })
}

/// WM_WINDOWPOSCHANGED takes it away again, or `BACK_TIMER`.
fn put_lid(lid: Option<Lid>) {
    if let Some(lid) = &lid {
        lid.show();
    }
    // Messages come while an older one goes, so not inside `set`.
    drop(LID.replace(lid));
}

pub(super) fn full() -> bool {
    FULL.get()
}

pub(super) fn ahead() -> bool {
    AHEAD.get().is_some()
}

/// The page is being printed there and has its ground below the controls.
pub(super) fn grounded(dc: HDC) -> bool {
    GROUND.get() == dc
}

fn print_child(dc: HDC, child: HWND, r: RECT) {
    let parts = PRF_CLIENT | PRF_ERASEBKGND | PRF_NONCLIENT | PRF_CHILDREN;
    unsafe {
        let saved = SaveDC(dc);
        let _ = OffsetViewportOrgEx(dc, r.left, r.top, None);
        IntersectClipRect(dc, 0, 0, r.right - r.left, r.bottom - r.top);
        send(child, WM_PRINT, dc.0 as usize, parts as isize);
        let _ = RestoreDC(dc, saved);
    }
}

/// `draw` for a control with round corners that lies on others: in a picture
/// that has them below it already, as `grounded` tells. Windows does not let
/// them paint there, and the edge would take the colour of the page instead.
pub(super) fn over(child: HWND, dc: HDC, draw: impl Fn(HDC)) {
    let place = |h| {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(h, &mut r) };
        r
    };
    let own = place(child);
    let (w, h) = (own.right - own.left, own.bottom - own.top);
    let Some(mut picture) = crate::surface::Surface::new(w, h).filter(|_| !grounded(dc)) else {
        return draw(dc);
    };
    let next = |child: &HWND| unsafe { GetWindow(*child, GW_HWNDNEXT) }.ok();
    let below: Vec<_> = std::iter::successors(next(&child), next)
        .filter(|child| unsafe { IsWindowVisible(*child) }.as_bool())
        .collect();
    controls::themed(|t, _, _| {
        let page = 0xff000000 | t.panel.0.swap_bytes() >> 8;
        picture.pixels_mut().fill(page);
    });
    let aside = picture.destination();
    unsafe {
        let mut part = RECT::default();
        GetClipBox(dc, &mut part);
        IntersectClipRect(aside, part.left, part.top, part.right, part.bottom);
    }
    let before = GROUND.replace(aside);
    for lower in below.into_iter().rev() {
        let mut r = place(lower);
        let _ = unsafe { OffsetRect(&mut r, -own.left, -own.top) };
        if unsafe { RectVisible(aside, &r) }.as_bool() {
            print_child(aside, lower, r);
        }
    }
    draw(picture.destination());
    GROUND.set(before);
    // The glass of Windows shows through where the tools of GDI have drawn.
    for pixel in picture.pixels_mut() {
        *pixel |= 0xff000000;
    }
    unsafe {
        let from = Some(picture.destination());
        let _ = BitBlt(dc, 0, 0, w, h, from, 0, 0, SRCCOPY);
    }
}

/// The round corners above a control that is about to be painted have some of
/// its colour, see `over`. They are painted after it.
pub(super) fn corners_above(child: HWND) -> Vec<(HWND, RECT)> {
    let place = |h| {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(h, &mut r) };
        r
    };
    let mut parts = Vec::new();
    OVER.with_borrow(|all| {
        for (&over, &corner) in all {
            let over = HWND(over as *mut _);
            let mut waits = RECT::default();
            unsafe {
                if !IsWindowVisible(over).as_bool()
                    || !GetUpdateRect(child, Some(&mut waits), false).as_bool()
                {
                    continue;
                }
                let (from, own) = (place(child), place(over));
                let _ = OffsetRect(&mut waits, from.left - own.left, from.top - own.top);
                let (w, h) = (own.right - own.left, own.bottom - own.top);
                for (x, y) in [
                    (0, 0),
                    (w - corner, 0),
                    (0, h - corner),
                    (w - corner, h - corner),
                ] {
                    let part = RECT {
                        left: x,
                        top: y,
                        right: x + corner,
                        bottom: y + corner,
                    };
                    if IntersectRect(&mut RECT::default(), &part, &waits).as_bool() {
                        parts.push((over, part));
                    }
                }
            }
        }
    });
    parts
}

/// Without the content Windows moves only an outline until the end.
fn drags_content() -> bool {
    let mut on = BOOL(0);
    let into = Some((&raw mut on).cast());
    let flags = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
    unsafe { SystemParametersInfoW(SPI_GETDRAGFULLWINDOWS, 0, into, flags) }.is_ok() && on.as_bool()
}

fn background(bar: bool, hwnd: HWND, dc: HDC) {
    if bar {
        super::bar::paint::background(hwnd, dc);
    } else {
        chrome::background(hwnd, dc);
    }
}

pub fn by_mouse() -> bool {
    MOUSE.get()
}
/// Returns true on a change.
pub fn use_mouse(mouse: bool) -> bool {
    let changed = controls::use_mouse(mouse);
    MOUSE.set(MOUSE.get() != changed);
    changed
}
pub fn held(key: VIRTUAL_KEY) -> bool {
    #[cfg(test)]
    if let Some(held) = crate::test_input::held(key) {
        return held;
    }
    unsafe { GetKeyState(key.0 as i32) < 0 }
}

/// The size of a window that nobody has changed yet, without the scale of the
/// display. The user chose the one of Files by hand.
fn usual_size(surface: Surface) -> (i32, i32) {
    match surface {
        Surface::Files => (1184, 896),
        _ => (1584, 960),
    }
}

fn context_point(l: LPARAM) -> Option<POINT> {
    // WM_CONTEXTMENU reserves (-1, -1) for a keyboard invocation.
    (l.0 as i32 != -1).then_some(POINT {
        x: l.0 as i16 as i32,
        y: (l.0 >> 16) as i16 as i32,
    })
}

fn drop_file(drop: HDROP) -> Option<PathBuf> {
    unsafe {
        if DragQueryFileW(drop, u32::MAX, None) != 1 {
            return None;
        }
        let len = DragQueryFileW(drop, 0, None);
        if len == 0 || len > 32767 {
            return None;
        }
        let mut buf = vec![0; len as usize + 1];
        if DragQueryFileW(drop, 0, Some(&mut buf)) != len {
            return None;
        }
        Some(OsString::from_wide(&buf[..len as usize]).into())
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let bar = SURFACE.get() == Surface::Bar;
    let manager = SURFACE.get() == Surface::Manager;
    if !bar {
        match msg {
            WM_MOVE => chrome::moved(hwnd),
            WM_ENTERSIZEMOVE | WM_EXITSIZEMOVE => {
                live::drag(msg == WM_ENTERSIZEMOVE);
                chrome::drag(hwnd, msg == WM_ENTERSIZEMOVE);
            }
            // Also when only its place in the order is another one.
            WM_WINDOWPOSCHANGED => live::stir(),
            // A minimised window comes back.
            WM_QUERYOPEN => {
                live::arrive(hwnd);
                chrome::relit(hwnd);
            }
            _ => {}
        }
    }
    unsafe {
        match msg {
            WM_ACTIVATE if !bar && w.0 & 0xffff == WA_INACTIVE as usize => {
                let child = GetFocus();
                if IsChild(hwnd, child).as_bool() {
                    FOCUS.set(child.0 as isize);
                }
                emit(Event::Dismiss(hwnd));
                return DefWindowProcW(hwnd, msg, w, l);
            }
            // A question is about to open in the middle of an event.
            WM_ENABLE if w.0 == 0 && tasks::held(hwnd) => {
                tasks::hold(hwnd, false);
                send(hwnd, WM_SETREDRAW, 1, 0);
                let all = RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN;
                let _ = RedrawWindow(Some(hwnd), None, None, all);
            }
            WM_CLOSE => emit(Event::Close),
            WM_ENDSESSION if bar && w.0 != 0 => {
                let _ = new_win::native::folders::release();
                return LRESULT(0);
            }
            WM_ENDSESSION if !bar && w.0 != 0 => {
                emit(Event::SessionEnds);
                while_dragging();
                if !manager {
                    new_win::native::shell::transfer::end_session();
                }
                return LRESULT(0);
            }
            WM_CAPTURECHANGED | WM_CANCELMODE if !bar && !manager => {
                emit(Event::CaptureLost);
                return DefWindowProcW(hwnd, msg, w, l);
            }
            WM_MOVE if !bar && !manager && GetCapture() == hwnd => {
                emit(Event::CaptureLost);
                return DefWindowProcW(hwnd, msg, w, l);
            }
            WM_SETFOCUS if !bar => {
                // After a dialog or Alt+Tab, Windows gives focus to the frame.
                let child = HWND(FOCUS.get() as *mut _);
                if IsChild(hwnd, child).as_bool() && IsWindowVisible(child).as_bool() {
                    let _ = SetFocus(Some(child));
                }
            }
            WM_MOVE | WM_ACTIVATE if !bar && !manager => {
                emit(Event::Dismiss(hwnd));
                return DefWindowProcW(hwnd, msg, w, l);
            }
            WM_DESTROY => PostQuitMessage(0),
            WM_MOUSEACTIVATE if bar => return LRESULT(MA_NOACTIVATE as isize),
            WM_NCCALCSIZE if !bar => {
                if l.0 != 0 {
                    let page = &mut *(l.0 as *mut RECT);
                    chrome::trim(hwnd, page);
                    if w.0 != 0 {
                        jump_ahead(hwnd, page);
                    }
                }
                return LRESULT(0);
            }
            WM_WINDOWPOSCHANGING if !bar && l.0 != 0 => {
                let to = &mut *(l.0 as *mut WINDOWPOS);
                chrome::snap(hwnd, to);
                lift_ahead(hwnd, to);
                return DefWindowProcW(hwnd, msg, w, l);
            }
            WM_NCHITTEST if !bar => return chrome::hit(hwnd, l),
            WM_NCRBUTTONUP if !bar && w.0 as u32 == HTCAPTION => {
                emit(Event::Context(chrome::APP, context_point(l)));
            }
            // Alt+Space
            WM_SYSCOMMAND if !bar && w.0 & 0xfff0 == SC_KEYMENU as usize && l.0 == 32 => {
                emit(Event::Context(chrome::APP, None));
            }
            // The frame of a field has the pointer of its text.
            WM_SETCURSOR if !bar && w.0 == hwnd.0 as usize && l.0 as u16 == HTCLIENT as u16 => {
                let mut at = POINT::default();
                let _ = GetCursorPos(&mut at);
                let _ = ScreenToClient(hwnd, &mut at);
                if let Some(field) = chrome::field_at(hwnd, at) {
                    let own = Some(WPARAM(field.0 as usize));
                    return SendMessageW(field, msg, own, Some(l));
                }
                return DefWindowProcW(hwnd, msg, w, l);
            }
            WM_SETCURSOR if !bar && !manager && l.0 as u16 == HTCLIENT as u16 => {
                let child = HWND(w.0 as *mut _);
                if child != hwnd && controls::cursor(child) {
                    return LRESULT(1);
                }
                return DefWindowProcW(hwnd, msg, w, l);
            }
            WM_NCACTIVATE if !bar => return DefWindowProcW(hwnd, msg, w, LPARAM(-1)),
            WM_GETMINMAXINFO if !bar && l.0 != 0 => {
                chrome::limits(hwnd, &mut *(l.0 as *mut MINMAXINFO));
            }
            new_win::native::shell::transfer::signal::PAUSE if !bar && !manager => {
                emit(Event::PauseTransfers(w.0 != 0));
            }
            new_win::native::shell::transfer::signal::SHOW if !bar && !manager => {
                emit(Event::ShowTransfers);
            }
            new_win::native::tasks::kept::RETURN if !bar && !manager => {
                emit(Event::Returned(l.0));
            }
            WM_TIMER if w.0 == BACK_TIMER => {
                let _ = KillTimer(Some(hwnd), BACK_TIMER);
                if BACK.take() {
                    let _ = GdiFlush();
                    let _ = DwmFlush();
                    let _ = DwmFlush();
                    drop(LID.take());
                }
            }
            WM_WINDOWPOSCHANGED if !BACK.get() && LID.with_borrow(Option::is_some) => {
                // This sends WM_SIZE, and a new outline sends both once more.
                let lid = LID.take();
                let done = DefWindowProcW(hwnd, msg, w, l);
                let _ = GdiFlush();
                let _ = DwmFlush();
                let _ = DwmFlush();
                drop(lid);
                return done;
            }
            // Showing a window repeats the size that it already has.
            WM_SIZE if LAID.replace(Some((w.0, l.0))) == Some((w.0, l.0)) => {
                if let Some(page) = NEXT.take() {
                    // Another process that gives the window its size lets it
                    // work between the drawing and this message. What came
                    // then has been laid out for the size before.
                    let late = LATE.get();
                    page.outline(hwnd);
                    if page.show(hwnd, None) {
                        let next = match late {
                            true => RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
                            false => RDW_VALIDATE | RDW_ALLCHILDREN,
                        };
                        let _ = RedrawWindow(Some(hwnd), None, None, next);
                    }
                    if late {
                        lay_out(hwnd);
                    }
                }
            }
            WM_SIZING if !bar && l.0 != 0 && drags_content() => {
                size_ahead(hwnd, &*(l.0 as *const RECT));
                return LRESULT(1);
            }
            // Nothing may stay over the window, even if the last step did not come.
            WM_EXITSIZEMOVE => {
                if LID.take().is_some() {
                    chrome::reshape(hwnd);
                }
                SPARE.set(None);
            }
            WM_SIZE => {
                NEXT.set(None);
                lay_out(hwnd);
            }
            WM_MOUSEWHEEL if !manager => emit(Event::Scroll(hwnd, (w.0 >> 16) as i16)),
            WM_CLIPBOARDUPDATE if bar => emit(Event::Copied),
            WM_TIMECHANGE if bar => {
                new_win::native::clock::invalidate();
                emit(Event::Preferences);
            }
            // Only the glass follows a new wallpaper. An accent colour that Windows
            // takes from it comes with a message of its own.
            WM_SETTINGCHANGE if w.0 as u32 == SPI_SETDESKWALLPAPER.0 => glass::changed(),
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DISPLAYCHANGE => {
                glass::changed();
                if bar {
                    new_win::native::clock::invalidate();
                }
                emit(Event::Theme)
            }
            WM_DPICHANGED => {
                if !bar && l.0 != 0 {
                    let r = *(l.0 as *const RECT);
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                emit(Event::Theme);
            }
            // Windows erases at once after every control that moves or hides. A
            // new page would draw the whole frame dozens of times, WM_PAINT does
            // it once. Other requests come from a control or for a picture.
            WM_ERASEBKGND if WindowFromDC(HDC(w.0 as *mut _)) == hwnd => return LRESULT(1),
            WM_ERASEBKGND => {
                background(bar, hwnd, HDC(w.0 as *mut _));
                return LRESULT(1);
            }
            // With all of its buttons, so that new glass comes in one frame.
            WM_PAINT if bar => return crate::surface::whole::paint(hwnd),
            WM_PRINTCLIENT if bar => background(bar, hwnd, HDC(w.0 as *mut _)),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                background(bar, hwnd, BeginPaint(hwnd, &mut ps));
                let _ = EndPaint(hwnd, &ps);
                chrome::shade(hwnd);
            }
            // A button of the bar keeps its picture until the new one is ready.
            WM_CTLCOLORBTN if bar || crate::surface::whole::held() => {
                return crate::surface::unfilled();
            }
            // The last one is what shows for a moment before a new button is drawn.
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORBTN => {
                let ground: fn(&crate::theme::Theme) -> COLORREF = match msg {
                    WM_CTLCOLOREDIT => |t| t.field,
                    // The facts of a process stand right on the page.
                    WM_CTLCOLORSTATIC if manager => |t| t.panel,
                    _ => |t| t.bg,
                };
                return controls::colors(HDC(w.0 as *mut _), ground);
            }
            WM_DRAWITEM if !bar && crate::surface::whole::held() => return LRESULT(1),
            WM_DRAWITEM if l.0 != 0 => {
                let info = &*(l.0 as *const DRAWITEMSTRUCT);
                if info.CtlType == ODT_STATIC && !bar {
                    chrome::static_text(info);
                    return LRESULT(1);
                }
                if info.CtlType == ODT_BUTTON {
                    // Both ends of a moving highlight change in one frame.
                    if bar && crate::surface::whole::button(hwnd, info) {
                        return LRESULT(1);
                    }
                    controls::paint(info);
                    return LRESULT(1);
                }
                return DefWindowProcW(hwnd, msg, w, l);
            }
            WM_COMMAND if l.0 != 0 => {
                let code = (w.0 >> 16) as u32;
                if !bar && matches!(code, EN_SETFOCUS | EN_KILLFOCUS) {
                    let _ = InvalidateRect(Some(hwnd), None, true);
                }
                controls::command(w.0 as u16, code)
            }
            WM_NOTIFYFORMAT => return LRESULT(NFR_UNICODE as isize),
            WM_NOTIFY if l.0 != 0 => {
                let hdr = &*(l.0 as *const NMHDR);
                if manager && hdr.code == NM_DBLCLK && hdr.idFrom == usize::from(manager::TABLE) {
                    if GetDlgItem(Some(hwnd), i32::from(manager::TABLE)).ok() != Some(hdr.hwndFrom)
                    {
                        return LRESULT(0);
                    }
                    // NMITEMACTIVATE.iItem is unreliable outside the first label.
                    let point = (*(l.0 as *const NMITEMACTIVATE)).ptAction;
                    if let Some(row) = controls::native_hit(hdr.hwndFrom, point) {
                        emit(Event::Open(manager::TABLE, row));
                    }
                    return LRESULT(0);
                }
                if !bar && !manager && hdr.code == LVN_BEGINSCROLL {
                    emit(Event::Dismiss(hdr.hwndFrom));
                }
                if hdr.code == LVN_ODFINDITEMW {
                    return controls::find_row(l);
                }
                // Several processes are chosen one by one, never with a frame.
                if manager && hdr.code == LVN_MARQUEEBEGIN {
                    return LRESULT(1);
                }
                if hdr.code == NM_CUSTOMDRAW {
                    let info = &*(l.0 as *const NMCUSTOMDRAW);
                    let gallery = controls::gallery::grid(hdr.hwndFrom).is_some();
                    return if controls::high_contrast() && !gallery {
                        controls::draw_curves(info)
                    } else {
                        controls::draw_table(info, hdr.hwndFrom, false)
                    };
                }
                controls::notify(l);
            }
            // The bar never comes to the front, so an open panel stays there.
            WM_LBUTTONDOWN if bar => emit(Event::Dismiss(hwnd)),
            WM_CONTEXTMENU => emit(Event::Context(
                if HWND(w.0 as *mut _) == hwnd {
                    0
                } else {
                    GetDlgCtrlID(HWND(w.0 as *mut _)) as u16
                },
                context_point(l),
            )),
            WM_TIMER => {
                emit(Event::Timer(w.0));
                while_dragging();
            }
            WAKE => {
                emit(Event::Ready);
                while_dragging();
            }
            // Another wallpaper comes with a new picture of what is below, and
            // that one can have been shown by now.
            GLASS_CHANGED if live::waits() || w.0 == 0 && glass::shown(hwnd).is_none() => {
                emit(Event::Glass);
                while_dragging();
            }
            tasks::tab_pipe::INVITE if !bar && !manager => emit(Event::TabInvite(w.0, l.0 as u32)),
            tasks::SETTINGS_CHANGED => emit(Event::Preferences),
            tasks::LOCATIONS_CHANGED if !bar && !manager => emit(Event::LocationsChanged),
            tasks::PINS_CHANGED if bar => emit(Event::PinsChanged),
            tasks::REMINDERS_CHANGED if bar => emit(Event::RemindersChanged),
            tasks::REVEAL_BAR if bar => emit(Event::Reveal),
            tasks::COUNT_DOWN if bar => emit(Event::CountDown(w.0 as u32, tasks::timer_name(l))),
            tasks::WITH_START if bar && w.0 == 0 => emit(Event::WithStart),
            // Here and not in the loop, or it would miss the frame of Start.
            tasks::WITH_START if bar => {
                let there = IsWindowVisible(hwnd).as_bool();
                if there && crate::surface::halo::covered(hwnd) {
                    crate::surface::halo::cover(hwnd, false);
                }
                return LRESULT(there.into());
            }
            tasks::STARTING if bar => {
                emit(Event::Starting(tasks::on_screen()));
                // A sent message does not return from GetMessage.
                let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            }
            EDGE_CHANGED if bar && w.0 as u32 == ABN_POSCHANGED => emit(Event::EdgeChanged),
            _ if bar && msg != 0 && msg == SHELL.get().0 => {
                if w.0 as u32 == HSHELL_REDRAW | HSHELL_HIGHBIT {
                    emit(Event::Attention(HWND(l.0 as *mut _)));
                }
                emit(Event::WindowsChanged)
            }
            _ if bar && msg != 0 && msg == SHELL.get().1 => emit(Event::ShellRestarted),
            PROCESSES if manager => emit(Event::Processes),
            WM_DROPFILES if manager => {
                let drop = HDROP(w.0 as *mut _);
                let file = drop_file(drop);
                DragFinish(drop);
                emit(Event::Inspect(file.map(manager::Request::Path)));
            }
            WM_COPYDATA if manager && l.0 != 0 => return manager::receive_file(l),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
    }
    LRESULT(0)
}

/// The bar's claim to a strip of the screen, so that maximized windows of
/// other programs end above it.
#[derive(Clone, Copy, Default, PartialEq)]
enum Edge {
    /// Windows made for a test or not yet shown never move the desktop.
    #[default]
    Off,
    Wanted,
    Reserved(RECT),
}

/// Explorer knows the bar but has not taken its place yet.
const UNSET: RECT = RECT {
    left: 0,
    top: 0,
    right: 0,
    bottom: 0,
};

/// The place of a window before it filled the screen.
#[derive(Clone, Copy)]
struct Before {
    style: i32,
    place: WINDOWPLACEMENT,
}

type Maker = Box<dyn Fn(&Window) -> Result<()>>;

pub struct Window {
    pub handle: HWND,
    before: Cell<Option<Before>>,
    pub surface: Surface,
    device: Option<String>,
    edge: Cell<Edge>,
    maximized: Cell<bool>,
    turned: Cell<bool>,
    /// The next page has a card over it, or has one no more.
    soft: Cell<Option<Card>>,
    display: RefCell<Option<Display>>,
    /// Nothing reaches the display until the new page is complete.
    pub bounds: Cell<RECT>,
    pub(super) navigation: Cell<bool>,
    children: RefCell<HashMap<u16, HWND>>,
    pub(super) tables: RefCell<Vec<u16>>,
    /// See `later`. Each has the control that it follows for Tab.
    later: RefCell<HashMap<u16, (u16, Maker)>>,
    annotations: Option<IAccPropServices>,
    /// Descriptions that a screen reader gets now.
    described: RefCell<HashMap<u16, &'static str>>,
    // Names for screen readers, where they are not the text of the control.
    called: RefCell<HashMap<u16, String>>,
    edits: Vec<u16>,
    preferences: Cell<Preferences>,
    captions: Captions,
    /// Tells about another text size while the window lives.
    text: Option<windows::UI::ViewManagement::UISettings>,
    runtime: crate::surface::Runtime,
}

#[cfg(test)]
fn pixels_of(target: HDC, (w, h): (i32, i32)) -> Vec<u32> {
    let mut info = BITMAPINFO::default();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -h;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    unsafe {
        let dc = CreateCompatibleDC(Some(target));
        let bitmap = CreateCompatibleBitmap(target, w, h);
        let old = SelectObject(dc, bitmap.into());
        BitBlt(dc, 0, 0, w, h, Some(target), 0, 0, SRCCOPY).unwrap();
        SelectObject(dc, old);
        let mut bits = vec![0_u32; (w * h) as usize];
        let into = Some(bits.as_mut_ptr().cast());
        let rows = GetDIBits(dc, bitmap, 0, h as u32, into, &mut info, DIB_RGB_COLORS);
        assert_eq!(rows, h);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        bits
    }
}

/// How many pixels of `r` differ by more than `slack` in two pictures that are
/// `w` wide, outside of what lies above.
#[cfg(test)]
fn unlike((one, two): (&[u32], &[u32]), w: i32, (r, above): (RECT, &[RECT]), slack: u8) -> usize {
    let far = |a: u32, b: u32| {
        let (a, b) = (a.to_le_bytes(), b.to_le_bytes());
        (0..3).any(|n| a[n].abs_diff(b[n]) > slack)
    };
    let row = |y: i32| {
        let row = (y * w + r.left) as usize..(y * w + r.right) as usize;
        let (one, two) = (&one[row.clone()], &two[row]);
        if one == two {
            return 0;
        }
        let hidden = |x| {
            let over = |r: &RECT| (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y);
            above.iter().any(over)
        };
        let pairs = (r.left..).zip(one.iter().zip(two));
        let seen = |(x, (a, b)): &(i32, (&u32, &u32))| far(**a, **b) && !hidden(*x);
        pairs.filter(seen).count()
    };
    (r.top..r.bottom).map(row).sum()
}

impl Window {
    pub fn new(surface: Surface) -> Result<Self> {
        let settings = Preferences::read()
            .unwrap_or_else(|| Preferences::from(&new_win::start::settings::Settings::default()));
        let win = Self::with_preferences(surface, settings)?;
        win.restore_placement();
        Ok(win)
    }

    #[cfg(test)]
    pub fn isolated(surface: Surface) -> Result<Self> {
        Self::with_preferences(surface, Preferences::from(&Default::default()))
    }

    /// The bar of another display, which is only as large as this.
    #[cfg(test)]
    pub fn second(taskbar: new_win::taskbar::Options, right: i32) -> Result<Self> {
        let bottom = 1080;
        let whole = RECT {
            right,
            bottom,
            ..Default::default()
        };
        let display = displays::Display {
            name: "second".into(),
            primary: false,
            bounds: whole,
            work: whole,
        };
        let settings = Preferences {
            taskbar,
            ..Preferences::from(&Default::default())
        };
        Self::create_on(Surface::Bar, settings, Some(display))
    }

    fn with_preferences(surface: Surface, settings: Preferences) -> Result<Self> {
        Self::create_on(surface, settings, None)
    }
    pub fn status(display: displays::Display) -> Result<Self> {
        let settings =
            Preferences::read().unwrap_or_else(|| Preferences::from(&Default::default()));
        Self::create_on(Surface::Bar, settings, Some(display))
    }
    pub fn primary(&self) -> bool {
        self.device.is_none()
    }
    pub fn bar_options(&self) -> new_win::taskbar::Options {
        self.preferences.get().taskbar
    }
    #[cfg(test)]
    pub fn test_bar_options(&self, taskbar: new_win::taskbar::Options) {
        let now = self.preferences.get();
        self.preferences.set(Preferences { taskbar, ..now });
    }
    fn create_on(
        surface: Surface,
        settings: Preferences,
        display: Option<displays::Display>,
    ) -> Result<Self> {
        let runtime = crate::surface::Runtime::enter()?;
        SURFACE.set(surface);
        let bar = surface == Surface::Bar;
        let class = if display.is_some() {
            tasks::STATUS_CLASS
        } else {
            surface.class()
        };
        let title = match surface {
            Surface::Bar => w!("new_win · Taskbar"),
            Surface::Files => w!("new_win · Files"),
            _ => w!("new_win · Task Manager"),
        };
        unsafe {
            let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES | ICC_STANDARD_CLASSES,
            });
            let instance: HINSTANCE = GetModuleHandleW(None)?.into();
            let spec = WNDCLASSW {
                style: if bar { WNDCLASS_STYLES(0) } else { CS_DBLCLKS },
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpfnWndProc: Some(proc),
                hInstance: instance,
                lpszClassName: class,
                ..Default::default()
            };
            if RegisterClassW(&spec) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(Error::from_thread());
            }
            let area = if let Some(display) = &display {
                display.work
            } else if bar {
                tasks::work_area(false)?
            } else {
                tasks::free_area()?
            };
            let style = if bar { WS_POPUP } else { WS_OVERLAPPEDWINDOW };
            let handle = CreateWindowExW(
                if bar {
                    // A click never takes the keyboard from the window in front.
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
                } else {
                    WS_EX_APPWINDOW
                },
                class,
                title,
                style | WS_CLIPCHILDREN,
                area.left,
                area.top,
                1,
                1,
                None,
                None,
                Some(instance),
                None,
            )?;
            let mut win = Self {
                handle,
                before: Cell::default(),
                surface,
                edge: Cell::default(),
                maximized: Cell::new(false),
                turned: Cell::new(false),
                soft: Cell::default(),
                display: RefCell::default(),
                bounds: Cell::new(area),
                navigation: Cell::new(true),
                device: display.map(|d| d.name),
                children: Default::default(),
                tables: Default::default(),
                later: Default::default(),
                described: Default::default(),
                called: Default::default(),
                edits: Vec::new(),
                preferences: Cell::new(settings),
                captions: Default::default(),
                text: (!cfg!(test))
                    .then(|| runtime.watch_text_size(handle).ok())
                    .flatten(),
                runtime,
                annotations: CoCreateInstance(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER)
                    .ok(),
            };
            glass::follow(handle, (!bar).then_some(GLASS_CHANGED));
            win.title();
            win.reset_theme();
            if surface == Surface::Manager {
                DragAcceptFiles(handle, true);
            }
            if bar {
                win.anchor()?;
            } else {
                win.mark();
                // The outline is our own. Windows would round a maximised window
                // as soon as it is about to be restored.
                let _ = DwmSetWindowAttribute(
                    handle,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    std::ptr::from_ref(&DWMWCP_DONOTROUND).cast(),
                    size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
                );
                chrome::create(&mut win)?;
                let (width, height) = usual_size(surface);
                let (width, height) = (
                    win.px(width).min(area.right - area.left),
                    win.px(height).min(area.bottom - area.top),
                );
                SetWindowPos(
                    handle,
                    None,
                    area.left + (area.right - area.left - width) / 2,
                    area.top + (area.bottom - area.top - height) / 2,
                    width,
                    height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )?;
            }
            Ok(win)
        }
    }

    /// The part of the display that is left for other windows. `None` if the
    /// display is gone.
    fn work(&self) -> Result<Option<RECT>> {
        if let Some(display) = displays::find(self.device.as_deref()) {
            self.bounds.set(display.bounds);
            Ok(Some(display.work))
        } else if self.primary() {
            tasks::work_area(false).map(Some)
        } else {
            Ok(None)
        }
    }

    pub fn anchor(&self) -> Result<()> {
        let Some(area) = self.work()? else {
            self.close();
            return Ok(());
        };
        let h = self.px(i32::from(self.bar_options().height));
        let area = self.claim_edge(h).unwrap_or(area);
        unsafe {
            // A bar of another height shows its old picture until it is drawn
            // again. A whole frame of the display is left for that.
            if self.size().1 != i32::from(self.bar_options().height) {
                let _ = DwmFlush();
            }
            SetWindowPos(
                self.handle,
                None,
                area.left,
                area.bottom - h,
                area.right - area.left,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
    }

    pub fn reserve(&self) {
        unsafe {
            SHELL.set((
                RegisterWindowMessageW(w!("SHELLHOOK")),
                hear_explorer(self.handle),
            ));
        }
        // Explorer says that it started also after another scale of the screen.
        // It still knows the bar then and would not take it a second time.
        self.release_edge();
        self.edge.set(Edge::Wanted);
        strip::clear();
        let _ = self.anchor();
        self.stop_timer(EDGE_AGAIN);
        // Explorer can still be busy with its own start, or say yes and do
        // nothing.
        if !self.bar_options().hides() {
            self.timer(EDGE_AGAIN, 4000);
        }
    }

    /// Whether other windows really end above the bar.
    fn edge_holds(&self, strip: RECT) -> bool {
        self.work()
            .is_ok_and(|area| area.is_none_or(|area| area.bottom <= strip.top))
    }

    fn edge_data(&self) -> APPBARDATA {
        APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: self.handle,
            uCallbackMessage: EDGE_CHANGED,
            uEdge: ABE_BOTTOM,
            ..Default::default()
        }
    }

    fn release_edge(&self) {
        if matches!(self.edge.get(), Edge::Reserved(_)) {
            unsafe { SHAppBarMessage(ABM_REMOVE, &mut self.edge_data()) };
            strip::forget(self.handle);
            self.edge.set(Edge::Wanted);
        }
    }

    /// An automatically hidden bar covers windows only while it is in use.
    fn claim_edge(&self, height: i32) -> Option<RECT> {
        if self.bar_options().hides() {
            // For a moment the work area still ends above the strip that is
            // given back here, and the bar would jump up.
            let before = self.edge.get();
            self.release_edge();
            return match before {
                Edge::Reserved(area) if area != UNSET => Some(area),
                _ => None,
            };
        }
        let mut data = self.edge_data();
        let current = match self.edge.get() {
            Edge::Off => return None,
            Edge::Wanted => {
                if unsafe { SHAppBarMessage(ABM_NEW, &mut data) } == 0 {
                    self.timer(EDGE_AGAIN, 4000);
                    return None;
                }
                strip::keep(self.handle);
                None
            }
            Edge::Reserved(area) => Some(area),
        };
        data.rc = self.bounds.get();
        data.rc.top = data.rc.bottom - height;
        strip::ask(ABM_QUERYPOS, &mut data);
        data.rc.top = data.rc.bottom - height;
        // Setting the same strip again would notify every window in a loop.
        let set = current == Some(data.rc) || strip::ask(ABM_SETPOS, &mut data);
        self.edge
            .set(Edge::Reserved(if set { data.rc } else { UNSET }));
        Some(data.rc)
    }

    pub fn watch_windows(&self) {
        unsafe {
            let _ = RegisterShellHookWindow(self.handle);
        }
    }

    /// Whether the desktop shines through, and whether Windows draws that.
    pub fn glass(&self) -> (bool, bool) {
        let wanted = !controls::high_contrast() && self.preferences.get().glass;
        (wanted, wanted && self.runtime.effects_allowed())
    }
    /// Whether Windows lets things move on the screen.
    pub fn animations(&self) -> bool {
        self.runtime.animations_allowed()
    }
    pub fn uk(&self) -> bool {
        self.preferences.get().language == Language::Ukrainian
    }
    pub fn tr<'a>(&self, en: &'a str, uk: &'a str) -> &'a str {
        if self.uk() { uk } else { en }
    }

    /// Ukrainian has a space before the sign.
    pub fn percent(&self, value: impl std::fmt::Display) -> String {
        format!("{value}{}%", if self.uk() { "\u{a0}" } else { "" })
    }

    pub fn noun(&self, n: u64, en: [&'static str; 2], uk: [&'static str; 3]) -> &'static str {
        match self.preferences.get().language {
            Language::English => en[usize::from(n != 1)],
            Language::Ukrainian => {
                uk[match (n % 100, n % 10) {
                    (11..=14, _) => 2,
                    (_, 1) => 0,
                    (_, 2..=4) => 1,
                    _ => 2,
                }]
            }
        }
    }

    /// The smallest window still has to fit on the display. The bar takes its
    /// height from the work area, so it is measured against the whole display.
    fn text_size(&self) -> u32 {
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            let nearest = MonitorFromWindow(self.handle, MONITOR_DEFAULTTONEAREST);
            if !GetMonitorInfoW(nearest, &mut monitor).as_bool() {
                return 100;
            }
        }
        let room = match self.surface {
            Surface::Bar => monitor.rcMonitor,
            _ => monitor.rcWork,
        };
        crate::theme::text_within(self.handle, self.runtime.text_size(), room)
    }

    /// Larger text also raises the smallest size of a window already open.
    pub fn grow_to_least(&self) {
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut now = RECT::default();
        unsafe {
            let nearest = MonitorFromWindow(self.handle, MONITOR_DEFAULTTONEAREST);
            if IsIconic(self.handle).as_bool()
                || IsZoomed(self.handle).as_bool()
                || GetWindowRect(self.handle, &mut now).is_err()
                || !GetMonitorInfoW(nearest, &mut monitor).as_bool()
            {
                return;
            }
            let (width, height) = (now.right - now.left, now.bottom - now.top);
            let w = width.max(self.px(crate::theme::LEAST.0));
            let h = height.max(self.px(crate::theme::LEAST.1));
            if (w, h) != (width, height) {
                let work = monitor.rcWork;
                let _ = SetWindowPos(
                    self.handle,
                    None,
                    now.left.min(work.right - w).max(work.left),
                    now.top.min(work.bottom - h).max(work.top),
                    w,
                    h,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }

    fn reset_theme(&self) {
        if self.text.is_some() {
            crate::theme::set_text_size(self.text_size());
        }
        self.display.take();
        // All children finish WM_SETFONT before the old GDI objects are freed.
        let (font, _old) = controls::initialize(self.dpi(), self.preferences.get().accent);
        if self.surface == Surface::Bar {
            super::bar::paint::material(self);
        } else {
            chrome::configure(self)
        }
        let dark = BOOL::from(!controls::high_contrast());
        unsafe {
            let _ = DwmSetWindowAttribute(
                self.handle,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                std::ptr::from_ref(&dark).cast(),
                size_of::<BOOL>() as u32,
            );
        }
        for &child in self.children.borrow().values() {
            send(child, WM_SETFONT, font.0 as usize, 1);
        }
        for &id in self.tables.borrow().iter() {
            controls::style_table(self.child(id));
        }
        for &(id, _, preview) in &self.captions.edits {
            if preview {
                controls::dark_scroll(self.child(id));
                controls::reader::restyle(self.child(id));
            }
        }
        unsafe {
            let _ = InvalidateRect(Some(self.handle), None, true);
        }
    }

    pub fn dpi(&self) -> u32 {
        crate::theme::dpi(self.handle)
    }
    /// The mark of this page for Alt+Tab and the taskbar of Windows.
    fn mark(&self) {
        for (size, side) in [(ICON_SMALL, 16), (ICON_BIG, 32)] {
            let side = self.px(side);
            let area = RECT {
                right: side,
                bottom: side,
                ..Default::default()
            };
            let icon = crate::surface::Surface::handle(side, |dc| {
                crate::ink::brand(dc, area, self.surface == Surface::Files);
            });
            if let Some(icon) = icon {
                send(self.handle, WM_SETICON, size as usize, icon.0 as isize);
            }
        }
    }
    pub fn px(&self, n: i32) -> i32 {
        pixels(n, self.dpi())
    }
    pub fn size(&self) -> (i32, i32) {
        let area = client(self.handle);
        let d = self.dpi() as i32;
        (
            (area.right * 96 + d / 2) / d,
            (area.bottom * 96 + d / 2) / d,
        )
    }
    #[cfg(test)]
    pub fn resize_hidden(&self, w: i32, h: i32) -> Result<()> {
        unsafe {
            assert!(!IsWindowVisible(self.handle).as_bool());
            SetWindowPos(
                self.handle,
                None,
                0,
                0,
                self.px(w),
                self.px(h),
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE,
            )?;
        }
        assert_eq!(self.size(), (w, h));
        Ok(())
    }

    /// Every control and its place.
    #[cfg(test)]
    pub fn places(&self) -> BTreeMap<u16, Option<[i32; 4]>> {
        let children = self.children.borrow();
        let later = self.later.borrow();
        let all = children.keys().chain(later.keys());
        all.map(|&id| (id, self.placed(id))).collect()
    }

    /// Every table, whether it is made or not.
    #[cfg(test)]
    pub fn all_tables(&self) -> Vec<u16> {
        let later = self.later.borrow();
        later
            .keys()
            .chain(self.tables.borrow().iter())
            .copied()
            .collect()
    }

    /// The part of a button that stands out from the ground of the page: left,
    /// top, right and bottom, from the corner of the button.
    #[cfg(test)]
    pub fn drawn(&self, id: u16) -> Option<[i32; 4]> {
        use windows::Win32::UI::WindowsAndMessaging::{PRF_CLIENT, PRF_ERASEBKGND, WM_PRINT};
        let [.., w, h] = self.placed(id)?;
        let picture = crate::surface::Surface::new(w, h)?;
        let parts = (PRF_CLIENT | PRF_ERASEBKGND) as isize;
        let dc = picture.destination().0 as usize;
        send(self.child(id), WM_PRINT, dc, parts);
        // The corner is outside of a round frame.
        let ground = picture.sample(0, 0).to_le_bytes();
        let differs = |x, y| {
            let pixel = picture.sample(x, y).to_le_bytes();
            (0..3).any(|n| pixel[n].abs_diff(ground[n]) > 9)
        };
        let mut edge = [w, h, 0, 0];
        for (x, y) in (0..h).flat_map(|y| (0..w).map(move |x| (x, y))) {
            if differs(x, y) {
                let [left, top, right, bottom] = edge;
                edge = [left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1)];
            }
        }
        Some(edge)
    }

    /// What a test leaves open is measured at its end. A test that goes from
    /// page to page does it on each.
    #[cfg(test)]
    pub fn check_grounds(&self) {
        use crate::grounds::{Ground, Role};
        let ids: Vec<u16> = self.children.borrow().keys().copied().collect();
        let mut all = Vec::new();
        for id in ids {
            let Some(([left, top, right, bottom], shape)) = controls::lit(id) else {
                continue;
            };
            if let Some([x, y, w, h]) = self.placed(id) {
                all.push(Ground {
                    name: format!("{id} «{}»", Self::content(self.child(id))),
                    role: Role::Button(shape),
                    area: [x + left, y + top, w - left - right, h - top - bottom],
                });
            }
        }
        if let Some(area) = chrome::well() {
            all.push(Ground {
                name: "the track".into(),
                role: Role::Track,
                area,
            });
        }
        crate::grounds::check(&format!("{:?}", self.surface), &all);
    }

    /// The ground of a single command is as wide as what it holds: the same
    /// space is free at its left and at its right.
    #[cfg(test)]
    pub fn check_width(&self, id: u16) {
        let Some([.., w, _]) = self.placed(id) else {
            return;
        };
        let [left, _, right, _] = self.drawn(id).unwrap();
        let (before, after) = (left, w - right);
        let name = Self::content(self.child(id));
        assert!(
            before.abs_diff(after) <= 4,
            "{id} «{name}» has {before} before and {after} after"
        );
    }

    pub fn placed(&self, id: u16) -> Option<[i32; 4]> {
        unsafe {
            let child = self.made(id)?;
            if !WINDOW_STYLE(GetWindowLongW(child, GWL_STYLE) as u32).contains(WS_VISIBLE) {
                return None;
            }
            // The frame of a maximised window reaches past the page.
            let mut corner = POINT::default();
            ClientToScreen(self.handle, &mut corner).ok().ok()?;
            let mut r = RECT::default();
            GetWindowRect(child, &mut r).ok()?;
            if self.is_table(id) {
                r.right -= controls::list_extra(child);
            }
            let d = self.dpi() as i32;
            let at = |v: i32| (v * 96 + d / 2) / d;
            let x = at(r.left - corner.x);
            let y = at(r.top - corner.y);
            Some([
                x,
                y,
                at(r.right - corner.x) - x,
                at(r.bottom - corner.y) - y,
            ])
        }
    }

    /// Covers the whole display, the taskbar too. `page` lays out the page for
    /// it, first before the window has its new size.
    pub fn fill_screen(&self, page: &mut dyn FnMut()) {
        self.finish_page();
        if !self.filled() {
            self.cover(page);
        }
    }

    pub fn filled(&self) -> bool {
        self.before.get().is_some()
    }

    /// The display can have another size now, or be another one. Windows does
    /// not care for a window without a frame.
    fn fill_again(&self) {
        let mut display = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut now = RECT::default();
        unsafe {
            let monitor = MonitorFromWindow(self.handle, MONITOR_DEFAULTTONEAREST);
            let known = GetMonitorInfoW(monitor, &mut display).as_bool()
                && GetWindowRect(self.handle, &mut now).is_ok();
            let r = display.rcMonitor;
            if known && now != r {
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                let _ = SetWindowPos(self.handle, None, r.left, r.top, w, h, flags);
            }
        }
    }

    fn cover(&self, page: &mut dyn FnMut()) -> Option<()> {
        let mut place = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        let mut display = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            let monitor = MonitorFromWindow(self.handle, MONITOR_DEFAULTTONEAREST);
            GetWindowPlacement(self.handle, &mut place).ok()?;
            if !GetMonitorInfoW(monitor, &mut display).as_bool() {
                return None;
            }
            if !IsWindowVisible(self.handle).as_bool() {
                place.showCmd = SW_HIDE.0 as u32;
            }
            let style = GetWindowLongW(self.handle, GWL_STYLE);
            let bare = style & !(WS_OVERLAPPEDWINDOW.0 as i32);
            let r = display.rcMonitor;
            self.before.set(Some(Before { style, place }));
            FULL.set(true);
            // Windows moves the old page as soon as the frame is gone, so the
            // next one lies over the whole display until the window has it.
            drag_with(page, || jump_ahead(self.handle, &r));
            let lid = LID.take();
            tasks::bars_below(self.handle);
            let _ = DwmFlush();
            let _ = DwmFlush();
            SetWindowLongW(self.handle, GWL_STYLE, bare);
            // Another place in the order would lift the window over the lid.
            let done = SetWindowPos(
                self.handle,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_FRAMECHANGED,
            );
            if done.is_err() {
                self.leave_screen(page);
            } else {
                self.settle(page);
            }
            drop(lid);
            done.ok()
        }
    }

    pub fn leave_screen(&self, page: &mut dyn FnMut()) {
        if let Some(before) = self.before.take() {
            self.finish_page();
            FULL.set(false);
            drag_with(page, || self.uncover(before));
            self.settle(page);
        }
    }

    /// The page for the size that the window has now. It answers every size on
    /// the way there too.
    fn settle(&self, page: &mut dyn FnMut()) {
        self.resized();
        page();
        unsafe {
            let _ = GdiFlush();
            let _ = DwmFlush();
            let _ = DwmFlush();
        }
    }

    fn uncover(&self, before: Before) {
        let frame = before.style & WS_OVERLAPPEDWINDOW.0 as i32;
        unsafe {
            let style = GetWindowLongW(self.handle, GWL_STYLE);
            SetWindowLongW(self.handle, GWL_STYLE, style | frame);
            let _ = SetWindowPlacement(self.handle, &before.place);
            let _ = SetWindowPos(
                self.handle,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
            );
        }
    }

    pub fn minimized(&self) -> bool {
        unsafe { IsIconic(self.handle).as_bool() }
    }
    pub fn child(&self, id: u16) -> HWND {
        self.made(id).unwrap_or_else(|| self.make(id))
    }
    /// None for a table of `later` that nobody has needed yet.
    fn made(&self, id: u16) -> Option<HWND> {
        let child = self.children.borrow().get(&id).copied();
        debug_assert!(child.is_some() || self.later.borrow().contains_key(&id));
        child
    }
    fn is_table(&self, id: u16) -> bool {
        self.tables.borrow().contains(&id)
    }
    /// A table that `child` makes as soon as something needs it. Each one takes
    /// about 2 ms, and most pages of a window are never opened.
    pub fn later(&self, id: u16, make: impl Fn(&Window) -> Result<()> + 'static) {
        // For Tab it has the place that it would get now.
        let last = unsafe { GetWindow(self.handle, GW_CHILD) }
            .and_then(|first| unsafe { GetWindow(first, GW_HWNDLAST) });
        let before = last.map_or(0, |last| unsafe { GetDlgCtrlID(last) } as u16);
        let entry = (before, Box::new(make) as Maker);
        self.later.borrow_mut().insert(id, entry);
    }
    fn make(&self, id: u16) -> HWND {
        let entry = self.later.borrow_mut().remove(&id);
        let (before, make) = entry.expect("a control of this window");
        if make(self).is_err() {
            // Windows has no room for it. The next one who needs it tries again.
            self.later.borrow_mut().insert(id, (before, make));
            return HWND::default();
        }
        self.tab_after(id, before);
        self.child(id)
    }
    fn create(&self, id: u16, class: PCWSTR, style: WINDOW_STYLE, label: &str) -> Result<HWND> {
        let handle = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                &HSTRING::from(label),
                WS_CHILD | style,
                0,
                0,
                1,
                1,
                Some(self.handle),
                Some(HMENU(id as usize as *mut _)),
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?
        };
        self.children.borrow_mut().insert(id, handle);
        send(handle, WM_SETFONT, controls::font().0 as usize, 0);
        Ok(handle)
    }

    pub fn button(&mut self, id: u16, title: &str) -> Result<()> {
        self.create(
            id,
            w!("BUTTON"),
            WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
            title,
        )?;
        controls::button(
            id,
            Button {
                label: title.to_owned(),
                ..Default::default()
            },
        );
        Ok(())
    }

    // Create last so native controls remain above the drawing area.
    pub(super) fn canvas(&mut self, id: u16) -> Result<()> {
        self.create(
            id,
            w!("BUTTON"),
            WS_TABSTOP | WS_CLIPSIBLINGS | WINDOW_STYLE(BS_OWNERDRAW as u32),
            "",
        )?;
        controls::button(id, Button::default());
        Ok(())
    }

    pub fn draw_button(&self, id: u16, name: &str, button: Button) {
        // The page or the view that is open looks different, and is called so.
        let open = match (button.frame, button.sheet.as_deref()) {
            (Some(chrome::Face::Nav | chrome::Face::Tab | chrome::Face::Segment), _) => {
                Some(button.active)
            }
            (_, Some(controls::sheet::Sheet::Tab(open))) => Some(*open),
            _ => None,
        };
        if let Some(open) = open {
            let state = self.tr("selected", "вибрано");
            self.call(id, open.then(|| format!("{name}, {state}")));
        }
        let changed = controls::button(id, button);
        if Self::content(self.child(id)) != name {
            self.text(id, name);
        }
        if changed {
            self.repaint(id);
        }
    }

    pub fn label(&mut self, id: u16) -> Result<()> {
        self.create(
            id,
            w!("STATIC"),
            WINDOW_STYLE(SS_OWNERDRAW.0 | SS_NOPREFIX.0),
            "",
        )?;
        self.call_text(id);
        Ok(())
    }

    /// Windows takes a control that draws itself for a picture or a button,
    /// also when it only shows a text.
    pub(super) fn call_text(&self, id: u16) {
        if let Some(annotations) = &self.annotations {
            let (object, text) = (OBJID_CLIENT.0 as u32, ROLE_SYSTEM_STATICTEXT as i32);
            unsafe {
                let _ = annotations.SetHwndProp(
                    self.child(id),
                    object,
                    0,
                    PROPID_ACC_ROLE,
                    &text.into(),
                );
            }
        }
    }

    // The temporary sidebar covers an owner-data list. SS_NOTIFY makes
    // the gaps between fields receive clicks instead of passing them through.
    pub(super) fn panel_backing(&mut self, id: u16) -> Result<()> {
        self.create(
            id,
            w!("STATIC"),
            WS_CLIPSIBLINGS | WINDOW_STYLE(SS_OWNERDRAW.0 | SS_NOTIFY.0),
            "",
        )?;
        Ok(())
    }

    pub fn edit(&mut self, id: u16, name: Caption, preview: bool) -> Result<()> {
        let style = if preview {
            WINDOW_STYLE((ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL) as u32) | WS_VSCROLL
        } else {
            WINDOW_STYLE(ES_AUTOHSCROLL as u32)
        };
        self.input(id, name, preview, style)
    }

    /// A field with its digits at the end, right before what stands after it.
    pub fn number(&mut self, id: u16, name: Caption) -> Result<()> {
        let style = WINDOW_STYLE((ES_AUTOHSCROLL | ES_RIGHT) as u32);
        self.input(id, name, false, style)
    }

    fn input(&mut self, id: u16, name: Caption, preview: bool, style: WINDOW_STYLE) -> Result<()> {
        let handle = self.create(id, w!("EDIT"), style | WS_TABSTOP, "")?;
        self.edits.push(id);
        controls::edit(handle, id, preview);
        if preview {
            controls::dark_scroll(handle);
        }

        send(
            handle,
            EM_LIMITTEXT,
            if preview { 131072 } else { 32767 },
            0,
        );
        send(
            handle,
            EM_SETMARGINS,
            3, /* EC_LEFTMARGIN | EC_RIGHTMARGIN */
            (self.px(7) * 65537) as isize,
        );
        self.captions.edits.push((id, name, preview));
        self.edit_caption(id, name, preview);
        Ok(())
    }
    /// A read-only field for the text of a file.
    pub fn reader(&mut self, id: u16, name: Caption) -> Result<()> {
        unsafe {
            LoadLibraryExW(w!("Msftedit.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
        }
        let style = ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL | RichEdit::ES_NOOLEDRAGDROP as i32;
        // The text must not go under the native bar, which lies past the field.
        let style = style | RichEdit::ES_DISABLENOSCROLL as i32;
        let style = WINDOW_STYLE(style as u32) | WS_VSCROLL | WS_TABSTOP;
        let handle = self.create(id, w!("RICHEDIT50W"), style, "")?;
        self.edits.push(id);
        controls::edit(handle, id, true);
        controls::dark_scroll(handle);
        controls::reader::attach(handle);
        self.captions.edits.push((id, name, true));
        self.edit_caption(id, name, true);
        Ok(())
    }
    pub fn list(
        &self,
        id: u16,
        names: &'static [Caption],
        numeric: &'static [usize],
    ) -> Result<()> {
        let style = WINDOW_STYLE(LVS_REPORT | LVS_OWNERDATA | LVS_SINGLESEL | LVS_SHOWSELALWAYS);
        let style = if self.surface == Surface::Files {
            style | WS_CLIPSIBLINGS
        } else {
            style
        };
        let handle = self.create(id, WC_LISTVIEWW, style | WS_TABSTOP, "")?;
        self.tables.borrow_mut().push(id);
        send(handle, LVM_SETUNICODEFORMAT, 1, 0);
        send(
            handle,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            0,
            (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize,
        );
        controls::style_table(handle);
        self.captions.lists.borrow_mut().push((id, names, numeric));
        self.list_captions(id, names, numeric, true);
        controls::header_height(
            handle,
            if self.surface == Surface::Files {
                38
            } else {
                35
            },
        );
        Ok(())
    }
    pub fn tall_rows(&self, id: u16) {
        controls::tall_rows(self.child(id), id);
    }
    pub fn card_rows(&self, id: u16) {
        controls::card_rows(self.child(id), id);
    }
    /// Rounded down, or the columns together could be wider than the list and
    /// ask for a scroll bar.
    pub fn widths(&self, id: u16, widths: &[i32]) {
        for (n, &w) in widths.iter().enumerate() {
            let width = w.max(0) * self.dpi() as i32 / 96;
            send(self.child(id), LVM_SETCOLUMNWIDTH, n, width as isize);
        }
    }
    pub fn rows(&self, id: u16, rows: Rc<dyn Rows>, selected: Option<usize>, reveal: bool) {
        controls::table(
            self.child(id),
            id,
            rows,
            &controls::Selection::single(selected),
            reveal,
        );
    }
    pub fn selection(&self, id: u16) -> Option<usize> {
        self.made(id).and_then(controls::selected)
    }
    pub fn first_row(&self, id: u16) -> usize {
        controls::first_row(self.child(id))
    }
    pub fn over_rows(&self, id: u16) -> bool {
        controls::hovering(id) && controls::row_at_cursor(self.child(id)).is_some()
    }
    pub fn row_at(&self, id: u16, point: POINT) -> Option<usize> {
        controls::row_at(self.child(id), point)
    }
    pub fn row_anchor(&self, id: u16, row: Option<usize>) -> Option<POINT> {
        controls::row_anchor(self.child(id), row, self.px(12))
    }
    pub fn full_rows(&self, id: u16) -> usize {
        let hwnd = self.child(id);
        if let Some(grid) = controls::gallery::grid(hwnd) {
            return grid.page(hwnd);
        }
        send(hwnd, LVM_GETCOUNTPERPAGE, 0, 0).max(0) as usize
    }
    pub fn restore_first_row(&self, id: u16, row: usize) {
        controls::restore_first_row(self.child(id), row);
    }
    pub fn reveal_row(&self, id: u16, row: usize) {
        send(self.child(id), LVM_ENSUREVISIBLE, row, 0);
    }
    pub(super) fn row_visible(&self, id: u16, row: usize) -> bool {
        self.tab_stop(id) && controls::row_visible(self.child(id), row)
    }
    pub fn place(&self, id: u16, x: i32, y: i32, w: i32, h: i32) {
        if w <= 0 || h <= 0 {
            self.hide(id);
            return;
        }
        let d = self.dpi();
        let p = |a| pixels(a, d);
        let redraw_label = self.surface != Surface::Bar
            && chrome::position(
                id,
                RECT {
                    left: p(x),
                    top: p(y),
                    right: p(x + w),
                    bottom: p(y + h),
                },
            );
        unsafe {
            let _ = SetWindowPos(
                self.child(id),
                None,
                p(x),
                p(y),
                p(x + w) - p(x),
                p(y + h) - p(y),
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        if redraw_label {
            self.repaint(id);
        }
    }
    /// `place` for a control with round corners above others, which are seen
    /// beside its corners.
    pub fn place_over(&self, id: u16, [x, y, w, h]: [i32; 4], corner: i32) {
        if self.placed(id).is_none_or(|old| old[2..] != [w, h]) {
            let p = |v| self.px(v);
            let size = (p(x + w) - p(x), p(y + h) - p(y));
            crate::surface::halo::round(self.child(id), size, p(corner));
            let child = self.child(id).0 as isize;
            OVER.with_borrow_mut(|all| all.insert(child, p(corner) / 2 + 1));
        }
        self.place(id, x, y, w, h);
    }
    pub(super) fn hide_matching(&self, predicate: impl Fn(u16) -> bool) {
        for &id in self.children.borrow().keys() {
            if predicate(id) {
                self.hide(id);
            }
        }
    }
    /// Put a field over the name of a row and select its first `mark` units.
    pub fn edit_row(&self, id: u16, list: u16, row: usize, text: &str, mark: usize) -> bool {
        let table = self.child(list);
        let Some(r) = controls::begin_naming(table, self.child(id), row) else {
            return false;
        };
        let mut corners = [
            POINT {
                x: r.left,
                y: r.top,
            },
            POINT {
                x: r.right,
                y: r.bottom,
            },
        ];
        self.text(id, text);
        unsafe {
            MapWindowPoints(Some(table), Some(self.handle), &mut corners);
            let [from, to] = corners;
            let _ = SetWindowPos(
                self.child(id),
                None,
                from.x,
                from.y,
                to.x - from.x,
                to.y - from.y,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        self.focus(id);
        send(self.child(id), EM_SETSEL, 0, mark as isize);
        true
    }

    pub fn hide(&self, id: u16) {
        if let Some(child) = self.made(id) {
            let _ = unsafe { ShowWindow(child, SW_HIDE) };
        }
    }
    pub fn enabled(&self, id: u16) -> bool {
        unsafe { IsWindowEnabled(self.child(id)) }.as_bool()
    }
    pub fn enable(&self, id: u16, value: bool) {
        let child = self.child(id);
        if self.enabled(id) == value {
            return;
        }
        // The control draws itself at once, and it is asked again below.
        let set = || unsafe { EnableWindow(child, value) };
        let _ = if crate::surface::whole::drawn(child) {
            crate::surface::whole::hold(set)
        } else {
            set()
        };
        self.repaint(id);
    }
    /// A description for screen readers beside the name of a control.
    pub fn describe(&self, id: u16, text: Option<&'static str>) {
        let mut described = self.described.borrow_mut();
        if described.get(&id).copied() == text {
            return;
        }
        let Some(annotations) = &self.annotations else {
            return;
        };
        let (child, object) = (self.child(id), OBJID_CLIENT.0 as u32);
        let done = unsafe {
            match text {
                Some(text) => {
                    let text = HSTRING::from(text);
                    // Narrator asks for the second one.
                    annotations
                        .SetHwndPropStr(child, object, 0, PROPID_ACC_DESCRIPTION, &text)
                        .and_then(|()| {
                            let help = HelpText_Property_GUID;
                            annotations.SetHwndPropStr(child, object, 0, help, &text)
                        })
                }
                None => {
                    // Windows says that it forgets the second one, but keeps it.
                    let (help, none) = (HelpText_Property_GUID, HSTRING::new());
                    annotations
                        .SetHwndPropStr(child, object, 0, help, &none)
                        .and_then(|()| {
                            let old = [PROPID_ACC_DESCRIPTION];
                            annotations.ClearHwndProps(child, object, 0, &old)
                        })
                }
            }
        };
        if done.is_ok() {
            match text {
                Some(text) => described.insert(id, text),
                None => described.remove(&id),
            };
        }
    }
    #[cfg(test)]
    pub fn described(&self, id: u16) -> Option<&'static str> {
        self.described.borrow().get(&id).copied()
    }
    /// The next picture of the window is another page. Many controls draw
    /// themselves as soon as they get a text, the focus or another place, so
    /// the old page stays on the display until the new one is complete.
    pub fn turn_page(&self) {
        controls::drift::stop_all();
        let held = self.held();
        if held || unsafe { IsWindowVisible(self.handle) }.as_bool() {
            if !held {
                self.display.replace(self.on_display());
            }
            self.turned.set(true);
            tasks::hold(self.handle, true);
            send(self.handle, WM_SETREDRAW, 0, 0);
        }
    }

    /// `turn_page` for a card in this place over the same page, which gets
    /// darker softly around it. No other page fades: two texts would lie one
    /// over the other for a moment.
    pub fn card_comes(&self, card: RECT) {
        self.turn_page();
        self.soft.set(Some(Card::Comes(card)));
    }

    /// `turn_page` for whatever was under the card. It gets lighter softly.
    pub fn card_goes(&self) {
        self.turn_page();
        self.soft.set(Some(Card::Goes));
    }

    #[cfg(test)]
    pub fn conceal(&self) {
        let _ = unsafe { ShowWindow(self.handle, SW_HIDE) };
    }

    /// Shows the window on the desktop of its thread.
    #[cfg(test)]
    pub fn unhide(&self) {
        let _ = unsafe { ShowWindow(self.handle, SW_SHOWNOACTIVATE) };
    }

    #[cfg(test)]
    pub fn page_turned(&self) -> bool {
        self.show_page();
        self.turned.take()
    }

    fn release_page(&self) {
        self.display.take();
        if self.held() {
            tasks::hold(self.handle, false);
            send(self.handle, WM_SETREDRAW, 1, 0);
        }
    }

    fn held(&self) -> bool {
        tasks::held(self.handle)
    }

    /// Before anything that waits for the user, such as a menu.
    pub fn finish_page(&self) {
        if self.turned.take() {
            self.show_page();
        }
    }

    /// The page as it would be shown now, which changes nothing on display.
    pub(super) fn print_aside(&self, dc: HDC) {
        // The controls of a held window count as hidden.
        let held = self.held();
        let display = self.display.take();
        self.release_page();
        self.print(dc);
        if held {
            self.turn_page();
        }
        self.display.replace(display);
    }

    /// Windows prints the lowest control last, over those that lie on it.
    fn print(&self, dc: HDC) {
        self.print_ground(dc);
        let before = GROUND.replace(dc);
        for child in self.stacked().into_iter().rev() {
            let r = self.place_of(child);
            if unsafe { RectVisible(dc, &r) }.as_bool() {
                print_child(dc, child, r);
            }
        }
        GROUND.set(before);
    }

    fn print_ground(&self, dc: HDC) {
        // Not WM_PRINT, which cuts it to the size that the window has now.
        send(self.handle, WM_ERASEBKGND, dc.0 as usize, 0);
    }

    /// All controls, the highest first. Tab goes in the same order.
    fn children(&self) -> impl Iterator<Item = HWND> {
        let next = |child: &HWND| unsafe { GetWindow(*child, GW_HWNDNEXT) }.ok();
        let first = unsafe { GetWindow(self.handle, GW_CHILD) }.ok();
        std::iter::successors(first, next)
    }

    /// The visible controls, the highest first.
    fn stacked(&self) -> Vec<HWND> {
        self.children()
            .filter(|child| unsafe { IsWindowVisible(*child) }.as_bool())
            .collect()
    }

    fn place_of(&self, child: HWND) -> RECT {
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(child, &mut r);
            let mut at = [POINT {
                x: r.left,
                y: r.top,
            }];
            MapWindowPoints(None, Some(self.handle), &mut at);
            let _ = OffsetRect(&mut r, at[0].x - r.left, at[0].y - r.top);
        }
        r
    }

    /// What the display shows of the window.
    #[cfg(test)]
    fn photo(&self, size: (i32, i32)) -> Vec<u32> {
        unsafe {
            let target = GetDCEx(Some(self.handle), None, DCX_CACHE);
            let bits = pixels_of(target, size);
            ReleaseDC(Some(self.handle), target);
            bits
        }
    }

    /// The controls that show something else on the display than after a page
    /// that is drawn whole. What waits is painted first.
    #[cfg(test)]
    pub fn stale(&self) -> Vec<u16> {
        let now = RDW_UPDATENOW | RDW_ALLCHILDREN;
        let _ = unsafe { RedrawWindow(Some(self.handle), None, None, now) };
        let r = client(self.handle);
        let size = (r.right, r.bottom);
        let shown = self.photo(size);
        self.display.take();
        self.show_page();
        let whole = self.photo(size);
        // A list moves its pictures when it scrolls. Drawn at another place their
        // curves are up to this many steps of a colour darker.
        let one_curve = 3;
        let mut above = Vec::new();
        let mut stale = Vec::new();
        for child in self.stacked().into_iter().chain([self.handle]) {
            let place = if child == self.handle {
                r
            } else {
                self.place_of(child)
            };
            let mut part = RECT::default();
            if unsafe { IntersectRect(&mut part, &place, &r) }.as_bool()
                && unlike((&shown, &whole), size.0, (part, &above), one_curve) > 2
            {
                stale.push(unsafe { GetDlgCtrlID(child) } as u16);
            }
            above.push(part);
        }
        stale
    }

    /// The controls that look different on the display after a new page than
    /// after Windows has drawn everything again, outside of the controls that
    /// lie on them. The window has to be shown on a desktop of the test.
    #[cfg(test)]
    pub fn covered(&self) -> Vec<u16> {
        let mut client = RECT::default();
        unsafe { GetClientRect(self.handle, &mut client) }.unwrap();
        let (w, h) = (client.right, client.bottom);
        let photo = || self.photo((w, h));
        // Windows starts the dots of a focus frame at another pixel for every
        // painted part, and shows the frame only after a key was pressed.
        let hide = (UISF_HIDEFOCUS << 16 | UIS_SET) as usize;
        send(self.handle, WM_CHANGEUISTATE, hide, 0);
        self.turned.take();
        self.show_page();
        let page = photo();
        let draw = || {
            let again = RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW;
            let _ = unsafe { RedrawWindow(Some(self.handle), None, None, again) };
            photo()
        };
        // In high contrast Windows draws the rows, and about every tenth picture
        // of the hardware has two pixels with a wrong bit. They are right in the
        // buffer of the list. What is really missing is missing every time.
        // The highest byte of a pixel is not shown.
        let same = |usual: &[u32]| usual.iter().zip(&page).all(|(a, b)| (a ^ b) << 8 == 0);
        let mut usual = draw();
        for _ in 0..3 {
            if !same(&usual) {
                usual = draw();
            }
        }
        // While a border is dragged the second page has the kept pictures of the
        // controls, see `control`. The steps of a colour may be rounded there.
        chrome::drag(self.handle, true);
        AHEAD.set(Some((w, h)));
        let [drawn, kept, direct] = [false, false, true].map(|direct| {
            let page = Picture::new((w, h)).unwrap();
            if direct {
                crate::ink::onto(&page.stage, || self.print(page.dc()));
            } else {
                self.print(page.dc());
            }
            pixels_of(page.dc(), (w, h))
        });
        AHEAD.set(None);
        chrome::drag(self.handle, false);
        let mut above: Vec<RECT> = Vec::new();
        let mut covered = Vec::new();
        // The ground of the window comes last.
        for child in self.stacked().into_iter().chain([self.handle]) {
            let own = child == self.handle;
            let mut r = if own { client } else { self.place_of(child) };
            if !unsafe { IntersectRect(&mut r, &r.clone(), &client) }.as_bool() {
                continue;
            }
            let differ =
                |one: &[u32], two: &[u32], slack| unlike((one, two), w, (r, &above), slack);
            // The quick way to a page rounds the place of a letter in another way,
            // so one can be a part of a pixel further.
            let one_letter = 40;
            // A curve of a picture can be some steps of a colour darker in a pixel
            // when it is drawn at another place of a bitmap: 9 were measured at
            // the leaf of a process that saves energy.
            let one_curve = 2;
            if differ(&page, &usual, 12) > 0
                || differ(&page, &usual, 0) > one_curve
                || differ(&drawn, &kept, 1) > one_curve
                || differ(&kept, &direct, 4) > one_letter
            {
                covered.push(unsafe { GetDlgCtrlID(child) } as u16);
            }
            above.push(r);
        }
        covered
    }

    /// None where the whole page has to be drawn again.
    fn on_display(&self) -> Option<Display> {
        // The bar has a ground of its own. While a border or the window is moved
        // the glass is a copy. A page for the next size is not on display yet.
        let waits = NEXT.with_borrow(Option::is_some);
        let moves = waits || ahead() || chrome::dragged();
        if self.surface == Surface::Bar || moves || self.minimized() {
            return None;
        }
        let base = chrome::base()?;
        let area = client(self.handle);
        let mut waits = Vec::new();
        let mut wait = |hwnd, (x, y)| {
            let mut r = RECT::default();
            unsafe {
                if GetUpdateRect(hwnd, Some(&mut r), false).as_bool() {
                    let _ = OffsetRect(&mut r, x, y);
                    waits.push(r);
                }
            }
        };
        wait(self.handle, (0, 0));
        let look = |child| {
            let r = self.place_of(child);
            wait(child, (r.left, r.top));
            (child, r, controls::seen(child))
        };
        let controls = self.stacked().into_iter().map(look).collect();
        Some(Display {
            size: (area.right, area.bottom),
            base,
            controls,
            waits,
        })
    }

    /// Where the page can look different from what the display shows. None is
    /// everywhere. A control that is not known by all that it is drawn from
    /// counts as another one.
    fn changed(&self, before: Display) -> Option<Vec<RECT>> {
        let now = self.on_display()?;
        if (now.size, &now.base) != (before.size, &before.base) {
            return None;
        }
        let mut parts = before.waits;
        parts.extend(now.waits);
        let old = before.controls.into_iter().enumerate();
        let mut old: HashMap<_, _> = old
            .map(|(n, (child, r, seen))| (child.0, (n, r, seen)))
            .collect();
        let mut above = 0;
        for (child, r, seen) in now.controls {
            let Some((n, place, look)) = old.remove(&child.0) else {
                parts.push(r);
                continue;
            };
            // Another one lies on top now.
            if n < above {
                return None;
            }
            above = n;
            if seen.is_none() || (place, look) != (r, seen) {
                parts.extend([place, r]);
            }
        }
        parts.extend(old.into_values().map(|gone| gone.1));
        Some(parts)
    }

    /// Controls draw one after another, which takes several frames of the
    /// display. A new page is drawn aside and appears at once, and only where it
    /// has changed. Without memory for it WM_PAINT draws the controls one by one.
    fn show_page(&self) {
        let display = self.display.take().filter(|_| self.held());
        self.release_page();
        let soft = self.soft.take();
        if self.minimized() {
            return;
        }
        let r = client(self.handle);
        let mut next = RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN;
        if let Some(page) = Picture::new((r.right, r.bottom)) {
            if AHEAD.get().is_some() {
                // Faster, but a letter can be a part of a pixel further.
                crate::ink::onto(&page.stage, || self.print(page.dc()));
                NEXT.set(Some(page));
                LATE.set(false);
                return;
            }
            // A picture for the way needs all of it.
            let display = display.filter(|_| soft.is_none());
            let part = display.and_then(|before| self.changed(before));
            let part = part.map(|parts| region(&parts));
            let part = part.as_deref().copied();
            unsafe { SelectClipRgn(page.dc(), part) };
            self.print(page.dc());
            match soft {
                Some(Card::Comes(area)) => {
                    let diameter = pixels(crate::theme::corner::SHEET, self.dpi());
                    halo::dissolve_around(self.handle, halo::Shape { area, diameter });
                }
                Some(Card::Goes) => {
                    if let Some(dark) = chrome::dimmed(page.dc(), page.size) {
                        halo::dissolve_from(self.handle, dark.destination());
                    }
                }
                None => {}
            }
            if page.show(self.handle, part) {
                next = RDW_VALIDATE | RDW_ALLCHILDREN;
            }
            if soft.is_some() {
                halo::dissolved(self.handle);
            }
        }
        let _ = unsafe { RedrawWindow(Some(self.handle), None, None, next) };
    }

    pub fn repaint(&self, id: u16) {
        if let Some(child) = self.made(id) {
            let _ = unsafe { InvalidateRect(Some(child), None, false) };
        }
    }
    pub fn set_tab_stop(&self, id: u16, active: bool) {
        let hwnd = self.child(id);
        unsafe {
            let old = GetWindowLongW(hwnd, GWL_STYLE);
            let mask = WS_TABSTOP.0 as i32;
            let new = if active { old | mask } else { old & !mask };
            if old != new {
                SetWindowLongW(hwnd, GWL_STYLE, new);
            }
        }
    }
    pub fn tab_stop(&self, id: u16) -> bool {
        let Some(child) = self.made(id) else {
            return false;
        };
        let style = WINDOW_STYLE(unsafe { GetWindowLongW(child, GWL_STYLE) } as u32);
        style.contains(WS_VISIBLE | WS_TABSTOP) && !style.contains(WS_DISABLED)
    }
    /// Whether a visible control cannot be used now.
    pub fn switched_off(&self, id: u16) -> bool {
        let style = WINDOW_STYLE(unsafe { GetWindowLongW(self.child(id), GWL_STYLE) } as u32);
        style.contains(WS_VISIBLE | WS_DISABLED)
    }
    /// The window itself gets the messages above a button that is switched off.
    pub fn off_at(&self, mut pt: POINT) -> Option<u16> {
        unsafe {
            if !ScreenToClient(self.handle, &mut pt).as_bool() {
                return None;
            }
            let child = ChildWindowFromPointEx(self.handle, pt, CWP_SKIPINVISIBLE);
            (!child.is_invalid() && child != self.handle && !IsWindowEnabled(child).as_bool())
                .then(|| GetDlgCtrlID(child) as u16)
        }
    }
    /// A narrow button has only a picture, so its name needs a hint.
    pub fn wordless(&self, id: u16) -> bool {
        controls::is_button(id) && self.placed(id).is_some_and(|[_, _, w, _]| w <= 40)
    }
    /// Everything that Tab stops at, in its order.
    pub fn stops(&self) -> Vec<u16> {
        let ids = self
            .children()
            .map(|child| unsafe { GetDlgCtrlID(child) } as u16);
        ids.filter(|id| self.tab_stop(*id)).collect()
    }
    /// Lets Tab go on from one control to the other.
    pub fn tab_after(&self, id: u16, before: u16) {
        let (child, before) = (self.child(id), self.child(before));
        unsafe {
            if GetWindow(before, GW_HWNDNEXT).ok() != Some(child) {
                let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                let _ = SetWindowPos(child, Some(before), 0, 0, 0, 0, keep);
            }
        }
    }
    /// Lets Tab go through controls of one column as they stand on the screen:
    /// from top to bottom, and from left to right in a row.
    pub fn tab_by_place(&self, ids: impl IntoIterator<Item = u16>) {
        let mut all: Vec<_> = ids
            .into_iter()
            .filter_map(|id| Some((id, self.placed(id)?)))
            .collect();
        let middle = |[_, y, _, h]: [i32; 4]| y + h / 2;
        all.sort_by_key(|(_, at)| middle(*at));
        for row in all.chunk_by_mut(|(_, a), (_, b)| middle(*b) < a[1] + a[3]) {
            row.sort_by_key(|(_, at)| at[0]);
        }
        let order: Vec<_> = all.into_iter().map(|(id, _)| id).collect();
        let now = self
            .children()
            .map(|child| unsafe { GetDlgCtrlID(child) } as u16);
        if now
            .filter(|id| order.contains(id))
            .ne(order.iter().copied())
        {
            for pair in order.windows(2) {
                self.tab_after(pair[1], pair[0]);
            }
        }
    }
    pub fn focus(&self, id: u16) {
        unsafe {
            if self.held() || IsWindowVisible(self.handle).as_bool() {
                let _ = SetFocus(Some(self.child(id)));
            }
        }
    }
    pub fn select_all(&self, id: u16) {
        self.focus(id);
        send(self.child(id), EM_SETSEL, 0, -1);
    }
    pub fn focused(&self) -> u16 {
        unsafe { GetDlgCtrlID(GetFocus()) as u16 }
    }
    pub fn text(&self, id: u16, text: &str) {
        let h = if id == 0 { self.handle } else { self.child(id) };
        // Windows draws a control at once for every new text. A layout sets
        // dozens of them, mostly the same ones, and would hold the window.
        if !self.edits.contains(&id) && Self::content(h) == text {
            if id != 0 {
                self.repaint(id);
            }
            return;
        }
        let set = || unsafe { SetWindowTextW(h, &HSTRING::from(text)) };
        if id != 0 && crate::surface::whole::drawn(h) {
            // It waits for the others that change now, and is drawn once.
            let _ = crate::surface::whole::hold(set);
            return self.repaint(id);
        }
        let _ = set();
    }
    pub fn value(&self, id: u16) -> String {
        Self::content(self.child(id))
    }
    pub fn content(h: HWND) -> String {
        unsafe {
            let len = GetWindowTextLengthW(h).clamp(0, 131072);
            let mut buf = vec![0; len as usize + 1];
            let actual = GetWindowTextW(h, &mut buf);
            String::from_utf16_lossy(&buf[..actual as usize])
        }
    }
    pub fn timer(&self, id: usize, ms: u32) {
        self.try_timer(id, ms);
    }
    pub fn try_timer(&self, id: usize, ms: u32) -> bool {
        unsafe { SetTimer(Some(self.handle), id, ms, None) != 0 }
    }
    pub fn stop_timer(&self, id: usize) {
        unsafe {
            let _ = KillTimer(Some(self.handle), id);
        }
    }
    /// The first line of `text` is the question. `action` names the answer.
    pub fn confirm_action(&self, text: &str, action: &str, danger: bool) -> bool {
        let mark = if danger {
            Mark::Warning
        } else {
            Mark::Question
        };
        self.confirm(text, action, danger, mark)
    }
    /// The same question before files go away for good.
    pub fn confirm_erase(&self, text: &str, action: &str) -> bool {
        self.confirm(text, action, true, Mark::Erase)
    }
    fn confirm(&self, text: &str, action: &str, danger: bool, mark: Mark) -> bool {
        self.finish_page();
        #[cfg(test)]
        if message::tests::agreed(self.handle, text) {
            return true;
        }
        if cfg!(test) || !unsafe { IsWindowVisible(self.handle) }.as_bool() {
            return false;
        }
        let (title, body) = message::split(text)
            .unwrap_or((self.tr("Please confirm", "Потрібне підтвердження"), text));
        message::show(
            Some(self.handle),
            &Message {
                title,
                body,
                note: "",
                mark,
                action: Some(message::Action {
                    label: action,
                    danger,
                }),
                dismiss: self.tr("Cancel", "Скасувати"),
            },
        )
    }

    /// Why Windows refused, for a sentence about it.
    pub fn why(&self, error: &io::Error) -> String {
        message::reason(error, self.uk())
    }
    /// A title, some lines and what follows from them. The action is one step
    /// that can help.
    pub fn explain(&self, (title, body, note): (&str, &str, &str), action: Option<&str>) -> bool {
        self.finish_page();
        if cfg!(test) {
            return false;
        }
        message::show(
            Some(self.handle),
            &Message {
                title,
                body,
                note,
                mark: Mark::Information,
                action: action.map(|label| message::Action {
                    label,
                    danger: false,
                }),
                dismiss: self.tr("Close", "Закрити"),
            },
        )
    }

    pub fn error(&self, text: &str) {
        if cfg!(test) {
            return;
        }
        let (title, body) = message::split(text).unwrap_or((
            self.tr("This did not work", "Не вдалося виконати дію"),
            text,
        ));
        message::show(
            Some(self.handle),
            &Message {
                title,
                body,
                note: "",
                mark: Mark::Warning,
                action: None,
                dismiss: "OK",
            },
        );
    }
    pub fn close(&self) {
        emit(Event::Close);
    }

    #[cfg(test)]
    pub(super) fn take_events(&self) -> Vec<Event> {
        EVENTS.take()
    }

    pub(super) fn keyboard(&self, screen: &mut impl Screen, msg: &MSG) -> bool {
        let key = VIRTUAL_KEY(msg.wParam.0 as u16);
        let id = self.focused();
        if controls::composing(id) {
            return false;
        }
        let mods = Modifiers::current();
        if key == VK_A && self.edits.contains(&id) && mods.ctrl && !mods.alt && !mods.shift {
            self.select_all(id);
            return true;
        }
        let repeated = msg.lParam.0 & (1 << 30) != 0;
        if repeated && matches!(key, VK_RETURN | VK_ESCAPE | VK_F5)
            || (repeated && key == VK_DELETE && self.surface == Surface::Files && !self.writes(id))
            || (repeated && key == VK_SPACE && !self.edits.contains(&id))
            || (repeated && mods.ctrl && !mods.alt && self.once(key, id))
        {
            return true;
        }
        if screen.key_with_modifiers(self, key, id, mods) {
            return true;
        }
        // Keyboards have such keys, and the programs of some mice send them.
        if self.surface != Surface::Bar && matches!(key, VK_BROWSER_BACK | VK_BROWSER_FORWARD) {
            if !repeated {
                emit(Event::Travel(key == VK_BROWSER_BACK, None));
            }
            return true;
        }
        if key == VK_TAB && !mods.ctrl && !mods.alt {
            unsafe {
                if let Ok(next) = GetNextDlgTabItem(self.handle, Some(GetFocus()), mods.shift) {
                    let _ = SetFocus(Some(next));
                }
            }
            return true;
        }
        if key == VK_RETURN && id != 0 && !self.edits.contains(&id) && !self.is_table(id) {
            let handle = self.children.borrow().get(&id).copied();
            if let Some(handle) = handle.filter(|_| !repeated) {
                send(handle, BM_CLICK, 0, 0);
            }
            return true;
        }
        false
    }

    /// A held Ctrl+N would open a window with every repeat, and Ctrl+V would
    /// paste again. In a field Windows repeats what changes its text.
    fn once(&self, key: VIRTUAL_KEY, id: u16) -> bool {
        (VK_A.0..=VK_Z.0).contains(&key.0)
            && !(self.writes(id) && matches!(key, VK_V | VK_Y | VK_Z))
    }

    /// A field whose text can be changed.
    fn writes(&self, id: u16) -> bool {
        let style = || unsafe { GetWindowLongPtrW(self.child(id), GWL_STYLE) };
        self.edits.contains(&id) && style() & ES_READONLY as isize == 0
    }

    fn focus_marks(&self, msg: &MSG) {
        let mouse = match msg.message {
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => true,
            WM_KEYDOWN | WM_SYSKEYDOWN
                if !matches!(
                    VIRTUAL_KEY(msg.wParam.0 as u16),
                    VK_CONTROL | VK_SHIFT | VK_MENU | VK_LWIN | VK_RWIN
                ) =>
            {
                false
            }
            _ => return,
        };
        if use_mouse(mouse) {
            unsafe {
                let focus = GetFocus();
                let _ = InvalidateRect(Some(focus), None, false);
                let header = HWND(send(focus, LVM_GETHEADER, 0, 0) as *mut _);
                if self.is_table(self.focused()) && !header.is_invalid() {
                    let _ = InvalidateRect(Some(header), None, false);
                }
            }
        }
    }

    /// The two buttons on the side of a mouse go back and forward, as in a
    /// browser when they are let go. During a drag they do nothing.
    fn side_button(&self, msg: &MSG) -> bool {
        if !matches!(msg.message, WM_XBUTTONUP | WM_NCXBUTTONUP) {
            return false;
        }
        // The panels of the bar are windows of their own.
        let ours = self.surface == Surface::Bar
            || msg.hwnd == self.handle
            || unsafe { IsChild(self.handle, msg.hwnd) }.as_bool();
        // On the title bar the same bits tell which part of it that is.
        let others = (MK_LBUTTON | MK_RBUTTON).0 as usize;
        let drags = msg.message == WM_XBUTTONUP && msg.wParam.0 & others != 0;
        if ours && !drags {
            let back = msg.wParam.0 >> 16 & 0xffff == usize::from(XBUTTON1);
            emit(Event::Travel(back, Some(msg.pt)));
        }
        ours
    }

    /// The whole frame of a field takes the presses for its text, which is
    /// lower than the frame.
    fn enter_field(&self, msg: &mut MSG) {
        let press = matches!(
            msg.message,
            WM_LBUTTONDOWN
                | WM_LBUTTONDBLCLK
                | WM_RBUTTONDOWN
                | WM_RBUTTONUP
                | WM_MBUTTONDOWN
                | WM_MBUTTONDBLCLK
                | WM_MBUTTONUP
        );
        if msg.message == WM_MOUSELEAVE {
            let mut at = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut at);
                let _ = ScreenToClient(self.handle, &mut at);
            }
            // From the text the mouse can come to the frame around it.
            if chrome::field_at(self.handle, at).is_none() {
                controls::address::follow(None);
            }
        }
        if !press && msg.message != WM_MOUSEMOVE {
            return;
        }
        let mut at = POINT {
            x: i32::from(msg.lParam.0 as i16),
            y: i32::from((msg.lParam.0 >> 16) as i16),
        };
        let field = (msg.hwnd == self.handle)
            .then(|| chrome::field_at(self.handle, at))
            .flatten();
        if let Some(field) = field {
            let mut area = RECT::default();
            unsafe {
                MapWindowPoints(
                    Some(self.handle),
                    Some(field),
                    std::slice::from_mut(&mut at),
                );
                let _ = GetClientRect(field, &mut area);
            }
            at.x = at.x.clamp(0, (area.right - 1).max(0));
            at.y = at.y.clamp(0, (area.bottom - 1).max(0));
        }
        if !press {
            controls::address::follow(Some((field.unwrap_or(msg.hwnd), at.x)));
        } else if let Some(field) = field {
            msg.hwnd = field;
            msg.lParam = LPARAM((at.y << 16 | at.x & 0xffff) as isize);
        }
    }

    /// Two quick presses on a button of the bar, or on one that is made for
    /// it, are two presses and no double click.
    pub(super) fn pressed_again(&self, screen: &impl Screen, msg: &MSG) -> bool {
        msg.message == WM_LBUTTONDBLCLK
            && unsafe {
                (self.surface == Surface::Bar
                    || GetParent(msg.hwnd).is_ok_and(|parent| parent == self.handle)
                        && screen.repeats(GetDlgCtrlID(msg.hwnd) as u16))
                    && SendMessageW(msg.hwnd, WM_GETDLGCODE, None, None).0 as u32 & DLGC_BUTTON != 0
            }
    }

    /// True when the window has to close.
    pub(super) fn deliver(&self, screen: &mut impl Screen, event: Event) -> Result<bool> {
        match event {
            Event::Close => {
                self.release_page();
                self.save_placement();
                // Unfinished file operations may take a while.
                if self.surface != Surface::Bar {
                    let _ = unsafe { ShowWindow(self.handle, SW_HIDE) };
                }
                return Ok(screen.close(self));
            }
            Event::SessionEnds => {
                self.save_placement();
                screen.event(self, Event::SessionEnds)?;
            }
            Event::Drag(data) => self.drag(screen, &data)?,
            Event::Change(id) if controls::composing(id) => {}
            Event::Button(id) if self.surface != Surface::Bar && chrome::action(self, id) => {}
            Event::Preferences => {
                if let Some(next) = Preferences::read()
                    && self.apply_preferences(next)
                {
                    if self.surface == Surface::Bar {
                        self.anchor()?;
                        // The layout below is for the new height too.
                        self.resized();
                    }
                    screen.event(self, Event::Preferences)?;
                    screen.event(self, Event::Layout)?;
                }
            }
            Event::Context(chrome::APP, point) => chrome::menu(self, point),
            Event::EdgeChanged => self.anchor()?,
            Event::Glass => {
                // The page that is being made needs it everywhere.
                self.display.take();
                chrome::relit(self.handle)
            }
            Event::Timer(EDGE_AGAIN) => match self.edge.get() {
                Edge::Wanted => self.reserve(),
                Edge::Reserved(strip) => {
                    if !self.edge_holds(strip) {
                        self.edge.set(Edge::Reserved(UNSET));
                        self.anchor()?;
                    }
                    if self.edge.get() != Edge::Reserved(UNSET) {
                        self.stop_timer(EDGE_AGAIN);
                    }
                }
                Edge::Off => self.stop_timer(EDGE_AGAIN),
            },
            Event::ShellRestarted => {
                // Explorer forgot both registrations.
                self.reserve();
                if self.primary() {
                    self.watch_windows();
                }
            }
            Event::Theme => {
                self.reset_theme();
                if self.text.is_some() && self.surface != Surface::Bar {
                    self.grow_to_least();
                }
                if self.filled() {
                    self.fill_again();
                }
                if self.surface == Surface::Bar {
                    self.anchor()?;
                    screen.event(self, Event::Displays)?;
                }
                screen.event(self, Event::Layout)?;
            }
            other => screen.event(self, other)?,
        }
        Ok(false)
    }

    fn drag(&self, screen: &mut impl Screen, data: &IDataObject) -> Result<()> {
        let allowed = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        self.alongside(screen, || {
            // The receiving program performs the work and never asks us to delete.
            let _ = unsafe { SHDoDragDrop(Some(self.handle), data, None, allowed) };
        })
    }

    /// Handles events also while `run` stays in a loop of Windows.
    fn alongside(&self, screen: &mut impl Screen, run: impl FnOnce()) -> Result<()> {
        let now = |event: &Event| !matches!(event, Event::Close | Event::Drag(_));
        self.along(screen, now, run)
    }

    fn along(
        &self,
        screen: &mut impl Screen,
        now: impl Fn(&Event) -> bool,
        run: impl FnOnce(),
    ) -> Result<()> {
        let mut later = Vec::new();
        let mut outcome = Ok(());
        let mut work = || {
            for event in EVENTS.take() {
                if outcome.is_err() || !now(&event) {
                    later.push(event);
                } else {
                    outcome = self.deliver(screen, event).map(drop);
                }
            }
            self.finish_page();
        };
        drag_with(&mut work, run);
        LATE.set(true);
        later.into_iter().for_each(emit);
        outcome
    }

    /// The layout for the first picture. It answers every size that the window
    /// has had while it was being made.
    fn first_layout(&self, screen: &mut impl Screen) -> Result<()> {
        let mut r = RECT::default();
        unsafe { GetClientRect(self.handle, &mut r)? };
        let size = (r.bottom as isize) << 16 | r.right as isize;
        LAID.set(Some((SIZE_RESTORED as usize, size)));
        self.resized();
        screen.event(self, Event::Layout)
    }

    /// Whether a new size waits for its layout. The caller makes it.
    fn resized(&self) -> bool {
        EVENTS.with_borrow_mut(|q| {
            let all = q.len();
            q.retain(|e| !matches!(e, Event::Layout));
            q.len() < all
        })
    }

    pub fn pump(&self, screen: &mut impl Screen, initial: u16) -> Result<()> {
        use_mouse(true);
        live::first(self.handle);
        self.first_layout(screen)?;
        let mut laid = Ok(());
        crate::surface::halo::reveal(self.handle, || unsafe {
            let _ = ShowWindow(
                self.handle,
                if self.surface == Surface::Bar {
                    SW_SHOWNOACTIVATE
                } else if self.maximized.get() {
                    SW_SHOWMAXIMIZED
                } else {
                    SW_SHOW
                },
            );
            if self.surface != Surface::Bar {
                let _ = SetForegroundWindow(self.handle);
                self.focus(initial);
            }
            // A maximized window has its size only now. It is painted next.
            if self.resized() {
                laid = screen.event(self, Event::Layout);
                self.turned.set(false);
                self.release_page();
            }
        });
        live::stir();
        laid?;
        loop {
            loop {
                let batch = EVENTS.take();
                if batch.is_empty() {
                    break;
                }
                for event in batch {
                    // These can open a question or a menu, which would wait
                    // over a window that draws nothing.
                    let asks = matches!(
                        event,
                        Event::Button(_)
                            | Event::Travel(..)
                            | Event::Open(..)
                            | Event::Context(..)
                            | Event::Drag(_)
                    );
                    if asks {
                        self.finish_page();
                    }
                    if self.deliver(screen, event)? {
                        return Ok(());
                    }
                }
            }
            self.finish_page();
            let mut msg = MSG::default();
            unsafe {
                if controls::selection_busy()
                    && !PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE).as_bool()
                {
                    controls::advance_selection();
                    continue;
                }
                let mut got = 0;
                let mut wait = || got = GetMessageW(&mut msg, None, 0, 0).0;
                if self.surface == Surface::Bar {
                    wait();
                } else {
                    // Snapping comes from another process during the wait, and
                    // after the end of a session nothing else comes.
                    let now = |event: &Event| matches!(event, Event::Layout | Event::SessionEnds);
                    self.along(screen, now, wait)?;
                }
                match got {
                    -1 => return Err(Error::from_thread()),
                    0 => return Ok(()),
                    _ => {}
                }
                if self.surface == Surface::Files && new_day(GetLocalTime().wDay) {
                    emit(Event::Layout);
                }
                if self.pressed_again(screen, &msg) {
                    msg.message = WM_LBUTTONDOWN;
                }
                if self.side_button(&msg) {
                    continue;
                }
                self.enter_field(&mut msg);
                self.focus_marks(&msg);
                if matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN) && self.keyboard(screen, &msg)
                {
                    continue;
                }
                if self.surface != Surface::Bar
                    && matches!(
                        msg.message,
                        WM_MOUSEWHEEL
                            | WM_MOUSEHWHEEL
                            | WM_LBUTTONDBLCLK
                            | WM_MBUTTONDBLCLK
                            | WM_RBUTTONDBLCLK
                            | WM_RBUTTONDOWN
                    )
                {
                    screen.event(self, Event::Dismiss(msg.hwnd))?;
                }
                if matches!(
                    msg.message,
                    WM_MOUSEMOVE
                        | WM_MOUSELEAVE
                        | WM_LBUTTONDOWN
                        | WM_LBUTTONUP
                        | WM_RBUTTONDOWN
                        | WM_RBUTTONUP
                        | WM_RBUTTONDBLCLK
                        | WM_MBUTTONDOWN
                        | WM_MBUTTONUP
                ) || (self.surface == Surface::Files
                    && matches!(
                        msg.message,
                        WM_LBUTTONDBLCLK | WM_MBUTTONDBLCLK | WM_MOUSEWHEEL
                    ))
                {
                    let id = if msg.hwnd == self.handle {
                        0
                    } else {
                        GetDlgCtrlID(msg.hwnd) as u16
                    };
                    if screen.filter_pointer(self, id, &msg) {
                        continue;
                    }
                    if msg.message == WM_MOUSELEAVE {
                        if controls::leave(id) && self.children.borrow().contains_key(&id) {
                            self.repaint(id);
                        }
                    } else if msg.message != WM_MOUSEWHEEL {
                        let old = controls::hover(id);
                        if old != id {
                            if id != 0 {
                                let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                                    dwFlags: TME_LEAVE,
                                    hwndTrack: msg.hwnd,
                                    dwHoverTime: 0,
                                });
                            }
                            for v in [old, id] {
                                if self.children.borrow().contains_key(&v) {
                                    self.repaint(v);
                                }
                            }
                        }
                    }
                    screen.pointer(self, id, msg.message);
                    let row = (msg.message == WM_MOUSEMOVE && self.is_table(id))
                        .then(|| controls::row_at_cursor(msg.hwnd))
                        .flatten();
                    if matches!(msg.message, WM_MOUSEMOVE | WM_MOUSELEAVE) {
                        controls::hot_row(self.handle, row.map(|row| (id, row)));
                    }
                }
                // A modifier alone does not change selection. In particular,
                // Ctrl+A can replace an unfinished batch without waiting.
                if controls::selection_busy()
                    && match msg.message {
                        WM_KEYDOWN | WM_SYSKEYDOWN => !matches!(
                            VIRTUAL_KEY(msg.wParam.0 as u16),
                            VK_CONTROL | VK_SHIFT | VK_MENU
                        ),
                        WM_CHAR | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN
                        | WM_RBUTTONDBLCLK => true,
                        _ => false,
                    }
                {
                    controls::finish_selection(msg.hwnd);
                }
                let _ = TranslateMessage(&msg);
                // Windows returns from these only when the frame is let go.
                if msg.hwnd == self.handle
                    && matches!(
                        msg.message,
                        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK | WM_SYSCOMMAND
                    )
                {
                    self.alongside(screen, || {
                        DispatchMessageW(&msg);
                    })?;
                } else {
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        #[cfg(test)]
        self.check_grounds();
        let marks = [ICON_SMALL, ICON_BIG].map(|n| send(self.handle, WM_GETICON, n as usize, 0));
        unsafe {
            if let Some(annotations) = &self.annotations {
                let all = [
                    PROPID_ACC_NAME,
                    PROPID_ACC_DESCRIPTION,
                    HelpText_Property_GUID,
                    PROPID_ACC_ROLE,
                ];
                for &child in self.children.borrow().values() {
                    let _ = annotations.ClearHwndProps(child, OBJID_CLIENT.0 as u32, 0, &all);
                }
            }
            self.release_edge();
            let _ = DestroyWindow(self.handle);
            for mark in marks.into_iter().filter(|&mark| mark != 0) {
                let _ = DestroyIcon(HICON(mark as *mut _));
            }
        }
        if self.surface != Surface::Bar {
            chrome::reset();
        }
        controls::clear();
        let _ = EVENTS.take();
    }
}

#[cfg(test)]
mod lifetime_tests {
    use super::*;

    #[test]
    fn a_window_has_its_mark_in_both_sizes() -> Result<()> {
        for surface in [Surface::Manager, Surface::Files] {
            let win = Window::isolated(surface)?;
            for size in [ICON_SMALL, ICON_BIG] {
                assert_ne!(send(win.handle, WM_GETICON, size as usize, 0), 0);
            }
        }
        Ok(())
    }

    #[test]
    fn a_side_button_of_the_mouse_is_one_step_when_it_is_let_go() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.edit(101, ("Search", "Пошук"), false)?;
        let _ = EVENTS.take();
        let press = |hwnd, message, button: u16| {
            let taken = win.side_button(&MSG {
                hwnd,
                message,
                wParam: WPARAM(usize::from(button) << 16),
                ..Default::default()
            });
            let steps = EVENTS.take().into_iter().map(|e| match e {
                Event::Travel(back, Some(_)) => back,
                _ => panic!("no step"),
            });
            (taken, steps.collect::<Vec<_>>())
        };
        for hwnd in [win.handle, win.child(101)] {
            assert_eq!(press(hwnd, WM_XBUTTONDOWN, XBUTTON1), (false, vec![]));
            assert_eq!(press(hwnd, WM_XBUTTONUP, XBUTTON1), (true, vec![true]));
            assert_eq!(press(hwnd, WM_XBUTTONUP, XBUTTON2), (true, vec![false]));
        }
        // The title bar reports it in its own way.
        assert_eq!(
            press(win.handle, WM_NCXBUTTONUP, XBUTTON1),
            (true, vec![true])
        );
        // The left button still drags something.
        let dragged = win.side_button(&MSG {
            hwnd: win.handle,
            message: WM_XBUTTONUP,
            wParam: WPARAM(usize::from(XBUTTON1) << 16 | MK_LBUTTON.0 as usize),
            ..Default::default()
        });
        assert!(dragged && EVENTS.take().is_empty());
        // A menu or a message is another window.
        assert_eq!(
            press(HWND::default(), WM_XBUTTONUP, XBUTTON1),
            (false, vec![])
        );
        Ok(())
    }

    #[test]
    fn edit_reports_only_the_completed_ime_value() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.edit(101, ("Search", "Пошук"), false)?;
        win.edit(102, ("Address", "Адреса"), false)?;
        let edit = win.child(101);
        let _ = EVENTS.take();
        send(edit, WM_IME_STARTCOMPOSITION, 0, 0);
        win.text(101, "に");
        win.text(101, "にほ");
        win.text(102, "still editable");
        let changes = || {
            EVENTS
                .take()
                .into_iter()
                .filter_map(|e| {
                    if let Event::Change(id) = e {
                        Some(id)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(changes(), [102]);
        win.text(101, "日本");
        send(edit, WM_IME_ENDCOMPOSITION, 0, 0);
        assert_eq!(changes(), [101]);
        assert_eq!(win.value(101), "日本");
        send(edit, WM_IME_ENDCOMPOSITION, 0, 0);
        assert!(changes().is_empty());
        send(edit, WM_IME_STARTCOMPOSITION, 0, 0);
        win.text(101, "続");
        send(edit, WM_KILLFOCUS, 0, 0);
        assert!(!controls::composing(101));
        assert_eq!(changes(), [101]);
        send(edit, WM_IME_ENDCOMPOSITION, 0, 0);
        assert!(changes().is_empty());
        win.text(101, "звичайний ввід");
        assert_eq!(changes(), [101]);
        Ok(())
    }

    #[test]
    fn a_window_that_comes_back_is_below_its_page_until_it_has_painted() -> Result<()> {
        struct Page;
        impl Screen for Page {
            fn event(&mut self, win: &Window, _: Event) -> Result<()> {
                win.turn_page();
                Ok(())
            }
        }
        if grows() {
            eprintln!("not checked: Windows lets windows grow out of the taskbar");
            return Ok(());
        }
        crate::message::tests::unseen(|| {
            let win = Window::isolated(Surface::Files)?;
            win.resize_hidden(900, 600)?;
            win.first_layout(&mut Page)?;
            win.finish_page();
            win.unhide();
            let show = |how| {
                win.alongside(&mut Page, || {
                    let _ = unsafe { ShowWindow(win.handle, how) };
                })
            };
            show(SW_SHOWMINNOACTIVE)?;
            assert!(win.minimized() && LID.with_borrow(Option::is_none));
            show(SW_SHOWNOACTIVATE)?;
            assert!(!win.minimized() && LID.with_borrow(Option::is_some));
            send(win.handle, WM_TIMER, BACK_TIMER, 0);
            assert!(LID.with_borrow(Option::is_none) && !BACK.get());
            Ok(())
        })
    }

    #[test]
    fn only_a_new_size_or_state_asks_for_another_layout() -> Result<()> {
        struct Page(Cell<usize>);
        impl Screen for Page {
            fn event(&mut self, _: &Window, event: Event) -> Result<()> {
                assert!(matches!(event, Event::Layout));
                self.0.set(self.0.get() + 1);
                Ok(())
            }
        }
        let win = Window::isolated(Surface::Files)?;
        win.resize_hidden(900, 600)?;
        let mut page = Page(Cell::new(0));
        win.first_layout(&mut page)?;
        assert_eq!(page.0.get(), 1);
        let layouts = |state: u32, (w, h): (isize, isize)| {
            let size = LPARAM(h << 16 | w);
            unsafe {
                SendMessageW(
                    win.handle,
                    WM_SIZE,
                    Some(WPARAM(state as usize)),
                    Some(size),
                )
            };
            let events = win.take_events();
            events.iter().filter(|e| matches!(e, Event::Layout)).count()
        };
        // The window is shown for the first time.
        assert_eq!(layouts(SIZE_RESTORED, (900, 600)), 0);
        assert_eq!(layouts(SIZE_RESTORED, (901, 600)), 1);
        assert_eq!(layouts(SIZE_MAXIMIZED, (901, 600)), 1);
        assert_eq!(layouts(SIZE_MINIMIZED, (0, 0)), 1);
        assert_eq!(layouts(SIZE_MAXIMIZED, (901, 600)), 1);
        assert_eq!(layouts(SIZE_MAXIMIZED, (901, 600)), 0);
        Ok(())
    }

    #[test]
    fn a_full_screen_covers_the_display_and_gives_the_place_back() -> Result<()> {
        let win = Window::isolated(Surface::Files)?;
        win.resize_hidden(900, 600)?;
        let place = || {
            let mut r = RECT::default();
            unsafe { GetWindowRect(win.handle, &mut r) }.map(|()| r)
        };
        let (before, size) = (place()?, win.size());
        let mut display = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let monitor = unsafe { MonitorFromWindow(win.handle, MONITOR_DEFAULTTONEAREST) };
        assert!(unsafe { GetMonitorInfoW(monitor, &mut display) }.as_bool());
        let laid = Cell::new((0, 0));
        let mut page = || laid.set(win.size());
        for _ in 0..2 {
            win.fill_screen(&mut page);
            assert!(win.filled() && chrome::clip(win.handle).is_none());
            assert_eq!(place()?, display.rcMonitor);
            assert_eq!(laid.get(), win.size());
            // As if the display had been smaller until now.
            win.resize_hidden(800, 500)?;
            win.fill_again();
            assert_eq!(place()?, display.rcMonitor);
            win.leave_screen(&mut page);
            assert!(!win.filled() && chrome::clip(win.handle).is_some());
            assert_eq!(place()?, before);
            assert_eq!(laid.get(), size);
        }
        Ok(())
    }

    #[test]
    fn the_end_of_a_session_is_heard_before_windows_goes_on() -> Result<()> {
        struct Page(usize);
        impl Screen for Page {
            fn event(&mut self, _: &Window, event: Event) -> Result<()> {
                self.0 += usize::from(matches!(event, Event::SessionEnds));
                Ok(())
            }
        }
        for surface in [Surface::Files, Surface::Manager] {
            let win = Window::isolated(surface)?;
            let mut page = Page(0);
            win.alongside(&mut page, || {
                // Another program has refused.
                send(win.handle, WM_ENDSESSION, 0, 0);
                send(win.handle, WM_ENDSESSION, 1, 0);
            })?;
            assert_eq!(page.0, 1);
        }
        Ok(())
    }

    #[test]
    fn a_page_follows_the_border_while_windows_holds_the_message() -> Result<()> {
        struct Page(Vec<i32>);
        impl Screen for Page {
            fn event(&mut self, win: &Window, event: Event) -> Result<()> {
                if matches!(event, Event::Layout) {
                    self.0.push(win.size().0);
                }
                Ok(())
            }
        }
        let win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(900, 600)?;
        win.take_events();
        let mut page = Page(Vec::new());
        win.alongside(&mut page, || {
            win.resize_hidden(950, 600).unwrap();
            win.resize_hidden(1000, 600).unwrap();
            emit(Event::Close);
            win.resize_hidden(1050, 600).unwrap();
        })?;
        assert_eq!(page.0, [950, 1000, 1050]);
        if drags_content() {
            page.0.clear();
            win.alongside(&mut page, || {
                let mut next = RECT::default();
                (next.right, next.bottom) = (1100, 600);
                let next = &raw mut next as isize;
                send(win.handle, WM_SIZING, WMSZ_RIGHT as usize, next);
                assert_eq!(win.size().0, 1050);
                win.resize_hidden(1100, 600).unwrap();
            })?;
            // Before Windows changes the size, and not once more after that.
            assert_eq!(page.0, [1100]);
            // At the left, a picture of the page covers the window until the
            // window has the page itself, or until the border is let go.
            let covered = || LID.with_borrow(Option::is_some);
            win.alongside(&mut page, || {
                let left = |w: i32| {
                    // The page of this test draws nothing itself.
                    NEXT.set(Picture::new((w, 600)));
                    let (left, right, bottom) = (-9000 - w, -9000, 600);
                    let mut next = RECT {
                        left,
                        right,
                        bottom,
                        ..Default::default()
                    };
                    let next = &raw mut next as isize;
                    send(win.handle, WM_SIZING, WMSZ_LEFT as usize, next);
                };
                for w in [1150, 1000] {
                    left(w);
                    assert!(covered());
                    win.resize_hidden(w, 600).unwrap();
                    assert!(!covered());
                }
                // The window has to be whole again when it keeps its size.
                let whole = || {
                    let mut shown = RECT::default();
                    unsafe { GetWindowRgnBox(win.handle, &mut shown) };
                    (shown.right, shown.bottom) == (1000, 600)
                };
                assert!(whole());
                left(1200);
                assert!(covered() && !whole());
                send(win.handle, WM_EXITSIZEMOVE, 0, 0);
                assert!(!covered() && whole());
            })?;
        }
        // The window closes only after the message has returned.
        assert!(matches!(win.take_events()[..], [Event::Close]));
        Ok(())
    }

    #[test]
    fn a_window_that_comes_forward_with_a_new_size_stays_below_its_next_page() -> Result<()> {
        thread_local!(static ABOVE: Cell<Option<bool>> = const { Cell::new(None) });
        /// Whether the lid is over the window when it has its new size.
        extern "system" fn watch(
            hwnd: HWND,
            msg: u32,
            w: WPARAM,
            l: LPARAM,
            _: usize,
            _: usize,
        ) -> LRESULT {
            if msg == WM_WINDOWPOSCHANGED
                && let Some(lid) = LID.with_borrow(|lid| lid.as_ref().map(|lid| lid.0))
            {
                let next = |h: &HWND| unsafe { GetWindow(*h, GW_HWNDPREV) }.ok();
                let above = std::iter::successors(next(&hwnd), next).any(|h| h == lid);
                ABOVE.set(Some(above));
            }
            unsafe { DefSubclassProc(hwnd, msg, w, l) }
        }
        struct Page;
        impl Screen for Page {
            fn event(&mut self, _: &Window, event: Event) -> Result<()> {
                if matches!(event, Event::Layout) {
                    NEXT.set(Picture::new(AHEAD.get().unwrap_or((800, 600))));
                }
                Ok(())
            }
        }
        let win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(700, 500)?;
        let style = |h: HWND| unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32;
        let pinned = |h: &HWND| style(*h) & WS_EX_TOPMOST.0 != 0;
        // Out of sight, below the other windows.
        let place = |after: HWND, w: i32, h: i32, more: SET_WINDOW_POS_FLAGS| unsafe {
            let flags = SWP_NOACTIVATE | more;
            SetWindowPos(win.handle, Some(after), -9000, 0, w, h, flags)
        };
        place(HWND_BOTTOM, 700, 500, SWP_SHOWWINDOW)?;
        // Windows puts a maximised window right below the ones that are always
        // on top, where a new lid goes too.
        let next = |h: &HWND| unsafe { GetWindow(*h, GW_HWNDNEXT) }.ok();
        let top = unsafe { GetTopWindow(None) }.ok();
        let last = std::iter::successors(top, next).take_while(pinned).last();
        let last = last.unwrap_or(HWND_TOP);
        unsafe { SetWindowSubclass(win.handle, Some(watch), 77, 0) }.ok()?;
        win.alongside(&mut Page, || {
            place(last, 900, 600, Default::default()).unwrap()
        })?;
        assert_eq!(ABOVE.get(), Some(true));
        Ok(())
    }

    #[test]
    fn a_held_key_with_ctrl_acts_once_but_a_field_repeats_what_changes_its_text() -> Result<()> {
        struct Page(usize);
        impl Screen for Page {
            fn event(&mut self, _: &Window, _: Event) -> Result<()> {
                Ok(())
            }
            fn key_with_modifiers(
                &mut self,
                _: &Window,
                _: VIRTUAL_KEY,
                _: u16,
                _: Modifiers,
            ) -> bool {
                self.0 += 1;
                true
            }
        }
        let mut win = Window::isolated(Surface::Files)?;
        win.edit(700, ("Name", "Назва"), false)?;
        win.edit(701, ("Text", "Текст"), true)?;
        win.place(700, 10, 10, 200, 30);
        win.place(701, 10, 50, 200, 30);
        win.unhide();
        let _keys = crate::test_input::Keys::with(Some(VK_CONTROL))?;
        let mut page = Page(0);
        let mut press = |key: VIRTUAL_KEY, repeat: isize| {
            let before = page.0;
            let msg = MSG {
                wParam: WPARAM(key.0.into()),
                lParam: LPARAM(repeat << 30 | 1),
                ..Default::default()
            };
            win.keyboard(&mut page, &msg);
            page.0 > before
        };
        let _ = unsafe { SetFocus(Some(win.handle)) };
        for key in [VK_N, VK_T, VK_V, VK_Z] {
            assert!(press(key, 0) && !press(key, 1));
        }
        assert!(press(VK_TAB, 1));
        win.focus(700);
        assert!(press(VK_V, 1) && press(VK_Z, 1) && !press(VK_N, 1));
        // The next file must not follow the first one to the Recycle Bin.
        assert!(press(VK_DELETE, 1));
        win.focus(701);
        assert!(press(VK_DELETE, 0) && !press(VK_DELETE, 1) && !press(VK_Z, 1));
        Ok(())
    }

    #[test]
    fn context_coordinates_are_signed_and_only_the_pair_of_minus_ones_means_keyboard() {
        assert!(context_point(LPARAM(-1)).is_none());
        assert!(context_point(LPARAM(0xffff_ffff)).is_none());
        for (x, y) in [(-1600, 120), (-1, -1200), (13, -1), (0, 0)] {
            let point = context_point(LPARAM(((y as isize) << 16) | (x as u16 as isize))).unwrap();
            assert_eq!((point.x, point.y), (x, y));
        }
    }

    #[test]
    fn controls_draw_nothing_on_the_display_until_the_new_page_is_complete() {
        let work = || {
            let mut win = Window::isolated(Surface::Files).unwrap();
            win.edit(700, ("Name", "Назва"), false).unwrap();
            win.place(700, 10, 10, 200, 30);
            let drawable = || unsafe {
                let child = win.child(700);
                let dc = GetDC(Some(child));
                let mut r = RECT::default();
                let kind = GetClipBox(dc, &mut r);
                ReleaseDC(Some(child), dc);
                kind != NULLREGION
            };
            // A hidden window stays hidden.
            win.turn_page();
            win.show_page();
            assert!(!unsafe { IsWindowVisible(win.handle) }.as_bool());
            win.unhide();
            assert!(drawable());
            win.turn_page();
            assert!(!drawable());
            // The taskbar must not take this for a closed window.
            assert!(tasks::shown(win.handle));
            win.focus(700);
            assert_eq!(win.focused(), 700);
            win.show_page();
            assert!(drawable());
            // A question in the middle of an event does not wait over a dead window.
            win.turn_page();
            let _ = unsafe { EnableWindow(win.handle, false) };
            assert!(drawable());
            win.finish_page();
            assert!(!tasks::held(win.handle));
            assert!(drawable() && unsafe { IsWindowVisible(win.handle) }.as_bool());
        };
        std::thread::spawn(move || message::tests::unseen(work))
            .join()
            .unwrap();
    }

    #[test]
    fn a_new_page_is_drawn_only_where_it_differs() {
        let work = || {
            let mut win = Window::isolated(Surface::Files).unwrap();
            let (w, h) = win.size();
            let area = chrome::Area {
                w,
                h,
                x: 10,
                width: w - 20,
                rail: false,
            };
            win.frame(area, Default::default());
            let places = [(701, 20), (702, 60), (703, 100), (704, 140), (705, 180)];
            for (id, y) in places {
                win.label(id).unwrap();
                win.text(id, "before");
                win.place(id, 300, y + 60, 200, 30);
            }
            win.edit(706, ("Name", "Назва"), false).unwrap();
            win.place(706, 300, 400, 200, 30);
            win.unhide();
            assert_eq!(win.stale(), []);
            let place = |id| win.place_of(win.child(id));
            let next = |change: &dyn Fn()| {
                win.turn_page();
                change();
                let before = win.display.take();
                // Nothing is shown here, so the page after this is whole.
                win.release_page();
                before.and_then(|before| win.changed(before))
            };
            // Where nothing is new, nothing is drawn.
            let same = next(&|| win.text(701, "before")).unwrap();
            assert_eq!(same, []);
            win.finish_page();
            let field = next(&|| win.text(706, "x")).unwrap();
            assert!(field.contains(&place(706)), "{field:?}");
            win.finish_page();
            let old = place(704);
            let parts = next(&|| {
                win.text(702, "after");
                win.hide(703);
                win.place(704, 340, 300, 200, 30);
            });
            let parts = parts.unwrap();
            for r in [place(702), place(703), old, place(704)] {
                assert!(parts.contains(&r), "{parts:?}");
            }
            assert!(![place(701), place(705)].iter().any(|r| parts.contains(r)));
            // Another size or theme, and glass, are new everywhere.
            assert!(next(&|| win.reset_theme()).is_none());
            win.finish_page();
            let steps: [&dyn Fn(); 7] = [
                &|| win.text(706, ""),
                &|| win.text(702, "after"),
                &|| win.hide(703),
                &|| win.place(704, 340, 300, 200, 30),
                &|| win.place(703, 300, 160, 200, 30),
                &|| win.reset_theme(),
                &|| win.text(705, "end"),
            ];
            for (n, step) in steps.iter().enumerate() {
                // Also with something that has not been painted yet.
                win.text(701, &n.to_string());
                win.turn_page();
                step();
                win.finish_page();
                assert_eq!(win.stale(), [], "step {n} of {w} × {h}");
            }
        };
        std::thread::spawn(move || message::tests::unseen(work))
            .join()
            .unwrap();
    }

    #[test]
    fn a_day_begins_once() {
        assert_eq!(
            [31, 31, 1, 1, 2].map(new_day),
            [false, false, true, false, true]
        );
    }

    #[test]
    fn a_page_for_a_new_size_does_not_hide_what_came_after_it() {
        struct Page;
        impl Screen for Page {
            fn event(&mut self, win: &Window, event: Event) -> Result<()> {
                if matches!(event, Event::Layout) {
                    win.turn_page();
                    win.place(701, 40, 60, client(win.handle).right / 2, 30);
                }
                Ok(())
            }
        }
        let work = || {
            let mut win = Window::isolated(Surface::Manager).unwrap();
            win.resize_hidden(900, 600).unwrap();
            win.label(701).unwrap();
            win.text(701, "before");
            win.unhide();
            let grow = |to| {
                let only = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE;
                let (w, h) = (win.px(to), win.px(600));
                unsafe { SetWindowPos(win.handle, None, 0, 0, w, h, only) }.unwrap();
            };
            win.alongside(&mut Page, || grow(950)).unwrap();
            assert_eq!(win.stale(), []);
            for (n, between) in ["", "after"].into_iter().enumerate() {
                let mut to = RECT::default();
                (to.right, to.bottom) = (win.px(1000 + 50 * n as i32), win.px(600));
                win.alongside(&mut Page, || jump_ahead(win.handle, &to))
                    .unwrap();
                assert!(NEXT.with_borrow(Option::is_some));
                win.text(701, between);
                // As every page does that opens now.
                win.place(701, 40, 60, client(win.handle).right / 2, 30);
                win.alongside(&mut Page, || grow(1000 + 50 * n as i32))
                    .unwrap();
                assert!(NEXT.with_borrow(Option::is_none));
                assert_eq!(win.stale(), [], "{between}");
                let place = win.place_of(win.child(701));
                let half = client(win.handle).right / 2;
                assert_eq!(place.right - place.left, win.px(half), "{between}");
            }
        };
        std::thread::spawn(move || message::tests::unseen(work))
            .join()
            .unwrap();
    }

    #[test]
    fn a_new_page_is_printed_without_its_scroll_bar_on_the_display() {
        let work = || {
            let win = Window::isolated(Surface::Manager).unwrap();
            win.list(7, &[("Name", "Назва")], &[]).unwrap();
            win.place(7, 0, 0, 400, 300);
            let rows = |count| {
                Rc::new(
                    (0..count)
                        .map(|n: i32| vec![n.to_string()])
                        .collect::<Vec<_>>(),
                )
            };
            win.rows(7, rows(30), Some(0), true);
            win.unhide();
            let _ = unsafe { UpdateWindow(win.child(7)) };
            let (w, h) = (win.px(400), win.px(300));
            // In one step, or Windows can take the place of the list out of the
            // device context in the middle, whenever windows change elsewhere.
            let display = || unsafe {
                let side = win.px(8);
                let copy = crate::surface::Surface::new(side, h).unwrap();
                let dc = GetDCEx(Some(win.handle), None, DCX_CACHE);
                let from = Some(dc);
                BitBlt(
                    copy.destination(),
                    0,
                    0,
                    side,
                    h,
                    from,
                    w - side,
                    0,
                    SRCCOPY,
                )
                .unwrap();
                ReleaseDC(Some(win.handle), dc);
                let _ = GdiFlush();
                copy.pixels().0.to_vec()
            };
            // The page before has no list.
            win.turn_page();
            win.hide(7);
            win.finish_page();
            let old = display();
            win.turn_page();
            win.place(7, 0, 0, 400, 300);
            win.rows(7, rows(20), Some(0), false);
            win.release_page();
            let page = Picture::new((w, h)).unwrap();
            crate::ink::onto(&page.stage, || win.print(page.dc()));
            assert!(display() == old, "the bar came before its page");
            assert!(page.show(win.handle, None) && display() != old);
        };
        std::thread::spawn(move || message::tests::unseen(work))
            .join()
            .unwrap();
    }

    #[test]
    fn the_bar_asks_a_busy_explorer_again_for_its_strip() {
        thread_local! {
            static READY: Cell<bool> = const { Cell::new(false) };
            static ASKED: Cell<usize> = const { Cell::new(0) };
        }
        unsafe extern "system" fn explorer(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            if msg == WM_COPYDATA {
                ASKED.set(ASKED.get() + 1);
                return LRESULT(READY.get().into());
            }
            unsafe { DefWindowProcW(hwnd, msg, w, l) }
        }
        struct Nothing;
        impl Screen for Nothing {
            fn event(&mut self, _: &Window, _: Event) -> Result<()> {
                Ok(())
            }
        }
        let work = || {
            let name = w!("Shell_TrayWnd");
            unsafe {
                let class = WNDCLASSW {
                    lpfnWndProc: Some(explorer),
                    lpszClassName: name,
                    ..Default::default()
                };
                assert_ne!(RegisterClassW(&class), 0);
                let (ex, style) = (WINDOW_EX_STYLE(0), WS_POPUP);
                CreateWindowExW(ex, name, None, style, 0, 0, 0, 0, None, None, None, None).unwrap();
            }
            let win = Window::isolated(Surface::Bar).unwrap();
            win.reserve();
            assert!(ASKED.get() > 0 && win.edge.get() == Edge::Wanted);
            READY.set(true);
            win.deliver(&mut Nothing, Event::Timer(EDGE_AGAIN)).unwrap();
            assert!(matches!(win.edge.get(), Edge::Reserved(_)));
        };
        std::thread::spawn(move || message::tests::unseen(work))
            .join()
            .unwrap();
    }

    #[test]
    fn concurrent_sta_windows_keep_accessibility_alive_across_effect_probes() {
        // Previously a second thread could shut WinRT down while another
        // test was trying to create its accessibility service.
        std::thread::scope(|scope| {
            let gate = std::sync::Arc::new(std::sync::Barrier::new(4));
            for surface in [Surface::Bar, Surface::Files, Surface::Manager, Surface::Bar] {
                let gate = gate.clone();
                scope.spawn(move || {
                    gate.wait();
                    for _ in 0..3 {
                        let win = Window::isolated(surface).unwrap();
                        assert!(!unsafe { IsWindowVisible(win.handle) }.as_bool());
                        let _ = win.runtime.effects_allowed();
                        assert!(win.annotations.is_some());
                    }
                });
            }
        });
    }
}
