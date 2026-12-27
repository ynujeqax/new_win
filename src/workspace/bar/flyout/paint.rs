use super::*;
use crate::{
    surface::glass::{self, Fine, Material},
    theme::{LAVENDER, Theme, accented, accented_part, corner, rgb, rgba, shade, size},
    workspace::chrome,
};
use std::sync::LazyLock;

const KEY: u32 = 0x1d1d1e;

/// A part of the design in the accent that the user chose.
fn lit(usual: u32) -> COLORREF {
    rgba(accented_part(usual))
}

/// What lies below the colours of a panel.
#[derive(Clone, Copy, PartialEq)]
enum Below {
    Nothing,
    /// The glass of Windows, which can be as light as a white window.
    System,
}

/// The same for all steps above the glass of new_win, which is never too light
/// for the words.
static TINT: LazyLock<Vec<Fine>> = LazyLock::new(|| {
    let tone = |n| glass::grey([39.0, 217.0], [24.0, 220.0], n as f32 / 1024.0);
    (0..=1024).map(tone).collect()
});

/// The steps of the gradient from a point of the panel to the right.
fn slope((x, y): (i32, i32), (w, h): (i32, i32)) -> impl Iterator<Item = usize> {
    let step = (430_i64 << 16) / i64::from(w.max(1));
    let down = 594 * y.clamp(0, h) / h.max(1);
    (i64::from(x.max(0))..).map(move |x| (((step * x) >> 16) as i32 + down).min(1024) as usize)
}

/// The blur 60 of the design under its lightest colour.
const GLASS: Material = Material {
    blur: 30,
    shade: 191,
    stop: [39, 39, 39],
    alpha: 217,
    text: [174, 174, 174],
};

fn gradient(n: u32, below: Below) -> u32 {
    let mix = |a: u32, b: u32| (a * (1024 - n) + b * n + 512) / 1024;
    let a = match below {
        Below::Nothing => 255,
        _ => mix(217, 220),
    };
    // Place the 15% contrast layer behind the translucent material.
    let shield = match below {
        Below::System => ((255 - a) * 38 + 127) / 255,
        _ => 0,
    };
    let grey = (mix(39, 24) * a + 13 * shield + 127) / 255;
    ((a + shield) << 24) | (grey * 0x010101)
}

fn tint(row: &mut [u32], offset: (i32, i32), size: (i32, i32), below: Below, contrast: bool) {
    for (c, n) in row.iter_mut().zip(slope(offset, size)) {
        if !contrast && *c & 0xffffff == KEY {
            *c = gradient(n as u32, below)
        } else {
            *c |= 0xff000000;
        }
    }
}

/// The solid ground of a panel of this size. `r` begins at the point `at` of it.
pub(in crate::workspace::bar) fn sheet(
    dc: HDC,
    r: RECT,
    at: (i32, i32),
    size: (i32, i32),
    t: &Theme,
) {
    let area = (r.right - r.left, r.bottom - r.top);
    let made = surface::Surface::new(area.0, area.1).filter(|_| !t.contrast);
    unsafe {
        let Some(mut made) = made else {
            SetDCBrushColor(dc, t.bg);
            FillRect(dc, &r, HBRUSH(GetStockObject(DC_BRUSH).0));
            return;
        };
        made.rows(area, |row, y| {
            row.fill(KEY);
            tint(row, (at.0, at.1 + y), size, Below::Nothing, false);
        });
        let from = Some(made.destination());
        let _ = BitBlt(dc, r.left, r.top, area.0, area.1, from, 0, 0, SRCCOPY);
    }
}

fn block(dc: HDC, r: RECT, d: i32, color: COLORREF) {
    crate::ink::rounded(dc, r, d, color);
}
fn inset(r: RECT, d: i32) -> RECT {
    RECT {
        left: r.left + d,
        top: r.top + d,
        right: r.right - d,
        bottom: r.bottom - d,
    }
}

/// What is drawn at once.
#[derive(Clone, Copy)]
pub(super) enum Scope<'a> {
    /// The panel with all of its buttons.
    Page(HWND),
    /// A button that asks for it.
    Button(&'a DRAWITEMSTRUCT),
}

#[derive(Default)]
struct State {
    /// The button, for what moves in it.
    hwnd: HWND,
    hot: bool,
    down: bool,
    focus: bool,
}

impl State {
    /// What the pointer adds to the colours of an item.
    fn veil(&self) -> Option<COLORREF> {
        match (self.down, self.hot) {
            (true, _) => Some(rgba(0xffffff0b)),
            (_, true) => Some(rgba(0xffffff12)),
            _ => None,
        }
    }
}

fn label(dc: HDC, r: RECT, text: &str, font: HFONT, color: COLORREF, align: DRAW_TEXT_FORMAT) {
    let align = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align;
    crate::ink::text(dc, r, text, font, color, align);
}

/// An icon in the middle of its place.
fn sign(dc: HDC, r: RECT, mark: &str, t: &Theme, side: i32, color: COLORREF) {
    crate::ink::mark(dc, r, mark, (t.symbol, side), color, DT_CENTER);
}

fn desktop(dc: HDC, r: RECT, node: &Item, t: &Theme, dpi: u32, state: State) {
    let p = |n| pixels(n, dpi);
    let Style::Desktop {
        current,
        target,
        add,
        cross,
    } = node.style
    else {
        return;
    };
    let picture = RECT {
        top: r.top + p(1),
        bottom: r.top + p(120),
        ..r
    };
    let (round, fill, edge) = match add {
        true => (p(16), rgba(0xffffff09), rgba(0xffffff20)),
        false => (p(12), rgb(0x131313), rgba(0xffffff29)),
    };
    block(dc, picture, round, if t.contrast { t.bg } else { fill });
    if let Some(art) = &node.art
        && !t.contrast
    {
        crate::ink::picture(dc, picture, round, &art.0, true);
    }
    if add {
        if let Some(veil) = state.veil().filter(|_| !t.contrast) {
            block(dc, picture, round, veil);
        }
        sign(dc, picture, "\u{e710}", t, p(24), t.muted);
    }
    let (width, line) = if current || target {
        (2, t.accent)
    } else if state.hot || state.down {
        (1, t.edge(shade::HOVER_EDGE))
    } else {
        (1, if t.contrast { t.text } else { edge })
    };
    crate::ink::ring(dc, picture, round, p(width), line);
    if state.focus {
        crate::ink::ring(dc, inset(picture, p(2)), round - p(4), p(2), t.text);
    }
    let mut name = RECT {
        top: r.top + p(127),
        bottom: r.top + p(147),
        ..r
    };
    let (font, ink) = match current {
        true => (t.strong, t.accent),
        false => (t.body, t.muted),
    };
    if let Some(over) = cross.filter(|_| state.hot || state.focus) {
        let place = RECT {
            left: r.right - p(22),
            top: r.top + p(126),
            right: r.right,
            bottom: r.top + p(148),
        };
        close(dc, place, over, t.muted, t, dpi);
        // A short name stays where it is, a long one makes room.
        let width = crate::ink::measure(font, &node.label).map_or(0, |(w, _)| w);
        if width > r.right - r.left - p(56) {
            name.right -= p(28);
        }
    }
    label(dc, name, &node.label, font, ink, DT_CENTER);
}

