use super::*;
use crate::{
    surface::{
        self,
        glass::{self, Fine},
    },
    theme::{self, Theme, accented, accented_part, corner, rgb, shade, size},
    workspace::{
        bar::paint::{Mark, brand},
        controls, window,
    },
};
use new_win::native::local::image::covers;
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::LazyLock};
use windows::Win32::UI::Controls::{ODS_DISABLED, ODS_FLAGS, ODS_FOCUS, ODS_SELECTED};

/// Nothing at all, for `ink`.
const CLEAR: u32 = 0xffffff00;
#[derive(Default)]
struct Frame {
    window: HWND,
    area: Option<Area>,
    parts: Parts,
    title: String,
    maximized: bool,
    /// Windows puts the glass below the pixels that let light through.
    glass: bool,
    /// The glass of new_win is a part of the ground.
    own: bool,
    /// The point of the screen where the painted glass begins.
    at: (i32, i32),
    dpi: u32,
    files: bool,
    positions: HashMap<u16, RECT>,
    labels: HashMap<u16, Text>,
    fields: Vec<(u16, [i32; 4], &'static str)>,
    rules: Vec<[i32; 4]>,
    well: Option<[i32; 4]>,
    strip: Option<([i32; 4], &'static str)>,
    task: Option<Task>,
    panes: Vec<Pane>,
    veil: bool,
    layers: HashMap<u16, Layer>,
}

/// All that the picture of a control depends on beside its size and ground.
#[derive(PartialEq)]
enum Look {
    Text(Text, Option<RECT>, String),
    Button(Face, State, String, String, usize, Option<u32>, bool),
}

/// What the display shows of a control: its place in the layout and its look.
#[derive(PartialEq)]
pub(in crate::workspace) struct Seen(RECT, Look);

/// A control without its ground, once it was the same for two sizes of the window.
struct Layer {
    size: (i32, i32),
    look: Look,
    image: Option<Rc<surface::Surface>>,
}
/// The strip of running work, and its track with the finished part.
type Task = ([i32; 4], Option<([i32; 4], i32)>);
/// The place of a pane and whether it is the one in use.
type Pane = ([i32; 4], bool);
/// All that the ground of the window is drawn from, and what it lets through.
#[derive(PartialEq)]
pub(in crate::workspace) struct Base {
    area: Option<Area>,
    parts: Parts,
    title: String,
    flags: [bool; 4],
    at: (i32, i32),
    dpi: u32,
    fields: Vec<(u16, [i32; 4], &'static str)>,
    rules: Vec<[i32; 4]>,
    well: Option<[i32; 4]>,
    strip: Option<([i32; 4], &'static str)>,
    task: Option<Task>,
    panes: Vec<Pane>,
    /// The field with the keyboard has another frame.
    focus: Option<u16>,
    pane: Option<glass::Pane>,
}

/// None below a card, where the rest of the page is a still.
pub(in crate::workspace) fn base() -> Option<Base> {
    let focus = focused();
    FRAME.with_borrow(|f| {
        (!f.veil).then(|| Base {
            area: f.area,
            parts: f.parts,
            title: f.title.clone(),
            flags: [f.maximized, f.glass, f.own, f.files],
            at: f.at,
            dpi: f.dpi,
            fields: f.fields.clone(),
            rules: f.rules.clone(),
            well: f.well,
            strip: f.strip,
            task: f.task,
            panes: f.panes.clone(),
            focus: f.fields.iter().map(|v| v.0).find(|id| *id == focus),
            pane: f.own.then(|| glass::pane_for(f.window, GLASS, f.dpi)),
        })
    })
}

fn focused() -> u16 {
    unsafe { GetDlgCtrlID(windows::Win32::UI::Input::KeyboardAndMouse::GetFocus()) as u16 }
}

thread_local! {static FRAME:RefCell<Frame>=RefCell::default();}
pub fn reset() {
    FRAME.set(Frame::default())
}
/// The theme may be another one, or the border was let go. A kept picture can
/// be one step of a colour away, so its control is drawn once more.
pub(super) fn forget_layers(hwnd: HWND) {
    let layers = FRAME.with_borrow_mut(|f| std::mem::take(&mut f.layers));
    for (id, _) in layers.iter().filter(|(_, layer)| layer.image.is_some()) {
        if let Ok(child) = unsafe { GetDlgItem(Some(hwnd), i32::from(*id)) } {
            let _ = unsafe { InvalidateRect(Some(child), None, false) };
        }
    }
}
pub fn configure(win: &Window) {
    forget_layers(win.handle);
    let (wanted, system) = win.glass();
    let glass = surface::backdrop(win.handle, system);
    let at = window::corner(win.handle);
    let own = wanted && !glass;
    surface::live::follow(win.handle, window::GLASS_CHANGED, own);
    FRAME.with_borrow_mut(|f| {
        f.window = win.handle;
        f.glass = glass;
        f.own = own;
        f.at = at;
        f.dpi = win.dpi();
        f.files = win.surface == Surface::Files;
        f.area = None;
    })
}
/// Where the window is or will be next, for all that is painted from now on.
pub fn stands(at: (i32, i32)) {
    FRAME.with_borrow_mut(|f| f.at = at);
}
/// The glass of new_win around the work area of this window.
pub(super) struct Ground {
    pub at: (i32, i32),
    area: Area,
    size: (i32, i32),
    dpi: u32,
    pane: glass::Pane,
}
/// None when the window has no such glass.
pub(super) fn ground<T>(work: impl FnOnce(&Ground) -> T) -> Option<T> {
    let ground = FRAME.with_borrow(|f| {
        // Under a card the rest of the window is a still.
        if !f.own || f.maximized || f.veil {
            return None;
        }
        let area = f.area?;
        Some(Ground {
            at: f.at,
            area,
            size: (pixels(area.w, f.dpi), pixels(area.h, f.dpi)),
            dpi: f.dpi,
            pane: glass::pane_for(f.window, GLASS, f.dpi),
        })
    });
    ground.as_ref().map(work)
}
impl Ground {
    /// Everything that is not the page.
    pub fn strips(&self) -> [RECT; 4] {
        let open = opening(self.area, self.dpi);
        let (right, bottom) = self.size;
        let row = |top, bottom| RECT {
            left: 0,
            top,
            right,
            bottom,
        };
        let side = |left, right| RECT {
            left,
            right,
            ..open
        };
        [
            row(0, open.top),
            side(0, open.left),
            side(open.right, right),
            row(open.bottom, bottom),
        ]
    }
    /// The page and the line around the window let no light through.
    pub fn solid(&self, (x, y): (i32, i32), color: u32) -> bool {
        let line = OUTLINE.0.swap_bytes() >> 8;
        let page = work_area(self.area, self.dpi);
        let round = pixels(corner::WORK, self.dpi) / 2;
        let out = |v: i32, from: i32, to: i32| (from + round - v).max(v + 1 + round - to).max(0);
        let (across, down) = (out(x, page.left, page.right), out(y, page.top, page.bottom));
        color & 0xffffff == line || across * across + down * down <= round * round
    }
    pub fn tint(&self, (x, y): (i32, i32)) -> impl Iterator<Item = Fine> {
        slope(self.size, x, y).map(|n| TINT[n])
    }
    /// The row begins at the point of the window.
    pub fn glass(
        &self,
        row: &mut [u32],
        above: impl IntoIterator<Item = Fine>,
        (x, y): (i32, i32),
    ) {
        self.pane.under(row, above, (self.at.0 + x, self.at.1 + y));
    }
}
/// What lies on everything around a card.
const VEIL: u32 = 0xff090909;
fn dim(below: u32) -> u32 {
    let mix = |shift: u32| {
        let part = |color: u32| color >> shift & 255;
        ((part(below) * 102 + part(VEIL) * 153 + 127) / 255) << shift
    };
    mix(24) | mix(16) | mix(8) | mix(0)
}
/// The halo gets as dark as the window that is on the display.
pub fn shade(hwnd: HWND) {
    use surface::halo::{Shade, Under};
    let shade = FRAME.with_borrow(|f| f.veil).then_some(Shade {
        over: rgb(VEIL & 0xffffff),
        share: 153,
        to: i32::MAX,
    });
    surface::halo::shade(hwnd, Under::Card, shade);
}

/// The window as it looks now, for the ground under a card: as dark as the
/// title bar above it. `shown` takes the pixels from the display, otherwise
/// all controls are drawn once more.
pub(in crate::workspace) fn still(win: &Window, shown: bool) -> Option<surface::Surface> {
    let hwnd = win.handle;
    let all = window::client(hwnd);
    let size = (all.right, all.bottom);
    let mut image = surface::Surface::new(size.0, size.1)?;
    if shown {
        unsafe {
            // A control that still waits for its turn is blank there.
            let now = RDW_UPDATENOW | RDW_ALLCHILDREN;
            let _ = RedrawWindow(Some(hwnd), None, None, now);
            let from = GetDCEx(Some(hwnd), None, DCX_CACHE);
            let dc = image.destination();
            let copied = BitBlt(dc, 0, 0, size.0, size.1, Some(from), 0, 0, SRCCOPY);
            ReleaseDC(Some(hwnd), from);
            copied.ok()?;
        }
    } else {
        win.print_aside(image.destination());
    }
    darken(&mut image);
    Some(image)
}

fn darken(image: &mut surface::Surface) {
    for cell in image.pixels_mut() {
        *cell = dim(*cell | 0xff000000);
    }
}

/// A finished page, as dark as it is around a card.
pub(in crate::workspace) fn dimmed(page: HDC, (w, h): (i32, i32)) -> Option<surface::Surface> {
    let mut image = surface::Surface::new(w, h)?;
    unsafe { BitBlt(image.destination(), 0, 0, w, h, Some(page), 0, 0, SRCCOPY) }.ok()?;
    darken(&mut image);
    Some(image)
}

/// Lays the shadow of a card on that picture.
pub(in crate::workspace) fn cast(image: &mut surface::Surface, card: RECT, dpi: u32) -> Option<()> {
    let (_, w, h) = image.pixels();
    let shape = surface::halo::Shape {
        area: card,
        diameter: pixels(corner::SHEET, dpi),
    };
    let shadow = surface::halo::shadow((w as i32, h as i32), shape, dpi)?;
    let (shadow, ..) = shadow.pixels();
    for (cell, over) in image.pixels_mut().iter_mut().zip(shadow) {
        let below = *cell;
        let clear = 255 - (over >> 24);
        let mix = |shift: u32| {
            (((below >> shift & 255) * clear + 127) / 255 + (over >> shift & 255)) << shift
        };
        *cell = 0xff000000 | mix(16) | mix(8) | mix(0);
    }
    Some(())
}

/// The line around the window. The halo draws its soft half, so both have to
/// be of one colour.
const OUTLINE: COLORREF = rgb(0x474747);

/// No frame at all, while the content fills the screen.
pub(super) fn without(win: &Window) {
    // No real width is 0, so the next frame gives the window its shape back.
    FRAME.with_borrow_mut(|f| {
        if let Some(area) = &mut f.area {
            area.w = 0;
        }
    });
    surface::live::around([0; 4]);
    // The outline changes together with the size.
    if !window::ahead() {
        surface::halo::clear(win.handle);
    }
}
pub(super) fn layout(win: &Window, area: Area, parts: Parts, title: &str, maximized: bool) {
    let resize = FRAME.with_borrow_mut(|f| {
        let resize = f.area != Some(area) || f.maximized != maximized;
        f.area = Some(area);
        f.parts = parts;
        f.title = title.into();
        f.maximized = maximized;
        f.fields.clear();
        f.rules.clear();
        f.well = None;
        f.strip = None;
        f.task = None;
        f.panes.clear();
        f.veil = false;
        resize
    });
    if resize {
        let dpi = win.dpi();
        let open = opening(area, dpi);
        let (right, bottom) = (pixels(area.w, dpi), pixels(area.h, dpi));
        surface::live::around([
            open.left,
            open.top,
            right - open.right,
            bottom - open.bottom,
        ]);
        if window::ahead() {
            // The outline changes together with the size.
            if let Some(round) = clip(win.handle) {
                surface::halo::prepare(win.handle, &[round]);
            }
        } else {
            reshape(win.handle);
        }
    }
    let _ = unsafe { InvalidateRect(Some(win.handle), None, true) };
}

/// The round outline. A maximised window and a full screen have none.
pub fn clip(hwnd: HWND) -> Option<surface::halo::Shape> {
    let maximized = unsafe { IsZoomed(hwnd) }.as_bool();
    (!maximized && !window::full()).then(|| surface::halo::Shape {
        area: window::client(hwnd),
        diameter: pixels(38, crate::theme::dpi(hwnd)),
    })
}

pub fn reshape(hwnd: HWND) {
    let look = (!controls::high_contrast()).then_some((surface::halo::Depth::Window, OUTLINE));
    match clip(hwnd) {
        Some(round) => surface::halo::shape(hwnd, &[round], look),
        None => surface::halo::clear(hwnd),
    }
}

/// Where the track of the switch of this page is.
#[cfg(test)]
pub fn well() -> Option<[i32; 4]> {
    FRAME.with_borrow(|f| f.well)
}

impl Window {
    pub fn lettering(&self, id: u16, kind: Text) {
        let old = FRAME.with_borrow_mut(|f| f.labels.insert(id, kind));
        if old.unwrap_or_default() != kind {
            self.repaint(id);
        }
    }
    /// Lines and a view switch field painted behind the controls.
    /// The next frame starts without them.
    pub fn rule(&self, area: [i32; 4]) {
        // A line drawn twice is brighter than the others.
        FRAME.with_borrow_mut(|f| {
            if !f.rules.contains(&area) {
                f.rules.push(area)
            }
        });
        self.redraw(area);
    }
    pub fn well(&self, area: [i32; 4]) {
        FRAME.with_borrow_mut(|f| f.well = Some(area));
        self.redraw(area);
    }
    /// Hiding a control can paint a freshly reset frame too early, without
    /// what is added to it later.
    fn redraw(&self, area: [i32; 4]) {
        unsafe {
            let _ = InvalidateRect(Some(self.handle), Some(&rect(self.dpi(), area)), true);
        }
    }
    /// A card is open over the page, and everything else is darker.
    pub fn veil(&self) {
        FRAME.with_borrow_mut(|f| f.veil = true);
        self.redraw([0, 0, self.size().0, 54]);
    }
    /// An amber note across the page with a mark at its beginning.
    pub fn strip(&self, area: [i32; 4], mark: &'static str) {
        FRAME.with_borrow_mut(|f| f.strip = Some((area, mark)));
        self.redraw(area);
    }
    /// Work that goes on while the page is used.
    pub fn task(&self, area: [i32; 4], track: Option<([i32; 4], i32)>) {
        let old = FRAME.with_borrow_mut(|f| f.task.replace((area, track)));
        for area in old.map(|old| old.0).into_iter().chain([area]) {
            self.redraw(area);
        }
    }
    /// Every pane has a frame with an address in it. The one in use has the
    /// controls of its address over it, the others a single button.
    pub fn panes(&self, panes: Vec<([i32; 4], bool)>) {
        let old = FRAME.with_borrow_mut(|f| std::mem::replace(&mut f.panes, panes.clone()));
        if old == panes {
            return;
        }
        for (area, _) in old.into_iter().chain(panes) {
            self.redraw(area);
        }
    }
    pub fn field(&self, id: u16, rect: [i32; 4], mark: &'static str) {
        self.field_with_inset(id, rect, mark, 5);
    }
    pub fn field_with_inset(&self, id: u16, bounds: [i32; 4], mark: &'static str, right: i32) {
        let [x, y, w, h] = bounds;
        // A local pane resize does not rebuild the whole window frame.
        // Erase the old outline and repaint the new one outside the edit.
        // Hiding a sibling can erase a freshly reset frame before this
        // field is registered. Always invalidate the new outline.
        let dpi = self.dpi();
        let old = record_field(id, bounds, mark);
        for area in old.into_iter().chain([bounds]) {
            unsafe {
                let _ = InvalidateRect(Some(self.handle), Some(&rect(dpi, area)), true);
            }
        }
        let left = if mark.is_empty() { 3 } else { 31 };
        controls::note(self.child(id));
        self.place(
            id,
            x + left,
            y + (h - 18) / 2,
            (w - left - right).max(1),
            18,
        );
    }
}
/// The field with a point of the window in its frame.
pub fn field_at(hwnd: HWND, at: POINT) -> Option<HWND> {
    FRAME.with(|f| {
        let f = f.try_borrow().ok()?;
        let dpi = crate::theme::dpi(hwnd);
        let ids = f.fields.iter().filter(|(_, area, _)| {
            let r = rect(dpi, *area);
            (r.left..r.right).contains(&at.x) && (r.top..r.bottom).contains(&at.y)
        });
        let mut children = ids.filter_map(|(id, ..)| {
            let child = unsafe { GetDlgItem(Some(hwnd), i32::from(*id)) }.ok()?;
            let ready = unsafe {
                IsWindowVisible(child).as_bool()
                    && windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(child).as_bool()
            };
            ready.then_some(child)
        });
        children.next_back()
    })
}
fn record_field(id: u16, bounds: [i32; 4], mark: &'static str) -> Option<[i32; 4]> {
    FRAME.with_borrow_mut(|f| {
        let field = (id, bounds, mark);
        if let Some(old) = f.fields.iter_mut().find(|v| v.0 == id) {
            return (*old != field).then(|| std::mem::replace(old, field).1);
        }
        f.fields.push(field);
        None
    })
}
// SetWindowPos may keep the old pixels, although another label was drawn
// over them in the meantime. Redraw whatever moves or changes its size.
pub fn position(id: u16, r: RECT) -> bool {
    FRAME.with_borrow_mut(|f| {
        let old = f.positions.insert(id, r);
        old.is_some_and(|old| old != r) && (f.labels.contains_key(&id) || controls::is_button(id))
    })
}

/// A note with a button over its right end: what it lies on, its fill, its
/// edge and the colour of its mark.
struct Note {
    side: bool,
    fill: u32,
    edge: u32,
    mark: u32,
}
const fn note(side: bool, fill: u32, edge: u32, mark: u32) -> Note {
    Note {
        side,
        fill,
        edge,
        mark,
    }
}
const STRIP: Note = note(false, 0xffc87908, 0xffc78b20, 0xffca89);
fn task() -> Note {
    lit(note(false, 0xb19bff14, 0xae99ff24, theme::LAVENDER))
}

/// A note in the accent colour.
fn lit(note: Note) -> Note {
    Note {
        fill: accented_part(note.fill),
        edge: accented_part(note.edge),
        mark: accented(note.mark),
        ..note
    }
}

fn state(free: bool) -> Note {
    if free {
        note(true, 0x66fcca0c, 0x56ccae30, 0x6be1bd)
    } else {
        let task = task();
        note(true, task.fill, task.edge, 0xffca89)
    }
}

fn offer(look: Offer) -> Note {
    match look {
        Offer::Recycled => note(false, 0xff65752b, 0xff929d44, 0xff96a0),
        Offer::Renamed => note(false, 0x6be1bd22, 0x6be1bd3a, 0x6be1bd),
        Offer::Label => lit(note(false, 0xbdb0ff22, 0xbdb0ff3a, theme::LAVENDER)),
    }
}

impl Note {
    /// The colour below a part of the note, for a control inside it.
    fn ground(&self, dc: HDC, r: RECT, t: &Theme) {
        block(dc, r, 0, if self.side { t.side } else { t.panel });
        block(dc, r, 0, t.fill(self.fill));
    }
    fn draw(&self, dc: HDC, r: RECT, d: i32, t: &Theme) {
        crate::ink::framed(dc, r, d, t.fill(self.fill), t.edge(self.edge));
    }
}

/// A colour of the design, or the one that Windows has for high contrast.
fn pick(t: &Theme, usual: u32, contrast: COLORREF) -> COLORREF {
    if t.contrast { contrast } else { rgb(usual) }
}

/// The round mark of a label.
fn circle(dc: HDC, rc: RECT, x: i32, dpi: u32, color: COLORREF) {
    let side = pixels(7, dpi);
    let top = (rc.top + rc.bottom - side) / 2;
    let dot = RECT {
        left: x,
        top,
        right: x + side,
        bottom: top + side,
    };
    block(dc, dot, side, color);
}

/// An icon with an exact side in the middle of an area.
fn sign(dc: HDC, r: RECT, glyph: &str, side: i32, t: &Theme, color: COLORREF) {
    crate::ink::mark(dc, r, glyph, (t.symbol, side), color, DT_CENTER);
}
fn gradient(n: u32, glass: bool) -> u32 {
    let mix = |a: u32, b: u32| (a * (1024 - n) + b * n + 512) / 1024;
    let a = if glass { mix(161, 180) } else { 255 };
    let guard = ((255 - a) * 166 + 127) / 255;
    let grey = (mix(38, 22) * a + 13 * guard + 127) / 255;
    ((a + guard) << 24) | (grey * 0x010101)
}

/// The same colours for the glass of new_win, which is dark enough itself.
pub(super) fn tint(n: u32) -> Fine {
    glass::grey([38.0, 161.0], [22.0, 180.0], n as f32 / 1024.0)
}

const GLASS: glass::Material = glass::Material {
    blur: 39,
    shade: 191,
    stop: [38, 38, 38],
    alpha: 161,
    text: [174, 174, 174],
};

/// The same for all steps: opaque and for the glass of Windows.
static GRADIENT: LazyLock<[Vec<u32>; 2]> =
    LazyLock::new(|| [false, true].map(|glass| (0..=1024).map(|n| gradient(n, glass)).collect()));
static TINT: LazyLock<Vec<Fine>> = LazyLock::new(|| (0..=1024).map(tint).collect());

pub(in crate::workspace) fn panel(t: &Theme) -> COLORREF {
    t.panel
}
/// A hidden part stays hidden in high contrast too.
fn outline(t: &Theme, usual: u32) -> COLORREF {
    if usual & 255 == 0 {
        crate::theme::rgba(usual)
    } else {
        t.edge(usual)
    }
}
pub(in crate::workspace) fn block(dc: HDC, r: RECT, d: i32, color: COLORREF) {
    if r.right <= r.left || r.bottom <= r.top {
        return;
    }
    crate::ink::rounded(dc, r, d, color);
}
fn work_area(a: Area, dpi: u32) -> RECT {
    rect(dpi, [a.x, 54, a.width, a.h - 64])
}

/// The steps of the gradient from a point of the window to the right.
fn slope((width, height): (i32, i32), x: i32, y: i32) -> impl Iterator<Item = usize> {
    let step = (430i64 << 16) / i64::from(width.max(1));
    let y = 594 * y.clamp(0, height) / height.max(1);
    (i64::from(x.max(0))..).map(move |x| (y + ((step * x) >> 16) as i32).min(1024) as usize)
}

/// The part of the work area without its corners. No glass can be seen there.
fn opening(a: Area, dpi: u32) -> RECT {
    inset(work_area(a, dpi), pixels(corner::WORK, dpi) / 2)
}

/// Where the work area is for a control at `r` that lies on its round corner.
fn corner_of(a: Area, r: RECT, dpi: u32) -> Option<RECT> {
    let (work, round) = (work_area(a, dpi), pixels(corner::WORK, dpi) / 2);
    let across = r.left < work.left + round || r.right > work.right - round;
    let down = r.top < work.top + round || r.bottom > work.bottom - round;
    (across && down).then_some(RECT {
        left: work.left - r.left,
        top: work.top - r.top,
        right: work.right - r.left,
        bottom: work.bottom - r.top,
    })
}

/// What a control lies on. On a corner that is also the line around it.
fn floor(dc: HDC, rc: RECT, corner: Option<RECT>, t: &Theme, dpi: u32, color: COLORREF) {
    match corner {
        Some(work) => {
            let edge = t.edge(shade::WORK_EDGE);
            crate::ink::framed(dc, work, pixels(corner::WORK, dpi), color, edge);
        }
        None => block(dc, rc, 0, color),
    }
}

fn inset(r: RECT, n: i32) -> RECT {
    RECT {
        left: r.left + n,
        top: r.top + n,
        right: r.right - n,
        bottom: r.bottom - n,
    }
}
fn rect(dpi: u32, [x, y, w, h]: [i32; 4]) -> RECT {
    let p = |v| pixels(v, dpi);
    RECT {
        left: p(x),
        top: p(y),
        right: p(x + w),
        bottom: p(y + h),
    }
}
pub(in crate::workspace) fn label(
    dc: HDC,
    r: RECT,
    label: &str,
    font: HFONT,
    color: COLORREF,
    align: DRAW_TEXT_FORMAT,
) {
    let align = align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;
    crate::ink::text(dc, r, label, font, color, align);
}

pub(crate) enum FileOverlay<'a> {
    Tab(&'a str),
    Tip(&'a str),
    Marker,
    Row(&'a str, &'a Beside),
    /// The names of a button without words, or the folders of a tab.
    Name(&'a str),
    /// The files that are dragged.
    Files(&'a str, &'a Beside),
}

pub(crate) const CARD_LINE: COLORREF = rgb(0x565656);
const NAME_LINE: i32 = 20;
const NAME_EDGE: i32 = 11;

/// What the list already has for a row, or the colour of its sign.
#[derive(Clone)]
pub(crate) enum Beside {
    Thumbnail(Rc<surface::Surface>),
    Icon(Rc<surface::Surface>),
    /// The sign belongs on the picture of a folder.
    Folder,
    Sign(u32),
}

/// The size of such a hint in the pixels of a display.
pub(crate) fn name_size(text: &str, dpi: u32) -> (i32, i32) {
    let mut width = 0;
    controls::themed(|t, own, _| {
        let lines = text.split('\n');
        let widths = lines.filter_map(|line| Some(crate::ink::measure(t.small, line)?.0));
        width = widths.max().unwrap_or(0) * dpi as i32 / own.max(1) as i32;
    });
    let p = |v| pixels(v, dpi);
    let lines = text.split('\n').count() as i32;
    let width = (width + p(2 * NAME_EDGE + 1)).min(p(640));
    (width, p(lines * NAME_LINE + 8))
}

fn row_hint(dc: HDC, r: RECT, dpi: u32, t: &Theme, text: &str, beside: &Beside) {
    let p = |v| pixels(v, dpi);
    let (outline, fill, tile) = if t.contrast {
        (t.text, t.bg, t.bg)
    } else {
        (rgb(0x525252), rgb(0x2a2a2a), rgb(0x1e1e1e))
    };
    block(dc, r, p(22), outline);
    block(dc, inset(r, p(1)), p(20), fill);
    let icon = rect(dpi, [13, 13, 80, 80]);
    block(dc, icon, p(16), tile);
    let mut fields = text.split('\n');
    let glyph = fields.next().unwrap_or_default();
    match beside {
        Beside::Thumbnail(image) => {
            image.blend_rounded(dc, icon, p(16));
        }
        Beside::Icon(image) => image.icon(dc, rect(dpi, [29, 29, 48, 48])),
        Beside::Folder if !t.contrast => {
            let area = rect(dpi, [31, 31, 44, 44]);
            crate::ink::signed_folder(dc, area, true, glyph, t.symbol);
        }
        Beside::Folder => {
            crate::ink::mark(dc, icon, glyph, (t.large_symbol, p(28)), t.text, DT_CENTER);
        }
        Beside::Sign(color) => {
            let ink = if t.contrast { t.text } else { rgb(*color) };
            crate::ink::mark(dc, icon, glyph, (t.large_symbol, p(28)), ink, DT_CENTER);
        }
    }
    for (i, value) in fields.take(4).enumerate() {
        let (font, color) = if i == 0 {
            (t.bold, t.text)
        } else {
            (t.small, t.muted)
        };
        label(
            dc,
            rect(dpi, [108, 14 + i as i32 * 20, 194, 20]),
            value,
            font,
            color,
            DT_LEFT,
        );
    }
}

/// The size of the card of dragged files.
pub(crate) fn card_size(dpi: u32) -> (i32, i32) {
    (pixels(242, dpi), pixels(57, dpi))
}

/// The dragged files. `text` has the sign, the name and a note.
fn files_card(dc: HDC, r: RECT, dpi: u32, t: &Theme, text: &str, beside: &Beside) {
    let p = |v| pixels(v, dpi);
    let (outline, fill) = if t.contrast {
        (t.text, t.bg)
    } else {
        (CARD_LINE, rgb(0x2e2e2e))
    };
    crate::ink::framed(dc, r, p(20), fill, outline);
    let tile = rect(dpi, [10, 9, 39, 39]);
    let mut fields = text.split('\n');
    let glyph = fields.next().unwrap_or_default();
    match beside {
        Beside::Thumbnail(image) => {
            image.blend_rounded(dc, tile, p(10));
        }
        Beside::Icon(image) => image.icon(dc, rect(dpi, [13, 12, 33, 33])),
        Beside::Folder if !t.contrast => {
            let area = rect(dpi, [13, 12, 33, 33]);
            crate::ink::signed_folder(dc, area, true, glyph, t.symbol);
        }
        Beside::Folder => {
            crate::ink::mark(dc, tile, glyph, (t.large_symbol, p(24)), t.text, DT_CENTER);
        }
        Beside::Sign(color) => {
            let ink = if t.contrast { t.text } else { rgb(*color) };
            crate::ink::mark(dc, tile, glyph, (t.large_symbol, p(24)), ink, DT_CENTER);
        }
    }
    let lines = [(10, t.strong, t.text), (29, t.small, t.muted)];
    for (value, (y, font, color)) in fields.zip(lines) {
        label(dc, rect(dpi, [62, y, 168, 20]), value, font, color, DT_LEFT);
    }
    crate::ink::settle(dc);
}

/// The outline of a tab below the pointer.
pub(crate) fn tab_line() -> COLORREF {
    rgb(accented(theme::LAVENDER))
}

pub(crate) fn file_overlay(dc: HDC, r: RECT, dpi: u32, part: FileOverlay<'_>) {
    controls::themed(|owner, owner_dpi, _| {
        let other = (dpi != owner_dpi).then(|| Theme::new(dpi));
        let theme = other.as_ref().unwrap_or(owner);
        let p = |v| pixels(v, dpi);
        let (fill, line) = if theme.contrast {
            (theme.bg, theme.text)
        } else {
            // 0x3c3947 with the usual accent.
            let fill = crate::ink::blend(rgb(0x1f1f1f), rgb(accented(theme::LAVENDER)), 46);
            (fill, tab_line())
        };
        unsafe {
            let saved = SaveDC(dc);
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SelectObject(dc, GetStockObject(DC_PEN));
            SetBkMode(dc, TRANSPARENT);
            match part {
                FileOverlay::Row(text, sign) => row_hint(dc, r, dpi, theme, text, sign),
                FileOverlay::Files(text, sign) => files_card(dc, r, dpi, theme, text, sign),
                FileOverlay::Marker => block(dc, r, p(3), line),
                FileOverlay::Name(text) => {
                    let (fill, edge) = if theme.contrast {
                        (fill, line)
                    } else {
                        (rgb(0x2f2f2f), rgb(0x525252))
                    };
                    block(dc, r, p(16), edge);
                    block(dc, inset(r, p(1)), p(14), fill);
                    for (n, line) in text.split('\n').enumerate() {
                        let top = p(4 + n as i32 * NAME_LINE);
                        let row = RECT {
                            left: p(NAME_EDGE),
                            top,
                            right: r.right - p(NAME_EDGE),
                            bottom: top + p(NAME_LINE),
                        };
                        // The end of a long path says more than its middle.
                        let align = DT_SINGLELINE | DT_VCENTER | DT_PATH_ELLIPSIS | DT_NOPREFIX;
                        crate::ink::text(dc, row, line, theme.small, theme.text, align);
                    }
                }
                FileOverlay::Tip(name) => {
                    let (fill, edge) = if theme.contrast {
                        (fill, line)
                    } else {
                        (rgb(0x2f2f2f), rgb(0x525252))
                    };
                    block(dc, r, p(16), edge);
                    block(dc, inset(r, p(1)), p(14), fill);
                    label(
                        dc,
                        rect(dpi, [4, 0, 25, 30]),
                        "\u{e737}",
                        theme.symbol,
                        theme.text,
                        DT_CENTER,
                    );
                    label(
                        dc,
                        rect(dpi, [31, 0, 148, 30]),
                        name,
                        theme.small,
                        theme.text,
                        DT_LEFT,
                    );
                }
                FileOverlay::Tab(name) => {
                    block(dc, r, p(18), line);
                    block(dc, inset(r, p(1)), p(16), fill);
                    crate::ink::folder(dc, rect(dpi, [11, 11, 18, 18]), true);
                    label(
                        dc,
                        rect(dpi, [39, 0, 123, 40]),
                        name,
                        theme.strong,
                        theme.text,
                        DT_LEFT,
                    );
                    let cross = (theme.small_symbol, p(14));
                    let place = rect(dpi, [165, 0, 32, 40]);
                    crate::ink::mark(dc, place, "\u{e8bb}", cross, theme.muted, DT_CENTER);
                }
            }
            let _ = RestoreDC(dc, saved);
        }
    });
}

/// Draws `part` of a control or of the window aside and shows it at once. `r` is
/// the whole of it inside the window, `draw` starts at its corner. The gradient
/// of the window is already there, so that a translucent colour mixes with it.
fn render(dst: HDC, r: RECT, part: RECT, t: &Theme, dpi: u32, f: &mut Frame, draw: impl Fn(HDC)) {
    let Some(a) = f.area else { return };
    let (w, h) = (part.right - part.left, part.bottom - part.top);
    if w <= 0 || h <= 0 {
        return;
    }
    let paint = |dc| ready(dc, part, &draw);
    // Only the glass of Windows needs to know where nothing was drawn.
    if window::grounded(dst) && !f.glass && !f.veil {
        return paint(dst);
    }
    let flat = if t.contrast {
        Some(t.bg)
    } else {
        f.maximized.then_some(t.side)
    };
    let [solid, clear] = &*GRADIENT;
    let clear = (f.glass && flat.is_none()).then_some(clear);
    let own = (f.own && flat.is_none()).then(|| glass::pane_for(f.window, GLASS, dpi));
    let open = opening(a, dpi);
    let at = f.at;
    // The rest of the page is a still, see `still`.
    let veiled = if f.veil && !t.contrast {
        pixels(54, dpi) - r.top - part.top
    } else {
        0
    };
    let pixel = |c: COLORREF| 0xff000000 | (c.0 & 255) << 16 | c.0 & 0xff00 | (c.0 >> 16) & 255;
    let (flat, page) = (flat.map(pixel), pixel(t.panel));
    let size = (pixels(a.w, dpi), pixels(a.h, dpi));
    let left = r.left + part.left;
    let tones = |x: i32, y: i32| slope(size, left + x, r.top + part.top + y);
    if own.is_some() {
        super::glide::forget();
    }
    let mut ground = |row: &mut [u32], y: i32| match flat {
        Some(flat) => row.fill(flat),
        None => {
            let top = r.top + part.top + y;
            // The page covers the most of the window, nothing is seen under it.
            let (from, to) = match (open.top..open.bottom).contains(&top) {
                true => (open.left - left, open.right - left),
                false => (w, w),
            };
            let (from, to) = (from.clamp(0, w), to.clamp(0, w));
            row[from as usize..to as usize].fill(page);
            for (from, to) in [(0, from), (to, w)] {
                let part = &mut row[from as usize..to as usize];
                let tones = tones(from, y);
                match &own {
                    Some(pane) => {
                        let above = tones.map(|n| TINT[n]);
                        pane.under(part, above, (at.0 + left + from, at.1 + top));
                    }
                    None => (part.iter_mut().zip(tones)).for_each(|(cell, n)| *cell = solid[n]),
                }
            }
        }
    };
    // The next page of the window is not on the display yet.
    if clear.is_none() && veiled <= 0 && crate::ink::rows(dst, part, &mut ground) {
        return paint(dst);
    }
    let moved = |dc, x, y, draw: &mut dyn FnMut()| unsafe {
        let saved = SaveDC(dc);
        let _ = OffsetViewportOrgEx(dc, x, y, None);
        draw();
        let _ = RestoreDC(dc, saved);
    };
    let drawn = surface::whole::with(&surface::whole::GROUND, (w, h), |buffer| {
        buffer.rows((w, h), &mut ground);
        moved(dst, part.left, part.top, &mut || {
            buffer.draw(
                dst,
                (w, h),
                |dc| moved(dc, -part.left, -part.top, &mut || paint(dc)),
                |row, y| {
                    match clear {
                        None => row.iter_mut().for_each(|cell| *cell |= 0xff000000),
                        // Only what nothing was drawn on lets the glass through.
                        Some(clear) => {
                            for (cell, n) in row.iter_mut().zip(tones(0, y)) {
                                *cell |= 0xff000000;
                                if *cell == solid[n] {
                                    *cell = clear[n];
                                }
                            }
                        }
                    }
                    if y < veiled {
                        row.iter_mut().for_each(|cell| *cell = dim(*cell));
                    }
                },
            );
        });
    });
    if !drawn {
        block(dst, part, 0, t.bg);
        paint(dst);
    }
}

/// Draws with the usual tools of GDI and with one start of Direct2D.
fn ready(dc: HDC, area: RECT, draw: impl Fn(HDC)) {
    unsafe {
        let saved = SaveDC(dc);
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SelectObject(dc, GetStockObject(DC_PEN));
        SetBkMode(dc, TRANSPARENT);
        crate::ink::together(dc, area, || draw(dc));
        let _ = RestoreDC(dc, saved);
    }
}

/// `render` for a whole control. While a border of the window is dragged, most
/// controls stay as they are and only their ground changes. To draw them all
/// again would take longer than a picture of the display lasts.
fn control(
    (dst, id): (HDC, u16),
    r: RECT,
    rc: RECT,
    (t, dpi): (&Theme, u32),
    f: &mut Frame,
    look: Option<Look>,
    draw: impl Fn(HDC),
) {
    let size = (rc.right - rc.left, rc.bottom - rc.top);
    let look = look.filter(|_| super::glide::dragged() && window::ahead() && !t.contrast);
    let image = look.and_then(|look| match f.layers.get_mut(&id) {
        Some(layer) if layer.size == size && layer.look == look => {
            if layer.image.is_none() {
                let drawn = surface::Surface::lifted(size, |dc| ready(dc, rc, &draw));
                layer.image = drawn.map(Rc::new);
            }
            layer.image.clone()
        }
        _ => {
            let image = None;
            f.layers.insert(id, Layer { size, look, image });
            None
        }
    });
    render(dst, r, rc, t, dpi, f, |dc| match &image {
        Some(image) => {
            image.blend_fit(dc, rc);
        }
        None => draw(dc),
    });
}

pub(crate) fn file_caption(text: &str, fits: impl Fn(&str) -> bool) -> Option<String> {
    use unicode_segmentation::UnicodeSegmentation;
    if fits(text) {
        return None;
    }
    let mut cuts: Vec<_> = text.grapheme_indices(true).map(|(i, _)| i).collect();
    let n = cuts.len();
    cuts.push(text.len());
    let extension = text
        .rfind('.')
        .filter(|&i| i != 0 && !text[i..].contains(['\\', '/']))
        .map_or(0, |i| n - cuts.partition_point(|&pos| pos < i));
    let mut best = String::from("…");
    let (mut lo, mut hi) = (1, n);
    while lo < hi {
        let keep = (lo + hi) / 2;
        let tail = (keep / 3).max(extension).min(keep);
        let value = format!("{}…{}", &text[..cuts[keep - tail]], &text[cuts[n - tail]..]);
        if fits(&value) {
            lo = keep + 1;
            best = value;
        } else {
            hi = keep;
        }
    }
    Some(best)
}

/// A text that this file draws.
pub(in crate::workspace) fn seen_text(hwnd: HWND, id: u16) -> Option<Seen> {
    let text = words(hwnd);
    FRAME.with_borrow(|f| {
        let (r, a) = (f.positions.get(&id).copied()?, f.area?);
        let kind = f.labels.get(&id).copied().unwrap_or_default();
        let corner = corner_of(a, r, f.dpi);
        Some(Seen(r, Look::Text(kind, corner, text)))
    })
}

fn words(hwnd: HWND) -> String {
    unsafe {
        let mut raw = vec![0; GetWindowTextLengthW(hwnd).clamp(0, 32767) as usize + 1];
        let len = GetWindowTextW(hwnd, &mut raw);
        String::from_utf16_lossy(&raw[..len as usize])
    }
}

pub fn static_text(info: &DRAWITEMSTRUCT) {
    let id = info.CtlID as u16;
    let kind = FRAME.with_borrow(|f| f.labels.get(&id).copied());
    if matches!(kind, Some(Text::Offer(..) | Text::SideOver)) {
        window::over(info.hwndItem, info.hDC, |dc| lettered(info, dc));
    } else {
        lettered(info, info.hDC);
    }
}

fn lettered(info: &DRAWITEMSTRUCT, dst: HDC) {
    let id = info.CtlID as u16;
    let text = words(info.hwndItem);
    controls::themed(|t, dpi, _| {
        FRAME.with_borrow_mut(|f| {
            let kind = f.labels.get(&id).copied().unwrap_or_default();
            let rc = info.rcItem;
            let draw = |dc, corner| lettering(dc, rc, corner, kind, &text, t, dpi);
            match (f.positions.get(&id).copied(), f.area) {
                (Some(r), Some(a)) => {
                    let corner = corner_of(a, r, dpi);
                    let look = Some(Look::Text(kind, corner, text.clone()));
                    control((dst, id), r, rc, (t, dpi), f, look, |dc| draw(dc, corner))
                }
                _ => draw(dst, None),
            }
        })
    });
}

fn lettering(dc: HDC, rc: RECT, corner: Option<RECT>, kind: Text, text: &str, t: &Theme, dpi: u32) {
    let p = |v| pixels(v, dpi);
    let from = |left, end| RECT {
        left: rc.left + left,
        right: rc.right - end,
        ..rc
    };
    match kind {
        Text::SideState { .. } | Text::Offer(..) => {
            let (note, round, [left, words, end]) = match kind {
                Text::Offer(look, end) => (offer(look), corner::CARD, [12, 36, end]),
                Text::SideState { free } => (state(free), corner::FIELD, [13, 39, 147]),
                _ => return,
            };
            if note.side {
                block(dc, rc, 0, t.side);
            } else {
                // The rows below it are seen only beside its corners.
                block(dc, rc, p(round), t.panel);
            }
            let glyph = match kind {
                Text::SideState { free: false } => "\u{e72e}",
                Text::Offer(Offer::Recycled, _) => "\u{e74d}",
                Text::Offer(Offer::Label, _) => "\u{e8ec}",
                _ => "\u{e930}",
            };
            note.draw(dc, rc, p(round), t);
            let tint = pick(t, note.mark, t.text);
            let mut icon = from(p(left), 0);
            icon.right = icon.left + p(16);
            sign(dc, icon, glyph, p(16), t, tint);
            let words = from(p(words), p(end));
            return label(dc, words, text, t.small, t.text, DT_LEFT);
        }
        Text::SideRule => {
            block(dc, rc, 0, t.side);
            let tall = rc.bottom - rc.top > rc.right - rc.left;
            let shade = if tall {
                shade::STRONG_LINE
            } else {
                shade::LINE
            };
            return block(dc, rc, 0, t.edge(shade));
        }
        Text::SideOver => {
            let edge = t.edge(shade::DIALOG_EDGE);
            return crate::ink::framed(dc, rc, p(corner::CARD), t.side, edge);
        }
        Text::Strip | Text::StripNote => STRIP.ground(dc, rc, t),
        Text::Task | Text::TaskNote => task().ground(dc, rc, t),
        Text::Side
        | Text::SidePath
        | Text::SideFolder
        | Text::SideNote
        | Text::SideAdvice(_)
        | Text::SideTitle
        | Text::SideName
        | Text::SideLocation
        | Text::SideKind
        | Text::SideKey
        | Text::SideValue
        | Text::SidePart { .. }
        | Text::SideLines
        | Text::Waits(..)
        | Text::Hint
        | Text::Fact => floor(dc, rc, corner, t, dpi, t.side),
        _ => floor(dc, rc, corner, t, dpi, t.panel),
    }
    let (font, color) = match kind {
        Text::Body | Text::Side | Text::SidePath => (t.body, t.text),
        Text::Status
        | Text::StatusDrive
        | Text::StatusTransfer
        | Text::StatusInfo
        | Text::StatusDevice
        | Text::StatusEnd
        | Text::Capacity(_)
        | Text::SideNote
        | Text::SideFolder
        | Text::SideKind => (t.note, t.muted),
        Text::CenterNote | Text::Lead => (t.body, t.muted),
        Text::SideKey | Text::Waits(..) => (t.note, t.faint),
        Text::Hint => (t.hint, t.faint),
        Text::Fact => (t.strong, t.text),
        Text::Strip => (t.strong, pick(t, STRIP.mark, t.text)),
        Text::Task => (t.strong, t.text),
        Text::StripNote | Text::TaskNote => (t.note, t.soft),
        Text::Title | Text::Device => (t.page, t.text),
        Text::Inner => (t.inner, t.text),
        Text::Program => (t.question, t.text),
        Text::Section => (t.heading, t.text),
        Text::Heading | Text::SideTitle | Text::CenterTitle | Text::CenterMark(_) => {
            (t.bold, t.text)
        }
        Text::SideName | Text::Folder => (t.name, t.text),
        Text::SideAdvice(_) | Text::SideLines => (t.note, t.soft),
        Text::SideValue
        | Text::SidePart { .. }
        | Text::SideLocation
        | Text::SideRule
        | Text::SideOver
        | Text::SideState { .. }
        | Text::Offer(..) => (t.small, t.text),
    };
    match kind {
        Text::Status => status(dc, rc, text, t, dpi),
        Text::StatusDrive | Text::StatusTransfer | Text::StatusInfo | Text::StatusDevice => {
            let glyph = match kind {
                Text::StatusDrive => "\u{eda2}",
                Text::StatusTransfer => "\u{e8ab}",
                Text::StatusDevice => "\u{e88e}",
                _ => "\u{e946}",
            };
            label(dc, rc, text, font, color, DT_RIGHT);
            if let Some((width, _)) = crate::ink::measure(font, text).filter(|_| !text.is_empty()) {
                let area = from(0, width + p(7));
                let look = (t.small_symbol, p(14));
                crate::ink::mark(dc, area, glyph, look, color, DT_RIGHT);
            }
        }
        Text::StatusEnd => label(dc, rc, text, font, color, DT_RIGHT),
        // High contrast has no quiet colours, so the word stands there.
        Text::Waits(bar, _) if t.contrast => {
            let align = match bar {
                Bar::End(_) => DT_RIGHT,
                _ => DT_LEFT,
            };
            label(dc, rc, text, font, color, align);
        }
        Text::Waits(bar, strength) => {
            let middle = (rc.top + rc.bottom) / 2;
            let color = crate::theme::rgba(0xffffff00 | (u32::from(strength) * 0x1c / 255));
            let draw = |left: i32, wide: i32, high: i32| {
                let top = middle - p(high) / 2;
                let area = RECT {
                    left,
                    top,
                    right: (left + p(wide)).min(rc.right),
                    bottom: top + p(high),
                };
                crate::ink::rounded(dc, area, p(high.min(8)), color);
            };
            match bar {
                Bar::End(wide) => draw(rc.right - p(wide), wide, 8),
                Bar::Start(wide) => draw(rc.left, wide, 8),
                Bar::Row(wide) => {
                    draw(rc.left + p(8), 16, 16);
                    draw(rc.left + p(32), wide, 8);
                }
            }
        }
        Text::SidePart { glyph, tint, share } => {
            part(dc, rc, (glyph, tint), share, text, None, (t, dpi));
        }
        Text::SideLines => {
            let edge = t.edge(shade::CARD_EDGE);
            crate::ink::framed(dc, rc, p(corner::PANE), t.fill(shade::CARD), edge);
            for (line, top) in text.split('\n').zip((12..).step_by(18)) {
                // Half a line decides, so that no scale of the screen loses one.
                if p(top + 9) > rc.bottom - rc.top - p(12) {
                    break;
                }
                let area = RECT {
                    top: rc.top + p(top),
                    bottom: rc.top + p(top + 18),
                    ..from(p(12), p(12))
                };
                label(dc, area, line, font, color, DT_LEFT);
            }
        }
        Text::Device => {
            let side = rc.bottom - rc.top;
            let tint = pick(t, accented(theme::LAVENDER), t.text);
            sign(dc, rc, "\u{e8ea}", side, t, tint);
        }
        Text::Capacity(used) => {
            let mut bar = rc;
            bar.bottom = bar.top + p(5);
            let round = p(5);
            crate::ink::framed(dc, bar, round, t.fill(0xffffff1a), t.edge(CLEAR));
            bar.right = bar.left + (bar.right - bar.left) * i32::from(used) / 1_000;
            block(dc, bar, round, t.accent);
            let mut words = rc;
            words.top += p(19);
            label(dc, words, text, font, color, DT_RIGHT);
        }
        Text::CenterMark(glyph) => {
            let mut area = rc;
            area.bottom = area.top + p(26);
            sign(
                dc,
                area,
                glyph,
                p(26),
                t,
                pick(t, accented(theme::LAVENDER), t.text),
            );
            area = rc;
            area.top = area.bottom - p(24);
            label(dc, area, text, font, color, DT_CENTER);
        }
        // It has two lines where the pane is narrower than the sentence.
        Text::CenterNote if rc.bottom - rc.top > p(30) => {
            let align = DT_CENTER | DT_WORDBREAK | DT_NOPREFIX | DT_END_ELLIPSIS;
            crate::ink::text(dc, rc, text, font, color, align);
        }
        Text::SideFolder => {
            let width = rc.right - rc.left;
            let folder = steps(text, |line| {
                crate::ink::measure(font, line).is_none_or(|(w, _)| w <= width)
            });
            label(dc, rc, &folder, font, color, DT_LEFT);
        }
        Text::SideNote | Text::SideAdvice(_) if !text.is_empty() => {
            let mut area = rc;
            if let Text::SideAdvice(glyph) = kind {
                let round = p(corner::PANE);
                let tint = pick(t, 0xffca89, t.text);
                crate::ink::framed(dc, area, round, t.fill(0xffca8909), t.edge(0xffca8924));
                let mark = RECT {
                    left: p(12),
                    right: p(28),
                    top: p(14),
                    bottom: p(30),
                };
                sign(dc, mark, glyph, p(15), t, tint);
                area.left += p(37);
                area.top += p(10);
                area.right -= p(10);
                area.bottom -= p(6);
                return crate::ink::paragraph(dc, area, text, font, color, p(22), 0);
            }
            let align = DT_WORDBREAK | DT_NOPREFIX | DT_END_ELLIPSIS | DT_LEFT;
            crate::ink::text(dc, area, text, font, color, align);
        }
        Text::SideName | Text::SideTitle | Text::SideLocation => {
            let width = rc.right - rc.left;
            let short = file_caption(text, |name| {
                crate::ink::measure(font, name).is_none_or(|(w, _)| w <= width)
            });
            let align = if matches!(kind, Text::SideLocation) {
                DT_RIGHT
            } else {
                DT_LEFT
            };
            label(dc, rc, short.as_deref().unwrap_or(text), font, color, align);
        }
        _ => {
            let align = match kind {
                Text::CenterTitle | Text::CenterNote => DT_CENTER,
                Text::SideValue => DT_RIGHT,
                Text::SidePath => DT_LEFT | DT_PATH_ELLIPSIS,
                _ => DT_LEFT,
            };
            label(dc, rc, text, font, color, align);
        }
    }
}

/// A row of the details. `ink` is the only colour of a marked button.
fn part(
    dc: HDC,
    rc: RECT,
    (glyph, tint): (&str, u32),
    share: Option<u16>,
    text: &str,
    ink: Option<COLORREF>,
    (t, dpi): (&Theme, u32),
) {
    let p = |v| pixels(v, dpi);
    let color = ink.unwrap_or(t.text);
    let mut words = RECT {
        left: rc.left + p(32),
        right: rc.right - p(8),
        ..rc
    };
    if let Some(share) = share {
        words.top = rc.top + p(2);
        words.bottom = rc.top + p(28);
        let mut bar = RECT {
            top: rc.top + p(30),
            bottom: rc.top + p(30 + size::SHARE),
            ..words
        };
        let round = p(size::SHARE);
        crate::ink::framed(dc, bar, round, t.fill(0xffffff1a), t.edge(CLEAR));
        if share > 0 {
            let filled = (bar.right - bar.left) * i32::from(share) / 1_000;
            bar.right = bar.left + filled.max(round);
            block(dc, bar, round, ink.unwrap_or(t.accent));
        }
    }
    let side = p(16);
    let top = (words.top + words.bottom - side) / 2;
    let picture = RECT {
        left: rc.left + p(8),
        top,
        right: rc.left + p(8) + side,
        bottom: top + side,
    };
    if glyph == "\u{e8b7}" && !t.contrast {
        crate::ink::folder(dc, picture, true);
    } else {
        let color = ink.unwrap_or(pick(t, tint, t.text));
        sign(dc, picture, glyph, side, t, color);
    }
    let (name, value) = text.split_once('\n').unwrap_or((text, ""));
    if !value.is_empty() {
        label(dc, words, value, t.small, color, DT_RIGHT);
        words.right -= crate::ink::measure(t.small, value).map_or(0, |(w, _)| w) + p(10);
    }
    let width = words.right - words.left;
    let short = file_caption(name, |name| {
        crate::ink::measure(t.body, name).is_none_or(|(w, _)| w <= width)
    });
    let name = short.as_deref().unwrap_or(name);
    label(dc, words, name, t.body, color, DT_LEFT);
}

/// The folder of a file as steps. Without room its first folders go.
fn steps(file: &str, fits: impl Fn(&str) -> bool) -> String {
    use std::path::{Component, Path};
    let folder = Path::new(file).parent().unwrap_or(Path::new(""));
    let steps = folder.components().filter(|c| *c != Component::RootDir);
    let mut steps: Vec<_> = steps.map(|c| c.as_os_str().to_string_lossy()).collect();
    if steps.is_empty() {
        return file.into();
    }
    loop {
        let line = steps.join("  /  ");
        let cut = steps.len() > 1 && steps[1] == "…";
        if fits(&line) || steps.len() < if cut { 4 } else { 3 } {
            return line;
        }
        if cut {
            steps.remove(2);
        } else {
            steps[1] = "…".into();
        }
    }
}

/// Between the parts of a status in its text. On the screen it is a thin line.
pub(in crate::workspace) const PARTS: &str = "   ·   ";

fn status(dc: HDC, rc: RECT, text: &str, t: &Theme, dpi: u32) {
    let p = |v| pixels(v, dpi);
    let mut area = rc;
    let mut parts = text.split(PARTS).peekable();
    while let Some(part) = parts.next() {
        label(dc, area, part, t.note, t.muted, DT_LEFT);
        let used = crate::ink::measure(t.note, part).map_or(0, |(w, _)| w);
        let left = area.left + used + p(12);
        area.left = left + p(13);
        if parts.peek().is_none() || area.left >= area.right {
            break;
        }
        let middle = (rc.top + rc.bottom) / 2;
        let line = RECT {
            left,
            top: middle - p(6),
            right: left + p(1),
            bottom: middle + p(6),
        };
        block(dc, line, 0, t.edge(shade::STRONG_LINE));
    }
}

pub fn background(hwnd: HWND, dst: HDC) {
    let (r, mut part) = (window::client(hwnd), RECT::default());
    unsafe {
        // Only what has to be painted again.
        if GetClipBox(dst, &mut part) == RGN_ERROR || !IntersectRect(&mut part, &part, &r).as_bool()
        {
            part = r;
        }
    }
    let focus = focused();
    controls::themed(|t, dpi, _| {
        FRAME.with_borrow_mut(|f| {
            let Some(a) = f.area else { return };
            let (parts, maximized, title, fields) =
                (f.parts, f.maximized, f.title.clone(), f.fields.clone());
            let (rules, well) = (f.rules.clone(), f.well);
            let (amber, work) = (f.strip, f.task);
            let panes = f.panes.clone();
            let p = |v| pixels(v, dpi);
            let bounds = |v| rect(dpi, v);
            let line = |dc, v, usual| block(dc, bounds(v), 0, t.edge(usual));
            render(dst, r, part, t, dpi, f, |dc| {
                if !maximized {
                    let edge = if t.contrast { t.edge(0) } else { OUTLINE };
                    crate::ink::ring(dc, r, p(corner::WINDOW), 1, edge);
                }
                label(
                    dc,
                    bounds([49, 15, 124, 24]),
                    &title,
                    t.bold,
                    t.text,
                    DT_LEFT,
                );
                let body = work_area(a, dpi);
                let edge = t.edge(shade::WORK_EDGE);
                crate::ink::framed(dc, body, p(corner::WORK), t.panel, edge);
                if parts.right > 0 {
                    let x = a.w - 10 - parts.right;
                    let (y, w, h) = (parts.side_y, parts.right - 1, a.h - 11 - parts.side_y);
                    // Only the corner of the work area is round.
                    block(dc, bounds([x, y, w, h]), p(corner::WORK - 2), t.side);
                    block(dc, bounds([x, y, w, h - 20]), 0, t.side);
                    block(dc, bounds([x, y, w - 20, h]), 0, t.side);
                    line(dc, [x, y, 1, h], shade::STRONG_LINE);
                }
                if parts.bottom > 0 {
                    let (y, w) = (a.h - 10 - parts.bottom, a.width - 2);
                    let area = bounds([a.x + 1, y, w, parts.bottom - 1]);
                    block(dc, area, p(corner::WORK - 2), t.side);
                    block(dc, bounds([a.x + 1, y, w, 20]), 0, t.side);
                    line(dc, [a.x + 1, y, w, 1], shade::LINE);
                } else if parts.status {
                    let w = a.width - parts.right - 2 + i32::from(parts.right > 0);
                    line(dc, [a.x + 1, a.h - 46, w, 1], shade::STATUS_LINE);
                }
                if parts.separator > 0 {
                    line(dc, [a.x + 1, parts.separator, a.width - 2, 1], shade::LINE);
                }
                for &(v, active) in &panes {
                    let edge = t.edge(if active {
                        accented_part(0xaca2ff47)
                    } else {
                        0xffffff10
                    });
                    let fill = pick(t, 0x151515, t.bg);
                    crate::ink::framed(dc, bounds(v), p(corner::PANE), fill, edge);
                    if !active {
                        let edge = t.edge(shade::FIELD_EDGE);
                        let area = bounds(address(v));
                        crate::ink::framed(dc, area, p(corner::BUTTON), t.field, edge);
                    }
                }
                for &v in &rules {
                    match v {
                        // The bar that scrolls the sidebar.
                        [_, _, 3, _] => block(dc, bounds(v), p(3), t.edge(shade::THUMB)),
                        [_, _, 1, _] => line(dc, v, shade::STRONG_LINE),
                        _ => line(dc, v, shade::LINE),
                    }
                }
                if let Some(v) = well {
                    let edge = t.edge(shade::STATUS_LINE);
                    let round = p(corner::BUTTON);
                    crate::ink::framed(dc, bounds(v), round, t.fill(shade::VIEW), edge);
                }
                let notes = [
                    amber.map(|(v, glyph)| (v, glyph, STRIP)),
                    work.map(|(v, _)| (v, "\u{e8de}", task())),
                ];
                for (v, glyph, note) in notes.into_iter().flatten() {
                    let area = bounds(v);
                    note.draw(dc, area, p(corner::FIELD), t);
                    let icon = RECT {
                        left: area.left + p(18),
                        right: area.left + p(38),
                        ..area
                    };
                    sign(dc, icon, glyph, p(20), t, pick(t, note.mark, t.text));
                }
                if let Some((_, Some((v, done)))) = work {
                    let [x, y, _, h] = v;
                    crate::ink::framed(dc, bounds(v), p(h), t.fill(0xffffff1a), t.edge(CLEAR));
                    block(dc, bounds([x, y, done, h]), p(h), t.accent);
                }
                for &(id, v, glyph) in &fields {
                    let inside = panes.iter().any(|&(pane, _)| address(pane)[1] == v[1]);
                    field(dc, bounds(v), glyph, (inside, focus == id), t, dpi);
                    // The text is lower than the ground of a part of a path.
                    let child = unsafe { GetDlgItem(Some(hwnd), i32::from(id)) };
                    if let Ok(child) = child
                        && let Some((mut part, fill)) = controls::address::lit(child)
                    {
                        let corners: &mut [POINT; 2] = unsafe { &mut *(&raw mut part).cast() };
                        unsafe { MapWindowPoints(Some(child), Some(hwnd), corners) };
                        controls::address::shine(dc, part, fill, dpi);
                    }
                }
            })
        })
    });
}

/// The ground of a text field with the mark at its beginning. One `inside` a
/// pane is a part of its frame.
pub(in crate::workspace) fn field(
    dc: HDC,
    area: RECT,
    glyph: &str,
    (inside, focused): (bool, bool),
    t: &Theme,
    dpi: u32,
) {
    let p = |n| pixels(n, dpi);
    let search = glyph == "\u{e721}";
    let (round, edge, icon, side) = if inside {
        (corner::BUTTON, accented_part(0xb8a4ff60), 19, 15)
    } else if search {
        (corner::FIELD, shade::SEARCH_EDGE, 20, 16)
    } else {
        (corner::BUTTON, shade::FIELD_EDGE, 19, 15)
    };
    crate::ink::framed(dc, area, p(round), t.field, t.edge(edge));
    if focused {
        crate::ink::ring(dc, area, p(round), p(2), t.accent);
    }
    let icon = RECT {
        left: area.left + p(icon - 12),
        right: area.left + p(icon + 12),
        ..area
    };
    let color = match search {
        true if focused => t.accent,
        true => pick(t, 0xc7c7c7, t.text),
        false => t.muted,
    };
    sign(dc, icon, glyph, p(side), t, color);
}

/// The field at the top of a pane.
fn address([x, y, w, _]: [i32; 4]) -> [i32; 4] {
    [x + 8, y + 8, w - 16, 32]
}

/// What stands for a file without a picture.
#[derive(Clone, Copy)]
pub(in crate::workspace) enum Emblem<'a> {
    Glyph(&'a str, u32),
    Icon(&'a crate::surface::Surface),
}

// Capacity and link identity are resolved outside WM_DRAWITEM. A file
// card never asks a handler to open the source just to paint an icon.
/// A file without a picture: its mark and what it is. Without words the
/// mark is larger and stands in the very middle.
pub(in crate::workspace) fn kind_tile(
    dc: HDC,
    r: RECT,
    round: i32,
    file: Emblem,
    kind: &str,
    t: &Theme,
    dpi: u32,
) {
    let p = |n| pixels(n, dpi);
    empty_tile(dc, r, round, t);
    let side = r.right - r.left;
    let words = side >= p(150) && !kind.is_empty();
    let mut mark = r;
    if words {
        mark.top -= p(54);
    }
    let icon = if words {
        p(48)
    } else {
        let side = side.min(r.bottom - r.top);
        (side * 3 / 10).clamp(p(48).min(side * 2 / 5), p(96))
    };
    match file {
        Emblem::Glyph(glyph, tint) => sign(dc, mark, glyph, icon, t, pick(t, tint, t.text)),
        Emblem::Icon(own) => {
            let left = (mark.left + mark.right - icon) / 2;
            let top = (mark.top + mark.bottom - icon) / 2;
            let area = RECT {
                left,
                top,
                right: left + icon,
                bottom: top + icon,
            };
            own.centred(dc, area);
        }
    }
    if words {
        let mut text = inset(r, p(12));
        text.top += p(84);
        label(dc, text, kind, t.medium, t.soft, DT_CENTER);
    }
}

pub(in crate::workspace) fn empty_tile(dc: HDC, r: RECT, round: i32, t: &Theme) {
    let edge = t.edge(shade::WORK_EDGE);
    crate::ink::framed(dc, r, round, pick(t, 0x111111, t.bg), edge);
}

#[derive(Clone, Copy, Default, PartialEq)]
struct State {
    disabled: bool,
    down: bool,
    focus: bool,
    hot: bool,
    /// Under the mouse itself, not through the other half of its shape.
    own: bool,
    /// The place where a dragged tab would go.
    insertion: bool,
    files: bool,
    /// On the title bar, where the window itself is below.
    title: bool,
    /// On the card of a preview.
    card: bool,
    /// The work area around a control on its corner.
    corner: Option<RECT>,
}

/// A button after its frame: everything that its mark and its words need.
struct Key<'a> {
    dc: HDC,
    rc: RECT,
    dpi: u32,
    t: &'a Theme,
    b: &'a Button,
    ink: COLORREF,
    /// Off, or in high contrast. All parts have one colour then.
    plain: bool,
}

impl Key<'_> {
    fn p(&self, n: i32) -> i32 {
        pixels(n, self.dpi)
    }
    /// Between two distances from the left edge, or from the right one when
    /// the second is not positive.
    fn part(&self, left: i32, right: i32) -> RECT {
        let end = if right > 0 { 0 } else { self.rc.right };
        RECT {
            left: self.p(left),
            right: end + self.p(right),
            ..self.rc
        }
    }
    fn quiet(&self, usual: COLORREF) -> COLORREF {
        if self.plain { self.ink } else { usual }
    }
    /// Around a point, one counted from the right edge when it is negative.
    fn sign(&self, middle: i32, glyph: &str, side: i32, color: COLORREF) {
        let x = if middle < 0 { self.rc.right } else { 0 } + self.p(middle);
        let area = RECT {
            left: x - self.p(side),
            right: x + self.p(side),
            ..self.rc
        };
        sign(self.dc, area, glyph, self.p(side), self.t, color);
    }
    fn text(&self, r: RECT, font: HFONT, align: DRAW_TEXT_FORMAT) {
        label(self.dc, r, &self.b.label, font, self.ink, align);
    }
    fn dot(&self, x: i32, tint: u32) {
        circle(
            self.dc,
            self.rc,
            x,
            self.dpi,
            pick(self.t, tint, self.t.text),
        );
    }
    /// A mark and a name together in the middle, or at the right end.
    fn together(&self, side: i32, font: HFONT, align: DRAW_TEXT_FORMAT, end: i32) {
        let b = self.b;
        let gap = self.p(7);
        let mark = match (b.dot, b.glyph.is_empty()) {
            (Some(_), _) => gap + gap,
            (_, false) if b.label.is_empty() => self.p(side),
            (_, false) => self.p(side) + gap,
            _ => 0,
        };
        let words = crate::ink::measure(font, &b.label).map_or(0, |(w, _)| w);
        let room = self.rc.right - 2 * self.p(end);
        let free = (room - mark - words).max(0);
        let free = if align == DT_RIGHT { free } else { free / 2 };
        let left = self.p(end) + free;
        if let Some(tint) = b.dot {
            self.dot(left, tint);
        } else if mark > 0 {
            let area = RECT {
                left,
                right: left + self.p(side),
                ..self.rc
            };
            sign(self.dc, area, &b.glyph, self.p(side), self.t, self.ink);
        }
        let area = RECT {
            left: left + mark,
            right: self.rc.right - self.p(end),
            ..self.rc
        };
        self.text(area, font, DT_LEFT);
    }

    /// A place in the sidebar.
    fn nav(&self) {
        let (t, b) = (self.t, self.b);
        let mut words = self.part(37, -8);
        if let Some(tint) = b.dot {
            self.dot(self.p(15), tint);
        } else {
            let color = if b.active { t.accent } else { self.ink };
            self.sign(19, &b.glyph, 16, self.quiet(color));
        }
        if b.count > 0 {
            words.right -= self.p(26);
            let color = self.quiet(t.faint);
            let count = b.count.to_string();
            label(
                self.dc,
                self.part(100, -12),
                &count,
                t.note,
                color,
                DT_RIGHT,
            );
        }
        self.text(words, if b.active { t.strong } else { t.body }, DT_LEFT);
    }

    /// A drive has its arrow at the right end, a folder before its picture.
    fn branch(&self, level: u8, open: Option<bool>) {
        let (t, b) = (self.t, self.b);
        let arrow = open.map(|open| if open { "\u{e70d}" } else { "\u{e76c}" });
        if level == 0 {
            let color = if b.active { t.accent } else { self.ink };
            self.sign(19, &b.glyph, 16, self.quiet(color));
            self.text(
                self.part(37, -32),
                if b.active { t.strong } else { t.body },
                DT_LEFT,
            );
            if let Some(arrow) = arrow {
                self.sign(-18, arrow, 12, self.quiet(t.faint));
            }
            return;
        }
        let x = crate::workspace::files::indent(level);
        if let Some(arrow) = arrow {
            let color = if b.active { t.accent } else { t.muted };
            self.sign(x + 7, arrow, 13, self.quiet(color));
        }
        let mut words = self.part(x + 18, -6);
        if b.glyph.is_empty() {
            let color = self.quiet(t.muted);
            return label(self.dc, words, &b.label, t.note, color, DT_LEFT);
        }
        let side = self.p(16);
        let top = (self.rc.bottom - side) / 2;
        let picture = RECT {
            left: words.left,
            top,
            right: words.left + side,
            bottom: top + side,
        };
        crate::ink::folder(self.dc, picture, true);
        words.left += self.p(23);
        self.text(words, if b.active { t.small } else { t.note }, DT_LEFT);
        if b.active {
            let bar = RECT {
                left: 0,
                top: self.p(2),
                right: self.p(3),
                bottom: self.rc.bottom - self.p(2),
            };
            block(self.dc, bar, self.p(3), self.quiet(t.accent));
        }
    }

    fn tab(&self) {
        let (t, b) = (self.t, self.b);
        if b.glyph == "\u{e8b7}" && !t.contrast {
            let side = self.p(17);
            let top = (self.rc.bottom - side) / 2;
            // One pixel wider than the picture, which starts in its middle.
            let area = RECT {
                top,
                bottom: top + side,
                ..self.part(10, 28)
            };
            crate::ink::folder(self.dc, area, b.active);
        } else {
            self.sign(19, &b.glyph, 15, self.quiet(t.muted));
        }
        let font = if b.active { t.small } else { t.note };
        self.text(self.part(34, -2), font, DT_LEFT);
    }

    /// The value of a color label in the details.
    fn choice(&self) {
        let (t, b) = (self.t, self.b);
        // `controls::choice_width` has the same 10 on both sides.
        self.sign(-15, "\u{e70d}", 14, self.quiet(t.faint));
        let mut left = 10;
        if let Some(tint) = b.dot {
            self.dot(self.p(left), tint);
            left += 15;
        }
        self.text(self.part(left, -32), t.small, DT_LEFT);
    }

    fn row(&self, [x, y, end, height]: [i32; 4]) -> RECT {
        RECT {
            left: self.p(x),
            top: self.p(y),
            right: self.rc.right - self.p(end),
            bottom: self.p(y + height),
        }
    }

    fn drive(&self, used: Option<u16>, waits: bool) {
        let (dc, t, b) = (self.dc, self.t, self.b);
        let full = used.is_some_and(|used| used >= 9_000);
        let warning = rgb(theme::sign::WARNING);
        let amber = |usual| self.quiet(if full { warning } else { usual });
        // Without a bar the two lines stand in the middle of the card.
        let y = if used.is_some() || waits { 0 } else { 10 };
        self.mark([18, y + 25, 24, 24], "\u{eda2}", 23, amber(t.muted));
        let name = self.row([56, y + 17, 44, 22]);
        label(dc, name, &b.label, t.bold, self.ink, DT_LEFT);
        let note = self.row([56, y + 40, 44, 18]);
        label(dc, note, &b.glyph, t.note, amber(t.muted), DT_LEFT);
        self.mark([-40, y + 29, 16, 16], "\u{e76c}", 15, self.quiet(t.muted));
        if let Some(used) = used {
            let mut bar = self.row([size::INNER, 74, size::INNER, size::SHARE]);
            let round = self.p(size::SHARE);
            crate::ink::framed(dc, bar, round, t.fill(0xffffff1a), t.edge(CLEAR));
            bar.right = bar.left + (bar.right - bar.left) * i32::from(used) / 10_000;
            block(dc, bar, round, amber(t.accent));
        }
    }

    /// An icon in the middle of a small area, from the right when `x` is
    /// negative.
    fn mark(&self, [x, y, w, h]: [i32; 4], glyph: &str, side: i32, color: COLORREF) {
        let left = if x < 0 { self.rc.right } else { 0 } + self.p(x);
        let area = RECT {
            left,
            top: self.p(y),
            right: left + self.p(w),
            bottom: self.p(y + h),
        };
        sign(self.dc, area, glyph, self.p(side), self.t, color);
    }

    fn folder_sign(&self, x: i32, y: i32, side: i32, glyph: &str) {
        let picture = RECT {
            right: self.p(x + side),
            ..self.row([x, y, 0, side])
        };
        if self.t.contrast {
            sign(self.dc, picture, glyph, self.p(30), self.t, self.ink);
        } else {
            crate::ink::signed_folder(self.dc, picture, true, glyph, self.t.symbol);
        }
    }

    fn store(&self) {
        let (dc, t, b) = (self.dc, self.t, self.b);
        self.folder_sign(21, 22, 36, "\u{e8b7}");
        let name = self.row([74, 20, 16, 22]);
        label(dc, name, &b.label, t.medium, self.ink, DT_LEFT);
        let (count, faint) = (self.row([74, 44, 16, 18]), self.quiet(t.muted));
        label(dc, count, &b.glyph, t.note, faint, DT_LEFT);
    }

    fn folder(&self, glyph: &str) {
        let (dc, t, b) = (self.dc, self.t, self.b);
        // In a low window the words stand beside the sign.
        let low = self.rc.bottom <= self.p(70);
        let (sign, name, note) = if low {
            // The dot of a label is at the end of the first line.
            let end = if b.dot.is_some() { 40 } else { 14 };
            ((14, 15), [60, 11, end, 22], [60, 34, 14, 18])
        } else {
            ((17, 14), [20, 61, 16, 22], [20, 86, 16, 18])
        };
        self.folder_sign(sign.0, sign.1, 34, glyph);
        if let Some(tint) = b.dot {
            let area = self.row([17, if low { 11 } else { 14 }, 0, 22]);
            let x = self.rc.right - self.p(30);
            circle(dc, area, x, self.dpi, pick(t, tint, t.text));
        }
        label(dc, self.row(name), &b.label, t.medium, self.ink, DT_LEFT);
        let align = DT_LEFT | DT_PATH_ELLIPSIS;
        let faint = self.quiet(t.faint);
        label(dc, self.row(note), &b.glyph, t.note, faint, align);
    }

    /// A file with the name of its folder and the time of its last change.
    /// The signs and the names stand below those of the drives.
    fn recent(&self) {
        let (dc, t, b) = (self.dc, self.t, self.b);
        let mut parts = b.label.splitn(3, '\n');
        let mut part = || parts.next().unwrap_or_default();
        let (name, folder, time) = (part(), part(), part());
        let tint = self.quiet(rgb(b.dot.unwrap_or(0xdfdfdf)));
        self.sign(30, &b.glyph, 17, tint);
        let quiet = self.quiet(t.muted);
        let mut words = self.part(56, -size::INNER);
        label(dc, words, time, t.note, quiet, DT_RIGHT);
        let width = crate::ink::measure(t.note, time).map_or(0, |(w, _)| w);
        words.right -= width + self.p(size::GAP);
        let middle = (self.rc.right + self.p(size::GAP)) / 2;
        let place = RECT {
            left: middle,
            ..words
        };
        label(dc, place, folder, t.note, quiet, DT_LEFT);
        words.right = middle - self.p(size::GAP);
        label(dc, words, name, t.strong, self.ink, DT_LEFT);
    }
}

/// A file of Favorites: its picture with the name below.
fn file_card(dc: HDC, rc: RECT, b: &Button, t: &Theme, dpi: u32, lit: bool) {
    let p = |n| pixels(n, dpi);
    block(dc, rc, 0, t.panel);
    let mut tile = rc;
    tile.bottom -= p(44);
    let d = p(corner::CARD);
    let (name, kind) = b.label.split_once('\n').unwrap_or((&b.label, ""));
    let shown = b.thumbnail.upgrade();
    if !shown.is_some_and(|s| crate::ink::picture(dc, tile, d, &s, true)) {
        let mark = Emblem::Glyph(&b.glyph, b.dot.unwrap_or(0xdfdfdf));
        kind_tile(dc, tile, d, mark, kind, t, dpi);
    }
    if lit {
        crate::ink::ring(dc, tile, d, p(2), t.accent);
    }
    let mut caption = rc;
    caption.top = tile.bottom + p(3);
    label(dc, caption, name, t.medium, t.text, DT_LEFT);
}

fn thumbnail(dc: HDC, rc: RECT, what: Shown, b: &Button, t: &Theme, dpi: u32, lit: bool) {
    let p = |n| pixels(n, dpi);
    let small = rc.right <= p(56);
    let d = p(if small { corner::CELL } else { corner::PANE });
    block(dc, rc, 0, t.side);
    let mark = (b.glyph.as_str(), b.dot.unwrap_or(0xdfdfdf));
    let shown = b.thumbnail.upgrade();
    let large = shown.as_deref().filter(|_| !small && what == Shown::File);
    if large.is_some_and(|image| fills(dc, rc, d, image)) {
        if lit {
            crate::ink::ring(dc, rc, d, p(2), t.accent);
        }
        return;
    }
    // Every shape of a picture has the same place, with its line around it.
    let plate = large.is_some();
    let (inner, round) = if plate {
        empty_tile(dc, rc, d, t);
        (inset(rc, 1), d - 2)
    } else {
        (rc, d)
    };
    emblem(
        dc,
        inner,
        round,
        (what, shown.as_deref()),
        mark,
        &b.label,
        (t, dpi),
    );
    if lit {
        crate::ink::ring(dc, rc, d, p(2), t.accent);
    }
}

/// Fills a place with the middle of a picture, if not too much is cut off. One
/// with clear corners, such as a logo, has no shape that could fill it.
pub(in crate::workspace) fn fills(dc: HDC, r: RECT, round: i32, image: &surface::Surface) -> bool {
    let (pixels, w, h) = image.pixels();
    let (left, below) = (w as usize - 1, pixels.len() - w as usize);
    let solid = [0, left, below, below + left]
        .iter()
        .all(|&n| pixels[n] >> 24 == 255);
    let place = (
        (r.right - r.left).max(0) as u32,
        (r.bottom - r.top).max(0) as u32,
    );
    solid && covers((w, h), place) && crate::ink::picture(dc, r, round, image, true)
}

/// The picture of an item, the icon of its program or the mark of its kind.
pub(in crate::workspace) fn emblem(
    dc: HDC,
    rc: RECT,
    d: i32,
    (what, shown): (Shown, Option<&surface::Surface>),
    (glyph, tint): (&str, u32),
    kind: &str,
    (t, dpi): (&Theme, u32),
) {
    let p = |n| pixels(n, dpi);
    let side = rc.right - rc.left;
    if let Some(icon) = shown.filter(|_| what == Shown::Icon) {
        kind_tile(dc, rc, d, Emblem::Icon(icon), kind, t, dpi);
    } else if shown.is_some_and(|s| s.blend_rounded(dc, rc, d)) {
        // The picture fills the whole place.
    } else if what == Shown::Folder {
        if side > p(56) {
            empty_tile(dc, rc, d, t);
        }
        let (x, y) = ((rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2);
        let half = (side * 4 / 5).min(p(132)) / 2;
        let r = RECT {
            left: x - half,
            top: y - half,
            right: x + half,
            bottom: y + half,
        };
        crate::ink::signed_folder(dc, r, true, glyph, t.symbol);
    } else {
        kind_tile(dc, rc, d, Emblem::Glyph(glyph, tint), kind, t, dpi);
    }
}

fn divider(dc: HDC, rc: RECT, vertical: bool, t: &Theme, dpi: u32, lit: bool) {
    block(dc, rc, 0, t.panel);
    // The frames of the panes show the gap.
    if !lit {
        return;
    }
    let thickness = pixels(2, dpi);
    let mut bar = rc;
    if vertical {
        bar.left = (rc.right - thickness) / 2;
        bar.right = bar.left + thickness;
    } else {
        bar.top = (rc.bottom - thickness) / 2;
        bar.bottom = bar.top + thickness;
    }
    block(dc, bar, 0, t.accent);
}

/// A line of 3 pixels with a round thumb of 9.
fn slider(dc: HDC, rc: RECT, value: i32, t: &Theme, dpi: u32, s: State) {
    let p = |n| pixels(n, dpi);
    block(dc, rc, 0, t.panel);
    let left = p(7);
    let right = rc.right - left;
    let x = left + (right - left) * value / 1000;
    let middle = rc.bottom / 2;
    // An odd thickness has half a pixel on both sides of the middle.
    let thick = p(3);
    let half = (thick + 1) / 2;
    let line = |right: i32, ink: COLORREF| {
        let r = |half: i32| RECT {
            left,
            top: middle - half,
            right,
            bottom: middle + half,
        };
        if thick % 2 == 1 && !t.contrast {
            block(dc, r(half), 2, crate::ink::blend(t.panel, ink, 128));
            block(dc, r(half - 1), 0, ink);
        } else {
            block(dc, r(half), thick, ink);
        }
    };
    line(right, if t.contrast { t.text } else { rgb(0x2c2c2c) });
    line(x, t.accent);
    let side = if s.hot || s.down { 11.0 } else { 9.0 };
    let around = RECT {
        left: x - p(8),
        top: middle - p(8),
        right: x + p(8),
        bottom: middle + p(8),
    };
    crate::ink::dot(dc, around, side * dpi as f32 / 96.0, t.accent);
    if s.focus {
        crate::ink::ring(dc, rc, p(corner::ROW), p(2), t.accent);
    }
}

/// Where the mouse is and whether a dragged tab would go to this button.
#[derive(Clone, Copy)]
pub struct Pointed {
    pub hover: bool,
    pub insertion: bool,
    /// The last input came from it, so the focus is not marked.
    pub mouse: bool,
}

fn state_of(f: &Frame, r: RECT, dpi: u32, b: &Button, item: ODS_FLAGS, at: Pointed) -> State {
    let has = |flag: u32| item.0 & flag != 0;
    let disabled = has(ODS_DISABLED.0);
    State {
        disabled,
        down: has(ODS_SELECTED.0),
        focus: has(ODS_FOCUS.0) && !at.mouse,
        hot: (at.hover || b.pair != 0 && controls::hovering(b.pair)) && !disabled,
        own: at.hover && !disabled,
        insertion: at.insertion,
        files: f.files,
        title: r.bottom <= pixels(54, dpi),
        card: f.veil && r.top >= pixels(54, dpi),
        corner: f.area.and_then(|a| corner_of(a, r, dpi)),
    }
}

/// None with an icon or a picture, which can change behind the same handle.
fn button_look(b: &Button, face: Face, s: State) -> Option<Look> {
    let plain = b.icon.is_none() && b.thumbnail.strong_count() == 0;
    plain.then(|| {
        let (label, glyph) = (b.label.clone(), b.glyph.clone());
        Look::Button(face, s, label, glyph, b.count, b.dot, b.active)
    })
}

/// A button that this file draws.
pub(in crate::workspace) fn seen_button(
    id: u16,
    item: ODS_FLAGS,
    b: &Button,
    face: Face,
    at: Pointed,
) -> Option<Seen> {
    FRAME.with_borrow(|f| {
        let r = f.positions.get(&id).copied()?;
        let look = button_look(b, face, state_of(f, r, f.dpi, b, item, at))?;
        Some(Seen(r, look))
    })
}

pub fn button(info: &DRAWITEMSTRUCT, b: &Button, face: Face, (t, dpi): (&Theme, u32), at: Pointed) {
    FRAME.with_borrow_mut(|f| {
        let Some(r) = f.positions.get(&(info.CtlID as u16)).copied() else {
            return;
        };
        let rc = info.rcItem;
        let s = state_of(f, r, dpi, b, info.itemState, at);
        let look = button_look(b, face, s);
        let id = info.CtlID as u16;
        control((info.hDC, id), r, rc, (t, dpi), f, look, |dc| match face {
            Face::Thumbnail(what) => {
                thumbnail(dc, rc, what, b, t, dpi, s.focus || s.hot || s.down);
            }
            Face::Divider { vertical } => {
                divider(dc, rc, vertical, t, dpi, s.focus || s.hot || b.active);
            }
            Face::FileCard => {
                file_card(dc, rc, b, t, dpi, s.focus || s.hot || s.down || b.active);
            }
            Face::Slider => slider(dc, rc, b.count as i32, t, dpi, s),
            Face::Swatch => {
                let p = |n| pixels(n, dpi);
                block(dc, rc, 0, pick(t, 0x1b1b1b, t.bg));
                // The colours of the image stay what they are in high contrast.
                let edge = if s.hot { t.text } else { t.edge(0xffffff30) };
                let fill = rgb(b.dot.unwrap_or_default());
                crate::ink::framed(dc, rc, p(corner::CELL), fill, edge);
                if s.focus {
                    crate::ink::ring(dc, rc, p(corner::CELL), p(2), t.accent);
                }
            }
            _ => face_button(dc, rc, b, face, t, dpi, s),
        });
    });
}

fn face_button(dc: HDC, rc: RECT, b: &Button, face: Face, t: &Theme, dpi: u32, s: State) {
    let p = |n| pixels(n, dpi);
    let (hot, down) = (s.hot, s.down);
    let high = rc.bottom > p(30);
    let tab = matches!(face, Face::Tab | Face::TabClose);
    let node = matches!(face, Face::Branch { level: 1.., .. });
    let quiet = matches!(
        face,
        Face::Quiet | Face::Toggle | Face::Branch { level: 1.., .. }
    );
    let close = face == Face::Close && (hot || down);
    // A mark without words, and a frame around words.
    let bare = b.label.is_empty() || !b.glyph.is_empty();
    let sign_only = matches!(
        face,
        Face::Caption
            | Face::Close
            | Face::Icon
            | Face::Step
            | Face::FieldIcon
            | Face::Stage { .. }
    ) || face == Face::SideTool && bare;
    let main = b.active || matches!(face, Face::Strip | Face::Retry { .. });
    let framed = matches!(
        face,
        Face::Tool
            | Face::CardTool
            | Face::Strip
            | Face::Task
            | Face::Retry { .. }
            | Face::Offer(_)
    ) || face == Face::SideTool && !bare;
    // High contrast marks a chosen control with the colours of Windows.
    let marked = t.contrast && (b.active && !quiet || down);

    match face {
        Face::Stage { .. } => block(dc, rc, 0, pick(t, 0x0f0f0f, t.bg)),
        _ if s.card => block(dc, rc, 0, pick(t, 0x1b1b1b, t.bg)),
        Face::Caption
        | Face::Close
        | Face::Badge
        | Face::Tab
        | Face::TabClose
        | Face::Nav
        | Face::Branch { .. }
        | Face::Group { .. } => {}
        Face::Icon | Face::Tool if s.title => {}
        Face::Step => block(dc, rc, 0, t.panel),
        Face::SideTool
        | Face::Choice
        | Face::Fact
        | Face::Part(_)
        | Face::CardTool
        | Face::SideLink => floor(dc, rc, s.corner, t, dpi, t.side),
        Face::Segment => block(dc, rc, 0, t.fill(shade::VIEW)),
        Face::FieldIcon => block(dc, rc, 0, t.field),
        // The button lies inside its field and shows the round end of it.
        Face::Path => {
            block(dc, rc, 0, pick(t, 0x151515, t.bg));
            let field = RECT {
                right: rc.right + p(20),
                ..inset(rc, -p(1))
            };
            let edge = t.edge(shade::FIELD_EDGE);
            crate::ink::framed(dc, field, p(corner::BUTTON), t.field, edge);
        }
        Face::Strip => STRIP.ground(dc, rc, t),
        Face::Task => task().ground(dc, rc, t),
        Face::Retry { free } => state(free).ground(dc, rc, t),
        Face::Offer(look) => offer(look).ground(dc, rc, t),
        _ => floor(dc, rc, s.corner, t, dpi, t.panel),
    }
    let (fill, edge, round) = match face {
        _ if framed && s.disabled => (0xffffff07, 0xffffff0c, corner::BUTTON),
        _ if framed && main => {
            let [fill, edge] = [shade::ACTION, shade::ACTION_EDGE].map(accented_part);
            (fill, edge, corner::BUTTON)
        }
        _ if framed => (shade::BUTTON, shade::BUTTON_EDGE, corner::BUTTON),
        Face::Tab | Face::TabClose if b.active => (shade::TAB, shade::TAB_EDGE, corner::FIELD),
        Face::Tab | Face::TabClose => (shade::TAB_REST, CLEAR, corner::FIELD),
        Face::Segment if b.active => (shade::CELL, shade::CELL_EDGE, corner::CELL),
        Face::Segment => (CLEAR, CLEAR, corner::CELL),
        Face::Nav | Face::Branch { level: 0, .. } if b.active => {
            (accented_part(shade::PLACE), CLEAR, corner::BUTTON)
        }
        Face::Part(_) if b.active => (accented_part(shade::PLACE), CLEAR, corner::BUTTON),
        Face::Icon if b.active => (0xffffff18, 0xffffff17, corner::ROW),
        Face::RecentRow => (CLEAR, CLEAR, corner::ROW),
        Face::FolderCard(_) | Face::DriveCard { .. } => {
            (shade::CARD, shade::CARD_EDGE, corner::CARD)
        }
        Face::StoreCard => (shade::CARD, shade::CARD_EDGE, corner::PANE),
        _ if sign_only || node => (CLEAR, CLEAR, corner::ROW),
        _ => (CLEAR, CLEAR, corner::BUTTON),
    };
    // Both halves of a tab draw the same shape and show their part.
    let mut whole = rc;
    match face {
        Face::Part(_) => whole = crate::theme::row(rc, dpi),
        Face::Tab => whole.right += p(24),
        Face::TabClose => whole.left -= p(24),
        _ => {}
    }
    let (fill, edge) = if marked {
        (t.selected, t.selected)
    } else if close {
        (rgb(0xc42b1c), rgb(0xc42b1c))
    } else if fill == CLEAR {
        (crate::theme::rgba(CLEAR), outline(t, edge))
    } else {
        (t.fill(fill), outline(t, edge))
    };
    crate::ink::framed(dc, whole, p(round), fill, edge);
    let over = match (down, hot) {
        _ if t.contrast || close => CLEAR,
        (true, _) => shade::PRESSED,
        (_, true) => shade::HOVER,
        _ => CLEAR,
    };
    // The press reaches only one half, so both keep the lighter look.
    if tab && over != CLEAR {
        let more = if b.active {
            shade::HOVER
        } else {
            shade::TAB_HOVER
        };
        block(dc, whole, p(round), crate::theme::rgba(more));
    }
    if face == Face::TabClose {
        let side = p(26);
        let (left, top) = ((rc.right - side) / 2, (rc.bottom - side) / 2);
        let bubble = RECT {
            left,
            top,
            right: left + side,
            bottom: top + side,
        };
        if s.own {
            block(dc, bubble, p(corner::ROW), crate::theme::rgba(over));
        }
    } else if !tab {
        block(dc, whole, p(round), crate::theme::rgba(over));
    }
    if s.focus {
        let place = if tab { rc } else { whole };
        crate::ink::ring(dc, place, p(round), p(2), t.accent);
    }
    if s.insertion && tab {
        let left = if face == Face::Tab {
            rc.left
        } else {
            rc.right - p(3)
        };
        let bar = RECT {
            left,
            right: left + p(3),
            top: rc.top + p(2),
            bottom: rc.bottom - p(2),
        };
        block(dc, bar, p(3), t.accent);
    }

    let ink = if s.disabled {
        t.disabled(rgb(if sign_only { 0x7a7a7a } else { 0x898989 }))
    } else if marked {
        t.selected_text
    } else if t.contrast {
        t.text
    } else {
        match face {
            Face::Close if close => rgb(0xffffff),
            _ if framed && main => rgb(accented(0xd3caff)),
            Face::Offer(_) | Face::Tool | Face::CardTool => t.text,
            Face::Link | Face::SideLink => t.accent,
            Face::FieldIcon if b.glyph.is_empty() => t.accent,
            _ if quiet && b.active => t.accent,
            Face::Toggle => t.faint,
            Face::Tab | Face::Nav | Face::Branch { .. } | Face::Segment if b.active => t.text,
            Face::Tab if hot => t.soft,
            Face::Tab | Face::TabClose | Face::FieldIcon | Face::Step => t.muted,
            Face::Caption if b.glyph == "\u{e700}" => t.muted,
            Face::Group { .. } | Face::Segment => t.faint,
            Face::Caption
            | Face::Close
            | Face::Icon
            | Face::Quiet
            | Face::Nav
            | Face::Branch { .. }
            | Face::Path => t.soft,
            Face::SideTool if bare => t.soft,
            Face::Stage { large: false } if !b.glyph.is_empty() => t.muted,
            _ => t.text,
        }
    };
    let key = Key {
        dc,
        rc,
        dpi,
        t,
        b,
        ink,
        plain: marked || t.contrast || s.disabled,
    };
    // Files has larger words on its higher buttons.
    let small = face == Face::Toggle || s.card && face == Face::Tool;
    let words = if s.files && high && !small && !(quiet && b.active) {
        t.strong
    } else {
        t.small
    };
    match face {
        Face::Divider { .. }
        | Face::Thumbnail(_)
        | Face::FileCard
        | Face::Slider
        | Face::Swatch => {}
        Face::Badge => {
            let mark = if s.files { Mark::Files } else { Mark::Manager };
            brand(dc, mark, t, ink, (p(4), p(4)), p(24));
        }
        Face::Nav => key.nav(),
        Face::Branch { level, open } => key.branch(level, open),
        Face::Group { open } => {
            key.text(key.part(11, -30), t.tiny, DT_LEFT);
            let glyph = if open { "\u{e70d}" } else { "\u{e76c}" };
            key.sign(-18, glyph, 13, ink);
        }
        Face::Tab => key.tab(),
        Face::TabClose => sign(dc, rc, &b.glyph, p(13), t, ink),
        Face::Choice => key.choice(),
        Face::Fact => {
            let left = b.dot.map_or(6, |tint| {
                key.dot(p(6), tint);
                21
            });
            key.text(key.part(left, 0), t.strong, DT_LEFT);
        }
        Face::Part(share) => {
            let sign = (b.glyph.as_str(), b.dot.unwrap_or(0xdfdfdf));
            part(
                dc,
                rc,
                sign,
                share,
                &b.label,
                key.plain.then_some(ink),
                (t, dpi),
            );
        }
        Face::SideLink => {
            key.text(key.part(5, 0), t.small, DT_LEFT);
            let used = crate::ink::measure(t.small, &b.label).map_or(0, |(w, _)| w);
            let area = RECT {
                left: p(5) + used + p(7),
                ..rc
            };
            crate::ink::mark(dc, area, &b.glyph, (t.small_symbol, p(14)), ink, DT_LEFT);
        }
        Face::StoreCard => key.store(),
        Face::FolderCard(glyph) => key.folder(glyph),
        Face::DriveCard { used, waits } => key.drive(used, waits),
        Face::RecentRow => key.recent(),
        Face::Path => {
            key.sign(18, &b.glyph, 15, key.quiet(t.muted));
            controls::address::trail(dc, key.part(37, -4), &b.label, t, dpi);
        }
        Face::Stage { large: true } => {
            let color = if s.disabled || marked { ink } else { t.accent };
            sign(dc, rc, &b.glyph, p(28), t, color);
        }
        Face::Stage { .. } if b.glyph.is_empty() => key.text(rc, t.small, DT_CENTER),
        Face::Stage { .. } => {
            let side = match rc.right {
                side if side <= p(30) => 15,
                side if side <= p(34) => 16,
                _ => 20,
            };
            sign(dc, rc, &b.glyph, p(side), t, ink);
        }
        // The window's own marks have sizes of their own.
        Face::Caption | Face::Close => label(dc, rc, &b.glyph, t.symbol, ink, DT_CENTER),
        Face::FieldIcon if b.glyph.is_empty() => key.text(key.part(6, -6), t.tiny, DT_RIGHT),
        Face::Step => sign(dc, rc, &b.glyph, p(14), t, ink),
        Face::FieldIcon if b.glyph == "\u{e74a}" => sign(dc, rc, &b.glyph, p(15), t, ink),
        Face::FieldIcon if b.glyph == "\u{ea39}" => sign(dc, rc, &b.glyph, p(22), t, t.soft),
        Face::FieldIcon if b.glyph == "\u{e70d}" => {
            sign(dc, rc, &b.glyph, p(14), t, key.quiet(t.faint));
        }
        _ if sign_only => {
            let side = if rc.right <= p(26) { 14 } else { 16 };
            sign(dc, rc, &b.glyph, p(side), t, ink);
        }
        Face::Segment if !b.glyph.is_empty() => sign(dc, rc, &b.glyph, p(15), t, ink),
        Face::Segment => {
            let font = if b.active { t.caption } else { t.note };
            key.text(rc, font, DT_CENTER);
        }
        Face::CardTool => key.together(16, t.strong, DT_CENTER, 6),
        // The other four pixels to the edge belong to the round corner of the page.
        Face::Link => key.together(14, t.small, DT_RIGHT, 12),
        _ => {
            let side = if main && framed && !high { 14 } else { 16 };

            key.together(side, words, DT_CENTER, 6);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_written_as_steps_and_keeps_its_last_one() {
        let path = r"D:\Projects\Orbit\Renders\Hero.png";
        assert_eq!(
            steps(path, |_| true),
            "D:  /  Projects  /  Orbit  /  Renders"
        );
        let short = |line: &str| line.chars().count() < 28;
        assert_eq!(
            steps(path, short),
            "D:  /  …  /  Orbit  /  Renders".replace("Orbit  /  ", "")
        );
        assert_eq!(steps(path, |_| false), "D:  /  …  /  Renders");
        assert_eq!(steps(r"D:\Hero.png", |_| false), "D:");
        assert_eq!(steps("Hero.png", |_| false), "Hero.png");
    }

    #[test]
    fn file_captions_keep_the_extension_and_whole_graphemes() {
        use unicode_segmentation::UnicodeSegmentation;
        let fit = |name: &str| name.graphemes(true).count() <= 12;
        assert_eq!(file_caption("photo.jpg", fit), None);
        for name in ["👩🏽‍💻".repeat(80), "і\u{308}".repeat(80)] {
            let caption = file_caption(&(name.clone() + ".jpeg"), fit).unwrap();
            assert_eq!(
                caption,
                format!("{}….jpeg", name.graphemes(true).next().unwrap().repeat(6))
            );
        }
        let path = file_caption(r"D:\v1.3\work\archive.blend", fit).unwrap();
        assert!(path.starts_with(r"D:\") && path.ends_with(".blend") && fit(&path));
    }

    #[test]
    fn a_resized_edit_keeps_one_outline_and_invalidates_its_previous_bounds() {
        reset();
        let other = [14, 30, 160, 30];
        let mut bounds = [20, 100, 200, 32];
        assert_eq!(record_field(1, other, "find"), None);
        assert_eq!(record_field(2, bounds, ""), None);
        for i in 1..1001 {
            let next = [20, 100, 200 + i, 32];
            assert_eq!(record_field(2, next, ""), Some(bounds));
            assert_eq!(record_field(2, next, ""), None);
            bounds = next;
        }
        FRAME.with_borrow(|f| {
            assert_eq!(f.fields, [(1, other, "find"), (2, bounds, "")]);
        });
        reset();
    }

    #[test]
    fn a_resized_caption_invalidates_its_old_ellipsis_without_repainting_unchanged_lists() {
        reset();
        FRAME.with_borrow_mut(|f| {
            f.labels.insert(10, Text::Title);
        });
        let old = rect(96, [237, 74, 141, 28]);
        let wide = rect(96, [272, 73, 1071, 30]);
        assert!(!position(10, old));
        assert!(position(10, wide));
        assert!(!position(10, wide));
        assert!(position(10, old));
        assert!(!position(7, old));
        assert!(!position(7, wide));
        reset();
    }

    #[test]
    fn uses_a_scaled_tile_and_four_lines() -> Result<()> {
        let _win = Window::isolated(Surface::Files)?;
        for dpi in [96, 120, 144, 168, 192] {
            let bounds = rect(dpi, [0, 0, 315, 106]);
            let image = surface::Surface::new(bounds.right, bounds.bottom).unwrap();
            file_overlay(
                image.destination(),
                bounds,
                dpi,
                FileOverlay::Row(
                    "\u{e8a5}\nOrbit_Dial.png\nPNG\n20.7 MiB\n2026-12-21",
                    &Beside::Sign(0xdfdfdf),
                ),
            );
            assert!(unsafe { GdiFlush() }.as_bool());
            if !Theme::high_contrast() {
                let pixel = |x, y| image.sample(pixels(x, dpi), pixels(y, dpi)) & 0xffffff;
                assert_eq!(pixel(122, 0), 0x525252);
                assert_eq!(pixel(122, 5), 0x2a2a2a);
                assert_eq!(pixel(18, 50), 0x1e1e1e);
                assert!((36..70).any(|x| (36..70).any(|y| pixel(x, y) != 0x1e1e1e)));
                for top in [14, 34, 54, 74] {
                    assert!((108..200).any(|x| (top..top + 20).any(|y| pixel(x, y) != 0x2a2a2a)));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn border_fill_and_folder_scale_at_five_densities() -> Result<()> {
        let _win = Window::isolated(Surface::Files)?;
        for dpi in [96, 120, 144, 168, 192] {
            let bounds = rect(dpi, [0, 0, 201, 40]);
            let image = surface::Surface::new(bounds.right, bounds.bottom).unwrap();
            file_overlay(
                image.destination(),
                bounds,
                dpi,
                FileOverlay::Tab("Робочі файли"),
            );
            assert!(unsafe { GdiFlush() }.as_bool());
            if !Theme::high_contrast() {
                let pixel = |x, y| image.sample(pixels(x, dpi), pixels(y, dpi)) & 0xffffff;
                assert_eq!(pixel(100, 0), 0xbdb0ff);
                assert_eq!(pixel(100, 5), 0x3c3947);
                // The yellow of the folder, a gradient.
                assert!((0xffb000..0xfff000).contains(&pixel(20, 21)));
                assert!((40..130).any(|x| pixel(x, 20) != 0x3c3947));
                file_overlay(
                    image.destination(),
                    rect(dpi, [0, 0, 186, 30]),
                    dpi,
                    FileOverlay::Tip("Перенести вкладку сюди"),
                );
                assert!(unsafe { GdiFlush() }.as_bool());
                assert_eq!(pixel(66, 4), 0x2f2f2f);
                assert!((32..150).any(|x| pixel(x, 15) != 0x2f2f2f));
            }
        }
        Ok(())
    }

    #[test]
    fn frame_and_child_share_the_same_pixels_at_five_scale_factors() {
        for dpi in [96, 120, 144, 168, 192] {
            let t = Theme::new(dpi);
            let area = rect(dpi, [0, 0, 1024, 420]);
            let tile = rect(dpi, [774, 11, 184, 36]);
            let image = surface::Surface::new(area.right, area.bottom).unwrap();
            let mut frame = Frame {
                area: Some(Area::new((1024, 420), false, 640)),
                glass: true,
                ..Default::default()
            };
            render(image.destination(), area, area, &t, dpi, &mut frame, |dc| {
                block(dc, rect(dpi, [100, 100, 100, 100]), 0, panel(&t));
            });
            assert_eq!(image.sample(pixels(120, dpi), pixels(120, dpi)) >> 24, 255);
            if !t.contrast {
                assert_eq!(image.sample(0, 0), gradient(0, true));
                assert_eq!(image.sample(pixels(120, dpi), pixels(120, dpi)), 0xff151515);
            }
            let child =
                surface::Surface::new(tile.right - tile.left, tile.bottom - tile.top).unwrap();
            let whole = rect(dpi, [0, 0, 184, 36]);
            render(
                child.destination(),
                tile,
                whole,
                &t,
                dpi,
                &mut frame,
                |_| {},
            );
            for x in tile.left..tile.right {
                for y in [tile.top, tile.top + 3, tile.bottom - 1] {
                    assert_eq!(
                        image.sample(x, y),
                        child.sample(x - tile.left, y - tile.top),
                        "DPI {dpi}, {x}, {y}"
                    );
                }
            }
            frame.maximized = true;
            let whole = rect(dpi, [0, 0, 184, 36]);
            render(
                child.destination(),
                tile,
                whole,
                &t,
                dpi,
                &mut frame,
                |_| {},
            );
            assert_eq!(child.sample(0, 0) >> 24, 255);
        }
    }

    #[test]
    fn every_tab_has_a_ground_and_the_open_one_is_the_lightest() {
        let t = Theme::new(96);
        if t.contrast {
            return;
        }
        let ground = |active, hot| {
            let image = surface::Surface::new(120, 35).unwrap();
            let rc = RECT {
                right: 120,
                bottom: 35,
                ..Default::default()
            };
            block(image.destination(), rc, 0, rgb(0x202020));
            let b = Button {
                active,
                ..Default::default()
            };
            let state = State {
                hot,
                title: true,
                ..Default::default()
            };
            face_button(image.destination(), rc, &b, Face::Tab, &t, 96, state);
            image.sample(110, 17) & 255
        };
        let steps = [(false, false), (false, true), (true, false), (true, true)];
        let steps = steps.map(|(active, hot)| ground(active, hot));
        assert!(steps[0] >= 0x20 + 8, "{steps:x?}");
        assert!(
            steps.windows(2).all(|two| two[0] + 2 <= two[1]),
            "{steps:x?}"
        );
    }

    #[test]
    fn a_control_on_the_corner_of_the_work_area_keeps_its_line() {
        for dpi in [96, 120, 144, 168, 192] {
            let t = Theme::new(dpi);
            let a = Area::new((1024, 420), true, 640);
            let area = rect(dpi, [0, 0, 1024, 420]);
            let image = surface::Surface::new(area.right, area.bottom).unwrap();
            let mut frame = Frame {
                area: Some(a),
                own: true,
                at: (300, 200),
                ..Default::default()
            };
            render(image.destination(), area, area, &t, dpi, &mut frame, |dc| {
                let edge = t.edge(shade::WORK_EDGE);
                crate::ink::framed(
                    dc,
                    work_area(a, dpi),
                    pixels(corner::WORK, dpi),
                    t.panel,
                    edge,
                );
            });
            for place in [[833, 377, 180, 30], [218, 377, 180, 30], [833, 56, 180, 30]] {
                let tile = rect(dpi, place);
                let (w, h) = (tile.right - tile.left, tile.bottom - tile.top);
                let whole = RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                };
                let child = surface::Surface::new(w, h).unwrap();
                let corner = corner_of(a, tile, dpi);
                assert!(corner.is_some());
                render(
                    child.destination(),
                    tile,
                    whole,
                    &t,
                    dpi,
                    &mut frame,
                    |dc| floor(dc, whole, corner, &t, dpi, t.panel),
                );
                for y in 0..h {
                    for x in 0..w {
                        assert_eq!(
                            image.sample(tile.left + x, tile.top + y),
                            child.sample(x, y),
                            "DPI {dpi}, {place:?}, {x}, {y}"
                        );
                    }
                }
            }
            assert!(corner_of(a, rect(dpi, [400, 377, 180, 30]), dpi).is_none());
        }
    }

    #[test]
    fn frame_opacity_and_opaque_fallback_cover_both_stops() {
        assert_eq!(gradient(0, false), 0xff262626);
        assert_eq!(gradient(1024, false), 0xff161616);
        let [alpha, r, g, b] = gradient(0, true).to_be_bytes();
        assert_eq!(alpha, 222);
        let over_white = [r, g, b].map(|v| v + (255 - alpha));
        assert_eq!(over_white, [60; 3]);
        let high = gradient(1024, true);
        assert!(high >> 24 > u32::from(alpha) && high >> 24 < 255);
    }
}
