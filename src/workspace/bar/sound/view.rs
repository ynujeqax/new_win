use super::*;
use crate::theme::size::FRAMES;
use crate::workspace::controls::button_width;
use new_win::{
    native::media::{Command, Playing, Time},
    taskbar::audio::Kind,
};

/// All pages have one width, which is that of the quick settings: they change
/// in one place.
const WIDTH: i32 = 367;

fn rule(v: &mut Vec<Item>, y: i32, width: i32) {
    v.push(Item::label([20, y, width - 40, 1], Style::Rule, ""));
}

/// What the row of the music adds to the first page, and its time below it.
const MEDIA_ROW: i32 = 56;
const TIME_ROW: i32 = 28;
/// The side of the picture of what plays.
pub(super) const COVER: i32 = 38;

/// The sign and the name of a button for the player.
pub(in crate::workspace::bar) fn tap(
    win: &Window,
    command: Command,
) -> (&'static str, &'static str) {
    match command {
        Command::Previous => ("\u{e892}", win.tr("Previous", "Попередній")),
        Command::Play => ("\u{e768}", win.tr("Play", "Відтворити")),
        Command::Pause => ("\u{e769}", win.tr("Pause", "Пауза")),
        Command::Next => ("\u{e893}", win.tr("Next", "Наступний")),
        // Not a button but a line.
        Command::To(_) => ("", win.tr("Place in the recording", "Місце в записі")),
    }
}

/// As players write it: 3:05, 1:02:09.
fn clock(seconds: u32) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match h {
        0 => format!("{m}:{s:02}"),
        _ => format!("{h}:{m:02}:{s:02}"),
    }
}

/// Where it is now, on a line that takes to another place.
fn time_row(win: &Window, v: &mut Vec<Item>, time: Time, at: u32) {
    let y = 110 + MEDIA_ROW;
    let (now, whole) = (clock(at), clock(time.whole));
    let part = (100 * u64::from(at) + u64::from(time.whole) / 2) / u64::from(time.whole.max(1));
    let part = part.min(100) as u8;
    v.push(Item::label([20, y - 10, 48, 20], Style::Hint(false), &*now));
    v.push(Item::label(
        [298, y - 10, 48, 20],
        Style::Hint(true),
        &*whole,
    ));
    if time.moves {
        let name = tap(win, Command::To(0)).1;
        let of = win.tr("of", "з");
        let line = Item::label(
            [LINE.0 - 7, y - 16, LINE.1 + 14, 32],
            Style::Slider(part),
            "",
        );
        v.push(line.button(PLACE, format!("{name} · {now} {of} {whole}")));
    } else {
        v.push(Item::label(
            [LINE.0, y - 2, LINE.1, 4],
            Style::Bar(part),
            "",
        ));
    }
}
/// Its left end and its length.
const LINE: (i32, i32) = (72, 218);

/// What plays now, and the buttons that its program answers to.
fn now_playing(win: &Window, v: &mut Vec<Item>, now: &Playing, cover: Option<&Art>) {
    let known = [&now.title, &now.artist, &now.program];
    let mut known = known.into_iter().filter(|words| !words.is_empty());
    let nameless = win.tr("Playback", "Відтворення");
    let title = known.next().map_or(nameless, |words| words);
    let detail = known.cloned().collect::<Vec<_>>().join(" · ");
    let middle = |c: &Command| matches!(c, Command::Play | Command::Pause);
    // A button that goes must not bring another one under the pointer.
    let alone = now.commands.iter().all(middle);
    let left = |c: Command| match tap_id(c) - TAP {
        _ if alone => 323,
        n => 259 + 32 * i32::from(n),
    };
    let mut start = 20;
    if let Some(cover) = cover {
        let mut item = Item::label([20, 111, COVER, COVER], Style::Cover, "");
        item.art = Some(cover.clone());
        v.push(item);
        start += COVER + 12;
    }
    let width = now.commands.first().map_or(348, |&c| left(c)) - 8 - start;
    // The word under a volume that is off ends at 106.
    let top = if detail.is_empty() { 120 } else { 111 };
    v.push(Item::label([start, top, width, 20], Style::Text, title));
    if !detail.is_empty() {
        v.push(Item::label([start, 130, width, 18], Style::Muted, &*detail));
    }
    // The words are only drawn, so one of the buttons also says them.
    let telling = now.commands.iter().position(middle).unwrap_or(0);
    for (i, &command) in now.commands.iter().enumerate() {
        let (mark, name) = tap(win, command);
        let name = match (i == telling, &*detail) {
            (false, _) => name.to_owned(),
            (_, "") => format!("{name} · {title}"),
            _ => format!("{name} · {title} · {detail}"),
        };
        let place = [left(command), 114, 32, 32];
        v.push(Item::label(place, Style::Glyph(17), mark).button(tap_id(command), name));
    }
}
/// Leads to another page of the panel.
fn entry(rect: [i32; 4], id: u16, icon: &'static str, title: &str, value: &str) -> Item {
    let name = match value {
        "" => title.to_owned(),
        value => format!("{title} · {value}"),
    };
    let mut item = Item::label(rect, Style::Below(icon), title).button(id, name);
    item.detail = value.to_owned();
    item
}

