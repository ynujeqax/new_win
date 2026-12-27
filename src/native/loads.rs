//! What the widgets of the bar show, which asks all the time, and the load of
//! the whole computer for the history. Neither needs PDH, see
//! `counters`. For the graphics cards a direct question to the driver takes
//! twenty times longer than its counters do.
use super::{
    counters::Set,
    hardware,
    performance::{self, Counter, Disk, Engine, Gpu, Network, Reading},
};
use std::{collections::HashMap, time::Instant};
use windows::{
    Wdk::System::SystemInformation::*,
    Win32::{
        Foundation::{ERROR_SUCCESS, NO_ERROR, NTSTATUS},
        NetworkManagement::{IpHelper::*, Ndis::*},
        System::{
            Performance::*, Threading::*,
            WindowsProgramming::SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION,
        },
    },
    core::{GUID, PCWSTR},
};

windows::core::link!("ntdll.dll" "system" fn NtQuerySystemInformationEx(class: SYSTEM_INFORMATION_CLASS, group: *const u16, length: u32, to: *mut SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION, size: u32, needed: *mut u32) -> NTSTATUS);

/// Which values are needed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    pub cpu: bool,
    pub gpu: bool,
    pub memory: bool,
    pub network: bool,
}

/// Without a value for what is not needed or what Windows does not say.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Loads {
    /// Percent of the processor and of the busiest graphics card.
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
    /// Bytes in use and all of them.
    pub memory: Option<(f64, f64)>,
    /// Bytes per second that the busiest adapter receives and sends.
    pub network: Option<(f64, f64)>,
}

pub struct Monitor {
    wanted: Wanted,
    last: Option<(i64, i64)>,
    cards: Option<Cards>,
    links: Option<Links>,
}

impl Monitor {
    /// Rates compare two moments. This is the first one.
    pub fn new(wanted: Wanted) -> Self {
        Self {
            wanted,
            last: wanted.cpu.then(all_processors).flatten(),
            cards: wanted.gpu.then(Cards::open).flatten(),
            links: wanted.network.then(Links::open),
        }
    }

    /// Call from a worker.
    pub fn read(&mut self) -> Loads {
        let now = self.wanted.cpu.then(all_processors).flatten();
        let last = std::mem::replace(&mut self.last, now);
        let memory = self.wanted.memory.then(performance::memory).flatten();
        let rates = |n: Network| n.received.zip(n.sent);
        let more = |a: &(f64, f64), b: &(f64, f64)| (a.0 + a.1).total_cmp(&(b.0 + b.1));
        Loads {
            cpu: now.zip(last).and_then(|(now, last)| busy(now, last)),
            gpu: self.cards.as_mut().and_then(Cards::read),
            memory: memory.filter(|m| m.total > 0).map(|m| {
                let used = m.total - m.available.min(m.total);
                (used as f64, m.total as f64)
            }),
            network: self
                .links
                .as_mut()
                .and_then(|links| links.read().into_iter().filter_map(rates).max_by(more)),
        }
    }
}

/// Percent of the time between two moments.
pub(super) fn busy((idle, all): (i64, i64), before: (i64, i64)) -> Option<f64> {
    let passed = (all - before.1) as f64;
    let share = || 100.0 - 100.0 * (idle - before.0) as f64 / passed;
    (passed > 0.0).then(|| share().clamp(0.0, 100.0))
}

/// What the history of the whole computer keeps, and nothing else: of the disks
/// only how busy they are, of the adapters only their traffic, and no names.
pub struct Overview {
    loads: Monitor,
    /// How long each disk had nothing to do and the moment, by its path.
    disks: HashMap<String, (i64, i64)>,
    links: Links,
}

/// The traffic of all network adapters.
struct Links {
    known: HashMap<u64, Link>,
    asked: Instant,
}

/// A network adapter.
struct Link {
    up: bool,
    /// Received and sent until now.
    bytes: [u64; 2],
}

