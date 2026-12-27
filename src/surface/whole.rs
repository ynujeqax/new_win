//! One picture for a window and the buttons in it. Every button is a window of
//! its own for the keyboard and for screen readers. Painted one after another
//! they reach the screen over several frames, so everything that waits to be
//! painted is drawn together and copied to the screen once.
use super::{
    Surface,
    halo::{self, Lid, Shape},
};
use crate::ink::roomy;
use std::cell::Cell;
use windows::Win32::{
    Foundation::*,
    Graphics::{Dwm::DwmFlush, Gdi::*},
    System::{Memory::*, SystemServices::*},
    UI::{Controls::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const SS_OWNERDRAW: i32 = 13;
const SS_TYPEMASK: i32 = 31;

thread_local! {
    /// The buttons are being asked to draw into the picture.
    static BUSY: Cell<bool> = const { Cell::new(false) };
    static HELD: Cell<bool> = const { Cell::new(false) };
    /// The window that `resize` draws and the size that it is going to have.
    static NEXT: Cell<Option<(HWND, (i32, i32))>> = const { Cell::new(None) };
    static PICTURE: Slot = const { Slot::new() };
    static BUTTON: Slot = const { Slot::new() };
    /// A window or a control is painted here together with its ground.
    pub static GROUND: Slot = const { Slot::new() };
    /// Something was drawn since the last look of the timer.
    static USED: Cell<bool> = const { Cell::new(false) };
    static RESTS: Cell<usize> = const { Cell::new(0) };
}

/// The answer to WM_PRINTCLIENT when the buttons are in the picture already.
/// No window gives such an answer by chance.
pub const COMPLETE: LRESULT = LRESULT(0x5748_4f4c);

/// The answer to WM_PAINT of a window that draws its own part on
/// WM_PRINTCLIENT.
pub fn paint(hwnd: HWND) -> LRESULT {
    unsafe {
        let part = CreateRectRgn(0, 0, 0, 0);
        GetUpdateRgn(hwnd, part, false);
        let mut ps = PAINTSTRUCT::default();
        BeginPaint(hwnd, &mut ps);
        let _ = EndPaint(hwnd, &ps);
        draw(hwnd, part, Scope::Ground, size(hwnd), |_| {});
        let _ = DeleteObject(part.into());
    }
    LRESULT(0)
}

/// The buttons keep their picture while several things in the window change.
/// `refresh` or `resize` comes next and shows everything new at once.
pub fn hold<T>(change: impl FnOnce() -> T) -> T {
    let before = HELD.replace(true);
    let result = change();
    HELD.set(before);
    result
}

/// Whether the buttons keep their picture now.
pub fn held() -> bool {
    HELD.get()
}

/// Draws the window again after its controls moved without drawing.
pub fn refresh(hwnd: HWND) {
    if halo::covered(hwnd) {
        return;
    }
    all(hwnd, size(hwnd), |_| {});
}

/// The same as `resize` for a panel, but softly. A larger page comes over the
/// old one, a smaller one shows through it.
pub fn turn(hwnd: HWND, to: RECT, shapes: &[Shape]) {
    let mut from = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut from) };
    let within = |a: RECT, b: RECT| {
        a.left >= b.left && a.top >= b.top && a.right <= b.right && a.bottom <= b.bottom
    };
    let larger = within(from, to);
    // Whoever drags something in a panel does not lose it.
    let free = unsafe { GetCapture() }.is_invalid();
    let soft = !halo::covered(hwnd) && (larger && free || !larger && within(to, from));
    if !soft || !halo::swap(hwnd, larger, || set(hwnd, to, shapes)) {
        resize(hwnd, to, shapes);
    }
}

fn set(hwnd: HWND, to: RECT, shapes: &[Shape]) {
    let (w, h) = (to.right - to.left, to.bottom - to.top);
    let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW;
    halo::expect(hwnd, shapes);
    let _ = unsafe { SetWindowPos(hwnd, None, to.left, to.top, w, h, flags) };
    halo::reshape(hwnd, shapes);
}

