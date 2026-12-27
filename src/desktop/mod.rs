mod appearance;
mod catalog;
mod changes;
mod drag;
mod groups;
mod history;
mod label;
mod locations;
mod material;
mod motion;
mod names;
mod paint;
mod paths;
mod power;
mod results;
use crate::popup::{Head, Picture, Row};
use crate::surface;
mod source;
mod taskbar;
mod transfer;
mod view;
mod window;

use self::{
    view::*,
    window::{Event, WAKE, Window},
};
use new_win::{
    native::{
        shell::{self, Icon},
        tasks::{self, Surface},
    },
    start::{
        App,
        commands::Command,
        history::{History, Journal},
        menu::{Escape, Later, Menu, Slot, View, pixels},
        often, reminders,
        scope::Scope,
        search::Index,
        settings::{Language, Settings, Snapshot, Store},
    },
};
use std::{
    collections::{HashMap, HashSet},
    io,
    rc::Rc,
    sync::Arc,
    sync::mpsc::{self, Receiver, Sender},
};
use windows::{
    Win32::{
        Foundation::*,
        UI::{
            Controls::{EM_GETSEL, EM_SETSEL},
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
    core::{Error, Result},
};

/// The programs of Windows, and how often they were opened from here.
fn programs(store: Option<&Store>) -> Option<(Box<Index>, usize)> {
    let found = shell::scan().ok()?;
    let mut index = Index::new(found.apps);
    if let Some(store) = store {
        index.often = often::load(&store.0);
    }
    Some((Box::new(index), found.skipped))
}

/// Where the icon of an open window comes from. Our own windows have marks.
fn icon_id(task: &tasks::Task) -> Option<String> {
    match &task.app {
        tasks::AppKey::Image(path) => Some(path.to_str()?.into()),
        tasks::AppKey::App(id) => Some(id.clone()),
        _ => None,
    }
}

/// Opens Start, or only prepares it for the taskbar when `ahead`. Returns true
/// if this process had it on the screen.
pub fn open(settings: bool, ahead: bool) -> Result<bool> {
    let guard = tasks::Startup::enter(Surface::Start)?;
    let asked = std::time::Instant::now();
    while let Some(owner) = tasks::own_window(Surface::Start) {
        if ahead {
            return Ok(false);
        }
        if tasks::open_start(owner) {
            if settings {
                unsafe { PostMessageW(Some(owner), window::OPEN_SETTINGS, WPARAM(0), LPARAM(0)) }?;
            }
            return Ok(false);
        }
        // It is closing and may still write something.
        if asked.elapsed() > LEAVING {
            return Ok(false);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    crate::ink::prepare();
    let mut ui = Ui::new()?;
    drop(guard);
    ui.start_settings = settings;
    ui.first_icons();
    ui.refresh();
    ui.redraw()?;
    if ahead {
        ui.waiting = true;
        ui.follow_bar();
    } else {
        ui.appear();
    }
    ui.pump()?;
    Ok(!ui.waiting)
}

/// How long a new Start waits for the end of the one before it.
const LEAVING: std::time::Duration = std::time::Duration::from_secs(3);
const COPY_TIMER: usize = 11;
const ARRIVE: usize = 12;
/// Icons in memory, 4 KB each at 100 %.
const MOST_ICONS: usize = 96;
const MINUTE: usize = 13;
/// How long the window waits for its programs and their icons.
const ARRIVAL: std::time::Duration = std::time::Duration::from_millis(120);

enum Reply {
    /// The programs once more, for a Start that was prepared earlier.
    Programs(Option<(Box<Index>, usize)>),
    BarEnded,
    Associated(u64, shell::FileOpen),
    Names(Option<new_win::start::names::Index>),
    Path(paths::Response),
    Locations(Option<Arc<Scope>>, Notice),
    Picked(locations::Picked),
    Import(io::Result<new_win::start::settings::transfer::Config>),
    Export(io::Result<()>),
    Loaded(
        Option<(Store, Snapshot)>,
        Option<(Box<Index>, usize)>,
        Option<History>,
        Option<Arc<Scope>>,
    ),
    History(io::Result<History>, u16),
    Power(bool),
    Icons(u32, Vec<(String, Icon)>),
    /// Those of a page that is not open yet. Nothing waits for them.
    Ahead(u32, Vec<(String, Icon)>),
    Sources(Vec<(String, Option<shell::Source>)>),
    /// What is open now, for the search.
    Windows(Vec<tasks::Task>),
    Saved(changes::WriteResult, Notice),
    Taskbar(Notice),
    /// A pinned folder cannot be opened now.
    NoFolder,
    /// The user refused administrator rights.
    Declined,
    Launched {
        accepted: bool,
        history_failed: bool,
    },
}

#[derive(PartialEq)]
enum PressedTarget {
    HistoryEntry(String),
    ClearHistory(bool),
    EnableHistory(bool),
    Path(u64),
    Name(u64, new_win::start::names::Candidate),
    App(App),
    Group(u64),
    Command(Command),
    Window(tasks::Target),
    Site(String),
    Timer(new_win::start::menu::Later),
}

struct Ui {
    scan: names::Scan,
    paths: paths::Search,
    scope: Option<Arc<Scope>>,
    motion: motion::SearchMotion,
    catalog_input: catalog::CatalogInput,
    changes: changes::Changes,
    drag: drag::Drag,
    group: Option<groups::GroupPanel>,
    log: history::SearchLog,
    power: power::Power,
    editor: Option<appearance::Editor>,
    paused_editor: Option<appearance::Editor>,
    start_settings: bool,
    /// Everything is prepared, but nobody has opened Start yet.
    waiting: bool,
    /// It was drawn once while it was waiting.
    rehearsed: bool,
    /// The settings changed while Start was waiting.
    outdated: bool,
    /// The window has the keyboard but is not on the screen yet.
    arriving: bool,
    next_focus: Option<u16>,
    reopen_group: Option<u64>,
    window: Window,
    menu: Menu,
    snapshot: Snapshot,
    store: Option<Store>,
    notice: Notice,
    catalog_state: Notice,
    loading: bool,
    saving: bool,
    /// A change has just been handed over for writing.
    fresh: bool,
    launching: bool,
    closing: bool,
    composing: bool,
    pressed: Option<(u16, PressedTarget)>,
    context_press: Option<(u16, PressedTarget)>,
    /// The last press that a control has got, and its time.
    first_press: Option<(HWND, u32)>,
    /// The menu of a tile is open.
    veil: Option<u16>,
    search_origin: Option<PressedTarget>,
    wheel: i32,
    icons: HashMap<String, Rc<Icon>>,
    tried: HashSet<String>,
    icon_request: bool,
    /// The files of the programs that the search has found.
    sources: HashMap<String, Option<shell::Source>>,
    asked: HashSet<String>,
    generation: u32,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
}

impl Ui {
    fn new() -> Result<Self> {
        let mut window = Window::new()?;
        let layout = window.layout()?;
        let (tx, rx) = mpsc::channel();
        Ok(Self {
            scan: Default::default(),
            paths: Default::default(),
            scope: None,
            motion: Default::default(),
            changes: Default::default(),
            drag: Default::default(),
            catalog_input: Default::default(),
            group: None,
            log: Default::default(),
            power: Default::default(),
            editor: None,
            paused_editor: None,
            start_settings: false,
            waiting: false,
            rehearsed: false,
            outdated: false,
            arriving: false,
            next_focus: None,
            reopen_group: None,
            window,
            menu: Menu::new(layout, Settings::default()),
            snapshot: Snapshot::default(),
            store: None,
            notice: Notice::Idle,
            catalog_state: Notice::Idle,
            loading: false,
            saving: false,
            fresh: false,
            launching: false,
            closing: false,
            composing: false,
            pressed: None,
            context_press: None,
            first_press: None,
            veil: None,
            search_origin: None,
            wheel: 0,
            icons: HashMap::new(),
            tried: HashSet::new(),
            icon_request: false,
            sources: HashMap::new(),
            asked: HashSet::new(),
            generation: 0,
            tx,
            rx,
        })
    }

    /// The message is just a wake-up. Ownership stays in the channel, even
    /// when the window was already closed when the worker finished.
    fn worker(&self, task: impl FnOnce() -> Reply + Send + 'static) -> bool {
        let hwnd = self.window.handle.0 as usize;
        let out = self.tx.clone();
        std::thread::Builder::new()
            .name("new_win.start".into())
            .spawn(move || {
                if out.send(task()).is_ok() {
                    unsafe {
                        let _ =
                            PostMessageW(Some(HWND(hwnd as *mut _)), WAKE, WPARAM(0), LPARAM(0));
                    }
                }
            })
            .is_ok()
    }

    fn busy(&self) -> bool {
        self.loading || self.saving || self.launching || self.power.pending()
    }

    /// The icons of the first page do not wait for the list of all programs.
    fn first_icons(&mut self) {
        let (current, dpi) = (self.generation, self.window.dpi);
        let count = self.menu.layout.capacity(View::Home);
        self.icon_request = self.worker(move || {
            let data = shell::data_dir().ok().map(Store);
            let settings = data.and_then(|store| store.load().ok()).map(|s| s.settings);
            let icons = settings.and_then(|s| {
                let pins = s.pins.iter().take(count);
                let ids: Vec<_> = pins
                    .flat_map(|pin| pin.members().iter().take(2))
                    .map(|app| app.id.clone())
                    .collect();
                shell::icons(&ids, pixels(s.appearance.icon(), dpi)).ok()
            });
            Reply::Icons(current, icons.unwrap_or_default())
        });
    }

    /// A waiting Start ends with the taskbar, or brings back one that failed.
    fn follow_bar(&mut self) {
        let followed = tasks::bar_end().is_some_and(|end| {
            self.worker(move || {
                let failed = end();
                // After a failure nobody else gives the folders back.
                if tasks::own_window(tasks::Surface::Bar).is_none() {
                    let _ = new_win::native::folders::release();
                    if failed {
                        let _ = crate::workspace::spawn_component("--taskbar", None);
                    }
                }
                Reply::BarEnded
            })
        });
        self.closing |= !followed;
    }

    /// Takes the keyboard. `arrive` puts the window on the screen.
    fn appear(&mut self) {
        self.waiting = false;
        // A pointer that only lies there marks nothing.
        self.window.pause_hover();
        self.window.show();
        tasks::call_bar();
        // A slow disk must not keep the window away for long.
        let wait = ARRIVAL.as_millis() as u32;
        self.arriving = unsafe { SetTimer(Some(self.window.handle), ARRIVE, wait, None) } != 0;
        if !self.arriving {
            self.window.uncover();
        }
        self.worker(|| Reply::Windows(tasks::snapshot().unwrap_or_default()));
    }

    /// Puts the window on the screen once everything in it is there.
    fn arrive(&mut self, late: bool) {
        let ready = !(self.loading || self.icon_request);
        if self.waiting && ready && !std::mem::replace(&mut self.rehearsed, true) {
            self.window.rehearse();
        }
        if self.arriving && (late || self.closing || ready) {
            self.arriving = false;
            unsafe {
                let _ = KillTimer(Some(self.window.handle), ARRIVE);
            }
            if !self.closing {
                self.window.uncover();
            }
        }
    }

    fn refresh(&mut self) {
        if self.busy() {
            return;
        }
        self.loading = self.worker(|| {
            let data = shell::data_dir()
                .ok()
                .map(Store)
                .and_then(|store| store.load().ok().map(|s| (store, s)));
            let apps = programs(data.as_ref().map(|(store, _)| store));
            let log = data
                .as_ref()
                .and_then(|(store, _)| Journal(store.0.clone()).load().ok());
            let scope = data.as_ref().and_then(|(store, _)| locations::load(store));
            Reply::Loaded(data, apps, log, scope)
        });
        self.notice = if self.loading {
            Notice::Loading
        } else {
            Notice::LoadFailed
        };
    }

    fn save(&mut self, next: Settings, success: Notice) {
        let settings = next.clone();
        self.save_with(next, success, move |store, initial| {
            store.save_start(initial, &settings)
        });
    }

    fn save_with(
        &mut self,
        next: Settings,
        success: Notice,
        write: impl FnOnce(&Store, &Snapshot) -> io::Result<Snapshot> + Send + 'static,
    ) {
        if self.busy() {
            return;
        }
        let Some(store) = self.store.clone() else {
            self.notice = Notice::NoAccess;
            return;
        };
        let initial = self.snapshot.clone();
        self.saving = self.worker(move || {
            let result = write(&store, &initial);
            if success == Notice::Imported && !cfg!(test) {
                new_win::native::tasks::notify_pins();
            }
            if result.is_ok()
                && !cfg!(test)
                && (initial.settings.language != next.language
                    || initial.settings.appearance.accent != next.appearance.accent
                    || initial.settings.appearance.glass != next.appearance.glass
                    || initial.settings.taskbar != next.taskbar)
            {
                new_win::native::tasks::notify_settings();
            }
            Reply::Saved(result.map_err(|e| (e, next)), success)
        });
        self.fresh = self.saving;
        self.notice = if self.saving {
            Notice::Saving
        } else {
            Notice::SaveFailed
        };
    }

    fn launch(&mut self, app: App) {
        if self.busy() {
            return;
        }
        let ticket = self
            .log
            .data
            .as_ref()
            .and_then(|log| log.ticket(self.menu.query(), &app, self.log.typed))
            .zip(self.store.as_ref().map(|store| Journal(store.0.clone())));
        let store = self.store.clone();
        self.submit_launch(move || {
            let success = shell::launch(&app).is_ok();
            if !success && app.folder().is_some() {
                return Reply::NoFolder;
            }
            if success && let Some(store) = store {
                // The program is open, only its place in the next search is not.
                let _ = often::record(&store.0, &app);
            }
            let history_failed =
                success && ticket.is_some_and(|(ticket, journal)| journal.record(ticket).is_err());
            Reply::Launched {
                accepted: success,
                history_failed,
            }
        });
    }

    fn submit_launch(&mut self, job: impl FnOnce() -> Reply + Send + 'static) {
        if self.busy() {
            return;
        }
        self.launching = self.worker(job);
        self.notice = if self.launching {
            Notice::Launching
        } else {
            Notice::LaunchFailed
        };
    }

    fn perform(&mut self, action: impl FnOnce() -> bool + Send + 'static) {
        self.submit_launch(move || Reply::Launched {
            accepted: action(),
            history_failed: false,
        });
    }

    fn run(&mut self, cmd: Command) {
        match cmd {
            Command::Lock
            | Command::Sleep
            | Command::SignOut
            | Command::ShutDown
            | Command::Restart => self.ask_power(cmd),
            _ => self.perform(move || shell::run_command(cmd)),
        }
    }

    /// To the window or the site of this result, or starts its timer, or keeps
    /// what somebody wants to be reminded of.
    fn go(&mut self, id: u16) {
        // No test opens the browser, takes the keyboard from somebody or rings.
        match self.slot_for(id) {
            Some(Slot::Window(task, _)) => {
                let target = task.target;
                self.perform(move || cfg!(test) || target.activate(false));
            }
            Some(Slot::Site(site)) => {
                let site = site.clone();
                self.perform(move || cfg!(test) || shell::open_uri(site.url()).is_ok());
            }
            Some(Slot::Timer(Later::Timer(asked))) => {
                let asked = asked.clone();
                self.perform(move || {
                    let seconds = asked.length.seconds(new_win::native::clock::second());
                    cfg!(test) || tasks::start_timer(seconds, &asked.name)
                });
            }
            Some(Slot::Timer(Later::Reminder(one))) => {
                let one = one.clone();
                let store = self.store.as_ref().map(|store| store.0.clone());
                self.perform(move || {
                    // Without a bar nobody would show it.
                    if !cfg!(test) && tasks::own_window(Surface::Bar).is_none() {
                        return false;
                    }
                    let kept = store.is_some_and(|folder| {
                        let file = reminders::Store::new(folder);
                        let all = file.change(|all| all.add(one.clone()));
                        all.is_ok_and(|all| all.iter().any(|other| *other == one))
                    });
                    if kept && !cfg!(test) {
                        tasks::notify_reminders();
                    }
                    kept
                });
            }
            _ => {}
        }
    }

    /// Sends the text to the engine of the last time, or asks for one.
    fn search_web(&mut self, choose: bool) {
        use new_win::start::web::{Engine, WebSearch};
        if self.menu.view() != View::Results || self.busy() || self.composing {
            return;
        }
        let uk = self.menu.settings.language == Language::Ukrainian;
        let last = self.menu.settings.web;
        let engine = if let Some(engine) = last.filter(|_| !choose) {
            engine
        } else {
            let rows = Engine::ALL.iter().enumerate().map(|(i, &engine)| Row {
                checked: last == Some(engine),
                ..Row::command(i + 1, engine.name(), "")
            });
            let Ok(choice @ 1..=3) = self.window.menu(WEB, rows.collect()) else {
                return;
            };
            Engine::ALL[(choice - 1) as usize]
        };
        let query = self.window.text(EDIT);
        if query != self.menu.query() {
            return;
        }
        let request = WebSearch::new(engine, &query, self.log.multiline, || {
            let title = if uk {
                "Передати текст у браузер?"
            } else {
                "Send this text to the browser?"
            };
            let engine = engine.name();
            let body = if uk {
                format!(
                    "Запит може містити особисті дані. Пошуковик {engine} отримає цей текст\n\n«{query}»"
                )
            } else {
                format!(
                    "This query may include private information. {engine} will receive this text\n\n“{query}”"
                )
            };
            let action = if uk { "Передати" } else { "Send" };
            self.window.confirm(uk, title, &body, action)
        });
        let Some(request) = request else {
            return;
        };
        let store = self.store.clone().filter(|_| last != Some(engine));
        let snapshot = self.snapshot.clone();
        self.perform(move || {
            // No test opens the browser.
            let sent = cfg!(test) || shell::search_web(&request).is_ok();
            if sent && let Some(store) = store {
                let next = Settings {
                    web: Some(engine),
                    ..snapshot.settings.clone()
                };
                // The search itself went well. Start only asks again next time.
                let _ = store.save_start(&snapshot, &next);
            }
            sent
        });
    }

    /// Asks for every icon again. The old ones stay on show until then.
    fn renew_icons(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.tried.clear();
    }

    fn request_icons(&mut self) {
        if self.icon_request || self.loading || self.closing {
            return;
        }
        let menu = self
            .editor
            .as_ref()
            .and_then(|e| e.preview.as_ref())
            .unwrap_or(&self.menu);
        if self.editor.as_ref().is_some_and(|e| e.preview.is_none()) {
            return;
        }
        let mut ids = Vec::new();
        for i in 0..menu.visible() {
            if let Some(Slot::Window(task, _)) = menu.slot(i)
                && let Some(id) = icon_id(task)
                && self.tried.insert(id.clone())
            {
                ids.push(id);
            }
        }
        let mut queue = |app: &App| {
            // A command has its glyph.
            let wanted = menu.catalog().available(app) && app.command().is_none();
            if wanted && self.tried.insert(app.id.clone()) {
                ids.push(app.id.clone());
            }
        };
        if let Some(Slot::App { app, .. }) = menu.selected() {
            queue(app)
        }
        for i in 0..menu.visible() {
            match menu.slot(i) {
                // Also what the opened group shows first.
                Some(Slot::Group(g)) => g.members.iter().take(8).for_each(&mut queue),
                Some(Slot::App {
                    app,
                    available: true,
                    ..
                }) => queue(app),
                _ => {}
            }
        }
        if let Some(panel) = &self.group {
            panel.visible(&self.menu).into_iter().for_each(&mut queue);
        }
        let ahead = ids.is_empty() && !self.arriving && !self.waiting && self.editor.is_none();
        if ahead {
            let wanted = |app: &&App| app.command().is_none() && self.tried.insert(app.id.clone());
            ids.extend(menu.ahead().filter(wanted).map(|app| app.id.clone()));
        }
        if !ids.is_empty() {
            let n = pixels(menu.settings.appearance.icon(), self.window.dpi);
            let current = self.generation;
            let icons = move || shell::icons(&ids, n).unwrap_or_default();
            if ahead {
                self.worker(move || Reply::Ahead(current, icons()));
            } else {
                self.icon_request = self.worker(move || Reply::Icons(current, icons()));
            }
        }
    }

    fn receive(&mut self, response: Reply) {
        match response {
            Reply::Associated(revision, outcome) => self.associated(revision, outcome),
            Reply::Names(index) => self.receive_names(index),
            Reply::Sources(found) => self.sources.extend(found),
            Reply::Windows(open) => self.update_targets(|ui| ui.menu.replace_windows(open)),
            Reply::Path(reply) => self.receive_path(reply),
            Reply::Picked(picked) => self.picked(picked),
            Reply::Import(result) => self.imported(result),
            Reply::Export(result) => self.exported(result),
            Reply::Power(accepted) => self.power_done(accepted),
            Reply::History(result, focus) => self.log_saved(result, focus),
            Reply::Locations(scope, notice) => {
                self.saving = false;
                self.replace_scope(scope);
                self.notice = notice;
            }
            Reply::Taskbar(notice) => {
                self.saving = false;
                self.notice = notice;
            }
            Reply::Loaded(data, apps, log, scope) => {
                self.log.data = log;
                self.log.typed = false;
                self.loading = false;
                // The first icons are on their way, see `first_icons`.
                if self.store.is_some() {
                    self.renew_icons();
                }
                let (index, state) = match apps {
                    None => (Index::default(), Notice::LoadFailed),
                    Some((apps, 0)) => (*apps, Notice::Idle),
                    Some((apps, _)) => (*apps, Notice::Partial),
                };
                self.context_press = None;
                self.update_targets(|ui| {
                    ui.menu.replace_catalog(index);
                    ui.catalog_state = state;
                    ui.notice = state;
                    if let Some((store, snapshot)) = data {
                        if snapshot.damaged {
                            ui.notice = Notice::Damaged;
                        } else if snapshot.recovered {
                            ui.notice = Notice::Recovered;
                        }
                        ui.changes.loaded(&ui.menu.settings, &snapshot.settings);
                        ui.menu.change_settings(snapshot.settings.clone());
                        ui.snapshot = snapshot;
                        ui.store = Some(store);
                    } else {
                        ui.store = None;
                        ui.notice = Notice::NoAccess;
                    }
                    ui.replace_scope(scope);
                });
                if std::mem::take(&mut self.start_settings) && !self.closing {
                    self.open_editor();
                }
            }
            Reply::Programs(found) => {
                let Some((index, skipped)) = found.filter(|_| !self.busy()) else {
                    return;
                };
                if index.same(self.menu.catalog()) {
                    self.menu.renew_catalog(*index);
                } else {
                    self.update_targets(|ui| {
                        ui.menu.replace_catalog(*index);
                        ui.catalog_state = if skipped == 0 {
                            Notice::Idle
                        } else {
                            Notice::Partial
                        };
                    });
                }
            }
            Reply::BarEnded => {
                if self.waiting {
                    self.follow_bar();
                }
            }
            Reply::Ahead(generation, icons) => {
                let asked = self.icon_request;
                self.receive(Reply::Icons(generation, icons));
                self.icon_request = asked;
            }
            Reply::Icons(generation, icons) => {
                self.icon_request = false;
                if generation == self.generation {
                    let new = icons.iter().filter(|i| !self.icons.contains_key(&i.0));
                    if self.icons.len() + new.count() > MOST_ICONS {
                        // Those on the page stay, or they would go for a moment.
                        // So do those of the first page: a step leads back to it.
                        let home = self.menu.layout.capacity(View::Home);
                        let pins = self.menu.settings.pins.iter().take(home);
                        let pins = pins.flat_map(|pin| pin.members().iter().take(8));
                        let shown: HashSet<_> = (0..self.menu.visible())
                            .filter_map(|i| match self.menu.slot(i)? {
                                Slot::App { app, .. } => Some(vec![app.id.clone()]),
                                Slot::Group(g) => {
                                    Some(g.members.iter().map(|a| a.id.clone()).collect())
                                }
                                _ => None,
                            })
                            .flatten()
                            .chain(pins.map(|app| app.id.clone()))
                            .collect();
                        self.icons.retain(|id, _| shown.contains(id));
                        self.tried.retain(|id| shown.contains(id));
                    }
                    for (id, icon) in icons {
                        self.tried.insert(id.clone());
                        self.icons.insert(id, Rc::new(icon));
                    }
                }
            }
            Reply::Saved(result, notice) => self.saved(result, notice),
            Reply::NoFolder => {
                self.launching = false;
                self.notice = Notice::FolderMissing;
            }
            Reply::Declined => {
                self.window.hold(false);
                let front = unsafe { GetForegroundWindow() };
                self.declined(front.is_invalid() || front == self.window.handle);
            }
            Reply::Launched {
                accepted,
                history_failed,
            } => {
                self.launching = false;
                self.window.hold(false);
                if history_failed {
                    self.log.data = None;
                    self.notice = Notice::OpenedWithoutHistory;
                } else if accepted {
                    self.closing = true;
                } else {
                    self.notice = Notice::LaunchFailed;
                }
            }
        }
    }

    fn redraw(&mut self) -> Result<()> {
        self.redraw_at(std::time::Instant::now())
    }

    fn redraw_at(&mut self, now: std::time::Instant) -> Result<()> {
        if self.closing {
            self.finish_resize();
            return Ok(());
        }
        if std::mem::take(&mut self.fresh) {
            // Mostly it is written at once. Then the next picture shows the
            // change and not first the old state with a note.
            let until = now + std::time::Duration::from_millis(100);
            let left = || until.saturating_duration_since(std::time::Instant::now());
            while self.saving
                && let Ok(reply) = self.rx.recv_timeout(left())
            {
                self.receive(reply);
            }
        }
        self.request_icons();
        self.request_sources();
        let active = self
            .editor
            .as_ref()
            .and_then(|e| e.preview.as_ref())
            .unwrap_or(&self.menu);
        let mut frame = Frame::build(active, self.window.dpi, self.notice, &self.icons);
        if active.runs() {
            let left = 60 - new_win::native::clock::second() % 60;
            unsafe { SetTimer(Some(self.window.handle), MINUTE, left * 1000, None) };
        }
        if active.path_query().is_some() {
            self.paths.render(&mut frame, active);
        }
        self.place_source(&mut frame);
        frame.late = self.icon_request;
        if let Some(editor) = &self.editor {
            editor.render(
                &mut frame,
                &self.menu,
                &self.search_words(),
                self.notice,
                self.busy(),
                self.window.effects,
            );
        }
        if let Some(group) = &self.group {
            group.render(&mut frame, &self.menu, &self.icons);
        }
        self.log
            .render(&mut frame, self.editor_language() == Language::Ukrainian);
        if self.power.open() {
            self.power.render(
                &mut frame,
                self.menu.settings.language == Language::Ukrainian,
            );
        }
        if self.drag.active() {
            self.drag.visual(&self.menu, &mut frame)
        } else {
            self.render_toast(&mut frame);
        }
        self.resize_search(&mut frame, now);
        frame.veil = self.veil;
        crate::surface::whole::hold(|| self.change(frame))?;
        self.window.present();
        if !self.drag.active() {
            self.window.end_ghost();
        }
        Ok(())
    }

    /// Moves the controls and the focus. Nothing of it is drawn yet.
    fn change(&mut self, frame: Frame) -> Result<()> {
        self.window.render(frame)?;
        if let Some(id) = self.next_focus.take() {
            let target = if id == PANEL || self.window.order.contains(&id) {
                id
            } else {
                EDIT
            };
            self.window.focus(target);
            if target == INPUT {
                unsafe {
                    SendMessageW(
                        self.window.child(INPUT),
                        EM_SETSEL,
                        Some(WPARAM(0)),
                        Some(LPARAM(-1)),
                    );
                }
            }
        }
        Ok(())
    }

    fn reset_notice(&mut self) {
        if !self.busy() {
            self.notice = if self.store.is_none() {
                Notice::NoAccess
            } else {
                self.catalog_state
            };
        }
    }

    fn back(&mut self) {
        if self.menu.details() {
            self.leave_actions();
            return;
        }
        match self.menu.escape() {
            Escape::Close => self.closing = true,
            Escape::Clear => {
                self.window.clear();
                // Otherwise the old results are drawn once more without their query.
                self.sync_query();
            }
            Escape::Back => {
                self.menu.toggle_catalog();
                self.window.focus(EDIT);
                self.reset_notice();
            }
        }
    }

    /// The side button of the mouse. Unlike Escape it neither closes Start nor
    /// clears the search.
    fn step_back(&mut self) {
        if self.power.open() {
            self.power_back();
        } else if self.log.open {
            self.history_action(DISMISS);
        } else if self.editor.is_some() {
            self.editor_action(ALL);
        } else if self.group.is_some() {
            self.group_back();
        } else if self.menu.details() || self.menu.escape() == Escape::Back {
            self.back();
        }
    }

    fn slot_for(&self, id: u16) -> Option<Slot<'_>> {
        let index = match id {
            // It is about the best match, whichever row is selected.
            ALTERNATIVE => return self.menu.slot(0),
            PRIMARY..=MORE_ACTIONS => return self.menu.selected(),
            FIRST..SORT => id - FIRST,
            PIN..POWER => id - PIN,
            _ => return None,
        };
        self.menu.slot(index as usize)
    }

    fn activation(&self, id: u16) -> Option<PressedTarget> {
        if self.log.open {
            return self.log.target(id);
        }
        if let Some(target) = self.path_target(id) {
            return Some(target);
        }
        if (ITEM..LIMIT).contains(&id)
            && let Some(panel) = &self.group
        {
            let app = panel
                .visible(&self.menu)
                .get(usize::from(id - ITEM))
                .copied()?;
            return Some(PressedTarget::App(app.clone()));
        }
        Some(match self.slot_for(id)? {
            Slot::App { app, .. } => PressedTarget::App(app.clone()),
            Slot::Group(g) => PressedTarget::Group(g.id),
            Slot::Command(cmd, _) => PressedTarget::Command(cmd),
            Slot::Name(candidate) => PressedTarget::Name(self.paths.revision(), candidate.clone()),
            Slot::Window(task, _) => PressedTarget::Window(task.target),
            Slot::Site(site) => PressedTarget::Site(site.url().into()),
            Slot::Timer(asked) => PressedTarget::Timer(asked.clone()),
        })
    }

    fn target(&self, id: u16) -> Option<App> {
        self.slot_for(id)?.app().cloned()
    }

    fn context_matches(&mut self, id: u16) -> bool {
        self.context_press
            .take()
            .is_some_and(|(old, target)| old == id && self.activation(id).as_ref() == Some(&target))
    }

    fn pin(&mut self, app: &App) {
        let is_pin = self.menu.settings.pin_index(app).is_some();
        let notice = if is_pin {
            Notice::Unpinned
        } else {
            Notice::Pinned
        };
        self.save(self.menu.settings.toggled(app), notice);
    }

    fn copy_answer(&mut self, number_only: bool) {
        let Some(Ok(answer)) = self.menu.calculation() else {
            return;
        };
        let text = if number_only {
            &answer.number
        } else {
            &answer.with_unit
        };
        self.copy_result(crate::clipboard::copy(self.window.handle, text).is_ok());
    }

    fn copy_result(&mut self, copied: bool) {
        self.notice = if copied {
            unsafe {
                SetTimer(Some(self.window.handle), COPY_TIMER, 1500, None);
            }
            Notice::Copied
        } else {
            Notice::CopyFailed
        };
    }

    fn act(&mut self, id: u16) {
        if self.drag.active() || !self.window.order.contains(&id) {
            return;
        }
        if self.power.open() {
            if self.power.release(id) {
                self.power_action(id);
            }
            return;
        }
        if self.log.open {
            if id > PANEL {
                self.history_action(id)
            } else {
                self.close_history()
            }
            return;
        }
        if self.editor.is_some() {
            self.editor_action(id);
            return;
        }
        if id == UNDO {
            self.undo_pins();
            return;
        }
        if id > PANEL {
            self.group_action(id);
            return;
        }
        if let Some(open) = self.group.take()
            && open.source == id
        {
            self.next_focus = Some(id);
            return;
        }
        if self.answer_tool(id) || self.path_action(id) || self.result_action(id) {
            return;
        }
        match self.slot_for(id) {
            Some(Slot::Command(cmd, _)) => return self.run(cmd),
            Some(Slot::Window(..) | Slot::Site(_) | Slot::Timer(_)) => return self.go(id),
            _ => {}
        }
        if self.group_for(id).is_some() {
            self.open_group(id);
            return;
        }
        match id {
            CLOSE => self.closing = true,
            POWER => self.open_power(),
            APPEARANCE => self.open_editor(),
            SORT => self.sort_catalog(),
            WEB => self.search_web(false),
            PAGE => self.choose_page(),
            TRACK => {
                self.page(1);
            }
            COPY | COPY_NUMBER => self.copy_answer(id == COPY_NUMBER),
            CLEAR => self.window.clear(),
            MY_FILES => self.search_my_files(),
            ALL if self.menu.view() == View::Results => self.window.clear(),
            ALL => {
                self.window.clear();
                self.menu.toggle_catalog();
                self.catalog_input = Default::default();
                self.reset_notice();
            }
            PREV | NEXT => {
                self.page(if id == NEXT { 1 } else { -1 });
            }
            _ => {
                if let Some(app) = self.target(id) {
                    if id >= PIN {
                        self.pin(&app);
                    } else if self
                        .menu
                        .slot((id - FIRST) as usize)
                        .is_some_and(|s| s.available())
                    {
                        self.launch(app);
                    } else if !self.loading {
                        self.notice = Notice::Unavailable;
                    }
                }
            }
        }
    }

    fn context(&mut self, id: u16) -> Result<()> {
        if self.busy() {
            return Ok(());
        }
        if self.power.open() {
            self.power_back();
            return Ok(());
        }
        if self.log.open {
            self.close_history();
            return Ok(());
        }
        if self.editor.is_some() {
            return Ok(());
        }
        if matches!(id, 0 | ALL | UNDO) && self.group.is_none() {
            return self.change_context(id);
        }
        if id == EDIT {
            return self.editor_context();
        }
        if id == WEB {
            self.search_web(true);
            return Ok(());
        }
        if self.group_for(id).is_some() || id >= ITEM {
            return self.group_context(id);
        }
        if self.group.is_some() {
            self.close_group();
        }
        if !(FIRST..SORT).contains(&id) {
            return Ok(());
        }
        if matches!(
            self.slot_for(id),
            Some(Slot::Name(_) | Slot::Window(..) | Slot::Site(_) | Slot::Timer(_))
        ) {
            self.choose_result(usize::from(id - FIRST), true);
            return Ok(());
        }
        if let Some(Slot::Command(cmd, _)) = self.slot_for(id) {
            let uk = self.menu.settings.language == Language::Ukrainian;
            let action = match (cmd, uk) {
                (Command::Winver, true) => "Виконати winver.exe",
                (Command::Winver, false) => "Run winver.exe",
                (Command::Lock | Command::Sleep, _) => cmd.name(self.menu.settings.language),
                (Command::SignOut, true) => "Вийти…",
                (Command::SignOut, false) => "Sign out…",
                (Command::ShutDown, true) => "Завершити роботу…",
                (Command::ShutDown, false) => "Shut down…",
                (Command::Restart, true) => "Перезавантажити…",
                (Command::Restart, false) => "Restart…",
                (_, true) => "Відкрити",
                (_, false) => "Open",
            };
            let mut items = vec![(1, action)];
            let app = App::for_command(cmd);
            if let Some(app) = &app {
                let pinned = self.menu.settings.pin_index(app).is_some();
                items.push((
                    2,
                    match (pinned, uk) {
                        (true, true) => "Відкріпити від меню «Пуск»",
                        (true, false) => "Unpin from Start",
                        (false, true) => "Закріпити в меню «Пуск»",
                        (false, false) => "Pin to Start",
                    },
                ));
            }
            match (self.window.popup(id, &items)?, app) {
                (1, _) => self.run(cmd),
                (2, Some(app)) => self.pin(&app),
                _ => {}
            }
            return Ok(());
        }
        let Some(app) = self.target(id) else {
            return Ok(());
        };
        let index = self.menu.settings.pin_index(&app);
        let uk = self.menu.settings.language == Language::Ukrainian;
        let tr = |en, local| if uk { local } else { en };
        let source = shell::source(&app);
        let taskbar = self.taskbar_command(&app);
        let mut rows = self.menu_head(&app);
        if self.menu.view() == View::Results {
            rows.push(Row::command(7, tr("Actions…", "Дії…"), "\u{e712}"));
        }
        let slot = self.menu.slot((id - FIRST) as usize);
        if slot.is_some_and(|s| s.available()) {
            rows.push(Row::command(1, tr("Open", "Відкрити"), "\u{ecaa}"));
        }
        rows.extend(self.source_rows(source.as_ref()));
        rows.push(Row::line());
        let groups = self.menu.settings.pins.iter().filter_map(|pin| pin.group());
        let destinations: Vec<_> = groups
            .filter(|g| !g.members.iter().any(|v| v.id == app.id))
            .map(|g| (g.id, g.name.clone()))
            .collect();
        let known = destinations.iter().enumerate().take(1000);
        let mut sub: Vec<_> = known
            .map(|(i, (_, name))| Row::command(100 + i, name, "\u{e8b7}"))
            .collect();
        let home = self.menu.view() == View::Home && index.is_some();
        if home {
            sub.push(Row::line());
            sub.push(Row::command(5, tr("New group…", "Нова група…"), "\u{e710}"));
        }
        if !sub.is_empty() {
            let label = tr("Move to a group", "Перемістити до групи");
            rows.push(Row {
                sub,
                ..Row::command(0, label, "\u{e8f4}")
            });
        }
        if home {
            rows.push(Row::command(6, tr("Move…", "Перемістити…"), "\u{e7c2}"));
        }
        if let Some(i) = index
            && self.menu.settings.pins[i].group().is_none()
        {
            if i > 0 {
                let label = tr("Move earlier", "Перемістити раніше");
                rows.push(Row::command(3, label, "\u{e72b}"));
            }
            if i + 1 < self.menu.settings.pins.len() {
                let label = tr("Move later", "Перемістити далі");
                rows.push(Row::command(4, label, "\u{e72a}"));
            }
        }
        rows.extend(taskbar.map(|(add, label)| {
            let mark = if add { "\u{e718}" } else { "\u{e77a}" };
            Row::command(8, label, mark)
        }));
        rows.push(if index.is_some() {
            let label = tr("Unpin from Start", "Відкріпити від меню «Пуск»");
            Row::command(2, label, "\u{e77a}")
        } else {
            let label = tr("Pin to Start", "Закріпити в меню «Пуск»");
            Row::command(2, label, "\u{e718}")
        });
        let removal = source::removal(&app, source.as_ref());
        rows.extend(self.removal_rows(removal.as_ref()));
        let choice = self.tile_menu(id, rows)?;
        if let Some(removal) = removal.filter(|_| choice as u16 == source::REMOVAL) {
            self.remove_program(removal);
            return Ok(());
        }
        if self.source_command(choice as u16, &app, source) {
            return Ok(());
        }
        match choice {
            1 => self.launch(app),
            2 => self.pin(&app),
            5 => self.new_group(id, &app),
            6 => self.begin_move(id),
            7 => self.choose_result((id - FIRST) as usize, true),
            8 => {
                if let Some((add, _)) = taskbar {
                    self.change_taskbar(app, add);
                }
            }
            choice if choice >= 100 => {
                if let Some((key, _)) = destinations.get((choice - 100) as usize)
                    && let Some(next) = self.menu.settings.add_to(*key, &[app])
                {
                    self.save(next, Notice::Moved);
                }
            }
            key @ (3 | 4) => {
                if let Some(next) = self
                    .menu
                    .settings
                    .reordered(&app, if key == 3 { -1 } else { 1 })
                {
                    self.save(next, Notice::Moved);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Shows the menu of a tile over the darkened rest.
    fn tile_menu(&mut self, id: u16, rows: Vec<Row>) -> Result<i32> {
        self.veil = Some(id);
        let shown = self.redraw();
        let choice = shown.and_then(|_| self.window.menu(id, rows));
        self.veil = None;
        choice
    }

    /// The icon and the name of the program that a menu is for.
    fn menu_head(&self, app: &App) -> Vec<Row> {
        let icon = self.icons.get(&app.id).cloned();
        let head = icon.map(|icon| Head {
            note: String::new(),
            picture: Picture::Icon(icon),
        });
        let name = Row {
            title: head.is_none(),
            head,
            ..Row::command(0, app.label(self.menu.settings.language), "")
        };
        let name = Row {
            enabled: false,
            ..name
        };
        vec![name, Row::line()]
    }

    fn page(&mut self, delta: isize) -> bool {
        if !self.menu.turn(delta) {
            return false;
        }
        self.page_changed();
        true
    }

    /// The first or the last item of the whole list, on any page.
    fn list_edge(&mut self, last: bool, id: u16) -> bool {
        let list = self.group.is_none() && self.menu.view() != View::Results;
        if !list || !(FIRST..SORT).contains(&id) {
            return false;
        }
        self.page(if last { isize::MAX } else { isize::MIN });
        let item = if last {
            self.menu.visible().saturating_sub(1)
        } else {
            0
        };
        self.next_focus = Some(FIRST + item as u16);
        true
    }

    fn page_changed(&mut self) {
        // The same native buttons now belong to different items. Action buttons
        // in the details column still belong to the selected result.
        let focus = self.next_focus.unwrap_or_else(|| self.window.focus_id());
        if matches!(focus, FIRST..SORT | PIN..POWER) {
            self.next_focus = Some(EDIT);
        }
        self.catalog_input.anchor = 0;
        self.reset_notice();
    }

    fn resize_menu(&mut self, layout: new_win::start::menu::Layout) {
        self.update_targets(|ui| ui.menu.resize(layout));
    }

    /// From the field the arrows lead to «Copy» and to the rows below.
    fn answer_step(&self, key: VIRTUAL_KEY, id: u16) -> u16 {
        let mut list = vec![EDIT, COPY, COPY_NUMBER, SECONDARY, RELATED];
        list.retain(|id| self.window.order.contains(id));
        let at = list.iter().position(|v| *v == id).unwrap_or(0);
        let back = matches!(key, VK_UP | VK_LEFT) && at > 0;
        let next = if back { at - 1 } else { at + 1 };
        list.get(next).copied().unwrap_or(EDIT)
    }

    fn navigate(&self, key: VIRTUAL_KEY, id: u16) {
        if self.menu.calculation().is_some_and(|answer| answer.is_ok()) {
            self.window.focus(self.answer_step(key, id));
            return;
        }
        let len = self.menu.visible();
        if len == 0 {
            self.window.focus(if id == EDIT { ALL } else { EDIT });
            return;
        }
        let cols = self.menu.layout.columns;
        let Some(index) = (FIRST..SORT).contains(&id).then(|| usize::from(id - FIRST)) else {
            let next = match (key, id) {
                (VK_LEFT, PIN..POWER) => id - PIN + FIRST,
                (VK_UP, _) => FIRST + len as u16 - 1,
                _ => FIRST,
            };
            self.window.focus(next);
            return;
        };
        let next = match key {
            VK_UP if index >= cols => id - cols as u16,
            VK_UP => EDIT,
            VK_DOWN if index / cols + 1 < len.div_ceil(cols) => {
                FIRST + (index + cols).min(len - 1) as u16
            }
            VK_DOWN => ALL,
            VK_LEFT if !index.is_multiple_of(cols) => id - 1,
            VK_RIGHT if !(index + 1).is_multiple_of(cols) && index + 1 < len => id + 1,
            VK_HOME => FIRST + (index / cols * cols) as u16,
            VK_END => FIRST + ((index / cols + 1) * cols).min(len) as u16 - 1,
            _ => id,
        };
        self.window.focus(next);
    }

    fn key(&mut self, msg: &MSG) -> Result<bool> {
        let key = VIRTUAL_KEY(msg.wParam.0 as u16);
        let repeat = msg.lParam.0 & (1 << 30) != 0;
        let id = self.window.focus_id();
        let held = |key: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(key.0)) < 0 };
        if self.composing || held(VK_MENU) {
            return Ok(false);
        }
        if self.power.open() {
            if repeat && matches!(key, VK_ESCAPE | VK_RETURN | VK_SPACE) {
                return Ok(true);
            }
            return self.power_key(key, id, held(VK_SHIFT));
        }
        if self.log.open {
            if repeat && matches!(key, VK_ESCAPE | VK_RETURN | VK_SPACE) {
                return Ok(true);
            }
            return self.history_key(key, id, held(VK_SHIFT));
        }
        if self.editor.is_some() {
            if repeat && matches!(key, VK_ESCAPE | VK_RETURN | VK_SPACE) {
                return Ok(true);
            }
            return self.editor_key(key, id, held(VK_SHIFT));
        }
        if id == EDIT && ((held(VK_CONTROL) && key == VK_V) || (held(VK_SHIFT) && key == VK_INSERT))
        {
            if !repeat {
                self.paste_search();
                self.redraw()?;
            }
            return Ok(true);
        }
        if held(VK_CONTROL) {
            if key == VK_Z && id != EDIT && id != INPUT && self.group.is_none() {
                if !repeat {
                    self.undo_pins();
                    self.redraw()?;
                }
                return Ok(true);
            }
            if key == VK_C
                && self.group.is_none()
                && self.menu.calculation().is_some_and(|answer| answer.is_ok())
            {
                if id == EDIT {
                    // The edit is bounded at 512 UTF-16 code units, so both offsets fit.
                    let selection =
                        unsafe { SendMessageW(self.window.child(EDIT), EM_GETSEL, None, None) }.0
                            as u32;
                    if selection & 0xffff != selection >> 16 {
                        return Ok(false);
                    }
                }
                if !repeat {
                    self.copy_answer(id == COPY_NUMBER);
                    self.redraw()?;
                }
                return Ok(true);
            }
            if key == VK_A && (id == EDIT || id == INPUT) {
                unsafe {
                    SendMessageW(
                        self.window.child(id),
                        EM_SETSEL,
                        Some(WPARAM(0)),
                        Some(LPARAM(-1)),
                    );
                }
                return Ok(true);
            }
            if matches!(key, VK_HOME | VK_END) && self.list_edge(key == VK_END, id) {
                self.redraw()?;
                return Ok(true);
            }
            return Ok(false);
        }
        if self.group.is_some() {
            if repeat
                && matches!(key, VK_ESCAPE | VK_RETURN | VK_SPACE)
                && !(id == INPUT && key == VK_SPACE)
            {
                return Ok(true);
            }
            return self.group_key(key, id, held(VK_SHIFT));
        }
        match key {
            VK_ESCAPE | VK_RETURN | VK_SPACE if repeat && !(key == VK_SPACE && id == EDIT) => {
                return Ok(true);
            }
            VK_ESCAPE => self.back(),
            VK_TAB => {
                self.window.tab(held(VK_SHIFT));
                let next = self.window.focus_id();
                if self.menu.view() == View::Results && (FIRST..SORT).contains(&next) {
                    self.choose_result((next - FIRST) as usize, false);
                    self.redraw()?;
                }
                return Ok(true);
            }
            VK_F5 if !repeat && self.menu.path_query().is_some() && self.scope.is_some() => {
                self.search_path()
            }
            VK_F5
                if !repeat
                    && !self.busy()
                    && self.menu.searches_names()
                    && self
                        .scope
                        .as_ref()
                        .is_some_and(|s| s.roots().next().is_some()) =>
            {
                self.reset_names();
                self.search_path();
            }
            VK_F5 if !repeat => self.refresh(),
            VK_PRIOR | VK_NEXT if self.menu.details() => return Ok(true),
            VK_DOWN | VK_UP | VK_LEFT | VK_RIGHT | VK_HOME | VK_END
                if self.menu.view() == View::Results
                    && self.menu.calculation().is_none()
                    && (id != EDIT || matches!(key, VK_UP | VK_DOWN)) =>
            {
                if self.menu.path_query().is_some() {
                    self.path_key(key, id)
                } else {
                    self.result_key(key, id)
                }
            }
            VK_PRIOR | VK_NEXT => {
                if self.page(if key == VK_NEXT { 1 } else { -1 })
                    && self.menu.view() != View::Results
                    && (FIRST..SORT).contains(&id)
                {
                    let slot = usize::from(id - FIRST).min(self.menu.visible().saturating_sub(1));
                    self.next_focus = Some(FIRST + slot as u16);
                }
            }
            VK_DOWN | VK_UP | VK_LEFT | VK_RIGHT | VK_HOME | VK_END
                if self.menu.view() == View::Catalog
                    && (id != EDIT || matches!(key, VK_UP | VK_DOWN)) =>
            {
                self.catalog_navigation(key, id)?;
                return Ok(true);
            }
            VK_DOWN | VK_UP => {
                self.navigate(key, id);
                return Ok(true);
            }
            VK_RIGHT | VK_LEFT | VK_HOME | VK_END if id != EDIT => {
                self.navigate(key, id);
                return Ok(true);
            }
            VK_APPS | VK_F10 if key == VK_APPS || held(VK_SHIFT) => self.context(id)?,
            VK_RETURN if id == EDIT && self.menu.calculation().is_some() => self.copy_answer(false),
            VK_RETURN if id == EDIT && self.menu.path_query().is_some() => {
                self.path_action(PRIMARY);
            }
            VK_RETURN if id == EDIT => {
                if self.menu.details() {
                    self.next_focus = Some(PRIMARY);
                } else if let Some(app) = self.menu.default_target().cloned() {
                    self.launch(app);
                } else if self.menu.page() == 0
                    && self.menu.selected_slot() == Some(0)
                    && !self.menu.ambiguous()
                    && matches!(
                        self.menu.selected(),
                        Some(Slot::Name(_) | Slot::Window(..) | Slot::Site(_) | Slot::Timer(_))
                    )
                {
                    if !self.path_action(PRIMARY) {
                        self.go(PRIMARY);
                    }
                } else if let Some(cmd) = self.menu.default_command() {
                    self.run(cmd);
                } else if self.menu.view() == View::Results
                    && self.menu.visible() > 0
                    && !self.busy()
                {
                    if self.menu.selected().is_some() {
                        self.leave_actions();
                    } else {
                        self.choose_result(0, false);
                    }
                    self.notice = Notice::Choose;
                }
            }
            VK_RETURN | VK_SPACE if id != EDIT => self.act(id),
            _ => return Ok(false),
        }
        self.redraw()?;
        Ok(true)
    }

    /// A press beside an open folder or the search history closes it and then
    /// does what it does without them. The tile of the folder only closes it.
    fn leave_layer(&mut self, id: u16, msg: &MSG) -> Result<()> {
        let pressed = match msg.message {
            WM_LBUTTONDOWN => id != 0 || msg.hwnd == self.window.handle,
            WM_RBUTTONDOWN => id != 0,
            _ => false,
        };
        if !pressed || id >= PANEL || self.power.open() {
            return Ok(());
        }
        if self.log.open {
            self.close_history();
        } else if self.group.as_ref().is_some_and(|open| open.source != id) {
            self.close_group();
        } else {
            return Ok(());
        }
        self.redraw()
    }

    fn dispatch(&mut self, msg: &MSG) -> Result<()> {
        if msg.message == WM_TIMER
            && msg.hwnd == self.window.handle
            && msg.wParam.0 == motion::TIMER
        {
            if self.motion.running() {
                self.redraw()?;
            }
            return Ok(());
        }
        if msg.message == WM_KEYDOWN
            && self.motion.running()
            && !self.composing
            && matches!(
                VIRTUAL_KEY(msg.wParam.0 as u16),
                VK_TAB | VK_DOWN | VK_UP | VK_PRIOR | VK_NEXT | VK_RETURN
            )
        {
            // Keyboard navigation must be able to reach the final set of controls.
            self.finish_resize();
            self.redraw()?;
        }
        if matches!(msg.message, WM_XBUTTONUP | WM_NCXBUTTONUP) {
            let held = |key: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(key.0)) < 0 };
            let back = msg.wParam.0 >> 16 & 0xffff == usize::from(XBUTTON1);
            if back && !held(VK_LBUTTON) && !held(VK_RBUTTON) && !self.composing {
                self.step_back();
                self.redraw()?;
            }
            // Windows would make a key for the browser of it.
            return Ok(());
        }
        let id = self.window.id(msg.hwnd);
        self.leave_layer(id, msg)?;
        match msg.message {
            WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => {
                self.context_press =
                    if matches!(id, FIRST..SORT | ITEM..LIMIT) && !self.drag.active() {
                        self.activation(id).map(|target| (id, target))
                    } else {
                        None
                    };
            }
            WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_KEYDOWN | WM_SYSKEYDOWN => {
                self.context_press = None;
            }
            _ => {}
        }
        match msg.message {
            // These come before another key or change the language.
            WM_KEYDOWN | WM_SYSKEYDOWN
                if matches!(
                    VIRTUAL_KEY(msg.wParam.0 as u16),
                    VK_CONTROL | VK_SHIFT | VK_MENU | VK_LWIN | VK_RWIN | VK_CAPITAL
                ) => {}
            WM_KEYDOWN | WM_SYSKEYDOWN => self.window.keys(true),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                let typing = matches!(self.window.under(msg.hwnd, msg.pt), EDIT | INPUT);
                self.window.keys(typing);
            }
            _ => {}
        }
        self.catalog_message(id, msg)?;
        if self.drag_message(id, msg)? {
            return Ok(());
        }
        if matches!(
            msg.message,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MOUSEWHEEL | WM_KEYDOWN | WM_SYSKEYDOWN
        ) && self.window.hide_hint()
            && msg.message == WM_KEYDOWN
            && msg.wParam.0 == usize::from(VK_ESCAPE.0)
        {
            return Ok(());
        }
        self.log.input = if msg.message == WM_CHAR && id == EDIT && !self.composing {
            char::from_u32(msg.wParam.0 as u32)
        } else {
            None
        };
        if self.editor.is_some()
            && matches!(msg.message, WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP)
        {
            self.slide(id, msg)?
        }
        match msg.message {
            WM_TIMER if msg.hwnd == self.window.handle && msg.wParam.0 == ARRIVE => {
                self.arrive(true);
                return Ok(());
            }
            WM_TIMER if msg.hwnd == self.window.handle && msg.wParam.0 == window::HINT_TIMER => {
                let _ = self.window.show_hint();
                return Ok(());
            }
            WM_TIMER if msg.hwnd == self.window.handle && msg.wParam.0 == changes::TIMER => {
                unsafe {
                    let _ = KillTimer(Some(self.window.handle), changes::TIMER);
                }
                return self.tick_toast(true);
            }
            WM_TIMER if msg.hwnd == self.window.handle && msg.wParam.0 == paths::TIMER => {
                return self.path_tick();
            }
            WM_TIMER if msg.hwnd == self.window.handle && msg.wParam.0 == names::TIMER => {
                return self.names_tick();
            }
            WM_TIMER if msg.hwnd == self.window.handle && msg.wParam.0 == MINUTE => {
                unsafe {
                    let _ = KillTimer(Some(self.window.handle), MINUTE);
                }
                self.menu.next_minute();
                return self.redraw();
            }
            WM_TIMER if msg.hwnd == self.window.handle && msg.wParam.0 == COPY_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(self.window.handle), COPY_TIMER);
                }
                if self.notice == Notice::Copied {
                    self.reset_notice();
                    return self.redraw();
                }
                return Ok(());
            }
            WM_KEYDOWN | WM_SYSKEYDOWN if self.key(msg)? => {
                if matches!(
                    VIRTUAL_KEY(msg.wParam.0 as u16),
                    VK_TAB | VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_HOME | VK_END
                ) {
                    self.window.delay_hint(self.window.focus_id(), true);
                }
                return Ok(());
            }
            windows::Win32::UI::Controls::WM_MOUSELEAVE => self.window.leave(msg.hwnd),
            WM_CHAR if self.power.open() || self.editor.is_some() => return Ok(()),
            WM_CHAR if id != EDIT && id != INPUT && msg.wParam.0 >= 32 && msg.wParam.0 != 127 => {
                if self.menu.view() != View::Results {
                    let source = self.group.as_ref().map_or(id, |panel| panel.source);
                    self.search_origin = self.activation(source);
                }
                if self.log.open {
                    self.close_history();
                    self.redraw()?;
                }
                if self.group.is_some() {
                    self.close_group();
                    self.next_focus = Some(EDIT);
                    self.redraw()?;
                }
                self.window.focus(EDIT);
                unsafe {
                    SendMessageW(
                        self.window.child(EDIT),
                        WM_CHAR,
                        Some(msg.wParam),
                        Some(msg.lParam),
                    );
                }
                return Ok(());
            }
            WM_MOUSEMOVE => self.window.mouse(msg.hwnd, msg.pt),
            WM_LBUTTONDOWN if self.power.open() => {
                if id < PANEL {
                    self.power_back();
                    self.redraw()?;
                    return Ok(());
                }
                let interval = unsafe { GetDoubleClickTime() };
                self.power.press(id, msg.time, interval, msg.pt);
            }
            WM_LBUTTONDBLCLK | WM_MOUSEWHEEL if self.power.open() => return Ok(()),
            // The first press has only closed a menu. For the button this is a new one.
            WM_LBUTTONDBLCLK
                if self.first_press.take().is_none_or(|(hwnd, time)| {
                    hwnd != msg.hwnd
                        || msg.time.wrapping_sub(time) > unsafe { GetDoubleClickTime() }
                }) =>
            {
                return self.dispatch(&MSG {
                    message: WM_LBUTTONDOWN,
                    ..*msg
                });
            }
            WM_LBUTTONDOWN if id == 0 && self.window.under(msg.hwnd, msg.pt) == EDIT => {
                self.window.focus(EDIT);
                return Ok(());
            }
            WM_LBUTTONDOWN => {
                self.first_press = Some((msg.hwnd, msg.time));
                self.pressed = self.activation(id).map(|app| (id, app));
            }
            WM_MOUSEWHEEL if self.menu.details() && !self.log.open => return Ok(()),
            WM_MOUSEWHEEL => {
                self.wheel += (msg.wParam.0 >> 16) as i16 as i32;
                let steps = self.wheel / 120;
                self.wheel %= 120;
                if steps != 0 && self.log.open {
                    self.history_action(if steps < 0 { FORWARD } else { BACKWARD });
                    self.redraw()?;
                } else if steps != 0 && self.editor.is_some() {
                    self.editor_action(if steps < 0 { NEXT } else { PREV });
                    self.redraw()?;
                } else if steps != 0 && self.group.is_some() {
                    self.scroll_group(-steps as isize);
                    self.redraw()?;
                } else if steps != 0 && self.page(-steps as isize) {
                    self.redraw()?;
                }
                return Ok(());
            }
            _ => {}
        }
        unsafe {
            let _ = TranslateMessage(msg);
            DispatchMessageW(msg);
        }
        Ok(())
    }

    fn sync_query(&mut self) {
        let text = self.window.text(EDIT);
        if self.menu.query() == text {
            return;
        }
        self.cancel_move();
        self.log.changed(self.menu.query(), &text);
        self.menu.set_query(text);
        self.search_path();
        if self.menu.query().is_empty()
            && let Some(target) = self.search_origin.take()
        {
            self.next_focus = Some(
                (FIRST..FIRST + self.menu.visible() as u16)
                    .find(|&id| self.activation(id).as_ref() == Some(&target))
                    .unwrap_or(EDIT),
            );
        }
    }

    fn drain(&mut self) -> Result<()> {
        loop {
            let batch = window::events();
            if batch.is_empty() {
                break;
            }
            let mut same = true;
            for event in batch {
                same &= matches!(event, Event::Wake);
                match event {
                    Event::Wake => {
                        while let Ok(reply) = self.rx.try_recv() {
                            same &= !self.shows(&reply);
                            self.receive(reply);
                        }
                    }
                    Event::Close => {
                        self.finish_resize();
                        self.cancel_move();
                        self.closing = true;
                    }
                    _ if self.closing => {}
                    Event::Settings => self.outdated = true,
                    Event::Open if self.waiting => {
                        if self.window.outdated() {
                            self.reflow(false)?;
                        }
                        self.appear();
                        let store = self.store.clone();
                        self.worker(move || Reply::Programs(programs(store.as_ref())));
                    }
                    Event::Open => {}
                    Event::OpenSettings => {
                        if self.loading {
                            self.start_settings = true;
                        } else if self.group.is_none()
                            && !self.power.open()
                            && self.editor.is_none()
                            && !self.log.open
                            && !self.drag.active()
                        {
                            self.open_editor();
                        }
                    }
                    Event::LostCapture => {
                        self.context_press = None;
                        self.lost_capture();
                    }
                    Event::Input | Event::Change if self.composing => continue,
                    Event::Input => self.group_input(),
                    Event::Paste => self.paste_search(),
                    Event::Composition(control, active) => {
                        self.composing = active;
                        self.log.input = None;
                        if !active {
                            if control == EDIT {
                                self.sync_query()
                            } else {
                                self.group_input()
                            }
                        }
                    }
                    Event::Change => self.sync_query(),
                    // The pointer already placed the catalog thumb before BN_CLICKED.
                    Event::Action(TRACK) if std::mem::take(&mut self.catalog_input.released) => {}
                    Event::Action(id) => {
                        if let Some((old, app)) = self.pressed.take()
                            && (id != old || self.activation(id).as_ref() != Some(&app))
                        {
                            continue;
                        }
                        self.act(id);
                    }
                    Event::Context(id) => {
                        self.context_press = None;
                        self.context(id)?;
                    }
                    Event::RowContext(id) => {
                        if self.context_matches(id) || self.power.open() || self.log.open {
                            self.context(id)?;
                        }
                    }
                    Event::Reflow => self.reflow(true)?,
                }
            }
            if self.waiting && self.outdated && !self.busy() {
                self.outdated = false;
                self.refresh();
                same = false;
            }
            if !same {
                self.redraw()?;
            }
        }
        Ok(())
    }

    /// Follows another screen. The icons stay when only the place is another.
    fn reflow(&mut self, icons: bool) -> Result<()> {
        self.context_press = None;
        self.finish_resize();
        self.cancel_move();
        if self.power.open() && !self.power.pending() {
            self.power = Default::default();
            self.next_focus = Some(POWER);
        }
        self.close_history();
        self.close_group();
        let dpi = self.window.dpi;
        let layout = self.window.layout()?;
        if icons || dpi != self.window.dpi {
            self.renew_icons();
        }
        self.resize_menu(layout);
        if let Some(preview) = self
            .editor
            .as_mut()
            .and_then(|editor| editor.preview.as_mut())
        {
            preview.resize(layout);
        }
        Ok(())
    }

    fn pump(&mut self) -> Result<()> {
        loop {
            self.drain()?;
            self.tick_toast(false)?;
            self.arrive(false);
            if self.closing {
                window::leave();
                self.scan.cancel();
                // Let an already-confirmed write or launch finish. Background enumeration
                // and icon work never keep the popup open.
                if !self.saving && !self.launching && !self.power.pending() {
                    return Ok(());
                }
                unsafe {
                    let _ = ShowWindow(self.window.handle, SW_HIDE);
                }
            }
            let mut msg = MSG::default();
            match unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 {
                -1 => return Err(Error::from_thread()),
                0 => return Ok(()),
                _ => self.dispatch(&msg)?,
            }
        }
    }
}

