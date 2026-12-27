//! The stage of a sound or a video. The buttons over it are controls of their
//! own, this draws the picture, the track and the times.
use super::{paint::blit, *};
use crate::{
    surface::Surface,
    theme::{corner, rgb, rgba},
    workspace::chrome::{block, empty_tile, fills, label},
};
use new_win::native::local::image::Bitmap;
use new_win::native::local::media::{self, BARS, Media};
use std::time::Duration;
use windows::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, SetThreadExecutionState};

const STAGE: u32 = 0x0f0f0f;
/// Rows under the picture on a full screen.
const STRIP: i32 = 88;
/// The corners of the picture on the card.
const CORNER: i32 = 6;
/// The room for the handle at both ends of the line of a track.
const EDGE: i32 = 6;
/// A bar of a sound and the gap after it.
const BAR: i32 = 4;

pub(in crate::workspace) struct Player {
    pub media: Media,
    /// The picture of the album.
    pub art: Option<Surface>,
    /// How loud every part is. Nothing until it has been read.
    pub bars: RefCell<Vec<f32>>,
    /// Where the track is held, before the file moves there.
    pub held: Cell<Option<f64>>,
    /// What the button shows.
    pub playing: Cell<bool>,
    /// On a full screen the buttons go away by themselves.
    pub controls: Cell<bool>,
    /// The control that draws the track.
    pub track: u16,
    /// What the last moment showed, see `look`. Nothing after a jump.
    pub shown: Cell<Option<(u64, i32)>>,
}

/// Places in the units of the card.
#[derive(Clone, Copy, Debug)]
pub(in crate::workspace) struct Stage {
    pub frame: [i32; 4],
    pub track: [i32; 4],
    /// The middle of the row with the buttons.
    pub row: i32,
    /// The row with the times of a sound.
    times: i32,
    /// The mark, the name and the format of a sound, when they have room.
    texts: Option<i32>,
    /// The picture of its album in place of the mark, in a higher window.
    pub art: Option<[i32; 4]>,
}

/// The largest side of the picture of an album.
const ART: i32 = 240;
/// From its lower edge to the end of the buttons, with the gap between them.
const BELOW_ART: i32 = 370;

impl Layout {
    pub fn stage(self, video: bool) -> Stage {
        let width = self.width - self.side;
        let height = self.height - TOP;
        if self.full {
            return Stage {
                frame: [0, 0, self.width, self.height],
                track: [11, self.height - 78, self.width - 22, 24],
                row: self.height - 34,
                times: 0,
                texts: None,
                art: None,
            };
        }
        if video {
            return Stage {
                frame: [17, TOP + 17, width - 34, height - 105],
                // What is seen of the track begins and ends with the picture.
                track: [11, TOP + height - 78, width - 22, 24],
                row: TOP + height - 32,
                times: 0,
                texts: None,
                art: None,
            };
        }
        if height < 460 {
            return Stage {
                frame: [0; 4],
                track: [24, TOP + 16, width - 48, height - 112],
                row: TOP + height - 36,
                times: TOP + height - 92,
                texts: None,
                art: None,
            };
        }
        let side = ((height - BELOW_ART) * 3 / 5).min(ART);
        // The same for every sound, so nothing moves on the way to the next.
        let (top, art) = if side >= 96 {
            let y = TOP + (height - BELOW_ART - side) / 2;
            (y + side - 176, Some([(width - side) / 2, y, side, side]))
        } else {
            (TOP + (height - 703) / 2, None)
        };
        Stage {
            frame: [0; 4],
            track: [61, top + 302, width - 122, 104],
            row: top + 523,
            times: top + 426,
            texts: Some(top),
            art,
        }
    }

    /// The video keeps its proportions in the middle of its place.
    pub fn picture(self, (width, height): (u32, u32)) -> RECT {
        let [x, y, w, h] = self.stage(true).frame;
        let area = self.rect(x, y, w.max(1), h.max(1));
        let (w, h) = (area.right - area.left, area.bottom - area.top);
        let (width, height) = (f64::from(width.max(1)), f64::from(height.max(1)));
        let scale = (f64::from(w) / width).min(f64::from(h) / height);
        let size = |side: f64| ((side * scale).round() as i32).max(1);
        let (width, height) = (size(width), size(height));
        let left = area.left + (w - width) / 2;
        let top = area.top + (h - height) / 2;
        RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }
}

