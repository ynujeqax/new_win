//! The panel never indexes a pending write by the position of a mixer row.
//! During a press, keep the original controls alive until the gesture ends.
//! The sound follows a slider at once, as the one in quick settings does.
mod view;
pub(super) use view::{speaker, tap};
mod worker;
use super::{
    flyout::{Art, Item, Panel, Style},
    *,
};
use new_win::{
    native::{
        media::{self, Cover, Playing},
        shell::Icon,
    },
    start::commands::Command,
    taskbar::audio::{
        Change, Control, Device, Flow, Gesture, Level, Request, Route, Snapshot,
        Target as AudioTarget,
    },
};
use std::{collections::HashMap, path::PathBuf};
use worker::{Choice, Job, Reading, Tap, Worker};

const OPTIONS: u16 = 400;
pub(super) const BACK: u16 = 401;
pub(super) const MICROPHONE: u16 = 402;
pub(super) const MIXER: u16 = 403;
const PRIVACY: u16 = 404;
const RESET: u16 = 405;
const CONFIRM: u16 = 406;
const CANCEL: u16 = 407;
const VOLUME: u16 = 408;
const MUTE: u16 = 409;
/// Mutes the microphone from the first page.
const MIC: u16 = 410;
/// The first of three buttons for what plays now.
const TAP: u16 = 411;
/// The line with the place in what plays, right after them.
const PLACE: u16 = TAP + 3;
/// The seconds of one press of an arrow and of Page Up.
const STEP: i64 = 5;
const LEAP: i64 = 30;
/// A program needs a moment before it tells the place that it was sent to.
const SETTLES: Duration = Duration::from_millis(1500);
const DEVICE: u16 = 500;
const ROW: u16 = 2000;

/// How long a page may wait for its values before it is shown without them.
const PATIENCE: Duration = Duration::from_millis(200);
/// The same for the whole panel. The bar stands still for this time.
const OPENING: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Output,
    Input,
    Mixer,
    Reset,
}
pub(super) enum Action {
    Stay,
    Close,
    /// To the quick settings that opened this panel.
    Back(bool),
    Open(Command),
}

thread_local! {
    static LAST: std::cell::RefCell<Option<Snapshot>> = const { std::cell::RefCell::new(None) };
    /// So that the panel does not grow just after it has opened.
    static PLAYED: std::cell::RefCell<Option<Playing>> = const { std::cell::RefCell::new(None) };
}

fn tap_id(command: media::Command) -> u16 {
    TAP + match command {
        media::Command::Previous => 0,
        media::Command::Play | media::Command::Pause => 1,
        media::Command::Next => 2,
        media::Command::To(_) => PLACE - TAP,
    }
}

/// The panel opens with these values until its own reading comes.
pub(super) fn remember(data: &Snapshot) {
    LAST.set(Some(data.clone()));
}

/// The rows stay where they are while the panel is open, also after a choice.
fn keep_order(new: &mut [Device], old: &[Device]) {
    new.sort_by_key(|d| old.iter().position(|o| o.id == d.id).unwrap_or(usize::MAX));
}
fn after(mut level: Level, change: Change) -> Level {
    match change {
        Change::Volume(v) => level.percent = v,
        Change::Mute(b) => level.muted = b,
    }
    level
}
fn current_first(route: &mut Route) {
    let active = route.active.as_ref();
    route.devices.sort_by_key(|d| active != Some(&d.id));
}

pub(super) struct View {
    worker: Option<Worker>,
    pub panel: Panel,
    page: Page,
    nested: bool,
    data: Snapshot,
    loaded: bool,
    /// The page that the last answer was for. Until it is the shown one,
    /// nobody knows yet what is missing on it.
    heard: Option<Page>,
    /// The page that is shown as soon as its values come, and its focus.
    next: Option<(Page, u16, bool, Instant)>,
    icons: HashMap<PathBuf, super::flyout::Art>,
    failed: Vec<String>,
    queue: Vec<Request>,
    sending: Vec<Request>,
    /// A device that the user chose: not sent yet, and not answered yet.
    choice: Option<Choice>,
    chosen: Option<Choice>,
    playing: Option<Playing>,
    cover: Option<(Cover, Art)>,
    taps: Vec<Tap>,
    /// The second under the pointer that holds the line.
    place: Option<u32>,
    /// The second that was asked for last, and when.
    sought: Option<(Instant, u32)>,
    order: Vec<u16>,

    pressed: Option<u16>,
    gesture: Option<(u16, Gesture)>,
    wheel: Option<(AudioTarget, i32)>,
    reset: Vec<Request>,
}

impl Drop for View {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let (queue, taps) = (&mut self.queue, &mut self.taps);
            worker.finish(
                std::mem::take(queue),
                self.choice.take(),
                std::mem::take(taps),
            );
        }
    }
}

impl View {
    /// `nested` when quick settings opened the panel and wait behind it.
    pub fn open(win: &Window, from: u16, nested: bool) -> Result<Self> {
        let mut panel = Panel::new(win, from, win.tr("Sound", "Звук"))?;
        panel.least = Some(0);
        if nested {
            panel.rises = None;
        }
        let worker = if cfg!(test) {
            None
        } else {
            Worker::start(win.handle)
        };
        let mut last = LAST.with_borrow(Clone::clone);
        if let Some(last) = &mut last {
            current_first(&mut last.output);
            current_first(&mut last.input);
        }
        let mut view = Self {
            worker,
            panel,
            page: Page::Output,
            nested,
            loaded: last.is_some(),
            heard: None,
            data: last.unwrap_or_default(),
            next: None,
            icons: HashMap::new(),
            failed: Vec::new(),
            queue: Vec::new(),
            sending: Vec::new(),
            choice: None,
            chosen: None,
            playing: None,
            cover: None,
            taps: Vec::new(),
            place: None,
            sought: None,
            order: Vec::new(),

            pressed: None,
            gesture: None,
            wheel: None,
            reset: Vec::new(),
        };
        view.play(PLAYED.with_borrow(Clone::clone));
        view.refresh(win);
        view.first(win, OPENING)?;
        Ok(view)
    }

    /// Whether anything of what plays is new.
    fn play(&mut self, mut playing: Option<Playing>) -> bool {
        // The next recording has a place of its own.
        let title = |now: &Option<Playing>| now.as_ref().map(|now| now.title.clone());
        if title(&self.playing) != title(&playing) {
            self.sought = None;
        }
        if let Some(now) = &mut playing
            && let Some((since, at)) = self.sought.filter(|sought| sought.0.elapsed() < SETTLES)
            && let Some(time) = &mut now.time
        {
            let goes = now.commands.contains(&media::Command::Pause);
            let on = if goes { since.elapsed().as_secs() } else { 0 };
            time.at = (at + on as u32).min(time.whole);
        }
        if self.playing == playing {
            return false;
        }
        let cover = playing.as_ref().and_then(|now| now.cover.clone());
        if self.cover.as_ref().map(|(known, _)| known) != cover.as_ref() {
            self.cover = cover.and_then(|cover| {
                let art = crate::surface::Surface::from_image(&cover.0)?;
                Some((cover, Art(std::rc::Rc::new(art))))
            });
        }
        self.playing = playing;
        true
    }

    /// Sends what plays to this second. It is shown there at once.
    fn seek(&mut self, win: &Window, at: i64, keyboard: bool) -> Result<()> {
        let Some(playing) = &mut self.playing else {
            return Ok(());
        };
        let Some(time) = playing.time.as_mut().filter(|time| time.moves) else {
            return Ok(());
        };
        time.at = at.clamp(0, time.whole.into()) as u32;
        let at = time.at;
        // Of many steps only the last one is worth the way.
        self.taps
            .retain(|(_, command)| !matches!(command, media::Command::To(_)));
        self.taps.push((playing.clone(), media::Command::To(at)));
        self.sought = Some((Instant::now(), at));
        self.failed.clear();
        self.refresh(win);
        self.render(win, PLACE, keyboard)
    }