#[cfg(test)]
mod scenarios;

#[cfg(test)]
#[test]
fn an_open_start_takes_the_new_text_size() -> Result<()> {
    let mut ui = Ui::new()?;
    ui.redraw()?;
    let dpi = ui.window.dpi;
    let button = |ui: &Ui| {
        let mut r = RECT::default();
        unsafe { GetClientRect(ui.window.child(POWER), &mut r) }.map(|()| r.right)
    };
    let before = button(&ui)?;
    crate::theme::set_text_size(150);
    // The way of a change in Windows: a posted message, then the event.
    crate::surface::restyle(ui.window.handle)?;
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, Some(ui.window.handle), 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&msg);
        }
    }
    ui.drain()?;
    let after = button(&ui);
    crate::theme::set_text_size(100);
    assert_eq!(ui.window.dpi, dpi * 3 / 2);
    let after = after?;
    assert!((after * 2 - before * 3).abs() <= 3, "{before} {after}");
    Ok(())
}

#[cfg(test)]
#[test]
fn start_appears_with_its_icons_or_after_a_short_wait() -> Result<()> {
    let mut ui = Ui::new()?;
    (ui.arriving, ui.loading) = (true, true);
    ui.arrive(false);
    assert!(ui.arriving);
    ui.receive(Reply::Loaded(None, None, None, None));
    ui.icon_request = true;
    ui.arrive(false);
    assert!(ui.arriving);
    ui.receive(Reply::Icons(ui.generation, Vec::new()));
    ui.arrive(false);
    assert!(!ui.arriving);
    (ui.arriving, ui.loading) = (true, true);
    ui.arrive(true);
    assert!(!ui.arriving);
    Ok(())
}

