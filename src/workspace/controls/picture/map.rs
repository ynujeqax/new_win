//! What takes the room in a folder, as a map: the more it takes, the larger it
//! is. Two steps of the tree are on show, more of them in a large piece, and a
//! folder opens as the next map.
use super::*;
use crate::{
    surface::Surface,
    theme::{corner, rgb, rgba, shade, size},
    workspace::chrome::{block, label},
};
use new_win::native::local::space::{Inside, Node, Shares, Space, Use, What};
use std::path::PathBuf;

/// The colours of `Use::ALL`. They differ for every kind of sight, and words
/// at the side say the same. The last two are the grey of what has no picture.
pub(super) const TINTS: [u32; 7] = [
    0xf0709a, 0x57b0f5, 0x8a72e8, 0x27a884, 0xf2b04e, 0xb4b7c0, 0x6a6a70,
];
pub(super) const NAMES: [Caption; 7] = [
    ("Video", "Відео"),
    ("Images", "Зображення"),
    ("Audio", "Аудіо"),
    ("Documents", "Документи"),
    ("Archives", "Архіви"),
    ("Programs", "Програми"),
    ("Other", "Інше"),
];
/// How much of its colour a file has over the ground, and how much a folder,
/// out of 255.
const FILE: u32 = 122;
const FOLDER: u32 = 66;
const GROUND: u32 = 0x1b1b1b;
/// From the map to the edges of its place.
const MARGIN: i32 = 14;
/// The line with the name of a folder, and what it has around the next step.
const HEAD: i32 = 25;
const INSET: i32 = 4;
/// Between two pieces of the second step.
const CLOSE: i32 = 2;
/// The least piece, in square units.
const LEAST: i32 = 90;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Piece {
    /// A folder with its name above the next step.
    Group,
    /// A file, or a folder without room for more than its colour.
    Whole,
    /// All that is too small for a piece of its own.
    Rest,
}

#[derive(Clone, Debug, PartialEq)]
struct Tile {
    area: RECT,
    piece: Piece,
    /// Where it is, from the folder on show down.
    way: Vec<usize>,
}

impl Tile {
    /// How many folders are around it, without the one on show.
    fn depth(&self) -> usize {
        self.way.len() - usize::from(self.piece != Piece::Rest)
    }

    /// Whether it is a piece of the folder on show and not of one inside it.
    fn first(&self) -> bool {
        self.depth() == 0
    }

    fn round(&self, dpi: u32) -> i32 {
        let round = if self.first() {
            corner::BUTTON
        } else {
            corner::BUTTON - 2 * INSET
        };
        let r = self.area;
        pixels(round, dpi)
            .min(r.right - r.left)
            .min(r.bottom - r.top)
    }
}

pub(in crate::workspace) struct Map {
    space: Space,
    /// The folder that the space was measured in.
    root: PathBuf,
    /// Its name for people.
    name: String,
    say: fn(u64, bool) -> String,
    /// From the root down to the folder on show.
    way: RefCell<Vec<usize>>,
    tiles: RefCell<Vec<Tile>>,
    chosen: Cell<Option<usize>>,
    /// The choice was made with the keys.
    keys: Cell<bool>,
    /// The map without a choice, and what it was drawn for.
    drawn: RefCell<Option<Surface>>,
    look: Cell<Option<(RECT, u32, bool)>>,
    last: RefCell<Option<Last>>,
    /// How many times another folder came on show, and how much of the way to
    /// it is done.
    turns: Cell<u32>,
    share: Cell<f32>,
}

/// The map before, while the next one comes.
struct Last {
    image: Surface,
    turn: Turn,
}

#[derive(Clone, Copy)]
enum Turn {
    /// The next map grows out of this piece.
    Into(RECT),
    /// The last one goes back into the piece with this number.
    OutOf(usize),
}

/// The area on the way from one place to another.
fn between(from: RECT, to: RECT, share: f32) -> RECT {
    let mix = |a: i32, b: i32| a + ((b - a) as f32 * share).round() as i32;
    RECT {
        left: mix(from.left, to.left),
        top: mix(from.top, to.top),
        right: mix(from.right, to.right),
        bottom: mix(from.bottom, to.bottom),
    }
}

/// What a click on a piece leads to.
#[derive(Debug, PartialEq)]
pub(in crate::workspace) enum Step {
    Folder,
    File(PathBuf),
    Nothing,
}

