//! The main bar owns the window inventory. Secondary bars share the settings
//! but expose system controls only.
mod above;
mod actions;
mod arrival;
mod below;
mod calendar;
mod cities;
mod copies;
mod desktops;
mod dropper;
mod flyout;
mod hint;
mod incoming;
mod jump;
mod keys;
mod language;
mod loads;
#[cfg(test)]
mod look;
mod loud;
mod marks;
mod minute;
mod monitors;
mod options;
pub(super) mod paint;
mod pins;
mod preview;
mod quick;
mod reminders;
mod settings;
mod shot;
mod sound;
mod status;
mod switcher;
mod timers;
mod transfers;
mod tray;
mod visibility;
use super::{
    Mailbox,
    controls::{Button, Icon},
    launch,
    window::{Event, Modifiers, Screen, Window},
};
use actions::Wish;
use new_win::native::tasks::{self, AppKey, Group, Surface, Target, Task};
use std::{
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::{RDW_ALLCHILDREN, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, Result},
};

use new_win::{
    native::{
        media::{self, Playing},
        shell,
        tasks::buttons::Buttons,
    },
    start::settings::Store,
    taskbar::{
        Middle, Options,
        layout::{Layout, MAX_BUTTONS, MAX_ICONS, Role, Slot, Words},
    },
};
use std::sync::{
    Arc, Weak,
    mpsc::{Receiver, Sender, channel},
};

type Writers = Weak<Sender<()>>;

const START: u16 = 1;
const CLOCK: u16 = 4;
const MORE: u16 = 6;
const FIRST: u16 = 10;
const LAST: u16 = FIRST + MAX_BUTTONS as u16;
const DESKTOPS: u16 = 110;
const TRAY: u16 = 111;
const LANGUAGE: u16 = 112;
const NETWORK: u16 = 113;
const AUDIO: u16 = 114;
const NOTIFICATIONS: u16 = 115;
const EDGE: u16 = 116;
const STATUS: u16 = 117;
const REST: u16 = 118;
const CPU: u16 = 160;
const GPU: u16 = 161;
const TIMER: u16 = 162;
const MICROPHONE: u16 = 163;
const CAMERA: u16 = 164;
const MEMORY: u16 = 165;
const TRAFFIC: u16 = 166;
/// Program icons beside the arrow.
const ICONS: u16 = 120;
const POLL: usize = 1;
const CHANGED: usize = 9;
const BACK: usize = 10;
#[cfg(test)]
const FILES: u16 = FIRST;

pub fn open() -> Result<()> {
    let guard = tasks::Startup::enter(Surface::Bar)?;
    if let Some(hwnd) = tasks::own_window(Surface::Bar) {
        return unsafe { PostMessageW(Some(hwnd), tasks::REVEAL_BAR, WPARAM(0), LPARAM(0)) };
    }
    crate::ink::prepare();
    let win = Window::new(Surface::Bar)?;
    drop(guard);
    // Only confirmed settings writes keep a sender alive. Do not wait for
    // monitor threads, icon requests or window enumeration during shutdown.
    let (owner, completion) = channel();
    let owner = Arc::new(owner);
    let result = run(win, None, Arc::downgrade(&owner));
    drop(owner);
    let _ = completion.recv();
    result
}

fn run(mut win: Window, stop: Option<Receiver<()>>, writers: Writers) -> Result<()> {
    let mut _background = None;
    let mut bar = Bar::build(&mut win, stop, writers)?;
    win.reserve();
    bar.follow_icons(&win);
    if win.primary() {
        if let Ok(folder) = shell::data_dir() {
            let history = super::manager::Background::start(folder.clone());
            bar.loads.feed = history.feed();
            _background = Some(history);
            bar.open_pins(folder);
            bar.load_reminders();
        }
        win.watch_windows();
        bar.mirrors.sync(&bar.writers);
    }
    bar.incoming.listen(&win);
    bar.follow_displays(&win);
    bar.follow_keys(&win);
    bar.follow_folders(&win);
    bar.follow_copies(&win);
    below::listen(&win);
    win.timer(POLL, 400);
    visibility::Visibility::sync_timer(&win);
    bar.tick(&win, true);
    bar.prepare_quick(&win);
    unsafe {
        SetWindowPos(
            win.handle,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        )?;
    }
    let mut _stock = None;
    if win.primary() && !cfg!(test) {
        super::start_ahead();
        if new_win::native::tray::stock::wanted() {
            _stock = super::hide_stock();
        }
    }
    win.pump(&mut bar, START)
}

enum Reply {
    Below(Option<new_win::native::wallpaper::Scene>),
    Inventory(Result<Vec<Task>>),
    Icon(Target, Option<isize>),
    Saved(std::io::Result<()>),
    Command(bool),
    /// Whether the requested change was made, then the state after it.
    Desktops(bool, Result<new_win::native::desktops::Reading>),
    DesktopName(Option<(usize, String)>),
    Wallpaper(
        desktops::Wallpaper,
        Option<new_win::native::local::image::Bitmap>,
    ),
    Quick(quick::Answer),
    Key(new_win::native::keys::Command),
    /// Whether the new place of a program icon is written.
    IconSaved(bool),
    /// The program has started, or why it has not.
    Started(AppKey, Result<()>),
    Pinned(Option<new_win::native::tasks::pins::Pin>),
    PinIcon(AppKey, Option<isize>),
    PinsSaved(Option<pins::Order>),
    Networks(Vec<new_win::native::quick::Network>),
    Volume(Option<new_win::taskbar::audio::Level>),
    /// The program, whether it did what it was asked to, and what it plays.
    Player(AppKey, bool, Option<Playing>),
    /// The programs that listen to a microphone, and that use a camera.
    Listeners(Vec<String>),
    Viewers(Vec<String>),
    /// Folders pinned in Files, for its panel.
    Places(Vec<new_win::start::paths::Item>),
    About(AppKey, shell::About),
    /// Whether the folder was still there to open.
    Place(bool),
    Opener(AppKey, incoming::Opener),
    /// Whether a program was started with the dropped files.
    Opened(bool),
    Loads(loads::Answer),
    Minute(minute::Answer),
    /// The reminders in the file, or what they were before a change that failed.
    Reminders(
        std::result::Result<
            new_win::start::reminders::Reminders,
            Option<new_win::start::reminders::Reminders>,
        >,
    ),
    /// What was pinned in the list of copied things before.
    Kept(crate::clipboard::list::Pins),
    /// What was copied, and the same when it shows the screen.
    Copied(Option<crate::clipboard::list::Content>, Option<shot::Taken>),
    ShotSaved(bool),
    /// A picture that stays above all windows, read in its full size.
    Above(
        crate::clipboard::list::Picture,
        Option<new_win::native::local::image::Bitmap>,
        String,
    ),
    /// A picture that somebody wants to draw on, and the finished one.
    Sheet(Box<marks::Opened>),
    Marked(marks::Way, Option<crate::clipboard::list::Picture>),
    /// A colour of the screen, and whether the clipboard has it.
    Color([u8; 3], bool),
    /// The volume of a program after the wheel over its button.
    Mixed(AppKey, Option<new_win::taskbar::audio::Control>),
    /// Whether something from the list is in the clipboard now.
    Placed(bool),
    /// The same for something that is only copied.
    Written(bool),
    /// The large picture for the page of one copied thing.
    Enlarged(u32, Option<new_win::native::local::image::Bitmap>),
}

enum Overlay {
    Calendar(calendar::View),
    Cities(cities::View),
    Sound(Box<sound::View>),
    Settings(options::View),
    Desktops(Box<desktops::View>),
    Quick(Box<quick::View>),
    Icons(flyout::Panel),
    Language(Box<language::View>),
    Jump(Box<jump::View>),
    Transfers(transfers::View),
    Copies(Box<copies::View>),
    Shot(Box<shot::View>),
    Timers(timers::View),
    Windows(Box<switcher::View>),
}
struct Bar {
    inventory: Buttons,
    buttons: Vec<Group>,
    layout: Layout,
    /// The widths with which it was made.
    words: Words,
    jobs: Mailbox<Reply>,
    loading: bool,
    saving: bool,
    writers: Writers,
    /// Windows changed while an inventory was already on its way.
    stale: bool,
    foreground: usize,
    last: Instant,
    status: status::Status,
    timers: Vec<timers::Timer>,
    reminders: reminders::Known,
    icons: HashMap<Target, Option<Rc<Icon>>>,
    held: Option<(u16, Option<Target>)>,
    /// The button whose panel closes with the present press.
    closing: Option<u16>,
    /// The window in front before a press or Start.
    front: HWND,
    /// The window that had the keyboard before it came to the bar.
    origin: HWND,
    /// Windows that ask for attention and were not in front since.
    calls: Vec<HWND>,
    /// The windows that were in front, the last one first.
    recent: Vec<HWND>,
    turn: Option<switcher::Turn>,
    middle: Option<(u16, Option<Target>)>,
    context_press: Option<(u16, Vec<Target>)>,
    popup: Option<preview::Popup>,
    /// The last program that was asked and plays something.
    player: Option<(AppKey, Playing)>,
    hint: Option<hint::Hint>,
    /// When the pointer left a button that showed its name.
    told: Option<Instant>,
    /// The card over a widget, in the place of its name.
    minute: Option<minute::View>,
    overlay: Option<Overlay>,
    loud: Option<loud::View>,
    /// The page for drawing on a picture, and what was chosen there.
    marks: Option<Box<marks::View>>,
    drawing: marks::Look,
    mixed: loud::Mixed,
    /// The desktops panel waits for its first answer.
    opening: bool,
    pictures: desktops::Pictures,
    /// So many of them are still being read.
    unread: usize,
    /// The last answers for quick settings, so that they open filled in.
    known: quick::Known,
    /// Hears when a program takes a camera. No test asks for it.
    camera: Option<new_win::native::desktops::Watch>,
    loads: loads::Loads,
    keys: Option<new_win::native::keys::Hook>,
    folders: Option<new_win::native::folders::Claim>,
    copies: copies::Copies,
    shot_waits: Option<shot::Waiting>,
    /// Files windows that copy or move something, also closed ones.
    transfers: transfers::Found,
    programs: tray::Icons,
    pins: pins::Programs,
    incoming: incoming::Incoming,
    /// When the name of the desktop was last asked, for which window and after
    /// how many changes.
    named: Option<(Instant, (usize, Option<u64>))>,
    hovered: u16,
    last_launch: Option<(AppKey, Instant)>,
    /// When and where a cross of a preview was pressed.
    last_cross: Option<(Instant, POINT)>,
    mirrors: monitors::Mirrors,
    stop: Option<Receiver<()>>,
    visibility: visibility::Visibility,
    below: below::Below,
    arrival: Option<arrival::Arrival>,
}

