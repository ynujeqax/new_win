mod activity;
mod aiming;
mod background;
mod band;
mod causes;
mod context;
mod control;
mod cursor;
mod days;
mod ending;
mod fields;
mod foot;
#[cfg(test)]
mod gaps;
mod glance;
mod glide;
mod handles;
mod hint;
mod history;
mod inspection;
mod landing;
#[cfg(test)]
mod live_activation;
mod look;
mod modules;
mod order;
mod panel;
mod performance;
mod picking;
mod processor;
mod properties;
mod publishers;
mod reading;
mod request;
mod restart;
mod rights;
mod rows;
mod scene;
mod scope;
mod search;
mod sections;
mod sensors;
mod settings;
mod side;
mod sight;
mod system;
mod timeline;
mod trail;
mod tweaks;
mod update;
mod view;
#[cfg(test)]
mod walk;
mod week;
use super::{
    Mailbox, amount,
    process_model::{Key, Model, Row, Sample, percent},
    window::{Event, Modifiers, PROCESSES, Screen, WAKE, Window, by_mouse, emit, held},
};
pub(super) use background::{Background, Feed};
use inspection::{Inspection, UserKey};
use new_win::native::{
    engines, processes,
    tasks::{self, Surface},
    version,
};
pub use performance::Resource;
pub(super) use performance::{bits, ceiling, size};
pub(super) use reading::{Look, look, plain};
pub use request::Request;
use sections::Section;
pub(super) use sensors::curve;
use std::{
    cell::Cell,
    ffi::OsString,
    io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        System::DataExchange::COPYDATASTRUCT,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{Error, Result},
};

const PROCS: u16 = 1;
const FILE: u16 = 2;
const SEARCH: u16 = 3;
const REFRESH: u16 = 4;
const CHOOSE: u16 = 5;
const SUMMARY: u16 = 6;
pub(super) const TABLE: u16 = 7;
const USERS: u16 = 8;
const DETAIL: u16 = 9;
const TITLE: u16 = 10;
const FILE_TITLE: u16 = 11;
const FILE_NAME: u16 = 12;
const FILE_NOTE: u16 = 13;
const BROWSE: u16 = 14;
const CHECK_AGAIN: u16 = 15;
const DISMISS: u16 = 16;
const STATUS_FILE: u16 = 17;
const PROPERTY_TEXT: u16 = 18;
const PROPERTY_BACK: u16 = 19;
const OPEN_LOCATION: u16 = 20;
const GO_TO_WINDOW: u16 = 21;
const CLEAR_SEARCH: u16 = 22;
const SHOW_FILE: u16 = 23;
const OWNER_PROPERTIES: u16 = 24;
const NEW_TASK: u16 = 25;
const RESUME: u16 = properties::LAST + 1;
const MORE: u16 = RESUME + 1;
const EFFICIENT: u16 = RESUME + 2;
/// The captions of the two groups in the navigation column.
const GROUP: u16 = RESUME + 3;
const GROUPS_END: u16 = GROUP + 1;
/// More parts of the panel about one file, see `panel`.
const FILE_CARD: u16 = GROUPS_END + 1;
const USERS_TITLE: u16 = GROUPS_END + 2;
const RECHECK: u16 = GROUPS_END + 3;
const USER_FACTS: u16 = GROUPS_END + 4;
const END_USER: u16 = GROUPS_END + 5;
const COPY_FILE: u16 = GROUPS_END + 6;
/// The process table with only the users of that file, see `scope`.
const ALL_PROCESSES: u16 = GROUPS_END + 7;
const REVIEW: u16 = GROUPS_END + 8;
/// What the chosen process has open, under that table, see `glance`.
const GLANCE: u16 = GROUPS_END + 9;
const GLANCE_TITLE: u16 = GROUPS_END + 10;
const GLANCE_COUNT: u16 = GROUPS_END + 11;
const GLANCE_ALL: u16 = GROUPS_END + 12;
/// The panel beside that table has only the chosen process.
const CHOSEN: u16 = GROUPS_END + 13;
/// Finds a process by its window, see `aiming`.
const FIND: u16 = GROUPS_END + 14;
const TICK: usize = 1;
/// How long the foot of the page says what was just done.
const NEWS: Duration = Duration::from_secs(10);
const INSPECT_VERSION: usize = 0x4e57_0001;

