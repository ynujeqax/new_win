//! Sounds and videos in the preview. A file opens paused and is closed
//! together with the preview.
use super::*;
use crate::surface::Surface;
use crate::theme::size;
use crate::workspace::{
    chrome::Face,
    controls::picture::{Fact, Facts, Layout, Player, Version, art, fit, seconds, speed},
};
use local::{
    image::Bitmap,
    media::{self, Details, Media},
};
use operations::Finished;
use picture::{COPIED, State};
use shell::templates::Template;
use std::time::Duration;
use windows::Win32::{Foundation::RECT, UI::WindowsAndMessaging::GetClientRect};

const STEP: Duration = Duration::from_secs(5);
/// The buttons on a full screen stay this long after the last movement.
const REST: Duration = Duration::from_secs(3);
/// How fast a file can play.
const SPEEDS: [f64; 6] = [0.5, 0.75, 1., 1.25, 1.5, 2.];
/// The width of the button with the speed.
const SPEED: i32 = 44;

/// The next speed of the row, or none at its end.
fn next_speed(now: f64, faster: bool) -> Option<f64> {
    match faster {
        true => SPEEDS.into_iter().find(|&speed| speed > now),
        false => SPEEDS.into_iter().rev().find(|&speed| speed < now),
    }
}

pub(in crate::workspace::files) struct Opened {
    item: Item,
    version: Version,
    media: io::Result<Media>,
    /// The picture of the album of a sound.
    art: Option<Bitmap>,
}

impl Opened {
    pub(super) fn read(
        item: Item,
        layout: Layout,
        cancelled: impl Fn() -> bool,
        notify: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let changed = |_| io::Error::from(io::ErrorKind::InvalidData);
        let meta = item.metadata().map_err(changed)?;
        let mut media = media::open(&item, cancelled, notify);
        let art = media.as_mut().ok().and_then(|media| {
            fit(media, layout);
            art(media, layout)
        });
        Ok(Self {
            item,
            version: (meta.len(), meta.modified().ok()),
            media,
            art,
        })
    }
}

fn length(time: Duration) -> [String; 2] {
    let all = seconds(time);
    let (h, min, s) = (all / 3600, all / 60 % 60, all % 60);
    [["h", "min", "sec"], ["год", "хв", "с"]].map(|units| {
        let parts = [(h, units[0]), (min, units[1]), (s, units[2])];
        let shown: Vec<_> = parts
            .iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, unit)| format!("{n}\u{a0}{unit}"))
            .collect();
        if shown.is_empty() {
            format!("0\u{a0}{}", units[2])
        } else {
            shown.join(" ")
        }
    })
}

/// "44.1" and "48", with a comma in Ukrainian.
fn number(value: f64, digits: usize) -> [String; 2] {
    let text = format!("{value:.digits$}");
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    };
    [text.clone(), text.replace('.', ",")]
}

fn units([en, uk]: [String; 2], unit: (&str, &str)) -> [String; 2] {
    [
        format!("{en}\u{a0}{}", unit.0),
        format!("{uk}\u{a0}{}", unit.1),
    ]
}

