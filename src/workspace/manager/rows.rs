//! What the process table shows: names with program icons, tinted numbers
//! and the totals above the columns.
use super::*;
use crate::{
    ink,
    surface::Surface as Pixels,
    theme::sign,
    workspace::{
        controls::{self, Branch, Rows, Total, chart::Runs, meter::Meter, spec::Spec},
        process_model::Row,
    },
};
use new_win::native::shell;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;

pub(super) const CPU: u32 = 0xbdb0ff;
pub(super) const MEMORY: u32 = 0x83ccff;
pub(super) const GRAPHICS: u32 = 0x6be1bd;
pub(super) const TRAFFIC: u32 = 0xffca89;
/// Shown until the icon of a program is known.
pub(super) const PROGRAM: (&str, u32) = ("\u{ecaa}", 0xc0c0c0);
/// One minute of samples.
const HISTORY: usize = crate::ink::TREND;

/// The button for a single program, for a group and for a process in it.
const END: (&str, &str) = ("End task…", "Завершити процес…");
const CHOICE: (&str, &str) = ("Choose process…", "Вибрати процес…");
const END_PID: (&str, &str) = ("End PID", "Завершити PID");
/// How long a lower speed lasts before the marks grow again.
const CALM: Duration = Duration::from_secs(10);

/// Every icon takes two of the ten thousand drawing objects of a process.
const KEPT: usize = 512;

/// A missing icon is remembered as None, so it is asked for only once.
pub(super) type Known = Rc<RefCell<HashMap<PathBuf, Option<Rc<Pixels>>>>>;

#[derive(Default)]
pub(super) struct Icons {
    known: Known,
    pub(super) loading: bool,
}

impl Icons {
    pub(super) fn shared(&self) -> Known {
        self.known.clone()
    }

    /// Programs come and go while the window stays open for weeks. With too many
    /// icons only those of the open page stay. The own ones have no path.
    fn trim(&self, used: &[PathBuf]) {
        let mut known = self.known.borrow_mut();
        if known.len() > KEPT {
            let used: HashSet<_> = used.iter().collect();
            known.retain(|path, _| !path.is_absolute() || used.contains(path));
        }
    }

    pub(super) fn receive(&mut self, path: PathBuf, icon: Option<shell::Icon>) {
        let icon = icon.and_then(|icon| Pixels::from_icon(&icon)).map(Rc::new);
        self.known.borrow_mut().insert(path, icon);
    }

    /// The icon that a window of this program has on the bar, under its name.
    pub(super) fn own(&self, part: Surface, side: i32) -> Option<PathBuf> {
        if !matches!(part, Surface::Files | Surface::Manager) {
            return None;
        }
        let key = PathBuf::from(format!("{part:?}"));
        let mut known = self.known.borrow_mut();
        let icon = known.entry(key.clone());
        icon.or_insert_with(|| brand(&key, side));
        Some(key)
    }
}

/// An icon by the name that `Icons::own` gives it.
pub(super) fn brand(key: &Path, side: i32) -> Option<Rc<Pixels>> {
    let area = RECT {
        right: side,
        bottom: side,
        ..Default::default()
    };
    let paint = |dc| {
        ink::brand(dc, area, key == Path::new("Files"));
    };
    Pixels::lifted((side, side), paint).map(Rc::new)
}

#[derive(Default)]
pub(super) struct Trends {
    cpu: VecDeque<f32>,
    memory: VecDeque<f32>,
    graphics: VecDeque<f32>,
    traffic: VecDeque<f32>,
    speed: Option<Scale>,
}

/// Bytes in a second of a full mark. It grows at once and shrinks later, so
/// the marks do not jump on every reading.
#[derive(Clone, Copy)]
struct Scale {
    top: f64,
    /// When the speed last needed this much.
    needed: Instant,
}

