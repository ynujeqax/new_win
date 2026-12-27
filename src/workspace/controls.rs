//! The native controls keep their Windows accessibility and focus semantics.
//! Drawing and virtual lists only see read-only presentation data.
use super::window::{Event, emit};
use crate::theme::Theme;
use new_win::start::menu::pixels;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{Controls::*, WindowsAndMessaging::*},
    },
    core::HSTRING,
};

pub(super) mod chart;
pub(super) mod drift;
pub(super) mod gallery;
pub(super) mod knob;
pub(super) mod meter;
pub(super) mod picture;
pub(super) mod reader;
mod scroll;
mod selection;
pub(super) mod sheet;
pub(super) mod spec;
pub(super) mod way;
pub use selection::{Selection, selected};
pub(super) use selection::{advance_selection, finish_selection, selection_busy};

pub trait Rows {
    fn len(&self) -> usize;
    fn value(&self, row: usize, column: usize) -> String;
    fn multiple(&self) -> bool {
        false
    }
    /// Ctrl and Shift choose more than one row, as in a list of files. It stays
    /// a simple list in all else: no frame is drawn with the mouse.
    fn several(&self) -> bool {
        false
    }
    fn is_folder(&self, _row: usize) -> bool {
        false
    }
    /// Glyph and colour before the name. None keeps the plain text column.
    fn icon(&self, _row: usize) -> Option<(&'static str, u32)> {
        None
    }
    /// The column with a coloured circle before its text.
    fn dot(&self, _row: usize) -> Option<(usize, u32)> {
        None
    }
    fn thumbnail(&self, _row: usize) -> Option<Rc<crate::surface::Surface>> {
        None
    }
    /// The icon of a program in place of the glyph, for a row or for a tile.
    fn sign(&self, _row: usize, _tile: bool) -> Option<Rc<crate::surface::Surface>> {
        None
    }
    /// Place in a tree. None keeps a flat list without room for arrows.
    fn branch(&self, _row: usize) -> Option<Branch> {
        None
    }
    /// How many rows of its tree lead to the row. None where the rows below a
    /// branch are never branches themselves.
    fn depth(&self, _row: usize) -> Option<usize> {
        None
    }
    /// Cut, and waiting to be pasted. The name is quieter than the others.
    fn cut(&self, _row: usize) -> bool {
        false
    }
    /// The end of the name that is drawn smaller, such as a count.
    fn suffix(&self, _row: usize) -> String {
        String::new()
    }
    /// Glyph and colour that stand after the name when that end has no room.
    fn state(&self, _row: usize) -> Option<(&'static str, u32)> {
        None
    }
    /// Said while the mouse rests on the cell, also when all of it is shown.
    fn hint(&self, _row: usize, _column: usize) -> Option<String> {
        None
    }
    /// Share from 0 to 1 and colour of the tint behind a number.
    fn heat(&self, _row: usize, _column: usize) -> Option<(f32, u32)> {
        None
    }
    /// The ground of a row that matters more than the others.
    fn ground(&self, _row: usize) -> Option<u32> {
        None
    }
    /// The row names the group of rows below it.
    fn band(&self, _row: usize) -> bool {
        false
    }
    fn tint(&self, _row: usize, _column: usize) -> Option<u32> {
        None
    }
    /// A glyph before the text of a cell. Beside a number the text is a remark.
    fn mark(&self, _row: usize, _column: usize) -> Option<&'static str> {
        None
    }
    /// An amber lock in the space at the end of the cell.
    fn locked(&self, _row: usize, _column: usize) -> bool {
        false
    }
    /// A small chart in place of the text.
    fn curve(&self, _row: usize, _column: usize) -> Option<(&chart::Runs, u32)> {
        None
    }
    /// The name in the usual weight in a table that has them in medium.
    fn plain(&self, _row: usize) -> bool {
        false
    }
    /// A line between the column names and the rows.
    fn ruled(&self) -> bool {
        false
    }
    /// The row leads to another page, an arrow at its end says so.
    fn link(&self, _row: usize) -> Option<&str> {
        None
    }
    /// A row that is drawn as a whole, about something that fills up.
    fn meter(&self, _row: usize) -> Option<&meter::Meter> {
        None
    }
    /// What a tall row shows.
    fn spec(&self, _row: usize) -> Option<&spec::Spec> {
        None
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Branch {
    Closed,
    Open,
    Leaf,
    Child,
}

/// How far a row of a tree stands to the right. A very deep one goes no further,
/// or its name would have no room.
pub fn indent(depth: Option<usize>) -> i32 {
    16 * depth.unwrap_or(0).min(6) as i32
}

/// The measures of one table of the design, in logical pixels. A table without
/// them has the usual ones.
#[derive(Clone, Copy, Default)]
pub struct Grid {
    /// From the top of a row to the next one.
    pub row: i32,
    /// The left edges of the picture and of the name, and of the name of that
    /// column.
    pub icon: i32,
    pub name: i32,
    pub head: i32,
    /// Between the line of the header and the first row.
    pub lead: i32,
    /// From both sides to the mark of a chosen row.
    pub inset: i32,
    /// From a number to the right edge of its column.
    pub trail: i32,
    /// The same in the second column, where words follow it.
    pub second: Option<i32>,
    /// The same in the last column.
    pub end: i32,
    /// The column with paths. A cut one keeps the name of its file.
    pub path: Option<usize>,
    /// Names in medium weight, and a chosen row without an outline.
    pub strong: bool,
    /// Values as large as the names, and the coloured ones in bold.
    pub large: bool,
    /// A larger picture in every row, and an outline and brighter values in the
    /// chosen one.
    pub cards: bool,
}

impl Grid {
    /// From a number to the right edge of this column.
    fn after(&self, column: usize) -> i32 {
        self.second.filter(|_| column == 1).unwrap_or(self.trail)
    }
}

/// Sets the measures of a list. The page still asks for the height of the
/// header, `lead` is a part of it.
pub fn grid(list: HWND, id: u16, grid: Grid) {
    STATE.with_borrow_mut(|s| s.grids.insert(id, grid));
    style_table(list);
}

/// The height of the part of a header that holds the totals.
const TOTAL: i32 = 27;
/// The timer of a list that brings a row into view after a click on it.
const SCROLL_WAIT: usize = 43;

/// The value for the whole computer above a column name.
#[derive(Clone, PartialEq)]
pub struct Total {
    pub text: String,
    pub trend: Vec<f32>,
    pub color: u32,
}

impl Rows for Vec<Vec<String>> {
    fn len(&self) -> usize {
        self.len()
    }
    fn value(&self, row: usize, column: usize) -> String {
        self.get(row)
            .and_then(|r| r.get(column))
            .cloned()
            .unwrap_or_default()
    }
    fn ruled(&self) -> bool {
        true
    }
}

pub struct Icon(pub HICON);
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.0);
        }
    }
}

#[derive(Default)]
pub struct Button {
    pub label: String,
    pub icon: Option<Rc<Icon>>,
    pub active: bool,
    pub count: usize,
    pub symbol: bool,
    pub frame: Option<super::chrome::Face>,
    pub glyph: String,
    /// A coloured circle in place of the glyph.
    pub dot: Option<u32>,
    /// The other half of the same shape. Both light up together.
    pub pair: u16,
    pub bar: Option<super::bar::paint::Item>,
    pub(super) picture: std::rc::Weak<picture::Canvas>,
    pub(super) chart: Option<Rc<chart::Chart>>,
    pub(super) sheet: Option<Rc<sheet::Sheet>>,
    pub(super) thumbnail: std::rc::Weak<crate::surface::Surface>,
}

impl Button {
    /// Whether both look the same. A picture can change behind the same handle.
    fn same(&self, other: &Self) -> bool {
        let plain = |b: &Self| {
            b.picture.strong_count() + b.thumbnail.strong_count() == 0
                && (b.icon.is_none() || b.bar.is_some())
                && b.chart.is_none()
        };
        // An icon of the bar is never drawn over, a new one takes its place.
        let icons = match (&self.icon, &other.icon) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        let bars = match (&self.bar, &other.bar) {
            (Some(a), Some(b)) => a.same(b),
            (a, b) => a.is_none() && b.is_none(),
        };
        let sheets = match (&self.sheet, &other.sheet) {
            (Some(a), Some(b)) => a.same(b),
            (a, b) => a.is_none() && b.is_none(),
        };
        let look = |b: &Self| (b.frame, b.dot, b.active, b.count, b.symbol, b.pair);
        plain(self)
            && plain(other)
            && icons
            && bars
            && sheets
            && look(self) == look(other)
            && (&self.label, &self.glyph) == (&other.label, &other.glyph)
    }
}