impl Overview {
    pub fn open() -> Self {
        let mut overview = Self {
            loads: Monitor::new(Wanted {
                cpu: true,
                gpu: true,
                ..Default::default()
            }),
            disks: HashMap::new(),
            links: Links::open(),
        };
        overview.disks();
        overview
    }

    /// Since the last reading. Call from a worker.
    pub fn read(&mut self) -> Reading {
        let loads = self.loads.read();
        let gpu = loads.gpu.map(|load| Gpu {
            load: Some(load),
            ..Default::default()
        });
        Reading {
            cpu: loads.cpu,
            memory: performance::memory(),
            disks: self.disks(),
            networks: self.links.read(),
            gpus: gpu.into_iter().collect(),
            ..Default::default()
        }
    }

    fn disks(&mut self) -> Vec<Disk> {
        let times = |disk: hardware::Work| (disk.times(), disk.path);
        let now = hardware::disk_work().into_iter().map(times);
        let now = now.map(|(times, path)| (path, times)).collect();
        let last = std::mem::replace(&mut self.disks, now);
        let rate = |(path, &now): (&String, &(i64, i64))| Disk {
            active: last.get(path).and_then(|&last| busy(now, last)),
            ..Default::default()
        };
        self.disks.iter().map(rate).collect()
    }
}

impl Links {
    /// A rate compares two moments. This is the first one.
    fn open() -> Self {
        let mut links = Self {
            known: HashMap::new(),
            asked: Instant::now(),
        };
        links.read();
        links
    }

    fn read(&mut self) -> Vec<Network> {
        let now = Instant::now();
        let passed = (now - std::mem::replace(&mut self.asked, now)).as_secs_f64();
        let mut last = std::mem::take(&mut self.known);
        let mut all = Vec::new();
        for (id, up) in links() {
            let before = last.remove(&id);
            // Without a link the bytes stay as they are, and only the driver
            // knows them, which takes long.
            let ask = up || before.as_ref().is_none_or(|b| b.up);
            let told = ask.then(|| bytes(id)).flatten();
            let Some(bytes) = told.or(before.as_ref().map(|b| b.bytes)) else {
                continue;
            };
            // The driver counts from zero when it starts again.
            let rate = |n: usize| {
                let before = before.as_ref().filter(|_| passed > 0.0)?.bytes[n];
                Some(bytes[n].saturating_sub(before) as f64 / passed)
            };
            all.push(Network {
                received: rate(0),
                sent: rate(1),
                ..Default::default()
            });
            self.known.insert(id, Link { up, bytes });
        }
        all
    }
}

/// The adapters and whether they are connected.
fn links() -> Vec<(u64, bool)> {
    let mut table = std::ptr::null_mut();
    let code = unsafe { GetIfTable2Ex(MibIfTableNormalWithoutStatistics, &mut table) };
    if code != NO_ERROR || table.is_null() {
        return Vec::new();
    }
    // A filter stands over an adapter and repeats its traffic.
    const FILTER: u8 = 2;
    let own = |row: &&MIB_IF_ROW2| {
        row.InterfaceAndOperStatusFlags._bitfield & FILTER == 0 && row.Type != MIB_IF_TYPE_LOOPBACK
    };
    unsafe {
        let count = (*table).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), count);
        let about = |row: &MIB_IF_ROW2| (row.InterfaceLuid.Value, row.OperStatus == IfOperStatusUp);
        let all = rows.iter().filter(own).map(about).collect();
        FreeMibTable(table.cast());
        all
    }
}

fn bytes(id: u64) -> Option<[u64; 2]> {
    let mut row = MIB_IF_ROW2 {
        InterfaceLuid: NET_LUID_LH { Value: id },
        ..Default::default()
    };
    let code = unsafe { GetIfEntry2(&mut row) };
    (code == NO_ERROR).then_some([row.InOctets, row.OutOctets])
}

/// The set "GPU Engine" and in it "Utilization Percentage": how long a process
/// was busy on an engine, in units of 100 ns.
const ENGINES: (GUID, u32) = (GUID::from_u128(0x978c167d_4764_4d9c_9824_14747351dc81), 2);

