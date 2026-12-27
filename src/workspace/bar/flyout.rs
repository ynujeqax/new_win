//! One owned panel per taskbar thread. Its controller lives outside the
//! window procedure. Only the current drawing instructions are thread-local.
pub(super) mod paint;
use super::*;
use crate::{
    surface,
    workspace::{controls, window::emit},
};
use new_win::start::menu::pixels;
use std::cell::{Cell, RefCell};
use windows::{
    Win32::{
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::Controls::{
            DRAWITEMSTRUCT, EM_LIMITTEXT, EM_SETMARGINS, EM_SETSEL, ODS_FLAGS, ODS_FOCUS,
            ODS_SELECTED,
        },
    },
    core::{Error, w},
};

pub const FIRST_ID: u16 = 300;
/// A panel of no button, in the corner above the end of the bar. The number 0
/// puts it over the middle.
pub const CORNER: u16 = 299;
/// A panel in the middle of the screen, also while the bar is hidden.
pub const MIDDLE: u16 = 298;
/// A small one low in the middle, also while the bar is hidden.
pub const LOW: u16 = 297;
/// The bar looks every 400 ms, so a name comes after about half a second.
const REST: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Heading,
    /// A heading that opens a choice, and whether it closes it again.
    Title(bool),
    Weekday,
    /// An icon with its side, and the same in a quiet colour.
    Glyph(i32),
    Tool(i32),
    /// A quiet value on the right, or a quiet caption on the left.
    Hint(bool),
    /// The picture and the name of a program with the size of its letters.
    Program(super::paint::Mark, u8),
    /// A folder pinned in Files.
    Folder,
    /// The place where dragged files can be let go.
    Land,
    /// A keyboard layout with its short code.
    Layout {
        code: [char; 3],
        current: bool,
        /// Shown, but nothing would take it now.
        dead: bool,
    },
    /// A symbol in the accent colour.
    Sign,
    Link,
    Rule,
    Text,
    /// The same with more weight, for what is connected.
    Name,
    /// The same in small letters.
    Label,
    /// What happened, or why a list is empty.
    Notice,
    Muted,
    /// The name of a fact, its value is a `Label`.
    Fact,
    Value,
    Row {
        current: bool,
        mark: &'static str,
    },
    /// An icon, a name, its value and an arrow to another page of the panel.
    Entry(&'static str),
    /// The same below rows of devices, in one line with their signs and names.
    Below(&'static str),

    /// An entry in small letters.
    Brief(&'static str),
    /// A name, its value and an arrow to all values.
    Choice,
    /// An icon, a name and its value. A click opens no other page.
    Listed(&'static str),
    /// A device with a line below its name and its charge as the value.
    Device(&'static str),

    /// The ground under one row.
    Plate,
    /// A small button on a card. True while it cannot be pressed.
    Push(bool),
    /// Keys to press together, each on a cap of its own, on the right.
    Keys,
    /// How far a long list is scrolled.
    Thumb,
    Switch(bool),
    /// The ground under the values of one setting.
    Track,
    /// One of these values, as in the view switch of Files.
    Cell {
        on: bool,
        /// It cannot be chosen now.
        dead: bool,
        /// Its name says more than its label, so a hint shows it.
        more: bool,
    },
    /// A button without a ground, an icon and a name in its middle.
    /// A button with a frame, an icon and words.
    Plain(&'static str),
    Slider(u8),
    Meter(u8),
    /// A level that only shows itself.
    Bar(u8),
    /// The curve of the last minute in this colour.
    Curve(u32),
    /// A time that runs, in large digits, and whether it stands still now.
    Digits(bool),
    /// How much of a timer is left.
    Left(super::timers::Left),
    /// How much of the transfers is done.
    Progress(super::transfers::Progress),
    /// The same in words, on the right.
    Share,
    /// Where it goes from and to.
    Route,
    /// A picture of a desktop with its name below.
    Desktop {
        current: bool,
        /// A dragged window would land here.
        target: bool,
        add: bool,
        /// It can be closed, and whether the pointer is on the cross for it.
        cross: Option<bool>,
    },
    /// The picture of a program icon.
    Icon,
    /// The small picture of what plays.
    Cover,
    /// The place where a dragged item would land.
    Insert,
    /// The frame behind a text field.
    Field,
    /// The field for a search, the same as in Files, and whether it shows that
    /// the keyboard is in it. The detail is a text without a field of its own.
    Search(bool),
    /// The picture of a screenshot, which fills its place.
    Shot,
    /// The picture that somebody draws on.
    Sheet,
    /// A colour to draw with.
    Paint {
        color: u32,
        on: bool,
    },
    /// The line that somebody draws with is so thick.
    Stroke(i32),
    /// The card of a window: its icon, its title and a number above the place
    /// of its picture. The second is true for the chosen one.
    Window {
        mark: super::paint::Mark,
        current: bool,
        /// The pointer is on the cross, which only shows under the pointer.
        cross: bool,
    },
    /// A copied thing: its sign or its picture, its name, its kind below and a
    /// sign at the end. The second is true for the one that Enter takes, the
    /// third while the pointer is on the eye that shows all of it.
    Copied(&'static str, bool, bool),
    /// Words in many lines, scrolled up by so much.
    Prose(i32),
    /// A switch with an icon, a name and a state. A split tile is two buttons.
    Tile {
        mark: &'static str,
        on: bool,
        /// It cannot switch anything now.
        dead: bool,
        part: Part,
    },
    Day {
        current: bool,
        selected: bool,
        adjacent: bool,
        /// It has something to be reminded of.
        noted: bool,
    },
    /// A month or a year in the place of the days.
    Period {
        current: bool,
        selected: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Whole,
    /// One button with an arrow, which opens a menu.
    Menu,
    Main,
    More,
}

#[derive(Clone)]
pub struct Art(pub std::rc::Rc<surface::Surface>);
impl PartialEq for Art {
    fn eq(&self, other: &Self) -> bool {
        std::rc::Rc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(PartialEq)]
pub struct Item {
    pub(super) id: u16,
    name: String,
    pub(super) label: String,
    pub detail: String,
    /// The end of a row that has its detail below the name.
    pub value: String,
    pub art: Option<Art>,
    pub runs: controls::chart::Runs,
    pub(super) sheet: Option<super::marks::Page>,
    pub(super) rect: [i32; 4],
    style: Style,
}

/// Behind today, and around the chosen day.
const DISC: i32 = 32;

/// Every panel that a test opens is measured.
#[cfg(test)]
fn check_grounds(items: &[Item], size: (i32, i32)) {
    use crate::grounds::{Ground, Role};
    let mut all = Vec::new();
    let mut end = size.1;
    let mut shape = 0;
    for i in items {
        let mut area = i.rect;
        end = end.max(area[1] + area[3]);
        match i.style {
            Style::Glyph(side) | Style::Tool(side) => {
                let side = (side + 12) & !1;
                let [x, y, w, h] = area;
                area = [x + (w - side) / 2, y + (h - side) / 2, side, side];
            }
            // The first part comes right before the other.
            Style::Tile { part, .. } if part != Part::More => shape += 1,
            _ => {}
        }
        let role = match i.style {
            Style::Tile { .. } => Role::Button(shape),
            Style::Track => Role::Track,
            _ if i.id != 0 => Role::Button(0),
            _ => continue,
        };
        let name = format!("{} «{}»", i.id, i.name);
        if let Style::Day { .. } = i.style {
            let [x, y, w, h] = area;
            all.push(Ground {
                name: format!("the disc of {name}"),
                role: Role::Mark,
                area: [x + (w - DISC) / 2, y + (h - DISC) / 2, DISC, DISC],
            });
        }
        all.push(Ground { name, role, area });
    }
    all.push(Ground {
        name: "the panel".into(),
        role: Role::Page,
        area: [0, 0, size.0, end],
    });
    crate::grounds::check("a panel", &all);
}

impl Item {
    pub fn label(rect: [i32; 4], style: Style, label: impl Into<String>) -> Self {
        Self {
            id: 0,
            name: String::new(),
            rect,
            style,
            label: label.into(),
            detail: String::new(),
            value: String::new(),
            art: None,
            runs: Vec::new(),
            sheet: None,
        }
    }
    pub fn button(mut self, id: u16, name: impl Into<String>) -> Self {
        debug_assert!(id >= FIRST_ID);
        self.id = id;
        self.name = name.into();
        self
    }
    fn bounds(&self, dpi: u32, scroll: i32) -> RECT {
        let [x, y, w, h] = self.rect;
        RECT {
            left: pixels(x, dpi),
            top: pixels(y, dpi) - scroll,
            right: pixels(x + w, dpi),
            bottom: pixels(y + h, dpi) - scroll,
        }
    }
}

#[derive(Default)]
struct Frame {
    items: Vec<Item>,
    width: i32,
    height: i32,
    scroll: i32,
    /// Windows puts the glass below the pixels that let light through.
    glass: bool,
    /// The glass of new_win is a part of the ground of this window.
    own: Option<HWND>,
    /// The panel on the screen.
    at: (i32, i32),
    buffer: Option<surface::Surface>,
    keyboard: bool,
}

// The volume can come beside the card of a screenshot.
thread_local! {
    static FRAMES: RefCell<HashMap<isize, Frame>> = RefCell::default();
    static LAST: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
}

/// The panel that `open` makes takes the place of the `last` one, like another
/// page of it: it does not rise, and both change in one frame.
pub fn instead<T>(last: HWND, open: impl FnOnce() -> T) -> T {
    LAST.set(last);
    let done = open();
    LAST.take();
    done
}

fn framed<T>(panel: HWND, work: impl FnOnce(&mut Frame) -> T) -> T {
    FRAMES.with_borrow_mut(|all| work(all.entry(panel.0 as isize).or_default()))
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CLOSE => emit(Event::Dismiss(hwnd)),
            WM_ACTIVATE if w.0 as u16 == WA_INACTIVE as u16 => {
                emit(Event::Dismiss(hwnd));
                return DefWindowProcW(hwnd, msg, w, l);
            }
            WM_MOUSEWHEEL => emit(Event::Scroll(hwnd, (w.0 >> 16) as i16)),
            WM_CONTEXTMENU => {
                let id = GetDlgCtrlID(HWND(w.0 as *mut _)) as u16;
                if id >= FIRST_ID {
                    // (-1, -1) means the keyboard.
                    let point = (l.0 as i32 != -1).then_some(POINT {
                        x: l.0 as i16 as i32,
                        y: (l.0 >> 16) as i16 as i32,
                    });
                    emit(Event::Context(id, point));
                }
            }
            WM_CTLCOLOREDIT => return controls::colors(HDC(w.0 as *mut _), |t| t.field),
            WM_SETCURSOR if super::marks::aims(HWND(w.0 as *mut _)) => return LRESULT(1),
            WM_CHAR => emit(Event::Typed(w.0 as u16)),
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => return surface::whole::paint(hwnd),
            surface::glass::CHANGED => surface::whole::refresh(hwnd),
            WM_PRINTCLIENT => {
                if paint::draw(HDC(w.0 as *mut _), paint::Scope::Page(hwnd)) {
                    return surface::whole::COMPLETE;
                }
            }
            WM_DRAWITEM if l.0 != 0 => {
                let info = &*(l.0 as *const DRAWITEMSTRUCT);
                paint::draw(info.hDC, paint::Scope::Button(info));
                return LRESULT(1);
            }
            WM_COMMAND if l.0 != 0 && (w.0 >> 16) as u32 == BN_CLICKED => {
                emit(Event::Button(w.0 as u16))
            }
            WM_COMMAND if l.0 != 0 && (w.0 >> 16) as u32 == EN_CHANGE => {
                emit(Event::Change(w.0 as u16))
            }
            // The second press of a double click.
            WM_COMMAND
                if l.0 != 0
                    && w.0 as u16 >= tray::GRID
                    && (w.0 >> 16) as u32 == BN_DOUBLECLICKED =>
            {
                emit(Event::Button(w.0 as u16))
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
    }
    LRESULT(0)
}

fn location(win: &Window, from: u16, w: i32, h: i32) -> Result<RECT> {
    let mut bar = RECT::default();
    unsafe { GetWindowRect(win.handle, &mut bar)? }
    if from == MIDDLE {
        let area = win.bounds.get();
        let width = win.px(w).min(area.right - area.left);
        let height = win.px(h).min(area.bottom - area.top);
        let left = (area.left + area.right - width) / 2;
        let top = (area.top + area.bottom - height) / 2;
        return Ok(RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        });
    }
    let mut r = RECT::default();
    if matches!(from, CORNER | LOW) {
        // A hidden bar lies below the screen.
        bar.top = bar.top.min(win.bounds.get().bottom - win.px(48));
    }
    // Some panels belong to no button.
    if matches!(from, 0 | CORNER | LOW)
        || unsafe { GetWindowRect(win.child(from), &mut r) }.is_err()
        || r.right <= r.left
    {
        r = bar;
    }
    let pad = win.px(12);
    let bottom = bar.top - pad;
    let top = (bottom - win.px(h))
        .max(win.bounds.get().top + pad)
        .min(bottom - 1);
    let width = win.px(w).min((bar.right - bar.left - 2 * pad).max(1));
    // Quick settings stand in the corner, not over their button.
    let left = if matches!(from, NETWORK | CORNER) {
        bar.right - pad - width
    } else {
        (r.left + r.right - width) / 2
    };
    let left = left.min(bar.right - pad - width).max(bar.left + pad);
    Ok(RECT {
        left,
        top,
        right: left + width,
        bottom,
    })
}

pub struct Panel {
    pub hwnd: HWND,
    pub from: u16,
    children: HashMap<u16, HWND>,
    hover: u16,
    focus: u16,
    wheel: i32,
    max_scroll: i32,
    /// Shown during a drag of another program, which keeps the foreground.
    pub passive: bool,
    /// The panel gets no lower than this, the largest height so far. It stands
    /// on the bar, so a lower page would take its way back from the pointer.
    pub least: Option<i32>,
    /// The field that has the keyboard as soon as the panel opens.
    pub types: HWND,
    /// Windows draws live pictures over it, which are in no picture of it.
    pub live: bool,
    /// How far below its place it starts to appear. None is there at once.
    pub rises: Option<i32>,
    /// How far somebody has moved it from its place.
    pub shift: (i32, i32),
    /// The buttons that have only a sign or a part of their name.
    signs: Vec<u16>,
    /// Since when the pointer rests on a button that was not pressed.
    rest: Option<Instant>,
    /// A button that shows its hint without the pointer, or 0.
    told: u16,
    /// A part of a button with a name of its own, under the pointer now.
    part: Option<(String, [i32; 4])>,
    hint: Option<(String, RECT, hint::Hint)>,
}

impl Panel {
    pub fn new(win: &Window, from: u16, name: &str) -> Result<Self> {
        let class = w!("new_win.Flyout");
        let pos = location(win, from, 2, 2)?;
        unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None)?.into();
            let spec = WNDCLASSW {
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpfnWndProc: Some(proc),
                hInstance: instance,
                lpszClassName: class,
                ..Default::default()
            };
            if RegisterClassW(&spec) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(Error::from_thread());
            }
            let above = match from {
                MIDDLE | LOW | CORNER => WS_EX_TOPMOST,
                _ => WINDOW_EX_STYLE::default(),
            };
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | above,
                class,
                &HSTRING::from(name),
                WS_POPUP | WS_CLIPCHILDREN,
                pos.left,
                pos.top,
                2,
                2,
                Some(win.handle),
                None,
                Some(instance),
                None,
            )?;
            let (wanted, system) = win.glass();
            let glass = surface::backdrop(hwnd, system);
            surface::glass::follow(hwnd, Some(surface::glass::CHANGED));
            let frame = Frame {
                glass,
                own: (wanted && !glass).then_some(hwnd),
                ..Default::default()
            };
            framed(hwnd, |f| *f = frame);
            Ok(Self {
                hwnd,
                from,
                children: HashMap::new(),
                hover: 0,
                focus: 0,
                wheel: 0,
                max_scroll: 0,
                passive: false,
                least: None,
                types: HWND::default(),
                live: false,
                rises: match from {
                    _ if !LAST.get().is_invalid() => None,
                    // Windows waits for nothing after Alt + Tab.
                    MIDDLE => None,
                    LOW => Some(8),
                    _ => Some(16),
                },
                shift: (0, 0),
                signs: Vec::new(),
                rest: None,
                told: 0,
                part: None,
                hint: None,
            })
        }
    }

    /// The next update goes to this button and stands over it.
    pub fn follow(&mut self, from: u16, name: &str) -> Result<()> {
        self.from = from;
        framed(self.hwnd, |frame| frame.at = (0, 0));
        unsafe { SetWindowTextW(self.hwnd, &HSTRING::from(name)) }
    }

    pub fn update(
        &mut self,
        win: &Window,
        mut size: (i32, i32),
        items: Vec<Item>,
        focus: u16,
        keyboard: bool,
    ) -> Result<()> {
        if let Some(least) = &mut self.least {
            *least = size.1.max(*least);
            size.1 = *least;
        }
        #[cfg(test)]
        check_grounds(&items, size);
        let mut loc = location(win, self.from, size.0, size.1)?;
        let _ = unsafe { OffsetRect(&mut loc, self.shift.0, self.shift.1) };
        let (width, height) = (loc.right - loc.left, loc.bottom - loc.top);
        self.max_scroll = (win.px(size.1) - height).max(0);
        let sign = |c| ('\u{e000}'..='\u{f8ff}').contains(&c);
        let more = |style| matches!(style, Style::Cell { more: true, .. });
        let signs = items
            .iter()
            .filter(|item| item.id != 0 && (item.label.starts_with(sign) || more(item.style)));
        self.signs = signs.map(|item| item.id).collect();
        let (resize, layout, changed, names, parts) = framed(self.hwnd, |frame| {
            // The bar can get another height below an open panel.
            let changed = (frame.width, frame.height) != (width, height)
                || frame.at.1 + frame.height != loc.bottom;
            let layout = changed
                || frame.items.len() != items.len()
                || frame
                    .items
                    .iter()
                    .zip(&items)
                    .any(|(a, b)| a.rect != b.rect || a.id != b.id);
            let needs_redraw = layout || frame.items != items || frame.keyboard != keyboard;
            // Updating a level or a meter should not rename every native
            // control, move the entire list of sessions or draw all of it.
            let news = || items.iter().zip(&frame.items).filter(|(a, b)| a != b);
            let same = !layout && frame.keyboard == keyboard && self.focus == focus;
            let parts: Option<Vec<_>> = same.then(|| {
                let scroll = frame.scroll;
                let place = |(a, _): (&Item, _)| (a.id, a.bounds(win.dpi(), scroll));
                news().map(place).collect()
            });
            let names: Vec<_> = items
                .iter()
                .enumerate()
                .filter(|(index, item)| {
                    item.id != 0
                        && (layout
                            || frame
                                .items
                                .get(*index)
                                .is_none_or(|before| before.name != item.name))
                })
                .map(|(_, item)| (item.id, HSTRING::from(&item.name)))
                .collect();
            frame.width = width;
            frame.height = height;
            frame.at = (loc.left, loc.top);
            frame.items = items;
            frame.keyboard = keyboard;
            frame.scroll = frame.scroll.min(self.max_scroll);
            (changed, layout, needs_redraw, names, parts)
        });
        if !changed && self.focus == focus {
            return Ok(());
        }
        let shown = unsafe { IsWindowVisible(self.hwnd) }.as_bool();
        let middle = matches!(self.from, MIDDLE | LOW);
        // These come without the bar too.
        let free = middle || self.from == CORNER;
        surface::whole::hold(|| unsafe {
            if resize && !shown {
                SetWindowPos(
                    self.hwnd,
                    None,
                    loc.left,
                    loc.top,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )?;
                let d = win.px(32);
                surface::halo::popup(self.hwnd, (width, height), d);
            }
            if layout {
                self.children.retain(|id, hwnd| {
                    let keep = names.iter().any(|(name, _)| name == id);
                    if !keep {
                        let _ = DestroyWindow(*hwnd);
                    }
                    keep
                });
            }
            let scroll = (layout || focus != self.focus) && self.ensure_visible(win, focus);
            // A new control is made in its place. The others have to move.
            let moved = (layout || scroll) && !self.children.is_empty();
            for (id, name) in names {
                if let Some(&hwnd) = self.children.get(&id) {
                    SetWindowTextW(hwnd, &name)?;
                } else {
                    let r = framed(self.hwnd, |frame| {
                        let item = frame.items.iter().find(|item| item.id == id);
                        item.map_or_else(RECT::default, |item| item.bounds(win.dpi(), frame.scroll))
                    });
                    let child = CreateWindowExW(
                        WINDOW_EX_STYLE::default(),
                        w!("BUTTON"),
                        &name,
                        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        Some(self.hwnd),
                        Some(HMENU(id as usize as *mut _)),
                        None,
                        None,
                    )?;
                    self.children.insert(id, child);
                }
            }
            if moved {
                self.arrange(win)?;
            }
            if shown {
                self.focus(focus);
            }
            Ok::<_, Error>(())
        })?;
        unsafe {
            if shown {
                match parts {
                    _ if resize => {
                        // A panel stands on the bar, so all of it moves. Two
                        // pictures through each other would show it twice.
                        let shape = surface::halo::Shape::all((width, height), win.px(32));
                        surface::whole::resize(self.hwnd, loc, &[shape]);
                    }
                    None => surface::whole::refresh(self.hwnd),
                    Some(parts) => {
                        for (id, r) in parts {
                            let (hwnd, r) = match self.children.get(&id) {
                                Some(&child) => (child, None),
                                None => (self.hwnd, Some(&raw const r)),
                            };
                            let _ = InvalidateRect(Some(hwnd), r, false);
                        }
                        let now = RDW_ALLCHILDREN | RDW_UPDATENOW;
                        let _ = RedrawWindow(Some(self.hwnd), None, None, now);
                    }
                }
            } else if !cfg!(test) && (free || IsWindowVisible(win.handle).as_bool()) {
                if framed(self.hwnd, |frame| frame.own.is_some()) {
                    // The panel can grow later.
                    let top = win.bounds.get().top.min(loc.top);
                    surface::glass::arrive(self.hwnd, RECT { top, ..loc });
                }
                if let Some(from) = self.rises {
                    surface::halo::rise(self.hwnd, from);
                } else if self.from != MIDDLE {
                    surface::halo::goes_softly(self.hwnd);
                }
                if self.live {
                    surface::halo::live(self.hwnd);
                }
                let hwnd = self.hwnd;
                let show = || {
                    if self.passive {
                        let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                    } else {
                        let _ = ShowWindow(self.hwnd, SW_SHOW);
                        let _ = SetForegroundWindow(self.hwnd);
                    }
                    self.focus(focus);
                    // Later it would be drawn again in front of everybody.
                    if !self.types.is_invalid() {
                        let _ = SetFocus(Some(self.types));
                    }
                };
                match LAST.take() {
                    last if last.is_invalid() => surface::halo::reveal(hwnd, show),
                    last => surface::halo::reveal_instead(hwnd, last, show),
                }
            } else {
                self.focus(focus);
            }
        }
        Ok(())
    }

    fn arrange(&self, win: &Window) -> Result<()> {
        let dpi = win.dpi();
        let positions: Vec<_> = framed(self.hwnd, |frame| {
            frame
                .items
                .iter()
                .filter_map(|i| Some((*self.children.get(&i.id)?, i.bounds(dpi, frame.scroll))))
                .collect()
        });
        unsafe {
            for (child, r) in positions {
                SetWindowPos(
                    child,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOREDRAW | SWP_SHOWWINDOW,
                )?;
            }
            let all = RDW_ALLCHILDREN | RDW_INVALIDATE;
            let _ = RedrawWindow(Some(self.hwnd), None, None, all);
        }
        Ok(())
    }

    fn ensure_visible(&self, win: &Window, id: u16) -> bool {
        let dpi = win.dpi();
        framed(self.hwnd, |f| {
            let Some(item) = f.items.iter().find(|v| v.id == id) else {
                return false;
            };
            let r = item.bounds(dpi, f.scroll);
            let delta =
                (r.top - pixels(6, dpi)).min(0) + (r.bottom + pixels(6, dpi) - f.height).max(0);
            let before = f.scroll;
            f.scroll = (before + delta).clamp(0, self.max_scroll);
            f.scroll != before
        })
    }
    fn focus(&mut self, id: u16) {
        if let Some(&hwnd) = self.children.get(&id) {
            self.focus = id;
            if !cfg!(test) && unsafe { GetForegroundWindow() } == self.hwnd {
                unsafe {
                    let _ = SetFocus(Some(hwnd));
                }
            }
        }
    }
    pub fn tab(&mut self, win: &Window, order: &[u16], reverse: bool) {
        let Some(index) = order.iter().position(|id| *id == self.focus) else {
            return;
        };
        let delta = if reverse { order.len() - 1 } else { 1 };
        let id = order[(index + delta) % order.len()];
        framed(self.hwnd, |f| f.keyboard = true);
        if self.ensure_visible(win, id) {
            let _ = self.arrange(win);
        }
        self.focus(id)
    }
    pub fn keyboard(&self) -> bool {
        framed(self.hwnd, |f| f.keyboard)
    }
    /// Follows the pointer that holds its ground.
    pub fn carry(&mut self, to: (i32, i32)) {
        let (dx, dy) = (to.0 - self.shift.0, to.1 - self.shift.1);
        self.shift = to;
        self.hint = None;
        let at = framed(self.hwnd, |f| {
            f.at = (f.at.0 + dx, f.at.1 + dy);
            f.at
        });
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = unsafe { SetWindowPos(self.hwnd, None, at.0, at.1, 0, 0, flags) };
    }
    /// The glass below it is another one now.
    pub fn carried(&self) {
        surface::whole::refresh(self.hwnd);
    }
    pub fn child(&self, id: u16) -> Option<HWND> {
        self.children.get(&id).copied()
    }
    pub fn contains(&self, id: u16) -> bool {
        self.children.contains_key(&id)
    }
    pub fn captured(&self, id: u16) -> bool {
        self.children
            .get(&id)
            .is_some_and(|&hwnd| unsafe { GetCapture() } == hwnd)
    }
    /// Take the foreground back after a menu or a question.
    pub fn activate(&self) {
        if !cfg!(test) {
            unsafe {
                let _ = SetForegroundWindow(self.hwnd);
                if let Some(&child) = self.children.get(&self.focus) {
                    let _ = SetFocus(Some(child));
                }
            }
        }
    }
    /// Just under a control, for a menu opened from the keyboard.
    pub fn below(&self, id: u16) -> Option<POINT> {
        let mut r = RECT::default();
        unsafe { GetWindowRect(*self.children.get(&id)?, &mut r) }.ok()?;
        Some(POINT {
            x: r.left,
            y: r.bottom,
        })
    }
    /// A text field above the items, which starts at `ES_LEFT` or `ES_CENTER`.
    /// The owner can remove it with take_edit.
    /// The field of a `Style::Search`, whose words end so far before its end.
    pub fn field(
        &self,
        win: &Window,
        id: u16,
        [x, y, w, h]: [i32; 4],
        end: i32,
        cue: &str,
    ) -> Result<HWND> {
        let place = [x + 31, y + (h - 18) / 2, w - 31 - end, 18];
        let edit = self.edit(win, id, place, "", ES_LEFT)?;
        controls::edit(edit, id, false);
        controls::note(edit);
        let sides = LPARAM((win.px(7) * 65537) as isize);
        unsafe { SendMessageW(edit, EM_SETMARGINS, Some(WPARAM(3)), Some(sides)) };
        controls::cue(edit, cue);
        Ok(edit)
    }
    pub fn edit(
        &self,
        win: &Window,
        id: u16,
        rect: [i32; 4],
        text: &str,
        align: i32,
    ) -> Result<HWND> {
        let [x, y, w, h] = rect.map(|v| win.px(v));
        let style =
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE((align | ES_AUTOHSCROLL) as u32);
        unsafe {
            let edit = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("EDIT"),
                &HSTRING::from(text),
                style,
                x,
                y,
                w,
                h,
                Some(self.hwnd),
                Some(HMENU(id as usize as *mut _)),
                None,
                None,
            )?;
            controls::themed(|t, _, _| {
                SendMessageW(edit, WM_SETFONT, Some(WPARAM(t.small.0 as usize)), None);
            });
            SendMessageW(edit, EM_LIMITTEXT, Some(WPARAM(100)), None);
            surface::field::take_whole(edit);
            Ok(edit)
        }
    }
    pub fn focus_edit(&self, edit: HWND) {
        unsafe {
            SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            if !cfg!(test) {
                let _ = SetFocus(Some(edit));
            }
        }
    }
    pub fn take_edit(edit: HWND) -> String {
        let mut text = [0; 128];
        unsafe {
            let len = GetWindowTextW(edit, &mut text).max(0) as usize;
            let _ = DestroyWindow(edit);
            String::from_utf16_lossy(&text[..len])
        }
    }
    pub fn point() -> POINT {
        let position = unsafe { GetMessagePos() };
        POINT {
            x: position as i16 as i32,
            y: (position >> 16) as i16 as i32,
        }
    }
    pub fn hit(&self) -> Option<u16> {
        let hwnd = unsafe { WindowFromPoint(Self::point()) };
        self.children
            .iter()
            .find(|(_, h)| **h == hwnd)
            .map(|(&id, _)| id)
    }
    pub fn position(&self, id: u16) -> Option<(i32, i32)> {
        let mut r = RECT::default();
        unsafe { GetWindowRect(*self.children.get(&id)?, &mut r) }.ok()?;
        Some((Self::point().x - r.left, r.right - r.left))
    }
    pub fn hovered(&self) -> u16 {
        self.hover
    }
    /// A point of the screen in the measure of the items.
    pub fn local(&self, win: &Window, p: POINT) -> Option<(i32, i32)> {
        let mut r = RECT::default();
        unsafe { GetWindowRect(self.hwnd, &mut r) }.ok()?;
        let inside = (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y);
        let scroll = framed(self.hwnd, |f| f.scroll);
        let scale = |v: i32| v * 96 / win.dpi() as i32;
        inside.then(|| (scale(p.x - r.left), scale(p.y - r.top + scroll)))
    }
    pub fn focused(&self) -> u16 {
        self.focus
    }
    pub fn scroll(&mut self, win: &Window, delta: i16) {
        if self.max_scroll == 0 {
            return;
        }
        self.wheel += i32::from(delta);
        let step = self.wheel / 120;
        self.wheel %= 120;
        if step != 0 {
            framed(self.hwnd, |f| {
                f.scroll = (f.scroll - step * win.px(43)).clamp(0, self.max_scroll)
            });
            let _ = self.arrange(win);
        }
    }
    pub fn pointer(&mut self, id: u16, msg: u32) {
        if msg == WM_LBUTTONDOWN {
            framed(self.hwnd, |f| f.keyboard = false);
            if self.children.contains_key(&id) {
                self.focus = id;
            }
        }
        let id = if msg == windows::Win32::UI::Controls::WM_MOUSELEAVE {
            if self.hover != id {
                return;
            }
            0
        } else {
            id
        };
        if self.hover != id {
            for key in [self.hover, id] {
                if let Some(&hwnd) = self.children.get(&key) {
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
            }
            self.hover = id;
            self.rest = Some(Instant::now());
            self.told = 0;
            self.part = None;
            self.hint = None;
        }
        if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN) {
            self.rest = None;
            self.told = 0;
            self.hint = None;
        }
    }
    /// For a button that the keyboard went to, or that could not act.
    pub fn tell(&mut self, id: u16) {
        if self.told != id {
            self.told = id;
            self.hint = None;
        }
    }
    /// The pointer went to a part of a button that has a name of its own, or
    /// left it.
    pub fn part(&mut self, part: Option<(String, [i32; 4])>) {
        if self.part != part {
            self.rest = Some(Instant::now());
            self.part = part;
            self.hint = None;
        }
    }
    /// The button that needs its name now, and the name.
    pub fn unnamed(&self) -> Option<(HWND, String)> {
        let id = match self.told {
            0 => {
                self.rest.filter(|since| since.elapsed() >= REST)?;
                self.hover
            }
            told => told,
        };
        let button = self.child(id)?;
        if let Some((text, _)) = self.part.as_ref().filter(|_| self.told == 0) {
            return Some((button, text.clone()));
        }
        (self.signs.contains(&id)).then(|| (button, Window::content(button)))
    }
    pub fn renew_hint(&mut self, win: &Window) {
        let wanted = self.unnamed().filter(|(button, _)| {
            unsafe { IsWindowVisible(*button) }.as_bool()
                && (self.told != 0 || preview::over(*button))
        });
        let Some((button, text)) = wanted else {
            self.hint = None;
            return;
        };
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(button, &mut r) };
        if let Some((_, [x, y, w, h])) = self.part.as_ref().filter(|_| self.told == 0) {
            let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
            (r.left, r.top) = (r.left + win.px(*x), r.top + win.px(*y));
            (r.right, r.bottom) = (r.left + win.px(*w), r.top + win.px(*h));
        }
        let same = |(old, at, _): &_| *old == text && *at == r;
        if !self.hint.as_ref().is_some_and(same) {
            let hint = hint::Hint::over(win, r, &text).ok();
            self.hint = hint.map(|hint| (text, r, hint));
        }
    }
    /// The name that the button shows once the pointer rests on it.
    #[cfg(test)]
    pub fn rested(&mut self, id: u16) -> Option<String> {
        self.pointer(id, WM_MOUSEMOVE);
        assert_eq!(self.unnamed(), None);
        self.rest = self.rest.map(|since| since - REST);
        self.unnamed().map(|(_, text)| text)
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
        FRAMES.with_borrow_mut(|all| all.remove(&(self.hwnd.0 as isize)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::native::tasks::Surface;
    use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};

    thread_local! {static DRAWN: Cell<usize> = const { Cell::new(0) };}

    unsafe extern "system" fn count(
        hwnd: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        if msg == WM_PRINTCLIENT {
            DRAWN.set(DRAWN.get() + 1);
        }
        unsafe { DefSubclassProc(hwnd, msg, w, l) }
    }

    #[test]
    fn a_new_picture_of_the_desktop_draws_the_panel_as_a_whole() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let _bar = Bar::build(&mut win, None, Writers::new())?;
        let panel = Panel::new(&win, CLOCK, "Test")?;
        unsafe {
            SetWindowSubclass(panel.hwnd, Some(count), 1, 0).ok()?;
            SendMessageW(panel.hwnd, surface::glass::CHANGED, None, None);
        }
        assert_eq!(DRAWN.get(), 1);
        Ok(())
    }
}