#[derive(Default)]
struct State {
    theme: Option<Theme>,
    dpi: u32,
    buttons: HashMap<u16, Button>,
    tables: HashMap<u16, Rc<dyn Rows>>,
    galleries: HashMap<u16, gallery::Grid>,
    band: Option<(u16, gallery::Band)>,
    /// The folder that would receive the dragged files.
    drop: Option<(u16, usize)>,
    /// The row that has a field instead of its name, and the frame around it.
    naming: Option<(u16, usize, RECT)>,
    batches: std::collections::VecDeque<selection::Batch>,
    headers: HashMap<u16, Vec<(String, bool)>>,
    edits: HashSet<u16>,
    composing: Option<u16>,
    cues: HashMap<u16, String>,
    /// Sorted column and whether the order is descending.
    sorts: HashMap<u16, (usize, bool)>,
    /// What a list without rows says instead of them.
    vacant: HashMap<u16, [&'static str; 3]>,
    hot: Option<(u16, usize)>,
    /// Columns of the row under the mouse whose text is cut short.
    cut: Cell<u64>,
    totals: HashMap<(u16, usize), Total>,
    hot_total: Option<(u16, usize)>,
    /// The list whose header is being dragged to another place.
    moving: Option<u16>,
    /// Lists whose page sets the widths itself.
    sizable: HashSet<u16>,
    sizing: Option<u16>,
    fitting: bool,
    /// Lists whose rows are drawn by `spec`.
    tall: HashSet<u16>,
    /// Lists with measures of their own, see `grid`.
    grids: HashMap<u16, Grid>,
    /// Lists of the side panel, see `card_rows`.
    cards: HashSet<u16>,
    /// Lists of the panes that are not in use.
    muted: HashSet<u16>,
    /// The names of the drives before the first folder of a path.
    drives: HashMap<u8, String>,
    /// The address begins with the name of a phone.
    phone: bool,
    /// What the rows of plain lists showed when they were last drawn.
    drawn: RefCell<HashMap<(u16, usize), u64>>,
    /// Focus marks stay hidden while the mouse is in use.
    mouse: bool,
    hover: u16,
    tab_insertion: Option<u16>,
    syncing: bool,
    uk: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    /// The picture of the caret, see `caret`.
    static CARET: Cell<HBITMAP> = const { Cell::new(HBITMAP(std::ptr::null_mut())) };
}

/// For the few words that a control says by itself.
pub fn speak(uk: bool) {
    STATE.with_borrow_mut(|s| s.uk = uk);
}

pub fn speaks_uk() -> bool {
    STATE.with_borrow(|s| s.uk)
}

pub fn initialize(dpi: u32, accent: u32) -> (HFONT, Option<Theme>) {
    let mut theme = Theme::new(dpi);
    theme.set_accent(accent);
    let font = theme.normal;
    STATE.with_borrow_mut(|s| {
        s.dpi = dpi;
        (font, s.theme.replace(theme))
    })
}

pub fn clear() {
    STATE.set(State::default());
}
pub fn themed<T: Default>(draw: impl FnOnce(&Theme, u32, u16) -> T) -> T {
    STATE.with_borrow(|s| {
        let theme = s.theme.as_ref();
        theme.map_or_else(T::default, |t| draw(t, s.dpi, s.hover))
    })
}
pub fn font() -> HFONT {
    STATE.with_borrow(|s| s.theme.as_ref().map(|t| t.normal).unwrap_or_default())
}

/// For a short field among small words, after every layout.
pub fn small(hwnd: HWND) {
    let font = STATE.with_borrow(|s| s.theme.as_ref().map(|t| t.small));
    send(hwnd, WM_SETFONT, font.unwrap_or_default().0 as usize, 0);
}

/// The letters of a field with a frame, the same as of its hint.
pub fn note(hwnd: HWND) {
    let font = STATE.with_borrow(|s| s.theme.as_ref().map(|t| t.note));
    let font = font.unwrap_or_default().0 as isize;
    if send(hwnd, WM_GETFONT, 0, 0) != font {
        send(hwnd, WM_SETFONT, font as usize, 0);
    }
}

/// The width of a text without the scale of the display.
fn logical_width(text: &str, font: impl Fn(&Theme) -> HFONT) -> Option<i32> {
    STATE.with_borrow(|s| {
        let (width, _) = crate::ink::measure(font(s.theme.as_ref()?), text)?;
        let dpi = s.dpi.max(1) as i32;
        Some((width * 96 + dpi - 1) / dpi)
    })
}
pub fn title_width(text: &str) -> Option<i32> {
    logical_width(text, |t| t.page)
}
/// The width of the words on a small button.
pub fn button_width(text: &str) -> Option<i32> {
    logical_width(text, |t| t.small)
}
/// How wide a button is that has a mark and words, or words alone.
pub fn command_width(text: &str, mark: bool) -> i32 {
    bare_width(text, mark).clamp(96, 240)
}
/// The same without a frame. Its words always begin and end 16 from the edge,
/// so the space to the next button is known.
pub fn bare_width(text: &str, mark: bool) -> i32 {
    let words = logical_width(text, |t| t.strong).unwrap_or(120);
    words + 32 + if mark { 23 } else { 0 }
}
pub fn tiny_width(text: &str) -> Option<i32> {
    logical_width(text, |t| t.tiny)
}
/// A value that opens a menu, alone or with the arrow of `Face::Choice`. The
/// ground under the pointer ends where the button does, so it is only as wide
/// as what it holds.
pub fn choice_width(text: &str, dot: bool, arrow: bool) -> i32 {
    let words = logical_width(text, |t| if arrow { t.small } else { t.strong });
    let around = if arrow { 42 } else { 12 };
    words.unwrap_or(80) + around + if dot { 15 } else { 0 }
}
/// The same for a command among the places of the side bar. Its mark stands
/// in line with theirs.
pub fn nav_width(text: &str) -> i32 {
    logical_width(text, |t| t.body).unwrap_or(80) + 37 + 11
}

/// The example text of an empty field.
pub fn cue(edit: HWND, text: &str) {
    let text = HSTRING::from(text);
    send(edit, EM_SETCUEBANNER, 1, text.as_ptr() as isize);
}

/// A list of a pane that is not in use shows its chosen row quietly.
pub fn muted_rows(list: HWND, muted: bool) {
    let id = unsafe { GetDlgCtrlID(list) } as u16;
    let changed = STATE.with_borrow_mut(|s| match muted {
        true => s.muted.insert(id),
        false => s.muted.remove(&id),
    });
    if changed {
        let _ = unsafe { InvalidateRect(Some(list), None, false) };
    }
}

/// The names stand at the beginning of a path instead of the letters.
pub fn name_drives(names: HashMap<u8, String>) {
    STATE.with_borrow_mut(|s| s.drives = names);
}
/// The folders of a phone make no path of Windows, but look like one.
pub fn address_of_phone(phone: bool) {
    STATE.with_borrow_mut(|s| s.phone = phone);
}
pub fn high_contrast() -> bool {
    STATE.with_borrow(|s| s.theme.as_ref().is_some_and(|t| t.contrast))
}
#[cfg(test)]
pub fn test_contrast() {
    STATE.with_borrow_mut(|s| s.theme.as_mut().unwrap().contrast = true);
}
pub fn edit(hwnd: HWND, id: u16, read_only: bool) {
    STATE.with_borrow_mut(|s| {
        s.edits.insert(id);
    });
    if !read_only {
        unsafe {
            let _ = windows::Win32::UI::Shell::SetWindowSubclass(
                hwnd,
                Some(edit_proc),
                usize::from(id),
                0,
            );
        }
        crate::surface::field::take_whole(hwnd);
    }
}

/// Windows hides focus marks until a key is used. Returns true on a change.
pub fn use_mouse(mouse: bool) -> bool {
    let mut always = windows::core::BOOL(0);
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETKEYBOARDCUES,
            0,
            Some((&raw mut always).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    let mouse = mouse && !always.as_bool() && !high_contrast();
    STATE.with_borrow_mut(|s| std::mem::replace(&mut s.mouse, mouse) != mouse)
}

/// The list draws the row under the pointer slightly lighter.
pub fn hot_row(owner: HWND, row: Option<(u16, usize)>) {
    let old = STATE.with_borrow_mut(|s| std::mem::replace(&mut s.hot, row));
    if old == row {
        return;
    }
    for (id, row) in [old, row].into_iter().flatten() {
        if let Ok(list) = unsafe { GetDlgItem(Some(owner), i32::from(id)) } {
            send(list, LVM_REDRAWITEMS, row, row as isize);
        }
    }
}

pub fn sorted(list: HWND, id: u16, column: usize, descending: bool) {
    let next = (column, descending);
    if STATE.with_borrow_mut(|s| s.sorts.insert(id, next)) != Some(next) {
        repaint_header(list);
    }
    if high_contrast() {
        arrow(header(list), column, descending);
    }
}

/// The header of Windows shows the order only when it is told.
fn arrow(head: HWND, column: usize, descending: bool) {
    let sorted = if descending { HDF_SORTDOWN } else { HDF_SORTUP };
    for n in 0..send(head, HDM_GETITEMCOUNT, 0, 0).max(0) as usize {
        let mut item = HDITEMW {
            mask: HDI_FORMAT,
            ..Default::default()
        };
        if send(head, HDM_GETITEMW, n, &raw mut item as isize) == 0 {
            continue;
        }
        let before = item.fmt;
        item.fmt.0 &= !(HDF_SORTUP.0 | HDF_SORTDOWN.0);
        if n == column {
            item.fmt.0 |= sorted.0;
        }
        if item.fmt != before {
            send(head, HDM_SETITEMW, n, &raw const item as isize);
        }
    }
}

pub fn total(list: HWND, id: u16, column: usize, total: Total) {
    let changed = STATE.with_borrow_mut(|s| {
        let old = s.totals.insert((id, column), total.clone());
        old.as_ref() != Some(&total)
    });
    if changed {
        repaint_header(list);
    }
}

/// The header has only the names again.
pub fn no_totals(list: HWND, id: u16) {
    let changed = STATE.with_borrow_mut(|s| {
        let before = s.totals.len();
        s.totals.retain(|key, _| key.0 != id);
        s.totals.len() != before
    });
    if changed {
        repaint_header(list);
    }
}

/// The column whose total is at this point of the header. Its name below sorts.
/// High contrast draws the plain header of Windows, without totals.
pub fn total_at(list: HWND, id: u16, (x, y): (i32, i32)) -> Option<usize> {
    let mut hit = HDHITTESTINFO {
        pt: POINT { x, y },
        ..Default::default()
    };
    let data = std::ptr::from_mut(&mut hit) as isize;
    let column = usize::try_from(send(header(list), HDM_HITTEST, 0, data)).ok()?;
    STATE.with_borrow(|s| {
        let shown = s.theme.as_ref().is_some_and(|t| !t.contrast)
            && hit.flags == HHT_ONHEADER
            && y < pixels(TOTAL, s.dpi)
            && s.totals.contains_key(&(id, column));
        shown.then_some(column)
    })
}

pub fn hot_total(list: HWND, id: u16, column: Option<usize>) {
    let next = column.map(|column| (id, column));
    if STATE.with_borrow_mut(|s| std::mem::replace(&mut s.hot_total, next)) != next {
        repaint_header(list);
    }
}

/// The name of the column whose header is under a point of the screen, and its
/// place there.
pub fn caption_at(list: HWND, id: u16, point: POINT) -> Option<(RECT, String)> {
    let header = header(list);
    let mut hit = HDHITTESTINFO {
        pt: point,
        ..Default::default()
    };
    unsafe {
        ScreenToClient(header, &mut hit.pt).ok().ok()?;
        let data = std::ptr::from_mut(&mut hit) as isize;
        let column = usize::try_from(send(header, HDM_HITTEST, 0, data)).ok()?;
        let mut place = RECT::default();
        send(header, HDM_GETITEMRECT, column, &raw mut place as isize);
        let _ = MapWindowPoints(Some(header), None, {
            let corners = std::ptr::from_mut(&mut place).cast::<POINT>();
            std::slice::from_raw_parts_mut(corners, 2)
        });
        let name = STATE.with_borrow(|s| Some(s.headers.get(&id)?.get(column)?.0.clone()))?;
        Some((place, name))
    }
}

pub fn header(list: HWND) -> HWND {
    HWND(send(list, LVM_GETHEADER, 0, 0) as *mut _)
}

fn repaint_header(list: HWND) {
    let header = header(list);
    if !header.is_invalid() {
        unsafe {
            let _ = InvalidateRect(Some(header), None, false);
        }
    }
}

/// The visible width of a list. Its native scroll bar lies past it.
pub fn list_width(list: HWND) -> i32 {
    let mut r = RECT::default();
    let _ = unsafe { GetClientRect(list, &mut r) };
    r.right.min(scroll::width(list))
}
/// What a list has past its visible part.
pub fn list_extra(list: HWND) -> i32 {
    scroll::hidden(list)
}

/// Fill the whole width. The first column takes the rest.
pub fn fit_columns(list: HWND, fixed: &[(usize, i32)], first: usize) {
    let width = list_width(list);
    if width <= 0 {
        return;
    }
    let taken: i32 = fixed.iter().map(|c| c.1).sum();
    let rest = (width - taken).max(1);
    // Shrink before growing, so the sum never asks for a horizontal bar.
    let mut widths = vec![(first, rest)];
    widths.extend_from_slice(fixed);
    widths.sort_by_key(|&(n, w)| w - send(list, LVM_GETCOLUMNWIDTH, n, 0) as i32);
    widths.retain(|&(n, w)| send(list, LVM_GETCOLUMNWIDTH, n, 0) != w as isize);
    if widths.is_empty() {
        return;
    }
    // The list would draw all its rows after every column. A hidden one must
    // not get the message, which would show it.
    let visible = unsafe { IsWindowVisible(list) }.as_bool();
    if visible {
        send(list, WM_SETREDRAW, 0, 0);
    }
    STATE.with_borrow_mut(|s| s.fitting = true);
    for (n, w) in widths {
        send(list, LVM_SETCOLUMNWIDTH, n, w as isize);
    }
    STATE.with_borrow_mut(|s| s.fitting = false);
    if visible {
        send(list, WM_SETREDRAW, 1, 0);
        let whole = RDW_INVALIDATE | RDW_FRAME | RDW_ALLCHILDREN;
        let _ = unsafe { RedrawWindow(Some(list), None, None, whole) };
    }
}

/// The edges in the header can be dragged. The page itself sets the widths.
pub fn sizable_columns(id: u16) {
    STATE.with_borrow_mut(|s| s.sizable.insert(id));
}

/// The width that shows the whole column in the rows on screen.
pub fn content_width(list: HWND, id: u16, column: usize) -> i32 {
    let first = first_row(list);
    let count = send(list, LVM_GETCOUNTPERPAGE, 0, 0).max(0) as usize + 1;
    STATE.with_borrow(|s| {
        let Some(t) = s.theme.as_ref() else {
            return 0;
        };
        let px = |v| pixels(v, s.dpi);
        let font = if t.contrast { t.normal } else { t.note };
        let width_in = |font, text: &str| crate::ink::measure(font, text).map_or(0, |(w, _)| w);
        let measure = |text: &str| width_in(font, text);
        let name = s.headers.get(&id).and_then(|names| names.get(column));
        // The arrow of the sorted column stands after its name.
        let mut width = name.map_or(0, |(name, _)| width_in(t.small, name) + px(22));
        if let Some(rows) = s.tables.get(&id) {
            for row in first..rows.len().min(first + count) {
                let dot = rows.dot(row).is_some_and(|(n, _)| n == column);
                let mark = dot || rows.mark(row, column).is_some();
                width =
                    width.max(measure(&rows.value(row, column)) + px(if mark { 21 } else { 0 }));
            }
        }
        // The margins of a cell. The last one leaves room for the scroll bar.
        let last = send(
            header(list),
            HDM_ORDERTOINDEX,
            send(header(list), HDM_GETITEMCOUNT, 0, 0) as usize - 1,
            0,
        );
        width + px(if last == column as isize { 37 } else { 18 })
    })
}

/// A drag of an edge never changes the header itself: the page answers.
fn edge(list: HWND, n: &NMHEADERW) -> Option<LRESULT> {
    let id = unsafe { GetDlgCtrlID(list) } as u16;
    if !STATE.with_borrow(|s| s.sizable.contains(&id)) {
        return None;
    }
    let column = usize::try_from(n.iItem).ok()?;
    match n.hdr.code {
        HDN_BEGINTRACKA | HDN_BEGINTRACKW => STATE.with_borrow_mut(|s| s.sizing = Some(id)),
        HDN_ENDTRACKA | HDN_ENDTRACKW => {
            STATE.with_borrow_mut(|s| s.sizing = None);
            emit(Event::ColumnsSet);
        }
        HDN_DIVIDERDBLCLICKA | HDN_DIVIDERDBLCLICKW => {
            emit(Event::ColumnFit(id, column));
            return Some(LRESULT(0));
        }
        HDN_ITEMCHANGINGA | HDN_ITEMCHANGINGW
            if STATE.with_borrow(|s| s.sizing == Some(id) && !s.fitting) =>
        {
            let item = unsafe { n.pitem.as_ref() }?;
            if !item.mask.contains(HDI_WIDTH) {
                return None;
            }
            let mut r = RECT::default();
            send(n.hdr.hwndFrom, HDM_GETITEMRECT, column, &raw mut r as isize);
            emit(Event::ColumnEdge(id, column, r.left + item.cxy));
            return Some(LRESULT(1));
        }
        _ => {}
    }
    None
}

/// The headers can be dragged. The page itself moves its columns then.
pub fn movable_columns(list: HWND) {
    let style = LVS_EX_HEADERDRAGDROP as usize;
    send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, style, style as isize);
    style_table(list);
}

pub fn column_order(list: HWND, order: &[i32]) {
    send(
        list,
        LVM_SETCOLUMNORDERARRAY,
        order.len(),
        order.as_ptr() as isize,
    );
}

/// `into` is the picture that is asked for, or None for the edit itself.
fn draw_cue(hwnd: HWND, id: u16, into: Option<HDC>) {
    let mut r = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut r) }.is_err() {
        return;
    }
    STATE.with_borrow(|s| {
        let (Some(t), Some(cue)) = (&s.theme, s.cues.get(&id)) else {
            return;
        };
        // The part after the dot is the keyboard shortcut.
        let (text, keys) = cue.split_once(super::chrome::PARTS).unwrap_or((cue, ""));
        let quiet = if t.contrast {
            t.muted
        } else {
            crate::theme::rgb(0xb8b8b8)
        };
        r.left += pixels(INSET, s.dpi);
        r.right -= pixels(INSET, s.dpi);
        let line = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
        unsafe {
            let dc = into.unwrap_or_else(|| GetDC(Some(hwnd)));
            if !dc.is_invalid() {
                let keys_width = crate::ink::measure(t.tiny, keys).map_or(0, |(w, _)| w);
                let room = r.right - r.left - keys_width - pixels(8, s.dpi);
                let wanted = crate::ink::measure(t.note, text).map_or(0, |(w, _)| w);
                let mut left = r;
                if wanted <= room {
                    crate::ink::text(dc, r, keys, t.tiny, t.faint, line | DT_RIGHT);
                    left.right -= keys_width;
                }
                crate::ink::text(dc, left, text, t.note, quiet, line | DT_END_ELLIPSIS);
                if into.is_none() {
                    ReleaseDC(Some(hwnd), dc);
                }
            }
        }
    });
}

pub fn composing(id: u16) -> bool {
    STATE.with_borrow(|s| s.composing == Some(id))
}

/// The caret of the design, wider and in the accent colour. It replaces the one
/// that a field has just made. That one was higher than the field, and its last
/// line stayed below the text.
unsafe fn caret(field: HWND) {
    use windows::Win32::UI::Shell::DefSubclassProc;
    let look = STATE.with_borrow(|s| {
        let theme = s.theme.as_ref().filter(|t| !t.contrast)?;
        Some((theme.accent.0 ^ theme.field.0, pixels(2, s.dpi)))
    });
    let Some((mask, width)) = look else { return };
    unsafe {
        let mut area = RECT::default();
        let _ = GetClientRect(field, &mut area);
        let mut own = 0u32;
        let to = Some((&raw mut own).cast());
        let _ = SystemParametersInfoW(SPI_GETCARETWIDTH, 0, to, Default::default());
        let size = (width.max(own as i32), area.bottom);
        // The colours of a bitmap are in the other order.
        let mask = (mask & 0xff) << 16 | mask & 0xff00 | mask >> 16 & 0xff;
        let mask = vec![mask; (size.0 * size.1).max(0) as usize];
        let shape = CreateBitmap(size.0, size.1, 1, 32, Some(mask.as_ptr().cast()));
        if CreateCaret(field, Some(shape), 0, 0).is_err() {
            let _ = DeleteObject(shape.into());
            return;
        }
        let _ = DeleteObject(CARET.replace(shape).into());
        // The field puts its caret back to the end of the selection.
        let (mut from, mut to) = (0u32, 0u32);
        let ends = (WPARAM(&raw mut from as usize), LPARAM(&raw mut to as isize));
        DefSubclassProc(field, EM_GETSEL, ends.0, ends.1);
        DefSubclassProc(field, EM_SETSEL, WPARAM(from as usize), LPARAM(to as isize));
        let _ = ShowCaret(Some(field));
    }
}

/// The caret of an empty field stands before the hint, not on its first letter.
fn before_cue(field: HWND, id: u16) {
    let look = STATE.with_borrow(|s| {
        let shown = s.cues.contains_key(&id) && s.composing != Some(id);
        shown.then_some((pixels(INSET, s.dpi), pixels(4, s.dpi)))
    });
    let mut at = POINT::default();
    unsafe {
        if let Some((text, back)) = look
            && windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() == field
            && GetCaretPos(&mut at).is_ok()
            && at.x == text
        {
            let _ = SetCaretPos(text - back, at.y);
        }
    }
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    let control = id as u16;
    if msg == WM_IME_STARTCOMPOSITION {
        STATE.with_borrow_mut(|s| s.composing = Some(control));
    }
    if msg == WM_NCDESTROY {
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(edit_proc), id);
        }
    }
    // The system cue is too dark on this background and cannot be recoloured.
    if msg == EM_SETCUEBANNER && l.0 != 0 && !high_contrast() {
        let cue = unsafe { windows::core::PCWSTR(l.0 as *const u16).to_string() };
        STATE.with_borrow_mut(|s| s.cues.insert(control, cue.unwrap_or_default()));
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, true);
        }
        return LRESULT(1);
    }
    // Ask the edit itself. A sent message would come back to this function.
    let empty = || unsafe { DefSubclassProc(hwnd, WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0)).0 == 0 };
    let before = msg != WM_NCDESTROY && empty();
    // The cue goes over the whole field, also when only a part of it is asked
    // for. Its ground must be new, or the words lie over themselves and look bold.
    if msg == WM_PAINT && before && !composing(control) {
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, true);
        }
    }
    // The native control commits or cancels the edit before we notify the screen.
    let result = unsafe { DefSubclassProc(hwnd, msg, w, l) };
    if msg != WM_NCDESTROY {
        if before != empty() {
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, true);
            }
        } else if matches!(msg, WM_PAINT | WM_PRINTCLIENT) && before && !composing(control) {
            let into = (msg == WM_PRINTCLIENT).then_some(HDC(w.0 as *mut _));
            // The caret inverts what is under it, so it must not change meanwhile.
            let hidden = into.is_none() && unsafe { HideCaret(Some(hwnd)) }.is_ok();
            draw_cue(hwnd, control, into);
            if hidden {
                let _ = unsafe { ShowCaret(Some(hwnd)) };
            }
        }
    }
    // Only these make the field create its caret again.
    let focused = || unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() == hwnd };
    if matches!(msg, WM_SETFOCUS | WM_SETFONT | WM_INPUTLANGCHANGE | WM_SIZE) && focused() {
        unsafe { caret(hwnd) };
    }
    if msg != WM_NCDESTROY && empty() {
        before_cue(hwnd, control);
    }
    if matches!(msg, WM_IME_ENDCOMPOSITION | WM_KILLFOCUS | WM_NCDESTROY) && composing(control) {
        STATE.with_borrow_mut(|s| s.composing = None);
        if msg != WM_NCDESTROY {
            emit(Event::Change(control));
        }
    }
    result
}

