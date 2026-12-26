//! Curves of the last minute on an owner-drawn button. The button text holds
//! the current value, so nothing here is only visible as a picture.
use super::*;
use crate::{
    ink,
    surface::Surface,
    theme::{corner, rgb, rgba, shade, size},
    workspace::{
        chrome::{block, label, panel},
        window::Window,
    },
};

/// Unbroken runs of points. Both numbers go from 0 to 1.
pub type Runs = Vec<Vec<(f32, f32)>>;

pub struct Plot {
    pub name: String,
    pub note: String,
    pub value: String,
    /// The values at the lines of the scale, from the upper edge down to zero.
    pub scale: Vec<String>,
    pub runs: Runs,
    /// The value that a point at the upper edge stands for, and its text.
    pub full: f64,
    pub read: fn(&Window, f64) -> String,
    /// The longest names that the upper edge can have at another time. They
    /// always have room, so the curve begins at the same line.
    pub longest: Vec<String>,
    /// Named parts of the time axis without records.
    pub gaps: Vec<Gap>,
}

pub struct Gap {
    /// Both ends go from 0 to 1.
    pub from: f32,
    pub to: f32,
    /// Empty when nothing is known about the reason.
    pub mark: &'static str,
    pub name: &'static str,
    pub length: String,
}

/// The point under the cursor.
pub struct Hint {
    pub plot: usize,
    /// The place on the time axis.
    pub at: f32,
    /// Only one of the charts shows the box.
    pub tip: Option<Tip>,
    /// Below the line of a small chart, while the box is on the wide one.
    pub value: Option<String>,
    /// Where the box stood last.
    pub spot: Rc<Cell<usize>>,
}

#[derive(Debug, PartialEq)]
pub struct Tip {
    pub title: String,
    /// The charts that share the moment.
    pub rows: Vec<(u32, String, String)>,
    /// The row of the chart that shows the box. A low chart has room for no
    /// other.
    pub own: usize,
    /// In place of the values.
    pub note: Option<&'static str>,
}

/// Whether the curve lies `h` pixels high as a line from one edge to the other,
/// also when it is so late. A tenth of a pixel cannot be seen.
fn level(plot: &Plot, h: i32, late: f32) -> bool {
    let [run] = &plot.runs[..] else {
        return false;
    };
    let ends = run.first().zip(run.last());
    let highs = || run.iter().map(|p| p.1.clamp(0.0, 1.0));
    let far = highs().fold(0.0, f32::max) - highs().fold(1.0, f32::min);
    ends.is_some_and(|(a, b)| a.0 <= -late && b.0 >= 1.0) && far * (h as f32) < 0.1
}

/// The height of a curve at a place of the time axis, unless there is a gap.
pub fn height_at(runs: &Runs, at: f32) -> Option<f32> {
    const NEAR: f32 = 1e-5;
    let run = runs.iter().find(|run| {
        let ends = run.first().zip(run.last());
        ends.is_some_and(|(a, b)| (a.0 - NEAR..=b.0 + NEAR).contains(&at))
    })?;
    // It depends on the two points around the place and on their neighbours.
    let next = run.partition_point(|p| p.0 < at);
    ink::height(&run[next.saturating_sub(2)..run.len().min(next + 2)], at)
}

/// The last `long` parts of the axis before `now`, with a point in every half of
/// a pixel.
fn end_of(runs: &Runs, now: f32, (long, half): (f32, f32)) -> Vec<(f32, f32)> {
    let points = (0..=(long / half).ceil() as i32).map(|n| now - n as f32 * half);
    let points = points.map_while(|at| Some((at, height_at(runs, at)?)));
    let mut last: Vec<_> = points.collect();
    last.reverse();
    last
}

/// A run out of sight, as high as the highest point. It gives the end of a curve
/// the colours of the whole fill.
fn high_of(runs: &Runs) -> Vec<(f32, f32)> {
    let high = runs.iter().flatten().map(|p| p.1).fold(0.0, f32::max);
    vec![(-1.0, high), (-0.99, high)]
}

/// A whole that is drawn as one strip of parts.
pub struct Strip {
    pub title: &'static str,
    pub parts: Vec<Part>,
}

pub struct Part {
    pub color: u32,
    pub name: &'static str,
    pub value: String,
    pub size: f64,
}

/// The edges of the parts. Only parts that can be seen have a gap between them.
fn shares(sizes: &[f64], (left, right): (i32, i32), gap: i32) -> Vec<(i32, i32)> {
    let seen = sizes.iter().filter(|s| **s > 0.0).count() as i32;
    let room = f64::from((right - left - gap * (seen - 1).max(0)).max(0));
    let all = sizes.iter().sum::<f64>().max(f64::MIN_POSITIVE);
    let (mut before, mut shift) = (0.0, left);
    let edge = |sum: f64| (sum / all * room).round() as i32;
    let part = |&size: &f64| {
        let from = edge(before) + shift;
        before += size;
        let to = edge(before) + shift;
        if size > 0.0 {
            shift += gap;
        }
        (from, to)
    };
    sizes.iter().map(part).collect()
}

/// Every name starts under its part, or as near to it as the others allow.
fn names(starts: &[i32], widths: &[i32], (left, right): (i32, i32)) -> Vec<(i32, i32)> {
    let count = starts.len() as i32;
    if widths.iter().sum::<i32>() > right - left {
        let edge = |n| left + (right - left) * n / count;
        return (0..count).map(|n| (edge(n), edge(n + 1))).collect();
    }
    let mut end = left;
    let mut cells: Vec<_> = starts
        .iter()
        .zip(widths)
        .map(|(&start, &width)| {
            let from = start.max(end);
            end = from + width;
            (from, end)
        })
        .collect();
    let mut limit = right;
    for (from, to) in cells.iter_mut().rev() {
        let over = (*to - limit).max(0);
        (*from, *to) = (*from - over, *to - over);
        limit = *from;
    }
    cells
}

pub struct Chart {
    /// Said before the value of now where the curve is about a longer time.
    pub now: Option<&'static str>,
    pub hint: RefCell<Option<Hint>>,
    /// How far the curves still stand to the right of their places, as a part of
    /// the time axis. All charts of the last minute share it.
    pub late: Rc<Cell<f32>>,
    pub still: RefCell<Option<Still>>,
    pub color: u32,
    pub plots: Vec<Plot>,
    pub facts: Vec<(String, String)>,
    pub strip: Option<Strip>,
    /// The left and the right end of the time axis.
    pub ends: [String; 2],
    /// The names of the lines between them.
    pub marks: Vec<String>,
    pub look: Look,
}

/// Something that stands around the curves.
#[derive(PartialEq)]
struct Word(RECT, Shape);

#[derive(PartialEq)]
enum Shape {
    /// The diameter of its corners, the fill and the edge.
    Frame(i32, COLORREF, COLORREF),
    Text(String, HFONT, COLORREF, DRAW_TEXT_FORMAT),
    Mark(String, (HFONT, i32), COLORREF, DRAW_TEXT_FORMAT),
    /// The diameter of its corners and its width.
    Ring(i32, i32, COLORREF),
}

impl Word {
    fn draw(&self, dc: HDC) {
        let r = self.0;
        match &self.1 {
            Shape::Frame(diameter, fill, edge) => ink::framed(dc, r, *diameter, *fill, *edge),
            Shape::Text(text, font, color, align) => label(dc, r, text, *font, *color, *align),
            Shape::Mark(glyph, look, color, align) => {
                ink::mark(dc, r, glyph, *look, *color, *align)
            }
            Shape::Ring(diameter, width, color) => ink::ring(dc, r, *diameter, *width, *color),
        }
    }
}

fn meet(a: &RECT, b: &RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

fn both(a: RECT, b: RECT) -> RECT {
    RECT {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

/// Where the words are other ones than before. No two of these places meet.
fn differ(before: &[Word], now: &[Word]) -> Vec<RECT> {
    let gone = before.iter().filter(|word| !now.contains(word));
    let new = now.iter().filter(|word| !before.contains(word));
    let mut places: Vec<RECT> = Vec::new();
    for Word(r, _) in gone.chain(new) {
        let mut place = *r;
        while let Some(n) = places.iter().position(|other| meet(other, &place)) {
            place = both(place, places.swap_remove(n));
        }
        places.push(place);
    }
    places
}

/// The parts of a chart that stay the same while its curves move.
pub struct Still {
    /// What it was drawn for.
    look: [i64; 7],
    /// A new reading has other curves and takes only the picture. Most of the
    /// words are the same.
    old: bool,
    words: Vec<Word>,
    /// Everything but the curves, and the curves below it.
    picture: Surface,
    beds: Vec<Bed>,
    places: Vec<Place>,
}

/// A curve with its scale. It is wider than its place, so that another part of
/// it is shown every time. Right of it are its ends for every place that it has
/// on its way.
struct Bed {
    /// Which of the places it is for.
    place: usize,
    area: RECT,
    /// So many pixels of it are left of the time axis.
    before: i32,
    /// So many rows above the curves stay as they are.
    quiet: i32,
    /// The curves are straight lines, which look the same all the way.
    level: bool,
    /// Where it begins in the picture.
    top: i32,
}

/// The place of one plot and of its curve, if there is room for one.
struct Place {
    cell: RECT,
    look: Option<Look>,
    area: Option<RECT>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// One of the resources side by side, with its icon. The facts stand at its
    /// name.
    Block(char),
    /// All charts of one resource, the facts stand below.
    Page,
    /// Above a table, with more about the device beside it. All curves share
    /// one place, and the second one has this colour.
    Band(u32),
}

/// More facts than this have smaller values.
const FEW: usize = 4;
/// The space around them.
const AIR: i32 = 36;

/// A block this wide says everything in the line of its name.
const LONG: i32 = 560;
/// In a narrower one the name and the value need the whole line.
pub const NARROW: i32 = 280;
/// A lower one keeps its curve and leaves out words.
const LOW: i32 = 110;
/// The first line of its words, and the next ones.
const LINES: (i32, i32) = (26, 19);

/// Where the facts of a card begin, in hundredths of its width. A number that
/// gets longer does not move the next one, unless it needs its place.
fn starts(count: usize) -> &'static [i32] {
    match count {
        0..=1 => &[0],
        2 => &[0, 50],
        // A clock has more digits than a power and a temperature.
        _ => &[0, 40, 70],
    }
}

/// The height of a strip with its title and its names, and in a lower window.
const STRIP: [i32; 2] = [134, 108];

/// As few columns as possible, while every row keeps a readable height, and few
/// holes at the end of the last one. Where there is no room for curves the
/// values alone may stand closer.
fn columns(count: usize, w: i32, h: i32) -> usize {
    let start = match count {
        0..=3 => 1,
        4 => 2,
        5 | 6 | 9 => 3,
        _ => 4,
    };
    let most = (w / 150).max(1) as usize;
    let mut columns = start.min(most);
    let row = |columns| h / (count.div_ceil(columns) as i32);
    while columns < most && row(columns) < 100 {
        columns += 1;
    }
    // A little lower is better than a row with a hole at its end.
    let whole = |c: &usize| count.is_multiple_of(*c) && row(*c) >= 80;
    columns = (start.min(most)..=columns).find(whole).unwrap_or(columns);
    while columns < (w / 64) as usize && row(columns) < 32 {
        columns += 1;
    }
    columns
}

/// So wide is the end of a curve that is drawn for every place on its way. The
/// next one is so far that the lines do not touch.
const END: i32 = 3;
const NEXT: i32 = END + 4;
/// The dot at the end with its ring.
const DOT: i32 = 8;

type Stamp = ((COLORREF, COLORREF, i32), Rc<Surface>);
thread_local! {
    static STAMPS: RefCell<Vec<Stamp>> = const { RefCell::new(Vec::new()) };
}

type Curve<'a> = (&'a Plot, COLORREF);

struct Pen<'a> {
    dc: HDC,
    t: &'a Theme,
    dpi: u32,
    color: COLORREF,
    /// The width of the longest name of a scale, so that the curves of one page
    /// begin at one line.
    scale: i32,
    /// Takes the words that are to be drawn later.
    words: Option<&'a RefCell<Vec<Word>>>,
}