impl Scale {
    fn next(now: Option<Self>, peak: u64, at: Instant) -> Self {
        let top = performance::byte_ceiling((peak as f64).max(1_048_576.0));
        match now {
            Some(old) if top < old.top && at.saturating_duration_since(old.needed) < CALM => old,
            _ => Self { top, needed: at },
        }
    }
}

fn used((total, free): (u64, u64)) -> f32 {
    total.saturating_sub(free) as f32 / total.max(1) as f32
}

impl Trends {
    pub(super) fn speed(&self) -> f64 {
        self.speed.map_or(1.0, |s| s.top)
    }

    pub(super) fn push(&mut self, model: &Model) {
        if scene::on() && self.cpu.is_empty() {
            for [cpu, memory, graphics, traffic] in scene::trends(HISTORY - 1) {
                self.cpu.push_back(cpu);
                self.memory.push_back(memory);
                self.graphics.push_back(graphics);
                self.traffic.push_back(traffic);
            }
        }
        let peak = model.busiest_traffic();
        self.speed = Some(Scale::next(self.speed, peak, Instant::now()));
        let share = |v: Option<u32>| v.map(|v| v as f32 / 10000.0);
        for (values, next) in [
            (&mut self.cpu, share(model.overall)),
            (&mut self.memory, model.memory.map(used)),
            (&mut self.graphics, share(model.graphics())),
            (&mut self.traffic, model.traffic().map(|v| v as f32)),
        ] {
            values.extend(next);
            while values.len() > HISTORY {
                values.pop_front();
            }
        }
    }
}

pub(super) struct Processes {
    rows: Vec<Row>,
    icons: Known,
    /// Bytes of a full mark.
    memory: Option<f64>,
    traffic: f64,
    speeds: Vec<String>,
    uk: bool,
    /// Whether the state has its own column. Otherwise it follows the name.
    status: Rc<Cell<bool>>,
    /// How each process has opened the checked file, when only its users are
    /// shown.
    access: Option<Vec<String>>,
    /// Which rows use the checked file.
    holds: Vec<bool>,
}

impl Processes {
    pub(super) fn new(
        (model, access, holders): (&Model, Option<Vec<String>>, &[look::Instance]),
        icons: Known,
        status: Rc<Cell<bool>>,
        traffic: f64,
        win: &Window,
    ) -> Self {
        Self {
            status,
            memory: model.memory.map(|(total, _)| total as f64),
            traffic,
            speeds: model.rows.iter().map(|r| speed(win, r.traffic)).collect(),
            holds: match holders {
                [] => vec![false; model.rows.len()],
                _ => model
                    .rows
                    .iter()
                    .map(|r| holds(model, r, holders))
                    .collect(),
            },
            // The larger icons of the users of a file are kept by file alone.
            rows: match access {
                Some(_) => model.rows.clone(),
                None => signed(model),
            },
            icons,
            uk: win.uk(),
            access,
        }
    }
}

impl Processes {
    /// Everything about the state of a row. The first one gives the mark.
    fn states(&self, row: usize) -> Vec<String> {
        let r = &self.rows[row];
        let word = |en: &str, uk: &str| if self.uk { uk } else { en }.to_owned();
        let paused = word("Suspended", "Призупинено");
        let paused = match r.group {
            Some((all, _)) if r.paused < all => format!("{paused} ({})", r.paused),
            _ => paused,
        };
        let all = [
            (r.hung, word("Not responding", "Не відповідає")),
            (self.holds[row], word("In use", "Файл відкрито")),
            (r.paused > 0, paused),
            (
                r.efficient && r.paused == 0,
                word("Efficiency", "Ефективність"),
            ),
        ];
        let now = all.into_iter().filter(|(now, _)| *now);
        now.map(|(_, state)| state).collect()
    }
}

/// A group answers for its processes.
fn holds(model: &Model, row: &Row, holders: &[look::Instance]) -> bool {
    let Some(key) = &row.key else { return false };
    model.members(key).iter().any(|user| holders.contains(user))
}