pub(super) fn facts(details: &Details) -> Facts {
    let mut rows = Vec::new();
    let duration = details
        .duration
        .map(|time| Fact(("Duration", "Тривалість"), length(time)));
    let codec = |codec: &String| {
        (!codec.is_empty()).then(|| Fact::plain(("Codec", "Кодек"), codec.clone()))
    };
    if let Some(video) = &details.video {
        let size = format!("{} × {} px", video.width, video.height);
        rows.push(Fact::plain(("Dimensions", "Розміри"), size.clone()));
        rows.extend(duration);
        if let Some(rate) = video.rate {
            let value = units(number(rate, 2), ("fps", "кадр/с"));
            rows.push(Fact(("Frame rate", "Частота кадрів"), value));
        }
        rows.extend(codec(&video.codec));
        let sound = match &details.sound {
            Some(sound) => [sound.codec.clone(), sound.codec.clone()],
            None => ["None".into(), "Немає".into()],
        };
        if !sound[0].is_empty() {
            rows.push(Fact(("Sound", "Звук"), sound));
        }
        return Facts {
            brief: Fact::plain(("Dimensions", "Розміри"), size),
            rows,
            text: false,
        };
    }
    let mut brief: [Vec<String>; 2] = Default::default();
    if let Some(sound) = &details.sound {
        rows.extend(codec(&sound.codec));
        rows.extend(duration);
        let mut add = |name, value: [String; 2]| {
            for (all, one) in brief.iter_mut().zip(&value) {
                all.push(one.clone());
            }
            rows.push(Fact(name, value));
        };
        if sound.rate > 0 {
            let rate = number(f64::from(sound.rate) / 1000., 2);
            add(("Sample rate", "Частота"), units(rate, ("kHz", "кГц")));
        }
        if sound.bits > 0 {
            let bits = [sound.bits.to_string(), sound.bits.to_string()];
            add(("Bit depth", "Розрядність"), units(bits, ("bits", "біт")));
        }
        if sound.channels > 0 {
            let channels = match sound.channels {
                1 => ["Mono".into(), "Моно".into()],
                2 => ["Stereo".into(), "Стерео".into()],
                n => [n.to_string(), n.to_string()],
            };
            add(("Channels", "Канали"), channels);
        }
    }
    let tags = &details.tags;
    for (name, value) in [
        (("Title", "Назва"), &tags.title),
        (("Artist", "Виконавець"), &tags.artist),
        (("Album", "Альбом"), &tags.album),
    ] {
        rows.extend(value.clone().map(|value| Fact::plain(name, value)));
    }
    Facts {
        brief: Fact(("Format", "Формат"), brief.map(|b| b.join("   ·   "))),
        rows,
        text: false,
    }
}

