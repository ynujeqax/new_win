//! Context menus in the style of the application. The rows are native buttons
//! with the role of a menu item, so screen readers can follow the selection.
//! High contrast keeps the system menu.
use crate::{ink, message, surface, theme};
use new_win::start::menu::pixels;
use std::{cell::Cell, rc::Rc};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, LibraryLoader::GetModuleHandleW, Variant::VARIANT},
        UI::{Accessibility::*, Controls::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{Error, HSTRING, Result, w},
};

/// The widest menu, and the widest one because of the name of its object.
const WIDE: i32 = 480;
const HEAD_WIDE: i32 = 330;
/// From the side of a row to its icon, to its text and to its shortcut.
const ICON: i32 = 11;
const TEXT: i32 = 36;
const END: i32 = 12;

/// The measures of one kind of menu, in logical pixels.
pub struct Look {
    /// From the side of the menu to its rows.
    edge: i32,
    /// The same to the lines between them.
    rule: i32,
    /// Above the first row.
    pad: i32,
    /// Below the last one.
    foot: i32,
    /// The height of a row and the distance between two of them.
    face: i32,
    step: i32,
    /// Between two rows with a line in the middle.
    gap: i32,
    narrow: i32,
    /// A menu with more than this scrolls. Zero leaves it the whole display.
    most: i32,
    /// The diameter of the corners.
    corner: i32,
    /// Text of 12 pixels instead of 13.
    small: bool,
    /// The row in use has a ground of its own.
    lit: bool,
    tone: message::Tone,
    head: Top,
}

/// The name of the object that a menu is for.
struct Top {
    narrow: i32,
    /// The line below it and the first row.
    line: i32,
    rows: i32,
    /// The left top corner of the picture and its side.
    picture: [i32; 3],
    /// The left top corner of the name, and the top of the note.
    name: [i32; 2],
    note: i32,
}

const FILE_TOP: Top = Top {
    narrow: 273,
    line: 62,
    rows: 69,
    picture: [15, 17, 29],
    name: [56, 12],
    note: 34,
};
const APP_TOP: Top = Top {
    narrow: 295,
    line: 67,
    rows: 74,
    picture: [18, 21, 24],
    name: [55, 13],
    note: 34,
};
const PIN_TOP: Top = Top {
    narrow: 276,
    line: 49,
    rows: 54,
    picture: [15, 14, 24],
    name: [48, 15],
    note: 33,
};
const LIGHT: message::Tone = message::Tone {
    top: 0x2d2d2d,
    bottom: 0x1d1d1d,
    edge: theme::shade::WINDOW_EDGE,
};
const DARK: message::Tone = message::Tone {
    top: 0x272727,
    bottom: 0x1c1c1c,
    edge: theme::shade::WINDOW_EDGE,
};
/// Commands for a file or a folder.
pub const FILES: Look = Look {
    edge: 6,
    rule: 13,
    pad: 9,
    foot: 9,
    face: 31,
    step: 33,
    gap: 13,
    narrow: 217,
    most: 0,
    corner: 24,
    small: true,
    lit: false,
    tone: LIGHT,
    head: FILE_TOP,
};
/// Choices of a button above the list.
pub const CHOICE: Look = Look {
    edge: 7,
    rule: 14,
    pad: 11,
    foot: 11,
    face: 31,
    step: 34,
    gap: 17,
    narrow: 217,
    most: 0,
    corner: 22,
    small: false,
    lit: false,
    tone: DARK,
    head: FILE_TOP,
};
/// The folders of a folder, which may be hundreds.
pub const FOLDERS: Look = Look {
    // Twelve whole rows.
    most: 427,
    ..CHOICE
};
/// A title and coloured marks.
pub const LABELS: Look = Look {
    edge: 6,
    rule: 13,
    pad: 8,
    foot: 8,
    face: 32,
    step: 34,
    gap: 13,
    narrow: 236,
    most: 0,
    corner: 22,
    small: false,
    lit: false,
    tone: DARK,
    head: FILE_TOP,
};
/// Commands for a process.
pub const PROCESS: Look = Look {
    edge: 8,
    rule: 15,
    pad: 10,
    foot: 10,
    face: 32,
    step: 35,
    gap: 16,
    narrow: 217,
    most: 0,
    corner: 26,
    small: false,
    lit: false,
    tone: LIGHT,
    head: APP_TOP,
};
/// The levels of priority.
pub const PRIORITY: Look = Look {
    edge: 7,
    rule: 14,
    pad: 9,
    foot: 14,
    face: 32,
    step: 37,
    gap: 18,
    narrow: 266,
    most: 0,
    corner: 24,
    small: false,
    lit: true,
    tone: LIGHT,
    head: APP_TOP,
};
/// The taskbar.
pub const BAR: Look = Look {
    edge: 7,
    rule: 16,
    pad: 10,
    foot: 10,
    face: 32,
    step: 34,
    gap: 15,
    narrow: 268,
    most: 0,
    corner: 32,
    small: false,
    lit: false,
    tone: DARK,
    head: APP_TOP,
};
/// A shortcut in Start.
pub const START: Look = Look {
    edge: 6,
    rule: 12,
    pad: 9,
    foot: 9,
    face: 30,
    step: 32,
    gap: 10,
    narrow: 220,
    most: 0,
    corner: 26,
    small: false,
    lit: false,
    tone: DARK,
    head: PIN_TOP,
};
/// The least distance from the sides of the screen.
const MARGIN: i32 = 7;
/// How long the pointer rests before a submenu opens or closes.
const REST: u32 = 250;
const OPEN: usize = 1;
const LEAVE: usize = 2;

#[derive(Clone, Default)]
pub struct Row {
    pub id: usize,
    pub label: String,
    /// A shortcut or a short note at the right side.
    pub hint: String,
    /// What a screen reader says.
    pub name: String,
    pub mark: &'static str,
    pub dot: Option<u32>,
    /// Names the menu and cannot be chosen.
    pub title: bool,
    pub checked: bool,
    /// Something that is on or off, drawn as a switch in both states.
    pub switch: bool,
    /// A switch that leaves the menu open. The caller reads it afterwards.
    pub flip: Option<Rc<Cell<bool>>>,
    /// What a screen reader says after a change of that switch.
    pub flipped: String,
    /// The icon of a program instead of a mark.
    pub art: Option<Rc<surface::Surface>>,
    pub enabled: bool,
    pub danger: bool,
    /// Asks for some care.
    pub care: bool,
    pub separator: bool,
    /// The rows of a menu beside this row.
    pub sub: Vec<Row>,
    /// Makes this row the name of the object that the menu is for.
    pub head: Option<Head>,
}