fn route_existing(handle: HWND, path: Option<&Request>) -> Result<()> {
    let _ = tasks::show_own(Surface::Manager);
    unsafe {
        let Some(path) = path else {
            return PostMessageW(Some(handle), PROCESSES, WPARAM(0), LPARAM(0));
        };
        let (version, mut data) = path.encode();
        if !Request::accepts(version, data.len() * 2) {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        let request = COPYDATASTRUCT {
            dwData: version,
            cbData: (data.len() * 2) as u32,
            lpData: data.as_mut_ptr().cast(),
        };
        let mut reply = 0;
        let ok = SendMessageTimeoutW(
            handle,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(std::ptr::from_ref(&request) as isize),
            SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            1000,
            Some(&mut reply),
        );
        if ok.0 == 0 || reply != 1 {
            return Err(Error::new(
                E_FAIL,
                "The active Task Manager did not accept the file.",
            ));
        }
    }
    Ok(())
}

fn decode_path(bytes: &[u8]) -> Option<PathBuf> {
    if bytes.len() < 2 || bytes.len() > 65534 || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let words: Vec<_> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    if words.contains(&0) {
        return None;
    }
    let path = PathBuf::from(OsString::from_wide(&words));
    path.is_absolute().then_some(path)
}

/// WM_COPYDATA is untrusted. Copy the counted bytes synchronously. The only
/// accepted command is a read-only inspection with independent path validation.
pub unsafe fn receive_file(l: LPARAM) -> LRESULT {
    let request = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
    if request.lpData.is_null() || !Request::accepts(request.dwData, request.cbData as usize) {
        return LRESULT(0);
    }
    let bytes =
        unsafe { std::slice::from_raw_parts(request.lpData.cast::<u8>(), request.cbData as usize) };
    let Some(path) = Request::decode(request.dwData, bytes) else {
        return LRESULT(0);
    };
    emit(Event::Inspect(Some(path)));
    unsafe {
        let _ = PostMessageW(None, WAKE, WPARAM(0), LPARAM(0));
    }
    LRESULT(1)
}

pub fn open(path: Option<Request>) -> Result<()> {
    let path = match path {
        Some(Request::Path(path)) => Some(Request::Path(
            std::path::absolute(path).map_err(Error::from)?,
        )),
        other => other,
    };
    let guard = tasks::Startup::enter(Surface::Manager)?;
    if let Some(handle) = tasks::own_window(Surface::Manager) {
        drop(guard);
        return route_existing(handle, path.as_ref());
    }
    let early = path.is_none().then(reading::Early::read).flatten();
    let mut win = Window::new(Surface::Manager)?;
    drop(guard);
    let mut manager = Manager::start(&win);
    if path.is_none() {
        manager.read_opening(&win, early);
    }
    manager.build(&mut win)?;
    manager.landing.listen(&win);
    sight::listen(&win);
    if path.is_some() {
        manager.inspect(&win, path);
    } else if let Some(section) = manager.first_page() {
        manager.open_section(&win, section);
    } else {
        manager.switch(&win, false);
    }
    manager.settle(&win, reading::FIRST);
    manager.arriving = false;
    // Its counters take a while to open, and its page should not wait for them.
    manager.measure_performance(&win, false);
    win.timer(TICK, 1000);
    let focus = match manager.sections.shown {
        Some(section) => manager.section_content(&win, section),
        None if manager.file_page => manager.file_content(&win),
        None => TABLE,
    };
    win.pump(&mut manager, focus)
}

enum Reply {
    /// What runs now, and the services that start with Windows.
    Launch(sections::launch::Found),
    Icons(Vec<reading::Look>),
    Opening(Box<reading::Opening>),
    Processes(Result<Sample>),
    /// Commands in small letters, and the ports when a search asks for them.
    Clues(
        Vec<((u32, u64), String)>,
        Option<new_win::native::connections::Ports>,
    ),
    File(u64, io::Result<Inspection>),
    /// None when the file has gone.
    Look(u64, Option<Box<look::Found>>),
    Access(u64, look::Instance, Option<glance::Glance>),
    Rights(u64, io::Result<rights::Answer>),
    Section(Section, io::Result<sections::Data>),
    Acted(Section, Option<sections::Failure>),
    Performance(Box<performance::Sample>),
    History(io::Result<new_win::usage::History>),
    Used(new_win::usage::Tracker, io::Result<history::Used>),
    HistorySaved(history::Kept),
    Release(io::Result<Option<new_win::native::release::Release>>),
    /// How much of a hundred of the installer is here.
    Loaded(u64),
    Installer(io::Result<new_win::native::release::Installer>),
    /// The processes of one program of the history.
    Running(PathBuf, Result<Vec<Row>>),
    /// The process that a service runs in, by the name of the service.
    Host(String, Result<Option<Row>>),
    /// Handles and load of the process on the properties page.
    Resources(Key, Option<u32>, Result<Sample>),
    About(
        Key,
        Box<new_win::native::about::About>,
        Option<new_win::native::shell::Icon>,
    ),
    /// The process has gone or cannot be opened.
    NoAbout(Key),
    /// How to start this process again, when it is known.
    Restartable(u32, u64, Option<tasks::pins::Pin>),
    Restarted(String, Result<()>),
    Modules(Key, io::Result<Vec<new_win::native::modules::Module>>),
    Handles(Key, io::Result<new_win::native::handles::Handles>),
    Signed(Key, Vec<(PathBuf, new_win::native::signature::Signature)>),
    Publisher(PathBuf, new_win::native::signature::Signature),
    TimelineLoaded(io::Result<new_win::load::History>),
    TimelineSaved(history::Kept),
    /// When the computer was off or asleep.
    Absences(Vec<new_win::native::absence::Absence>),
    Sensors(
        Box<new_win::native::sensors::Monitor>,
        Vec<new_win::native::sensors::Device>,
    ),
    Activity(Vec<activity::Taken>),
    Folders(Option<Vec<sections::volumes::Folder>>),
}

/// How long the lines wait after the last movement of the mouse over them.
const AIMING: Duration = Duration::from_secs(3);

struct TablePress {
    index: usize,
    key: Option<Key>,
    pid: Option<u32>,
}

struct Manager {
    hint: hint::Hint,
    icons: rows::Icons,
    usage: rows::Trends,
    engines: engines::Shared,
    jobs: Mailbox<Reply>,
    sections: sections::Sections,
    performance: performance::Performance,
    activity: activity::Activity,
    history: history::Recorder,
    timeline: timeline::Timeline,
    settings: settings::Settings,
    sensors: sensors::Sensors,
    side: side::Side,
    model: Model,
    status: Rc<Cell<bool>>,
    selected: Option<Key>,
    first_click: Option<TablePress>,
    picking: Option<picking::Picking>,
    before_search: Option<search::Position>,
    /// Commands or ports are on their way.
    asking: bool,
    aim: aiming::Aim,
    several: sections::several::Several,
    /// The user asked for all processes beside the checked file.
    whole: bool,
    /// The process that goes on again, with its name, for a line at the foot.
    resumed: Option<(Key, String, Instant)>,
    /// Whether the table looks as beside a checked file, and whether it is
    /// narrow, see `scope::dress`.
    dressed: Cell<(bool, bool)>,
    /// The mouse went down on the total of this column.
    pressed_total: Option<usize>,
    properties: Option<properties::Properties>,
    reading: bool,
    /// Another page was opened just now.
    arriving: bool,
    /// When the open page came with its numbers.
    arrived: Option<Instant>,
    trail: trail::Trail,
    /// Nobody saw the window at the last tick.
    unseen: bool,
    /// Ctrl was held at the last tick, so the rows do not move.
    still: bool,
    inspecting: bool,
    /// The check of the file has taken a while, so it can be cancelled.
    slow: bool,
    file_page: bool,
    generation: u64,
    requested: Option<Request>,
    file: Option<Request>,
    report: Option<io::Result<Inspection>>,
    look: look::Look,
    rights: rights::Rights,
    landing: landing::Landing,
    pending_user: Option<UserKey>,
    /// Another file was given, and its processes are not known yet.
    fresh: bool,
    /// A Files window waits for the checked file.
    origin: bool,
    holding: bool,
    /// Where the mouse was last seen, and when it moved there.
    mouse: Option<(u16, POINT, Instant)>,
    restart: Option<restart::Restart>,
}

impl Manager {
    #[cfg(test)]
    fn new(win: &mut Window) -> Result<Self> {
        let mut manager = Self::start(win);
        manager.build(win)?;
        Ok(manager)
    }

    fn start(win: &Window) -> Self {
        Self {
            jobs: Mailbox::new(win.handle),
            hint: Default::default(),
            icons: Default::default(),
            usage: Default::default(),
            engines: Default::default(),
            sections: Default::default(),
            performance: Default::default(),
            activity: Default::default(),
            history: Default::default(),
            timeline: Default::default(),
            settings: Default::default(),
            sensors: Default::default(),
            side: Default::default(),
            model: Model::default(),
            status: Default::default(),
            reading: false,
            arriving: false,
            arrived: None,
            trail: Default::default(),
            unseen: false,
            still: false,
            inspecting: false,
            slow: false,
            file_page: false,
            generation: 0,
            requested: None,
            file: None,
            report: None,
            look: Default::default(),
            rights: Default::default(),
            landing: Default::default(),
            pending_user: None,
            fresh: false,
            origin: false,
            selected: None,
            first_click: None,
            picking: None,
            before_search: None,
            asking: false,
            aim: Default::default(),
            several: Default::default(),
            whole: false,
            resumed: None,
            dressed: Cell::new((false, false)),
            pressed_total: None,
            properties: None,
            holding: false,
            mouse: None,
            restart: None,
        }
    }

    fn build(&mut self, win: &mut Window) -> Result<()> {
        view::create(win)?;
        self.start_settings(win);
        self.show_icon(win);
        if self.settings.data.top {
            // A window that stays among the others still works.
            self.stay_on_top(win);
        }
        self.start_columns();
        self.start_view();
        self.start_history(win);
        Ok(())
    }

    fn switch(&mut self, win: &Window, file: bool) {
        self.leave(win, file);
        self.show_query(win);
        self.layout(win);
        if self.processes_visible(win) {
            self.render(win, false);
            self.refresh(win);
        }
        if file {
            win.focus(self.file_content(win));
        } else {
            win.focus(TABLE);
        }
    }

    /// Forgets the page that was open. Nothing is laid out yet, or the list of
    /// processes would flash between two other pages.
    fn leave(&mut self, win: &Window, file: bool) {
        win.turn_page();
        self.arriving = true;
        self.first_click = None;
        self.sections.shown = None;
        self.model.clues = Default::default();
        self.performance.board.put_away(|_| false);
        self.sections.drives.leave();
        if self.properties.take().is_some() {
            win.text(PROPERTY_TEXT, "");
        }
        if self.file_page && !file {
            self.generation = self.generation.wrapping_add(1);
            self.file = None;
            self.requested = None;
            self.report = None;
            self.pending_user = None;
            self.look.forget(false);
            self.set_scope(None);
            win.rows(USERS, Rc::new(Vec::<Vec<String>>::new()), None, false);
            win.text(FILE_NAME, "");
            win.text(FILE_NOTE, "");
        }
        self.file_page = file;
    }

    fn refresh(&mut self, win: &Window) {
        if let Some(section) = self.sections.shown {
            return self.read_section(win, section);
        }
        if self.holding && !held(VK_LBUTTON) && !held(VK_RBUTTON) {
            self.holding = false;
        }
        if !self.processes_visible(win) || self.reading || self.holding || sight::unseen(win) {
            return;
        }
        self.page_read();
        let monitor = self.engines.clone();
        self.reading = self
            .jobs
            .submit(move || Reply::Processes(reading::sample(&monitor)));
        if !self.reading {
            foot::say(
                win,
                win.tr(
                    "Could not start refresh.",
                    "Не вдалося запустити оновлення.",
                ),
            );
        }
    }

    fn render(&self, win: &Window, reveal: bool) {
        self.render_at(win, self.model.index(self.selected.as_ref()), reveal);
    }

    fn render_at(&self, win: &Window, selected: Option<usize>, reveal: bool) {
        if !self.processes_visible(win) {
            return;
        }
        let m = &self.model;
        let access = self.scoped().then(|| self.accesses(win));
        let icons = match access {
            // Larger ones, as the rows are.
            Some(_) => self.look.icons.clone(),
            None => self.icons.shared(),
        };
        let rows = rows::Processes::new(
            (m, access, &self.holders()),
            icons,
            self.status.clone(),
            self.usage.speed(),
            win,
        );
        let hwnd = win.child(TABLE);
        super::controls::table(hwnd, TABLE, Rc::new(rows), &self.choice(selected), reveal);
        let gone = self.users_gone();
        let words = if gone {
            Some(scope::gone(win))
        } else {
            let none = m.rows.is_empty() && !m.filter.trim().is_empty();
            none.then(|| sections::no_matches(win))
        };
        super::controls::vacant(hwnd, TABLE, words);
        // What is said about a closed process goes away together with it.
        if gone && (win.placed(GLANCE).is_some() || win.tab_stop(END_USER)) {
            self.layout_glance(win);
            self.show_state(win);
        }
        self.show_totals(win);
        self.fit_table(win);
        self.detail(win);
        foot::about(win, &self.counts(win));
    }

    /// How much of the list a search or a checked file leaves. Next to the title
    /// there is only place for the numbers.
    fn counts(&self, win: &Window) -> String {
        let m = &self.model;
        let noun = |uk| win.noun(m.count as u64, ["process", "processes"], uk);
        let searched = !m.filter.trim().is_empty();
        if m.scope.is_none() && !searched && !m.windowed {
            return match (m.count, self.file_page) {
                (0, _) => String::new(),
                (n, true) => n.to_string(),
                (n, false) => {
                    let rows = m.rows.iter().filter(|row| !row.child);
                    let paused = rows.map(|row| row.paused).sum();
                    let noun = noun(["процес", "процеси", "процесів"]);
                    sections::with_suspended(win, format!("{n} {noun}"), paused)
                }
            };
        }
        let part = format!("{} {} {}", m.matched, win.tr("of", "з"), m.count);
        if self.file_page && (m.scope.is_some() || m.matched == 0) {
            return part;
        }
        let words = (["app", "apps"], ["програма", "програми", "програм"]);
        let apps = win.noun(m.applications as u64, words.0, words.1);
        let named = format!("{part} {}", noun(["процесу", "процесів", "процесів"]));
        let full = format!("{} {apps}  /  {named}", m.applications);
        let room = win.placed(SUMMARY).map_or(0, |r| r[2]);
        match () {
            _ if m.matched > 0 && foot::name_width(win, &full) <= room => full,
            _ if self.file_page => part,
            _ => named,
        }
    }

    fn detail(&self, win: &Window) {
        let wide = win.placed(CHOOSE).map(|r| r[2]);
        if win.tab_stop(TABLE)
            && (win.tab_stop(RESUME) != self.can_resume(win)
                || wide.is_some_and(|w| w != self.command_width(win)))
        {
            self.layout(win);
        }
        let ready = self.command(win);
        if !ready && win.focused() == CHOOSE {
            win.focus(TABLE);
        }
        win.enable(CHOOSE, ready);
        self.efficiency_button(win);
        let query = self.model.filter.trim();
        if self.users_gone() {
            let [_, closed, again] = scope::gone(win);
            return foot::say(win, &format!("{closed}. {again}."));
        }
        if self.model.rows.is_empty() && !query.is_empty() {
            // The empty table says the rest.
            return foot::narrowed(win, query);
        }
        let selected = win.selection(TABLE).and_then(|i| self.model.rows.get(i));
        let (live, pulse) = self.pulse(win);
        if let Some(row) = selected.filter(|row| row.paused > 0 && row.pid.is_some()) {
            let name = row.label.trim();
            let note = if win.uk() {
                format!("{name}: призупинено. Файли лишаються відкритими.")
            } else {
                format!("{name} paused. File handles remain open.")
            };
            return foot::show(win, live, &[&pulse, &note], None);
        }
        let gone_on = self.resumed.as_ref().filter(|(key, _, at)| {
            at.elapsed() < NEWS && selected.is_some_and(|row| row.key.as_ref() == Some(key))
        });
        if let Some((_, name, _)) = gone_on {
            let note = if win.uk() {
                format!("{name}: роботу відновлено")
            } else {
                format!("{name} resumed")
            };
            return foot::show(win, live, &[&pulse, &note], None);
        }
        if !query.is_empty() {
            return foot::narrowed(win, query);
        }
        let several = self.several().len();
        if several > 0 {
            let note = sections::several::count(win, several);
            return foot::show(win, live, &[&pulse, &note], None);
        }
        let hung = self.model.hung();
        if let Some((name, others)) = hung.split_first().filter(|_| live) {
            let note = match (others.len(), win.uk()) {
                (0, false) => format!("{name} is not responding"),
                (0, true) => format!("{name} не відповідає"),
                (n, false) => format!("{name} and {n} more are not responding"),
                (n, true) => format!("{name} і ще {n} не відповідають"),
            };
            return foot::show(win, true, &[&pulse, &note], None);
        }
        let pace = match self.settings.data.refresh {
            0 => return foot::say(win, &pulse),
            1 => win
                .tr(
                    "Who uses a file? Drop it here",
                    "Хто використовує файл? Киньте його сюди",
                )
                .into(),
            n if win.uk() => format!("Оновлення кожні {n} с"),
            n => format!("Updated every {n} seconds"),
        };
        foot::show(win, live, &[&pulse, &pace], None);
    }

    /// Windows repeats a movement to the same point when a window changes.
    fn follow(&mut self, id: u16, msg: &MSG) {
        if msg.message == windows::Win32::UI::Controls::WM_MOUSELEAVE {
            self.mouse = None;
        } else if msg.message != WM_MOUSEMOVE || self.mouse.is_none_or(|m| m.1 != msg.pt) {
            self.mouse = Some((id, msg.pt, Instant::now()));
        }
    }

    /// Whether the mouse is about to choose a line of this table. The lines
    /// must not change places under it. A mouse at rest does not stop them.
    fn pointing(&self, table: u16) -> bool {
        self.mouse
            .is_some_and(|(id, _, at)| id == table && at.elapsed() < AIMING)
    }

    fn remember_press(&mut self, index: Option<usize>) {
        self.first_click = index.and_then(|index| {
            let row = self.model.rows.get(index)?;
            Some(TablePress {
                index,
                key: row.key.clone(),
                pid: row.pid,
            })
        });
    }

    fn activate_table(&mut self, win: &Window, double_click: Option<usize>) {
        let press = self.first_click.take();
        if !self.processes_visible(win) {
            return;
        }
        let Some(row) = self.selected_row(win) else {
            return;
        };
        if let Some(index) = double_click {
            let Some(press) = press else { return };
            if press.index != index
                || win.selection(TABLE) != Some(index)
                || press.key != row.key
                || press.pid != row.pid
            {
                return;
            }
        }
        match &row.key {
            Some(Key::Group(_)) => self.expand(win, double_click.map(|_| true)),
            Some(Key::Process(pid, _)) if row.pid != Some(*pid) => {}
            _ if row.pid.is_some() => self.show_properties(win, row.clone(), None),
            _ => {}
        }
    }

    fn expand(&mut self, win: &Window, open: Option<bool>) {
        let Some(Key::Group(image)) = &self.selected else {
            return;
        };
        if open.unwrap_or_else(|| !self.model.expanded.contains(image)) {
            self.model.expanded.insert(image.clone());
        } else {
            self.model.expanded.remove(image);
        }
        self.picking = None;
        self.model.rebuild();
        self.render(win, true);
        win.focus(TABLE);
    }

    fn ready(&mut self, win: &Window) {
        while let Ok(reply) = self.jobs.inbox.try_recv() {
            self.receive(win, reply);
        }
        self.show_publishers(win);
    }

    fn receive(&mut self, win: &Window, reply: Reply) {
        match reply {
            Reply::Processes(result) => {
                self.reading = false;
                if self.side_live(win) {
                    return self.programs_read(win, result);
                }
                if !self.processes_visible(win) || self.holding || sight::unseen(win) {
                    return;
                }
                match result {
                    Ok(data) => {
                        // A PID alone cannot identify a process across samples.
                        if self.first_click.as_ref().is_some_and(|p| p.key.is_none()) {
                            self.first_click = None;
                        }
                        self.model.steady = self.pointing(TABLE);
                        self.name_parts(win);
                        self.model.update(data);
                        self.usage.push(&self.model);
                        self.load_icons(win);
                        self.keep_several(TABLE);
                        if self.model.index(self.selected.as_ref()).is_none() {
                            self.selected = None;
                        }
                        self.render(win, false);
                        self.show_wanted(win);
                        self.ask_clues(true);
                    }
                    Err(e) => {
                        let failed = win.tr("Update failed", "Помилка оновлення");
                        foot::show(win, false, &[failed, &win.why(&e.into())], None);
                    }
                }
            }
            Reply::Clues(commands, ports) => self.clues_read(win, commands, ports),
            Reply::Launch(found) => self.launch_read(win, found),
            Reply::Opening(found) => self.opened(win, *found),
            Reply::Icons(found) => {
                self.icons.loading = false;
                self.learn(found);
                self.show_history(win);
                // Its programs have their own names now, before anybody opens it.
                self.show_launch(win);
                if let Some(section) = self.sections.shown {
                    win.repaint(section.list());
                    win.repaint(activity::LIST);
                    win.repaint(sections::launch::LIST);
                }
                self.load_icons(win);
                if self.processes_visible(win) && !self.holding {
                    self.model.steady = self.pointing(TABLE);
                    self.model.rebuild();
                    self.render(win, false);
                }
            }
            Reply::Section(section, data) => {
                self.section_read(win, section, data);
                if section == Section::Details {
                    self.show_wanted(win);
                }
            }
            Reply::Acted(section, failure) => self.acted(win, section, failure),
            Reply::Performance(sample) => self.performance_read(win, sample),
            Reply::About(key, about, icon) => self.show_about(win, key, *about, icon),
            Reply::NoAbout(key) => self.no_about(win, key),
            Reply::Restartable(pid, started, pin) => self.restartable(win, pid, started, pin),
            Reply::Restarted(name, result) => self.restarted(win, &name, result),
            Reply::Modules(key, found) => self.show_modules(win, key, found),
            Reply::Handles(key, found) => self.show_handles(win, key, found),
            Reply::Signed(key, found) => self.modules_signed(win, key, found),
            Reply::Publisher(program, found) => self.publisher_known(program, found),
            Reply::TimelineLoaded(data) => self.timeline_loaded(win, data),
            Reply::Absences(away) => self.absences_read(win, away),
            Reply::TimelineSaved(result) => self.timeline_saved(win, result),
            Reply::Sensors(monitor, devices) => self.sensors_read(win, *monitor, devices),
            Reply::History(data) => self.history_loaded(win, data),
            Reply::Used(tracker, used) => self.history_used(win, tracker, used),
            Reply::HistorySaved(result) => self.history_saved(win, result),
            Reply::Running(program, found) => self.program_found(win, program, found),
            Reply::Host(name, found) => self.host_found(win, &name, found),
            Reply::Resources(key, handles, sample) => {
                self.resources_read(win, key, handles, sample)
            }
            Reply::Activity(found) => self.activity_read(win, found),
            Reply::Folders(found) => self.folders_read(win, found),
            Reply::File(generation, result) => {
                self.inspecting = false;
                if self.file_page {
                    if generation == self.generation {
                        self.receive_report(win, result);
                    }
                    self.run_inspection(win);
                }
            }
            Reply::Look(generation, found) => self.show_look(win, generation, found),
            Reply::Release(found) => self.release_found(win, found),
            Reply::Loaded(part) => self.turn_news(win, update::News::Loading(part)),
            Reply::Installer(came) => self.installer_came(win, came),
            Reply::Access(generation, user, found) => {
                self.show_access(win, generation, user, found)
            }
            Reply::Rights(generation, answer) => self.rights_answered(win, generation, answer),
        }
    }
}

impl Screen for Manager {
    fn event(&mut self, win: &Window, e: Event) -> Result<()> {
        self.note_place();
        let mut due = false;
        if matches!(e, Event::Timer(TICK)) {
            self.check_aim(win);
            self.tick_history();
            self.tick_timeline(win);
            due = self.tick_settings();
            let unseen = sight::unseen(win);
            if std::mem::replace(&mut self.unseen, unseen) && !unseen {
                // What was measured meanwhile, and then what is new.
                self.show_reading(win);
                due = self.settings.data.refresh > 0;
            }
            // The charts of every page show the last minute without holes.
            if due && !win.minimized() {
                self.read_performance(win);
            }
            self.tick_sensors(win);
            due = self.keep_still(win, due) && !self.just_arrived();
        }
        match e {
            Event::Layout => {
                // The window comes back, and its first picture tells about now.
                let back = self.unseen && !sight::unseen(win);
                if back {
                    win.turn_page();
                }
                self.narrow_scope(win);
                self.layout(win);
                if back {
                    self.arriving = true;
                    return self.event(win, Event::Timer(TICK));
                }
            }
            Event::SessionEnds => {
                self.history.keep();
                self.timeline.keep();
            }
            Event::Navigation => self.show_navigation(win)?,
            Event::Preferences => {
                self.show_icon(win);
                if self.file_page && self.report.is_some() {
                    self.show_report(win, win.selection(USERS));
                }
                self.render(win, false);
                self.sections.renew();
                if let Some(section) = self.sections.shown {
                    self.read_section(win, section);
                }
            }
            Event::Ready => self.ready(win),
            Event::Timer(sections::FORESEE) => self.foresee_publishers(win),
            Event::Timer(landing::WATCH) => self.watch_landing(win, Instant::now()),
            Event::Timer(inspection::SLOW) => self.slow_inspection(win),
            Event::Timer(restart::WATCH) => self.watch_restart(win),
            Event::Timer(hint::TIMER) => self.tick_hint(win),
            Event::Timer(glide::TIMER) => self.glide(win),
            Event::Timer(cursor::STAY) => self.chart_stay(win),
            Event::Dismiss(_) => self.hint.dismiss(win),
            Event::Timer(TICK) if self.properties.is_some() => {
                self.check_properties(win);
                if due {
                    self.read_resources(win);
                }
            }
            Event::Timer(TICK) if !due => {}
            Event::Timer(TICK) => match self.sections.shown {
                Some(section) => self.tick_section(win, section),
                None => self.refresh(win),
            },
            Event::Button(id @ sections::NAV..=sections::LAST) => {
                if let Some(section) = Section::at(id, sections::NAV) {
                    self.open_section(win, section);
                } else if let Some(section) = self.sections.shown {
                    self.section_action(win, section, id);
                }
            }
            Event::Travel(back, _) => self.travel(win, back),
            Event::Button(id @ GROUP..=GROUPS_END) => self.toggle_navigation(win, id, None),
            Event::Button(id) if sections::volumes::IDS.contains(&id) => {
                self.storage_action(win, id)
            }
            Event::Button(REFRESH) if let Some(section) = self.sections.shown => {
                self.read_section(win, section)
            }
            Event::Selection(activity::LIST) => self.activity_selected(win),
            Event::Selection(sections::launch::LIST) => self.launch_selected(win),
            Event::Selection(id @ sections::LIST..=sections::LAST) => {
                if let Some(section) = self.sections.shown.filter(|s| s.list() == id) {
                    self.section_selected(win, section);
                }
            }
            Event::Focus(id) if !by_mouse() => {
                let bare = [Section::Storage, Section::Hardware];
                if let Some(section) = bare.into_iter().find(|s| s.list() == id) {
                    self.choose_first(win, section);
                }
            }
            Event::Context(_, Some(point)) if self.over_header(win, point) => {
                self.sort_menu(win, Some(point))?;
            }
            Event::Context(id, point) if self.details_visible(id) => {
                self.process_menu(win, id, point)?;
            }
            // With Ctrl held, a double click leaves another row chosen.
            Event::Open(sections::several::DETAILS, row)
                if win.selection(sections::several::DETAILS) != Some(row) => {}
            Event::Open(id, row) if self.details_visible(id) => {
                if id != Section::Users.list() || !self.unfold(win, Some(row), None) {
                    self.open_properties(win);
                }
            }
            Event::Context(activity::LIST, point) => {
                self.process_menu(win, activity::LIST, point)?;
            }
            Event::Context(id, point) if id == Section::Network.list() => {
                self.connection_menu(win, point)?;
            }
            Event::Context(id, point) if id == Section::Storage.list() => {
                self.volume_menu(win, point)?;
            }
            Event::Open(id, row) if id == Section::Network.list() => {
                self.fold(win, Section::Network, row, None);
            }
            Event::Open(id, _) if id == Section::Storage.list() => self.open_volume(win),
            Event::Open(activity::LIST, _) => self.open_properties(win),
            Event::Open(id, _) if id == Section::Hardware.list() => {
                self.open_device(win);
                if self.sections.shown != Some(Section::Hardware) {
                    self.sections.led = Some(unsafe { GetMessageTime() } as u32);
                }
            }
            Event::Open(id, _) if id == Section::Sensors.list() => self.open_sensor(win),
            Event::Open(id, _) if id == Section::System.list() => self.open_tool(win),
            Event::Open(id, _) if id == Section::History.list() => self.find_program(win),
            Event::Open(id, _) if id == Section::Services.list() => self.open_host(win),
            Event::Column(activity::LIST, column) => self.activity_column(win, column),
            Event::Column(sections::launch::LIST, column) => self.launch_column(win, column),
            Event::Column(id @ sections::LIST..=sections::LAST, column) => {
                if let Some(section) = self.sections.shown.filter(|s| s.list() == id) {
                    self.section_column(win, section, column);
                }
            }
            Event::ColumnMoved(id, from, to) if id == Section::Details.list() => {
                self.move_column(win, from, to);
            }
            Event::Button(NEW_TASK) => crate::message::run::show(win.handle, win.uk()),
            Event::Button(id @ properties::FIRST..=properties::LAST) => {
                self.property_action(win, id)?
            }
            Event::Change(modules::FILTER) => {
                if let Some(page) = &self.properties {
                    page.modules.render(win);
                }
            }
            Event::Change(handles::FILTER) => {
                if let Some(page) = &self.properties {
                    page.open.render(win);
                }
            }
            Event::Selection(handles::LIST) => self.handle_selected(win),
            Event::Context(handles::LIST, point) => self.handle_menu(win, point)?,
            Event::Selection(modules::LIST) => self.module_selected(win),
            Event::Context(modules::LIST, point) => self.module_menu(win, point)?,
            Event::Button(PROPERTY_BACK | PROCS) if self.properties.is_some() => {
                self.close_properties(win)
            }
            Event::Button(PROPERTY_BACK) => self.performance_back(win),
            Event::Button(OPEN_LOCATION) => {
                self.check_properties(win);
                if let Some(page) = &self.properties
                    && page.can_reveal()
                {
                    context::show_location(win, &page.row);
                }
            }
            Event::Button(_) | Event::Change(SEARCH) | Event::Column(TABLE, _)
                if self.properties.is_some() => {}
            Event::Button(PROCS) => self.switch(win, false),
            // The list, or a file check beside it, is already on the screen.
            Event::Processes if self.processes_visible(win) => {}
            Event::Processes => {
                let elsewhere = match &self.properties {
                    Some(page) => page.section.is_some(),
                    None => self.sections.shown.is_some(),
                };
                self.switch(win, false);
                // An old query would hide what the shortcut is pressed for.
                if elsewhere {
                    win.text(SEARCH, "");
                    self.filter_changed(win);
                }
            }
            Event::Button(CLEAR_SEARCH) if win.tab_stop(CLEAR_SEARCH) => {
                win.focus(SEARCH);
                win.text(SEARCH, "");
            }
            Event::Button(FILE) if self.file_page => self.switch(win, false),
            Event::Button(STATUS_FILE) => {
                self.model.windowed = !self.model.windowed;
                self.model.rebuild();
                self.keep_several(TABLE);
                if self.model.index(self.selected.as_ref()).is_none() {
                    self.selected = None;
                }
                self.layout(win);
                self.render(win, true);
            }
            Event::Button(FILE | BROWSE) => self.browse(win),
            Event::Button(DISMISS) => self.switch(win, false),
            Event::Button(CHECK_AGAIN) if self.slow && self.checking() => {
                self.cancel_inspection(win);
            }
            Event::Button(CHECK_AGAIN | RECHECK) if self.file_page => {
                self.inspect(win, self.file.clone())
            }
            Event::Button(COPY_FILE) => {
                if let Some(file) = &self.file {
                    crate::clipboard::copy(win.handle, &file.path().to_string_lossy())?;
                }
            }
            Event::Button(SHOW_FILE) if self.origin && self.return_to_files() => {}
            Event::Button(SHOW_FILE) => {
                if let Some(item) = self.diagnostic_file()
                    && let Err(error) = super::reveal(item)
                {
                    let note = win.tr("Cannot open Files.", "Не вдалося відкрити Провідник.");
                    win.error(&format!("{note}\n{}", win.why(&error)));
                }
            }
            Event::Button(GO_TO_WINDOW) if self.file_page => self.switch_to_user(win),
            Event::Button(OWNER_PROPERTIES | GLANCE_ALL) => self.open_checked(win),
            Event::Open(GLANCE, n) if win.selection(GLANCE) == Some(n) => self.open_glance(win),
            Event::Button(REVIEW) if self.file_page => self.review_rights(win),
            Event::Button(END_USER) if self.file_page => self.end_user(win),
            Event::Open(USERS, n)
                if self.file_page
                    && self.properties.is_none()
                    && win.selection(USERS) == Some(n) =>
            {
                self.switch_to_user(win)
            }
            Event::Button(FIND) => self.offer_windows(win)?,
            Event::Button(MORE) if self.processes_visible(win) => self.more_menu(win)?,
            Event::Button(EFFICIENT) if self.processes_visible(win) => self.toggle_efficiency(win),
            Event::Button(REFRESH) => self.refresh(win),
            Event::Context(TABLE, point) if self.processes_visible(win) => {
                self.process_menu(win, TABLE, point)?;
            }
            Event::Selection(USERS) if self.file_page => {
                if self.scoped() {
                    self.layout(win);
                }
                self.user_detail(win);
                self.choose_same(win, USERS);
            }
            Event::Button(ALL_PROCESSES) => self.show_all(win),
            Event::Button(CHOOSE) if matches!(self.selected, Some(Key::Group(_))) => {
                self.offer_members(win)
            }
            Event::Button(CHOOSE) if !self.file_page => self.end_processes(win),
            Event::Button(RESUME) if self.can_resume(win) => self.resume(win),
            Event::Inspect(path) => self.inspect(win, path),
            Event::Selection(TABLE) if self.processes_visible(win) => {
                self.picking = None;
                self.selected = win
                    .selection(TABLE)
                    .and_then(|n| self.model.rows.get(n))
                    .and_then(|r| r.key.clone());
                if self.choose_several(win, TABLE) {
                    self.detail(win);
                } else {
                    self.keep_several(TABLE);
                    self.render(win, false);
                }
                self.choose_same(win, TABLE);
            }
            Event::Open(TABLE, n) => self.activate_table(win, Some(n)),
            Event::Column(TABLE, n) if n < 9 => {
                self.model.descending = if self.model.sort == n {
                    !self.model.descending
                } else {
                    n >= 2
                };
                self.model.sort = n;
                self.model.rebuild();
                self.render(win, true);
            }
            Event::Change(SEARCH) => self.filter_changed(win),
            _ => {}
        }
        if std::mem::take(&mut self.arriving) && !cfg!(test) {
            self.arrive(win);
        }
        self.describe_off(win);
        Ok(())
    }

    fn filter_pointer(&mut self, win: &Window, id: u16, msg: &MSG) -> bool {
        self.follow(id, msg);
        self.hint.pointer(win, id, msg);
        self.aim_pointer(win, id, msg);
        self.startup_pointer(win, id, msg);
        self.foresee_activity(id, msg);
        if self.second_press(msg) {
            return true;
        }
        if self.chart_pointer(win, id, msg)
            || self.days_pointer(win, id, msg)
            || self.total_pointer(win, msg)
        {
            return true;
        }
        // Two clicks on the arrow of a tree never open the properties.
        if matches!(msg.message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK)
            && id == Section::Details.list()
            && self.tree_pointer(win, msg)
        {
            return true;
        }
        if msg.message == WM_LBUTTONDOWN {
            let arrow = (win.px(10)..win.px(36)).contains(&i32::from(msg.lParam.0 as i16));
            if arrow && id == Section::Users.list() && msg.hwnd == win.child(id) {
                return self.unfold(win, win.row_at(id, msg.pt), None);
            }
            if arrow
                && id == Section::Network.list()
                && msg.hwnd == win.child(id)
                && let Some(row) = win.row_at(id, msg.pt)
            {
                return self.fold(win, Section::Network, row, None);
            }
            if id == Section::Sensors.list()
                && let Some(row) = win.row_at(id, msg.pt)
                && self.device_pointer(win, row, msg)
            {
                return true;
            }
            if self.launch_pointer(win, id, msg) {
                return true;
            }
            let row = if id == TABLE && msg.hwnd == win.child(TABLE) {
                if self.owner_pointer(win, msg.pt) {
                    return true;
                }
                win.row_at(TABLE, msg.pt)
            } else {
                None
            };
            if let Some(row) = row
                && arrow
                && self.toggle_group(win, row)
            {
                return true;
            }
            self.remember_press(row);
        }
        false
    }

    fn pointer(&mut self, _: &Window, id: u16, msg: u32) {
        if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN) && id == TABLE {
            self.holding = true;
            self.picking = None;
        } else if matches!(msg, WM_LBUTTONUP | WM_RBUTTONUP) {
            self.holding = false;
        }
    }

    fn key_with_modifiers(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> bool {
        self.hint.key(win, key);
        if key == VK_ESCAPE && self.cancel_aim() {
            return true;
        }
        self.note_place();
        if mods.alt && !mods.ctrl && !mods.shift && matches!(key, VK_LEFT | VK_RIGHT) {
            self.travel(win, key == VK_LEFT);
            return true;
        }
        // Windows would choose every process of the computer.
        if key == VK_A && mods.ctrl && matches!(id, TABLE | sections::several::DETAILS) {
            return true;
        }
        if key == VK_F6 && !mods.ctrl && !mods.alt {
            win.focus(view::section_target(win, id, mods.shift));
            return true;
        }
        if matches!(id, GROUP..=GROUPS_END) && matches!(key, VK_LEFT | VK_RIGHT) && mods.plain() {
            self.toggle_navigation(win, id, Some(key == VK_LEFT));
            return true;
        }
        if key == VK_S && mods.ctrl && mods.shift && !mods.alt {
            // Nothing depends on a menu that could not be shown.
            let _ = self.sort_menu(win, None);
            return true;
        }
        if self.properties.is_some() && self.property_key(win, key, id, mods) {
            return true;
        }
        if key == VK_TAB && mods.ctrl && !mods.alt {
            self.next_section(win, mods.shift);
            return true;
        }
        if let Some(section) = self.sections.shown {
            return self.section_key(win, section, key, id, mods);
        }
        if self.properties.is_some() {
            return false;
        }
        if id == TABLE && mods.plain() && self.picking_key(win, key) {
            return true;
        }
        match key {
            VK_RETURN if id == USERS && self.file_page && mods.alt => {
                self.open_owner_properties(win)
            }
            VK_RETURN if id == GLANCE => self.open_glance(win),
            VK_RETURN if id == TABLE && mods.alt => self.open_properties(win),
            VK_F5 if self.file_page => self.inspect(win, self.file.clone()),
            VK_F5 => self.refresh(win),
            VK_F if mods.ctrl && self.processes_visible(win) => win.select_all(SEARCH),
            VK_ESCAPE if id == SEARCH && self.model.filter.is_empty() => win.focus(TABLE),
            VK_ESCAPE if id == SEARCH => win.text(SEARCH, ""),
            VK_ESCAPE if self.file_page => self.switch(win, false),
            VK_ESCAPE if !self.model.filter.is_empty() => win.text(SEARCH, ""),
            VK_RETURN | VK_DOWN if id == SEARCH => self.focus_matches(win),
            VK_RETURN if id == USERS && self.file_page => self.switch_to_user(win),
            VK_RETURN if id == TABLE && mods.plain() => self.activate_table(win, None),
            VK_RIGHT | VK_LEFT if id == TABLE => self.expand(win, Some(key == VK_RIGHT)),
            VK_DELETE if id == TABLE && mods.plain() && !self.file_page => self.end_processes(win),
            VK_ESCAPE => {}
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_file_requests_never_become_a_command() {
        for bytes in [&[][..], &[0], &[1, 0, 0, 0], &[65, 0, 66, 0]] {
            assert!(decode_path(bytes).is_none());
        }
        let path = r"C:\папка з пробілом\акт.txt";
        let bytes: Vec<u8> = path.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode_path(&bytes), Some(PathBuf::from(path)));
        assert!(decode_path(&vec![1; 65536]).is_none());
    }
}