/// Gives the window another place, size and outline. The screen takes the size a frame earlier
/// than what is painted after it, so for that time a finished picture of the
/// window lies above it.
pub fn resize(hwnd: HWND, to: RECT, shapes: &[Shape]) {
    halo::settle(hwnd);
    let size = (to.right - to.left, to.bottom - to.top);
    if halo::covered(hwnd) {
        return set(hwnd, to, shapes);
    }
    halo::prepare(hwnd, shapes);
    let mut lid = None;
    let ready = |picture| unsafe {
        lid = Lid::new(hwnd, picture, to, shapes);
        // A whole frame of the screen is left for all steps.
        let _ = DwmFlush();
        if let Some(lid) = &lid {
            lid.show();
            let mut old = RECT::default();
            let _ = GetWindowRect(hwnd, &mut old);
            halo::tuck(hwnd, shapes, (to.left - old.left, to.top - old.top));
        }
        set(hwnd, to, shapes);
    };
    NEXT.set(Some((hwnd, size)));
    all(hwnd, size, ready);
    NEXT.set(None);
    if lid.is_some() {
        unsafe {
            // A switch fades from what it has drawn itself. That is over
            // before anyone sees it.
            for child in children(hwnd).into_iter().filter(|c| kind(*c).is_none()) {
                let now = RDW_INVALIDATE | RDW_UPDATENOW;
                let _ = RedrawWindow(Some(child), None, None, now);
                let _ = BufferedPaintStopAllAnimations(child);
                let _ = RedrawWindow(Some(child), None, None, now);
            }
            let _ = GdiFlush();
            let _ = DwmFlush();
            let _ = DwmFlush();
        }
    }
}

fn all(hwnd: HWND, size: (i32, i32), ready: impl FnOnce(HDC)) {
    unsafe {
        let part = CreateRectRgn(0, 0, size.0, size.1);
        draw(hwnd, part, Scope::All, size, ready);
        let _ = DeleteObject(part.into());
        let _ = RedrawWindow(Some(hwnd), None, None, RDW_VALIDATE | RDW_ALLCHILDREN);
        let _ = EnumChildWindows(Some(hwnd), Some(repaint), LPARAM(0));
    }
}

/// What a window has to draw on WM_PRINTCLIENT. `resize` asks for the new size
/// while the window still has the old one.
pub fn size(hwnd: HWND) -> (i32, i32) {
    if let Some((window, size)) = NEXT.get()
        && window == hwnd
    {
        return size;
    }
    let mut area = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut area) };
    (area.right, area.bottom)
}

/// What is drawn besides the buttons that wait.
enum Scope<'a> {
    /// Nothing, but the button that asks for it does not wait any more.
    Button(&'a DRAWITEMSTRUCT),
    /// The window itself.
    Ground,
    /// The window and every control in it.
    All,
}

/// A button asks to be drawn. False leaves the drawing to its own message.
pub fn button(hwnd: HWND, item: &DRAWITEMSTRUCT) -> bool {
    unsafe {
        // Not when a picture of the button is taken into a bitmap.
        let screen = WindowFromDC(item.hDC) == item.hwndItem;
        if BUSY.get() || !screen || GetParent(item.hwndItem) != Ok(hwnd) {
            return false;
        }
        // A list paints itself and asks only for its rows.
        if kind(item.hwndItem).is_none() {
            return false;
        }
        if HELD.get() {
            return true;
        }
        let part = CreateRectRgn(0, 0, 0, 0);
        let drawn = draw(hwnd, part, Scope::Button(item), size(hwnd), |_| {});
        let _ = DeleteObject(part.into());
        drawn
    }
}

