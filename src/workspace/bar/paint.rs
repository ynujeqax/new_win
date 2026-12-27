//! Paint the bar and each native button against the same vertical ramp. Only
//! the background receives backdrop alpha. Icons, text and focus stay opaque.
use super::*;
use crate::{
    surface::{
        self,
        glass::{self, Material, Pane, over},
    },
    theme::{Theme, accented_part, rgb, rgba, shade},
};
use new_win::{
    start::menu::pixels,
    taskbar::layout::{INSET, LOAD},
};
use std::cell::RefCell;
use windows::Win32::{
    Graphics::Gdi::*,
    UI::Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED},
};

/// Parts of a window card above the bar.
#[derive(Clone, Copy)]
pub enum Card {
    Title,
    Symbol(&'static str),
    Picture,
    /// What the program plays.
    Words,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Files,
    Manager,
    App,
}

pub struct Item {
    pub role: Role,
    pub mark: Mark,
    pub side: i32,
    pub detail: String,
    pub card: Option<Card>,
    /// A dragged program icon would land before this button.
    pub insert: bool,
    /// The same for a program that would land after the last button.
    pub after: bool,
    /// The network does not reach the internet, or a program flashes.
    pub alert: bool,
    /// Since when the program is starting. It has no window yet.
    pub waiting: Option<Instant>,
    /// The panel of this program is open.
    pub open: bool,
    /// Dragged files are over this program.
    pub landing: bool,
    /// Files copies or moves something.
    pub progress: Option<super::transfers::Progress>,
}
impl Item {
    /// Whether both look the same. The cards draw pictures that change.
    pub fn same(&self, other: &Self) -> bool {
        let look = |i: &Self| {
            let marks = (i.insert, i.after, i.alert, i.waiting, i.open, i.landing);
            (i.role, i.mark, i.side, marks, i.progress)
        };
        self.card.is_none()
            && other.card.is_none()
            && look(self) == look(other)
            && self.detail == other.detail
    }
    pub fn program(&self) -> bool {
        matches!(self.role, Role::Icon(_))
    }
    pub fn new(role: Role) -> Self {
        Self {
            role,
            mark: Mark::App,
            side: 24,
            detail: String::new(),
            card: None,
            insert: false,
            after: false,
            alert: false,
            waiting: None,
            open: false,
            landing: false,
            progress: None,
        }
    }
}

#[derive(Default)]
struct Base {
    /// Windows puts the glass below the pixels that let light through.
    glass: bool,
    /// The glass of new_win is a part of the ground of this window.
    own: Option<HWND>,
    /// The bar on the screen while it is not hidden.
    at: (i32, i32),
    size: (i32, i32),
    dpi: u32,
    contrast: bool,
    buffer: Option<surface::Surface>,
    /// The dividers with their colours.
    lines: Vec<(RECT, u32)>,
    /// Drawn loads, the last one used at the end.
    loads: Vec<(Load, Vec<u32>)>,
}
/// What a load is drawn from while nothing touches it: its number, its size and
/// its place on the bar. The rest changes only together with the whole bar.
type Load = (Role, String, (i32, i32), i32);
/// The same few numbers come again and again.
const LOADS: usize = 16;
thread_local! {static BASE:RefCell<Base>=RefCell::default();}
const KEY: u32 = 0x121213;

/// The blur 48 of the design under its lightest colour.
const GLASS: Material = Material {
    blur: 24,
    shade: 255,
    stop: [19, 19, 19],
    alpha: 191,
    text: [174, 174, 174],
};

pub fn material(win: &Window) {
    let contrast = crate::workspace::controls::high_contrast();
    let (wanted, system) = win.glass();
    let glass = surface::backdrop(win.handle, system);
    BASE.with_borrow_mut(|s| {
        s.glass = glass;
        s.own = (wanted && !glass).then_some(win.handle);
        s.contrast = contrast;
        s.loads.clear();
    });
}

/// Whether new_win makes the glass of the bar.
pub fn own() -> bool {
    BASE.with_borrow(|s| s.own.is_some())
}

pub fn update(win: &Window, layout: &Layout) {
    let (_, h) = win.size();
    let mut lines = Vec::new();
    let mut line = |x, d, color| {
        let y = (h - d) / 2;
        let area = RECT {
            left: win.px(x),
            top: win.px(y),
            right: win.px(x + 1),
            bottom: win.px(y + d),
        };
        lines.push((area, color))
    };
    if let Some(start) = layout.find(Role::Start)
        && (layout.visible > 0 || layout.find(Role::More).is_some())
    {
        line(start.left + 49, 20, 0xffffff28);
    }
    if layout.find(Role::Desktops).is_some()
        && let Some(widget) = Role::WIDGETS.into_iter().find_map(|role| layout.find(role))
    {
        line(widget.left - 8, 20, 0xffffff19);
    }
    if let Some(clock) = layout.find(Role::Clock)
        && layout.find(Role::Audio).is_some()
    {
        line(clock.left - 8, 22, 0xffffff26);
    }
    if let Some(edge) = layout.find(Role::Edge) {
        line(edge.left - 1, 32, 0xffffff24);
    }
    let mut place = RECT::default();
    let _ = unsafe { GetWindowRect(win.handle, &mut place) };
    let size = (place.right - place.left, place.bottom - place.top);
    let at = (place.left, win.bounds.get().bottom - size.1);
    let changed = BASE.with_borrow_mut(|s| {
        let new = (&lines, at, size, win.dpi());
        let changed = (&s.lines, s.at, s.size, s.dpi) != new;
        (s.at, s.size, s.dpi) = (at, size, win.dpi());
        s.lines = lines;
        if changed {
            s.loads.clear();
        }
        changed
    });
    if changed {
        unsafe {
            let _ = InvalidateRect(Some(win.handle), None, true);
        }
    }
}

fn ramp(y: i32, h: i32, glass: bool) -> u32 {
    let color = tone(y, h, glass);
    if y == 0 { 0xff323232 } else { color }
}

/// The colours of the design. A dark layer below them takes a fifth of the
/// light where nothing else keeps a white window from shining through.
fn tone(y: i32, h: i32, glass: bool) -> u32 {
    let t = y as u32 * 255 / (h - 1).max(1) as u32;
    let mix = |a: u32, b: u32| (a * (255 - t) + b * t + 127) / 255;
    let alpha = if glass { mix(191, 236) } else { 255 };
    let shield = if glass { (255 - alpha + 2) / 5 } else { 0 };
    let grey = (mix(19, 13) * alpha + shield * 13 + 127) / 255;
    ((alpha + shield) << 24) | (grey * 0x010101)
}

/// A row of the bar over the glass of new_win, from the point of the screen.
fn pane(row: &mut [u32], pane: &Pane, at: (i32, i32), y: i32, h: i32) {
    let part = y as f32 / (h - 1).max(1) as f32;
    let tone = glass::grey([19.0, 191.0], [13.0, 236.0], part);
    pane.under(row, std::iter::repeat(tone), (at.0, at.1 + y));
    if y == 0 {
        // The line on the upper edge, white with the opacity of the design.
        for pixel in row {
            let [_, r, g, b] = pixel.to_be_bytes();
            let [r, g, b] = over([r, g, b], [255; 3], 0x20);
            *pixel = u32::from_be_bytes([255, r, g, b]);
        }
    }
}

/// `x` is where the drawing starts on the bar. False without the buffer.
fn render(dc: HDC, area: RECT, x: i32, paint: impl Fn(HDC), base: &mut Base) -> bool {
    let size = (area.right, area.bottom);
    let glass = base.glass;
    let contrast = base.contrast;
    let clear = |target: HDC| unsafe {
        let fill = if contrast {
            COLORREF(GetSysColor(COLOR_WINDOW))
        } else {
            rgb(KEY)
        };
        let brush = GetStockObject(DC_BRUSH);
        SetDCBrushColor(target, fill);
        FillRect(target, &area, HBRUSH(brush.0));
        SetBkMode(target, TRANSPARENT);
    };
    let draw = |target: HDC| crate::ink::together(target, area, || paint(target));
    if base.buffer.as_ref().is_none_or(|s| !s.fits(size.0, size.1)) {
        base.buffer = surface::Surface::new(size.0, size.1);
    }
    // Without glass the ground is ready before the translucent colours on it.
    let solid = !glass && !contrast;
    let ok = base.buffer.as_mut().is_some_and(|surface| {
        clear(surface.destination());
        if solid {
            let own = base
                .own
                .map(|window| glass::pane_for(window, GLASS, base.dpi));
            let at = (base.at.0 + x, base.at.1);
            surface.rows(size, |row, y| match &own {
                Some(own) => pane(row, own, at, y, size.1),
                None => row.fill(ramp(y, size.1, false)),
            });
        }
        surface.draw(dc, size, draw, |row, y| {
            let color = ramp(y, size.1, glass);
            for pixel in row {
                if glass && *pixel & 0xffffff == KEY {
                    *pixel = color;
                } else {
                    *pixel |= 0xff000000;
                }
            }
        })
    });
    if !ok {
        clear(dc);
        draw(dc);
    }
    ok
}

/// A load comes every second. One that was drawn before is only copied.
fn load(dc: HDC, area: RECT, key: Load, paint: impl Fn(HDC), base: &mut Base) {
    let (size, x) = (key.2, key.3);
    let width = size.0 as usize;
    let known = base.loads.iter().position(|(k, _)| *k == key);
    let known = known.map(|n| base.loads.remove(n));
    if let (Some((_, pixels)), Some(buffer)) = (&known, &mut base.buffer) {
        let copy = |row: &mut [u32], y| {
            row.copy_from_slice(&pixels[y as usize * width..][..width]);
        };
        if buffer.draw(dc, size, |_| {}, copy) {
            return base.loads.extend(known);
        }
    }
    if render(dc, area, x, paint, base)
        && let Some(buffer) = &mut base.buffer
    {
        let mut pixels = Vec::with_capacity(width * size.1 as usize);
        buffer.rows(size, |row, _| pixels.extend_from_slice(row));
        if base.loads.len() == LOADS {
            base.loads.remove(0);
        }
        base.loads.push((key, pixels));
    }
}

pub fn background(hwnd: HWND, dc: HDC) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut r);
    }
    BASE.with_borrow_mut(|base| {
        // New glass comes with a new ground.
        base.loads.clear();
        let lines = base.lines.clone();
        let own = COLORREF(unsafe { GetSysColor(COLOR_WINDOWTEXT) });
        let contrast = base.contrast;
        let paint = |dst| {
            for (line, color) in &lines {
                let color = if contrast { own } else { rgba(*color) };
                crate::ink::rounded(dst, *line, 0, color);
            }
        };
        render(dc, r, 0, paint, base);
    });
}