#[derive(Clone)]
pub struct Head {
    /// Under the name.
    pub note: String,
    pub picture: Picture,
}

#[derive(Clone)]
pub enum Picture {
    /// With the mark of a known one on its front.
    Folder(&'static str),
    Glyph(&'static str, u32),
    /// The whole icon of a program.
    Icon(Rc<new_win::native::shell::Icon>),
    Image(Rc<surface::Surface>),
}

impl Row {
    /// A command. Its shortcut follows a tab in the label.
    pub fn command(id: usize, label: &str, mark: &'static str) -> Self {
        let (label, hint) = label.split_once('\t').unwrap_or((label, ""));
        Self {
            id,
            name: format!("{label} {hint}").trim_end().into(),
            label: label.into(),
            hint: hint.into(),
            mark,
            enabled: true,
            ..Default::default()
        }
    }

    pub fn line() -> Self {
        Self {
            separator: true,
            ..Default::default()
        }
    }

    pub fn marked(&self) -> bool {
        !self.mark.is_empty() || self.dot.is_some() || self.art.is_some()
    }
    fn on(&self) -> bool {
        self.flip.as_ref().map_or(self.checked, |flip| flip.get())
    }
    fn switches(&self) -> bool {
        self.switch || self.flip.is_some()
    }
}

#[derive(Clone, Copy)]
pub enum Place {
    /// Centred above a taskbar button. The bottom edge is given.
    Above(POINT),
    /// Under a button, or over it when there is no space.
    Below(RECT),
    /// Over a button up to its right end, or under it when there is no space.
    Over(RECT),
    At(POINT),
    /// Beside a row of another menu.
    Side(RECT),
}

/// How a menu was closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// Only the submenu goes away, with the keyboard.
    Back,
    /// The pointer went to another row of the menu before.
    Away,
    /// Another row of the menu before was pressed.
    Press(usize),
    Dismissed,
    /// The id of the row.
    Chosen(usize),
}

/// The menu that a submenu belongs to and the row that opened it.
#[derive(Clone, Copy)]
struct Parent<'a> {
    state: &'a State<'a>,
    menu: HWND,
    row: usize,
}

struct Owned(HWND);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

struct State<'a> {
    look: &'a Look,
    parent: Option<Parent<'a>>,
    theme: theme::Theme,
    dpi: u32,
    height: i32,
    content: i32,
    /// Rows with their distance from the top of the menu.
    rows: Vec<(Row, i32)>,
    children: Vec<(usize, HWND)>,
    marks: bool,
    offset: Cell<i32>,
    current: Cell<Option<usize>>,
    cursor: Cell<(i32, i32)>,
    end: Cell<Option<End>>,
    /// A submenu to open, and whether the keyboard asked for it.
    wanted: Cell<Option<(usize, bool)>>,
    nested: Cell<bool>,
    leaving: Cell<bool>,
}

/// Separators only between two rows, and never two in a row.
fn tidy(rows: Vec<Row>) -> Vec<Row> {
    let mut result: Vec<Row> = Vec::with_capacity(rows.len());
    for row in rows {
        if !row.separator || result.last().is_some_and(|last| !last.separator) {
            result.push(row);
        }
    }
    if result.last().is_some_and(|last| last.separator) {
        result.pop();
    }
    result
}

/// The top left corner of a menu inside the working area. A menu below a button
/// also keeps inside `edge`, the right side of the window.
fn position(place: Place, (w, h): (i32, i32), work: RECT, edge: i32, gap: i32) -> (i32, i32) {
    let (x, y) = match place {
        Place::Above(p) => (p.x - w / 2, p.y - h),
        Place::Below(r) => {
            let below = r.bottom + gap;
            let above = r.top - gap - h;
            let fits = below + h <= work.bottom || above < work.top;
            let left = if r.left + w <= edge {
                r.left
            } else {
                r.right - w
            };
            (left, if fits { below } else { above })
        }
        Place::Over(r) => {
            let above = r.top - gap - h;
            let fits = above >= work.top;
            (r.right - w, if fits { above } else { r.bottom + gap })
        }
        Place::At(p) => (
            if p.x + w <= work.right { p.x } else { p.x - w },
            if p.y + h <= work.bottom { p.y } else { p.y - h },
        ),
        Place::Side(r) => {
            let right = r.right - gap;
            let fits = right + w <= work.right;
            (if fits { right } else { r.left + gap - w }, r.top)
        }
    };
    (
        x.min(work.right - w).max(work.left),
        y.min(work.bottom - h).max(work.top),
    )
}

/// The next row that can be chosen, going around the ends.
fn step(rows: &[usize], current: Option<usize>, back: bool) -> Option<usize> {
    let at = current.and_then(|n| rows.iter().position(|&r| r == n));
    let last = rows.len().checked_sub(1)?;
    let next = match (at, back) {
        (None, false) => 0,
        (None, true) | (Some(0), true) => last,
        (Some(n), true) => n - 1,
        (Some(n), false) if n == last => 0,
        (Some(n), false) => n + 1,
    };
    Some(rows[next])
}

/// Wait for a choice. Zero means that the menu was closed without one.
pub fn show(owner: HWND, rows: Vec<Row>, place: Place, look: &Look) -> Result<usize> {
    let rows = tidy(rows);
    if rows.is_empty() {
        return Ok(0);
    }
    if !theme::Theme::high_contrast()
        && let Ok(end) = styled(owner, "", rows.clone(), place, look, None, false)
    {
        return Ok(match end {
            End::Chosen(id) => id,
            _ => 0,
        });
    }
    let id = system(owner, &rows, place)?;
    let flip = rows
        .iter()
        .find(|r| r.id == id)
        .and_then(|r| r.flip.as_ref());
    if let Some(flip) = flip.filter(|_| id != 0) {
        flip.set(!flip.get());
        return Ok(0);
    }
    Ok(id)
}

