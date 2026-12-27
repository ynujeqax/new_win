//! The panel beside the charts of the Performance page: the few programs that
//! use the most now, or for a longer period the ones that have used the most.
//! A point on the charts asks for its own time instead, under the mouse or
//! pinned. A narrow window leaves the charts alone.
use super::{
    performance::{self, FIRST, Resource, SIDE, TOP},
    sections::Section,
    *,
};
use crate::{
    theme::size,
    workspace::{
        chrome::Area,
        controls::{
            Button,
            sheet::{Sheet, file::Blank, most::Most},
        },
    },
};
use new_win::{
    load::Period,
    native::clock,
    usage::{self, Totals},
};
use std::{
    cell::Cell,
    collections::{HashMap, VecDeque},
};

pub(super) const WIDTH: i32 = 302;
/// One for every section. The first one also says why there is nothing.
const HEADS: u16 = SIDE + 1;
pub(super) const ROWS: u16 = HEADS + 4;
/// Three programs in each of four sections.
const LINES: usize = 12;
/// Since when the programs of a longer period are counted, or what is counted.
const SINCE: u16 = ROWS + LINES as u16;
pub(super) const COUNT: u16 = SINCE - SIDE + 1;

/// The heading of a section, and a thin line with the same space around it.
const HEAD: i32 = 32;
const BETWEEN: i32 = 2 * size::GAP + 1;

/// The height of the words that say why there is nothing.
const BLANK: i32 = 200;

/// The first heading stands beside the name of the first chart.
const START: i32 = TOP + 13;

/// Where the lines end. A remark stands beside the words at the foot of the
/// page.
fn bottom(a: &Area, remark: bool) -> i32 {
    if remark {
        a.h - 28 - size::ROW / 2
    } else {
        a.h - 2 * size::EDGE
    }
}

/// The width that the charts leave to the panel.
pub(super) fn width(a: &Area) -> i32 {
    if a.width >= 1160 && a.h >= 480 {
        WIDTH
    } else {
        0
    }
}

/// The height of a section. Its last line ends before its own gap.
fn high(lines: usize) -> i32 {
    HEAD + size::ROW_STEP * lines as i32 - (size::ROW_STEP - size::ROW)
}

/// The top of every section and how many programs each of them names. The first
/// ones answer who loads the computer, the others would only fill the panel.
/// Rather than one program in each the last sections are left out.
fn places(height: i32, sections: usize, lower: Option<i32>) -> (Vec<i32>, usize) {
    let fits = |count: usize, lines| {
        let count = count as i32;
        high(lines) * count + BETWEEN * (count - 1) <= height
    };
    let lines = |count| {
        let most = match count {
            1 => 10,
            2 => 5,
            _ => LINES / 4,
        };
        (1..=most).rev().find(|lines| fits(count, *lines))
    };
    let several = |count: &usize| lines(*count).is_some_and(|lines| lines > 1);
    let count = (2..=sections).rev().find(several).unwrap_or(1);
    let lines = lines(count).unwrap_or(1);
    let mut step = high(lines) + BETWEEN;
    let count = count as i32;
    // One half of them stands beside the first block, the other one beside the
    // blocks below it.
    if let Some(lower) = lower.filter(|_| count % 2 == 0) {
        let wide = (lower - TOP) / (count / 2);
        if wide > step && wide * (count - 1) + high(lines) <= height {
            step = wide;
        }
    }
    ((0..count).map(|n| START + step * n).collect(), lines)
}

/// What the programs of a section have in common. The live ones are kept in
/// lists of this order.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Use {
    Processor,
    Memory,
    Graphics,
    Traffic,
}
use Use::*;

impl Use {
    /// These are measured now.
    const LIVE: [Self; 4] = [Processor, Memory, Graphics, Traffic];
    /// The history of apps has sums of these.
    const LONG: [Self; 2] = [Processor, Traffic];

    fn of(resource: Resource) -> Self {
        match resource {
            Resource::Processor => Processor,
            Resource::Memory => Memory,
            Resource::Graphics => Graphics,
            Resource::Disk | Resource::Network => Traffic,
        }
    }

    fn resource(self) -> Option<Resource> {
        match self {
            Processor => Some(Resource::Processor),
            Memory => Some(Resource::Memory),
            Graphics => Some(Resource::Graphics),
            Traffic => None,
        }
    }

    fn mark(self) -> char {
        self.resource().map_or('\u{f001}', Resource::icon)
    }