fn cell(dc: HDC, (x, y, w, h): (i32, i32, i32, i32), radius: i32, color: COLORREF) {
    let area = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    crate::ink::rounded(dc, area, radius * 2, color);
}

/// Every digit in a place as wide as the widest one, so that a time does not
/// tremble while it runs.
fn places(font: HFONT, text: &str) -> impl Iterator<Item = (String, i32)> {
    let wide =
        move |c: char| crate::ink::measure(font, c.encode_utf8(&mut [0; 4])).map_or(8, |v| v.0);
    let digit = ('0'..='9').map(wide).max().unwrap_or(8);
    text.chars().map(move |c| {
        let wide = if c.is_ascii_digit() { digit } else { wide(c) };
        (c.to_string(), wide)
    })
}

pub(super) fn digits_width(font: HFONT, text: &str) -> i32 {
    places(font, text).map(|(_, wide)| wide).sum()
}

pub(super) fn digits(
    dc: HDC,
    r: RECT,
    text: &str,
    font: HFONT,
    color: COLORREF,
    align: DRAW_TEXT_FORMAT,
) {
    let free = r.right - r.left - digits_width(font, text);
    let mut left = r.left + if align == DT_CENTER { free / 2 } else { 0 };
    for (one, wide) in places(font, text) {
        // A letter can be a little wider than its place.
        let place = RECT {
            left: left - 2,
            right: left + wide + 2,
            ..r
        };
        let how = DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX;
        crate::ink::text(dc, place, &one, font, color, how);
        left += wide;
    }
}

