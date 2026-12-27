//! Draw only the visible source range. The pixels come from our bounded
//! local decoder. Never ask GDI to parse a file or allocate a zoomed bitmap.
use super::{
    geometry::TOOLS,
    panel::{BARS, EDGE, ROW, SWATCH},
    *,
};
use crate::{
    surface::Surface,
    theme::{corner, rgb, shade},
    workspace::chrome::{block, label},
};
use new_win::native::local::image::Bitmap;

fn clipped(source: i32, start: i32, end: i32, lo: i32, hi: i32) -> (i32, i32, i32, i32) {
    let span = f64::from(end - start);
    let ratio = f64::from(source) / span;
    let first = (f64::from(lo - start) * ratio)
        .floor()
        .clamp(0., f64::from(source - 1)) as i32;
    let last = (f64::from(hi - start) * ratio)
        .ceil()
        .clamp(f64::from(first + 1), f64::from(source)) as i32;
    let at = |v| start + (f64::from(v) / ratio).round() as i32;
    (first, last - first, at(first), at(last) - at(first))
}

pub(super) fn blit(dc: HDC, image: &Bitmap, dest: RECT, visible: RECT) -> bool {
    if image.width == 0
        || image.height == 0
        || image.width > 16384
        || image.height > 16384
        || image.pixels.len() != image.width as usize * image.height as usize * 4
        || dest.right <= dest.left
        || dest.bottom <= dest.top
        || visible.right <= visible.left
        || visible.bottom <= visible.top
    {
        return false;
    }
    let w = image.width as i32;
    let h = image.height as i32;
    let (sx, sw, x, dw) = clipped(w, dest.left, dest.right, visible.left, visible.right);
    let (sy, sh, y, dh) = clipped(h, dest.top, dest.bottom, visible.top, visible.bottom);
    // Describe only the visible rows, always starting at source y=0.
    // GDI's copy and stretch paths can disagree on the origin of a
    // partially cropped top-down DIB. Keep the full stride for x offsets.
    let stride = w as usize * 4;
    let rows = &image.pixels[sy as usize * stride..(sy + sh) as usize * stride];
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -sh,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    crate::ink::settle(dc);
    unsafe {
        let saved = SaveDC(dc);
        if saved == 0 {
            return false;
        }
        let clipped =
            IntersectClipRect(dc, visible.left, visible.top, visible.right, visible.bottom);
        if dw < sw || dh < sh {
            SetStretchBltMode(dc, HALFTONE);
            let _ = SetBrushOrgEx(dc, 0, 0, None);
        } else {
            SetStretchBltMode(dc, COLORONCOLOR);
        }
        let lines = if clipped == RGN_ERROR {
            0
        } else {
            StretchDIBits(
                dc,
                x,
                y,
                dw,
                dh,
                sx,
                0,
                sw,
                sh,
                Some(rows.as_ptr().cast()),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            )
        };
        let _ = RestoreDC(dc, saved);
        lines != 0 && lines != GDI_ERROR
    }
}

/// Takes the corners off a picture that lies on a plain colour.
pub(super) fn round(dc: HDC, r: RECT, diameter: i32, ground: COLORREF) {
    let width = diameter / 4 + 1;
    let around = RECT {
        left: r.left - width,
        top: r.top - width,
        right: r.right + width,
        bottom: r.bottom + width,
    };
    crate::ink::ring(dc, around, diameter + 2 * width, width, ground);
}

/// What a card says until the content of the file is there.
pub(in crate::workspace) const OPENING: (&str, &str) = ("Loading preview…", "Відкриваю перегляд…");
pub(in crate::workspace::controls) const CARD: u32 = 0x1b1b1b;
pub(super) const STAGE: u32 = 0x0f0f0f;