/// The nearest pixel to so many parts of a length.
fn part_of(length: i32, part: i32, all: i32) -> i32 {
    (length * part + all / 2) / all
}

impl Pen<'_> {
    fn px(&self, v: i32) -> i32 {
        pixels(v, self.dpi)
    }

    fn put(&self, r: RECT, shape: Shape) {
        let word = Word(r, shape);
        match self.words {
            Some(words) => words.borrow_mut().push(word),
            None => word.draw(self.dc),
        }
    }

    fn label(&self, r: RECT, text: &str, font: HFONT, color: COLORREF, align: DRAW_TEXT_FORMAT) {
        self.put(r, Shape::Text(text.into(), font, color, align));
    }

    fn mark(
        &self,
        r: RECT,
        glyph: &str,
        look: (HFONT, i32),
        color: COLORREF,
        align: DRAW_TEXT_FORMAT,
    ) {
        self.put(r, Shape::Mark(glyph.into(), look, color, align));
    }

    fn framed(&self, r: RECT, diameter: i32, fill: COLORREF, edge: COLORREF) {
        self.put(r, Shape::Frame(diameter, fill, edge));
    }

    fn block(&self, r: RECT, diameter: i32, color: COLORREF) {
        self.framed(r, diameter, color, color);
    }

    fn muted(&self) -> COLORREF {
        if self.t.contrast {
            self.t.text
        } else {
            self.t.muted
        }
    }

    /// Lines stay visible in high contrast, fills stay the background.
    fn faint(&self, share: u32) -> COLORREF {
        if self.t.contrast {
            // Its background can be white.
            ink::blend(panel(self.t), self.t.text, 128)
        } else {
            ink::blend(panel(self.t), rgb(0xffffff), share)
        }
    }

    /// The same over a curve, which shines through.
    fn veil(&self, share: u32) -> COLORREF {
        self.rule(0xffffff00 | share)
    }

    /// A line of the scale or of the time. It must not look like a curve.
    fn rule(&self, usual: u32) -> COLORREF {
        if self.t.contrast {
            self.faint(0)
        } else {
            rgba(usual)
        }
    }

    fn fill(&self, share: u32) -> COLORREF {
        if self.t.contrast {
            panel(self.t)
        } else {
            self.faint(share)
        }
    }

    /// A dot on a curve with the ring that parts it from the line.
    fn ring(&self) -> COLORREF {
        if self.t.contrast {
            self.t.bg
        } else {
            rgb(0x191919)
        }
    }

    /// The same dot without Direct2D, from a picture that stays.
    fn stamp(&self, x: i32, y: i32) {
        let half = self.px(DOT) / 2;
        let look = (self.color, self.ring(), half);
        let known = STAMPS.with_borrow(|all| {
            let found = all.iter().find(|(l, _)| *l == look);
            found.map(|(_, stamp)| stamp.clone())
        });
        let stamp = known.or_else(|| {
            let paint = |dc| Pen { dc, ..*self }.dot(half, half);
            let stamp = Rc::new(Surface::lifted((2 * half, 2 * half), paint)?);
            STAMPS.with_borrow_mut(|all| all.push((look, stamp.clone())));
            Some(stamp)
        });
        let area = RECT {
            left: x - half,
            top: y - half,
            right: x + half,
            bottom: y + half,
        };
        if !stamp.is_some_and(|stamp| stamp.blend_fit(self.dc, area)) {
            self.dot(x, y);
        }
    }

    fn dot(&self, x: i32, y: i32) {
        let ring = self.ring();
        for (size, color) in [(DOT, ring), (4, self.color)] {
            let half = self.px(size) / 2;
            let dot = RECT {
                left: x - half,
                top: y - half,
                right: x + half,
                bottom: y + half,
            };
            self.block(dot, 2 * half, color);
        }
    }

    /// The same place as in ink::plot.
    fn point(&self, area: RECT, at: f32, height: f32) -> (i32, i32) {
        let (w, h) = (area.right - area.left - 1, area.bottom - area.top - 1);
        let y = h as f32 * (1.0 - height.clamp(0.0, 1.0));
        (
            area.left + (w as f32 * at).round() as i32,
            area.top + y.round() as i32,
        )
    }

    /// The distance from the edge of a card to its words.
    fn pad(&self, r: RECT) -> i32 {
        self.px(if r.bottom - r.top < self.px(LOW) {
            size::GAP - 4
        } else {
            size::INNER - 2
        })
    }

    /// How many lines of words stand over the curve of a card. The curves of one
    /// row stay side by side, whatever is known about their devices.
    fn head(&self, r: RECT, plot: &Plot, look: Look) -> i32 {
        match r.bottom - r.top {
            _ if r.right - r.left >= self.px(LONG) => 1,
            // The parts of one resource have a note, or none of them has.
            _ if look == Look::Page && plot.note.is_empty() => 1,
            high if look == Look::Page && high >= self.px(140) => 2,
            high if high >= self.px(200) => 3,
            high if high >= self.px(140) => 2,
            // Too low for a curve.
            high if high < self.px(72) => 2,
            _ => 1,
        }
    }

    /// A card with its name, its device, a few facts and the value of now. A
    /// resource has its icon and a mark that it opens.
    fn title(&self, r: RECT, plot: &Plot, chart: &Chart, look: Look, hot: bool) {
        let (t, px) = (self.t, |v| self.px(v));
        let (fill, edge) = (t.fill(shade::CARD), t.edge(shade::CARD_EDGE));
        self.framed(r, px(corner::CARD), fill, edge);
        let edge = px(size::INNER);
        let top = r.top + self.pad(r);
        let line = |n: i32| RECT {
            left: r.left + edge,
            right: r.right - edge,
            top: top
                + if n == 0 {
                    0
                } else {
                    px(LINES.0 + (n - 1) * LINES.1)
                },
            bottom: top + px(LINES.0 + n * LINES.1),
        };
        let width = |font, text: &str| ink::measure(font, text).map_or(0, |(w, _)| w + 2);
        let roomy = r.right - r.left >= px(NARROW);
        let mut first = line(0);
        self.label(first, &plot.value, t.figure, t.text, DT_RIGHT);
        first.right -= width(t.figure, &plot.value) + px(12);
        if let Look::Block(icon) = look {
            let mark = icon.encode_utf8(&mut [0; 4]).to_owned();
            let look = (t.symbol, px(16));
            self.mark(first, &mark, look, self.color, DT_LEFT);
            first.left += px(26);
        }
        let name = width(t.heading, &plot.name);
        // The blocks of one row all have the word and the mark, or none of them
        // has.
        if let Some(now) = chart.now.filter(|_| roomy) {
            let wide = width(t.note, now) + px(8);
            if first.right - first.left - name - px(14) >= wide {
                let place = RECT {
                    // The value begins after its own gap.
                    right: first.right + px(12 - 8),
                    ..first
                };
                self.label(place, now, t.note, t.faint, DT_RIGHT);
                first.right -= wide;
            }
        }
        self.label(first, &plot.name, t.heading, t.text, DT_LEFT);
        first.left += name + px(3);
        let opens = matches!(look, Look::Block(_));
        // This answers the mouse where a click opens the resource.
        let sign = if hot && opens { t.text } else { t.faint };
        if opens && roomy {
            let look = (t.small_symbol, px(14));
            let place = RECT {
                right: first.left + px(14),
                ..first
            };
            self.mark(place, "\u{e76c}", look, sign, DT_LEFT);
            first.left += px(14);
        }
        first.left += px(size::GAP);
        let lines = self.head(r, plot, look);
        // Facts that do not fit are left out whole, but first all of them stand a
        // little closer.
        let row = |mut place: RECT, words: Vec<(&str, HFONT, COLORREF)>| {
            let all: i32 = words.iter().map(|w| width(w.1, w.0)).sum();
            let gaps = (words.len() as i32 - 1).max(1);
            let gap = (place.right - place.left - all) / gaps;
            let gap = gap.clamp(px(8), px(size::INNER));
            for (n, (text, font, color)) in words.into_iter().enumerate() {
                let wide = width(font, text);
                if n > 0 && place.left + wide > place.right {
                    break;
                }
                self.label(place, text, font, color, DT_LEFT);
                place.left += wide + gap;
            }
        };
        let note = (!plot.note.is_empty()).then_some((&*plot.note, t.note, sign));
        // The page of one resource has them below its charts.
        let facts = match look {
            Look::Block(_) => &chart.facts[..],
            _ => &[],
        };
        let facts: Vec<_> = facts.iter().map(fact_text).collect();
        let starts = starts(facts.len());
        let facts = facts.iter().map(|text| (&**text, t.small, self.muted()));
        match lines {
            1 if r.right - r.left >= px(LONG) => {
                row(first, note.into_iter().chain(facts).collect())
            }
            1 => {}
            _ => {
                row(line(1), note.into_iter().collect());
                let mut place = line(2);
                let (start, wide) = (place.left, place.right - place.left);
                let starts = starts.iter().filter(|_| lines > 2);
                for (part, (text, font, color)) in starts.zip(facts) {
                    place.left = place.left.max(start + wide * part / 100);
                    self.label(place, text, font, color, DT_LEFT);
                    place.left += width(font, text) + px(8);
                }
            }
        }
    }

    /// The lines of the scale in quarters: all of them on a large chart, only
    /// some beside its neighbours or in a low place.
    fn step(&self, area: RECT, wide: bool) -> usize {
        match area.bottom - area.top {
            high if high >= self.px(150) && wide => 1,
            high if high >= self.px(60) => 2,
            _ => 4,
        }
    }

    /// The lines of the scale in this part of a drawing: how far down each one
    /// is and how light.
    fn levels(&self, high: i32, wide: bool, look: Option<Look>) -> Vec<(i32, COLORREF)> {
        let at = |quarter: usize| part_of(high - 1, quarter as i32, 4);
        let quarters = 0..=4_usize;
        match look {
            None => (1..4).map(|n| (high * n / 4, self.faint(16))).collect(),
            Some(Look::Band(_)) => {
                let share = |quarter| if quarter == 4 { 35 } else { 14 };
                let line = |quarter| (at(quarter), self.faint(share(quarter)));
                quarters.map(line).collect()
            }
            Some(_) => {
                let share = |quarter| match quarter {
                    4 => shade::WINDOW_EDGE,
                    _ => shade::LINE,
                };
                let line = |quarter| (at(quarter), self.rule(share(quarter)));
                let place = RECT {
                    bottom: high,
                    ..Default::default()
                };
                quarters.step_by(self.step(place, wide)).map(line).collect()
            }
        }
    }

    /// The curves of one place with their scale in `r`, which can be wider than
    /// the chart. The time axis begins `start` pixels from its left edge and has
    /// the length of the chart. A curve that has a height at `now` ends there.
    fn bed(
        &self,
        r: RECT,
        (start, length): (i32, i32),
        curves: &[Curve],
        place: &Place,
        now: Option<f32>,
    ) {
        let wide = place.cell.right - place.cell.left >= self.px(LONG);
        for (y, color) in self.levels(r.bottom - r.top, wide, place.look) {
            let rule = RECT {
                top: r.top + y,
                bottom: r.top + y + 1,
                ..r
            };
            self.block(rule, 0, color);
        }
        let axis = RECT {
            left: r.left + start,
            right: r.left + start + length,
            ..r
        };
        // The end of a late curve has none.
        let first = curves.iter().take(usize::from(now.is_none()));
        for gap in first.flat_map(|(plot, _)| &plot.gaps) {
            self.gap(axis, gap);
        }
        let width = self.px(15) as f32 / 10.0;
        for (plot, color) in curves {
            let now = now.filter(|&now| height_at(&plot.runs, now).is_some());
            let end = now.map(|now| {
                let half = 0.5 / (length - 1).max(1) as f32;
                let long = 2.0 * half * (r.right - r.left + self.px(2)) as f32;
                vec![high_of(&plot.runs), end_of(&plot.runs, now, (long, half))]
            });
            let runs = end.as_ref().unwrap_or(&plot.runs);
            ink::plot(self.dc, r, (start, length), runs, *color, width);
        }
    }

    /// The ends of the curves for so many places on their way, side by side in
    /// `r`. As one shape they cost Direct2D little more than a single one. False
    /// when a curve has a gap there.
    fn ends(&self, r: RECT, length: i32, count: i32, curves: &[Curve], place: &Place) -> bool {
        let last = (length - 1).max(1) as f32;
        let ways = || (0..count).map(|behind| (behind, 1.0 - behind as f32 / last));
        let known = |(plot, _): &Curve| ways().all(|(_, now)| height_at(&plot.runs, now).is_some());
        if !curves.iter().all(known) {
            return false;
        }
        self.bed(r, (0, 0), &[], place, None);
        let (wide, next) = (self.px(END), self.px(NEXT));
        let across = r.right - r.left;
        let long = (wide + self.px(1)) as f32 / last;
        let width = self.px(15) as f32 / 10.0;
        for (plot, color) in curves {
            let ends = ways().map(|(behind, now)| {
                // Each one stops in the last column of its place.
                let edge = (behind * next + wide - 1) as f32;
                let end = end_of(&plot.runs, now, (long, 0.5 / last));
                let place = |(at, high)| ((edge + (at - now) * last) / (across - 1) as f32, high);
                end.into_iter().map(place).collect()
            });
            let runs: Runs = [high_of(&plot.runs)].into_iter().chain(ends).collect();
            ink::plot(self.dc, r, (0, across), &runs, *color, width);
        }
        true
    }

    /// The lines of the time, which stay in their places over a moving curve.
    fn rules(&self, area: RECT, place: &Place, marks: usize) -> (Vec<RECT>, COLORREF) {
        let length = area.right - area.left;
        let count = marks as i32 + 1;
        let wide = place.cell.right - place.cell.left >= self.px(LONG);
        let at = |n| part_of(length - 1, n, count);
        let (lines, color): (Vec<i32>, _) = match place.look {
            None => ((1..6).map(|n| length * n / 6).collect(), self.veil(16)),
            Some(Look::Band(_)) => ((0..=count).map(at).collect(), self.veil(15)),
            Some(_) if wide => ((1..count).map(at).collect(), self.rule(shade::HOVER)),
            Some(_) => (Vec::new(), self.veil(0)),
        };
        let rule = |x| RECT {
            left: area.left + x,
            right: area.left + x + 1,
            ..area
        };
        (lines.into_iter().map(rule).collect(), color)
    }

    /// The dots where the curves have reached the present.
    fn dots(
        &self,
        area: RECT,
        curves: &[Curve],
        place: &Place,
        now: f32,
    ) -> Vec<(i32, i32, COLORREF)> {
        let shown = curves.iter().filter(|_| place.look.is_some());
        let dots = shown.filter_map(|&(plot, color)| {
            let last = plot.runs.last()?.last()?;
            let height = height_at(&plot.runs, now).filter(|_| last.0 > 0.99)?;
            let (x, y) = self.point(area, 1.0, height);
            Some((x, y, color))
        });
        dots.collect()
    }

    /// The names of the scale and of the time beside the curve of a card. A
    /// narrow one names only the ends of the time.
    fn curve(&self, r: RECT, plot: &Plot, look: Look, ends: &[String; 2], marks: &[String]) {
        let px = |v| self.px(v);
        let wide = r.right - r.left >= px(LONG);
        let marks = if wide { marks } else { &[] };
        let area = self.field(r, plot, Some(look));
        if area.bottom - area.top < px(20) || area.right <= area.left {
            return;
        }
        let height = area.bottom - area.top - 1;
        for quarter in (0..=4).step_by(self.step(area, wide)) {
            let y = area.top + part_of(height, quarter as i32, 4);
            let Some(text) = plot.scale.get(quarter) else {
                continue;
            };
            let name = RECT {
                left: r.left,
                right: area.left - px(10),
                top: y - px(9),
                bottom: y + px(9),
            };
            self.label(name, text, self.t.tiny, self.t.faint, DT_RIGHT);
        }
        if !self.low(r) {
            self.times(area, ends, marks, 6);
        }
    }

    /// The part of a chart that holds the curve.
    fn field(&self, r: RECT, plot: &Plot, look: Option<Look>) -> RECT {
        let px = |v| self.px(v);
        let Some(look) = look else {
            let note = if plot.note.is_empty() { 0 } else { px(16) };
            return RECT {
                left: r.left + px(12),
                right: r.right - px(12),
                top: r.top + px(42) + note,
                bottom: r.bottom - px(13),
            };
        };
        if !matches!(look, Look::Band(_)) {
            let lines = self.head(r, plot, look);
            let words = self.pad(r) + px(LINES.0 + (lines - 1) * LINES.1);
            return RECT {
                left: r.left + px(size::INNER) + self.scale + 2 + px(10),
                top: r.top + words + px(if self.low(r) { 6 } else { size::GAP }),
                right: r.right - px(size::INNER),
                bottom: r.bottom - self.pad(r) - if self.low(r) { 0 } else { px(18) },
            };
        }
        RECT {
            left: r.left + px(43).max(self.scale + px(12)),
            top: r.top + px(38),
            right: r.right - px(6),
            bottom: r.bottom - px(31),
        }
    }

    /// In a low place the curve is worth more than the names of its time axis.
    fn low(&self, r: RECT) -> bool {
        r.bottom - r.top < self.px(150)
    }

    /// A line at the time of the cursor, a dot on every curve and the values.
    fn hint(
        &self,
        r: RECT,
        (cell, area): (RECT, RECT),
        curves: &[Curve],
        (hint, late): (&Hint, f32),
    ) {
        let px = |v| self.px(v);
        let tint = |color, share| {
            if self.t.contrast {
                self.t.text
            } else {
                ink::blend(panel(self.t), rgb(color), share)
            }
        };
        let at = (hint.at + late).clamp(0.0, 1.0);
        let (x, _) = self.point(area, at, 0.0);
        let line = RECT {
            left: x,
            right: x + 1,
            ..area
        };
        self.block(line, 0, tint(0xc7c7c7, 153));
        for &(plot, color) in curves {
            if let Some(height) = height_at(&plot.runs, hint.at) {
                let (x, y) = self.point(area, at, height);
                Pen { color, ..*self }.dot(x, y);
            }
        }
        let (small, strong) = (self.t.small, self.t.caption);
        let width = |font, text: &str| ink::measure(font, text).map_or(0, |(w, _)| w + 2);
        // The names of the time axis give way, the curve stays free.
        if let Some(value) = hint.value.as_ref().filter(|_| !self.low(cell)) {
            let wide = width(strong, value) + px(18);
            let (from, to) = (cell.left + px(8), cell.right - px(8) - wide);
            let left = (x - wide / 2).min(to).max(from);
            let tile = RECT {
                left,
                right: left + wide,
                top: area.bottom + px(4),
                bottom: area.bottom + px(26),
            };
            let row = RECT {
                left: area.left - px(2),
                right: area.right + px(2),
                ..tile
            };
            self.block(row, 0, self.fill(shade::CARD & 255));
            self.plate(tile, px(11));
            self.label(tile, value, strong, self.t.text, DT_CENTER);
        }
        let Some(tip) = &hint.tip else { return };
        let all = px(45 + 22 * tip.rows.len() as i32) <= r.bottom - r.top;
        let own = tip.rows.get(tip.own).map(std::slice::from_ref);
        let shown = if all {
            &tip.rows[..]
        } else {
            own.unwrap_or_default()
        };
        let wide = shown
            .iter()
            .map(|(_, name, value)| px(13 + 24) + width(small, name) + width(strong, value))
            .chain([width(strong, &tip.title)])
            .chain(tip.note.map(|note| width(small, note)))
            .fold(px(139 - 26), i32::max)
            + px(26);
        let lines = shown.len() + usize::from(tip.note.is_some());
        let high = px(45 + 22 * lines as i32);
        let spots = self.spots(r, area, x, (wide, high));
        let last = hint.spot.get();
        // It stays where it is until another place hides clearly less.
        let hidden = |n: usize| spots[n].map(|tile| self.hidden(tile, area, curves));
        let found = (0..spots.len())
            .filter_map(|n| Some((hidden(n)? + i32::from(n != last), n != last, n)));
        let Some((.., n)) = found.min() else { return };
        let Some(tile) = spots[n] else { return };
        hint.spot.set(n);
        self.plate(tile, px(20));
        let (left, top) = (tile.left, tile.top);
        let line = |middle: i32| RECT {
            left: left + px(13),
            right: tile.right - px(13),
            top: top + px(middle - 11),
            bottom: top + px(middle + 11),
        };
        self.label(line(18), &tip.title, strong, self.t.text, DT_LEFT);
        if let Some(note) = tip.note {
            self.label(line(44), note, small, self.muted(), DT_LEFT);
        }
        for (n, (color, name, value)) in shown.iter().enumerate() {
            let row = line(44 + 22 * n as i32);
            let middle = (row.top + row.bottom) / 2;
            let dot = RECT {
                right: row.left + px(6),
                top: middle - px(3),
                bottom: middle - px(3) + px(6),
                ..row
            };
            // The curves of one place differ in high contrast as well.
            let own = curves.get(n).filter(|_| self.t.contrast);
            let color = own.map_or(tint(*color, 255), |curve| curve.1);
            self.block(dot, px(6), color);
            let name_area = RECT {
                left: row.left + px(13),
                ..row
            };
            let quiet = tint(0xc0c0c0, 255);
            self.label(name_area, name, small, quiet, DT_LEFT);
            self.label(row, value, strong, self.t.text, DT_RIGHT);
        }
    }

    /// The ground of the values at a point.
    fn plate(&self, tile: RECT, diameter: i32) {
        let (fill, border) = if self.t.contrast {
            (self.t.bg, self.t.text)
        } else {
            (rgb(0x2c2c2c), ink::blend(rgb(0x2c2c2c), self.t.text, 39))
        };
        self.framed(tile, diameter, fill, border);
    }

    /// The places of a box beside the line at `x`, the best one first and none
    /// of them outside of `r`: on the side of the past and on the other one,
    /// high and low. Over a peak it moves up to the title. Where the chart is not
    /// much wider than the box, it goes above or below the whole curve.
    fn spots(&self, r: RECT, area: RECT, x: i32, (wide, high): (i32, i32)) -> [Option<RECT>; 9] {
        let (gap, air) = (self.px(13), self.px(12));
        let tile = |left: i32, top: i32| RECT {
            left,
            top,
            right: left + wide,
            bottom: top + high,
        };
        let within = |v: i32, from: i32, to: i32| v.min(to).max(from);
        let room = area.right - area.left > 2 * wide;
        let middle = within(x - wide / 2, r.left, r.right - wide);
        let outside = |top: i32| {
            let fits = !room && top >= r.top && top + high <= r.bottom;
            fits.then(|| tile(middle, top))
        };
        let past = Some(x - gap - wide).filter(|&v| v >= if room { area.left } else { r.left });
        let next = Some(x + gap).filter(|&v| v + wide <= r.right);
        let up = within(area.top + air, r.top, r.bottom - high);
        let down = Some(area.bottom - air - high).filter(|&v| v > up);
        let beside = |left: Option<i32>, top: Option<i32>| Some(tile(left?, top?));
        // A chart as narrow as the box has no place beside the line.
        let over = past.or(next).is_none();
        [
            outside(area.top - air / 2 - high),
            outside(area.bottom + air / 2),
            beside(past, Some(up)),
            beside(next, Some(up)),
            beside(past, down),
            beside(next, down),
            beside(past, Some(r.top)),
            beside(next, Some(r.top)),
            over.then(|| tile(within(x + gap, r.left, r.right - wide), up)),
        ]
    }

    /// How much of the curves lies under a box, in eighths of its width.
    fn hidden(&self, tile: RECT, area: RECT, curves: &[Curve]) -> i32 {
        let step = self.px(4).max(1);
        let last = (area.right - area.left - 1).max(1) as f32;
        let near = tile.top - step..tile.bottom + step;
        let across = tile.left.max(area.left)..tile.right.min(area.right);
        let mut under = 0;
        for (plot, _) in curves {
            for x in across.clone().step_by(step as usize) {
                let at = (x - area.left) as f32 / last;
                let high = height_at(&plot.runs, at).map(|h| self.point(area, at, h).1);
                under += i32::from(high.is_some_and(|y| near.contains(&y)));
            }
        }
        let all = ((tile.right - tile.left) / step).max(1);
        (under * 8 + all - 1) / all
    }

    /// Over the curves stands what each one is, with its value now, so the
    /// numbers need no other place.
    fn legend(&self, r: RECT, curves: &[Curve]) {
        let px = |v| self.px(v);
        let width = |font, text: &str| ink::measure(font, text).map_or(0, |(w, _)| w + 2);
        // The next name stays in its place while the numbers change.
        let words = |plot: &Plot| {
            let value = width(self.t.strong, &plot.value).max(px(76));
            (width(self.t.note, &plot.name), value)
        };
        let mut left = r.left;
        for (plot, color) in curves {
            let line = |left: i32, wide: i32| RECT {
                left,
                right: (left + wide).min(r.right),
                top: r.top + px(4),
                bottom: r.top + px(26),
            };
            let middle = r.top + px(15);
            let sign = RECT {
                left,
                right: left + px(12),
                top: middle - px(1),
                bottom: middle - px(1) + px(3),
            };
            self.block(sign, px(3), *color);
            left += px(19);
            let (wide, value) = words(plot);
            let name = line(left, wide);
            self.label(name, &plot.name, self.t.note, self.muted(), DT_LEFT);
            left += wide + px(7);
            let now = line(left, value);
            self.label(now, &plot.value, self.t.strong, self.t.text, DT_LEFT);
            left += value + px(20);
        }
    }

    /// The words of the chart above a table.
    fn wide(&self, r: RECT, curves: &[Curve], look: Look, ends: &[String; 2], marks: &[String]) {
        let px = |v| self.px(v);
        let Some(&(plot, _)) = curves.first() else {
            return;
        };
        let area = self.field(r, plot, Some(look));
        self.legend(r, curves);
        if area.bottom - area.top < px(20) || area.right <= area.left {
            return;
        }
        // Without room for all of them the upper edge and zero are enough.
        let every = if area.bottom - area.top >= px(90) {
            1
        } else {
            plot.scale.len().saturating_sub(1).max(1)
        };
        let last = plot.scale.len().saturating_sub(1).max(1) as i32;
        let height = area.bottom - area.top - 1;
        let scale = (0..).zip(&plot.scale).step_by(every);
        let scale = scale.map(|(n, text)| (text, area.top + part_of(height, n, last)));
        for (text, y) in scale {
            let scale = RECT {
                left: r.left,
                right: area.left - px(12),
                top: y - px(9),
                bottom: y + px(9),
            };
            self.label(scale, text, self.t.hint, self.t.faint, DT_RIGHT);
        }
        if !self.low(r) {
            self.times(area, ends, marks, 11);
        }
    }

    /// The names of the time axis, so far below it.
    fn times(&self, area: RECT, ends: &[String; 2], marks: &[String], gap: i32) {
        let px = |v| self.px(v);
        let count = marks.len() as i32 + 1;
        let mark = |n| area.left + part_of(area.right - area.left - 1, n, count);
        let below = RECT {
            top: area.bottom + px(gap),
            bottom: area.bottom + px(gap + 18),
            ..area
        };
        let width = |text: &str| ink::measure(self.t.hint, text).map_or(0, |(w, _)| w + 2);
        let mut ends = ends.each_ref().map(String::as_str);
        if width(ends[0]) + width(ends[1]) + px(size::SECTION) > area.right - area.left {
            // The day is enough without the time after it.
            ends = ends.map(|text| text.split(',').next().unwrap_or(text));
        }
        for (text, align) in ends.into_iter().zip([DT_LEFT, DT_RIGHT]) {
            self.label(below, text, self.t.hint, self.muted(), align);
        }
        // Where the names would touch, the ends are enough.
        let mut free = area.left + width(ends[0]) + px(12);
        let limit = area.right - width(ends[1]) - px(12);
        for (n, text) in (1..).zip(marks) {
            let half = width(text) / 2;
            let x = mark(n);
            if x - half < free || x + half > limit {
                continue;
            }
            free = x + half + px(12);
            let name = RECT {
                left: x - half + 1,
                right: x + half + 3,
                ..below
            };
            self.label(name, text, self.t.hint, self.muted(), DT_LEFT);
        }
    }

    /// A time without records. Only one with room for its name is marked, a
    /// frame around each of many short ones would hide the curve.
    fn gap(&self, area: RECT, gap: &Gap) {
        let px = |v| self.px(v);
        let x = |at: f32| area.left + ((area.right - area.left - 1) as f32 * at).round() as i32;
        let band = RECT {
            left: x(gap.from),
            right: x(gap.to),
            ..area
        };
        let width = |font, text: &str| ink::measure(font, text).map_or(0, |(w, _)| w);
        let wide = width(self.t.strong, gap.name).max(width(self.t.note, &gap.length));
        if band.right - band.left < wide + px(16) || band.bottom - band.top < px(56) {
            return;
        }
        self.block(band, 0, self.fill(4));
        for left in [band.left, band.right] {
            let edge = RECT {
                left,
                right: left + 1,
                ..band
            };
            self.block(edge, 0, self.faint(30));
        }
        let middle = (band.top + band.bottom) / 2;
        let line = |top: i32, bottom: i32| RECT {
            top: middle + px(top),
            bottom: middle + px(bottom),
            ..band
        };
        let signed = !gap.mark.is_empty() && band.bottom - band.top >= px(96);
        let down = if signed { 15 } else { 0 };
        let mark = (gap.mark, line(-34, -14), self.t.symbol, self.muted());
        let name = (
            gap.name,
            line(down - 21, down - 1),
            self.t.strong,
            self.t.soft,
        );
        let length = (
            &*gap.length,
            line(down + 1, down + 21),
            self.t.note,
            self.muted(),
        );
        for (text, place, font, color) in
            [mark, name, length].into_iter().skip(usize::from(!signed))
        {
            self.label(place, text, font, color, DT_CENTER);
        }
    }

    fn small(&self, r: RECT, plot: &Plot) {
        let px = |v| self.px(v);
        let (fill, edge) = (self.t.fill(shade::CARD), self.t.edge(shade::CARD_EDGE));
        self.framed(r, px(corner::FIELD), fill, edge);
        // Without a curve the words stand in the middle.
        let top = px(10).min((r.bottom - r.top - px(20)) / 2);
        let line = RECT {
            left: r.left + px(13),
            right: r.right - px(13),
            top: r.top + top,
            bottom: r.top + top + px(20),
        };
        let value = self.t.value;
        self.label(line, &plot.value, value, self.t.text, DT_RIGHT);
        let used = ink::measure(value, &plot.value).map_or(0, |(w, _)| w);
        let name = RECT {
            right: line.right - used - px(8),
            ..line
        };
        // The number of a processor is the end of its name, so a part of the
        // name says nothing.
        let wide = ink::measure(self.t.small, &plot.name).map_or(0, |(w, _)| w);
        if wide <= name.right - name.left || top == px(10) {
            self.label(name, &plot.name, self.t.small, self.muted(), DT_LEFT);
        }
        if !plot.note.is_empty() {
            let note = RECT {
                top: line.bottom - px(2),
                bottom: line.bottom + px(16),
                ..line
            };
            self.label(note, &plot.note, self.t.hint, self.t.faint, DT_LEFT);
        }
    }

    /// The parts of a whole with their names, in the lowest part of the place.
    fn strip(&self, r: RECT, strip: &Strip, height: i32) {
        let px = |v| self.px(v);
        let top = r.bottom - height;
        let [head, bar, end, names_at] = if height == px(STRIP[0]) {
            [37, 58, 88, 111]
        } else {
            [22, 38, 62, 84]
        };
        let title = RECT {
            top: top + px(head - 11),
            bottom: top + px(head + 11),
            ..r
        };
        self.label(title, strip.title, self.t.bold, self.t.text, DT_LEFT);
        let sizes: Vec<_> = strip.parts.iter().map(|p| p.size).collect();
        let places = shares(&sizes, (r.left, r.right), px(2));
        let fill = |n: usize| match n {
            _ if !self.t.contrast => rgb(strip.parts[n].color),
            0 => self.t.text,
            1 => ink::blend(self.t.bg, self.t.text, 128),
            _ => self.t.bg,
        };
        for (n, &(left, right)) in places.iter().enumerate() {
            let part = RECT {
                left,
                right,
                top: top + px(bar),
                bottom: top + px(end),
            };
            let edge = if self.t.contrast {
                self.t.text
            } else {
                fill(n)
            };
            self.framed(part, px(12), fill(n), edge);
        }
        let text = |p: &Part| format!("{}   {}", p.name, p.value);
        let width = |p: &Part| ink::measure(self.t.note, &text(p)).map_or(0, |(w, _)| w + 2);
        let widths: Vec<_> = strip
            .parts
            .iter()
            .map(|p| px(18) + width(p) + px(16))
            .collect();
        let starts: Vec<_> = places.iter().map(|p| p.0).collect();
        let cells = names(&starts, &widths, (r.left, r.right));
        for (n, ((left, right), part)) in cells.into_iter().zip(&strip.parts).enumerate() {
            let line = RECT {
                left,
                right,
                top: top + px(names_at - 11),
                bottom: top + px(names_at + 11),
            };
            let middle = (line.top + line.bottom) / 2;
            let dot = RECT {
                left,
                right: left + px(7),
                top: middle - px(3),
                bottom: middle - px(3) + px(7),
            };
            let edge = if self.t.contrast {
                self.t.text
            } else {
                fill(n)
            };
            self.framed(dot, px(7), fill(n), edge);
            let name = RECT {
                left: left + px(16),
                ..line
            };
            let color = if self.t.contrast {
                self.t.text
            } else {
                self.t.soft
            };
            self.label(name, &text(part), self.t.note, color, DT_LEFT);
        }
    }

    /// Values under their names below the charts, as many rows as there is room
    /// for.
    fn facts(&self, r: RECT, facts: &[(String, String)], height: i32) {
        let px = |v| self.px(v);
        let (top, w) = (r.bottom - height, r.right - r.left);
        let line = |left: i32, right: i32, middle: i32| RECT {
            left,
            right,
            top: middle - px(14),
            bottom: middle + px(14),
        };
        let (columns, row) = self.fact_grid(r, facts.len());
        let rows = facts.len().div_ceil(columns as usize) as i32;
        let air = height - rows * px(row);
        let first = top + px(if air >= px(AIR) { 30 } else { 16 });
        let (font, down, end) = if facts.len() > FEW {
            (self.t.heading, 22, 34)
        } else {
            (self.t.page, 37, 40)
        };
        let step = (w + px(16)) / columns;
        for (n, (name, value)) in (0..).zip(facts) {
            let left = r.left + n % columns * step;
            let middle = first + n / columns * px(row);
            if middle + px(end) > r.bottom {
                break;
            }
            let cell = line(left, left + step - px(16), middle);
            self.label(cell, name, self.t.note, self.t.faint, DT_LEFT);
            let cell = line(left, left + step - px(16), middle + px(down));
            self.label(cell, value, font, self.t.text, DT_LEFT);
        }
    }

    /// The columns of the facts and the height of a row.
    fn fact_grid(&self, r: RECT, count: usize) -> (i32, i32) {
        let columns = ((r.right - r.left) / self.px(140)).clamp(1, 4);
        (columns, if count > FEW { 56 } else { 60 })
    }

    /// The heights of the strip and of the facts. A chart keeps its curve, the
    /// facts at the end give way first. The first row of them always stays.
    fn below(&self, r: RECT, count: usize, strip: bool) -> (i32, i32) {
        if count == 0 {
            return (0, 0);
        }
        let (columns, row) = self.fact_grid(r, count);
        let rows = count.div_ceil(columns as usize) as i32;
        let (row, height) = (self.px(row), r.bottom - r.top);
        let room = height - self.px(180);
        let air = self.px(AIR);
        let strips = STRIP.map(|v| if strip { self.px(v) } else { 0 });
        if strips[0] + rows * row + air <= room {
            return (strips[0], rows * row + air);
        }
        let strip = if strips[1] + rows * row <= room {
            strips[1]
        } else {
            0
        };
        (strip, rows.min((room / row).max(1)) * row)
    }
}

