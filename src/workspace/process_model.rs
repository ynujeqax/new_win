use super::amount;
use new_win::native::{
    connections::Ports,
    engines::Load,
    processes::{Process, System},
};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::{Duration, Instant},
};

pub struct Sample {
    pub rows: Vec<Process>,
    pub system: System,
    pub graphics: Load,
    pub at: Instant,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Group(PathBuf),
    Process(u32, u64),
}

/// Where a process stands in the tree of the page Details.
#[derive(Clone, Debug, Default)]
pub struct Place {
    /// The process that started it.
    pub parent: Option<(u32, u64)>,
    pub depth: usize,
    /// Whether those that it started are shown. None if there are none.
    pub below: Option<bool>,
    /// A search shows it only because of one below it.
    pub way: bool,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub key: Option<Key>,
    /// The file name. Questions and details name the process by it.
    pub label: String,
    /// The name a program gives itself, for the table and its search.
    pub title: String,
    pub pid: Option<u32>,
    pub cpu: Option<u32>,
    pub memory: Option<usize>,
    /// Hundredths of a percent on the busiest graphics engine.
    pub graphics: Option<u32>,
    /// The kind of that engine.
    pub engine: Option<String>,
    /// Bytes read and written in a second.
    pub traffic: Option<u64>,
    /// Some members of the group could not be measured.
    pub partial: bool,
    /// How many of its processes are held.
    pub paused: usize,
    /// Windows waits in vain for one of its windows.
    pub hung: bool,
    /// All of its processes save power.
    pub efficient: bool,
    pub threads: u64,
    pub image: Option<PathBuf>,
    pub single_of: Option<usize>,
    /// Number of listed members and whether they are shown below.
    pub group: Option<(usize, bool)>,
    /// A member of the open group above.
    pub child: bool,
    pub place: Place,
}

impl Row {
    pub fn sample(process: &Process, cpu: Option<u32>) -> Self {
        Self {
            key: process.started.map(|s| Key::Process(process.pid, s)),
            label: process.name.clone(),
            title: process.name.clone(),
            pid: Some(process.pid),
            cpu,
            memory: process.working_set,
            graphics: None,
            engine: None,
            traffic: None,
            partial: false,
            paused: 0,
            hung: false,
            efficient: process.efficient,
            threads: u64::from(process.threads),
            image: process.image.clone(),
            single_of: None,
            group: None,
            child: false,
            place: Place::default(),
        }
    }
}

/// What a search looks at beside the names. It is read when somebody searches and
/// forgotten afterwards, as a command can hold private words.
#[derive(Default)]
pub struct Clues {
    /// In small letters.
    pub commands: HashMap<(u32, u64), String>,
    /// None until a query names one.
    pub ports: Option<Ports>,
}

impl Clues {
    /// Whether a word of a query is in the command of a process or is its port.
    /// `443` is a port that it has itself, `:443` also one that it talks to.
    pub fn found(&self, word: &str, query: &str, (pid, started): (u32, Option<u64>)) -> bool {
        // Commands are full of numbers. One alone is a PID or a port.
        let command = started.filter(|_| query_pid(query).is_none());
        let command = command.and_then(|started| self.commands.get(&(pid, started)));
        let open = || {
            let (port, any) = query_port(word)?;
            let mut open = self.ports.as_ref()?.get(&pid)?.iter();
            Some(open.any(|&(own, to)| own == port || any && to == Some(port)))
        };
        command.is_some_and(|c| c.contains(word)) || open().unwrap_or(false)
    }
}

pub struct Model {
    last: Option<Sample>,
    pub rows: Vec<Row>,
    pub overall: Option<u32>,
    pub memory: Option<(u64, u64)>,
    pub count: usize,
    pub matched: usize,
    pub applications: usize,
    pub filter: String,
    /// Only programs with a window, until something is searched for.
    pub windowed: bool,
    /// Only these instances, each on its own line.
    pub scope: Option<HashSet<(u32, u64)>>,
    pub expanded: HashSet<PathBuf>,
    /// Names from the program files, as far as they are known.
    pub names: HashMap<PathBuf, String>,
    /// Names of the own processes, which share one file.
    pub parts: HashMap<u32, String>,
    /// Where the icons of Files and of the manager are kept, by their process.
    pub signs: HashMap<u32, PathBuf>,
    /// Publishers as the files claim them, only for the search.
    pub companies: HashMap<PathBuf, String>,
    pub clues: Clues,
    pub sort: usize,
    pub descending: bool,
    /// The next rebuild keeps the lines where they are.
    pub steady: bool,
    interval: u64,
    deltas: HashMap<Key, u64>,
    traffic: HashMap<Key, u64>,
    /// The shares are those from before a pause.
    pub kept: bool,
}

impl Model {
    /// The program of a process in the last sample. The name guards against a
    /// PID that belongs to another process by now.
    pub fn program(&self, pid: u32, name: &str) -> Option<PathBuf> {
        let sample = self.last.as_ref()?;
        let found = sample.rows.iter().find(|p| p.pid == pid && p.name == name);
        found?.image.clone()
    }

    /// The name a program gives itself, as in the table.
    pub fn title(&self, pid: u32, name: &str) -> String {
        let image = self.program(pid, name);
        let title = self.named(pid, image.as_ref());
        title.map_or(name, String::as_str).to_owned()
    }