impl Files {
    pub(in crate::workspace::files) fn show_media(
        &mut self,
        win: &Window,
        token: Token,
        data: io::Result<Opened>,
    ) {
        if !self.finish_preview_job(win, &token) {
            return;
        }
        let Some(Opened {
            item,
            version,
            media,
            art,
        }) = data
            .ok()
            .filter(|d| self.preview_item().as_ref() == Some(&d.item))
        else {
            let why = (
                "File unavailable. If it changed, refresh the list with F5.",
                "Файл недоступний. Якщо він змінився, оновіть список клавішею F5.",
            );
            return self.refuse(win, why);
        };
        let nothing = Details::default();
        let details = media.as_ref().map_or(&nothing, |m| &m.details);
        let facts = facts(details);
        let sound = details.sound.is_some() && details.video.is_none();
        let unseen = details.unseen;
        self.open_card(win, item.clone(), None, facts, version, None);
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return;
        };
        match media {
            Ok(media) => {
                let _ = media.set_volume(self.loudness.0);
                let _ = media.mute(self.loudness.1);
                if self.speed != 1. {
                    let _ = media.set_speed(self.speed);
                }
                if unseen {
                    s.canvas.notice.set(Some((
                        "Windows cannot show the picture of this video, only play its sound.",
                        "Windows не може показати зображення цього відео, лише відтворити звук.",
                    )));
                }
                // Notices from before this moment had nobody to read them.
                media.listen();
                let _ = s.canvas.player.set(Player {
                    media,
                    art: art.and_then(|art| Surface::from_image(&art)),
                    bars: Default::default(),
                    held: Default::default(),
                    playing: Default::default(),
                    controls: true.into(),
                    track: PIC_TRACK,
                    shown: Default::default(),
                });
                if sound {
                    let token = Token::default();
                    s.wave = Some(token.clone());
                    self.jobs.submit(move || {
                        let bars = media::wave(&item, || cancelled(&token));
                        Reply::Wave(token, bars)
                    });
                }
            }
            Err(_) => s.canvas.notice.set(Some(UNREADABLE)),
        }
        let focus = win.focused() == PICTURE;
        self.layout(win);
        if focus && win.tab_stop(PIC_PLAY) {
            win.focus(PIC_PLAY);
        }
    }

    pub(in crate::workspace::files) fn wave_ready(
        &mut self,
        win: &Window,
        token: Token,
        bars: io::Result<Vec<f32>>,
    ) {
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return;
        };
        let ours = |t: &mut Token| Arc::ptr_eq(t, &token);
        if s.wave.take_if(ours).is_some()
            && let (Ok(bars), Some(player)) = (bars, s.canvas.player.get())
        {
            player.bars.replace(bars);
            crate::workspace::controls::gallery::arrive(win.child(PIC_TRACK), 0);
        }
    }

    /// Something changed in the player, or a moment has passed.
    pub(in crate::workspace::files) fn refresh_player(&mut self, win: &Window) {
        let Some(Preview::Picture(s)) = &mut self.preview else {
            win.stop_timer(PLAY_TIMER);
            return;
        };
        let Some(player) = s.canvas.player.get() else {
            win.stop_timer(PLAY_TIMER);
            return;
        };
        player.media.listen();
        if player.media.failed() && s.canvas.notice.get() == s.remark {
            s.remark = None;
            s.canvas.notice.set(Some((
                "Playback stopped. The file may be damaged.",
                "Відтворення зупинено. Можливо, файл пошкоджено.",
            )));
            win.repaint(PICTURE);
        }
        let playing = player.media.playing();
        let changed = player.plays(playing);
        if changed {
            if playing {
                win.timer(PLAY_TIMER, 100);
            } else {
                win.stop_timer(PLAY_TIMER);
            }
            s.player_buttons(win);
            win.repaint(PICTURE);
        }
        s.repaint_part(win, s.canvas.video_area());
        // A video asks for every picture, and its time stays for a second.
        let mut track = RECT::default();
        let _ = unsafe { GetClientRect(win.child(PIC_TRACK), &mut track) };
        let look = Some(player.look(track.right, win.dpi()));
        if player.shown.get() != look || changed || !playing {
            s.show_position(win);
            player.shown.set(look);
        }
        let resting = s.moved.is_none_or(|at| at.elapsed() > REST);
        if win.filled() && playing && resting && player.controls.get() {
            self.show_controls(win, false);
        }
    }

    pub(in crate::workspace::files) fn show_controls(&mut self, win: &Window, on: bool) {
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return;
        };
        if on {
            s.moved = Some(Instant::now());
        }
        if s.canvas
            .player
            .get()
            .is_some_and(|p| p.controls.replace(on) != on)
        {
            if !on {
                win.focus(PICTURE);
            }
            self.layout(win);
            crate::workspace::controls::renew_cursor(win.child(PICTURE));
        }
    }

    pub(super) fn toggle_playing(&mut self, win: &Window) {
        if let Some(Preview::Picture(s)) = &self.preview
            && let Some(player) = s.canvas.player.get()
        {
            let done = if player.media.playing() {
                player.media.pause()
            } else {
                player.media.play()
            };
            if done.is_err() {
                s.canvas.notice.set(Some(UNREADABLE));
                win.repaint(PICTURE);
            }
        }
    }

    fn move_by(&mut self, win: &Window, forward: bool) {
        if let Some(Preview::Picture(s)) = &self.preview
            && let Some(player) = s.canvas.player.get()
        {
            let at = player.media.position();
            let to = if forward {
                at + STEP
            } else {
                at.saturating_sub(STEP)
            };
            let _ = player.media.seek(to);
            s.show_position(win);
        }
    }

    fn change_volume(&mut self, win: &Window, by: f64) {
        if let Some(Preview::Picture(s)) = &self.preview
            && let Some(player) = s.canvas.player.get()
        {
            let _ = player.media.set_volume(player.media.volume() + by);
            let _ = player.media.mute(false);
            self.loudness = (player.media.volume(), false);
            s.player_buttons(win);
        }
    }

    fn set_speed(&mut self, win: &Window, speed: f64) {
        if let Some(Preview::Picture(s)) = &self.preview
            && let Some(player) = s.canvas.player.get()
            && player.media.set_speed(speed).is_ok()
        {
            self.speed = speed;
            s.player_buttons(win);
        }
    }

    /// To the picture before or after this one, where the video stays.
    fn step_frame(&mut self, win: &Window, forward: bool) {
        if let Some(Preview::Picture(s)) = &self.preview
            && let Some(player) = s.canvas.player.get()
            && let Some(video) = &player.media.details.video
        {
            let _ = player.media.pause();
            let rate = video.rate.filter(|rate| *rate >= 1.).unwrap_or(25.);
            let frame = Duration::from_secs_f64(1. / rate);
            let at = player.media.position();
            let _ = player.media.seek(match forward {
                true => at + frame,
                false => at.saturating_sub(frame),
            });
            s.show_position(win);
        }
    }

    /// Saves the picture of this moment beside the video.
    fn take_shot(&mut self, win: &Window) {
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return;
        };
        let (Some(player), Some(item)) = (s.canvas.player.get(), &s.item) else {
            return;
        };
        if player.video().is_none() || s.shot.is_some() {
            return;
        }
        let path = item.path();
        let folder = path.parent().unwrap_or(path).to_owned();
        let video = path.file_stem().unwrap_or_default().to_string_lossy();
        let name = format!("{video} {}", player.times().0.replace(':', "-"));
        let still = player.media.still();
        let token = Token::default();
        s.shot = Some(token.clone());
        let started = self.submit(win, move || {
            let made = still.and_then(local::image::as_png).and_then(|bytes| {
                let name = Template::with("png", bytes).create(&folder, &name)?;
                Ok(folder.join(name))
            });
            Reply::Shot(token, Box::new(Finished::created(folder, made)))
        });
        if !started && let Some(Preview::Picture(s)) = &mut self.preview {
            s.shot = None;
        }
    }

    pub(in crate::workspace::files) fn shot_ready(
        &mut self,
        win: &Window,
        token: &Token,
        done: Finished,
    ) {
        if let Some(Preview::Picture(s)) = &mut self.preview
            && s.shot.take_if(|t| Arc::ptr_eq(t, token)).is_some()
            && !done.failed()
        {
            s.copied = Some(PIC_SHOT);
            win.timer(COPIED_TIMER, COPIED);
            s.player_buttons(win);
        }
        self.changed(win, done);
    }

    /// The wheel over the stage. One notch is a twentieth of the whole.
    pub(super) fn wheel_volume(&mut self, win: &Window, ticks: i32) {
        self.change_volume(win, f64::from(ticks) * 0.05);
    }

    /// Nothing when there is no player.
    pub(super) fn player_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> Option<Option<bool>> {
        let Some(Preview::Picture(s)) = &self.preview else {
            return None;
        };
        let player = s.canvas.player.get()?;
        let full = win.filled();
        let track = id == PIC_TRACK && mods.plain();
        let end = player.media.details.duration;
        let video = player.video().is_some();
        self.show_controls(win, true);
        match key {
            VK_ESCAPE if full => self.set_full(win, false),
            VK_SPACE if matches!(id, PICTURE | PIC_TRACK) => self.toggle_playing(win),
            // Every other button is pressed by its own key.
            VK_SPACE => return Some(Some(false)),
            VK_LEFT | VK_RIGHT if mods.ctrl || track => self.move_by(win, key == VK_RIGHT),
            VK_LEFT | VK_RIGHT if full => {}
            VK_HOME if track => self.seek(win, Duration::ZERO),
            VK_END if track => self.seek(win, end.unwrap_or_default()),
            VK_UP | VK_DOWN if mods.plain() => {
                self.change_volume(win, if key == VK_UP { 0.05 } else { -0.05 });
            }
            VK_M if mods.plain() => self.player_button(win, PIC_SOUND),
            VK_F if mods.plain() => self.player_button(win, PIC_FULL),
            VK_S if mods.plain() && video => self.take_shot(win),
            VK_OEM_4 | VK_OEM_6 if mods.plain() => {
                if let Some(speed) = next_speed(self.speed, key == VK_OEM_6) {
                    self.set_speed(win, speed);
                }
            }
            VK_OEM_COMMA | VK_OEM_PERIOD if mods.plain() && video => {
                self.step_frame(win, key == VK_OEM_PERIOD);
            }
            VK_F11 => self.player_button(win, PIC_FULL),
            _ => return None,
        }
        Some(Some(true))
    }

    fn seek(&mut self, win: &Window, to: Duration) {
        if let Some(Preview::Picture(s)) = &self.preview
            && let Some(player) = s.canvas.player.get()
        {
            let _ = player.media.seek(to);
            s.show_position(win);
        }
    }

    pub(super) fn player_button(&mut self, win: &Window, id: u16) {
        let Some(Preview::Picture(s)) = &self.preview else {
            return;
        };
        let Some(player) = s.canvas.player.get() else {
            return;
        };
        match id {
            PIC_PLAY => self.toggle_playing(win),
            PIC_BACK => self.step_preview(win, false),
            PIC_AHEAD => self.step_preview(win, true),
            PIC_SPEED => {
                let speed = next_speed(self.speed, true).unwrap_or(SPEEDS[0]);
                self.set_speed(win, speed);
            }
            PIC_SHOT => self.take_shot(win),
            PIC_SOUND => {
                let _ = player.media.mute(!player.media.muted());
                self.loudness.1 = player.media.muted();
                s.player_buttons(win);
            }
            PIC_FULL if player.video().is_some() => self.set_full(win, !win.filled()),
            _ => {}
        }
    }

    pub(super) fn set_full(&mut self, win: &Window, on: bool) {
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return;
        };
        if on == win.filled() {
            return;
        }
        s.moved = Some(Instant::now());
        if let Some(player) = s.canvas.player.get() {
            player.controls.set(true);
        }
        let mut page = || {
            win.turn_page();
            self.layout(win);
            if win.tab_stop(PIC_FULL) {
                win.focus(PIC_FULL);
            }
            win.finish_page();
        };
        if on {
            win.fill_screen(&mut page);
        } else {
            win.leave_screen(&mut page);
        }
    }

    pub(super) fn layout_player(&self, win: &Window, l: Layout) {
        let Some(Preview::Picture(s)) = &self.preview else {
            return;
        };
        let player = s.canvas.player.get();
        let Some(player) = player.filter(|p| l.image_visible() && p.controls.get()) else {
            if (PIC_TRACK..PIC_END).contains(&win.focused()) {
                win.focus(PICTURE);
            }
            for id in PIC_TRACK..PIC_END {
                win.hide(id);
            }
            return;
        };
        let video = player.video().is_some();
        let stage = l.stage(video);
        let right = l.width - l.side;
        let place = |id, center: i32, size: i32| {
            win.place(
                id,
                l.x + center - size / 2,
                l.y + stage.row - size / 2,
                size,
                size,
            );
        };
        let [x, y, w, h] = stage.track;
        let speed = |center: i32| {
            let (left, top) = (center - SPEED / 2, stage.row - size::TOOL / 2);
            win.place(PIC_SPEED, l.x + left, l.y + top, SPEED, size::TOOL);
        };
        s.player_buttons(win);
        win.place(PIC_TRACK, l.x + x, l.y + y, w, h);
        win.enable(PIC_TRACK, player.media.details.duration.is_some());
        if video {
            // The marks at both ends stand over the ends of the track.
            place(PIC_PLAY, 22, size::TOOL);
            place(PIC_SOUND, right - 24 - size::MARKS, size::TOOL);
            place(PIC_SHOT, right - 24 - 2 * size::MARKS, size::TOOL);
            speed(right - 24 - 3 * size::MARKS - 7);
            place(PIC_FULL, right - 24, size::TOOL);
            win.hide(PIC_BACK);
            win.hide(PIC_AHEAD);
        } else {
            place(PIC_BACK, right / 2 - 72, 38);
            place(PIC_PLAY, right / 2, 46);
            place(PIC_AHEAD, right / 2 + 72, 38);
            place(PIC_SOUND, x + w - 9, size::TOOL);
            speed(x + 14);
            win.hide(PIC_SHOT);
            win.hide(PIC_FULL);
            win.enable(PIC_BACK, self.adjacent_file(false).is_some());
            win.enable(PIC_AHEAD, self.adjacent_file(true).is_some());
        }
    }
}

