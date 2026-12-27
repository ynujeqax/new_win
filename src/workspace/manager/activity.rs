//! Which processes read and write now, beside the volumes of the Storage page.
//! Windows counts files, network and devices together here. The disk share alone
//! needs administrator rights, so the heading must not call this disk activity.
use super::{
    performance::bytes,
    sections::{NAV, Section},
    *,
};
use crate::{
    theme::size,
    workspace::{
        controls::{self, Grid},
        process_model::{Row, by_letters},
    },
};
use new_win::native::{
    details::{self, Transfer},
    processes::Process,
};
use std::collections::HashMap;

pub(super) const LIST: u16 = performance::END + 1;

type Instance = (u32, u64);

/// The columns as in the design: a name, a number, a path and three speeds.
pub(super) const COLUMNS: [(&str, &str); 6] = [
    ("Process", "Процес"),
    ("PID", "PID"),
    ("Path", "Шлях"),
    ("Read", "Читання"),
    ("Write", "Запис"),
    ("Total", "Разом"),
];
const TOTAL: usize = 5;

/// Files are read and written in bursts. A line stays between two of them, or
/// the table would blink.
const REST: Duration = Duration::from_secs(10);
/// A speed over a longer pause would not be the present one.
const PAUSE: Duration = Duration::from_secs(3);

/// The column that sorts the table and whether its greatest value is first.
#[derive(Clone, Copy)]
struct Order(usize, bool);

impl Default for Order {
    fn default() -> Self {
        Self(TOTAL, true)
    }
}

#[derive(Default)]
pub(super) struct Activity {
    last: HashMap<Instance, [u64; 2]>,
    at: Option<Instant>,
    /// In the order of the table.
    rows: Vec<Rate>,
    order: Order,
    /// Stays until the process ends, also while it moves nothing.
    chosen: Option<Row>,
    pub(super) reading: bool,
}

pub(super) type Taken = (io::Result<Vec<Transfer>>, Instant);

fn take() -> Taken {
    if scene::on() {
        let (found, at) = scene::transfers();
        return (Ok(found), at);
    }
    (details::transfers(), Instant::now())
}

#[derive(Clone, Debug, PartialEq)]
struct Rate {
    instance: Instance,
    name: String,
    image: Option<PathBuf>,
    /// Bytes per second.
    read: f64,
    written: f64,
    paused: bool,
    /// When it last moved something.
    moved: Instant,
}

pub(super) fn create(win: &Window) {
    win.later(LIST, table);
}

fn table(win: &Window) -> Result<()> {
    win.list(LIST, &COLUMNS, &[1, 3, 4, 5])?;
    win.name_table(LIST, ("Activity by process", "Активність процесів"));
    let list = win.child(LIST);
    controls::header_height(list, 38);
    let grid = Grid {
        row: size::ROW_STEP,
        icon: 22,
        name: 55,
        head: 55,
        lead: 2,
        inset: 6,
        trail: 17,
        second: Some(57),
        end: 28,
        path: Some(2),
        strong: true,
        large: false,
        cards: false,
    };
    controls::grid(list, LIST, grid);
    Ok(())
}

impl Activity {
    /// Forgets the speeds, not what the user has chosen.
    fn begin(&mut self) {
        *self = Self {
            reading: self.reading,
            order: self.order,
            chosen: self.chosen.take(),
            ..Default::default()
        };
    }

    fn recent(&self) -> bool {
        self.at.is_some_and(|at| at.elapsed() < PAUSE)
    }

    fn chosen(&self) -> Option<Instance> {
        match self.chosen.as_ref()?.key {
            Some(Key::Process(pid, started)) => Some((pid, started)),
            _ => None,
        }
    }

