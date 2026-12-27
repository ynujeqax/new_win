//! What somebody draws on a picture: arrows, frames, lines, numbers, words and
//! covered parts. The same description is drawn on the screen and into the file.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Arrow,
    Frame,
    Pen,
    Marker,
    Number,
    Words,
    Cover,
}

/// All places and sizes are in pixels of the picture.
#[derive(Clone, Debug)]
pub struct Mark {
    pub kind: Kind,
    /// Every point of a line, two ends of an arrow or two corners of a part.
    pub path: Vec<(f32, f32)>,
    /// As 0xRRGGBB. For a covered part the middle colour of what was there.
    pub color: u32,
    /// How thick a line is, and one pixel of the design.
    pub size: f32,
    pub unit: f32,
    /// The number or the words.
    pub text: String,
}

/// So many squares cover a part at most.
const SQUARES: f32 = 1200.0;
const SHADE: f32 = 0.26;

/// What Direct2D needs for one mark.
enum Shape {
    Path(ID2D1PathGeometry),
    Plate(IDWriteTextLayout, D2D_RECT_F),
    Plain,
}

impl Mark {
    /// The part between the first and the last point.
    pub fn area(&self) -> (f32, f32, f32, f32) {
        let ((ax, ay), (bx, by)) = (self.path[0], self.path[self.path.len() - 1]);
        (ax.min(bx), ay.min(by), ax.max(bx), ay.max(by))
    }

    /// Nothing of the end of a mark is drawn outside of this: of all of it, or
    /// only of its last points.
    pub fn reach(&self, last: usize) -> (f32, f32, f32, f32) {
        let around = match self.kind {
            Kind::Arrow => self.size * 3.0 + 5.0 * self.unit,
            Kind::Marker => self.size * 1.5 + 5.0 * self.unit,
            Kind::Number => self.radius() + 2.0 * self.unit,
            Kind::Words => self.letters() + 2.0 * self.unit,
            _ => self.size + 3.0 * self.unit,
        };
        let points = &self.path[self.path.len().saturating_sub(last)..];
        let start = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        let (l, t, r, b) = points.iter().fold(start, |(l, t, r, b), &(x, y)| {
            (l.min(x), t.min(y), r.max(x), b.max(y))
        });
        // Nobody knows how long the words are.
        let right = if self.kind == Kind::Words {
            f32::MAX
        } else {
            r + around
        };
        (l - around, t - around, right, b + around)
    }

    fn radius(&self) -> f32 {
        self.size * 1.5 + 8.0 * self.unit
    }

    fn letters(&self) -> f32 {
        match self.kind {
            Kind::Number => self.radius() * 1.16,
            _ => self.size * 2.4 + 10.0 * self.unit,
        }
    }

    /// The corners of an arrow, thin at its beginning.
    fn arrow(&self) -> Vec<(f32, f32)> {
        let ((ax, ay), (bx, by)) = (self.path[0], self.path[self.path.len() - 1]);
        let (dx, dy) = (bx - ax, by - ay);
        let long = dx.hypot(dy).max(0.01);
        let (dx, dy) = (dx / long, dy / long);
        let head = (self.size * 3.4 + 5.0 * self.unit).min(long * 0.7);
        let part = head / (self.size * 3.4 + 5.0 * self.unit);
        // So far from the point, and so far to the side.
        let at = |back: f32, side: f32| {
            let side = side * part;
            (bx - dx * back - dy * side, by - dy * back + dx * side)
        };
        let (neck, tail) = (self.size * 0.55, self.size * 0.2);
        vec![
            at(long, tail),
            at(head * 0.8, neck),
            at(head, head / part * 0.52),
            (bx, by),
            at(head, -head / part * 0.52),
            at(head * 0.8, -neck),
            at(long, -tail),
        ]
    }

    /// A covered part shows squares that nobody can read back: their colours
    /// come from the place of a square, not from what is below it.
    fn squares(&self) -> impl Iterator<Item = (D2D_RECT_F, u32)> {
        let (left, top, right, bottom) = self.area();
        let (left, top) = (left.floor(), top.floor());
        let (w, h) = (right.ceil() - left, bottom.ceil() - top);
        let side = (9.0 * self.unit).max((w * h / SQUARES).sqrt());
        let (across, down) = ((w / side).ceil().max(1.0), (h / side).ceil().max(1.0));
        // Whole pixels, so that no line between two squares shines through.
        let edge = |from: f32, n: u32, all: f32, long: f32| from + (n as f32 * long / all).round();
        let color = self.color;
        (0..down as u32).flat_map(move |y| {
            (0..across as u32).map(move |x| {
                let place = D2D_RECT_F {
                    left: edge(left, x, across, w),
                    top: edge(top, y, down, h),
                    right: edge(left, x + 1, across, w),
                    bottom: edge(top, y + 1, down, h),
                };
                (place, speckled(color, x, y))
            })
        })
    }
}

