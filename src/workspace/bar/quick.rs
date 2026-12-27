//! Quick settings. A tile shows what Windows last answered: while a change is
//! under way it says so, and it turns only after Windows confirms the change.
//! The panel never hides a refusal and never changes anything by closing.
mod lists;
use super::{
    flyout::{Item, Panel, Part, Style},
    *,
};
use crate::theme::size::FRAMES;
use crate::workspace::window::{Menu, held};
pub(super) use lists::BACK;
pub(super) use lists::signal;
use lists::{Page, Pages};
use new_win::{
    native::{
        audio::Audio,
        quick::{
            self, Modes, Network, Power, Projection, Quiet, Radios, Screens, Toggle,
            bluetooth::Device,
            wifi::{Details, List},
        },
    },
    start::commands::Command,
    taskbar::audio::{Change, Control, Level, Request, Snapshot, Target as AudioTarget},
};

const SETTINGS: u16 = 300;
/// The main part of a tile. Its arrow is `MORE` with the same number.
const TILE: u16 = 310;
const MORE: u16 = 320;
const LIGHT: u16 = 330;
pub(super) const SOUND: u16 = 331;
const MUTE: u16 = 332;
const VOLUME: u16 = 333;

const WIFI: u16 = 0;
const BLUETOOTH: u16 = 1;
const QUIET: u16 = 2;
const AIRPLANE: u16 = 3;
const NIGHT: u16 = 4;
const PROJECT: u16 = 5;
const AWAKE: u16 = 6;

/// The outer `None` means that the answer is still on its way. The inner one
/// means that Windows or the device cannot answer.
#[derive(Default)]
pub(super) struct Known {
    radios: Option<Option<Radios>>,
    modes: Option<Modes>,
    screens: Option<Option<Screens>>,
    light: Option<Option<u8>>,
    volume: Option<Option<Control>>,
    turned: Turned,
    nearby: Option<List>,
    paired: Option<Option<Vec<Device>>>,
}

impl Known {
    /// Whether the bell has something to open. Unknown counts as no, so that
    /// it does not show for a moment when the bar starts.
    pub fn notifies(&self) -> bool {
        self.modes.is_some_and(|m| m.quiet != Some(Quiet::Stopped))
    }
}

pub(super) enum Answer {
    Radios(Option<Radios>),
    Modes(Modes),
    Screens(Option<Screens>),
    Volume(Option<Box<Snapshot>>),
    Light(Option<u8>),
    LightSet(Option<u8>),
    VolumeSet(Option<Box<Snapshot>>),
    /// After the wheel over the speaker or a command of its menu.
    Turned(Option<Box<Snapshot>>),
    Switched(Toggle, Result<()>),
    Projected(Result<()>),
    /// Networks, and whether the search is over.
    Nearby(List, bool),
    /// The connection with this name, for its page.
    Details(String, Details),
    Paired(Option<Vec<Device>>),
    /// A connection or a removal on one of the pages.
    Worked(Result<()>),
}

pub(super) struct View {
    pub panel: Panel,
    order: Vec<u16>,
    /// One change at a time. Its tile shows the direction.
    busy: Option<(Toggle, bool)>,
    light: Slide,
    loud: Slide,
    /// The slider under the pressed button of the mouse.
    dragging: Option<u16>,
    wheel: (u16, i32),
    /// Why the last change did not happen.
    notice: Option<String>,
    fresh: Instant,
    pages: Pages,
}

/// A level that the user chose and the device has not confirmed.
#[derive(Default)]
struct Slide {
    wanted: Option<u8>,
    writing: Option<u8>,
}

impl Slide {
    /// The user may have moved on while the device was busy.
    fn answered(&mut self, works: bool) {
        if self.wanted == self.writing.take() || !works {
            self.wanted = None;
        }
    }
    /// The next level, if the device is free for it.
    fn next(&mut self) -> Option<u8> {
        if self.writing.is_some() {
            return None;
        }
        self.writing = self.wanted;
        self.writing
    }
}

/// The wheel over the speaker of the bar or over a program.
#[derive(Default)]
pub(super) struct Turned {
    /// Less than one notch.
    rest: i32,
    /// Percent that wait until the change before them is done.
    wanted: i16,
    pub busy: bool,
}

impl Turned {
    /// Two percent for each notch, as on the slider.
    pub fn turn(&mut self, delta: i16) {
        self.rest += i32::from(delta);
        let steps = self.rest / 120;
        self.rest %= 120;
        self.wanted = (self.wanted + 2 * steps as i16).clamp(-100, 100);
    }

    /// What can be written now, if anything.
    pub fn next(&mut self) -> Option<i16> {
        if self.busy || self.wanted == 0 {
            return None;
        }
        self.busy = true;
        Some(std::mem::take(&mut self.wanted))
    }
}

/// Changes the output in use, whatever its level is now.
fn change_output(change: impl Fn(Level) -> Change, uk: bool) -> Option<Snapshot> {
    let audio = Audio::connect().ok()?;
    if let Some(now) = audio.snapshot(uk, false, false).output.master
        && let Some(request) = Request::new(&now, change(now.level))
    {
        audio.apply(&request);
    }
    Some(audio.snapshot(uk, false, false))
}

/// The level is compared with the newest one, so a key pressed meanwhile
/// does not refuse the choice. Another device keeps its own level.
fn change_volume(target: &AudioTarget, change: Change, uk: bool) -> Option<Snapshot> {
    let audio = Audio::connect().ok()?;
    let now = audio.snapshot(uk, false, false).output.master;
    if let Some(now) = now.filter(|c| c.target == *target)
        && let Some(request) = Request::new(&now, change)
    {
        audio.apply(&request);
    }
    Some(audio.snapshot(uk, false, false))
}

struct Tile {
    mark: &'static str,
    title: &'static str,
    detail: String,
    on: bool,
    /// It cannot switch anything now. A click still leads to Windows.
    dead: bool,
    /// Name of the second button, if the tile is split.
    more: Option<&'static str>,
}

fn toggle(tile: u16) -> Option<Toggle> {
    Some(match tile {
        WIFI => Toggle::Wifi,
        BLUETOOTH => Toggle::Bluetooth,
        QUIET => Toggle::Quiet,
        AIRPLANE => Toggle::Airplane,
        NIGHT => Toggle::Night,
        AWAKE => Toggle::Awake,
        _ => return None,
    })
}

fn wireless(radios: &Radios) -> Option<&Network> {
    radios.networks.iter().find(|n| n.wireless)
}

fn projection(win: &Window, mode: Projection) -> &'static str {
    match mode {
        Projection::First => win.tr("This PC only", "Цей екран"),
        Projection::Duplicate => win.tr("Duplicate", "Дублювання"),
        Projection::Extend => win.tr("Extend", "Розширення"),
        Projection::Second => win.tr("Second screen", "Другий екран"),
    }
}