    /// The first sample only starts the measurement. A process that rests for a
    /// moment keeps its line, under the mouse and as the chosen one always.
    fn update(&mut self, found: Vec<Transfer>, at: Instant, steady: bool) {
        let seconds = self.at.map(|last| (at - last).as_secs_f64());
        let mut now = HashMap::new();
        let chosen = self.chosen();
        let lines = self.rows.drain(..).map(|r| (r.instance, r.moved));
        let before: HashMap<_, _> = lines.collect();
        for one in found {
            // Only a process that has ended has no numbers.
            let (Some(started), Some(bytes)) = (one.started, one.bytes) else {
                continue;
            };
            let instance = (one.pid, started);
            if let Some(seconds) = seconds.filter(|s| *s > 0.0) {
                // One that was not there before has begun from nothing.
                let last = self.last.get(&instance).copied().unwrap_or_default();
                let rate = |n: usize| bytes[n].saturating_sub(last[n]) as f64 / seconds;
                let (read, written) = (rate(0), rate(1));
                let last = before.get(&instance).copied();
                let moved = last.filter(|_| read + written == 0.0).unwrap_or(at);
                let rests = last.is_some_and(|last| steady || at - last < REST);
                if read + written > 0.0 || rests || chosen == Some(instance) {
                    self.rows.push(Rate {
                        instance,
                        name: one.name,
                        image: one.image,
                        read,
                        written,
                        paused: one.paused,
                        moved,
                    });
                }
            }
            now.insert(instance, bytes);
        }
        self.last = now;
        self.at = Some(at);
    }
}

impl Manager {
    /// The mouse comes to the name of the page. A speed needs two moments, and
    /// the first of them can be now, so the page has less to wait for.
    pub(super) fn foresee_activity(&mut self, id: u16, msg: &MSG) {
        let comes = msg.message == WM_MOUSEMOVE && id == NAV + Section::Storage as u16;
        let known = self.activity.reading || self.activity.recent();
        if comes && !known && self.sections.shown != Some(Section::Storage) {
            self.activity.begin();
            self.activity.reading = self.jobs.submit(|| Reply::Activity(vec![take()]));
        }
    }

    /// A long pause on another page must not be averaged into the first value.
    pub(super) fn open_activity(&mut self, win: &Window) {
        if !self.activity.recent() {
            self.activity.begin();
        }
        self.render_activity(win);
        self.read_activity();
    }

    pub(super) fn read_activity(&mut self) {
        if self.activity.reading {
            return;
        }
        let last = self.activity.at;
        self.activity.reading = self.jobs.submit(move || {
            let mut found = Vec::new();
            if last.is_none() {
                found.push(take());
            }
            let passed = last.map_or_default(|at| at.elapsed());
            std::thread::sleep(reading::SPAN.saturating_sub(passed));
            found.push(take());
            Reply::Activity(found)
        });
    }

    pub(super) fn activity_read(&mut self, win: &Window, found: Vec<Taken>) {
        self.activity.reading = false;
        let foreseen = self.activity.at.is_none() && found.len() == 1;
        // The lines must not change places under the mouse.
        let steady = self.pointing(LIST);
        let lines = self.activity.rows.iter().filter(|_| steady);
        let places = lines.map(|r| r.instance).zip(0..).collect();
        for (found, at) in found {
            match found {
                Ok(found) => self.activity.update(found, at, steady),
                // Old speeds would look current.
                Err(_) => {
                    self.activity = Activity {
                        order: self.activity.order,
                        ..Default::default()
                    }
                }
            }
        }
        self.sort_activity(&places);
        self.follow_chosen();
        if self.sections.shown == Some(Section::Storage) {
            if foreseen {
                // The page has opened meanwhile and needs the other moment.
                return self.read_activity();
            }
            self.render_activity(win);
            self.load_icons(win);
            self.section_detail(win, Section::Storage);
        }
    }

    /// What the search field leaves of the table.
    fn rates(&self) -> Vec<&Rate> {
        let query = self.sections.query(Section::Storage);
        let rows = self.activity.rows.iter();
        rows.filter(|r| {
            let (pid, started) = r.instance;
            let image = r.image.as_ref();
            self.model
                .found(&query, (pid, Some(started)), &r.name, image)
        })
        .collect()
    }

    /// In the chosen order, below the lines that keep their places.
    fn sort_activity(&mut self, places: &HashMap<Instance, usize>) {
        // Every title is looked up among all processes, so only once.
        let rows = self.activity.rows.iter();
        let titles: HashMap<_, _> = rows
            .map(|r| (r.instance, self.model.title(r.instance.0, &r.name)))
            .collect();
        let by_title = |a: &Rate, b: &Rate| by_letters(&titles[&a.instance], &titles[&b.instance]);
        let place = |r: &Rate| places.get(&r.instance).copied().unwrap_or(usize::MAX);
        let Order(column, descending) = self.activity.order;
        self.activity.rows.sort_by(|a, b| {
            let order = match column {
                0 => by_title(a, b),
                1 => a.instance.0.cmp(&b.instance.0),
                2 => a.image.cmp(&b.image),
                3 => a.read.total_cmp(&b.read),
                4 => a.written.total_cmp(&b.written),
                _ => (a.read + a.written).total_cmp(&(b.read + b.written)),
            };
            let order = if descending { order.reverse() } else { order };
            // Many rest at once. They stand by their names in both directions.
            place(a)
                .cmp(&place(b))
                .then(order)
                .then_with(|| by_title(a, b))
                .then(a.instance.0.cmp(&b.instance.0))
        });
    }

