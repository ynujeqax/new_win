//! Two files on one card. Two pictures lie on the same place with a line
//! between them that moves. The side tells about both files.
use super::{paint, panel::Panel, *};
use crate::{
    theme::{rgb, size},
    workspace::chrome::{block, label},
};

/// One of the files, all texts in both languages.
pub(in crate::workspace) struct Side {
    pub name: String,
    pub facts: Vec<Fact>,
}

pub(in crate::workspace) struct Pair {
    pub sides: [Side; 2],
    /// What was found about both.
    pub outcome: Vec<Fact>,
    /// The picture after the line. The one before it is that of the canvas.
    pub other: Option<Picture>,
    /// Where the line is, from 0 to 1 of what is on show.
    line: Cell<f64>,
}

impl Pair {
    pub fn new(sides: [Side; 2], outcome: Vec<Fact>, other: Option<Picture>) -> Self {
        Self {
            sides,
            outcome,
            other,
            line: Cell::new(0.5),
        }
    }

    pub(super) fn title(&self) -> String {
        let [old, new] = &self.sides;
        format!("{}  →  {}", old.name, new.name)
    }
}

/// The largest place inside of another one for a picture of this shape.
fn inside(all: RECT, (w, h): (u32, u32)) -> RECT {
    let view = View {
        area: all,
        width: w as i32,
        height: h as i32,
    };
    view.image(Zoom::Fit)
}

impl Canvas {
    /// Whether two pictures are on show.
    pub fn compares(&self) -> bool {
        self.pair.get().is_some_and(|pair| pair.other.is_some())
    }

    /// The size that both pictures are shown in: the larger one.
    pub(super) fn common(&self, own: (u32, u32)) -> (u32, u32) {
        let other = self.pair.get().and_then(|pair| pair.other.as_ref());
        let other = other.map_or(own, |other| other.bitmap.source);
        let area = |(w, h): (u32, u32)| u64::from(w) * u64::from(h);
        if area(other) > area(own) { other } else { own }
    }

    fn line(&self) -> Option<(RECT, i32)> {
        let pair = self.pair.get().filter(|pair| pair.other.is_some())?;
        let shown = self.image_area();
        let along = f64::from(shown.right - shown.left) * pair.line.get();
        Some((shown, shown.left + along.round() as i32))
    }

    /// How far a point is from the line, when it is near enough to take it.
    pub fn on_line(&self, at: POINT) -> Option<i32> {
        let (shown, line) = self.line()?;
        let near = pixels(KNOB / 2, self.layout.get().dpi);
        let beside = (at.x - line).abs() <= near;
        (beside && (shown.top..shown.bottom).contains(&at.y)).then_some(at.x - line)
    }

    /// False when the line is there already.
    pub fn move_line(&self, x: i32) -> bool {
        let Some((shown, _)) = self.line() else {
            return false;
        };
        let along = f64::from(x - shown.left) / f64::from((shown.right - shown.left).max(1));
        self.set_line(along)
    }

    pub fn step_line(&self, by: f64) -> bool {
        let now = self.pair.get().map_or(0., |pair| pair.line.get());
        self.set_line(now + by)
    }

    fn set_line(&self, to: f64) -> bool {
        let to = to.clamp(0., 1.);
        let pair = self.pair.get();
        pair.is_some_and(|pair| pair.line.replace(to) != to)
    }