/// The rows with the files that give their icons.
fn signed(model: &Model) -> Vec<Row> {
    let mut rows = model.rows.clone();
    for row in &mut rows {
        row.image = model.sign(row);
    }
    rows
}

/// How one line of a page looks beside its text.
#[derive(Default)]
pub(super) struct Mark {
    /// The program that gives the icon.
    pub file: Option<PathBuf>,
    pub icon: Option<(&'static str, u32)>,
    pub band: bool,
    pub tint: Option<(usize, u32)>,
    /// The columns with a zero, one bit for each.
    pub zeros: u32,
    pub curve: Option<(usize, Runs, u32)>,
    /// The part of the whole that the coloured cell has.
    pub share: f32,
    pub link: Option<&'static str>,
    pub branch: Option<Branch>,
    /// See `Rows::depth`.
    pub depth: Option<usize>,
    /// The name is quiet: the line only leads to what was found below it.
    pub way: bool,
    /// The end of the name that is drawn smaller.
    pub suffix: String,
    /// The sign that says the same without room for the words.
    pub state: Option<(&'static str, u32)>,
    /// More about the cells of these columns, for the hint.
    pub hints: Vec<(usize, String)>,
    pub meter: Option<Meter>,
    pub spec: Option<Rc<Spec>>,
}

impl Mark {
    pub(super) fn program(file: Option<PathBuf>) -> Self {
        Self {
            file,
            icon: Some(PROGRAM),
            ..Default::default()
        }
    }
}

/// The table of a page.
pub(super) struct Lines {
    pub rows: Vec<Vec<String>>,
    pub marks: Vec<Mark>,
    pub icons: Known,
    /// Ctrl and Shift choose more than one line.
    pub several: bool,
}

impl Rows for Lines {
    fn len(&self) -> usize {
        self.rows.len()
    }

    fn several(&self) -> bool {
        self.several
    }

    fn value(&self, row: usize, column: usize) -> String {
        self.rows.value(row, column)
    }

    fn icon(&self, row: usize) -> Option<(&'static str, u32)> {
        self.marks.get(row)?.icon
    }

    fn thumbnail(&self, row: usize) -> Option<Rc<Pixels>> {
        let file = self.marks.get(row)?.file.as_ref()?;
        self.icons.borrow().get(file)?.clone()
    }

    fn band(&self, row: usize) -> bool {
        self.marks.get(row).is_some_and(|m| m.band)
    }

    fn tint(&self, row: usize, column: usize) -> Option<u32> {
        let mark = self.marks.get(row)?;
        let own = mark.tint.filter(|(n, _)| *n == column);
        // Nothing to see where the value is zero.
        let zero = mark.zeros >> column & 1 == 1;
        own.map(|(_, color)| color).or(zero.then_some(0xaeaeae))
    }

    fn heat(&self, row: usize, column: usize) -> Option<(f32, u32)> {
        let mark = self.marks.get(row)?;
        let (n, color) = mark.tint?;
        (n == column && mark.share > 0.0).then_some((mark.share, color))
    }

    fn curve(&self, row: usize, column: usize) -> Option<(&Runs, u32)> {
        let (n, runs, color) = self.marks.get(row)?.curve.as_ref()?;
        (*n == column).then_some((runs, *color))
    }

    fn state(&self, row: usize) -> Option<(&'static str, u32)> {
        self.marks.get(row)?.state
    }

    fn ruled(&self) -> bool {
        true
    }

    fn link(&self, row: usize) -> Option<&str> {
        self.marks.get(row)?.link
    }

    fn branch(&self, row: usize) -> Option<Branch> {
        self.marks.get(row)?.branch
    }

    fn depth(&self, row: usize) -> Option<usize> {
        self.marks.get(row)?.depth
    }

    fn cut(&self, row: usize) -> bool {
        self.marks.get(row).is_some_and(|m| m.way)
    }

    fn suffix(&self, row: usize) -> String {
        let mark = self.marks.get(row);
        mark.map_or(String::new(), |m| m.suffix.clone())
    }

    fn hint(&self, row: usize, column: usize) -> Option<String> {
        let hints = &self.marks.get(row)?.hints;
        let hint = hints.iter().find(|hint| hint.0 == column)?;
        Some(hint.1.clone())
    }

    fn meter(&self, row: usize) -> Option<&Meter> {
        self.marks.get(row)?.meter.as_ref()
    }

    fn spec(&self, row: usize) -> Option<&Spec> {
        self.marks.get(row)?.spec.as_deref()
    }
}

fn speed(win: &Window, value: Option<u64>) -> String {
    value.map_or("—".into(), |v| performance::bytes(win, v as f64))
}

pub(super) fn megabytes(bytes: usize, uk: bool) -> String {
    let value = bytes as f64 / 1048576.0;
    let unit = if uk { "МБ" } else { "MB" };
    // One that would be rounded to 10.0 is a whole number as well.
    if value < 9.95 {
        return amount(uk, format!("{value:.1} {unit}"));
    }
    amount(uk, format!("{} {unit}", grouped(value.round() as u64, uk)))
}

/// Up to six digits.
pub(super) fn grouped(value: u64, uk: bool) -> String {
    let mut digits = value.to_string();
    if digits.len() > 3 {
        digits.insert(digits.len() - 3, if uk { '\u{a0}' } else { ',' });
    }
    digits
}

/// What is wrong with a line or how many of its processes wait, for the end of
/// its name.
pub(super) fn trouble(r: &Row, uk: bool) -> String {
    let word = if uk {
        "призупинено"
    } else {
        "suspended"
    };
    match r.group {
        _ if r.hung && uk => "· не відповідає".into(),
        _ if r.hung => "· not responding".into(),
        _ if r.paused == 0 => String::new(),
        Some((all, _)) if r.paused < all => format!("· {} {word}", r.paused),
        _ => format!("· {word}"),
    }
}

impl Rows for Processes {
    fn len(&self) -> usize {
        self.rows.len()
    }

    fn several(&self) -> bool {
        self.access.is_none()
    }

    fn value(&self, row: usize, column: usize) -> String {
        let Some(r) = self.rows.get(row) else {
            return String::new();
        };
        match column {
            0 => match self.suffix(row) {
                end if end.is_empty() => r.title.clone(),
                end => format!("{} {end}", r.title),
            },
            1 => r.pid.map_or("—".into(), |n| n.to_string()),
            2 => percent(r.cpu, self.uk),
            3 => r.memory.map_or("—".into(), |n| {
                let sign = if r.partial { "≥ " } else { "" };
                format!("{sign}{}", megabytes(n, self.uk))
            }),
            4 => percent(r.graphics, self.uk),
            5 => self.speeds[row].clone(),
            6 => r.threads.to_string(),
            8 => r
                .engine
                .as_deref()
                .map_or_else(|| "—".into(), performance::engine_name),
            7 => self.states(row).join(", "),
            view::ACCESS => self
                .access
                .as_ref()
                .and_then(|all| all.get(row).cloned())
                .unwrap_or_default(),
            _ => String::new(),
        }
    }

    fn mark(&self, row: usize, column: usize) -> Option<&'static str> {
        let r = self.rows.get(row).filter(|_| column == 7)?;
        match r.paused {
            _ if r.hung => Some("\u{e7ba}"),
            _ if self.holds[row] => Some("\u{e1f6}"),
            0 => r.efficient.then_some("\u{ec0a}"),
            _ => Some("\u{e769}"),
        }
    }

    fn tint(&self, row: usize, column: usize) -> Option<u32> {
        let r = self.rows.get(row).filter(|_| self.access.is_none())?;
        let known = match column {
            2 => r.cpu? > 0,
            3 => r.memory? > 0,
            4 => r.graphics? > 0,
            5 => r.traffic? > 0,
            7 if r.hung => return Some(sign::DANGER),
            7 if self.holds[row] || r.paused > 0 => return Some(TRAFFIC),
            7 => return Some(GRAPHICS),
            _ => return None,
        };
        // Nothing to see where the value is zero.
        Some(if known { 0xf2f2f2 } else { 0xaeaeae })
    }

    fn suffix(&self, row: usize) -> String {
        let Some(r) = self.rows.get(row) else {
            return String::new();
        };
        let count = match (r.group, r.single_of.filter(|_| self.access.is_none())) {
            (Some((count, _)), _) => format!("({count})"),
            (None, Some(total)) => format!("(1/{total})"),
            _ => String::new(),
        };
        match self.status.get() {
            true => count,
            false => format!("{count} {}", trouble(r, self.uk)).trim().to_owned(),
        }
    }

    fn branch(&self, row: usize) -> Option<Branch> {
        // The users of a file are not in groups.
        let r = self.rows.get(row).filter(|_| self.access.is_none())?;
        Some(match r.group {
            Some((_, true)) => Branch::Open,
            Some((_, false)) => Branch::Closed,
            None if r.child => Branch::Child,
            None => Branch::Leaf,
        })
    }

    fn icon(&self, _row: usize) -> Option<(&'static str, u32)> {
        Some(PROGRAM)
    }

    fn ruled(&self) -> bool {
        // Otherwise the line belongs to the totals.
        self.access.is_some()
    }

    fn thumbnail(&self, row: usize) -> Option<Rc<Pixels>> {
        let path = self.rows.get(row)?.image.as_ref()?;
        self.icons.borrow().get(path)?.clone()
    }

    fn heat(&self, row: usize, column: usize) -> Option<(f32, u32)> {
        let r = self.rows.get(row).filter(|_| self.access.is_none())?;
        // A mark is a true share: twice the value is twice the length.
        let (value, top, color) = match column {
            2 => (f64::from(r.cpu?), 10000.0, CPU),
            3 => (r.memory? as f64, self.memory?, MEMORY),
            4 => (f64::from(r.graphics?), 10000.0, GRAPHICS),
            5 => (r.traffic? as f64, self.traffic, TRAFFIC),
            _ => return None,
        };
        // Less than a tenth of a percent is not seen and need not be drawn.
        let share = (value / top * 1000.0).round() / 1000.0;
        (top > 0.0).then_some((share as f32, color))
    }
}

impl Manager {
    /// Ask for a few icons and names at a time, so a refresh never waits long.
    pub(super) fn load_icons(&mut self, win: &Window) {
        if cfg!(test) || self.icons.loading {
            return;
        }
        let mut wanted = Vec::new();
        let files: Vec<PathBuf> = if let Some(section) = self.sections.shown {
            self.section_files(win, section)
        } else {
            // What is on screen goes first. A search needs the others too.
            let shown = self.model.rows.iter().filter_map(|r| r.image.as_ref());
            let known = self.icons.known.borrow();
            // Mostly every icon is known, and each reading asks here.
            let all = known.len() > KEPT;
            let files = shown.chain(self.model.images());
            let files = files.filter(|path| all || !known.contains_key(*path));
            files.cloned().collect()
        };
        // The names that the page of the startup sorts by.
        let files: Vec<_> = files.into_iter().chain(self.startup_files()).collect();
        self.icons.trim(&files);
        for path in files {
            if wanted.len() == 16 {
                break;
            }
            if !self.icons.known.borrow().contains_key(&path) && !wanted.contains(&path) {
                wanted.push(path);
            }
        }
        if wanted.is_empty() {
            return;
        }
        let side = win.px(18);
        self.icons.loading = self
            .jobs
            .submit(move || Reply::Icons(reading::look(&wanted, side)));
    }