#[cfg(test)]
#[test]
fn icons_that_are_shown_stay_when_others_need_room() -> Result<()> {
    let mut ui = Ui::new()?;
    let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap());
    let program = system.join(r"System32\cmd.exe");
    let icon = || {
        shell::file_icons(std::slice::from_ref(&program), 16)
            .remove(0)
            .1
            .unwrap()
    };
    let apps = (0..200).map(|n| App {
        id: format!("app {n:03}"),
        name: format!("App {n:03}"),
    });
    let all = Index::new(apps.collect());
    ui.menu.replace_catalog(all);
    for n in 0..MOST_ICONS {
        let icon = icon();
        ui.receive(Reply::Icons(
            ui.generation,
            vec![(format!("app {n:03}"), icon)],
        ));
    }
    assert_eq!(ui.icons.len(), MOST_ICONS);
    ui.menu.set_query("App 00".into());
    let page = (0..ui.menu.visible()).filter_map(|i| match ui.menu.slot(i)? {
        Slot::App { app, .. } => Some(app.id.clone()),
        _ => None,
    });
    let shown: Vec<_> = page.filter(|id| ui.icons.contains_key(id)).collect();
    assert!(shown.len() > 3, "{shown:?}");
    let icon = icon();
    ui.receive(Reply::Icons(ui.generation, vec![("new".into(), icon)]));
    assert_eq!(ui.icons.len(), shown.len() + 1);
    assert!(shown.iter().all(|id| ui.icons.contains_key(id)));
    Ok(())
}