fn symbol(kind: Kind, mic: bool) -> &'static str {
    match kind {
        Kind::Headphones if mic => "\u{e95b}",
        Kind::Headphones => "\u{e7f6}",
        Kind::Speakers => "\u{e7f5}",
        Kind::Display => "\u{e7f3}",
        Kind::Microphone => "\u{e720}",
        Kind::Other if mic => "\u{e720}",
        Kind::Other => "\u{e767}",
    }
}

/// A speaker with as many waves as it is loud.
pub(in crate::workspace::bar) fn speaker(level: Level) -> &'static str {
    match level {
        Level { muted: true, .. } => "\u{e74f}",
        Level { percent: 0, .. } => "\u{e992}",
        Level { percent: 1..50, .. } => "\u{e993}",
        _ => "\u{e767}",
    }
}

impl View {
    fn volume(&self, win: &Window, v: &mut Vec<Item>, id: u16, c: &Control, y: i32) {
        let session = id >= ROW;
        let (cx, x, w, end) = if session {
            (166, 192, 100, 346)
        } else if self.page == Page::Mixer {
            (31, 56, 236, 346)
        } else {
            (30, 55, 237, 346)
        };
        let level = self.display(c);
        let mic = self.page == Page::Input;
        let icon = match (mic, level.muted) {
            (true, true) => "\u{ec54}",
            (true, false) => "\u{e720}",
            (false, _) => speaker(level),
        };
        let state = if level.muted {
            win.tr("Muted", "Вимкнено")
        } else {
            win.tr("On", "Увімкнено")
        };
        let toggle = if level.muted {
            win.tr("Unmute", "Увімкнути звук")
        } else {
            win.tr("Mute", "Вимкнути звук")
        };
        let target = match &*c.name {
            "" => win.tr("Volume", "Гучність").to_owned(),
            name if c.silent => {
                format!("{name} · {}", win.tr("Not playing now", "Зараз не звучить"))
            }
            name => name.to_owned(),
        };
        let value = win.percent(level.percent);
        let mute = if session { id - 1 } else { MUTE };
        v.push(
            Item::label([cx - 16, y - 16, 32, 32], Style::Glyph(17), icon)
                .button(mute, format!("{target} · {state} · {toggle}")),
        );
        v.push(
            Item::label(
                [x - 7, y - 16, w + 14, 32],
                Style::Slider(level.percent),
                "",
            )
            .button(id, format!("{target} · {value} · {state}")),
        );
        let left = x + w + 7;
        v.push(Item::label(
            [left, y - 10, end - left, 20],
            Style::Value,
            value,
        ));
        if level.muted {
            if session {
                v.push(Item::label([57, y + 2, 93, 16], Style::Muted, state));
            } else {
                v.push(Item::label([53, y + 15, 196, 16], Style::Muted, state));
            }
        }
    }