    /// The file that gives a row its icon.
    pub fn sign(&self, row: &Row) -> Option<PathBuf> {
        let own = row.pid.and_then(|pid| self.signs.get(&pid));
        own.or(row.image.as_ref()).cloned()
    }

    fn named(&self, pid: u32, image: Option<&PathBuf>) -> Option<&String> {
        self.parts.get(&pid).or_else(|| self.names.get(image?))
    }

    /// The programs of all processes, also of those a search leaves out.
    pub fn images(&self) -> impl Iterator<Item = &PathBuf> {
        let sample = self.last.iter();
        sample.flat_map(|s| s.rows.iter().filter_map(|p| p.image.as_ref()))
    }
}

impl Default for Model {
    fn default() -> Self {
        Self {
            last: None,
            rows: Vec::new(),
            overall: None,
            memory: None,
            count: 0,
            matched: 0,
            applications: 0,
            filter: String::new(),
            windowed: false,
            scope: None,
            expanded: HashSet::new(),
            names: HashMap::new(),
            parts: HashMap::new(),
            signs: HashMap::new(),
            companies: HashMap::new(),
            clues: Clues::default(),
            sort: 2,
            descending: true,
            steady: false,
            interval: 0,
            deltas: HashMap::new(),
            traffic: HashMap::new(),
            kept: false,
        }
    }
}

/// Shares over a longer time say nothing about now.
const PAUSE: Duration = Duration::from_secs(6);

/// Units of one hundredth percent. Preserve a measurable nonzero value even
/// when one displayed decimal place would round it to zero.
fn usage(ticks: u64, total: u64) -> Option<u32> {
    if total == 0 || ticks > total {
        return None;
    }
    let value = (u128::from(ticks) * 10000 + u128::from(total) / 2) / u128::from(total);
    Some((value as u32).max(u32::from(ticks > 0)))
}

pub fn percent(v: Option<u32>, uk: bool) -> String {
    let text = match v {
        None => "—".to_owned(),
        Some(1..=9) => "< 0.1%".to_owned(),
        Some(n) => format!("{:.1}%", f64::from(n) / 100.0),
    };
    amount(uk, text)
}

/// The order of two names in small letters. A list compares its names thousands
/// of times a second, so no copies are made, and mostly few letters are read.
pub fn by_letters(a: &str, b: &str) -> Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}

fn compare<T: Ord>(a: Option<T>, b: Option<T>, desc: bool) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => {
            if desc {
                b.cmp(&a)
            } else {
                a.cmp(&b)
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        _ => Ordering::Equal,
    }
}

pub fn query_pid(query: &str) -> Option<u32> {
    let query = query.trim();
    if !query.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    query.parse().ok().filter(|&pid| pid != 0)
}

/// The port that a word means, and whether it may be at the other end.
pub fn query_port(word: &str) -> Option<(u16, bool)> {
    let far = word.strip_prefix(':');
    let port = query_pid(far.unwrap_or(word))?;
    Some((port.try_into().ok()?, far.is_some()))
}

impl Model {
    /// Only a change of query can request a new selection. A refresh must
    /// never transfer that selection to another instance reusing the PID.
    pub fn set_filter(&mut self, filter: String) -> Option<Key> {
        self.filter = filter;
        let mut exact = None;
        if let Some(pid) = query_pid(&self.filter)
            && let Some(p) = self
                .last
                .as_ref()
                .and_then(|s| s.rows.iter().find(|p| p.pid == pid))
            && let Some(started) = p.started
        {
            exact = Some(Key::Process(pid, started));
            if let Some(path) = &p.image {
                self.expanded.insert(path.clone());
            }
        }
        self.rebuild();
        exact
    }

    pub fn update(&mut self, mut sample: Sample) {
        let paused = |prev: &Sample| sample.at.saturating_duration_since(prev.at) >= PAUSE;
        // The first sample after another page has nothing to compare with. A
        // list without shares would change its order twice within a second.
        self.kept = !self.kept && self.last.as_ref().is_some_and(paused);
        if self.kept
            && let Some(last) = &self.last
            && sample.graphics.total().is_none()
        {
            sample.graphics = last.graphics.clone();
        }
        if !self.kept {
            self.interval = 0;
            self.deltas.clear();
            self.traffic.clear();
            self.overall = None;
        }
        self.memory = sample.system.memory;
        self.count = sample.rows.iter().filter(|p| p.pid != 0).count();
        if let Some(prev) = &self.last
            && sample.at.saturating_duration_since(prev.at) < PAUSE
            && let (Some(new), Some(old)) = (sample.system.total_ticks, prev.system.total_ticks)
            && let Some(total) = new.checked_sub(old).filter(|d| *d > 0)
        {
            self.interval = total;
            self.overall = sample
                .system
                .idle_ticks
                .zip(prev.system.idle_ticks)
                .and_then(|(end, start)| end.checked_sub(start))
                .and_then(|idle| total.checked_sub(idle))
                .and_then(|busy| usage(busy, total));
            let old: HashMap<_, _> = prev
                .rows
                .iter()
                .filter_map(|p| Some(((p.pid, p.started?), p.cpu_ticks)))
                .collect();
            for p in &sample.rows {
                if let (Some(start), Some(cpu)) = (p.started, p.cpu_ticks)
                    // One that was not there before has begun from nothing.
                    && let Some(before) = *old.get(&(p.pid, start)).unwrap_or(&Some(0))
                    && let Some(delta) = cpu.checked_sub(before)
                    && delta <= total
                {
                    self.deltas.insert(Key::Process(p.pid, start), delta);
                }
            }
        }
        if let Some(prev) = &self.last {
            let gap = sample.at.saturating_duration_since(prev.at);
            if !gap.is_zero() && gap < PAUSE {
                let moved = |p: &Process| {
                    let bytes = p.bytes.map(|b| b[0].saturating_add(b[1]));
                    Some((Key::Process(p.pid, p.started?), bytes))
                };
                let old: HashMap<_, _> = prev.rows.iter().filter_map(moved).collect();
                for (key, now) in sample.rows.iter().filter_map(moved) {
                    let before = *old.get(&key).unwrap_or(&Some(0));
                    if let Some(more) = now.zip(before).and_then(|(now, was)| now.checked_sub(was))
                    {
                        let speed = (more as f64 / gap.as_secs_f64()) as u64;
                        self.traffic.insert(key, speed);
                    }
                }
            }
        }
        if !self.clues.commands.is_empty() {
            let runs = |p: &Process| Some((p.pid, p.started?));
            let now: HashSet<_> = sample.rows.iter().filter_map(runs).collect();
            self.clues
                .commands
                .retain(|process, _| now.contains(process));
        }
        self.last = Some(sample);
        self.rebuild();
    }

