//! Draw only when Windows asks. The callback sees an immutable frame, never
//! the controller, so a synchronous control notification cannot alias UI state.
use super::view::{
    BACKWARD, Bounds, Control, FORWARD, Frame, Kind, PANEL, RELATED, SECONDARY, Tone,
};
use super::{material::Gradient, surface::Surface};
use crate::surface::{
    glass::{self, Pane},
    halo::{Cast, Depth},
};
use crate::theme::{Theme, accented, accented_part, corner, rgb, rgba, row, shade};
use new_win::start::menu::pixels;
use std::cell::{Cell, RefCell};
use windows::Win32::{
    Foundation::{COLORREF, HWND, LRESULT, RECT, WPARAM},
    Graphics::Gdi::*,
    UI::Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED},
    UI::WindowsAndMessaging::GetDlgItem,
};

thread_local! {
    static CANVAS: RefCell<Option<Canvas>> = const { RefCell::new(None) };
    static GHOST:RefCell<Option<Control>>=const{RefCell::new(None)};
    static TIP: RefCell<Option<(super::label::Label,i32,i32)>> = const { RefCell::new(None) };
    static HOVER: Cell<u16> = const { Cell::new(0) };
    static EDIT_FOCUS: Cell<bool> = const { Cell::new(false) };
    static KEYS: Cell<bool> = const { Cell::new(false) };
}

/// Whether the keyboard was used last. Only then a button outlines its focus.
pub fn keys(active: bool) -> bool {
    KEYS.replace(active)
}

/// Whether the search field shows that it is in use. It has the keyboard from
/// the start, but stays calm until the first key or a click in it.
pub fn lit(empty: bool) -> bool {
    EDIT_FOCUS.get() && (KEYS.get() || !empty)
}

/// Letter spacing of a name under an icon and of the search text.
const LABEL: f32 = -0.14;
const SEARCH: f32 = -0.2;

pub fn focus(active: bool) {
    EDIT_FOCUS.set(active);
}
pub fn hover(id: u16) -> u16 {
    HOVER.replace(id)
}

/// A result and its arrow light up together.
pub fn half(id: u16) -> Option<u16> {
    use super::view::{FIRST, PIN, POWER};
    let count = POWER - PIN;
    if (FIRST..FIRST + count).contains(&id) {
        Some(id - FIRST + PIN)
    } else {
        (PIN..POWER).contains(&id).then(|| id - PIN + FIRST)
    }
}

pub fn hovering_toast() -> bool {
    matches!(HOVER.get(), PANEL | super::view::UNDO)
}

pub fn clear_hover(id: u16) -> bool {
    if HOVER.get() != id {
        return false;
    }
    HOVER.set(0);
    true
}

pub fn clear() {
    GHOST.set(None);
    TIP.set(None);
    CANVAS.with_borrow_mut(|p| *p = None);
    focus(false);
    hover(0);
}

fn measure(dc: HDC, s: &str) -> i32 {
    if s.is_empty() {
        return 0;
    }
    let font = HFONT(unsafe { GetCurrentObject(dc, OBJ_FONT) }.0);
    if let Some((width, _)) = crate::ink::measure(font, s) {
        return width;
    }
    let mut size = windows::Win32::Foundation::SIZE::default();
    let text: Vec<_> = s.encode_utf16().collect();
    if unsafe { GetTextExtentPoint32W(dc, &text, &mut size).as_bool() } {
        size.cx
    } else {
        i32::MAX
    }
}

fn prepare_labels(frame: &mut Frame, theme: &Theme) {
    let dc = unsafe { CreateCompatibleDC(None) };
    if dc.is_invalid() {
        return;
    }
    let prior = unsafe { SelectObject(dc, theme.normal.into()) };
    let beside_list = frame.result.as_ref().is_some_and(|v| v.divider.is_some());
    for c in &mut frame.controls {
        let w = c.bounds.2;
        if matches!(c.kind, Kind::Tile | Kind::Group) {
            let font = if frame.appearance.large {
                theme.strong
            } else {
                theme.small
            };
            unsafe {
                SelectObject(dc, font.into());
            }
            let available = pixels(w - if c.id > PANEL { 6 } else { 8 }, frame.dpi);
            let fits = |s: &str| crate::ink::tracked(LABEL, || measure(dc, s)) <= available;
            let label = super::label::fit(&c.text, fits);
            c.hint |= label.clipped || !frame.appearance.labels;
            c.text = label.first;
            c.subtitle = label.second;
        } else if matches!(c.kind, Kind::Row | Kind::Path { .. }) {
            unsafe {
                SelectObject(dc, theme.value.into());
            }
            c.hint |= measure(dc, &c.text) > pixels(w - 56, frame.dpi);
        } else if matches!(c.kind, Kind::Catalog | Kind::Action(_)) {
            unsafe {
                SelectObject(dc, theme.note.into());
            }
            let (mut words, mut room) = (measure(dc, &c.text), w - 44);
            if c.id == super::view::ALTERNATIVE {
                unsafe { SelectObject(dc, theme.caption.into()) };
                words = words.saturating_add(measure(dc, &c.subtitle));
                room = w - 37;
            }
            c.hint |= words > pixels(room, frame.dpi);
        } else if !matches!(c.kind, Kind::Track(_)) {
            unsafe {
                SelectObject(dc, theme.strong.into());
            }
            c.hint |= matches!(
                c.kind,
                Kind::Gear | Kind::Power | Kind::Symbol | Kind::Clear | Kind::Swatch(_)
            ) || ["×", "✓", "✎", "‹", "›"].contains(&c.text.as_str())
                || measure(dc, &c.text) > pixels(w - 6, frame.dpi);
            if c.kind == Kind::Primary && beside_list || c.id == super::view::MY_FILES {
                // As wide as its words, below the middle of the icon.
                let words = measure(dc, &c.text).saturating_mul(96);
                let wide = (words.div_euclid(frame.dpi as i32) + 56).clamp(96, w.max(96));
                c.bounds.0 += (w - wide) / 2;
                c.bounds.2 = wide;
            }
            // The plate under the pointer ends as far from its words as it
            // begins before the icon.
            let after = match c.kind {
                Kind::OpenCatalog => 61,
                Kind::Back => 48,
                // The icon and the words stand in the middle.
                Kind::Web => {
                    unsafe { SelectObject(dc, theme.small.into()) };
                    22 + 2 * 14
                }
                _ => continue,
            };
            if c.bounds.2 > c.bounds.3 {
                let words = measure(dc, &c.text).saturating_mul(96);
                c.bounds.2 = w.min(after + words.div_euclid(frame.dpi as i32) + 1);
                if c.kind == Kind::Web {
                    // It ends at the right.
                    c.bounds.0 += w - c.bounds.2;
                }
            }
        }
    }
    unsafe {
        SelectObject(dc, prior);
        let _ = DeleteDC(dc);
    }
}

/// Returns the font of the search field and the final places of the controls.
pub fn install(mut frame: Frame) -> (HFONT, Vec<Bounds>) {
    let previous = CANVAS.take();
    let opacity = if frame.translucent || frame.glass.is_some() {
        frame.appearance.opacity
    } else {
        100
    };
    let system = frame.translucent;
    let mut fading = Vec::new();
    let (mut theme, buffer, gradient) = match previous {
        Some(mut old) if old.frame.dpi == frame.dpi => {
            // Keep only the old artwork. None of these items has a child
            // window, accessibility target or keyboard slot during the fade.
            if frame.pin_opacity > 0
                && !old.theme.contrast
                && old.frame.width == frame.width
                && old.frame.appearance == frame.appearance
            {
                fading = if old.frame.pin_opacity > 0 {
                    old.fading
                } else {
                    old.frame
                        .controls
                        .retain(|c| c.id < PANEL && matches!(c.kind, Kind::Tile | Kind::Group));
                    old.frame.controls
                };
            }
            let gradient = if (old.gradient.opacity, old.gradient.system) == (opacity, system) {
                old.gradient
            } else {
                Gradient::new(opacity, system)
            };
            (old.theme, old.buffer, gradient)
        }
        _ => (
            Theme::new(frame.dpi),
            RefCell::new(None),
            Gradient::new(opacity, system),
        ),
    };
    theme.set_accent(frame.appearance.color());
    prepare_labels(&mut frame, &theme);
    let places = frame.controls.iter().map(|c| c.bounds).collect();
    let font = if frame.appearance.large {
        theme.normal
    } else {
        theme.body
    };
    let shade = |l: &super::view::Overlay| {
        let p = |n| pixels(n, frame.dpi);
        let (_, _, w, h) = l.rect;
        let depth = if l.compact || l.toast {
            Depth::Window
        } else {
            Depth::Inner
        };
        let look = (depth, rgb(0x494949));
        Cast::new((p(w), p(h)), p(2 * l.radius()), look, frame.dpi)
    };
    let cast = frame.overlay.as_ref().filter(|_| !theme.contrast);
    let canvas = Canvas {
        cast: cast.map(shade),
        fading,
        theme,
        frame,
        buffer,
        gradient,
    };
    #[cfg(test)]
    check_grounds(&canvas);
    CANVAS.set(Some(canvas));
    (font, places)
}

/// Every page and every panel of the menu that a test opens is measured.
#[cfg(test)]
fn check_grounds(c: &Canvas) {
    use crate::grounds::{Ground, Role};
    let frame = &c.frame;
    let above = frame.overlay.is_some();
    let mut all = Vec::new();
    for control in frame.controls.iter().filter(|c| (c.id > PANEL) == above) {
        let role = match control.kind {
            // These draw no ground.
            Kind::Switch(_) | Kind::Swatch(_) | Kind::Slider(_) | Kind::Track(_) | Kind::Clear => {
                continue;
            }
            // A row and its arrow are one shape.
            _ => Role::Button(c.partner(control).map_or(0, |half| half.id.min(control.id))),
        };
        let (x, y, w, h) = control.bounds;
        let area = match control.kind {
            Kind::Tile | Kind::Group | Kind::Add => {
                let inset = if above { 3 } else { 4 };
                [x + inset, y + 2, w - 2 * inset, h - 4]
            }
            _ if c.in_list(control) => [x, y + 1, w, h - 2],
            _ => [x, y, w, h],
        };
        let name = format!("{} «{}»", control.id, control.name);
        all.push(Ground { name, role, area });
    }
    let mut add = |name: &str, role, (x, y, w, h): Bounds| {
        let name = name.to_owned();
        let area = [x, y, w, h];
        all.push(Ground { name, role, area });
    };
    match &frame.overlay {
        // Its buttons count from its own corner.
        Some(l) => add("the panel", Role::Page, (0, 0, l.rect.2, l.rect.3)),
        None => {
            let page = (0, 0, frame.width, frame.height);
            add("the menu", Role::Page, page);
            for track in &frame.tracks {
                add("a track", Role::Track, *track);
            }
        }
    }
    crate::grounds::check("a page of Start", &all);
}