    pub(super) fn activity_order(&self) -> (usize, bool) {
        let Order(column, descending) = self.activity.order;
        (column, descending)
    }

    /// The first click on speeds shows the greatest ones.
    pub(super) fn activity_column(&mut self, win: &Window, column: usize) {
        let Order(before, descending) = self.activity.order;
        self.activity.order = Order(
            column,
            if before == column {
                !descending
            } else {
                column > 2
            },
        );
        self.sort_activity(&HashMap::new());
        self.render_activity(win);
    }

    pub(super) fn render_activity(&self, win: &Window) {
        let a = &self.activity;
        let shown = self.rates();
        let state = |r: &Rate| match r.paused {
            true => win.tr("Suspended", "Призупинено"),
            false => "",
        };
        let rows: Vec<_> = shown
            .iter()
            .map(|r| {
                let title = self.model.title(r.instance.0, &r.name);
                vec![
                    format!("{title} {}", state(r)).trim_end().to_owned(),
                    r.instance.0.to_string(),
                    r.image
                        .as_ref()
                        .map_or("—".into(), |p| p.display().to_string()),
                    bytes(win, r.read),
                    bytes(win, r.written),
                    bytes(win, r.read + r.written),
                ]
            })
            .collect();
        let chosen = a.chosen();
        let selected = shown.iter().position(|r| Some(r.instance) == chosen);
        // The same icon as in the table of processes.
        let program = |r: &Rate| {
            let own = self.model.signs.get(&r.instance.0).cloned();
            own.or_else(|| self.model.program(r.instance.0, &r.name))
        };
        let all: f64 = a.rows.iter().map(|r| r.read + r.written).sum();
        let zeros = |r: &Rate| {
            let speeds = (3..).zip([r.read, r.written, r.read + r.written]);
            speeds.filter(|s| s.1 == 0.0).map(|s| 1 << s.0).sum()
        };
        let marks = shown.iter().map(|r| rows::Mark {
            tint: (r.read + r.written > 0.0).then_some((TOTAL, rows::TRAFFIC)),
            zeros: zeros(r),
            // Alone in the table a little would look like a full load. The
            // list of processes begins with the same megabyte.
            share: ((r.read + r.written) / all.max(1_048_576.0)) as f32,
            suffix: state(r).into(),
            ..rows::Mark::program(program(r))
        });
        let marks = marks.collect();
        let icons = self.icons.shared();
        win.rows(
            LIST,
            Rc::new(rows::Lines {
                rows,
                marks,
                icons,
                several: false,
            }),
            selected,
            false,
        );
        let Order(column, descending) = a.order;
        controls::sorted(win.child(LIST), LIST, column, descending);
        let words = if !shown.is_empty() || a.at.is_none() {
            None
        } else if !self.sections.query(Section::Storage).is_empty() {
            Some(sections::no_matches(win))
        } else {
            let title = win.tr("No activity now", "Зараз активності немає");
            Some([Section::Storage.mark(), title, ""])
        };
        controls::vacant(win.child(LIST), LIST, words);
    }

    pub(super) fn activity_files(&self) -> Vec<PathBuf> {
        let rows = self.activity.rows.iter();
        rows.filter_map(|r| self.model.program(r.instance.0, &r.name))
            .collect()
    }

    pub(super) fn activity_selected(&mut self, win: &Window) {
        let shown = self.rates();
        let row = win.selection(LIST).and_then(|n| shown.get(n));
        self.activity.chosen = row.map(|r| self.active(r));
    }

    /// From the search field to what it has found.
    pub(super) fn enter_activity(&mut self, win: &Window) {
        let (shown, chosen) = (self.rates(), self.activity.chosen());
        if !shown.iter().any(|r| Some(r.instance) == chosen) {
            self.activity.chosen = shown.first().map(|r| self.active(r));
            self.render_activity(win);
        }
        win.focus(LIST);
    }