fn found<'a>(from: &'a Node, way: &[usize]) -> Option<&'a Node> {
    way.iter()
        .try_fold(from, |node, &n| node.inside()?.all.get(n))
}

/// The places of these amounts, the largest first, in rows whose pieces are as
/// near to squares as they can be. Each is left, top, width and height.
fn squares(amounts: &[f64], [mut x, mut y, mut w, mut h]: [f64; 4]) -> Vec<[f64; 4]> {
    let mut places = Vec::with_capacity(amounts.len());
    let mut left = amounts;
    while !left.is_empty() {
        let side = w.min(h).max(f64::MIN_POSITIVE);
        // How long the longest piece of a row is.
        let shape = |row: &[f64], sum: f64| {
            let (least, most) = row.iter().fold((f64::MAX, 0f64), |(least, most), &n| {
                (least.min(n), most.max(n))
            });
            let square = side * side;
            (square * most / (sum * sum)).max(sum * sum / (square * least))
        };
        let (mut count, mut sum) = (1, left[0]);
        while let Some(next) = left.get(count) {
            if shape(&left[..=count], sum + next) > shape(&left[..count], sum) {
                break;
            }
            (count, sum) = (count + 1, sum + next);
        }
        let deep = sum / side;
        let (row, others) = left.split_at(count);
        let mut at = 0.;
        for amount in row {
            let long = amount / deep;
            places.push(if w < h {
                [x + at, y, long, deep]
            } else {
                [x, y + at, deep, long]
            });
            at += long;
        }
        if w < h {
            (y, h) = (y + deep, (h - deep).max(0.));
        } else {
            (x, w) = (x + deep, (w - deep).max(0.));
        }
        left = others;
    }
    places
}

/// The pieces of one folder in `area` with this gap between them. The number of
/// a piece is its place in the folder, the last one can be the rest.
fn pieces(
    bytes: u64,
    inside: &Inside,
    area: RECT,
    gap: i32,
    least: i32,
) -> Vec<(RECT, Option<usize>)> {
    let (w, h) = (area.right - area.left + gap, area.bottom - area.top + gap);
    if bytes == 0 || w <= gap || h <= gap {
        return Vec::new();
    }
    let part = f64::from(w) * f64::from(h) / bytes as f64;
    let seen = |node: &&Node| node.bytes as f64 * part >= f64::from(least);
    let shown: Vec<_> = inside.all.iter().take_while(seen).collect();
    let mut amounts: Vec<_> = shown.iter().map(|n| n.bytes as f64 * part).collect();
    let rest = bytes - shown.iter().map(|n| n.bytes).sum::<u64>();
    let rest = rest as f64 * part;
    if rest >= 1. {
        amounts.push(rest);
    }
    let start = [
        f64::from(area.left),
        f64::from(area.top),
        f64::from(w),
        f64::from(h),
    ];
    let places = squares(&amounts, start).into_iter().enumerate();
    let round = |[x, y, w, h]: [f64; 4]| RECT {
        left: x.round() as i32,
        top: y.round() as i32,
        right: (x + w).round() as i32 - gap,
        bottom: (y + h).round() as i32 - gap,
    };
    let place = |(n, at)| (round(at), (n < shown.len()).then_some(n));
    places
        .map(place)
        .filter(|(r, _)| r.right > r.left && r.bottom > r.top)
        .collect()
}

/// The pieces of a folder, and those inside of the ones that have room for
/// them: a smaller folder is one piece, or the map would be only frames.
fn lay(tiles: &mut Vec<Tile>, folder: &Node, area: RECT, way: &[usize], dpi: u32) {
    let p = |n| pixels(n, dpi);
    let Some(inside) = folder.inside() else {
        return;
    };
    let least = p(LEAST).max(1) * p(100) / 100;
    let (gap, least, room) = match way.len() {
        0 => (size::APART, 3 * least, Some((48, 18))),
        1 | 2 => (CLOSE, least, Some((180, 120))),
        _ => (CLOSE, least, None),
    };
    for (area, at) in pieces(folder.bytes, inside, area, p(gap), least) {
        let way: Vec<_> = way.iter().copied().chain(at).collect();
        let Some(node) = at.map(|n| &inside.all[n]) else {
            let piece = Piece::Rest;
            tiles.push(Tile { area, piece, way });
            continue;
        };
        let next = RECT {
            left: area.left + p(INSET),
            top: area.top + p(HEAD),
            right: area.right - p(INSET),
            bottom: area.bottom - p(INSET),
        };
        let (w, h) = (next.right - next.left, next.bottom - next.top);
        let roomy = room.is_some_and(|(width, height)| w >= p(width) && h >= p(height));
        let group = roomy && node.inside().is_some();
        let piece = if group { Piece::Group } else { Piece::Whole };
        let from = way.clone();
        tiles.push(Tile { area, piece, way });
        if group {
            lay(tiles, node, next, &from, dpi);
        }
    }
}