    pub(super) fn show_totals(&self, win: &Window) {
        let list = win.child(TABLE);
        controls::sorted(list, TABLE, self.model.sort, self.model.descending);
        if self.scoped() {
            return controls::no_totals(list, TABLE);
        }
        let whole = |v: Option<f32>| {
            v.map_or("—".into(), |v| {
                win.percent(format_args!("{:.0}", v * 100.0))
            })
        };
        let overall = self.model.overall.map(|v| v as f32 / 10000.0);
        let share = |values: &VecDeque<f32>| values.iter().copied().collect();
        // A speed has no full value, the highest one takes its place.
        let speeds = {
            let top = self.usage.traffic.iter().copied().fold(1e6, f32::max) * 1.1;
            self.usage.traffic.iter().map(|v| v / top).collect()
        };
        let graphics = self.model.graphics().map(|v| v as f32 / 10000.0);
        for (column, text, trend, color) in [
            (2, whole(overall), share(&self.usage.cpu), CPU),
            (
                3,
                whole(self.model.memory.map(used)),
                share(&self.usage.memory),
                MEMORY,
            ),
            (4, whole(graphics), share(&self.usage.graphics), GRAPHICS),
            (5, speed(win, self.model.traffic()), speeds, TRAFFIC),
        ] {
            let total = Total { text, trend, color };
            controls::total(list, TABLE, column, total);
        }
    }