#[cfg(test)]
#[test]
fn the_icons_of_the_next_page_come_before_it_is_opened() -> Result<()> {
    let mut ui = Ui::new()?;
    let apps = (0..200).map(|n| App {
        id: format!("app {n:03}"),
        name: format!("App {n:03}"),
    });
    ui.menu.replace_catalog(Index::new(apps.collect()));
    let count = ui.menu.layout.capacity(View::Catalog);
    let ahead = |ui: &Ui, n: usize| ui.tried.contains(&format!("app {n:03}"));
    // Not while Start itself is on its way.
    ui.waiting = true;
    ui.request_icons();
    assert!(!ahead(&ui, 0));
    ui.waiting = false;
    ui.request_icons();
    assert!(ahead(&ui, 0) && ahead(&ui, count - 1) && !ahead(&ui, count));
    // The icons of what is on show do not wait for these.
    assert!(!ui.icon_request);
    assert!(!ui.shows(&Reply::Ahead(ui.generation, Vec::new())));
    ui.icon_request = true;
    ui.receive(Reply::Ahead(ui.generation, Vec::new()));
    assert!(ui.icon_request);
    ui.icon_request = false;
    ui.menu.toggle_catalog();
    ui.request_icons();
    assert!(ahead(&ui, count) && ahead(&ui, 2 * count - 1) && !ahead(&ui, 2 * count));
    assert!(ui.shows(&Reply::Ahead(ui.generation, Vec::new())));
    Ok(())
}