/// The cross on a card, whether the pointer is on it, and its colour if not.
fn close(dc: HDC, place: RECT, over: bool, quiet: COLORREF, t: &Theme, dpi: u32) {
    let p = |n| pixels(n, dpi);
    let ink = match (over, t.contrast) {
        (true, true) => t.selected_text,
        (true, _) => t.text,
        _ => quiet,
    };
    if over && t.contrast {
        block(dc, place, p(8), t.selected);
        // The card itself may have the same colour.
        crate::ink::ring(dc, place, p(8), p(1), ink);
    } else if over {
        block(dc, place, p(8), rgba(0xffffff1f));
    }
    sign(dc, place, "\u{e711}", t, p(14), ink);
}

fn tile(dc: HDC, r: RECT, node: &Item, t: &Theme, dpi: u32, state: State) {
    let p = |n| pixels(n, dpi);
    let Style::Tile {
        mark,
        on,
        dead,
        part,
    } = node.style
    else {
        return;
    };
    // Every part draws the whole shape. Its own window cuts the rest off.
    let shape = match part {
        Part::Whole | Part::Menu => r,
        Part::Main => RECT {
            right: r.right + p(36),
            ..r
        },
        Part::More => RECT {
            left: r.left - p(129),
            ..r
        },
    };
    let chosen = t.contrast && (on || state.hot || state.down);
    let ink = match (chosen, dead) {
        (true, _) => t.selected_text,
        (_, true) => t.disabled(t.faint),
        _ => t.text,
    };
    let tone = |usual| if t.contrast { ink } else { rgb(usual) };
    let (fill, line) = match (t.contrast, on) {
        (true, _) => (if chosen { t.selected } else { t.bg }, t.text),
        (false, true) => (lit(0xaca0f039), lit(0xd3caff28)),
        (false, false) => (rgba(0xffffff09), rgba(0xffffff11)),
    };
    crate::ink::framed(dc, shape, p(20), fill, line);
    if let Some(veil) = state.veil().filter(|_| !t.contrast) {
        block(dc, shape, p(20), veil);
    }
    if state.focus {
        crate::ink::ring(dc, inset(r, p(2)), p(16), p(2), tone(accented(LAVENDER)));
    }
    let place = |left, right, top, height| RECT {
        left: r.left + p(left),
        right,
        top: r.top + p(top),
        bottom: r.top + p(top + height),
    };
    let arrow = RECT {
        left: r.right - p(36),
        ..place(0, r.right, 0, 54)
    };
    if matches!(part, Part::More | Part::Menu) {
        sign(dc, arrow, "\u{e76c}", t, p(15), tone(0xc0c0c0));
    }
    if part == Part::More {
        let line = place(0, r.left + p(1).max(1), 9, 37);
        return block(dc, line, 0, t.edge(0xffffff19));
    }
    let icon = place(10, r.left + p(30), 16, 20);
    let bright = match dead {
        true => ink,
        false => tone(if on { accented(0xd1c8ff) } else { 0xdfdfdf }),
    };
    sign(dc, icon, mark, t, p(17), bright);
    let right = match part {
        Part::Menu => arrow.left,
        _ => r.right - p(6),
    };
    label(
        dc,
        place(38, right, 10, 18),
        &node.label,
        t.small,
        ink,
        DT_LEFT,
    );
    let quiet = tone(if on { accented(0xd4cdef) } else { 0xaeaeae });
    label(
        dc,
        place(38, right, 27, 18),
        &node.detail,
        t.hint,
        quiet,
        DT_LEFT,
    );
}

