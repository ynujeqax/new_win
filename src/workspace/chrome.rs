//! Shared window geometry for Files and Task Manager. The Win32 overlapped
//! window still owns sizing, the system menu, minimize and restore behavior.
mod glide;
mod paint;
use super::{
    controls::Button,
    window::{Event, Menu, Window, emit},
};
pub use glide::{drag, dragged, moved, relit};
use new_win::{
    native::tasks::{self, Surface},
    start::menu::pixels,
};
pub(crate) use paint::file_caption;
#[cfg(test)]
pub use paint::well;
pub(super) use paint::{
    Base, Beside, CARD_LINE, Emblem, FileOverlay, PARTS, Seen, base, block, card_size, cast,
    dimmed, emblem, empty_tile, field, file_overlay, fills, kind_tile, label, name_size, panel,
    seen_button, seen_text, still, tab_line,
};
pub use paint::{
    Pointed, background, button, clip, configure, field_at, position, reset, reshape, shade,
    stands, static_text,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{Controls::DRAWITEMSTRUCT, WindowsAndMessaging::*},
    },
    core::Result,
};

pub const APP: u16 = 60000;
pub const MENU: u16 = 60001;
const MINIMIZE: u16 = 60002;
const MAXIMIZE: u16 = 60003;
const CLOSE: u16 = 60004;