    fn devices(&self, win: &Window, v: &mut Vec<Item>, mic: bool) -> i32 {
        let route = if mic {
            &self.data.input
        } else {
            &self.data.output
        };
        let y = if mic { 76 } else { 75 };
        if let Some(c) = &route.master {
            self.volume(win, v, VOLUME, c, y)
        } else {
            let status = if !self.loaded && self.failed.is_empty() && self.worker.is_some() {
                win.tr("Reading devices…", "Читаю пристрої…")
            } else {
                win.tr("Volume unavailable", "Регулювання недоступне")
            };
            v.push(Item::label([20, y - 10, 324, 20], Style::Notice, status));
        }
        let media = self
            .playing
            .as_ref()
            .map_or(0, |now| MEDIA_ROW + now.time.map_or(0, |_| TIME_ROW));
        let (top, n, title, footer) = if mic {
            if let Some(peak) = self.data.peak.or(self.waits().then_some(0)) {
                v.push(Item::label(
                    [20, 107, 101, 20],
                    Style::Muted,
                    win.tr("Input level", "Рівень входу"),
                ));
                v.push(Item::label([126, 112, 221, 10], Style::Meter(peak), ""));
            } else {
                v.push(Item::label(
                    [20, 107, 328, 20],
                    Style::Muted,
                    win.tr(
                        "Input meter unavailable · check access",
                        "Індикатор недоступний · перевірте дозвіл",
                    ),
                ));
            }
            rule(v, 148, WIDTH);
            (194, 2, win.tr("Input device", "Пристрій введення"), 308)
        } else {
            if let Some(now) = &self.playing {
                let cover = self.cover.as_ref().map(|(_, art)| art);
                now_playing(win, v, now, cover);
                if let Some(time) = now.time {
                    time_row(win, v, time, self.place.unwrap_or(time.at));
                }
            }
            rule(v, 110 + media, WIDTH);
            let title = win.tr("Output device", "Пристрій виведення");
            (155 + media, 3, title, 329 + media)
        };
        // The design keeps the inputs a little further apart.
        let (gap, step) = if mic { (30, 53) } else { (29, 52) };
        let chosen = self.choice.as_ref().or(self.chosen.as_ref());
        v.push(Item::label(
            [20, top - gap, 327, 18],
            Style::Hint(false),
            title,
        ));
        let count = route.devices.len() as i32;
        // The place of the drawn number until the first answer comes.
        let more = if self.loaded {
            step * (count.max(1) - n)
        } else {
            0
        };
        if count == 0 && self.loaded {
            v.push(Item::label(
                [20, top + 12, 328, 21],
                Style::Muted,
                win.tr("No active devices", "Активних пристроїв немає"),
            ));
        }
        for (i, device) in route.devices.iter().enumerate() {
            let active = route.active.as_ref() == Some(&device.id);
            let name = match device.title() {
                "" => win.tr("Audio device", "Аудіопристрій"),
                title => title,
            };
            let action = if active {
                win.tr("In use", "Використовується")
            } else if chosen.is_some_and(|(_, d)| d.id == device.id) {
                win.tr("Switching…", "Перемикання…")
            } else {
                win.tr("Use this device", "Перемкнути на цей пристрій")
            };
            let adapter = device.adapter.as_deref();
            // A name that already has the adapter needs no second line of it.
            let detail = adapter
                .filter(|a| !name.contains(a) && chosen.is_none_or(|(_, d)| d.id != device.id))
                .unwrap_or(action);
            let full = match &*device.name {
                "" => name,
                full => full,
            };
            let mut item = Item::label(
                [12, top + step * i as i32, 343, 48],
                Style::Row {
                    current: active,
                    mark: symbol(device.kind, mic),
                },
                name,
            )
            .button(DEVICE + i as u16, format!("{full} · {action}"));
            item.detail = detail.to_string();
            v.push(item);
        }
        let footer = footer + more;
        if mic {
            v.push(entry(
                [12, footer, 343, 32],
                PRIVACY,
                "\u{e83d}",
                win.tr("Microphone privacy", "Конфіденційність мікрофона"),
                "",
            ));
            357 + more
        } else {
            rule(v, footer - 7, WIDTH);
            let input = &self.data.input;
            let device = input
                .devices
                .iter()
                .find(|d| input.active.as_ref() == Some(&d.id));
            let title = win.tr("Microphone", "Мікрофон");
            let level = input.master.as_ref().map(|c| self.display(c));
            v.push(entry(
                [12, footer, if level.is_some() { 285 } else { 343 }, 38],
                MICROPHONE,
                "\u{e720}",
                title,
                device.map_or("", |d| d.adapter.as_deref().unwrap_or(&d.name)),
            ));
            if let Some(level) = level {
                let state = if level.muted {
                    win.tr("Muted", "Вимкнено")
                } else {
                    win.tr("On", "Увімкнено")
                };
                v.push(
                    Item::label([301, footer + 3, 54, 32], Style::Switch(!level.muted), "")
                        .button(MIC, format!("{title} · {state}")),
                );
            }
            v.push(entry(
                [12, footer + 43, 343, 38],
                MIXER,
                "\u{e995}",
                win.tr("Volume mixer", "Мікшер гучності"),
                "",
            ));
            425 + media + more
        }
    }
    /// The answer for this page is still on its way.
    fn waits(&self) -> bool {
        self.worker.is_some() && self.heard != Some(self.page)
    }