impl Known {
    fn radio(&self, kind: Toggle) -> Option<Power> {
        let radios = self.radios.as_ref()?.as_ref()?;
        Some(match kind {
            Toggle::Wifi => radios.wifi,
            _ => radios.bluetooth,
        })
    }

    /// `None` when the switch cannot be used now.
    fn state(&self, of: Toggle) -> Option<bool> {
        let modes = self.modes.unwrap_or_default();
        match of {
            Toggle::Wifi | Toggle::Bluetooth => match self.radio(of)? {
                Power::On => Some(true),
                Power::Off => Some(false),
                Power::Blocked | Power::Missing => None,
            },
            Toggle::Quiet => match modes.quiet? {
                Quiet::On => Some(true),
                Quiet::Off => Some(false),
                Quiet::Rule | Quiet::Stopped => None,
            },
            Toggle::Airplane => modes.airplane,
            Toggle::Night => modes.night,
            Toggle::Awake => Some(modes.awake),
        }
    }

    /// There are always six. Without the notification service there is nothing
    /// to silence, so another switch has the place, and one that is on keeps it.
    fn tiles(&self) -> [u16; 6] {
        let modes = self.modes.unwrap_or_default();
        let third = match modes.quiet {
            Some(Quiet::Stopped) => AWAKE,
            _ if modes.awake => AWAKE,
            _ => QUIET,
        };
        [WIFI, BLUETOOTH, third, AIRPLANE, NIGHT, PROJECT]
    }

    fn loading(&self, of: Toggle) -> bool {
        match of {
            Toggle::Wifi | Toggle::Bluetooth => self.radios.is_none(),
            _ => self.modes.is_none(),
        }
    }

    fn detail(&self, win: &Window, of: Toggle) -> String {
        if self.loading(of) {
            return win.tr("Checking…", "Перевірка…").into();
        }
        let radios = self.radios.as_ref().and_then(Option::as_ref);
        let power = matches!(of, Toggle::Wifi | Toggle::Bluetooth)
            .then(|| self.radio(of))
            .flatten();
        let quiet = self.modes.and_then(|m| m.quiet);
        match (of, self.state(of), radios) {
            (Toggle::Wifi, Some(true), Some(radios)) => match wireless(radios) {
                Some(n) if n.internet => n.name.clone(),
                Some(_) => win.tr("No internet", "Без інтернету").into(),
                None => win.tr("Not connected", "Не під’єднано").into(),
            },
            (Toggle::Bluetooth, Some(true), Some(radios)) => match &radios.devices[..] {
                [] => win.tr("Not connected", "Не під’єднано").into(),
                [one] => one.clone(),
                all => format!(
                    "{} {}",
                    all.len(),
                    win.noun(
                        all.len() as u64,
                        ["device", "devices"],
                        ["пристрій", "пристрої", "пристроїв"]
                    )
                ),
            },
            (_, Some(true), _) => win.tr("On", "Увімкнено").into(),
            (_, Some(false), _) => win.tr("Off", "Вимкнено").into(),
            _ if power == Some(Power::Missing) => win.tr("No adapter", "Без адаптера").into(),
            _ if power == Some(Power::Blocked) => win.tr("Blocked", "Заблоковано").into(),
            (Toggle::Quiet, ..) if quiet == Some(Quiet::Rule) => {
                win.tr("On by a rule", "За правилом").into()
            }
            (Toggle::Quiet, ..) if quiet == Some(Quiet::Stopped) => {
                win.tr("Service is off", "Службу вимкнено").into()
            }
            _ => win.tr("Unavailable", "Недоступно").into(),
        }
    }

    fn tile(&self, win: &Window, n: u16, busy: Option<(Toggle, bool)>) -> Tile {
        let (mark, title, more) = match n {
            WIFI => (
                self.current()
                    .and_then(|n| n.bars)
                    .map_or("\u{e701}", signal),
                "Wi-Fi",
                Some(win.tr("Networks", "Мережі Wi-Fi")),
            ),
            BLUETOOTH => (
                "\u{e702}",
                "Bluetooth",
                Some(win.tr("Bluetooth devices", "Пристрої Bluetooth")),
            ),
            QUIET => ("\u{e7ed}", win.tr("Do not disturb", "Не турбувати"), None),
            AIRPLANE => ("\u{e709}", win.tr("Airplane mode", "У літаку"), None),
            NIGHT => ("\u{e708}", win.tr("Night light", "Нічне світло"), None),
            AWAKE => (
                "\u{e7f4}",
                win.tr("Keep screen on", "Не гасити екран"),
                None,
            ),
            _ => ("\u{ebc6}", win.tr("Project", "Проєкція"), None),
        };
        let (detail, on, dead) = match toggle(n) {
            Some(of) => match busy {
                Some((now, on)) if now == of => (
                    if on {
                        win.tr("Turning on…", "Увімкнення…")
                    } else {
                        win.tr("Turning off…", "Вимкнення…")
                    }
                    .to_owned(),
                    !on,
                    false,
                ),
                _ => {
                    let rule = of == Toggle::Quiet
                        && self.modes.and_then(|m| m.quiet) == Some(Quiet::Rule);
                    let state = self.state(of);
                    (
                        self.detail(win, of),
                        state == Some(true) || rule,
                        state.is_none() && !rule && !self.loading(of),
                    )
                }
            },
            None => match &self.screens {
                None => (win.tr("Checking…", "Перевірка…").to_owned(), false, false),
                Some(screens) => {
                    let mode = screens.as_ref().and_then(|s| s.current);
                    let alone = screens.as_ref().is_some_and(|s| s.choices.len() < 2);
                    let text = match mode {
                        _ if alone => win.tr("One display", "Один екран"),
                        Some(mode) => projection(win, mode),
                        None => win.tr("Unavailable", "Недоступно"),
                    };
                    let on = !alone && mode.is_some_and(|m| m != Projection::First);
                    (text.to_owned(), on, alone || screens.is_none())
                }
            },
        };
        Tile {
            mark,
            title,
            detail,
            on,
            dead,
            more,
        }
    }

    /// The question before a change that can take the mouse and the keyboard away.
    fn warning(&self, win: &Window, of: Toggle, on: bool) -> Option<String> {
        let radios = self.radios.as_ref()?.as_ref()?;
        if radios.devices.is_empty() {
            return None;
        }
        let names = radios.devices.join(", ");
        let title = match (of, on) {
            (Toggle::Bluetooth, false) => win.tr("Turn off Bluetooth?", "Вимкнути Bluetooth?"),
            (Toggle::Airplane, true) => {
                win.tr("Turn on airplane mode?", "Увімкнути режим «У літаку»?")
            }
            _ => return None,
        };
        let body = match win.uk() {
            true => format!(
                "Від’єднаються: {names}. Якщо це ваша єдина миша чи клавіатура, увімкнути Bluetooth знову буде нічим."
            ),
            false => format!(
                "These devices will disconnect: {names}. If your only mouse or keyboard is among them, you will not be able to turn Bluetooth on again."
            ),
        };
        Some(format!("{title}\n{body}"))
    }
}