/// The colour a little lighter or darker, by the place alone.
fn speckled(color: u32, x: u32, y: u32) -> u32 {
    let mut n = x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca77);
    n = (n ^ n >> 15).wrapping_mul(0x2c1b_3c6d);
    let step = ((n >> 24) as i32 - 128) / 6;
    let part = |by: u32| ((color >> by & 255) as i32 + step).clamp(0, 255) as u32;
    part(16) << 16 | part(8) << 8 | part(0)
}

/// Black or white, whichever can be read on it.
pub fn contrast(color: u32) -> u32 {
    let part = |by: u32| (color >> by & 255) as f32;
    let light = part(16) * 0.299 + part(8) * 0.587 + part(0) * 0.114;
    if light > 150.0 { 0x1a1a1a } else { 0xffffff }
}

fn tone(color: u32, a: f32) -> D2D1_COLOR_F {
    let part = |by: u32| (color >> by & 255) as f32 / 255.0;
    D2D1_COLOR_F {
        r: part(16),
        g: part(8),
        b: part(0),
        a,
    }
}

impl Engine {
    /// Straight lines, or soft ones through the middle of every two points.
    fn line(&self, points: &[(f32, f32)], soft: bool, closed: bool) -> Result<ID2D1PathGeometry> {
        let point = |(x, y): (f32, f32)| Vector2 { X: x, Y: y };
        unsafe {
            let geometry = self.factory.CreatePathGeometry()?;
            let sink = geometry.Open()?;
            sink.BeginFigure(point(points[0]), D2D1_FIGURE_BEGIN_FILLED);
            if soft && points.len() > 2 {
                for (n, two) in points.windows(2).enumerate().skip(1) {
                    let middle = ((two[0].0 + two[1].0) / 2.0, (two[0].1 + two[1].1) / 2.0);
                    let last = n + 2 == points.len();
                    sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                        point1: point(two[0]),
                        point2: point(if last { two[1] } else { middle }),
                    });
                }
            } else {
                // A single point is a dot.
                let dot = (points[0].0 + 0.01, points[0].1);
                let rest = if points.len() > 1 {
                    &points[1..]
                } else {
                    &[dot]
                };
                rest.iter().for_each(|&p| sink.AddLine(point(p)));
            }
            sink.EndFigure(match closed {
                true => D2D1_FIGURE_END_CLOSED,
                false => D2D1_FIGURE_END_OPEN,
            });
            sink.Close()?;
            Ok(geometry)
        }
    }

    fn shaped(&mut self, mark: &Mark) -> Result<Shape> {
        Ok(match mark.kind {
            Kind::Arrow => Shape::Path(self.line(&mark.arrow(), false, true)?),
            Kind::Pen | Kind::Marker => Shape::Path(self.line(&mark.path, true, false)?),
            Kind::Number | Kind::Words => {
                let style = Style {
                    family: Family::Inter,
                    height: mark.letters().round() as i32,
                    weight: 600,
                };
                let text: Vec<u16> = mark.text.encode_utf16().collect();
                let layout = self.known(text, style, (0.0, 0.0), DT_LEFT)?;
                let mut about = DWRITE_TEXT_METRICS::default();
                unsafe { layout.GetMetrics(&mut about)? };
                let (x, y) = mark.path[0];
                let half = match mark.kind {
                    Kind::Number => (mark.radius(), mark.radius()),
                    _ => (
                        about.widthIncludingTrailingWhitespace / 2.0 + mark.letters() * 0.45,
                        mark.letters() * 0.86,
                    ),
                };
                // Words go to the right of the place that was clicked.
                let middle = match mark.kind {
                    Kind::Number => x,
                    _ => x + half.0,
                };
                let plate = D2D_RECT_F {
                    left: middle - half.0,
                    top: y - half.1,
                    right: middle + half.0,
                    bottom: y + half.1,
                };
                Shape::Plate(layout, plate)
            }
            Kind::Frame | Kind::Cover => Shape::Plain,
        })
    }
}