impl Chart {
    pub(super) fn paint(&self, info: &DRAWITEMSTRUCT, t: &Theme, dpi: u32, hot: bool, focus: bool) {
        let r = info.rcItem;
        let (w, h) = (r.right, r.bottom);
        let moving = self.late.get() > 0.0 || self.still.borrow().is_some();
        if moving && self.moved(info.hDC, r, (t, dpi), hot, focus) {
            return;
        }
        crate::surface::unseen(info.hDC, (w, h), |dc| {
            ink::together(dc, r, || self.compose(dc, r, t, dpi, hot, focus));
        });
    }

    /// The next reading of the same chart. Its pictures have the same sizes.
    pub(super) fn follow(&self, last: &Self) {
        if self.late.get() > 0.0
            && let Some(mut still) = last.still.take()
        {
            still.old = true;
            self.still.replace(Some(still));
        }
    }

    /// The part of the time axis that the curves go until one of them stands on
    /// another pixel.
    pub(super) fn step(&self) -> Option<f32> {
        let late = self.late.get();
        let still = self.still.borrow();
        // The point under the mouse goes on along a line, too.
        let hint = self.hint.borrow().is_some();
        let moving = still.as_ref()?.beds.iter().filter(|bed| hint || !bed.level);
        let steps = moving.filter_map(|bed| {
            let last = (bed.area.right - bed.area.left - 1).max(1) as f32;
            let to = (last * late).round() - 0.5;
            (to > 0.0).then_some(late - to / last)
        });
        steps.reduce(f32::min)
    }

