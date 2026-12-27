//! Drawing on a picture: arrows, frames, lines, numbers, words and covered
//! parts. The page stays above all windows until the picture is copied, saved
//! or closed, and it never closes over marks that nobody has kept.
use super::{
    flyout::{self, Item, Panel, Style},
    *,
};
use crate::{
    clipboard::{
        self, Loose,
        list::{Content, Picture},
    },
    ink::marks::{Aids, Hold, Kind, Mark, cropped},
    surface::Surface as Pixels,
    theme::size,
    workspace::controls,
};
use new_win::native::local::image::{self, Bitmap};
use std::cell::{Cell, RefCell};
use windows::{
    Win32::{Graphics::Gdi::*, UI::Controls::WM_MOUSELEAVE},
    core::{Error, PCWSTR},
};

/// The sign for it on the buttons that open it.
pub(super) const SIGN: &str = "\u{e70f}";
/// No button of the bar, of a panel or of a picture above windows has these.
pub(super) const FIRST: u16 = 62_000;
const SHEET: u16 = FIRST;
const TOOL: u16 = FIRST + 1;
const COLOR: u16 = FIRST + 20;
const SIZE: u16 = FIRST + 30;
const UNDO: u16 = FIRST + 31;
const REDO: u16 = FIRST + 32;
const ABOVE: u16 = FIRST + 33;
const SAVE: u16 = FIRST + 34;
const COPY: u16 = FIRST + 35;
pub(super) const CLOSE: u16 = FIRST + 36;
/// The answers to the question before marks are lost.
const STAY: u16 = FIRST + 37;
const LEAVE: u16 = FIRST + 38;

/// The last one draws nothing. It moves and changes what is there.
const TOOLS: [(Option<Kind>, &str, &str, &str); 9] = [
    (Some(Kind::Arrow), "\u{f00d}", "Arrow", "Стрілка"),
    (Some(Kind::Frame), "\u{e739}", "Frame", "Рамка"),
    (Some(Kind::Pen), SIGN, "Pencil", "Олівець"),
    (Some(Kind::Marker), "\u{e7e6}", "Marker", "Маркер"),
    (
        Some(Kind::Number),
        "\u{f00c}",
        "Numbers in order",
        "Номери по черзі",
    ),
    (Some(Kind::Words), "\u{e8d2}", "Words", "Напис"),
    (
        Some(Kind::Cover),
        "\u{ed1a}",
        "Cover a part",
        "Приховати частину",
    ),
    (Some(Kind::Crop), "\u{e7a8}", "Crop", "Обрізати"),
    (None, "\u{e8b0}", "Move and change", "Пересунути чи змінити"),
];
const COLORS: [(u32, &str, &str); 6] = [
    (0xf0504f, "Red", "Червоний"),
    (0xffc53d, "Yellow", "Жовтий"),
    (0x35c46a, "Green", "Зелений"),
    (0x4a90f7, "Blue", "Синій"),
    (0xffffff, "White", "Білий"),
    (0x1a1a1a, "Black", "Чорний"),
];
/// How thick a line is, and the line that stands for it on its button.
const SIZES: [(f32, i32, &str, &str); 3] = [
    (3.0, 2, "Thin lines", "Тонкі лінії"),
    (5.0, 4, "Medium lines", "Середні лінії"),
    (8.0, 8, "Thick lines", "Товсті лінії"),
];
/// Around the picture and the buttons, and between the two.
const EDGE: i32 = 12;
const BETWEEN: i32 = 10;
/// The row of the buttons.
const ROW: i32 = 32;
/// The ground of a tool, and between two groups of them.
const CELL: i32 = size::MARKS - size::APART;
const GROUPS: i32 = 14;
/// Something shorter was only a click.
const SHORT: f32 = 4.0;
/// So near to a mark is on it.
const NEAR: f32 = 7.0;

/// What is chosen, also for the next picture.
#[derive(Clone, Copy)]
pub(super) struct Look {
    tool: usize,
    /// For a marker, and for all others.
    colors: [usize; 2],
    size: usize,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            tool: 0,
            colors: [1, 0],
            size: 1,
        }
    }
}

impl Look {
    fn kind(&self) -> Option<Kind> {
        TOOLS[self.tool].0
    }
    fn slot(&self) -> usize {
        usize::from(self.kind() != Some(Kind::Marker))
    }
    fn color(&self) -> u32 {
        COLORS[self.colors[self.slot()]].0
    }
}

/// The picture with its marks, for the panel that draws it.
pub(super) struct Sheet {
    full: Pixels,
    /// As large as on the screen.
    shown: Pixels,
    marks: Marks,
    /// Somebody types the words of the last mark.
    types: bool,
    /// The mark that was taken last, while the tool for it is on.
    chosen: Option<usize>,
}

/// Every change keeps the list before it, so the marks themselves are shared.
type Marks = Vec<Rc<Mark>>;

#[derive(Clone)]
pub(super) struct Page(Rc<RefCell<Sheet>>);

impl PartialEq for Page {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Page {
    /// Often only a small part of it has changed.
    pub fn draw(&self, dc: HDC, r: RECT) {
        let sheet = self.0.borrow();
        let scale = (r.right - r.left) as f32 / sheet.full.size().0 as f32;
        crate::ink::settle(dc);
        let mut part = r;
        unsafe {
            let mut clip = RECT::default();
            if GetClipBox(dc, &mut clip) != RGN_ERROR {
                let _ = IntersectRect(&mut part, &r, &clip);
            }
            let (w, h) = (part.right - part.left, part.bottom - part.top);
            let (x, y) = (part.left - r.left, part.top - r.top);
            let from = Some(sheet.shown.destination());
            let _ = BitBlt(dc, part.left, part.top, w, h, from, x, y, SRCCOPY);
        }
        let at = (r.left, r.top);
        let aids = Aids {
            caret: sheet.types,
            chosen: sheet.chosen,
            crop: true,
        };
        crate::ink::marks::draw(dc, at, part, scale, &sheet.marks, aids);
    }
}

impl Sheet {
    /// The middle colour of a part. It is all that is left of it.
    fn tone(&self, (left, top, right, bottom): (f32, f32, f32, f32)) -> u32 {
        let (pixels, w, h) = self.full.pixels();
        let clip = |v: f32, most: u32| (v.max(0.0) as u32).min(most);
        let (left, right) = (clip(left, w - 1), clip(right.ceil(), w));
        let (top, bottom) = (clip(top, h - 1), clip(bottom.ceil(), h));
        // Some thousand pixels are enough.
        let step = |long: u32| (long / 64).max(1) as usize;
        let mut sum = [0u64; 3];
        let mut count = 0;
        for y in (top..bottom).step_by(step(bottom - top)) {
            for x in (left..right).step_by(step(right - left)) {
                let pixel = pixels[(y * w + x) as usize];
                for (sum, by) in sum.iter_mut().zip([16, 8, 0]) {
                    *sum += u64::from(pixel >> by & 255);
                }
                count += 1;
            }
        }
        let [r, g, b] = sum.map(|sum| (sum / count.max(1)) as u32);
        r << 16 | g << 8 | b
    }

    /// What somebody holds at a point: the mark on top of the others.
    fn hold(&self, at: (f32, f32), slack: f32, cut: bool) -> Option<(usize, Hold)> {
        let all = self.marks.iter().enumerate().rev();
        let mut all = all.filter(|(_, mark)| (mark.kind == Kind::Crop) == cut);
        all.find_map(|(n, mark)| Some((n, mark.hold(at, slack)?)))
    }