/// Give the keyboard to a window that is still there to see.
fn bring(window: HWND) {
    unsafe {
        if IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool() {
            let _ = SetForegroundWindow(window);
        }
    }
}

fn symbol(name: &str) -> String {
    name.chars()
        .find(|v| v.is_alphanumeric())
        .unwrap_or('•')
        .to_uppercase()
        .collect()
}

impl Bar {
    fn build(win: &mut Window, stop: Option<Receiver<()>>, writers: Writers) -> Result<Self> {
        win.button(DESKTOPS, "")?;
        if win.primary() {
            for id in [CPU, GPU, MEMORY, TRAFFIC, START] {
                win.button(id, "")?;
            }
        }
        for id in FIRST..LAST {
            win.button(id, "")?;
        }
        win.button(MORE, "")?;
        for n in 0..MAX_ICONS as u16 {
            win.button(ICONS + n, "")?;
        }
        for id in [
            TRAY,
            TIMER,
            MICROPHONE,
            CAMERA,
            LANGUAGE,
            NETWORK,
            AUDIO,
            CLOCK,
            NOTIFICATIONS,
            EDGE,
            STATUS,
            REST,
        ] {
            win.button(id, "")?;
        }
        let jobs = Mailbox::new(win.handle);
        if !cfg!(test) {
            let send = jobs.sender();
            let follow = move || {
                let volume = |level| {
                    send(Reply::Volume(level));
                    true
                };
                let listening = |programs| send(Reply::Listeners(programs));
                new_win::native::audio::Audio::follow(volume, listening);
            };
            // Without this thread the speaker only shows no level.
            let _ = std::thread::Builder::new()
                .name("new_win.volume".into())
                .spawn(follow);
        }
        Ok(Self {
            inventory: match win.primary() {
                true => Default::default(),
                false => Buttons::second(),
            },
            buttons: Vec::new(),
            layout: Default::default(),
            words: Words::default(),
            jobs,
            loading: false,
            saving: false,
            writers,
            stale: false,
            foreground: 0,
            last: Instant::now(),
            status: Default::default(),
            timers: Vec::new(),
            reminders: Default::default(),
            icons: HashMap::new(),
            held: None,
            closing: None,
            front: HWND::default(),
            origin: HWND::default(),
            calls: Vec::new(),
            recent: Vec::new(),
            turn: None,
            middle: None,
            context_press: None,
            popup: None,
            player: None,
            hint: None,
            told: None,
            minute: None,
            overlay: None,
            loud: None,
            marks: None,
            drawing: marks::Look::default(),
            mixed: Default::default(),
            opening: false,
            pictures: HashMap::new(),
            unread: 0,
            known: Default::default(),
            camera: (!cfg!(test)).then(new_win::native::camera::watch).flatten(),
            loads: Default::default(),
            keys: None,
            folders: None,
            copies: Default::default(),
            shot_waits: None,
            transfers: Default::default(),
            programs: Default::default(),
            pins: Default::default(),
            incoming: Default::default(),
            named: None,
            hovered: 0,
            last_launch: None,
            last_cross: None,
            mirrors: Default::default(),
            stop,
            visibility: Default::default(),
            below: Default::default(),
            arrival: None,
        })
    }

    fn group(&self, id: u16) -> Option<&Group> {
        let index = id.checked_sub(FIRST)? as usize;
        if index >= self.layout.visible {
            return None;
        }
        self.buttons.get(index).filter(|g| !g.windows.is_empty())
    }

    fn target(&self, id: u16) -> Option<Target> {
        self.group(id)?.windows.first().map(|t| t.target)
    }

    fn tick(&mut self, win: &Window, force: bool) {
        if monitors::disconnected(&self.stop) {
            win.close();
            return;
        }
        if self.hidden() {
            if !self.visibility.covered() {
                self.poll_loads(win);
                // It comes back with the buttons that are true by then.
                self.list_windows(win, force);
            }
            if win.primary() {
                self.note_layout(win, new_win::native::input::Focus::current());
            }
            return;
        }
        if self.status.refresh(win) {
            if let Some(Overlay::Calendar(view)) = &mut self.overlay
                && let Some(today) = self.status.today
                && view.midnight(win, today).is_err()
            {
                self.hide_panel(win);
            }
            if let Some(Overlay::Cities(view)) = &mut self.overlay
                && view.follow(win).is_err()
            {
                self.hide_panel(win);
            }
            self.reword(win, &[Role::Language, Role::Clock]);
        }
        self.name_desktop();
        self.name_network();
        self.name_viewers();
        self.poll_loads(win);
        self.poll_transfers(win);
        let late = self.last.elapsed() >= Duration::from_secs(4);
        self.list_windows(win, force || late);
    }

    /// Asks which windows are open. Without `force` only when another one has
    /// come to the front.
    fn list_windows(&mut self, win: &Window, force: bool) {
        if !self.has_programs(win)
            || self.loading
            || self.held.is_some()
            || self.middle.is_some()
            || win.minimized()
        {
            return;
        }
        let active = unsafe { GetForegroundWindow().0 as usize };
        if force || self.foreground != active {
            self.foreground = active;
            self.last = Instant::now();
            self.stale = false;
            self.loading = self.jobs.submit(|| Reply::Inventory(tasks::snapshot()));
        }
    }

    fn ready(&mut self, win: &Window) {
        if self.held.is_some() || self.middle.is_some() {
            return;
        }
        while let Ok(result) = self.jobs.inbox.try_recv() {
            match result {
                Reply::Below(scene) => self.looked(win, scene),
                Reply::Inventory(result) => {
                    self.loading = false;
                    if let Ok(tasks) = &result {
                        self.windows_left(win, tasks);
                    }
                    if let Ok(tasks) = result
                        && self.inventory.update(monitors::here(win, tasks))
                    {
                        self.layout(win);
                        if let Some(p) = &self.popup
                            && self.group(p.from).is_none_or(|g| !p.matches(g))
                        {
                            self.renew(win);
                        }
                        self.icons.retain(|target, _| {
                            self.buttons
                                .iter()
                                .any(|g| g.windows.iter().any(|t| t.target == *target))
                        });
                    }
                    self.settle_start(win);
                    self.save_pins(win);
                    if self.stale {
                        win.timer(CHANGED, 150);
                    }
                }
                Reply::Icon(target, icon) => {
                    let icon = icon.map(|raw| Rc::new(Icon(HICON(raw as *mut _))));
                    if let Some(slot) = self.icons.get_mut(&target)
                        && icon.is_some()
                    {
                        *slot = icon;
                        self.layout(win);
                    }
                }
                Reply::PinIcon(app, icon) => {
                    let icon = icon.map(|raw| Rc::new(Icon(HICON(raw as *mut _))));
                    if let Some(slot) = self.pins.icons.get_mut(&app)
                        && icon.is_some()
                    {
                        *slot = icon;
                        self.layout(win);
                    }
                }
                Reply::Started(app, result) => self.started(win, app, result),
                Reply::Pinned(pin) => self.pinned(win, pin),
                Reply::PinsSaved(saved) => self.pins_saved(win, saved),
                Reply::Saved(result) => {
                    self.saving = false;
                    if let Err(error) = result {
                        win.error(if error.kind() == std::io::ErrorKind::WouldBlock {
                            win.tr(
                                "Preferences changed in another window. Try again.",
                                "Налаштування змінилися в іншому вікні. Повторіть вибір.",
                            )
                        } else {
                            win.tr(
                                "Could not save taskbar preferences.",
                                "Не вдалося зберегти параметри панелі.",
                            )
                        });
                    }
                    super::window::emit(Event::Preferences);
                }
                Reply::Command(false) => self.command_error(win),
                Reply::Places(places) => self.places_ready(win, places),
                Reply::About(app, about) => self.about_ready(win, app, about),
                Reply::Place(true) | Reply::Opened(true) => {}
                Reply::Opener(app, opener) => self.opener_ready(app, opener),
                Reply::Opened(false) => self.not_opened(win),
                Reply::Key(command) => {
                    if self.key_command(win, command).is_err() {
                        self.command_error(win)
                    }
                }
                Reply::Loads(answer) => self.loads_ready(win, answer),
                Reply::Minute(answer) => self.minute_ready(win, answer),
                Reply::Kept(pins) => self.kept(win, pins),
                Reply::Reminders(answer) => self.reminders_ready(win, answer),
                Reply::Enlarged(id, picture) => self.enlarged(win, id, picture),
                Reply::Copied(content, taken) => self.copied(win, content, taken),
                Reply::ShotSaved(done) => self.shot_saved(win, done),
                Reply::Above(picture, image, name) => self.above_ready(win, picture, image, name),
                Reply::Sheet(opened) => self.sheet_ready(win, *opened),
                Reply::Marked(way, picture) => self.marked(win, way, picture),
                Reply::Written(done) => self.written(win, done),
                Reply::Color(colour, done) => self.color_copied(win, colour, done),
                Reply::Mixed(app, now) => self.mixed_ready(win, app, now),
                Reply::Placed(done) => self.placed(win, done),
                Reply::Place(false) => self.place_missing(win),
                Reply::Command(true) | Reply::IconSaved(true) => {}
                Reply::IconSaved(false) => win.error(win.tr(
                    "Could not save the place of the icon.",
                    "Не вдалося зберегти місце значка.",
                )),
                Reply::Desktops(done, reading) => {
                    if self.desktops_ready(win, done, reading).is_err() {
                        self.hide_panel(win);
                    }
                }
                Reply::DesktopName(name) => self.desktop_named(win, name),
                Reply::Networks(list) => self.network_named(win, list),
                Reply::Volume(level) => self.sound_heard(win, level),
                Reply::Player(app, done, now) => {
                    self.player_ready(win, app, now);
                    if !done {
                        self.command_error(win)
                    }
                }
                Reply::Listeners(programs) => self.listeners_changed(win, programs),
                Reply::Viewers(programs) => self.viewers_changed(win, programs),
                Reply::Quick(answer) => {
                    let bell = self.known.notifies();
                    if self.quick_ready(win, answer).is_err() {
                        self.hide_panel(win);
                    }
                    if self.known.notifies() != bell {
                        self.layout(win);
                    }
                }
                Reply::Wallpaper(key, bitmap) => {
                    if self.picture_ready(win, key, bitmap).is_err() {
                        self.hide_panel(win);
                    }
                }
            }
        }
    }