    fn compose(&self, dc: HDC, r: RECT, t: &Theme, dpi: u32, hot: bool, focus: bool) {
        let pen = self.pen(dc, t, dpi);
        let places = self.back(&pen, r, hot, focus);
        for (n, place) in places.iter().enumerate() {
            if let Some(area) = place.area {
                let length = area.right - area.left;
                let start = self.behind(length);
                let all = RECT {
                    right: self.end(&pen, area).left,
                    ..area
                };
                pen.bed(all, (start, length), &self.curves(&pen, n), place, None);
            }
        }
        self.front(&pen, &places);
        self.told(&pen, r, &places);
    }

    /// The curves that share a place, each with its colour.
    fn curves(&self, pen: &Pen, n: usize) -> Vec<Curve<'_>> {
        let color = |n| match n {
            0 => pen.color,
            _ if pen.t.contrast => pen.t.selected,
            _ => rgb(self.color_of(n)),
        };
        if self.together() {
            let plots = self.plots.iter().enumerate();
            return plots.map(|(n, plot)| (plot, color(n))).collect();
        }
        let own = self.plots.get(n).map(|plot| (plot, pen.color));
        own.into_iter().collect()
    }

    /// All curves are in one place, so a moment belongs to every one of them.
    pub fn together(&self) -> bool {
        matches!(self.look, Look::Band(_))
    }

    pub fn color_of(&self, plot: usize) -> u32 {
        match self.look {
            Look::Band(second) if plot > 0 => second,
            _ => self.color,
        }
    }

    /// So many pixels are the curves to the right of their places.
    fn behind(&self, length: i32) -> i32 {
        ((length - 1) as f32 * self.late.get()).round() as i32
    }

    /// The place on the time axis that is at its right edge. The curves move by
    /// whole pixels, and so do their ends.
    fn now(&self, length: i32) -> f32 {
        1.0 - self.behind(length) as f32 / (length - 1).max(1) as f32
    }

    /// The last pixels of a place where the curve is late. A steep one would go
    /// on beside its dot there, so it is drawn to the dot every time.
    fn end(&self, pen: &Pen, area: RECT) -> RECT {
        let late = self.late.get() > 0.0;
        RECT {
            left: area.right - if late { pen.px(END) } else { 0 },
            ..area
        }
    }

    fn places(&self, pen: &Pen, r: RECT) -> Vec<Place> {
        let cells = self.cells(pen, r).into_iter().zip(&self.plots);
        let places = cells.map(|((cell, look), plot)| {
            let area = pen.field(cell, plot, look);
            let least = pen.px(if look.is_some() { 20 } else { 12 });
            let room = area.bottom - area.top >= least && area.right > area.left;
            let area = room.then_some(area);
            Place { cell, look, area }
        });
        places.collect()
    }

    /// Everything but the curves.
    fn back(&self, pen: &Pen, r: RECT, hot: bool, focus: bool) -> Vec<Place> {
        let t = pen.t;
        pen.block(r, 0, panel(t));
        let round = if let Look::Block(_) = self.look {
            corner::CARD
        } else {
            let mut under = inner(pen, r);
            let (strip, facts) = self.below(pen, under);
            pen.facts(under, &self.facts, facts);
            under.bottom -= facts;
            if let Some(parts) = self.strip.as_ref().filter(|_| strip > 0) {
                pen.strip(under, parts, strip);
            }
            corner::BUTTON
        };
        // Over the curve a click does something else than on the name.
        let over = hot && self.hint.borrow().is_none();
        let places = self.places(pen, r);
        for (&Place { cell, look, .. }, plot) in places.iter().zip(&self.plots) {
            match look {
                Some(look @ Look::Band(_)) => {
                    let curves = self.curves(pen, 0);
                    pen.wide(cell, &curves, look, &self.ends, &self.marks);
                }
                Some(look) => {
                    pen.title(cell, plot, self, look, over);
                    pen.curve(cell, plot, look, &self.ends, &self.marks);
                }
                None => pen.small(cell, plot),
            }
        }
        if focus {
            pen.put(r, Shape::Ring(pen.px(round), pen.px(2), t.accent));
        }
        places
    }

    /// What stands over the curves.
    fn front(&self, pen: &Pen, places: &[Place]) {
        for (n, place) in places.iter().enumerate() {
            if let Some(area) = place.area {
                let curves = self.curves(pen, n);
                let length = area.right - area.left;
                let (end, now) = (self.end(pen, area), self.now(length));
                if end.left < end.right {
                    let start = area.left - end.left + self.behind(length);
                    pen.bed(end, (start, length), &curves, place, Some(now));
                }
                let (rules, color) = pen.rules(area, place, self.marks.len());
                for rule in rules {
                    block(pen.dc, rule, 0, color);
                }
                for (x, y, color) in pen.dots(area, &curves, place, now) {
                    Pen { color, ..*pen }.dot(x, y);
                }
            }
        }
    }

    /// The point under the mouse.
    fn told(&self, pen: &Pen, r: RECT, places: &[Place]) {
        let late = self.late.get();
        if let Some(hint) = &*self.hint.borrow()
            && let Some(place) = places.get(hint.plot)
            && let Some(area) = place.area
        {
            let curves = self.curves(pen, hint.plot);
            pen.hint(inner(pen, r), (place.cell, area), &curves, (hint, late));
        }
    }

    /// Only the curves change their places, the rest is drawn once for every
    /// reading. False when the pictures cannot be made.
    fn moved(&self, to: HDC, r: RECT, (t, dpi): (&Theme, u32), hot: bool, focus: bool) -> bool {
        let look = [
            r.right.into(),
            r.bottom.into(),
            dpi.into(),
            hot.into(),
            (hot && self.hint.borrow().is_some()).into(),
            focus.into(),
            i64::from(t.accent.0) << 1 | i64::from(t.contrast),
        ];
        let mut still = self.still.borrow_mut();
        let same = |s: &Still| !s.old && s.look == look && s.beds.iter().all(|b| self.fits(b));
        if !still.as_ref().is_some_and(same) {
            let last = still.take();
            *still = self.stand_still(r, (t, dpi), hot, focus, look, last);
        }
        let Some(Still {
            picture,
            beds,
            places,
            ..
        }) = &*still
        else {
            return false;
        };
        // Windows asks only for a part of the chart.
        let mut part = RECT::default();
        unsafe {
            if GetClipBox(to, &mut part) == RGN_ERROR
                || !IntersectRect(&mut part, &part, &r).as_bool()
            {
                part = r;
            }
        }
        let copy = |dc, place: RECT, (x, y): (i32, i32)| unsafe {
            let (w, h) = (place.right - place.left, place.bottom - place.top);
            let from = Some(picture.destination());
            let _ = BitBlt(dc, place.left, place.top, w, h, from, x, y, SRCCOPY);
        };
        crate::surface::unseen(to, (r.right, r.bottom), |dc| {
            copy(dc, part, (part.left, part.top));
            let pen = self.pen(dc, t, dpi);
            for bed in beds {
                let length = bed.area.right - bed.area.left;
                let (behind, end) = (self.behind(length), self.end(&pen, bed.area));
                let all = RECT {
                    right: end.left,
                    ..bed.area
                };
                copy(dc, all, (bed.before - behind, bed.top));
                let ends = bed.before + length + behind * pen.px(NEXT);
                copy(dc, end, (ends, bed.top));
                // Direct2D takes the pixels out and brings them back, which is
                // too much for a few lines and dots many times in a second.
                let place = &places[bed.place];
                let (rules, color) = pen.rules(bed.area, place, self.marks.len());
                for rule in rules.into_iter().filter(|r| r.left < end.left) {
                    ink::veil(dc, rule, color);
                }
                let curves = self.curves(&pen, bed.place);
                for (x, y, color) in pen.dots(bed.area, &curves, place, self.now(length)) {
                    Pen { color, ..pen }.stamp(x, y);
                }
            }
            if self.hint.borrow().is_some() {
                ink::together(dc, r, || self.told(&pen, r, places));
            }
        });
        true
    }

    fn fits(&self, bed: &Bed) -> bool {
        self.behind(bed.area.right - bed.area.left) <= bed.before
    }

    fn stand_still(
        &self,
        r: RECT,
        (t, dpi): (&Theme, u32),
        hot: bool,
        focus: bool,
        look: [i64; 7],
        last: Option<Still>,
    ) -> Option<Still> {
        let pen = self.pen(HDC::default(), t, dpi);
        let places = self.places(&pen, r);
        let (mut width, mut height) = (r.right, r.bottom);
        let shown = places.iter().enumerate();
        let shown = shown.filter_map(|(n, place)| Some((n, place.area?)));
        let beds = shown.map(|(n, area)| {
            let length = area.right - area.left;
            let (before, top, h) = (self.behind(length), height, area.bottom - area.top);
            width = width.max(before + length + before * pen.px(NEXT) + pen.px(END));
            height += h;
            let curves = self.curves(&pen, n);
            let still = curves.iter().all(|(plot, _)| plot.gaps.is_empty());
            let points = curves
                .iter()
                .flat_map(|(plot, _)| plot.runs.iter().flatten());
            let high = points.map(|p| p.1).fold(0.0, f32::max).min(1.0);
            let quiet = ((h - 1) as f32 * (1.0 - high)) as i32 - pen.px(2);
            let late = self.late.get();
            let level = still && curves.iter().all(|(plot, _)| level(plot, h, late));
            Bed {
                place: n,
                area,
                before,
                quiet: if still { quiet.max(0) } else { 0 },
                level,
                top,
            }
        });
        let beds: Vec<_> = beds.collect();
        let words = RefCell::new(Vec::new());
        let words_of = Pen {
            words: Some(&words),
            ..pen
        };
        self.back(&words_of, r, hot, focus);
        let words = words.into_inner();
        // The next reading has a picture of the same size.
        let last = last.filter(|last| last.picture.fits(width, height));
        let (last, before) = last.map_or((None, None), |last| {
            // A font of another scale could have the same handle.
            let alike = last.look[..3] == look[..3];
            (Some(last.picture), alike.then_some(last.words))
        });
        let changed = before.map_or_else(|| vec![r], |before| differ(&before, &words));
        let picture = last.or_else(|| Surface::new(ink::roomy(width), ink::roomy(height)))?;
        let curves = RECT {
            top: r.bottom,
            right: width,
            bottom: height,
            ..Default::default()
        };
        let all = changed.iter().copied().fold(curves, both);
        let pen = Pen {
            dc: picture.destination(),
            ..pen
        };
        let draw = || {
            for part in changed {
                let words = words.iter().filter(|word| meet(&word.0, &part));
                ink::together(pen.dc, part, || words.for_each(|word| word.draw(pen.dc)));
            }
            for bed in &beds {
                self.lay(&pen, bed, &places[bed.place]);
            }
        };
        ink::together(pen.dc, all, draw);
        Some(Still {
            look,
            old: false,
            words,
            picture,
            beds,
            places,
        })
    }

    /// Draws a curve and its ends into the picture.
    fn lay(&self, pen: &Pen, bed: &Bed, place: &Place) {
        let (wide, next) = (pen.px(END), pen.px(NEXT));
        let curves = self.curves(pen, bed.place);
        let area = bed.area;
        let length = area.right - area.left;
        let ground = RECT {
            left: 0,
            top: bed.top,
            right: bed.before + length,
            bottom: bed.top + area.bottom - area.top,
        };
        let all = RECT {
            right: ground.right + bed.before * next + wide,
            ..ground
        };
        block(pen.dc, all, 0, panel(pen.t));
        if !matches!(place.look, Some(Look::Band(_))) {
            block(pen.dc, all, 0, pen.t.fill(shade::CARD));
        }
        pen.bed(ground, (bed.before, length), &curves, place, None);
        let ends = RECT {
            left: ground.right,
            ..all
        };
        let done = pen.ends(ends, length, bed.before + 1, &curves, place);
        for behind in 0..=bed.before {
            let left = ground.right + behind * next;
            let end = RECT {
                left,
                right: left + wide,
                ..ground
            };
            if !done {
                let now = 1.0 - behind as f32 / (length - 1).max(1) as f32;
                let start = wide - length + behind;
                pen.bed(end, (start, length), &curves, place, Some(now));
            }
            let (rules, color) = pen.rules(area, place, self.marks.len());
            for rule in rules.iter().filter(|r| r.left >= area.right - wide) {
                let left = end.right + rule.left - area.right;
                let rule = RECT {
                    left,
                    right: left + 1,
                    ..ground
                };
                block(pen.dc, rule, 0, color);
            }
        }
    }

    /// The parts of the control that look different than when the curves were so
    /// late. None is all of it.
    pub(super) fn changed(&self, dpi: u32, before: f32) -> Option<Vec<RECT>> {
        if self.hint.borrow().is_some() {
            return None;
        }
        let still = self.still.borrow();
        let moving = still.as_ref()?.beds.iter().filter(|bed| !bed.level);
        let parts = moving.filter_map(|bed| {
            let last = (bed.area.right - bed.area.left - 1) as f32;
            // The dot at the end is wider than the curve.
            let around = pixels(5, dpi);
            let place = RECT {
                top: bed.area.top + bed.quiet - around,
                right: bed.area.right + around,
                bottom: bed.area.bottom + around,
                ..bed.area
            };
            ((last * before).round() != (last * self.late.get()).round()).then_some(place)
        });
        Some(parts.collect())
    }

    fn pen<'a>(&self, dc: HDC, t: &'a Theme, dpi: u32) -> Pen<'a> {
        let color = if t.contrast { t.text } else { rgb(self.color) };
        let names = self.plots.iter();
        let names = names.flat_map(|plot| plot.scale.first().into_iter().chain(&plot.longest));
        let widths = names.filter_map(|name| Some(ink::measure(t.hint, name)?.0));
        Pen {
            dc,
            t,
            dpi,
            color,
            scale: widths.max().unwrap_or(0),
            words: None,
        }
    }

    pub(super) fn plot_at(
        &self,
        t: &Theme,
        dpi: u32,
        (w, h): (i32, i32),
        (x, y): (i32, i32),
    ) -> Option<(usize, f32)> {
        let pen = self.pen(HDC::default(), t, dpi);
        let r = RECT {
            right: w,
            bottom: h,
            ..Default::default()
        };
        let cells = self.cells(&pen, r).into_iter().zip(&self.plots);
        cells.enumerate().find_map(|(n, ((cell, look), plot))| {
            let area = pen.field(cell, plot, look);
            let inside =
                (area.left..area.right).contains(&x) && (area.top..area.bottom).contains(&y);
            let last = (area.right - area.left - 1).max(1);
            inside.then(|| (n, (x - area.left) as f32 / last as f32))
        })
    }

    fn below(&self, pen: &Pen, r: RECT) -> (i32, i32) {
        pen.below(r, self.facts.len(), self.strip.is_some())
    }

    /// The place of every chart. Small ones have no scale.
    fn cells(&self, pen: &Pen, r: RECT) -> Vec<(RECT, Option<Look>)> {
        if let Look::Block(_) = self.look {
            return vec![(r, Some(self.look)); self.plots.len()];
        }
        let mut r = inner(pen, r);
        let (strip, facts) = self.below(pen, r);
        r.bottom -= strip + facts;
        if self.plots.len() < 2 || matches!(self.look, Look::Band(_)) {
            return vec![(r, Some(self.look)); self.plots.len().min(1)];
        }
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let unit = pen.px(100).max(1);
        let columns = columns(self.plots.len(), w * 100 / unit, h * 100 / unit) as i32;
        let rows = (self.plots.len() as i32 + columns - 1) / columns;
        let low = h / rows < pen.px(50);
        let gap = pen.px(if low { size::GAP / 2 } else { size::GAP });
        let (wide, high) = ((w + gap) / columns, (h + gap) / rows);
        let least = if wide >= pen.px(LONG) { LOW } else { 200 };
        let large = wide >= pen.px(280) && high >= pen.px(least);
        // The last ones end at the edge, whatever the division leaves.
        let x = |n| r.left + part_of(w + gap, n, columns);
        let y = |n| r.top + part_of(h + gap, n, rows);
        let cell = |n| {
            let (column, row) = (n % columns, n / columns);
            let cell = RECT {
                left: x(column),
                top: y(row),
                right: x(column + 1) - gap,
                bottom: y(row + 1) - gap,
            };
            (cell, large.then_some(self.look))
        };
        (0..self.plots.len() as i32).map(cell).collect()
    }
}