    /// The picture in its own size with all marks in it, or what is left of it.
    fn finished(&self) -> Option<Bitmap> {
        let (w, h) = self.full.size();
        let mut whole = Pixels::new(w, h)?;
        let source = self.full.pixels().0;
        whole.pixels_mut().copy_from_slice(source);
        let area = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        let dc = whole.destination();
        if !crate::ink::marks::draw(dc, (0, 0), area, 1.0, &self.marks, Aids::default()) {
            return None;
        }
        let solid = source.iter().all(|pixel| pixel >> 24 == 255);
        let opaque = if solid { 0xff00_0000 } else { 0 };
        let (left, top, right, bottom) = match cropped(&self.marks) {
            Some((l, t, r, b)) => {
                let on = |v: f32, most: i32| (v.round() as i32).clamp(0, most) as usize;
                (on(l, w - 1), on(t, h - 1), on(r, w), on(b, h))
            }
            None => (0, 0, w as usize, h as usize),
        };
        let (right, bottom) = (right.max(left + 1), bottom.max(top + 1));
        let rows = whole.pixels().0.chunks_exact(w as usize);
        let rows = rows.take(bottom).skip(top);
        let pixels = rows.flat_map(|row| &row[left..right]);
        let (width, height) = ((right - left) as u32, (bottom - top) as u32);
        Some(Bitmap {
            source: (width, height),
            width,
            height,
            pixels: pixels.flat_map(|p| (p | opaque).to_le_bytes()).collect(),
        })
    }
}

/// What becomes of the finished picture.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Way {
    Copy,
    Save,
    Above,
}

/// Read on a worker thread.
pub(super) struct Opened {
    picture: Picture,
    image: Option<Bitmap>,
    name: String,
    /// The picture above all windows that it came from.
    from: Option<isize>,
}

pub(super) struct View {
    pub panel: Panel,
    page: Page,
    picture: Picture,
    name: String,
    from: Option<isize>,
    /// The size of the picture in the panel.
    shown: (i32, i32),
    look: Look,
    /// The last mark follows the pointer.
    draws: bool,
    /// A mark that follows the pointer as it was, and where it was taken.
    moves: Option<(usize, Hold, Mark, (f32, f32))>,
    /// The marks before what is being drawn, typed or moved now.
    before: Option<Marks>,
    /// The marks before every change, and those that were taken back.
    past: Vec<Marks>,
    undone: Vec<Marks>,
    /// There are marks that are neither copied nor saved.
    fresh: bool,
    /// The buttons ask whether these marks can go.
    asks: bool,
    /// The picture is being finished, copied or saved.
    busy: Option<Way>,
    /// The pointer and the shift of the panel when its ground was pressed.
    grip: Option<(POINT, (i32, i32))>,
    /// The first of two units of a letter such as an emoji.
    half: u16,
}

/// As large as it is, or smaller so that all of it is on the screen.
fn fit((w, h): (i32, i32), (wide, high): (i32, i32)) -> (i32, i32) {
    let part = (f64::from(wide) / f64::from(w)).min(f64::from(high) / f64::from(h));
    let side = |n: i32| ((f64::from(n) * part.min(1.0)).round() as i32).max(1);
    (side(w), side(h))
}

/// A point of a message of the mouse.
fn client(msg: &MSG) -> (i32, i32) {
    let l = msg.lParam.0;
    (i32::from(l as i16), i32::from((l >> 16) as i16))
}

thread_local! {
    /// How the pointer looks on the picture.
    static POINTER: Cell<PCWSTR> = const { Cell::new(IDC_CROSS) };
}

/// Its own pointer in the place of the arrow while it is on the picture.
pub(super) fn aims(child: HWND) -> bool {
    let sheet = unsafe { GetDlgCtrlID(child) } == i32::from(SHEET);
    if sheet {
        aim();
    }
    sheet
}

fn aim() {
    if let Ok(pointer) = unsafe { LoadCursorW(None, POINTER.get()) } {
        unsafe { SetCursor(Some(pointer)) };
    }
}

/// The nearest of eight directions, or a square.
fn straight(from: (f32, f32), to: (f32, f32), kind: Kind) -> (f32, f32) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    if matches!(kind, Kind::Frame | Kind::Cover | Kind::Crop) {
        let side = dx.abs().max(dy.abs());
        return (from.0 + side.copysign(dx), from.1 + side.copysign(dy));
    }
    let eighth = std::f32::consts::FRAC_PI_4;
    let (sin, cos) = ((dy.atan2(dx) / eighth).round() * eighth).sin_cos();
    let long = dx * cos + dy * sin;
    (from.0 + long * cos, from.1 + long * sin)
}

impl View {
    fn new(win: &Window, opened: Opened, mut look: Look) -> Result<Self> {
        // There is nothing to move on a new picture.
        if look.kind().is_none() {
            look.tool = 0;
        }
        POINTER.set(IDC_CROSS);
        let image = opened.image.as_ref().ok_or_else(Error::empty)?;
        let full = Pixels::from_image(image).ok_or_else(Error::empty)?;
        let area = win.bounds.get();
        let scale = |n: i32| n * 96 / win.dpi() as i32;
        let (wide, high) = (scale(area.right - area.left), scale(area.bottom - area.top));
        // The bar stays free, and some of the screen on all sides.
        let room = (wide - 2 * EDGE - 64, high - 2 * EDGE - BETWEEN - ROW - 128);
        let own = full.size();
        let most = (win.px(room.0.max(64)), win.px(room.1.max(64)));
        let (w, h) = fit(own, most);
        let shown = (scale(w).max(1), scale(h).max(1));
        let (w, h) = (win.px(shown.0), win.px(shown.1));
        let small = controls::themed(|t, _, _| {
            let small = above::shown(&full, (w, h), t.panel)?;
            // On the screen it has an edge, in the file it has none.
            let all = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            let edge = t.edge(0xffffff29);
            crate::ink::ring(small.destination(), all, 0, win.px(1), edge);
            Some(small)
        });
        let sheet = Sheet {
            shown: small.ok_or_else(Error::empty)?,
            full,
            marks: Vec::new(),
            types: false,
            chosen: None,
        };
        let title = win.tr("Drawing on a picture", "Малювання на зображенні");
        let mut panel = Panel::new(win, flyout::MIDDLE, title)?;
        // It covers most of the screen, so it only shines through.
        panel.rises = Some(0);
        let mut view = Self {
            panel,
            page: Page(Rc::new(RefCell::new(sheet))),
            picture: opened.picture,
            name: opened.name,
            from: opened.from,
            shown,
            look,
            draws: false,
            moves: None,
            before: None,
            past: Vec::new(),
            undone: Vec::new(),
            fresh: false,
            asks: false,
            busy: None,
            grip: None,
            half: 0,
        };
        view.render(win, SHEET)?;
        Ok(view)
    }

    /// The width of the buttons without the space around them.
    fn tools(win: &Window) -> (i32, [i32; 2]) {
        let wide = |en, uk| controls::command_width(win.tr(en, uk), true);
        let words = [wide("Save", "Зберегти"), wide("Copy", "Копіювати")];
        let marks = (TOOLS.len() + 1 + COLORS.len() + 2) as i32 * size::MARKS + 4 * GROUPS;
        let ends = 2 * size::MARKS + words[0] + words[1] + 3 * size::FRAMES;
        (marks + ends, words)
    }