/// One line for the button and the card. A pause ends it with two bars, a
/// question breaks it, so that neither is told by its colour alone.
pub(super) fn progress(
    dc: HDC,
    (x, y, w, h): (i32, i32, i32, i32),
    now: super::transfers::Progress,
    theme: &Theme,
    ink: COLORREF,
    rail: u32,
) {
    let color = |code| if theme.contrast { ink } else { rgba(code) };
    if now.asking {
        let part = (w - 2 * h) / 2;
        cell(dc, (x, y, part, h), h / 2, color(0xffc46bff));
        return cell(dc, (x + w - part, y, part, h), h / 2, color(0xffc46bff));
    }
    let room = if now.paused { w - 3 * h } else { w };
    // A thin line where both colours are the same.
    let track = if theme.contrast { (h / 3).max(1) } else { h };
    let top = y + (h - track) / 2;
    cell(dc, (x, top, room, track), track / 2, color(rail));
    let fill = color(if now.paused { 0xb7b7b7ff } else { 0x6be1bdff });
    let done = now.filled(room);
    if done > 0 {
        cell(dc, (x, y, done, h), h / 2, fill);
    }
    if now.paused {
        let bar = (h * 2 / 3).max(1);
        for left in [x + w - 3 * bar, x + w - bar] {
            cell(dc, (left, y - (h + 1) / 2, bar, 2 * h), 0, fill);
        }
    }
}

