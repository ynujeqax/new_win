//! Alternate view of the same owner-data list. Windows owns focus, scrolling
//! and accessibility. Hit testing uses the bounds of the painted cards.
use super::*;
mod arrival;
mod marquee;
use crate::workspace::chrome::{Emblem, block, empty_tile, fills, kind_tile, label, panel};
pub(in crate::workspace) use arrival::{arrive, share};
pub(super) use marquee::outline;
pub(in crate::workspace) use marquee::{Band, Mode, Slots, preview};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workspace) struct Grid {
    dx: i32,
    dy: i32,
    side: i32,
    above: i32,
    dpi: u32,
}

/// The free room on both sides. It also has the place of the scroll bar.
pub(in crate::workspace) const BESIDE: i32 = 21;
/// From the top of the list to the first tiles. The list begins right at the
/// line above it, so the tiles go under that line when they are scrolled.
pub(in crate::workspace) const ABOVE: i32 = 16;

/// The usual size of the tiles, in thousandths of the slider.
pub(in crate::workspace) const USUAL: i32 = 670;

/// The widest place for a tile. The largest one is as wide as a thumbnail.
fn widest(size: i32) -> i32 {
    let (least, most) = (150.0_f32, 531.0_f32);
    (least * (most / least).powf(size as f32 / 1000.0)).round() as i32
}

impl Grid {
    // Dimensions passed by Files are logical. The list and its scroll origin
    // use physical pixels, including at fractional DPI.
    pub(in crate::workspace) fn fit(width: i32, height: i32, size: i32, dpi: u32) -> Self {
        let room = (width - 2 * BESIDE + 2).max(80);
        let widest = widest(size);
        let target = (height - 38).clamp(96, widest);
        let columns = (room + target - 1) / target;
        let pitch = (room / columns).min(widest * 333 / 350);
        let side = pitch - 19;
        Self {
            dx: pixels(pitch, dpi),
            dy: pixels(side + 57, dpi),
            side: pixels(side, dpi),
            above: pixels(ABOVE, dpi),
            dpi,
        }
    }

    fn client(self, hwnd: HWND) -> (usize, i32) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(hwnd, &mut r);
        }
        ((r.right / self.dx).max(1) as usize, r.bottom.max(0))
    }

    pub(super) fn first(self, hwnd: HWND) -> usize {
        let mut point = POINT::default();
        send(
            hwnd,
            LVM_GETORIGIN,
            0,
            std::ptr::from_mut(&mut point) as isize,
        );
        (point.y.max(0) / self.dy) as usize * self.client(hwnd).0
    }

    pub(in crate::workspace) fn page(self, hwnd: HWND) -> usize {
        let (columns, height) = self.client(hwnd);
        columns * (height / self.dy).max(1) as usize
    }

    pub(in crate::workspace) fn columns(self, hwnd: HWND) -> usize {
        self.client(hwnd).0
    }

    /// Visible rows plus at most one line below them. In large icon view
    /// LVM_GETCOUNTPERPAGE returns the entire data set.
    pub(in crate::workspace) fn viewport(self, hwnd: HWND, count: usize) -> std::ops::Range<usize> {
        let start = self.first(hwnd).min(count);
        start..(start + self.capacity(hwnd)).min(count)
    }

    pub(in crate::workspace) fn capacity(self, hwnd: HWND) -> usize {
        let (columns, height) = self.client(hwnd);
        let lines = (height + self.dy - 1) / self.dy + 1;
        columns * lines as usize
    }

    pub(in crate::workspace) fn edge(self) -> u32 {
        self.side as u32
    }

    pub(super) fn image(self, r: RECT) -> RECT {
        let left = r.left + (r.right - r.left - self.side) / 2;
        let top = r.top + self.above;
        RECT {
            left,
            top,
            right: left + self.side,
            bottom: top + self.side,
        }
    }

    pub(super) fn caption(self, image: RECT) -> RECT {
        RECT {
            top: image.bottom + pixels(11, self.dpi),
            bottom: image.bottom + pixels(35, self.dpi),
            ..image
        }
    }

    pub(in crate::workspace) fn target(self, r: RECT) -> RECT {
        let image = self.image(r);
        let border = pixels(5, self.dpi);
        RECT {
            left: image.left - border,
            top: image.top - border,
            right: image.right + border,
            bottom: self.caption(image).bottom,
        }
    }

    pub(super) fn anchor(self, r: RECT) -> (i32, i32) {
        // The native text hit zone is centered and can be much narrower
        // than the painted caption. The icon area spans the whole tile.
        (r.left + (r.right - r.left) / 2, self.image(r).bottom)
    }
}