/// What most of a folder is.
fn main_use(shares: &Shares) -> Use {
    let most = Use::ALL.into_iter().max_by_key(|&of| shares[of as usize]);
    most.unwrap_or(Use::Other)
}

fn tint(node: &Node) -> COLORREF {
    let (of, share) = match &node.what {
        What::File(of) => (*of, FILE),
        What::Folder(inside) => (main_use(&inside.shares), FOLDER),
    };
    crate::ink::blend(rgb(GROUND), rgb(TINTS[of as usize]), share)
}

impl Map {
    pub fn new(space: Space, root: PathBuf, name: String, say: fn(u64, bool) -> String) -> Self {
        Self {
            space,
            root,
            name,
            say,
            way: RefCell::default(),
            tiles: RefCell::default(),
            chosen: Cell::new(None),
            keys: Cell::new(false),
            drawn: RefCell::default(),
            look: Cell::new(None),
            last: RefCell::default(),
            turns: Cell::new(0),
            share: Cell::new(1.0),
        }
    }

    /// The folder on show.
    fn on_show<T>(&self, read: impl FnOnce(&Node) -> T) -> T {
        let node = found(&self.space.root, &self.way.borrow());
        read(node.unwrap_or(&self.space.root))
    }

    pub fn inner(&self) -> bool {
        !self.way.borrow().is_empty()
    }

    pub fn empty(&self) -> bool {
        self.space.root.bytes == 0
    }

    /// Its files, bytes and how the uses share them.
    pub fn sums(&self) -> (u64, u64, Shares) {
        self.on_show(|node| {
            let inside = node.inside();
            let (files, shares) = inside.map_or_else(Default::default, |i| (i.files, i.shares));
            (files, node.bytes, shares)
        })
    }

    pub fn skipped(&self) -> u64 {
        self.space.skipped
    }

    pub(super) fn size(&self, bytes: u64, uk: bool) -> String {
        (self.say)(bytes, uk)
    }

    /// The place of a piece on the disk.
    fn path_of(&self, way: &[usize]) -> PathBuf {
        let mut path = self.root.clone();
        let mut node = &self.space.root;
        for &n in self.way.borrow().iter().chain(way) {
            let Some(next) = node.inside().and_then(|inside| inside.all.get(n)) else {
                break;
            };
            path.push(&next.name);
            node = next;
        }
        path
    }

    pub fn path(&self) -> PathBuf {
        self.path_of(&[])
    }

    /// The names from the root to a piece.
    fn names(&self, way: &[usize]) -> String {
        let path = self.path_of(way);
        let inner = path.strip_prefix(&self.root).unwrap_or(&path);
        let mut all = self.name.clone();
        for name in inner {
            all += "  ›  ";
            all += &name.to_string_lossy();
        }
        all
    }

    /// The name of the folder on show.
    pub fn title(&self) -> String {
        if self.inner() {
            self.on_show(|node| node.name.to_string_lossy().into_owned())
        } else {
            self.name.clone()
        }
    }

    pub fn tint(of: usize, t: &Theme) -> COLORREF {
        if t.contrast { t.text } else { rgb(TINTS[of]) }
    }

    /// What the line under the map says: where, how much and which part.
    fn told(&self, uk: bool) -> (String, String) {
        let tiles = self.tiles.borrow();
        let tile = self.chosen.get().and_then(|n| tiles.get(n));
        self.on_show(|folder| {
            let Some(tile) = tile else {
                return (self.names(&[]), (self.say)(folder.bytes, uk));
            };
            let node = found(folder, &tile.way).unwrap_or(folder);
            let (mut names, mut bytes) = (self.names(&tile.way), node.bytes);
            if tile.piece == Piece::Rest {
                names += if uk {
                    "  ›  дрібні файли"
                } else {
                    "  ›  small files"
                };
                let of = &tile.way;
                let others = tiles
                    .iter()
                    .filter(|other| other.way.len() == of.len() + 1 && other.way.starts_with(of));
                let others = others.filter_map(|other| found(folder, &other.way));
                bytes -= others.map(|node| node.bytes).sum::<u64>();
            }
            let part = bytes as f64 * 100. / folder.bytes.max(1) as f64;
            let part = match part {
                ..0.1 => "< 0.1".into(),
                0.1..10. => format!("{part:.1}"),
                _ => format!("{part:.0}"),
            };
            let part = if uk { part.replace('.', ",") } else { part };
            (names, format!("{part} %      {}", (self.say)(bytes, uk)))
        })
    }