pub(crate) fn brand(
    dc: HDC,
    mark: Mark,
    theme: &Theme,
    ink: COLORREF,
    origin: (i32, i32),
    size: i32,
) {
    let (x, y) = origin;
    let block = |x, y, width, height, radius, color| cell(dc, (x, y, width, height), radius, color);
    let unit = |n: i32| (n * size + 12) / 24;
    let icon_color = |code| if theme.contrast { ink } else { rgb(code) };
    // What is cut out of the icon shows the ground, also a selected one.
    let ground = |code| match theme.contrast {
        true if ink == theme.selected_text => theme.selected,
        true => theme.bg,
        _ => rgb(code),
    };
    let whole = RECT {
        left: x,
        top: y,
        right: x + size,
        bottom: y + size,
    };
    if mark != Mark::App && !theme.contrast && crate::ink::brand(dc, whole, mark == Mark::Files) {
        return;
    }
    match mark {
        Mark::Files => {
            block(x, y, size, size, unit(5), icon_color(0xffb841));
            block(
                x + unit(1),
                y + unit(5),
                unit(13),
                unit(5),
                unit(2),
                ground(0xfff8d6),
            );
            block(
                x,
                y + unit(8),
                size,
                unit(14),
                unit(3),
                icon_color(0xffd366),
            );
            block(
                x + unit(9),
                y + unit(16),
                unit(6),
                unit(1),
                0,
                ground(0xbc741a),
            );
        }
        Mark::Manager => {
            block(x, y, size, size, unit(5), icon_color(0x795fe5));
            for (i, len) in [9, 14, 7, 12, 16].into_iter().enumerate() {
                block(
                    x + unit(4 + 3 * i as i32),
                    y + unit(20 - len),
                    unit(2),
                    unit(len),
                    unit(1),
                    ground(0xf8f6ff),
                );
            }
        }
        Mark::App => {}
    }
}

fn card(
    info: &DRAWITEMSTRUCT,
    b: &Button,
    item: &Item,
    card: Card,
    t: &Theme,
    dpi: u32,
    hot: bool,
) {
    let px = |v| pixels(v, dpi);
    let (dc, r) = (info.hDC, info.rcItem);
    if let Ok(panel) = unsafe { GetParent(info.hwndItem) } {
        let mut at = POINT::default();
        unsafe {
            let _ = ClientToScreen(info.hwndItem, &mut at);
            let _ = ScreenToClient(panel, &mut at);
        }
        let size = crate::surface::whole::size(panel);
        super::flyout::paint::sheet(dc, r, (at.x, at.y), size, t);
    }
    let align = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
    let (lit, ink) = if b.active && t.contrast {
        (t.selected, t.selected_text)
    } else {
        (t.hover, t.text)
    };
    match card {
        Card::Title => {
            let side = px(18);
            let (x, y) = (px(5), (r.bottom - side) / 2);
            let area = RECT {
                left: x,
                top: y,
                right: x + side,
                bottom: y + side,
            };
            let mut left = area.right + px(8);
            match (item.mark, &b.icon) {
                (Mark::App, Some(icon)) => {
                    if let Some(image) = surface::Surface::from_handle(icon.0) {
                        image.icon(dc, area);
                    }
                }
                (Mark::App, None) => left = x,
                (mark, _) => brand(dc, mark, t, t.text, (x, y), side),
            }
            let words = RECT {
                left,
                right: r.right - px(4),
                ..r
            };
            crate::ink::text(dc, words, &b.label, t.small, t.text, align | DT_LEFT);
        }
        Card::Symbol(mark) => {
            if hot || b.active {
                crate::ink::rounded(dc, r, px(16), lit);
            }
            if b.active {
                crate::ink::ring(dc, r, px(16), px(2), t.accent);
            }
            crate::ink::text(dc, r, mark, t.symbol, ink, align | DT_CENTER);
        }
        Card::Words => {
            crate::ink::text(dc, r, &b.label, t.small, t.muted, align | DT_LEFT);
        }
        Card::Picture => {
            crate::ink::text(dc, r, &b.label, t.small, t.muted, align | DT_CENTER);
            // The accent is for the keyboard. Under the pointer the outline is
            // only a little lighter, as of a desktop in its overview.
            let (width, color) = match (b.active, hot) {
                (true, _) => (2, t.accent),
                (_, true) if t.contrast => (2, t.accent),
                (_, true) => (1, t.edge(shade::HOVER_EDGE)),
                _ => (1, t.separator),
            };
            crate::ink::ring(dc, r, px(16), px(width), color);
        }
    }
}

/// The ground of a button inside its place: from the sides, from above and
/// below, and its corners.
fn ground(role: Role) -> (i32, i32, i32) {
    match role {
        Role::Start | Role::App(_) | Role::Icon(_) | Role::More | Role::Rest => (INSET, 4, 9),
        Role::Desktops | Role::Cpu | Role::Gpu | Role::Memory | Role::Traffic => (0, 4, 8),
        // As high as the line beside it and away from the screen edge.
        Role::Edge => (3, 8, 3),
        _ => (0, 5, 8),
    }
}