/// The parts that are not a line of text with something around it.
fn figure(dc: HDC, r: RECT, node: &Item, t: &Theme, dpi: u32, state: &State) {
    let p = |n| pixels(n, dpi);
    let active = state.hot || state.down;
    let tone = |usual| if t.contrast { t.text } else { rgba(usual) };
    match node.style {
        Style::Insert => block(dc, r, p(3), t.accent),
        Style::Thumb => block(dc, r, p(3), t.edge(shade::THUMB)),
        Style::Rule => block(dc, r, 0, t.edge(0xffffff15)),
        Style::Icon => {
            let shape = inset(r, p(1));
            if active && t.contrast {
                block(dc, shape, p(18), t.selected);
            } else if active {
                let fill = if state.down { 0xffffff0b } else { 0xffffff13 };
                crate::ink::framed(dc, shape, p(18), rgba(fill), rgba(0xffffff13));
            }
            if state.focus {
                crate::ink::ring(dc, inset(shape, p(2)), p(14), p(2), t.accent);
            }
            let icon = inset(r, p(9));
            match &node.art {
                Some(art) => art.0.centred(dc, icon),
                None => label(dc, icon, &node.label, t.bold, t.text, DT_CENTER),
            }
        }
        Style::Card => {
            crate::ink::framed(
                dc,
                r,
                p(20),
                t.fill(accented_part(0xb7aaff1d)),
                t.edge(accented_part(0xd7c5ff18)),
            );
        }
        Style::Plate => {
            crate::ink::framed(dc, r, p(14), t.fill(0xffffff0b), t.edge(0xffffff15));
        }
        Style::Track => {
            let edge = t.edge(shade::STATUS_LINE);
            crate::ink::framed(dc, r, p(corner::BUTTON), t.fill(shade::VIEW), edge);
        }
        Style::Cell { .. } | Style::Paint { .. } | Style::Stroke(_) => {
            let (on, dead) = match node.style {
                Style::Cell { on, dead, .. } => (on, dead),
                Style::Paint { on, .. } => (on, false),
                _ => (false, false),
            };
            let round = p(corner::CELL);
            // Under the pointer it must not look like the chosen one.
            let chosen = t.contrast && (on || state.down && !dead);
            if chosen {
                block(dc, r, round, t.selected);
            } else if on {
                crate::ink::framed(dc, r, round, rgba(shade::CELL), rgba(shade::CELL_EDGE));
            } else if t.contrast && state.hot && !dead {
                crate::ink::ring(dc, r, round, p(1), t.text);
            }
            if let Some(veil) = state.veil().filter(|_| !t.contrast && !on && !dead) {
                block(dc, r, round, veil);
            }
            let ink = match (chosen, on, dead) {
                (true, ..) => t.selected_text,
                (_, true, _) => t.text,
                (_, _, true) => t.disabled(rgb(0x898989)),
                _ => t.muted,
            };
            if state.focus {
                // The highlight has to be seen on both sides of its ring.
                let (gap, ring) = if chosen { (p(2), ink) } else { (0, t.accent) };
                crate::ink::ring(dc, inset(r, gap), round - 2 * gap, p(2), ring);
            }
            let middle = |w: i32, h: i32| {
                let (left, top) = ((r.left + r.right - w) / 2, (r.top + r.bottom - h) / 2);
                RECT {
                    left,
                    top,
                    right: left + w,
                    bottom: top + h,
                }
            };
            if let Style::Paint { color, .. } = node.style {
                // Black has an edge too.
                let edge = if t.contrast { ink } else { rgba(0xffffff3d) };
                return crate::ink::framed(dc, middle(p(18), p(18)), p(18), rgb(color), edge);
            }
            if let Style::Stroke(thick) = node.style {
                return block(dc, middle(p(18), p(thick)), p(thick), ink);
            }
            if node
                .label
                .starts_with(|c| ('\u{e000}'..='\u{f8ff}').contains(&c))
            {
                return sign(dc, r, &node.label, t, p(16), ink);
            }
            let font = if on { t.caption } else { t.note };
            label(dc, r, &node.label, font, ink, DT_CENTER);
        }
        Style::Sheet => {
            if let Some(sheet) = &node.sheet {
                sheet.draw(dc, r);
            }
            if state.focus {
                crate::ink::ring(dc, inset(r, p(1)), 0, p(2), t.accent);
            }
        }
        Style::Land => {
            crate::ink::framed(dc, r, p(14), t.fill(0xffffff09), t.accent);
            let line = |top, height| RECT {
                left: r.left + p(8),
                right: r.right - p(8),
                top: r.top + p(top),
                bottom: r.top + p(top + height),
            };
            sign(dc, line(27, 28), "\u{e8e5}", t, p(16), t.accent);
            label(dc, line(65, 20), &node.label, t.body, t.text, DT_CENTER);
        }
        Style::Push => {
            // The place that answers to the pointer is a little higher.
            let shape = RECT {
                top: r.top + p(1),
                bottom: r.bottom - p(1),
                ..r
            };
            let chosen = t.contrast && active;
            let fill = if chosen {
                t.selected
            } else {
                t.fill(0xffffff18)
            };
            crate::ink::framed(dc, shape, p(16), fill, t.edge(0xffffff17));
            if let Some(veil) = state.veil().filter(|_| !t.contrast) {
                block(dc, shape, p(16), veil);
            }
            if state.focus {
                crate::ink::ring(dc, inset(shape, p(2)), p(12), p(2), t.accent);
            }
            let ink = if chosen { t.selected_text } else { t.text };
            label(dc, inset(r, p(4)), &node.label, t.small, ink, DT_CENTER);
        }
        Style::Field => {
            block(dc, r, p(12), t.field);
            crate::ink::ring(dc, r, p(12), p(2), t.accent);
        }
        Style::Window {
            mark,
            current,
            cross,
        } => {
            let (round, chosen) = (p(18), current && t.contrast);
            if chosen {
                block(dc, r, round, t.selected);
            } else if current {
                crate::ink::framed(dc, r, round, lit(0xbaabff2e), t.accent);
            } else if let Some(veil) = state.veil() {
                block(dc, r, round, veil);
            }
            let ink = if chosen { t.selected_text } else { t.text };
            let icon = |side: i32, left: i32, top: i32| RECT {
                left,
                top,
                right: left + side,
                bottom: top + side,
            };
            let draw = |place: RECT| match &node.art {
                Some(art) => art.0.centred(dc, place),
                None => {
                    let side = place.right - place.left;
                    if mark == super::super::paint::Mark::App {
                        return sign(dc, place, "\u{ecaa}", t, side, ink);
                    }
                    super::super::paint::brand(dc, mark, t, ink, (place.left, place.top), side);
                }
            };
            draw(icon(p(16), r.left + p(12), r.top + p(9)));
            // Below the live picture, for a window that has none.
            let side = p(32);
            let middle = (r.top + p(34) + r.bottom - p(8) - side) / 2;
            draw(icon(side, (r.left + r.right - side) / 2, middle));
            let head = RECT {
                left: r.left + p(35),
                right: r.right - p(12),
                bottom: r.top + p(34),
                ..r
            };
            if state.hot {
                let place = RECT {
                    left: r.right - p(28),
                    top: r.top + p(6),
                    right: r.right - p(6),
                    bottom: r.top + p(28),
                };
                let quiet = if chosen { ink } else { t.muted };
                close(dc, place, cross, quiet, t, dpi);
            } else {
                let faint = if t.contrast { ink } else { t.faint };
                label(dc, head, &node.value, t.small, faint, DT_RIGHT);
            }
            let free = node.value.is_empty() && !state.hot;
            let end = if free { 0 } else { p(18) };
            let head = RECT {
                right: head.right - end,
                ..head
            };
            label(dc, head, &node.label, t.small, ink, DT_LEFT);
        }
        Style::Cover => {
            if let Some(art) = &node.art {
                crate::ink::picture(dc, r, p(12), &art.0, true);
            }
            crate::ink::ring(dc, r, p(12), p(1), t.edge(0xffffff29));
        }
        Style::Shot => {
            if let Some(art) = &node.art {
                crate::ink::picture(dc, r, p(20), &art.0, true);
            }
            if let Some(veil) = state.veil() {
                block(dc, r, p(20), veil);
            }
            crate::ink::ring(dc, r, p(20), p(1), t.edge(0xffffff29));
            if state.focus {
                crate::ink::ring(dc, inset(r, p(2)), p(16), p(2), t.accent);
            }
        }
        Style::Search(typing) => {
            chrome::field(dc, r, &node.label, (false, typing), t, dpi);
            let words = RECT {
                left: r.left + p(38),
                right: r.right - p(10),
                ..r
            };
            label(dc, words, &node.detail, t.note, t.text, DT_LEFT);
        }
        Style::Digits(quiet) => {
            let ink = if quiet { t.muted } else { t.text };
            super::super::paint::digits(dc, r, &node.label, t.number, ink, DT_LEFT);
        }
        Style::Left(left) => {
            use super::super::timers::Left;
            let (share, color) = match left {
                Left::Runs(share) => (share, t.accent),
                Left::Paused(share) => (share, t.edge(0xffffff73)),
                Left::Over => (10_000, t.edge(0xffca89ff)),
            };
            let round = r.bottom - r.top;
            block(dc, r, round, t.fill(0xffffff1f));
            if t.contrast {
                crate::ink::ring(dc, r, round, 1, t.text);
            }
            let wide = ((r.right - r.left) * i32::from(share) + 5_000) / 10_000;
            if wide > 0 {
                let right = r.left + wide.max(round);
                block(dc, RECT { right, ..r }, round, color);
            }
        }
        Style::Keys => t.caps(dc, r, &node.label, dpi),
        Style::Progress(now) => {
            let line = (r.left, r.top, r.right - r.left, r.bottom - r.top);
            super::super::paint::progress(dc, line, now, t, t.text, 0xffffff1e);
        }
        Style::Meter(value) => {
            const BARS: i32 = 28;
            let count = (BARS * i32::from(value) + 50) / 100;
            for i in 0..BARS {
                let left = r.left + p(i * 8);
                let bar = RECT {
                    left,
                    right: left + p(5),
                    ..r
                };
                if i < count {
                    block(dc, bar, p(4), tone(0x6be1bdff));
                } else if t.contrast {
                    crate::ink::ring(dc, bar, p(4), 1, t.text);
                } else {
                    block(dc, bar, p(4), rgba(0xffffff17));
                }
            }
        }
        Style::Bar(value) => {
            let round = r.bottom - r.top;
            block(dc, r, round, t.fill(0xffffff1f));
            let right = r.left + ((r.right - r.left) * i32::from(value) + 50) / 100;
            if t.contrast {
                crate::ink::ring(dc, r, round, 1, t.text);
            }
            if value > 0 {
                let right = right.max(r.left + round);
                block(dc, RECT { right, ..r }, round, t.accent);
            }
        }
        Style::Curve(color) => {
            let floor = RECT {
                top: r.bottom - p(1),
                ..r
            };
            block(dc, floor, 0, t.edge(0xffffff15));
            let ink = if t.contrast { t.text } else { rgb(color) };
            crate::ink::plot(dc, r, (0, r.right - r.left), &node.runs, ink, 1.5);
        }
        Style::Slider(value) => {
            let cy = (r.top + r.bottom) / 2;
            let left = r.left + p(7);
            let right = r.right - p(7);
            let x = left + ((right - left) * i32::from(value) + 50) / 100;
            let ink = match (t.contrast, active) {
                (true, true) => t.selected_text,
                _ => t.text,
            };
            if active && t.contrast {
                block(dc, r, p(14), t.selected);
            }
            if state.focus {
                crate::ink::ring(dc, r, p(14), p(2), t.accent);
            }
            let tone = |usual| if t.contrast { ink } else { rgba(usual) };
            let accent = if t.contrast { ink } else { t.accent };
            let line = RECT {
                left,
                right,
                top: cy - p(2),
                bottom: cy + p(2),
            };
            block(dc, line, p(4), tone(0xffffff2d));
            if x > left {
                block(dc, RECT { right: x, ..line }, p(4), accent)
            }
            let disc = RECT {
                left: x - p(7),
                right: x + p(7),
                top: cy - p(7),
                bottom: cy + p(7),
            };
            let knob = if value == 0 { tone(0xaeaeaeff) } else { accent };
            block(dc, disc, p(14), tone(0x272727ff));
            let edge = 2 - i32::from(state.hot && !state.down);
            block(dc, inset(disc, p(edge)), p(14 - 2 * edge), knob);
        }
        _ => {}
    }
}