/// The same rows for the menu of Windows.
unsafe fn fill(menu: HMENU, rows: &[Row]) -> Result<()> {
    for row in rows {
        let mut flags = if row.separator {
            MF_SEPARATOR
        } else {
            MF_STRING
        };
        if row.on() {
            flags |= MF_CHECKED;
        }
        if !row.enabled {
            flags |= MF_GRAYED;
        }
        let text = format!("{}\t{}", row.label, row.hint).replace('&', "&&");
        let text = HSTRING::from(text.trim_end());
        unsafe {
            if row.sub.is_empty() {
                AppendMenuW(menu, flags, row.id, &text)?;
                continue;
            }
            // It belongs to the menu from the moment it is added.
            let sub = CreatePopupMenu()?;
            let added = fill(sub, &tidy(row.sub.clone()))
                .and_then(|()| AppendMenuW(menu, flags | MF_POPUP, sub.0 as usize, &text));
            if added.is_err() {
                let _ = DestroyMenu(sub);
                return added;
            }
        }
    }
    Ok(())
}

fn system(owner: HWND, rows: &[Row], place: Place) -> Result<usize> {
    unsafe {
        let menu = CreatePopupMenu()?;
        let result = (|| {
            fill(menu, rows)?;
            let (align, at, exclude) = match place {
                Place::Above(p) => (TPM_BOTTOMALIGN | TPM_CENTERALIGN, p, None),
                Place::At(p) => (TPM_TOPALIGN | TPM_LEFTALIGN, p, None),
                Place::Over(r) => {
                    let p = POINT {
                        x: r.right,
                        y: r.top,
                    };
                    (TPM_BOTTOMALIGN | TPM_RIGHTALIGN | TPM_VERTICAL, p, Some(r))
                }
                Place::Below(r) | Place::Side(r) => {
                    let p = POINT {
                        x: r.left,
                        y: r.bottom,
                    };
                    (TPM_TOPALIGN | TPM_LEFTALIGN | TPM_VERTICAL, p, Some(r))
                }
            };
            let params = exclude.map(|rect| TPMPARAMS {
                cbSize: size_of::<TPMPARAMS>() as u32,
                rcExclude: rect,
            });
            let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | align;
            let params = params.as_ref().map(std::ptr::from_ref);
            // A press elsewhere closes the menu only when its owner is in
            // front, and the taskbar takes no activation from a press.
            let before = GetForegroundWindow();
            if before != owner {
                let _ = SetForegroundWindow(owner);
            }
            let chosen = TrackPopupMenuEx(menu, flags.0, at.x, at.y, owner, params);
            if before != owner && !before.is_invalid() && GetForegroundWindow() == owner {
                let _ = SetForegroundWindow(before);
            }
            Ok(chosen.0 as usize)
        })();
        let _ = DestroyMenu(menu);
        result
    }
}