/// Commands whose words do not fit.
#[cfg(test)]
pub fn cut_commands() -> Vec<String> {
    CANVAS.with_borrow(|state| {
        let c = state.as_ref().unwrap();
        let dc = unsafe { CreateCompatibleDC(None) };
        let words = |font: HFONT, text: &str| {
            unsafe { SelectObject(dc, font.into()) };
            measure(dc, text)
        };
        let t = &c.theme;
        let mut cut = Vec::new();
        if words(t.body, &c.frame.hint) > c.px(c.frame.explanation().2) {
            cut.push(c.frame.hint.clone());
        }
        for item in &c.frame.controls {
            let text = match item.kind {
                Kind::More => &item.subtitle,
                _ => &item.text,
            };
            let room = match item.kind {
                Kind::More => (t.note, 48),
                Kind::Primary | Kind::Danger | Kind::Calm => (t.strong, 6),
                Kind::Action(_) => (t.note, 44),
                Kind::Toggle if item.id == super::view::SORT => (t.small, 29),
                Kind::Toggle if !item.mark.is_empty() => (t.strong, 29),
                Kind::Toggle | Kind::Frame => (t.strong, 6),
                Kind::Value => (t.caption, 6),
                Kind::PowerRow => (t.strong, 42),
                Kind::Web => (t.small, 32),
                _ => continue,
            };
            if words(room.0, text) > c.px(item.bounds.2 - room.1) {
                cut.push(text.clone());
            }
        }
        unsafe {
            SelectObject(dc, GetStockObject(SYSTEM_FONT));
            let _ = DeleteDC(dc);
        }
        cut
    })
}

/// The top, the left and the width of all buttons with a frame, or of those with
/// only a sign, on the page or on the panel above it.
#[cfg(test)]
pub fn row_of(framed: bool, layer: bool) -> Vec<(i32, i32, i32)> {
    CANVAS.with_borrow(|state| {
        let frame = &state.as_ref().unwrap().frame;
        let mut row: Vec<_> = frame.controls.iter().collect();
        row.retain(|c| (c.id > PANEL) == layer);
        row.retain(|c| match c.kind {
            Kind::Frame | Kind::Primary | Kind::Danger | Kind::Calm => framed,
            Kind::Toggle if c.accent => framed,
            _ => !framed && (c.bounds.2, c.bounds.3) == (30, 30),
        });
        let mut row: Vec<_> = row.iter().map(|c| c.bounds).collect();
        row.sort_by_key(|b| (b.1, b.0));
        row.iter().map(|b| (b.1, b.0, b.2)).collect()
    })
}

/// The words on the line of the page.
#[cfg(test)]
pub fn status_line() -> String {
    CANVAS.with_borrow(|state| state.as_ref().unwrap().frame.status.clone())
}

pub fn hint_text(id: u16) -> Option<String> {
    CANVAS.with_borrow(|state| {
        let frame = &state.as_ref()?.frame;
        frame
            .controls
            .iter()
            .find(|item| item.id == id && item.hint && !item.name.is_empty())
            .filter(|_| !frame.beneath(id))
            .map(|item| item.name.clone())
    })
}

pub fn prepare_hint(text: &str, available: i32) -> Option<(i32, i32)> {
    CANVAS.with_borrow(|state| {
        let c = state.as_ref()?;
        let dpi = c.frame.dpi as i32;
        let limit = (available * 96 / dpi - 12).min(320);
        if limit < 48 {
            return None;
        }
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            return None;
        }
        let previous = unsafe { SelectObject(dc, c.theme.small.into()) };
        let label = super::label::fit(text, |s| measure(dc, s) <= c.px(limit - 24));
        let width = measure(dc, &label.first).max(measure(dc, &label.second));
        unsafe {
            SelectObject(dc, previous);
            let _ = DeleteDC(dc);
        }
        if width > c.px(limit - 24) {
            return None;
        }
        let w = ((width * 96 + dpi - 1) / dpi + 24).min(limit);
        let h = if label.second.is_empty() { 30 } else { 48 };
        TIP.set(Some((label, w, h)));
        Some((c.px(w), c.px(h)))
    })
}

pub fn ghost(id: Option<u16>) -> bool {
    let icon = CANVAS.with_borrow(|state| {
        let id = id?;
        state
            .as_ref()?
            .frame
            .controls
            .iter()
            .find(|c| c.id == id)
            .cloned()
    });
    let found = icon.is_some();
    GHOST.set(icon);
    found
}

pub fn paint_hint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = unsafe { BeginPaint(hwnd, &mut ps) };
    CANVAS.with_borrow(|state| {
        if GHOST.with_borrow(|item| {
            let (Some(c), Some(item)) = (state, item) else {
                return false;
            };
            let size = (c.px(48), c.px(48));
            let ground = Ground {
                panel: true,
                at: (0, 0),
                size,
            };
            c.render_to(dc, size, ground, false, |dc| {
                let t = &c.theme;
                let edge = t.edge(0xffffff30);
                c.box_at(dc, (0, 0, 48, 48), 12, t.fill(0), edge);
                c.pin_icon(dc, item, (8, 8, 32), t.text);
            });
            true
        }) {
            return;
        }
        TIP.with_borrow(|tip| {
            let (Some(c), Some((label, w, h))) = (state, tip) else {
                return;
            };
            let t = &c.theme;
            let fill = if t.contrast { t.footer } else { rgb(0x2f2f2f) };
            c.box_at(dc, (0, 0, *w, *h), 8, fill, t.edge(0xffffff30));
            c.text(
                dc,
                (12, 6, w - 24, 18),
                &label.first,
                t.small,
                t.text,
                DT_LEFT,
            );
            c.text(
                dc,
                (12, 24, w - 24, 18),
                &label.second,
                t.small,
                t.text,
                DT_LEFT,
            );
        })
    });
    unsafe {
        let _ = EndPaint(hwnd, &ps);
    }
}

pub fn edit_color(dc: HDC) -> isize {
    CANVAS.with_borrow(|state| {
        let Some(c) = state else { return 0 };
        unsafe {
            let ink = if c.theme.contrast {
                c.theme.text
            } else {
                rgb(0xf6f6f6)
            };
            SetTextColor(dc, ink);
            SetBkColor(dc, c.field());
            SetDCBrushColor(dc, c.beneath(c.field()));
            GetStockObject(DC_BRUSH).0 as isize
        }
    })
}

/// Paints a field aside and copies it to the screen once.
pub fn buffered(hwnd: HWND) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, SendMessageW, WM_PRINTCLIENT};
    unsafe {
        let mut r = RECT::default();
        let _ = GetClientRect(hwnd, &mut r);
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let print = |to: HDC| {
            SendMessageW(hwnd, WM_PRINTCLIENT, Some(WPARAM(to.0 as usize)), None);
        };
        if let Some(buffer) = Surface::new(r.right, r.bottom) {
            let from = buffer.destination();
            print(from);
            let _ = BitBlt(dc, 0, 0, r.right, r.bottom, Some(from), 0, 0, SRCCOPY);
        } else {
            print(dc);
        }
        let _ = EndPaint(hwnd, &ps);
    }
    LRESULT(0)
}

/// Inverting the field with this gives the caret its colour.
pub fn caret_mask() -> u32 {
    accented(0xbcb1ff) ^ 0x131313
}

pub fn field(hwnd: HWND, dc: HDC) {
    CANVAS.with_borrow(|state| {
        let mut r = RECT::default();
        if let Some(c) = state {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut r);
                SetDCBrushColor(dc, c.beneath(c.field()));
                FillRect(dc, &r, HBRUSH(GetStockObject(DC_BRUSH).0));
            }
        }
    });
}

/// The hint of an empty field, in the font of the field.
pub fn cue(hwnd: HWND, dc: HDC, text: &str) {
    use windows::Win32::UI::{
        Controls::EM_GETMARGINS,
        WindowsAndMessaging::{GetClientRect, SendMessageW, WM_GETFONT},
    };
    CANVAS.with_borrow(|state| {
        let Some(c) = state else { return };
        let mut r = RECT::default();
        unsafe {
            if GetClientRect(hwnd, &mut r).is_err() {
                return;
            }
            let font = HFONT(SendMessageW(hwnd, WM_GETFONT, None, None).0 as *mut _);
            let margins = SendMessageW(hwnd, EM_GETMARGINS, None, None).0;
            r.left += (margins & 0xffff) as i32;
            let align = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
            let ink = c.beneath(rgb(0xb8b8b8));
            let draw = || crate::ink::text(dc, r, text, font, ink, align);
            crate::ink::tracked(SEARCH, draw);
        }
    });
}

/// Makes the glass from the new picture of the desktop, for the next drawing.
pub fn renew_glass() {
    CANVAS.with_borrow(|state| {
        let _ = state.as_ref().and_then(Canvas::pane);
    });
}

/// True when the buttons of the menu are in the picture too.
pub fn background(dc: HDC, hwnd: HWND, panel: bool) -> bool {
    CANVAS.with_borrow(|state| {
        let whole = Cell::new(false);
        if let Some(canvas) = state {
            let ground = if panel {
                canvas.sheet((0, 0))
            } else {
                canvas.menu((0, -canvas.px(canvas.frame.pad)))
            };
            let size = crate::surface::whole::size(hwnd);
            canvas.render_to(dc, size, ground, false, |target| {
                if panel {
                    canvas.panel(target)
                } else {
                    canvas.paint(target);
                    whole.set(canvas.buttons(target, hwnd));
                }
            });
        }
        whole.get()
    })
}