/// The rest of the window under a card, from the title bar down.
pub(in crate::workspace::controls) fn around(
    dc: HDC,
    r: RECT,
    behind: Option<&Surface>,
    t: &Theme,
    dpi: u32,
) {
    let copied = behind.filter(|_| !t.contrast).is_some_and(|behind| {
        let from = Some(behind.destination());
        let top = pixels(TOP, dpi);
        crate::ink::settle(dc);
        unsafe { BitBlt(dc, r.left, r.top, r.right, r.bottom, from, 0, top, SRCCOPY) }.is_ok()
    });
    if !copied {
        block(dc, r, 0, if t.contrast { t.bg } else { rgb(0x0d0d0d) });
    }
}

/// The outline of a card. What reaches its edge is drawn before.
pub(in crate::workspace::controls) fn outline(dc: HDC, l: Layout, t: &Theme, focused: bool) {
    let p = |v| pixels(v, l.dpi);
    let (ink, width) = if focused {
        (t.accent, p(2))
    } else {
        (t.edge(shade::WINDOW_EDGE), p(1))
    };
    crate::ink::ring(dc, l.body(), p(corner::SHEET), width, ink);
}

impl Canvas {
    pub(in crate::workspace::controls) fn paint(
        &self,
        info: &DRAWITEMSTRUCT,
        t: &Theme,
        mouse: bool,
    ) {
        let focus = info.itemState.0 & ODS_FOCUS.0 != 0;
        if let Some(player) = self.player.get()
            && info.CtlID == u32::from(player.track)
        {
            self.paint_track(info, t, player, focus && !mouse);
            return;
        }
        if self.paint_picture(info.hDC) || self.paint_film(info.hDC, t) {
            return;
        }
        if !focus {
            self.left.set(true);
        }
        if let Some(map) = self.map.get() {
            map.advance(info.hwndItem);
        }
        let bounds = info.rcItem;
        let (w, h) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
        let focus = focus && !mouse && self.left.get();
        let draw = |dc| self.compose(dc, bounds, t, focus);
        let mut scratch = self.scratch.borrow_mut();
        if !scratch.as_ref().is_some_and(|s| s.fits(w, h)) {
            *scratch = Surface::new(w, h);
        }
        if !scratch
            .as_mut()
            .is_some_and(|s| s.draw(info.hDC, (w, h), draw, |_, _| {}))
        {
            draw(info.hDC);
        }
    }

    /// Only the next picture of a film, without the card around it.
    fn paint_film(&self, dc: HDC, t: &Theme) -> bool {
        let area = self.image_area();
        let mut clip = RECT::default();
        if !self.film.get()
            || self.notice.get().is_some()
            || unsafe { GetClipBox(dc, &mut clip) } == RGN_ERROR
            || !player::inside(area, clip)
        {
            return false;
        }
        let (scratch, picture) = (self.scratch.borrow(), self.picture.borrow());
        let (Some(scratch), Some(picture)) = (scratch.as_ref(), picture.as_ref()) else {
            return false;
        };
        let from = scratch.destination();
        block(from, area, 0, if t.contrast { t.bg } else { rgb(STAGE) });
        if !self.image(from, t, picture) {
            return false;
        }
        crate::ink::settle(from);
        crate::ink::settle(dc);
        let (w, h) = (area.right - area.left, area.bottom - area.top);
        let (x, y) = (area.left, area.top);
        unsafe { BitBlt(dc, x, y, w, h, Some(from), x, y, SRCCOPY) }.is_ok()
    }