    /// The second of the line that is under the pointer.
    fn pointed(&self, win: &Window) -> Option<u32> {
        let time = self.playing.as_ref()?.time?;
        let (x, w) = self.panel.position(PLACE)?;
        let radius = win.px(7);
        let length = (w - 2 * radius).max(1);
        let x = (x - radius).clamp(0, length);
        Some((i64::from(time.whole) * i64::from(x) / i64::from(length)) as u32)
    }

    /// Music may have begun or ended since the last time, and its row changes
    /// the height. So the panel comes with the answer, unless that is late.
    fn first(&mut self, win: &Window, patience: Duration) -> Result<()> {
        let reading = self.worker.as_mut().and_then(|w| w.wait(patience));
        if let Some(reading) = reading {
            self.accept(win, reading)?;
        }
        if self.order.is_empty() {
            self.render(win, OPTIONS, false)?;
        }
        Ok(())
    }

    fn current(&self, id: u16) -> Option<&Control> {
        if id == MIC {
            self.data.input.master.as_ref()
        } else if matches!(id, VOLUME | MUTE) {
            if self.page == Page::Input {
                self.data.input.master.as_ref()
            } else {
                self.data.output.master.as_ref()
            }
        } else if self.page == Page::Mixer {
            self.data
                .sessions
                .as_ref()?
                .get(usize::from(id.checked_sub(ROW)? / 2))
        } else {
            None
        }
    }
    fn is_slider(id: u16) -> bool {
        id == VOLUME || (id >= ROW && id % 2 == 1)
    }
    /// The level once all that was asked for is done.
    fn settled(&self, c: &Control) -> Level {
        let asked = self.sending.iter().chain(&self.queue);
        asked
            .filter(|r| r.control.target == c.target)
            .fold(c.level, |level, r| after(level, r.change))
    }
    fn display(&self, c: &Control) -> Level {
        let mut level = self.settled(c);
        if let Some((_, g)) = &self.gesture
            && g.original.target == c.target
        {
            level.percent = g.preview;
        }
        level
    }
    fn enqueue(&mut self, id: u16, change: Change) {
        let Some(mut control) = self.current(id).cloned() else {
            return;
        };
        // Coalesce repeated key events while a read is in progress.
        let replace = self.queue.last().is_some_and(|r| {
            r.control.target == control.target
                && std::mem::discriminant(&r.change) == std::mem::discriminant(&change)
        });
        if replace {
            self.queue.pop();
        }
        control.level = self.settled(&control);
        if let Some(request) = Request::new(&control, change)
            && self.queue.len() < 128
        {
            self.failed.clear();
            self.queue.push(request);
        }
    }
    /// A device can round the level that it was given. What waits starts from
    /// the level that was read after it.
    fn rebase(&mut self, sent: &[Request], data: &Snapshot) {
        for target in sent.iter().map(|r| &r.control.target) {
            let Some(mut level) = data.find(target).map(|c| c.level) else {
                continue;
            };
            let waiting = self.queue.iter_mut();
            for r in waiting.filter(|r| r.control.target == *target) {
                r.control.level = level;
                level = after(level, r.change);
            }
        }
    }
    /// The page that the next reading is for.
    fn wanted(&self) -> Page {
        self.next.map_or(self.page, |next| next.0)
    }
    fn refresh(&mut self, win: &Window) {
        if self.page == Page::Reset {
            return;
        }
        let page = self.wanted();
        if let Some(worker) = &mut self.worker
            && !worker.busy
        {
            let writes = std::mem::take(&mut self.queue);
            if worker.send(Job::Refresh {
                page,
                uk: win.uk(),
                side: win.px(24),
                writes: writes.clone(),
                choice: self.choice.clone(),
                taps: self.taps.clone(),
            }) {
                self.taps.clear();
                self.sending = writes;
                self.chosen = self.choice.take();
            } else {
                // A disconnected channel is handled by poll before any retry.
                self.queue = writes;
            }
        }
    }
    fn accept(&mut self, win: &Window, reading: Reading) -> Result<()> {
        let mut changed = !self.loaded || !self.sending.is_empty() || self.chosen.take().is_some();
        changed |= self.heard.replace(reading.page) != Some(reading.page);
        let focus = self.panel.focused();
        let target = self.current(focus).map(|c| c.target.clone());
        let sent = std::mem::take(&mut self.sending);
        if !self.loaded {
            self.failed.clear();
        }
        if !reading.failed.is_empty() {
            self.failed = reading.failed;
            self.queue.clear();
            changed = true;
        }
        changed |= self.keep_icons(reading.icons);
        if let Some(playing) = reading.playing {
            PLAYED.set(playing.clone());
            changed |= self.play(playing);
        }
        let arrived = self.next.take_if(|next| next.0 == reading.page);
        if let Some(mut data) = reading.data {
            self.rebase(&sent, &data);
            if reading.page == Page::Input && self.page != Page::Input && arrived.is_none() {
                data.peak = None;
            }
            if self.loaded {
                keep_order(&mut data.output.devices, &self.data.output.devices);
                keep_order(&mut data.input.devices, &self.data.input.devices);
            }
            self.loaded = true;
            if reading.page == Page::Output {
                remember(&data);
            }
            if self.data != data {
                self.data = data;
                changed = true;
            }
        } else {
            self.data = Snapshot::default();
            self.play(None);
            self.loaded = false;
            self.failed = vec![win.tr("Sound unavailable", "Звук недоступний").into()];
            self.queue.clear();
            changed = true;
        }
        if let Some((page, focus, keyboard, _)) = arrived {
            return self.turn(win, page, focus, keyboard);
        }
        let waits = !self.queue.is_empty() || self.choice.is_some() || !self.taps.is_empty();
        if waits || reading.page != self.wanted() {
            self.refresh(win)
        }
        if changed {
            let next = if let Some(target) = target {
                self.locate(&target, Self::is_slider(focus))
                    .unwrap_or(OPTIONS)
            } else {
                focus
            };
            self.render(win, next, self.panel.keyboard())?;
        }
        Ok(())
    }
    /// They come only once.
    fn keep_icons(&mut self, icons: Vec<(PathBuf, Option<Icon>)>) -> bool {
        let mut changed = false;
        for (image, icon) in icons {
            if let Some(art) = icon.and_then(|i| crate::surface::Surface::from_icon(&i)) {
                self.icons
                    .insert(image, super::flyout::Art(std::rc::Rc::new(art)));
                changed = true;
            }
        }
        changed
    }
    /// While a slider is held only the levels of an answer are taken, so that
    /// the next one can go. The rows change after the button is let go.
    fn follow(&mut self, win: &Window, reading: Reading) -> Result<()> {
        let sent = std::mem::take(&mut self.sending);
        let data = reading.data.unwrap_or_default();
        self.keep_icons(reading.icons);
        self.rebase(&sent, &data);
        if let Some((_, g)) = &self.gesture {
            let target = &g.original.target;
            let level = |d: &Snapshot| d.find(target).map(|c| c.level.percent);
            let ours = sent.iter().any(|r| r.control.target == *target);
            // It is gone, or something else has changed it.
            if level(&data).is_none() || !ours && level(&data) != level(&self.data) {
                self.queue.retain(|r| r.control.target != *target);
                self.gesture = None;
            }
        }
        if !reading.failed.is_empty() {
            self.failed = reading.failed;
            self.queue.clear();
            self.gesture = None;
        }
        let masters = [&mut self.data.output.master, &mut self.data.input.master];
        let sessions = self.data.sessions.iter_mut().flatten();
        for c in masters.into_iter().flatten().chain(sessions) {
            if let Some(now) = data.find(&c.target) {
                c.level = now.level;
            }
        }
        if !self.queue.is_empty() {
            self.refresh(win);
        }
        self.render(win, self.panel.focused(), self.panel.keyboard())
    }
    fn locate(&self, target: &AudioTarget, slider: bool) -> Option<u16> {
        if matches!(target, AudioTarget::Session { .. }) {
            let i = self
                .data
                .sessions
                .as_ref()?
                .iter()
                .position(|c| c.target == *target)?;
            Some(ROW + 2 * i as u16 + u16::from(slider))
        } else if matches!(target, AudioTarget::Input(_)) && self.page != Page::Input {
            self.current(MIC)
                .filter(|c| c.target == *target)
                .map(|_| MIC)
        } else {
            self.current(VOLUME)
                .filter(|c| c.target == *target)
                .map(|_| if slider { VOLUME } else { MUTE })
        }
    }