pub(in crate::workspace) fn grid(hwnd: HWND) -> Option<Grid> {
    let id = unsafe { GetDlgCtrlID(hwnd) } as u16;
    STATE.with_borrow(|s| s.galleries.get(&id).copied())
}

/// One row whose picture has come. The others keep what they show.
pub(in crate::workspace) fn repaint(hwnd: HWND, row: usize) {
    let area = row_bounds(hwnd, row).map(|r| grid(hwnd).map_or(r, |grid| grid.target(r)));
    unsafe {
        let _ = InvalidateRect(Some(hwnd), area.as_ref().map(std::ptr::from_ref), false);
    }
}

/// Change presentation without rebinding the data or replacing the HWND.
/// Never hold a borrow of STATE while sending synchronous native messages.
pub(in crate::workspace) fn configure(
    hwnd: HWND,
    id: u16,
    size: Option<i32>,
    [width, height, above]: [i32; 3],
    dpi: u32,
) -> bool {
    let enabled = size.is_some();
    let new = size.map(|size| Grid {
        above: pixels(above, dpi),
        ..Grid::fit(width, height, size, dpi)
    });
    let prior = grid(hwnd);
    if new == prior {
        return false;
    }
    let images = if let Some(g) = new {
        // Only the height is needed. There is no per-file image list.
        let images = unsafe { ImageList_Create(1, g.side + pixels(28, dpi), ILC_COLOR32, 0, 1) };
        if images.is_invalid() {
            return false;
        }
        images
    } else {
        HIMAGELIST::default()
    };
    if prior.is_some() != enabled {
        let mode = if enabled {
            LV_VIEW_ICON
        } else {
            LV_VIEW_DETAILS
        };
        if send(hwnd, LVM_SETVIEW, mode as usize, 0) != 1 {
            if !images.is_invalid() {
                unsafe {
                    let _ = ImageList_Destroy(Some(images));
                }
            }
            return false;
        }
    }
    let old = HIMAGELIST(send(
        hwnd,
        LVM_SETIMAGELIST,
        LVSIL_NORMAL as usize,
        images.0,
    ));
    if !old.is_invalid() {
        unsafe {
            let _ = ImageList_Destroy(Some(old));
        }
    }
    if let Some(g) = new {
        send(hwnd, LVM_SETICONSPACING, 0, (g.dx | (g.dy << 16)) as isize);
    }
    STATE.with_borrow_mut(|s| {
        if let Some(g) = new {
            s.galleries.insert(id, g);
        } else {
            s.galleries.remove(&id);
        }
    });
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
    true
}

pub(super) fn draw(
    info: &NMCUSTOMDRAW,
    id: u16,
    grid: Grid,
    selected: bool,
    focused: bool,
) -> LRESULT {
    let r = info.rc;
    // Measuring icon labels also sends item prepaint with an empty rectangle.
    if r.right <= r.left || r.bottom <= r.top {
        return LRESULT(CDRF_DODEFAULT as isize);
    }
    STATE.with_borrow(|s| {
        let (Some(theme), Some(rows)) = (&s.theme, s.tables.get(&id)) else {
            return;
        };
        let row = info.dwItemSpec;
        if row >= rows.len() {
            return;
        }
        let (selected, focused) = match s.band {
            Some((owner, band)) if owner == id => (band.selected(grid.target(r), selected), false),
            _ => (selected, focused),
        };
        let paint = Card {
            dc: info.hdc,
            t: theme,
            grid,
            share: arrival::share(info.hdr.hwndFrom, row),
        };
        let saved = unsafe { SaveDC(info.hdc) };
        if saved == 0 {
            return;
        }
        // One drawing for all parts. The card can be wider than its place in the list.
        let card = grid.target(r);
        let whole = RECT {
            left: r.left.min(card.left),
            top: r.top.min(card.top),
            right: r.right.max(card.right),
            bottom: r.bottom.max(card.bottom),
        };
        crate::ink::together(info.hdc, whole, || {
            paint.draw(r, rows.as_ref(), row, selected, focused);
            draw_name_frame(info.hdc, id, row, s, theme);
        });
        unsafe {
            let _ = RestoreDC(info.hdc, saved);
        }
    });
    LRESULT(CDRF_SKIPDEFAULT as isize)
}

struct Card<'a> {
    dc: HDC,
    t: &'a Theme,
    grid: Grid,
    /// How much of its picture is there.
    share: f32,
}