const UNREADABLE: (&str, &str) = (
    "Windows cannot play this file.",
    "Windows не може відтворити цей файл.",
);

impl State {
    pub(super) fn player_buttons(&self, win: &Window) {
        let Some(player) = self.canvas.player.get() else {
            return;
        };
        let sound = player.video().is_none();
        let (play, name) = if player.playing.get() {
            ("\u{e769}", win.tr("Pause    Space", "Пауза    Пробіл"))
        } else {
            ("\u{e768}", win.tr("Play    Space", "Відтворити    Пробіл"))
        };
        let small = Face::Stage { large: false };
        win.tool(PIC_PLAY, Face::Stage { large: sound }, play, name, false);
        let back = win.tr("Previous file", "Попередній файл");
        win.tool(PIC_BACK, small, "\u{e892}", back, false);
        let ahead = win.tr("Next file", "Наступний файл");
        win.tool(PIC_AHEAD, small, "\u{e893}", ahead, false);
        let silent = player.media.muted() || player.media.volume() == 0.;
        let volume = format!(
            "{} {}    M",
            win.tr("Volume", "Гучність"),
            win.percent(format_args!(
                "{:.0}",
                if silent {
                    0.
                } else {
                    player.media.volume() * 100.
                }
            ))
        );
        let mark = if silent { "\u{e74f}" } else { "\u{e767}" };
        win.tool(PIC_SOUND, small, mark, &volume, false);
        let speed = speed(player.media.speed(), win.uk());
        win.draw_button(
            PIC_SPEED,
            &format!("{} {speed}    [  ]", win.tr("Speed", "Швидкість")),
            crate::workspace::controls::Button {
                frame: Some(small),
                label: speed,
                ..Default::default()
            },
        );
        let (mark, name) = if self.copied == Some(PIC_SHOT) {
            (
                "\u{e73e}",
                win.tr(
                    "The picture is saved beside the video",
                    "Кадр збережено поруч із відео",
                ),
            )
        } else {
            (
                "\u{e722}",
                win.tr(
                    "Save this picture    S\nOne picture back or on    ,  .",
                    "Зберегти цей кадр    S\nНа кадр назад або вперед    ,  .",
                ),
            )
        };
        win.tool(PIC_SHOT, small, mark, name, false);
        let (mark, name) = if win.filled() {
            (
                "\u{e73f}",
                win.tr("Leave full screen    Esc", "Вийти з повного екрана    Esc"),
            )
        } else {
            ("\u{e740}", win.tr("Full screen    F", "На весь екран    F"))
        };
        win.tool(PIC_FULL, small, mark, name, false);
        win.draw_button(
            PIC_TRACK,
            &self.position(win),
            crate::workspace::controls::Button {
                picture: std::rc::Rc::downgrade(&self.canvas),
                ..Default::default()
            },
        );
    }