    fn title(self, win: &Window, long: bool) -> &'static str {
        let (en, uk) = match (self, self.resource()) {
            (Processor, _) if long => ("CPU time", "Час процесора"),
            (_, Some(resource)) => resource.title(),
            _ => ("All I/O", "Ввід-вивід"),
        };
        win.tr(en, uk)
    }

    /// Said when no program is worth a line.
    fn nobody(self, win: &Window, long: bool) -> &'static str {
        match self {
            Processor if !long => win.tr("The CPU is idle", "Процесор вільний"),
            Graphics => win.tr("The GPU is idle", "Відеокарта вільна"),
            Traffic if !long => win.tr(
                "Hardly anything is read or written",
                "Майже нічого не читають і не пишуть",
            ),
            _ => win.tr("No records", "Записів немає"),
        }
    }

    fn value(self, row: &Row) -> Option<f64> {
        match self {
            Processor => row.cpu.map(f64::from),
            Memory => row.memory.map(|n| n as f64),
            Graphics => row.graphics.map(f64::from),
            Traffic => row.traffic.map(|n| n as f64),
        }
    }

    fn text(self, win: &Window, value: f64) -> String {
        match self {
            Memory => performance::size(win, value),
            Traffic => performance::bytes(win, value),
            _ => percent(Some(value as u32), win.uk()),
        }
    }

    /// The least that loads the computer, and how much more than the tenth part
    /// of a neighbour it takes to go past it. The page of one resource has room
    /// for programs that use little of it.
    fn limits(self, alone: bool) -> (f64, f64) {
        let (least, step) = match self {
            Memory => (10.0 * 1_048_576.0, 20.0 * 1_048_576.0),
            Traffic => (50.0 * 1024.0, 20.0 * 1024.0),
            // Hundredths of a percent.
            _ => (50.0, 15.0),
        };
        (if alone { least / 5.0 } else { least }, step)
    }

    /// The same number of a longer period, and the least that is worth a line.
    fn sum(self, totals: &Totals) -> (f64, f64) {
        match self {
            Processor => (totals.processor.as_secs_f64(), 60.0),
            _ => {
                let bytes = totals.read.saturating_add(totals.written);
                (bytes as f64, 1_048_576.0)
            }
        }
    }
}

/// How much the lines may move.
#[derive(Clone, Copy, PartialEq)]
enum Order {
    /// Somebody is about to press one of them.
    Still,
    /// Only a clear difference changes places.
    Calm,
    /// A small difference that stays would look like a mistake.
    Exact,
}

/// How long small differences can stay.
const CALM: Duration = Duration::from_secs(5);

/// A program with its average of the last seconds, which gives it its place, and
/// the value of now, which the panel says beside the card with the sum.
struct Rank {
    key: Key,
    average: f64,
    now: f64,
}

/// The programs by one number, in an order that small changes leave alone.
#[derive(Default)]
struct Ranking {
    order: Vec<Rank>,
    /// Whether anything could be measured.
    known: bool,
}

impl Ranking {
    /// `weight` is the part that the new values have in the average.
    fn follow(
        &mut self,
        now: Vec<(Key, f64)>,
        (least, step): (f64, f64),
        weight: f64,
        sort: Order,
    ) {
        let above = |lower: f64, upper: f64| match sort {
            Order::Still => false,
            Order::Calm => lower > upper * 1.1 + step,
            Order::Exact => lower > upper,
        };
        // A program that has just stopped would stand first with a zero, so it
        // goes down three times as fast.
        let fall = 1.0 - (1.0 - weight).powi(3);
        self.known = !now.is_empty();
        let mut now: HashMap<_, _> = now.into_iter().collect();
        self.order.retain_mut(|rank| {
            let Some(new) = now.remove(&rank.key) else {
                return false;
            };
            rank.now = new;
            let weight = if new < rank.average { fall } else { weight };
            rank.average += (new - rank.average) * weight;
            rank.average >= least
        });
        let order = &mut self.order;
        for n in 1..order.len() {
            let mut at = n;
            while at > 0 && above(order[at].average, order[at - 1].average) {
                order.swap(at, at - 1);
                at -= 1;
            }
        }
        // It takes more to get a line than to keep it.
        now.retain(|_, value| *value >= 2.0 * least);
        for (key, now) in now {
            let place = order.iter().position(|other| other.average < now);
            let place = place.filter(|_| sort != Order::Still);
            let rank = Rank {
                key,
                average: now,
                now,
            };
            order.insert(place.unwrap_or(order.len()), rank);
        }
    }
}

/// The name of a program and the file that gives its icon.
type Look = (String, Option<PathBuf>);

/// Who used the most at one moment of the last minute, with the exact values.
struct Moment {
    /// Unix time.
    at: f64,
    most: [Vec<(Key, Look, f64)>; 4],
}

/// How long the charts show a moment, with a little more for a late reading.
const MINUTE: f64 = 62.0;
/// The processes and the load are read one after the other.
const SAME: f64 = 1.5;

#[derive(Default)]
pub(super) struct Side {
    rankings: [Ranking; 4],
    looks: HashMap<Key, Look>,
    moments: VecDeque<Moment>,
    /// When they were last measured, and last put in their exact order.
    at: Option<Instant>,
    sorted: Option<Instant>,
    pub(super) error: Option<String>,
    /// The time of the point that the panel is about.
    said: Cell<Option<(f64, f64)>>,
    /// The only line that Tab reaches, and when the arrow keys chose it.
    stop: Option<(u16, Instant)>,
}

/// Where a line leads.
enum Target {
    Process(Key),
    /// A program of the past, which may be closed by now.
    Program(PathBuf),
}

impl Side {
    /// The next reading puts the lines in their exact order.
    pub(super) fn sort(&mut self) {
        self.sorted = None;
    }

    /// Where a program of an earlier moment is now. It gets another key with a
    /// second process, and one that has ended can still be in the history.
    fn target(&self, key: &Key, look: &Look) -> Target {
        let same = || self.looks.iter().find(|(_, other)| *other == look);
        match (self.looks.get_key_value(key).or_else(same), &look.1) {
            (Some((key, _)), _) => Target::Process(key.clone()),
            (None, Some(path)) => Target::Program(path.clone()),
            (None, None) => Target::Process(key.clone()),
        }
    }
}