    fn tr(&self, en: &'static str, uk: &'static str) -> &'static str {
        if self.uk.get() { uk } else { en }
    }

    pub(super) fn compose(&self, dc: HDC, bounds: RECT, t: &Theme, focused: bool) {
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return;
            }
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SelectObject(dc, GetStockObject(DC_PEN));
            SetBkMode(dc, TRANSPARENT);
            if self.layout.get().full {
                block(dc, bounds, 0, if t.contrast { t.bg } else { rgb(0) });
                if let Some(player) = self.player.get() {
                    self.paint_stage(dc, t, player);
                }
            } else {
                let behind = self.behind.borrow();
                around(dc, bounds, behind.as_deref(), t, self.layout.get().dpi);
                self.card(dc, t, focused);
            }
            let _ = RestoreDC(dc, saved);
        }
    }

    fn card(&self, dc: HDC, t: &Theme, focused: bool) {
        let layout = self.layout.get();
        let r = |x, y, w, h| layout.rect(x, y, w, h);
        let p = |v| pixels(v, layout.dpi);
        let (w, h) = (layout.width, layout.height);
        let stage = layout.stage_width();
        let color = |hex| if t.contrast { t.bg } else { rgb(hex) };
        let line = |area| block(dc, area, 0, t.edge(shade::LINE));
        block(dc, layout.body(), p(corner::SHEET), color(CARD));
        let picture = self.picture.borrow();
        let icon = r(17, 16, 22, 22);
        let pair = self.pair.get();
        let image = picture
            .as_ref()
            .filter(|_| self.page.get().is_none() && pair.is_none());
        if self.known.folder && !t.contrast {
            crate::ink::folder(dc, icon, true);
        } else if !image.is_some_and(|image| cover(dc, image, icon, p(8), color(CARD))) {
            let (glyph, tint) = self.known.icon;
            let tint = if t.contrast { t.text } else { rgb(tint) };
            crate::ink::mark(dc, icon, glyph, (t.symbol, p(20)), tint, DT_CENTER);
        }
        let end = match pair {
            None => layout.arrows(self.place_width())[0],
            // Nothing but the buttons at the end of the line.
            Some(_) if w < 800 => w - 159,
            Some(_) => w - 44,
        };
        let name = r(51, 16, end - 63, 22);
        label(dc, name, &self.title(), t.bold, t.text, DT_LEFT);
        if let Some(area) = layout.counter(self.place_width()) {
            let [x, y, w, h] = area;
            label(dc, r(x, y, w, h), &self.place(), t.note, t.faint, DT_CENTER);
        }
        if layout.image_visible() {
            // It reaches the edge of the card and shares its corner.
            let ground = color(STAGE);
            block(dc, r(0, TOP, stage, h - TOP), p(corner::SHEET), ground);
            block(dc, r(0, TOP, stage, 20), 0, ground);
            if layout.side > 0 {
                block(dc, r(stage - 20, h - 20, 20, 20), 0, ground);
                line(r(stage, TOP, 1, h - TOP));
            }
            self.content(dc, t, picture.as_ref());
        }
        line(r(0, TOP, w, 1));
        if layout.side > 0 {
            self.details(dc, t);
        }
        if let Some((en, uk)) = self.notice.get()
            && (self.alive() || !layout.image_visible())
        {
            let span = if layout.image_visible() { stage } else { w };
            let line = r(12, TOP + 2, span - 24, 22);
            label(dc, line, self.tr(en, uk), t.small, t.accent, DT_CENTER);
        }
        outline(dc, layout, t, focused);
    }

    fn content(&self, dc: HDC, t: &Theme, picture: Option<&Picture>) {
        let layout = self.layout.get();
        let r = |x, y, w, h| layout.rect(x, y, w, h);
        let p = |v| pixels(v, layout.dpi);
        if let Some(player) = self.player.get() {
            self.paint_stage(dc, t, player);
            return;
        }
        if let Some(map) = self.map.get().filter(|map| !map.empty()) {
            self.paint_map(dc, t, map);
            return;
        }
        if let Some(picture) = picture {
            if !self.image(dc, t, picture) {
                let text = self.tr("Image unavailable", "Зображення недоступне");
                label(dc, layout.viewport(), text, t.body, t.text, DT_CENTER);
            }
        } else if !self.text() {
            let opening = self.notice.get() == Some(OPENING)
                && self.paint_opening(dc, t, self.tr(OPENING.0, OPENING.1));
            if !opening {
                self.absent(dc, layout.viewport(), t);
            }
            return;
        }
        let top = layout.height - TOOLS;
        let line = r(0, top, layout.stage_width(), 1);
        block(dc, line, 0, t.edge(shade::LINE));
        let y = layout.tools();
        if let Some((_, count)) = self.page.get() {
            let [(x, width), (at, room)] = layout.pager(count);
            // The field with the number lies on it.
            block(dc, r(x, y + 2, width, 26), p(corner::CELL), t.field);
            let line = r(at, y, room, 30);
            let count = format!("/   {count}");
            label(dc, line, &count, t.small, t.soft, DT_LEFT);
        }
        if self.text() {
            let all = self.matches.get().map_or(0, |(_, all)| all);
            let [[x, y, w, h], [at, _, room, _]] = layout.search(all);
            let area = r(x, y, w, h);
            let round = p(corner::BUTTON);
            let edge = t.edge(shade::FIELD_EDGE);
            crate::ink::framed(dc, area, round, t.field, edge);
            if self.looking.get() {
                crate::ink::ring(dc, area, round, p(2), t.accent);
            }
            let tint = if self.looking.get() {
                t.accent
            } else {
                t.muted
            };
            let icon = r(x + 7, y, 24, h);
            crate::ink::mark(dc, icon, "\u{e721}", (t.symbol, p(15)), tint, DT_CENTER);
            if let Some((now, all)) = self.matches.get() {
                let (text, tint) = match all {
                    0 => (self.tr("None", "Немає").into(), t.muted),
                    _ => (format!("{now} / {all}"), t.soft),
                };
                label(dc, r(at, y, room, h), &text, t.note, tint, DT_LEFT);
            }
        }
    }

    fn image(&self, dc: HDC, t: &Theme, picture: &Picture) -> bool {
        if let Some(pair) = self.pair.get() {
            return self.paint_pair(dc, t, pair, picture);
        }
        let view = self.view();
        let dest = view.image(self.zoom.get());
        let (width, height) = (dest.right - dest.left, dest.bottom - dest.top);
        let image = picture.raster(width as u32, height as u32);
        let drawn = blit(dc, image, dest, view.area);
        // A page keeps its corners, as paper does.
        if drawn && self.page.get().is_none() {
            let shown = self.image_area();
            let side = (shown.right - shown.left).min(shown.bottom - shown.top);
            let ground = if t.contrast { t.bg } else { rgb(STAGE) };
            round(
                dc,
                shown,
                pixels(14, self.layout.get().dpi).min(side),
                ground,
            );
        }
        drawn
    }

    /// The reason stands where the content would be.
    fn absent(&self, dc: HDC, area: RECT, t: &Theme) {
        let p = |v| pixels(v, self.layout.get().dpi);
        let middle = (area.top + area.bottom) / 2;
        let icon = RECT {
            top: middle - p(60),
            bottom: middle - p(12),
            ..area
        };
        let (glyph, _) = self.known.icon;
        label(dc, icon, glyph, t.large_symbol, t.muted, DT_CENTER);
        let (en, uk) = self.notice.get().unwrap_or_default();
        let text = RECT {
            top: middle,
            bottom: middle + p(28),
            ..area
        };
        label(dc, text, self.tr(en, uk), t.body, t.soft, DT_CENTER);
        let seen = self.seen.borrow();
        let seen = seen.as_ref().map(|seen| seen.load(Relaxed));
        if let Some(seen) = seen.filter(|&seen| seen > 0) {
            let line = RECT {
                top: text.bottom,
                bottom: text.bottom + p(22),
                ..area
            };
            let files = self.tr("Files:", "Файлів:");
            let count = format!("{files} {}", counted(seen));
            label(dc, line, &count, t.note, t.faint, DT_CENTER);
        }
    }

    fn details(&self, dc: HDC, t: &Theme) {
        let l = self.layout.get();
        let (left, width) = (l.stage_width() + EDGE, l.side - 2 * EDGE);
        let r = |x, y, w, h| l.rect(left + x, y, w, h);
        let p = |v| pixels(v, l.dpi);
        let line = |y| block(dc, r(0, y, width, 1), 0, t.edge(shade::LINE));
        // The names take two fifths, but not more than they need.
        let part = width.min(270) * 2 / 5;
        let field = |y, name: &str, value: &str| {
            label(dc, r(0, y, part, ROW), name, t.note, t.faint, DT_LEFT);
            let value_at = r(part + 4, y, width - part - 4, ROW);
            label(dc, value_at, value, t.small, t.text, DT_RIGHT);
            if value.is_empty() && self.known.folder && !self.alive() {
                let bar = r(width - 56, y + 5, 56, 8);
                block(dc, bar, p(8), t.edge(shade::LINE));
            }
        };
        let panel = self.panel();
        for (y, name, value) in &panel.rows {
            let Some((_, of)) = panel.dots.iter().find(|(at, _)| at == y) else {
                field(*y, name, value);
                continue;
            };
            block(dc, r(0, *y + 5, 8, 8), p(8), map::Map::tint(*of, t));
            label(dc, r(17, *y, part, ROW), name, t.note, t.soft, DT_LEFT);
            let value_at = r(part + 21, *y, width - part - 21, ROW);
            label(dc, value_at, value, t.small, t.text, DT_RIGHT);
        }
        for &(y, n) in &panel.heads {
            self.paint_head(dc, t, n, r(0, y - 1, width, ROW + 2));
        }
        panel.lines.iter().copied().for_each(line);
        if let Some(y) = panel.colors {
            let (name, tint) = match self.taken.get() {
                Some(hex) => (format!("#{hex:06X}"), t.accent),
                None => (self.tr("Colors", "Кольори").into(), t.faint),
            };
            label(dc, r(0, y, part, SWATCH), &name, t.note, tint, DT_LEFT);
        }
        let picture = self.picture.borrow();
        if let (Some(y), Some(picture)) = (panel.light, picture.as_ref()) {
            let name = self.tr("Brightness", "Яскравість");
            label(dc, r(0, y, width, ROW), name, t.note, t.faint, DT_LEFT);
            // Dark on the left, the highest bar takes the whole height.
            let area = r(0, y + ROW + 6, width, BARS);
            let (span, high) = (area.right - area.left, area.bottom - area.top);
            let count = picture.light.len() as i32;
            for (n, &share) in picture.light.iter().enumerate() {
                let left = area.left + n as i32 * span / count;
                let bar = RECT {
                    left,
                    right: left + (span / count - p(2)).max(p(2)),
                    top: area.bottom - (i32::from(share) * high / 255).max(p(1)),
                    bottom: area.bottom,
                };
                block(
                    dc,
                    bar,
                    p(2),
                    if t.contrast { t.text } else { rgb(0x8d84c4) },
                );
            }
        }
        if let (Some(y), Some((name, tint))) = (panel.label, self.known.label) {
            let caption = self.tr("Label", "Мітка");
            let name = name[usize::from(self.uk.get())];
            field(y, caption, name);
            let tint = if t.contrast { t.text } else { rgb(tint) };
            let used = crate::ink::measure(t.small, name).map_or(0, |(w, _)| w);
            let mut dot = r(width, y + 6, 0, 7);
            dot.right -= used + p(8);
            dot.left = dot.right - p(7);
            block(dc, dot, p(7), tint);
        }
    }
}

/// The middle of a picture in a small square.
fn cover(dc: HDC, picture: &Picture, r: RECT, diameter: i32, ground: COLORREF) -> bool {
    let (w, h) = (picture.bitmap.width as f64, picture.bitmap.height as f64);
    let (width, height) = (r.right - r.left, r.bottom - r.top);
    let scale = (f64::from(width) / w).max(f64::from(height) / h);
    let (w, h) = ((w * scale).ceil() as i32, (h * scale).ceil() as i32);
    let (left, top) = (r.left - (w - width) / 2, r.top - (h - height) / 2);
    let dest = RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    };
    let drawn = blit(dc, picture.raster(w as u32, h as u32), dest, r);
    if drawn {
        round(dc, r, diameter, ground);
    }
    drawn
}