    fn layout(&mut self, win: &Window) {
        let (width, height) = win.size();
        let options = win.bar_options();
        let icons = self.programs.pinned;
        self.words = self.words(win);
        let words = self.words;
        let was_grouped = self.layout.grouped;
        let (layout, groups) = (self.inventory).arrange(width, options, icons, was_grouped, words);
        for prior in &self.layout.slots {
            if !layout.slots.iter().any(|s| s.role == prior.role) {
                win.hide(status::id(prior.role))
            }
        }
        let prior = std::mem::replace(&mut self.layout, layout).slots;
        self.buttons = groups;
        self.pins
            .icons
            .retain(|app, _| self.inventory.pin(app).is_some());
        let landing = self.landing_mark();
        // A window that is in front or gone has been seen.
        let front = unsafe { GetForegroundWindow() };
        self.calls
            .retain(|&w| w != front && unsafe { IsWindow(Some(w)) }.as_bool());
        for slot in &self.layout.slots {
            let id = status::id(slot.role);
            if let Role::App(n) = slot.role {
                let group = &self.buttons[n];
                let first = group.windows.first();
                let title = self.caption(win, group);
                let active = first.is_some_and(|t| t.active);
                let count = group.windows.len();
                let mut item = paint::Item::new(slot.role);
                item.side = i32::from(options.icon);
                item.insert = landing == Some((n, false));
                item.after = landing == Some((n, true));
                item.waiting = self.starting(&group.app).filter(|_| count == 0);
                item.landing = self.incoming.from() == Some(id);
                item.alert = !self.calls.is_empty()
                    && group.windows.iter().any(|task| {
                        let window = task.target.existing();
                        window.is_some_and(|w| self.calls.contains(&w))
                    });
                item.progress = self.progress(n);
                item.open = item.landing || self.panel().is_some_and(|p| p.from == id);
                let mut name = if count > 0 {
                    format!("{title} ({count})")
                } else if item.progress.is_some() {
                    title.into()
                } else {
                    format!("{title}{}", self.closed_state(win, &group.app))
                };
                if slot.width >= 112
                    && let Some(task) = first
                {
                    item.detail = task.label().into();
                    name = task.title.clone();
                }
                if let Some(progress) = item.progress {
                    name += &format!(", {}", progress.spoken(win));
                }
                if item.alert {
                    name += win.tr(", needs attention", ", потребує уваги");
                }
                name += &self.move_state(win, &group.app).unwrap_or_default();
                let label = symbol(title);
                let pin = self.inventory.pin(&group.app);
                let icon = match group.app {
                    AppKey::Files => {
                        item.mark = paint::Mark::Files;
                        None
                    }
                    AppKey::Manager => {
                        item.mark = paint::Mark::Manager;
                        None
                    }
                    _ => first
                        .and_then(|t| {
                            if let Some(icon) = self.icons.get(&t.target) {
                                return icon.clone();
                            }
                            self.icons.insert(t.target, None);
                            let (target, app) = (t.target, t.app.clone());
                            self.jobs.submit(move || {
                                let image = match &app {
                                    AppKey::Image(path) => Some(path.as_path()),
                                    _ => None,
                                };
                                let icon =
                                    target.window().and_then(|w| shell::window_icon(w, image));
                                Reply::Icon(target, icon)
                            });
                            None
                        })
                        // The own icon of the program until its window has one.
                        .or_else(|| {
                            let pin = pin?;
                            if let Some(icon) = self.pins.icons.get(&pin.app) {
                                return icon.clone();
                            }
                            self.pins.icons.insert(pin.app.clone(), None);
                            let pin = pin.clone();
                            self.jobs.submit(move || {
                                let icon = shell::pin_icon(&pin);
                                Reply::PinIcon(pin.app, icon)
                            });
                            None
                        }),
                };
                win.draw_button(
                    id,
                    &name,
                    Button {
                        label,
                        icon,
                        active,
                        count,
                        bar: Some(item),
                        ..Default::default()
                    },
                );
            } else {
                self.system_button(win, slot)
            }
            win.place(id, slot.left, 0, slot.width, height);
            // Its ground depends on the place.
            if !prior.contains(slot) {
                win.repaint(id);
            }
        }
        paint::update(win, &self.layout);
        self.mark_openers();
    }

    fn mark_panel(&self, win: &Window, id: u16) {
        if let Some(slot) = self.layout.slots.iter().find(|s| status::id(s.role) == id) {
            self.system_button(win, slot);
        }
    }
    fn panel(&self) -> Option<&flyout::Panel> {
        match self.overlay.as_ref()? {
            Overlay::Calendar(v) => Some(&v.panel),
            Overlay::Cities(v) => Some(&v.panel),
            Overlay::Sound(v) => Some(&v.panel),
            Overlay::Settings(v) => Some(&v.panel),
            Overlay::Desktops(v) => Some(&v.panel),
            Overlay::Quick(v) => Some(&v.panel),
            Overlay::Icons(panel) => Some(panel),
            Overlay::Language(v) => Some(&v.panel),
            Overlay::Jump(v) => Some(&v.panel),
            Overlay::Transfers(v) => Some(&v.panel),
            Overlay::Copies(v) => Some(&v.panel),
            Overlay::Shot(v) => Some(&v.panel),
            Overlay::Timers(v) => Some(&v.panel),
            Overlay::Windows(v) => Some(&v.panel),
        }
    }
    fn panel_mut(&mut self) -> Option<&mut flyout::Panel> {
        match self.overlay.as_mut()? {
            Overlay::Calendar(v) => Some(&mut v.panel),
            Overlay::Cities(v) => Some(&mut v.panel),
            Overlay::Sound(v) => Some(&mut v.panel),
            Overlay::Settings(v) => Some(&mut v.panel),
            Overlay::Desktops(v) => Some(&mut v.panel),
            Overlay::Quick(v) => Some(&mut v.panel),
            Overlay::Icons(panel) => Some(panel),
            Overlay::Language(v) => Some(&mut v.panel),
            Overlay::Jump(v) => Some(&mut v.panel),
            Overlay::Transfers(v) => Some(&mut v.panel),
            Overlay::Copies(v) => Some(&mut v.panel),
            Overlay::Shot(v) => Some(&mut v.panel),
            Overlay::Timers(v) => Some(&mut v.panel),
            Overlay::Windows(v) => Some(&mut v.panel),
        }
    }
    /// The button that closes the open panel again.
    fn toggle(&self) -> Option<u16> {
        match self.overlay.as_ref()? {
            Overlay::Calendar(_) | Overlay::Cities(_) => Some(CLOCK),
            Overlay::Sound(_) => Some(AUDIO),
            Overlay::Desktops(_) => Some(DESKTOPS),
            Overlay::Quick(_) => Some(NETWORK),
            Overlay::Icons(_) => Some(TRAY),
            Overlay::Language(_) => Some(LANGUAGE),
            Overlay::Transfers(v) => Some(v.panel.from),
            Overlay::Timers(v) => (!v.card).then_some(v.panel.from),
            Overlay::Settings(_)
            | Overlay::Jump(_)
            | Overlay::Copies(_)
            | Overlay::Shot(_)
            | Overlay::Windows(_) => None,
        }
    }
    /// A panel that somebody has opened, not the card of a screenshot or of a
    /// timer.
    fn busy(&self) -> bool {
        self.overlay.as_ref().is_some_and(|v| match v {
            Overlay::Shot(_) => false,
            Overlay::Timers(v) => !v.card,
            _ => true,
        })
    }
    fn hide_panel(&mut self, win: &Window) {
        let Some(from) = self.panel().map(|p| p.from) else {
            return;
        };
        self.overlay = None;
        self.soon(win);
        if (FIRST..LAST).contains(&from) {
            return self.layout(win);
        }
        self.mark_panel(win, from);
    }
    /// `open` makes a panel that takes the place of this one, like another page
    /// of it. This one stays on the screen until the other is there.
    fn turn_panel<T>(&mut self, win: &Window, open: impl FnOnce(&mut Self) -> T) -> T {
        let hwnd = self.panel().map_or(HWND::default(), |p| p.hwnd);
        let last = self.overlay.take();
        let done = flyout::instead(hwnd, || open(self));
        if self.overlay.is_none() {
            self.overlay = last;
            self.hide_panel(win);
        }
        done
    }
    /// Before something of the shell opens over the window in front.
    fn remember_front(&mut self, win: &Window) {
        let front = unsafe { GetForegroundWindow() };
        let panel = self.panel().is_some_and(|p| p.hwnd == front);
        // There is none while Windows changes from one to another.
        if !front.is_invalid() && front != win.handle && !panel && keys::start() != Some(front) {
            self.front = front;
        }
    }
    /// `BACK` comes once. The loop of the bar waits while a menu is open, and a
    /// timer that goes on would wake it a hundred times a second for nothing.
    fn soon(&self, win: &Window) {
        unsafe extern "system" fn once(bar: HWND, _: u32, id: usize, _: u32) {
            let _ = unsafe { KillTimer(Some(bar), id) };
            super::window::emit(Event::Timer(id));
        }
        unsafe { SetTimer(Some(win.handle), BACK, 10, Some(once)) };
    }
    /// Windows gives the foreground of a closed panel to the bar. After a press
    /// it belongs to the window that had it before.
    fn give_back(&mut self, win: &Window) {
        if self.held.is_some() {
            return self.soon(win);
        }
        if self.overlay.is_none() && unsafe { GetForegroundWindow() } == win.handle {
            bring(self.front);
        }
    }
    fn sync_sound(&mut self, win: &Window, timer: bool) {
        if let Some(Overlay::Sound(v)) = &mut self.overlay
            && v.poll(win, timer).is_err()
        {
            self.hide_panel(win);
        }
    }
    fn sound_action(&mut self, win: &Window, action: Result<sound::Action>) {
        match action {
            Ok(sound::Action::Stay) => {}
            Ok(sound::Action::Back(keyboard)) => {
                let quick = |bar: &mut Self| bar.quick_panel(win, quick::SOUND, keyboard);
                if self.turn_panel(win, quick).is_err() {
                    self.hide_panel(win);
                }
            }
            Ok(sound::Action::Open(command)) => {
                self.hide_panel(win);
                self.start_job(win, move || shell::run_command(command));
            }
            _ => self.hide_panel(win),
        }
    }
    fn dismiss(&mut self, win: &Window) {
        win.stop_timer(preview::SHOW);
        win.stop_timer(preview::LEAVE);
        self.popup = None;
        self.hint = None;
        self.minute = None;
        self.hovered = 0;
    }