    fn mixer(&self, win: &Window, v: &mut Vec<Item>) -> i32 {
        let output = &self.data.output;
        let device = output
            .devices
            .iter()
            .find(|d| output.active.as_ref() == Some(&d.id));
        let name = match device.map(|d| (d.title(), d.adapter.as_deref())) {
            Some((title, Some(adapter))) if !title.contains(adapter) => {
                format!("{title}  ·  {adapter}")
            }
            Some((title, _)) if !title.is_empty() => title.to_owned(),
            _ => win.tr("Output device", "Пристрій виведення").to_owned(),
        };
        let kind = device.map_or(Kind::Other, |d| d.kind);
        v.push(Item::label([15, 59, 337, 40], Style::Plate, ""));
        v.push(entry(
            [15, 59, 337, 40],
            DEVICE,
            symbol(kind, false),
            &name,
            "",
        ));
        if let Some(c) = &self.data.output.master {
            self.volume(win, v, VOLUME, c, 129)
        }
        rule(v, 164, WIDTH);
        v.push(Item::label(
            [20, 181, 242, 18],
            Style::Hint(false),
            win.tr("Apps", "Програми"),
        ));
        let Some(rows) = &self.data.sessions else {
            let text = match self.waits() {
                true => win.tr("Checking…", "Перевірка…"),
                false => win.tr("No list of apps", "Список програм недоступний"),
            };
            v.push(Item::label([20, 220, 328, 24], Style::Muted, text));
            return 270;
        };
        if rows.is_empty() {
            v.push(Item::label(
                [20, 212, 328, 20],
                Style::Name,
                win.tr("Nothing is playing", "Зараз нічого не звучить"),
            ));
            v.push(Item::label(
                [20, 233, 328, 20],
                Style::Muted,
                win.tr(
                    "An app appears here once it makes a sound",
                    "Програма з’явиться тут, щойно подасть звук",
                ),
            ));
        }
        // It also stays while a level is on its way, or it would blink during
        // a drag.
        if rows.iter().any(|r| self.display(r).percent != 100) {
            let label = win.tr("Reset", "Скинути");
            v.push(Item::label([282, 174, 70, 32], Style::Link, label).button(RESET, label));
        }
        for (i, c) in rows.iter().enumerate() {
            let y = 230 + 45 * i as i32;
            let muted = self.display(c).muted;
            let art = c.image.as_ref().and_then(|image| self.icons.get(image));
            v.push(match art {
                Some(art) => {
                    let mark = super::super::paint::Mark::App;
                    let mut item = Item::label([21, y - 12, 24, 24], Style::Program(mark, 14), "");
                    item.art = Some(art.clone());
                    item
                }
                None => Item::label([21, y - 12, 24, 24], Style::Sign, "\u{e7f5}"),
            });
            v.push(Item::label(
                [57, y - if muted { 17 } else { 9 }, 93, 18],
                if c.silent {
                    Style::Hint(false)
                } else {
                    Style::Label
                },
                &c.name,
            ));
            self.volume(win, v, ROW + 1 + 2 * i as u16, c, y)
        }
        450 + 45 * (rows.len().max(1) as i32 - 5)
    }