    /// A total opens its measurements. The name of the column below it sorts.
    pub(super) fn total_pointer(&mut self, win: &Window, msg: &MSG) -> bool {
        let list = win.child(TABLE);
        let inside = msg.hwnd == controls::header(list) && msg.message != WM_MOUSELEAVE;
        let point = msg.lParam.0;
        let point = (i32::from(point as i16), i32::from((point >> 16) as i16));
        let at = inside
            .then(|| controls::total_at(list, TABLE, point))
            .flatten();
        controls::hot_total(list, TABLE, at);
        match msg.message {
            WM_LBUTTONDOWN => {
                self.pressed_total = at;
                at.is_some()
            }
            WM_LBUTTONUP => {
                let pressed = self.pressed_total.take();
                if pressed.is_some() && pressed == at {
                    controls::hot_total(list, TABLE, None);
                    self.open_total(win, pressed);
                }
                pressed.is_some()
            }
            _ => false,
        }
    }

    fn open_total(&mut self, win: &Window, column: Option<usize>) {
        use performance::Resource;
        let resource = match column {
            Some(2) => Resource::Processor,
            Some(3) => Resource::Memory,
            Some(4) => Resource::Graphics,
            _ => return self.open_section(win, Section::Storage),
        };
        self.open_section(win, Section::Performance);
        self.show_resource(win, Some(resource));
    }