/// How long every process was busy on the engines of the graphics cards.
pub(super) enum Cards {
    Direct(Direct),
    /// Where Windows does not know the set by its number or stops to answer.
    Counted(Counted),
}

pub(super) struct Direct {
    engines: Set,
    /// By the name of the instance.
    known: HashMap<Vec<u16>, Known>,
    /// The moment of the last answer.
    at: Option<f64>,
    /// Between the last two, in units of 100 ns.
    passed: f64,
}

struct Known {
    engine: Option<Engine>,
    busy: u64,
    added: Option<u64>,
}

pub(super) struct Counted(PDH_HQUERY, Counter<Option<Engine>>);

// A query has no thread affinity. It is only ever used by one worker at a time.
unsafe impl Send for Counted {}

impl Drop for Counted {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.0) };
    }
}

impl Cards {
    pub(super) fn open() -> Option<Self> {
        let direct = Set::open(ENGINES.0, ENGINES.1).map(|engines| Direct {
            engines,
            known: HashMap::new(),
            at: None,
            passed: 0.0,
        });
        let mut cards = match direct {
            Some(direct) => Self::Direct(direct),
            None => Self::Counted(Counted::open()?),
        };
        cards.refresh();
        Some(cards)
    }

    /// Asks Windows. False when it has no answer.
    pub(super) fn refresh(&mut self) -> bool {
        let answered = match self {
            Self::Direct(direct) => direct.refresh(),
            Self::Counted(counted) => return counted.refresh(),
        };
        if !answered && let Some(mut counted) = Counted::open() {
            counted.refresh();
            *self = Self::Counted(counted);
        }
        answered
    }

    /// Percent of every engine that a process uses, between the last two answers.
    pub(super) fn shares(&self) -> Vec<(&Option<Engine>, f64)> {
        match self {
            Self::Direct(direct) => direct.shares(),
            Self::Counted(counted) => counted.1.last(),
        }
    }

    /// The busiest one.
    fn read(&mut self) -> Option<f64> {
        if !self.refresh() {
            return None;
        }
        let cards = performance::gpus(self.shares(), &Default::default());
        // The software renderer of Windows has counters too. Leave it out.
        let known = performance::adapters().ok()?;
        let hardware = cards.iter().filter(|card| {
            let id = card.luid.split("_phys_").next().unwrap_or_default();
            known.contains_key(id)
        });
        hardware.filter_map(|card| card.load).reduce(f64::max)
    }
}

impl Direct {
    /// False when Windows does not answer.
    fn refresh(&mut self) -> bool {
        let mut last = std::mem::take(&mut self.known);
        // Nearly all of them come again every second, so a name is read once.
        let mut take = |name: &[u16], busy: u64| {
            let (name, engine, added) = match last.remove_entry(name) {
                Some((name, k)) => (name, k.engine, Some(busy.saturating_sub(k.busy))),
                None => {
                    let engine = Engine::read(&String::from_utf16_lossy(name));
                    (name.to_vec(), engine, None)
                }
            };
            let known = Known {
                engine,
                busy,
                added,
            };
            self.known.insert(name, known);
        };
        let at = self.engines.read(&mut take);
        let before = std::mem::replace(&mut self.at, at);
        self.passed = at.zip(before).map_or(0.0, |(at, before)| at - before);
        at.is_some()
    }

    /// Percent of every engine that a process uses. The first value of each one
    /// comes with its second answer.
    fn shares(&self) -> Vec<(&Option<Engine>, f64)> {
        if self.passed <= 0.0 {
            return Vec::new();
        }
        let share = |k: &Known| Some(k.added? as f64 * 100.0 / self.passed);
        let known = self.known.values();
        known.filter_map(|k| Some((&k.engine, share(k)?))).collect()
    }
}