    fn render(&mut self, win: &Window, focus: u16) -> Result<()> {
        let (tools, words) = Self::tools(win);
        let (w, h) = self.shown;
        let width = tools.max(w) + 2 * EDGE;
        let y = EDGE + h + BETWEEN;
        let whole = win.tr("The picture", "Зображення");
        let place = [(width - w) / 2, EDGE, w, h];
        let mut sheet = Item::label(place, Style::Sheet, "").button(SHEET, whole);
        sheet.sheet = Some(self.page.clone());
        let mut v = vec![sheet];
        match self.asks {
            true => self.question(win, width, y, &mut v),
            false => self.row(win, (width, y), words, &mut v),
        }
        let focus = match v.iter().any(|item| item.id == focus) {
            true => focus,
            false => SHEET,
        };
        let keyboard = self.panel.keyboard();
        self.panel
            .update(win, (width, y + ROW + EDGE), v, focus, keyboard)
    }

    fn row(&self, win: &Window, (width, y): (i32, i32), words: [i32; 2], v: &mut Vec<Item>) {
        let mut x = EDGE;
        let top = y + (ROW - CELL) / 2;
        let cell = |x: i32, on, dead, mark: &str| {
            let style = Style::Cell {
                on,
                dead,
                more: false,
            };
            Item::label([x, top, CELL, CELL], style, mark)
        };
        for (n, (_, mark, en, uk)) in TOOLS.iter().enumerate() {
            let name = format!("{} · {}", win.tr(en, uk), n + 1);
            v.push(cell(x, n == self.look.tool, false, mark).button(TOOL + n as u16, name));
            x += size::MARKS;
        }
        x += GROUPS;
        let ink = self.color();
        for (n, (color, en, uk)) in COLORS.iter().enumerate() {
            let style = Style::Paint {
                color: *color,
                on: Some(*color) == ink,
            };
            let place = [x, top, CELL, CELL];
            v.push(Item::label(place, style, "").button(COLOR + n as u16, win.tr(en, uk)));
            x += size::MARKS;
        }
        x += GROUPS;
        let (_, thick, en, uk) = SIZES[self.look.size];
        let style = Style::Stroke(thick);
        v.push(Item::label([x, top, CELL, CELL], style, "").button(SIZE, win.tr(en, uk)));
        x += size::MARKS + GROUPS;
        let (none, back) = (self.past.is_empty(), self.undone.is_empty());
        let undo = win.tr("Undo · Ctrl+Z", "Скасувати · Ctrl+Z");
        let redo = win.tr("Redo · Ctrl+Y", "Повторити · Ctrl+Y");
        v.push(cell(x, false, none, "\u{e7a7}").button(UNDO, undo));
        v.push(cell(x + size::MARKS, false, back, "\u{e7a6}").button(REDO, redo));
        // From the end to the left.
        let mut x = width - EDGE - CELL;
        let close = win.tr("Close · Esc", "Закрити · Esc");
        v.push(cell(x, false, false, "\u{e711}").button(CLOSE, close));
        let names = [
            (COPY, "\u{e8c8}", win.tr("Copy", "Копіювати"), words[1]),
            (SAVE, "\u{e896}", win.tr("Save", "Зберегти"), words[0]),
        ];
        for (id, mark, text, wide) in names {
            x -= size::FRAMES + wide;
            v.push(Item::label([x, y, wide, ROW], Style::Plain(mark), text).button(id, text));
        }
        x -= size::FRAMES + CELL;
        let above = win.tr("Keep above all windows", "Тримати поверх усіх вікон");
        v.push(cell(x, false, false, above::SIGN).button(ABOVE, above));
    }

    fn question(&self, win: &Window, width: i32, y: i32, v: &mut Vec<Item>) {
        let text = win.tr(
            "The marks are not copied or saved. Close without them?",
            "Позначки не скопійовано й не збережено. Закрити без них?",
        );
        let answers = [
            (LEAVE, "\u{e711}", win.tr("Close", "Закрити")),
            (STAY, "\u{e7a7}", win.tr("Go back", "Назад")),
        ];
        let mut x = width - EDGE;
        let mut buttons = Vec::new();
        for (id, mark, text) in answers {
            let wide = controls::command_width(text, true);
            x -= wide;
            buttons.push(Item::label([x, y, wide, ROW], Style::Plain(mark), text).button(id, text));
            x -= size::FRAMES;
        }
        // Beside its answers, however wide the picture is.
        let wide = controls::bare_width(text, false) - 32;
        let left = (x - size::FRAMES - wide).max(EDGE + 4);
        let place = [left, y, x - size::FRAMES - left, ROW];
        v.push(Item::label(place, Style::Text, text));
        // The keyboard goes from the left to the right.
        v.extend(buttons.into_iter().rev());
    }

    fn order(&self) -> Vec<u16> {
        let tools = (0..TOOLS.len() as u16).map(|n| TOOL + n);
        let colors = (0..COLORS.len() as u16).map(|n| COLOR + n);
        let rest = [SIZE, UNDO, REDO, ABOVE, SAVE, COPY, CLOSE, STAY, LEAVE];
        let all = [SHEET].into_iter().chain(tools).chain(colors).chain(rest);
        all.filter(|&id| self.panel.contains(id)).collect()
    }

    fn repaint(&self) {
        if let Some(sheet) = self.panel.child(SHEET) {
            let _ = unsafe { InvalidateRect(Some(sheet), None, false) };
        }
    }

    /// Only the end of the last mark. A line of a thousand points gets its next
    /// one as quickly as the first.
    fn repaint_end(&self, win: &Window) {
        let sheet = self.page.0.borrow();
        let (Some(mark), Some(child)) = (sheet.marks.last(), self.panel.child(SHEET)) else {
            return;
        };
        let last = match mark.kind {
            Kind::Pen | Kind::Marker => 4,
            _ => usize::MAX,
        };
        let (left, top, right, bottom) = mark.reach(last);
        let scale = self.scale(win, &sheet);
        // Nothing beyond this can be on the screen, and more would overflow.
        let near = |v: f32, by: f32| ((v * scale).round() + by).clamp(-9.0, 32e3) as i32;
        let part = RECT {
            left: near(left, -2.0),
            top: near(top, -2.0),
            right: near(right, 2.0),
            bottom: near(bottom, 2.0),
        };
        let _ = unsafe { InvalidateRect(Some(child), Some(&part), false) };
    }

    fn unit(&self, win: &Window) -> f32 {
        win.dpi() as f32 / 96.0
    }

    /// The size of one pixel of the picture on the screen.
    fn scale(&self, win: &Window, sheet: &Sheet) -> f32 {
        win.px(self.shown.0) as f32 / sheet.full.size().0 as f32
    }

    /// The colour of the chosen mark, or of the next one. A cut and a covered
    /// part have none.
    fn color(&self) -> Option<u32> {
        let sheet = self.page.0.borrow();
        match self.look.kind() {
            Some(Kind::Cover | Kind::Crop) => None,
            Some(_) => Some(self.look.color()),
            None => {
                let mark = sheet.marks.get(sheet.chosen?)?;
                let own = !matches!(mark.kind, Kind::Cover | Kind::Crop);
                own.then_some(mark.color)
            }
        }
    }