// Keep the actual EDIT buffer, selection and accessibility value intact.
// If subclass installation fails the plain editable path still works.
pub fn path_edit(hwnd: HWND) {
    unsafe {
        let _ = windows::Win32::UI::Shell::SetWindowSubclass(hwnd, Some(path_proc), 1, 0);
    }
}

unsafe extern "system" fn path_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    use windows::Win32::UI::{
        Input::KeyboardAndMouse::GetFocus,
        Shell::{DefSubclassProc, RemoveWindowSubclass},
    };
    unsafe {
        if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(path_proc), id);
        }
        if matches!(msg, WM_PAINT | WM_PRINTCLIENT) && GetFocus() != hwnd {
            let n = GetWindowTextLengthW(hwnd);
            if (1..=32767).contains(&n) {
                let mut text = vec![0; n as usize + 1];
                let len = GetWindowTextW(hwnd, &mut text) as usize;
                if len != 0 && msg == WM_PRINTCLIENT {
                    draw_path(hwnd, HDC(w.0 as *mut _), &text[..len]);
                    return LRESULT(0);
                }
                if len != 0 {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = BeginPaint(hwnd, &mut ps);
                    draw_path(hwnd, dc, &text[..len]);
                    let _ = EndPaint(hwnd, &ps);
                    return LRESULT(0);
                }
            }
        }
        if msg == WM_LBUTTONDOWN
            && GetFocus() != hwnd
            && let Some(folder) = crumb_at(hwnd, i32::from(l.0 as i16))
        {
            emit(Event::Crumb(folder));
            return LRESULT(0);
        }
        let result = DefSubclassProc(hwnd, msg, w, l);
        if matches!(msg, WM_SETFOCUS | WM_KILLFOCUS | WM_SETTEXT | WM_SIZE) {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        result
    }
}

/// From the edge of a field to its text.
const INSET: i32 = 7;
/// Between two folders of a path, and in place of the ones that do not fit.
const STEP: i32 = 24;
const CUT: i32 = 36;
/// From the end of a name to the arrow after it.
const ARROW: i32 = 6;

struct Crumb {
    path: std::path::PathBuf,
    name: String,
    left: i32,
    right: i32,
}

/// Folders from the drive to the current one that fit in the field. The last
/// one always stays. None for text that is not a full path or on a phone.
fn crumbs(text: &str, width: i32, t: &Theme, dpi: u32) -> Option<(bool, Vec<Crumb>)> {
    let path = std::path::Path::new(text);
    if t.contrast || !path.is_absolute() && !STATE.with_borrow(|s| s.phone) {
        return None;
    }
    let (gap, dots) = (pixels(STEP, dpi), pixels(CUT, dpi));
    let mut room = width;
    let mut found: Vec<Crumb> = Vec::new();
    let mut cut = false;
    let folders = path
        .ancestors()
        .filter(|folder| !folder.as_os_str().is_empty());
    for (n, folder) in folders.enumerate() {
        let name = match folder.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => root_name(&folder.to_string_lossy()),
        };
        let font = if n == 0 { t.caption } else { t.note };
        let size = crate::ink::measure(font, &name)?.0;
        if n > 0 && size + gap + dots > room {
            cut = true;
            break;
        }
        room -= size + gap;
        found.push(Crumb {
            path: folder.to_owned(),
            name,
            left: 0,
            right: size,
        });
    }
    found.reverse();
    let mut x = if cut { dots } else { 0 };
    for crumb in &mut found {
        (crumb.left, crumb.right) = (x, x + crumb.right);
        x = crumb.right + gap;
    }
    Some((cut, found))
}

/// "Projects (D:)", or only the letter while the name is not known.
fn root_name(root: &str) -> String {
    let short = root.trim_end_matches('\\');
    let letter = match short.as_bytes() {
        [letter, b':'] => letter.to_ascii_uppercase(),
        _ => 0,
    };
    STATE.with_borrow(|s| match s.drives.get(&letter) {
        Some(name) => format!("{name} ({short})"),
        None => short.to_owned(),
    })
}

fn crumb_at(hwnd: HWND, x: i32) -> Option<std::path::PathBuf> {
    let mut r = RECT::default();
    let mut text = [0; 1024];
    unsafe { GetClientRect(hwnd, &mut r).ok()? };
    let len = unsafe { GetWindowTextW(hwnd, &mut text) } as usize;
    STATE.with_borrow(|s| {
        let inset = pixels(INSET, s.dpi);
        let text = String::from_utf16_lossy(&text[..len]);
        let (_, mut list) = crumbs(&text, r.right - 2 * inset, s.theme.as_ref()?, s.dpi)?;
        // The current folder opens the field for typing instead.
        list.pop();
        let slack = pixels(4, s.dpi);
        list.into_iter()
            .find(|c| (c.left - slack..c.right + slack).contains(&(x - inset)))
            .map(|c| c.path)
    })
}

fn draw_path(hwnd: HWND, dc: HDC, text: &[u16]) {
    let mut r = RECT::default();
    if dc.is_invalid() || unsafe { GetClientRect(hwnd, &mut r) }.is_err() {
        return;
    }
    themed(|theme, dpi, _| unsafe {
        let state = SaveDC(dc);
        if state == 0 {
            return;
        }
        crate::ink::together(dc, r, || {
            crate::ink::rounded(dc, r, 0, theme.field);
            r.left += pixels(INSET, dpi);
            r.right -= pixels(INSET, dpi);
            trail(dc, r, &String::from_utf16_lossy(text), theme, dpi);
        });
        let _ = RestoreDC(dc, state);
    });
}

/// The folders of a path with arrows between them.
pub(super) fn trail(dc: HDC, r: RECT, text: &str, theme: &Theme, dpi: u32) {
    let line = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;
    let Some((cut, list)) = crumbs(text, r.right - r.left, theme, dpi) else {
        let align = line | DT_PATH_ELLIPSIS;
        // The name of a page stands like the last folder of a path.
        return crate::ink::text(dc, r, text, theme.caption, theme.text, align);
    };
    let arrow = |left| {
        let left = left + pixels(ARROW, dpi);
        let area = RECT { left, ..r };
        let look = (theme.small_symbol, pixels(12, dpi));
        crate::ink::mark(dc, area, "\u{e76c}", look, theme.faint, DT_LEFT);
    };
    if cut {
        crate::ink::text(dc, r, "…", theme.note, theme.soft, line);
        arrow(r.left + pixels(CUT - STEP, dpi));
    }
    let last = list.len() - 1;
    for (n, crumb) in list.iter().enumerate() {
        let area = RECT {
            left: r.left + crumb.left,
            right: (r.left + crumb.right).min(r.right),
            ..r
        };
        let (font, color) = if n == last {
            (theme.caption, theme.text)
        } else {
            (theme.note, theme.soft)
        };
        crate::ink::text(dc, area, &crumb.name, font, color, line);
        if n != last {
            arrow(area.right);
        }
    }
}

/// Whether the button looks different now.
pub fn button(id: u16, button: Button) -> bool {
    STATE.with_borrow_mut(|s| {
        let changed = !s.buttons.get(&id).is_some_and(|old| old.same(&button));
        let last = s.buttons.get(&id).and_then(|old| old.chart.as_ref());
        if let (Some(chart), Some(last)) = (&button.chart, last) {
            chart.follow(last);
        }
        s.buttons.insert(id, button);
        changed
    })
}
pub fn is_button(id: u16) -> bool {
    STATE.with_borrow(|s| s.buttons.contains_key(&id))
}
pub fn set_button_active(id: u16, active: bool) {
    STATE.with_borrow_mut(|s| {
        if let Some(button) = s.buttons.get_mut(&id) {
            button.active = active;
        }
    });
}
/// Another pointer than the usual one. A film on a full screen has none.
pub fn cursor(id: u16) -> bool {
    let (face, film) = STATE.with_borrow(|s| {
        let button = s.buttons.get(&id);
        let canvas = button.and_then(|b| b.picture.upgrade());
        let alone = canvas.is_some_and(|c| c.player.get().is_some_and(|p| !p.controls.get()));
        (button.and_then(|b| b.frame), alone)
    });
    if film {
        unsafe { SetCursor(None) };
        return true;
    }
    let Some(super::chrome::Face::Divider { vertical }) = face else {
        return false;
    };
    unsafe {
        let name = if vertical { IDC_SIZEWE } else { IDC_SIZENS };
        if let Ok(cursor) = LoadCursorW(None, name) {
            SetCursor(Some(cursor));
            return true;
        }
    }
    false
}

/// Windows only asks for the pointer when the mouse moves.
pub fn renew_cursor(child: HWND) {
    let mut at = POINT::default();
    unsafe {
        if GetCursorPos(&mut at).is_ok() && WindowFromPoint(at) == child {
            let moved = (WM_MOUSEMOVE << 16 | HTCLIENT) as isize;
            let own = Some(WPARAM(child.0 as usize));
            SendMessageW(child, WM_SETCURSOR, own, Some(LPARAM(moved)));
        }
    }
}

pub fn hover(id: u16) -> u16 {
    STATE.with_borrow_mut(|s| std::mem::replace(&mut s.hover, id))
}

pub fn tab_insertion(id: Option<u16>) -> Option<u16> {
    STATE.with_borrow_mut(|s| std::mem::replace(&mut s.tab_insertion, id))
}

/// The chart under a point of its button and the place on its time axis.
pub fn plot_at(id: u16, size: (i32, i32), point: (i32, i32)) -> Option<(usize, f32)> {
    STATE.with_borrow(|s| {
        let chart = s.buttons.get(&id)?.chart.as_ref()?;
        chart.plot_at(s.theme.as_ref()?, s.dpi, size, point)
    })
}

/// The bar of a history at a place of its canvas, in the units of the layout.
pub fn day_at(id: u16, x: i32, width: i32) -> Option<usize> {
    STATE.with_borrow(|s| match s.buttons.get(&id)?.sheet.as_deref()? {
        sheet::Sheet::Days(days) => days.at(x, width),
        _ => None,
    })
}

/// What the card of a chosen line has no room for, `None` for another canvas.
pub fn cut_facts(id: u16, size: (i32, i32)) -> Option<Option<String>> {
    STATE.with_borrow(|s| {
        let sheet = s.buttons.get(&id)?.sheet.as_deref()?;
        sheet.cut(s.theme.as_ref()?, s.dpi, size)
    })
}

/// Has the curves of a chart drawn again that stood so late before. Returns the
/// part of the time axis until they have to be drawn again.
pub fn glide(id: u16, hwnd: HWND, before: f32) -> Option<f32> {
    let (parts, step) = STATE.with_borrow(|s| {
        let chart = s.buttons.get(&id)?.chart.as_ref()?;
        Some((chart.changed(s.dpi, before), chart.step()))
    })?;
    unsafe {
        match parts {
            None => {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            Some(parts) => {
                for part in parts {
                    let _ = InvalidateRect(Some(hwnd), Some(&part), false);
                }
            }
        }
    }
    step
}

pub fn hovering(id: u16) -> bool {
    STATE.with_borrow(|s| s.hover == id)
}

pub fn leave(id: u16) -> bool {
    STATE.with_borrow_mut(|s| {
        if s.hover != id {
            return false;
        }
        s.hover = 0;
        true
    })
}

pub fn colors(dc: HDC, ground: fn(&Theme) -> COLORREF) -> LRESULT {
    STATE.with_borrow(|s| {
        let Some(t) = s.theme.as_ref() else {
            return LRESULT(0);
        };
        unsafe {
            SetTextColor(dc, t.text);
            let color = ground(t);
            SetBkColor(dc, color);
            SetDCBrushColor(dc, color);
            LRESULT(GetStockObject(DC_BRUSH).0 as isize)
        }
    })
}

fn pointed(s: &State, id: u16) -> super::chrome::Pointed {
    super::chrome::Pointed {
        hover: s.hover == id,
        insertion: s.tab_insertion == Some(id),
        mouse: s.mouse,
    }
}

/// What the display shows of a control.
#[derive(PartialEq)]
pub(super) enum Seen {
    Drawn(super::chrome::Seen),
    Field(Field),
}

/// All that a field of one line without the keyboard is drawn from.
#[derive(PartialEq)]
pub(super) struct Field {
    text: String,
    /// The first letter that is not to the left of the field.
    first: isize,
    enabled: bool,
    cue: Option<String>,
    /// For the first folder of an address.
    drives: HashMap<u8, String>,
    phone: bool,
}

/// How a control looks when it is drawn now. None where that depends on more
/// than is known here, as with pictures and lists.
pub(super) fn seen(child: HWND) -> Option<Seen> {
    let id = unsafe { GetDlgCtrlID(child) } as u16;
    if !crate::surface::whole::drawn(child) {
        return field(child, id).map(Seen::Field);
    }
    let seen = STATE.with_borrow(|s| {
        let Some(b) = s.buttons.get(&id) else {
            return super::chrome::seen_text(child, id);
        };
        let own = b.picture.strong_count() == 0 && b.chart.is_none() && b.sheet.is_none();
        // The names of the drives in a path are not a part of the button.
        let face = b
            .frame
            .filter(|face| own && *face != super::chrome::Face::Path)?;
        let state = crate::surface::whole::state(child);
        super::chrome::seen_button(id, state, b, face, pointed(s, id))
    });
    seen.map(Seen::Drawn)
}

fn field(child: HWND, id: u16) -> Option<Field> {
    let style = unsafe { GetWindowLongW(child, GWL_STYLE) };
    let focus = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() };
    let own = STATE.with_borrow(|s| s.edits.contains(&id));
    // With high contrast Windows keeps the example text and draws it.
    if !own || high_contrast() || style & ES_MULTILINE != 0 || focus == child {
        return None;
    }
    let text = super::window::Window::content(child);
    let first = send(child, EM_GETFIRSTVISIBLELINE, 0, 0);
    STATE.with_borrow(|s| {
        (s.composing != Some(id)).then(|| Field {
            text,
            first,
            enabled: style & WS_DISABLED.0 as i32 == 0,
            cue: s.cues.get(&id).cloned(),
            drives: s.drives.clone(),
            phone: s.phone,
        })
    })
}