/// Draws one mark. `caret` is for words that are being typed.
unsafe fn ink(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    round: &ID2D1StrokeStyle,
    mark: &Mark,
    shape: &Shape,
    caret: bool,
) {
    let full = tone(mark.color, 1.0);
    let shade = tone(0, SHADE);
    // A thin shade on both sides keeps a mark visible on its own colour.
    let around = 2.0 * mark.unit;
    unsafe {
        match (mark.kind, shape) {
            (Kind::Arrow, Shape::Path(path)) => {
                let edge = mark.size * 0.4;
                brush.SetColor(&shade);
                target.DrawGeometry(path, brush, edge + around, round);
                brush.SetColor(&full);
                target.FillGeometry(path, brush, None);
                target.DrawGeometry(path, brush, edge, round);
            }
            (Kind::Pen, Shape::Path(path)) => {
                brush.SetColor(&shade);
                target.DrawGeometry(path, brush, mark.size + around, round);
                brush.SetColor(&full);
                target.DrawGeometry(path, brush, mark.size, round);
            }
            (Kind::Marker, Shape::Path(path)) => {
                brush.SetColor(&tone(mark.color, 0.42));
                target.DrawGeometry(path, brush, mark.size * 3.0 + 8.0 * mark.unit, round);
            }
            (Kind::Frame, _) => {
                let (left, top, right, bottom) = mark.area();
                let radius =
                    (mark.size + 3.0 * mark.unit).min((right - left).min(bottom - top) / 2.0);
                let shape = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left,
                        top,
                        right,
                        bottom,
                    },
                    radiusX: radius,
                    radiusY: radius,
                };
                brush.SetColor(&shade);
                target.DrawRoundedRectangle(&shape, brush, mark.size + around, None);
                brush.SetColor(&full);
                target.DrawRoundedRectangle(&shape, brush, mark.size, None);
            }
            (Kind::Cover, _) => {
                target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
                for (place, color) in mark.squares() {
                    brush.SetColor(&tone(color, 1.0));
                    target.FillRectangle(&place, brush);
                }
                target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            (_, Shape::Plate(layout, r)) => {
                let radius = match mark.kind {
                    Kind::Number => mark.radius(),
                    _ => mark.letters() * 0.4,
                };
                let grown = |by: f32| D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: r.left - by,
                        top: r.top - by,
                        right: r.right + by,
                        bottom: r.bottom + by,
                    },
                    radiusX: radius + by,
                    radiusY: radius + by,
                };
                brush.SetColor(&shade);
                target.FillRoundedRectangle(&grown(mark.unit), brush);
                brush.SetColor(&full);
                target.FillRoundedRectangle(&grown(0.0), brush);
                let mut about = DWRITE_TEXT_METRICS::default();
                if layout.GetMetrics(&mut about).is_err() {
                    return;
                }
                let wide = about.widthIncludingTrailingWhitespace;
                let place = Vector2 {
                    X: (r.left + r.right - wide) / 2.0,
                    Y: (r.top + r.bottom - about.height) / 2.0,
                };
                brush.SetColor(&tone(contrast(mark.color), 1.0));
                let colors = D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
                target.DrawTextLayout(place, layout, brush, colors);
                if caret {
                    let half = mark.letters() * 0.58;
                    let middle = (r.top + r.bottom) / 2.0;
                    let line = D2D_RECT_F {
                        left: place.X + wide + mark.unit * 0.5,
                        top: middle - half,
                        right: place.X + wide + mark.unit * 2.0,
                        bottom: middle + half,
                    };
                    target.FillRectangle(&line, brush);
                }
            }
            _ => {}
        }
    }
}