impl View {
    fn render(&mut self, win: &Window, known: &Known, focus: u16, keyboard: bool) -> Result<()> {
        // One column where two tiles do not fit.
        let room = win.size().0 - 24;
        let (width, columns) = if room < 367 {
            (room.max(200), 1)
        } else {
            (367, 2)
        };
        if self.pages.now != Page::Tiles {
            return self.list(win, known, width.max(290), focus, keyboard);
        }
        let mut v = vec![
            Item::label(
                [20, 17, width - 76, 22],
                Style::Heading,
                win.tr("Quick settings", "Швидкі налаштування"),
            ),
            Item::label([width - 43, 12, 32, 32], Style::Tool(16), "\u{e713}").button(
                SETTINGS,
                win.tr(
                    "Network and internet settings",
                    "Параметри мережі й інтернету",
                ),
            ),
        ];
        let side = if columns == 1 { width - 28 } else { 165 };
        for (place, n) in (0..).zip(known.tiles()) {
            let tile = known.tile(win, n, self.busy);
            let (column, row) = (place % columns, place / columns);
            let (x, y) = (14 + (side + FRAMES) * column, 56 + (55 + FRAMES) * row);
            let style = |part| Style::Tile {
                mark: tile.mark,
                on: tile.on,
                dead: tile.dead,
                part,
            };
            let (main, part) = match n {
                _ if tile.more.is_some() => (side - 36, Part::Main),
                PROJECT => (side, Part::Menu),
                _ => (side, Part::Whole),
            };
            let mut item = Item::label([x, y, main, 55], style(part), tile.title)
                .button(TILE + n, format!("{} · {}", tile.title, tile.detail));
            item.detail = tile.detail;
            v.push(item);
            if let Some(more) = tile.more {
                let rect = [x + main, y, 36, 55];
                v.push(Item::label(rect, style(Part::More), "").button(MORE + n, more));
            }
        }
        let y = 56 + (55 + FRAMES) * (6 / columns) + 22;
        v.push(Item::label(
            [14, y - 16, 32, 32],
            Style::Glyph(17),
            "\u{e706}",
        ));
        let slider = |v: &mut Vec<Item>, y: i32, id: u16, level: u8, name: String| {
            v.push(
                Item::label([48, y - 16, width - 142, 32], Style::Slider(level), "")
                    .button(id, name),
            );
            v.push(Item::label(
                [width - 92, y - 10, 42, 20],
                Style::Value,
                win.percent(level),
            ));
        };
        let line = [53, y - 10, width - 73, 20];
        match known.light {
            Some(Some(level)) => {
                let level = self.light.wanted.unwrap_or(level);
                let name = win.tr("Brightness", "Яскравість");
                let spoken = format!("{name} · {}", win.percent(level));
                slider(&mut v, y, LIGHT, level, spoken);
            }
            Some(None) => v.push(Item::label(
                line,
                Style::Muted,
                win.tr(
                    "This monitor does not accept brightness commands",
                    "Цей монітор не приймає команд яскравості",
                ),
            )),
            None => v.push(Item::label(
                line,
                Style::Muted,
                win.tr("Checking brightness…", "Перевірка яскравості…"),
            )),
        }
        let y = y + 40;
        let mute = [14, y - 16, 32, 32];
        match &known.volume {
            Some(Some(control)) => {
                let mut level = control.level;
                level.percent = self.loud.wanted.unwrap_or(level.percent);
                let name = win.tr("Volume", "Гучність");
                let (state, press) = if level.muted {
                    (
                        win.tr("Muted", "Вимкнено"),
                        win.tr("Unmute", "Увімкнути звук"),
                    )
                } else {
                    (win.tr("On", "Увімкнено"), win.tr("Mute", "Вимкнути звук"))
                };
                v.push(
                    Item::label(mute, Style::Glyph(17), super::sound::speaker(level))
                        .button(MUTE, format!("{name} · {state} · {press}")),
                );
                let spoken = format!("{name} · {} · {state}", win.percent(level.percent));
                slider(&mut v, y, VOLUME, level.percent, spoken);
            }
            other => {
                v.push(Item::label(mute, Style::Glyph(17), "\u{e767}"));
                let text = match other {
                    None => win.tr("Reading the volume…", "Читаю гучність…"),
                    _ => win.tr("No sound device", "Немає пристрою для звуку"),
                };
                let line = [53, y - 10, width - 103, 20];
                v.push(Item::label(line, Style::Muted, text));
            }
        }
        let sound = win.tr("Devices and mixer", "Пристрої й мікшер");
        v.push(
            Item::label([width - 46, y - 16, 32, 32], Style::Tool(14), "\u{e76c}")
                .button(SOUND, sound),
        );
        let mut height = y + 32;
        if let Some(notice) = &self.notice {
            let rect = [20, height - 8, width - 40, 20];
            v.push(Item::label(rect, Style::Notice, notice));
            height += 28;
        }
        self.order = v.iter().map(|item| item.id).filter(|&id| id != 0).collect();
        let focus = if self.order.contains(&focus) {
            focus
        } else {
            TILE
        };
        // The pages start with the height of this one.
        self.panel.least = Some(0);
        self.panel.update(win, (width, height), v, focus, keyboard)
    }
}

fn percent(x: i32, width: i32, knob: i32) -> u8 {
    let span = (width - 2 * knob).max(1);
    (((x - knob).clamp(0, span) * 100 + span / 2) / span) as u8
}

impl Bar {
    fn quick_view(&mut self) -> Option<(&mut View, &Known)> {
        match &mut self.overlay {
            Some(Overlay::Quick(view)) => Some((view, &self.known)),
            _ => None,
        }
    }

    fn quick_render(&mut self, win: &Window) -> Result<()> {
        if let Some((view, known)) = self.quick_view()
            && !view.pages.waits(known)
        {
            view.pages.asked = None;
            let (focus, keyboard) = (view.panel.focused(), view.panel.keyboard());
            view.render(win, known, focus, keyboard)?;
        }
        Ok(())
    }