    fn position(&self, win: &Window) -> String {
        let (now, end) = self
            .canvas
            .player
            .get()
            .map(Player::times)
            .unwrap_or_default();
        format!("{} {now} / {end}", win.tr("Position", "Позиція"))
    }

    fn repaint_part(&self, win: &Window, area: Option<RECT>) {
        if let Some(area) = area {
            super::repaint(win, area);
        }
    }

    pub(super) fn show_position(&self, win: &Window) {
        if let Some(player) = self.canvas.player.get() {
            player.shown.set(None);
        }
        self.repaint_part(win, self.canvas.times_area());
        let name = self.position(win);
        if win.value(PIC_TRACK) != name {
            win.text(PIC_TRACK, &name);
        }
        win.repaint(PIC_TRACK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_formats_read_the_same_in_both_languages() {
        let second = Duration::from_secs;
        assert_eq!(length(second(24)), ["24\u{a0}sec", "24\u{a0}с"]);
        assert_eq!(length(second(3605))[0], "1\u{a0}h 5\u{a0}sec");
        assert_eq!(length(Duration::ZERO)[1], "0\u{a0}с");
        assert_eq!(number(44.1, 2), ["44.1", "44,1"]);
        assert_eq!(number(48., 2), ["48", "48"]);
        assert_eq!(number(29.97, 2)[1], "29,97");
        let details = Details {
            duration: Some(second(105)),
            sound: Some(media::Sound {
                codec: "FLAC".into(),
                rate: 48000,
                bits: 24,
                channels: 2,
            }),
            video: None,
            unseen: false,
            tags: media::Tags {
                artist: Some("Orbit".into()),
                ..Default::default()
            },
        };
        let facts = facts(&details);
        assert_eq!(
            facts.brief.1[1],
            "48\u{a0}кГц   ·   24\u{a0}біт   ·   Стерео"
        );
        assert_eq!(facts.rows.len(), 6);
        assert_eq!(facts.rows[5].1[1], "Orbit");
    }
}