    /// What of the marks is at a point. The tool for a cut takes nothing else,
    /// and it moves only what is smaller than the picture.
    fn found(&self, win: &Window, at: (f32, f32)) -> Option<(usize, Hold)> {
        let sheet = self.page.0.borrow();
        let slack = NEAR * self.unit(win) / self.scale(win, &sheet);
        match self.look.kind() {
            Some(Kind::Crop) => sheet.hold(at, slack, true),
            Some(Kind::Words) => sheet
                .hold(at, 0.0, false)
                .filter(|&(n, _)| sheet.marks[n].kind == Kind::Words),
            Some(_) => None,
            None => {
                let edge = |hold: &(usize, Hold)| hold.1 != Hold::All;
                let mark = sheet.hold(at, slack, false);
                mark.or_else(|| sheet.hold(at, slack, true).filter(edge))
            }
        }
    }

    /// The pointer shows what a press would do here.
    fn point(&self, win: &Window, at: (f32, f32)) {
        let shape = match (self.look.kind(), self.found(win, at)) {
            (Some(Kind::Words), Some(_)) => IDC_IBEAM,
            (_, Some((_, Hold::All))) => IDC_SIZEALL,
            (_, Some((n, Hold::Edge(across, down)))) => {
                let sheet = self.page.0.borrow();
                let mark = &sheet.marks[n];
                match (across, down) {
                    _ if mark.kind == Kind::Arrow => IDC_SIZEALL,
                    (Some(_), None) => IDC_SIZEWE,
                    (None, _) => IDC_SIZENS,
                    (Some(a), Some(b)) => {
                        let (l, t, _, _) = mark.area();
                        let (left, up) = (mark.path[a].0 == l, mark.path[b].1 == t);
                        if left == up {
                            IDC_SIZENWSE
                        } else {
                            IDC_SIZENESW
                        }
                    }
                }
            }
            (None, None) => IDC_ARROW,
            (Some(_), None) => IDC_CROSS,
        };
        POINTER.set(shape);
        aim();
    }

    /// The point of the picture below a point of its place in the panel.
    fn spot(&self, win: &Window, (x, y): (i32, i32)) -> (f32, f32) {
        let (w, h) = self.page.0.borrow().full.size();
        let on = |at: i32, wide: i32, all: i32| {
            let wide = win.px(wide).max(1) as f32;
            (at as f32 * all as f32 / wide).clamp(0.0, all as f32)
        };
        (on(x, self.shown.0, w), on(y, self.shown.1, h))
    }

    fn mark(&self, win: &Window, kind: Kind, path: Vec<(f32, f32)>) -> Mark {
        let unit = self.unit(win);
        let sheet = self.page.0.borrow();
        // Some of them can be gone, and none may be there twice.
        let numbers = sheet.marks.iter().filter(|m| m.kind == Kind::Number);
        let last = numbers.filter_map(|m| m.text.parse::<usize>().ok()).max();
        Mark {
            kind,
            path,
            color: self.look.color(),
            size: SIZES[self.look.size].0 * unit,
            unit,
            text: match kind {
                Kind::Number => (last.unwrap_or(0) + 1).to_string(),
                _ => String::new(),
            },
        }
    }

    fn begin(&mut self, win: &Window, at: (f32, f32)) {
        self.settle(win);
        let found = self.found(win, at);
        let mut sheet = self.page.0.borrow_mut();
        let before = sheet.marks.clone();
        let Some(kind) = self.look.kind().filter(|_| found.is_none()) else {
            let old = std::mem::replace(&mut sheet.chosen, found.map(|(n, _)| n));
            if let Some((n, hold)) = found {
                self.before = Some(before);
                if self.look.kind() == Some(Kind::Words) {
                    // Words that were finished are typed again.
                    let mark = sheet.marks.remove(n);
                    sheet.marks.push(mark);
                    (sheet.types, sheet.chosen) = (true, None);
                } else {
                    let mark = Mark::clone(&sheet.marks[n]);
                    self.moves = Some((n, hold, mark, at));
                }
            }
            let other = old != sheet.chosen;
            drop(sheet);
            self.repaint();
            if other {
                self.renew(win);
            }
            return;
        };
        self.before = Some(before);
        // Only one cut counts, so a new one takes the place of the old one.
        sheet
            .marks
            .retain(|mark| kind != Kind::Crop || mark.kind != Kind::Crop);
        drop(sheet);
        let path = match kind {
            Kind::Arrow | Kind::Frame | Kind::Cover | Kind::Crop => vec![at, at],
            _ => vec![at],
        };
        let mark = self.mark(win, kind, path);
        let types = kind == Kind::Words;
        let mut sheet = self.page.0.borrow_mut();
        // A new cut can go again at once, with Delete.
        sheet.chosen = (kind == Kind::Crop).then_some(sheet.marks.len());
        sheet.marks.push(Rc::new(mark));
        sheet.types = types;
        drop(sheet);
        self.draws = !types;
        self.repaint_end(win);
    }

    /// The mark that somebody holds goes with the pointer.
    fn carry(&mut self, at: (f32, f32)) {
        let Some((n, hold, was, from)) = &self.moves else {
            return;
        };
        let mut sheet = self.page.0.borrow_mut();
        let by = (at.0 - from.0, at.1 - from.1);
        let mut mark = was.moved(*hold, by, sheet.full.size());
        if mark.kind == Kind::Cover {
            mark.color = sheet.tone(mark.area());
        }
        sheet.marks[*n] = Rc::new(mark);
        drop(sheet);
        self.repaint();
    }

    fn go(&mut self, win: &Window, at: (f32, f32), shift: bool) {
        // Where it was, and where it is then.
        self.repaint_end(win);
        let mut sheet = self.page.0.borrow_mut();
        let Some(mark) = sheet.marks.pop() else {
            return;
        };
        let mut mark = Rc::unwrap_or_clone(mark);
        let from = mark.path[0];
        match mark.kind {
            Kind::Number => mark.path = vec![at],
            Kind::Pen | Kind::Marker if shift => {
                mark.path = vec![from, straight(from, at, mark.kind)];
                self.repaint();
            }
            Kind::Pen | Kind::Marker => {
                let last = mark.path[mark.path.len() - 1];
                if (at.0 - last.0).hypot(at.1 - last.1) >= 1.5 {
                    mark.path.push(at);
                }
            }
            kind => {
                mark.path[1] = if shift { straight(from, at, kind) } else { at };
                if kind == Kind::Cover {
                    mark.color = sheet.tone(mark.area());
                }
            }
        }
        sheet.marks.push(Rc::new(mark));
        drop(sheet);
        self.repaint_end(win);
    }

    /// The pointer or the keyboard has finished what it did.
    fn settle(&mut self, win: &Window) {
        let Some(before) = self.before.take() else {
            return;
        };
        self.repaint_end(win);
        let mut sheet = self.page.0.borrow_mut();
        sheet.types = false;
        let moved = self.moves.take().map(|(n, ..)| n);
        let changed = match moved {
            Some(n) => sheet.marks.get(n),
            None => sheet.marks.last(),
        };
        let empty = changed.map(|mark| (mark.kind, empty(mark)));
        match empty {
            // Without a word left there is nothing to see.
            Some((Kind::Words, true)) => _ = sheet.marks.pop(),
            Some((_, true)) => (sheet.marks, sheet.chosen) = (before.clone(), None),
            _ => {}
        }
        drop(sheet);
        self.draws = false;
        self.changed(before);
        self.renew(win);
    }