impl Counted {
    fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        let code = unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) };
        (code == ERROR_SUCCESS.0).then(|| Self(query, performance::engines(query)))
    }

    fn refresh(&mut self) -> bool {
        if unsafe { PdhCollectQueryData(self.0) } != ERROR_SUCCESS.0 {
            return false;
        }
        self.1.read();
        true
    }
}

/// The idle time of all processors and all of their time.
fn all_processors() -> Option<(i64, i64)> {
    let each = processors().into_iter();
    let sum = each.reduce(|(idle, all), one| (idle + one.0, all + one.1))?;
    (sum.1 > 0).then_some(sum)
}

/// The idle time and all of the time of every logical processor in the order of
/// their group and number. Empty when Windows does not tell.
pub(super) fn processors() -> Vec<(i64, i64)> {
    let mut found = Vec::new();
    for group in 0..unsafe { GetActiveProcessorGroupCount() } {
        // Windows has no larger groups.
        let mut all = [SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION::default(); 64];
        let mut bytes = 0;
        let status = unsafe {
            NtQuerySystemInformationEx(
                SystemProcessorPerformanceInformation,
                &group,
                size_of::<u16>() as u32,
                all.as_mut_ptr(),
                size_of_val(&all) as u32,
                &mut bytes,
            )
        };
        if status.is_err() {
            return Vec::new();
        }
        let count = bytes as usize / size_of::<SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION>();
        // The time of the kernel includes the idle time.
        let times = |one: &SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION| {
            (one.IdleTime, one.KernelTime + one.UserTime)
        };
        found.extend(all.iter().take(count).map(times));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_share_needs_time_that_has_passed() {
        assert_eq!(busy((125, 200), (50, 100)), Some(25.0));
        assert_eq!(busy((125, 200), (125, 200)), None);
        // Windows counts the idle time a little later.
        assert_eq!(busy((230, 300), (125, 200)), Some(0.0));
    }

    #[test]
    fn this_computer_gives_what_is_wanted_and_nothing_else() {
        let mut monitor = Monitor::new(Wanted {
            cpu: true,
            memory: true,
            ..Default::default()
        });
        std::thread::sleep(Duration::from_millis(300));
        let loads = monitor.read();
        assert!(loads.cpu.is_some_and(|v| (0.0..=100.0).contains(&v)));
        assert!(
            loads
                .memory
                .is_some_and(|(used, all)| used > 0.0 && used < all)
        );
        assert_eq!((loads.gpu, loads.network), (None, None));
        let mut monitor = Monitor::new(Wanted {
            network: true,
            ..Default::default()
        });
        std::thread::sleep(Duration::from_millis(100));
        let loads = monitor.read();
        assert!(
            loads
                .network
                .is_none_or(|(down, up)| down >= 0.0 && up >= 0.0)
        );
        let nothing = Loads {
            network: loads.network,
            ..Default::default()
        };
        assert_eq!(loads, nothing);
    }

    #[test]
    fn the_history_gets_every_value_that_this_computer_has() {
        let mut overview = Overview::open();
        std::thread::sleep(Duration::from_millis(300));
        let reading = overview.read();
        let share = |v: Option<f64>| v.is_some_and(|v| (0.0..=100.0).contains(&v));
        assert!(share(reading.cpu) && reading.memory.is_some_and(|m| m.available > 0));
        assert!(!reading.disks.is_empty() && reading.disks.iter().all(|d| share(d.active)));
        let rates = |n: &Network| n.received.is_some() && n.sent.is_some();
        assert!(reading.networks.iter().all(rates));
        // Without a graphics card there is no value.
        assert!(reading.gpus.iter().all(|g| share(g.load)));
    }

    /// The numbers of PDH for the same counter, as they come from the driver.
    fn counted(counter: PDH_HCOUNTER) -> HashMap<String, u64> {
        let (mut bytes, mut count) = (0, 0);
        unsafe { PdhGetRawCounterArrayW(counter, &mut bytes, &mut count, None) };
        // The names stand behind the items.
        let mut buffer = vec![0u64; (bytes as usize).div_ceil(8) + 1];
        let to = buffer.as_mut_ptr().cast::<PDH_RAW_COUNTER_ITEM_W>();
        let code = unsafe { PdhGetRawCounterArrayW(counter, &mut bytes, &mut count, Some(to)) };
        assert_eq!(code, ERROR_SUCCESS.0);
        let items = unsafe { std::slice::from_raw_parts(to, count as usize) };
        let about = |i: &PDH_RAW_COUNTER_ITEM_W| {
            let name = unsafe { i.szName.to_string() }.unwrap();
            (name, i.RawValue.FirstValue as u64)
        };
        items.iter().map(about).collect()
    }

    #[test]
    fn both_ways_give_the_same_numbers_of_the_graphics_cards() {
        // A computer without a graphics driver has none.
        let Some(mut set) = Set::open(ENGINES.0, ENGINES.1) else {
            return;
        };
        let mut read = || {
            let mut all = HashMap::new();
            let mut add = |name: &[u16], n| {
                all.insert(String::from_utf16_lossy(name), n);
            };
            assert!(set.read(&mut add).is_some());
            all
        };
        let query = Counted::open().unwrap();
        let mut counter = PDH_HCOUNTER::default();
        let path = windows::core::w!(r"\GPU Engine(*)\Utilization Percentage");
        assert_eq!(
            unsafe { PdhAddEnglishCounterW(query.0, path, 0, &mut counter) },
            0
        );
        // The first question to PDH takes long and programs come and go.
        unsafe { PdhCollectQueryData(query.0) };
        let before = read();
        assert_eq!(unsafe { PdhCollectQueryData(query.0) }, ERROR_SUCCESS.0);
        let after = read();
        let theirs = counted(counter);
        let mut same = 0;
        for (name, n) in &theirs {
            if let (Some(a), Some(b)) = (before.get(name), after.get(name)) {
                assert!((a..=b).contains(&n), "{name}: {a} {n} {b}");
                same += 1;
            }
        }
        assert!(same * 10 >= theirs.len() * 9, "{same} of {}", theirs.len());
    }

    #[test]
    #[ignore = "compares the loads of this computer with the counters of Windows"]
    fn the_loads_are_those_of_the_performance_counters() {
        let mut counters = performance::Monitor::open();
        let mut counted = Cards::Counted(Counted::open().unwrap());
        let mut monitor = Monitor::new(Wanted {
            cpu: true,
            gpu: true,
            memory: true,
            network: true,
        });
        let mut overview = Overview::open();
        counted.read();
        for _ in 0..12 {
            std::thread::sleep(Duration::from_secs(1));
            let (theirs, ours, all) = (counters.read(), monitor.read(), overview.read());
            let spare = counted.read();
            let disk = |r: &Reading| r.disks.iter().filter_map(|d| d.active).reduce(f64::max);
            let sum = |n: &Network| Some(n.received? + n.sent?);
            let network = |r: &Reading| r.networks.iter().filter_map(sum).reduce(f64::max);
            println!(
                "cpu {:?} {ours:?}, gpu {:?} {spare:?}, disk {:?} {:?}, network {:?} {:?}",
                theirs.cpu,
                theirs.graphics(),
                disk(&theirs),
                disk(&all),
                network(&theirs),
                network(&all),
            );
            let near = |a: Option<f64>, b: Option<f64>, limit: f64| match (a, b) {
                (Some(a), Some(b)) => (a - b).abs() < limit,
                _ => a == b,
            };
            assert!(near(theirs.cpu, ours.cpu, 2.0) && near(theirs.cpu, all.cpu, 2.0));
            assert!(near(theirs.graphics(), ours.gpu, 2.0) && near(spare, ours.gpu, 2.0));
            assert!(near(theirs.graphics(), all.graphics(), 2.0));
            assert!(near(disk(&theirs), disk(&all), 3.0));
            let limit = network(&theirs).unwrap_or_default() / 20.0 + 2000.0;
            assert!(near(network(&theirs), network(&all), limit));
        }
    }
}