    /// Shows the windows that are left after one of them closed or got another
    /// title.
    pub(super) fn renew(&mut self, win: &Window) {
        let left = self.popup.as_ref().filter(|p| {
            let known = |g: &Group| g.windows.iter().any(|t| p.tasks.contains(&t.target));
            self.group(p.from).is_some_and(known)
        });
        let Some((from, offset, keyboard)) = left.map(|p| (p.from, p.offset, p.keyboard)) else {
            return self.dismiss(win);
        };
        self.show(win, from, offset, keyboard);
        if let Some(popup) = &mut self.popup {
            popup.rest();
        }
    }

    fn show(&mut self, win: &Window, id: u16, offset: usize, keyboard: bool) {
        // The new cards cover the old ones before those go away.
        let mut before = self.popup.take();
        self.dismiss(win);
        if let Some(group) = self.group(id) {
            let first = group.windows.first();
            let icon = first.and_then(|t| self.icons.get(&t.target)?.clone());
            let player = self.player.as_ref().filter(|(app, _)| *app == group.app);
            let player = player.map(|(_, now)| now);
            self.popup = preview::Popup::new(win, id, group, icon, offset, keyboard, player).ok();
            if let Some(popup) = &mut self.popup {
                popup.appear(win, before.is_some());
                win.timer(preview::LEAVE, 60);
            }
            if let Some(before) = &mut before {
                before.followed = self.popup.is_some();
            }
            drop(before);
        }
    }

    /// Asks the program of this button what it plays, and before that to do
    /// something. The answer is mostly there when the preview opens.
    /// shortcut: a preview that stays open does not hear when the program
    /// stops by itself. Ask again from time to time when this confuses somebody.
    fn ask_player(&self, id: u16, command: Option<(String, media::Command)>) {
        if let Some(app) = self.group(id).map(|group| group.app.clone())
            && matches!(app, AppKey::App(_) | AppKey::Image(_))
            && !cfg!(test)
        {
            self.jobs.submit(move || {
                let (done, now) = media::of(&app, command);
                Reply::Player(app, done, now)
            });
        }
    }

    fn player_ready(&mut self, win: &Window, app: AppKey, now: Option<Playing>) {
        let group = self.popup.as_ref().and_then(|p| self.group(p.from));
        let shown = group.is_some_and(|group| group.app == app);
        self.player = now.map(|now| (app, now));
        let next = self.player.as_ref().map(|(_, now)| now);
        let Some(popup) = self.popup.as_ref().filter(|p| shown && p.plays() != next) else {
            return;
        };
        let (selected, stop) = (popup.selected, popup.stop);
        self.renew(win);
        if let Some(popup) = &mut self.popup {
            popup.selected = selected.min(popup.tasks.len() - 1);
            popup.stop = stop;
            if popup.chosen() == 0 {
                popup.stop = 0;
            }
            popup.highlight();
        }
    }

    fn preview_action(&mut self, win: &Window, id: u16) {
        use preview::*;
        let Some(popup) = &mut self.popup else {
            return;
        };
        if let Some(command) = popup.tapped(id) {
            let from = popup.from;
            return self.ask_player(from, Some(command));
        }
        let (from, offset, len) = (popup.from, popup.offset, popup.tasks.len());
        let keyboard = popup.keyboard;
        if id == PREVIOUS || id == NEXT {
            self.show(
                win,
                from,
                if id == PREVIOUS {
                    offset.saturating_sub(len)
                } else {
                    offset + len
                },
                keyboard,
            );
            return;
        }
        let Some((key, target)) = popup.card(id) else {
            return;
        };
        if (CLOSE..=224).contains(&id) {
            // WM_CLOSE is asynchronous. Never remove a window optimistically.
            popup.leaves(key);
            self.close_windows(win, vec![target]);
        } else if (ABOVE..=249).contains(&id) {
            self.dismiss(win);
            self.window_above(win, target);
        } else {
            self.dismiss(win);
            target.activate(false);
        }
        self.tick(win, true);
    }

    fn visible_app(&self, id: u16) -> bool {
        id.checked_sub(FIRST)
            .is_some_and(|n| usize::from(n) < self.layout.visible)
    }

    fn accept_press(&mut self, id: u16) -> bool {
        let held = self.held.take();
        (!(FIRST..LAST).contains(&id) || self.visible_app(id))
            && held.is_none_or(|(pressed, owner)| pressed == id && owner == self.target(id))
    }

    fn context_targets(&self, id: u16) -> impl Iterator<Item = Target> {
        self.group(id)
            .into_iter()
            .flat_map(|group| &group.windows)
            .map(|task| task.target)
    }

    fn accept_context(&mut self, id: u16, point: Option<POINT>) -> bool {
        let pressed = self.context_press.take();
        if !(FIRST..LAST).contains(&id) {
            return true;
        }
        // The menu can act on any member, even if the first window is unchanged.
        self.visible_app(id)
            && (point.is_none()
                || pressed.is_some_and(|(button, targets)| {
                    button == id && self.context_targets(id).eq(targets)
                }))
    }

    fn first_launch(&mut self, id: u16, now: Instant, interval: Duration) -> bool {
        let app = &self.buttons[usize::from(id - FIRST)].app;
        if self
            .last_launch
            .as_ref()
            .is_some_and(|(key, when)| app == key && now.duration_since(*when) <= interval)
        {
            return false;
        }
        self.last_launch = Some((app.clone(), now));
        true
    }

    /// A cross closes one window. The next card can be under the pointer before
    /// the second half of a double click, which is not meant for it.
    fn first_cross(&mut self, id: u16, now: Instant, at: POINT, interval: Duration) -> bool {
        let near = unsafe {
            (
                GetSystemMetrics(SM_CXDOUBLECLK),
                GetSystemMetrics(SM_CYDOUBLECLK),
            )
        };
        if self.last_cross.is_some_and(|(when, p)| {
            now.duration_since(when) <= interval
                && (at.x - p.x).abs() <= near.0
                && (at.y - p.y).abs() <= near.1
        }) {
            return false;
        }
        self.last_cross = (preview::CLOSE..=224).contains(&id).then_some((now, at));
        true
    }