pub fn button(info: &DRAWITEMSTRUCT) {
    CANVAS.with_borrow(|state| {
        if let Some(canvas) = state {
            let Some(c) = canvas
                .frame
                .controls
                .iter()
                .find(|c| u32::from(c.id) == info.CtlID)
            else {
                return;
            };
            let (x, y, _, _) = c.bounds;
            let at = (canvas.px(x), canvas.px(y));
            let ground = if c.id < PANEL {
                canvas.menu(at)
            } else {
                canvas.sheet(at)
            };
            let area = (
                info.rcItem.right - info.rcItem.left,
                info.rcItem.bottom - info.rcItem.top,
            );
            canvas.render_to(
                info.hDC,
                area,
                ground,
                canvas.frame.marker.faded == Some(c.id),
                |target| {
                    let mut inner = *info;
                    inner.hDC = target;
                    canvas.paint_button(&inner, c, false);
                },
            );
        }
    });
}

fn group_mark(side: i32, count: usize, index: usize) -> (i32, i32, i32) {
    // Normalized from the 32 px group mark. Scale before rounding for 48 px.
    let (x, y, size) = match (count, index) {
        (1, _) => (7000, 7000, 18000),
        (_, 0) => (2592, 3232, 15296),
        _ => (14112, 13472, 15296),
    };
    let scale = |n: i32| (n * side + 16000) / 32000;
    (scale(x), scale(y), scale(size))
}

/// What a drawing lies on, and where on it the drawing starts, in pixels.
#[derive(Clone, Copy)]
struct Ground {
    /// A panel above the menu has a gradient of its own.
    panel: bool,
    at: (i32, i32),
    size: (i32, i32),
}

/// What an item looks like in one state: the corner, the colours of the
/// design with their opacity, and the colour of the words.
struct Look(i32, u32, u32, u32);

const WORDS: u32 = 0xf2f2f2;
const SOFT: u32 = 0xdfdfdf;

struct Canvas {
    /// The shadow of the panel above the menu.
    cast: Option<Cast>,
    fading: Vec<Control>,
    gradient: Gradient,
    buffer: RefCell<Option<Surface>>,
    theme: Theme,
    frame: Frame,
}

impl Canvas {
    /// Whether the ground is ready before the drawing, so that translucent
    /// colours of the design mix with it. The glass of Windows keeps its place
    /// for the end.
    fn ready(&self, panel: bool) -> bool {
        !self.theme.contrast && (panel || !self.frame.translucent || self.gradient.opacity == 100)
    }

    /// The glass of new_win and the first point of the menu above it.
    fn pane(&self) -> Option<(Pane, (i32, i32))> {
        let (window, at) = self.frame.glass.filter(|_| self.gradient.opacity < 100)?;
        let material = super::material::glass(self.gradient.opacity);
        Some((glass::pane_for(window, material, self.frame.dpi), at))
    }

    fn menu(&self, at: (i32, i32)) -> Ground {
        Ground {
            panel: false,
            at,
            size: (self.px(self.frame.width), self.px(self.frame.height)),
        }
    }

    fn sheet(&self, at: (i32, i32)) -> Ground {
        let (_, _, w, h) = self.frame.overlay.as_ref().map_or_default(|l| l.rect);
        Ground {
            panel: true,
            at,
            size: (self.px(w), self.px(h)),
        }
    }

    fn render_to(
        &self,
        dc: HDC,
        area: (i32, i32),
        ground: Ground,
        faded: bool,
        draw: impl Fn(HDC),
    ) {
        let Ok(mut buffer) = self.buffer.try_borrow_mut() else {
            return;
        };
        let width = area.0.max(self.px(self.frame.width));
        let height = area
            .1
            .max(self.px(self.frame.height.max(self.frame.reserve_height) + self.frame.pad));
        if buffer.as_ref().is_none_or(|b| !b.fits(width, height)) {
            *buffer = Surface::new(width, height);
        }
        let Ground { panel, at, size } = ground;
        let (x, top) = at;
        let pin_rows = if !panel && area == size && at == (0, 0) {
            self.fading
                .first()
                .zip(self.fading.last())
                .map(|(first, last)| {
                    self.px(first.bounds.1)..self.px(last.bounds.1 + last.bounds.3)
                })
        } else {
            None
        };
        let overlay = self.frame.overlay.as_ref();
        let dimmed = self.frame.dimmed();
        let (modal, compact) = (dimmed.is_some(), dimmed == Some(false));
        let all = RECT {
            left: 0,
            top: 0,
            right: area.0,
            bottom: area.1,
        };
        let draw = |dc| crate::ink::together(dc, all, || draw(dc));
        let ready = self.ready(panel);
        let line = size.1 - self.px(self.frame.appearance.footer());
        let pane = if panel { None } else { self.pane() };
        let lay = |row: &mut [u32], place: (i32, i32)| {
            if panel {
                return super::material::panel(row, place, size);
            }
            let footer = place.1 >= line;
            match &pane {
                Some((pane, at)) => {
                    let above = self.gradient.above(place, size, footer);
                    pane.under(row, above, (at.0 + place.0, at.1 + place.1));
                }
                None => self.gradient.ground(row, place, size, footer),
            }
        };
        let mut below = Vec::new();
        let painted = buffer.as_mut().is_some_and(|surface| {
            if ready {
                surface.rows(area, |row, y| lay(row, (x, top + y)));
            }
            surface.draw(dc, area, draw, |row, y| {
                let place = (x, top + y);
                let ink = if pin_rows.as_ref().is_some_and(|range| range.contains(&y)) {
                    self.frame.pin_opacity
                } else {
                    255
                };
                if panel || self.theme.contrast {
                    for px in &mut *row {
                        *px |= 0xff000000;
                    }
                } else if ready {
                    // A quarter of a pin stays while it is being moved.
                    let ink = if faded { 64 } else { ink };
                    let dim = modal && (top + y < line || !compact);
                    if ink < 255 {
                        below.resize(row.len(), 0);
                        lay(&mut below, place);
                    }
                    super::material::finish(row, &below, dim, ink);
                } else {
                    if faded {
                        let base = self.theme.bg.0.swap_bytes() >> 8;
                        for pixel in row.iter_mut() {
                            let channels = |mask| ((base & mask) * 3 + (*pixel & mask)) >> 2 & mask;
                            *pixel = channels(0xff00ff) | channels(0x00ff00);
                        }
                    }
                    let dim = modal && (top + y < line || !compact);
                    self.gradient.row(row, place, size, dim, ink);
                }
                if let (Some(cast), Some(layer), false) = (&self.cast, overlay, panel) {
                    let (x, y, ..) = layer.rect;
                    cast.over(row, (place.0 - self.px(x), place.1 - self.px(y)));
                }
            })
        });
        if !painted {
            draw(dc);
        }
    }