    /// `focus` is the sound row on the way back from the sound panel.
    pub(super) fn quick_panel(&mut self, win: &Window, focus: u16, keyboard: bool) -> Result<()> {
        let from = [NETWORK, STATUS, REST]
            .into_iter()
            .find(|&id| self.layout.slots.iter().any(|s| status::id(s.role) == id))
            .unwrap_or(NETWORK);
        // The way back from the sound, whose page this one covers.
        let back = matches!(self.overlay, Some(Overlay::Sound(_)));
        self.hide_panel(win);
        let mut panel = Panel::new(win, from, win.tr("Quick settings", "Швидкі налаштування"))?;
        if back {
            panel.rises = None;
        }
        let mut view = View {
            panel,
            order: Vec::new(),
            busy: None,
            light: Slide::default(),
            loud: Slide::default(),
            dragging: None,
            wheel: (0, 0),
            notice: None,
            fresh: Instant::now(),
            pages: Pages::default(),
        };
        view.render(win, &self.known, focus, keyboard)?;
        if back {
            crate::surface::halo::instead();
        }
        self.overlay = Some(Overlay::Quick(Box::new(view)));
        self.mark_panel(win, from);
        self.prepare_quick(win);
        Ok(())
    }

    /// Also asked before the panel is opened, so that it opens with values.
    pub(super) fn prepare_quick(&self, win: &Window) {
        self.read_quick(win);
        if !cfg!(test) {
            let bounds = win.bounds.get();
            self.quick_job(move || Answer::Light(quick::brightness(bounds).ok()));
        }
    }

    fn quick_job(&self, job: impl FnOnce() -> Answer + Send + 'static) -> bool {
        self.jobs.submit(move || Reply::Quick(job()))
    }

    /// Each part comes on its own, so a slow device delays only its tile.
    fn read_quick(&self, win: &Window) {
        if cfg!(test) {
            return;
        }
        let uk = win.uk();
        self.quick_job(|| Answer::Radios(quick::radios().ok()));
        self.quick_job(|| Answer::Modes(quick::modes()));
        self.quick_job(|| Answer::Screens(quick::screens().ok()));
        self.quick_job(move || {
            let sound = Audio::connect().ok();
            Answer::Volume(sound.map(|a| Box::new(a.snapshot(uk, false, false))))
        });
    }

    /// Settings, Win+A and hardware keys change the same things.
    pub(super) fn poll_quick(&mut self, win: &Window) -> Result<()> {
        let Some((view, _)) = self.quick_view() else {
            return Ok(());
        };
        if !held(VK_LBUTTON) {
            view.dragging = None;
        }
        let late = view.pages.asked.is_some();
        if view.busy.is_none() && view.fresh.elapsed() >= Duration::from_secs(2) {
            view.fresh = Instant::now();
            self.read_quick(win);
            self.read_devices();
        }
        if late {
            self.quick_render(win)?;
        }
        Ok(())
    }

    pub(super) fn quick_ready(&mut self, win: &Window, answer: Answer) -> Result<()> {
        let refusal = |error: &windows::core::Error| {
            if error.code() == E_ACCESSDENIED {
                win.tr(
                    "Windows does not let programs control radios",
                    "Windows не дозволяє програмам керувати зв’язком",
                )
            } else {
                win.tr(
                    "Windows did not confirm the change. Try again.",
                    "Windows не підтвердила зміну. Спробуйте ще раз.",
                )
            }
            .to_owned()
        };
        let known = &mut self.known;
        let changed = match answer {
            Answer::Radios(v) => {
                let changed = known.radios.replace(v.clone()) != Some(v);
                self.quick_view().is_some_and(|(v, _)| v.pages.settled()) || changed
            }
            Answer::Modes(v) => known.modes.replace(v) != Some(v),
            Answer::Screens(v) => known.screens.replace(v.clone()) != Some(v),
            Answer::Volume(sound) => {
                if let Some(sound) = &sound {
                    super::sound::remember(sound);
                }
                let v = sound.and_then(|s| s.output.master);
                known.volume.replace(v.clone()) != Some(v)
            }
            Answer::Turned(sound) => {
                if let Some(sound) = &sound {
                    super::sound::remember(sound);
                }
                let master = sound.as_ref().and_then(|s| s.output.master.clone());
                known.volume = Some(master);
                known.turned.busy = false;
                self.send_turned(win);
                if let Some(sound) = sound {
                    self.show_volume(win, &sound);
                }
                true
            }
            Answer::VolumeSet(sound) => {
                if let Some(sound) = &sound {
                    super::sound::remember(sound);
                }
                let works = sound.is_some();
                known.volume = Some(sound.and_then(|s| s.output.master));
                if let Some((view, _)) = self.quick_view() {
                    view.loud.answered(works);
                }
                self.send_volume(win);
                true
            }
            Answer::Nearby(list, last) => self.nearby(list, last),
            Answer::Details(name, v) => self.detailed(&name, v),
            Answer::Paired(v) => {
                let changed = known.paired.replace(v.clone()) != Some(v);
                self.quick_view().is_some_and(|(v, _)| v.pages.settled()) || changed
            }
            Answer::Worked(result) => {
                self.worked(win, result);
                true
            }
            Answer::Light(v) => known.light.replace(v) != Some(v),
            Answer::LightSet(v) => {
                known.light = Some(v);
                if let Some((view, _)) = self.quick_view() {
                    view.light.answered(v.is_some());
                }
                self.send_light(win);
                true
            }
            Answer::Switched(of, result) => {
                if result.is_ok()
                    && let Some((view, _)) = self.quick_view()
                    && let Some((_, on)) = view.busy.filter(|(now, _)| *now == of)
                {
                    // Confirmed, so the tile need not wait for the next read.
                    self.known.confirmed(of, on);
                }
                if let Some((view, _)) = self.quick_view() {
                    view.busy = None;
                    view.fresh = Instant::now();
                    view.notice = result.as_ref().err().map(refusal);
                    self.read_quick(win);
                    self.read_page();
                }
                true
            }
            Answer::Projected(result) => {
                if let Some((view, _)) = self.quick_view() {
                    view.notice = result.as_ref().err().map(refusal);
                    self.read_quick(win);
                }
                true
            }
        };
        if changed {
            self.quick_render(win)?;
        }
        Ok(())
    }

    fn send_light(&mut self, win: &Window) {
        let bounds = win.bounds.get();
        let next = self.quick_view().and_then(|(view, _)| view.light.next());
        if let Some(to) = next
            && !cfg!(test)
        {
            self.quick_job(move || Answer::LightSet(quick::set_brightness(bounds, to).ok()));
        }
    }

    pub(super) fn turn_volume(&mut self, win: &Window, delta: i16) {
        self.known.turned.turn(delta);
        self.send_turned(win);
    }

    fn send_turned(&mut self, win: &Window) {
        if let Some(by) = self.known.turned.next() {
            self.change_output(win, move |level| Change::Volume(level.adjust(by)));
        }
    }