    pub fn poll(&mut self, win: &Window, timer: bool) -> Result<()> {
        if let Some(id) = self.pressed {
            if !timer || self.panel.captured(id) {
                if Self::is_slider(id) {
                    let answer = self.worker.as_mut().map(Worker::take);
                    if let Some(Ok(reading)) = answer {
                        self.follow(win, reading)?;
                    }
                    if timer {
                        self.refresh(win);
                    }
                }
                return Ok(());
            }
            self.pressed = None;
            self.gesture = None;
            self.place = None;
            self.render(win, id, false)?;
        }
        if self.page == Page::Reset {
            return Ok(());
        }
        if timer && let Some(next) = self.next.take_if(|next| next.3.elapsed() > PATIENCE) {
            return self.turn(win, next.0, next.1, next.2);
        }
        if let Some(worker) = &mut self.worker {
            match worker.take() {
                Ok(reading) => self.accept(win, reading)?,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.accept(
                        win,
                        Reading {
                            page: self.page,
                            data: None,
                            icons: Vec::new(),
                            playing: None,
                            failed: Vec::new(),
                        },
                    )?;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if timer {
            self.refresh(win)
        }
        Ok(())
    }

    /// Opens a page once it can be drawn whole.
    fn navigate(&mut self, win: &Window, page: Page, focus: u16, keyboard: bool) -> Result<()> {
        let ready = match page {
            Page::Input => false,
            Page::Mixer => self.data.sessions.is_some(),
            Page::Output | Page::Reset => true,
        };
        if ready || self.worker.is_none() {
            return self.turn(win, page, focus, keyboard);
        }
        self.next = Some((page, focus, keyboard, Instant::now()));
        self.refresh(win);
        Ok(())
    }
    fn turn(&mut self, win: &Window, page: Page, focus: u16, keyboard: bool) -> Result<()> {
        self.next = None;
        self.gesture = None;
        self.wheel = None;
        self.reset.clear();
        if self.page == Page::Input {
            self.data.peak = None;
        }
        self.heard.take_if(|heard| *heard != page);
        self.page = page;
        self.panel.turns = true;
        self.render(win, focus, keyboard)?;
        self.refresh(win);
        Ok(())
    }
    fn back(&mut self, win: &Window, keyboard: bool) -> Result<Action> {
        let focus = match self.page {
            Page::Output if self.nested => return Ok(Action::Back(keyboard)),
            Page::Output => return Ok(Action::Close),
            Page::Input => MICROPHONE,
            Page::Mixer => MIXER,
            Page::Reset => RESET,
        };
        let page = if self.page == Page::Reset {
            Page::Mixer
        } else {
            Page::Output
        };
        self.navigate(win, page, focus, keyboard)?;
        Ok(Action::Stay)
    }

    pub fn click(&mut self, win: &Window, id: u16, keyboard: bool) -> Result<Action> {
        if !self.order.contains(&id) {
            return Ok(Action::Stay);
        }
        match id {
            OPTIONS => return Ok(Action::Open(Command::Sound)),
            PRIVACY => return Ok(Action::Open(Command::MicrophonePrivacy)),
            BACK | CANCEL => return self.back(win, keyboard),
            MICROPHONE => self.navigate(win, Page::Input, BACK, keyboard)?,
            MIXER => self.navigate(win, Page::Mixer, BACK, keyboard)?,
            RESET if self.sending.is_empty() && self.queue.is_empty() => {
                self.reset = self
                    .data
                    .sessions
                    .iter()
                    .flatten()
                    .filter_map(|c| Request::new(c, Change::Volume(100)))
                    .collect();
                if !self.reset.is_empty() {
                    self.page = Page::Reset;
                    self.panel.turns = true;
                    self.render(win, CANCEL, keyboard)?;
                }
            }
            CONFIRM if self.page == Page::Reset => {
                self.queue = std::mem::take(&mut self.reset);
                self.navigate(win, Page::Mixer, BACK, keyboard)?;
            }
            TAP..DEVICE => {
                if let Some(playing) = &self.playing
                    && let Some(&command) = playing.commands.iter().find(|c| tap_id(**c) == id)
                {
                    self.taps.push((playing.clone(), command));
                    self.failed.clear();
                    self.refresh(win);
                    self.render(win, id, keyboard)?;
                }
            }
            DEVICE..ROW if self.page == Page::Mixer => {
                let selected = self
                    .data
                    .output
                    .devices
                    .iter()
                    .position(|d| Some(&d.id) == self.data.output.active.as_ref());
                self.navigate(
                    win,
                    Page::Output,
                    selected.map_or(OPTIONS, |n| DEVICE + n as u16),
                    keyboard,
                )?;
            }
            DEVICE..ROW => {
                let (flow, route) = match self.page {
                    Page::Input => (Flow::Input, &self.data.input),
                    _ => (Flow::Output, &self.data.output),
                };
                let device = route.devices.get(usize::from(id - DEVICE)).cloned();
                if let Some(device) = device.filter(|d| route.active.as_ref() != Some(&d.id)) {
                    self.failed.clear();
                    self.choice = Some((flow, device));
                    self.refresh(win);
                    self.render(win, id, keyboard)?;
                }
            }
            _ if !Self::is_slider(id)
                && let Some(c) = self.current(id) =>
            {
                let change = Change::Mute(!self.display(c).muted);
                self.enqueue(id, change);
                self.refresh(win);
                self.render(win, id, keyboard)?;
            }
            _ => {}
        }
        Ok(Action::Stay)
    }
    fn adjust(&mut self, win: &Window, id: u16, amount: i16, keyboard: bool) -> Result<()> {
        if let Some(c) = self.current(id) {
            let value = self.display(c).adjust(amount);
            self.enqueue(id, Change::Volume(value));
            self.refresh(win);
            self.render(win, id, keyboard)?;
        }
        Ok(())
    }
    pub fn key(&mut self, win: &Window, key: VIRTUAL_KEY, shift: bool) -> Result<Action> {
        let id = self.panel.focused();
        if self.place.is_some() {
            if key == VK_ESCAPE {
                self.place = None;
                self.render(win, id, true)?;
            }
            return Ok(Action::Stay);
        }
        if self.gesture.is_some() {
            if key == VK_ESCAPE
                && let Some((held, g)) = self.gesture.take()
            {
                // The sound has already followed the pointer.
                self.enqueue(held, Change::Volume(g.original.level.percent));
                self.refresh(win);
                self.render(win, id, true)?;
            }
            return Ok(Action::Stay);
        }
        match key {
            VK_ESCAPE => return self.back(win, true),
            VK_TAB => self.panel.tab(win, &self.order, shift),
            VK_RETURN | VK_SPACE => return self.click(win, id, true),
            _ if id == PLACE => {
                let time = self.playing.as_ref().and_then(|now| now.time);
                let Some(time) = time else {
                    return Ok(Action::Stay);
                };
                let at = i64::from(time.at);
                let to = match key {
                    VK_LEFT | VK_DOWN => at - STEP,
                    VK_RIGHT | VK_UP => at + STEP,
                    VK_PRIOR => at + LEAP,
                    VK_NEXT => at - LEAP,
                    VK_HOME => 0,
                    VK_END => time.whole.into(),
                    _ => return Ok(Action::Stay),
                };
                self.seek(win, to, true)?;
            }
            _ if Self::is_slider(id) => {
                let amount = match key {
                    VK_LEFT | VK_DOWN => -1,
                    VK_RIGHT | VK_UP => 1,
                    VK_PRIOR => 5,
                    VK_NEXT => -5,
                    VK_HOME => -100,
                    VK_END => 100,
                    _ => return Ok(Action::Stay),
                };
                self.adjust(win, id, amount, true)?;
            }
            _ => {}
        }
        Ok(Action::Stay)
    }
    fn wheel_step(&mut self, id: u16, delta: i16) -> i16 {
        let prior = self.wheel.take();
        let Some(control) = self.current(id) else {
            return 0;
        };
        let prior = prior
            .filter(|(target, _)| *target == control.target)
            .map_or(0, |(_, remainder)| remainder);
        let sum = prior + i32::from(delta);
        self.wheel = Some((control.target.clone(), sum % 120));
        (sum / 120 * 2) as i16
    }

    pub fn scroll(&mut self, win: &Window, delta: i16) -> Result<()> {
        if self.pressed.is_some() {
            return Ok(());
        }
        if let Some(id) = self.panel.hit().filter(|id| Self::is_slider(*id)) {
            let amount = self.wheel_step(id, delta);
            if amount != 0 {
                self.adjust(win, id, amount, false)?
            }
        } else {
            self.wheel = None;
            self.panel.scroll(win, delta)
        }
        Ok(())
    }
    /// Of the levels that wait for the device only the newest goes.
    fn slide(&mut self, win: &Window) -> Result<()> {
        if let Some((id, g)) = &self.gesture {
            let (id, level) = (*id, g.preview);
            self.enqueue(id, Change::Volume(level));
            self.refresh(win);
            self.render(win, id, false)?;
        }
        Ok(())
    }
    pub fn pointer(&mut self, win: &Window, id: u16, msg: u32) -> Result<()> {
        self.panel.pointer(id, msg);
        if id == PLACE && self.panel.contains(id) {
            return self.hold_place(win, msg);
        }
        if msg == WM_LBUTTONDOWN && self.panel.contains(id) {
            self.pressed = Some(id);
            if Self::is_slider(id)
                && let Some(c) = self.current(id)
                && let Some((x, w)) = self.panel.position(id)
            {
                let mut current = c.clone();
                current.level = self.display(c);
                self.gesture = Some((id, Gesture::begin(&current, x, w, win.px(7))));
                self.slide(win)?;
            }
        } else if matches!(msg, WM_MOUSEMOVE | WM_LBUTTONUP) {
            if let Some((key, g)) = &mut self.gesture {
                if id != *key || !self.panel.captured(id) {
                    self.gesture = None;
                    self.render(win, id, false)?;
                } else if let Some((x, _)) = self.panel.position(id) {
                    let old = g.preview;
                    g.update(x);
                    if old != g.preview {
                        self.slide(win)?
                    }
                }
            }
            if msg == WM_LBUTTONUP {
                self.pressed = None;
                if let Some((key, _)) = self.gesture.take() {
                    self.refresh(win);
                    self.render(win, key, false)?;
                }
            }
        }
        Ok(())
    }

    /// The sound goes to the new place only when the button is let go: on the
    /// way there it would stammer.
    fn hold_place(&mut self, win: &Window, msg: u32) -> Result<()> {
        match msg {
            WM_LBUTTONDOWN => {
                self.pressed = Some(PLACE);
                self.place = self.pointed(win);
            }
            WM_MOUSEMOVE if self.place.is_some() && self.panel.captured(PLACE) => {
                let place = self.pointed(win);
                if std::mem::replace(&mut self.place, place) == place {
                    return Ok(());
                }
            }
            WM_MOUSEMOVE if self.place.is_some() => self.place = None,
            WM_LBUTTONUP => {
                self.pressed = None;
                return match self.place.take() {
                    Some(at) => self.seek(win, at.into(), false),
                    None => Ok(()),
                };
            }
            _ => return Ok(()),
        }
        self.render(win, PLACE, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::{
        start::settings::Language,
        taskbar::audio::{Device, Route},
    };
    fn snapshot() -> Snapshot {
        fn route(id: &str, input: bool) -> Route {
            let active = Device {
                id: id.into(),
                name: id.into(),
                ..Default::default()
            };
            let control = Control {
                target: if input {
                    AudioTarget::Input(id.into())
                } else {
                    AudioTarget::Output(id.into())
                },
                name: id.into(),
                image: None,
                level: Level {
                    percent: if input { 78 } else { 64 },
                    muted: input,
                },
                silent: false,
            };
            Route {
                active: Some(id.into()),
                devices: vec![active],
                master: Some(control),
            }
        }
        let mut output = route("headphones", false);
        output.devices.push(Device {
            id: "speakers".into(),
            name: "Speakers".into(),
            ..Default::default()
        });
        let sessions = [36, 68, 90, 0, 44, 100]
            .into_iter()
            .enumerate()
            .map(|(i, percent)| Control {
                target: AudioTarget::Session {
                    endpoint: "headphones".into(),
                    instance: i.to_string(),
                },
                name: format!("App {i}"),
                image: None,
                level: Level {
                    percent,
                    muted: i == 3,
                },
                silent: i == 4,
            })
            .collect();
        Snapshot {
            output,
            input: route("microphone", true),
            sessions: Some(sessions),
            peak: Some(62),
        }
    }

    fn test_panel() -> Result<(Bar, Window)> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        bar.layout(&win);
        bar.click(&win, AUDIO)?;
        let Some(Overlay::Sound(view)) = &mut bar.overlay else {
            panic!()
        };
        assert!(view.worker.is_none());
        assert!(!unsafe { IsWindowVisible(view.panel.hwnd) }.as_bool());
        view.accept(
            &win,
            Reading {
                page: Page::Output,
                icons: Vec::new(),
                playing: None,
                data: Some(snapshot()),
                failed: Vec::new(),
            },
        )?;
        Ok((bar, win))
    }
    fn view(bar: &mut Bar) -> &mut View {
        let Some(Overlay::Sound(v)) = &mut bar.overlay else {
            panic!()
        };
        v
    }

    /// What a screen reader says of a button.
    fn said(v: &View, id: u16) -> String {
        let mut text = [0; 256];
        let len = unsafe { GetWindowTextW(v.panel.child(id).unwrap(), &mut text) };
        String::from_utf16_lossy(&text[..len as usize])
    }
    fn place(v: &View, id: u16) -> RECT {
        let mut r = RECT::default();
        unsafe { GetWindowRect(v.panel.child(id).unwrap(), &mut r) }.unwrap();
        r
    }
    fn height(v: &View) -> i32 {
        let mut r = RECT::default();
        unsafe { GetWindowRect(v.panel.hwnd, &mut r) }.unwrap();
        r.bottom - r.top
    }

    #[test]
    fn every_page_has_the_same_gear_for_the_settings_of_windows() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        for page in [Page::Output, Page::Input, Page::Mixer] {
            let v = view(&mut bar);
            v.page = page;
            let items = v.items(&win).1;
            let gear = items.iter().find(|item| item.id == OPTIONS).unwrap();
            assert_eq!(gear.label, "\u{e713}");
        }
        Ok(())
    }

    #[test]
    fn every_level_has_the_space_of_its_language_and_fits() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        bar.click(&win, MIXER)?;
        let v = view(&mut bar);
        for (language, full) in [
            (Language::English, "100%"),
            (Language::Ukrainian, "100\u{a0}%"),
        ] {
            win.test_language(language);
            v.render(&win, BACK, false)?;
            assert!(said(v, ROW + 11).contains(full));
            let items = v.items(&win).1;
            assert!(items.iter().any(|item| item.label == full));
            // The place at the end of a row of the mixer.
            assert!(crate::workspace::controls::button_width(full).unwrap() <= 47);
        }
        Ok(())
    }

    #[test]
    fn a_paused_program_keeps_its_row_and_says_so() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        bar.click(&win, MIXER)?;
        let v = view(&mut bar);
        let words = win.tr("Not playing now", "Зараз не звучить");
        assert!(said(v, ROW + 9).starts_with(&format!("App 4 · {words} · 44")));
        assert!(!said(v, ROW + 1).contains(words));
        let before = (v.order.clone(), height(v));
        let mut data = snapshot();
        data.sessions.as_mut().unwrap()[0].silent = true;
        v.accept(
            &win,
            Reading {
                page: Page::Mixer,
                icons: Vec::new(),
                playing: None,
                data: Some(data),
                failed: vec![],
            },
        )?;
        assert!(said(v, ROW + 1).contains(words));
        assert_eq!((v.order.clone(), height(v)), before);
        Ok(())
    }