pub fn paint(info: &DRAWITEMSTRUCT) {
    STATE.with_borrow(|s| {
        let id = info.CtlID as u16;
        let Some(button) = s.buttons.get(&id) else {
            return;
        };
        let Some(t) = s.theme.as_ref() else { return };
        if let Some(canvas) = button.picture.upgrade() {
            canvas.paint(info, t, s.mouse);
            return;
        }
        if let Some(chart) = &button.chart {
            let focus = info.itemState.0 & ODS_FOCUS.0 != 0 && !s.mouse;
            chart.paint(info, t, s.dpi, s.hover == id, focus);
            return;
        }
        if let Some(sheet) = &button.sheet {
            let focus = info.itemState.0 & ODS_FOCUS.0 != 0 && !s.mouse;
            sheet.paint(info, &button.label, t, s.dpi, s.hover == id, focus);
            return;
        }
        if let Some(face) = button.frame {
            super::chrome::button(info, button, face, (t, s.dpi), pointed(s, id));
            return;
        }
        if let Some(item) = &button.bar {
            super::bar::paint::button(info, button, item, t, s.dpi, s.hover == id);
            return;
        }
        let px = |v| pixels(v, s.dpi);
        let dc = info.hDC;
        let mut r = info.rcItem;
        let disabled = info.itemState.0 & ODS_DISABLED.0 != 0;
        let focus = info.itemState.0 & ODS_FOCUS.0 != 0 && !s.mouse;
        let down = info.itemState.0 & ODS_SELECTED.0 != 0;
        let selected = button.active || down;
        let hovered = s.hover == id && !disabled;
        let fill = if selected {
            t.selected
        } else if hovered {
            t.hover
        } else if button.symbol {
            t.bg
        } else {
            t.field
        };
        let text = if disabled {
            t.disabled(t.muted)
        } else if selected {
            t.selected_text
        } else {
            t.text
        };
        unsafe {
            let saved = SaveDC(dc);
            let brush = GetStockObject(DC_BRUSH);
            SelectObject(dc, brush);
            SelectObject(dc, GetStockObject(DC_PEN));
            SetDCBrushColor(dc, t.bg);
            FillRect(dc, &r, HBRUSH(brush.0));
            let border = if focus {
                t.accent
            } else if button.symbol {
                fill
            } else {
                t.separator
            };
            if button.symbol {
                r.left += px(2);
                r.right -= px(2);
                r.top += px(4);
                r.bottom -= px(4);
            }
            crate::ink::framed(dc, r, px(16), fill, border);
            let cx = (r.left + r.right) / 2;
            let cy = (r.top + r.bottom) / 2;
            if let Some(icon) = &button.icon {
                let _ = DrawIconEx(
                    dc,
                    cx - px(12),
                    cy - px(13),
                    icon.0,
                    px(24),
                    px(24),
                    0,
                    None,
                    DI_NORMAL,
                );
            } else if !button.label.is_empty() {
                // A live DWM thumbnail paints the body and has no label.
                r.left += px(3);
                r.right -= px(3);
                crate::ink::text(
                    dc,
                    r,
                    &button.label,
                    if button.symbol { t.large } else { t.normal },
                    if button.symbol && !selected {
                        t.accent
                    } else {
                        text
                    },
                    DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
                );
            }
            if button.symbol && button.count > 0 {
                let color = if button.active { t.accent } else { t.muted };
                let y = cy + px(17);
                let dot = |left, right| {
                    let r = RECT {
                        left,
                        top: y,
                        right,
                        bottom: y + px(3),
                    };
                    crate::ink::rounded(dc, r, px(3), color);
                };
                if button.active {
                    dot(cx - px(8), cx + px(8));
                } else {
                    let dx = if button.count > 1 { 3 } else { 0 };
                    for i in 0..button.count.min(2) {
                        let x = cx + px(if i == 0 { -dx } else { dx });
                        dot(x - px(1), x + px(2));
                    }
                }
            }
            let _ = RestoreDC(dc, saved);
        }
    });
}

pub fn send(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l))).0 }
}

/// Rows for a few large things with their facts, see `spec`.
pub fn tall_rows(hwnd: HWND, id: u16) {
    STATE.with_borrow_mut(|s| s.tall.insert(id));
    header_height(hwnd, 0);
    style_table(hwnd);
}

/// Rows of a side panel: an icon, a name and a line under it.
pub fn card_rows(hwnd: HWND, id: u16) {
    STATE.with_borrow_mut(|s| s.cards.insert(id));
    header_height(hwnd, 0);
    style_table(hwnd);
}

pub fn dark_scroll(hwnd: HWND) {
    unsafe {
        let _ = if high_contrast() {
            SetWindowTheme(hwnd, None, None)
        } else {
            SetWindowTheme(hwnd, windows::core::w!("DarkMode_Explorer"), None)
        };
    }
}

pub fn style_table(hwnd: HWND) {
    let id = unsafe { GetDlgCtrlID(hwnd) } as u16;
    let cards = STATE.with_borrow(|s| s.cards.contains(&id));
    let row = if cards {
        CARD
    } else if STATE.with_borrow(|s| s.tall.contains(&id)) {
        spec::ROW
    } else {
        STATE.with_borrow(|s| s.grids.get(&id).map_or(35, |g| g.row))
    };
    let (bg, fg, dpi, room) = STATE.with_borrow(|s| {
        let t = s.theme.as_ref().expect("controls initialized");
        let bg = if t.contrast { t.bg } else { ground(cards) };
        (bg, t.text, s.dpi, native_room(s, id))
    });
    dark_scroll(hwnd);
    if send(hwnd, LVM_GETEXTENDEDLISTVIEWSTYLE, 0, 0) as u32 & LVS_EX_HEADERDRAGDROP != 0 {
        // Windows draws only the picture under the mouse with this theme.
        let dark = windows::core::w!("DarkMode_ItemsView");
        let _ = unsafe {
            if high_contrast() {
                SetWindowTheme(header(hwnd), None, None)
            } else {
                SetWindowTheme(header(hwnd), dark, None)
            }
        };
    }
    // The native list owns selection, keyboard navigation and scrolling.
    // Its small-image height sets the report row height, even for text-only rows.
    unsafe {
        // The report control adds one physical pixel to this height.
        let height = pixels(row, dpi) - 1;
        let images = ImageList_Create(pixels(room, dpi).max(1), height, ILC_COLOR32, 0, 1);
        if !images.is_invalid() {
            let old = HIMAGELIST(send(hwnd, LVM_SETIMAGELIST, LVSIL_SMALL as usize, images.0));
            if !old.is_invalid() {
                let _ = ImageList_Destroy(Some(old));
            }
        }
    }

    for (msg, color) in [
        (LVM_SETBKCOLOR, bg),
        (LVM_SETTEXTBKCOLOR, bg),
        (LVM_SETTEXTCOLOR, fg),
    ] {
        send(hwnd, msg, 0, color.0 as isize);
    }
    // The order can be older than the contrast theme.
    let order = STATE.with_borrow(|s| s.sorts.get(&id).copied());
    if high_contrast()
        && let Some((column, descending)) = order
    {
        arrow(header(hwnd), column, descending);
    }
}

/// The arrow of a group stands before the icon of its row.
const TWIG: i32 = 22;

/// Windows draws the rows in high contrast, and leaves this room for their
/// arrows and icons.
fn native_room(s: &State, id: u16) -> i32 {
    let contrast = s.theme.as_ref().is_some_and(|t| t.contrast);
    let rows = s.tables.get(&id).filter(|_| contrast);
    rows.filter(|rows| rows.icon(0).is_some())
        .map_or(0, |rows| 28 + rows.branch(0).map_or(0, |_| TWIG))
}

/// Ask the native header to reserve the same space the table paints. Let
/// Windows keep its larger height when text or accessibility settings need it.
/// Zero removes the header.
pub fn header_height(list: HWND, height: usize) {
    let header = HWND(send(list, LVM_GETHEADER, 0, 0) as *mut _);
    if !header.is_invalid() {
        unsafe {
            let _ = windows::Win32::UI::Shell::SetWindowSubclass(
                header,
                Some(header_layout),
                1,
                height,
            );
        }
    }
}
unsafe extern "system" fn header_layout(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    height: usize,
) -> LRESULT {
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    unsafe {
        if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(header_layout), id);
        }
        let result = DefSubclassProc(hwnd, msg, w, l);
        if msg == HDM_LAYOUT && l.0 != 0 && result.0 != 0 {
            let layout = &*(l.0 as *const HDLAYOUT);
            if !layout.prc.is_null() && !layout.pwpos.is_null() {
                let pos = &mut *layout.pwpos;
                let dpi = crate::theme::dpi(hwnd);
                let wanted = match height {
                    0 => 0,
                    _ => pixels(height as i32, dpi).max(pos.cy),
                };
                (*layout.prc).top += wanted - pos.cy;
                pos.cy = wanted;
            }
        }
        result
    }
}

pub fn columns(hwnd: HWND, names: &[&str], numeric: &[usize], create: bool) {
    let id = unsafe { GetDlgCtrlID(hwnd) } as u16;
    let fields = names
        .iter()
        .enumerate()
        .map(|(i, s)| (s.to_string(), numeric.contains(&i)))
        .collect();
    STATE.with_borrow_mut(|s| {
        s.headers.insert(id, fields);
    });
    if create {
        unsafe {
            let _ = windows::Win32::UI::Shell::SetWindowSubclass(hwnd, Some(header_proc), 1, 0);
        }
        scroll::attach(hwnd);
    }
    for (i, label) in names.iter().enumerate() {
        let text = HSTRING::from(*label);
        let data = LVCOLUMNW {
            mask: LVCF_TEXT | LVCF_FMT,
            fmt: if numeric.contains(&i) {
                LVCFMT_RIGHT
            } else {
                LVCFMT_LEFT
            },
            pszText: windows::core::PWSTR(text.as_ptr().cast_mut()),
            ..Default::default()
        };
        send(
            hwnd,
            if create {
                LVM_INSERTCOLUMNW
            } else {
                LVM_SETCOLUMNW
            },
            i,
            std::ptr::from_ref(&data) as isize,
        );
    }
}

pub fn first_row(hwnd: HWND) -> usize {
    if let Some(grid) = gallery::grid(hwnd) {
        return grid.first(hwnd);
    }
    send(hwnd, LVM_GETTOPINDEX, 0, 0).max(0) as usize
}

pub fn row_at_cursor(hwnd: HWND) -> Option<usize> {
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point).ok()? };
    row_at(hwnd, point)
}

pub fn row_at(hwnd: HWND, point: POINT) -> Option<usize> {
    let mut pt = point;
    if !unsafe { IsWindowVisible(hwnd).as_bool() && ScreenToClient(hwnd, &mut pt).as_bool() } {
        return None;
    }
    if let Some(grid) = gallery::grid(hwnd) {
        return gallery::Slots::read(hwnd, grid)?.hit(pt);
    }
    native_hit(hwnd, pt)
}

pub(super) fn native_hit(hwnd: HWND, pt: POINT) -> Option<usize> {
    let mut hit = LVHITTESTINFO {
        pt,
        ..Default::default()
    };
    usize::try_from(send(
        hwnd,
        LVM_SUBITEMHITTEST,
        0,
        std::ptr::from_mut(&mut hit) as isize,
    ))
    .ok()
}

/// The width of the name of a tab, open or not.
pub fn tab_width(text: &str, active: bool) -> Option<i32> {
    STATE.with_borrow(|s| {
        let t = s.theme.as_ref()?;
        let font = if active { t.value } else { t.body };
        let dpi = s.dpi.max(1) as i32;
        Some((crate::ink::measure(font, text)?.0 * 96 + dpi - 1) / dpi)
    })
}

/// The width of a line in the font of notes.
pub fn small_width(text: &str) -> Option<i32> {
    STATE.with_borrow(|s| Some(crate::ink::measure(s.theme.as_ref()?.small, text)?.0))
}

/// The row and the column under a point of the screen.
pub fn cell_at(list: HWND, point: POINT) -> Option<(usize, usize)> {
    let mut hit = LVHITTESTINFO {
        pt: point,
        ..Default::default()
    };
    if !unsafe { ScreenToClient(list, &mut hit.pt) }.as_bool() {
        return None;
    }
    let at = std::ptr::from_mut(&mut hit) as isize;
    let row = usize::try_from(send(list, LVM_SUBITEMHITTEST, 0, at)).ok()?;
    Some((row, usize::try_from(hit.iSubItem).ok()?))
}

/// The cell under a point of the screen with what there is to say about it: its
/// own hint, or its text when it is cut short.
pub fn cut_at(list: HWND, id: u16, point: POINT) -> Option<(RECT, String)> {
    let (row, column) = cell_at(list, point)?;
    let mut cell = RECT {
        left: LVIR_LABEL as i32,
        top: column as i32,
        ..Default::default()
    };
    let area = std::ptr::from_mut(&mut cell) as isize;
    if send(list, LVM_GETSUBITEMRECT, row, area) == 0 {
        return None;
    }
    let (text, own) = STATE.with_borrow(|s| {
        let rows = s.tables.get(&id)?;
        if let Some(hint) = rows.hint(row, column) {
            return Some((hint, true));
        }
        if column > 0 || !s.tall.contains(&id) {
            return Some((rows.value(row, column), false));
        }
        // The name of a tall row stands for the facts without a place too.
        let head = HWND(send(list, LVM_GETHEADER, 0, 0) as *mut _);
        let shown = shown_columns(head, s.headers.get(&id)?.len());
        let facts = rows.spec(row).map_or(0, |spec| spec.facts.len());
        let away = (1..=facts).filter(|n| shown.iter().all(|(place, _)| place != n));
        let words: Vec<_> = [0].into_iter().chain(away).collect();
        let words = words.into_iter().map(|n| rows.value(row, n));
        Some((words.collect::<Vec<_>>().join("  ·  "), false))
    })?;
    let cut = own
        || if high_contrast() {
            // Windows draws these rows itself, with a margin at both sides.
            let wide = HSTRING::from(&text);
            let width = send(list, LVM_GETSTRINGWIDTHW, 0, wide.as_ptr() as isize);
            let edges = STATE.with_borrow(|s| pixels(12, s.dpi));
            width as i32 + edges > cell.right - cell.left
        } else {
            STATE
                .with_borrow(|s| s.hot == Some((id, row)) && s.cut.get() >> column.min(63) & 1 == 1)
        };
    if !cut {
        return None;
    }
    unsafe {
        let _ = MapWindowPoints(Some(list), None, {
            let corners = std::ptr::from_mut(&mut cell).cast::<POINT>();
            std::slice::from_raw_parts_mut(corners, 2)
        });
    }
    Some((cell, text))
}

pub fn restore_first_row(hwnd: HWND, row: usize) {
    if gallery::grid(hwnd).is_some() {
        if let Some(rect) = row_bounds(hwnd, row)
            && rect.top != 0
        {
            send(hwnd, LVM_SCROLL, 0, rect.top as isize);
        }
        return;
    }
    if row == first_row(hwnd) || send(hwnd, LVM_ENSUREVISIBLE, row, 0) == 0 {
        return;
    }
    // ENSUREVISIBLE bounds the remaining distance to one page. Measure a
    // real report row, since the font and monitor DPI may have changed.
    let top = first_row(hwnd);
    if top == row {
        return;
    }
    if let Some(rect) = row_bounds(hwnd, row) {
        let dy = (row as isize - top as isize) * (rect.bottom - rect.top) as isize;
        send(hwnd, LVM_SCROLL, 0, dy);
    }
    // While a page turns, the range of a list that was hidden still belongs to
    // its old rows and stops the scroll. A row reached from below comes first.
    if first_row(hwnd) < row {
        let last = send(hwnd, LVM_GETITEMCOUNT, 0, 0).max(1) as usize - 1;
        send(hwnd, LVM_ENSUREVISIBLE, last, 0);
        send(hwnd, LVM_ENSUREVISIBLE, row, 0);
    }
}

/// At least a part of the row is on show.
pub fn row_visible(hwnd: HWND, row: usize) -> bool {
    let mut client = RECT::default();
    row >= first_row(hwnd)
        && unsafe { GetClientRect(hwnd, &mut client) }.is_ok()
        && row_bounds(hwnd, row).is_some_and(|r| r.top < client.bottom && r.bottom > 0)
}

pub(super) fn row_bounds(hwnd: HWND, row: usize) -> Option<RECT> {
    let mut rect = RECT {
        left: LVIR_BOUNDS as i32,
        ..Default::default()
    };
    (send(
        hwnd,
        LVM_GETITEMRECT,
        row,
        std::ptr::from_mut(&mut rect) as isize,
    ) != 0)
        .then_some(rect)
}

pub fn folder_name(id: u16, row: usize) -> Option<String> {
    STATE.with_borrow(|s| {
        let rows = s.tables.get(&id)?;
        (row < rows.len() && rows.is_folder(row)).then(|| rows.value(row, 0))
    })
}

pub fn show_drop(owner: HWND, row: Option<(u16, usize)>) {
    let old = STATE.with_borrow_mut(|s| std::mem::replace(&mut s.drop, row));
    for (id, row) in [old, row].into_iter().flatten() {
        redraw_row(owner, id, row);
    }
}

fn redraw_row(owner: HWND, id: u16, row: usize) {
    if let Ok(list) = unsafe { GetDlgItem(Some(owner), i32::from(id)) } {
        send(list, LVM_REDRAWITEMS, row, row as isize);
    }
}