fn item(dc: HDC, mut r: RECT, node: &Item, t: &Theme, dpi: u32, state: State) {
    let p = |n| pixels(n, dpi);
    match node.style {
        Style::Desktop { .. } => return desktop(dc, r, node, t, dpi, state),
        Style::Tile { .. } => return tile(dc, r, node, t, dpi, state),
        _ => {}
    }
    let current = matches!(
        node.style,
        Style::Row { current: true, .. }
            | Style::Layout { current: true, .. }
            | Style::Copied(_, true, _)
    );
    let selected = t.contrast && (current || state.hot || state.down);
    let base = if selected { t.selected } else { t.bg };
    let ink = if selected { t.selected_text } else { t.text };
    let tone = |usual| if t.contrast { ink } else { usual };
    let (soft, muted, faint) = (tone(t.soft), tone(t.muted), tone(t.faint));
    let accent = tone(t.accent);
    let line = |left, right, top, height| RECT {
        left: r.left + p(left),
        right: r.right - p(right),
        top: r.top + p(top),
        bottom: r.top + p(top + height),
    };
    let (font, color, align) = match node.style {
        Style::Rule
        | Style::Insert
        | Style::Thumb
        | Style::Icon
        | Style::Cover
        | Style::Card
        | Style::Plate
        | Style::Track
        | Style::Cell { .. }
        | Style::Land
        | Style::Push
        | Style::Field
        | Style::Shot
        | Style::Sheet
        | Style::Paint { .. }
        | Style::Stroke(_)
        | Style::Window { .. }
        | Style::Search(_)
        | Style::Digits(_)
        | Style::Left(_)
        | Style::Keys
        | Style::Progress(_)
        | Style::Meter(_)
        | Style::Bar(_)
        | Style::Curve(_)
        | Style::Slider(_) => return figure(dc, r, node, t, dpi, &state),
        _ => {
            ground(dc, r, node, t, dpi, &state, current);
            match node.style {
                Style::Heading => (t.heading, ink, DT_LEFT),
                Style::Title(open) => {
                    let wide = crate::ink::measure(t.heading, &node.label).map_or(0, |(w, _)| w);
                    r.left += p(8);
                    let arrow = RECT {
                        left: r.left + wide + p(7),
                        right: r.left + wide + p(21),
                        ..r
                    };
                    let mark = if open { "\u{e70e}" } else { "\u{e70d}" };
                    sign(dc, arrow, mark, t, p(13), muted);
                    (t.heading, ink, DT_LEFT)
                }
                Style::Weekday => (t.tiny, faint, DT_CENTER),
                Style::Glyph(side) | Style::Tool(side) => {
                    let color = match node.style {
                        // A volume that is off.
                        _ if node.label == "\u{e74f}" => faint,
                        Style::Tool(_) => muted,
                        _ => soft,
                    };
                    return sign(dc, r, &node.label, t, p(side), color);
                }
                Style::Sign => return sign(dc, r, &node.label, t, p(19), accent),
                Style::Text => (t.strong, ink, DT_LEFT),
                Style::Name => (t.value, ink, DT_LEFT),
                Style::Notice => (t.body, soft, DT_LEFT),
                Style::Muted => (t.note, muted, DT_LEFT),
                Style::Fact => (t.note, faint, DT_LEFT),
                Style::Label => (t.small, ink, DT_LEFT),
                Style::Value => (t.small, ink, DT_RIGHT),
                Style::Hint(true) => (t.small, muted, DT_RIGHT),
                Style::Hint(false) => (t.small, muted, DT_LEFT),
                Style::Route => (t.body, muted, DT_LEFT),
                Style::Share => (t.small, tone(rgb(0x6be1bd)), DT_RIGHT),
                Style::Link => {
                    r.right -= p(6);
                    (t.small, accent, DT_RIGHT)
                }
                Style::Program(mark, size) => {
                    // The panel of a program has a large title, a card a small one.
                    let (side, gap, font) = match size {
                        12 => (p(18), p(8), t.small),
                        14 => (p(24), p(10), t.bold),
                        _ => (p(24), p(10), t.heading),
                    };
                    let icon = RECT {
                        right: r.left + side,
                        bottom: r.top + side,
                        ..r
                    };
                    match &node.art {
                        Some(art) => art.0.centred(dc, icon),
                        None => super::super::paint::brand(dc, mark, t, ink, (r.left, r.top), side),
                    }
                    if node.art.is_some() || !matches!(mark, super::super::paint::Mark::App) {
                        r.left += side + gap;
                    }
                    (font, ink, DT_LEFT)
                }
                Style::Folder => {
                    let icon = RECT {
                        left: r.left + p(10),
                        right: r.left + p(28),
                        ..r
                    };
                    if t.contrast {
                        sign(dc, icon, "\u{e8b7}", t, p(16), ink);
                    } else {
                        let top = (r.top + r.bottom - p(18)) / 2;
                        let icon = RECT {
                            top,
                            bottom: top + p(18),
                            ..icon
                        };
                        crate::ink::folder(dc, icon, true);
                    }
                    let pin = RECT {
                        left: r.right - p(28),
                        right: r.right - p(14),
                        ..r
                    };
                    sign(dc, pin, "\u{e718}", t, p(14), faint);
                    r.left += p(36);
                    r.right -= p(38);
                    (t.body, soft, DT_LEFT)
                }
                Style::Layout {
                    code,
                    current,
                    dead,
                } => {
                    let badge = RECT {
                        right: r.left + p(50),
                        ..line(10, 0, 11, 27)
                    };
                    let fill = if t.contrast { base } else { rgba(0x00000033) };
                    let edge = tone(rgba(0xffffff20));
                    crate::ink::framed(dc, badge, p(12), fill, edge);
                    let code: String = code.iter().collect();
                    let quiet = if selected { ink } else { t.disabled(t.faint) };
                    let color = match (dead, current) {
                        (true, _) => quiet,
                        (_, true) => accent,
                        _ => muted,
                    };
                    label(dc, badge, code.trim(), t.badge, color, DT_CENTER);
                    if current {
                        let mark = RECT {
                            left: r.right - p(30),
                            ..line(0, 14, 0, 50)
                        };
                        sign(dc, mark, "\u{e73e}", t, p(16), accent);
                    }
                    let detail = line(62, 40, 24, 18);
                    let below = if dead { quiet } else { muted };
                    label(dc, detail, &node.detail, t.hint, below, DT_LEFT);
                    r = line(62, 40, 7, 18);
                    (t.small, if dead { quiet } else { ink }, DT_LEFT)
                }
                Style::Row { current, mark } => {
                    let icon = RECT {
                        right: r.left + p(34),
                        ..line(10, 0, 0, 48)
                    };
                    let color = if current { accent } else { soft };
                    sign(dc, icon, mark, t, p(18), color);
                    if current {
                        let place = RECT {
                            left: r.right - p(34),
                            ..line(0, 10, 0, 48)
                        };
                        sign(dc, place, "\u{e73e}", t, p(16), accent);
                    }
                    if node.detail.is_empty() {
                        r = line(42, 38, 0, 48);
                    } else {
                        let quiet = if current {
                            tone(rgb(accented(0xccc7e7)))
                        } else {
                            faint
                        };
                        let detail = line(42, 38, 24, 18);
                        label(dc, detail, &node.detail, t.hint, quiet, DT_LEFT);
                        r = line(42, 38, 6, 20);
                    }
                    (t.strong, ink, DT_LEFT)
                }
                Style::Prose(offset) => {
                    let (font, line) = (t.body, p(20));
                    return crate::ink::paragraph(dc, r, &node.label, font, ink, line, p(offset));
                }
                Style::Copied(mark, _, over) => {
                    let place = RECT {
                        left: r.left + p(8),
                        top: r.top + p(8),
                        right: r.left + p(44),
                        bottom: r.top + p(44),
                    };
                    match &node.art {
                        Some(art) => {
                            crate::ink::picture(dc, place, p(12), &art.0, true);
                            crate::ink::ring(dc, place, p(12), p(1), t.edge(0xffffff29));
                        }
                        None => sign(dc, place, mark, t, p(18), soft),
                    }
                    // The words leave room for the eye, so they stay the same
                    // under the pointer.
                    let end = if node.value.is_empty() { 42 } else { 70 };
                    if state.hot || state.focus {
                        let right = r.right - p(end - 34);
                        let top = (r.top + r.bottom - p(28)) / 2;
                        let place = RECT {
                            left: right - p(28),
                            top,
                            right,
                            bottom: top + p(28),
                        };
                        let ink = match (over, t.contrast) {
                            (true, true) => t.selected_text,
                            (true, _) => t.text,
                            _ => muted,
                        };
                        if over && t.contrast {
                            crate::ink::ring(dc, place, p(corner::ROW), p(1), ink);
                        } else if over {
                            block(dc, place, p(corner::ROW), rgba(0xffffff1f));
                        }
                        sign(dc, place, "\u{e890}", t, p(16), ink);
                    }
                    if !node.value.is_empty() {
                        let place = RECT {
                            left: r.right - p(34),
                            right: r.right - p(12),
                            ..r
                        };
                        sign(dc, place, &node.value, t, p(15), faint);
                    }
                    let detail = line(56, end, 27, 18);
                    label(dc, detail, &node.detail, t.hint, faint, DT_LEFT);
                    r = line(56, end, 8, 20);
                    (t.body, ink, DT_LEFT)
                }
                Style::Device(mark) => {
                    let icon = RECT {
                        right: r.left + p(34),
                        ..line(10, 0, 0, 48)
                    };
                    sign(dc, icon, mark, t, p(18), soft);
                    let end = line(42, 14, 0, 48);
                    label(dc, end, &node.value, t.small, muted, DT_RIGHT);
                    let room = if node.value.is_empty() { 14 } else { 60 };
                    let detail = line(42, room, 24, 18);
                    label(dc, detail, &node.detail, t.hint, faint, DT_LEFT);
                    r = line(42, room, 6, 20);
                    (t.strong, ink, DT_LEFT)
                }
                Style::Choice
                | Style::Entry(_)
                | Style::Below(_)
                | Style::Fold(..)
                | Style::Brief(_)
                | Style::Listed(_) => {
                    let mark = match node.style {
                        Style::Entry(mark)
                        | Style::Below(mark)
                        | Style::Fold(mark, _)
                        | Style::Brief(mark)
                        | Style::Listed(mark) => Some(mark),
                        _ => None,
                    };
                    // The side of the sign, its room and where the name begins.
                    let (side, room, name) = match node.style {
                        Style::Below(_) => (18, 24, 42),
                        _ => (16, 18, 36),
                    };
                    if let Some(mark) = mark {
                        let icon = RECT {
                            left: r.left + p(10),
                            right: r.left + p(10 + room),
                            ..r
                        };
                        sign(dc, icon, mark, t, p(side), soft);
                    }
                    let end = match node.style {
                        Style::Listed(_) => 12,
                        _ => 32,
                    };
                    if !matches!(node.style, Style::Listed(_)) {
                        let arrow = RECT {
                            left: r.right - p(23),
                            right: r.right - p(9),
                            ..r
                        };
                        let point = match node.style {
                            Style::Fold(_, true) => "\u{e70e}",
                            Style::Fold(..) => "\u{e70d}",
                            _ => "\u{e76c}",
                        };
                        sign(dc, arrow, point, t, p(14), faint);
                    }
                    let full = RECT {
                        left: r.left + p(if mark.is_some() { name } else { 8 }),
                        right: r.right - p(end),
                        ..r
                    };
                    let title = match node.style {
                        Style::Brief(_) => t.note,
                        _ => t.body,
                    };
                    // A long value leaves room for its name.
                    let width = |font, text| crate::ink::measure(font, text).map_or(0, |(w, _)| w);
                    let name = width(title, &node.label);
                    let value = width(t.note, &node.detail);
                    // Both do not fit on one line.
                    if mark.is_some() && value > 0 && name + p(10) + value > full.right - full.left
                    {
                        let middle = (r.top + r.bottom) / 2 + p(1);
                        let below = RECT {
                            top: middle,
                            ..full
                        };
                        label(dc, below, &node.detail, t.hint, faint, DT_LEFT);
                        r = RECT {
                            bottom: middle + p(2),
                            ..full
                        };
                    } else {
                        let place = RECT {
                            left: (full.left + name + p(10)).min(full.right),
                            ..full
                        };
                        label(dc, place, &node.detail, t.note, faint, DT_RIGHT);
                        r = RECT {
                            right: (full.right - value - p(10)).max(place.left),
                            ..full
                        };
                    }
                    (title, soft, DT_LEFT)
                }
                Style::Switch(on) => {
                    let top = (r.top + r.bottom - p(18)) / 2;
                    let track = RECT {
                        left: r.right - p(43),
                        right: r.right - p(11),
                        top,
                        bottom: top + p(18),
                    };
                    let light = rgb(0xdfdfdf);
                    let looks = match t.contrast {
                        true => [[base, ink, ink], [ink, ink, base]],
                        false => [
                            [rgba(0xffffff1c), rgba(0xdfdfdf99), light],
                            [accent, accent, rgb(0x222222)],
                        ],
                    };
                    controls::knob::draw(state.hwnd, dc, track, dpi, (&node.label, on), looks);
                    r.left += p(8);
                    r.right -= p(54);
                    (t.body, soft, DT_LEFT)
                }
                Style::Plain(mark) => {
                    // The icon and the words are centred together.
                    let width = crate::ink::measure(t.small, &node.label).map_or(0, |(w, _)| w);
                    let left = ((r.left + r.right - width - p(23)) / 2).max(r.left);
                    let icon = RECT {
                        left,
                        right: left + p(16),
                        ..r
                    };
                    sign(dc, icon, mark, t, p(16), soft);
                    r.left = icon.right + p(7);
                    (t.small, soft, DT_LEFT)
                }
                Style::Day {
                    current,
                    selected: chosen,
                    adjacent,
                    noted,
                } => {
                    let round = disc(r, node, t, dpi);
                    chosen_disc(dc, round, (current, chosen), t, dpi, &state);
                    if noted {
                        // Between the number and the edge of the disc.
                        let (side, middle) = (p(4), (round.left + round.right) / 2);
                        let dot = RECT {
                            left: middle - side / 2,
                            top: round.bottom - p(8),
                            right: middle - side / 2 + side,
                            bottom: round.bottom - p(8) + side,
                        };
                        let color = match current {
                            true if t.contrast => t.selected_text,
                            true => rgb(0x1c1c1c),
                            false => accent,
                        };
                        block(dc, dot, side, color);
                    }
                    match (current, adjacent) {
                        (true, _) if t.contrast => (t.value, t.selected_text, DT_CENTER),
                        (true, _) => (t.value, rgb(0x1c1c1c), DT_CENTER),
                        (_, true) => (t.body, tone(rgb(0x868686)), DT_CENTER),
                        _ => (t.body, ink, DT_CENTER),
                    }
                }
                Style::Period {
                    current,
                    selected: chosen,
                } => {
                    chosen_disc(dc, disc(r, node, t, dpi), (current, chosen), t, dpi, &state);
                    match current {
                        true if t.contrast => (t.value, t.selected_text, DT_CENTER),
                        true => (t.value, rgb(0x1c1c1c), DT_CENTER),
                        false => (t.body, ink, DT_CENTER),
                    }
                }
                _ => return,
            }
        }
    };
    label(dc, r, &node.label, font, color, align)
}