    fn reset_items(&self, win: &Window, v: &mut Vec<Item>) -> i32 {
        v.push(Item::label(
            [20, 60, 328, 22],
            Style::Text,
            win.tr(
                "Set these sessions to 100%?",
                "Змінити рівні цих сеансів до 100\u{a0}%?",
            ),
        ));
        v.push(Item::label(
            [20, 84, 328, 20],
            Style::Muted,
            win.tr(
                "Master volume and mute states stay unchanged.",
                "Загальна гучність та вимкнення не зміняться.",
            ),
        ));
        for (i, request) in self.reset.iter().enumerate() {
            let c = &request.control;
            v.push(Item::label(
                [20, 115 + i as i32 * 25, 268, 22],
                Style::Label,
                &c.name,
            ));
            v.push(Item::label(
                [288, 115 + i as i32 * 25, 60, 22],
                Style::Value,
                win.percent(c.level.percent),
            ));
        }
        let y = 130 + 25 * self.reset.len() as i32;
        let cancel = win.tr("Cancel", "Скасувати");
        let reset = win.tr("Reset to 100%", "Скинути до 100\u{a0}%");
        let width = |label| (button_width(label).unwrap_or(0) + 32).clamp(96, 240);
        let left = 348 - width(reset);
        for (id, x, label) in [
            (CANCEL, left - FRAMES - width(cancel), cancel),
            (CONFIRM, left, reset),
        ] {
            let place = [x, y, width(label), 36];
            v.push(Item::label(place, Style::Push(false), label).button(id, label))
        }
        y + 52
    }

    /// The size of the page and what is on it.
    pub(super) fn items(&self, win: &Window) -> ((i32, i32), Vec<Item>) {
        let mut v = Vec::new();
        let width = WIDTH;
        let title = match self.page {
            Page::Output => win.tr("Sound", "Звук"),
            Page::Input => win.tr("Microphone", "Мікрофон"),
            Page::Mixer => win.tr("Volume mixer", "Мікшер гучності"),
            Page::Reset => win.tr("Reset mixer", "Скидання мікшера"),
        };
        let mut left = 20;
        if self.page != Page::Output || self.nested {
            v.push(
                Item::label([8, 12, 32, 32], Style::Glyph(17), "\u{e76b}")
                    .button(BACK, win.tr("Back", "Назад")),
            );
            left = 47;
        }
        v.push(Item::label(
            [left, 17, width - left - 50, 22],
            Style::Heading,
            title,
        ));
        if self.page != Page::Reset {
            v.push(
                Item::label([width - 43, 12, 32, 32], Style::Tool(16), "\u{e713}").button(
                    OPTIONS,
                    win.tr("Windows sound settings", "Параметри звуку Windows"),
                ),
            );
        }
        let mut height = match self.page {
            Page::Output | Page::Input => self.devices(win, &mut v, self.page == Page::Input),
            Page::Mixer => self.mixer(win, &mut v),
            Page::Reset => self.reset_items(win, &mut v),
        };
        if !self.failed.is_empty() && self.page != Page::Reset {
            let message = format!(
                "{} · {}",
                win.tr("Not changed", "Не змінено"),
                self.failed.join(", ")
            );
            v.push(Item::label(
                [20, height - 10, width - 40, 22],
                Style::Notice,
                message,
            ));
            height += 27;
        }
        ((width, height), v)
    }

    pub(super) fn render(&mut self, win: &Window, focus: u16, keyboard: bool) -> Result<()> {
        let (size, v) = self.items(win);
        self.order = v.iter().map(|item| item.id).filter(|&id| id != 0).collect();
        let focus = if self.order.contains(&focus) {
            focus
        } else if (TAP..DEVICE).contains(&focus) && self.order.contains(&VOLUME) {
            // The next press of Enter must not open or close anything.
            VOLUME
        } else {
            self.order[0]
        };
        self.panel.update(win, size, v, focus, keyboard)
    }
}