    /// Keeps the marks before a change, if it was one.
    fn changed(&mut self, before: Marks) {
        let sheet = self.page.0.borrow();
        let same = sheet.marks.len() == before.len()
            && sheet
                .marks
                .iter()
                .zip(&before)
                .all(|(a, b)| Rc::ptr_eq(a, b));
        drop(sheet);
        if !same {
            // Without a mark there is nothing to lose.
            self.fresh = !self.page.0.borrow().marks.is_empty();
            self.past.push(before);
            self.undone.clear();
        }
    }

    /// Takes back what is drawn or typed just now.
    fn cancel(&mut self, win: &Window) -> bool {
        let Some(before) = self.before.take() else {
            return false;
        };
        let mut sheet = self.page.0.borrow_mut();
        (sheet.marks, sheet.types, sheet.chosen) = (before, false, None);
        drop(sheet);
        (self.draws, self.moves) = (false, None);
        let _ = unsafe { ReleaseCapture() };
        self.repaint();
        self.renew(win);
        true
    }

    pub fn has_keyboard(&self) -> bool {
        let focus = unsafe { GetFocus() };
        focus == self.panel.hwnd || unsafe { IsChild(self.panel.hwnd, focus) }.as_bool()
    }

    fn types(&self) -> bool {
        self.page.0.borrow().types
    }

    fn renew(&mut self, win: &Window) {
        let focus = self.panel.focused();
        let _ = self.render(win, focus);
    }

    /// Letters come to the panel itself while somebody types.
    fn listen(&self) {
        if self.types() && !cfg!(test) {
            let _ = unsafe { SetFocus(Some(self.panel.hwnd)) };
        }
    }

    fn step(&mut self, win: &Window, back: bool) {
        let (from, to) = match back {
            true => (&mut self.past, &mut self.undone),
            false => (&mut self.undone, &mut self.past),
        };
        let Some(marks) = from.pop() else {
            return;
        };
        let mut sheet = self.page.0.borrow_mut();
        self.fresh = !marks.is_empty();
        to.push(std::mem::replace(&mut sheet.marks, marks));
        sheet.chosen = None;
        drop(sheet);
        self.repaint();
        self.renew(win);
    }

    /// Changes the chosen mark, or takes it away.
    fn alter(&mut self, win: &Window, change: impl FnOnce(&mut Marks, usize)) -> bool {
        self.settle(win);
        let mut sheet = self.page.0.borrow_mut();
        let Some(n) = sheet.chosen else {
            return false;
        };
        let before = sheet.marks.clone();
        change(&mut sheet.marks, n);
        if sheet.marks.len() < before.len() {
            sheet.chosen = None;
        }
        drop(sheet);
        self.changed(before);
        self.repaint();
        self.renew(win);
        true
    }

    /// Words that are being typed change with the choice.
    fn choose(&mut self, win: &Window, change: impl FnOnce(&mut Look)) {
        change(&mut self.look);
        if self.look.kind().is_some() {
            self.page.0.borrow_mut().chosen = None;
        }
        if self.types() {
            if self.look.kind() == Some(Kind::Words) {
                let unit = self.unit(win);
                let mut sheet = self.page.0.borrow_mut();
                if let Some(mark) = sheet.marks.last_mut() {
                    let mark = Rc::make_mut(mark);
                    mark.color = self.look.color();
                    mark.size = SIZES[self.look.size].0 * unit;
                }
            } else {
                self.settle(win);
            }
        }
        self.repaint();
        self.renew(win);
        self.listen();
    }
}

impl Bar {
    /// Reads the picture in its full size first.
    pub(super) fn draw_on(
        &mut self,
        win: &Window,
        picture: Picture,
        name: String,
        from: Option<HWND>,
    ) {
        self.remember_front(win);
        self.hide_panel(win);
        if let Some(view) = self.marks.as_ref().filter(|view| view.fresh) {
            return view.panel.activate();
        }
        let from = from.map(|hwnd| hwnd.0 as isize);
        let asked = self.jobs.submit(move || {
            let image = image::of_png(&picture.png, u32::MAX).ok();
            Reply::Sheet(Box::new(Opened {
                picture,
                image,
                name,
                from,
            }))
        });
        if !asked {
            self.command_error(win);
        }
    }

    pub(super) fn sheet_ready(&mut self, win: &Window, opened: Opened) {
        match View::new(win, opened, self.drawing) {
            Ok(view) => self.marks = Some(Box::new(view)),
            Err(_) => win.error(win.tr(
                "Could not open the picture to draw on it.",
                "Не вдалося відкрити зображення, щоб малювати на ньому.",
            )),
        }
    }

    fn close_marks(&mut self, win: &Window) {
        self.marks = None;
        self.soon(win);
    }

    pub(super) fn marks_click(&mut self, win: &Window, id: u16) {
        let Some(view) = &mut self.marks else {
            return;
        };
        match id {
            _ if (TOOL..TOOL + TOOLS.len() as u16).contains(&id) => {
                view.choose(win, |look| look.tool = usize::from(id - TOOL));
            }
            _ if (COLOR..COLOR + COLORS.len() as u16).contains(&id) => {
                let n = usize::from(id - COLOR);
                if view.color().is_some() && view.look.kind().is_none() {
                    view.alter(win, |marks, at| {
                        Rc::make_mut(&mut marks[at]).color = COLORS[n].0
                    });
                } else {
                    view.choose(win, |look| {
                        // These have no colour of their own.
                        if matches!(look.kind(), Some(Kind::Cover | Kind::Crop) | None) {
                            look.tool = 0;
                        }
                        look.colors[look.slot()] = n;
                    });
                }
            }
            SIZE => {
                view.choose(win, |look| look.size = (look.size + 1) % SIZES.len());
                let size = SIZES[view.look.size].0;
                view.alter(win, |marks, at| {
                    if !matches!(marks[at].kind, Kind::Cover | Kind::Crop) {
                        let mark = Rc::make_mut(&mut marks[at]);
                        mark.size = size * mark.unit;
                    }
                });
            }
            UNDO | REDO => {
                view.settle(win);
                view.step(win, id == UNDO);
            }
            COPY => self.finish(win, Way::Copy),
            SAVE => self.finish(win, Way::Save),
            ABOVE => self.finish(win, Way::Above),
            STAY => {
                view.asks = false;
                let _ = view.render(win, SHEET);
            }
            CLOSE => {
                view.settle(win);
                if !view.fresh {
                    return self.close_marks(win);
                }
                view.asks = true;
                let _ = view.render(win, STAY);
            }
            LEAVE => self.close_marks(win),
            _ => {}
        }
        if let Some(view) = &self.marks {
            self.drawing = view.look;
        }
    }

    fn finish(&mut self, win: &Window, way: Way) {
        let Some(view) = &mut self.marks else {
            return;
        };
        view.settle(win);
        if view.busy.is_some() {
            return;
        }
        view.busy = Some(way);
        view.page.0.borrow_mut().chosen = None;
        view.repaint();
        if view.page.0.borrow().marks.is_empty() {
            let picture = view.picture.clone();
            return self.marked(win, way, Some(picture));
        }
        let image = view.page.0.borrow().finished();
        let asked = image.is_some_and(|image| {
            self.jobs.submit(move || {
                let png = image::png_of(&image).ok();
                Reply::Marked(way, png.and_then(crate::clipboard::list::picture))
            })
        });
        if !asked {
            self.marked(win, way, None);
        }
    }