    fn click(&mut self, win: &Window, id: u16) -> Result<()> {
        if id >= flyout::FIRST_ID {
            if let Some(Overlay::Desktops(_)) = &self.overlay {
                if self.desktops_click(win, id, false).is_err() {
                    self.hide_panel(win)
                }
            } else if let Some(Overlay::Quick(_)) = &self.overlay {
                if self.quick_click(win, id, false).is_err() {
                    self.hide_panel(win)
                }
            } else if let Some(Overlay::Icons(_)) = &self.overlay {
                if self.icons_click(win, id).is_err() {
                    self.hide_panel(win)
                }
            } else if let Some(Overlay::Language(_)) = &self.overlay {
                self.language_click(win, id);
            } else if let Some(Overlay::Jump(_)) = &self.overlay {
                self.jump_click(win, id);
            } else if let Some(Overlay::Transfers(_)) = &self.overlay {
                self.transfers_click(win, id);
            } else if let Some(Overlay::Copies(_)) = &self.overlay {
                if self.copies_click(win, id).is_err() {
                    self.hide_panel(win)
                }
            } else if let Some(Overlay::Shot(_)) = &self.overlay {
                self.shot_click(win, id);
            } else if let Some(Overlay::Timers(_)) = &self.overlay {
                self.timers_click(win, id);
            } else if let Some(Overlay::Windows(_)) = &self.overlay {
                self.windows_click(win, id);
            } else if let Some(Overlay::Sound(v)) = &mut self.overlay {
                let action = v.click(win, id, false);
                self.sound_action(win, action);
            } else if let Some(Overlay::Settings(v)) = &mut self.overlay {
                let action = v.click(win, id, false);
                self.settings_action(win, action);
            } else if let Some(Overlay::Calendar(_)) = &self.overlay
                && self.calendar_click(win, id, false).is_err()
            {
                self.hide_panel(win)
            } else if let Some(Overlay::Cities(_)) = &self.overlay
                && self.cities_click(win, id, false).is_err()
            {
                self.hide_panel(win)
            }
            return Ok(());
        }
        if id >= preview::CARD {
            self.held = None;
            let mut at = POINT::default();
            let _ = unsafe { GetCursorPos(&mut at) };
            let interval = Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }));
            if self.first_cross(id, Instant::now(), at, interval) {
                self.preview_action(win, id);
            }
            return Ok(());
        }
        self.dismiss(win);
        let closing = self.closing.take().filter(|_| self.held.is_some());
        if self.take_moved() {
            self.held = None;
            return Ok(());
        }
        if !self.accept_press(id) {
            return Ok(());
        }
        let same = closing == Some(id) || self.toggle() == Some(id);
        // Somebody can bring up the window that gets the screenshot.
        if self.busy() || self.group(id).is_none() {
            self.hide_panel(win);
        }
        self.opening &= id == DESKTOPS;
        if same {
            if keys::start().is_some() {
                keys::toggle_start(win);
            }
            return Ok(());
        }
        let held = super::window::held;
        if let Some(wish) = Wish::of(held(VK_CONTROL), held(VK_SHIFT))
            && self.visible_app(id)
        {
            self.grant(win, id, wish);
        } else if let Some(group) = self.group(id) {
            let first = &group.windows[0];
            // The press itself has already taken the front from the window.
            let minimize = group.windows.len() == 1 && first.active;
            if !first.target.activate(minimize) {
                self.tick(win, true);
            }
        } else if self.transfers_panel(win, id) {
        } else if self.visible_app(id) {
            let interval = Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }));
            if self.first_launch(id, Instant::now(), interval) {
                self.new_window(win, id);
            } else {
                // The second press took this right from what the first one started.
                new_win::native::keys::allow_front();
            }
        } else if let Some(n) = tray::on_bar(id) {
            self.icon_click(win, id, n);
        } else {
            self.perform(win, id)?;
        }
        Ok(())
    }
}

impl Screen for Bar {
    fn event(&mut self, win: &Window, event: Event) -> Result<()> {
        if self.busy() {
            self.loud = None;
        }
        match event {
            Event::Reveal if win.primary() => {
                self.visibility.request(Instant::now());
                self.visibility(win, true);
                self.tick(win, true);
            }
            // The side button of the mouse. It closes no panel.
            Event::Travel(true, _) => {
                let id = match &self.overlay {
                    Some(Overlay::Sound(_)) => sound::BACK,
                    Some(Overlay::Quick(_)) => quick::BACK,
                    Some(Overlay::Settings(_)) => options::BACK,
                    Some(Overlay::Copies(_)) => copies::BACK,
                    Some(Overlay::Cities(_)) => cities::BACK,
                    _ => 0,
                };
                if self.panel().is_some_and(|panel| panel.contains(id)) {
                    self.click(win, id)?;
                }
            }
            Event::Copied => win.timer(copies::READ, 120),
            Event::Timer(copies::READ) => self.read_copied(win),
            Event::Timer(copies::PASTE) => self.paste(win),
            Event::Timer(shot::LEAVE) => self.shot_leaves(win),
            Event::Timer(shot::COME) => self.shot_comes(win),
            Event::Timer(switcher::SHOW) => self.open_windows(win),
            Event::Timer(loud::LEAVE) => self.volume_leaves(win),
            Event::Timer(desktops::COME) => self.desktops_come(win),
            Event::Timer(preview::COME) => {
                if !self.popup.as_mut().is_some_and(preview::Popup::comes) {
                    win.stop_timer(preview::COME);
                }
            }
            Event::Timer(dropper::PICK) => self.color_picker(win),
            Event::Change(copies::SEARCH) if matches!(self.overlay, Some(Overlay::Copies(_))) => {
                self.copies_typed(win)
            }
            Event::Change(cities::FIELD) if matches!(self.overlay, Some(Overlay::Cities(_))) => {
                self.cities_typed(win)
            }
            Event::Change(calendar::FIELD) => self.calendar_typed(win),
            Event::CountDown(seconds, name) => self.count_down(win, seconds, name),
            Event::Timer(timers::COUNT) => self.renew_timers(win),
            Event::Timer(POLL) => {
                if !super::window::held(VK_LBUTTON) {
                    self.held = None;
                }
                if !super::window::held(VK_MBUTTON) {
                    self.middle = None;
                }
                self.watch_move(win);
                self.watch_windows(win);
                self.renew_hint(win);
                self.poll_minute(win);
                if let Some(panel) = self.panel_mut() {
                    panel.renew_hint(win);
                }
                if let Some(view) = &mut self.marks {
                    view.panel.renew_hint(win);
                }
                self.settle_start(win);
                self.ready(win);
                self.sync_sound(win, true);
                self.poll_desktops(win);
                self.watch_language(win);
                self.poll_icons(win);
                if self.poll_quick(win).is_err() {
                    self.hide_panel(win)
                }
                self.visibility(win, true);
                self.watch_reminders(win);
                self.timers_ring(win);
                self.tick(win, false);
                self.look_later(win);
            }
            Event::Attention(window) => {
                // A question of a program flashes for its main window.
                let window = unsafe { GetAncestor(window, GA_ROOTOWNER) };
                let front = unsafe { GetForegroundWindow() };
                if !window.is_invalid() && window != front {
                    self.answered(window);
                }
                if !window.is_invalid() && window != front && !self.calls.contains(&window) {
                    self.calls.push(window);
                    self.layout(win);
                }
            }
            // A burst of notifications ends in a single inventory.
            Event::WindowsChanged => {
                self.note_front();
                self.stale = true;
                self.mark_panel(win, START);
                win.timer(CHANGED, 80);
            }
            Event::Timer(CHANGED) => {
                win.stop_timer(CHANGED);
                // First whether the new window covers the bar: then its buttons
                // stay as they were.
                self.visibility(win, true);
                self.tick(win, true);
            }
            Event::Timer(visibility::REVEAL) => self.visibility(win, false),
            Event::Timer(BACK) => self.give_back(win),
            Event::Timer(below::LOOK) => {
                win.stop_timer(below::LOOK);
                self.look(win);
            }
            Event::WithStart => {
                self.prepare(win);
            }
            Event::Starting(open) => self.expect(win, open),
            Event::Timer(arrival::ARRIVE) => self.arrive(win),
            Event::Timer(preview::SHOW) => {
                win.stop_timer(preview::SHOW);
                let id = self.hovered;
                if id == 0 || !preview::over(win.child(id)) {
                    self.hovered = 0;
                } else if self.loud_over(id) {
                    win.timer(preview::SHOW, 320);
                } else if self.group(id).is_some() {
                    self.show(win, id, 0, false);
                } else if !self.show_minute(win, id) {
                    self.show_hint(win, id);
                }
            }
            Event::Timer(tray::WATCH) => self.watch_menu(win),
            Event::Timer(pins::CLOSING) => self.watch_closing(win),
            Event::Timer(pins::STARTING) => self.show_starting(win),
            Event::Timer(incoming::WATCH) => self.watch_incoming(win, Instant::now()),

            Event::Timer(preview::LEAVE) => {
                if self.popup.as_mut().is_some_and(|p| p.expired(win)) {
                    self.dismiss(win);
                } else if self.popup.is_none() {
                    win.stop_timer(preview::LEAVE);
                    self.poll_minute(win);
                }
            }
            // A menu or a question of the panel gives the foreground back.
            Event::Dismiss(hwnd)
                if self.panel().is_some_and(|p| p.hwnd == hwnd)
                    && unsafe { GetForegroundWindow() } != hwnd =>
            {
                if !self.menu_keeps() && !self.drag_keeps() {
                    // A press on its own button closes it already here, and
                    // the click that follows must not open it again.
                    let pressed = self.held.map(|(id, _)| id);
                    self.closing = self.toggle().filter(|&id| pressed == Some(id));
                    if let Some(Overlay::Timers(_)) = &self.overlay {
                        self.timers_seen();
                    }
                    self.hide_panel(win)
                }
            }
            // A press beside all buttons.
            // Another window in front of it changes nothing, Alt + F4 does.
            Event::Dismiss(hwnd) if self.marks.as_ref().is_some_and(|v| v.panel.hwnd == hwnd) => {
                if unsafe { GetForegroundWindow() } == hwnd {
                    self.marks_click(win, marks::CLOSE);
                }
            }
            Event::Typed(unit) => self.marks_typed(win, unit),
            Event::Dismiss(hwnd) if hwnd == win.handle => {
                self.hide_panel(win);
                if keys::start().is_some() {
                    keys::toggle_start(win);
                }
            }
            Event::Scroll(hwnd, delta) if self.panel().is_some_and(|p| p.hwnd == hwnd) => {
                match &mut self.overlay {
                    Some(Overlay::Calendar(v)) => {
                        if v.scroll(win, delta).is_err() {
                            self.hide_panel(win)
                        }
                    }
                    Some(Overlay::Settings(v)) => v.panel.scroll(win, delta),
                    Some(Overlay::Icons(panel)) => panel.scroll(win, delta),
                    Some(Overlay::Language(v)) => v.panel.scroll(win, delta),
                    Some(Overlay::Jump(v)) => v.panel.scroll(win, delta),
                    Some(Overlay::Transfers(v)) => v.panel.scroll(win, delta),
                    Some(Overlay::Timers(v)) => v.panel.scroll(win, delta),
                    Some(Overlay::Shot(_) | Overlay::Windows(_) | Overlay::Cities(_)) => {}
                    Some(Overlay::Copies(_)) => {
                        if self.copies_scroll(win, delta).is_err() {
                            self.hide_panel(win)
                        }
                    }
                    Some(Overlay::Desktops(_)) => {
                        if self.desktops_scroll(win, delta).is_err() {
                            self.hide_panel(win)
                        }
                    }
                    Some(Overlay::Quick(_)) => {
                        if self.quick_scroll(win, delta).is_err() {
                            self.hide_panel(win)
                        }
                    }
                    Some(Overlay::Sound(v)) => {
                        if v.scroll(win, delta).is_err() {
                            self.hide_panel(win)
                        }
                    }
                    None => {}
                }
            }
            Event::Scroll(hwnd, delta) if hwnd == win.handle && preview::over(win.child(AUDIO)) => {
                self.turn_volume(win, delta)
            }
            Event::Scroll(hwnd, delta) if hwnd == win.handle && !self.busy() => {
                let apps = FIRST..FIRST + self.layout.visible as u16;
                if let Some(id) = apps.into_iter().find(|&id| preview::over(win.child(id))) {
                    self.turn_program(win, id, delta);
                }
            }
            Event::Preferences => {
                visibility::Visibility::sync_timer(win);
                self.follow_displays(win);
                self.follow_keys(win);
                self.follow_folders(win);
                self.follow_copies(win);
                self.status.refresh(win);
            }
            Event::PinsChanged => self.reload_pins(win),
            Event::RemindersChanged => self.load_reminders(),
            Event::Displays if win.primary() => self.mirrors.sync(&self.writers),
            Event::Layout => {
                self.context_press = None;
                self.dismiss(win);
                self.layout(win);
                // Before anything slower, or a new height would show the old
                // picture for that long.
                let now = RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW;
                let _ = unsafe { RedrawWindow(Some(win.handle), None, None, now) };
                self.follow_settings(win);
            }
            Event::Ready => {
                self.ready(win);
                self.poll_icons(win);
                self.sync_sound(win, false)
            }
            Event::Button(id) if id >= marks::FIRST => self.marks_click(win, id),
            Event::Button(id) if id >= above::COPY => self.above_click(win, id),
            Event::Button(dropper::TAKE) => self.color_taken(win),
            Event::Button(id) => self.click(win, id)?,
            Event::Context(id, point) if id >= tray::GRID || tray::on_bar(id).is_some() => {
                self.icon_menu(win, id, point)
            }
            Event::Context(id, point) if id >= flyout::FIRST_ID => {
                let done = match &self.overlay {
                    Some(Overlay::Copies(_)) => self.copies_context(win, id, point),
                    _ => self.desktops_context(win, id, point),
                };
                if done.is_err() {
                    self.hide_panel(win)
                }
            }
            Event::Context(id, point) if self.accept_context(id, point) => {
                self.hide_panel(win);
                self.dismiss(win);
                self.context(win, id, point.is_none())?;
            }
            _ => {}
        }
        Ok(())
    }