/// A fact in one line of words. Some need no name beside their unit.
pub fn fact_text((name, value): &(String, String)) -> String {
    format!("{name} {value}").trim_start().into()
}

/// The focus mark needs the edge.
fn inner(pen: &Pen, r: RECT) -> RECT {
    let edge = pen.px(6);
    RECT {
        left: r.left + edge,
        top: r.top + edge,
        right: r.right - edge,
        bottom: r.bottom - edge,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_curve_has_no_height_inside_a_gap() {
        let runs = vec![vec![(0.0, 0.2), (0.2, 0.6)], vec![(0.5, 0.9)]];
        assert!((height_at(&runs, 0.1).unwrap() - 0.4).abs() < 1e-6);
        assert_eq!(height_at(&runs, 0.2), Some(0.6));
        assert_eq!(height_at(&runs, 0.5), Some(0.9));
        assert_eq!(height_at(&runs, 0.3), None);
        assert_eq!(height_at(&Vec::new(), 0.3), None);
        // A part of the run is enough for the same number.
        let wave = |n| (n as f32 / 20.0, 0.5 + 0.4 * (n as f32 * 1.7).sin());
        let runs = vec![(0..=20).map(wave).collect::<Vec<_>>()];
        for at in (0..=200).map(|n| n as f32 / 200.0) {
            assert_eq!(height_at(&runs, at), ink::height(&runs[0], at), "{at}");
        }
    }

    #[test]
    fn only_a_line_that_goes_from_edge_to_edge_stands_still() {
        let line = |first: f32, last: f32, high: f32| Plot {
            name: String::new(),
            note: String::new(),
            value: String::new(),
            scale: Vec::new(),
            runs: vec![vec![(first, 0.4), (0.5, high), (last, 0.4)]],
            full: 1.0,
            read: |_, _| String::new(),
            longest: Vec::new(),
            gaps: Vec::new(),
        };
        assert!(level(&line(-0.02, 1.0, 0.4005), 100, 0.016));
        // It is higher somewhere, has just begun, or ends before the edge.
        assert!(!level(&line(-0.02, 1.0, 0.402), 100, 0.016));
        assert!(!level(&line(-0.01, 1.0, 0.4), 100, 0.016));
        assert!(!level(&line(-0.02, 0.98, 0.4), 100, 0.016));
        let mut broken = line(-0.02, 1.0, 0.4);
        broken.runs.push(vec![(0.7, 0.4)]);
        assert!(!level(&broken, 100, 0.016));
        broken.runs.clear();
        assert!(!level(&broken, 100, 0.016));
    }

    #[test]
    fn a_late_curve_ends_at_its_dot() {
        let runs = vec![vec![(0.9, 0.0), (0.95, 0.1), (1.0, 0.9)]];
        let end = end_of(&runs, 0.98, (0.02, 0.005));
        assert_eq!(end.len(), 5);
        assert!((end[0].0 - 0.96).abs() < 1e-5);
        assert_eq!(
            end.last(),
            height_at(&runs, 0.98).map(|h| (0.98, h)).as_ref()
        );
        assert!(end.is_sorted_by(|a, b| a.0 < b.0 && a.1 < b.1));
        // The fill keeps its colours, and nothing goes on into a gap.
        assert_eq!(high_of(&runs)[0], (-1.0, 0.9));
        assert_eq!(end_of(&runs, 0.91, (0.05, 0.004)).len(), 3);
    }

    #[test]
    fn only_the_places_of_changed_words_are_drawn_again() {
        let word = |left: i32, text: &str| {
            let r = RECT {
                left,
                right: left + 10,
                top: 0,
                bottom: 10,
            };
            let font = HFONT::default();
            Word(r, Shape::Text(text.into(), font, COLORREF(0), DT_LEFT))
        };
        let before = [word(0, "a"), word(20, "b"), word(40, "c")];
        assert_eq!(differ(&before, &before), []);
        let now = [word(0, "a"), word(22, "b"), word(60, "d")];
        let places: Vec<_> = differ(&before, &now)
            .iter()
            .map(|r| (r.left, r.right))
            .collect();
        // Where a word was before, there is nothing now.
        assert_eq!(places, [(40, 50), (20, 32), (60, 70)]);
    }

    #[test]
    fn a_strip_fills_its_place_and_an_empty_part_needs_no_gap() {
        let widths = |sizes: &[f64]| {
            let parts = shares(sizes, (244, 1242), 2);
            assert_eq!(parts.last().unwrap().1, 1242);
            parts.iter().map(|(a, b)| b - a).collect::<Vec<_>>()
        };
        assert_eq!(widths(&[14.2, 8.1, 9.7]), [441, 252, 301]);
        assert_eq!(widths(&[16.0, 0.0, 16.0]), [498, 0, 498]);
        // The names stay apart and inside, wherever the parts begin.
        let cells = names(&[0, 580, 590], &[100, 100, 100], (0, 600));
        assert_eq!(cells, [(0, 100), (400, 500), (500, 600)]);
        let cells = names(&[0, 1, 2], &[100, 100, 100], (0, 600));
        assert_eq!(cells, [(0, 100), (100, 200), (200, 300)]);
        let cells = names(&[0, 1, 2], &[300, 300, 300], (0, 600));
        assert_eq!(cells, [(0, 200), (200, 400), (400, 600)]);
    }

    #[test]
    fn what_is_below_a_chart_gives_way_to_its_curve() {
        let theme = Theme::new(96);
        let pen = Pen {
            dc: HDC::default(),
            t: &theme,
            dpi: 96,
            color: theme.text,
            scale: 0,
            words: None,
        };
        let below = |height| {
            let r = RECT {
                right: 600,
                bottom: height,
                ..Default::default()
            };
            pen.below(r, 8, true)
        };
        assert_eq!(below(690), (STRIP[0], 2 * 56 + AIR));
        assert_eq!(below(420), (STRIP[1], 2 * 56));
        assert_eq!(below(330), (0, 2 * 56));
        assert_eq!(below(200), (0, 56));
    }

    #[test]
    fn a_low_chart_keeps_its_curve() {
        let theme = Theme::new(96);
        let plot = Plot {
            name: String::new(),
            note: String::new(),
            value: String::new(),
            scale: Vec::new(),
            runs: Vec::new(),
            full: 1.0,
            read: |_, _| String::new(),
            longest: Vec::new(),
            gaps: Vec::new(),
        };
        let pen = Pen {
            dc: HDC::default(),
            t: &theme,
            dpi: 96,
            color: theme.text,
            scale: 0,
            words: None,
        };
        // 80 is what the smallest window leaves for the processor.
        for height in [80, 90, 109, 110, 149, 150, 300] {
            let r = RECT {
                right: 600,
                bottom: height,
                ..Default::default()
            };
            for look in [Look::Page, Look::Block(' ')] {
                let field = pen.field(r, &plot, Some(look));
                assert!(field.bottom - field.top >= 20, "{height} {look:?}");
            }
        }
    }

    #[test]
    fn processors_get_more_columns_only_when_rows_become_too_low() {
        assert_eq!(columns(2, 1300, 600), 1);
        assert_eq!(columns(4, 1300, 600), 2);
        assert_eq!(columns(16, 1300, 600), 4);
        assert_eq!(columns(64, 1300, 600), 8);
        assert_eq!(columns(16, 400, 600), 2);
        assert_eq!(columns(3, 90, 10), 1);
        // Three curves stand below each other as long as they can be read.
        assert_eq!(columns(3, 1300, 600), 1);
        assert_eq!(columns(6, 1300, 600), 3);
        assert_eq!(columns(16, 960, 335), 4);
        // Only the values fit there.
        assert_eq!(columns(16, 580, 140), 4);
        assert_eq!(columns(64, 580, 140), 9);
    }

    #[test]
    fn a_curve_begins_at_the_same_line_whatever_the_edge_of_its_scale() {
        crate::ink::prepare();
        let theme = Theme::new(96);
        let plot = |edge: &str| Plot {
            name: String::new(),
            note: String::new(),
            value: String::new(),
            scale: vec![edge.into()],
            runs: Vec::new(),
            full: 1.0,
            read: |_, _| String::new(),
            longest: vec!["400 MB/s".into()],
            gaps: Vec::new(),
        };
        for look in [Look::Block(' '), Look::Page, Look::Band(0)] {
            let left = |edge: &str| {
                let chart = Chart {
                    now: None,
                    hint: Default::default(),
                    late: Default::default(),
                    still: Default::default(),
                    color: 0,
                    plots: vec![plot(edge), plot("1 KB/s")],
                    facts: Vec::new(),
                    strip: None,
                    ends: Default::default(),
                    marks: Vec::new(),
                    look,
                };
                let pen = chart.pen(HDC::default(), &theme, 96);
                let r = RECT {
                    right: 600,
                    bottom: 300,
                    ..Default::default()
                };
                let left = |plot| pen.field(r, plot, Some(look)).left;
                // All charts of one page have the same edge.
                assert_eq!(left(&chart.plots[0]), left(&chart.plots[1]));
                left(&chart.plots[0])
            };
            assert_eq!(left("60 MB/s"), left("400 MB/s"));
            assert_eq!(left("1 KB/s"), left("400 MB/s"));
        }
    }

    #[test]
    fn the_values_stand_where_they_hide_the_least_of_a_curve() {
        crate::ink::prepare();
        let theme = Theme::new(96);
        let chart = |runs: Runs| Chart {
            now: None,
            hint: Default::default(),
            late: Default::default(),
            still: Default::default(),
            color: 0,
            plots: vec![Plot {
                name: String::new(),
                note: String::new(),
                value: String::new(),
                scale: Vec::new(),
                runs,
                full: 1.0,
                read: |_, _| String::new(),
                longest: Vec::new(),
                gaps: Vec::new(),
            }],
            facts: Vec::new(),
            strip: None,
            ends: Default::default(),
            marks: Vec::new(),
            look: Look::Page,
        };
        let rect = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let level = |high| chart(vec![vec![(0.0, high), (1.0, high)]]);
        let (low, high) = (level(0.1), level(0.9));
        let pen = low.pen(HDC::default(), &theme, 96);
        let size = (200, 150);
        // The wide chart: beside the line, on the side of the past, and low
        // where the curve is high.
        let (r, area) = (rect(0, 0, 1000, 350), rect(60, 60, 990, 310));
        let best = |r, area, x, chart: &Chart| {
            let curves = chart.curves(&pen, 0);
            let spots = pen.spots(r, area, x, size).into_iter().flatten();
            let all = spots.map(|tile| (pen.hidden(tile, area, &curves), tile));
            all.min_by_key(|spot| spot.0).unwrap()
        };
        let (hidden, tile) = best(r, area, 600, &low);
        assert_eq!((hidden, tile), (0, rect(387, 72, 587, 222)));
        let (hidden, tile) = best(r, area, 600, &high);
        assert_eq!((hidden, tile), (0, rect(387, 148, 587, 298)));
        // At the first reading only the other side has room.
        assert_eq!(best(r, area, 60, &low).1.left, 73);
        // One of many small charts stays free as a whole.
        let (r, area) = (rect(0, 0, 1000, 700), rect(300, 200, 500, 290));
        for x in [300, 400, 499] {
            let (hidden, tile) = best(r, area, x, &high);
            assert_eq!(hidden, 0);
            assert!(tile.bottom <= area.top && tile.left <= x && x <= tile.right);
        }
        // Wherever the line is, the box stays on the control.
        for x in (300..500).step_by(7) {
            for tile in pen.spots(r, area, x, size).into_iter().flatten() {
                assert!(tile.left >= r.left && tile.right <= r.right, "{tile:?}");
                assert!(tile.top >= r.top && tile.bottom <= r.bottom, "{tile:?}");
            }
        }
    }

    #[test]
    fn a_moving_curve_looks_the_same_as_one_drawn_there_at_once() {
        crate::ink::prepare();
        let theme = Theme::new(96);
        let plot = |name: &str, now: i32| Plot {
            name: name.into(),
            note: String::new(),
            value: format!("{now} %"),
            scale: ["100", "75", "50", "25", "0"].map(Into::into).into(),
            runs: vec![
                (-2..=60)
                    .map(|n| {
                        let high = 0.4 * ((n + now) as f32 * 0.7).sin();
                        (n as f32 / 60.0, 0.5 + high)
                    })
                    .collect(),
            ],
            full: 1.0,
            read: |_, _| String::new(),
            longest: Vec::new(),
            gaps: Vec::new(),
        };
        let r = RECT {
            right: 700,
            bottom: 300,
            ..Default::default()
        };
        for (look, count) in [
            (Look::Block('\u{e9d9}'), 1),
            (Look::Page, 1),
            (Look::Band(0x9f93ff), 2),
            (Look::Page, 16),
        ] {
            let next = |now| Chart {
                now: None,
                hint: Default::default(),
                late: Default::default(),
                still: Default::default(),
                color: 0x9f93ff,
                plots: (0..count).map(|n| plot(&n.to_string(), now)).collect(),
                facts: vec![
                    ("Power".into(), format!("{now} W")),
                    ("Clock".into(), "4 GHz".into()),
                ],
                strip: None,
                ends: ["60 s".into(), "Now".into()],
                marks: vec!["40 s".into(), "20 s".into()],
                look,
            };
            let (mut chart, mut shown) = (next(40), 40);
            // The first one makes the pictures, the others only move them. The
            // next readings draw only the words that they have changed.
            for (now, late) in [
                (40, 1.0 / 60.0),
                (40, 0.4 / 60.0),
                (40, 0.0),
                (100, 1.0 / 60.0),
                (7, 1.0 / 60.0),
                (7, 0.0),
            ] {
                let last = (shown != now).then(|| std::mem::replace(&mut chart, next(now)));
                shown = now;
                chart.late.set(late);
                if let Some(last) = last {
                    chart.follow(&last);
                    assert!(chart.still.borrow().as_ref().is_some_and(|s| s.old));
                }
                let direct = Surface::new(700, 300).unwrap();
                let dc = direct.destination();
                ink::together(dc, r, || chart.compose(dc, r, &theme, 96, false, false));
                let moved = Surface::new(700, 300).unwrap();
                let look_like = (&theme, 96);
                assert!(chart.moved(moved.destination(), r, look_like, false, false));
                let far = |(a, b): (&u32, &u32)| {
                    let part = |c: &u32, shift: u32| (c >> shift & 255) as i32;
                    let away = [0, 8, 16].map(|s| (part(a, s) - part(b, s)).abs());
                    away.into_iter().max().unwrap_or(0)
                };
                let (one, other) = (direct.pixels().0, moved.pixels().0);
                // Direct2D rounds a steep curve at another place in another way.
                let most = one.iter().zip(other).map(far).max().unwrap();
                assert!(most <= 16, "{look:?} {count} {now} {late}: {most}");
                // What stays from the last reading leaves no trace.
                let fresh = next(now);
                fresh.late.set(late);
                let anew = Surface::new(700, 300).unwrap();
                assert!(fresh.moved(anew.destination(), r, look_like, false, false));
                let most = anew.pixels().0.iter().zip(other).map(far).max().unwrap();
                assert_eq!(most, 0, "{look:?} {count} {now} {late}");
                assert!(one.iter().any(|p| p & 0xffffff != one[0] & 0xffffff));
            }
        }
    }
}