    /// The process that the commands work on. One without a line on the screen
    /// is left alone.
    pub(super) fn chosen_active(&self) -> Option<&Row> {
        let own = self.activity.chosen()?;
        let shown = self.rates().iter().any(|r| r.instance == own);
        self.activity.chosen.as_ref().filter(|_| shown)
    }

    /// The newest state of the chosen process, until it has ended.
    fn follow_chosen(&mut self) {
        let Some(own) = self.activity.chosen() else {
            return;
        };
        if !self.activity.last.contains_key(&own) {
            self.activity.chosen = None;
        } else if let Some(rate) = self.activity.rows.iter().find(|r| r.instance == own) {
            self.activity.chosen = Some(self.active(rate));
        }
    }

    /// A line as the menu, the questions and the properties know a process.
    fn active(&self, own: &Rate) -> Row {
        // The properties measure the rest themselves.
        let process = Process {
            pid: own.instance.0,
            name: own.name.clone(),
            threads: 0,
            started: Some(own.instance.1),
            cpu_ticks: None,
            working_set: None,
            handles: None,
            bytes: None,
            efficient: false,
            image: own.image.clone(),
        };
        let known = self.model.sampled(&process);
        Row {
            // The last list of all processes can be older.
            paused: own.paused.into(),
            ..known.unwrap_or_else(|| Row::sample(&process, None))
        }
    }

    pub(super) fn layout_activity(&self, win: &Window, [x, top, wide, height]: [i32; 4]) {
        win.place(LIST, x, top, wide, height.max(0));
        let rate = (wide * 147 / 1000).clamp(96, 150);
        let wide = sections::without_bar(wide);
        let room = wide - 5 - 3 * rate;
        if room < 160 {
            // One speed with whole names says more than three with none.
            let widths = [wide - 5 - rate, 0, 0, 0, 0, rate + 5];
            return win.widths(LIST, &widths);
        }
        // The numbers and then the paths stand only where the names have enough.
        let number = if room >= 300 { 113 } else { 0 };
        let name = (room - number).min(300);
        let path = Some(room - number - name).filter(|w| *w >= 160);
        let name = room - number - path.unwrap_or(0);
        let widths = [name, number, path.unwrap_or(0), rate, rate, rate + 5];
        win.widths(LIST, &widths);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(pid: u32, started: u64, bytes: Option<[u64; 2]>) -> Transfer {
        Transfer {
            pid,
            started: Some(started),
            name: format!("{pid}.exe"),
            image: None,
            cpu_ticks: None,
            bytes,
            paused: false,
            session: None,
        }
    }

    /// One reading of all processes, each with what it has read and written.
    fn read(m: &mut Manager, win: &Window, at: Instant, all: &[(u32, [u64; 2])]) {
        let found = all.iter().map(|&(pid, bytes)| one(pid, 10, Some(bytes)));
        m.activity_read(win, vec![(Ok(found.collect()), at)]);
    }

    fn order(m: &Manager) -> Vec<u32> {
        m.rates().iter().map(|r| r.instance.0).collect()
    }

    #[test]
    fn speeds_belong_to_one_process_instance() {
        let mut a = Activity::default();
        let start = Instant::now();
        let first = [1, 2, 3, 4].map(|pid| one(pid, 10, Some([1000, 1000])));
        a.update(first.into(), start, false);
        assert!(a.rows.is_empty());
        a.update(
            vec![
                one(1, 10, Some([3000, 1000])),
                one(2, 10, Some([1000, 9000])),
                // The same number now belongs to a new process.
                one(3, 11, Some([500, 0])),
                one(4, 10, Some([1000, 1000])),
                one(5, 10, None),
            ],
            start + std::time::Duration::from_secs(2),
            false,
        );
        let found: Vec<_> = a
            .rows
            .iter()
            .map(|r| (r.instance.0, r.read, r.written))
            .collect();
        assert_eq!(found, [(1, 1000.0, 0.0), (2, 0.0, 4000.0), (3, 250.0, 0.0)]);
    }

    #[test]
    fn a_column_sorts_the_table_and_a_pause_keeps_the_order() {
        let work = || {
            let mut win = Window::isolated(Surface::Manager).unwrap();
            let mut m = Manager::new(&mut win).unwrap();
            m.open_section(&win, Section::Storage);
            let start = Instant::now();
            read(&mut m, &win, start, &[1, 2, 3].map(|pid| (pid, [0, 0])));
            let bytes = [(1, [5, 1]), (2, [1, 9]), (3, [2, 2])];
            let later = start + std::time::Duration::from_secs(1);
            read(&mut m, &win, later, &bytes);
            assert_eq!(order(&m), [2, 1, 3]);
            for (column, expected) in [(3, [1, 3, 2]), (3, [2, 3, 1]), (0, [1, 2, 3])] {
                m.event(&win, Event::Column(LIST, column)).unwrap();
                assert_eq!(order(&m), expected, "{column}");
            }
            // A pause starts the speeds again but keeps the order.
            m.activity.at = Some(start - PAUSE);
            m.open_activity(&win);
            assert_eq!((order(&m), m.activity_order()), (vec![], (0, false)));
        };
        std::thread::spawn(move || crate::message::tests::unseen(work))
            .join()
            .unwrap();
    }

    #[test]
    fn the_mouse_on_the_name_of_the_page_begins_the_speeds() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        let moved = MSG {
            message: WM_MOUSEMOVE,
            ..Default::default()
        };
        m.foresee_activity(NAV + Section::Services as u16, &moved);
        assert!(!m.activity.reading);
        m.foresee_activity(NAV + Section::Storage as u16, &moved);
        assert!(m.activity.reading);
        m.open_section(&win, Section::Storage);
        let start = Instant::now();
        read(&mut m, &win, start, &[(1, [0, 0])]);
        assert!(m.activity.reading, "the other moment");
        let later = start + Duration::from_secs(1);
        read(&mut m, &win, later, &[(1, [5, 0])]);
        assert_eq!(order(&m), [1]);
        // A moment later the speeds are still there.
        m.open_section(&win, Section::Services);
        m.open_section(&win, Section::Storage);
        assert_eq!(order(&m), [1]);
        Ok(())
    }