/// Draws the marks on a picture whose corner is `at`, and only inside of `part`.
/// One pixel of the picture is `scale` pixels here. The last one is being typed
/// when `caret` is set.
pub fn draw(dc: HDC, at: (i32, i32), part: RECT, scale: f32, marks: &[Mark], caret: bool) -> bool {
    let (x, y) = ((at.0 - part.left) as f32, (at.1 - part.top) as f32);
    let (w, h) = (part.right - part.left, part.bottom - part.top);
    let seen = |mark: &Mark| {
        let (l, t, r, b) = mark.reach(usize::MAX);
        r * scale + x > 0.0
            && b * scale + y > 0.0
            && l * scale + x < w as f32
            && t * scale + y < h as f32
    };
    let all: Vec<_> = marks.iter().filter(|mark| seen(mark)).collect();
    if all.is_empty() || empty(&part) {
        return true;
    }
    with(|e| {
        let shapes: Result<Vec<_>> = all.iter().map(|mark| e.shaped(mark)).collect();
        let shapes = shapes?;
        let round = e.round.clone();
        e.paint(dc, part, |target, brush| {
            place(target, scale, x, y);
            for (mark, shape) in all.iter().zip(&shapes) {
                let caret = caret && std::ptr::eq(*mark, &marks[marks.len() - 1]);
                unsafe { ink(target, brush, &round, mark, shape, caret) };
            }
            Ok(())
        })
    })
    .is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn mark(kind: Kind, path: &[(f32, f32)]) -> Mark {
        Mark {
            kind,
            path: path.to_vec(),
            color: 0xff4d4f,
            size: 5.0,
            unit: 1.0,
            text: "3".into(),
        }
    }

    fn drawn(ground: impl Fn(i32, i32) -> u32, marks: &[Mark]) -> Surface {
        let mut picture = Surface::new(200, 120).unwrap();
        for (n, pixel) in (0..).zip(picture.pixels_mut()) {
            *pixel = ground(n % 200, n / 200);
        }
        let whole = RECT {
            right: 200,
            bottom: 120,
            ..Default::default()
        };
        assert!(draw(
            picture.destination(),
            (0, 0),
            whole,
            1.0,
            marks,
            false
        ));
        picture
    }

    #[test]
    fn a_part_that_is_drawn_again_is_the_same_as_before() {
        let two = [(40.0, 30.0), (90.0, 80.0), (140.0, 90.0)];
        for kind in [
            Kind::Arrow,
            Kind::Frame,
            Kind::Pen,
            Kind::Marker,
            Kind::Number,
            Kind::Words,
            Kind::Cover,
        ] {
            let marks = [mark(kind, &two)];
            let picture = drawn(|_, _| 0xffff_ffff, &marks);
            let mut again = drawn(|_, _| 0xffff_ffff, &marks);
            // Outside of its reach there is nothing of it.
            let (l, t, r, b) = marks[0].reach(usize::MAX);
            for y in 0..120 {
                for x in 0..200 {
                    let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                    let inside = (l..=r).contains(&cx) && (t..=b).contains(&cy);
                    assert!(
                        inside || picture.sample(x, y) & 0xffffff == 0xffffff,
                        "{kind:?}"
                    );
                }
            }
            let part = RECT {
                left: 35,
                top: 21,
                right: 97,
                bottom: 84,
            };
            for (n, pixel) in (0..).zip(again.pixels_mut()) {
                if (35..97).contains(&(n % 200)) && (21..84).contains(&(n / 200)) {
                    *pixel = 0xffff_ffff;
                }
            }
            assert!(draw(again.destination(), (0, 0), part, 1.0, &marks, false));
            for y in 21..84 {
                for x in 35..97 {
                    let (a, b) = (picture.sample(x, y), again.sample(x, y));
                    let far = |by: u32| (a >> by & 255).abs_diff(b >> by & 255);
                    assert!(far(0).max(far(8)).max(far(16)) < 3, "{kind:?} {x} {y}");
                }
            }
        }
    }

    #[test]
    fn every_mark_is_where_it_was_drawn_and_nowhere_else() {
        let white = |_, _| 0xffff_ffff;
        let two = [(40.0, 30.0), (140.0, 90.0)];
        for (kind, on, off) in [
            (Kind::Arrow, (132, 85), (40, 90)),
            (Kind::Frame, (90, 30), (90, 60)),
            (Kind::Pen, (90, 60), (60, 80)),
            (Kind::Cover, (90, 60), (30, 60)),
            (Kind::Number, (30, 30), (70, 30)),
            (Kind::Words, (44, 30), (100, 60)),
        ] {
            let picture = drawn(white, &[mark(kind, &two)]);
            let at = |(x, y)| picture.sample(x, y) & 0xffffff;
            assert_ne!(at(on), 0xffffff, "{kind:?}");
            assert_eq!(at(off), 0xffffff, "{kind:?}");
        }
        // An emoji has its own colours.
        let mut words = mark(Kind::Words, &two);
        (words.text, words.color) = ("😀".into(), 0xffffff);
        let smile = drawn(white, &[words]);
        let yellow = |x, y| {
            let pixel = smile.sample(x, y);
            (pixel >> 16 & 255) > (pixel & 255) + 100
        };
        assert!((0..200).any(|x| (0..120).any(|y| yellow(x, y))));
        // Letters stay readable below a marker.
        let black = drawn(|_, _| 0xff00_0000, &[mark(Kind::Marker, &two)]);
        let light = drawn(white, &[mark(Kind::Marker, &two)]);
        let red = |picture: &Surface| picture.sample(90, 60) >> 8 & 255;
        assert!(red(&light) > red(&black) + 100);
    }

    #[test]
    fn nothing_of_a_covered_part_can_be_read_back() {
        let part = [mark(Kind::Cover, &[(20.4, 10.3), (170.8, 99.6)])];
        let letters = drawn(
            |x, y| {
                if x / 3 % 2 == y / 5 % 2 {
                    !0
                } else {
                    0xff00_0000
                }
            },
            &part,
        );
        let other = drawn(|x, _| if x > 90 { !0 } else { 0xff12_3456 }, &part);
        for y in 10..100 {
            for x in 20..171 {
                assert_eq!(letters.sample(x, y), other.sample(x, y), "{x} {y}");
            }
        }
        assert_ne!(letters.sample(19, 50), other.sample(19, 50));
    }

    #[test]
    fn words_are_dark_on_light_colours() {
        assert_eq!(contrast(0xffc53d), 0x1a1a1a);
        assert_eq!(contrast(0xffffff), 0x1a1a1a);
        assert_eq!(contrast(0xe5484d), 0xffffff);
        assert_eq!(contrast(0x3b82f6), 0xffffff);
    }
}