/// The frame of the field over the name of a row, in the list's own coordinates.
pub(super) fn name_frame(hwnd: HWND, row: usize) -> Option<RECT> {
    let r = row_bounds(hwnd, row)?;
    if let Some(grid) = gallery::grid(hwnd) {
        let name = grid.caption(grid.image(r));
        let px = |v| pixels(v, STATE.with_borrow(|s| s.dpi));
        return Some(RECT {
            left: name.left - px(7),
            top: name.top - px(2),
            right: name.right + px(6),
            bottom: name.bottom + px(2),
        });
    }
    let id = unsafe { GetDlgCtrlID(hwnd) } as u16;
    STATE.with_borrow(|s| {
        let icon = s.tables.get(&id).is_some_and(|t| t.icon(row).is_some());
        let inset = || s.grids.get(&id).map_or(ICON_INSET, |g| g.name);
        let name = if icon { inset() } else { 20 };
        let px = |v| pixels(v, s.dpi);
        Some(RECT {
            left: r.left + px(name - 6),
            top: r.top + px(3),
            right: r.left + send(hwnd, LVM_GETCOLUMNWIDTH, 0, 0) as i32 - px(4),
            bottom: r.bottom - px(5),
        })
    })
}

/// Draws a frame instead of the name of a row and returns the place of the
/// field inside it. The letters stay where they were in the selected row.
pub fn begin_naming(list: HWND, field: HWND, row: usize) -> Option<RECT> {
    send(list, LVM_ENSUREVISIBLE, row, 0);
    let r = name_frame(list, row)?;
    let tile = gallery::grid(list).is_some();
    let id = unsafe { GetDlgCtrlID(list) } as u16;
    let (font, dpi) = STATE.with_borrow_mut(|s| {
        s.naming = Some((id, row, r));
        let font = |t: &Theme| if tile { t.value } else { t.strong };
        (s.theme.as_ref().map(font).unwrap_or_default(), s.dpi)
    });
    send(field, WM_SETFONT, font.0 as usize, 0);
    send(field, EM_SETMARGINS, 3, 0);
    send(list, LVM_REDRAWITEMS, row, row as isize);
    let px = |v| pixels(v, dpi);
    let top = (r.top + r.bottom - px(18)) / 2;
    Some(RECT {
        left: r.left + px(6),
        top,
        right: r.right - px(6),
        bottom: top + px(18),
    })
}

pub fn end_naming(owner: HWND) {
    if let Some((id, row, _)) = STATE.with_borrow_mut(|s| s.naming.take()) {
        redraw_row(owner, id, row);
    }
}

/// Whether the row went away from under its field.
pub fn naming_moved(list: HWND) -> bool {
    let id = unsafe { GetDlgCtrlID(list) } as u16;
    STATE
        .with_borrow(|s| s.naming)
        .is_some_and(|(of, row, frame)| of != id || name_frame(list, row) != Some(frame))
}

fn draw_name_frame(dc: HDC, id: u16, row: usize, s: &State, t: &Theme) {
    if let Some((_, _, r)) = s.naming.filter(|n| (n.0, n.1) == (id, row)) {
        crate::ink::framed(dc, r, pixels(12, s.dpi), t.field, t.field);
        crate::ink::ring(dc, r, pixels(12, s.dpi), pixels(2, s.dpi), t.accent);
    }
}

pub fn row_anchor(hwnd: HWND, row: Option<usize>, inset: i32) -> Option<POINT> {
    if let Some(n) = row {
        send(hwnd, LVM_ENSUREVISIBLE, n, 0);
    }
    visible_anchor(hwnd, row, inset)
}

pub fn visible_anchor(hwnd: HWND, row: Option<usize>, inset: i32) -> Option<POINT> {
    let mut client = RECT::default();
    unsafe { GetClientRect(hwnd, &mut client).ok()? };
    if client.right <= 0 || client.bottom <= 0 {
        return None;
    }
    let (x, y) = if let Some(n) = row {
        let r = row_bounds(hwnd, n)?;
        if let Some(grid) = gallery::grid(hwnd) {
            grid.anchor(r)
        } else {
            (inset, r.bottom)
        }
    } else {
        (
            inset,
            row_bounds(hwnd, first_row(hwnd)).map_or(inset, |r| r.top),
        )
    };
    let mut at = POINT {
        x: x.clamp(0, client.right - 1),
        y: y.clamp(0, client.bottom - 1),
    };
    unsafe { ClientToScreen(hwnd, &mut at).as_bool().then_some(at) }
}

pub fn table(hwnd: HWND, id: u16, rows: Rc<dyn Rows>, selection: &Selection, reveal: bool) {
    let count = rows.len().min(i32::MAX as usize);
    let (multiple, several) = (rows.multiple(), rows.several());
    let old_count = send(hwnd, LVM_GETITEMCOUNT, 0, 0) as usize;
    let lone = || selection::next(hwnd, usize::MAX, LVNI_FOCUSED).is_none();
    let before = lone();
    let room = STATE.with_borrow_mut(|s| {
        s.syncing = true;
        s.batches.retain(|b| b.hwnd != hwnd);
        let before = native_room(s, id);
        s.tables.insert(id, rows);
        native_room(s, id) != before
    });
    if room && gallery::grid(hwnd).is_none() {
        style_table(hwnd);
    }
    if several {
        selection.follow(hwnd, count);
    } else {
        selection.restore(hwnd, count, multiple);
    }
    selection.lead(hwnd, count, reveal);
    STATE.with_borrow_mut(|s| s.syncing = false);
    // Without a row the header has the mark of the keyboard.
    if lone() != before {
        repaint_header(hwnd);
    }
    if count == old_count && gallery::grid(hwnd).is_none() && !tall_or_cards(id) {
        redraw_changed(hwnd, id, count);
    } else {
        STATE.with_borrow(|s| s.drawn.borrow_mut().retain(|row, _| row.0 != id));
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

fn tall_or_cards(id: u16) -> bool {
    STATE.with_borrow(|s| s.tall.contains(&id) || s.cards.contains(&id))
}

/// Most rows look the same after a new reading. Drawing one of them takes
/// longer than comparing all that are in sight.
fn redraw_changed(list: HWND, id: u16, count: usize) {
    let first = first_row(list);
    let shown = send(list, LVM_GETCOUNTPERPAGE, 0, 0) as usize + 1;
    for row in first..count.min(first + shown) {
        let (selected, focused) = row_state(list, id, row);
        let same = STATE.with_borrow(|s| {
            let now = look(s, list, id, row, (selected, focused));
            now.is_some() && now.as_ref() == s.drawn.borrow().get(&(id, row))
        });
        if !same {
            send(list, LVM_REDRAWITEMS, row, row as isize);
        }
    }
}

/// Everything that a row of a plain list is drawn from.
fn look(s: &State, list: HWND, id: u16, row: usize, state: (bool, bool)) -> Option<u64> {
    let rows = s.tables.get(&id)?;
    let head = HWND(send(list, LVM_GETHEADER, 0, 0) as *mut _);
    let mut hash = DefaultHasher::new();
    (state, s.hot == Some((id, row)), s.muted.contains(&id)).hash(&mut hash);
    (
        rows.icon(row),
        rows.dot(row),
        rows.ground(row),
        rows.link(row),
        rows.meter(row),
    )
        .hash(&mut hash);
    let flags = [
        rows.is_folder(row),
        rows.cut(row),
        rows.band(row),
        rows.plain(row),
    ];
    (flags, rows.branch(row).map(|b| b as u8), rows.suffix(row)).hash(&mut hash);
    rows.depth(row).hash(&mut hash);
    rows.thumbnail(row)
        .map(|image| Rc::as_ptr(&image))
        .hash(&mut hash);
    for (n, rect) in shown_columns(head, s.headers.get(&id)?.len()) {
        (n, rect.left, rect.right, rows.value(row, n)).hash(&mut hash);
        let heat = rows
            .heat(row, n)
            .map(|(share, tint)| (share.to_bits(), tint));
        (
            heat,
            rows.tint(row, n),
            rows.mark(row, n),
            rows.locked(row, n),
        )
            .hash(&mut hash);
        if let Some((runs, color)) = rows.curve(row, n) {
            color.hash(&mut hash);
            for (x, y) in runs.iter().flatten() {
                (x.to_bits(), y.to_bits()).hash(&mut hash);
            }
        }
    }
    Some(hash.finish())
}

/// Whether the row is selected and whether it has the visible focus.
fn row_state(list: HWND, id: u16, row: usize) -> (bool, bool) {
    let state = send(
        list,
        LVM_GETITEMSTATE,
        row,
        (LVIS_SELECTED.0 | LVIS_FOCUSED.0) as isize,
    ) as u32;
    let focused = state & LVIS_FOCUSED.0 != 0 && focus_shown(list)
        || STATE.with_borrow(|s| s.drop == Some((id, row)));
    (selection::paint_selected(list, row, state), focused)
}

fn focus_shown(list: HWND) -> bool {
    let own = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() } == list;
    own && !STATE.with_borrow(|s| s.mouse)
}

/// The columns that have a width, with their places in the header.
fn shown_columns(head: HWND, count: usize) -> Vec<(usize, RECT)> {
    (0..count)
        .filter_map(|n| {
            let mut rect = RECT::default();
            let found = send(
                head,
                HDM_GETITEMRECT,
                n,
                std::ptr::from_mut(&mut rect) as isize,
            );
            (found != 0 && rect.right > rect.left).then_some((n, rect))
        })
        .collect()
}

fn write_text(buffer: &mut [u16], text: &str) {
    let mut n = 0;
    for c in text.chars() {
        let next = n + c.len_utf16();
        if next >= buffer.len() {
            break;
        }
        c.encode_utf16(&mut buffer[n..next]);
        n = next;
    }
    if n < buffer.len() {
        buffer[n] = 0;
    }
}

/// Typing the first letters in a virtual list. The control waits for the
/// index of the match, or -1.
pub unsafe fn find_row(l: LPARAM) -> LRESULT {
    let info = unsafe { &*(l.0 as *const NMLVFINDITEMW) };
    if info.lvfi.flags.0 & (LVFI_STRING.0 | LVFI_PARTIAL.0) == 0 || info.lvfi.psz.is_null() {
        return LRESULT(-1);
    }
    let typed = String::from_utf16_lossy(unsafe { info.lvfi.psz.as_wide() });
    let row = STATE.with_borrow(|s| {
        let rows = s.tables.get(&(info.hdr.idFrom as u16))?;
        first_match(&**rows, &typed, usize::try_from(info.iStart).unwrap_or(0))
    });
    LRESULT(row.map_or(-1, |n| n as isize))
}

/// The name of a row for those who do not see its place in a tree. In high
/// contrast it is also what Windows draws.
fn placed_name(s: &State, rows: &dyn Rows, row: usize) -> String {
    let name = rows.value(row, 0);
    let Some(depth) = rows.depth(row) else {
        return name;
    };
    if s.theme.as_ref().is_some_and(|t| t.contrast) {
        return "\u{2003}".repeat((indent(Some(depth)) / indent(Some(1))) as usize) + &name;
    }
    let tr = |en, uk| if s.uk { uk } else { en };
    let state = match rows.branch(row) {
        Some(Branch::Open) => tr(", expanded", ", розгорнуто"),
        Some(Branch::Closed) => tr(", collapsed", ", згорнуто"),
        _ => "",
    };
    format!("{name}, {} {}{state}", tr("level", "рівень"), depth + 1)
}

fn first_match(rows: &dyn Rows, typed: &str, start: usize) -> Option<usize> {
    let typed = typed.to_lowercase();
    let len = rows.len();
    let start = if start < len { start } else { 0 };
    (start..len)
        .chain(0..start)
        .find(|&n| rows.value(n, 0).to_lowercase().starts_with(&typed))
}

/// Called only during WM_NOTIFY from a known list view. The supplied UTF-16
/// buffer belongs to the native control and expires when this callback returns.
pub unsafe fn notify(l: LPARAM) {
    unsafe {
        let header = *(l.0 as *const NMHDR);
        let id = header.idFrom as u16;
        match header.code {
            LVN_GETDISPINFOW => {
                let item = &mut (*(l.0 as *mut NMLVDISPINFOW)).item;
                if !item.mask.contains(LVIF_TEXT) || item.cchTextMax <= 0 || item.pszText.is_null()
                {
                    return;
                }
                let text = STATE.with_borrow(|s| {
                    let Some(rows) = s.tables.get(&id) else {
                        return String::new();
                    };
                    match (item.iItem as usize, item.iSubItem as usize) {
                        (row, 0) => placed_name(s, &**rows, row),
                        (row, column) => rows.value(row, column),
                    }
                });
                let buf = std::slice::from_raw_parts_mut(item.pszText.0, item.cchTextMax as usize);
                write_text(buf, &text);
            }
            LVN_COLUMNCLICK => emit(Event::Column(
                id,
                (*(l.0 as *const NMLISTVIEW)).iSubItem as usize,
            )),
            LVN_BEGINDRAG => {
                if let Ok(row) = usize::try_from((*(l.0 as *const NMLISTVIEW)).iItem) {
                    emit(Event::BeginDrag(id, row));
                }
            }
            LVN_ITEMCHANGED if !STATE.with_borrow(|s| s.syncing) => {
                let info = &*(l.0 as *const NMLISTVIEW);
                let changed = info.uNewState ^ info.uOldState;
                if changed & LVIS_FOCUSED.0 != 0 && !STATE.with_borrow(|s| s.mouse) {
                    repaint_header(header.hwndFrom);
                }
                let many = |r: &Rc<dyn Rows>| r.multiple() || r.several();
                if changed & LVIS_SELECTED.0 != 0
                    || changed & LVIS_FOCUSED.0 != 0
                        && STATE.with_borrow(|s| s.tables.get(&id).is_some_and(many))
                {
                    emit(Event::Selection(id));
                }
            }
            LVN_BEGINSCROLL => {
                drift::begins(header.hwndFrom);
                scroll::begins(header.hwndFrom);
            }
            LVN_ENDSCROLL => {
                let by = &*(l.0 as *const NMLVSCROLL);
                scroll::ends(header.hwndFrom, by.dx != 0);
            }
            // In a virtual list, Shift selection may report the entire range once.
            LVN_ODSTATECHANGED if !STATE.with_borrow(|s| s.syncing) => {
                emit(Event::Selection(id));
            }
            NM_SETFOCUS => emit(Event::Focus(id)),
            NM_CLICK => {
                let at = (*(l.0 as *const NMITEMACTIVATE)).ptAction;
                if let Some(row) = native_hit(header.hwndFrom, at)
                    && leads(id, row)
                {
                    emit(Event::Open(id, row));
                }
            }
            NM_DBLCLK => {
                let index = (*(l.0 as *const NMITEMACTIVATE)).iItem;
                if index >= 0 {
                    emit(Event::Open(id, index as usize));
                }
            }
            _ => {}
        }
    }
}

pub fn command(id: u16, code: u32) {
    if STATE.with_borrow(|s| s.edits.contains(&id)) {
        if code == EN_CHANGE && !composing(id) {
            emit(Event::Change(id));
        } else if code == EN_SETFOCUS {
            emit(Event::Typing(id));
        } else if code == EN_KILLFOCUS {
            emit(Event::Blur(id));
        }
    } else if STATE.with_borrow(|s| {
        s.buttons.get(&id).is_some_and(|b| {
            // The second press of a double click means something for a program icon.
            let icon = b.bar.as_ref().is_some_and(|item| item.program());
            code == BN_CLICKED || code == BN_DOUBLECLICKED && icon
        })
    }) {
        emit(Event::Button(id));
    }
}

unsafe extern "system" fn header_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    unsafe {
        if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(header_proc), id);
        }
        if msg == WM_NOTIFY && l.0 != 0 {
            let hdr = &*(l.0 as *const NMHDR);
            if hdr.code == NM_CUSTOMDRAW
                && hdr.hwndFrom.0 as isize == send(hwnd, LVM_GETHEADER, 0, 0)
            {
                return draw_table(&*(l.0 as *const NMCUSTOMDRAW), hwnd, true);
            }
            if hdr.hwndFrom == header(hwnd)
                && matches!(
                    hdr.code,
                    HDN_BEGINTRACKA
                        | HDN_BEGINTRACKW
                        | HDN_ENDTRACKA
                        | HDN_ENDTRACKW
                        | HDN_DIVIDERDBLCLICKA
                        | HDN_DIVIDERDBLCLICKW
                        | HDN_ITEMCHANGINGA
                        | HDN_ITEMCHANGINGW
                )
                && let Some(result) = edge(hwnd, &*(l.0 as *const NMHEADERW))
            {
                return result;
            }
            // The list keeps the second of two quick presses for itself.
            if hdr.hwndFrom == header(hwnd)
                && matches!(hdr.code, HDN_ITEMDBLCLICKA | HDN_ITEMDBLCLICKW)
                && let Ok(column) = (*(l.0 as *const NMHEADERW)).iItem.try_into()
            {
                emit(Event::Column(GetDlgCtrlID(hwnd) as u16, column));
            }
            // The first column always stays the first.
            if hdr.code == HDN_BEGINDRAG && (*(l.0 as *const NMHEADERW)).iItem == 0 {
                return LRESULT(1);
            }
            if hdr.code == HDN_BEGINDRAG {
                STATE.with_borrow_mut(|s| s.moving = Some(GetDlgCtrlID(hwnd) as u16));
            }
            if hdr.code == HDN_ENDDRAG {
                STATE.with_borrow_mut(|s| s.moving = None);
                let moved = &*(l.0 as *const NMHEADERW);
                let to = moved.pitem.as_ref().map_or(-1, |item| item.iOrder);
                if let (Ok(from), Ok(to)) = (moved.iItem.try_into(), to.try_into()) {
                    emit(Event::ColumnMoved(GetDlgCtrlID(hwnd) as u16, from, to));
                }
                return LRESULT(1);
            }
        }
        // For up to a second after a click the list waits to bring the row into
        // view, even when it was scrolled away in the meantime.
        if msg == WM_TIMER
            && w.0 == SCROLL_WAIT
            && selection::next(hwnd, usize::MAX, LVNI_FOCUSED)
                .is_some_and(|row| !row_visible(hwnd, row))
        {
            let _ = KillTimer(Some(hwnd), SCROLL_WAIT);
            return LRESULT(0);
        }
        // The wheel says where the list should be, also for a row that is cut.
        if msg == WM_MOUSEWHEEL {
            let _ = KillTimer(Some(hwnd), SCROLL_WAIT);
        }
        if msg == WM_WINDOWPOSCHANGING && l.0 != 0 {
            scroll::widen(hwnd, &mut *(l.0 as *mut WINDOWPOS));
        }
        if msg == WM_NCCALCSIZE {
            scroll::across(hwnd);
        }
        if msg == WM_SIZE {
            drift::stop(hwnd);
        }
        let mut above = Vec::new();
        if msg == WM_PAINT {
            drift::painted(hwnd);
            above = super::window::corners_above(hwnd);
        }
        // A row that comes into view is painted before the list counts anew.
        let moves = matches!(msg, WM_KEYDOWN | WM_CHAR | LVM_ENSUREVISIBLE);
        let first = moves.then(|| first_row(hwnd));
        let result = if msg == WM_PAINT && paint_table(hwnd) {
            LRESULT(0)
        } else if msg == WM_PRINT && !scroll::native(hwnd) {
            // The rows can have changed since the list was painted.
            scroll::follow(hwnd, true);
            let dc = HDC(w.0 as *mut _);
            if scroll::within(hwnd, dc, || print_table(hwnd, dc)) {
                LRESULT(0)
            } else {
                scroll::print(hwnd, dc, |dc| {
                    DefSubclassProc(hwnd, msg, WPARAM(dc.0 as usize), l)
                })
            }
        } else if msg == WM_MOUSEWHEEL && !scroll::native(hwnd) {
            drift::wheel(hwnd, || DefSubclassProc(hwnd, msg, w, l))
        } else {
            DefSubclassProc(hwnd, msg, w, l)
        };
        if matches!(msg, WM_SETFOCUS | WM_KILLFOCUS) {
            repaint_header(hwnd);
        }
        if let Some(first) = first.filter(|first| *first != first_row(hwnd)) {
            scroll::torn(hwnd, first);
        }
        if moves || matches!(msg, WM_PAINT | WM_SIZE) {
            scroll::follow(hwnd, false);
        }
        for (over, part) in above {
            let now = RDW_INVALIDATE | RDW_UPDATENOW;
            let _ = RedrawWindow(Some(over), Some(&part), None, now);
        }
        result
    }
}