/// The picture of the album, as large as a window can ever show it.
pub(in crate::workspace) fn art(media: &mut Media, layout: Layout) -> Option<Bitmap> {
    media.art(pixels(ART, layout.dpi) as u32)
}

/// The nearest whole second. The player and the details count alike.
pub(in crate::workspace) fn seconds(time: Duration) -> u64 {
    (time + Duration::from_millis(500)).as_secs()
}

/// "1.25×", with a comma in Ukrainian.
pub(in crate::workspace) fn speed(times: f64, uk: bool) -> String {
    let text = format!("{times}×");
    if uk { text.replace('.', ",") } else { text }
}

/// "0:09" and "1:02:09".
fn clock(time: Duration) -> String {
    let all = seconds(time);
    let (h, min, s) = (all / 3600, all / 60 % 60, all % 60);
    if h > 0 {
        format!("{h}:{min:02}:{s:02}")
    } else {
        format!("{min}:{s:02}")
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.plays(false);
    }
}

impl Player {
    /// Whether this is news. Nobody touches the mouse during a film, and
    /// Windows would let the display sleep. Counts for the calling thread.
    pub fn plays(&self, on: bool) -> bool {
        let changed = self.playing.replace(on) != on;
        if changed && self.video().is_some() {
            let film = if on {
                ES_DISPLAY_REQUIRED
            } else {
                ES_CONTINUOUS
            };
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | film) };
        }
        changed
    }

    pub fn video(&self) -> Option<(u32, u32)> {
        let video = self.media.details.video.as_ref()?;
        Some((video.width, video.height))
    }

    /// Asks for pictures of the size they have on screen.
    pub fn fit(&self, layout: Layout) {
        fit(&self.media, layout);
    }

    /// The part that has been played, or the place where the track is held.
    fn share(&self) -> f64 {
        self.held.get().unwrap_or_else(|| {
            let end = self.media.details.duration.unwrap_or_default();
            if end.is_zero() {
                0.
            } else {
                self.media.position().as_secs_f64() / end.as_secs_f64()
            }
        })
    }

    /// How far the track of this width is filled: in bars, or in pixels of its
    /// line.
    fn reach(&self, width: i32, dpi: u32) -> i32 {
        let part = |width: i32| (f64::from(width) * self.share()).round() as i32;
        if self.bars.borrow().is_empty() {
            part(width - pixels(EDGE, dpi) * 2)
        } else {
            (part(width) + pixels(BAR, dpi) - 1) / pixels(BAR, dpi)
        }
    }

    /// All that changes in the time and the track while the file plays.
    pub fn look(&self, width: i32, dpi: u32) -> (u64, i32) {
        (seconds(self.media.position()), self.reach(width, dpi))
    }

    /// The time on show and the whole one.
    pub fn times(&self) -> (String, String) {
        let end = self.media.details.duration;
        let now = match (self.held.get(), end) {
            (Some(share), Some(end)) => end.mul_f64(share),
            _ => self.media.position(),
        };
        (clock(now), end.map_or("—".into(), clock))
    }
}

/// On the worker that opened the file, so that the window does not wait for
/// the graphics card.
pub(in crate::workspace) fn fit(media: &Media, layout: Layout) {
    if let Some(video) = &media.details.video {
        let r = layout.picture((video.width, video.height));
        let corner = if layout.full {
            0
        } else {
            pixels(CORNER, layout.dpi)
        };
        media.fit(
            (r.right - r.left) as u32,
            (r.bottom - r.top) as u32,
            corner as u32,
            STAGE,
        );
    }
}

pub(super) fn inside(outer: RECT, inner: RECT) -> bool {
    inner.left >= outer.left
        && inner.top >= outer.top
        && inner.right <= outer.right
        && inner.bottom <= outer.bottom
}

impl Canvas {
    /// The place of the video that no control covers.
    pub fn video_area(&self) -> Option<RECT> {
        let player = self.player.get()?;
        let layout = self.layout.get();
        let mut r = layout.picture(player.video()?);
        if layout.full && player.controls.get() {
            r.bottom = r.bottom.min(self.strip().top);
        }
        layout.image_visible().then_some(r)
    }

    /// The times next to the button of a video, or under the bars of a sound.
    pub fn times_area(&self) -> Option<RECT> {
        let player = self.player.get()?;
        let layout = self.layout.get();
        let stage = layout.stage(player.video().is_some());
        if !layout.image_visible() || layout.full && !player.controls.get() {
            return None;
        }
        let [x, _, w, _] = stage.track;
        Some(if player.video().is_some() {
            layout.rect(51, stage.row - 14, 200, 28)
        } else {
            layout.rect(x, stage.times, w, 22)
        })
    }