/// The fill of a chosen row, what the pointer adds to it, and the focus.
/// The disc of a day in the middle of its place, and a longer one for the name
/// of a month or a year.
fn disc(r: RECT, node: &Item, t: &Theme, dpi: u32) -> RECT {
    let p = |n| pixels(n, dpi);
    let half = match node.style {
        Style::Period { .. } => {
            let wide = crate::ink::measure(t.value, &node.label).map_or(0, |(w, _)| w);
            (wide / 2 + p(14)).min((r.right - r.left) / 2)
        }
        _ => p(DISC / 2),
    };
    let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    RECT {
        left: cx - half,
        top: cy - p(DISC / 2),
        right: cx + half,
        bottom: cy + p(DISC / 2),
    }
}

/// Full for today, a ring for what is chosen.
fn chosen_disc(
    dc: HDC,
    shape: RECT,
    (current, chosen): (bool, bool),
    t: &Theme,
    dpi: u32,
    state: &State,
) {
    let p = |n| pixels(n, dpi);
    if current {
        let fill = if t.contrast { t.selected } else { t.accent };
        block(dc, shape, p(DISC), fill);
        // The ground with it lies below.
        if let Some(veil) = state.veil().filter(|_| !t.contrast) {
            block(dc, shape, p(DISC), veil);
        }
    } else if chosen {
        let ink = match t.contrast && (state.hot || state.down) {
            true => t.selected_text,
            false => t.accent,
        };
        crate::ink::ring(dc, shape, p(DISC), p(2), ink);
    }
}