    /// The picture is ready. The page closes only after it is really copied.
    pub(super) fn marked(&mut self, win: &Window, way: Way, picture: Option<Picture>) {
        let Some(view) = &mut self.marks else {
            return;
        };
        let Some(picture) = picture else {
            view.busy = None;
            return win.error(win.tr(
                "Could not finish the picture with its marks.",
                "Не вдалося зберегти позначки на зображенні.",
            ));
        };
        let (name, from) = (view.name.clone(), view.from);
        match way {
            Way::Copy => self.copy_content(win, Content::Picture(picture)),
            Way::Save => self.save_shot(win, name, picture.png),
            Way::Above => {
                self.close_marks(win);
                if let Some(from) = from {
                    above::leave(HWND(from as *mut _));
                }
                self.keep_above(win, picture, name);
            }
        }
    }

    /// What was asked for is done, or it is not.
    pub(super) fn marks_kept(&mut self, win: &Window, way: Way, done: bool) {
        let Some(view) = self.marks.as_mut().filter(|v| v.busy == Some(way)) else {
            return;
        };
        view.busy = None;
        if done {
            view.fresh = false;
            if way == Way::Copy {
                self.close_marks(win);
            }
        }
    }

    pub(super) fn marks_typed(&mut self, win: &Window, unit: u16) {
        let Some(view) = &mut self.marks else {
            return;
        };
        let half = std::mem::replace(&mut view.half, unit);
        let two = String::from_utf16(&[half, unit]).ok();
        let one = || char::from_u32(unit.into()).filter(|c| !c.is_control());
        match two.filter(|two| two.chars().count() == 1) {
            Some(letter) => view.write(win, &letter),
            None => _ = one().map(|c| view.write(win, c.encode_utf8(&mut [0; 4]))),
        }
    }

    fn marks_paste(&mut self, win: &Window) {
        let Some(view) = self.marks.as_mut().filter(|view| view.types()) else {
            return;
        };
        if !clipboard::has_loose() {
            return;
        }
        match clipboard::read_loose(win.handle) {
            Ok(Loose::Text(text)) => view.write(win, &text),
            Ok(_) => {}
            Err(_) => win.error(win.tr(
                "Another program is using the clipboard. Try again.",
                "Буфер обміну зайнятий іншою програмою. Спробуйте ще раз.",
            )),
        }
    }

    /// Everything that the mouse does on this page. True when nothing else may
    /// see it.
    pub(super) fn marks_pointer(&mut self, win: &Window, id: u16, msg: &MSG) -> bool {
        let Some(view) = &mut self.marks else {
            return false;
        };
        let panel = view.panel.hwnd;
        if msg.hwnd != panel && !unsafe { IsChild(panel, msg.hwnd) }.as_bool() {
            return false;
        }
        view.panel.pointer(id, msg.message);
        let left = msg.wParam.0 & 1 != 0;
        if id != SHEET {
            // The ground of the panel moves it.
            let mut now = POINT::default();
            let _ = unsafe { GetCursorPos(&mut now) };
            match (msg.message, view.grip) {
                (WM_LBUTTONDOWN, _) if msg.hwnd == panel => {
                    view.grip = Some((now, view.panel.shift));
                    let _ = unsafe { SetCapture(panel) };
                }
                (WM_MOUSEMOVE, Some((from, was))) if left => {
                    let to = (was.0 + now.x - from.x, was.1 + now.y - from.y);
                    view.panel.carry(to);
                }
                (WM_LBUTTONUP | WM_MOUSEMOVE, Some(_)) => {
                    view.grip = None;
                    let _ = unsafe { ReleaseCapture() };
                    view.panel.carried();
                }
                _ => {}
            }
            view.listen();
            // For the ground there is nothing more to do.
            return msg.hwnd == panel && matches!(msg.message, WM_LBUTTONDOWN | WM_LBUTTONUP);
        }
        let at = view.spot(win, client(msg));
        match msg.message {
            WM_LBUTTONDOWN if !view.asks && view.busy.is_none() => {
                view.begin(win, at);
                unsafe {
                    SetCapture(msg.hwnd);
                    if !cfg!(test) {
                        let _ = SetFocus(Some(msg.hwnd));
                    }
                }
                view.listen();
            }
            WM_MOUSEMOVE if view.draws && left => {
                view.go(win, at, msg.wParam.0 & 4 != 0);
            }
            WM_MOUSEMOVE if view.moves.is_some() && left => view.carry(at),
            // Another window can have taken the pointer before it was let go.
            WM_LBUTTONUP | WM_MOUSEMOVE => {
                view.settle_drawn(win);
                view.point(win, at);
                if msg.message == WM_LBUTTONUP {
                    let _ = unsafe { ReleaseCapture() };
                }
            }
            WM_MOUSELEAVE => return false,
            _ => {}
        }
        // The main loop still follows the pointer.
        msg.message != WM_MOUSEMOVE
    }

    pub(super) fn marks_key(&mut self, win: &Window, key: VIRTUAL_KEY, mods: Modifiers) -> bool {
        let Some(view) = &mut self.marks else {
            return false;
        };
        if view.types() && !(mods.ctrl && !mods.alt) {
            match key {
                VK_ESCAPE => {
                    view.cancel(win);
                }
                VK_RETURN | VK_TAB => view.settle(win),
                VK_BACK => {
                    if let Some(mark) = view.page.0.borrow_mut().marks.last_mut() {
                        Rc::make_mut(mark).text.pop();
                    }
                    view.repaint_end(win);
                }
                // The letters come from Windows, in the language of the keyboard.
                _ => return false,
            }
            return true;
        }
        let digit = match key.0 {
            n @ 0x31..=0x39 => Some(n - 0x31),
            n @ 0x61..=0x69 => Some(n - 0x61),
            _ => None,
        };
        let click = match key {
            VK_ESCAPE if view.cancel(win) => return true,
            VK_ESCAPE if view.asks => STAY,
            VK_ESCAPE => CLOSE,
            VK_TAB => {
                let order = view.order();
                view.panel.tab(win, &order, mods.shift);
                return true;
            }
            VK_RETURN | VK_SPACE => view.panel.focused(),
            _ if view.asks => return true,
            VK_DELETE | VK_BACK => {
                view.alter(win, |marks, at| _ = marks.remove(at));
                return true;
            }
            VK_Z if mods.ctrl && !mods.shift => UNDO,
            VK_Y | VK_Z if mods.ctrl => REDO,
            VK_V if mods.ctrl => {
                self.marks_paste(win);
                return true;
            }
            VK_C if mods.ctrl => COPY,
            VK_S if mods.ctrl => SAVE,
            _ => match digit.filter(|&n| !mods.ctrl && !mods.alt && usize::from(n) < TOOLS.len()) {
                Some(n) => TOOL + n,
                // Alt + F4 is for Windows.
                None => return key != VK_F4,
            },
        };
        self.marks_click(win, click);
        true
    }
}

impl View {
    /// More of the words that somebody types, all in one line.
    fn write(&mut self, win: &Window, text: &str) {
        let mut sheet = self.page.0.borrow_mut();
        if !sheet.types || self.busy.is_some() {
            return;
        }
        let Some(mark) = sheet.marks.last_mut() else {
            return;
        };
        let mark = Rc::make_mut(mark);
        let room = 200usize.saturating_sub(mark.text.chars().count());
        let line = text.trim_end_matches(['\r', '\n']).replace("\r\n", " ");
        let line = line.chars().map(|c| if c.is_control() { ' ' } else { c });
        mark.text.extend(line.take(room));
        drop(sheet);
        self.repaint_end(win);
    }