    pub(super) fn press_mute(&mut self, win: &Window) {
        self.change_output(win, |level| Change::Mute(!level.muted));
    }

    fn change_output(&self, win: &Window, change: impl Fn(Level) -> Change + Send + 'static) {
        let uk = win.uk();
        if !cfg!(test) {
            self.quick_job(move || Answer::Turned(change_output(change, uk).map(Box::new)));
        }
    }

    fn send_volume(&mut self, win: &Window) {
        if let Some((view, _)) = self.quick_view()
            && let Some(to) = view.loud.next()
        {
            self.write_volume(win, Change::Volume(to));
        }
    }

    fn write_volume(&mut self, win: &Window, change: Change) {
        let Some(Some(control)) = &self.known.volume else {
            return;
        };
        let (target, uk) = (control.target.clone(), win.uk());
        if !cfg!(test) {
            self.quick_job(move || {
                Answer::VolumeSet(change_volume(&target, change, uk).map(Box::new))
            });
        }
    }

    /// Off or on, once the level before it is written.
    fn mute(&mut self, win: &Window) {
        if let Some((view, known)) = self.quick_view()
            && let Some(Some(control)) = &known.volume
            && view.loud.writing.is_none()
        {
            let level = control.level;
            view.loud.writing = Some(level.percent);
            self.write_volume(win, Change::Mute(!level.muted));
        }
    }

    fn slide(&mut self, win: &Window, id: u16, to: u8, keyboard: bool) -> Result<()> {
        let Some((view, known)) = self.quick_view() else {
            return Ok(());
        };
        let slide = match id {
            LIGHT if matches!(known.light, Some(Some(_))) => &mut view.light,
            VOLUME if matches!(known.volume, Some(Some(_))) => &mut view.loud,
            _ => return Ok(()),
        };
        slide.wanted = Some(to);
        view.render(win, known, id, keyboard)?;
        match id {
            LIGHT => self.send_light(win),
            _ => self.send_volume(win),
        }
        Ok(())
    }

    fn shift(&mut self, win: &Window, id: u16, by: i32, keyboard: bool) -> Result<()> {
        let Some((view, known)) = self.quick_view() else {
            return Ok(());
        };
        let volume = known.volume.iter().flatten().next();
        let level = match id {
            LIGHT => view.light.wanted.or(known.light.flatten()),
            _ => view.loud.wanted.or(volume.map(|c| c.level.percent)),
        };
        match level {
            Some(level) => {
                let to = (i32::from(level) + by).clamp(0, 100) as u8;
                self.slide(win, id, to, keyboard)
            }
            None => Ok(()),
        }
    }

    fn quick_settings(&mut self, win: &Window, command: Command) {
        self.hide_panel(win);
        self.start_job(win, move || shell::run_command(command));
    }

    fn flip(&mut self, win: &Window, of: Toggle, keyboard: bool) -> Result<()> {
        let Some((view, known)) = self.quick_view() else {
            return Ok(());
        };
        if view.busy.is_some() || known.loading(of) {
            return Ok(());
        }
        let Some(on) = known.state(of).map(|now| !now) else {
            // Windows explains there what stands in the way.
            let command = match of {
                Toggle::Wifi => Command::Wifi,
                Toggle::Bluetooth => Command::Bluetooth,
                Toggle::Quiet => Command::Notifications,
                Toggle::Airplane => Command::Network,
                Toggle::Night => Command::NightLight,
                Toggle::Awake => Command::PowerOptions,
            };
            self.quick_settings(win, command);
            return Ok(());
        };
        if let Some(text) = known.warning(win, of, on) {
            let action = if on {
                win.tr("Turn on", "Увімкнути")
            } else {
                win.tr("Turn off", "Вимкнути")
            };
            let agreed = win.confirm_action(&text, action, true);
            view.panel.activate();
            if !agreed {
                return Ok(());
            }
        }
        view.busy = Some((of, on));
        view.notice = None;
        let id = view.panel.focused();
        view.render(win, known, id, keyboard)?;
        if !cfg!(test) && !self.quick_job(move || Answer::Switched(of, quick::switch(of, on))) {
            self.quick_ready(win, Answer::Switched(of, Err(E_FAIL.into())))?;
        }
        Ok(())
    }

    fn projection_menu(&mut self, win: &Window, id: u16) -> Result<()> {
        let Some((view, known)) = self.quick_view() else {
            return Ok(());
        };
        let mut menu = Menu::default();
        let screens = known.screens.clone().flatten();
        let choices = screens.as_ref().map_or(&[][..], |s| &s.choices);
        for (n, &mode) in choices.iter().enumerate() {
            let current = screens.as_ref().and_then(|s| s.current) == Some(mode);
            menu.option(n as u16 + 1, projection(win, mode), current, true);
        }
        if choices.len() < 2 {
            let text = win.tr(
                "No other display is connected",
                "Іншого екрана не під’єднано",
            );
            menu.option(0, text, false, false);
        }
        menu.separator();
        menu.action(100, win.tr("Display settings…", "Параметри дисплея…"))
            .mark("\u{e713}");
        let point = view.panel.below(id).unwrap_or_else(Panel::point);
        let picked = menu.at(win, point)?;
        view.panel.activate();
        if picked == 100 {
            self.quick_settings(win, Command::Display);
        } else if let Some(&mode) = picked.checked_sub(1).and_then(|n| choices.get(n as usize))
            && screens.as_ref().and_then(|s| s.current) != Some(mode)
        {
            view.notice = None;
            self.quick_job(move || Answer::Projected(quick::project(mode)));
        }
        Ok(())
    }