    /// The same in one line, for a screen reader.
    pub fn words(&self, uk: bool) -> String {
        let (names, amount) = self.told(uk);
        format!(
            "{names}, {}",
            amount.split_whitespace().collect::<Vec<_>>().join(" ")
        )
    }

    pub fn at(&self, point: POINT) -> Option<usize> {
        let tiles = self.tiles.borrow();
        tiles.iter().rposition(|tile| contains(tile.area, point))
    }

    /// Marks a piece. False when it was marked already.
    pub fn choose(&self, tile: Option<usize>, keys: bool) -> bool {
        self.keys.set(keys);
        self.chosen.replace(tile) != tile
    }

    pub fn by_keys(&self) -> bool {
        self.keys.get() && self.chosen.get().is_some()
    }

    pub fn chosen(&self) -> Option<usize> {
        self.chosen.get()
    }

    /// The next piece of the first step, from the largest one on.
    pub fn next(&self, forward: bool) {
        let tiles = self.tiles.borrow();
        let first = |n: &usize| tiles[*n].way.len() == 1 && tiles[*n].piece != Piece::Rest;
        let now = self.chosen.get().filter(|&n| n < tiles.len());
        let next = match now {
            None => (0..tiles.len()).find(first),
            Some(now) if forward => (now + 1..tiles.len()).find(first).or(Some(now)),
            Some(now) => (0..now).rev().find(first).or(Some(now)),
        };
        drop(tiles);
        self.choose(next, true);
    }

    /// Goes where the piece leads. A file is only told.
    pub fn follow(&self, tile: usize) -> Step {
        let (way, area) = match self.tiles.borrow().get(tile) {
            Some(tile) if tile.piece != Piece::Rest => (tile.way.clone(), tile.area),
            _ => return Step::Nothing,
        };
        let folder = self.on_show(|node| found(node, &way).is_some_and(|n| n.inside().is_some()));
        if !folder {
            return Step::File(self.path_of(&way));
        }
        self.way.borrow_mut().extend(way);
        self.afresh(Turn::Into(area));
        Step::Folder
    }

    /// One folder up. False in the root.
    pub fn up(&self) -> bool {
        let left = self.way.borrow_mut().pop();
        if let Some(piece) = left {
            self.afresh(Turn::OutOf(piece));
        }
        left.is_some()
    }

    fn afresh(&self, turn: Turn) {
        let last = self.drawn.take().map(|image| Last { image, turn });
        self.last.replace(last);
        self.turns.set(self.turns.get() + 1);
        self.look.set(None);
        self.chosen.set(None);
    }

    /// Before the control is painted. It is painted again until the map is there.
    pub(super) fn advance(&self, hwnd: HWND) {
        let turns = self.turns.get() as f32;
        let left = turns - way::value(hwnd, &self.name, turns);
        self.share.set(1.0 - left.clamp(0.0, 1.0));
        if left <= 0.0 {
            self.last.take();
        }
    }

    /// The new map comes out of its piece, or the last one goes into its own.
    fn come(&self, dc: HDC, area: RECT, new: &Surface, last: &Last) {
        let (under, over, piece, cover) = match last.turn {
            Turn::Into(piece) => (&last.image, new, piece, self.share.get()),
            Turn::OutOf(n) => {
                let tiles = self.tiles.borrow();
                let own = tiles.iter().find(|tile| tile.way == [n]);
                let piece = own.map_or(area, |tile| tile.area);
                (new, &last.image, piece, 1.0 - self.share.get())
            }
        };
        let r = between(piece, area, cover);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: ((cover * 1.6).min(1.0) * 255.0) as u8,
            ..Default::default()
        };
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let ((wide, high), from) = (over.size(), over.destination());
        under.copy(dc, area);
        unsafe {
            let mode = SetStretchBltMode(dc, HALFTONE);
            let _ = AlphaBlend(dc, r.left, r.top, w, h, from, 0, 0, wide, high, blend);
            SetStretchBltMode(dc, STRETCH_BLT_MODE(mode));
        }
    }

    /// The pieces are laid again only for another size.
    fn fit(&self, area: RECT, dpi: u32) {
        if self
            .look
            .get()
            .is_some_and(|look| (look.0, look.1) == (area, dpi))
        {
            return;
        }
        self.look.set(None);
        self.chosen.set(None);
        let mut tiles = Vec::new();
        self.on_show(|node| lay(&mut tiles, node, area, &[], dpi));
        self.tiles.replace(tiles);
    }
}