fn ground(dc: HDC, r: RECT, node: &Item, t: &Theme, dpi: u32, state: &State, current: bool) {
    let p = |n| pixels(n, dpi);
    let active = state.hot || state.down;
    let shape = match node.style {
        // The open row is the top of its card.
        Style::Fold(_, true) => inset(r, p(size::APART)),
        // The button of an icon is smaller than the place it answers to.
        Style::Glyph(side) | Style::Tool(side) => {
            let side = p((side + 12) & !1).min(r.bottom - r.top);
            let left = (r.left + r.right - side) / 2;
            let top = (r.top + r.bottom - side) / 2;
            RECT {
                left,
                top,
                right: left + side,
                bottom: top + side,
            }
        }
        Style::Plain(_) => RECT {
            top: r.top + p(1),
            bottom: r.bottom - p(1),
            ..r
        },
        Style::Day { .. } | Style::Period { .. } => disc(r, node, t, dpi),
        _ => r,
    };
    let round = p(match node.style {
        Style::Day { .. } | Style::Period { .. } => DISC,
        Style::Row { .. } | Style::Device(_) | Style::Copied(..) => 20,
        Style::Layout { .. } => 18,
        Style::Plain(_) => 16,
        _ => 14,
    });
    if t.contrast && (current || active) {
        block(dc, shape, round, t.selected);
    } else {
        match node.style {
            Style::Row { .. } | Style::Copied(..) if current => {
                crate::ink::framed(dc, shape, round, lit(0xbaabff23), lit(0xd1beff13));
            }
            Style::Layout { .. } if current => block(dc, shape, round, lit(0xb8aaff26)),

            // The same as of `Push`.
            Style::Plain(_) => {
                crate::ink::framed(dc, shape, round, t.fill(0xffffff18), t.edge(0xffffff17));
            }
            _ => {}
        }
        if let Some(veil) = state.veil() {
            block(dc, shape, round, veil);
        }
    }
    if state.focus {
        let color = match t.contrast && (current || active) {
            true => t.selected_text,
            false => t.accent,
        };
        // Today is a full disc, so the ring goes around it.
        let gap = match node.style {
            Style::Day { .. } | Style::Period { .. } => -p(4),
            _ => p(2),
        };
        crate::ink::ring(dc, inset(shape, gap), round - 2 * gap, p(2), color);
    }
}

