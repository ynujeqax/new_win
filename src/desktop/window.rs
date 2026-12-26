//! Win32 window lifetime and notifications. No pointers to a Rust controller
//! are stored in HWNDs. The outer pump drains events after native dispatch.
mod hint;
use super::{paint, view::*};
use crate::{
    message::{self, Mark, Message},
    popup,
    surface::{field, glass, halo, whole},
};
pub(super) use hint::TIMER as HINT_TIMER;
use new_win::{
    native::tasks,
    start::menu::{Layout, pixels},
};
use std::cell::RefCell;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
            LibraryLoader::GetModuleHandleW,
        },
        UI::{
            Accessibility::{CLSID_AccPropServices, IAccPropServices, PROPID_ACC_NAME},
            Controls::{
                DRAWITEMSTRUCT, EM_GETMARGINS, EM_GETSEL, EM_LIMITTEXT, EM_REPLACESEL,
                EM_SETCUEBANNER, EM_SETMARGINS, EM_SETSEL, ICC_STANDARD_CLASSES,
                INITCOMMONCONTROLSEX, InitCommonControlsEx,
            },
            Input::KeyboardAndMouse::{GetFocus, SetFocus},
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::{Error, HSTRING, Result, w},
};

pub const OPEN_SETTINGS: u32 = WM_APP + 45;
/// Between the caret of an empty field and its hint.
const CARET_ROOM: i32 = 2;

#[derive(Clone, Copy, Debug)]
pub enum Event {
    Wake,
    Close,
    Open,
    OpenSettings,
    /// The settings were written by another window.
    Settings,
    Change,
    Paste,
    Composition(u16, bool),
    Input,
    Action(u16),
    Context(u16),
    RowContext(u16),
    Reflow,
    LostCapture,
}

thread_local! {
    static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
    static CONFIRMING: std::cell::Cell<bool> = const {std::cell::Cell::new(false)};
    static LEAVING: std::cell::Cell<bool> = const {std::cell::Cell::new(false)};
}
fn emit(e: Event) {
    EVENTS.with_borrow_mut(|events| events.push(e));
}
/// From now on the window does not open again.
pub fn leave() {
    LEAVING.set(true);
}
pub fn events() -> Vec<Event> {
    EVENTS.take()
}
pub const WAKE: u32 = WM_APP + 12;

thread_local! {
    // The system cue is too dark on this background and cannot be recoloured.
    static CUES: RefCell<std::collections::HashMap<u16, String>> = RefCell::default();
    static CARET: std::cell::Cell<Option<HBITMAP>> = const { std::cell::Cell::new(None) };
}

/// Asks a field to show or hide its caret.
const CARET_CHANGED: u32 = WM_APP + 51;
/// The text that the caret stands in is on the screen.
const CARET_MOVED: u32 = WM_APP + 52;

/// The caret of the design is wider than the one of Windows, has a colour and
/// stands before the hint. Comes after every message, because the field moves
/// its caret by itself. `renew` when it has just made one of its own.
unsafe fn caret(field: HWND, search: bool, empty: bool, renew: bool) {
    unsafe {
        if search && !paint::lit(empty) {
            if renew || CARET.get().is_some() {
                let _ = DestroyCaret();
            }
            drop_caret();
            return;
        }
        let mut area = RECT::default();
        let _ = GetClientRect(field, &mut area);
        // A sent message would come back here.
        let margins = DefSubclassProc(field, EM_GETMARGINS, WPARAM(0), LPARAM(0)).0;
        let margin = (margins & 0xffff) as i32;
        let made = renew || CARET.get().is_none();
        if made {
            let mut width = 0u32;
            let to = Some((&raw mut width).cast());
            let _ = SystemParametersInfoW(SPI_GETCARETWIDTH, 0, to, Default::default());
            let (w, h) = (margin.max(width as i32), area.bottom);
            let mask = vec![paint::caret_mask(); (w * h).max(0) as usize];
            let shape = CreateBitmap(w, h, 1, 32, Some(mask.as_ptr().cast()));
            if CreateCaret(field, Some(shape), 0, 0).is_err() {
                let _ = DeleteObject(shape.into());
                return;
            }
            drop_caret();
            CARET.set(Some(shape));
            // The field puts its caret back to the end of the selection.
            let (mut from, mut to) = (0u32, 0u32);
            let ends = (
                WPARAM((&raw mut from) as usize),
                LPARAM((&raw mut to) as isize),
            );
            DefSubclassProc(field, EM_GETSEL, ends.0, ends.1);
            DefSubclassProc(field, EM_SETSEL, WPARAM(from as usize), LPARAM(to as isize));
        }
        let mut at = POINT::default();
        if empty && GetCaretPos(&mut at).is_ok() && at.x != 0 {
            let _ = SetCaretPos(0, at.y);
        }
        if made {
            let _ = ShowCaret(Some(field));
        }
    }
}

fn drop_caret() {
    if let Some(old) = CARET.take() {
        let _ = unsafe { DeleteObject(old.into()) };
    }
}