    fn pointer(&mut self, win: &Window, id: u16, msg: u32) {
        match msg {
            WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => {
                self.remember_front(win);
                self.context_press = self
                    .visible_app(id)
                    .then(|| (id, self.context_targets(id).collect()));
            }
            WM_LBUTTONDOWN | WM_MBUTTONDOWN => self.context_press = None,
            _ => {}
        }
        self.move_pointer(win, id, msg);
        if self.icons_pointer(win, id, msg).is_err() {
            self.hide_panel(win)
        }
        match &mut self.overlay {
            Some(Overlay::Calendar(v)) => v.panel.pointer(id, msg),
            Some(Overlay::Cities(v)) => v.panel.pointer(id, msg),
            Some(Overlay::Settings(v)) => v.panel.pointer(id, msg),
            Some(Overlay::Language(v)) => v.panel.pointer(id, msg),
            Some(Overlay::Jump(v)) => v.panel.pointer(id, msg),
            Some(Overlay::Transfers(v)) => v.panel.pointer(id, msg),
            Some(Overlay::Timers(v)) => v.panel.pointer(id, msg),
            Some(Overlay::Shot(_)) => self.shot_pointer(win, id, msg),
            Some(Overlay::Windows(v)) => v.panel.pointer(id, msg),
            Some(Overlay::Copies(_)) => {
                if self.copies_pointer(win, id, msg).is_err() {
                    self.hide_panel(win)
                }
            }
            // Together with the icons on the bar, see above.
            Some(Overlay::Icons(_)) => {}
            Some(Overlay::Desktops(_)) => {
                if self.desktops_pointer(win, id, msg).is_err() {
                    self.hide_panel(win)
                }
            }
            Some(Overlay::Quick(_)) => {
                if self.quick_pointer(win, id, msg).is_err() {
                    self.hide_panel(win)
                }
            }
            Some(Overlay::Sound(v)) => {
                if v.pointer(win, id, msg).is_err() {
                    self.hide_panel(win)
                }
            }
            None => {}
        }
        if id >= flyout::FIRST_ID {
            return;
        }
        if let Some(popup) = &mut self.popup {
            let at = flyout::Panel::point();
            let there = monitors::displays::other(win.bounds.get(), at);
            if let Some(target) = popup.carry(id, msg, there) {
                return self.send_window(win, target, at);
            }
        }
        match msg {
            WM_LBUTTONDOWN if id < preview::CARD => {
                self.dismiss(win);
                self.remember_front(win);
                self.closing = (id == START && keys::start().is_some()).then_some(id);
                self.held = Some((id, self.target(id)));
            }
            WM_MBUTTONDOWN
                if (FIRST..LAST).contains(&id) && win.bar_options().middle != Middle::None =>
            {
                self.middle = Some((id, self.target(id)));
                win.stop_timer(preview::SHOW);
            }
            // As in Windows, the middle button closes the window of a preview.
            WM_MBUTTONDOWN | WM_MBUTTONUP if id >= preview::CARD => {
                self.middle = None;
                let down = msg == WM_MBUTTONDOWN;
                if let Some(n) = self.popup.as_mut().and_then(|p| p.middle(id, down)) {
                    let _ = self.click(win, preview::CLOSE + n);
                }
            }
            WM_MBUTTONUP => {
                if self.middle.take() == Some((id, self.target(id))) && self.visible_app(id) {
                    self.dismiss(win);
                    self.middle_action(win, id);
                }
            }
            windows::Win32::UI::Controls::WM_MOUSELEAVE if id == self.hovered => {
                self.hovered = 0;
                self.told = self.hint.take().map(|_| Instant::now());
                if self.minute_stands() {
                    // There is a gap between two widgets.
                    win.timer(preview::LEAVE, 120);
                } else {
                    self.minute = None;
                }
                win.stop_timer(preview::SHOW);
                if let Some(popup) = &mut self.popup {
                    popup.point(0);
                }
            }
            WM_MOUSEMOVE if id != self.hovered => {
                if let Some(popup) = &mut self.popup {
                    popup.point(id);
                }
                self.hovered = id;
                let widget = Role::WIDGETS.iter().any(|&w| status::id(w) == id);
                let told = self.told.take().is_some_and(|at| at.elapsed() < hint::GAP);
                let named = self.hint.take().is_some() || told || self.minute_stands();
                if !(widget && self.minute_stands()) {
                    self.minute = None;
                }
                win.stop_timer(preview::SHOW);
                if self.busy() || self.held.is_some() || self.middle.is_some() {
                } else if self.group(id).is_some() {
                    if self.popup.as_ref().is_none_or(|p| p.from != id) {
                        self.ask_player(id, None);
                        win.timer(preview::SHOW, if self.popup.is_some() { 100 } else { 320 });
                    }
                } else if id != 0 && id < preview::CARD {
                    let rest = match widget {
                        _ if named => hint::NEXT,
                        true => minute::DELAY,
                        false => hint::DELAY,
                    };
                    win.timer(preview::SHOW, rest);
                }
            }
            _ => {}
        }
    }
    fn filter_pointer(&mut self, win: &Window, id: u16, msg: &MSG) -> bool {
        self.marks_pointer(win, id, msg) || self.windows_pointer(win, id, msg)
    }
    fn key_with_modifiers(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> bool {
        if above::key(key, mods) || dropper::key(key, mods) || self.move_key(win, key) {
            return true;
        }
        if id >= marks::FIRST || self.marks.as_ref().is_some_and(|v| v.has_keyboard()) {
            return self.marks_key(win, key, mods);
        }
        if let Some(Overlay::Desktops(_)) = &self.overlay {
            return self.desktops_key(win, key, mods.shift).unwrap_or_else(|_| {
                self.hide_panel(win);
                true
            });
        }
        if let Some(Overlay::Icons(_)) = &self.overlay {
            if self.icons_key(win, key, mods).is_err() {
                self.hide_panel(win);
            }
            return true;
        }
        if let Some(Overlay::Language(_)) = &self.overlay {
            self.language_key(win, key, mods.shift);
            return true;
        }
        if let Some(Overlay::Jump(_)) = &self.overlay {
            self.jump_key(win, key, mods.shift);
            return true;
        }
        if let Some(Overlay::Transfers(_)) = &self.overlay {
            self.transfers_key(win, key, mods.shift);
            return true;
        }
        if let Some(Overlay::Copies(_)) = &self.overlay {
            return self.copies_key(win, key, mods).unwrap_or_else(|_| {
                self.hide_panel(win);
                true
            });
        }
        if let Some(Overlay::Shot(_)) = &self.overlay
            && id >= flyout::FIRST_ID
        {
            self.shot_key(win, key, mods.shift);
            return true;
        }
        if let Some(Overlay::Timers(view)) = &self.overlay
            && (!view.card || id >= flyout::FIRST_ID)
        {
            self.timers_key(win, key, mods.shift);
            return true;
        }
        if let Some(Overlay::Quick(_)) = &self.overlay {
            if self.quick_key(win, key, mods.shift).is_err() {
                self.hide_panel(win);
            }
            return true;
        }
        if let Some(Overlay::Sound(v)) = &mut self.overlay {
            let action = v.key(win, key, mods.shift);
            self.sound_action(win, action);
            return true;
        }
        if let Some(Overlay::Settings(v)) = &mut self.overlay {
            let action = v.key(win, key, mods.shift);
            self.settings_action(win, action);
            return true;
        }
        if let Some(Overlay::Cities(_)) = &self.overlay {
            return self.cities_key(win, key, mods.shift).unwrap_or_else(|_| {
                self.hide_panel(win);
                true
            });
        }
        if let Some(Overlay::Calendar(_)) = &self.overlay {
            return self.calendar_key(win, key, mods.shift).unwrap_or_else(|_| {
                self.hide_panel(win);
                true
            });
        }
        if let Some(popup) = self.popup.as_mut() {
            let from = popup.from;
            match key {
                VK_ESCAPE => {
                    self.dismiss(win);
                    win.focus(from);
                }
                VK_RETURN | VK_SPACE => {
                    let id = popup.chosen();
                    self.preview_action(win, id);
                }
                VK_TAB => popup.next_stop(),
                VK_RIGHT | VK_LEFT => {
                    let direction = if key == VK_RIGHT { 1 } else { -1 };
                    let current = popup.selected + popup.offset;
                    let next = current
                        .saturating_add_signed(direction)
                        .min(popup.total - 1);
                    let offset = popup.offset;
                    if next < offset || next >= offset + popup.tasks.len() {
                        self.show(
                            win,
                            from,
                            if next < offset { next } else { offset + 1 },
                            true,
                        );
                    }
                    if let Some(p) = &mut self.popup {
                        p.keyboard = true;
                        p.selected = next - p.offset;
                        p.stop = 0;
                        p.highlight();
                    }
                }
                _ => return false,
            }
            return true;
        }
        match key {
            VK_F5 => self.tick(win, true),
            VK_ESCAPE => bring(self.origin),
            VK_UP if self.group(id).is_some() => {
                self.ask_player(id, None);
                self.show(win, id, 0, true)
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_flashes_is_marked_until_its_window_was_in_front() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        let mut other = Window::isolated(Surface::Bar)?;
        other.button(START, "")?;
        let app = AppKey::Image(r"C:\new_win-test\one.exe".into());
        bar.inventory.update(vec![Task {
            target: Target::capture(other.handle).unwrap(),
            app: app.clone(),
            title: "Document".into(),
            active: false,
        }]);
        bar.layout(&win);
        let spoken = |bar: &Bar| {
            let n = bar.buttons.iter().position(|g| g.app == app).unwrap();
            win.value(FIRST + n as u16)
        };
        let asks = win.tr("needs attention", "потребує уваги");
        assert!(!spoken(&bar).contains(asks));
        // A question in front of the window counts for the window.
        bar.event(&win, Event::Attention(other.child(START)))?;
        assert!(spoken(&bar).contains(asks));
        assert_eq!(bar.calls, [other.handle]);
        // Windows that are gone ask for nothing.
        drop(other);
        bar.layout(&win);
        assert!(bar.calls.is_empty());
        Ok(())
    }
    #[test]
    fn right_click_requires_the_same_visible_group_but_keyboard_uses_current_members() -> Result<()>
    {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        let task = |hwnd| Task {
            target: Target::capture(hwnd).unwrap(),
            app: AppKey::Files,
            title: "Files".into(),
            active: false,
        };
        let first = task(win.handle);
        let second = task(win.child(FIRST));
        let mouse = Some(POINT { x: 10, y: 12 });
        bar.inventory.update(vec![first.clone(), second]);
        bar.layout(&win);
        assert_eq!(bar.group(FIRST).unwrap().windows.len(), 2);
        bar.pointer(&win, FIRST, WM_RBUTTONDOWN);
        bar.inventory.update(vec![first.clone()]);
        bar.layout(&win);
        assert_eq!(bar.target(FIRST), Some(first.target));
        assert!(!bar.accept_context(FIRST, mouse));
        assert!(bar.accept_context(FIRST, None));
        bar.pointer(&win, FIRST, WM_RBUTTONDBLCLK);
        assert!(bar.accept_context(FIRST, mouse));
        assert!(!bar.accept_context(FIRST, mouse));
        bar.pointer(&win, FIRST, WM_RBUTTONDOWN);
        assert!(!bar.accept_context(FIRST + 1, mouse));
        bar.pointer(&win, FIRST, WM_RBUTTONDOWN);
        bar.event(&win, Event::Layout)?;
        assert!(!bar.accept_context(FIRST, mouse));
        assert!(!bar.accept_context(LAST - 1, None));
        Ok(())
    }

    #[test]
    fn double_click_starts_only_one_copy_and_reflow_cancels_a_hidden_pin() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        (bar.layout, bar.buttons) =
            bar.inventory
                .arrange(1440, Options::default(), 0, false, Words::default());
        let now = Instant::now();
        let delay = Duration::from_millis(450);
        assert!(bar.first_launch(FIRST, now, delay));
        assert!(!bar.first_launch(FIRST, now + Duration::from_millis(100), delay));
        assert!(bar.first_launch(FIRST, now + Duration::from_millis(451), delay));
        assert!(bar.first_launch(FIRST + 1, now + Duration::from_millis(452), delay));
        bar.pointer(&win, FIRST, WM_LBUTTONDOWN);
        (bar.layout, bar.buttons) =
            bar.inventory
                .arrange(240, Options::default(), 0, false, Words::default());
        assert!(!bar.accept_press(FIRST));
        assert!(!bar.accept_press(FIRST + 1));
        assert!(bar.accept_press(MORE));
        Ok(())
    }

    #[test]
    fn a_click_minimizes_only_the_window_that_its_button_shows_as_active() -> Result<()> {
        crate::message::tests::unseen(|| {
            let mut win = Window::isolated(Surface::Bar)?;
            let style = unsafe { GetWindowLongW(win.handle, GWL_EXSTYLE) } as u32;
            assert!(
                WINDOW_EX_STYLE(style).contains(WS_EX_NOACTIVATE),
                "a click takes the keyboard from the window in front"
            );
            let mut bar = Bar::build(&mut win, None, Writers::new())?;
            let other = unsafe {
                CreateWindowExW(
                    Default::default(),
                    windows::core::w!("STATIC"),
                    windows::core::w!("Documents"),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    0,
                    0,
                    300,
                    200,
                    None,
                    None,
                    None,
                    None,
                )
            }?;
            for active in [false, true] {
                bar.inventory.update(vec![Task {
                    target: Target::capture(other).unwrap(),
                    app: AppKey::Files,
                    title: "Documents".into(),
                    active,
                }]);
                bar.layout(&win);
                bar.pointer(&win, FIRST, WM_LBUTTONDOWN);
                bar.click(&win, FIRST)?;
                let mut msg = MSG::default();
                unsafe {
                    while PeekMessageW(&mut msg, Some(other), 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&msg);
                    }
                    assert_eq!(IsIconic(other).as_bool(), active);
                }
            }
            unsafe { DestroyWindow(other) }?;
            Ok(())
        })
    }

    #[test]
    fn a_closed_panel_wakes_the_bar_once_even_under_a_menu() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        bar.layout(&win);
        // A menu passes messages on, but nobody takes the events of the bar.
        let menu = || {
            let (start, mut woken, mut msg) = (Instant::now(), 0, MSG::default());
            while start.elapsed() < Duration::from_millis(200) {
                while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                    woken += usize::from((msg.message, msg.wParam.0) == (WM_TIMER, BACK));
                    unsafe { DispatchMessageW(&msg) };
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            woken
        };
        bar.jump_panel(&win, FIRST, false)?;
        bar.hide_panel(&win);
        assert_eq!(menu(), 1);
        assert_eq!(menu(), 0);
        // The button is still down, so it asks once more later.
        bar.held = Some((FIRST, None));
        bar.event(&win, Event::Timer(BACK))?;
        assert_eq!(menu(), 1);
        bar.held = None;
        bar.event(&win, Event::Timer(BACK))?;
        assert_eq!(menu(), 0);
        Ok(())
    }

    #[test]
    fn a_click_with_ctrl_goes_through_the_windows_of_a_program() -> Result<()> {
        assert_eq!(Wish::of(false, false), None);
        assert_eq!(Wish::of(false, true), Some(Wish::Another));
        assert_eq!(Wish::of(true, true), Some(Wish::Elevated));
        assert_eq!(Wish::of(true, false), Some(Wish::Next));
        crate::message::tests::unseen(|| {
            let mut win = Window::isolated(Surface::Bar)?;
            let mut bar = Bar::build(&mut win, None, Writers::new())?;
            let (class, style) = (
                windows::core::w!("STATIC"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_MINIMIZE,
            );
            let ex = WINDOW_EX_STYLE(0);
            let mut windows = Vec::new();
            for _ in 0..3 {
                windows.push(unsafe {
                    CreateWindowExW(
                        ex, class, None, style, 0, 0, 300, 200, None, None, None, None,
                    )
                }?);
            }
            let task = |n: usize, active| Task {
                target: Target::capture(windows[n]).unwrap(),
                app: AppKey::Files,
                title: "Documents".into(),
                active,
            };
            let restored = || {
                let mut msg = MSG::default();
                windows
                    .iter()
                    .map(|&w| unsafe {
                        while PeekMessageW(&mut msg, Some(w), 0, 0, PM_REMOVE).as_bool() {
                            DispatchMessageW(&msg);
                        }
                        !IsIconic(w).as_bool()
                    })
                    .collect::<Vec<_>>()
            };
            // The program is behind another one, so its last window comes.
            let list = [task(0, false), task(1, false), task(2, false)];
            bar.inventory.update(list.to_vec());
            bar.layout(&win);
            bar.grant(&win, FIRST, Wish::Next);
            assert_eq!(restored(), [true, false, false]);
            // It is in front, so the one that was used longest ago comes.
            let list = [task(0, true), task(1, false), task(2, false)];
            bar.inventory.update(list.to_vec());
            bar.layout(&win);
            bar.grant(&win, FIRST, Wish::Next);
            assert_eq!(restored(), [true, false, true]);
            for window in windows {
                unsafe { DestroyWindow(window) }?;
            }
            Ok(())
        })
    }

    #[test]
    fn a_double_click_on_a_cross_leaves_the_next_card_alone() -> Result<()> {
        crate::message::tests::unseen(|| {
            let mut win = Window::isolated(Surface::Bar)?;
            let mut bar = Bar::build(&mut win, None, Writers::new())?;
            let (class, style) = (
                windows::core::w!("STATIC"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            );
            let ex = WINDOW_EX_STYLE(0);
            let mut tasks = Vec::new();
            for _ in 0..3 {
                let window = unsafe {
                    CreateWindowExW(
                        ex, class, None, style, 0, 0, 300, 200, None, None, None, None,
                    )
                }?;
                tasks.push(Task {
                    target: Target::capture(window).unwrap(),
                    app: AppKey::Files,
                    title: "Documents".into(),
                    active: false,
                });
            }
            // Closes what was asked and shows the cards that are left.
            let settle = |bar: &mut Bar, tasks: &mut Vec<Task>| {
                let mut msg = MSG::default();
                for window in tasks.iter().filter_map(|t| t.target.window()) {
                    unsafe {
                        while PeekMessageW(&mut msg, Some(window), 0, 0, PM_REMOVE).as_bool() {
                            DispatchMessageW(&msg);
                        }
                    }
                }
                tasks.retain(|t| t.target.window().is_some());
                bar.inventory.update(tasks.clone());
                bar.layout(&win);
                bar.renew(&win);
                tasks.len()
            };
            settle(&mut bar, &mut tasks);
            bar.show(&win, FIRST, 0, false);

            // Only a window above all others has a sign, which lets it go.
            let second = tasks[1].target;
            let sign = |bar: &Bar| bar.popup.as_ref().unwrap().has(preview::ABOVE + 1);
            assert!(!sign(&bar) && !second.above());
            bar.window_above(&win, second);
            assert!(second.above() && bar.loud_over(flyout::LOW));
            bar.show(&win, FIRST, 0, false);
            assert!(sign(&bar) && !bar.popup.as_ref().unwrap().has(preview::ABOVE));
            bar.click(&win, preview::ABOVE + 1)?;
            assert!(!second.above() && bar.popup.is_none());
            bar.last_cross = None;
            bar.show(&win, FIRST, 0, false);

            // What the program plays has a row, and the keyboard reaches it.
            use media::Command::*;
            let song = Playing {
                app: "player".into(),
                title: "Song".into(),
                commands: vec![Pause, Next],
                ..Default::default()
            };
            bar.player_ready(&win, AppKey::Manager, Some(song.clone()));
            assert_eq!(bar.popup.as_ref().unwrap().plays(), None);
            bar.player_ready(&win, AppKey::Files, Some(song.clone()));
            let popup = bar.popup.as_mut().unwrap();
            assert_eq!(popup.plays(), Some(&song));
            let (pause, next) = (preview::PLAYER + 1, preview::PLAYER + 2);
            assert_eq!(popup.tapped(next), Some(("player".into(), Next)));
            assert_eq!(popup.tapped(preview::PLAYER), None);
            let mut stop = || {
                popup.next_stop();
                popup.chosen()
            };
            let stops = [stop(), stop(), stop(), stop(), stop(), stop()];
            let around = [preview::CLOSE, pause, next, preview::CARD];
            assert_eq!((&stops[..4], stops[5]), (&around[..], pause));
            // The keyboard stays on the button while its sign changes, and has
            // a place when the row goes.
            let paused = Playing {
                commands: vec![Play, Next],
                ..song
            };
            bar.player_ready(&win, AppKey::Files, Some(paused));
            assert_eq!(bar.popup.as_ref().unwrap().chosen(), pause);
            bar.player_ready(&win, AppKey::Files, None);
            assert_eq!(bar.popup.as_ref().unwrap().chosen(), preview::CARD);
            bar.show(&win, FIRST, 0, false);
            assert!(bar.popup.is_some());

            bar.click(&win, preview::CLOSE)?;
            assert_eq!(settle(&mut bar, &mut tasks), 2);
            for second in [preview::CARD, preview::BODY, preview::CLOSE] {
                // On a busy computer the time of a double click is over by now.
                bar.last_cross.as_mut().unwrap().0 = Instant::now();
                bar.click(&win, second)?;
                assert_eq!(settle(&mut bar, &mut tasks), 2);
                assert!(bar.popup.is_some());
            }
            // A later click and a click beside it are new ones. The middle
            // button closes too, but only the card that it was pressed on.
            bar.last_cross.as_mut().unwrap().0 -= Duration::from_secs(9);
            bar.pointer(&win, preview::BODY + 1, WM_MBUTTONDOWN);
            bar.pointer(&win, preview::BODY, WM_MBUTTONUP);
            bar.pointer(&win, preview::BODY, WM_MBUTTONDOWN);
            bar.pointer(&win, preview::BODY + 1, WM_MOUSEMOVE);
            bar.pointer(&win, preview::BODY, WM_MOUSEMOVE);
            bar.pointer(&win, preview::BODY, WM_MBUTTONUP);
            assert_eq!(settle(&mut bar, &mut tasks), 2);
            bar.pointer(&win, preview::BODY, WM_MBUTTONDOWN);
            bar.pointer(&win, preview::CARD, WM_MBUTTONUP);
            assert_eq!(settle(&mut bar, &mut tasks), 1);
            bar.last_cross.as_mut().unwrap().1.x -= 50;
            bar.click(&win, preview::CARD)?;
            assert!(bar.popup.is_none() && bar.last_cross.is_none());
            assert_eq!(settle(&mut bar, &mut tasks), 1);
            unsafe { DestroyWindow(tasks[0].target.window().unwrap()) }
        })
    }

    #[test]
    fn update_is_deferred_during_press_and_stale_target_cannot_launch_another_window() -> Result<()>
    {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        let target = Target::capture(win.handle).unwrap();
        let task = Task {
            target,
            app: AppKey::Files,
            title: "Documents".into(),
            active: false,
        };
        bar.inventory.update(vec![task]);
        bar.layout(&win);
        assert_eq!(bar.target(FIRST), Some(target));
        bar.pointer(&win, FIRST, WM_MBUTTONDOWN);
        assert!(bar.middle.is_none());
        bar.pointer(&win, FIRST, WM_LBUTTONDOWN);
        bar.jobs.out.send(Reply::Inventory(Ok(vec![]))).unwrap();
        bar.ready(&win);
        assert_eq!(bar.target(FIRST), Some(target));
        let held = bar.held.take();
        bar.ready(&win);
        assert_eq!(bar.target(FIRST), None);
        assert!(bar.buttons[0].windows.is_empty());
        bar.held = held;
        assert!(!bar.accept_press(FIRST));
        assert!(!unsafe { IsWindowVisible(win.handle) }.as_bool());
        Ok(())
    }
}