    #[test]
    fn lines_wait_under_the_mouse_and_the_chosen_process_stays_until_it_ends() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Section::Storage);
        let start = Instant::now();
        let second = |n| start + std::time::Duration::from_secs(n);
        let chosen = |m: &Manager| m.selected_row(&win).and_then(|row| row.pid);
        read(&mut m, &win, start, &[1, 2, 3].map(|pid| (pid, [0, 0])));
        read(
            &mut m,
            &win,
            second(1),
            &[(1, [9, 0]), (2, [5, 0]), (3, [0, 0])],
        );
        assert_eq!(order(&m), [1, 2]);
        // The second one is now the busiest and the first one rests. A new one
        // comes below them.
        m.mouse = Some((LIST, POINT::default(), Instant::now()));
        read(
            &mut m,
            &win,
            second(2),
            &[(1, [9, 0]), (2, [50, 0]), (3, [7, 0])],
        );
        assert_eq!(order(&m), [1, 2, 3]);
        m.mouse = None;
        read(
            &mut m,
            &win,
            second(3),
            &[(1, [9, 0]), (2, [51, 0]), (3, [9, 0])],
        );
        // The first one has moved something a moment ago.
        assert_eq!(order(&m), [3, 2, 1]);
        let blank = vec![vec![String::new(); COLUMNS.len()]; 3];
        win.rows(LIST, Rc::new(blank), Some(1), false);
        m.event(&win, Event::Selection(LIST))?;
        assert_eq!(chosen(&m), Some(2));
        read(
            &mut m,
            &win,
            second(4),
            &[(1, [9, 0]), (2, [51, 0]), (3, [10, 0])],
        );
        assert_eq!((order(&m), chosen(&m)), (vec![3, 1, 2], Some(2)));
        assert_eq!(win.selection(LIST), Some(2));
        // Under the mouse nothing goes, however long it rests.
        m.mouse = Some((LIST, POINT::default(), Instant::now()));
        let all = [(1, [9, 0]), (2, [51, 0]), (3, [10, 0])];
        read(&mut m, &win, second(12), &all);
        assert_eq!(order(&m), [3, 1, 2]);
        m.mouse = None;
        // A longer rest takes the line away, but not that of the chosen one.
        for (at, shown) in [(13, vec![2, 3]), (15, vec![2]), (16, vec![3, 2])] {
            let last = if at == 16 { 11 } else { 10 };
            let all = [(1, [9, 0]), (2, [51, 0]), (3, [last, 0])];
            read(&mut m, &win, second(at), &all);
            assert_eq!((order(&m), chosen(&m)), (shown, Some(2)), "{at}");
        }
        // No command works on a line that the search hides.
        win.text(SEARCH, "3.exe");
        m.section_query(&win, Section::Storage);
        assert_eq!((order(&m), chosen(&m)), (vec![3], None));
        win.text(SEARCH, "");
        m.section_query(&win, Section::Storage);
        assert_eq!(chosen(&m), Some(2));
        // The page starts to measure again. It still knows the process, but
        // Delete waits until there is a line to see.
        m.activity.at = Some(start - PAUSE);
        m.open_activity(&win);
        read(&mut m, &win, second(17), &[(2, [51, 0]), (3, [11, 0])]);
        assert_eq!((order(&m), chosen(&m)), (vec![], None));
        read(&mut m, &win, second(18), &[(2, [51, 0]), (3, [11, 0])]);
        assert_eq!((order(&m), chosen(&m)), (vec![2], Some(2)));
        read(&mut m, &win, second(19), &[(3, [11, 0])]);
        assert_eq!((order(&m), chosen(&m)), (vec![], None), "it has ended");
        assert!(m.activity.chosen.is_none());
        Ok(())
    }

    #[test]
    fn enter_in_the_search_chooses_a_process_and_on_it_opens_its_properties() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Section::Storage);
        let start = Instant::now();
        read(&mut m, &win, start, &[(1, [0, 0]), (2, [0, 0])]);
        let later = start + std::time::Duration::from_secs(1);
        read(&mut m, &win, later, &[(1, [5, 0]), (2, [9, 0])]);
        let plain = Modifiers::default();
        let storage = Section::Storage;
        m.open_properties(&win);
        assert!(m.properties.is_none(), "nothing is chosen");
        win.focus(SEARCH);
        assert!(m.section_key(&win, storage, VK_RETURN, SEARCH, plain));
        assert_eq!(m.activity.chosen(), Some((2, 10)));
        assert_eq!(m.sections.shown, Some(storage));
        assert!(m.section_key(&win, storage, VK_RETURN, LIST, plain));
        let page = m.properties.as_ref().unwrap();
        assert_eq!((page.section, m.sections.shown), (Some(storage), None));
        // The way back.
        m.event(&win, Event::Button(PROPERTY_BACK))?;
        assert_eq!(m.sections.shown, Some(storage));
        assert!(m.properties.is_none());
        Ok(())
    }

    #[test]
    fn controls_that_a_layout_hides_and_shows_appear_at_once_and_a_reading_leaves_them() {
        let work = || {
            let mut win = Window::isolated(Surface::Manager).unwrap();
            let mut m = Manager::new(&mut win).unwrap();
            win.unhide();
            m.open_section(&win, Section::Storage);
            let mut read = || {
                let data = sections::Data::Storage(Vec::new(), Vec::new(), Default::default());
                m.section_read(&win, Section::Storage, Ok(data));
                win.page_turned()
            };
            assert_eq!([read(), read()], [true, false]);
            m.layout(&win);
            assert!(win.page_turned());
        };
        std::thread::spawn(move || crate::message::tests::unseen(work))
            .join()
            .unwrap();
    }

    #[test]
    fn storage_shows_volumes_beside_processes_or_above_them_and_other_pages_neither() -> Result<()>
    {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        for (width, height) in [(1584, 960), (1000, 640), (700, 520)] {
            win.resize_hidden(win.px(width), win.px(height))?;
            m.open_section(&win, Section::Storage);
            let [x, y, w, h] = win.placed(LIST).unwrap();
            let [left, top, _, tall] = win.placed(Section::Storage.list()).unwrap();
            let beside = x + w <= left && y == top;
            let below = top + tall <= y;
            assert!(if width == 700 { below } else { beside }, "{width}");
            assert!(h >= 100, "{width}: {h}");
            assert!(win.tab_stop(LIST));
            m.open_section(&win, Section::Services);
            assert!(!win.tab_stop(LIST));
        }
        Ok(())
    }
}
