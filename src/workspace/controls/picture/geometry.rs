//! The card is laid out in logical units. Pan and zoom always operate in
//! device pixels, so 100% remains exact across display scaling changes.
use super::*;
use crate::theme::size;

pub(in crate::workspace) const TOP: i32 = 54;
/// The strip under the content.
pub(in crate::workspace) const TOOLS: i32 = crate::theme::size::TOOLS;

#[derive(Clone, Copy, Debug)]
pub(in crate::workspace) struct Layout {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub side: i32,
    pub dpi: u32,
    /// Only the content, without the card and the title bar.
    pub full: bool,
}

impl Layout {
    pub fn new((w, h): (i32, i32), dpi: u32, details: bool) -> Self {
        let width = (w - 32).clamp(1, 1128);
        let height = (h - TOP - 32).clamp(1, 757);
        let side = if width >= 800 {
            294
        } else if details {
            width
        } else {
            0
        };
        Self {
            x: (w - width) / 2,
            y: ((h - height) / 2).max(TOP + 16),
            width,
            height,
            side,
            dpi,
            full: false,
        }
    }

    pub fn full((width, height): (i32, i32), dpi: u32) -> Self {
        Self {
            x: 0,
            y: 0,
            width,
            height,
            side: 0,
            dpi,
            full: true,
        }
    }

    // The owner-drawn native control starts below the title bar.
    pub fn rect(self, x: i32, y: i32, w: i32, h: i32) -> RECT {
        let p = |n| pixels(n, self.dpi);
        let start = if self.full { 0 } else { p(TOP) };
        RECT {
            left: p(self.x + x),
            top: p(self.y + y) - start,
            right: p(self.x + x + w),
            bottom: p(self.y + y + h) - start,
        }
    }

    pub fn body(self) -> RECT {
        self.rect(0, 0, self.width, self.height)
    }

    /// The card in the pixels of the window.
    pub fn outline(self) -> RECT {
        let mut r = self.body();
        let top = if self.full { 0 } else { pixels(TOP, self.dpi) };
        r.top += top;
        r.bottom += top;
        r
    }

    /// An image, a page or the reason why there is none.
    pub fn viewport(self) -> RECT {
        const MARGIN: i32 = 24;
        self.rect(
            MARGIN,
            TOP + MARGIN,
            (self.stage_width() - 2 * MARGIN).max(1),
            (self.height - TOP - TOOLS - 2 * MARGIN).max(1),
        )
    }

    /// The part of the card with the content.
    pub fn stage_width(self) -> i32 {
        self.width - self.side
    }

    /// The arrow to the previous file. `room` is for the words between both.
    pub fn arrows(self, room: i32) -> [i32; 2] {
        let last = if self.width < 800 {
            self.width - 244
        } else {
            // Its plate ends with the one of the last tool under it.
            self.stage_width() - 44
        };
        [last - size::MARKS - self.room(room), last]
    }

    fn room(self, wanted: i32) -> i32 {
        if self.width < 800 { 0 } else { wanted }
    }

    /// The words between the arrows.
    pub fn counter(self, room: i32) -> Option<[i32; 4]> {
        let [first, last] = self.arrows(room);
        (self.room(room) > 0).then(|| [first + 30, 12, last - first - 30, 30])
    }

    /// A text takes the whole stage above the tools, in units of the card.
    pub fn paper(self) -> [i32; 4] {
        let height = self.height - TOP - TOOLS - 1;
        [1, TOP + 1, (self.stage_width() - 2).max(1), height.max(1)]
    }

    /// The top of the tools under the content, which are 30 high.
    pub fn tools(self) -> i32 {
        self.height - TOOLS + (TOOLS - 30) / 2
    }

    /// The field that looks for words in a text, and the place for the number
    /// of matches after it. It depends only on how many there are, so the
    /// buttons after it stay when the next one is shown.
    pub fn search(self, all: usize) -> [[i32; 4]; 2] {
        let width = if self.stage_width() >= 700 { 230 } else { 150 };
        let y = self.tools();
        let room = (16 * all.to_string().len() as i32 + 10).clamp(43, 74);
        [[14, y, width, 30], [14 + width + 10, y, room, 30]]
    }