impl Layout {
    pub(super) fn map(self) -> RECT {
        let height = self.height - TOP - geometry::TOOLS - 1;
        self.rect(
            MARGIN,
            TOP + 1 + MARGIN,
            (self.stage_width() - 2 * MARGIN).max(1),
            (height - 2 * MARGIN).max(1),
        )
    }
}

impl Canvas {
    /// The piece under the pointer, once the map is drawn.
    pub fn piece_at(&self, point: POINT) -> Option<usize> {
        self.map.get()?.at(point)
    }

    pub(super) fn paint_map(&self, dc: HDC, t: &Theme, map: &Map) {
        let l = self.layout.get();
        let r = |x, y, w, h| l.rect(x, y, w, h);
        let area = l.map();
        map.fit(area, l.dpi);
        let look = Some((area, l.dpi, t.contrast));
        let (w, h) = (area.right - area.left, area.bottom - area.top);
        let mut drawn = map.drawn.borrow_mut();
        if !drawn.as_ref().is_some_and(|s| s.size() == (w, h)) {
            *drawn = Surface::new(w, h);
            map.look.set(None);
        }
        if let Some(drawn) = drawn.as_ref() {
            if map.look.replace(look) != look {
                map.pieces(
                    drawn.destination(),
                    (area.left, area.top),
                    t,
                    l.dpi,
                    self.uk.get(),
                );
                crate::ink::settle(drawn.destination());
            }
            crate::ink::settle(dc);
            let last = map.last.borrow();
            match last.as_ref().filter(|last| last.image.size() == (w, h)) {
                Some(last) => map.come(dc, area, drawn, last),
                None => drawn.copy(dc, area),
            }
        }
        // The pieces are not in their places before that.
        if map.last.borrow().is_none() {
            map.mark(dc, t, l.dpi);
        }
        let line = r(0, l.height - geometry::TOOLS, l.stage_width(), 1);
        block(dc, line, 0, t.edge(shade::LINE));
        let (names, amount) = map.told(self.uk.get());
        // After the button that goes up.
        let (start, end) = (14 + size::MARKS + 4, l.stage_width() - 20);
        let used = crate::ink::measure(t.small, &amount).map_or(0, |(w, _)| w);
        let used = used * 96 / l.dpi as i32 + 1;
        let y = l.tools();
        let of = r(start, y, (end - start - used - 16).max(1), 30);
        label(dc, of, &names, t.small, t.soft, DT_LEFT);
        label(
            dc,
            r(end - used, y, used, 30),
            &amount,
            t.small,
            t.text,
            DT_RIGHT,
        );
    }
}