/// `part` is what the window itself has to paint. It grows by all buttons that
/// wait. `ready` runs between the drawing and the copy.
unsafe fn draw(
    hwnd: HWND,
    part: HRGN,
    scope: Scope,
    (w, h): (i32, i32),
    ready: impl FnOnce(HDC),
) -> bool {
    let first = match scope {
        Scope::Button(item) => Some(item),
        _ => None,
    };
    let all = matches!(scope, Scope::All);
    // From the lowest to the highest one: its place, and what of it waits.
    let look = || unsafe {
        let mut corner = POINT::default();
        let _ = ClientToScreen(hwnd, &mut corner);
        let mut found = children(hwnd);
        found.reverse();
        let seen = found.into_iter().map(|child| {
            let r = place(child, corner);
            let mut limit = moved(r, (-r.left, -r.top));
            let waits = match first.filter(|v| v.hwndItem == child) {
                Some(item) => {
                    limit = asked_part(item);
                    true
                }
                None if all => true,
                None => GetUpdateRect(child, Some(&mut limit), false).as_bool(),
            };
            (child, r, waits.then_some(limit))
        });
        seen.collect::<Vec<_>>()
    };
    let window = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    let known = first.map(|_| look());
    // For a few buttons a picture of all of the window would be a waste.
    let bounds = known.as_ref().map_or(window, |known| {
        let mut all = RECT::default();
        for &(child, r, limit) in known {
            if let Some(limit) = limit.filter(|_| kind(child).is_some()) {
                let part = moved(limit, (r.left, r.top));
                let _ = unsafe { UnionRect(&mut all, &all.clone(), &part) };
            }
        }
        let _ = unsafe { IntersectRect(&mut all, &all.clone(), &window) };
        all
    });
    let (x, y) = (bounds.left, bounds.top);
    let (w, h) = (bounds.right - x, bounds.bottom - y);
    with(&PICTURE, (w, h), |picture| unsafe {
        let picture = picture.dc;
        let _ = SetViewportOrgEx(picture, -x, -y, None);
        BUSY.set(true);
        let mut complete = false;
        if first.is_none() {
            let part = LPARAM(PRF_CLIENT as isize);
            let dc = WPARAM(picture.0 as usize);
            let answer = crate::ink::together(picture, bounds, || {
                SendMessageW(hwnd, WM_PRINTCLIENT, Some(dc), Some(part))
            });
            complete = answer == COMPLETE;
        }
        for (child, r, limit) in known.unwrap_or_else(look) {
            let whole = moved(r, (-r.left, -r.top));
            let asked = first.filter(|v| v.hwndItem == child);
            // It covers nothing that is new.
            if limit.is_none() && !RectInRegion(part, &r).as_bool() {
                continue;
            }
            let drawn = limit.is_some_and(|limit| match kind(child) {
                Some(kind) => complete || one(hwnd, child, kind, (r, limit), asked, picture),
                None => all && field(child, r, picture),
            });
            let own = outline(child, r);
            if let Some(limit) = limit.filter(|limit| drawn && *limit != whole) {
                let limit = moved(limit, (r.left, r.top));
                let limit = CreateRectRgnIndirect(&limit);
                CombineRgn(Some(own), Some(own), Some(limit), RGN_AND);
                let _ = DeleteObject(limit.into());
            }
            CombineRgn(
                Some(part),
                Some(part),
                Some(own),
                if drawn { RGN_OR } else { RGN_DIFF },
            );
            let _ = DeleteObject(own.into());
            if drawn && asked.is_none() {
                let done = RDW_VALIDATE | RDW_NOERASE | RDW_NOFRAME;
                let _ = RedrawWindow(Some(child), None, None, done);
            }
        }
        BUSY.set(false);
        ready(picture);
        let caret = all && HideCaret(None).is_ok();
        // Without the flag for children the copy also covers the buttons.
        let dc = GetDCEx(Some(hwnd), None, DCX_CACHE);
        SelectClipRgn(dc, Some(part));
        let _ = BitBlt(dc, x, y, w, h, Some(picture), x, y, SRCCOPY);
        let _ = SetViewportOrgEx(picture, 0, 0, None);
        ReleaseDC(Some(hwnd), dc);
        if caret {
            let _ = ShowCaret(None);
        }
    })
}

/// What a button that asks has to draw. Often only a part of it has changed.
unsafe fn asked_part(item: &DRAWITEMSTRUCT) -> RECT {
    let mut part = RECT::default();
    unsafe {
        let known = GetClipBox(item.hDC, &mut part) != RGN_ERROR
            && IntersectRect(&mut part, &part, &item.rcItem).as_bool();
        if known { part } else { item.rcItem }
    }
}

fn moved(r: RECT, (x, y): (i32, i32)) -> RECT {
    RECT {
        left: r.left + x,
        top: r.top + y,
        right: r.right + x,
        bottom: r.bottom + y,
    }
}

/// A control that draws itself.
fn field(child: HWND, r: RECT, picture: HDC) -> bool {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    with(&BUTTON, (w, h), |button| unsafe {
        let dc = button.dc;
        let parts = PRF_NONCLIENT | PRF_CLIENT | PRF_ERASEBKGND | PRF_CHILDREN;
        let (to, parts) = (WPARAM(dc.0 as usize), LPARAM(parts as isize));
        SendMessageW(child, WM_PRINT, Some(to), Some(parts));
        let own = outline(child, r);
        SelectClipRgn(picture, Some(own));
        let _ = DeleteObject(own.into());
        let _ = BitBlt(picture, r.left, r.top, w, h, Some(dc), 0, 0, SRCCOPY);
        SelectClipRgn(picture, None);
    })
}