/// Screen readers say `name`. With `first` the first row is selected at once.
fn styled(
    owner: HWND,
    name: &str,
    rows: Vec<Row>,
    place: Place,
    look: &Look,
    parent: Option<Parent>,
    first: bool,
) -> Result<End> {
    unsafe {
        let point = match place {
            Place::Above(p) | Place::At(p) => p,
            Place::Below(r) | Place::Over(r) | Place::Side(r) => POINT {
                x: r.left,
                y: r.top,
            },
        };
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(
            MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        )
        .ok()?;
        let dpi = theme::dpi(owner);
        let px = |v| pixels(v, dpi);
        let mut work = new_win::native::tasks::above_bars(monitor.rcWork);
        work.left += px(MARGIN);
        work.right -= px(MARGIN);
        work.top += px(MARGIN);
        work.bottom -= px(MARGIN);

        let theme = theme::Theme::new(dpi);
        let name = match rows.iter().find(|r| r.head.is_some()) {
            Some(row) => HSTRING::from(&row.label),
            None => HSTRING::from(name),
        };
        let marks = rows
            .iter()
            .any(|r| r.checked && !r.switches() || r.marked());
        let mut width = px(look.narrow);
        let (between, mut next) = (px(look.step - look.face), px(look.pad));
        let mut headed = false;
        let mut placed = Vec::with_capacity(rows.len());
        for row in rows {
            let long = |font, text: &str| -> Result<i32> {
                if text.is_empty() {
                    return Ok(0);
                }
                let size = ink::measure(font, text).ok_or_else(|| Error::from(E_FAIL))?;
                Ok(size.0)
            };
            if let Some(head) = &row.head {
                let top = &look.head;
                let (name, note) = look.head_fonts(&theme);
                let text = long(name, &row.label)?.max(long(note, &head.note)?);
                let wide = px(top.name[0]) + text + px(18);
                width = width.max(wide.min(px(HEAD_WIDE))).max(px(top.narrow));
                placed.push((row, 0));
                next = px(top.rows);
                headed = true;
                continue;
            }
            if row.separator {
                if std::mem::take(&mut headed) {
                    placed.push((row, px(look.head.line)));
                } else {
                    placed.push((row, next - between + px(look.gap / 2)));
                    next += px(look.gap) - between;
                }
                continue;
            }
            let hint = long(theme.note, &row.hint)?;
            let space = if hint > 0 { hint + px(24) } else { 0 };
            let tail = if row.switches() {
                px(32 + 12)
            } else if row.checked && row.marked() || !row.sub.is_empty() {
                px(26)
            } else {
                0
            };
            // The text of a chosen row is wider.
            let text = long(look.fonts(&theme)[1], &row.label)?;
            let left = px(look.edge + if marks { TEXT } else { ICON });
            width = width.max(left + text + space + tail + px(END + look.edge));
            placed.push((row, next));
            next += px(look.step);
        }
        let content = next - between + px(look.foot);
        let width = width.min(px(WIDE)).min(work.right - work.left);
        let room = match place {
            Place::Above(p) => p.y - work.top,
            _ => work.bottom - work.top,
        };
        let most = if look.most > 0 { px(look.most) } else { room };
        let height = content.min(room).min(most).max(px(look.step));
        let place = match place {
            // The first row stands beside the row that opened the menu.
            Place::Side(r) => Place::Side(RECT {
                top: r.top - px(look.pad),
                ..r
            }),
            other => other,
        };
        let mut window = RECT::default();
        let _ = GetWindowRect(owner, &mut window);
        let (x, y) = position(place, (width, height), work, window.right, px(4));
        let from = match place {
            Place::Above(_) => 8,
            Place::Side(_) => 0,
            _ => -8,
        };

        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = w!("new_win.Menu");
        let spec = WNDCLASSW {
            hInstance: instance,
            lpszClassName: class,
            lpfnWndProc: Some(procedure),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        if RegisterClassW(&spec) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(Error::from_thread());
        }
        let above = WINDOW_EX_STYLE(GetWindowLongPtrW(owner, GWL_EXSTYLE) as u32) & WS_EX_TOPMOST;
        let window = Owned(CreateWindowExW(
            WS_EX_TOOLWINDOW | above,
            class,
            &name,
            WS_POPUP | WS_CLIPCHILDREN,
            x,
            y,
            width,
            height,
            Some(owner),
            None,
            Some(instance),
            None,
        )?);
        let hwnd = window.0;
        let mut children = Vec::new();
        for (n, (row, top)) in placed.iter().enumerate() {
            if row.separator || !row.enabled {
                continue;
            }
            let child = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("BUTTON"),
                &HSTRING::from(&row.name),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_OWNERDRAW as u32),
                px(look.edge),
                *top,
                width - 2 * px(look.edge),
                px(look.face),
                Some(hwnd),
                Some(HMENU((n + 1) as *mut _)),
                Some(instance),
                None,
            )?;
            children.push((n, child));
        }
        let roles = Roles::new(hwnd, &children);
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let state = State {
            look,
            parent,
            theme,
            dpi,
            height,
            content,
            rows: placed,
            children,
            marks,
            offset: Cell::new(0),
            current: Cell::new(None),
            cursor: Cell::new((cursor.x, cursor.y)),
            end: Cell::new(None),
            wanted: Cell::new(None),
            nested: Cell::new(false),
            leaving: Cell::new(false),
        };
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &raw const state as isize);
        // The row that is true now stands in the middle of a long menu.
        let now = |(row, _): &&(Row, i32)| row.checked && !row.switches();
        if let Some((_, top)) = state.rows.iter().find(now) {
            let above = (height - px(look.pad)) / px(look.step) / 2;
            state.scroll(hwnd, top - px(look.pad) - above * px(look.step));
        }
        let halo = (surface::halo::Depth::Window, look.tone.rim());
        surface::halo::edged(hwnd, (width, height), px(look.corner), halo);

        let before = GetForegroundWindow();
        let focused = GetFocus();
        // It comes from what it belongs to.
        surface::halo::rise(hwnd, from);
        surface::halo::reveal(hwnd, || {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            let mut before = parent;
            while let Some(menu) = before {
                surface::halo::lift(menu.menu);
                before = menu.state.parent;
            }
            let _ = SetFocus(Some(hwnd));
            if first {
                state.go(hwnd, state.children.first().map(|c| c.0));
            }
        });
        state.wait(hwnd);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        // The taskbar takes no activation, so the menu returns it to the
        // program that had it. Other windows are activated by Windows itself.
        if GetForegroundWindow() == hwnd && before != owner && !before.is_invalid() {
            let _ = SetForegroundWindow(before);
        }
        drop(roles);
        drop(window);
        if !focused.is_invalid() && GetForegroundWindow() == owner {
            let _ = SetFocus(Some(focused));
        }
        Ok(state.end.get().unwrap_or(End::Dismissed))
    }
}

/// Without this a screen reader would call every row a button.
struct Roles(Option<IAccPropServices>, Vec<HWND>);
impl Roles {
    unsafe fn new(menu: HWND, children: &[(usize, HWND)]) -> Self {
        unsafe {
            let service: Option<IAccPropServices> =
                CoCreateInstance(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER).ok();
            let mut windows = vec![menu];
            windows.extend(children.iter().map(|c| c.1));
            if let Some(service) = &service {
                for (n, &hwnd) in windows.iter().enumerate() {
                    let role = if n == 0 {
                        ROLE_SYSTEM_MENUPOPUP
                    } else {
                        ROLE_SYSTEM_MENUITEM
                    };
                    let role = VARIANT::from(role as i32);
                    let object = OBJID_CLIENT.0 as u32;
                    let _ = service.SetHwndProp(hwnd, object, 0, PROPID_ACC_ROLE, &role);
                }
            }
            Self(service, windows)
        }
    }
}
impl Drop for Roles {
    fn drop(&mut self) {
        if let Some(service) = &self.0 {
            for &hwnd in &self.1 {
                unsafe {
                    let object = OBJID_CLIENT.0 as u32;
                    let _ = service.ClearHwndProps(hwnd, object, 0, &[PROPID_ACC_ROLE]);
                }
            }
        }
    }
}

impl Look {
    /// The text of a row and of the chosen one.
    fn fonts(&self, t: &theme::Theme) -> [HFONT; 2] {
        if self.small {
            [t.note, t.small]
        } else {
            [t.body, t.strong]
        }
    }

    /// The name of the object and the note below it.
    fn head_fonts(&self, t: &theme::Theme) -> (HFONT, HFONT) {
        if self.head.narrow == FILE_TOP.narrow {
            (t.value, t.hint)
        } else {
            (t.bold, t.note)
        }
    }
}