    fn strip(&self) -> RECT {
        let l = self.layout.get();
        l.rect(0, l.height - STRIP, l.width, STRIP)
    }

    /// Only the next picture of a video, without the card around it.
    pub(super) fn paint_picture(&self, dc: HDC) -> bool {
        let Some(player) = self.player.get().filter(|p| p.playing.get()) else {
            return false;
        };
        let (Some(area), Some(size)) = (self.video_area(), player.video()) else {
            return false;
        };
        let mut clip = RECT::default();
        if unsafe { GetClipBox(dc, &mut clip) } == RGN_ERROR || !inside(area, clip) {
            return false;
        }
        let whole = self.layout.get().picture(size);
        let shown = |image: &_| blit(dc, image, whole, area);
        player.media.with_frame(shown).unwrap_or(false)
    }

    pub(super) fn paint_stage(&self, dc: HDC, t: &Theme, player: &Player) {
        let l = self.layout.get();
        let p = |v| pixels(v, l.dpi);
        let color = |hex| if t.contrast { t.bg } else { rgb(hex) };
        if let (Some(size), Some(area)) = (player.video(), self.video_area()) {
            let whole = l.picture(size);
            let drawn = |image: &_| blit(dc, image, whole, area);
            if !player.media.with_frame(drawn).unwrap_or(false) {
                block(dc, area, 0, color(0x151515));
            }
            if !player.playing.get() {
                let (x, y) = (
                    (whole.left + whole.right) / 2,
                    (whole.top + whole.bottom) / 2,
                );
                let half = p(34).min((whole.bottom - whole.top) / 3);
                let circle = RECT {
                    left: x - half,
                    top: y - half,
                    right: x + half,
                    bottom: y + half,
                };
                let (fill, edge) = (t.fill(0x161616c4), t.edge(0xffffff33));
                crate::ink::framed(dc, circle, half * 2, fill, edge);
                let mark = (t.symbol, p(27).min(half));
                crate::ink::mark(dc, circle, "\u{e768}", mark, t.text, DT_CENTER);
            }
        } else {
            let tags = &player.media.details.tags;
            let from = [&tags.artist, &tags.album].map(|t| t.as_deref());
            let from: Vec<_> = from.into_iter().flatten().collect();
            let below = match from.is_empty() {
                true => self.brief(),
                false => from.join("   ·   "),
            };
            let title = tags.title.as_deref();
            self.album(dc, t, (player.art.as_ref(), t.accent), title, &below);
        }
        if l.full && player.controls.get() {
            block(dc, self.strip(), 0, color(STAGE));
        }
        if let Some(area) = self.times_area() {
            let (now, end) = player.times();
            if player.video().is_some() {
                let text = format!("{now}  /  {end}");
                label(dc, area, &text, t.note, t.soft, DT_LEFT);
            } else {
                label(dc, area, &now, t.small, t.muted, DT_LEFT);
                label(dc, area, &end, t.small, t.muted, DT_RIGHT);
            }
        }
    }

    /// The picture of the album or a mark in its place, and the names below.
    fn album(
        &self,
        dc: HDC,
        t: &Theme,
        (art, tint): (Option<&Surface>, COLORREF),
        title: Option<&str>,
        below: &str,
    ) {
        let l = self.layout.get();
        let stage = l.stage(false);
        let Some(top) = stage.texts else { return };
        let line = |y, h| l.rect(24, top + y, l.stage_width() - 48, h);
        let mark = match stage.art {
            Some([x, y, w, h]) => {
                let (area, round) = (l.rect(x, y, w, h), pixels(corner::PANE, l.dpi));
                let shown = art.is_some_and(|art| {
                    fills(dc, area, round, art) || {
                        empty_tile(dc, area, round, t);
                        art.blend_rounded(dc, area, round)
                    }
                });
                (!shown).then(|| {
                    empty_tile(dc, area, round, t);
                    area
                })
            }
            None => Some(line(136, 41)),
        };
        if let Some(area) = mark {
            label(dc, area, "\u{e995}", t.huge_symbol, tint, DT_CENTER);
        }
        let name = std::path::Path::new(&self.name).file_stem();
        let name = name.unwrap_or_default().to_string_lossy();
        let title = title.unwrap_or(&name);
        label(dc, line(200, 34), title, t.title, t.text, DT_CENTER);
        label(dc, line(241, 20), below, t.body, t.muted, DT_CENTER);
    }