    /// The arrow opens a group without selecting it.
    pub(super) fn toggle_group(&mut self, win: &Window, row: usize) -> bool {
        let Some(Row {
            key: Some(Key::Group(image)),
            ..
        }) = self.model.rows.get(row)
        else {
            return false;
        };
        let group = image.clone();
        if !self.model.expanded.remove(&group) {
            self.model.expanded.insert(group.clone());
        }
        self.first_click = None;
        self.picking = None;
        let shown = self.model.index(self.selected.as_ref()).is_some();
        self.model.rebuild();
        // Closing a group over the chosen process leaves the group.
        if shown && self.model.index(self.selected.as_ref()).is_none() {
            self.selected = Some(Key::Group(group));
        }
        self.render(win, false);
        win.focus(TABLE);
        true
    }

    pub(super) fn of_group(&self) -> bool {
        matches!(self.selected, Some(Key::Group(_)))
    }

    /// What the button does with the selection. Only in an open group several
    /// lines have one name, there the number says which of them it ends.
    fn command_name(&self, win: &Window) -> String {
        let several = self.several().len();
        if several > 0 {
            return Self::end_all_name(win, several);
        }
        let index = self.model.index(self.selected.as_ref());
        let child = index.is_some_and(|n| self.model.rows[n].child);
        match self.selected {
            Some(Key::Group(_)) => win.tr(CHOICE.0, CHOICE.1).into(),
            Some(Key::Process(pid, _)) if child => {
                format!("{} {pid}…", win.tr(END_PID.0, END_PID.1))
            }
            _ => win.tr(END.0, END.1).into(),
        }
    }