impl State<'_> {
    fn px(&self, v: i32) -> i32 {
        pixels(v, self.dpi)
    }

    fn close(&self, end: End) {
        if self.end.get().is_none() {
            self.end.set(Some(end));
        }
    }

    fn choose(&self, n: usize, keyboard: bool) {
        let row = &self.rows[n].0;
        if let Some(flip) = &row.flip {
            flip.set(!flip.get());
            let same = flip.get() == row.checked;
            let name = if same { &row.name } else { &row.flipped };
            if let Some((_, child)) = self.children.iter().find(|c| c.0 == n) {
                unsafe {
                    let _ = SetWindowTextW(*child, &HSTRING::from(name));
                    let _ = InvalidateRect(Some(*child), None, false);
                }
            }
        } else if row.sub.is_empty() {
            self.close(End::Chosen(row.id));
        } else {
            self.wanted.set(Some((n, keyboard)));
        }
    }

    /// Shows the menu of a row and waits for it.
    fn open(&self, hwnd: HWND, n: usize, keyboard: bool) {
        let row = &self.rows[n].0;
        let Some(&(_, child)) = self.children.iter().find(|c| c.0 == n) else {
            return;
        };
        let (mut menu, mut line) = (RECT::default(), RECT::default());
        unsafe {
            let _ = KillTimer(Some(hwnd), OPEN);
            let _ = GetWindowRect(hwnd, &mut menu);
            let _ = GetWindowRect(child, &mut line);
        }
        let place = Place::Side(RECT {
            top: line.top,
            bottom: line.bottom,
            ..menu
        });
        let parent = Parent {
            state: self,
            menu: hwnd,
            row: n,
        };
        self.nested.set(true);
        let rows = tidy(row.sub.clone());
        let end = styled(
            hwnd,
            &row.label,
            rows,
            place,
            self.look,
            Some(parent),
            keyboard,
        );
        self.nested.set(false);
        match end {
            Ok(End::Back) | Err(_) => {}
            Ok(End::Away) => {
                let mut at = POINT::default();
                let over = unsafe {
                    let _ = GetCursorPos(&mut at);
                    self.row(WindowFromPoint(at))
                };
                self.cursor.set((at.x, at.y));
                self.point(hwnd, over);
            }
            Ok(End::Press(n)) => {
                self.select(hwnd, Some(n));
                self.choose(n, false);
            }
            Ok(end) => self.close(end),
        }
    }

    /// A message for the menu that this one belongs to. True if it goes no further.
    fn outside(&self, hwnd: HWND, parent: Parent, msg: &MSG) -> bool {
        let other = parent.state.row(msg.hwnd).filter(|&n| n != parent.row);
        match msg.message {
            WM_MOUSEMOVE => {
                // The way to the submenu may lead over other rows.
                if self.leaving.replace(other.is_some()) != other.is_some() {
                    unsafe {
                        if other.is_some() {
                            SetTimer(Some(hwnd), LEAVE, REST, None);
                        } else {
                            let _ = KillTimer(Some(hwnd), LEAVE);
                        }
                    }
                }
                false
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                if let Some(n) = other {
                    self.close(End::Press(n));
                }
                true
            }
            WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONUP | WM_RBUTTONDBLCLK | WM_MOUSEWHEEL => {
                true
            }
            _ => false,
        }
    }

    fn timer(&self, hwnd: HWND, id: usize) {
        unsafe {
            let _ = KillTimer(Some(hwnd), id);
            if id == OPEN {
                if let Some(n) = self.current.get().filter(|&n| self.has_sub(n)) {
                    self.wanted.set(Some((n, false)));
                }
            } else if let Some(parent) = self.parent {
                self.leaving.set(false);
                let mut at = POINT::default();
                let _ = GetCursorPos(&mut at);
                let over = parent.state.row(WindowFromPoint(at));
                if over.is_some_and(|n| n != parent.row) {
                    self.close(End::Away);
                }
            }
        }
    }

    unsafe fn wait(&self, hwnd: HWND) {
        let mut msg = MSG::default();
        while self.end.get().is_none() {
            if let Some((n, keyboard)) = self.wanted.take() {
                self.open(hwnd, n, keyboard);
                continue;
            }
            unsafe {
                if !PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE).as_bool() {
                    let _ = WaitMessage();
                    continue;
                }
                // A right click may open another menu. It stays in the queue
                // for its window, where nothing is in the way by then.
                if matches!(msg.message, WM_RBUTTONDOWN | WM_NCRBUTTONDOWN)
                    && self.elsewhere(hwnd, msg.hwnd)
                {
                    self.close(End::Dismissed);
                    break;
                }
                match GetMessageW(&mut msg, None, 0, 0).0 {
                    0 => {
                        PostQuitMessage(msg.wParam.0 as i32);
                        break;
                    }
                    -1 => break,
                    _ => {}
                }
                let ours = msg.hwnd == hwnd || IsChild(hwnd, msg.hwnd).as_bool();
                let parent = self
                    .parent
                    .filter(|p| msg.hwnd == p.menu || IsChild(p.menu, msg.hwnd).as_bool());
                if let Some(parent) = parent {
                    if self.outside(hwnd, parent, &msg) {
                        continue;
                    }
                } else if !ours {
                    match msg.message {
                        // A click outside only closes the menu.
                        WM_LBUTTONDOWN | WM_NCLBUTTONDOWN => {
                            self.close(End::Dismissed);
                            break;
                        }
                        WM_MBUTTONDOWN => self.close(End::Dismissed),
                        _ => {}
                    }
                } else {
                    match msg.message {
                        WM_KEYDOWN | WM_SYSKEYDOWN if self.key(hwnd, &msg) => continue,
                        WM_SYSKEYUP | WM_SYSCHAR => continue,
                        WM_CHAR => {
                            self.letter(hwnd, msg.wParam.0 as u32);
                            continue;
                        }
                        WM_MOUSEMOVE => self.hover(hwnd, &msg),
                        WM_TIMER if matches!(msg.wParam.0, OPEN | LEAVE) => {
                            self.timer(hwnd, msg.wParam.0);
                            continue;
                        }
                        WM_RBUTTONUP => {
                            if let Some(n) = self.row(msg.hwnd) {
                                self.choose(n, false);
                            }
                            continue;
                        }
                        _ => {}
                    }
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    /// The window is neither this menu nor the one that it belongs to.
    fn elsewhere(&self, hwnd: HWND, other: HWND) -> bool {
        let within = |menu| other == menu || unsafe { IsChild(menu, other) }.as_bool();
        !within(hwnd) && !self.parent.is_some_and(|p| within(p.menu))
    }

    fn row(&self, hwnd: HWND) -> Option<usize> {
        self.children.iter().find(|c| c.1 == hwnd).map(|c| c.0)
    }

    fn hover(&self, hwnd: HWND, msg: &MSG) {
        // Windows repeats the message when a row moves under a still pointer.
        let at = (msg.pt.x, msg.pt.y);
        if self.cursor.replace(at) != at {
            if self.leaving.take() {
                let _ = unsafe { KillTimer(Some(hwnd), LEAVE) };
            }
            self.point(hwnd, self.row(msg.hwnd));
        }
    }

    fn has_sub(&self, n: usize) -> bool {
        !self.rows[n].0.sub.is_empty()
    }

    /// The pointer came to a row. Its submenu opens after a short rest.
    fn point(&self, hwnd: HWND, next: Option<usize>) {
        if self.current.get() == next {
            return;
        }
        self.select(hwnd, next);
        unsafe {
            if next.is_some_and(|n| self.has_sub(n)) {
                SetTimer(Some(hwnd), OPEN, REST, None);
            } else {
                let _ = KillTimer(Some(hwnd), OPEN);
            }
        }
    }

    fn select(&self, hwnd: HWND, next: Option<usize>) {
        let last = self.current.replace(next);
        if last == next {
            return;
        }
        unsafe {
            for &(n, child) in &self.children {
                if Some(n) == last || Some(n) == next {
                    let _ = InvalidateRect(Some(child), None, false);
                }
                if Some(n) == next {
                    let _ = SetFocus(Some(child));
                }
            }
            if next.is_none() {
                let _ = SetFocus(Some(hwnd));
            }
        }
    }

    /// Move the selection with the keyboard and keep it in view.
    fn go(&self, hwnd: HWND, next: Option<usize>) {
        let Some(n) = next else { return };
        self.select(hwnd, Some(n));
        let (top, pad) = (self.rows[n].1, self.px(self.look.pad));
        let bottom = top + self.px(self.look.face) + pad;
        let offset = self.offset.get();
        self.scroll(hwnd, offset.min(top - pad).max(bottom - self.height));
    }

    fn scroll(&self, hwnd: HWND, offset: i32) {
        let next = offset.clamp(0, (self.content - self.height).max(0));
        if self.offset.replace(next) == next {
            return;
        }
        unsafe {
            for &(n, child) in &self.children {
                let (left, top) = (self.px(self.look.edge), self.rows[n].1 - next);
                let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW;
                let _ = SetWindowPos(child, None, left, top, 0, 0, flags);
            }
            let flags = RDW_INVALIDATE | RDW_ALLCHILDREN;
            let _ = RedrawWindow(Some(hwnd), None, None, flags);
        }
    }

    fn key(&self, hwnd: HWND, msg: &MSG) -> bool {
        let rows: Vec<usize> = self.children.iter().map(|c| c.0).collect();
        let repeated = msg.lParam.0 & (1 << 30) != 0;
        let now = self.current.get();
        match VIRTUAL_KEY(msg.wParam.0 as u16) {
            // The key that opened the menu may still be held down.
            VK_MENU if repeated => {}
            VK_ESCAPE | VK_LEFT if self.parent.is_some() => self.close(End::Back),
            VK_ESCAPE | VK_MENU | VK_F10 => self.close(End::Dismissed),
            VK_RETURN | VK_SPACE => {
                if let Some(n) = now.filter(|_| !repeated) {
                    self.choose(n, true);
                }
            }
            VK_RIGHT if now.is_some_and(|n| self.has_sub(n)) => {
                self.choose(now.unwrap_or_default(), true);
            }
            VK_DOWN => self.go(hwnd, step(&rows, now, false)),
            VK_UP => self.go(hwnd, step(&rows, now, true)),
            VK_HOME | VK_PRIOR => self.go(hwnd, rows.first().copied()),
            VK_END | VK_NEXT => self.go(hwnd, rows.last().copied()),
            VK_TAB | VK_LEFT | VK_RIGHT => {}
            _ => return false,
        }
        true
    }

    /// Go to the next row that starts with the typed letter.
    fn letter(&self, hwnd: HWND, code: u32) {
        let Some(key) = char::from_u32(code).filter(|c| c.is_alphanumeric()) else {
            return;
        };
        let same = |n: &usize| {
            let first = self.rows[*n].0.label.chars().next();
            first.is_some_and(|c| c.to_lowercase().eq(key.to_lowercase()))
        };
        let rows: Vec<usize> = self.children.iter().map(|c| c.0).filter(same).collect();
        let now = self.current.get();
        let after = rows.iter().find(|&&n| Some(n) > now).or(rows.first());
        self.go(hwnd, after.copied());
    }

    fn line(&self, dc: HDC, row: &Row, area: RECT, current: bool) {
        let t = &self.theme;
        let px = |v| self.px(v);
        if current || row.checked && self.look.lit {
            let fill = if row.danger {
                0xff657526
            } else if row.checked && self.look.lit {
                theme::accented_part(theme::shade::PLACE)
            } else {
                0xffffff1a
            };
            ink::rounded(dc, area, px(theme::corner::ROW), theme::rgba(fill));
        }
        let [plain, chosen] = self.look.fonts(t);
        let font = if row.title {
            t.value
        } else if current {
            chosen
        } else {
            plain
        };
        let ink = if !row.enabled && !row.title {
            theme::rgb(0x898989)
        } else if row.danger {
            theme::rgb(0xff96a0)
        } else if row.care {
            theme::rgb(0xffca89)
        } else if row.title || current {
            t.text
        } else {
            t.soft
        };
        let mark = if (current || row.checked && !row.switches()) && !row.danger && !row.care {
            t.accent
        } else {
            ink
        };
        let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        // The icon of a square box stands exactly in its middle.
        let icon = |left: i32, side: i32, mark: &str, color| {
            let r = RECT {
                left,
                right: left + px(side),
                ..area
            };
            ink::mark(dc, r, mark, (t.symbol, px(side)), color, DT_CENTER);
        };
        let mut right = area.right - px(END);
        if !row.sub.is_empty() {
            // It ends where the keys of the other rows do.
            icon(area.right - px(7 + 14), 14, "\u{e76c}", t.faint);
            right = area.right - px(7 + 14 + 12);
        }
        if let Some(color) = row.dot {
            let r = RECT {
                left: area.left + px(ICON),
                right: area.left + px(ICON + 16),
                ..area
            };
            ink::dot(dc, r, 7.0 * self.dpi as f32 / 96.0, theme::rgb(color));
        }
        if let Some(art) = &row.art {
            let (left, top) = (area.left + px(ICON), (area.top + area.bottom - px(16)) / 2);
            art.icon(
                dc,
                RECT {
                    left,
                    top,
                    right: left + px(16),
                    bottom: top + px(16),
                },
            );
        } else if !row.mark.is_empty() {
            icon(area.left + px(ICON), 16, row.mark, mark);
        }
        if row.switches() {
            let top = (area.top + area.bottom - px(18)) / 2;
            let track = RECT {
                left: right - px(32),
                right,
                top,
                bottom: top + px(18),
            };
            let on = row.on();
            let (fill, edge, knob) = if on {
                (t.accent, t.accent, theme::rgb(0x222222))
            } else {
                (
                    theme::rgba(0xffffff1c),
                    theme::rgba(0xdfdfdf99),
                    theme::rgb(0xdfdfdf),
                )
            };
            ink::framed(dc, track, px(18), fill, edge);
            let left = if on {
                track.right - px(15)
            } else {
                track.left + px(3)
            };
            let place = RECT {
                left,
                right: left + px(12),
                top: top + px(3),
                bottom: top + px(15),
            };
            ink::rounded(dc, place, px(12), knob);
            right = track.left - px(12);
        } else if row.checked && row.marked() {
            icon(right - px(15), 15, "\u{e73e}", t.accent);
            right -= px(15 + 12);
        } else if row.checked {
            icon(area.left + px(ICON), 16, "\u{e73e}", mark);
        }
        let inset = if self.marks && !row.title { TEXT } else { ICON };
        let left = area.left + px(inset);
        if !row.hint.is_empty() {
            // "Ctrl C" to read, "Ctrl+C" for screen readers.
            let hint = row.hint.replace('+', " ");
            let wide = ink::measure(t.note, &hint).map_or(0, |s| s.0);
            let from = (right - wide).max(left + (right - left) / 3);
            let r = RECT {
                left: from,
                right,
                ..area
            };
            let color = if row.enabled { t.faint } else { ink };
            ink::text(dc, r, &hint, t.note, color, line | DT_RIGHT);
            right = from - px(12);
        }
        let r = RECT {
            left,
            right,
            ..area
        };
        ink::text(dc, r, &row.label, font, ink, line | DT_LEFT);
    }

    fn heading(&self, dc: HDC, row: &Row, head: &Head, top: i32, w: i32) {
        let t = &self.theme;
        let px = |v| self.px(v);
        let look = &self.look.head;
        let square = |[x, y, side]: [i32; 3]| RECT {
            left: px(x),
            top: top + px(y),
            right: px(x) + px(side),
            bottom: top + px(y) + px(side),
        };
        let icon = square(look.picture);
        match &head.picture {
            Picture::Folder(mark) => {
                let [x, y, side] = look.picture;
                let r = square([x + 2, y + 2, side - 4]);
                ink::signed_folder(dc, r, true, mark, t.symbol);
            }
            Picture::Image(image) => {
                ink::picture(dc, icon, px(10), image, true);
            }
            Picture::Icon(source) => {
                if let Some(image) = surface::Surface::from_icon(source) {
                    image.icon(dc, icon);
                }
            }
            Picture::Glyph(mark, color) => {
                let ink = theme::rgb(*color);
                ink::mark(dc, icon, mark, (t.large_symbol, px(22)), ink, DT_CENTER);
            }
        }
        let line = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        let (name, note) = self.look.head_fonts(t);
        for (text, font, color, from, height) in [
            (&row.label, name, t.text, look.name[1], 20),
            (&head.note, note, t.muted, look.note, 17),
        ] {
            let r = RECT {
                left: px(look.name[0]),
                top: top + px(from),
                right: w - px(16),
                bottom: top + px(from + height),
            };
            ink::text(dc, r, text, font, color, line);
        }
    }

    fn paint(&self, dc: HDC, w: i32) {
        let look = self.look;
        message::toned(dc, &look.tone, self.height, 0, (w, self.height));
        for (row, top) in &self.rows {
            let top = top - self.offset.get();
            if row.separator {
                let side = self.px(look.rule);
                let r = RECT {
                    left: side,
                    top,
                    right: w - side,
                    bottom: top + self.px(1),
                };
                ink::rounded(dc, r, 0, theme::rgba(theme::shade::LINE));
            } else if let Some(head) = &row.head {
                self.heading(dc, row, head, top, w);
            } else if !row.enabled {
                let r = RECT {
                    left: self.px(look.edge),
                    top,
                    right: w - self.px(look.edge),
                    bottom: top + self.px(look.face),
                };
                self.line(dc, row, r, false);
            }
        }
        let hidden = self.content - self.height;
        if hidden > 0 {
            let pad = self.px(look.pad);
            let track = self.height - 2 * pad;
            let size = (track * self.height / self.content).max(self.px(24));
            let top = pad + (track - size) * self.offset.get() / hidden;
            let thumb = RECT {
                left: w - self.px(5),
                top,
                right: w - self.px(2),
                bottom: top + size,
            };
            ink::rounded(dc, thumb, self.px(3), theme::rgba(theme::shade::THUMB));
        }
        let size = (w, self.height);
        message::outline(dc, &look.tone, size, self.px(look.corner), self.px(1));
    }
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
        let Some(s) = state.as_ref() else {
            return DefWindowProcW(hwnd, msg, w, l);
        };
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => return surface::whole::paint(hwnd),
            WM_PRINTCLIENT => {
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                s.paint(HDC(w.0 as *mut _), r.right);
            }
            WM_DRAWITEM => {
                let item = &*(l.0 as *const DRAWITEMSTRUCT);
                let n = item.CtlID as usize - 1;
                let Some((row, top)) = s.rows.get(n) else {
                    return LRESULT(0);
                };
                let size = (item.rcItem.right, item.rcItem.bottom);
                let top = top - s.offset.get();
                message::buffered(item.hDC, size, |dc| {
                    message::toned(dc, &s.look.tone, s.height, top, size);
                    s.line(dc, row, item.rcItem, s.current.get() == Some(n));
                });
                return LRESULT(1);
            }
            WM_COMMAND if (w.0 >> 16) as u32 == BN_CLICKED && l.0 != 0 => {
                if let Some(n) = (w.0 & 0xffff).checked_sub(1) {
                    s.choose(n, false);
                }
            }
            // The pointer over this menu leaves its submenu active.
            WM_MOUSEACTIVATE if s.nested.get() => return LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEWHEEL => {
                let ticks = i32::from((w.0 >> 16) as i16);
                s.scroll(hwnd, s.offset.get() - ticks * 3 * s.px(s.look.step) / 120);
            }
            WM_ACTIVATE if w.0 as u16 == WA_INACTIVE as u16 => {
                if !s.nested.get() {
                    let back = s.parent.is_some_and(|p| p.menu.0 as isize == l.0);
                    s.close(if back { End::Back } else { End::Dismissed });
                }
            }
            WM_CLOSE | WM_DESTROY | WM_DISPLAYCHANGE => s.close(End::Dismissed),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        if s.end.get().is_some() {
            // A sent message does not itself return from GetMessage.
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: usize) -> Row {
        Row {
            id,
            separator: id == 0,
            ..Default::default()
        }
    }

    /// The ground of a row meets neither the next one nor the edge.
    #[test]
    fn rows_of_every_menu_stay_apart() {
        for look in [FILES, CHOICE, LABELS, PROCESS, PRIORITY, BAR, START] {
            assert!(look.step - look.face >= 2 && look.edge >= theme::size::APART);
            assert!(look.pad >= look.edge && look.foot >= look.edge);
        }
    }

    #[test]
    fn separators_stay_only_between_rows() {
        let ids = |rows: &[usize]| -> Vec<usize> {
            let rows = rows.iter().map(|&id| row(id)).collect();
            tidy(rows).iter().map(|r| r.id).collect()
        };
        assert_eq!(ids(&[0, 1, 0, 0, 2, 0]), [1, 0, 2]);
        assert_eq!(ids(&[0, 0]), []);
    }

    #[test]
    fn the_name_and_the_note_of_a_file_do_not_touch() {
        // The name is 20 high and the note 17.
        let top = FILE_TOP;
        assert_eq!(top.note - (top.name[1] + 20), 2);
        assert_eq!(top.line - (top.note + 17), 11);
    }

    #[test]
    fn arrows_go_around_the_available_rows() {
        let rows = [1, 4, 5];
        assert_eq!(step(&rows, None, false), Some(1));
        assert_eq!(step(&rows, None, true), Some(5));
        assert_eq!(step(&rows, Some(1), false), Some(4));
        assert_eq!(step(&rows, Some(5), false), Some(1));
        assert_eq!(step(&rows, Some(1), true), Some(5));
        assert_eq!(step(&[], None, false), None);
    }

    #[test]
    fn the_menu_of_windows_opens_with_its_owner_in_front() {
        thread_local!(static ACTIVE: Cell<HWND> = Cell::default());
        unsafe extern "system" fn look(owner: HWND, _: u32, timer: usize, _: u32) {
            unsafe {
                let _ = KillTimer(Some(owner), timer);
                ACTIVE.set(GetActiveWindow());
                let _ = EndMenu();
            }
        }
        message::tests::unseen(|| unsafe {
            let window = |ex| {
                let (class, style) = (windows::core::w!("STATIC"), WS_POPUP | WS_VISIBLE);
                CreateWindowExW(ex, class, None, style, 0, 0, 9, 9, None, None, None, None).unwrap()
            };
            let bar = window(WS_EX_NOACTIVATE);
            let program = window(WINDOW_EX_STYLE(0));
            message::tests::activate(program);
            if message::tests::may_come_forward(program) {
                assert_ne!(SetTimer(Some(bar), 1, 50, Some(look)), 0);
                let place = Place::Above(POINT { x: 100, y: 100 });
                assert_eq!(system(bar, &[row(1)], place).unwrap(), 0);
                assert_eq!(ACTIVE.get(), bar);
            }
            DestroyWindow(program).unwrap();
            DestroyWindow(bar).unwrap();
        });
    }

    #[test]
    fn a_menu_turns_away_from_the_edges_of_the_screen() {
        let work = RECT {
            left: -1000,
            top: 0,
            right: 0,
            bottom: 800,
        };
        let size = (200, 300);
        let at = |x, y| position(Place::At(POINT { x, y }), size, work, -650, 4);
        assert_eq!(at(-900, 100), (-900, 100));
        assert_eq!(at(-50, 700), (-250, 400));
        assert_eq!(at(-990, 250), (-990, 250));
        let button = |top| {
            Place::Below(RECT {
                left: -900,
                top,
                right: -860,
                bottom: top + 30,
            })
        };
        assert_eq!(position(button(100), size, work, -650, 4), (-900, 134));
        assert_eq!(position(button(600), size, work, -650, 4), (-900, 296));
        // It ends with its button where the window is too narrow.
        assert_eq!(position(button(100), size, work, -750, 4), (-1000, 134));
        let end = |top| {
            Place::Over(RECT {
                left: -500,
                top,
                right: -300,
                bottom: top + 30,
            })
        };
        assert_eq!(position(end(600), size, work, -650, 4), (-500, 296));
        assert_eq!(position(end(100), size, work, -650, 4), (-500, 134));
        // A submenu goes to the other side at the edge.
        let side = |left| {
            Place::Side(RECT {
                left,
                top: 600,
                right: left + 250,
                bottom: 632,
            })
        };
        assert_eq!(position(side(-900), size, work, -650, 4), (-654, 500));
        assert_eq!(position(side(-300), size, work, -650, 4), (-496, 500));
        let bar = Place::Above(POINT { x: -20, y: 790 });
        assert_eq!(position(bar, size, work, -650, 4), (-200, 490));
    }
}