impl Map {
    fn pieces(&self, dc: HDC, from: (i32, i32), t: &Theme, dpi: u32, uk: bool) {
        let p = |n| pixels(n, dpi);
        let here = |r: RECT| RECT {
            left: r.left - from.0,
            top: r.top - from.1,
            right: r.right - from.0,
            bottom: r.bottom - from.1,
        };
        let stage = if t.contrast { t.bg } else { rgb(paint::STAGE) };
        let tiles = self.tiles.borrow();
        let whole = tiles.iter().fold(RECT::default(), |all, tile| {
            let r = here(tile.area);
            RECT {
                left: 0,
                top: 0,
                right: all.right.max(r.right),
                bottom: all.bottom.max(r.bottom),
            }
        });
        block(dc, whole, 0, stage);
        let paint = |folder: &Node| {
            for tile in tiles.iter() {
                let r = here(tile.area);
                let (width, height) = (r.right - r.left, r.bottom - r.top);
                let Some(node) = found(folder, &tile.way) else {
                    continue;
                };
                let round = tile.round(dpi);
                // From the edges to the words.
                let (side, top) = if tile.first() {
                    (p(9), p(5))
                } else {
                    (p(6), p(3))
                };
                let name = node.name.to_string_lossy();
                let size = (self.say)(node.bytes, uk);
                let line = |y: i32, side: i32| RECT {
                    left: r.left + side,
                    top: r.top + y,
                    right: r.right - side,
                    bottom: r.top + y + p(16),
                };
                match tile.piece {
                    Piece::Group => {
                        let edge = t.edge(shade::CARD_EDGE);
                        crate::ink::framed(dc, r, round, t.fill(GROUND << 8 | 255), edge);
                        let used = crate::ink::measure(t.note, &size).map_or(0, |(w, _)| w);
                        let head = line(top, side);
                        let mut title = head;
                        // A short name is more than a size without a name.
                        if width - 2 * side - used >= p(60) {
                            label(dc, head, &size, t.note, t.faint, DT_RIGHT);
                            title.right -= used + p(8);
                        }
                        label(dc, title, &name, t.caption, t.text, DT_LEFT);
                    }
                    Piece::Whole => {
                        if t.contrast {
                            crate::ink::framed(dc, r, round, t.bg, t.text);
                        } else {
                            crate::ink::rounded(dc, r, round, tint(node));
                        }
                        let room = width - 2 * side;
                        // Two letters of a name say nothing, and a part of a
                        // number says something wrong.
                        let fits = |font, text, least| {
                            room >= least
                                || crate::ink::measure(font, text).is_some_and(|(w, _)| w <= room)
                        };
                        if height < top + p(18) || !fits(t.small, &name, p(52)) {
                            continue;
                        }
                        label(dc, line(top, side), &name, t.small, t.text, DT_LEFT);
                        if height >= top + p(38) && fits(t.note, &size, p(80)) {
                            label(dc, line(top + p(17), side), &size, t.note, t.soft, DT_LEFT);
                        }
                    }
                    Piece::Rest => {
                        let color = crate::ink::blend(rgb(paint::STAGE), rgb(0xffffff), 14);
                        if t.contrast {
                            crate::ink::framed(dc, r, round, t.bg, t.text);
                        } else {
                            crate::ink::rounded(dc, r, round, color);
                        }
                        if width >= p(64) && height >= top + p(18) {
                            let name = if uk {
                                "Дрібні файли"
                            } else {
                                "Small files"
                            };
                            label(dc, line(top, side), name, t.note, t.muted, DT_LEFT);
                        }
                    }
                }
            }
        };
        crate::ink::together(dc, whole, || self.on_show(paint));
    }