    fn px(&self, value: i32) -> i32 {
        pixels(value, self.frame.dpi)
    }
    fn rect(&self, (x, y, w, h): Bounds) -> RECT {
        RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        }
    }
    /// A place on the menu for a drawing that starts at `from`.
    fn within(&self, area: Bounds, from: (i32, i32)) -> RECT {
        let r = self.rect(area);
        RECT {
            left: r.left - self.px(from.0),
            top: r.top - self.px(from.1),
            right: r.right - self.px(from.0),
            bottom: r.bottom - self.px(from.1),
        }
    }
    fn box_at(&self, dc: HDC, area: Bounds, radius: i32, color: COLORREF, border: COLORREF) {
        let r = self.rect(area);
        let diameter = self.px(radius * 2);
        crate::ink::framed(dc, r, diameter, color, border);
    }
    fn line(&self, dc: HDC, area: Bounds, usual: u32) {
        let color = self.theme.edge(usual);
        self.box_at(dc, area, 0, color, color);
    }
    fn text(
        &self,
        dc: HDC,
        area: Bounds,
        text: &str,
        font: HFONT,
        color: COLORREF,
        align: DRAW_TEXT_FORMAT,
    ) {
        let align = align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
        crate::ink::text(dc, self.rect(area), text, font, color, align);
    }
    /// An icon with an exact side in the middle of its place.
    fn mark(&self, dc: HDC, area: Bounds, glyph: &str, side: i32, color: COLORREF) {
        let kind = (self.theme.symbol, self.px(side));
        crate::ink::mark(dc, self.rect(area), glyph, kind, color, DT_CENTER);
    }
    /// Width of a line in logical pixels.
    fn width(&self, font: HFONT, text: &str) -> i32 {
        let dpi = self.frame.dpi as i32;
        crate::ink::measure(font, text).map_or(0, |(w, _)| (w * 96 + dpi - 1) / dpi)
    }
    /// An icon and words, together in the middle of a button.
    fn pair(&self, dc: HDC, area: Bounds, glyph: &str, text: &str, font: HFONT, color: COLORREF) {
        let (x, y, w, h) = area;
        let left = ((w - self.width(font, text) - 22) / 2).max(6);
        self.mark(dc, (x + left, y, 16, h), glyph, 16, color);
        let words = (x + left + 23, y, w - left - 26, h);
        self.text(dc, words, text, font, color, DT_LEFT);
    }
    fn icon(&self, dc: HDC, icon: &new_win::native::shell::Icon, x: i32, y: i32, side: i32) {
        if let Some(image) = crate::surface::Surface::from_icon(icon) {
            image.icon(dc, self.rect((x, y, side, side)));
        }
    }
    fn pin_icon(&self, dc: HDC, control: &Control, (x, y, side): (i32, i32, i32), color: COLORREF) {
        let t = &self.theme;
        let all = (x, y, side, side);
        // An outline is lighter than an icon in the same place.
        let outline = if side == 18 { 16 } else { side - 4 };
        if control.kind == Kind::Group {
            if t.contrast {
                self.box_at(dc, all, side / 4, t.selected, t.separator);
            } else {
                crate::ink::shell(dc, self.rect(all));
                let edge = rgba(0xffffff31);
                crate::ink::ring(dc, self.rect(all), self.px(side / 2), self.px(1), edge);
            }
            if control.preview.is_empty() {
                self.text(dc, all, "?", t.bold, t.selected_text, DT_CENTER);
            }
            for (i, (icon, mark)) in control.preview.iter().enumerate() {
                let (dx, dy, len) = group_mark(side, control.preview.len(), i);
                if let Some(icon) = icon {
                    self.icon(dc, icon, x + dx, y + dy, len);
                } else if !mark.is_empty() {
                    let color = if t.contrast {
                        t.selected_text
                    } else {
                        t.accent
                    };
                    self.mark(dc, (x + dx, y + dy, len, len), mark, len, color);
                } else if !self.frame.late {
                    self.box_at(dc, (x + dx, y + dy, len, len), 3, t.accent, t.accent);
                }
            }
        } else if control.kind == Kind::Add {
            self.box_at(dc, all, 10, t.fill(0xffffff0b), t.edge(0xffffff32));
            self.mark(dc, all, "\u{e710}", 18, color);
        } else if let Kind::Path { directory } = control.kind {
            let glyph = if directory { "\u{e8b7}" } else { "\u{e8a5}" };
            self.mark(dc, all, glyph, outline, color);
        } else if let Some(icon) = &control.icon {
            self.icon(dc, icon, x, y, side);
        } else if !control.mark.is_empty() {
            let files = match control.mark {
                "\u{e8b7}" => Some(true),
                "\u{e9d9}" => Some(false),
                _ => None,
            };
            let own = |files| crate::ink::brand(dc, self.rect(all), files);
            if t.contrast || !files.is_some_and(own) {
                let chosen = control.accent && !t.contrast;
                let color = if chosen { t.accent } else { color };
                self.mark(dc, all, control.mark, outline, color);
            }
        } else if !self.frame.late {
            self.box_at(dc, all, 6, t.selected, t.selected);
            let first = control.text.chars().next().unwrap_or('?').to_string();
            self.text(dc, all, &first, t.bold, t.selected_text, DT_CENTER);
        }
    }
    fn panel(&self, dc: HDC) {
        let Some(layer) = &self.frame.overlay else {
            return;
        };
        let saved = unsafe { SaveDC(dc) };
        let (_, _, w, h) = layer.rect;
        let t = &self.theme;
        let fill = t.fill(0);
        self.box_at(dc, (0, 0, w, h), layer.radius(), fill, t.edge(0xffffff30));
        if layer.divider > 0 {
            let side = if layer.compact { 13 } else { 12 };
            self.line(dc, (side, layer.divider, w - 2 * side, 1), 0xffffff15);
        }
        let mut controls = self.frame.controls.iter();
        if let Some(field) = controls.find(|c| c.id == super::view::INPUT) {
            let (x, y, w, _) = field.bounds;
            let area = (x - 8, y - 6, w + 16, 32);
            self.box_at(dc, area, 9, self.field(), t.edge(0xffffff28));
        }
        for (i, line) in layer.detail.iter().enumerate() {
            let top = if layer.modal { 58 } else { 51 };
            let area = (20, top + i as i32 * 20, w - 40, 20);
            self.text(dc, area, line, t.body, t.soft, DT_LEFT);
        }
        if layer.modal {
            let color = if t.contrast {
                t.text
            } else {
                rgb(accented(0xdad2ff))
            };
            self.mark(dc, (20, 21, 22, 22), layer.mark, 22, color);
        }
        // The heading of a group stands higher than the one of the history.
        let (area, font) = if layer.toast {
            ((12, 10, w - 132, 24), t.strong)
        } else if layer.modal {
            ((58, 20, w - 78, 24), t.name)
        } else if layer.divider == 44 {
            ((16, 12, w - 100, 24), t.name)
        } else {
            // Beside the close button, and beside the arrows if they are there.
            let turns = |c: &Control| matches!(c.id, BACKWARD | FORWARD);
            let end = match self.frame.controls.iter().any(turns) {
                true => 136,
                false => 66,
            };
            ((20, 18, w - end, 24), t.name)
        };
        self.text(dc, area, &layer.title, font, t.text, DT_LEFT);
        self.text(
            dc,
            // Between the arrows.
            (44, h - layer.low - 37, w - 88, 25),
            &layer.footer,
            t.small,
            t.muted,
            DT_CENTER,
        );
        unsafe {
            let _ = RestoreDC(dc, saved);
        }
    }
    /// The field for search is one colour, because the native edit is.
    /// The fields draw themselves, so they darken themselves under a panel.
    fn beneath(&self, color: COLORREF) -> COLORREF {
        let overlay = self.frame.overlay.as_ref();
        let dim = self.frame.veil.is_some() || overlay.is_some_and(|p| p.modal || p.compact);
        if self.theme.contrast || !dim {
            return color;
        }
        let mix = |shift: u32| {
            let own = color.0 >> shift & 255;
            ((own * (255 - 0x4f) + 0x0c * 0x4f) / 255) << shift
        };
        COLORREF(mix(0) | mix(8) | mix(16))
    }
    fn field(&self) -> COLORREF {
        if self.theme.contrast {
            self.theme.field
        } else {
            rgb(0x131313)
        }
    }
    fn lit(&self) -> bool {
        lit(!self.frame.query_present && !self.theme.contrast)
    }
    /// What the values of one setting lie on, for a drawing that starts at `from`.
    fn track(&self, dc: HDC, area: Bounds, from: (i32, i32)) {
        let t = &self.theme;
        let (fill, edge) = (t.fill(shade::VIEW), t.edge(shade::STATUS_LINE));
        let r = self.within(area, from);
        crate::ink::framed(dc, r, self.px(corner::BUTTON), fill, edge);
    }
    /// The whole field, for a drawing that starts at `from`.
    fn search(&self, dc: HDC, from: (i32, i32)) -> Bounds {
        let t = &self.theme;
        let (x, y, w, h) = self.frame.field();
        let radius = if self.frame.appearance.large { 13 } else { 9 };
        let r = self.within((x, y, w, h), from);
        let round = self.px(2 * radius);
        let focused = self.lit();
        let edge = match (focused, HOVER.get() == super::view::EDIT) {
            (true, _) => self.field(),
            (_, true) => t.edge(0xffffff45),
            _ => t.edge(0xffffff28),
        };
        crate::ink::framed(dc, r, round, self.field(), edge);
        if focused {
            crate::ink::ring(dc, r, round, self.px(2), t.accent);
        }
        (x, y, w, h)
    }
    fn paint(&self, dc: HDC) {
        let saved = unsafe { SaveDC(dc) };
        let f = &self.frame;
        unsafe {
            let _ = OffsetViewportOrgEx(dc, 0, self.px(f.pad), None);
        }
        let t = &self.theme;
        let (w, h) = (f.width, f.height);
        let footer = f.appearance.footer();
        if !self.ready(false) {
            self.box_at(dc, (0, 0, w, h), 0, t.bg, t.bg);
            self.box_at(dc, (0, h - footer, w, footer), 0, t.footer, t.footer);
        }
        self.line(dc, (0, h - footer, w, 1), 0xffffff13);
        // The soft outer edge of this line belongs to the window below.
        let outline = self.rect((0, 0, w, h));
        let edge = t.edge(0xffffff3a);
        crate::ink::ring(dc, outline, self.px(40), self.px(1), edge);
        if let Some(power) = f.controls.iter().find(|c| c.kind == Kind::Power) {
            self.line(dc, (w - 63, power.bounds.1 + 8, 1, 18), 0xffffff19);
        }
        if !f.title.is_empty() {
            let shield = self.gradient.shield > 0;
            let area = (25, 19, w - if shield { 190 } else { 160 }, 26);
            self.text(dc, area, &f.title, t.question, t.text, DT_LEFT);
            self.line(dc, (0, 60, w, 1), 0xffffff15);
            if shield {
                self.mark(dc, (w - 160, 19, 26, 26), "\u{ea18}", 16, t.muted);
            }
        }
        for &area in &f.lines {
            self.line(dc, area, 0xffffff15);
        }
        for &area in &f.tracks {
            self.track(dc, area, (0, 0));
        }
        for (area, label, tone) in &f.labels {
            let (font, color, align) = match tone {
                Tone::Name => (t.strong, t.text, DT_LEFT),
                Tone::Note => (t.note, t.faint, DT_LEFT),
                Tone::Value => (t.small, t.text, DT_RIGHT),
            };
            self.text(dc, *area, label, font, color, align);
        }
        if !f.hide_search {
            let (x, y, _, fh) = self.search(dc, (0, 0));
            if !f.covered {
                let color = if t.contrast {
                    t.text
                } else if self.lit() || f.query_present {
                    t.accent
                } else {
                    rgb(0xc7c7c7)
                };
                let (left, side) = if f.appearance.large {
                    (x + 15, 19)
                } else {
                    (x + 12, 16)
                };
                self.mark(dc, (left, y, side, fh), "\u{e721}", side, color);
            }
        }
        for pin in &self.fading {
            let (x, y, w, h) = pin.bounds;
            let info = DRAWITEMSTRUCT {
                hDC: dc,
                rcItem: self.rect((0, 0, w, h)),
                ..Default::default()
            };
            // Shared shapes keep the origin with which they began.
            crate::ink::settle(dc);
            unsafe {
                let state = SaveDC(dc);
                if state != 0 {
                    if OffsetViewportOrgEx(dc, self.px(x), self.px(y), None).as_bool() {
                        self.paint_button(&info, pin, true);
                    }
                    crate::ink::settle(dc);
                    let _ = RestoreDC(dc, state);
                }
            }
        }
        if let Some(card) = &f.card {
            self.card(dc, card);
        }
        if !f.empty.is_empty() {
            // The icon, the words and the explanation keep their distances.
            let top = f.middle();
            self.mark(dc, (w / 2 - 13, top + 1, 26, 26), f.sign, 26, t.accent);
            let area = (16, top + 44, w - 32, 24);
            self.text(dc, area, &f.empty, t.name, t.text, DT_CENTER);
            let area = f.explanation();
            if f.status.is_empty() || f.notice() != area {
                self.text(dc, area, &f.hint, t.body, t.faint, DT_CENTER);
            }
        }
        if let Some(view) = &f.result {
            for (area, text) in &view.headings {
                self.text(dc, *area, text, t.small, t.muted, DT_LEFT);
            }
            let split = view.divider.is_some();
            if let Some((x, top, height)) = view.divider {
                self.line(dc, (x, top, 1, height), 0xffffff19);
            }
            if let Some(item) = &view.caption {
                let (x, y, cw, ch) = item.bounds;
                if split {
                    self.pin_icon(dc, item, (x + (cw - 32) / 2, y - 45, 32), t.soft);
                    self.text(dc, item.bounds, &item.text, t.heading, t.text, DT_CENTER);
                } else {
                    self.pin_icon(dc, item, (x, y + 1, 20), t.soft);
                    let words = (x + 30, y, cw - 30, ch);
                    self.text(dc, words, &item.text, t.value, t.text, DT_LEFT);
                }
            }
            self.text(dc, view.status, &f.status, t.note, t.muted, DT_CENTER);
        } else if let Some(sort) = f.controls.iter().find(|c| c.id == super::view::SORT) {
            let area = (26, sort.bounds.1 + 3, w - 176, 22);
            self.text(dc, area, &f.status, t.heading, t.text, DT_LEFT);
        } else {
            self.text(dc, f.notice(), &f.status, t.small, t.muted, DT_CENTER);
        }
        let area = (w / 2 - 32, h - footer / 2 - 16, 64, 32);
        self.text(dc, area, &f.page, t.small, t.muted, DT_CENTER);
        crate::ink::settle(dc);
        unsafe {
            let _ = RestoreDC(dc, saved);
        }
    }
    /// Every button of the menu in its place. False when they have to be drawn
    /// one by one, because one of them or the rows behind them are fading.
    fn buttons(&self, dc: HDC, hwnd: HWND) -> bool {
        if !self.ready(false) || !self.fading.is_empty() || self.frame.marker.faded.is_some() {
            return false;
        }
        let mut controls = self.frame.controls.iter().filter(|c| c.id < PANEL);
        controls.all(|c| {
            let (x, y, w, h) = c.bounds;
            let r = self.rect((x, y + self.frame.pad, w, h));
            let child = unsafe { GetDlgItem(Some(hwnd), c.id.into()) }.unwrap_or_default();
            let info = DRAWITEMSTRUCT {
                hDC: dc,
                itemState: crate::surface::whole::state(child),
                rcItem: RECT {
                    left: 0,
                    top: 0,
                    right: r.right - r.left,
                    bottom: r.bottom - r.top,
                },
                ..Default::default()
            };
            crate::ink::piece(dc, r, || self.paint_button(&info, c, true))
        })
    }
    /// The button that copies the answer, when it stands beside it.
    fn beside(&self, card: &super::view::Card) -> Option<&Control> {
        let mut controls = self.frame.controls.iter();
        controls.find(|c| c.id == super::view::COPY && c.bounds.0 > card.plate.0)
    }
    /// The ground of the answer, for a drawing that starts at `from`.
    fn plate(&self, dc: HDC, card: &super::view::Card, from: (i32, i32)) {
        let t = &self.theme;
        let r = self.within(card.plate, from);
        let (fill, edge) = (t.fill(0xffffff08), t.edge(0xffffff17));
        crate::ink::framed(dc, r, self.px(28), fill, edge);
    }
    fn card(&self, dc: HDC, card: &super::view::Card) {
        let t = &self.theme;
        let (x, y, w, height) = card.plate;
        let beside = self.beside(card);
        self.plate(dc, card, (0, 0));
        // A sample beside both lines.
        let swatch = card.swatch.filter(|_| height >= 100);
        let aside = if swatch.is_some() { 62 } else { 0 };
        let width = beside.map_or(w - 38, |c| c.bounds.0 - x - 35) - aside;
        let length = card.value.chars().count() as i32;
        let font = if length * 21 <= width {
            t.result
        } else if length * 13 <= width {
            t.large
        } else {
            t.normal
        };
        if !card.heading.is_empty() {
            let area = (x + 9, y + 153, w - 18, 18);
            self.text(dc, area, card.heading, t.small, t.muted, DT_LEFT);
        }
        if height >= 100 {
            self.mark(dc, (x + 15, y + 16, 18, 18), card.mark, 17, t.accent);
            let area = (x + 42, y + 16, w - 62, 18);
            self.text(dc, area, &card.title, t.small, t.muted, DT_LEFT);
            let area = (x + 20 + aside, y + height - 30, w - 40 - aside, 18);
            self.text(dc, area, &card.detail, t.note, t.faint, DT_LEFT);
        }
        // On one line with its button.
        let top = beside.map_or(y + (height - 48) / 2, |c| c.bounds.1 - 8);
        if let Some([r, g, b]) = swatch {
            let fill = crate::theme::rgba(u32::from_be_bytes([r, g, b, 255]));
            let place = self.within((x + 20, y + height - 63, 48, 48), (0, 0));
            crate::ink::framed(dc, place, self.px(corner::BUTTON), fill, t.edge(0xffffff30));
        }
        let area = (x + 19 + aside, top, width, 48);
        let value = || self.text(dc, area, &card.value, font, t.text, DT_LEFT);
        if font == t.result {
            crate::ink::tracked(-1.02, value);
        } else {
            value();
        }
    }
    /// The other half of a result: a row and its arrow are two buttons.
    fn partner(&self, control: &Control) -> Option<&Control> {
        use super::view::{FIRST, PIN};
        let id = if control.text == "›" {
            control.id.checked_sub(PIN)? + FIRST
        } else {
            control.id.checked_sub(FIRST)? + PIN
        };
        let result = |c: &Control| matches!(c.kind, Kind::Row | Kind::Path { .. } | Kind::Catalog);
        self.frame.controls.iter().find(|c| {
            c.id == id
                && c.bounds.1 == control.bounds.1
                && (result(control) && c.text == "›" || result(c) && control.text == "›")
        })
    }
    /// The rows of these lists follow each other without a gap.
    fn in_list(&self, control: &Control) -> bool {
        let list = |c: &Control| matches!(c.kind, Kind::Row | Kind::Path { .. } | Kind::Action(_));
        list(control) || self.partner(control).is_some_and(list)
    }
    fn look(&self, control: &Control, pressed: bool, hot: bool, ring: bool) -> Look {
        use super::view::{COPY, COPY_NUMBER, UNDO};
        let inside = control.id > PANEL;
        let chosen = control.accent;
        let veil = match (pressed, hot) {
            (true, _) => 0xffffff0b,
            (_, true) => 0xffffff12,
            _ => 0,
        };
        let more = match (pressed, hot) {
            (true, _) => 0x0a,
            (_, true) => 0x14,
            _ => 0,
        };
        let (lit, bright) = (accented_part, accented(0xd3caff));
        let result = matches!(control.kind, Kind::Row | Kind::Path { .. } | Kind::Catalog);
        match control.kind {
            Kind::Tile | Kind::Group | Kind::Add => {
                let (fill, edge) = if pressed {
                    (0xffffff19, 0xffffff25)
                } else if chosen || ring {
                    (0xffffff0d, 0)
                } else if hot || self.frame.veil == Some(control.id) {
                    (0xffffff0d, 0xffffff17)
                } else {
                    (0, 0)
                };
                Look(if inside { 10 } else { 12 }, fill, edge, WORDS)
            }
            _ if result || self.partner(control).is_some() => match (chosen, control.bounds.3) {
                (true, 33..) => Look(10, lit(0xb4a7ff24), lit(0xc4b6ff17), WORDS),
                (true, _) => Look(7, lit(0xb9adff26), 0, WORDS),
                (_, 33..) => Look(10, veil, 0, WORDS),
                _ => Look(7, veil, 0, SOFT),
            },
            Kind::PowerRow if pressed => Look(7, 0xffffff12, 0, WORDS),
            Kind::PowerRow if hot || ring => Look(7, 0xffffff1a, 0, WORDS),
            Kind::Danger => {
                let fill = match (pressed, hot) {
                    (true, _) => 0x361b29ff,
                    (_, true) => 0x5a2a3cff,
                    _ => 0x461f2eff,
                };
                Look(8, fill, 0x925561ff, 0xffd6da)
            }
            Kind::Calm => {
                let accent = match (pressed, hot) {
                    (true, _) => 20,
                    (_, true) => 60,
                    _ => 38,
                };
                let fill = crate::ink::blend(rgb(0x1d1d1e), self.theme.accent, accent);
                Look(8, fill.0.swap_bytes() | 255, 0, WORDS)
            }
            Kind::Gear | Kind::Power if chosen => Look(7, 0xffffff18, 0xffffff17, SOFT),
            Kind::Toggle if matches!(control.id, COPY | COPY_NUMBER) => {
                let fill = match (pressed, hot) {
                    (true, _) => 0xffffff0b,
                    (_, true) => 0xffffff19,
                    _ => 0xffffff0d,
                };
                Look(8, fill, 0xffffff1c, WORDS)
            }
            Kind::Frame => {
                let fill = match (pressed, hot) {
                    (true, _) => 0xffffff0b,
                    (_, true) => 0xffffff19,
                    _ => shade::BUTTON,
                };
                Look(corner::BUTTON / 2, fill, shade::BUTTON_EDGE, WORDS)
            }
            Kind::Value if chosen => Look(corner::CELL / 2, shade::CELL, shade::CELL_EDGE, WORDS),
            Kind::Value => Look(corner::CELL / 2, veil, 0, SOFT),
            Kind::Toggle if chosen && inside => Look(8, lit(0xbdb0ff2e + more), 0, bright),
            Kind::Toggle if chosen => Look(8, lit(0xbdafff1c + more), lit(0xbdb1ff13), bright),
            Kind::OpenCatalog | Kind::Back => Look(8, veil, 0, WORDS),
            Kind::Toggle | Kind::Web => Look(8, veil, 0, SOFT),
            Kind::Side { right: true } => Look(8, veil, 0, bright),
            Kind::Switch(_) | Kind::Swatch(_) | Kind::Slider(_) | Kind::Track(_) => {
                Look(7, 0, 0, WORDS)
            }
            _ if control.id == UNDO => Look(7, veil, 0, bright),
            _ => Look(7, veil, 0, SOFT),
        }
    }
    /// `page`: what lies below the button is in the picture already.
    fn paint_button(&self, info: &DRAWITEMSTRUCT, control: &Control, page: bool) {
        let dc = info.hDC;
        let t = &self.theme;
        let saved = unsafe { SaveDC(dc) };
        let (x, y, w, h) = control.bounds;
        let all = (0, 0, w, h);
        let inside = control.id > PANEL;
        let modal = self.frame.overlay.as_ref().is_some_and(|l| l.modal);
        let focused = info.itemState.0 & ODS_FOCUS.0 != 0;
        let pressed = info.itemState.0 & ODS_SELECTED.0 != 0;
        let other = self.partner(control).map(|c| c.id);
        let hot = [Some(control.id), other].contains(&Some(HOVER.get())) && !control.disabled;
        let hot = hot && !self.frame.beneath(control.id);
        // The pointer shows by itself where it is. A question always shows
        // which answer the keyboard would give.
        let ring = focused && (KEYS.get() || modal);
        let chosen = control.accent;
        let tile = matches!(control.kind, Kind::Tile | Kind::Group | Kind::Add);
        let Look(radius, fill, edge, ink) = self.look(control, pressed, hot, ring);
        let primary = control.kind == Kind::Primary && !t.contrast;
        // What the pointer adds to something that is already coloured.
        let veil = rgba(match (pressed, hot) {
            _ if t.contrast => 0,
            (true, _) => 0x0000001a,
            (_, true) => 0xffffff26,
            _ => 0,
        });
        let color = match (control.disabled, t.contrast) {
            (true, _) => t.disabled(rgba(ink << 8 | 0x61)),
            (_, true) if chosen || pressed => t.selected_text,
            (_, true) => t.text,
            _ if primary => rgb(0x1c1c1c),
            _ => rgb(ink),
        };
        if !self.ready(inside) {
            let low = y >= self.frame.height - self.frame.appearance.footer();
            let base = if inside || low { t.footer } else { t.bg };
            crate::ink::settle(dc);
            unsafe {
                SelectObject(dc, GetStockObject(DC_BRUSH));
                SetDCBrushColor(dc, base);
                FillRect(dc, &info.rcItem, HBRUSH(GetStockObject(DC_BRUSH).0));
            }
        }
        let inset = if inside { 3 } else { 4 };
        let shape = match self.partner(control) {
            _ if tile => self.rect((inset, 2, w - 2 * inset, h - 4)),
            // Each half draws the whole shape, its own window cuts the rest.
            Some(half) => {
                let (left, width) = (x.min(half.bounds.0), w + half.bounds.2);
                self.within((left, y, width, h), (x, y))
            }
            None => self.rect(all),
        };
        let shape = if self.in_list(control) {
            row(shape, self.frame.dpi)
        } else {
            shape
        };
        if let Some(card) = self.frame.card.as_ref().filter(|_| !page && !inside) {
            self.plate(dc, card, (x, y));
        }
        if control.kind == Kind::Value && !page {
            let holds = |t: &&Bounds| t.0 <= x && t.1 <= y && x + w <= t.0 + t.2 && y <= t.1 + t.3;
            if let Some(&track) = self.frame.tracks.iter().find(holds) {
                self.track(dc, track, (x, y));
            }
        }
        if control.kind == Kind::Clear {
            if !page {
                self.search(dc, (x, y));
            }
        } else if t.contrast {
            let round = self.px(2 * radius);
            let framed = match control.kind {
                Kind::Frame | Kind::Primary | Kind::Danger | Kind::Calm => true,
                Kind::Toggle => edge != 0,
                _ => false,
            };
            if chosen || pressed {
                crate::ink::rounded(dc, shape, round, t.selected);
            } else if framed {
                crate::ink::framed(dc, shape, round, t.hover, t.edge(shade::BUTTON_EDGE));
            } else if hot {
                crate::ink::rounded(dc, shape, round, t.hover);
            }
        } else if primary {
            crate::ink::rounded(dc, shape, self.px(16), t.accent);
            crate::ink::rounded(dc, shape, self.px(16), veil);
        } else {
            crate::ink::framed(dc, shape, self.px(2 * radius), rgba(fill), rgba(edge));
        }
        if ring || tile && chosen {
            let (area, radius) = match control.kind {
                Kind::Clear => (self.rect((w / 2 - 18, h / 2 - 13, 28, 26)), 6),
                Kind::Primary => (shape, 8),
                _ => (shape, radius),
            };
            let color = if primary { t.text } else { t.accent };
            let round = self.px(2 * radius);
            if t.contrast && chosen && control.kind == Kind::Value {
                // The highlight has to be seen on both sides of its ring.
                let area = self.rect((2, 2, w - 4, h - 4));
                crate::ink::ring(dc, area, round - self.px(4), self.px(2), color);
            } else {
                crate::ink::ring(dc, area, round, self.px(2), color);
            }
        }
        match control.kind {
            Kind::Clear => {
                let ink = if t.contrast { color } else { rgb(0xd4d4d4) };
                self.mark(dc, (w / 2 - 15, 0, 22, h), "\u{ea39}", 22, ink);
            }
            Kind::Track(scroll) => {
                let (left, width, ink) = if hot || ring {
                    (4, 6, 0xffffff6b)
                } else {
                    (5, 3, 0xffffff42)
                };
                let thumb = t.edge(ink);
                self.box_at(
                    dc,
                    (left, scroll.offset, width, scroll.length),
                    2,
                    thumb,
                    thumb,
                );
            }
            Kind::Switch(on) => {
                let area = (0, 6, w - 53, 20);
                self.text(dc, area, &control.text, t.strong, color, DT_LEFT);
                let area = (0, 26, w - 53, 18);
                self.text(dc, area, &control.subtitle, t.note, t.faint, DT_LEFT);
                let (fill, edge) = if on {
                    (t.accent, t.accent)
                } else {
                    (t.fill(0xffffff12), t.edge(0xffffff45))
                };
                let track = (w - 40, 16, 32, 18);
                self.box_at(dc, track, 9, fill, edge);
                self.box_at(dc, track, 9, veil, veil);
                let knob = match (t.contrast, on) {
                    (true, true) => t.bg,
                    (true, false) => t.text,
                    (_, true) => rgb(0x222222),
                    _ => rgb(SOFT),
                };
                let left = w - if on { 23 } else { 37 };
                self.box_at(dc, (left, 19, 12, 12), 6, knob, knob);
            }
            Kind::More => {
                let area = (12, 5, w - 48, 20);
                self.text(dc, area, &control.text, t.strong, color, DT_LEFT);
                let area = (12, 25, w - 48, 18);
                self.text(dc, area, &control.subtitle, t.note, t.faint, DT_LEFT);
                self.mark(dc, (w - 24, 0, 16, h), "\u{e76c}", 14, t.muted);
            }
            Kind::Swatch(i) => {
                // The colour itself is the choice, so high contrast keeps it too.
                let color = rgb(new_win::start::appearance::ACCENTS[i as usize]);
                let line = if t.contrast { t.text } else { color };
                if hot || pressed {
                    let edge = t.edge(if pressed { 0xffffff25 } else { 0xffffff6b });
                    self.box_at(dc, (3, 3, 30, 30), 15, rgba(0), edge);
                }
                self.box_at(dc, (7, 7, 22, 22), 11, color, line);
                if chosen {
                    self.mark(dc, (7, 7, 22, 22), "\u{e73e}", 14, rgb(0x222222));
                }
            }
            Kind::Slider(value) => {
                let range = w - 32;
                let x = new_win::start::appearance::Appearance {
                    opacity: value,
                    ..Default::default()
                }
                .slider_x(16, range);
                let track = t.edge(0xffffff24);
                self.box_at(dc, (16, 14, range, 4), 2, track, track);
                let c = if control.disabled { t.muted } else { t.accent };
                if x > 16 {
                    self.box_at(dc, (16, 14, x - 16, 4), 2, c, c)
                }
                let r = 6 + i32::from(hot && !pressed);
                self.box_at(dc, (x - r, 16 - r, 2 * r, 2 * r), r, c, c);
            }
            Kind::Action(icon) if inside => {
                self.mark(dc, (9, 0, 14, h), icon, 14, t.muted);
                let words = (34, 0, w - 40, h);
                self.text(dc, words, &control.text, t.body, color, DT_LEFT);
            }
            Kind::Action(icon) if control.id == super::view::ALTERNATIVE => {
                self.mark(dc, (4, 0, 16, h), icon, 15, t.accent);
                let left = 28 + self.width(t.note, &control.text) + 5;
                let words = (28, 0, w - 32, h);
                self.text(dc, words, &control.text, t.note, t.muted, DT_LEFT);
                let words = (left, 0, w - left - 4, h);
                self.text(dc, words, &control.subtitle, t.caption, t.accent, DT_LEFT);
            }
            Kind::Action(icon) => {
                self.mark(dc, (11, 0, 16, h), icon, 16, color);
                let font = if h == 40 { t.body } else { t.note };
                self.text(dc, (36, 0, w - 44, h), &control.text, font, color, DT_LEFT);
                let tool = matches!(control.id, SECONDARY | RELATED);
                if tool && self.frame.card.is_some() {
                    self.mark(dc, (w - 23, 0, 14, h), "\u{e76c}", 14, t.muted);
                }
            }
            Kind::Primary => self.pair(dc, all, "\u{e751}", &control.text, t.strong, color),
            Kind::Web => self.pair(dc, all, "\u{e774}", &control.text, t.small, color),
            Kind::Toggle if !control.mark.is_empty() => {
                let font = if control.id == super::view::SORT {
                    t.small
                } else {
                    t.strong
                };
                self.pair(dc, all, control.mark, &control.text, font, color);
            }
            Kind::OpenCatalog | Kind::Back => {
                let home = control.kind == Kind::OpenCatalog;
                let mark = if home { "\u{f0e2}" } else { "\u{e72b}" };
                let ink = if t.contrast { color } else { t.soft };
                if w <= h {
                    self.mark(dc, all, mark, 16, ink);
                } else {
                    self.mark(dc, (12, 0, 16, h), mark, 16, ink);
                    let words = (36, 0, w - 36, h);
                    self.text(dc, words, &control.text, t.strong, color, DT_LEFT);
                    if home {
                        let left = 39 + self.width(t.strong, &control.text);
                        self.mark(dc, (left, 0, 14, h), "\u{e76c}", 14, t.muted);
                    }
                }
            }
            Kind::Gear => self.mark(dc, all, "\u{e713}", 17, color),
            Kind::Power => self.mark(dc, all, "\u{e7e8}", 18, color),
            Kind::Symbol => self.mark(dc, all, &control.text, 16, color),
            Kind::PowerRow => {
                let lit = (hot || pressed || ring) && !t.contrast;
                let mark = if lit { t.accent } else { color };
                self.mark(dc, (11, 0, 16, h), &control.subtitle, 16, mark);
                let font = if lit { t.strong } else { t.body };
                self.text(dc, (36, 0, w - 42, h), &control.text, font, color, DT_LEFT);
            }
            Kind::Side { right } => {
                let align = if right { DT_RIGHT } else { DT_LEFT };
                let words = (8, 0, w - 16, h);
                self.text(dc, words, &control.text, t.strong, color, align);
            }
            Kind::Tile | Kind::Group | Kind::Add => self.tile(dc, control, color),
            Kind::Catalog | Kind::Path { .. } | Kind::Row if h <= 38 => {
                let y = (h - 18) / 2;
                self.pin_icon(dc, control, (10, y, 18), color);
                let font = if chosen { t.small } else { t.note };
                self.text(dc, (36, y, w - 44, 18), &control.text, font, color, DT_LEFT);
            }
            Kind::Catalog | Kind::Path { .. } | Kind::Row => {
                let best = h == 53;
                let icon = if best { (13, 14, 24) } else { (10, 10, 24) };
                self.pin_icon(dc, control, icon, color);
                let (left, top) = if best { (49, 8) } else { (45, 2) };
                let words = (left, top, w - left - 7, 20);
                self.text(dc, words, &control.text, t.value, color, DT_LEFT);
                let muted = if t.contrast { color } else { t.muted };
                let words = (left, top + 20, w - left - 7, 17);
                self.text(dc, words, &control.subtitle, t.hint, muted, DT_LEFT);
            }
            Kind::Value => {
                let font = if chosen { t.caption } else { t.note };
                self.text(dc, (3, 0, w - 6, h), &control.text, font, color, DT_CENTER);
            }
            Kind::Button | Kind::Frame | Kind::Toggle | Kind::Danger | Kind::Calm => {
                let glyph = match control.text.as_str() {
                    // A small cross removes one row, the usual one closes.
                    "×" if control.id >= super::view::REMOVE => Some(("\u{e711}", 14)),
                    "×" => Some(("\u{f00a}", 17)),
                    "‹" => Some(("\u{e76b}", 15)),
                    "›" => Some(("\u{e76c}", 15)),
                    "✓" => Some(("\u{e73e}", 16)),
                    "✎" => Some(("\u{f00b}", 16)),
                    _ => None,
                };
                if let Some((glyph, side)) = glyph {
                    // The arrow of a result stands a little to the left.
                    let shift = if self.partner(control).is_some() {
                        4
                    } else {
                        0
                    };
                    // Only the best match shows its arrow all the time.
                    let own = ring || t.contrast || HOVER.get() == control.id;
                    let quiet = !own && self.partner(control).is_some();
                    if !quiet || h > 38 || chosen || hot {
                        let color = if quiet { t.muted } else { color };
                        self.mark(dc, (-shift, 0, w, h), glyph, side, color);
                    }
                } else {
                    let words = (3, 0, w - 6, h);
                    self.text(dc, words, &control.text, t.strong, color, DT_CENTER);
                }
            }
        }
        if let Some((id, after)) = self.frame.marker.insertion
            && control.id == id
        {
            let left = if after { w - 3 } else { 0 };
            let line = self.rect((left, (h - 64) / 2, 3, 64));
            crate::ink::rounded(dc, line, self.px(3), t.accent);
        }
        if self.frame.marker.merge == Some(control.id) {
            let top = if self.frame.appearance.large { 15 } else { 7 };
            let r = self.rect((w / 2 - 24, top, 48, 48));
            crate::ink::ring(dc, r, self.px(24), self.px(2), t.accent);
        }
        unsafe {
            let _ = RestoreDC(dc, saved);
        }
    }
    /// The icon and the name of a pin, of a program in a group or of «Add».
    fn tile(&self, dc: HDC, control: &Control, color: COLORREF) {
        let t = &self.theme;
        let (_, _, w, h) = control.bounds;
        let inside = control.id > PANEL;
        let look = &self.frame.appearance;
        let named = look.labels || control.kind == Kind::Add;
        let side = look.icon();
        let top = match (named, inside) {
            (false, _) => (h - side) / 2,
            (_, true) => 8,
            _ => 15,
        };
        let ink = if control.kind == Kind::Add && !t.contrast {
            t.soft
        } else {
            color
        };
        self.pin_icon(dc, control, ((w - side) / 2, top, side), ink);
        if !named {
            return;
        }
        let dual = !control.subtitle.is_empty();
        let top = match (inside, look.large, dual) {
            (true, true, true) => 60,
            (true, true, false) => 65,
            (true, false, true) => 44,
            (true, false, false) => 49,
            (false, true, true) => 66,
            (false, true, false) => 71,
            (false, false, true) => 51,
            (false, false, false) => 56,
        };
        let (font, line) = if look.large {
            (t.strong, 18)
        } else {
            (t.small, 16)
        };
        let inset = if inside { 3 } else { 4 };
        let words = |top, height| (inset, top, w - 2 * inset, height);
        let first = words(top, if dual { line } else { line + 2 });
        let second = words(top + line, line);
        crate::ink::tracked(LABEL, || {
            self.text(dc, first, &control.text, font, ink, DT_CENTER);
            self.text(dc, second, &control.subtitle, font, ink, DT_CENTER);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{appearance::Editor, view::*};
    use new_win::start::{
        menu::{Layout, Menu},
        settings::{Language, Settings},
    };
    use std::time::Instant;

    #[test]
    fn fading_tiles_are_paint_only_and_reuse_the_expanded_surface() {
        use new_win::start::{App, groups::Pin};
        for dpi in [96, 120, 144, 168, 192] {
            clear();
            let p = |v| pixels(v, dpi);
            let mut menu = Menu::new(
                Layout::fit(664, 448),
                Settings {
                    pins: vec![Pin::App(App {
                        name: "Sample".into(),
                        id: "test".into(),
                    })],
                    ..Settings::default()
                },
            );
            let mut frame = Frame::build(&menu, dpi, Notice::Idle, &Default::default());
            frame.translucent = true;
            let (x, y, w, _) = frame
                .controls
                .iter()
                .find(|c| c.id == FIRST)
                .unwrap()
                .bounds;
            let pt = (p(x + (w - 32) / 2 + 6), p(y + 22));
            install(frame);
            menu.set_query("no-such-item".into());
            let target = Surface::new(p(640), p(424)).unwrap();
            let mut buffer = None;
            let mut alpha = Vec::new();
            for (height, opacity) in [(248, 255), (344, 128), (402, 0)] {
                let mut frame = Frame::build(&menu, dpi, Notice::Idle, &Default::default());
                frame.translucent = true;
                frame.resize_search(height, opacity);
                install(frame);
                CANVAS.with_borrow(|canvas| {
                    let c = canvas.as_ref().unwrap();
                    assert!(!c.frame.controls.iter().any(|ctl| ctl.id == FIRST));
                    assert_eq!(
                        c.fading.len(),
                        usize::from(opacity > 0 && !c.theme.contrast)
                    );
                    c.render_to(
                        target.destination(),
                        (p(640), p(height)),
                        c.menu((0, 0)),
                        false,
                        |dc| c.paint(dc),
                    );
                    assert!(unsafe { GdiFlush() }.as_bool());
                    let memory = c.buffer.borrow();
                    let dib = memory.as_ref().unwrap();
                    assert!(dib.fits(p(640), p(424)));
                    let handle = dib.destination();
                    assert_eq!(*buffer.get_or_insert(handle), handle);
                    if !c.theme.contrast {
                        alpha.push(target.sample(pt.0, pt.1) >> 24);
                    }
                });
            }
            if !alpha.is_empty() {
                assert_eq!(alpha[0], 255);
                assert!(
                    alpha[0] > alpha[1] && alpha[1] > alpha[2],
                    "{dpi} DPI {alpha:?}"
                );
            }
        }
        clear();
    }

    fn one_pin(name: &str) -> Menu {
        use new_win::start::{App, groups::Pin, search::Index};
        let app = App {
            name: name.into(),
            id: "test".into(),
        };
        let pins = vec![Pin::App(app.clone())];
        let settings = Settings {
            pins,
            ..Settings::default()
        };
        let mut menu = Menu::new(Layout::fit(664, 448), settings);
        menu.replace_catalog(Index::new(vec![app]));
        menu
    }

    #[test]
    fn two_lines_of_a_name_stay_between_51_and_83() {
        // The rows with ink of the name, and the second line.
        let words = |name: &str| {
            let mut pictures = [name, "\u{a0}"].map(|name| {
                clear();
                install(Frame::build(
                    &one_pin(name),
                    96,
                    Notice::Idle,
                    &Default::default(),
                ));
                let target = Surface::new(96, 88).unwrap();
                button(&DRAWITEMSTRUCT {
                    CtlID: FIRST.into(),
                    hDC: target.destination(),
                    rcItem: RECT {
                        right: 96,
                        bottom: 88,
                        ..Default::default()
                    },
                    ..Default::default()
                });
                assert!(unsafe { GdiFlush() }.as_bool());
                let second = CANVAS.with_borrow(|c| {
                    let controls = &c.as_ref().unwrap().frame.controls;
                    let tile = controls.iter().find(|c| c.id == FIRST).unwrap();
                    tile.subtitle.clone()
                });
                (target, second)
            });
            let (blank, _) = &pictures[1];
            let differs = |x, y| pictures[0].0.sample(x, y) != blank.sample(x, y);
            let rows: Vec<_> = (47..88)
                .filter(|&y| (0..96).any(|x| differs(x, y)))
                .collect();
            let edges = (0..88).any(|y| differs(3, y) || differs(92, y));
            assert!(!edges, "{name} reaches the side");
            (
                rows[0],
                rows[rows.len() - 1],
                std::mem::take(&mut pictures[0].1),
            )
        };
        let (_, _, second) = words("Task Manager");
        assert_eq!(second, "", "one line in English");
        for name in [
            "Диспетчер завдань",
            "Щоденник р́уху й фізгруппи",
            "👩‍💻 Програма gjpqy 🎧",
            "Extraordinarily long name of a program",
        ] {
            let (top, bottom, second) = words(name);
            assert!(!second.is_empty(), "{name}");
            assert!(top >= 51 && bottom <= 82, "{name}: {top}..={bottom}");
        }
        clear();
    }

    #[test]
    fn the_marks_of_the_field_never_move() {
        // The first and the last row and column of the magnifier.
        let mark = |menu: &Menu| {
            let frame = Frame::build(menu, 96, Notice::Idle, &Default::default());
            let size = (frame.width, frame.height);
            install(frame);
            let target = Surface::new(size.0, size.1).unwrap();
            CANVAS.with_borrow(|c| {
                let c = c.as_ref().unwrap();
                c.render_to(target.destination(), size, c.menu((0, 0)), false, |dc| {
                    c.paint(dc)
                });
            });
            assert!(unsafe { GdiFlush() }.as_bool());
            let light = |x, y| (target.sample(x, y) >> 8 & 255) as i32;
            let ink = |x, y| light(x, y) - light(26, y) > 60;
            let columns = (26..54).filter(|&x| (24..48).any(|y| ink(x, y)));
            let rows = (24..48).filter(|&y| (26..54).any(|x| ink(x, y)));
            let ends = |mut i: Box<dyn Iterator<Item = i32> + '_>| (i.next(), i.last());
            (ends(Box::new(columns)), ends(Box::new(rows)))
        };
        let mut menu = one_pin("Files");
        clear();
        let rest = mark(&menu);
        assert!(rest.0.0.is_some() && rest.1.1.is_some());
        hover(EDIT);
        assert_eq!(mark(&menu), rest, "under the pointer");
        focus(true);
        keys(true);
        assert_eq!(mark(&menu), rest, "with the keyboard");
        menu.set_query("files".into());
        assert_eq!(mark(&menu), rest, "with a text");
        keys(false);
        clear();
    }

    #[test]
    fn marks_keep_the_same_order_and_diagonal_at_both_sizes() {
        assert_eq!(group_mark(32, 1, 0), (7, 7, 18));
        assert_eq!(group_mark(32, 2, 0), (3, 3, 15));
        assert_eq!(group_mark(32, 2, 1), (14, 13, 15));
        assert_eq!(group_mark(48, 2, 0), (4, 5, 23));
        assert_eq!(group_mark(48, 2, 1), (21, 20, 23));
    }

    #[test]
    fn high_contrast_shows_each_accent_in_its_own_colour() {
        let menu = Menu::new(Layout::fit(1920, 1080), Settings::default());
        let target = Surface::new(640, 512).unwrap();
        let mut frame = Frame::build(&menu, 96, Notice::Idle, &Default::default());
        Editor::new(&menu).render(&mut frame, &menu, "", Notice::Idle, false, false);
        install(frame);
        CANVAS.with_borrow_mut(|c| c.as_mut().unwrap().theme.contrast = true);
        let shown = CANVAS.with_borrow(|state| {
            let c = state.as_ref().unwrap();
            c.render_to(
                target.destination(),
                (640, 512),
                c.menu((0, 0)),
                false,
                |dc| c.paint(dc),
            );
            let swatches = c.frame.controls.iter();
            let swatches = swatches.filter(|c| matches!(c.kind, Kind::Swatch(_)));
            swatches
                .map(|control| {
                    let (_, _, w, h) = control.bounds;
                    button(&DRAWITEMSTRUCT {
                        CtlID: u32::from(control.id),
                        hDC: target.destination(),
                        rcItem: RECT {
                            left: 0,
                            top: 0,
                            right: w,
                            bottom: h,
                        },
                        ..Default::default()
                    });
                    target.sample(10, 18) & 0xffffff
                })
                .collect::<Vec<_>>()
        });
        clear();
        assert_eq!(shown, new_win::start::appearance::ACCENTS);
    }

    #[test]
    fn a_page_in_a_group_is_seen_in_a_contrast_theme() {
        use new_win::start::{
            App,
            commands::Command,
            groups::{Group, Pin},
        };
        let page = App::for_command(Command::Display).unwrap();
        let settings = Settings {
            pins: vec![Pin::Group(Group {
                id: 1,
                name: "Pages".into(),
                members: vec![page],
            })],
            ..Default::default()
        };
        let menu = Menu::new(Layout::fit(1920, 1080), settings);
        install(Frame::build(&menu, 96, Notice::Idle, &Default::default()));
        let target = Surface::new(32, 32).unwrap();
        let light = CANVAS.with_borrow_mut(|c| {
            let c = c.as_mut().unwrap();
            // Black on white with a black selection, as in one theme of Windows.
            let (black, white) = (rgb(0), rgb(0xffffff));
            let t = &mut c.theme;
            t.contrast = true;
            (t.accent, t.selected, t.selected_text) = (black, black, white);
            let mut group = c.frame.controls.iter().filter(|c| c.kind == Kind::Group);
            c.pin_icon(
                target.destination(),
                group.next().unwrap(),
                (0, 0, 32),
                black,
            );
            crate::ink::settle(target.destination());
            let inner = (7..25).flat_map(|y| (7..25).map(move |x| (x, y)));
            inner
                .filter(|&(x, y)| target.sample(x, y) & 255 > 200)
                .count()
        });
        clear();
        assert!(light > 8, "{light}");
    }

    #[test]
    fn the_sentence_of_an_empty_page_is_whole_in_a_narrow_menu() {
        for width in [320, 375, 376, 640] {
            for language in [Language::Ukrainian, Language::English] {
                // While the folders are saved nothing is said about them.
                for notice in [Notice::Idle, Notice::Saving] {
                    let mut menu = Menu::new(Layout::fit(width + 24, 448), Settings::default());
                    menu.settings.language = language;
                    menu.set_query("orbit_export_v9".into());
                    let frame = Frame::build(&menu, 96, notice, &Default::default());
                    assert!(!frame.hint.is_empty());
                    install(frame);
                    let cut = cut_commands();
                    assert!(cut.is_empty(), "{width}: {cut:?}");
                }
            }
        }
        clear();
    }

    #[test]
    fn a_suggestion_that_is_cut_has_a_hint() {
        use new_win::start::{App, search::Index};
        for (name, query, cut) in [
            ("Planet", "planat", false),
            (
                "Planet Observatory Control Centre and Archive",
                "planat",
                true,
            ),
        ] {
            let mut menu = Menu::new(Layout::fit(664, 448), Settings::default());
            menu.replace_catalog(Index::new(vec![App {
                id: "planet".into(),
                name: name.into(),
            }]));
            menu.set_query(query.into());
            install(Frame::build(&menu, 96, Notice::Idle, &Default::default()));
            let hint = hint_text(ALTERNATIVE);
            assert_eq!(hint, cut.then(|| format!("Did you mean · {name}")));
        }
        clear();
    }

    #[test]
    fn a_value_drawn_alone_keeps_the_ground_of_its_row() {
        let menu = Menu::new(Layout::fit(1920, 1080), Settings::default());
        for dpi in [96, 120, 144, 168, 192] {
            let p = |v| pixels(v, dpi);
            let page = Surface::new(p(640), p(512)).unwrap();
            let alone = Surface::new(p(100), p(40)).unwrap();
            let mut frame = Frame::build(&menu, dpi, Notice::Idle, &Default::default());
            Editor::new(&menu).render(&mut frame, &menu, "", Notice::Idle, false, false);
            install(frame);
            CANVAS.with_borrow(|state| {
                let c = state.as_ref().unwrap();
                let area = (p(640), p(512));
                c.render_to(page.destination(), area, c.menu((0, 0)), false, |dc| {
                    c.paint(dc)
                });
                let values = c.frame.controls.iter().filter(|c| c.kind == Kind::Value);
                let mut seen = 0;
                for control in values.filter(|c| !c.accent) {
                    let (x, y, w, h) = control.bounds;
                    button(&DRAWITEMSTRUCT {
                        CtlID: u32::from(control.id),
                        hDC: alone.destination(),
                        rcItem: RECT {
                            left: 0,
                            top: 0,
                            right: p(w),
                            bottom: p(h),
                        },
                        ..Default::default()
                    });
                    assert!(unsafe { GdiFlush() }.as_bool());
                    for (dx, dy) in [(2, 2), (w - 3, 2), (2, h - 3), (w - 3, h - 3)] {
                        let whole = page.sample(p(x) + p(dx), p(y) + p(dy));
                        assert_eq!(alone.sample(p(dx), p(dy)), whole, "{dpi} DPI {dx},{dy}");
                    }
                    seen += 1;
                }
                assert_eq!(seen, 2);
            });
            clear();
        }
    }

    #[test]
    fn draw_only_into_memory_at_five_scales() {
        let menu = Menu::new(Layout::fit(1920, 1080), Settings::default());
        for dpi in [96, 120, 144, 168, 192] {
            let p = |v| pixels(v, dpi);
            let area = (p(640), p(512));
            let target = Surface::new(area.0, area.1).unwrap();
            let mut frame = Frame::build(&menu, dpi, Notice::Idle, &Default::default());
            Editor::new(&menu).render(&mut frame, &menu, "", Notice::Idle, false, true);
            frame.translucent = true;
            install(frame);
            CANVAS.with_borrow(|state| {
                let c = state.as_ref().unwrap();
                let first = Instant::now();
                c.render_to(target.destination(), area, c.menu((0, 0)), false, |dc| {
                    c.paint(dc)
                });
                let elapsed = first.elapsed();
                let mut stats = Vec::with_capacity(9);
                for _ in 0..9 {
                    let start = Instant::now();
                    c.render_to(target.destination(), area, c.menu((0, 0)), false, |dc| {
                        c.paint(dc)
                    });
                    assert!(unsafe { GdiFlush() }.as_bool());
                    stats.push(start.elapsed());
                }
                stats.sort();
                let sample = target.sample(p(5), p(70));
                if !c.theme.contrast {
                    assert!((1..255).contains(&(sample >> 24)), "{sample:08x}");
                }
                let bits = c.buffer.borrow().as_ref().unwrap().destination();
                for control in &c.frame.controls {
                    let (_, _, w, h) = control.bounds;
                    let info = DRAWITEMSTRUCT {
                        CtlID: u32::from(control.id),
                        hDC: target.destination(),
                        rcItem: RECT {
                            left: 0,
                            top: 0,
                            right: p(w),
                            bottom: p(h),
                        },
                        ..Default::default()
                    };
                    button(&info);
                    assert_ne!(target.sample(p(w / 2), p(h / 2)) >> 24, 0, "{}", control.id);
                    assert_eq!(c.buffer.borrow().as_ref().unwrap().destination(), bits);
                }
                eprintln!(
                    "DPI {dpi}: {elapsed:?}, median {:?}, {} KiB",
                    stats[4],
                    area.0 * area.1 / 256
                );
            });
            clear();
        }
    }
}