fn render(dst: HDC, scope: Scope, frame: &mut Frame, t: &Theme, dpi: u32, hover: u16) -> bool {
    let (size, origin, node) = if let Scope::Button(ctrl) = scope {
        let Some(node) = frame.items.iter().find(|v| v.id == ctrl.CtlID as u16) else {
            return false;
        };
        let r = node.bounds(dpi, frame.scroll);
        (
            (ctrl.rcItem.right, ctrl.rcItem.bottom),
            (r.left, r.top),
            Some((node, ctrl)),
        )
    } else {
        ((frame.width, frame.height), (0, 0), None)
    };
    if size.0 <= 0 || size.1 <= 0 {
        return false;
    }
    let area = RECT {
        left: 0,
        top: 0,
        right: size.0,
        bottom: size.1,
    };
    let fill = |dc| unsafe {
        let brush = GetStockObject(DC_BRUSH);
        SetDCBrushColor(dc, if t.contrast { t.bg } else { rgb(KEY) });
        FillRect(dc, &area, HBRUSH(brush.0));
        SetBkMode(dc, TRANSPARENT);
    };
    let state = |v: &Item, hwnd, pressed: ODS_FLAGS| State {
        hwnd,
        hot: v.id == hover,
        focus: frame.keyboard && pressed.0 & ODS_FOCUS.0 != 0,
        down: pressed.0 & ODS_SELECTED.0 != 0,
    };
    // It covers all of its place, and somebody draws on it right now.
    if let Some((v, ctrl)) = node.filter(|(v, _)| v.style == Style::Sheet) {
        item(
            dst,
            area,
            v,
            t,
            dpi,
            state(v, ctrl.hwndItem, ctrl.itemState),
        );
        return true;
    }
    let complete = Cell::new(matches!(scope, Scope::Page(_)));
    let paint = |dc| {
        let quiet = |v: &Item, r| item(dc, r, v, t, dpi, State::default());
        if let Some((v, ctrl)) = node {
            // A button has its own window, so it repeats the ground below it.
            let grounds = |v: &&Item| {
                use Style::*;
                matches!(v.style, Card | Plate | Track | Search(_))
            };
            for ground in frame.items.iter().filter(grounds) {
                let mut r = ground.bounds(dpi, frame.scroll);
                let _ = unsafe { OffsetRect(&mut r, -origin.0, -origin.1) };
                if r.left < area.right && r.top < area.bottom && r.right > 0 && r.bottom > 0 {
                    quiet(ground, r);
                }
            }
            item(dc, area, v, t, dpi, state(v, ctrl.hwndItem, ctrl.itemState));
        } else {
            let edge = t.edge(0xffffff30);
            crate::ink::ring(dc, area, pixels(32, dpi), pixels(1, dpi), edge);
            for v in frame.items.iter().filter(|v| v.id == 0) {
                quiet(v, v.bounds(dpi, frame.scroll));
            }
            let Scope::Page(panel) = scope else { return };
            for v in frame.items.iter().filter(|v| v.id != 0) {
                let r = v.bounds(dpi, frame.scroll);
                if r.top >= area.bottom || r.bottom <= 0 {
                    continue;
                }
                let child = unsafe { GetDlgItem(Some(panel), v.id.into()) }.unwrap_or_default();
                let state = state(v, child, surface::whole::state(child));
                let own = RECT {
                    left: 0,
                    top: 0,
                    right: r.right - r.left,
                    bottom: r.bottom - r.top,
                };
                let drawn = crate::ink::piece(dc, r, || item(dc, own, v, t, dpi, state));
                complete.set(complete.get() && drawn);
            }
        }
    };
    if frame
        .buffer
        .as_ref()
        .is_none_or(|s| !s.fits(size.0, size.1))
    {
        frame.buffer = surface::Surface::new(frame.width, frame.height);
    }
    let whole = (frame.width, frame.height);
    let below = match frame.glass {
        true => Below::System,
        false => Below::Nothing,
    };
    let own = frame.own.filter(|_| below == Below::Nothing && !t.contrast);
    let pane = own.map(|window| glass::pane_for(window, GLASS, dpi));
    let at = (frame.at.0 + origin.0, frame.at.1 + origin.1);
    let row = |row: &mut [u32], y| {
        let place = (origin.0, origin.1 + y);
        match &pane {
            Some(pane) => {
                let above = slope(place, whole).map(|n| TINT[n]);
                pane.under(row, above, (at.0, at.1 + y));
            }
            None => tint(row, place, whole, below, t.contrast),
        }
    };
    // Without the glass of Windows the ground is ready before the translucent
    // colours on it.
    let solid = below != Below::System && !t.contrast;
    let drawn = frame.buffer.as_mut().is_some_and(|b| {
        fill(b.destination());
        if solid {
            b.rows(size, row);
        }
        let paint = |dc| crate::ink::together(dc, area, || paint(dc));
        b.draw(dst, size, paint, |line, y| match solid {
            true => line.iter_mut().for_each(|c| *c |= 0xff000000),
            false => row(line, y),
        })
    });
    if !drawn {
        fill(dst);
        paint(dst)
    }
    complete.get()
}