    #[test]
    fn sound_pages_share_real_route_state_and_escape_returns_one_level() -> Result<()> {
        let (mut bar, win) = test_panel()?;

        bar.click(&win, MIXER)?;
        let mixer = view(&mut bar);
        assert!(mixer.page == Page::Mixer);
        assert!(mixer.panel.contains(ROW + 11));
        assert!(bar.key(&win, VK_ESCAPE, BACK));
        assert!(view(&mut bar).page == Page::Output);
        bar.click(&win, MICROPHONE)?;
        let mic = view(&mut bar);
        assert!(mic.page == Page::Input);
        assert_eq!(mic.data.peak, Some(62));
        assert_eq!(mic.current(VOLUME).unwrap().level.percent, 78);
        mic.render(&win, VOLUME, true)?;
        mic.key(&win, VK_TAB, true)?;
        assert_ne!(mic.panel.focused(), VOLUME);
        mic.key(&win, VK_TAB, false)?;
        assert_eq!(mic.panel.focused(), VOLUME);
        mic.key(&win, VK_RIGHT, false)?;
        mic.key(&win, VK_PRIOR, false)?;
        assert_eq!(mic.queue.len(), 1);
        assert_eq!(mic.queue[0].change, Change::Volume(84));
        assert!(mic.queue[0].control.level.muted);
        assert!(matches!(mic.queue[0].control.target, AudioTarget::Input(_)));
        mic.key(&win, VK_HOME, false)?;
        assert_eq!(mic.queue[0].change, Change::Volume(0));
        mic.key(&win, VK_END, false)?;
        assert_eq!(mic.queue[0].change, Change::Volume(100));
        assert_eq!(mic.data.output.master.as_ref().unwrap().level.percent, 64);
        bar.event(&win, Event::Travel(false, None))?;
        assert!(view(&mut bar).page == Page::Input);
        // The side button of the mouse goes back too, but closes nothing.
        for _ in 0..2 {
            bar.event(&win, Event::Travel(true, None))?;
            assert!(view(&mut bar).page == Page::Output);
        }
        bar.click(&win, CLOCK)?;
        assert!(matches!(bar.overlay, Some(Overlay::Calendar(_))));
        bar.click(&win, AUDIO)?;
        bar.click(&win, AUDIO)?;
        assert!(bar.overlay.is_none());
        Ok(())
    }