    /// The field with the number of the page, and the text after it.
    pub fn pager(self, count: u32) -> [(i32, i32); 2] {
        let digits = 8 * count.to_string().len() as i32;
        // The field keeps seven pixels free on both sides of the digits.
        let (field, rest) = (digits + 18, digits + 16);
        // The number ends eight pixels before the edge of its field.
        let start = (self.stage_width() - field - 1 - rest) / 2;
        [(start, field), (start + field + 1, rest)]
    }

    pub fn image_visible(self) -> bool {
        self.side < self.width
    }
}

pub(in crate::workspace) fn contains(r: RECT, p: POINT) -> bool {
    (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y)
}

fn center(r: RECT) -> (f64, f64) {
    (
        f64::from(r.left + r.right) / 2.,
        f64::from(r.top + r.bottom) / 2.,
    )
}

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub(in crate::workspace) enum Zoom {
    #[default]
    Fit,
    // Center coordinates are fractions of the original image. A resize
    // keeps this point visible even when the viewport moves to another DPI.
    Manual {
        scale: f64,
        u: f64,
        v: f64,
    },
}

#[derive(Clone, Copy, Debug)]
pub(in crate::workspace) struct View {
    pub area: RECT,
    pub width: i32,
    pub height: i32,
}

impl View {
    pub fn scale(self, zoom: Zoom) -> f64 {
        match zoom {
            Zoom::Fit => (f64::from(self.area.right - self.area.left) / f64::from(self.width))
                .min(f64::from(self.area.bottom - self.area.top) / f64::from(self.height)),
            Zoom::Manual { scale, .. } => scale,
        }
    }

    pub fn image(self, zoom: Zoom) -> RECT {
        let scale = self.scale(zoom);
        let (u, v) = match zoom {
            Zoom::Fit => (0.5, 0.5),
            Zoom::Manual { u, v, .. } => (u, v),
        };
        let axis = |start: i32, end: i32, units: i32, fraction: f64| {
            let length = (f64::from(units) * scale).round().max(1.) as i32;
            let at = if length <= end - start {
                start + (end - start - length) / 2
            } else {
                ((f64::from(start + end) / 2. - fraction * f64::from(length)).round() as i32)
                    .clamp(end - length, start)
            };
            (at, at + length)
        };
        let (left, right) = axis(self.area.left, self.area.right, self.width, u);
        let (top, bottom) = axis(self.area.top, self.area.bottom, self.height, v);
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn adjust(self, old: Zoom, factor: f64, point: Option<POINT>) -> Zoom {
        let (cx, cy) = center(self.area);
        let r = self.image(old);
        let (px, py) = point
            .filter(|&p| contains(self.area, p) && contains(r, p))
            .map_or((cx, cy), |p| (f64::from(p.x), f64::from(p.y)));
        let base = self.scale(old);
        let fit = self.scale(Zoom::Fit);
        let scale = (base * factor).clamp(fit.min(0.05), fit.max(16.));
        if scale == base {
            return old;
        }
        let anchor = |p: f64, c: f64, a: i32, b: i32, size: i32| {
            let position = (p - f64::from(a)) / f64::from(b - a);
            (position + (c - p) / (f64::from(size) * scale)).clamp(0., 1.)
        };
        Zoom::Manual {
            scale,
            u: anchor(px, cx, r.left, r.right, self.width),
            v: anchor(py, cy, r.top, r.bottom, self.height),
        }
    }

    pub fn pan(self, old: Zoom, dx: i32, dy: i32) -> Zoom {
        let Zoom::Manual { scale, .. } = old else {
            return old;
        };
        let r = self.image(old);
        let axis = |lo: i32, hi: i32, a: i32, b: i32, d: i32| {
            let len = b - a;
            if len <= hi - lo {
                return 0.5;
            }
            let start = a.saturating_add(d).clamp(hi - len, lo);
            (f64::from(lo + hi) / 2. - f64::from(start)) / f64::from(len)
        };
        Zoom::Manual {
            scale,
            u: axis(self.area.left, self.area.right, r.left, r.right, dx),
            v: axis(self.area.top, self.area.bottom, r.top, r.bottom, dy),
        }
    }
}

impl Zoom {
    pub const ACTUAL: Self = Self::Manual {
        scale: 1.,
        u: 0.5,
        v: 0.5,
    };
}