/// True when the picture has every button of the panel in it.
pub(super) fn draw(dst: HDC, scope: Scope) -> bool {
    controls::themed(|t, dpi, hover| {
        let panel = match scope {
            Scope::Page(panel) => panel,
            Scope::Button(ctrl) => unsafe { GetParent(ctrl.hwndItem) }.unwrap_or_default(),
        };
        FRAMES.with_borrow_mut(|all| {
            let frame = all.get_mut(&(panel.0 as isize));
            frame.is_some_and(|f| render(dst, scope, f, t, dpi, hover))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_child_continues_the_same_03_2_material() {
        assert_eq!(gradient(0, Below::Nothing), 0xff272727);
        assert_eq!(gradient(1024, Below::Nothing), 0xff181818);
        assert_eq!(gradient(0, Below::System) >> 24, 223);
        assert_eq!(gradient(1024, Below::System) >> 24, 225);
        assert_eq!((TINT[0][0], TINT[1024][0]), (217 << 8, 220 << 8));
        let mut row = [KEY; 360];
        tint(&mut row, (0, 201), (360, 386), Below::System, false);
        let mut cell = [KEY; 44];
        tint(&mut cell, (296, 201), (360, 386), Below::System, false);
        assert_eq!(&cell, &row[296..340]);
        let mut text = [0xf2f2f2, 0x1c1c1c];
        tint(&mut text, (0, 0), (360, 386), Below::System, false);
        assert_eq!(text, [0xfff2f2f2, 0xff1c1c1c]);
    }
    /// The colours of an item, with or without the pointer on it.
    fn drawn(style: Style, (w, h): (i32, i32), hot: bool) -> impl Fn(i32, i32) -> u32 {
        let theme = Theme::new(96);
        let mut frame = Frame {
            width: w,
            height: h,
            items: vec![Item::label([0, 0, w, h], style, "Name").button(FIRST_ID, "Name")],
            ..Default::default()
        };
        let image = surface::Surface::new(w, h).unwrap();
        let info = DRAWITEMSTRUCT {
            CtlID: u32::from(FIRST_ID),
            rcItem: RECT {
                right: w,
                bottom: h,
                ..Default::default()
            },
            ..Default::default()
        };
        let scope = Scope::Button(&info);
        let hover = if hot { FIRST_ID } else { 0 };
        render(image.destination(), scope, &mut frame, &theme, 96, hover);
        move |x, y| image.sample(x, y)
    }

    fn brightest(style: Style) -> u32 {
        let image = drawn(style, (300, 55), false);
        let points = (0..55).flat_map(|y| (0..300).map(move |x| (x, y)));
        points.map(|(x, y)| image(x, y) >> 8 & 0xff).max().unwrap()
    }

    #[test]
    fn a_desktop_shows_its_cross_only_under_the_pointer() {
        let end = |cross, hot| {
            let style = Style::Desktop {
                current: false,
                target: false,
                add: false,
                cross,
            };
            let image = drawn(style, (190, 148), hot);
            let points = (126..148).flat_map(|y| (168..190).map(move |x| (x, y)));
            points.map(|(x, y)| image(x, y)).collect::<Vec<_>>()
        };
        assert_eq!(end(Some(false), false), end(None, false));
        assert_ne!(end(Some(false), true), end(None, true));
        assert_ne!(end(Some(false), true), end(Some(true), true));
    }

    #[test]
    fn the_arrow_of_a_row_tells_whether_it_is_open() {
        let arrow = |style| {
            let image = drawn(style, (300, 55), false);
            let points = (0..55).flat_map(|y| (277..291).map(move |x| (x, y)));
            points.map(|(x, y)| image(x, y)).collect::<Vec<_>>()
        };
        let page = arrow(Style::Entry("\u{e701}"));
        let closed = arrow(Style::Fold("\u{e701}", false));
        let open = arrow(Style::Fold("\u{e701}", true));
        assert!(closed != open && closed != page && open != page);
    }

    #[test]
    fn what_cannot_act_has_quiet_words() {
        if Theme::new(96).contrast {
            return;
        }
        let layout = |dead| {
            brightest(Style::Layout {
                code: ['E', 'N', 'G'],
                current: false,
                dead,
            })
        };
        assert!(layout(true) + 0x20 < layout(false));
        let tile = |dead| {
            brightest(Style::Tile {
                mark: "\u{e7ed}",
                on: false,
                dead,
                part: Part::Whole,
            })
        };
        assert!(tile(true) + 0x20 < tile(false));
    }

    #[test]
    fn today_is_a_32_dip_disc_with_a_separate_keyboard_focus() {
        for dpi in [96, 120, 144, 168, 192] {
            let p = |v| pixels(v, dpi);
            let theme = Theme::new(dpi);
            if theme.contrast {
                continue;
            }
            let mut frame = Frame {
                width: p(360),
                height: p(386),
                items: vec![
                    Item::label(
                        [296, 181, 44, 40],
                        Style::Day {
                            current: true,
                            selected: true,
                            adjacent: false,
                            noted: false,
                        },
                        "20",
                    )
                    .button(FIRST_ID, "Sunday, 20 December 2026"),
                ],
                ..Default::default()
            };
            let (w, h) = (p(340) - p(296), p(221) - p(181));
            let image = surface::Surface::new(w, h).unwrap();
            let info = DRAWITEMSTRUCT {
                CtlID: u32::from(FIRST_ID),
                rcItem: RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                },
                itemState: ODS_FOCUS,
                ..Default::default()
            };
            let accent = 0xff000000 | (theme.accent.0.swap_bytes() >> 8);
            render(
                image.destination(),
                Scope::Button(&info),
                &mut frame,
                &theme,
                dpi,
                0,
            );
            assert_eq!(image.sample(w / 2, h / 2 - p(13)), accent);
            assert_ne!(image.sample(w / 2, h / 2 - p(18)), accent);
            assert_ne!(image.sample(w / 2, h / 2 - p(19)), accent);
            frame.keyboard = true;
            render(
                image.destination(),
                Scope::Button(&info),
                &mut frame,
                &theme,
                dpi,
                0,
            );
            assert_eq!(image.sample(w / 2, h / 2 - p(19)), accent);
            assert_eq!(image.sample(w / 2, h / 2 - p(13)), accent);
        }
    }
}