fn fill(dc: HDC, area: RECT, color: COLORREF) {
    crate::ink::rounded(dc, area, 0, color);
}

// Under the header while no row can show the focus.
fn focus_line(dc: HDC, mut area: RECT, dpi: u32, color: COLORREF) {
    area.top = (area.bottom - pixels(2, dpi)).max(area.top);
    fill(dc, area, color);
}

fn draw_total(
    dc: HDC,
    cell: RECT,
    total: &Total,
    under: (COLORREF, COLORREF),
    t: &Theme,
    dpi: u32,
) {
    let px = |v| pixels(v, dpi);
    let (base, ink) = under;
    let color = crate::theme::rgb(total.color);
    let line = RECT {
        top: cell.top + px(6),
        bottom: cell.top + px(TOTAL),
        ..cell
    };
    let align = DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
    let wide = |font| crate::ink::measure(font, &total.text).map_or(0, |(w, _)| w);
    // A long value in a narrow column leaves room for its chart.
    let room = cell.right - cell.left - px(1 + 6 + 30);
    let font = if wide(t.heading) > room {
        t.value
    } else {
        t.heading
    };
    crate::ink::text(dc, line, &total.text, font, ink, align);
    let width = wide(font);
    let chart = px(if cell.right - cell.left < px(115) {
        60
    } else {
        74
    });
    let trend = RECT {
        left: cell.left + px(1),
        right: (cell.right - width - px(6)).min(cell.left + chart),
        top: line.top,
        bottom: line.bottom,
    };
    if trend.right - trend.left >= px(30) {
        crate::ink::trend(dc, trend, &total.trend, color, base);
    }
}

/// The dark system theme continues the column lines under the last row.
/// What the rows stand on: the page or the side panel.
fn ground(cards: bool) -> COLORREF {
    crate::theme::rgb(if cards { 0x1d1d1d } else { 0x151515 })
}

fn clear_below(dc: HDC, list: HWND) {
    if high_contrast() {
        return;
    }
    let mut area = RECT::default();
    let mut last = RECT::default();
    let head = HWND(send(list, LVM_GETHEADER, 0, 0) as *mut _);
    unsafe {
        if GetClientRect(list, &mut area).is_err() {
            return;
        }
        if GetClientRect(head, &mut last).is_ok() {
            area.top = last.bottom;
        }
    }
    let id = unsafe { GetDlgCtrlID(list) } as u16;
    let color = ground(STATE.with_borrow(|s| s.cards.contains(&id)));
    let count = send(list, LVM_GETITEMCOUNT, 0, 0) as usize;
    let shown = send(list, LVM_GETTOPINDEX, 0, 0) as usize
        + send(list, LVM_GETCOUNTPERPAGE, 0, 0) as usize
        + 1;
    if let Some(row) = count.min(shown).checked_sub(1) {
        let mut r = RECT::default();
        if send(list, LVM_GETITEMRECT, row, &raw mut r as isize) == 0 {
            return;
        }
        // The dark theme draws a line after the last column.
        if r.right < area.right {
            let beside = RECT {
                left: r.right,
                bottom: r.bottom.min(area.bottom),
                ..area
            };
            fill(dc, beside, color);
        }
        area.top = area.top.max(r.bottom);
    }
    if area.top < area.bottom {
        fill(dc, area, color);
    }
}

/// Says why a list has no rows: a sign, a title and a line.
pub fn vacant(list: HWND, id: u16, words: Option<[&'static str; 3]>) {
    let before = STATE.with_borrow_mut(|s| match words {
        Some(words) => s.vacant.insert(id, words),
        None => s.vacant.remove(&id),
    });
    if before != words {
        unsafe {
            let _ = InvalidateRect(Some(list), None, false);
        }
    }
}

#[cfg(test)]
pub fn vacant_words(id: u16) -> Option<[&'static str; 3]> {
    STATE.with_borrow(|s| s.vacant.get(&id).copied())
}

#[cfg(test)]
pub fn shown(id: u16, row: usize, column: usize) -> String {
    STATE.with_borrow(|s| s.tables[&id].value(row, column))
}

fn vacancy(dc: HDC, list: HWND) {
    if send(list, LVM_GETITEMCOUNT, 0, 0) > 0 {
        return;
    }
    let id = unsafe { GetDlgCtrlID(list) } as u16;
    let mut head = RECT::default();
    let mut area = RECT::default();
    unsafe {
        let _ = GetClientRect(header(list), &mut head);
        let _ = GetClientRect(list, &mut area);
    }
    STATE.with_borrow(|s| {
        let (Some(t), Some([mark, title, note])) = (s.theme.as_ref(), s.vacant.get(&id)) else {
            return;
        };
        let px = |v| pixels(v, s.dpi);
        let room = area.bottom - head.bottom;
        let tall = room >= px(180);
        let (above, higher) = if tall { (44, 23) } else { (0, 0) };
        let height = above + if note.is_empty() { 24 } else { 49 };
        let top = head.bottom + ((room - px(height)) / 2 - px(higher)).max(0);
        let part = |from: i32, height: i32| RECT {
            left: area.left + px(12),
            right: area.right - px(12),
            top: top + px(from),
            bottom: top + px(from + height),
        };
        let (sign, quiet) = match t.contrast {
            true => (t.text, t.text),
            false => (
                crate::theme::rgb(crate::theme::accented(crate::theme::LAVENDER)),
                t.muted,
            ),
        };
        let line = DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
        if tall {
            crate::ink::mark(dc, part(0, 28), mark, (t.symbol, px(28)), sign, DT_CENTER);
        }
        crate::ink::text(dc, part(above, 24), title, t.name, t.text, line);
        crate::ink::text(dc, part(above + 29, 20), note, t.body, quiet, line);
    });
}

pub const CARD: i32 = 68;

/// A tall row with an arrow opens another page with one click, at any place.
fn leads(id: u16, row: usize) -> bool {
    STATE.with_borrow(|s| {
        s.tall.contains(&id) && s.tables.get(&id).is_some_and(|t| t.link(row).is_some())
    })
}

fn draw_card(
    dc: HDC,
    area: RECT,
    rows: &dyn Rows,
    row: usize,
    (selected, hot, focused): (bool, bool, bool),
    t: &Theme,
    dpi: u32,
) {
    use crate::{ink, theme::rgb};
    let px = |v| pixels(v, dpi);
    let base = if t.contrast { t.bg } else { ground(true) };
    fill(dc, area, base);
    let card = RECT {
        top: area.top + px(4),
        bottom: area.bottom - px(4),
        ..area
    };
    let (name, quiet) = match (t.contrast, selected) {
        (true, true) => (t.selected_text, t.selected_text),
        (true, false) => (t.text, t.text),
        _ => (t.text, rgb(0xc0c0c0)),
    };
    if selected || hot || focused {
        let color = match (selected, t.contrast) {
            (true, true) => t.selected,
            // 0x393651 with the usual accent.
            (true, false) => crate::ink::blend(rgb(0x1d1d1d), t.accent, 46),
            (false, false) if hot => rgb(0x252525),
            _ => base,
        };
        let border = if t.contrast { t.text } else { color };
        ink::framed(dc, card, px(20), color, border);
        if focused {
            ink::ring(dc, card, px(20), px(2), t.accent);
        }
    }
    let span = |left, right, top, bottom| RECT {
        left: card.left + left,
        right: card.left + right,
        top: card.top + px(top),
        bottom: card.top + px(bottom),
    };
    let width = card.right - card.left;
    let line = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
    let icon = span(px(17), px(49), 14, 46);
    if let Some(picture) = rows.thumbnail(row) {
        picture.centred(dc, icon);
    } else if let Some((glyph, color)) = rows.icon(row) {
        let color = if t.contrast { quiet } else { rgb(color) };
        ink::text(dc, icon, glyph, t.large_symbol, color, line | DT_CENTER);
    }
    let locked = rows.tint(row, 1).filter(|_| !selected);
    let (mark, tint) = match locked {
        Some(_) if t.contrast => ("\u{e72e}", quiet),
        Some(color) => ("\u{e72e}", rgb(color)),
        None if selected => ("\u{e73e}", quiet),
        None => ("\u{e76c}", quiet),
    };
    let end = span(width - px(34), width - px(14), 20, 40);
    ink::mark(dc, end, mark, (t.small_symbol, px(16)), tint, DT_CENTER);
    for (column, top, font, color) in [(0, 11, t.value, name), (1, 30, t.note, quiet)] {
        let r = span(px(61), width - px(40), top, top + 20);
        ink::text(dc, r, &rows.value(row, column), font, color, line);
    }
}

/// A chart fills its cell. The line under it is as long as the whole minute,
/// also when less of it is known.
fn draw_curve(dc: HDC, cell: RECT, runs: &chart::Runs, [ink, line]: [COLORREF; 2], dpi: u32) {
    let px = |v| pixels(v, dpi);
    let plot = RECT {
        top: cell.top + px(6),
        bottom: cell.bottom - px(7),
        ..cell
    };
    let floor = RECT {
        top: plot.bottom - px(1),
        ..plot
    };
    fill(dc, floor, line);
    let length = plot.right - plot.left;
    crate::ink::plot(dc, plot, (0, length), runs, ink, 1.5);
}

/// In high contrast Windows draws the rows. Only the icons, the arrows and the
/// small charts are missing there, so they are added to the finished row.
pub fn draw_curves(info: &NMCUSTOMDRAW) -> LRESULT {
    let list = info.hdr.hwndFrom;
    if info.dwDrawStage == CDDS_PREPAINT {
        return LRESULT((CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT) as isize);
    }
    if info.dwDrawStage == CDDS_POSTPAINT {
        vacancy(info.hdc, list);
        return LRESULT(0);
    }
    let row = info.dwItemSpec;
    STATE.with_borrow(|s| {
        let id = info.hdr.idFrom as u16;
        let (Some(t), Some(rows), Some(fields)) =
            (s.theme.as_ref(), s.tables.get(&id), s.headers.get(&id))
        else {
            return LRESULT(0);
        };
        let curves = (0..fields.len()).filter_map(|n| Some((n, rows.curve(row, n)?)));
        let icon = rows.icon(row).filter(|_| native_room(s, id) > 0);
        // A tall row names the page in words.
        let link = rows.link(row).is_some() && rows.spec(row).is_none();
        let mut shown = RECT::default();
        let _ = unsafe { GetClientRect(list, &mut shown) };
        if info.dwDrawStage == CDDS_ITEMPREPAINT && rows.meter(row).is_some() {
            return draw_table(info, list, false);
        }
        if info.dwDrawStage == CDDS_ITEMPREPAINT {
            // As in the usual colours, no half of a low row at the end.
            let low = !s.tall.contains(&id) && !s.cards.contains(&id);
            if low && info.rc.bottom - pixels(2, s.dpi) > shown.bottom {
                return LRESULT(CDRF_SKIPDEFAULT as isize);
            }
            let answer = if icon.is_some() || link || curves.count() > 0 {
                CDRF_NOTIFYPOSTPAINT
            } else {
                CDRF_DODEFAULT
            };
            return LRESULT(answer as isize);
        }
        if info.dwDrawStage != CDDS_ITEMPOSTPAINT {
            return LRESULT(0);
        }
        let head = HWND(send(list, LVM_GETHEADER, 0, 0) as *mut _);
        let state = send(list, LVM_GETITEMSTATE, row, LVIS_SELECTED.0 as isize) as u32;
        let active = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() } == list;
        let ink = if active && selection::paint_selected(list, row, state) {
            t.selected_text
        } else {
            t.text
        };
        // The bounds of the row. It can be scrolled to the side.
        let mut whole = RECT::default();
        if send(list, LVM_GETITEMRECT, row, &raw mut whole as isize) == 0 {
            return LRESULT(0);
        }
        if let Some((glyph, _)) = icon {
            let mut room = RECT {
                left: LVIR_ICON as i32,
                ..Default::default()
            };
            if send(list, LVM_GETITEMRECT, row, &raw mut room as isize) != 0 {
                if rows.branch(0).is_some() {
                    let arrow = RECT {
                        right: room.left + pixels(TWIG, s.dpi),
                        ..room
                    };
                    let sign = match rows.branch(row) {
                        Some(Branch::Open) => "\u{e70d}",
                        Some(Branch::Closed) => "\u{e76c}",
                        _ => "",
                    };
                    let look = (t.small_symbol, pixels(12, s.dpi));
                    crate::ink::mark(info.hdc, arrow, sign, look, t.text, DT_CENTER);
                    room.left = arrow.right;
                }
                let look = (t.symbol, pixels(18, s.dpi));
                crate::ink::mark(info.hdc, room, glyph, look, t.text, DT_CENTER);
            }
        }
        for (n, (runs, _)) in curves {
            let mut rect = RECT::default();
            if send(head, HDM_GETITEMRECT, n, &raw mut rect as isize) != 0 {
                let cell = RECT {
                    left: whole.left + rect.left + pixels(9, s.dpi),
                    right: whole.left + rect.right - pixels(9, s.dpi),
                    ..whole
                };
                draw_curve(info.hdc, cell, runs, [ink; 2], s.dpi);
            }
        }
        if link {
            let right = shown.right - pixels(9, s.dpi);
            let mark = RECT {
                left: right - pixels(16, s.dpi),
                right,
                ..whole
            };
            // A table can leave a place for it after its last column.
            let ink = if mark.left < whole.right { ink } else { t.text };
            let look = (t.small_symbol, pixels(14, s.dpi));
            crate::ink::mark(info.hdc, mark, "\u{e76c}", look, ink, DT_CENTER);
        }
        LRESULT(0)
    })
}