unsafe extern "system" fn editor_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _data: usize,
) -> LRESULT {
    let control = unsafe { GetDlgCtrlID(hwnd) } as u16;
    if msg == WM_IME_STARTCOMPOSITION {
        emit(Event::Composition(control, true));
    } else if msg == WM_IME_ENDCOMPOSITION {
        let result = unsafe { DefSubclassProc(hwnd, msg, w, l) };
        emit(Event::Composition(control, false));
        return result;
    }
    if msg == WM_PASTE && control == EDIT {
        emit(Event::Paste);
        return LRESULT(0);
    }
    if msg == WM_CONTEXTMENU && control == EDIT {
        emit(Event::Context(EDIT));
        return LRESULT(0);
    }
    let contrast = crate::theme::Theme::high_contrast();
    if msg == EM_SETCUEBANNER && l.0 != 0 && !contrast {
        let cue = unsafe { windows::core::PCWSTR(l.0 as *const u16).to_string() };
        CUES.with_borrow_mut(|c| c.insert(control, cue.unwrap_or_default()));
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        return LRESULT(1);
    }
    // The text and the hint reach the screen in one picture.
    if msg == WM_ERASEBKGND && !contrast {
        return LRESULT(1);
    }
    if msg == WM_PAINT && !contrast {
        return paint::buffered(hwnd);
    }
    unsafe {
        if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(editor_proc), id);
            CUES.with_borrow_mut(|c| c.remove(&control));
            return DefSubclassProc(hwnd, msg, w, l);
        }
        // Ask the edit itself. A sent message would come back to this function.
        let empty = || DefSubclassProc(hwnd, WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0)).0 == 0;
        let before = empty();
        if msg == WM_PRINTCLIENT && !contrast {
            let dc = HDC(w.0 as *mut _);
            paint::field(hwnd, dc);
            let result = DefSubclassProc(hwnd, msg, w, l);
            if before {
                CUES.with_borrow(|c| {
                    if let Some(cue) = c.get(&control) {
                        paint::cue(hwnd, dc, cue);
                    }
                });
            }
            return result;
        }
        // The field draws every change of its text at once. The hint, the outline
        // and the results that follow would come one by one.
        let aside = !contrast
            && match msg {
                EM_REPLACESEL | WM_CHAR | WM_KEYDOWN | WM_SETTEXT => true,
                WM_CUT | WM_CLEAR | WM_UNDO => true,
                WM_SETFOCUS | WM_KILLFOCUS | WM_LBUTTONDOWN => before,
                _ => false,
            }
            && IsWindowVisible(hwnd).as_bool();
        if aside {
            DefSubclassProc(hwnd, WM_SETREDRAW, WPARAM(0), LPARAM(0));
            // The caret would reach its new place before the text.
            if HideCaret(Some(hwnd)).is_ok() {
                let _ = PostMessageW(Some(hwnd), CARET_MOVED, WPARAM(0), LPARAM(0));
            }
        }
        let result = DefSubclassProc(hwnd, msg, w, l);
        if aside {
            DefSubclassProc(hwnd, WM_SETREDRAW, WPARAM(1), LPARAM(0));
        }
        if aside || before != empty() {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        if msg == CARET_MOVED {
            let _ = UpdateWindow(hwnd);
            let _ = ShowCaret(Some(hwnd));
        }
        if msg == WM_KILLFOCUS {
            drop_caret();
        } else if !contrast && GetFocus() == hwnd {
            let renew = matches!(msg, WM_SETFOCUS | WM_SETFONT | WM_INPUTLANGCHANGE);
            caret(hwnd, control == EDIT, empty(), renew);
        }
        result
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // All pointers below are borrowed strictly for this synchronous Windows callback.
    unsafe {
        match msg {
            WM_PAINT => return whole::paint(hwnd),
            WM_PRINTCLIENT => {
                let panel = GetDlgCtrlID(hwnd) as u16 == PANEL;
                if paint::background(HDC(w.0 as *mut _), hwnd, panel) {
                    return whole::COMPLETE;
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_DRAWITEM if l.0 != 0 => {
                let item = &*(l.0 as *const DRAWITEMSTRUCT);
                // The buttons of the inner panel have no halo to do it.
                if !whole::button(hwnd, item) {
                    paint::button(item);
                }
                return LRESULT(1);
            }
            WM_CTLCOLOREDIT => return LRESULT(paint::edit_color(HDC(w.0 as *mut _))),
            WM_CTLCOLORBTN => return crate::surface::unfilled(),
            WM_COMMAND if l.0 != 0 => {
                let id = w.0 as u16;
                let code = (w.0 >> 16) as u32;
                match (id, code) {
                    (INPUT, EN_CHANGE) => emit(Event::Input),
                    (EDIT, EN_CHANGE) => emit(Event::Change),
                    (EDIT, EN_SETFOCUS | EN_KILLFOCUS) => {
                        paint::focus(code == EN_SETFOCUS);
                        let _ = InvalidateRect(Some(hwnd), None, false);
                        // This button repeats the outline of the field.
                        if let Ok(clear) = GetDlgItem(Some(hwnd), i32::from(CLEAR)) {
                            let _ = InvalidateRect(Some(clear), None, false);
                        }
                    }
                    (_, BN_CLICKED) if id != EDIT && id != INPUT => emit(Event::Action(id)),
                    // Quick presses on an arrow all count.
                    (PREV | NEXT | BACKWARD | FORWARD, BN_DOUBLECLICKED) => emit(Event::Action(id)),
                    _ => {}
                }
            }
            WM_CONTEXTMENU => {
                let id = GetDlgCtrlID(HWND(w.0 as *mut _)) as u16;
                if matches!(id, 0 | ALL | WEB | UNDO) {
                    emit(Event::Context(id));
                } else if matches!(id, FIRST..SORT | ITEM..LIMIT) {
                    // (-1, -1) is the keyboard invocation. A pointer
                    // invocation belongs to the row pressed before release.
                    emit(if l.0 as i32 == -1 {
                        Event::Context(id)
                    } else {
                        Event::RowContext(id)
                    });
                }
            }
            WM_CANCELMODE | WM_CAPTURECHANGED if GetDlgCtrlID(hwnd) as u16 != PANEL => {
                emit(Event::LostCapture);
                return DefWindowProcW(hwnd, msg, w, l);
            }
            WM_ACTIVATE if w.0 as u16 == WA_INACTIVE as u16 && !CONFIRMING.get() => {
                emit(Event::Close);
                // A sent activation message does not itself return from GetMessage.
                let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            }
            // A native dialog can dispatch worker notifications in its own loop.
            WAKE => emit(Event::Wake),
            OPEN_SETTINGS => emit(Event::OpenSettings),
            tasks::OPEN_START if LEAVING.get() => {}
            tasks::OPEN_START => {
                emit(Event::Open);
                // A sent message does not return from GetMessage.
                let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
                return LRESULT(1);
            }
            tasks::SETTINGS_CHANGED => emit(Event::Settings),
            WM_CLOSE => emit(Event::Close),
            WM_SETTINGCHANGE if w.0 as u32 == SPI_SETDESKWALLPAPER.0 => glass::changed(),
            WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE | WM_THEMECHANGED => {
                glass::changed();
                emit(Event::Reflow)
            }
            glass::CHANGED if IsWindowVisible(hwnd).as_bool() => whole::refresh(hwnd),
            // It is painted anew when it opens. Only the glass takes long.
            glass::CHANGED => paint::renew_glass(),
            WM_DESTROY if GetDlgCtrlID(hwnd) as u16 != PANEL => PostQuitMessage(0),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
    }
    LRESULT(0)
}

fn control_ids() -> impl Iterator<Item = u16> {
    (EDIT..PIN).chain(PIN..=MY_FILES).chain(INPUT..PANEL_END)
}

/// Where the window is and what its edge looks like.
#[derive(Clone, Default, PartialEq)]
struct Outline {
    place: RECT,
    shapes: Vec<halo::Shape>,
    look: Option<(halo::Depth, COLORREF)>,
    shade: Option<halo::Shade>,
}

pub struct Window {
    pub handle: HWND,
    hint: hint::Hint,
    handles: [HWND; PANEL_END as usize],
    pub order: Vec<u16>,
    pub dpi: u32,
    pub effects: bool,
    pub animations: bool,
    stationary: Option<POINT>,
    /// The whole search field in this window.
    field: RECT,
    /// Windows puts its glass below the window.
    glass: bool,
    /// Its transparency effects are on.
    system: bool,
    edits_opaque: bool,
    area: RECT,
    outline: Outline,
    next: Option<Outline>,
    accessibility: Option<IAccPropServices>,
    search_name: &'static str,
    /// Tells about another text size while the window lives.
    _text: Option<windows::UI::ViewManagement::UISettings>,
    runtime: crate::surface::Runtime,
}

impl Window {
    pub fn new() -> Result<Self> {
        let runtime = crate::surface::Runtime::enter()?;
        unsafe {
            let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_STANDARD_CLASSES,
            });
            let instance: HINSTANCE = GetModuleHandleW(None)?.into();
            let class = tasks::Surface::Start.class();
            let spec = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: class,
                ..Default::default()
            };
            if RegisterClassW(&spec) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(Error::from_thread());
            }

            let handle = CreateWindowExW(
                WS_EX_APPWINDOW,
                class,
                w!("new_win · Start"),
                WS_POPUP | WS_CLIPCHILDREN,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(instance),
                None,
            )?;

            let mut window = Self {
                handle,
                hint: hint::Hint::default(),
                handles: [HWND::default(); PANEL_END as usize],
                order: Vec::new(),
                dpi: crate::theme::dpi(handle),
                effects: false,
                animations: false,
                stationary: None,
                field: RECT::default(),
                glass: false,
                system: false,
                edits_opaque: true,
                area: RECT::default(),
                outline: Outline::default(),
                next: None,
                search_name: "",
                _text: (!cfg!(test))
                    .then(|| runtime.watch_text_size(handle).ok())
                    .flatten(),
                runtime,
                accessibility: CoCreateInstance(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER)
                    .ok(),
            };

            let panel = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                w!(""),
                WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                0,
                0,
                1,
                1,
                Some(handle),
                Some(HMENU(PANEL as usize as *mut _)),
                Some(instance),
                None,
            )?;
            window.handles[PANEL as usize] = panel;
            for id in control_ids() {
                let (cls, style) = if id == EDIT || id == INPUT {
                    (w!("EDIT"), ES_AUTOHSCROLL)
                } else {
                    (w!("BUTTON"), BS_OWNERDRAW)
                };
                let child = CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    cls,
                    w!(""),
                    WS_CHILD | WS_TABSTOP | WS_CLIPSIBLINGS | WINDOW_STYLE(style as u32),
                    0,
                    0,
                    1,
                    1,
                    Some(if id > PANEL { panel } else { handle }),
                    Some(HMENU(id as usize as *mut _)),
                    Some(instance),
                    None,
                )?;
                window.handles[id as usize] = child;
            }

            glass::follow(handle, Some(glass::CHANGED));
            for id in [EDIT, INPUT] {
                SetWindowSubclass(window.child(id), Some(editor_proc), 1, 0).ok()?;
                field::take_whole(window.child(id));
            }
            SendMessageW(window.child(INPUT), EM_LIMITTEXT, Some(WPARAM(512)), None);
            SendMessageW(window.child(EDIT), EM_LIMITTEXT, Some(WPARAM(512)), None);
            Ok(window)
        }
    }

    pub fn layout(&mut self) -> Result<Layout> {
        self.area = tasks::work_area(true)?;
        if !cfg!(test) {
            crate::theme::set_text_size(crate::theme::text_within(
                self.handle,
                self.runtime.text_size(),
                self.area,
            ));
        }
        self.dpi = crate::theme::dpi(self.handle);

        self.effects = !crate::theme::Theme::high_contrast();
        self.system = self.edits_opaque && self.effects && self.runtime.effects_allowed();
        self.animations = self.system && self.runtime.animations_allowed();

        self.hide_hint();
        // An EDIT retains its font until WM_SETFONT or destruction.
        for id in [EDIT, INPUT] {
            unsafe {
                SendMessageW(self.child(id), WM_SETFONT, None, None);
            }
        }
        paint::clear();
        paint::focus(self.focus_id() == EDIT);
        let logical = |p: i32| p * 96 / self.dpi as i32;
        Ok(Layout::fit(
            logical(self.area.right - self.area.left),
            logical(self.area.bottom - self.area.top),
        ))
    }

    /// Whether the place for the window changed since `layout`.
    pub fn outdated(&self) -> bool {
        self.dpi != crate::theme::dpi(self.handle)
            || tasks::work_area(true).is_ok_and(|area| area != self.area)
    }

    pub fn work_height(&self) -> i32 {
        (self.area.bottom - self.area.top) * 96 / self.dpi as i32
    }
    pub fn child(&self, id: u16) -> HWND {
        self.handles[id as usize]
    }

    pub fn id(&self, hwnd: HWND) -> u16 {
        if hwnd == self.child(PANEL) {
            return PANEL;
        }
        self.order
            .iter()
            .copied()
            .find(|id| self.child(*id) == hwnd)
            .unwrap_or(0)
    }

    pub fn focus_id(&self) -> u16 {
        self.id(unsafe { GetFocus() })
    }
    pub fn focus(&self, id: u16) {
        if !unsafe { IsWindowVisible(self.handle) }.as_bool() {
            return;
        }
        let child = if id == PANEL || self.order.contains(&id) {
            self.child(id)
        } else {
            self.child(EDIT)
        };
        unsafe {
            let _ = SetFocus(Some(child));
        }
    }

    pub fn tab(&self, previous: bool) {
        let active = self.focus_id();
        let layer = self.order.iter().any(|&id| id > PANEL && id != UNDO);
        let order: Vec<_> = self
            .order
            .iter()
            .copied()
            .filter(|&id| {
                (!layer || id > PANEL)
                    && unsafe {
                        windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(self.child(id))
                            .as_bool()
                    }
            })
            .collect();
        if order.is_empty() {
            return;
        }
        let n = order.len();
        let next = match (order.iter().position(|id| *id == active), previous) {
            // A neutral panel has focus but is not a tab stop.
            (None, false) => 0,
            (None, true) => n - 1,
            (Some(pos), false) => (pos + 1) % n,
            (Some(pos), true) => (pos + n - 1) % n,
        };
        self.focus(order[next]);
    }

    pub fn text(&self, id: u16) -> String {
        let mut buffer = [0u16; 514];
        let length = unsafe { GetWindowTextW(self.child(id), &mut buffer) };
        String::from_utf16_lossy(&buffer[..length as usize])
    }

    pub fn set_query(&self, text: &str) -> Result<()> {
        let edit = self.child(EDIT);
        let end = text.encode_utf16().count();
        unsafe {
            SetWindowTextW(edit, &HSTRING::from(text))?;
            SendMessageW(
                edit,
                windows::Win32::UI::Controls::EM_SETSEL,
                Some(WPARAM(end)),
                Some(LPARAM(end as isize)),
            );
        }
        self.focus(EDIT);
        Ok(())
    }

    pub fn clear(&self) {
        unsafe {
            let _ = SetWindowTextW(self.child(EDIT), w!(""));
        }
        self.focus(EDIT);
    }

    /// Takes the keyboard at once, but stays off the screen until `uncover`.
    pub fn show(&self) {
        halo::cover(self.handle, true);
        unsafe {
            let _ = ShowWindow(self.handle, SW_SHOW);
            let _ = SetForegroundWindow(self.handle);
        }
        self.focus(EDIT);
    }

    pub fn pause_hover(&mut self) {
        self.hide_hint();
        paint::hover(0);
        let mut cursor = POINT::default();
        self.stationary = unsafe { GetCursorPos(&mut cursor) }.ok().map(|_| cursor);
    }

    /// The keyboard shows its place on a button and in an empty field, the
    /// pointer hides it.
    pub fn keys(&self, active: bool) {
        let id = self.focus_id();
        if paint::keys(active) == active {
            return;
        }
        if id == EDIT {
            self.repaint_field();
            unsafe {
                let _ = UpdateWindow(self.handle);
                SendMessageW(self.child(EDIT), CARET_CHANGED, None, None);
            }
        } else if id != 0 {
            unsafe {
                let _ = InvalidateRect(Some(self.child(id)), None, false);
            }
        }
    }

    fn repaint_field(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.handle), Some(&self.field), false);
            // This button repeats the outline of the field.
            let _ = InvalidateRect(Some(self.child(CLEAR)), None, false);
        }
    }

    /// The control under the pointer. The field reaches around its text.
    pub fn under(&self, hwnd: HWND, mut point: POINT) -> u16 {
        if hwnd != self.handle {
            return self.id(hwnd);
        }
        unsafe {
            let _ = ScreenToClient(hwnd, &mut point);
            if PtInRect(&self.field, point).as_bool() {
                EDIT
            } else {
                0
            }
        }
    }

    pub fn mouse(&mut self, hwnd: HWND, point: POINT) {
        if self.stationary == Some(point) {
            return;
        }
        self.stationary = None;
        let id = self.under(hwnd, point);
        let old = paint::hover(id);
        if id == old {
            return;
        }
        self.track(hwnd, id);
        for item in [id, old] {
            if item == EDIT {
                self.repaint_field();
            } else if item > EDIT {
                for item in std::iter::once(item).chain(paint::half(item)) {
                    unsafe {
                        let _ = InvalidateRect(Some(self.child(item)), None, false);
                    }
                }
            }
        }
    }

    /// Behind glass a field that paints itself would have holes.
    fn keep_opaque(&mut self) -> bool {
        for id in [EDIT, INPUT] {
            let field = self.child(id);
            unsafe {
                SetWindowLongPtrW(field, GWL_EXSTYLE, WS_EX_LAYERED.0 as isize);
                if SetLayeredWindowAttributes(field, COLORREF(0), 255, LWA_ALPHA).is_err() {
                    SetWindowLongPtrW(field, GWL_EXSTYLE, 0);
                    self.edits_opaque = false;
                }
            }
        }
        self.edits_opaque
    }

    /// A field is as high as its line, so that the text stands in the middle of
    /// its place. Before the text there is room for the caret.
    fn place_field(&self, id: u16, (x, y, w, h): Bounds, font: HFONT) -> Result<()> {
        self.set_font(id, font);
        let p = |n| pixels(n, self.dpi);
        let mut metric = TEXTMETRICW::default();
        unsafe {
            let dc = GetDC(None);
            let old = SelectObject(dc, font.into());
            let _ = GetTextMetricsW(dc, &mut metric);
            SelectObject(dc, old);
            ReleaseDC(None, dc);
            SetWindowPos(
                self.child(id),
                None,
                p(x) - p(CARET_ROOM),
                (p(y) + p(y + h) - metric.tmHeight) / 2,
                p(x + w) - p(x) + p(CARET_ROOM),
                metric.tmHeight,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW | SWP_SHOWWINDOW,
            )
        }
    }

    /// The same text must not move, so a font is set only when it is another
    /// one, and the margins do not follow it.
    fn set_font(&self, id: u16, font: HFONT) {
        let field = self.child(id);
        unsafe {
            if SendMessageW(field, WM_GETFONT, None, None).0 != font.0 as isize {
                let font = WPARAM(font.0 as usize);
                SendMessageW(field, WM_SETFONT, Some(font), Some(LPARAM(0)));
                let both = WPARAM((EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize);
                let room = LPARAM(pixels(CARET_ROOM, self.dpi) as isize);
                SendMessageW(field, EM_SETMARGINS, Some(both), Some(room));
            }
        }
    }

    fn hide(&self, id: u16) {
        let still = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW;
        unsafe {
            let _ = SetWindowPos(self.child(id), None, 0, 0, 0, 0, still | SWP_HIDEWINDOW);
        }
    }

    /// Draws everything once before the window opens. The first drawing takes
    /// longer than all later ones.
    pub fn rehearse(&self) {
        halo::prepare(self.handle, &self.outline.shapes);
        whole::refresh(self.handle);
    }

    pub fn uncover(&self) {
        // The menu can grow later.
        let mut area = RECT::default();
        if self.effects && !self.glass && unsafe { GetWindowRect(self.handle, &mut area) }.is_ok() {
            area.top = area.top.min(self.area.top);
            glass::arrive(self.handle, area);
        }
        // Out of the bar.
        halo::rise(self.handle, 24);
        halo::uncover_with(self.handle, tasks::show_bar);
    }

    /// Shows everything that `render` has prepared as one picture.
    pub fn present(&mut self) {
        let Some(next) = self.next.take() else {
            return;
        };
        let (place, shapes) = (next.place, &next.shapes);
        halo::shade(self.handle, halo::Under::Card, next.shade);
        unsafe {
            if !IsWindowVisible(self.handle).as_bool() {
                let (w, h) = (place.right - place.left, place.bottom - place.top);
                let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOREDRAW;
                let _ = SetWindowPos(self.handle, None, place.left, place.top, w, h, flags);
                halo::shape(self.handle, shapes, next.look);
            } else if next == self.outline {
                whole::refresh(self.handle);
            } else {
                if next.look != self.outline.look {
                    halo::shape(self.handle, &self.outline.shapes, next.look);
                }
                whole::resize(self.handle, place, shapes);
            }
        }
        self.outline = next;
    }

    fn position(&self, hwnd: HWND, (x, y, w, h): Bounds) -> Result<()> {
        let p = |n| pixels(n, self.dpi);
        unsafe {
            SetWindowPos(
                hwnd,
                None,
                p(x),
                p(y),
                p(x + w) - p(x),
                p(y + h) - p(y),
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW | SWP_SHOWWINDOW,
            )?;
        }
        Ok(())
    }

    pub fn render(&mut self, mut frame: Frame) -> Result<()> {
        let dpi = self.dpi;
        let p = |n| pixels(n, dpi);
        frame.covered = frame.hide_search;
        let large = frame.appearance.large;
        let area_height = self.work_height();
        if let Some(layer) = &mut frame.overlay {
            let y = layer.rect.1.max(frame.height + 24 - area_height);
            layer.rect.1 = y;
            frame.pad = (-y).max(0);
            frame.covered |= y < if large { 66 - frame.search_shift } else { 52 }
                && y + layer.rect.3 > 20 - frame.search_shift;
        }
        let diameter = p(2 * frame.overlay.as_ref().map_or(0, |l| l.radius()));
        let panel = frame.overlay.as_ref().map(|l| l.rect);
        let pad = frame.pad;
        let covered = frame.covered;
        let (w, h) = (p(frame.width), p(frame.height + pad));
        let edit = self.child(EDIT);
        let active = self.focus_id();
        let mut order = if covered { Vec::new() } else { vec![EDIT] };
        order.extend(frame.controls.iter().map(|c| c.id));
        let mut placement = Vec::new();
        for c in &frame.controls {
            placement.push((c.id, HSTRING::from(&c.name), c.text.clone(), c.disabled));
        }
        let name = frame.search_name;
        let editor = if large {
            (
                68,
                35 - frame.search_shift,
                frame.width - if frame.query_present { 144 } else { 110 },
                21,
            )
        } else {
            (
                60,
                26,
                frame.width - if frame.query_present { 130 } else { 94 },
                20,
            )
        };
        let wanted = self.effects && frame.appearance.glass && frame.appearance.opacity < 100;
        let requested = wanted && self.system;
        if self.glass != requested {
            self.glass = super::surface::backdrop(self.handle, requested) && self.keep_opaque();
            if requested && !self.glass {
                self.system = false;
            }
        }
        let left = self.area.left + (self.area.right - self.area.left - w) / 2;
        let top = self.area.bottom - p(12) - h;
        frame.glass = (wanted && !self.glass).then(|| (self.handle, (left, top + p(pad))));
        self.field = if frame.covered {
            RECT::default()
        } else {
            let (x, y, w, h) = frame.field();
            RECT {
                left: p(x),
                top: p(y + frame.pad),
                right: p(x + w),
                bottom: p(y + h + frame.pad),
            }
        };
        frame.translucent = self.glass;
        let shade = frame.dimmed().map(|footer| {
            let [r, g, b] = super::material::SHADE;
            halo::Shade {
                over: COLORREF(u32::from_le_bytes([r, g, b, 0])),
                share: super::material::SHADED.into(),
                to: if footer {
                    h
                } else {
                    h - p(frame.appearance.footer())
                },
            }
        });
        let (font, places) = paint::install(frame);
        self.validate_hint();
        unsafe {
            let mut shapes = vec![halo::Shape {
                area: RECT {
                    left: 0,
                    top: p(pad),
                    right: w,
                    bottom: h,
                },
                diameter: p(40),
            }];
            if let Some((x, y, l, b)) = panel {
                shapes.push(halo::Shape {
                    area: RECT {
                        left: p(x),
                        top: p(pad + y),
                        right: p(x + l),
                        bottom: p(pad + y + b),
                    },
                    diameter,
                });
            }
            self.next = Some(Outline {
                place: RECT {
                    left,
                    top,
                    right: left + w,
                    bottom: top + h,
                },
                shapes,
                look: (!crate::theme::Theme::high_contrast())
                    .then(|| (halo::Depth::Window, crate::theme::rgb(0x474747))),
                shade,
            });
            for &id in &self.order {
                if !order.contains(&id) {
                    self.hide(id);
                }
            }
            self.order = order;
            if name != self.search_name {
                self.search_name = name;
                let cue = HSTRING::from(name);
                SendMessageW(
                    edit,
                    EM_SETCUEBANNER,
                    Some(WPARAM(1)),
                    Some(LPARAM(cue.as_ptr() as isize)),
                );
                if let Some(annotations) = &self.accessibility {
                    let _ = annotations.SetHwndPropStr(
                        edit,
                        OBJID_CLIENT.0 as u32,
                        0,
                        PROPID_ACC_NAME,
                        &cue,
                    );
                }
            }
            if covered {
                self.hide(EDIT);
            } else {
                let place = (editor.0, editor.1 + pad, editor.2, editor.3);
                self.place_field(EDIT, place, font)?;
            }
            let popup = self.child(PANEL);
            if let Some((x, y, width, height)) = panel {
                let size = (p(width), p(height));
                halo::clip(popup, &[halo::Shape::all(size, diameter)]);
                SetWindowPos(
                    popup,
                    Some(HWND_TOP),
                    p(x),
                    p(y + pad),
                    size.0,
                    size.1,
                    SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOREDRAW,
                )?;
            } else {
                self.hide(PANEL);
            }
            for ((id, label, text, disabled), mut bounds) in placement.into_iter().zip(places) {
                let child = self.child(id);
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(child, !disabled);
                if id < PANEL {
                    bounds.1 += pad;
                }
                if id == INPUT {
                    SendMessageW(
                        child,
                        EM_SETCUEBANNER,
                        Some(WPARAM(1)),
                        Some(LPARAM(label.as_ptr() as isize)),
                    );
                    if let Some(a) = &self.accessibility {
                        let _ = a.SetHwndPropStr(
                            child,
                            OBJID_CLIENT.0 as u32,
                            0,
                            PROPID_ACC_NAME,
                            &label,
                        );
                    }
                    if self.text(INPUT) != text {
                        SetWindowTextW(child, &HSTRING::from(text))?;
                    }
                } else {
                    SetWindowTextW(child, &label)?;
                }
                if id == INPUT {
                    self.place_field(INPUT, bounds, font)?;
                } else {
                    self.position(child, bounds)?;
                }
            }
            if active != 0 && !(active == PANEL && panel.is_some()) && !self.order.contains(&active)
            {
                self.focus(EDIT);
            }
        }
        Ok(())
    }

    pub fn modal<T>(&self, show: impl FnOnce(HWND) -> T) -> Option<T> {
        if cfg!(test)
            || !unsafe { IsWindowVisible(self.handle) }.as_bool()
            || CONFIRMING.replace(true)
        {
            return None;
        }
        let result = show(self.handle);
        CONFIRMING.set(false);
        Some(result)
    }

    /// While Windows asks for administrator rights, Start is not in front. It
    /// must not close as if the user had left it.
    pub fn hold(&self, on: bool) {
        CONFIRMING.set(on);
    }

    pub fn confirm(&self, uk: bool, title: &str, body: &str, action: &str) -> bool {
        self.modal(|owner| {
            message::show(
                Some(owner),
                &Message {
                    title,
                    body,
                    note: "",
                    mark: Mark::Question,
                    action: Some(message::Action {
                        label: action,
                        danger: false,
                    }),
                    dismiss: if uk { "Скасувати" } else { "Cancel" },
                },
            )
        }) == Some(true)
    }

    pub fn inform(&self, title: &str, body: &str, error: bool) {
        self.modal(|owner| {
            message::show(
                Some(owner),
                &Message {
                    title,
                    body,
                    note: "",
                    mark: if error {
                        Mark::Warning
                    } else {
                        Mark::Information
                    },
                    action: None,
                    dismiss: "OK",
                },
            )
        });
    }

    pub fn popup(&self, id: u16, entries: &[(usize, &str)]) -> Result<i32> {
        let rows = entries.iter().map(|&(id, label)| {
            // The labels are written for a system menu.
            popup::Row::command(id, &label.replace("&&", "&"), "")
        });
        self.menu(id, rows.collect())
    }

    pub fn menu(&self, id: u16, rows: Vec<popup::Row>) -> Result<i32> {
        #[cfg(test)]
        if let Some(choice) = super::scenarios::chosen(&rows) {
            return Ok(choice);
        }
        let mut rect = RECT::default();
        unsafe { GetWindowRect(self.child(id), &mut rect)? }
        // Beside a pin or a row, so that its name stays in sight.
        let place = if (FIRST..SORT).contains(&id) {
            let p = |n| pixels(n, self.dpi);
            popup::Place::Side(RECT {
                left: rect.left - p(4),
                top: rect.top - p(9),
                right: rect.right + p(4),
                ..rect
            })
        } else {
            popup::Place::Below(rect)
        };
        self.modal(|owner| popup::show(owner, rows, place, &popup::START))
            .unwrap_or(Ok(0))
            .map(|id| id as i32)
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            if let Some(annotations) = &self.accessibility
                && !self.child(EDIT).is_invalid()
            {
                let _ = annotations.ClearHwndProps(
                    self.child(EDIT),
                    OBJID_CLIENT.0 as u32,
                    0,
                    &[PROPID_ACC_NAME],
                );
            }
            let _ = DestroyWindow(self.handle);
        }
        paint::clear();
        let _ = events();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Controls::EM_GETMARGINS;
    #[test]
    fn controls_can_be_built_and_reflowed_without_showing_the_window() -> Result<()> {
        use new_win::start::{menu::Menu, settings::Settings};
        let mut window = Window::new()?;
        let layout = window.layout()?;
        let mut menu = Menu::new(layout, Settings::default());
        for id in control_ids() {
            assert!(!window.child(id).is_invalid());
            assert_eq!(unsafe { GetDlgCtrlID(window.child(id)) } as u16, id);
        }
        for q in ["", "2.5 GiB in MiB", "1/0", ""] {
            menu.set_query(q.into());
            let frame = Frame::build(&menu, window.dpi, Notice::Idle, &Default::default());
            window.render(frame)?;
            assert!(!unsafe { IsWindowVisible(window.handle) }.as_bool());
            assert_eq!(window.order.contains(&COPY), q.starts_with("2."));
            assert_eq!(window.order.contains(&POWER), q.is_empty());
            // The text of the field may not jump from one picture to the next.
            let edit = window.child(EDIT);
            let margins = unsafe { SendMessageW(edit, EM_GETMARGINS, None, None) };
            assert_eq!(margins.0, pixels(CARET_ROOM, window.dpi) as isize);
            if q.is_empty() {
                let name = paint::hint_text(POWER).expect("icon-only power button");
                let dims = paint::prepare_hint(&name, pixels(512, window.dpi)).unwrap();
                assert!(dims.0 > pixels(24, window.dpi) && dims.0 <= pixels(320, window.dpi));
                window.delay_hint(POWER, true);
                window.show_hint()?;
                assert!(!window.hide_hint(), "hidden owner may not expose a popup");
                window.delay_hint(POWER, false);
            } else {
                assert!(paint::hint_text(POWER).is_none());
            }
        }
        Ok(())
    }

    #[test]
    fn a_pointer_that_only_lies_there_marks_nothing_until_it_moves() -> Result<()> {
        use new_win::start::{menu::Menu, settings::Settings};
        let mut window = Window::new()?;
        let menu = Menu::new(window.layout()?, Settings::default());
        let frame = Frame::build(&menu, window.dpi, Notice::Idle, &Default::default());
        window.render(frame)?;
        let at = POINT { x: 5, y: 5 };
        // Windows tells the place of the pointer only on the desktop in use.
        window.stationary = Some(at);
        window.mouse(window.child(POWER), at);
        assert_eq!(paint::hover(0), 0);
        window.mouse(window.child(POWER), POINT { x: 6, ..at });
        assert_eq!(paint::hover(0), POWER);
        // Back at the same place it is a pointer in use.
        window.mouse(window.child(POWER), at);
        assert_eq!(paint::hover(0), POWER);
        Ok(())
    }

    #[test]
    fn an_empty_field_is_calm_until_a_key_or_a_query() {
        paint::focus(true);
        paint::keys(false);
        assert!(!paint::lit(true) && paint::lit(false));
        paint::keys(true);
        assert!(paint::lit(true));
        paint::focus(false);
        assert!(!paint::lit(true) && !paint::lit(false));
    }

    #[test]
    fn effect_probe_survives_repeated_window_and_layout_lifetimes() -> Result<()> {
        for _ in 0..4 {
            let mut window = Window::new()?;
            for _ in 0..5 {
                window.layout()?;
                assert!(!unsafe { IsWindowVisible(window.handle) }.as_bool());
            }
        }
        Ok(())
    }

    #[test]
    fn every_button_has_one_in_bounds_native_slot() {
        let mut slots = [false; PANEL_END as usize];
        slots[PANEL as usize] = true;
        for id in control_ids() {
            let entry = &mut slots[id as usize];
            assert!(!*entry, "duplicate control {id}");
            *entry = true;
        }
        for id in (EDIT..PIN).chain(PIN..=MY_FILES).chain(PANEL..PANEL_END) {
            assert!(slots[id as usize], "unallocated control {id}");
        }
    }
}