/// What a child covers of its parent.
unsafe fn outline(child: HWND, r: RECT) -> HRGN {
    unsafe {
        let own = CreateRectRgnIndirect(&r);
        if GetWindowRgn(child, own) != RGN_ERROR {
            OffsetRgn(own, r.left, r.top);
        } else {
            let _ = SetRectRgn(own, r.left, r.top, r.right, r.bottom);
        }
        own
    }
}

/// A layered field keeps its own picture apart from the window.
unsafe extern "system" fn repaint(child: HWND, _: LPARAM) -> windows::core::BOOL {
    unsafe {
        if GetWindowLongW(child, GWL_EXSTYLE) & WS_EX_LAYERED.0 as i32 != 0 {
            let _ = RedrawWindow(Some(child), None, None, RDW_INVALIDATE | RDW_UPDATENOW);
        }
    }
    true.into()
}

/// Draws one button on its own bitmap, as if it had its own window. Only the
/// `limit` of it is needed.
unsafe fn one(
    hwnd: HWND,
    child: HWND,
    kind: DRAWITEMSTRUCT_CTL_TYPE,
    (r, limit): (RECT, RECT),
    asked: Option<&DRAWITEMSTRUCT>,
    picture: HDC,
) -> bool {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    with(&BUTTON, (w, h), |button| unsafe {
        let dc = button.dc;
        let id = GetDlgCtrlID(child) as u32;
        let item = DRAWITEMSTRUCT {
            CtlType: kind,
            CtlID: id,
            itemAction: ODA_DRAWENTIRE,
            itemState: asked.map_or_else(|| state(child), |v| v.itemState),
            hwndItem: child,
            hDC: dc,
            rcItem: RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            },
            ..Default::default()
        };
        let item = LPARAM(&raw const item as isize);
        let clip = CreateRectRgnIndirect(&limit);
        SelectClipRgn(dc, Some(clip));
        let _ = DeleteObject(clip.into());
        SendMessageW(hwnd, WM_DRAWITEM, Some(WPARAM(id as usize)), Some(item));
        SelectClipRgn(dc, None);
        let (x, y) = (limit.left, limit.top);
        let (w, h) = (limit.right - x, limit.bottom - y);
        let _ = BitBlt(
            picture,
            r.left + x,
            r.top + y,
            w,
            h,
            Some(dc),
            x,
            y,
            SRCCOPY,
        );
    })
}

pub fn state(child: HWND) -> ODS_FLAGS {
    let mut state = 0;
    unsafe {
        if GetFocus() == child {
            state |= ODS_FOCUS.0;
        }
        if SendMessageW(child, BM_GETSTATE, None, None).0 as u32 & BST_PUSHED != 0 {
            state |= ODS_SELECTED.0;
        }
        if !IsWindowEnabled(child).as_bool() {
            state |= ODS_DISABLED.0;
        }
    }
    ODS_FLAGS(state)
}

/// A bitmap that stays for the next time.
pub struct Slot {
    image: Cell<Option<Surface>>,
    /// The largest size since the last look of the timer.
    need: Cell<(i32, i32)>,
}

impl Slot {
    const fn new() -> Self {
        Self {
            image: Cell::new(None),
            need: Cell::new((0, 0)),
        }
    }

    /// Lets it go when much less was needed.
    fn rest(&self) {
        let need = self.need.take();
        let kept = self.image.take();
        self.image.set(kept.filter(|s| !spare(s.size(), need)));
    }
}

/// Whether a picture is much larger than what is drawn.
pub fn spare(size: (i32, i32), need: (i32, i32)) -> bool {
    let area = |(w, h): (i32, i32)| i64::from(roomy(w)) * i64::from(roomy(h));
    area(need) * 2 < area(size)
}

/// Draws on the bitmap of the slot, which has at least this size.
pub fn with(
    slot: &'static std::thread::LocalKey<Slot>,
    (w, h): (i32, i32),
    draw: impl FnOnce(&mut Surface),
) -> bool {
    // A nested call finds no bitmap and makes its own one.
    let kept = slot.with(|slot| {
        let need = slot.need.get();
        slot.need.set((need.0.max(w), need.1.max(h)));
        slot.image.take()
    });
    let before = kept.as_ref().map_or((0, 0), Surface::size);
    // One that has the size of every button does not have to be made again.
    let grown = || Surface::new(roomy(w.max(before.0)), roomy(h.max(before.1)));
    let kept = kept.filter(|s| s.fits(w, h)).or_else(grown);
    let Some(mut surface) = kept.or_else(|| Surface::new(w, h)) else {
        return false;
    };
    draw(&mut surface);
    slot.with(|slot| slot.image.set(Some(surface)));
    USED.set(true);
    if RESTS.get() == 0 {
        RESTS.set(unsafe { SetTimer(None, 0, 5000, Some(rest)) });
    }
    true
}