    /// The piece under the pointer, or the one that the keys chose.
    fn mark(&self, dc: HDC, t: &Theme, dpi: u32) {
        let tiles = self.tiles.borrow();
        let Some(tile) = self.chosen.get().and_then(|n| tiles.get(n)) else {
            return;
        };
        let (r, round) = (tile.area, tile.round(dpi));
        // A ground of high contrast would hide what is in the piece.
        if !t.contrast {
            crate::ink::rounded(dc, r, round, rgba(shade::PRESSED));
        }
        let (color, width) = if self.keys.get() || t.contrast {
            (t.accent, pixels(2, dpi))
        } else {
            (t.edge(shade::HOVER_EDGE), pixels(1, dpi))
        };
        crate::ink::ring(dc, r, round, width, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, bytes: u64) -> Node {
        let what = What::File(Use::Images);
        let name = name.into();
        Node { name, bytes, what }
    }

    fn folder(name: &str, all: Vec<Node>) -> Node {
        let bytes = all.iter().map(|n| n.bytes).sum();
        let (files, mut shares) = (all.len() as u64, Shares::default());
        shares[Use::Images as usize] = bytes;
        let inside = Inside { files, shares, all };
        let what = What::Folder(Box::new(inside));
        let name = name.into();
        Node { name, bytes, what }
    }

    fn map() -> Map {
        let deep = folder("deep", vec![file("a.jpg", 5_000), file("b.jpg", 1_000)]);
        let trip = folder(
            "trip",
            vec![deep, file("c.jpg", 2_000), file("tiny.jpg", 1)],
        );
        let root = folder("root", vec![trip, file("d.jpg", 3_000), file("e.jpg", 999)]);
        let space = Space { root, skipped: 0 };
        let say = |bytes, _| format!("{bytes} B");
        let map = Map::new(space, r"C:\root".into(), "root".into(), say);
        map.fit(AREA, 96);
        map
    }

    const AREA: RECT = RECT {
        left: 10,
        top: 20,
        right: 810,
        bottom: 620,
    };

    #[test]
    fn a_map_comes_from_its_piece_and_stops_at_once_without_motion() {
        let piece = RECT {
            left: 100,
            top: 50,
            right: 300,
            bottom: 250,
        };
        assert_eq!(between(piece, AREA, 0.0), piece);
        assert_eq!(between(piece, AREA, 1.0), AREA);
        let map = map();
        for step in [true, false] {
            map.drawn.replace(Surface::new(800, 600));
            if step {
                assert_eq!(map.follow(0), Step::Folder);
            } else {
                assert!(map.up());
            }
            assert!(map.last.borrow().is_some());
            // Without a window nothing moves, and the last picture goes.
            map.advance(HWND::default());
            assert!(map.last.borrow().is_none());
            assert_eq!(map.share.get(), 1.0);
            map.fit(AREA, 96);
        }
    }

    fn square(r: RECT) -> i64 {
        i64::from(r.right - r.left) * i64::from(r.bottom - r.top)
    }

    #[test]
    fn every_piece_is_as_large_as_its_share_and_none_lies_on_another() {
        let amounts = [500., 300., 100., 60., 30., 10.];
        let places = squares(&amounts, [0., 0., 40., 25.]);
        for (amount, [x, y, w, h]) in amounts.iter().zip(&places) {
            assert!((w * h - amount).abs() < 1e-6);
            assert!(*x >= 0. && *y >= 0. && x + w < 40.001 && y + h < 25.001);
        }
        for dpi in [96, 120, 144, 192] {
            let map = map();
            map.fit(AREA, dpi);
            let tiles = map.tiles.borrow();
            let steps = tiles.iter().map(|t| t.way.len()).max();
            assert_eq!(steps, Some(3), "{dpi}");
            for (n, tile) in tiles.iter().enumerate() {
                for other in &tiles[n + 1..] {
                    let mut both = RECT::default();
                    let meet = unsafe { IntersectRect(&mut both, &tile.area, &other.area) };
                    // A piece lies whole in its folder or not on it at all.
                    let inner = tile.piece == Piece::Group && other.way.starts_with(&tile.way);
                    assert_eq!(meet.as_bool(), inner, "{dpi}: {tile:?} {other:?}");
                    assert!(!inner || both == other.area, "{dpi}: {tile:?} {other:?}");
                }
            }
            let first = tiles.iter().filter(|t| t.first());
            let part = first.map(|t| square(t.area)).sum::<i64>() as f64;
            assert!(part / square(AREA) as f64 > 0.95, "{dpi}");
        }
    }

    #[test]
    fn a_folder_opens_as_the_next_map_and_a_file_is_only_told() {
        let map = map();
        assert_eq!((map.title().as_str(), map.inner()), ("root", false));
        assert!(!map.up());
        assert_eq!(map.sums(), (3, 12_000, [0, 12_000, 0, 0, 0, 0, 0]));
        let at = |way: &[usize]| {
            let tiles = map.tiles.borrow();
            tiles
                .iter()
                .position(|t| t.way == way && t.piece != Piece::Rest)
        };
        // The keys go over the pieces of this folder alone.
        map.next(true);
        assert_eq!(map.chosen(), at(&[0]));
        assert_eq!(map.words(true), "root  ›  trip, 67 % 8001 B");
        map.next(true);
        map.next(true);
        map.next(true);
        assert_eq!(map.chosen(), at(&[2]));
        map.next(false);
        assert_eq!(map.chosen(), at(&[1]));
        assert!(map.by_keys());
        let file = PathBuf::from(r"C:\root\trip\c.jpg");
        assert_eq!(map.follow(at(&[0, 1]).unwrap()), Step::File(file));
        assert_eq!(map.follow(at(&[0, 0]).unwrap()), Step::Folder);
        assert_eq!(map.path(), PathBuf::from(r"C:\root\trip\deep"));
        assert_eq!((map.title().as_str(), map.chosen()), ("deep", None));
        assert!(map.up() && map.up() && !map.up());
        // What is too small for a piece is told together.
        map.fit(AREA, 96);
        let small = |t: &Tile| t.piece == Piece::Rest;
        let rest = map.tiles.borrow().iter().position(small);
        if let Some(rest) = rest {
            assert_eq!(map.follow(rest), Step::Nothing);
        }
    }
}