    /// The button has room for each of its names, so nothing beside it moves
    /// with the selection. Only a number of six digits needs more.
    pub(super) fn command_width(&self, win: &Window) -> i32 {
        let usual = format!("{} 00000…", win.tr(END_PID.0, END_PID.1));
        [
            win.tr(END.0, END.1),
            win.tr(CHOICE.0, CHOICE.1),
            &usual,
            &self.command_name(win),
        ]
        .map(|name| foot::command_width(win, name, false))
        .into_iter()
        .fold(0, i32::max)
    }

    /// One button for the selection: open a group or end a single process.
    /// Returns whether it can be used now.
    pub(super) fn command(&self, win: &Window) -> bool {
        win.tool(
            CHOOSE,
            crate::workspace::chrome::Face::Tool,
            "",
            &self.command_name(win),
            false,
        );
        let chosen = || self.selected.is_some() || !self.several().is_empty();
        self.of_group() || !self.file_page && chosen()
    }

    /// Belongs to a single process, a group has no such command.
    pub(super) fn efficiency_button(&self, win: &Window) {
        let row = self.selected_row(win);
        let ready = row.is_some_and(|r| matches!(r.key, Some(Key::Process(..))));
        win.tool(
            EFFICIENT,
            crate::workspace::chrome::Face::Tool,
            "\u{ec0a}",
            win.tr("Efficiency mode", "Ефективність"),
            ready && row.is_some_and(|r| r.efficient),
        );
        if !ready && win.focused() == EFFICIENT {
            win.focus(TABLE);
        }
        win.enable(EFFICIENT, ready);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::controls::send;
    use windows::Win32::UI::Controls::HDM_GETITEMRECT;

    #[test]
    fn a_total_opens_its_measurements_and_the_name_below_sorts() -> Result<()> {
        use performance::Resource;
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.layout(&win);
        m.show_totals(&win);
        let hwnd = controls::header(win.child(TABLE));
        let at = |message, column: usize, y: i32| {
            let mut r = RECT::default();
            let data = std::ptr::from_mut(&mut r) as isize;
            assert_ne!(send(hwnd, HDM_GETITEMRECT, column, data), 0);
            let x = (r.left + r.right) / 2;
            MSG {
                hwnd,
                message,
                lParam: LPARAM((win.px(y) << 16 | x) as isize),
                ..Default::default()
            }
        };
        for (column, section, resource) in [
            (2, Section::Performance, Some(Resource::Processor)),
            (3, Section::Performance, Some(Resource::Memory)),
            (4, Section::Performance, Some(Resource::Graphics)),
            (5, Section::Storage, None),
        ] {
            // The name keeps the click for the sorting of Windows.
            assert!(!m.total_pointer(&win, &at(WM_LBUTTONDOWN, column, 55)));
            assert!(!m.total_pointer(&win, &at(WM_LBUTTONUP, column, 20)));
            // A press that ends on another total opens nothing.
            assert!(m.total_pointer(&win, &at(WM_LBUTTONDOWN, column, 20)));
            assert!(m.total_pointer(&win, &at(WM_LBUTTONUP, 7 - column, 20)));
            assert_eq!(m.sections.shown, None);
            assert!(m.total_pointer(&win, &at(WM_LBUTTONDOWN, column, 20)));
            assert!(m.total_pointer(&win, &at(WM_LBUTTONUP, column, 20)));
            assert_eq!(m.sections.shown, Some(section));
            if resource.is_some() {
                assert_eq!(m.performance.detail, resource);
            }
            m.switch(&win, false);
            assert_eq!(m.sections.shown, None);
        }
        assert!(!m.total_pointer(&win, &at(WM_LBUTTONDOWN, 0, 20)));
        Ok(())
    }
    #[test]
    fn a_mark_is_a_true_share_and_the_speed_scale_shrinks_after_a_calm_time() {
        const MB: f64 = 1_048_576.0;
        let start = Instant::now();
        let mut scale = None;
        // The last reading needs less, but the scale waits from the one before.
        for (second, speed, top) in [
            (0, 0.0, 1.0),
            (1, 42.6, 60.0),
            (2, 3.0, 60.0),
            (8, 61.0, 100.0),
            (17, 3.0, 100.0),
            (18, 3.0, 4.0),
        ] {
            let at = start + Duration::from_secs(second);
            let next = Scale::next(scale, (speed * MB) as u64, at);
            assert_eq!(next.top, top * MB, "second {second}");
            scale = Some(next);
        }

        let row = |memory| Row {
            key: None,
            label: String::new(),
            title: String::new(),
            pid: Some(7),
            cpu: Some(1840),
            memory,
            graphics: Some(6300),
            engine: None,
            traffic: Some(42),
            partial: false,
            paused: 0,
            hung: false,
            efficient: false,
            threads: 1,
            image: None,
            single_of: None,
            group: None,
            child: false,
            place: Default::default(),
        };
        let shown = |total| Processes {
            access: None,
            holds: vec![false, true],
            rows: vec![row(Some(4368)), row(None)],
            icons: Default::default(),
            memory: total,
            traffic: 50.0,
            speeds: Vec::new(),
            uk: false,
            status: Default::default(),
        };
        let share = |p: &Processes, column| p.heat(0, column).map(|(share, _)| share);
        let known = shown(Some(32768.0));
        assert_eq!(
            [2, 3, 4, 5].map(|n| share(&known, n).unwrap()),
            [0.184, 0.133, 0.63, 0.84]
        );
        assert!(known.heat(1, 3).is_none() && share(&shown(None), 3).is_none());

        // The checked file goes before the other states of its user.
        let mut both = shown(None);
        (both.rows[0].efficient, both.rows[1].efficient) = (true, true);
        assert_eq!(
            [0, 1].map(|n| both.value(n, 7)),
            ["Efficiency", "In use, Efficiency"]
        );
        assert_eq!(
            [0, 1].map(|n| both.mark(n, 7).unwrap()),
            ["\u{ec0a}", "\u{e1f6}"]
        );
        assert_eq!(
            [0, 1].map(|n| both.tint(n, 7)),
            [Some(GRAPHICS), Some(TRAFFIC)]
        );
    }
    #[test]
    fn icons_of_ended_programs_go_away_once_there_are_too_many() {
        let icons = Icons::default();
        let path = |n: usize| PathBuf::from(format!(r"C:\{n}.exe"));
        let fill = |count| {
            let all = (0..count).map(|n| (path(n), None));
            icons.known.borrow_mut().extend(all);
            icons.trim(&[path(1), path(KEPT + 9)]);
            icons.known.borrow().len()
        };
        icons.known.borrow_mut().insert("Files".into(), None);
        assert_eq!(fill(KEPT - 1), KEPT);
        assert_eq!(fill(KEPT), 2);
        assert!(icons.known.borrow().contains_key(Path::new("Files")));
    }

    #[test]
    fn sizes_are_short_and_groups_are_marked() {
        assert_eq!(megabytes(8 * 1024 * 1024, false), "8.0 MB");
        let almost = 1024 * 1024 * 10 - 1024 * 40;
        assert_eq!(megabytes(almost, false), "10 MB");
        assert_eq!(megabytes(4368 * 1024 * 1024, false), "4,368 MB");
        assert_eq!(megabytes(4368 * 1024 * 1024, true), "4\u{a0}368\u{a0}МБ");
    }
}