/// Left edge of a name that follows an icon.
const ICON_INSET: i32 = 52;
/// From the edge of a list to the name of its first column.
const HEAD_INSET: i32 = 26;

/// Where a header would land that is dragged now. The first one stays first.
fn gap(head: HWND, cells: &[(usize, RECT)]) -> Option<i32> {
    let mut at = POINT::default();
    unsafe {
        if windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() != head {
            return None;
        }
        GetCursorPos(&mut at).ok()?;
        let _ = ScreenToClient(head, &mut at);
    }
    let after = |c: &&(usize, RECT)| at.x >= (c.1.left + c.1.right) / 2;
    let before = cells.iter().rfind(after).or(cells.first())?;
    Some(before.1.right)
}

/// Draws a table for a page that is made ahead. The list itself would put every
/// row on a picture of its own first. The bars at its edges are not a part of it.
fn print_table(list: HWND, dc: HDC) -> bool {
    if gallery::grid(list).is_some() {
        return false;
    }
    let head = header(list);
    let (mut area, mut top) = (RECT::default(), RECT::default());
    let known = unsafe { GetClientRect(list, &mut area).and(GetClientRect(head, &mut top)) };
    if known.is_err() {
        return false;
    }
    crate::ink::together(dc, area, || draw_rows(list, dc, area));
    unsafe {
        // The header moves to the side together with the rows.
        let mut at = [POINT::default()];
        MapWindowPoints(Some(head), Some(list), &mut at);
        let saved = SaveDC(dc);
        let _ = OffsetViewportOrgEx(dc, at[0].x, at[0].y, None);
        draw_table(&notice(list, head, dc, CDDS_POSTPAINT, 0, top), list, true);
        let _ = RestoreDC(dc, saved);
    }
    true
}

fn notice(
    list: HWND,
    from: HWND,
    dc: HDC,
    stage: NMCUSTOMDRAW_DRAW_STAGE,
    row: usize,
    rc: RECT,
) -> NMCUSTOMDRAW {
    NMCUSTOMDRAW {
        hdr: NMHDR {
            hwndFrom: from,
            idFrom: unsafe { GetDlgCtrlID(list) } as usize,
            code: NM_CUSTOMDRAW,
        },
        dwDrawStage: stage,
        hdc: dc,
        rc,
        dwItemSpec: row,
        ..Default::default()
    }
}

/// The rows that the device context lets through.
fn draw_rows(list: HWND, dc: HDC, area: RECT) {
    let send_row = |stage, row, r| {
        draw_table(&notice(list, list, dc, stage, row, r), list, false);
    };
    send_row(CDDS_PREPAINT, 0, area);
    let first = first_row(list);
    let last = first + send(list, LVM_GETCOUNTPERPAGE, 0, 0) as usize + 1;
    for row in first..last.min(send(list, LVM_GETITEMCOUNT, 0, 0) as usize) {
        let mut r = RECT::default();
        if send(list, LVM_GETITEMRECT, row, &raw mut r as isize) != 0
            && unsafe { RectVisible(dc, &r) }.as_bool()
        {
            send_row(CDDS_ITEMPREPAINT, row, r);
        }
    }
    send_row(CDDS_POSTPAINT, 0, area);
}

/// The list itself puts every row on a picture of its own, and each of them
/// ends a drawing of Direct2D. Here they share a few, see `ink::gather`. False
/// leaves the work to the list.
fn paint_table(list: HWND) -> bool {
    let id = unsafe { GetDlgCtrlID(list) } as u16;
    // Where several rows can be chosen, the list draws the frame of the mouse.
    let own = STATE.with_borrow(|s| {
        let one = s.tables.get(&id).is_some_and(|rows| !rows.multiple());
        one && s.theme.as_ref().is_some_and(|t| !t.contrast)
    });
    if !own || gallery::grid(list).is_some() {
        return false;
    }
    let mut paint = PAINTSTRUCT::default();
    unsafe {
        let dc = BeginPaint(list, &mut paint);
        if !dc.is_invalid() {
            draw_rows(list, dc, paint.rcPaint);
        }
        let _ = EndPaint(list, &paint);
    }
    true
}