struct Line {
    target: Target,
    name: String,
    icon: Option<PathBuf>,
    value: String,
}

struct Group {
    what: Use,
    top: i32,
    /// The button of its first line, and how many it has room for.
    row: u16,
    room: usize,
    lines: Vec<Line>,
}

/// The sums of a longer period.
struct Past {
    sums: history::Used,
    /// The first hour that has any. The hours of a pinned point need no such
    /// remark.
    first: Option<u64>,
    /// Nothing is known about any time of the period.
    empty: bool,
}

fn hours(period: Period) -> u64 {
    // The sums belong to whole hours of the clock.
    (period.span() / 3600).max(2)
}

impl Manager {
    fn side_shown(&self, win: &Window) -> bool {
        self.sections.shown == Some(Section::Performance) && width(&win.area(640)) > 0
    }

    /// Whether the panel waits for the processes of this moment.
    pub(super) fn side_live(&self, win: &Window) -> bool {
        self.side_shown(win) && self.timeline.period.is_none() && !sight::unseen(win)
    }

    /// Asks for the sensors and the processes of this moment. A longer period
    /// needs only the names of the devices.
    pub(super) fn read_side(&mut self, win: &Window) {
        if self.timeline.period.is_none() || !self.sensors.known() {
            self.read_sensors(win);
        }
        if self.side_live(win) && !self.reading {
            let monitor = self.engines.clone();
            self.reading = self
                .jobs
                .submit(move || Reply::Processes(reading::sample(&monitor)));
        }
    }

    pub(super) fn programs_read(&mut self, win: &Window, result: Result<Sample>) {
        match result {
            Ok(sample) => {
                let at = timeline::now() - sample.at.elapsed().as_secs_f64();
                self.name_parts(win);
                self.model.update(sample);
                self.usage.push(&self.model);
                let programs = self.model.programs();
                self.follow_programs(&programs);
                self.remember_programs(at, &programs);
                self.side.error = None;
                self.load_icons(win);
            }
            Err(error) => self.side.error = Some(error.message()),
        }
        self.render_side(win);
    }

    /// Takes over the numbers of the last reading of the processes.
    pub(super) fn follow_programs(&mut self, programs: &[Row]) {
        let recent = |at: Instant| at.elapsed() < AIMING;
        let mouse = self.mouse.filter(|m| (ROWS..SINCE).contains(&m.0));
        let stop = self.side.stop.map(|s| s.1);
        let sort = if mouse.map(|m| m.2).into_iter().chain(stop).any(recent) {
            Order::Still
        } else if self.side.sorted.is_some_and(|at| at.elapsed() < CALM) {
            Order::Calm
        } else {
            self.side.sorted = Some(Instant::now());
            Order::Exact
        };
        // After a second a new value is a third of the average, after a pause
        // all of it.
        let age = self
            .side
            .at
            .map_or(f64::MAX, |at| at.elapsed().as_secs_f64());
        let weight = 1.0 - (-age / 3.0).exp();
        if !self.model.kept {
            self.side.at = Some(Instant::now());
        }
        let alone = self.performance.detail.is_some();
        for (what, ranking) in Use::LIVE.into_iter().zip(&mut self.side.rankings) {
            let now = programs.iter();
            let now = now.filter_map(|r| Some((r.key.clone()?, what.value(r)?)));
            ranking.follow(now.collect(), what.limits(alone), weight, sort);
        }
        let looks = programs.iter().filter_map(|row| {
            let icon = self.model.sign(row);
            Some((row.key.clone()?, (row.title.clone(), icon)))
        });
        self.side.looks = looks.collect();
    }

    /// Keeps who used the most at this moment, so that a point pinned later can
    /// say it.
    fn remember_programs(&mut self, at: f64, programs: &[Row]) {
        // Its shares would be those from before a pause.
        if self.model.kept {
            return;
        }
        let most = Use::LIVE.map(|what| {
            let rows = programs.iter();
            let rows = rows.filter_map(|row| Some((row.key.as_ref()?, what.value(row)?)));
            let mut rows: Vec<_> = rows.filter(|r| r.1 >= what.limits(true).0).collect();
            rows.sort_by(|a, b| b.1.total_cmp(&a.1));
            let looks = &self.side.looks;
            let rows = rows.into_iter().take(LINES);
            rows.filter_map(|(key, value)| Some((key.clone(), looks.get(key)?.clone(), value)))
                .collect()
        });
        // The charts wait at a pinned point for as long as it stays.
        let held = self.held_moment().map(|moment| moment.at);
        let moments = &mut self.side.moments;
        moments.retain(|moment| at - moment.at < MINUTE || Some(moment.at) == held);
        moments.push_back(Moment { at, most });
    }

    /// What is known about the point on the last minute.
    fn held_moment(&self) -> Option<&Moment> {
        let live = self.timeline.period.is_none();
        let (at, _) = self.performance.board.held().filter(|_| live)?;
        let far = |moment: &Moment| (moment.at - at).abs();
        let moments = self.side.moments.iter();
        let near = moments.min_by(|a, b| far(a).total_cmp(&far(b)))?;
        (far(near) < SAME).then_some(near)
    }

    /// The hours of a point on a longer period: the first one and the
    /// one after the last.
    fn held_hours(&self) -> Option<(u64, u64)> {
        self.timeline.period?;
        let (from, to) = self.performance.board.held()?;
        let first = from.round() as u64 / 3600;
        Some((first, (to.round() as u64).div_ceil(3600).max(first + 1)))
    }