/// Nothing is drawn in most windows for most of the time, and later only a few
/// buttons. The bitmaps can be as large as the window and go after a while.
unsafe extern "system" fn rest(_: HWND, _: u32, id: usize, _: u32) {
    if BUSY.get() {
        return;
    }
    for slot in [&PICTURE, &BUTTON, &GROUND] {
        slot.with(Slot::rest);
    }
    let drawn = crate::ink::rest();
    if !USED.replace(false) && !drawn {
        let _ = unsafe { KillTimer(None, id) };
        RESTS.set(0);
        give_back();
    }
}

/// The heaps of Windows keep what was freed for the next time. After a page
/// was made that is several megabytes.
fn give_back() {
    let all = HEAP_OPTIMIZE_RESOURCES_INFORMATION {
        Version: HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION,
        ..Default::default()
    };
    unsafe {
        let (at, size) = (std::ptr::from_ref(&all).cast(), size_of_val(&all));
        let _ = HeapSetInformation(None, HeapOptimizeResources, Some(at), size);
    }
}

/// Visible children from the highest to the lowest one.
fn children(hwnd: HWND) -> Vec<HWND> {
    let mut found = Vec::new();
    let mut next = unsafe { GetWindow(hwnd, GW_CHILD) };
    while let Ok(child) = next {
        if long(child) & WS_VISIBLE.0 as i32 != 0 {
            found.push(child);
        }
        next = unsafe { GetWindow(child, GW_HWNDNEXT) };
    }
    found
}

fn long(child: HWND) -> i32 {
    unsafe { GetWindowLongW(child, GWL_STYLE) }
}

/// Whether the parent draws this control.
pub fn drawn(child: HWND) -> bool {
    kind(child).is_some()
}

/// What the parent draws. Fields and lists draw themselves.
fn kind(child: HWND) -> Option<DRAWITEMSTRUCT_CTL_TYPE> {
    let mut name = [0; 8];
    let length = unsafe { GetClassNameW(child, &mut name) }.max(0) as usize;
    let style = long(child);
    match String::from_utf16_lossy(&name[..length]).as_str() {
        "Button" if style & BS_TYPEMASK == BS_OWNERDRAW => Some(ODT_BUTTON),
        "Static" if style & SS_TYPEMASK == SS_OWNERDRAW => Some(ODT_STATIC),
        _ => None,
    }
}