    /// The processes whose command a search does not know yet.
    pub fn unread_commands(&self) -> Vec<(u32, u64)> {
        let all = self.last.iter().flat_map(|s| &s.rows);
        let known = &self.clues.commands;
        all.filter_map(|p| Some((p.pid, p.started?)))
            .filter(|process| !known.contains_key(process))
            .collect()
    }

    /// Share of one process between the last two samples.
    pub fn cpu(&self, key: &Key) -> Option<u32> {
        usage(*self.deltas.get(key)?, self.interval)
    }

    /// Load of the busiest graphics engine.
    pub fn graphics(&self) -> Option<u32> {
        self.last.as_ref()?.graphics.total()
    }

    /// The same for a few processes.
    pub fn busiest(&self, pids: impl IntoIterator<Item = u32>) -> Option<u32> {
        let (load, _) = self.last.as_ref()?.graphics.busiest(pids)?;
        Some(load)
    }

    /// The programs whose window takes no input, also those a search leaves out.
    pub fn hung(&self) -> Vec<String> {
        let rows = self.last.iter().flat_map(|s| {
            let stuck = |p: &&Process| s.system.windows.get(&p.pid) == Some(&true);
            s.rows.iter().filter(stuck)
        });
        let title = |p: &Process| self.named(p.pid, p.image.as_ref()).cloned();
        let mut names: Vec<_> = rows.map(|p| title(p).unwrap_or(p.name.clone())).collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// Bytes in a second of all processes that could be measured.
    pub fn traffic(&self) -> Option<u64> {
        self.traffic.values().copied().reduce(u64::saturating_add)
    }

    /// The most that one line can show, whatever the search leaves.
    pub fn busiest_traffic(&self) -> u64 {
        let mut peak = 0;
        let mut groups: HashMap<&PathBuf, Option<u64>> = HashMap::new();
        for p in self.last.iter().flat_map(|s| &s.rows) {
            let key = p.started.map(|s| Key::Process(p.pid, s));
            let speed = key.and_then(|k| self.traffic.get(&k)).copied();
            peak = peak.max(speed.unwrap_or(0));
            if let Some(image) = &p.image {
                let sum = groups.entry(image).or_insert(Some(0));
                *sum = sum.zip(speed).and_then(|(a, b)| a.checked_add(b));
            }
        }
        groups.into_values().flatten().fold(peak, u64::max)
    }

    /// A process with everything the last samples say about it.
    fn measured(&self, process: &Process) -> Row {
        let key = process.started.map(|s| Key::Process(process.pid, s));
        let key = key.as_ref();
        let sample = self.last.as_ref();
        let mut row = Row::sample(process, key.and_then(|k| self.cpu(k)));
        if let Some(title) = self.named(process.pid, process.image.as_ref()) {
            row.title.clone_from(title);
        }
        if let Some((load, engine)) = sample.and_then(|s| s.graphics.busiest([process.pid])) {
            row.graphics = Some(load);
            row.engine = engine.map(str::to_owned);
        }
        row.paused = sample.map_or(0, |s| s.system.paused.contains(&process.pid).into());
        row.hung = sample.is_some_and(|s| s.system.windows.get(&process.pid) == Some(&true));
        row.traffic = key.and_then(|k| self.traffic.get(k)).copied();
        row
    }

    /// The same process in the last sample.
    pub fn sampled(&self, process: &Process) -> Option<Row> {
        let rows = &self.last.as_ref()?.rows;
        let own = (process.pid, process.started);
        Some(self.measured(rows.iter().find(|p| (p.pid, p.started) == own)?))
    }

    /// One line for the processes of a program.
    pub fn group(&self, image: &PathBuf, members: &[Row], open: bool) -> Row {
        let pids = members.iter().filter_map(|m| m.pid);
        let graphics = self.last.as_ref().and_then(|s| s.graphics.busiest(pids));
        Row {
            key: Some(Key::Group(image.clone())),
            label: members[0].label.clone(),
            title: self.names.get(image).unwrap_or(&members[0].label).clone(),
            pid: None,
            cpu: members
                .iter()
                .try_fold(0u64, |sum, child| {
                    sum.checked_add(*self.deltas.get(child.key.as_ref()?)?)
                })
                .and_then(|delta| usage(delta, self.interval)),
            memory: members
                .iter()
                .filter_map(|c| c.memory)
                .reduce(usize::saturating_add),
            graphics: graphics.map(|(load, _)| load),
            engine: graphics.and_then(|(_, engine)| Some(engine?.to_owned())),
            traffic: members
                .iter()
                .try_fold(0u64, |sum, c| sum.checked_add(c.traffic?)),
            partial: members.iter().any(|c| c.memory.is_none()),
            paused: members.iter().map(|c| c.paused).sum(),
            hung: members.iter().any(|c| c.hung),
            efficient: members.iter().all(|c| c.efficient),
            threads: members.iter().map(|c| c.threads).sum(),
            image: Some(image.clone()),
            single_of: None,
            group: Some((members.len(), open)),
            child: false,
            place: Place::default(),
        }
    }

    /// Every program on one line, whatever the list shows and in no order.
    pub fn programs(&self) -> Vec<Row> {
        let mut groups: HashMap<&PathBuf, Vec<Row>> = HashMap::new();
        let mut rows = Vec::new();
        for p in self
            .last
            .iter()
            .flat_map(|s| &s.rows)
            .filter(|p| p.pid != 0)
        {
            let row = self.measured(p);
            match p.image.as_ref().filter(|_| p.started.is_some()) {
                Some(image) => groups.entry(image).or_default().push(row),
                None => rows.push(row),
            }
        }
        for (image, mut members) in groups {
            rows.push(match members.len() {
                1 => members.remove(0),
                _ => self.group(image, &members, false),
            });
        }
        rows
    }

    /// Whether every word of a query in small letters means this process: its
    /// name, publisher, file and command by a part, its number and its ports only
    /// as a whole.
    pub fn found(
        &self,
        query: &str,
        process: (u32, Option<u64>),
        name: &str,
        image: Option<&PathBuf>,
    ) -> bool {
        if query.is_empty() {
            return true;
        }
        let known = |s: Option<&String>| s.map(|s| s.to_lowercase());
        let texts = [
            Some(name.to_lowercase()),
            known(self.named(process.0, image)),
            known(image.and_then(|path| self.companies.get(path))),
            image.map(|path| path.to_string_lossy().to_lowercase()),
        ];
        query.split_whitespace().all(|word| {
            texts.iter().flatten().any(|text| text.contains(word))
                || query_pid(word) == Some(process.0)
                || self.clues.found(word, query, process)
        })
    }

    pub fn rebuild(&mut self) {
        let Some(sample) = &self.last else {
            return;
        };
        let mut groups: HashMap<&PathBuf, (usize, Vec<Row>)> = HashMap::new();
        let mut visible = Vec::new();
        let query = self.filter.trim().to_lowercase();
        self.matched = 0;
        let windows = &sample.system.windows;
        let windowed = self.windowed && query.is_empty() && self.scope.is_none();
        // The other processes of such a program belong to it.
        let programs: HashSet<_> = (sample.rows.iter())
            .filter(|p| windowed && windows.contains_key(&p.pid))
            .filter_map(|p| p.image.as_ref())
            .collect();
        for p in &sample.rows {
            let has_window = || {
                windows.contains_key(&p.pid)
                    || p.image.as_ref().is_some_and(|i| programs.contains(i))
            };
            if windowed && !has_window() {
                continue;
            }
            let listed = |all: &HashSet<_>| p.started.is_some_and(|s| all.contains(&(p.pid, s)));
            if p.pid == 0 || !self.scope.as_ref().is_none_or(listed) {
                continue;
            }
            let group = p
                .image
                .as_ref()
                .filter(|_| p.started.is_some() && self.scope.is_none())
                .map(|path| {
                    let (total, matches) = groups.entry(path).or_default();
                    *total += 1;
                    matches
                });
            if !self.found(&query, (p.pid, p.started), &p.name, p.image.as_ref()) {
                continue;
            }
            self.matched += 1;
            let row = self.measured(p);
            if let Some(matches) = group {
                matches.push(row);
            } else {
                visible.push((row, Vec::new()));
            }
        }
        if query.is_empty() && self.scope.is_none() {
            self.expanded
                .retain(|k| groups.get(k).is_some_and(|(total, _)| *total > 1));
        }
        for (image, (total, mut children)) in groups {
            if children.is_empty() {
                continue;
            }
            if children.len() == 1 {
                let mut child = children.pop().unwrap();
                child.single_of = (total > 1).then_some(total);
                visible.push((child, Vec::new()));
                continue;
            }
            let open = self.expanded.contains(image);
            let row = self.group(image, &children, open);
            if !open {
                children.clear();
            }
            visible.push((row, children));
        }
        self.applications = visible.len();
        let desc = self.descending;
        let column = self.sort;
        let old = std::mem::take(&mut self.rows);
        let steady = std::mem::take(&mut self.steady);
        let before: HashMap<_, _> = (old.iter().filter(|_| steady).enumerate())
            .map(|(n, r)| ((&r.key, r.pid), n))
            .collect();
        // New lines go below the known ones.
        let place = |r: &Row| before.get(&(&r.key, r.pid)).copied().unwrap_or(usize::MAX);
        let cmp = |a: &Row, b: &Row| {
            let value = match column {
                1 => compare(a.pid, b.pid, desc),
                2 => compare(a.cpu, b.cpu, desc),
                3 => compare(a.memory, b.memory, desc),
                4 => compare(a.graphics, b.graphics, desc),
                5 => compare(a.traffic, b.traffic, desc),
                6 => compare(Some(a.threads), Some(b.threads), desc),
                7 => {
                    // Rows without a state stay at the end in both directions.
                    let state = |r: &Row| match r.paused {
                        _ if r.hung => Some(2),
                        0 => r.efficient.then_some(0),
                        _ => Some(1),
                    };
                    compare(state(a), state(b), desc)
                }
                8 => compare(a.engine.as_ref(), b.engine.as_ref(), desc),
                _ if desc => by_letters(&b.title, &a.title),
                _ => by_letters(&a.title, &b.title),
            };
            (place(a).cmp(&place(b)))
                .then(value)
                .then_with(|| by_letters(&a.title, &b.title))
                .then_with(|| a.pid.cmp(&b.pid))
                .then_with(|| a.image.cmp(&b.image))
        };
        visible.sort_by(|(a, _), (b, _)| cmp(a, b));
        for (row, mut children) in visible {
            self.rows.push(row);
            if !children.is_empty() {
                children.sort_by(&cmp);
                for mut child in children {
                    child.child = true;
                    self.rows.push(child);
                }
            }
        }
    }

    /// Gives a process a line of its own, also in a closed group or without a
    /// window. False when the last sample does not have it.
    pub fn reveal(&mut self, pid: u32, started: u64) -> bool {
        let key = Key::Process(pid, started);
        let rows = self.last.iter().flat_map(|s| &s.rows);
        let found = rows
            .into_iter()
            .find(|p| p.pid == pid && p.started == Some(started));
        let Some(image) = found.map(|p| p.image.clone()) else {
            return false;
        };
        for windowed in [self.windowed, false] {
            if self.index(Some(&key)).is_none() {
                self.windowed = windowed;
                // A group that is out of sight does not stay open.
                self.expanded.extend(image.clone());
                self.rebuild();
            }
        }
        self.index(Some(&key)).is_some()
    }

    /// The running instances behind a row.
    pub fn members(&self, key: &Key) -> Vec<(u32, u64)> {
        match key {
            Key::Process(pid, started) => vec![(*pid, *started)],
            Key::Group(image) => self
                .last
                .iter()
                .flat_map(|s| &s.rows)
                .filter(|p| p.image.as_ref() == Some(image))
                .filter_map(|p| Some((p.pid, p.started?)))
                .collect(),
        }
    }

    pub fn index(&self, key: Option<&Key>) -> Option<usize> {
        let wanted = key?;
        self.rows
            .iter()
            .position(|r| r.key.as_ref() == Some(wanted))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn proc(pid: u32, start: u64, cpu: u64, path: &str) -> Process {
        Process {
            pid,
            started: Some(start),
            cpu_ticks: Some(cpu),
            threads: 3,
            name: "app.exe".into(),
            image: Some(path.into()),
            working_set: Some(8192),
            handles: None,
            bytes: None,
            efficient: false,
        }
    }
    fn sample(at: Instant, time: u64, rows: Vec<Process>) -> Sample {
        Sample {
            at,
            graphics: Default::default(),
            rows,
            system: System {
                total_ticks: Some(time),
                idle_ticks: Some(time / 2),
                ..Default::default()
            },
        }
    }
    #[test]
    fn lines_wait_under_the_mouse_and_a_new_order_comes_later() {
        let mut m = Model::default();
        let now = Instant::now();
        m.expanded.insert("a".into());
        let read = |m: &mut Model, second: u64, ticks: [u64; 4]| {
            let paths = ["a", "a", "b", "c"];
            let all = (1..).zip(paths).zip(ticks);
            let rows = all.filter(|(_, ticks)| *ticks > 0);
            let rows = rows.map(|((pid, path), ticks)| proc(pid, 1, ticks, path));
            let at = now + Duration::from_secs(second);
            m.update(sample(at, 100 * second + 100, rows.collect()));
            m.rows.iter().map(|r| r.pid).collect::<Vec<_>>()
        };
        read(&mut m, 0, [1, 1, 1, 0]);
        let first = read(&mut m, 1, [31, 11, 11, 0]);
        assert_eq!(first, [None, Some(1), Some(2), Some(3)]);
        m.steady = true;
        // Every line got another load, and a new process came.
        let next = read(&mut m, 2, [32, 21, 71, 5]);
        assert_eq!(next, [None, Some(1), Some(2), Some(3), Some(4)]);
        assert_eq!(m.rows[3].cpu, Some(6000));
        let sorted = read(&mut m, 3, [33, 31, 131, 5]);
        assert_eq!(sorted, [Some(3), None, Some(2), Some(1), Some(4)]);
    }
    #[test]
    fn all_programs_are_grouped_whatever_the_list_shows() {
        let mut m = Model::default();
        let rows = |ticks| {
            let all = [(7, "a"), (8, "a"), (9, "b")];
            all.map(|(pid, path)| proc(pid, 1, ticks, path)).to_vec()
        };
        let now = Instant::now();
        m.filter = "nothing like this".into();
        m.update(sample(now, 0, rows(0)));
        m.update(sample(now + Duration::from_secs(1), 100, rows(10)));
        assert!(m.rows.is_empty());
        let mut found = m.programs();
        found.sort_by_key(|row| row.memory);
        let keys: Vec<_> = found.iter().map(|row| row.key.clone().unwrap()).collect();
        assert_eq!(keys, [Key::Process(9, 1), Key::Group("a".into())]);
        let loads = found.iter().map(|row| (row.cpu, row.memory));
        let loads: Vec<_> = loads.collect();
        assert_eq!(loads, [(Some(1000), Some(8192)), (Some(2000), Some(16384))]);
    }
    #[test]
    fn a_held_process_shows_on_itself_and_on_its_group() {
        let mut m = Model::default();
        let rows = vec![proc(7, 1, 1, "a"), proc(8, 1, 1, "a"), proc(9, 1, 1, "b")];
        let mut held = sample(Instant::now(), 0, rows);
        held.system.paused = [8].into();
        m.expanded.insert("a".into());
        m.update(held);
        let found = |pid| m.rows.iter().find(|r| r.pid == pid).unwrap().paused;
        let paused = [None, Some(7), Some(8), Some(9)].map(found);
        assert_eq!(paused, [1, 0, 1, 0]);
    }
    #[test]
    fn programs_with_windows_stand_alone_and_name_the_one_that_hangs() {
        let mut m = Model::default();
        let rows = vec![
            proc(7, 1, 1, "a"),
            proc(8, 1, 1, "a"),
            proc(9, 1, 1, "b"),
            proc(10, 1, 1, "c"),
        ];
        let mut open = sample(Instant::now(), 0, rows);
        open.system.windows = [(8, true), (10, false)].into();
        m.update(open);
        assert_eq!(m.rows.len(), 3);
        m.windowed = true;
        m.rebuild();
        // A process without a window stays with its program.
        let shown = |m: &Model| -> Vec<_> {
            let mut all: Vec<_> = m.rows.iter().map(|r| (r.pid, r.hung)).collect();
            all.sort_unstable();
            all
        };
        assert_eq!(shown(&m), [(None, true), (Some(10), false)]);
        assert_eq!(m.hung(), ["app.exe"]);
        assert_eq!((m.matched, m.count), (3, 4));
        (m.sort, m.descending) = (7, true);
        m.rebuild();
        assert!(m.rows[0].hung, "the one in trouble comes first");
        // A search looks at everything.
        m.set_filter("9".into());
        assert_eq!(shown(&m), [(Some(9), false)]);
    }
    #[test]
    fn traffic_is_a_speed_of_one_instance_and_a_group_needs_all_members() {
        let mut m = Model::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let one = |pid, started, bytes| Process {
            bytes,
            ..proc(pid, started, 1, "a")
        };
        m.update(sample(at(0), 0, vec![one(7, 1, Some([1000, 500]))]));
        assert_eq!((m.rows[0].traffic, m.traffic()), (None, None));
        m.update(sample(at(500), 0, vec![one(7, 1, Some([2000, 1500]))]));
        assert_eq!((m.rows[0].traffic, m.traffic()), (Some(4000), Some(4000)));
        // All that a new process has moved belongs to the time since the last look.
        let rows = vec![one(7, 1, Some([2000, 1500])), one(8, 2, Some([9, 9]))];
        m.update(sample(at(1000), 0, rows));
        assert_eq!((m.rows[0].traffic, m.traffic()), (Some(36), Some(36)));
        // Without a number of one process the group has none either.
        let rows = vec![one(7, 1, Some([2000, 1500])), one(8, 2, None)];
        m.update(sample(at(1500), 0, rows));
        assert_eq!((m.rows[0].traffic, m.traffic()), (None, Some(0)));
        let rows = vec![one(7, 1, Some([2000, 1500])), one(8, 2, Some([9, 9]))];
        m.update(sample(at(2000), 0, rows));
        assert_eq!((m.rows[0].traffic, m.traffic()), (None, Some(0)));
        let rows = vec![one(7, 1, Some([2100, 1500])), one(8, 2, Some([59, 9]))];
        m.update(sample(at(3000), 0, rows));
        assert_eq!(m.rows[0].traffic, Some(150));
        assert_eq!(m.busiest_traffic(), 150);
        m.set_filter("nothing".into());
        assert_eq!((m.rows.len(), m.busiest_traffic()), (0, 150));
        m.set_filter(String::new());
        // Another process with the same number, then a long pause that keeps the
        // speed for one sample.
        m.update(sample(at(4000), 0, vec![one(7, 3, Some([9000, 0]))]));
        assert_eq!(m.rows[0].traffic, Some(9000));
        for (second, expected) in [(60, Some(9000)), (120, None)] {
            let rows = vec![one(7, 3, Some([90_000, 0]))];
            m.update(sample(at(second * 1000), 0, rows));
            assert_eq!(m.rows[0].traffic, expected);
        }
    }

    #[test]
    fn the_first_sample_after_a_pause_keeps_the_shares_and_the_next_does_not() {
        let mut model = Model::default();
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let rows = |busy| vec![proc(7, 1, 0, "a"), proc(8, 1, busy, "b")];
        model.update(sample(at(0), 10, rows(0)));
        model.update(sample(at(1), 110, rows(25)));
        let shares = |m: &Model| m.rows.iter().map(|r| (r.pid, r.cpu)).collect::<Vec<_>>();
        let before = shares(&model);
        let overall = model.overall;
        assert_eq!((before[0], overall), ((Some(8), Some(2500)), Some(5000)));
        model.update(sample(at(60), 5000, rows(900)));
        assert_eq!((shares(&model), model.overall), (before, overall));
        model.update(sample(at(61), 5100, rows(950)));
        assert_eq!(model.rows[0].cpu, Some(5000));
        // Old shares stay for one sample only.
        model.update(sample(at(70), 6000, rows(960)));
        model.update(sample(at(80), 7000, rows(970)));
        assert!(model.rows.iter().all(|r| r.cpu.is_none()));
        assert_eq!(model.overall, None);
    }

    #[test]
    fn cpu_has_no_value_on_first_sample_or_sleep_and_a_new_process_begins_from_nothing() {
        let mut model = Model::default();
        let now = Instant::now();
        model.update(sample(now, 10, vec![proc(7, 1, 10, "a")]));
        assert_eq!(model.rows[0].cpu, None);
        model.update(sample(now, 110, vec![proc(7, 1, 35, "a")]));
        assert_eq!(model.rows[0].cpu, Some(2500));
        assert_eq!(model.overall, Some(5000));
        assert_eq!(percent(usage(1, 100000), false), "< 0.1%");
        assert_eq!(percent(Some(1840), false), "18.4%");
        assert_eq!(percent(Some(1840), true), "18,4\u{a0}%");
        model.update(sample(now, 210, vec![proc(7, 2, 40, "a")]));
        assert_eq!(model.rows[0].cpu, Some(4000));
        assert_eq!(model.index(Some(&Key::Process(7, 1))), None);
        model.update(sample(
            now + Duration::from_secs(10),
            310,
            vec![proc(7, 2, 42, "a")],
        ));
        // The first look after a pause keeps the shares.
        assert_eq!(model.rows[0].cpu, Some(4000));
        let later = now + Duration::from_secs(20);
        model.update(sample(later, 410, vec![proc(7, 2, 44, "a")]));
        assert_eq!(model.rows[0].cpu, None);
    }
    #[test]
    fn small_cpu_deltas_are_summed_before_rounding_and_idle_is_not_counted() {
        let now = Instant::now();
        let mut model = Model::default();
        let rows = |delta| (0..=20).map(|pid| proc(pid, 1, delta, "shared")).collect();
        model.update(sample(now, 10, rows(0)));
        model.update(sample(now + Duration::from_secs(1), 1_000_010, rows(1)));
        assert_eq!(model.rows.len(), 1);
        assert_eq!(model.rows[0].cpu, usage(20, 1_000_000));
        assert_eq!(model.count, 20);
        model.update(sample(now + Duration::from_secs(2), 1_000_020, rows(2)));
        assert!(
            model.rows[0].cpu.is_none(),
            "a group cannot exceed total CPU time"
        );
    }

    #[test]
    fn numeric_search_matches_exact_pid_and_keeps_text_results() {
        let mut model = Model::default();
        model.update(sample(
            Instant::now(),
            100,
            vec![
                proc(8240, 1, 0, "studio"),
                proc(18240, 2, 0, "elsewhere"),
                proc(90, 3, 0, "C:/8240/notes.exe"),
            ],
        ));
        model.filter = " 8240 ".into();
        model.rebuild();
        assert!(model.rows.iter().all(|r| r.pid != Some(18240)));
        assert_eq!(model.rows.len(), 2);
        model.filter = "824".into();
        model.rebuild();
        assert_eq!(model.rows.len(), 1);
        assert_eq!(model.rows[0].pid, Some(90));
    }

    #[test]
    fn counts_real_processes_and_reveals_an_exact_pid_in_a_group() {
        let mut m = Model::default();
        let image = "C:/8240/Studio.exe";
        m.update(sample(
            Instant::now(),
            100,
            vec![
                proc(8240, 1, 0, image),
                proc(90, 2, 0, image),
                proc(91, 3, 0, image),
                proc(92, 4, 0, image),
                proc(18240, 5, 0, "C:/elsewhere"),
            ],
        ));
        assert_eq!(m.set_filter("  STudio  ".into()), None);
        assert_eq!(
            (m.applications, m.matched, m.count, m.rows.len()),
            (1, 4, 5, 1)
        );
        let selected = m.set_filter("8240".into());
        assert_eq!(selected, Some(Key::Process(8240, 1)));
        assert!(m.index(selected.as_ref()).is_some());
        assert_eq!(
            (m.applications, m.matched, m.count, m.rows.len()),
            (1, 4, 5, 5)
        );
        assert_eq!(m.set_filter("0091".into()), Some(Key::Process(91, 3)));
        assert_eq!(m.rows[0].single_of, Some(4));
        assert_eq!((m.applications, m.matched, m.count), (1, 1, 5));
        m.set_filter("9999999999999999999999".into());
        assert_eq!((m.applications, m.matched, m.rows.len()), (0, 0, 0));
    }

    #[test]
    fn names_have_the_order_of_their_small_letters() {
        let names = [
            "",
            "a",
            "B",
            "ab",
            "Їжак",
            "їжа",
            "Файли",
            "файл 2",
            "Zoom",
            "İ",
            "ß",
            "_x",
        ];
        for a in names {
            for b in names {
                let small = a.to_lowercase().cmp(&b.to_lowercase());
                assert_eq!(by_letters(a, b), small, "{a} {b}");
            }
        }
    }

    #[test]
    fn a_known_program_name_is_shown_sorted_and_found() {
        let mut m = Model {
            sort: 0,
            descending: false,
            ..Default::default()
        };
        let rows = vec![proc(6, 1, 0, "a"), proc(7, 2, 0, "b")];
        m.update(sample(Instant::now(), 100, rows));
        m.names.insert("a".into(), "Zebra".into());
        m.names.insert("b".into(), "Editor".into());
        m.rebuild();
        assert_eq!(
            (m.rows[0].pid, m.rows[0].title.as_str()),
            (Some(7), "Editor")
        );
        // The question about ending a process still names its file.
        assert_eq!(m.rows[0].label, "app.exe");
        m.set_filter("zeb".into());
        assert_eq!((m.rows.len(), m.rows[0].pid), (1, Some(6)));
        m.set_filter("app.exe".into());
        assert_eq!(m.rows.len(), 2);
        // A publisher finds its programs. Those that are hidden by a search
        // still have to be asked for theirs.
        m.set_filter("contoso".into());
        assert_eq!((m.rows.len(), m.images().count()), (0, 2));
        m.companies.insert("b".into(), "Contoso Ltd".into());
        m.rebuild();
        assert_eq!((m.rows.len(), m.rows[0].pid), (1, Some(7)));
        assert_eq!(m.rows[0].title, "Editor");
    }

    #[test]
    fn several_words_find_a_process_by_its_names_its_command_and_its_ports() {
        let mut m = Model::default();
        let node = |pid, start| proc(pid, start, 0, "c:/Web/node.exe");
        let rows = vec![node(6, 1), node(7, 1), proc(443, 1, 0, "b")];
        m.update(sample(Instant::now(), 100, rows));
        assert_eq!(m.unread_commands().len(), 3);
        m.clues.commands = [
            ((6, 1), "node server.js --port 3000".into()),
            ((7, 1), "node build.js 443".into()),
        ]
        .into();
        m.clues.ports = Some(
            [
                (6, vec![(3000, None), (50001, Some(443))]),
                (7, vec![(50002, Some(80))]),
            ]
            .into(),
        );
        for (query, pids) in [
            ("web node", &[6, 7][..]),
            ("SERVER  node", &[6]),
            ("node nothing", &[]),
            ("--port", &[6]),
            // Alone it is a PID or an own port, never a part of a command.
            ("443", &[443]),
            ("3000", &[6]),
            ("300", &[]),
            (":443", &[6]),
            ("node 443", &[7]),
            ("node :80", &[7]),
        ] {
            m.set_filter(query.into());
            m.expanded.insert("c:/Web/node.exe".into());
            m.rebuild();
            let mut found: Vec<_> = m.rows.iter().filter_map(|r| r.pid).collect();
            found.sort();
            assert_eq!(found, pids, "{query}");
        }
        // A new process with an old number has a command of its own.
        m.update(sample(Instant::now(), 200, vec![node(6, 2), node(7, 1)]));
        assert_eq!(m.unread_commands(), [(6, 2)]);
        assert_eq!(m.clues.commands.len(), 1);
    }

    #[test]
    fn own_processes_have_names_and_their_group_that_of_the_file() {
        let mut m = Model::default();
        m.parts.insert(6, "Files".into());
        m.parts.insert(7, "Task Manager".into());
        let both = vec![proc(6, 1, 1, "a"), proc(7, 2, 1, "a")];
        m.update(sample(Instant::now(), 100, both));
        assert_eq!((m.rows.len(), m.rows[0].title.as_str()), (1, "app.exe"));
        m.set_filter("task man".into());
        assert_eq!((m.rows.len(), m.rows[0].pid), (1, Some(7)));
        assert_eq!(m.rows[0].title, "Task Manager");
        assert_eq!(m.title(6, "app.exe"), "Files");
        assert_eq!(m.sign(&m.rows[0]), m.rows[0].image);
        m.signs.insert(7, "own".into());
        assert_eq!(m.sign(&m.rows[0]), Some("own".into()));
    }

    #[test]
    fn group_identity_uses_image_and_missing_data_is_not_zero() {
        let mut m = Model::default();
        let mut second = proc(8, 2, 1, "a");
        second.working_set = None;
        m.update(sample(
            Instant::now(),
            100,
            vec![proc(6, 1, 5, "a"), second, proc(9, 3, 1, "b")],
        ));
        assert_eq!(m.rows.len(), 2);
        let group = Key::Group("a".into());
        let index = m.index(Some(&group)).unwrap();
        assert_eq!(m.rows[index].pid, None);
        // A partial sum is marked, never shown as the whole.
        assert_eq!(m.rows[index].memory, Some(8192));
        assert!(m.rows[index].partial);
        m.expanded.insert("a".into());
        m.rebuild();
        assert_eq!(m.rows.len(), 4);
        m.filter = "8".into();
        m.rebuild();
        assert_eq!(m.rows.len(), 1);
        assert_eq!(m.rows[0].pid, Some(8));
    }
}