#[cfg(test)]
#[test]
fn a_waiting_start_opens_whole_and_reads_changed_settings() -> Result<()> {
    let mut ui = Ui::new()?;
    ui.waiting = true;
    let send = |message| unsafe {
        SendMessageW(ui.window.handle, message, None, None);
    };
    send(tasks::SETTINGS_CHANGED);
    ui.loading = true;
    ui.drain()?;
    assert!(ui.outdated && ui.waiting);
    ui.loading = false;
    unsafe { SendMessageW(ui.window.handle, WAKE, None, None) };
    ui.drain()?;
    assert!(!ui.outdated && ui.loading);
    // A list that could not be read does not replace the old one.
    ui.loading = false;
    ui.notice = Notice::Idle;
    let app = App {
        id: "a".into(),
        name: "A".into(),
    };
    let found = Box::new(Index::new(vec![app.clone()]));
    ui.receive(Reply::Programs(Some((found, 0))));
    ui.receive(Reply::Programs(None));
    assert!(ui.menu.catalog().available(&app));
    // Without the taskbar nobody would open it.
    ui.receive(Reply::BarEnded);
    assert!(ui.closing);
    // A window that goes away leaves the opening to the next one.
    let open = || unsafe { SendMessageW(ui.window.handle, tasks::OPEN_START, None, None) }.0;
    assert_eq!(open(), 1);
    window::leave();
    assert_eq!(open(), 0);
    Ok(())
}