/// The place of a child in its parent, which has its corner there.
fn place(child: HWND, corner: POINT) -> RECT {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(child, &mut r) };
    moved(r, (-corner.x, -corner.y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::halo;
    use std::cell::RefCell;
    use windows::core::{PCWSTR, w};

    const GROUND: u32 = 0x33_2211;
    thread_local! {
        static DRAWN: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
        static ASKED: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
        static ANSWER: Cell<LRESULT> = const { Cell::new(LRESULT(1)) };
    }

    unsafe extern "system" fn owner(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        let fill = |dc, color| unsafe {
            let area = RECT {
                left: 0,
                top: 0,
                right: 500,
                bottom: 500,
            };
            SetDCBrushColor(dc, COLORREF(color));
            FillRect(dc, &area, HBRUSH(GetStockObject(DC_BRUSH).0));
        };
        match msg {
            WM_PAINT => return paint(hwnd),
            WM_PRINTCLIENT => {
                ASKED.set(size(hwnd));
                fill(HDC(w.0 as *mut _), GROUND);
                return ANSWER.get();
            }
            WM_DRAWITEM => {
                let item = unsafe { &*(l.0 as *const DRAWITEMSTRUCT) };
                DRAWN.with_borrow_mut(|d| d.push(item.CtlID));
                fill(item.hDC, item.CtlID);
            }
            _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
        }
        LRESULT(1)
    }

    unsafe fn make(
        class: PCWSTR,
        style: WINDOW_STYLE,
        [x, y, w, h]: [i32; 4],
        parent: Option<HWND>,
        id: usize,
    ) -> HWND {
        let ex = WINDOW_EX_STYLE::default();
        let id = (id > 0).then_some(HMENU(id as *mut _));
        unsafe {
            CreateWindowExW(ex, class, None, style, x, y, w, h, parent, id, None, None).unwrap()
        }
    }

    unsafe fn window() -> HWND {
        let class = w!("new_win.WholeTest");
        unsafe {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(owner),
                lpszClassName: class,
                ..Default::default()
            });
            make(class, WS_POPUP | WS_CLIPCHILDREN, [0, 0, 100, 60], None, 0)
        }
    }

    #[test]
    fn rows_of_a_list_are_drawn_by_the_window() {
        let work = || unsafe {
            let hwnd = window();
            let kind = WINDOW_STYLE((LBS_OWNERDRAWFIXED | LBS_NOINTEGRALHEIGHT) as u32);
            let style = WS_CHILD | WS_VISIBLE | kind;
            let list = make(w!("LISTBOX"), style, [10, 10, 80, 40], Some(hwnd), 3);
            SendMessageW(list, LB_SETITEMHEIGHT, Some(WPARAM(0)), Some(LPARAM(20)));
            for _ in 0..2 {
                SendMessageW(list, LB_ADDSTRING, None, Some(LPARAM(1)));
            }
            halo::popup(hwnd, (100, 60), 0);
            halo::reveal(hwnd, || {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            });
            let seen = || {
                let dc = GetDCEx(Some(hwnd), None, DCX_CACHE);
                let color = [20, 40].map(|y| GetPixel(dc, 50, y).0);
                ReleaseDC(Some(hwnd), dc);
                color
            };
            assert!(DRAWN.take().contains(&3));
            assert_eq!(seen(), [3, 3]);

            // The list paints itself, its rows still belong to the window.
            let _ = RedrawWindow(Some(list), None, None, RDW_INVALIDATE | RDW_UPDATENOW);
            assert_eq!(DRAWN.take(), [3, 3]);
            // Another row is chosen, the list draws that at once.
            SendMessageW(list, LB_SETCURSEL, Some(WPARAM(1)), None);
            assert!(DRAWN.take().contains(&3));
            // Together with everything else in the window.
            refresh(hwnd);
            assert!(DRAWN.take().contains(&3));
            assert_eq!(seen(), [3, 3]);
            let _ = DestroyWindow(hwnd);
        };
        let run = move || crate::message::tests::unseen(work);
        std::thread::spawn(run).join().unwrap();
    }

    #[test]
    fn everything_that_waits_is_drawn_together() {
        let work = || unsafe {
            let hwnd = window();
            let style = WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_OWNERDRAW as u32);
            let one = make(w!("BUTTON"), style, [0, 0, 40, 20], Some(hwnd), 1);
            let two = make(w!("BUTTON"), style, [50, 0, 40, 20], Some(hwnd), 2);
            halo::popup(hwnd, (100, 60), 0);
            halo::reveal(hwnd, || {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            });
            assert_eq!(DRAWN.take(), [2, 1]);

            // One of them asks and the other comes along.
            for button in [one, two] {
                let _ = InvalidateRect(Some(button), None, false);
            }
            let _ = UpdateWindow(two);
            assert_eq!(DRAWN.take(), [2, 1]);
            assert!(!GetUpdateRect(one, None, false).as_bool());

            hold(|| SendMessageW(one, BM_SETSTATE, Some(WPARAM(1)), None));
            assert_eq!(DRAWN.take(), []);

            let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOREDRAW;
            let _ = SetWindowPos(two, None, 50, 70, 0, 0, flags);
            let to = RECT {
                left: 5,
                top: 5,
                right: 105,
                bottom: 95,
            };
            resize(hwnd, to, &[Shape::all((100, 90), 0)]);
            assert_eq!(DRAWN.take(), [2, 1]);
            // It was drawn for the new size before the window had it.
            assert_eq!((ASKED.get(), size(hwnd)), ((100, 90), (100, 90)));
            let dc = GetDCEx(Some(hwnd), None, DCX_CACHE);
            let seen = [(60, 10), (10, 10), (60, 80)].map(|(x, y)| GetPixel(dc, x, y).0);
            ReleaseDC(Some(hwnd), dc);
            assert_eq!(seen, [GROUND, 1, 2]);

            // A window with the buttons in its own picture is asked only once.
            ANSWER.set(COMPLETE);
            refresh(hwnd);
            assert_eq!(DRAWN.take(), []);
            let dc = GetDCEx(Some(hwnd), None, DCX_CACHE);
            assert_eq!(GetPixel(dc, 10, 10).0, GROUND);
            ReleaseDC(Some(hwnd), dc);
            let _ = DestroyWindow(hwnd);
        };
        let run = move || crate::message::tests::unseen(work);
        std::thread::spawn(run).join().unwrap();
    }
}