pub fn button(info: &DRAWITEMSTRUCT, b: &Button, item: &Item, theme: &Theme, dpi: u32, hot: bool) {
    if let Some(part) = item.card {
        return card(info, b, item, part, theme, dpi, hot);
    }
    let r = info.rcItem;
    let pressed = info.itemState.0 & ODS_SELECTED.0 != 0;
    let focus = info.itemState.0 & ODS_FOCUS.0 != 0 && !crate::workspace::window::by_mouse();
    let px = |v| pixels(v, dpi);
    let (w, h) = (r.right, r.bottom);
    let (cx, cy) = (w / 2, h / 2);
    let left = matches!(item.role, Role::App(_)) && !item.detail.is_empty();
    let center = if left { px(14 + item.side / 2) } else { cx };
    let ink = if theme.contrast && (b.active || item.open) {
        theme.selected_text
    } else {
        theme.text
    };
    let quiet = if theme.contrast { ink } else { theme.muted };
    let tone = |code| if theme.contrast { ink } else { rgba(code) };
    let plain = tone(0xdfdfdfff);
    let draw = |dc| {
        let block =
            |x, y, width, height, radius, color| cell(dc, (x, y, width, height), radius, color);
        let text = |x, y, width, height, label: &str, font: HFONT, clr, align| {
            if label.is_empty() || width <= 0 {
                return;
            }
            let area = RECT {
                left: x,
                top: y,
                right: x + width,
                bottom: y + height,
            };
            crate::ink::text(
                dc,
                area,
                label,
                font,
                clr,
                DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align,
            );
        };
        let mark = |side, glyph: &str, center, color| {
            let half = side / 2 + px(1);
            let area = RECT {
                left: center - half,
                top: 0,
                right: center + half,
                bottom: h,
            };
            crate::ink::mark(dc, area, glyph, (theme.symbol, side), color, DT_CENTER);
        };
        let (x, y, round) = ground(item.role);
        let open = match item.role {
            Role::Start | Role::App(_) | Role::Icon(_) => 0xffffff1a,
            Role::Desktops => 0xffffff13,
            _ => 0xffffff16,
        };
        let mut plate = RECT {
            left: px(x),
            top: px(y),
            right: w - px(x),
            bottom: h - px(y),
        };
        if left {
            // Their grounds are always there, so 9 is between two of them.
            plate.left = px(4);
            plate.right = w - px(5);
        }
        let edge = |width, color| crate::ink::ring(dc, plate, px(round * 2), width, color);
        let tint = if item.landing {
            accented_part(0xa58eff24)
        } else if pressed {
            0xffffff0b
        } else if item.open {
            0xffffff1e
        } else if hot && item.role == Role::Edge {
            0xffffff2b
        } else if b.active {
            open
        } else if hot {
            0xffffff12
        } else if left {
            0xffffff08
        } else {
            0
        };
        if theme.contrast {
            if hot || pressed || b.active || item.open {
                crate::ink::rounded(dc, plate, px(round * 2), theme.selected);
            }
        } else if tint > 0 {
            crate::ink::rounded(dc, plate, px(round * 2), rgba(tint));
        }
        if item.landing {
            edge(px(1), theme.accent);
        } else if item.open && !theme.contrast {
            edge(px(1), rgba(0xffffff1d));
        } else if b.active && item.role == Role::Start && !theme.contrast {
            edge(px(1), rgba(0xffffff11));
        }
        if focus {
            edge(px(2), theme.accent);
        }
        if item.insert {
            block(0, cy - px(14), px(3), px(28), px(1), theme.accent);
        }
        if item.after {
            block(w - px(3), cy - px(14), px(3), px(28), px(1), theme.accent);
        }
        match item.role {
            Role::Icon(_) => {
                let size = px(20);
                let area = RECT {
                    left: cx - size / 2,
                    top: cy - size / 2,
                    right: cx - size / 2 + size,
                    bottom: cy - size / 2 + size,
                };
                let picture = b.icon.as_ref();
                match picture.and_then(|i| surface::Surface::from_handle(i.0)) {
                    Some(image) => image.centred(dc, area),
                    None => text(0, 0, w, h, &b.label, theme.bold, ink, DT_CENTER),
                }
            }
            Role::Start => {
                let area = RECT {
                    left: cx - px(22),
                    top: cy - px(22),
                    right: cx + px(22),
                    bottom: cy + px(22),
                };
                if theme.contrast || !crate::ink::start(dc, area) {
                    for i in 0..4 {
                        let x = cx - px(12) + px(13 * (i % 2));
                        let y = cy - px(12) + px(13 * (i / 2));
                        block(x, y, px(10), px(10), px(2), ink);
                    }
                }
            }
            Role::App(_) => {
                let size = px(item.side);
                let (x, y) = (center - size / 2, cy - px(1) - size / 2);
                match item.mark {
                    Mark::Files | Mark::Manager => brand(dc, item.mark, theme, ink, (x, y), size),
                    Mark::App => {
                        if let Some(icon) = &b.icon {
                            let area = RECT {
                                left: x,
                                top: y,
                                right: x + size,
                                bottom: y + size,
                            };
                            match surface::Surface::from_handle(icon.0) {
                                Some(image) => image.icon(dc, area),
                                None => {
                                    crate::ink::settle(dc);
                                    let _ = unsafe {
                                        DrawIconEx(dc, x, y, icon.0, size, size, 0, None, DI_NORMAL)
                                    };
                                }
                            }
                        } else {
                            text(
                                x,
                                y,
                                size,
                                size,
                                &b.label,
                                theme.large,
                                theme.accent,
                                DT_CENTER,
                            )
                        }
                    }
                }
                if left {
                    let dx = px(item.side + 23);
                    text(
                        dx,
                        0,
                        w - dx - px(15),
                        h,
                        &item.detail,
                        theme.small,
                        plain,
                        DT_LEFT,
                    );
                }
                if item.alert {
                    let (x, y, half) = (center + px(10), cy - px(12), px(4));
                    let area = RECT {
                        left: x - half,
                        top: y - half,
                        right: x + half,
                        bottom: y + half,
                    };
                    crate::ink::dot(dc, area, 2.0 * half as f32, tone(0xcc294aff));
                }
                let y = h - px(7);
                // The dot of a window becomes the line of the active one.
                let state = match (b.active, b.count) {
                    (true, _) => 2.0,
                    (_, 0) => 0.0,
                    _ => 1.0,
                };
                let now = crate::workspace::controls::way::value(info.hwndItem, "", state);
                if let Some(now) = item.progress {
                    let line = (cx - px(14), h - px(8), px(28), px(3));
                    progress(dc, line, now, theme, ink, 0xffffff2b);
                } else if now > 1.0 {
                    let least = if b.count > 1 { px(9) } else { px(3) };
                    let wide = least + ((px(16) - least) as f32 * (now - 1.0)).round() as i32;
                    let share = ((now - 1.0) * 255.0) as u32;
                    let color = crate::ink::blend(tone(0xb7b7b7ff), theme.accent, share);
                    block(cx - wide / 2, y, wide, px(3), px(2), color);
                } else if b.count > 0 {
                    let places: &[i32] = if b.count > 1 { &[-3, 3] } else { &[0] };
                    for place in places {
                        let (x, y) = (cx + px(*place), h - px(6));
                        let area = RECT {
                            left: x - px(3),
                            top: y - px(3),
                            right: x + px(3),
                            bottom: y + px(3),
                        };
                        crate::ink::dot(dc, area, 3.0 * dpi as f32 / 96.0, tone(0xb7b7b7ff));
                    }
                } else if let Some(since) = item.waiting {
                    let (rail, light) = (px(28), px(10));
                    let part = crate::workspace::controls::way::along(since.elapsed());
                    let at = ((rail - light) as f32 * part).round() as i32;
                    let left = cx - rail / 2;
                    block(left, y, rail, px(3), px(2), tone(0xffffff2b));
                    block(left + at, y, light, px(3), px(2), tone(0xdfdfdfff));
                }
            }
            Role::Clock if !item.detail.is_empty() => {
                text(
                    0,
                    cy - px(17),
                    w,
                    px(18),
                    &b.label,
                    theme.caption,
                    ink,
                    DT_CENTER,
                );
                text(0, cy, w, px(17), &item.detail, theme.hint, quiet, DT_CENTER);
            }
            Role::Timer => {
                let color = tone(if item.alert { 0xffca89ff } else { 0xdfdfdfff });
                mark(px(16), &item.detail, px(LOAD + 8), color);
                let left = px(LOAD + 16);
                let r = RECT {
                    left,
                    top: 0,
                    right: w,
                    bottom: h,
                };
                digits(dc, r, &b.label, theme.small, ink, DT_CENTER);
            }
            Role::Cpu | Role::Gpu | Role::Memory | Role::Traffic => {
                let (glyph, side, color) = match item.role {
                    Role::Cpu => ("\u{eea1}", 15, 0xbdb0ffff),
                    Role::Memory => ("\u{eea0}", 16, 0x83ccffff),
                    Role::Traffic => ("\u{e968}", 15, 0xff98b7ff),
                    _ => ("\u{e950}", 16, 0x6be1bdff),
                };
                mark(px(side), glyph, px(LOAD + 8), tone(color));
                // In the middle of what is left, so that one digit and three
                // look as even as two.
                // A speed can be much shorter, and it stays beside its picture.
                let (left, align) = match item.role {
                    Role::Traffic => (px(2 * LOAD + 16), DT_LEFT),
                    _ => (px(LOAD + 16), DT_CENTER),
                };
                text(left, 0, w - left, h, &b.label, theme.small, ink, align);
            }
            Role::Clock => text(0, 0, w, h, &b.label, theme.caption, ink, DT_CENTER),
            Role::Language => text(0, 0, w, h, &b.label, theme.badge, plain, DT_CENTER),
            Role::Desktops if w > px(60) => {
                mark(px(16), "\u{e8a9}", px(16), plain);
                text(
                    px(32),
                    0,
                    w - px(52),
                    h,
                    &b.label,
                    theme.small,
                    plain,
                    DT_LEFT,
                );
                mark(px(12), "\u{e70d}", w - px(14), tone(0xaeaeaeff));
            }
            Role::Desktops => mark(px(16), "\u{e8a9}", cx, plain),
            Role::More => text(0, 0, w, h, &b.label, theme.bold, plain, DT_CENTER),
            Role::Tray => mark(px(14), &b.label, cx, plain),
            Role::Microphone | Role::Camera => mark(px(17), &b.label, cx, tone(0xffca89ff)),
            _ => mark(px(17), &b.label, cx, plain),
        }
        if item.alert && item.role == Role::Network {
            let (x, color) = (cx + px(10), tone(0xffca89ff));
            block(x, cy, px(2), px(5), px(1), color);
            block(x, cy + px(6), px(2), px(2), px(1), color);
        }
    };
    // Every button repeats the part of the bar that it covers.
    let mut from = [POINT::default()];
    unsafe {
        if let Ok(bar) = GetParent(info.hwndItem) {
            MapWindowPoints(Some(info.hwndItem), Some(bar), &mut from);
        }
    }
    let x = from[0].x;
    let still = !(theme.contrast || focus || pressed || hot || b.active || item.open);
    BASE.with_borrow_mut(|base| match item.role {
        // The same speed of the network seldom comes again.
        Role::Cpu | Role::Gpu | Role::Memory if still => {
            let key = (item.role, b.label.clone(), (w, h), x);
            load(info.hDC, r, key, draw, base);
        }
        _ => {
            render(info.hDC, r, x, draw, base);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Controls::ODS_FOCUS;

    #[test]
    fn grounds_beside_each_other_are_equally_far_apart_all_over_the_bar() {
        use new_win::taskbar::{
            Grouping, Options,
            layout::{RULE, Words},
        };
        let words = Words {
            desktop: 32,
            time: 34,
            date: 52,
            load: 24,
            speed: 60,
            timer: 40,
            microphone: true,
            camera: true,
            bell: true,
        };
        for (cpu, gpu, more, desktops, width) in [
            (true, true, true, true, 2560),
            (true, true, false, false, 2560),
            (false, true, false, false, 1920),
            (false, false, true, true, 1920),
            (true, false, false, true, 700),
            (false, false, false, false, 900),
        ] {
            let options = Options {
                cpu,
                gpu,
                memory: more,
                network: more,
                desktops,
                grouping: Grouping::Always,
                ..Options::default()
            };
            let layout = Layout::fit(width, true, options, &[1; 12], 3, true, words);
            let sides = |slot: &Slot| {
                let inset = ground(slot.role).0;
                (slot.left + inset, slot.left + slot.width - inset)
            };
            for pair in layout.slots.windows(2) {
                let gap = sides(&pair[1]).0 - sides(&pair[0]).1;
                let roles = (pair[0].role, pair[1].role);
                match roles {
                    // A line stands between these.
                    (Role::Desktops, Role::Cpu | Role::Gpu | Role::Memory)
                    | (Role::Start, Role::App(_))
                    | (Role::Audio, Role::Clock) => assert_eq!(gap, RULE, "{roles:?} at {width}"),
                    (_, Role::Edge) => assert!(gap >= 7, "{roles:?} {gap}"),
                    // The free part of the bar.
                    (_, Role::Start)
                    | (Role::App(_) | Role::More, Role::Icon(_) | Role::Status | Role::Tray) => {
                        assert!(gap >= 10, "{roles:?} {gap}")
                    }
                    _ => assert_eq!(gap, 4, "{roles:?} at {width}"),
                }
            }
            let first = layout.slots.iter().find(|s| s.role != Role::Start);
            if cpu || gpu || more || desktops {
                assert_eq!(sides(first.unwrap()).0, 6);
            }
        }
    }

    /// The picture never moves, and the free places around the number are even.
    #[test]
    fn a_load_of_any_length_stays_even_in_the_same_place() {
        for (dpi, space) in [96, 120, 144, 168, 192]
            .into_iter()
            .flat_map(|dpi| [(dpi, ""), (dpi, "\u{a0}")])
        {
            let theme = Theme::new(dpi);
            let px = |n| pixels(n, dpi);
            let text = |label: &str| crate::ink::measure(theme.small, label).unwrap().0;
            let w = px(3 * LOAD + 16) + text(&format!("00{space}%"));
            let h = px(48);
            BASE.with_borrow_mut(|s| {
                s.glass = false;
                s.contrast = theme.contrast;
            });
            let mut pictures = Vec::new();
            for number in ["1", "9", "10", "88", "100"] {
                let label = format!("{number}{space}%");
                let around = w - px(LOAD + 16) - text(&label);
                assert!(around >= px(4), "{dpi} {label} {around}");
                let image = surface::Surface::new(w, h).unwrap();
                let info = DRAWITEMSTRUCT {
                    hDC: image.destination(),
                    rcItem: RECT {
                        right: w,
                        bottom: h,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let b = Button {
                    label,
                    ..Default::default()
                };
                button(&info, &b, &Item::new(Role::Cpu), &theme, dpi, true);
                // The columns of the picture, and the ends of the ground.
                let part = |from: i32, to: i32| -> Vec<u32> {
                    (from..to)
                        .flat_map(|x| (px(8)..h - px(8)).map(move |y| (x, y)))
                        .map(|(x, y)| image.sample(x, y))
                        .collect()
                };
                pictures.push((part(0, px(LOAD + 16)), part(w - px(3), w)));
            }
            assert!(pictures.windows(2).all(|p| p[0] == p[1]), "{dpi}");
        }
    }

    #[test]
    fn a_load_that_comes_again_is_copied_until_the_ground_is_new() {
        let theme = Theme::new(96);
        if theme.contrast {
            return;
        }
        let (w, h) = (70, 48);
        let draw = |label: &str| {
            let image = surface::Surface::new(w, h).unwrap();
            let info = DRAWITEMSTRUCT {
                hDC: image.destination(),
                rcItem: RECT {
                    right: w,
                    bottom: h,
                    ..Default::default()
                },
                ..Default::default()
            };
            let b = Button {
                label: label.into(),
                ..Default::default()
            };
            button(&info, &b, &Item::new(Role::Cpu), &theme, 96, false);
            let pixels = (0..h).flat_map(|y| (0..w).map(move |x| (x, y)));
            pixels.map(|(x, y)| image.sample(x, y)).collect::<Vec<_>>()
        };
        let known = || BASE.with_borrow(|s| s.loads.len());
        BASE.with_borrow_mut(|s| s.glass = true);
        let (one, two) = (draw("1%"), draw("2%"));
        assert_ne!(one, two);
        assert_eq!(known(), 2);
        assert_eq!((draw("1%"), draw("2%")), (one.clone(), two));
        assert_eq!(known(), 2);
        for n in 0..LOADS {
            draw(&format!("{}%", 10 + n));
        }
        assert_eq!(known(), LOADS);
        assert_eq!(draw("1%"), one);

        let image = surface::Surface::new(w, h).unwrap();
        background(HWND::default(), image.destination());
        assert_eq!(known(), 0);
        BASE.with_borrow_mut(|s| s.glass = false);
        assert_ne!(draw("1%"), one);
    }

    #[test]
    fn bar_rows_keep_the_gradient_focus_and_marker_at_five_dpi_values() {
        for dpi in [96, 120, 144, 168, 192] {
            let theme = Theme::new(dpi);
            let px = |n| pixels(n, dpi);
            let (w, h) = (px(44), px(48));
            let image = surface::Surface::new(w, h).unwrap();
            let mut info = DRAWITEMSTRUCT {
                hDC: image.destination(),
                rcItem: RECT {
                    right: w,
                    bottom: h,
                    ..Default::default()
                },
                ..Default::default()
            };
            BASE.with_borrow_mut(|s| {
                s.glass = true;
                s.contrast = theme.contrast;
            });
            let b = Button::default();
            let item = Item::new(Role::Start);
            button(&info, &b, &item, &theme, dpi, false);
            if !theme.contrast {
                assert_eq!(image.sample(0, 0), 0xff323232);
                assert_eq!(image.sample(0, h - 1), ramp(h - 1, h, true));
                // The middle of the first pane.
                let pane = image.sample(w / 2 - px(6), h / 2 - px(6));
                assert!((0xffd0_c000..0xffde_da00).contains(&pane), "{pane:x}");
                assert_ne!(image.sample(1, 1), image.sample(1, h - 1));
            }
            let b = Button {
                active: true,
                count: 3,
                ..Default::default()
            };
            let mut item = Item::new(Role::App(0));
            item.mark = Mark::Files;
            info.itemState = ODS_FOCUS;
            button(&info, &b, &item, &theme, dpi, true);
            if !theme.contrast {
                assert_eq!(
                    image.sample(w / 2, h - px(6)),
                    0xff000000 | (theme.accent.0.swap_bytes() >> 8)
                );
                assert_eq!(
                    image.sample(w / 2, px(5)),
                    0xff000000 | (theme.accent.0.swap_bytes() >> 8)
                );
                // The yellow of the folder, a gradient.
                let middle = image.sample(w / 2, h / 2);
                assert!((0xffff_c800..0xffff_d800).contains(&middle), "{middle:x}");
            }
        }
    }
}