pub fn draw_table(info: &NMCUSTOMDRAW, list: HWND, header: bool) -> LRESULT {
    let mut area = info.rc;
    if info.dwDrawStage == CDDS_PREPAINT {
        if !header {
            let id = info.hdr.idFrom as u16;
            if STATE.with_borrow(|s| s.tables.get(&id).is_some_and(|rows| rows.multiple())) {
                emit(Event::GalleryViewport);
            }
            if gallery::grid(list).is_none() {
                crate::ink::gather(info.hdc);
            }
        }
        if !header
            && gallery::grid(list).is_some()
            && STATE.with_borrow(|s| {
                s.band
                    .is_some_and(|(id, _)| usize::from(id) == info.hdr.idFrom)
            })
        {
            return LRESULT((CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT) as isize);
        }
        return LRESULT(if header {
            CDRF_NOTIFYPOSTPAINT
        } else {
            CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT
        } as isize);
    }
    if header {
        if info.dwDrawStage != CDDS_POSTPAINT {
            return LRESULT(0);
        }
        unsafe {
            let _ = GetClientRect(info.hdr.hwndFrom, &mut area);
        }
    } else if info.dwDrawStage == CDDS_POSTPAINT {
        crate::ink::scatter(info.hdc);
        if gallery::grid(list).is_none() {
            clear_below(info.hdc, list);
            vacancy(info.hdc, list);
        }
        gallery::outline(info.hdc, info.hdr.idFrom as u16);
        return LRESULT(0);
    } else if info.dwDrawStage != CDDS_ITEMPREPAINT {
        return LRESULT(0);
    }
    // The list also reports rows that are outside the painted part.
    if area.bottom <= area.top {
        return LRESULT(0);
    }
    let id = unsafe { GetDlgCtrlID(list) } as u16;
    let (selected, focused) = if header {
        let alone = selection::next(list, usize::MAX, LVNI_FOCUSED).is_none();
        (false, alone && focus_shown(list))
    } else {
        row_state(list, id, info.dwItemSpec)
    };
    if !header && let Some(grid) = gallery::grid(list) {
        return gallery::draw(info, id, grid, selected, focused);
    }
    let head = HWND(send(list, LVM_GETHEADER, 0, 0) as *mut _);
    let start = if header { 0 } else { info.rc.left };
    STATE.with_borrow(|s| {
        let Some(t) = s.theme.as_ref() else {
            return LRESULT(0);
        };
        if header && t.contrast {
            if focused {
                focus_line(info.hdc, area, s.dpi, t.accent);
            }
            return LRESULT(CDRF_DODEFAULT as isize);
        }
        let Some(fields) = s.headers.get(&id) else {
            return LRESULT(0);
        };
        let data = s.tables.get(&id);
        let dc = info.hdc;
        // Every row begins with its ground.
        crate::ink::row(dc, area, || {
            let px = |v| pixels(v, s.dpi);
            let base = crate::theme::rgb(0x151515);
            if !header
                && (s.tall.contains(&id) || s.cards.contains(&id))
                && let Some(rows) = data
            {
                let hot = s.hot == Some((id, info.dwItemSpec));
                let state = (selected, hot, focused);
                let row = (&**rows, info.dwItemSpec);
                if s.cards.contains(&id) {
                    draw_card(dc, area, row.0, row.1, state, t, s.dpi);
                } else {
                    let cells = shown_columns(head, fields.len());
                    let cut = spec::draw(dc, area, row, &cells, state, (t, s.dpi));
                    if hot {
                        s.cut.set(cut);
                    }
                }
                return LRESULT(CDRF_SKIPDEFAULT as isize);
            }
            fill(dc, area, base);
            // Half a row at the end of the list would look torn off. A tall one
            // is drawn above in part, or the list would seem to end there.
            let mut shown = RECT::default();
            let _ = unsafe { GetClientRect(list, &mut shown) };
            if !header && area.bottom - px(2) > shown.bottom {
                return LRESULT(CDRF_SKIPDEFAULT as isize);
            }
            if !header && let Some(look) = look(s, list, id, info.dwItemSpec, (selected, focused)) {
                let mut drawn = s.drawn.borrow_mut();
                drawn.insert((id, info.dwItemSpec), look);
            }
            if !header
                && let Some(rows) = data
                && let Some(meter) = rows.meter(info.dwItemSpec)
            {
                let hot = s.hot == Some((id, info.dwItemSpec));
                let last = info.dwItemSpec + 1 == rows.len();
                meter.paint(dc, area, last, (selected, hot, focused), t, s.dpi);
                return LRESULT(CDRF_SKIPDEFAULT as isize);
            }
            let saved = unsafe { SaveDC(dc) };
            let grid = s.grids.get(&id);
            let edge = px(grid.map_or(8, |g| g.inset));
            let hot = !header && s.hot == Some((id, info.dwItemSpec));
            if hot {
                s.cut.set(0);
            }
            let band = !header && data.is_some_and(|rows| rows.band(info.dwItemSpec));
            let muted = selected && s.muted.contains(&id);
            let ground = data
                .filter(|_| !header && !t.contrast)
                .and_then(|rows| rows.ground(info.dwItemSpec));
            if selected || hot || band || ground.is_some() || focused && !header {
                let r = RECT {
                    left: area.left + edge,
                    right: area.right - edge,
                    top: area.top
                        + px(if grid.is_none() {
                            0
                        } else if band {
                            2
                        } else {
                            1
                        }),
                    bottom: area.bottom - px(if grid.is_some_and(|g| !g.cards) { 1 } else { 2 }),
                };
                let color = if selected && !muted {
                    t.selected
                } else if hot && grid.is_none() || selected {
                    crate::theme::rgb(0x1c1c1c)
                } else if hot {
                    crate::theme::rgb(0x222222)
                } else if band {
                    crate::theme::rgb(0x1b1b1b)
                } else if let Some(ground) = ground {
                    crate::theme::rgb(ground)
                } else {
                    base
                };
                let border = if selected && !muted && !grid.is_some_and(|g| g.strong && !g.cards) {
                    crate::ink::blend(
                        color,
                        crate::theme::rgb(crate::theme::accented(0xd5c6ff)),
                        21,
                    )
                } else {
                    color
                };
                crate::ink::framed(dc, r, px(14), color, border);
                if focused {
                    crate::ink::ring(dc, r, px(14), px(2), t.accent);
                }
            }
            let cells = shown_columns(head, fields.len());
            // The last visible cell clears the inset selection in every layout.
            let end = cells.iter().map(|c| c.1.right).max().unwrap_or(0);
            // The list of processes has the values of the computer in its header.
            let main = s.totals.keys().any(|key| key.0 == id);
            let tall = header && main;
            let gap = (header && s.moving == Some(id))
                .then(|| gap(head, &cells))
                .flatten();
            if let Some(x) = gap {
                let mark = RECT {
                    left: x - px(1),
                    right: x + px(1),
                    top: area.top + px(6),
                    bottom: area.bottom - px(6),
                };
                fill(dc, mark, t.accent);
            }
            for &(n, rect) in &cells {
                let (name, numeric) = &fields[n];
                let lead = match grid {
                    Some(g) if header => g.head,
                    Some(_) => 20,
                    None => HEAD_INSET,
                };
                let mut cell = RECT {
                    left: start
                        + rect.left
                        + px(match n {
                            0 => lead,
                            // It ends at the right edge, so a long one may begin earlier.
                            _ if *numeric && !header => 0,
                            _ => 9,
                        }),
                    right: start + rect.right
                        - px(if rect.right == end {
                            grid.map_or(28, |g| g.end)
                        } else {
                            grid.map_or(9, |g| g.after(n))
                        }),
                    top: area.top,
                    bottom: area.bottom - if header || grid.is_some() { 0 } else { px(2) },
                };
                if header {
                    cell.bottom -= px(grid.map_or(0, |g| g.lead));
                }
                if header
                    && let Some(grid) = grid
                    && rect.left > 0
                {
                    // As far from the number before it as from the name after it.
                    let before = cells.iter().find(|c| c.1.right == rect.left);
                    let trail = before.map_or(grid.trail, |c| grid.after(c.0));
                    let left = start + rect.left - px((trail - 9) / 2);
                    let rule = RECT {
                        left,
                        top: area.top + px(10),
                        right: left + px(1),
                        bottom: cell.bottom - px(10),
                    };
                    fill(dc, rule, crate::theme::rgb(0x2d2d2d));
                }
                if let Some(total) = s.totals.get(&(id, n)).filter(|_| header) {
                    let hot = s.hot_total == Some((id, n));
                    let under = if hot {
                        crate::theme::rgb(0x222222)
                    } else {
                        base
                    };
                    if hot {
                        let r = RECT {
                            left: start + rect.left + px(3),
                            top: area.top + px(4),
                            right: start + rect.right - px(4),
                            bottom: area.top + px(TOTAL + 2),
                        };
                        crate::ink::rounded(dc, r, px(12), under);
                    }
                    let sorted = s.sorts.get(&id).is_some_and(|sort| sort.0 == n);
                    let ink = if sorted { t.accent } else { t.text };
                    draw_total(dc, cell, total, (under, ink), t, s.dpi);
                    cell.top += px(TOTAL);
                    cell.bottom -= px(6);
                }
                // A row without a word that says where it leads.
                if n == 0
                    && !header
                    && !band
                    && data.is_some_and(|r| r.link(info.dwItemSpec) == Some(""))
                {
                    let right = area.right - px(25);
                    let mark = RECT {
                        left: right - px(16),
                        right,
                        ..cell
                    };
                    let look = (t.small_symbol, px(13));
                    crate::ink::mark(dc, mark, "\u{e76c}", look, t.faint, DT_CENTER);
                }
                let suffix = data.filter(|_| n == 0 && !header);
                let suffix = suffix.map_or(String::new(), |rows| rows.suffix(info.dwItemSpec));
                let tree = (n == 0 && !header)
                    .then(|| data.and_then(|rows| rows.branch(info.dwItemSpec)))
                    .flatten();
                if let Some(branch) = tree
                    && let Some(rows) = data
                {
                    let row = info.dwItemSpec;
                    let deep = px(indent(rows.depth(row)));
                    let first = area.left + deep + px(if band { 22 } else { 15 });
                    let mark = RECT {
                        left: first,
                        right: first + px(16),
                        ..cell
                    };
                    let arrow = |r, glyph, color| {
                        let font = (t.small_symbol, px(if band { 15 } else { 13 }));
                        crate::ink::mark(dc, r, glyph, font, color, DT_CENTER);
                    };
                    let glyph = match branch {
                        Branch::Closed => "\u{e76c}",
                        Branch::Open => "\u{e70d}",
                        _ => "",
                    };
                    let align = DT_CENTER | DT_VCENTER | DT_SINGLELINE;
                    if !glyph.is_empty() {
                        arrow(mark, glyph, t.muted);
                    }
                    let child = branch == Branch::Child;
                    let (icon, name) = grid.map_or((38, 65), |g| (g.icon, g.name));
                    let gap = if band { 12 } else { name - icon - 18 };
                    let left = area.left + deep + px(icon + if child { 25 } else { 0 });
                    if child {
                        // From the program above to its processes.
                        let (x, y) = (area.left + px(22), area.top + px(1));
                        let half = (area.bottom - area.top) / 2;
                        for (w, y, h, part) in [
                            (px(1), y, area.bottom - px(1) - y, 0xffffff19),
                            (px(14), area.top + half, px(1), 0xffffff15),
                        ] {
                            let line = RECT {
                                left: x,
                                top: y,
                                right: x + w,
                                bottom: y + h,
                            };
                            crate::ink::rounded(dc, line, 0, crate::theme::rgba(part));
                        }
                    }
                    let top = (cell.top + cell.bottom - px(18)) / 2;
                    let icon = RECT {
                        left,
                        top,
                        right: left + px(18),
                        bottom: top + px(18),
                    };
                    let drawn = rows
                        .thumbnail(row)
                        .is_some_and(|image| crate::ink::picture(dc, icon, 0, &image, false));
                    if !drawn && let Some((glyph, color)) = rows.icon(row) {
                        let color = crate::theme::rgb(color);
                        if band {
                            let font = (t.symbol, px(18));
                            crate::ink::mark(dc, icon, glyph, font, color, align);
                        } else {
                            crate::ink::text(dc, icon, glyph, t.symbol, color, align);
                        }
                    }
                    if band && rows.link(row).is_some() {
                        let right = area.right - px(25);
                        let mark = RECT {
                            left: right - px(16),
                            right,
                            ..cell
                        };
                        arrow(mark, "\u{e76c}", t.faint);
                    }
                    cell.left = icon.right + px(gap);
                } else if n == 0
                    && !header
                    && let Some(rows) = data
                    && let Some((glyph, color)) = rows.icon(info.dwItemSpec)
                {
                    let icon = |side| {
                        let usual = start + rect.left + px(21);
                        let left = grid.map_or(usual, |g| start + rect.left + px(g.icon));
                        let top = (cell.top + cell.bottom - px(side)) / 2;
                        RECT {
                            left,
                            top,
                            right: left + px(side),
                            bottom: top + px(side),
                        }
                    };
                    let row = info.dwItemSpec;
                    let side = match grid {
                        Some(g) if g.cards => 24,
                        Some(_) => 18,
                        None => 22,
                    };
                    let picture = rows.thumbnail(row).is_some_and(|image| {
                        crate::ink::picture(dc, icon(side), px(8), &image, true)
                    });
                    if rows.is_folder(row) {
                        crate::ink::signed_folder(dc, icon(22), !rows.cut(row), glyph, t.symbol);
                    } else if picture {
                    } else if let Some(sign) = rows.sign(row, false) {
                        sign.centred(dc, icon(side));
                    } else {
                        let color = if rows.cut(row) {
                            t.muted
                        } else {
                            crate::theme::rgb(color)
                        };
                        let align = DT_CENTER | DT_VCENTER | DT_SINGLELINE;
                        crate::ink::text(dc, icon(side), glyph, t.symbol, color, align);
                    }
                    cell.left = start + rect.left + px(grid.map_or(ICON_INSET, |g| g.name));
                }
                if band {
                    // The name of a group takes the whole row.
                    if n > 0 {
                        continue;
                    }
                    cell.right = start + end - px(28);
                }
                if cell.right <= cell.left {
                    continue;
                }
                if !header
                    && let Some((runs, color)) = data.and_then(|r| r.curve(info.dwItemSpec, n))
                {
                    let line = t.edge(crate::theme::shade::LINE);
                    draw_curve(dc, cell, runs, [crate::theme::rgb(color), line], s.dpi);
                    continue;
                }
                let value = if header {
                    name.clone()
                } else {
                    data.map(|r| r.value(info.dwItemSpec, n))
                        .unwrap_or_default()
                };
                let (mut font, mut color) = if band && n == 0 {
                    (t.value, t.text)
                } else if !header && n == 0 && grid.is_some_and(|g| g.strong) {
                    let plain = data.is_some_and(|r| r.plain(info.dwItemSpec));
                    (if plain { t.body } else { t.strong }, t.text)
                } else if !header && n == 0 {
                    let chosen = selected && !muted;
                    (if chosen { t.strong } else { t.body }, t.text)
                } else if let Some(grid) = grid.filter(|_| !header) {
                    let plain = data.is_some_and(|r| r.plain(info.dwItemSpec));
                    match (grid.strong && (!plain || selected), selected) {
                        _ if grid.large => (t.body, t.muted),
                        (_, true) if grid.cards => (t.note, t.text),
                        (true, _) => (t.note, t.soft),
                        (_, true) => (t.small, t.muted),
                        _ => (t.note, t.muted),
                    }
                } else if header {
                    (t.small, t.muted)
                } else {
                    // The label and the size stand out from the other facts.
                    let row = info.dwItemSpec;
                    let first =
                        *numeric || data.is_some_and(|r| r.dot(row).is_some_and(|d| d.0 == n));
                    let color = match (first, selected && !muted) {
                        (true, true) if *numeric => t.text,
                        (true, _) | (_, true) => t.soft,
                        _ => t.muted,
                    };
                    (t.note, color)
                };
                if !header
                    && let Some(rows) = data
                    && let Some((share, tint)) = rows.heat(info.dwItemSpec, n)
                {
                    let end = cell.right + px(5);
                    let room = end - (start + rect.left + px(7));
                    let width = (room as f32 * share.clamp(0.0, 1.0)).round() as i32;
                    if width > 0 {
                        color = t.text;
                    }
                    // Its length is the true share. One that ends inside of the
                    // number or beside it looks like a fault of the drawing.
                    let number = crate::ink::measure(font, &value).map_or(room, |(w, _)| w);
                    if width >= number + 2 * px(5) {
                        let bar = RECT {
                            left: end - width,
                            right: end,
                            top: cell.top + px(6),
                            bottom: cell.bottom - px(6),
                        };
                        let under = if selected { t.selected } else { base };
                        // 14 percent.
                        let tint = crate::ink::blend(under, crate::theme::rgb(tint), 36);
                        crate::ink::rounded(dc, bar, px(10), tint);
                    }
                }
                if !header && let Some(tint) = data.and_then(|r| r.tint(info.dwItemSpec, n)) {
                    color = crate::theme::rgb(tint);
                    if grid.is_some_and(|g| g.large) {
                        font = t.value;
                    }
                }
                if !header && n == 0 && data.is_some_and(|r| r.cut(info.dwItemSpec)) {
                    color = t.muted;
                }
                if !header && data.is_some_and(|r| r.locked(info.dwItemSpec, n)) {
                    let right = cell.right - px(13);
                    let mark = RECT {
                        left: right - px(14),
                        right,
                        ..cell
                    };
                    let look = (t.small_symbol, px(14));
                    let tint = crate::theme::rgb(0xffca89);
                    crate::ink::mark(dc, mark, "\u{e1f6}", look, tint, DT_CENTER);
                    cell.right = mark.left - px(4);
                }
                // A narrow column has only the mark, the hint has the words.
                let mut silent = false;
                if !header && let Some(glyph) = data.and_then(|r| r.mark(info.dwItemSpec, n)) {
                    let (before, side, after) = match (main, numeric) {
                        (true, _) => (4, 14, 6),
                        (_, true) => (0, 13, 9),
                        _ => (0, 15, 6),
                    };
                    let mut left = cell.left + px(before);
                    if *numeric {
                        (font, color) = (t.note, t.faint);
                        cell.right -= px(20);
                        let wide = crate::ink::measure(font, &value).map_or(0, |(w, _)| w);
                        left = left.max(cell.right - wide - px(side + after));
                    }
                    let mark = RECT {
                        left,
                        right: left + px(side),
                        ..cell
                    };
                    let align = DT_CENTER | DT_VCENTER | DT_SINGLELINE;
                    crate::ink::text(dc, mark, glyph, t.small_symbol, color, align);
                    cell.left = mark.right + px(after);
                    if main {
                        font = t.hint;
                        let wide = crate::ink::measure(font, &value).map_or(0, |(w, _)| w);
                        silent = wide > cell.right - cell.left && cell.right - cell.left < px(60);
                    }
                }
                if !header
                    && let Some((_, tint)) = data
                        .and_then(|r| r.dot(info.dwItemSpec))
                        .filter(|dot| dot.0 == n)
                {
                    let top = (cell.top + cell.bottom - px(7)) / 2;
                    let mark = RECT {
                        top,
                        right: cell.left + px(7),
                        bottom: top + px(7),
                        ..cell
                    };
                    crate::ink::rounded(dc, mark, px(7), crate::theme::rgb(tint));
                    cell.left += px(15);
                }
                let mut line = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
                if !header && grid.is_some_and(|g| g.path == Some(n)) {
                    line |= DT_PATH_ELLIPSIS;
                }
                let sort = s.sorts.get(&id).filter(|sort| header && sort.0 == n);
                if let Some(&(_, descending)) = sort {
                    let width = crate::ink::measure(font, &value).map_or(0, |(w, _)| w);
                    let mut mark = cell;
                    if *numeric {
                        // Before the caption, which stays above its numbers.
                        let used = px(13 + if grid.is_some() { 7 } else { 4 });
                        // In a narrow column it may stand in the margin.
                        mark.left = (cell.right - width - used).max(start + rect.left);
                        cell.left = mark.left + used;
                    } else {
                        mark.left = (cell.left + width + px(6)).min(cell.right - px(13));
                        cell.right = mark.left - px(3);
                    }
                    mark.right = mark.left + px(13);
                    let glyph = if descending { "\u{e74b}" } else { "\u{e74a}" };
                    let tint = if grid.is_some() { t.accent } else { t.faint };
                    let look = (t.small_symbol, px(13));
                    crate::ink::mark(dc, mark, glyph, look, tint, DT_LEFT);
                    // With totals the accent is on the total.
                    if grid.is_some() && !tall {
                        color = t.accent;
                    }
                }
                let align = if *numeric { DT_RIGHT } else { DT_LEFT };
                let name = match value.strip_suffix(&suffix) {
                    // Smaller letters set the two apart, so the comma goes.
                    Some(name) if !suffix.is_empty() => name.trim_end_matches([' ', ',']),
                    _ => value.trim_end(),
                };
                let mut whole = true;
                if !suffix.is_empty() {
                    let mut count = crate::ink::measure(t.hint, &suffix).map_or(0, |(w, _)| w);
                    let width = crate::ink::measure(font, name).map_or(0, |(w, _)| w);
                    // Beside a sensor a part of a limit would say nothing.
                    let least = if tree.is_none() { count } else { px(24) };
                    if count > px(90) || tree.is_none() {
                        // A long note gives way to the name, a count does not.
                        let room = cell.right - cell.left - width - px(5);
                        let shown = if room < least { 0 } else { count.min(room) };
                        whole = shown == count;
                        count = shown;
                    }
                    if count > 0 {
                        let room = cell.right - count - px(5) - cell.left;
                        // A name that is cut ends before its room does.
                        let seen = Some(width).filter(|&w| w <= room);
                        let seen = seen.or_else(|| crate::ink::cut_width(font, name, room, line));
                        let mut end = cell;
                        end.left = cell.left + seen.unwrap_or(room) + px(5);
                        crate::ink::text(dc, end, &suffix, t.hint, t.faint, line);
                        cell.right = cell.left + room;
                    } else if n == 0
                        && let Some((glyph, tint)) =
                            data.and_then(|rows| rows.state(info.dwItemSpec))
                    {
                        // The hint has the words.
                        let mut end = cell;
                        end.left = (cell.left + width + px(6)).min(cell.right - px(14));
                        let look = (t.small_symbol, px(14));
                        crate::ink::mark(dc, end, glyph, look, crate::theme::rgb(tint), DT_LEFT);
                        cell.right = end.left - px(4);
                    }
                }
                if !silent {
                    crate::ink::text(dc, cell, name, font, color, align | line);
                }
                let room = cell.right - cell.left;
                if hot && !(whole && crate::ink::measure(font, name).is_none_or(|(w, _)| w <= room))
                {
                    s.cut.set(s.cut.get() | 1 << n.min(63));
                }
            }
            if tall || header && data.is_some_and(|rows| rows.ruled()) {
                let mut rule = area;
                rule.bottom -= px(grid.map_or(0, |g| g.lead));
                rule.top = rule.bottom - px(1);
                fill(dc, rule, crate::theme::rgb(0x2d2d2d));
            }
            if !header {
                draw_name_frame(dc, id, info.dwItemSpec, s, t);
            }
            unsafe {
                let _ = RestoreDC(dc, saved);
            }
            if header && focused {
                // As under an open tab. From edge to edge it looks like a fault.
                let left = area.left + px(25);
                let right = (left + px(48)).min(area.right);
                focus_line(
                    dc,
                    RECT {
                        left,
                        right,
                        ..area
                    },
                    s.dpi,
                    t.accent,
                );
            }
            LRESULT(if header {
                CDRF_DODEFAULT
            } else {
                CDRF_SKIPDEFAULT
            } as isize)
        })
    })
}

/// What lights up of a button under the pointer, as the distances from its
/// left, top, right and bottom edge, and the number of the shape that it is a
/// part of. Nothing for a picture, a chart and what only shows something.
#[cfg(test)]
pub fn lit(id: u16) -> Option<([i32; 4], u16)> {
    use super::chrome::Face;
    STATE.with_borrow(|s| {
        let b = s.buttons.get(&id)?;
        let edges = match (&b.frame, &b.sheet) {
            (Some(Face::Badge | Face::Divider { .. } | Face::Slider | Face::Thumbnail(_)), _) => {
                return None;
            }
            (Some(Face::Part(_)), _) => [0, 1, 0, 1],
            (Some(_), _) => [0; 4],
            (None, Some(sheet)) => sheet.lit()?,
            _ => return None,
        };
        let shape = if b.pair == 0 { 0 } else { id.min(b.pair) };
        Some((edges, shape))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_letters_find_the_next_row_and_wrap_around() {
        let rows: Vec<Vec<String>> = ["Архів", "beta", "Звіт", "Звук"]
            .map(|n| vec![n.into()])
            .into();
        assert_eq!(first_match(&rows, "зв", 0), Some(2));
        assert_eq!(first_match(&rows, "зв", 3), Some(3));
        assert_eq!(first_match(&rows, "BE", 3), Some(1));
        assert_eq!(first_match(&rows, "а", 9), Some(0));
        assert_eq!(first_match(&rows, "я", 0), None);
    }

    #[test]
    fn empty_table_focus_is_two_logical_pixels_and_preserves_the_header() {
        for dpi in [96, 120, 144, 192] {
            let surface = crate::surface::Surface::new(128, 80).unwrap();
            let dc = surface.destination();
            let header = RECT {
                left: 1,
                top: 0,
                right: 127,
                bottom: pixels(35, dpi),
            };
            focus_line(dc, header, dpi, crate::theme::rgb(0xbfb1ff));
            let y = header.bottom - pixels(2, dpi);
            assert_eq!(surface.sample(1, y - 1), 0);
            assert_eq!(surface.sample(1, y) & 0xffffff, 0xbfb1ff);
            assert_eq!(surface.sample(126, header.bottom - 1) & 0xffffff, 0xbfb1ff);
            assert_eq!(surface.sample(127, y), 0);
            assert_eq!(surface.sample(1, header.bottom), 0);
        }
    }

    #[test]
    fn native_text_always_terminates_and_never_splits_surrogates() {
        let mut out = [0xffff; 4];
        write_text(&mut out, "а🙂б");
        assert_eq!(out[3], 0);
        assert_eq!(String::from_utf16(&out[..3]).unwrap(), "а🙂");
        write_text(&mut out[..3], "а🙂б");
        assert_eq!(out[1], 0);
        write_text(&mut out[..1], "а");
        assert_eq!(out[0], 0);
        write_text(&mut [], "а");
    }
}