    #[test]
    fn reset_requires_confirmation_ignores_new_sessions_and_does_not_unmute() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        bar.click(&win, MIXER)?;
        bar.click(&win, RESET)?;
        let v = view(&mut bar);
        assert!(v.page == Page::Reset);
        assert_eq!(v.panel.focused(), CANCEL);
        // The buttons are as wide as their words and end where the levels do.
        let [cancel, confirm] = [CANCEL, CONFIRM].map(|id| place(v, id));
        let near = |size: i32, design| (size - win.px(design)).abs() <= 1;
        assert!(near(cancel.right - cancel.left, 96));
        assert!(confirm.right - confirm.left < win.px(158));
        assert!(near(confirm.left - cancel.right, 8));
        assert!(v.queue.is_empty());
        v.key(&win, VK_RETURN, false)?;
        assert!(v.page == Page::Mixer && v.queue.is_empty());
        v.click(&win, RESET, false)?;
        v.click(&win, CONFIRM, false)?;
        assert_eq!(v.queue.len(), 5);
        assert!(
            v.queue
                .iter()
                .all(|r| matches!(r.control.target, AudioTarget::Session { .. })
                    && r.change == Change::Volume(100))
        );
        assert!(v.queue[3].control.level.muted);
        assert!(v.display(v.current(ROW + 7).unwrap()).muted);
        assert_eq!(v.display(v.current(VOLUME).unwrap()).percent, 64);
        Ok(())
    }

    #[test]
    fn closing_sound_keeps_the_last_level_that_was_shown() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        let (worker, requests, _reply) = Worker::channels();
        let v = view(&mut bar);
        v.worker = Some(worker);
        v.refresh(&win);
        v.adjust(&win, VOLUME, 3, true)?;
        v.adjust(&win, VOLUME, 1, true)?;
        assert_eq!(v.queue[0].change, Change::Volume(68));
        hold(v, &win, VOLUME, 7 + 30)?;
        assert_eq!(v.display(v.current(VOLUME).unwrap()).percent, 30);
        bar.hide_panel(&win);
        assert!(
            matches!(requests.try_recv(), Ok(Job::Refresh { writes, .. }) if writes.is_empty())
        );
        let Ok(Job::Finish(writes, None, _)) = requests.try_recv() else {
            panic!("the level should be flushed");
        };
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].change, Change::Volume(30));
        assert_eq!(writes[0].control.level.percent, 64);
        assert!(requests.try_recv().is_err());
        Ok(())
    }

    /// A press on a slider whose line is 100 pixels long and begins at 7.
    fn hold(v: &mut View, win: &Window, id: u16, x: i32) -> Result<()> {
        let mut control = v.current(id).unwrap().clone();
        control.level = v.display(&control);
        v.pressed = Some(id);
        v.gesture = Some((id, Gesture::begin(&control, x, 114, 7)));
        v.slide(win)
    }
    fn drag(v: &mut View, win: &Window, x: i32) -> Result<()> {
        v.gesture.as_mut().unwrap().1.update(x);
        v.slide(win)
    }
    /// The levels of the next job: before and after.
    fn sent(jobs: &std::sync::mpsc::Receiver<Job>) -> Vec<(u8, u8)> {
        let Ok(Job::Refresh { writes, .. }) = jobs.try_recv() else {
            panic!("nothing was asked");
        };
        let level = |r: &Request| match r.change {
            Change::Volume(to) => (r.control.level.percent, to),
            Change::Mute(_) => panic!("only levels change here"),
        };
        writes.iter().map(level).collect()
    }
    fn mixer_answer(data: Snapshot, failed: &[&str]) -> Reading {
        Reading {
            page: Page::Mixer,
            icons: Vec::new(),
            playing: None,
            data: Some(data),
            failed: failed.iter().map(|&name| name.to_owned()).collect(),
        }
    }

    #[test]
    fn the_sound_follows_a_held_slider_and_the_rows_wait() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        bar.click(&win, MIXER)?;
        let (worker, jobs, reply) = Worker::channels();
        let v = view(&mut bar);
        v.worker = Some(worker);
        hold(v, &win, ROW + 1, 7 + 50)?;
        assert_eq!(sent(&jobs), [(36, 50)]);
        // The worker is busy, so only the newest level waits.
        drag(v, &win, 7 + 55)?;
        drag(v, &win, 7 + 60)?;
        assert!(jobs.try_recv().is_err());
        // The device rounds, and another program has begun to play.
        let mut data = snapshot();
        let rows = data.sessions.as_mut().unwrap();
        rows[0].level.percent = 51;
        rows.rotate_right(1);
        let order = v.order.clone();
        reply.send(mixer_answer(data.clone(), &[])).unwrap();
        v.poll(&win, false)?;
        assert_eq!(sent(&jobs), [(51, 60)]);
        assert_eq!(v.data.sessions.as_ref().unwrap()[0].name, "App 0");
        assert_eq!(v.order, order);
        assert_eq!(v.display(v.current(ROW + 1).unwrap()).percent, 60);

        // Escape brings the first level back while the button is still down.
        v.key(&win, VK_ESCAPE, false)?;
        assert_eq!(v.display(v.current(ROW + 1).unwrap()).percent, 36);
        data.sessions.as_mut().unwrap()[1].level.percent = 60;
        reply.send(mixer_answer(data.clone(), &[])).unwrap();
        v.poll(&win, false)?;
        assert_eq!(sent(&jobs), [(60, 36)]);

        // The rows come with the first answer after the button is let go.
        v.pointer(&win, ROW + 1, WM_LBUTTONUP)?;
        data.sessions.as_mut().unwrap()[1].level.percent = 36;
        reply.send(mixer_answer(data, &[])).unwrap();
        v.poll(&win, false)?;
        assert_eq!(v.data.sessions.as_ref().unwrap()[1].name, "App 0");
        Ok(())
    }

    #[test]
    fn the_reset_stays_in_place_while_a_level_is_on_its_way() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        bar.click(&win, MIXER)?;
        let (worker, _jobs, _reply) = Worker::channels();
        let v = view(&mut bar);
        v.worker = Some(worker);
        let order = v.order.clone();
        assert!(order.contains(&RESET));
        hold(v, &win, ROW + 1, 7 + 50)?;
        assert!(!v.sending.is_empty());
        assert_eq!(v.order, order);
        drag(v, &win, 7 + 60)?;
        assert!(!v.queue.is_empty());
        assert_eq!(v.order, order);
        Ok(())
    }

    #[test]
    fn a_held_slider_lets_go_of_what_is_gone_or_changed_by_others() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        bar.click(&win, MIXER)?;
        let (worker, jobs, reply) = Worker::channels();
        let v = view(&mut bar);
        v.worker = Some(worker);
        // The worker is busy with a plain reading when the press comes.
        let mut held = |change: &dyn Fn(&mut Snapshot), failed: &[&str]| -> Result<u8> {
            v.refresh(&win);
            assert_eq!(sent(&jobs), []);
            hold(v, &win, ROW + 1, 7 + 50)?;
            let mut data = snapshot();
            change(&mut data);
            reply.send(mixer_answer(data, failed)).unwrap();
            v.poll(&win, false)?;
            assert!(v.gesture.is_none() && v.queue.is_empty());
            assert!(jobs.try_recv().is_err());
            assert_eq!(v.failed, failed);
            let shown = v.display(v.current(ROW + 1).unwrap()).percent;
            v.pressed = None;
            v.accept(&win, mixer_answer(snapshot(), &[]))?;
            Ok(shown)
        };
        let gone = |data: &mut Snapshot| drop(data.sessions.as_mut().unwrap().remove(0));
        assert_eq!(held(&gone, &[])?, 36);
        let louder = |data: &mut Snapshot| data.sessions.as_mut().unwrap()[0].level.percent = 80;
        assert_eq!(held(&louder, &[])?, 80);
        assert_eq!(held(&|_| {}, &["App 0"])?, 36);
        Ok(())
    }

    #[test]
    fn a_press_on_the_line_of_a_slider_is_heard_at_once() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        let (worker, jobs, _reply) = Worker::channels();
        let v = view(&mut bar);
        v.worker = Some(worker);
        v.pointer(&win, VOLUME, WM_LBUTTONDOWN)?;
        let to = v.gesture.as_ref().unwrap().1.preview;
        assert_ne!(to, 64);
        assert_eq!(sent(&jobs), [(64, to)]);
        Ok(())
    }

    #[test]
    fn the_microphone_is_muted_without_opening_its_page() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        let (worker, jobs, reply) = Worker::channels();
        let v = view(&mut bar);
        v.worker = Some(worker);
        let off = win.tr("Muted", "Вимкнено");
        assert!(said(v, MICROPHONE).ends_with("microphone") && said(v, MIC).ends_with(off));
        v.render(&win, MIC, true)?;
        v.key(&win, VK_RETURN, false)?;
        assert!(v.page == Page::Output);
        assert!(!said(v, MIC).contains(off));
        assert!(!v.display(v.current(MUTE).unwrap()).muted);
        let Ok(Job::Refresh { writes, .. }) = jobs.try_recv() else {
            panic!("nothing was asked");
        };
        assert!(matches!(&writes[0].control.target, AudioTarget::Input(id) if id == "microphone"));
        assert_eq!(writes[0].change, Change::Mute(false));
        // The focus stays, and without a microphone there is nothing to mute.
        let mut data = snapshot();
        data.input.master.as_mut().unwrap().level.muted = false;
        let answer = |data| Reading {
            page: Page::Output,
            icons: Vec::new(),
            playing: None,
            data: Some(data),
            failed: vec![],
        };
        reply.send(answer(data.clone())).unwrap();
        v.poll(&win, false)?;
        assert_eq!(v.panel.focused(), MIC);
        data.input = Route::default();
        v.accept(&win, answer(data))?;
        assert!(v.panel.contains(MICROPHONE) && !v.panel.contains(MIC));
        Ok(())
    }

    fn song(commands: &[media::Command]) -> Playing {
        Playing {
            app: "player".into(),
            title: "Song".into(),
            artist: "Singer".into(),
            program: "Player".into(),
            commands: commands.to_vec(),
            ..Default::default()
        }
    }
    fn heard(playing: Option<Playing>) -> Reading {
        Reading {
            page: Page::Output,
            icons: Vec::new(),
            playing: Some(playing),
            data: Some(snapshot()),
            failed: Vec::new(),
        }
    }

    #[test]
    fn the_panel_comes_at_once_with_what_plays_unless_that_is_late() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        let v = view(&mut bar);
        for answer in [true, false] {
            let (worker, jobs, reply) = Worker::channels();
            v.worker = Some(worker);
            v.playing = None;
            v.order.clear();
            v.refresh(&win);
            assert!(jobs.try_recv().is_ok());
            if answer {
                let now = heard(Some(song(&[media::Command::Pause])));
                reply.send(now).unwrap();
            }
            v.first(&win, Duration::from_millis(5))?;
            assert_eq!(v.order.contains(&(TAP + 1)), answer);
            assert_eq!(v.order[0], OPTIONS);
            assert_eq!(v.worker.as_ref().unwrap().busy, !answer);
        }
        Ok(())
    }

    #[test]
    fn what_plays_has_a_row_only_while_it_plays() -> Result<()> {
        use media::Command::*;
        let (mut bar, win) = test_panel()?;
        let v = view(&mut bar);
        // What the page needs. The panel itself gets no lower while it is open.
        let needs = |v: &View| v.items(&win).0.1;
        let quiet = (v.order.clone(), needs(v), v.items(&win).1.len());
        let near = |size: i32, design| (size - win.px(design)).abs() <= 1;
        v.accept(&win, heard(Some(song(&[Previous, Pause, Next]))))?;
        assert_eq!(needs(v) - quiet.1, 56);
        let buttons = [TAP, TAP + 1, TAP + 2];
        let after = v.order.iter().skip_while(|&&id| id != VOLUME).skip(1);
        assert!(after.clone().take(3).eq(&buttons));
        assert_eq!(after.clone().nth(3), Some(&DEVICE));
        for id in buttons {
            let r = place(v, id);
            assert!(near(r.right - r.left, 32) && near(r.bottom - r.top, 32));
            assert!(r.top >= place(v, VOLUME).bottom && r.bottom <= place(v, DEVICE).top);
        }
        let pause = win.tr("Pause", "Пауза");
        assert_eq!(
            said(v, TAP + 1),
            format!("{pause} · Song · Singer · Player")
        );
        assert_eq!(said(v, TAP + 2), win.tr("Next", "Наступний"));
        let count = |v: &View, text: &str| {
            let items = v.items(&win).1;
            items.iter().filter(|item| item.label == text).count()
        };
        let has = |v: &View, text: &str| count(v, text) > 0;
        let blank = count(v, "");
        assert!(has(v, "Song") && has(v, "Singer · Player"));

        // The panel keeps its size while the row stays.
        let tall = height(v);
        v.accept(&win, heard(Some(song(&[Play]))))?;
        assert_eq!(height(v), tall);
        assert!(said(v, TAP + 1).starts_with(win.tr("Play", "Відтворити")));
        assert!(!v.panel.contains(TAP) && !v.panel.contains(TAP + 2));
        // A name that the program does not tell leaves no empty line.
        let mut nameless = song(&[Next]);
        nameless.title.clear();
        nameless.artist.clear();
        v.accept(&win, heard(Some(nameless)))?;
        assert_eq!(height(v), tall);
        assert!(has(v, "Player") && count(v, "") == blank);
        assert!(said(v, TAP + 2).ends_with(" · Player"));

        // Only the first page has it, and a page that did not ask keeps it.
        v.click(&win, MICROPHONE, false)?;
        assert!(!v.panel.contains(TAP + 2));
        v.click(&win, BACK, false)?;
        assert!(v.panel.contains(TAP + 2));
        v.accept(&win, heard(None))?;
        assert_eq!((v.order.clone(), needs(v), v.items(&win).1.len()), quiet);
        assert_eq!(height(v), tall);
        Ok(())
    }

    #[test]
    fn the_line_of_the_time_takes_to_another_place() -> Result<()> {
        use media::Command::*;
        let (mut bar, win) = test_panel()?;
        let v = view(&mut bar);
        let long = |at, moves| {
            let mut now = song(&[Pause]);
            let whole = 3725;
            now.time = Some(media::Time { at, whole, moves });
            now
        };
        v.accept(&win, heard(Some(song(&[Pause]))))?;
        let (low, words) = (height(v), v.items(&win).1.len());
        v.accept(&win, heard(Some(long(65, false))))?;
        assert!((height(v) - low - win.px(28)).abs() <= 1);
        assert!(!v.panel.contains(PLACE) && v.items(&win).1.len() == words + 3);
        v.accept(&win, heard(Some(long(65, true))))?;
        assert!(said(v, PLACE).ends_with(" · 1:05 з 1:02:05") || !win.uk());
        assert!(said(v, PLACE).contains("1:05") && said(v, PLACE).ends_with("1:02:05"));
        let (worker, jobs, reply) = Worker::channels();
        v.worker = Some(worker);
        let sent = || match jobs.try_recv() {
            Ok(Job::Refresh { taps, .. }) => taps.iter().map(|tap| tap.1).collect::<Vec<_>>(),
            _ => panic!("nothing was asked"),
        };
        v.render(&win, PLACE, true)?;
        v.key(&win, VK_RIGHT, false)?;
        assert_eq!(sent(), [To(70)]);
        // While that is on its way only the last of the others waits.
        for key in [VK_HOME, VK_LEFT, VK_PRIOR, VK_UP] {
            v.key(&win, key, false)?;
        }
        assert!(said(v, PLACE).contains(" 0:35 "));
        // The program still tells the old place.
        reply.send(heard(Some(long(66, true)))).unwrap();
        v.poll(&win, false)?;
        assert!(said(v, PLACE).contains(" 0:35 "));
        assert_eq!(sent(), [To(35)]);
        v.sought = Some((Instant::now() - SETTLES, 35));
        reply.send(heard(Some(long(36, true)))).unwrap();
        v.poll(&win, false)?;
        assert!(said(v, PLACE).contains(" 0:36 "));
        // The pointer: only the place where it lets go counts, and Esc none.
        v.pointer(&win, PLACE, WM_LBUTTONDOWN)?;
        assert!(v.place.is_some());
        v.key(&win, VK_ESCAPE, false)?;
        v.pointer(&win, PLACE, WM_LBUTTONUP)?;
        assert!(jobs.try_recv().is_err() && v.pressed.is_none());
        v.pointer(&win, PLACE, WM_LBUTTONDOWN)?;
        v.place = Some(3000);
        v.pointer(&win, PLACE, WM_LBUTTONUP)?;
        assert_eq!(sent(), [To(3000)]);
        let mut next = long(2, true);
        next.title = "Another one".into();
        reply.send(heard(Some(next))).unwrap();
        v.poll(&win, false)?;
        assert!(said(v, PLACE).contains(" 0:02 "));
        Ok(())
    }

    #[test]
    fn the_picture_of_what_plays_stands_before_its_words() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        let v = view(&mut bar);
        let mut now = song(&[media::Command::Pause]);
        v.accept(&win, heard(Some(now.clone())))?;
        let title = |v: &View| {
            let items = v.items(&win).1;
            items.iter().find(|i| i.label == "Song").unwrap().rect
        };
        let ([x, _, w, _], tall) = (title(v), height(v));
        now.cover = Some(Cover(std::sync::Arc::new(
            new_win::native::local::image::Bitmap {
                source: (1, 1),
                width: 1,
                height: 1,
                pixels: vec![9, 9, 9, 255],
            },
        )));
        v.accept(&win, heard(Some(now)))?;
        assert_eq!(title(v)[0] + title(v)[2], x + w);
        assert_eq!((title(v)[0], height(v)), (x + 50, tall));
        assert!(v.items(&win).1.iter().any(|item| item.art.is_some()));
        v.accept(&win, heard(None))?;
        assert!(v.cover.is_none());
        Ok(())
    }

    #[test]
    fn a_button_of_the_music_that_goes_leaves_the_others_and_a_safe_focus() -> Result<()> {
        use media::Command::*;
        let (mut bar, win) = test_panel()?;
        let v = view(&mut bar);
        v.accept(&win, heard(Some(song(&[Previous, Pause, Next]))))?;
        let pause = place(v, TAP + 1);
        v.render(&win, TAP + 2, true)?;
        // The last song of a list, and then the first one.
        v.accept(&win, heard(Some(song(&[Previous, Pause]))))?;
        assert_eq!(place(v, TAP + 1), pause);
        // Another press of Enter must not open the settings of Windows.
        assert_eq!(v.panel.focused(), VOLUME);
        v.accept(&win, heard(Some(song(&[Pause, Next]))))?;
        assert_eq!(place(v, TAP + 1), pause);
        // A button alone stands at the end, under the gear.
        v.accept(&win, heard(Some(song(&[Pause]))))?;
        assert!((place(v, TAP + 1).right - place(v, MIC).right).abs() <= 1);
        v.render(&win, TAP + 1, true)?;
        v.accept(&win, heard(None))?;
        assert_eq!(v.panel.focused(), VOLUME);
        Ok(())
    }

    #[test]
    fn a_button_with_only_a_sign_shows_its_name_until_it_is_pressed() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        let v = view(&mut bar);
        v.accept(&win, heard(Some(song(&[media::Command::Pause]))))?;
        let music = v.panel.rested(TAP + 1).unwrap();
        assert!(music.ends_with("Song · Singer · Player"));
        for id in [MUTE, OPTIONS] {
            assert!(v.panel.rested(id).is_some());
        }
        // The words are on the row itself.
        assert_eq!(v.panel.rested(MIXER), None);
        assert!(v.panel.rested(OPTIONS).is_some());
        v.pointer(&win, OPTIONS, WM_LBUTTONDOWN)?;
        assert!(v.panel.unnamed().is_none());
        Ok(())
    }

    #[test]
    fn every_press_on_what_plays_goes_to_its_program_once() -> Result<()> {
        use media::Command::*;
        let (mut bar, win) = test_panel()?;
        let (worker, jobs, reply) = Worker::channels();
        let v = view(&mut bar);
        v.accept(&win, heard(Some(song(&[Pause, Next]))))?;
        v.worker = Some(worker);
        let sent = || match jobs.try_recv() {
            Ok(Job::Refresh { taps, writes, .. }) if writes.is_empty() => {
                assert!(taps.iter().all(|(playing, _)| playing.app == "player"));
                taps.iter().map(|tap| tap.1).collect::<Vec<_>>()
            }
            _ => panic!("nothing was asked"),
        };
        v.render(&win, TAP + 1, true)?;
        v.key(&win, VK_SPACE, false)?;
        assert_eq!(sent(), [Pause]);
        v.click(&win, TAP + 2, false)?;
        v.click(&win, TAP + 2, false)?;
        // Not a button of this program.
        v.click(&win, TAP, false)?;
        assert!(jobs.try_recv().is_err());
        reply.send(heard(Some(song(&[Play, Next])))).unwrap();
        v.poll(&win, false)?;
        assert_eq!(sent(), [Next, Next]);

        // It is told when the program refuses, and pressed for the last time
        // when the panel closes.
        let mut answer = heard(Some(song(&[Play, Next])));
        answer.failed = vec!["Player".into()];
        reply.send(answer).unwrap();
        v.poll(&win, false)?;
        assert_eq!(v.failed, ["Player"]);
        v.refresh(&win);
        assert_eq!(sent(), []);
        v.click(&win, TAP + 1, false)?;
        assert!(v.failed.is_empty());
        bar.hide_panel(&win);
        assert!(
            matches!(jobs.try_recv(), Ok(Job::Finish(_, None, taps)) if taps.len() == 1 && taps[0].1 == Play)
        );
        Ok(())
    }

    #[test]
    fn a_chosen_device_is_sent_once_and_the_rows_stay() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        let (worker, requests, reply) = Worker::channels();
        let v = view(&mut bar);
        v.worker = Some(worker);
        let sent = || match requests.try_recv() {
            Ok(Job::Refresh { choice, .. }) => choice.map(|(flow, d)| (flow, d.id)),
            _ => panic!("nothing was asked"),
        };
        // The device in use needs no change.
        assert!(matches!(v.click(&win, DEVICE, false)?, Action::Stay));
        assert!(requests.try_recv().is_err());
        v.click(&win, DEVICE + 1, false)?;
        assert_eq!(sent(), Some((Flow::Output, "speakers".into())));
        assert_eq!(v.data.output.active.as_deref(), Some("headphones"));
        let mut data = snapshot();
        data.output.devices.reverse();
        data.output.active = Some("speakers".into());
        data.output.master = None;
        let answer = |data, failed| Reading {
            page: Page::Output,
            icons: Vec::new(),
            playing: None,
            data: Some(data),
            failed,
        };
        reply.send(answer(data, Vec::new())).unwrap();
        v.poll(&win, false)?;
        let ids: Vec<_> = v.data.output.devices.iter().map(|d| &*d.id).collect();
        assert_eq!(ids, ["headphones", "speakers"]);
        assert_eq!(v.data.output.active.as_deref(), Some("speakers"));
        assert!(v.choice.is_none() && v.chosen.is_none());

        // A refusal is told and not repeated.
        v.click(&win, DEVICE, false)?;
        assert_eq!(sent(), Some((Flow::Output, "headphones".into())));
        let data = v.data.clone();
        reply.send(answer(data, vec!["headphones".into()])).unwrap();
        v.poll(&win, true)?;
        assert_eq!(v.failed, ["headphones"]);
        assert_eq!(sent(), None);

        // Closed before the choice could go.
        v.click(&win, DEVICE, false)?;
        assert!(v.choice.is_some());
        bar.hide_panel(&win);
        assert!(
            matches!(requests.try_recv(), Ok(Job::Finish(_, Some((_, d)), _)) if d.id == "headphones")
        );
        Ok(())
    }

    #[test]
    fn a_page_opens_with_its_values_or_after_a_short_wait() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        let (worker, requests, reply) = Worker::channels();
        let v = view(&mut bar);
        v.worker = Some(worker);
        v.data.sessions = None;
        v.click(&win, MIXER, false)?;
        assert!(v.page == Page::Output);
        let asked = requests.try_recv();
        assert!(matches!(asked, Ok(Job::Refresh { page, .. }) if page == Page::Mixer));
        let reading = Reading {
            page: Page::Mixer,
            icons: Vec::new(),
            playing: None,
            data: Some(snapshot()),
            failed: vec![],
        };
        reply.send(reading).unwrap();
        v.poll(&win, false)?;
        assert!(v.page == Page::Mixer && v.panel.contains(ROW + 1));
        // The device does not answer.
        v.click(&win, BACK, false)?;
        v.click(&win, MICROPHONE, false)?;
        assert!(v.page == Page::Output);
        v.next.as_mut().unwrap().3 -= PATIENCE * 2;
        v.poll(&win, true)?;
        assert!(v.page == Page::Input);
        // A slow answer is not a missing one.
        let has = |v: &View, text: &str| v.items(&win).1.iter().any(|item| item.label == text);
        let missing = win.tr(
            "Input meter unavailable · check access",
            "Індикатор недоступний · перевірте дозвіл",
        );
        assert!(!has(v, missing) && has(v, win.tr("Input level", "Рівень входу")));
        let nothing = |page| Reading {
            page,
            icons: Vec::new(),
            playing: None,
            data: Some(Snapshot {
                peak: None,
                sessions: None,
                ..snapshot()
            }),
            failed: vec![],
        };
        v.accept(&win, nothing(Page::Input))?;
        assert!(has(v, missing));
        v.turn(&win, Page::Mixer, BACK, false)?;
        let list = win.tr("No list of apps", "Список програм недоступний");
        assert!(!has(v, list) && has(v, win.tr("Checking…", "Перевірка…")));
        v.accept(&win, nothing(Page::Mixer))?;
        assert!(has(v, list));
        Ok(())
    }

    #[test]
    fn failed_mixer_update_discards_dependent_writes_before_close() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        let (worker, requests, reply) = Worker::channels();
        let v = view(&mut bar);
        v.worker = Some(worker);
        v.adjust(&win, VOLUME, 1, true)?;
        v.adjust(&win, VOLUME, 2, true)?;
        assert!(
            matches!(requests.try_recv(), Ok(Job::Refresh { writes, .. }) if writes.len() == 1)
        );
        reply
            .send(Reading {
                page: Page::Output,
                icons: Vec::new(),
                playing: None,
                data: Some(snapshot()),
                failed: vec!["headphones".into()],
            })
            .unwrap();
        v.poll(&win, false)?;
        assert_eq!(v.display(v.current(VOLUME).unwrap()).percent, 64);
        assert_eq!(v.failed, ["headphones"]);
        bar.hide_panel(&win);
        assert!(requests.try_recv().is_err());
        Ok(())
    }

    #[test]
    fn late_input_meter_is_discarded_and_sound_can_recover() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        bar.click(&win, MICROPHONE)?;
        bar.click(&win, BACK)?;
        let v = view(&mut bar);
        assert_eq!(v.data.peak, None);
        v.accept(
            &win,
            Reading {
                page: Page::Input,
                icons: Vec::new(),
                playing: None,
                data: Some(snapshot()),
                failed: vec![],
            },
        )?;
        assert_eq!(v.data.peak, None);
        v.enqueue(VOLUME, Change::Volume(75));
        v.accept(
            &win,
            Reading {
                page: Page::Output,
                icons: Vec::new(),
                playing: None,
                data: None,
                failed: vec![],
            },
        )?;
        assert!(v.queue.is_empty() && !v.loaded && !v.failed.is_empty());
        v.accept(
            &win,
            Reading {
                page: Page::Output,
                icons: Vec::new(),
                playing: None,
                data: Some(snapshot()),
                failed: vec![],
            },
        )?;
        assert!(v.loaded && v.failed.is_empty());
        Ok(())
    }

    #[test]
    fn wheel_does_not_carry_fractional_input_to_another_session() -> Result<()> {
        let (mut bar, win) = test_panel()?;
        bar.click(&win, MIXER)?;
        let v = view(&mut bar);
        assert_eq!(v.wheel_step(ROW + 1, 60), 0);
        let mut data = snapshot();
        data.sessions.as_mut().unwrap().swap(0, 1);
        v.accept(
            &win,
            Reading {
                page: Page::Mixer,
                icons: Vec::new(),
                playing: None,
                data: Some(data),
                failed: vec![],
            },
        )?;
        assert_eq!(v.wheel_step(ROW + 1, 60), 0);
        assert_eq!(v.wheel_step(ROW + 1, 60), 2);
        assert_eq!(v.wheel_step(ROW + 1, -240), -4);
        assert!(v.queue.is_empty());
        Ok(())
    }

    #[test]
    fn mixer_reordering_keeps_focus_by_instance_and_dropped_sessions_do_not_transfer_it()
    -> Result<()> {
        let (mut bar, win) = test_panel()?;
        bar.click(&win, MIXER)?;
        let v = view(&mut bar);
        v.render(&win, ROW + 1, true)?;
        let mut data = snapshot();
        data.sessions.as_mut().unwrap().swap(0, 3);
        v.accept(
            &win,
            Reading {
                page: Page::Mixer,
                icons: Vec::new(),
                playing: None,
                data: Some(data.clone()),
                failed: vec![],
            },
        )?;
        assert_eq!(v.panel.focused(), ROW + 7);
        let c = v.current(ROW + 7).unwrap().clone();
        v.gesture = Some((ROW + 7, Gesture::begin(&c, 0, 135, 7)));
        v.key(&win, VK_ESCAPE, false)?;
        assert!(v.queue.is_empty() && v.gesture.is_none() && v.page == Page::Mixer);
        data.sessions.as_mut().unwrap().remove(3);
        v.accept(
            &win,
            Reading {
                page: Page::Mixer,
                icons: Vec::new(),
                playing: None,
                data: Some(data),
                failed: vec![],
            },
        )?;
        assert_eq!(v.panel.focused(), OPTIONS);
        v.key(&win, VK_END, false)?;
        assert!(v.queue.is_empty());
        Ok(())
    }
}