impl Card<'_> {
    /// A picture that does not fill the tile is seen whole on a ground.
    fn picture(&self, tile: RECT, image: &crate::surface::Surface) -> bool {
        let round = pixels(22, self.grid.dpi);
        if fills(self.dc, tile, round, image) {
            return true;
        }
        empty_tile(self.dc, tile, round, self.t);
        let place = RECT {
            left: tile.left + 1,
            top: tile.top + 1,
            right: tile.right - 1,
            bottom: tile.bottom - 1,
        };
        image.blend_rounded(self.dc, place, round - 2)
    }

    /// What a file shows of its content, with the sign of its kind in a corner.
    fn covered(
        &self,
        tile: RECT,
        image: &crate::surface::Surface,
        rows: &dyn Rows,
        row: usize,
    ) -> bool {
        let (t, px) = (self.t, |v| pixels(v, self.grid.dpi));
        let drawn = if rows.paper(row) {
            empty_tile(self.dc, tile, px(22), t);
            let gap = (tile.right - tile.left) / 12;
            let page = image.fitted(RECT {
                left: tile.left + gap,
                top: tile.top + gap,
                right: tile.right - gap,
                bottom: tile.bottom - gap,
            });
            image.blend_rounded(self.dc, page, px(6))
        } else {
            self.picture(tile, image)
        };
        if drawn && let Some((glyph, tint)) = rows.icon(row) {
            let plate = RECT {
                left: tile.left + px(10),
                top: tile.bottom - px(36),
                right: tile.left + px(36),
                bottom: tile.bottom - px(10),
            };
            let (ground, edge) = (t.fill(0x161616d9), t.edge(0xffffff26));
            crate::ink::framed(self.dc, plate, px(crate::theme::corner::ROW), ground, edge);
            let ink = if t.contrast {
                t.text
            } else {
                crate::theme::rgb(tint)
            };
            crate::ink::mark(self.dc, plate, glyph, (t.symbol, px(15)), ink, DT_CENTER);
        }
        drawn
    }

    fn draw(&self, r: RECT, rows: &dyn Rows, row: usize, selected: bool, focused: bool) {
        let t = self.t;
        let px = |v| pixels(v, self.grid.dpi);
        let side = self.grid.side;
        let image = self.grid.image(r);
        let (x, y) = (image.left, image.top);
        let area = |d| RECT {
            left: x - px(d),
            top: y - px(d),
            right: x + side + px(d),
            bottom: y + side + px(d),
        };
        let bg = panel(t);
        unsafe {
            SelectObject(self.dc, GetStockObject(DC_BRUSH));
            SelectObject(self.dc, GetStockObject(DC_PEN));
            SetBkMode(self.dc, TRANSPARENT);
        }
        fill(self.dc, r, bg);
        if selected || focused {
            block(
                self.dc,
                area(5),
                px(30),
                if focused && !selected {
                    t.text
                } else {
                    t.accent
                },
            );
            block(self.dc, area(if focused { 2 } else { 3 }), px(26), bg);
        }
        let folder = rows.is_folder(row);
        if folder {
            empty_tile(self.dc, area(0), px(22), t);
            let size = (side / 2).min(px(132));
            let offset = (side - size) / 2;
            let (left, top) = (x + offset, y + offset);
            let r = RECT {
                left,
                top,
                right: left + size,
                bottom: top + size,
            };
            if let Some(cover) = rows.cover(row) {
                crate::ink::filled_folder(self.dc, r, !rows.cut(row), &cover, self.share);
            } else {
                let glyph = rows.icon(row).map_or("", |(glyph, _)| glyph);
                crate::ink::signed_folder(self.dc, r, !rows.cut(row), glyph, t.symbol);
            }
        } else if match rows.cover(row) {
            Some(image) => self.covered(area(0), &image, rows, row),
            None => rows
                .thumbnail(row)
                .is_some_and(|image| self.picture(area(0), &image)),
        } {
            if self.share < 1.0 && !t.contrast {
                // What is left of the empty tile.
                let rest = ((1.0 - self.share) * 255.0) as u32;
                let color = crate::theme::rgba(0x11111100 | rest);
                crate::ink::rounded(self.dc, area(0), px(22), color);
            }
        } else {
            let sign = rows.sign(row, true);
            let (glyph, tint) = rows.icon(row).unwrap_or(("\u{e7c3}", 0xc0c0c0));
            let mark = sign
                .as_deref()
                .map_or(Emblem::Glyph(glyph, tint), Emblem::Icon);
            // The caption below tells what it is.
            kind_tile(self.dc, area(0), px(22), mark, "", t, self.grid.dpi);
        }
        if selected {
            let check = RECT {
                left: x + side - px(33),
                right: x + side - px(14),
                top: y + px(12),
                bottom: y + px(31),
            };
            let edge = if t.contrast {
                t.bg
            } else {
                crate::theme::rgb(0x282828)
            };
            crate::ink::framed(self.dc, check, px(19), t.accent, edge);
            let look = (t.small_symbol, px(13));
            let ink = if t.contrast {
                t.bg
            } else {
                crate::theme::rgb(0x222222)
            };
            crate::ink::mark(self.dc, check, "\u{e73e}", look, ink, DT_CENTER);
        }
        let mut name = self.grid.caption(image);
        // Only results from subfolders have a path before the name.
        let text = rows.value(row, 0);
        let text = text.rsplit('\\').next().unwrap_or_default();
        let font = if selected { t.value } else { t.body };
        // The name begins a little before the picture and has its dot after it.
        name.left -= px(1);
        let tint = rows.dot(row).map(|(_, tint)| tint);
        let after = tint.map_or(0, |_| px(17));
        if !folder && side >= px(216) {
            let width = crate::ink::measure(font, text).map_or(side, |(w, _)| w);
            if width + after + px(76) <= side {
                let size = rows.value(row, 2);
                label(
                    self.dc,
                    RECT {
                        left: name.right - px(70),
                        ..name
                    },
                    &size,
                    t.note,
                    t.muted,
                    DT_RIGHT,
                );
                name.right -= px(76);
            }
        }
        if let Some(tint) = tint {
            name.right -= after;
            let width = crate::ink::measure(font, text).map_or(0, |(w, _)| w);
            let left = (name.left + width).min(name.right) + px(10);
            let top = (name.top + name.bottom - px(7)) / 2;
            let dot = RECT {
                left,
                top,
                right: left + px(7),
                bottom: top + px(7),
            };
            let color = crate::theme::rgb(tint);
            block(self.dc, dot, px(7), if t.contrast { t.text } else { color });
        }
        let ink = if rows.cut(row) { t.muted } else { t.text };
        label(self.dc, name, text, font, ink, DT_LEFT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{surface::Surface, theme::rgb};
    use new_win::native::local::image::Bitmap;

    struct Picture(Rc<Surface>);
    impl Rows for Picture {
        fn len(&self) -> usize {
            1
        }
        fn value(&self, _: usize, column: usize) -> String {
            match column {
                0 => "Фото & назва.png",
                1 => "PNG",
                _ => "16 KiB",
            }
            .to_owned()
        }
        fn thumbnail(&self, _: usize) -> Option<Rc<Surface>> {
            Some(self.0.clone())
        }
    }

    #[test]
    fn selection_border_and_square_image_are_drawn_inside_their_cell() {
        let mut bitmap = Bitmap {
            source: (1, 1),
            width: 1,
            height: 1,
            pixels: vec![0x35, 0x72, 0xbd, 255],
        };
        let rows = Picture(Rc::new(Surface::from_image(&bitmap).unwrap()));
        bitmap.width = i32::MAX as u32;
        bitmap.height = bitmap.width;
        assert!(Surface::from_image(&bitmap).is_none());
        for dpi in [96, 120, 144, 168, 192] {
            let mut t = Theme::new(dpi);
            let grid = Grid::fit(1040, 757, USUAL, dpi);
            let dest = Surface::new(grid.dx + 10, grid.dy + 10).unwrap();
            let dc = dest.destination();
            let r = RECT {
                left: 5,
                top: 5,
                right: grid.dx + 5,
                bottom: grid.dy + 5,
            };
            let center = 5 + grid.dx / 2;
            for high_contrast in [false, true] {
                t.contrast = high_contrast;
                t.accent = rgb(0x77adfa);
                let card = Card {
                    dc,
                    t: &t,
                    grid,
                    share: 1.0,
                };
                let saved = unsafe { SaveDC(dc) };
                assert_ne!(saved, 0);
                card.draw(r, &rows, 0, true, false);
                let line = 5 + grid.above - pixels(4, dpi);
                assert_eq!(dest.sample(center, line) & 0xffffff, 0x77adfa);
                assert_eq!(dest.sample(center, 5 + grid.side / 2) & 0xffffff, 0xbd7235);
                assert_eq!(dest.sample(4, 5 + grid.side / 2), 0);
                assert_eq!(dest.sample(r.right, 5 + grid.side / 2), 0);
                card.draw(r, &rows, 0, false, false);
                assert_eq!(dest.sample(center, line) & 0xffffff, rgb(panel(&t).0).0);
                unsafe {
                    assert!(RestoreDC(dc, saved).as_bool());
                }
            }
        }
    }

    #[test]
    fn a_picture_comes_out_of_the_empty_tile() {
        let bitmap = Bitmap {
            source: (1, 1),
            width: 1,
            height: 1,
            pixels: vec![255; 4],
        };
        let rows = Picture(Rc::new(Surface::from_image(&bitmap).unwrap()));
        let mut t = Theme::new(96);
        let grid = Grid::fit(640, 693, USUAL, 96);
        let dest = Surface::new(grid.dx, grid.dy).unwrap();
        let r = RECT {
            right: grid.dx,
            bottom: grid.dy,
            ..Default::default()
        };
        let mut middle = |share, contrast| {
            t.contrast = contrast;
            let (dc, t) = (dest.destination(), &t);
            Card { dc, t, grid, share }.draw(r, &rows, 0, false, false);
            dest.sample(grid.dx / 2, grid.above + grid.side / 2) & 255
        };
        assert_eq!(middle(0.0, false), 0x11);
        assert!((0x78..0x98).contains(&middle(0.5, false)));
        assert_eq!(middle(1.0, false), 255);
        // Nothing half visible in high contrast.
        assert_eq!(middle(0.0, true), 255);
    }

    #[test]
    fn a_file_without_a_picture_has_its_sign_in_the_middle() {
        struct Plain;
        impl Rows for Plain {
            fn len(&self) -> usize {
                1
            }
            fn value(&self, _: usize, _: usize) -> String {
                String::new()
            }
        }
        for dpi in [96, 144] {
            let t = Theme::new(dpi);
            let grid = Grid::fit(640, 693, USUAL, dpi);
            let dest = Surface::new(grid.dx, grid.dy).unwrap();
            let r = RECT {
                right: grid.dx,
                bottom: grid.dy,
                ..Default::default()
            };
            let card = Card {
                dc: dest.destination(),
                t: &t,
                grid,
                share: 1.0,
            };
            card.draw(r, &Plain, 0, false, false);
            let tile = grid.image(r);
            // Away from the line around the tile.
            let edge = pixels(20, dpi);
            let ground = dest.sample(tile.left + edge, tile.top + edge) & 0xffffff;
            let inner = |from: i32, to: i32| from + edge..to - edge;
            let mut seen = (i32::MAX, i32::MAX, 0, 0);
            for y in inner(tile.top, tile.bottom) {
                for x in inner(tile.left, tile.right) {
                    if dest.sample(x, y) & 0xffffff != ground {
                        seen = (seen.0.min(x), seen.1.min(y), seen.2.max(x), seen.3.max(y));
                    }
                }
            }
            let (left, top, right, bottom) = seen;
            let middle = |a: i32, b: i32, from: i32, to: i32| (a + b - from - to + 1).abs();
            assert!(middle(left, right, tile.left, tile.right) <= 4, "{seen:?}");
            assert!(middle(top, bottom, tile.top, tile.bottom) <= 4, "{seen:?}");
            // A third of the tile at most, and more than the 48 px of before.
            assert!((pixels(50, dpi)..=grid.side / 3).contains(&(bottom - top)));
        }
    }

    #[test]
    fn cards_scale_with_the_available_area_and_keep_a_gap() {
        let g = Grid::fit(1040, 757, USUAL, 96);
        assert_eq!((g.side, g.dx, g.dy), (314, 333, 371));
        for dpi in [96, 120, 144, 168, 192] {
            for height in [148, 200, 448, 757] {
                for (width, size) in (280..=2700).flat_map(|w| [0, USUAL, 1000].map(|s| (w, s))) {
                    let g = Grid::fit(width, height, size, dpi);
                    assert!(g.dy <= pixels(height, dpi));
                    assert!(g.dx - g.side >= pixels(17, dpi));
                    assert!(g.dy - g.side >= pixels(51, dpi));
                    assert!(g.dx < pixels(width, dpi));
                    assert!(g.side >= pixels(50, dpi));
                }
            }
        }
        let sides = [0, 335, USUAL, 1000].map(|size| Grid::fit(1040, 757, size, 96).side);
        assert_eq!(sides, [123, 181, 314, 481]);
    }
}