#[cfg(test)]
#[test]
fn nested_message_loop_cannot_lose_a_worker_completion_during_close() -> Result<()> {
    let mut ui = Ui::new()?;
    ui.launching = true;
    ui.closing = true;
    ui.tx
        .send(Reply::Launched {
            accepted: false,
            history_failed: false,
        })
        .unwrap();
    unsafe {
        SendMessageW(ui.window.handle, WAKE, None, None);
    }
    ui.drain()?;
    assert!(!ui.launching && ui.closing);
    assert_eq!(ui.notice, Notice::LaunchFailed);
    Ok(())
}

#[cfg(test)]
#[test]
fn the_edges_of_the_list_are_reached_from_every_page() -> Result<()> {
    let mut ui = Ui::new()?;
    let app = |i: usize| App {
        id: i.to_string(),
        name: format!("App {i}"),
    };
    for i in 0..27 {
        let next = ui.menu.settings.toggled(&app(i));
        ui.menu.change_settings(next);
    }
    let shown = |ui: &Ui| {
        let id = ui.next_focus.unwrap();
        ui.slot_for(id).and_then(Slot::app).unwrap().id.clone()
    };
    assert!(ui.list_edge(true, FIRST + 3));
    assert_eq!((ui.menu.page(), &*shown(&ui)), (1, "26"));
    // Already on the last page, the focus still moves.
    assert!(ui.list_edge(true, FIRST));
    assert_eq!(shown(&ui), "26");
    assert!(ui.list_edge(false, FIRST + 5));
    assert_eq!((ui.menu.page(), &*shown(&ui)), (0, "0"));
    assert!(!ui.list_edge(true, EDIT) && ui.menu.page() == 0);
    Ok(())
}