    /// Only what the pointer draws or moves. Words wait for the keyboard.
    fn settle_drawn(&mut self, win: &Window) {
        if self.draws || self.moves.is_some() {
            self.settle(win);
        }
    }
}

/// Too small to see, or without a word.
fn empty(mark: &Mark) -> bool {
    let (left, top, right, bottom) = mark.area();
    let short = SHORT * mark.unit;
    match mark.kind {
        Kind::Arrow => (right - left).hypot(bottom - top) < short,
        Kind::Frame | Kind::Cover | Kind::Crop => (right - left).min(bottom - top) < short,
        Kind::Words => mark.text.trim().is_empty(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: (u32, u32) = (400, 300);

    fn page(win: &Window, bar: &mut Bar) {
        let (w, h) = WHITE;
        bar.sheet_ready(
            win,
            Opened {
                picture: Picture {
                    png: vec![1].into(),
                    size: WHITE,
                    small: None,
                },
                image: Some(Bitmap {
                    source: WHITE,
                    width: w,
                    height: h,
                    pixels: vec![255; (w * h * 4) as usize],
                }),
                name: "a.png".into(),
                from: None,
            },
        );
    }

    fn mouse(win: &Window, bar: &mut Bar, message: u32, (x, y): (i32, i32), keys: usize) -> bool {
        let sheet = bar.marks.as_ref().unwrap().panel.child(SHEET).unwrap();
        let msg = MSG {
            hwnd: sheet,
            message,
            wParam: WPARAM(keys),
            lParam: LPARAM((y << 16 | x & 0xffff) as isize),
            ..Default::default()
        };
        bar.marks_pointer(win, SHEET, &msg)
    }

    fn drag(win: &Window, bar: &mut Bar, from: (i32, i32), to: (i32, i32), keys: usize) {
        assert!(mouse(win, bar, WM_LBUTTONDOWN, from, 1 | keys));
        mouse(win, bar, WM_MOUSEMOVE, to, 1 | keys);
        assert!(mouse(win, bar, WM_LBUTTONUP, to, keys));
    }

    fn marks(bar: &Bar) -> Marks {
        bar.marks.as_ref().unwrap().page.0.borrow().marks.clone()
    }

    #[test]
    fn marks_are_drawn_taken_back_and_kept() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        page(&win, &mut bar);
        let plain = Modifiers::default();
        let ctrl = Modifiers {
            ctrl: true,
            ..plain
        };
        let key = |bar: &mut Bar, key, mods| assert!(bar.marks_key(&win, key, mods));
        // A click alone is no arrow, and nothing has to be kept.
        drag(&win, &mut bar, (50, 50), (51, 51), 0);
        assert!(marks(&bar).is_empty() && !bar.marks.as_ref().unwrap().fresh);
        drag(&win, &mut bar, (50, 50), (120, 58), 4);
        assert_eq!(marks(&bar)[0].path[1].1.round(), 50.0);
        key(&mut bar, VK_2, plain);
        drag(&win, &mut bar, (300, 200), (900, 100), 0);
        // Never outside of the picture.
        let frame = marks(&bar)[1].clone();
        assert_eq!((frame.kind, frame.path[1]), (Kind::Frame, (400.0, 100.0)));
        key(&mut bar, VK_Z, ctrl);
        assert_eq!(marks(&bar).len(), 1);
        key(&mut bar, VK_Y, ctrl);
        assert_eq!(marks(&bar).len(), 2);
        key(&mut bar, VK_5, plain);
        for x in [20, 80] {
            drag(&win, &mut bar, (x, 250), (x, 250), 0);
        }
        let numbers: Vec<_> = marks(&bar)[2..].iter().map(|m| m.text.clone()).collect();
        assert_eq!(numbers, ["1", "2"]);
        // Letters go into the words until Enter, and Esc takes them back.
        key(&mut bar, VK_6, plain);
        drag(&win, &mut bar, (30, 30), (30, 30), 0);
        assert!(!bar.marks_key(&win, VK_A, plain));
        for unit in "Ту😀т".encode_utf16() {
            bar.event(&win, Event::Typed(unit))?;
        }
        key(&mut bar, VK_BACK, plain);
        let view = bar.marks.as_mut().unwrap();
        view.write(&win, " два\r\nрядки\r\n");
        key(&mut bar, VK_RETURN, plain);
        assert_eq!(marks(&bar)[4].text, "Ту😀 два рядки");
        // Nothing is added to words that are finished.
        let view = bar.marks.as_mut().unwrap();
        view.write(&win, "!");
        assert_eq!(marks(&bar)[4].text, "Ту😀 два рядки");
        drag(&win, &mut bar, (30, 90), (30, 90), 0);
        bar.event(&win, Event::Typed(65))?;
        key(&mut bar, VK_ESCAPE, plain);
        assert_eq!(marks(&bar).len(), 5);
        // The page does not close over marks that nobody has kept.
        let shown = |bar: &Bar, id| bar.marks.as_ref().unwrap().panel.contains(id);
        key(&mut bar, VK_ESCAPE, plain);
        assert!(shown(&bar, LEAVE) && !shown(&bar, COPY));
        key(&mut bar, VK_ESCAPE, plain);
        assert!(!shown(&bar, LEAVE) && shown(&bar, COPY));
        // A file that could not be written changes nothing.
        let saved = |bar: &mut Bar, done| {
            bar.marks.as_mut().unwrap().busy = Some(Way::Save);
            bar.marks_kept(&win, Way::Save, done);
            bar.marks.as_ref().unwrap().fresh
        };
        assert!(saved(&mut bar, false) && !saved(&mut bar, true));
        // The colour and the tool are the same for the next picture.
        bar.event(&win, Event::Button(COLOR + 2))?;
        key(&mut bar, VK_ESCAPE, plain);
        assert!(bar.marks.is_none());
        page(&win, &mut bar);
        let look = bar.marks.as_ref().unwrap().look;
        assert_eq!((look.kind(), look.color()), (Some(Kind::Words), 0x35c46a));
        Ok(())
    }

    #[test]
    fn a_finished_mark_is_moved_changed_and_taken_away() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        page(&win, &mut bar);
        let plain = Modifiers::default();
        let ctrl = Modifiers {
            ctrl: true,
            ..plain
        };
        let key = |bar: &mut Bar, key, mods| assert!(bar.marks_key(&win, key, mods));
        let paths = |bar: &Bar| {
            marks(bar)
                .iter()
                .map(|m| m.path.clone())
                .collect::<Vec<_>>()
        };
        key(&mut bar, VK_2, plain);
        drag(&win, &mut bar, (100, 100), (200, 200), 0);
        key(&mut bar, VK_1, plain);
        drag(&win, &mut bar, (120, 150), (180, 150), 0);
        // The arrow is on top, then the frame, and between them there is nothing.
        key(&mut bar, VK_9, plain);
        drag(&win, &mut bar, (150, 150), (160, 170), 0);
        drag(&win, &mut bar, (100, 150), (110, 150), 0);
        drag(&win, &mut bar, (210, 200), (250, 220), 0);
        drag(&win, &mut bar, (300, 280), (310, 290), 0);
        let (frame, arrow) = (
            [(110.0, 100.0), (250.0, 220.0)],
            [(130.0, 170.0), (190.0, 170.0)],
        );
        assert_eq!(paths(&bar), [frame.to_vec(), arrow.to_vec()]);
        for _ in 0..2 {
            key(&mut bar, VK_Z, ctrl);
        }
        assert_eq!(paths(&bar)[0], [(100.0, 100.0), (200.0, 200.0)]);
        key(&mut bar, VK_Y, ctrl);
        key(&mut bar, VK_Y, ctrl);
        assert_eq!(paths(&bar)[0], frame);
        // A press alone chooses it. The colour, the line and Delete are for it.
        drag(&win, &mut bar, (150, 170), (150, 170), 0);
        bar.event(&win, Event::Button(COLOR + 3))?;
        bar.event(&win, Event::Button(SIZE))?;
        let arrow = marks(&bar)[1].clone();
        assert_eq!(
            (arrow.color, arrow.size > 5.0 * arrow.unit),
            (0x4a90f7, true)
        );
        assert_eq!(marks(&bar)[0].color, 0xf0504f);
        key(&mut bar, VK_DELETE, plain);
        assert_eq!(marks(&bar).len(), 1);
        key(&mut bar, VK_DELETE, plain);
        assert_eq!(marks(&bar).len(), 1, "nothing is chosen any more");
        key(&mut bar, VK_Z, ctrl);
        assert_eq!(marks(&bar).len(), 2);
        // Esc while the button is down puts it back.
        assert!(mouse(&win, &mut bar, WM_LBUTTONDOWN, (150, 170), 1));
        mouse(&win, &mut bar, WM_MOUSEMOVE, (50, 50), 1);
        key(&mut bar, VK_ESCAPE, plain);
        assert_eq!(marks(&bar)[1].path, arrow.path);
        // A press on words opens them again.
        key(&mut bar, VK_6, plain);
        drag(&win, &mut bar, (30, 30), (30, 30), 0);
        bar.marks.as_mut().unwrap().write(&win, "one");
        key(&mut bar, VK_RETURN, plain);
        drag(&win, &mut bar, (40, 30), (40, 30), 0);
        bar.marks.as_mut().unwrap().write(&win, " two");
        key(&mut bar, VK_RETURN, plain);
        assert_eq!((marks(&bar).len(), &*marks(&bar)[2].text), (3, "one two"));
        key(&mut bar, VK_Z, ctrl);
        assert_eq!(marks(&bar)[2].text, "one");
        Ok(())
    }

    #[test]
    fn a_number_is_never_there_twice_and_an_empty_page_asks_nothing() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        page(&win, &mut bar);
        let plain = Modifiers::default();
        let place = |n: i32| (n * 100, 100);
        let numbers = |bar: &Bar| {
            let all: Vec<_> = marks(bar).iter().map(|m| m.text.clone()).collect();
            all.join(" ")
        };
        bar.marks_key(&win, VK_5, plain);
        for n in 1..=3 {
            drag(&win, &mut bar, place(n), place(n), 0);
        }
        let take = |bar: &mut Bar, n| {
            bar.marks_key(&win, VK_9, plain);
            drag(&win, bar, place(n), place(n), 0);
            bar.marks_key(&win, VK_DELETE, plain);
        };
        take(&mut bar, 2);
        bar.marks_key(&win, VK_5, plain);
        drag(&win, &mut bar, (200, 200), (200, 200), 0);
        assert_eq!(numbers(&bar), "1 3 4");
        drag(&win, &mut bar, place(2), place(2), 0);
        assert_eq!(numbers(&bar), "1 3 4 5");
        assert!(bar.marks.as_ref().unwrap().fresh);
        for n in 1..=3 {
            take(&mut bar, n);
        }
        bar.marks_key(&win, VK_9, plain);
        drag(&win, &mut bar, (200, 200), (200, 200), 0);
        bar.marks_key(&win, VK_DELETE, plain);
        assert!(numbers(&bar).is_empty() && !bar.marks.as_ref().unwrap().fresh);
        Ok(())
    }

    #[test]
    fn a_cut_picture_is_as_large_as_what_is_left() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        page(&win, &mut bar);
        let key = |bar: &mut Bar, key| assert!(bar.marks_key(&win, key, Modifiers::default()));
        let size = |bar: &Bar| {
            let done = bar.marks.as_ref().unwrap().page.0.borrow().finished();
            done.map(|done| (done.width, done.height, done.pixels.len() / 4))
        };
        key(&mut bar, VK_8);
        drag(&win, &mut bar, (100, 50), (300, 150), 0);
        assert_eq!(size(&bar), Some((200, 100, 20_000)));
        // Its right side, all of it, and a click that changes nothing.
        drag(&win, &mut bar, (300, 100), (250, 90), 0);
        assert_eq!(size(&bar), Some((150, 100, 15_000)));
        drag(&win, &mut bar, (200, 100), (0, 0), 0);
        assert_eq!(marks(&bar)[0].path, [(0.0, 0.0), (150.0, 100.0)]);
        drag(&win, &mut bar, (300, 250), (300, 250), 0);
        assert_eq!(marks(&bar).len(), 1);
        // A new one takes the place of the old one.
        drag(&win, &mut bar, (200, 200), (400, 300), 0);
        assert_eq!(
            (marks(&bar).len(), size(&bar)),
            (1, Some((200, 100, 20_000)))
        );
        key(&mut bar, VK_DELETE);
        assert!(marks(&bar).is_empty());
        assert_eq!(size(&bar), Some((400, 300, 120_000)));
        Ok(())
    }

    #[test]
    fn the_finished_picture_has_its_own_size_and_the_marks() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        page(&win, &mut bar);
        bar.marks_click(&win, TOOL + 1);
        drag(&win, &mut bar, (100, 100), (200, 200), 0);
        let done = bar.marks.as_ref().unwrap().page.0.borrow().finished();
        let done = done.unwrap();
        assert_eq!((done.width, done.height), WHITE);
        let at = |x: usize, y: usize| &done.pixels[(y * 400 + x) * 4..][..4];
        assert_eq!(at(150, 150), [255; 4]);
        assert_eq!(at(150, 100), [0x4f, 0x50, 0xf0, 255]);
        let file = image::png_of(&done).unwrap();
        let again = crate::clipboard::list::picture(file).unwrap();
        assert_eq!(again.size, WHITE);
        // The page goes once the clipboard has it.
        bar.marks.as_mut().unwrap().busy = Some(Way::Copy);
        bar.marked(&win, Way::Copy, Some(again));
        assert!(bar.marks.is_none());
        Ok(())
    }

    #[test]
    fn a_large_picture_gets_smaller_and_a_small_one_stays() {
        assert_eq!(fit((2560, 1440), (2400, 1200)), (2133, 1200));
        assert_eq!(fit((300, 200), (2400, 1200)), (300, 200));
        assert_eq!(fit((9000, 2), (900, 500)), (900, 1));
        let to = straight((10.0, 10.0), (50.0, 14.0), Kind::Arrow);
        assert_eq!((to.0.round(), to.1.round()), (50.0, 10.0));
        assert_eq!(
            straight((10.0, 10.0), (50.0, 0.0), Kind::Cover),
            (50.0, -30.0)
        );
    }
}