    /// The player of a sound that is still opened: every part has its place,
    /// so nothing moves when the sound is there.
    pub(super) fn paint_opening(&self, dc: HDC, t: &Theme, below: &str) -> bool {
        let l = self.layout.get();
        let stage = l.stage(false);
        if stage.texts.is_none() || !media::is_sound(&self.known.path) {
            return false;
        }
        let ink = t.disabled(rgb(0x7a7a7a));
        self.album(dc, t, (None, ink), None, below);
        let [x, y, w, h] = stage.track;
        let track = if t.contrast {
            t.muted
        } else {
            rgba(0xffffff1a)
        };
        let line = l.rect(x + EDGE, y + h / 2 - 2, w - 2 * EDGE, 4);
        block(dc, line, pixels(4, l.dpi), track);
        let faster = l.rect(x + 14 - 22, stage.row - 15, 44, 30);
        let speed = speed(self.speed.get(), self.uk.get());
        label(dc, faster, &speed, t.small, ink, DT_CENTER);
        let middle = l.stage_width() / 2;
        for (at, glyph, side) in [
            (middle - 72, "\u{e892}", 20),
            (middle, "\u{e768}", 28),
            (middle + 72, "\u{e893}", 20),
            (x + w - 9, "\u{e767}", 15),
        ] {
            let area = l.rect(at - 23, stage.row - 23, 46, 46);
            crate::ink::mark(
                dc,
                area,
                glyph,
                (t.symbol, pixels(side, l.dpi)),
                ink,
                DT_CENTER,
            );
        }
        true
    }

    /// Bars for a sound that has been read, a line for everything else.
    pub(super) fn paint_track(
        &self,
        info: &DRAWITEMSTRUCT,
        t: &Theme,
        player: &Player,
        focus: bool,
    ) {
        let rc = info.rcItem;
        let dpi = self.layout.get().dpi;
        let p = |v| pixels(v, dpi);
        let (w, h) = (rc.right, rc.bottom);
        let draw = |dc: HDC| {
            let color = |hex, contrast| if t.contrast { contrast } else { rgb(hex) };
            block(dc, rc, 0, color(STAGE, t.bg));
            let reach = player.reach(w, dpi);
            let rest = color(0x646464, t.muted);
            let bars = player.bars.borrow();
            let middle = h / 2;
            if bars.is_empty() {
                let edge = p(EDGE);
                let line = |left, right| RECT {
                    left,
                    right,
                    top: middle - p(2),
                    bottom: middle + p(2),
                };
                let at = edge + reach;
                let track = if t.contrast {
                    t.muted
                } else {
                    rgba(0xffffff1a)
                };
                block(dc, line(edge, w - edge), p(4), track);
                block(dc, line(edge, at), p(4), t.accent);
                if player.media.details.duration.is_some() {
                    let side = p(11);
                    let (left, top) = (at - side / 2, middle - side / 2);
                    let knob = RECT {
                        left,
                        top,
                        right: left + side,
                        bottom: top + side,
                    };
                    block(dc, knob, side, t.accent);
                }
            } else {
                let count = (w / p(BAR)).max(1);
                let high = (h - p(8)) as f32 / 2. * gallery::share(info.hwndItem, 0);
                for n in 0..count {
                    let (at, count) = (n as usize, count as usize);
                    let from = at * BARS / count;
                    let to = ((at + 1) * BARS / count).clamp(from + 1, BARS);
                    let loud = bars[from..to].iter().copied().fold(0., f32::max);
                    let half = ((loud * high) as i32).max(p(1));
                    let left = n * p(BAR);
                    let bar = RECT {
                        left,
                        right: left + p(2),
                        top: middle - half,
                        bottom: middle + half,
                    };
                    block(dc, bar, p(2), if n < reach { t.accent } else { rest });
                }
            }
            if focus {
                crate::ink::ring(dc, rc, p(8), p(1), t.accent);
            }
        };
        // One drawing for all bars.
        let draw = |dc| crate::ink::together(dc, rc, || draw(dc));
        let mut scratch = self.track_scratch.borrow_mut();
        if !scratch.as_ref().is_some_and(|s| s.fits(w, h)) {
            *scratch = crate::surface::Surface::new(w, h);
        }
        let done = scratch
            .as_mut()
            .is_some_and(|s| s.draw(info.hDC, (w, h), draw, |_, _| {}));
        if !done {
            draw(info.hDC);
        }
    }
}