    pub(super) fn quick_click(&mut self, win: &Window, id: u16, keyboard: bool) -> Result<()> {
        if !self
            .quick_view()
            .is_some_and(|(view, _)| view.order.contains(&id))
        {
            return Ok(());
        }
        match id {
            _ if id >= BACK => self.page_click(win, id, keyboard)?,
            SETTINGS => self.quick_settings(win, Command::Network),
            SOUND => {
                self.hide_panel(win);
                self.sound_panel(win, true);
            }
            LIGHT | VOLUME => {}
            MUTE => self.mute(win),
            _ if id == MORE + WIFI => self.quick_page(win, Page::Wifi, keyboard)?,
            _ if id == MORE + BLUETOOTH => self.quick_page(win, Page::Bluetooth, keyboard)?,
            _ if id == TILE + PROJECT => self.projection_menu(win, id)?,
            _ => {
                if let Some(of) = toggle(id - TILE) {
                    self.flip(win, of, keyboard)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn quick_pointer(&mut self, win: &Window, id: u16, msg: u32) -> Result<()> {
        let Some((view, _)) = self.quick_view() else {
            return Ok(());
        };
        view.panel.pointer(id, msg);
        if !matches!(id, LIGHT | VOLUME) {
            return Ok(());
        }
        match msg {
            WM_LBUTTONDOWN => view.dragging = Some(id),
            WM_LBUTTONUP => {
                view.dragging = None;
                return Ok(());
            }
            WM_MOUSEMOVE if view.dragging == Some(id) && view.panel.captured(id) => {}
            _ => return Ok(()),
        }
        if let Some((x, width)) = view.panel.position(id) {
            self.slide(win, id, percent(x, width, win.px(7)), false)?;
        }
        Ok(())
    }

    pub(super) fn quick_scroll(&mut self, win: &Window, delta: i16) -> Result<()> {
        if self.page_scroll(win, delta)? {
            return Ok(());
        }
        let Some((view, _)) = self.quick_view() else {
            return Ok(());
        };
        let Some(id) = view.panel.hit().filter(|id| matches!(id, &LIGHT | &VOLUME)) else {
            view.wheel = (0, 0);
            view.panel.scroll(win, delta);
            return Ok(());
        };
        let turned = i32::from(delta) + if view.wheel.0 == id { view.wheel.1 } else { 0 };
        view.wheel = (id, turned % 120);
        if turned / 120 != 0 {
            self.shift(win, id, 2 * (turned / 120), false)?;
        }
        Ok(())
    }

    pub(super) fn quick_key(&mut self, win: &Window, key: VIRTUAL_KEY, shift: bool) -> Result<()> {
        let Some((view, _)) = self.quick_view() else {
            return Ok(());
        };
        let id = view.panel.focused();
        let page = view.pages.now != Page::Tiles;
        match key {
            VK_ESCAPE if page => self.page_back(win, true)?,
            VK_UP | VK_DOWN if page => self.page_arrow(win, key == VK_DOWN)?,
            VK_ESCAPE => {
                let from = view.panel.from;
                self.hide_panel(win);
                win.focus(from);
            }
            VK_TAB => view.panel.tab(win, &view.order, shift),
            VK_RETURN | VK_SPACE => self.quick_click(win, id, true)?,
            _ if matches!(id, LIGHT | VOLUME) => {
                let by = match key {
                    VK_LEFT | VK_DOWN => -1,
                    VK_RIGHT | VK_UP => 1,
                    VK_PRIOR => 10,
                    VK_NEXT => -10,
                    VK_HOME => -100,
                    VK_END => 100,
                    _ => return Ok(()),
                };
                self.shift(win, id, by, true)?;
            }
            _ => {}
        }
        Ok(())
    }
}

impl Known {
    fn confirmed(&mut self, of: Toggle, on: bool) {
        let power = if on { Power::On } else { Power::Off };
        let modes = self.modes.as_mut();
        match of {
            Toggle::Wifi | Toggle::Bluetooth => {
                if let Some(Some(radios)) = &mut self.radios {
                    match of {
                        Toggle::Wifi => radios.wifi = power,
                        _ => radios.bluetooth = power,
                    }
                }
            }
            Toggle::Quiet => {
                if let Some(modes) = modes {
                    modes.quiet = Some(if on { Quiet::On } else { Quiet::Off });
                }
            }
            Toggle::Airplane => {
                if let Some(modes) = modes {
                    modes.airplane = Some(on);
                }
            }
            Toggle::Night => {
                if let Some(modes) = modes {
                    modes.night = Some(on);
                }
            }
            Toggle::Awake => {
                if let Some(modes) = modes {
                    modes.awake = on;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn radios() -> Radios {
        Radios {
            wifi: Power::On,
            bluetooth: Power::On,
            networks: vec![Network {
                name: "Studio".into(),
                wireless: true,
                internet: true,
                open: false,
                bars: Some(4),
                adapter: Some(windows::core::GUID::from_u128(1)),
            }],
            devices: vec!["Mouse".into(), "Headphones".into()],
        }
    }

    fn known() -> Known {
        Known {
            radios: Some(Some(radios())),
            modes: Some(Modes {
                quiet: Some(Quiet::Off),
                airplane: Some(false),
                night: Some(false),
                awake: false,
            }),
            screens: Some(Some(Screens {
                current: Some(Projection::First),
                choices: vec![Projection::First],
            })),
            light: Some(Some(46)),
            volume: Some(Some(Control {
                target: AudioTarget::Output("speakers".into()),
                name: "Speakers".into(),
                image: None,
                level: Level {
                    percent: 64,
                    muted: false,
                },
                silent: false,
            })),
            ..Default::default()
        }
    }

    pub(super) fn opened() -> Result<(Window, Bar)> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        let p = |v| win.px(v);
        unsafe {
            SetWindowPos(
                win.handle,
                None,
                0,
                p(1392),
                p(2560),
                p(48),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
        }
        win.bounds.set(RECT {
            left: 0,
            top: 0,
            right: p(2560),
            bottom: p(1440),
        });
        bar.layout(&win);
        bar.known = known();
        bar.quick_panel(&win, 0, false)?;
        Ok((win, bar))
    }

    pub(super) fn view(bar: &mut Bar) -> &mut View {
        bar.quick_view().unwrap().0
    }

    #[test]
    fn has_the_drawn_place_and_separate_buttons_for_split_tiles() -> Result<()> {
        let (win, mut bar) = opened()?;
        let p = |v| win.px(v);
        let mut r = RECT::default();
        unsafe { GetWindowRect(view(&mut bar).panel.hwnd, &mut r)? };
        assert_eq!((r.left, r.top), (p(2181), p(1038)));
        assert_eq!((r.right - r.left, r.bottom - r.top), (p(367), p(342)));
        let order = view(&mut bar).order.clone();
        let tiles = [310, 320, 311, 321, 312, 313, 314, 315];
        let below = [LIGHT, MUTE, VOLUME, SOUND];
        assert_eq!(order, [&[SETTINGS][..], &tiles, &below].concat());
        assert_eq!(view(&mut bar).panel.focused(), TILE);
        bar.quick_key(&win, VK_TAB, false)?;
        assert_eq!(view(&mut bar).panel.focused(), MORE);
        bar.quick_key(&win, VK_ESCAPE, false)?;
        assert!(bar.overlay.is_none());
        Ok(())
    }

    #[test]
    fn no_tile_leaves_the_panel_of_a_narrow_bar() -> Result<()> {
        for width in [330, 366, 367, 376, 390, 391, 400] {
            let mut win = Window::isolated(Surface::Bar)?;
            win.resize_hidden(width, 48)?;
            let mut bar = Bar::build(&mut win, None, Writers::new())?;
            bar.layout(&win);
            bar.known = known();
            win.bounds.set(RECT {
                right: win.px(width),
                bottom: win.px(900),
                ..Default::default()
            });
            bar.quick_panel(&win, 0, false)?;
            let panel = &view(&mut bar).panel;
            let mut whole = RECT::default();
            unsafe { GetWindowRect(panel.hwnd, &mut whole)? };
            for id in [SETTINGS, 310, 320, 311, 321, 312, 313, 314, 315] {
                let mut r = RECT::default();
                unsafe { GetWindowRect(panel.child(id).unwrap(), &mut r)? };
                let inside =
                    whole.left + win.px(10) <= r.left && r.right <= whole.right - win.px(10);
                assert!(inside, "{width} {id}: {r:?} in {whole:?}");
            }
        }
        Ok(())
    }

    #[test]
    fn a_tile_turns_only_after_windows_confirms() -> Result<()> {
        let (win, mut bar) = opened()?;
        bar.quick_click(&win, TILE + NIGHT, false)?;
        assert_eq!(view(&mut bar).busy, Some((Toggle::Night, true)));
        let busy = view(&mut bar).busy;
        assert!(!bar.known.tile(&win, NIGHT, busy).on);
        // A second change waits for the first.
        bar.quick_click(&win, TILE + QUIET, false)?;
        assert_eq!(view(&mut bar).busy, Some((Toggle::Night, true)));
        bar.quick_ready(&win, Answer::Switched(Toggle::Night, Err(E_FAIL.into())))?;
        assert!(view(&mut bar).notice.is_some());
        assert_eq!(bar.known.state(Toggle::Night), Some(false));
        bar.quick_click(&win, TILE + NIGHT, false)?;
        assert!(view(&mut bar).notice.is_none());
        bar.quick_ready(&win, Answer::Switched(Toggle::Night, Ok(())))?;
        assert_eq!(bar.known.state(Toggle::Night), Some(true));
        Ok(())
    }

    #[test]
    fn only_a_change_that_can_take_the_mouse_away_asks_first() -> Result<()> {
        let (win, mut bar) = opened()?;
        // Questions are declined in tests, so nothing may start.
        for tile in [BLUETOOTH, AIRPLANE] {
            bar.quick_click(&win, TILE + tile, false)?;
            assert_eq!(view(&mut bar).busy, None);
        }
        let text = |of, on| bar.known.warning(&win, of, on);
        for (of, on) in [(Toggle::Bluetooth, false), (Toggle::Airplane, true)] {
            assert!(text(of, on).unwrap().contains("Mouse, Headphones"));
            assert!(text(of, !on).is_none());
        }
        assert!(text(Toggle::Wifi, false).is_none() && text(Toggle::Wifi, true).is_none());
        let Some(Some(r)) = &mut bar.known.radios else {
            unreachable!()
        };
        r.devices.clear();
        for (of, on) in [(Toggle::Bluetooth, false), (Toggle::Airplane, true)] {
            assert!(bar.known.warning(&win, of, on).is_none());
        }
        Ok(())
    }

    #[test]
    fn missing_parts_are_named_and_not_imitated() -> Result<()> {
        let (win, mut bar) = opened()?;
        let mut none = radios();
        (none.wifi, none.bluetooth) = (Power::Missing, Power::Blocked);
        bar.quick_ready(&win, Answer::Radios(Some(none)))?;
        bar.quick_ready(&win, Answer::Light(None))?;
        bar.quick_ready(
            &win,
            Answer::Modes(Modes {
                quiet: Some(Quiet::Stopped),
                ..Default::default()
            }),
        )?;
        assert!(!view(&mut bar).order.contains(&LIGHT));
        for of in [
            Toggle::Wifi,
            Toggle::Bluetooth,
            Toggle::Quiet,
            Toggle::Airplane,
            Toggle::Night,
        ] {
            assert_eq!(bar.known.state(of), None);
        }
        bar.quick_ready(&win, Answer::Screens(None))?;
        assert!((0..=PROJECT).all(|n| bar.known.tile(&win, n, None).dead));
        // Nothing is wrong while the answer is on its way or a rule is at work.
        let fresh = Known::default();
        assert!((0..=PROJECT).all(|n| !fresh.tile(&win, n, None).dead));
        let mut ruled = known();
        ruled.modes.as_mut().unwrap().quiet = Some(Quiet::Rule);
        let tile = ruled.tile(&win, QUIET, None);
        assert!(tile.on && !tile.dead);
        let details: Vec<_> = (0..5)
            .map(|n| bar.known.tile(&win, n, None).detail)
            .collect();
        assert_eq!(details[3], details[4]);
        assert!(
            details[..4]
                .iter()
                .enumerate()
                .all(|(i, d)| !details[..i].contains(d))
        );
        Ok(())
    }

    #[test]
    fn without_notifications_the_screen_can_be_kept_on_instead() -> Result<()> {
        let (win, mut bar) = opened()?;
        let (quiet, awake) = (TILE + QUIET, TILE + AWAKE);
        assert!(!view(&mut bar).order.contains(&awake));
        let mut modes = known().modes.unwrap();
        modes.quiet = Some(Quiet::Stopped);
        bar.quick_ready(&win, Answer::Modes(modes))?;
        let order = view(&mut bar).order.clone();
        assert_eq!(order[1..7], [310, 320, 311, 321, awake, 313]);
        bar.quick_click(&win, awake, false)?;
        assert_eq!(view(&mut bar).busy, Some((Toggle::Awake, true)));
        bar.quick_ready(&win, Answer::Switched(Toggle::Awake, Ok(())))?;
        let tile = bar.known.tile(&win, AWAKE, None);
        assert!(tile.on && !tile.dead && tile.detail == "On");
        // The service is back, but the switch must stay in reach while it is on.
        modes = Modes {
            quiet: Some(Quiet::Off),
            awake: true,
            ..modes
        };
        bar.quick_ready(&win, Answer::Modes(modes))?;
        assert!(view(&mut bar).order.contains(&awake));
        modes.awake = false;
        bar.quick_ready(&win, Answer::Modes(modes))?;
        let order = &view(&mut bar).order;
        assert!(order.contains(&quiet) && !order.contains(&awake));
        Ok(())
    }

    #[test]
    fn a_percent_has_its_space_in_ukrainian_and_fits_the_slider() -> Result<()> {
        let win = Window::isolated(Surface::Bar)?;
        assert_eq!(win.percent(42), "42%");
        win.test_language(new_win::start::settings::Language::Ukrainian);
        assert_eq!(win.percent(42), "42\u{a0}%");
        let theme = crate::theme::Theme::new(96);
        let (width, _) = crate::ink::measure(theme.small, &win.percent(100)).unwrap();
        assert!(width <= 42, "{width}");
        Ok(())
    }

    #[test]
    fn no_state_of_a_tile_is_cut() -> Result<()> {
        use new_win::start::settings::Language;
        let win = Window::isolated(Surface::Bar)?;
        let theme = crate::theme::Theme::new(96);
        let check = |known: &Known, busy| {
            for n in known.tiles() {
                let tile = known.tile(&win, n, busy);
                // Beside the icon, and before the arrow or the edge.
                let room = match n {
                    WIFI | BLUETOOTH => 129 - 38 - 6,
                    PROJECT => 165 - 38 - 36,
                    _ => 165 - 38 - 6,
                };
                for (font, text) in [(theme.small, tile.title), (theme.hint, &tile.detail)] {
                    let (width, _) = crate::ink::measure(font, text).unwrap();
                    assert!(width <= room, "{width} of {room}: {text}");
                }
            }
        };
        for language in [Language::English, Language::Ukrainian] {
            win.test_language(language);
            check(&Known::default(), None);
            let mut known = known();
            for on in [true, false] {
                check(&known, Some((Toggle::Wifi, on)));
            }
            for mode in Projection::ALL {
                known.screens = Some(Some(Screens {
                    current: Some(mode),
                    choices: Projection::ALL.to_vec(),
                }));
                check(&known, None);
            }
            for power in [Power::On, Power::Off, Power::Missing, Power::Blocked] {
                let mut r = radios();
                (r.wifi, r.bluetooth) = (power, power);
                r.networks[0].internet = false;
                r.devices.clear();
                known.radios = Some(Some(r.clone()));
                check(&known, None);
                r.networks.clear();
                known.radios = Some(Some(r));
                check(&known, None);
            }
            for quiet in [Some(Quiet::Stopped), Some(Quiet::Rule), None] {
                known.modes = Some(Modes {
                    quiet,
                    ..Default::default()
                });
                check(&known, None);
            }
        }
        Ok(())
    }

    #[test]
    fn projection_needs_a_second_display() -> Result<()> {
        let win = Window::isolated(Surface::Bar)?;
        let mut known = known();
        let tile = known.tile(&win, PROJECT, None);
        assert!(tile.dead && tile.detail == "One display");
        known.screens = Some(Some(Screens {
            current: Some(Projection::Extend),
            choices: Projection::ALL.to_vec(),
        }));
        let tile = known.tile(&win, PROJECT, None);
        assert!(tile.on && !tile.dead && tile.detail == "Extend");
        Ok(())
    }

    #[test]
    fn brightness_sends_the_last_choice_once_the_display_is_free() -> Result<()> {
        let (win, mut bar) = opened()?;
        assert_eq!(
            (
                percent(0, 252, 7),
                percent(126, 252, 7),
                percent(300, 252, 7)
            ),
            (0, 50, 100)
        );
        let light = |bar: &mut Bar| {
            let slide = &view(bar).light;
            (slide.writing, slide.wanted)
        };
        bar.shift(&win, LIGHT, 4, true)?;
        assert_eq!(light(&mut bar), (Some(50), Some(50)));
        bar.shift(&win, LIGHT, 10, true)?;
        assert_eq!(light(&mut bar), (Some(50), Some(60)));
        bar.quick_ready(&win, Answer::LightSet(Some(50)))?;
        assert_eq!(light(&mut bar), (Some(60), Some(60)));
        bar.quick_ready(&win, Answer::LightSet(Some(60)))?;
        assert_eq!(light(&mut bar), (None, None));
        assert_eq!(bar.known.light, Some(Some(60)));
        Ok(())
    }

    #[test]
    fn quick_turns_of_the_wheel_add_up_while_the_sound_is_busy() -> Result<()> {
        let (win, mut bar) = opened()?;
        let state = |bar: &Bar| (bar.known.turned.busy, bar.known.turned.wanted);
        bar.turn_volume(&win, 60);
        assert_eq!(state(&bar), (false, 0));
        bar.turn_volume(&win, 60);
        assert_eq!(state(&bar), (true, 0));
        bar.turn_volume(&win, 240);
        bar.turn_volume(&win, -120);
        assert_eq!(state(&bar), (true, 2));
        bar.quick_ready(&win, Answer::Turned(None))?;
        assert_eq!(state(&bar), (true, 0));
        bar.quick_ready(&win, Answer::Turned(None))?;
        assert_eq!(state(&bar), (false, 0));
        Ok(())
    }

    #[test]
    fn the_volume_is_changed_and_muted_in_the_panel() -> Result<()> {
        let (win, mut bar) = opened()?;
        let answer = |percent, muted| {
            let Some(Some(mut control)) = known().volume else {
                unreachable!()
            };
            control.level = Level { percent, muted };
            let mut data = Snapshot::default();
            data.output.master = Some(control);
            Answer::VolumeSet(Some(Box::new(data)))
        };
        let loud = |bar: &mut Bar| {
            let slide = &view(bar).loud;
            (slide.writing, slide.wanted)
        };
        bar.shift(&win, VOLUME, 1, true)?;
        assert_eq!(view(&mut bar).panel.focused(), VOLUME);
        assert_eq!(loud(&mut bar), (Some(65), Some(65)));
        // The switch waits for the level before it.
        bar.quick_click(&win, MUTE, false)?;
        assert_eq!(loud(&mut bar), (Some(65), Some(65)));
        bar.quick_ready(&win, answer(65, false))?;
        assert_eq!(loud(&mut bar), (None, None));
        bar.quick_click(&win, MUTE, false)?;
        assert_eq!(loud(&mut bar), (Some(65), None));
        // A level that is chosen meanwhile goes after the switch.
        bar.shift(&win, VOLUME, 5, true)?;
        assert_eq!(loud(&mut bar), (Some(65), Some(70)));
        bar.quick_ready(&win, answer(65, true))?;
        assert_eq!(loud(&mut bar), (Some(70), Some(70)));
        bar.quick_ready(&win, Answer::VolumeSet(None))?;
        assert_eq!(loud(&mut bar), (None, None));
        assert!(!view(&mut bar).order.contains(&VOLUME));
        assert!(view(&mut bar).order.contains(&SOUND));
        Ok(())
    }

    #[test]
    fn sound_returns_to_quick_settings() -> Result<()> {
        let (win, mut bar) = opened()?;
        bar.quick_click(&win, SOUND, true)?;
        assert!(matches!(bar.overlay, Some(Overlay::Sound(_))));
        bar.key_with_modifiers(&win, VK_ESCAPE, 0, Modifiers::default());
        assert_eq!(view(&mut bar).panel.focused(), SOUND);
        // The sound button itself still closes with Escape.
        bar.hide_panel(&win);
        bar.sound_panel(&win, false);
        bar.key_with_modifiers(&win, VK_ESCAPE, 0, Modifiers::default());
        assert!(bar.overlay.is_none());
        Ok(())
    }
}