    /// The sections from top to bottom. The page of one resource has its own
    /// one. For memory and graphics the history has no sums, but it knows who
    /// has worked at that time.
    fn side_uses(&self) -> Vec<Use> {
        let own = self.performance.detail.map(Use::of);
        match (own, self.timeline.period) {
            (None, None) => Use::LIVE.to_vec(),
            (None, Some(_)) => Use::LONG.to_vec(),
            (Some(Memory | Graphics), Some(_)) => vec![Processor],
            (Some(own), _) => vec![own],
        }
    }

    /// Windows has one sum for all that a program reads and writes. Beside the
    /// chart of a disk or of the network it would look like a part of that.
    fn mixed(&self, win: &Window) -> Option<&'static str> {
        let own = self.performance.detail.map(Use::of);
        (own == Some(Traffic)).then(|| {
            win.tr(
                "Files, network and devices together",
                "Файли, мережа та пристрої разом",
            )
        })
    }

    fn past(&self) -> Option<Past> {
        let hours = hours(self.timeline.period?);
        let (sums, first) = self.history.sums(hours).unwrap_or_default();
        let empty = sums.is_empty();
        Some(match self.held_hours() {
            Some((first, end)) => Past {
                sums: self.history.between(first, end),
                first: None,
                empty,
            },
            None => Past { sums, first, empty },
        })
    }

    /// The sections with their programs, no more than there is room for.
    fn side_sections(&self, win: &Window, past: Option<&Past>) -> Vec<Group> {
        let (uses, a) = (self.side_uses(), win.area(640));
        let blocks = self.performance.detail.is_none();
        let lower = blocks.then(|| performance::places(performance::area(&a))[1][1]);
        let remark = past.is_some() || self.mixed(win).is_some();
        let height = bottom(&a, remark) - START;
        let (tops, room) = places(height, uses.len(), lower);
        let section = |(n, (top, what)): (usize, (i32, Use))| Group {
            what,
            top,
            row: ROWS + (n * room) as u16,
            room,
            lines: match past {
                None => self.live_lines(win, what, room),
                Some(past) => self.long_lines(win, what, room, &past.sums),
            },
        };
        let sections = tops.into_iter().zip(uses).enumerate();
        sections.map(section).collect()
    }

    fn live_lines(&self, win: &Window, what: Use, count: usize) -> Vec<Line> {
        let line = |target, (name, icon): Look, value| Line {
            target,
            name,
            icon,
            value: what.text(win, value),
        };
        if let Some(moment) = self.held_moment() {
            let (least, _) = what.limits(self.performance.detail.is_some());
            let most = moment.most[what as usize].iter();
            let most = most.filter(|(.., value)| *value >= least).take(count);
            return most
                .map(|(key, look, value)| line(self.side.target(key, look), look.clone(), *value))
                .collect();
        }
        let order = self.side.rankings[what as usize].order.iter();
        let now = |rank: &Rank| {
            let look = self.side.looks.get(&rank.key)?.clone();
            // Files are read in bursts: the first line would say zero between
            // two of them. No card beside it has a sum to compare with.
            let value = match what {
                Traffic => rank.average,
                _ => rank.now,
            };
            Some(line(Target::Process(rank.key.clone()), look, value))
        };
        order.filter_map(now).take(count).collect()
    }

    fn long_lines(
        &self,
        win: &Window,
        what: Use,
        count: usize,
        sums: &[(PathBuf, Totals)],
    ) -> Vec<Line> {
        let sums = sums.iter().filter_map(|(path, totals)| {
            let (sum, least) = what.sum(totals);
            (sum >= least).then_some((path, sum))
        });
        let mut sums: Vec<_> = sums.collect();
        sums.sort_by(|a, b| b.1.total_cmp(&a.1));
        let line = |(path, value): (&PathBuf, f64)| Line {
            target: Target::Program(path.clone()),
            name: self.program_name(path),
            icon: Some(path.clone()),
            value: match what {
                Traffic => performance::size(win, value),
                _ => history::duration(win, Duration::from_secs_f64(value)),
            },
        };
        sums.into_iter().take(count).map(line).collect()
    }

    /// The programs whose icons and names the panel shows.
    pub(super) fn side_files(&self, win: &Window) -> Vec<PathBuf> {
        if !self.side_shown(win) {
            return Vec::new();
        }
        let sections = self.side_sections(win, self.past().as_ref()).into_iter();
        let lines = sections.flat_map(|section| section.lines);
        lines.filter_map(|line| line.icon).collect()
    }

    pub(super) fn layout_side(&self, win: &Window, a: &Area) {
        if width(a) == 0 {
            return;
        }
        let (left, wide) = (a.w - size::EDGE - WIDTH + 10, WIDTH - 20);
        win.place(SIDE, left, 72, wide, 32);
        let words = (SIDE..ROWS).chain([SINCE]);
        words.for_each(|id| win.enable(id, false));
        let past = self.past();
        if past.as_ref().is_some_and(|past| past.empty) {
            win.place(HEADS, left, TOP, wide, BLANK);
        } else {
            let mut end: Option<i32> = None;
            for (id, section) in (HEADS..).zip(self.side_sections(win, past.as_ref())) {
                if let Some(end) = end {
                    // Where the gap between the blocks is, if there is room.
                    let half = (section.top - end) / 2;
                    let y = section.top - half.min(START - TOP + size::GAP / 2);
                    win.rule([left + 10, y, wide - 20, 1]);
                }
                end = Some(section.top + high(section.room));
                win.place(id, left, section.top, wide, HEAD);
            }
        }
        self.render_side(win);
    }

    /// Shows the panel for another time, whose programs may have no icons yet.
    pub(super) fn refresh_side(&mut self, win: &Window) {
        if self.side_shown(win) {
            self.render_side(win);
            self.load_icons(win);
        }
    }

    /// The point under the mouse may be at another moment now. Returns whether
    /// it is.
    pub(super) fn follow_side(&self, win: &Window) -> bool {
        let other = self.side.said.get() != self.performance.board.held();
        if other {
            self.render_side(win);
        }
        other
    }

    pub(super) fn render_side(&self, win: &Window) {
        if !self.side_shown(win) {
            return;
        }
        self.side.said.set(self.performance.board.held());
        let past = self.past();
        let empty = past.as_ref().is_some_and(|past| past.empty);
        let placed = win.placed(HEADS);
        if placed.is_none_or(|r| (r[3] > BLANK / 2) != empty) {
            // The history has its first records, or has just been cleared.
            return self.layout(win);
        }
        let show = |id, words: &str, name: &str, sheet| {
            let button = Button {
                label: name.into(),
                sheet: Some(Rc::new(sheet)),
                ..Default::default()
            };
            win.draw_button(id, words, button);
        };
        let line = |id, words: &str, look| show(id, words, words, Sheet::Most(look));
        line(SIDE, &self.side_title(win), Most::Title);
        if empty {
            let [mark, title, text] = self.history.nothing(win);
            let blank = Blank {
                mark,
                color: 0xbdb0ff,
                title: title.into(),
                text: text.into(),
            };
            return show(HEADS, &format!("{title}. {text}"), "", Sheet::Blank(blank));
        }
        let [left, _, wide, _] = placed.unwrap_or_default();
        let icons = self.icons.shared();
        let mut stops = Vec::new();
        for (id, section) in (HEADS..).zip(self.side_sections(win, past.as_ref())) {
            let what = section.what;
            let color = what.resource().map(Resource::color);
            let title = what.title(win, past.is_some());
            line(id, title, Most::Section(what.mark(), color));
            for (n, id) in (0..section.room).zip(section.row..) {
                if let Some(program) = section.lines.get(n) {
                    let icon = program.icon.as_ref();
                    let icon = icon.and_then(|path| icons.borrow().get(path).cloned().flatten());
                    let words = format!("{}, {}", program.name, program.value);
                    let look = Most::Program(icon, program.value.clone());
                    show(id, &words, &program.name, Sheet::Most(look));
                    stops.push(id);
                } else if n == 0 {
                    let known = |what| self.side.rankings[what as usize].known;
                    let words = if past.is_some() || self.held_moment().is_some() || known(what) {
                        what.nobody(win, past.is_some())
                    } else if known(Processor) {
                        // A computer without a graphics card would read forever.
                        win.tr("Windows gives no value", "Windows не дає значення")
                    } else {
                        win.tr("Reading…", "Зчитування…")
                    };
                    line(id, words, Most::Note);
                } else {
                    // Keyboard focus must not stay on a line that just went away.
                    if win.focused() == id {
                        win.focus(FIRST);
                    }
                    win.hide(id);
                    continue;
                }
                win.enable(id, n < section.lines.len());
                if win.placed(id).is_none() {
                    let y = section.top + HEAD + size::ROW_STEP * n as i32;
                    win.place(id, left, y, wide, size::ROW);
                }
            }
        }
        // Tab goes past all lines at once, the arrows go through them.
        let stop = self.side.stop.map(|s| s.0).filter(|id| stops.contains(id));
        let stop = stop.or(stops.first().copied());
        for id in stops {
            win.set_tab_stop(id, Some(id) == stop);
        }
        let since = past.and_then(|past| self.since(win, past.first?));
        match since.or_else(|| self.mixed(win).map(str::to_owned)) {
            Some(words) => {
                line(SINCE, &words, Most::Note);
                let y = bottom(&win.area(640), true);
                win.place(SINCE, left, y, wide, size::ROW);
            }
            None => win.hide(SINCE),
        }
    }

    /// The time that the panel is about.
    fn side_title(&self, win: &Window) -> String {
        if let Some((first, end)) = self.held_hours()
            && let Some(hours) = clock::span(first * 3600, end * 3600, win.uk(), false)
        {
            return hours;
        }
        if self.held_moment().is_some()
            && let Some((at, _)) = self.performance.board.held()
            && let Some(at) = clock::span(at.round() as u64, at.round() as u64, win.uk(), true)
        {
            return format!("{} {at}", win.tr("Using the most at", "Навантажували о"));
        }
        let title = match self.timeline.period {
            None => win.tr("Using the most now", "Навантажують зараз"),
            Some(_) => win.tr("Used the most", "Навантажували найбільше"),
        };
        title.into()
    }

    /// When the sums of a longer period begin, unless they cover all of it.
    fn since(&self, win: &Window, first: u64) -> Option<String> {
        let period = self.timeline.period?;
        if period != Period::Hour && first + hours(period) <= usage::hour() + 1 {
            return None;
        }
        let at = first * 3600;
        let at = clock::span(at, at, win.uk(), false)?;
        Some(format!("{} {at}", win.tr("Counted since", "Пораховано з")))
    }

    /// Opens what a line stands for. Returns false for the other buttons of the
    /// page.
    pub(super) fn side_action(&mut self, win: &Window, id: u16) -> bool {
        let past = self.past();
        let mut sections = self.side_sections(win, past.as_ref()).into_iter();
        let line = sections.find_map(|mut section| {
            let n = usize::from(id.checked_sub(section.row)?);
            (n < section.lines.len()).then(|| section.lines.swap_remove(n))
        });
        match line.map(|line| line.target) {
            Some(Target::Process(key)) => self.show_process(win, key),
            Some(Target::Program(path)) => {
                let hours = self.timeline.period.map_or(0, hours);
                self.show_program(win, &path, hours);
            }
            None => return false,
        }
        true
    }

    /// The list of all processes with this one chosen and on screen.
    fn show_process(&mut self, win: &Window, key: Key) {
        self.switch(win, false);
        // An old query would hide it.
        win.text(SEARCH, "");
        self.filter_changed(win);
        self.selected = Some(key);
        self.render(win, true);
    }

    /// The arrows go from line to line, also into the next section.
    pub(super) fn side_key(&mut self, win: &Window, key: VIRTUAL_KEY, id: u16) -> bool {
        if !(ROWS..SINCE).contains(&id) {
            return false;
        }
        let sections = self.side_sections(win, self.past().as_ref());
        let rows = sections.iter().map(|s| (s.row..).take(s.lines.len()));
        let rows: Vec<_> = rows.flatten().collect();
        let Some(at) = rows.iter().position(|row| *row == id) else {
            return false;
        };
        let last = rows.len() - 1;
        let next = match key {
            VK_UP => at.saturating_sub(1),
            VK_DOWN => last.min(at + 1),
            VK_HOME => 0,
            VK_END => last,
            _ => return false,
        };
        self.side.stop = Some((rows[next], Instant::now()));
        self.render_side(win);
        win.focus(rows[next]);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Controls::WM_MOUSELEAVE;

    #[test]
    fn sections_fit_the_height_and_never_have_a_single_program() {
        for sections in [1, 2, 4] {
            let mut most = 1;
            for height in (100..2200).step_by(10) {
                let lower = TOP + height * 45 / 100 + size::GAP;
                let (tops, lines) = places(height, sections, Some(lower));
                assert!((most..=sections).contains(&tops.len()));
                most = tops.len();
                assert!(tops.len() * lines <= LINES);
                assert!(tops.len() == 1 || lines >= 2, "{height} {lines}");
                for pair in tops.windows(2) {
                    assert!(pair[0] + high(lines) + BETWEEN <= pair[1]);
                }
                assert!(tops[tops.len() - 1] + high(lines) <= START + height);
            }
            assert_eq!(most, sections);
        }
        // A heading stands beside the names of the lower blocks.
        let (tops, lines) = places(839, 4, Some(TOP + 380));
        assert_eq!((tops[2] - START, lines), (380, 3));
        assert_eq!(places(839, 2, Some(TOP + 380)).0, [START, START + 380]);
        assert_eq!((places(839, 1, None).1, places(839, 2, None).1), (10, 5));
    }

    #[test]
    fn small_changes_leave_the_lines_where_they_are() {
        let key = |n| Key::Process(n, 1);
        let mut ranking = Ranking::default();
        let mut follow = |values: &[(u32, f64)], weight, sort| {
            let now = values.iter().map(|&(n, value)| (key(n), value)).collect();
            ranking.follow(now, (10.0, 15.0), weight, sort);
            let order = ranking.order.iter();
            order
                .map(|rank| match rank.key {
                    Key::Process(n, _) => n,
                    Key::Group(_) => 0,
                })
                .collect::<Vec<_>>()
        };
        let start = [(1, 500.0), (2, 1000.0), (3, 15.0)];
        // A program needs a little more to get a line than to keep it.
        assert_eq!(follow(&start, 1.0, Order::Calm), [2, 1]);
        let near = [(1, 1080.0), (2, 1000.0), (3, 25.0)];
        assert_eq!(follow(&near, 1.0, Order::Calm), [2, 1, 3]);
        assert_eq!(follow(&near, 1.0, Order::Exact), [1, 2, 3]);
        let clear = [(1, 100.0), (2, 4000.0), (3, 12.0)];
        // One moment is only a part of the average.
        assert_eq!(follow(&clear, 0.01, Order::Calm), [1, 2, 3]);
        // Nothing moves under the mouse, but a closed program goes.
        assert_eq!(follow(&clear, 1.0, Order::Still), [1, 2, 3]);
        assert_eq!(follow(&clear, 1.0, Order::Calm), [2, 1, 3]);
        assert_eq!(follow(&clear[..2], 1.0, Order::Still), [2, 1]);
        assert_eq!(follow(&[(1, 5.0)], 1.0, Order::Calm), []);
        assert!(ranking.known);
    }

    #[test]
    fn a_line_says_the_value_of_now_and_a_program_that_stopped_goes_down() {
        let (busy, calm) = (Key::Process(1, 1), Key::Process(2, 1));
        let mut ranking = Ranking::default();
        // Hundredths of a percent, a reading every second.
        let weight = 1.0 - (-1.0_f64 / 3.0).exp();
        let mut follow = |values: [f64; 2]| {
            let now = [busy.clone(), calm.clone()].into_iter().zip(values);
            ranking.follow(now.collect(), (50.0, 15.0), weight, Order::Calm);
            let order = ranking.order.iter();
            order.map(|r| (r.key == busy, r.now)).collect::<Vec<_>>()
        };
        assert_eq!(follow([4000.0, 500.0]), [(true, 4000.0), (false, 500.0)]);
        // One quiet second changes the number, not the place.
        assert_eq!(follow([0.0, 520.0]), [(true, 0.0), (false, 520.0)]);
        follow([0.0, 500.0]);
        assert_eq!(follow([0.0, 480.0]), [(false, 480.0), (true, 0.0)]);
        follow([0.0, 500.0]);
        assert_eq!(follow([0.0, 500.0]), [(false, 500.0)]);
    }

    #[test]
    fn a_line_opens_its_process_and_the_arrows_go_through_the_lines() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1840, 990)?;
        m.open_section(&win, Section::Performance);
        assert!(m.side_live(&win));
        assert_eq!(win.value(SIDE), "Using the most now");
        assert_eq!(win.value(ROWS), "Reading…");
        assert!(!win.tab_stop(ROWS));
        // The other numbers of the same reading are there.
        m.side.rankings[0].known = true;
        m.render_side(&win);
        let graphics = m.side_sections(&win, None)[2].row;
        assert_eq!(win.value(graphics), "Windows gives no value");
        for _ in 0..2 {
            let sample = reading::sample(&m.engines);
            m.programs_read(&win, sample);
        }
        // Only one line takes part in Tab.
        let stops: Vec<_> = (ROWS..SINCE).filter(|id| win.tab_stop(*id)).collect();
        assert_eq!(stops.len(), 1);
        let sections = m.side_sections(&win, None);
        assert_eq!(sections.len(), 4);
        let memory = &sections[1];
        assert_eq!(
            (memory.what, win.value(HEADS + 1)),
            (Memory, "Memory".into())
        );
        assert!(memory.lines.len() >= 2);
        let (first, line) = (memory.row, &memory.lines[1]);
        assert_eq!(
            win.value(first + 1),
            format!("{}, {}", line.name, line.value)
        );
        let Target::Process(key) = &line.target else {
            panic!("no process");
        };
        let none = Modifiers::default();
        assert!(m.key_with_modifiers(&win, VK_DOWN, first, none));
        assert!(win.tab_stop(first + 1) && !win.tab_stop(first));
        // An old search does not hide the process.
        win.text(SEARCH, "no such program");
        m.event(&win, Event::Button(first + 1))?;
        assert_eq!(m.sections.shown, None);
        assert_eq!(m.selected.as_ref(), Some(key));
        assert!(m.model.rows.iter().any(|row| row.key.as_ref() == Some(key)));
        assert_eq!(win.value(SEARCH), "");
        Ok(())
    }

    #[test]
    fn the_page_of_one_resource_names_only_its_own_programs() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1840, 990)?;
        m.open_section(&win, Section::Performance);
        let sample = reading::sample(&m.engines);
        m.programs_read(&win, sample);
        let uses = |m: &Manager| -> Vec<Use> {
            let sections = m.side_sections(&win, m.past().as_ref()).into_iter();
            sections.map(|section| section.what).collect()
        };
        assert_eq!(uses(&m), Use::LIVE);
        m.show_resource(&win, Some(Resource::Memory));
        assert_eq!(uses(&m), [Memory]);
        assert_eq!(win.value(HEADS), "Memory");
        assert!((HEADS + 1..ROWS).all(|id| win.placed(id).is_none()));
        let sections = m.side_sections(&win, None);
        // More of them than on the page of all resources.
        assert!(sections[0].lines.len() > LINES / 4);
        // The history has no sums of memory.
        m.history.test_record(usage::hour(), 60);
        m.show_period(&win, Some(Period::Day));
        assert_eq!(uses(&m), [Processor]);
        m.show_resource(&win, Some(Resource::Disk));
        assert_eq!(uses(&m), [Traffic]);
        assert!(win.value(SINCE).starts_with("Counted since"));
        m.show_period(&win, None);
        assert!(win.value(SINCE).starts_with("Files, network and"));
        m.show_period(&win, Some(Period::Day));
        m.show_resource(&win, None);
        assert_eq!(uses(&m), Use::LONG);
        Ok(())
    }

    #[test]
    fn a_pinned_point_names_the_programs_of_its_own_time() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1840, 990)?;
        m.open_section(&win, Section::Performance);
        let pin = |m: &mut Manager| {
            for key in [VK_END, VK_SPACE] {
                assert!(m.key_with_modifiers(&win, key, FIRST, Modifiers::default()));
            }
            assert!(m.performance.board.pinned());
        };
        let reading = new_win::native::performance::Reading {
            cpu: Some(80.0),
            ..Default::default()
        };
        m.performance.take(reading);
        m.render_performance(&win);
        // Nothing is known about the programs of that moment.
        pin(&mut m);
        assert_eq!(win.value(SIDE), "Using the most now");
        assert!(m.chart_key(&win, VK_ESCAPE, FIRST));
        let sample = reading::sample(&m.engines);
        m.programs_read(&win, sample);
        let spike = Moment {
            at: timeline::now(),
            most: [
                vec![
                    (
                        Key::Process(4_000_000_001, 1),
                        ("Spike".into(), Some(r"C:\spike.exe".into())),
                        8000.0,
                    ),
                    (Key::Process(4_000_000_002, 1), ("Quiet".into(), None), 20.0),
                ],
                Vec::new(),
                Vec::new(),
                Vec::new(),
            ],
        };
        m.side.moments = [spike].into();
        pin(&mut m);
        let title = win.value(SIDE);
        assert!(title.starts_with("Using the most at "), "{title}");
        // The box on the chart names the same second.
        let time = title.rsplit(' ').next().unwrap();
        assert!(win.value(FIRST).contains(time), "{title}");
        assert_eq!(win.value(ROWS), "Spike, 80.0%");
        assert!(win.placed(ROWS + 1).is_none());
        assert_eq!(win.value(HEADS + 2), "GPU");
        // The point stays while the programs go on.
        for _ in 0..2 {
            let sample = reading::sample(&m.engines);
            m.programs_read(&win, sample);
        }
        assert_eq!(win.value(ROWS), "Spike, 80.0%");
        // The mouse gets the same, but only when it stays on the charts.
        assert!(m.chart_key(&win, VK_ESCAPE, FIRST));
        let [.., wide, high] = win.placed(FIRST).unwrap();
        let mouse = |m: &mut Manager, message, x: i32| {
            let msg = MSG {
                hwnd: win.child(FIRST),
                message,
                lParam: LPARAM(((high / 2) << 16 | x) as isize),
                ..Default::default()
            };
            m.filter_pointer(&win, FIRST, &msg);
        };
        let now = "Using the most now";
        let end = (0..wide).rev().find(|x| {
            mouse(&mut m, WM_MOUSEMOVE, *x);
            m.performance.board.under_mouse()
        });
        assert_eq!(win.value(SIDE), now);
        mouse(&mut m, WM_MOUSELEAVE, 0);
        m.event(&win, Event::Timer(cursor::STAY))?;
        assert_eq!(win.value(SIDE), now);
        mouse(&mut m, WM_MOUSEMOVE, end.unwrap() - 1);
        m.event(&win, Event::Timer(cursor::STAY))?;
        assert_eq!(win.value(SIDE), title);
        assert_eq!(win.value(ROWS), "Spike, 80.0%");
        mouse(&mut m, WM_MOUSELEAVE, 0);
        assert_eq!(win.value(SIDE), title);
        m.event(&win, Event::Timer(cursor::STAY))?;
        assert_eq!(win.value(SIDE), now);
        // It has ended since then, only the history can know it.
        let name = ("Spike".to_owned(), Some(r"C:\spike.exe".into()));
        let gone = m.side.target(&Key::Process(4_000_000_001, 1), &name);
        assert!(matches!(gone, Target::Program(_)));
        m.side.looks.insert(Key::Process(7, 1), name.clone());
        let again = m.side.target(&Key::Process(4_000_000_001, 1), &name);
        assert!(matches!(again, Target::Process(Key::Process(7, 1))));
        assert_eq!(win.value(SIDE), "Using the most now");

        // A longer period has the sums of whole hours.
        for ago in [0, 5] {
            m.history.test_record(usage::hour() - ago, 60);
        }
        m.show_period(&win, Some(Period::Day));
        assert_eq!(win.value(ROWS), "demo.exe, 2 min");
        let values = [Some(80.0); new_win::load::METRICS];
        m.timeline.record(timeline::now(), 1.0, values);
        m.render_performance(&win);
        pin(&mut m);
        assert_eq!(win.value(ROWS), "demo.exe, 1 min");
        let hour = |n: u64| (usage::hour() + n) * 3600;
        let ago = |n| clock::span(hour(0) - n, hour(1) - n, win.uk(), false).unwrap();
        let title = win.value(SIDE);
        // The hour can end while the test runs.
        assert!([0, 3600].map(ago).contains(&title), "{title}");
        assert!(win.placed(SINCE).is_none());
        Ok(())
    }

    #[test]
    fn a_longer_period_names_the_programs_of_the_history_or_says_why_not() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1840, 990)?;
        m.open_section(&win, Section::Performance);
        m.show_period(&win, Some(Period::Day));
        assert!(!m.side_live(&win));
        assert_eq!(win.value(SIDE), "Used the most");
        let empty = win.value(HEADS);
        assert!(empty.starts_with("Nothing recorded yet. "), "{empty}");
        assert!((HEADS + 1..=SINCE).all(|id| win.placed(id).is_none()));
        m.history.test_record(usage::hour() - 1, 60);
        m.show_history(&win);
        assert_eq!(win.value(HEADS), "CPU time");
        assert!(win.value(SINCE).starts_with("Counted since"));
        let sections = m.side_sections(&win, m.past().as_ref());
        assert_eq!((sections[0].lines.len(), sections[1].lines.len()), (1, 0));
        assert_eq!(win.value(sections[1].row), "No records");
        m.event(&win, Event::Button(ROWS))?;
        assert_eq!(m.sections.shown, Some(Section::History));
        // A narrow window has the charts alone and reads no processes for them.
        m.open_section(&win, Section::Performance);
        m.show_period(&win, None);
        win.resize_hidden(1200, 800)?;
        m.layout(&win);
        assert!(!m.side_live(&win));
        assert!((SIDE..=SINCE).all(|id| win.placed(id).is_none()));
        Ok(())
    }
}