    pub(super) fn paint_pair(&self, dc: HDC, t: &Theme, pair: &Pair, own: &Picture) -> bool {
        let (Some(other), Some((shown, line))) = (&pair.other, self.line()) else {
            return false;
        };
        let l = self.layout.get();
        let p = |v| pixels(v, l.dpi);
        let all = self.view().image(self.zoom.get());
        let places = [own, other].map(|picture| inside(all, picture.bitmap.source));
        let halves = [
            RECT {
                right: line,
                ..shown
            },
            RECT {
                left: line,
                ..shown
            },
        ];
        for ((picture, place), half) in [own, other].into_iter().zip(places).zip(halves) {
            let mut visible = RECT::default();
            if !unsafe { IntersectRect(&mut visible, &place, &half) }.as_bool() {
                continue;
            }
            let (w, h) = (place.right - place.left, place.bottom - place.top);
            if !paint::blit(dc, picture.raster(w as u32, h as u32), place, visible) {
                return false;
            }
        }
        let ground = if t.contrast { t.bg } else { rgb(paint::STAGE) };
        let side = (shown.right - shown.left).min(shown.bottom - shown.top);
        if places[0] == places[1] {
            paint::round(dc, shown, p(14).min(side), ground);
        }
        // Light with a dark edge, so it is seen on any picture.
        let ink = if t.contrast { t.text } else { rgb(0xf2f2f2) };
        for (half, ink) in [(p(1) + 1, ground), (p(1), ink)] {
            let bar = RECT {
                left: line - half,
                right: line + half,
                ..shown
            };
            block(dc, bar, 0, ink);
        }
        let middle = (shown.top + shown.bottom) / 2;
        let half = p(KNOB / 2).min(side / 2);
        let knob = RECT {
            left: line - half,
            top: middle - half,
            right: line + half,
            bottom: middle + half,
        };
        let plate = if t.contrast { t.bg } else { rgb(paint::CARD) };
        crate::ink::framed(dc, knob, 2 * half, plate, ink);
        crate::ink::mark(dc, knob, BOTH_WAYS, (t.symbol, p(16)), ink, DT_CENTER);
        // Each name on its own side, over the pictures.
        let room = l.viewport();
        let width = (room.right - room.left) * 9 / 20;
        for (side, left, align) in [
            (&pair.sides[0], room.left, DT_LEFT),
            (&pair.sides[1], room.right - width, DT_RIGHT),
        ] {
            let area = RECT {
                left,
                top: shown.top - p(24),
                right: left + width,
                bottom: shown.top - p(2),
            };
            label(dc, area, &side.name, t.small, t.soft, align);
        }
        true
    }

    /// Both files one after the other. A low window has the first facts of
    /// each, which are the most needed ones.
    pub(super) fn pair_panel(&self, panel: &mut Panel, pair: &Pair, mut y: i32, floor: i32) {
        let step = self.layout.get().step();
        let own = usize::from(self.uk.get());
        let found = pair.outcome.len();
        let gaps = if found > 0 { 2 } else { 1 };
        let room = ((floor - y - gaps * 11) / step - found as i32 - 2) / 2;
        let row = |panel: &mut Panel, y: &mut i32, fact: &Fact| {
            let name = if own == 1 { fact.0.1 } else { fact.0.0 };
            if *y + ROW <= floor {
                panel.rows.push((*y, name, fact.1[own].clone()));
                *y += step;
            }
        };
        for (n, side) in pair.sides.iter().enumerate() {
            if n > 0 {
                y = panel.part(y, step);
            }
            if y + ROW > floor {
                return;
            }
            panel.heads.push((y, n));
            y += step;
            for fact in side.facts.iter().take(room.max(0) as usize) {
                row(panel, &mut y, fact);
            }
        }
        if found > 0 && y + 11 + ROW <= floor {
            y = panel.part(y, step);
            for fact in &pair.outcome {
                row(panel, &mut y, fact);
            }
        }
    }

    /// The name of a file over its facts. For texts with the sign and the
    /// colour that its lines have.
    pub(super) fn paint_head(&self, dc: HDC, t: &Theme, n: usize, area: RECT) {
        let Some(pair) = self.pair.get() else {
            return;
        };
        let mut area = area;
        if self.text() {
            let (sign, tint) = [("−", 0xf2a7a7), ("+", 0x9fce9f)][n];
            let tint = if t.contrast { t.text } else { rgb(tint) };
            label(dc, area, sign, t.strong, tint, DT_LEFT);
            area.left += pixels(16, self.layout.get().dpi);
        }
        label(dc, area, &pair.sides[n].name, t.strong, t.text, DT_LEFT);
    }
}

/// The sign of a comparison, and the one on the line.
pub(in crate::workspace) const MARK: &str = "\u{f016}";
const BOTH_WAYS: &str = "\u{f017}";
const KNOB: i32 = size::BUTTON;
const ROW: i32 = super::panel::ROW;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_of_another_shape_stays_whole_in_the_common_place() {
        let all = RECT {
            left: 10,
            top: 20,
            right: 410,
            bottom: 220,
        };
        assert_eq!(inside(all, (800, 400)), all);
        // A smaller copy of the same shape lies exactly on it.
        assert_eq!(inside(all, (200, 100)), all);
        let tall = inside(all, (100, 200));
        assert_eq!((tall.left, tall.right), (160, 260));
        assert_eq!((tall.top, tall.bottom), (20, 220));
    }
}