/// The large picture of the details when the file has none of its own.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    Folder,
    File,
    /// The picture of the button is the icon of a program.
    Icon,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Face {
    Badge,
    Caption,
    Close,
    Nav,
    /// A drive or a folder of the sidebar tree. Only a folder that can be
    /// opened has an arrow.
    Branch {
        level: u8,
        open: Option<bool>,
    },
    /// The caption of a sidebar group that can be closed.
    Group {
        open: bool,
    },
    Icon,
    /// A button over the content of a preview.
    Stage {
        large: bool,
    },
    FieldIcon,
    Tool,
    /// A command on the amber strip.
    Strip,
    /// A command on the strip of running work.
    Task,
    /// The command beside the state of a file in the details.
    Retry {
        free: bool,
    },
    Offer(Offer),
    /// A command without a frame. When active only its text changes.
    Quiet,
    /// The switch of the details, quiet as well.
    Toggle,
    /// One choice of a view switch inside a shared field.
    Segment,
    SideTool,
    /// A command on a card.
    CardTool,
    /// A value of the side panel that opens a menu.
    Choice,
    /// The same value along the bottom.
    Fact,
    /// A row of the side panel with its sign, its name and a size. A share in
    /// thousandths has a bar below them.
    Part(Option<u16>),
    Path,
    Tab,
    TabClose,
    Divider {
        vertical: bool,
    },
    /// The size of the gallery tiles. `count` has it in thousandths.
    Slider,
    /// The quiet mark at one end of it.
    Step,
    /// With the mark of a known folder on it.
    FolderCard(&'static str),
    /// A folder of a phone with the number of its items.
    StoreCard,
    FileCard,
    /// A file with its folder and the time of the last change.
    RecentRow,
    Thumbnail(Shown),
    DriveCard {
        used: Option<u16>,
        /// The space is still being asked, so its place stays free.
        waits: bool,
    },
    Link,
    /// The same on the side panel, with its mark after the text.
    SideLink,
    /// Nothing but a colour, which is the dot of the button.
    Swatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub w: i32,
    pub h: i32,
    pub x: i32,
    pub width: i32,
    pub rail: bool,
}
impl Area {
    fn new((w, h): (i32, i32), show: bool, minimum: i32) -> Self {
        let rail = show && w >= 216 + minimum + 10;
        let x = if rail { 216 } else { 10 };
        Self {
            w,
            h,
            x,
            width: (w - x - 10).max(1),
            rail,
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
pub struct Parts {
    pub right: i32,
    pub bottom: i32,
    pub side_y: i32,
    pub separator: i32,
    pub status: bool,
}

/// Where the bar of a value that is still read lies, and how wide it is.
#[derive(Clone, Copy, PartialEq)]
pub enum Bar {
    /// At the right end, in the column of values.
    End(i32),
    Start(i32),
    /// The sign and the name of a row.
    Row(i32),
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Text {
    #[default]
    Body,
    Status,
    /// The right end of the status bar, with the mark of a drive.
    StatusDrive,
    /// The same place, about copying and moving.
    StatusTransfer,
    StatusInfo,
    /// The same place, about a phone on a cable.
    StatusDevice,
    /// The same place without a mark.
    StatusEnd,
    Title,
    /// What a page is for, under its title.
    Lead,
    /// The title of a page inside another one.
    Inner,
    /// The name of a process above its page.
    Program,
    Section,
    /// A part of a page of cards.
    Heading,
    /// The large sign of a phone.
    Device,
    /// The name of its folder.
    Folder,
    /// The space of a phone below a bar, whose used part is in thousandths.
    Capacity(u16),
    CenterTitle,
    /// The same title with a large mark over it.
    CenterMark(&'static str),
    CenterNote,
    /// Two lines on the amber strip.
    Strip,
    StripNote,
    /// Two lines on the strip of running work.
    Task,
    TaskNote,
    Side,
    /// The ground of the details when they lie over a list.
    SideOver,
    SidePath,
    /// The folder of a file whose whole path is the text.
    SideFolder,
    SideName,
    /// What the file is, below its name.
    SideKind,
    SideLocation,
    SideRule,
    SideKey,
    SideValue,
    /// The names and the values along the bottom.
    Hint,
    Fact,
    SideTitle,
    /// A bar in the place of a value that is still read, which `Bar` says.
    /// Its text is for a screen reader. The strength goes up to 255.
    Waits(Bar, u8),
    /// The same row as `Face::Part` when it is no button.
    SidePart {
        glyph: &'static str,
        tint: u32,
        share: Option<u16>,
    },
    /// The first lines of a text, each in one line of its card.
    SideLines,
    SideNote,
    /// Advice in an amber frame with its mark.
    SideAdvice(&'static str),
    /// Whether a file that could not be removed is free now. A button lies
    /// over its right end.
    SideState {
        free: bool,
    },
    /// What has just been done. A button lies over its right end, which is that
    /// wide with the space beside it.
    Offer(Offer, i32),
}

/// What the notice tells that offers to undo a change.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    Recycled,
    Renamed,
    Label,
}
pub fn create(win: &mut Window) -> Result<()> {
    crate::ink::prepare();
    for id in APP..=CLOSE {
        win.button(id, "")?;
    }
    Ok(())
}

impl Window {
    pub fn tool(&self, id: u16, face: Face, mark: &str, name: &str, active: bool) {
        self.draw_button(
            id,
            name,
            Button {
                label: name.into(),
                glyph: mark.into(),
                active,
                frame: Some(face),
                ..Default::default()
            },
        )
    }

    pub fn area(&self, minimum: i32) -> Area {
        Area::new(self.size(), self.navigation.get(), minimum)
    }

    pub fn no_frame(&self) {
        paint::without(self);
    }

    pub fn frame(&self, a: Area, parts: Parts) {
        let maximized = unsafe { IsZoomed(self.handle) }.as_bool();
        let app = if self.surface == Surface::Files {
            self.tr("Files", "Провідник")
        } else {
            self.tr("Task Manager", "Диспетчер")
        };
        let name = if a.w >= 820 { app } else { "" };
        paint::layout(self, a, parts, name, maximized);
        self.tool(
            APP,
            Face::Badge,
            "",
            self.tr("Window menu", "Меню вікна"),
            false,
        );
        self.place(APP, 12, 11, 32, 32);
        self.tool(
            MENU,
            Face::Caption,
            "\u{e700}",
            self.tr("Navigation", "Навігація"),
            false,
        );
        self.place(MENU, if a.w >= 820 { 177 } else { 52 }, 13, 28, 28);
        for (id, x, mark, label) in [
            (
                MINIMIZE,
                a.w - 134,
                "\u{e921}",
                self.tr("Minimize", "Згорнути"),
            ),
            (
                MAXIMIZE,
                a.w - 89,
                if maximized { "\u{e923}" } else { "\u{e922}" },
                if maximized {
                    self.tr("Restore", "Відновити")
                } else {
                    self.tr("Maximize", "Розгорнути")
                },
            ),
            (CLOSE, a.w - 44, "\u{e8bb}", self.tr("Close", "Закрити")),
        ] {
            self.tool(
                id,
                if id == CLOSE {
                    Face::Close
                } else {
                    Face::Caption
                },
                mark,
                label,
                false,
            );
            self.place(id, x, 10, 34, 34);
        }
    }
}

/// Commands of the window itself: under its icon, or at the pointer.
fn window_menu(win: &Window, point: Option<POINT>) -> Option<usize> {
    let zoomed = unsafe { IsZoomed(win.handle) }.as_bool();
    let mut menu = Menu::default();
    let rows = [
        (SC_RESTORE, "\u{e923}", "Restore", "Відновити", zoomed),
        (SC_MOVE, "", "Move", "Перемістити", !zoomed),
        (SC_SIZE, "", "Size", "Змінити розмір", !zoomed),
        (SC_MINIMIZE, "\u{e921}", "Minimize", "Згорнути", true),
        (SC_MAXIMIZE, "\u{e922}", "Maximize", "Розгорнути", !zoomed),
    ];
    for (command, mark, en, uk, enabled) in rows {
        menu.option(command as u16, win.tr(en, uk), false, enabled)
            .mark(mark);
    }
    menu.separator();
    menu.action(SC_CLOSE as u16, win.tr("Close\tAlt+F4", "Закрити\tAlt+F4"))
        .mark("\u{e8bb}");
    let choice = match point {
        Some(p) => menu.at(win, p),
        None => menu.show(win, APP),
    };
    choice.ok().filter(|&id| id != 0).map(usize::from)
}

fn command(win: &Window, command: usize) {
    unsafe {
        let _ = PostMessageW(Some(win.handle), WM_SYSCOMMAND, WPARAM(command), LPARAM(0));
    }
}

pub fn menu(win: &Window, point: Option<POINT>) {
    if let Some(chosen) = window_menu(win, point) {
        command(win, chosen);
    }
}

pub fn action(win: &Window, id: u16) -> bool {
    let chosen = match id {
        APP => window_menu(win, None),
        MENU => {
            emit(Event::Navigation);
            None
        }
        MINIMIZE => Some(SC_MINIMIZE as usize),
        MAXIMIZE => Some(if unsafe { IsZoomed(win.handle) }.as_bool() {
            SC_RESTORE
        } else {
            SC_MAXIMIZE
        } as usize),
        CLOSE => Some(SC_CLOSE as usize),
        _ => return false,
    };
    if let Some(chosen) = chosen {
        command(win, chosen);
    }
    true
}

fn edge((w, h): (i32, i32), p: POINT, grip: i32) -> Option<u32> {
    let at = |d| (p.x < d, p.y < d, p.x >= w - d, p.y >= h - d);
    // The outline is round, so almost nothing is left of a small corner.
    let (l, t, r, b) = match (at(grip), at(3 * grip)) {
        ((false, false, false, false), _) => return None,
        (
            _,
            corner @ ((true, true, ..)
            | (true, _, _, true)
            | (_, true, true, _)
            | (_, _, true, true)),
        ) => corner,
        (side, _) => side,
    };
    Some(match (l, t, r, b) {
        (true, true, ..) => HTTOPLEFT,
        (true, _, _, true) => HTBOTTOMLEFT,
        (_, true, true, _) => HTTOPRIGHT,
        (_, _, true, true) => HTBOTTOMRIGHT,
        (true, ..) => HTLEFT,
        (_, true, ..) => HTTOP,
        (_, _, true, _) => HTRIGHT,
        (_, _, _, true) => HTBOTTOM,
        _ => return None,
    })
}

pub fn hit(hwnd: HWND, point: LPARAM) -> LRESULT {
    let mut pt = POINT {
        x: point.0 as i16 as i32,
        y: (point.0 >> 16) as i16 as i32,
    };
    unsafe {
        let dpi = crate::theme::dpi(hwnd);
        let mut r = RECT::default();
        if !ScreenToClient(hwnd, &mut pt).as_bool() || GetClientRect(hwnd, &mut r).is_err() {
            return LRESULT(HTCLIENT as isize);
        }
        // A full screen has neither edges nor a title bar.
        if GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME.0 == 0 {
            return LRESULT(HTCLIENT as isize);
        }
        if !IsZoomed(hwnd).as_bool()
            && let Some(code) = edge((r.right, r.bottom), pt, pixels(6, dpi))
        {
            return LRESULT(code as isize);
        }
        if pt.y < pixels(54, dpi) {
            let hit = ChildWindowFromPointEx(hwnd, pt, CWP_SKIPINVISIBLE | CWP_SKIPTRANSPARENT);
            if (hit == hwnd || hit.is_invalid()) && field_at(hwnd, pt).is_none() {
                return LRESULT(HTCAPTION as isize);
            }
        }
        LRESULT(HTCLIENT as isize)
    }
}

/// Windows takes an answer of `limits` that is as large as the work area for
/// no answer, and lets the frame of a maximised window reach past the edges of
/// the display and under the bar. The page must not follow it there.
pub fn trim(hwnd: HWND, page: &mut RECT) {
    unsafe {
        // A full screen has no frame and covers the bar.
        let framed = GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0;
        if framed
            && IsZoomed(hwnd).as_bool()
            && let Some((_, area)) = room(MonitorFromRect(page, MONITOR_DEFAULTTONEAREST))
        {
            page.left = page.left.max(area.left);
            page.top = page.top.max(area.top);
            page.right = page.right.min(area.right);
            page.bottom = page.bottom.min(area.bottom);
        }
    }
}

/// After `trim` Windows takes the window for one with an unseen border and lets
/// that reach past its place when it is snapped. There is no border any more.
pub fn snap(hwnd: HWND, to: &mut WINDOWPOS) {
    let (mut whole, mut page) = (RECT::default(), RECT::default());
    let next = RECT {
        left: to.x,
        top: to.y,
        right: to.x + to.cx,
        bottom: to.y + to.cy,
    };
    let known = unsafe {
        GetWindowRect(hwnd, &mut whole).is_ok() && GetClientRect(hwnd, &mut page).is_ok()
    };
    let trimmed = known && page.right < whole.right - whole.left;
    if !trimmed || to.flags.contains(SWP_NOSIZE) || to.flags.contains(SWP_NOMOVE) {
        return;
    }
    let monitor = unsafe { MonitorFromRect(&next, MONITOR_DEFAULTTONEAREST) };
    if let Some((_, area)) = room(monitor) {
        let border = unseen(next, area, pixels(16, crate::theme::dpi(hwnd)));
        to.x += border;
        to.cx -= 2 * border;
        to.cy -= border;
    }
}

/// The border that Windows added on three sides of a snapped window.
fn unseen(r: RECT, area: RECT, most: i32) -> i32 {
    let past = (area.left - r.left)
        .max(r.right - area.right)
        .max(r.bottom - area.bottom);
    match r.top >= area.top && (1..=most).contains(&past) {
        true => past,
        false => 0,
    }
}

/// A display and the part of it for windows.
fn room(monitor: HMONITOR) -> Option<(RECT, RECT)> {
    let mut mon = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut mon) }.as_bool() {
        return None;
    }
    let mut area = mon.rcWork;
    if mon.dwFlags & MONITORINFOF_PRIMARY != 0
        && let Ok(work) = tasks::free_area()
        && work.left == area.left
        && work.right == area.right
        && work.top == area.top
    {
        area.bottom = area.bottom.min(work.bottom);
    }
    Some((mon.rcMonitor, area))
}

pub fn limits(hwnd: HWND, limits: &mut MINMAXINFO) {
    unsafe {
        let dpi = crate::theme::dpi(hwnd);
        limits.ptMinTrackSize = POINT {
            x: pixels(crate::theme::LEAST.0, dpi),
            y: pixels(crate::theme::LEAST.1, dpi),
        };
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let Some((screen, area)) = room(monitor) else {
            return;
        };
        limits.ptMaxPosition = POINT {
            x: area.left - screen.left,
            y: area.top - screen.top,
        };
        limits.ptMaxSize = POINT {
            x: area.right - area.left,
            y: area.bottom - area.top,
        };
        limits.ptMinTrackSize.x = limits.ptMinTrackSize.x.min(limits.ptMaxSize.x);
        limits.ptMinTrackSize.y = limits.ptMinTrackSize.y.min(limits.ptMaxSize.y);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_snapped_window_loses_an_unseen_border() {
        let rect = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let area = rect(0, 0, 2560, 1392);
        // The left half, a quarter at the right and the middle of three.
        assert_eq!(unseen(rect(-7, 0, 1287, 1399), area, 16), 7);
        assert_eq!(unseen(rect(1273, 0, 2567, 703), area, 16), 7);
        assert_eq!(unseen(rect(846, 0, 1714, 1399), area, 16), 7);
        // Restored, maximised, and dragged past the edge.
        assert_eq!(unseen(rect(453, 232, 2037, 1192), area, 16), 0);
        assert_eq!(unseen(rect(-8, -8, 2568, 1400), area, 16), 0);
        assert_eq!(unseen(rect(-300, 40, 1284, 1000), area, 16), 0);
    }

    #[test]
    fn common_surface_bounds_and_resize_hit_testing() {
        let a = Area::new((1584, 960), true, 640);
        assert_eq!((a.x, a.width, a.h - 54 - 10), (216, 1358, 896));
        assert!(Area::new((972, 650), true, 746).rail);
        assert_eq!(Area::new((971, 650), true, 746).x, 10);
        assert_eq!(Area::new((766, 650), false, 746).width, 746);
        for dpi in [96, 120, 144, 168, 192] {
            let p = |x| pixels(x, dpi);
            let size = (p(1584), p(960));
            let code = |x, y| edge(size, POINT { x: p(x), y: p(y) }, p(6));
            assert_eq!(code(1582, 959), Some(HTBOTTOMRIGHT));
            assert_eq!(code(0, 0), Some(HTTOPLEFT));
            // What the round outline leaves of a corner.
            assert_eq!(code(1570, 955), Some(HTBOTTOMRIGHT));
            assert_eq!(code(2, 15), Some(HTTOPLEFT));
            assert_eq!(code(2, 30), Some(HTLEFT));
            assert_eq!(code(1580, 200), Some(HTRIGHT));
            assert_eq!(code(1560, 26), None);
            assert_eq!(code(6, 6), None);
        }
    }
}
