//! Current load of the whole computer, with the numbers of the Windows
//! performance counters. They are asked for without PDH, see `counters`, which
//! is only the way back. A number that is missing or has no value yet stays
//! None, so a gap is never drawn as zero load.
use super::{counters::Set, engines, loads};
use disks::Disks;
use networks::Networks;
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows::{
    Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS},
    Win32::{
        Foundation::ERROR_SUCCESS,
        Graphics::Dxgi::*,
        System::{Performance::*, ProcessStatus::*},
    },
    core::{GUID, PCWSTR, Result, w},
};

pub(super) mod disks;
mod networks;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    pub cpu: Option<f64>,
    /// Logical processors in the order of their group and number.
    pub cores: Vec<Option<f64>>,
    pub megahertz: Option<f64>,
    pub memory: Option<Memory>,
    pub disks: Vec<Disk>,
    pub networks: Vec<Network>,
    pub gpus: Vec<Gpu>,
}

impl Reading {
    /// The busiest graphics card.
    pub fn graphics(&self) -> Option<f64> {
        self.gpus.iter().filter_map(|g| g.load).reduce(f64::max)
    }
}

/// Bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    pub committed: u64,
    pub commit_limit: u64,
    pub cached: u64,
    pub paged_pool: u64,
    pub nonpaged_pool: u64,
    /// The part of `available` that holds nothing.
    pub free: Option<u64>,
}

/// Rates are bytes per second.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Disk {
    /// The number and the drive letters, for example "0 C: D:".
    pub name: String,
    pub active: Option<f64>,
    pub read: Option<f64>,
    pub write: Option<f64>,
    pub seconds_per_transfer: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Network {
    pub name: String,
    pub received: Option<f64>,
    pub sent: Option<f64>,
    /// Zero without a link.
    pub bits_per_second: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gpu {
    /// Identifies the adapter until it is removed or the driver restarts.
    pub luid: String,
    /// Missing when the adapter has just been removed.
    pub name: Option<String>,
    /// The busiest engine. Shares of different engines overlap in time.
    pub load: Option<f64>,
    pub engines: Vec<(String, f64)>,
    pub dedicated: Option<f64>,
}

pub(super) type Values = BTreeMap<String, f64>;

/// PDH_FMT_NOCAP100, missing from the bindings.
const NOCAP100: u32 = 0x8000;

/// What Windows counted last for one instance.
struct Counted<T> {
    about: T,
    raw: PDH_RAW_COUNTER,
    value: Option<f64>,
    turn: u32,
}

/// The values come from the two last answers of Windows, compared here. Its own
/// comparison refuses all instances as soon as one program with a window has
/// closed and another one has opened between the two moments.
/// Graphics cards alone have hundreds of instances, and nearly all of them come
/// again every second. So a name is read only once, for what it says.
pub(super) struct Counter<T = String> {
    handle: Option<PDH_HCOUNTER>,
    about: fn(&str) -> T,
    /// By the name of the instance.
    last: HashMap<Vec<u16>, Counted<T>>,
    buffer: Vec<u64>,
    turn: u32,
}

impl Counter {
    pub(super) fn new(query: PDH_HQUERY, path: PCWSTR) -> Self {
        Self::about(query, path, str::to_owned)
    }

    /// The values by the names of the instances.
    pub(super) fn values(&mut self) -> Values {
        let read = self.read().into_iter();
        read.map(|(name, value)| (name.clone(), value)).collect()
    }
}

impl<T> Counter<T> {
    pub(super) fn about(query: PDH_HQUERY, path: PCWSTR, about: fn(&str) -> T) -> Self {
        let mut counter = PDH_HCOUNTER::default();
        let code = unsafe { PdhAddEnglishCounterW(query, path, 0, &mut counter) };
        Self {
            handle: (code == ERROR_SUCCESS.0).then_some(counter),
            about,
            last: HashMap::new(),
            buffer: Vec::new(),
            turn: 0,
        }
    }

    /// Call once after every collection of the query. A rate has its first
    /// value after the second one.
    pub(super) fn read(&mut self) -> Vec<(&T, f64)> {
        // After a failure the next answer is compared with the one before it.
        let Some(counter) = self.handle else {
            return Vec::new();
        };
        let Some(count) = counted(counter, &mut self.buffer) else {
            return Vec::new();
        };
        self.turn = self.turn.wrapping_add(1);
        let (turn, last) = (self.turn, &mut self.last);
        let items = self.buffer.as_ptr().cast::<PDH_RAW_COUNTER_ITEM_W>();
        let items = unsafe { std::slice::from_raw_parts(items, count) };
        let mut name = Vec::new();
        for item in items.iter().filter(|item| valid(item.RawValue.CStatus)) {
            name.clear();
            name.extend_from_slice(unsafe { item.szName.as_wide() });
            // Two equal devices can share one name.
            let (own, mut n) = (name.len(), 2);
            while last.get(&name).is_some_and(|known| known.turn == turn) {
                name.truncate(own);
                name.extend(format!(" #{n}").encode_utf16());
                n += 1;
            }
            let raw = item.RawValue;
            if let Some(known) = last.get_mut(&name) {
                known.value = compare(counter, &raw, Some(&known.raw));
                (known.raw, known.turn) = (raw, turn);
            } else {
                let known = Counted {
                    about: (self.about)(&String::from_utf16_lossy(&name)),
                    raw,
                    value: compare(counter, &raw, None),
                    turn,
                };
                last.insert(name.clone(), known);
            }
        }
        last.retain(|_, known| known.turn == turn);
        self.last()
    }

    /// What the last reading has found.
    pub(super) fn last(&self) -> Vec<(&T, f64)> {
        let known = self.last.values();
        known.filter_map(|k| Some((&k.about, k.value?))).collect()
    }
}

/// One process on one engine of a graphics card.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Engine {
    pub pid: u32,
    /// Everything after the process, such as
    /// "0x0_0xABCD_phys_0_eng_3_engtype_3D".
    pub name: Arc<str>,
    number: u32,
    /// Where the name of the card ends and where the kind begins.
    card: usize,
    kind: usize,
}

impl Engine {
    /// "pid_4_luid_0x0_0xABCD_phys_0_eng_3_engtype_3D".
    pub(super) fn read(name: &str) -> Option<Self> {
        let (pid, name) = name.strip_prefix("pid_")?.split_once("_luid_")?;
        let (card, engine) = name.split_once("_eng_")?;
        let (number, kind) = engine.split_once("_engtype_")?;
        Some(Self {
            pid: pid.parse().ok()?,
            number: number.parse().ok()?,
            card: card.len(),
            kind: name.len() - kind.len(),
            name: name.into(),
        })
    }

    /// The identifier of the card and its number among those that work as one.
    pub(super) fn card(&self) -> &str {
        &self.name[..self.card]
    }

    fn kind(&self) -> &str {
        &self.name[self.kind..]
    }
}

pub(super) fn engines(query: PDH_HQUERY) -> Counter<Option<Engine>> {
    let path = w!(r"\GPU Engine(*)\Utilization Percentage");
    Counter::about(query, path, Engine::read)
}

fn valid(status: u32) -> bool {
    status == PDH_CSTATUS_VALID_DATA || status == PDH_CSTATUS_NEW_DATA
}

/// Fills the buffer with records and returns how many there are. Their names
/// follow in the same buffer.
fn counted(counter: PDH_HCOUNTER, buffer: &mut Vec<u64>) -> Option<usize> {
    // The set of instances can grow between the two calls.
    for _ in 0..4 {
        let (mut bytes, mut count) = (size_of_val(&buffer[..]) as u32, 0u32);
        let items = buffer.as_mut_ptr().cast::<PDH_RAW_COUNTER_ITEM_W>();
        let items = (!buffer.is_empty()).then_some(items);
        let code = unsafe { PdhGetRawCounterArrayW(counter, &mut bytes, &mut count, items) };
        if code == PDH_MORE_DATA {
            buffer.resize((bytes as usize).div_ceil(8), 0);
            continue;
        }
        let filled = code == ERROR_SUCCESS.0 && !buffer.is_empty();
        return filled.then_some(count as usize);
    }
    None
}

fn compare(
    counter: PDH_HCOUNTER,
    now: &PDH_RAW_COUNTER,
    before: Option<&PDH_RAW_COUNTER>,
) -> Option<f64> {
    // A size or a speed needs no second moment.
    let none = PDH_RAW_COUNTER {
        CStatus: PDH_CSTATUS_INVALID_DATA,
        ..Default::default()
    };
    let mut value = PDH_FMT_COUNTERVALUE::default();
    let format = PDH_FMT(PDH_FMT_DOUBLE.0 | NOCAP100);
    let before = before.unwrap_or(&none);
    let code = unsafe { PdhCalculateCounterFromRawValue(counter, format, now, before, &mut value) };
    let number = unsafe { value.Anonymous.doubleValue };
    (code == ERROR_SUCCESS.0 && valid(value.CStatus) && number.is_finite())
        .then_some(number.max(0.0))
}

/// Counters that PDH reads together.
pub(super) struct Query {
    query: PDH_HQUERY,
    counters: Vec<Counter>,
}

// A query has no thread affinity. It is only ever used by one worker at a time.
unsafe impl Send for Query {}

impl Drop for Query {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

impl Query {
    pub(super) fn open(paths: &[PCWSTR]) -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        let code = unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) };
        let counters = || {
            paths
                .iter()
                .map(|path| Counter::new(query, *path))
                .collect()
        };
        (code == ERROR_SUCCESS.0).then(|| Self {
            query,
            counters: counters(),
        })
    }

    /// In the order of the paths. A rate has its first value after the second
    /// answer. None when Windows gives no answer.
    pub(super) fn read(&mut self) -> Option<Vec<Values>> {
        let code = unsafe { PdhCollectQueryData(self.query) };
        let values = || self.counters.iter_mut().map(Counter::values).collect();
        (code == ERROR_SUCCESS.0).then(values)
    }
}

/// How a value comes from the numbers that a set has for its counters.
#[derive(Clone, Copy)]
enum Value {
    Now(u32),
    /// How much the first has grown for each step of the second.
    Grown(u32, u32),
}

/// Values of one counter set.
pub(super) struct Source {
    way: Way,
    values: &'static [Value],
    back: fn() -> Option<Query>,
}

enum Way {
    /// With the numbers of the last answer, by the names of the instances.
    Direct(Set, Vec<Numbers>),
    /// Where Windows does not know the set by its number or stops to answer.
    Counted(Option<Query>),
}

type Numbers = BTreeMap<String, u64>;

impl Source {
    fn open(
        set: u128,
        values: &'static [Value],
        instance: &str,
        back: fn() -> Option<Query>,
    ) -> Self {
        let mut counters = Vec::new();
        for value in values {
            match *value {
                Value::Now(counter) => counters.push(counter),
                Value::Grown(counter, base) => counters.extend([counter, base]),
            }
        }
        let set = Set::of(GUID::from_u128(set), &counters, instance);
        Self {
            way: match set {
                Some(set) => Way::Direct(set, vec![Numbers::new(); counters.len()]),
                None => Way::Counted(back()),
            },
            values,
            back,
        }
    }

    /// Megahertz of the whole processor, which is faster or slower than its name
    /// says: the usual speed, and percent of it.
    pub(super) fn clock() -> Self {
        let set = 0xb4fc721a_0378_476f_89ba_a5a79f810b36;
        Self::open(
            set,
            &[Value::Now(17), Value::Grown(24, 25)],
            "_Total",
            || {
                Query::open(&[
                    w!(r"\Processor Information(_Total)\Processor Frequency"),
                    w!(r"\Processor Information(_Total)\% Processor Performance"),
                ])
            },
        )
    }

    /// Bytes of its own memory that every graphics card uses.
    pub(super) fn dedicated() -> Self {
        let set = 0xbe2139c7_ab81_424d_b107_d87f7c9322ac;
        Self::open(set, &[Value::Now(2)], "*", || {
            Query::open(&[w!(r"\GPU Adapter Memory(*)\Dedicated Usage")])
        })
    }

    /// Milliwatts of every part that measures its power.
    pub(super) fn power() -> Self {
        let set = 0x06ebf20d_17fb_4338_a08d_7a99f17ca678;
        Self::open(set, &[Value::Grown(3, 4)], "*", || {
            Query::open(&[w!(r"\Energy Meter(*)\Power")])
        })
    }

    /// Every value by the names of the instances. What has grown needs a second
    /// answer.
    pub(super) fn read(&mut self) -> Vec<Values> {
        if let Way::Direct(set, last) = &mut self.way {
            let mut now = vec![Numbers::new(); last.len()];
            let add = |counter: usize, name: &[u16], number| {
                now[counter].insert(String::from_utf16_lossy(name), number);
            };
            if set.read_all(add).is_some() {
                let before = std::mem::replace(last, now);
                return compared(self.values, &before, last);
            }
            self.way = Way::Counted((self.back)());
        }
        let Way::Counted(query) = &mut self.way else {
            return Vec::new();
        };
        let read = query.as_mut().and_then(Query::read);
        read.unwrap_or_else(|| vec![Values::new(); self.values.len()])
    }

    /// The first value of all instances.
    pub(super) fn first(&mut self) -> Values {
        self.read().into_iter().next().unwrap_or_default()
    }

    /// All values of the only instance multiplied, as a clock is a speed and
    /// percent of it.
    pub(super) fn megahertz(&mut self) -> Option<f64> {
        let mut values = self.read().into_iter().map(|v| v.into_values().next());
        let (base, percent) = (values.next()??, values.next()??);
        Some(base * percent / 100.0)
    }
}

fn compared(values: &[Value], before: &[Numbers], now: &[Numbers]) -> Vec<Values> {
    let mut place = 0;
    let mut next = || {
        place += 1;
        place - 1
    };
    let mut all = Vec::new();
    for value in values {
        let own = next();
        all.push(match value {
            Value::Now(_) => {
                let numbers = now[own].iter();
                numbers.map(|(name, &n)| (name.clone(), n as f64)).collect()
            }
            Value::Grown(..) => {
                let base = next();
                let grown = |name: &String| {
                    let grown = now[own].get(name)?.checked_sub(*before[own].get(name)?)?;
                    // Windows keeps only the lower half of the steps.
                    let steps = now[base].get(name)?.wrapping_sub(*before[base].get(name)?);
                    let steps = steps as u32;
                    (steps > 0).then(|| grown as f64 / f64::from(steps))
                };
                let names = now[own].keys();
                names.filter_map(|n| Some((n.clone(), grown(n)?))).collect()
            }
        });
    }
    all
}

pub struct Monitor {
    /// The idle time and all of the time of every logical processor.
    processors: Vec<(i64, i64)>,
    clock: Source,
    /// Only where Windows does not tell it directly.
    free: Option<Query>,
    disks: Disks,
    networks: Networks,
    engines: engines::Shared,
    dedicated: Source,
}

impl Monitor {
    pub fn open() -> Self {
        Self::beside(Default::default())
    }

    /// For a window that reads the load of the graphics for more than this.
    pub fn beside(engines: engines::Shared) -> Self {
        let free = || Query::open(&[w!(r"\Memory\Free & Zero Page List Bytes")]);
        let mut monitor = Self {
            processors: Vec::new(),
            clock: Source::clock(),
            free: free_pages().is_none().then(free).flatten(),
            disks: Disks::default(),
            networks: Networks::open(),
            engines,
            dedicated: Source::dedicated(),
        };
        // Rates compare two moments. This is the first one.
        monitor.read();
        monitor
    }

    /// Call from a worker, at most about once a second.
    pub fn read(&mut self) -> Reading {
        let now = loads::processors();
        let last = std::mem::replace(&mut self.processors, now);
        let (cpu, cores) = processors(&last, &self.processors);
        let mut reading = Reading {
            cpu,
            cores,
            megahertz: self.clock.megahertz(),
            memory: memory(),
            disks: self.disks.read(),
            networks: self.networks.read(),
            gpus: engines::cards(&self.engines, &self.dedicated.first()),
        };
        if let (Some(memory), Some(free)) = (&mut reading.memory, &mut self.free) {
            let free = free.read().and_then(|all| all[0].values().next().copied());
            // The two numbers are read one after the other.
            memory.free = free.map(|bytes| (bytes as u64).min(memory.available));
        }
        // The software renderer of Windows has counters too. Leave it out.
        if !reading.gpus.is_empty()
            && let Ok(names) = adapters()
        {
            reading.gpus.retain_mut(|gpu| {
                let id = gpu.luid.split("_phys_").next().unwrap_or_default();
                gpu.name = names.get(id).cloned();
                gpu.name.is_some()
            });
        }
        reading
    }
}

/// The load of all processors together and of each one between two moments.
pub(super) fn processors(
    before: &[(i64, i64)],
    now: &[(i64, i64)],
) -> (Option<f64>, Vec<Option<f64>>) {
    // A processor can be added while Windows runs.
    if before.len() != now.len() {
        return (None, Vec::new());
    }
    let each = before.iter().zip(now);
    let cores = each.map(|(&before, &now)| loads::busy(now, before));
    let sum = |all: &[(i64, i64)]| {
        let add = |sum: (i64, i64), one: &(i64, i64)| (sum.0 + one.0, sum.1 + one.1);
        all.iter().fold((0, 0), add)
    };
    (loads::busy(sum(now), sum(before)), cores.collect())
}

/// Processes add up, engines do not.
pub(super) fn gpus(engines: Vec<(&Option<Engine>, f64)>, dedicated: &Values) -> Vec<Gpu> {
    let mut adapters: BTreeMap<&str, BTreeMap<(u32, &str), f64>> = BTreeMap::new();
    for (engine, value) in engines {
        if let Some(engine) = engine {
            let own = adapters.entry(engine.card()).or_default();
            *own.entry((engine.number, engine.kind())).or_default() += value;
        }
    }
    for name in dedicated.keys() {
        if let Some(luid) = name.strip_prefix("luid_") {
            adapters.entry(luid).or_default();
        }
    }
    adapters
        .into_iter()
        .map(|(luid, engines)| {
            let engines: Vec<_> = engines
                .into_iter()
                .map(|((_, kind), value)| (kind.to_owned(), value.min(100.0)))
                .collect();
            Gpu {
                load: engines.iter().map(|(_, v)| *v).reduce(f64::max),
                dedicated: dedicated.get(&format!("luid_{luid}")).copied(),
                engines,
                name: None,
                luid: luid.to_owned(),
            }
        })
        .collect()
}

/// Asking for the adapters takes longer than reading all their counters.
struct Adapters {
    factory: IDXGIFactory1,
    names: Arc<BTreeMap<String, String>>,
}

// The objects of DXGI have no thread affinity.
unsafe impl Send for Adapters {}

/// Hardware adapters by the same identifier the counters use.
pub(super) fn adapters() -> Result<Arc<BTreeMap<String, String>>> {
    static KNOWN: Mutex<Option<Adapters>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(known) = &*known
        && unsafe { known.factory.IsCurrent() }.as_bool()
    {
        return Ok(known.names.clone());
    }
    let mut names = BTreeMap::new();
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
    unsafe {
        for n in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(n) else {
                break;
            };
            let about = adapter.GetDesc1()?;
            if about.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let id = about.AdapterLuid;
            let name = String::from_utf16_lossy(&about.Description);
            names.insert(
                format!("0x{:08X}_0x{:08X}", id.HighPart, id.LowPart),
                name.trim_end_matches('\0').trim().to_owned(),
            );
        }
    }
    let names = Arc::new(names);
    *known = Some(Adapters {
        factory,
        names: names.clone(),
    });
    Ok(names)
}

/// The pages with zeros and those without any use, which Windows calls free
/// together. Its performance counter needs ten times as long for this number.
fn free_pages() -> Option<usize> {
    // SYSTEM_MEMORY_LIST_INFORMATION begins with them and goes on with others.
    let mut lists = [0_usize; 22];
    let size = size_of_val(&lists) as u32;
    let class = SYSTEM_INFORMATION_CLASS(80);
    let mut filled = 0;
    let status =
        unsafe { NtQuerySystemInformation(class, lists.as_mut_ptr().cast(), size, &mut filled) };
    (status.is_ok() && filled as usize >= size_of::<[usize; 2]>()).then(|| lists[0] + lists[1])
}

pub(super) fn memory() -> Option<Memory> {
    let mut info = PERFORMANCE_INFORMATION::default();
    let size = size_of::<PERFORMANCE_INFORMATION>() as u32;
    unsafe { K32GetPerformanceInfo(&mut info, size) }
        .ok()
        .ok()?;
    let bytes = |pages: usize| pages as u64 * info.PageSize as u64;
    let available = bytes(info.PhysicalAvailable);
    Some(Memory {
        total: bytes(info.PhysicalTotal),
        available,
        committed: bytes(info.CommitTotal),
        commit_limit: bytes(info.CommitLimit),
        cached: bytes(info.SystemCache),
        paged_pool: bytes(info.KernelPaged),
        nonpaged_pool: bytes(info.KernelNonpaged),
        // The two numbers are read one after the other.
        free: free_pages().map(|pages| bytes(pages).min(available)),
    })
}

/// The last minute. A pause in the readings stays visible as a gap.
#[derive(Default)]
pub struct Recent(VecDeque<(Instant, Reading)>);

impl Recent {
    pub const SPAN: Duration = Duration::from_secs(60);
    /// Longer than the slowest refresh of the page.
    const GAP: Duration = Duration::from_secs(7);

    pub fn push(&mut self, at: Instant, reading: Reading) {
        // The chart moves by a step until the next reading comes, so what was at
        // its left edge stays, with the end of the line that leads there.
        let age = |t: &Instant| at.saturating_duration_since(*t);
        let step = self.0.back().map(|(t, _)| age(t));
        let edge = Self::SPAN + step.filter(|&s| s <= Self::GAP).unwrap_or_default();
        while let Some((first, _)) = self.0.front()
            && (age(first) > edge + Self::GAP
                || self.0.get(1).is_some_and(|(next, _)| age(next) >= edge))
        {
            self.0.pop_front();
        }
        // A disk that was away can be another one under the same number.
        if let Some((_, before)) = self.0.back().filter(|(_, r)| !r.disks.is_empty()) {
            let known = |name: &str| before.disks.iter().any(|d| d.name == name);
            let new: Vec<&Disk> = reading.disks.iter().filter(|d| !known(&d.name)).collect();
            if !new.is_empty() {
                let away = |d: &Disk| new.iter().any(|n| n.name == d.name);
                for (_, old) in &mut self.0 {
                    old.disks.retain(|d| !away(d));
                }
            }
        }
        self.0.push_back((at, reading));
    }

    pub fn iter(&self) -> impl Iterator<Item = (Instant, &Reading)> {
        self.0.iter().map(|(at, reading)| (*at, reading))
    }

    /// When the latest reading was taken.
    pub fn end(&self) -> Option<Instant> {
        self.0.back().map(|(at, _)| *at)
    }

    pub fn latest(&self) -> Option<&Reading> {
        self.0.back().map(|(_, reading)| reading)
    }

    /// Unbroken runs of points. The first number is the position from 0, a
    /// minute ago, to 1, the latest reading. The first points can be a little
    /// older.
    pub fn line(&self, value: impl Fn(&Reading) -> Option<f64>) -> Vec<Vec<(f64, f64)>> {
        let Some((end, _)) = self.0.back() else {
            return Vec::new();
        };
        let mut runs: Vec<Vec<(f64, f64)>> = Vec::new();
        let mut last: Option<Instant> = None;
        let mut missed = false;
        for (at, reading) in &self.0 {
            let Some(value) = value(reading) else {
                // One answer without the value is a longer step, like a late one.
                last = last.filter(|_| !std::mem::replace(&mut missed, true));
                continue;
            };
            missed = false;
            let age = end.saturating_duration_since(*at).as_secs_f64();
            let point = (1.0 - age / Self::SPAN.as_secs_f64(), value);
            match runs.last_mut() {
                Some(run) if last.is_some_and(|t| *at - t <= Self::GAP) => run.push(point),
                _ => runs.push(vec![point]),
            }
            last = Some(*at);
        }
        runs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(items: &[(&str, f64)]) -> Values {
        items.iter().map(|(n, v)| (n.to_string(), *v)).collect()
    }

    #[test]
    fn processors_have_a_load_each_and_none_when_their_number_changes() {
        let before = [(50, 100), (0, 100), (7, 7)];
        let now = [(125, 200), (0, 200), (7, 7)];
        let (total, cores) = processors(&before, &now);
        assert_eq!(total, Some(62.5));
        assert_eq!(cores, [Some(25.0), Some(100.0), None]);
        assert_eq!(processors(&before[..2], &now), (None, Vec::new()));
    }

    #[test]
    fn what_has_grown_needs_two_answers_and_its_steps_can_start_again() {
        let numbers = |list: &[(&str, u64)]| -> Numbers {
            list.iter().map(|(n, v)| (n.to_string(), *v)).collect()
        };
        let wanted = [Value::Now(1), Value::Grown(2, 3)];
        let first = [
            numbers(&[("a", 7)]),
            numbers(&[("a", 100), ("b", 5), ("c", 9)]),
            numbers(&[("a", u64::from(u32::MAX)), ("b", 1), ("c", 1)]),
        ];
        let second = [
            numbers(&[("a", 8)]),
            // One has begun again, one had no step, one is new.
            numbers(&[("a", 130), ("b", 4), ("c", 9), ("d", 3)]),
            numbers(&[("a", 9), ("b", 3), ("c", 1), ("d", 3)]),
        ];
        let empty = vec![Numbers::new(); 3];
        let start = compared(&wanted, &empty, &first);
        assert_eq!(start, [values(&[("a", 7.0)]), Values::new()]);
        let all = compared(&wanted, &first, &second);
        assert_eq!(all, [values(&[("a", 8.0)]), values(&[("a", 3.0)])]);
    }

    /// What PDH got from the drivers for one counter.
    fn raw(counter: &Counter) -> BTreeMap<String, [u64; 2]> {
        let mut buffer = Vec::new();
        let counter = counter.handle.unwrap();
        let count = counted(counter, &mut buffer).unwrap_or_default();
        let items = buffer.as_ptr().cast::<PDH_RAW_COUNTER_ITEM_W>();
        let mut found = BTreeMap::new();
        for n in 0..count {
            let item = unsafe { &*items.add(n) };
            let numbers = [item.RawValue.FirstValue, item.RawValue.SecondValue];
            let name = unsafe { item.szName.to_string() }.unwrap();
            found.insert(name, numbers.map(|n| n as u64));
        }
        found
    }

    /// Every number that only grows lies between two direct answers.
    #[test]
    fn both_ways_give_the_same_numbers() {
        let mut query = Query::open(&[
            w!(r"\Processor Information(*)\% Processor Time"),
            w!(r"\Processor Information(_Total)\Processor Frequency"),
            w!(r"\Processor Information(_Total)\% Processor Performance"),
            w!(r"\Energy Meter(*)\Power"),
            w!(r"\GPU Adapter Memory(*)\Dedicated Usage"),
            w!(r"\PhysicalDisk(*)\Disk Read Bytes/sec"),
            w!(r"\PhysicalDisk(*)\Disk Write Bytes/sec"),
            w!(r"\PhysicalDisk(*)\Avg. Disk sec/Transfer"),
        ])
        .unwrap();
        let mut sources = [Source::clock(), Source::power(), Source::dedicated()];
        assert!(sources.iter().all(|s| matches!(s.way, Way::Direct(..))));
        let mut ask = || {
            let numbers = sources.each_mut().map(|source| {
                source.read();
                match &source.way {
                    Way::Direct(_, last) => last.clone(),
                    Way::Counted(_) => panic!("no direct answer"),
                }
            });
            let mut disks = super::super::hardware::disk_work();
            disks.sort_by_key(|d| d.number);
            (loads::processors(), numbers, disks)
        };
        // The first question to PDH takes long.
        query.read();
        let (mut compared, mut same) = (0, false);
        for _ in 0..4 {
            std::thread::sleep(Duration::from_millis(50));
            let before = ask();
            query.read().unwrap();
            let after = ask();
            let theirs: Vec<_> = query.counters.iter().map(raw).collect();
            let mut check = |what: &str, a: u64, n: u64, b: u64| {
                assert!((a..=b).contains(&n), "{what}: {a} {n} {b}");
                compared += 1;
            };
            let number = |name: &str| -> Option<(u32, u32)> {
                let (group, number) = name.split_once(',')?;
                Some((group.parse().ok()?, number.parse().ok()?))
            };
            let mut idle: Vec<_> = theirs[0].iter().collect();
            idle.retain(|(name, _)| number(name).is_some());
            idle.sort_by_key(|(name, _)| number(name));
            assert_eq!(idle.len(), before.0.len());
            for (n, (name, raw)) in idle.into_iter().enumerate() {
                check(name, before.0[n].0 as u64, raw[0], after.0[n].0 as u64);
            }
            let [clock, power, dedicated] = &before.1;
            let [clock_after, power_after, dedicated_after] = &after.1;
            assert_eq!(theirs[1]["_Total"][0], clock[0][""]);
            let speed = theirs[2]["_Total"];
            check("speed", clock[1][""], speed[0], clock_after[1][""]);
            // The steps have only 32 bits and begin again.
            let step = |n: u64| u64::from((n as u32).wrapping_sub(clock[2][""] as u32));
            check("steps", 0, step(speed[1]), step(clock_after[2][""]));
            assert_eq!(theirs[3].len(), power[0].len());
            for (name, raw) in &theirs[3] {
                check(name, power[0][name], raw[0], power_after[0][name]);
            }
            // The memory goes up and down.
            let used = |all: &Vec<Numbers>| all[0].clone();
            let counted: Numbers = theirs[4].iter().map(|(n, r)| (n.clone(), r[0])).collect();
            assert!(counted.keys().eq(used(dedicated).keys()));
            same |= counted == used(dedicated) || counted == used(dedicated_after);
            assert_eq!(theirs[5].len(), before.2.len() + 1);
            for (now, then) in before.2.iter().zip(&after.2) {
                let own = |all: &BTreeMap<String, [u64; 2]>| {
                    let number = now.number.to_string();
                    let own = |name: &String| name.split(' ').next() == Some(&number);
                    *all.iter().find(|(name, _)| own(name)).unwrap().1
                };
                let (a, b) = (&now.counts, &then.counts);
                let part = |n: i64| n as u64;
                check(
                    "read",
                    part(a.BytesRead),
                    own(&theirs[5])[0],
                    part(b.BytesRead),
                );
                let written = own(&theirs[6])[0];
                check("write", part(a.BytesWritten), written, part(b.BytesWritten));
                let [time, count] = own(&theirs[7]);
                let times = [a, b].map(|d| part(d.ReadTime + d.WriteTime));
                check("time", times[0], time, times[1]);
                let counts = [a, b].map(|d| u64::from(d.ReadCount) + u64::from(d.WriteCount));
                check("count", counts[0], count, counts[1]);
            }
        }
        assert!(same || theirs_are_missing(&query));
        println!("{compared} numbers are the same");
    }

    /// A computer without a graphics card has no memory of one.
    fn theirs_are_missing(query: &Query) -> bool {
        raw(&query.counters[4]).is_empty()
    }

    #[test]
    fn gpu_load_adds_processes_but_not_engines() {
        let engines = [
            ("pid_1_luid_0x0_0xA_phys_0_eng_0_engtype_3D", 20.0),
            ("pid_2_luid_0x0_0xA_phys_0_eng_0_engtype_3D", 15.0),
            ("pid_2_luid_0x0_0xA_phys_0_eng_1_engtype_Copy", 30.0),
            ("broken", 99.0),
        ];
        let engines = engines.map(|(name, value)| (Engine::read(name), value));
        let gpus = gpus(
            engines
                .iter()
                .map(|(engine, value)| (engine, *value))
                .collect(),
            &values(&[("luid_0x0_0xA_phys_0", 7.0), ("luid_0x0_0xB_phys_0", 0.0)]),
        );
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].load, Some(35.0));
        assert_eq!(gpus[0].dedicated, Some(7.0));
        assert_eq!(gpus[0].engines.len(), 2);
        assert_eq!(gpus[1].load, None);
    }

    #[test]
    fn a_pause_breaks_the_line_and_one_missed_value_does_not() {
        let start = Instant::now();
        let mut recent = Recent::default();
        let mut add = |second, cpu| {
            let reading = Reading {
                cpu,
                ..Default::default()
            };
            recent.push(start + Duration::from_secs(second), reading);
        };
        add(0, Some(9.0));
        add(10, Some(1.0));
        add(11, Some(0.0));
        add(12, None);
        add(13, Some(3.0));
        add(14, None);
        add(15, None);
        add(16, Some(3.0));
        add(30, Some(4.0));
        add(70, Some(5.0));
        let line = recent.line(|r| r.cpu);
        assert_eq!(line.iter().map(Vec::len).collect::<Vec<_>>(), [3, 1, 1, 1]);
        assert_eq!(line[0][0], (0.0, 1.0));
        assert_eq!(line[3], [(1.0, 5.0)]);
    }

    #[test]
    fn a_disk_that_comes_back_starts_a_line_of_its_own() {
        let start = Instant::now();
        let mut recent = Recent::default();
        let mut add = |second, names: &[&str]| {
            let disk = |name: &&str| Disk {
                name: (*name).into(),
                read: Some(second as f64),
                ..Default::default()
            };
            let reading = Reading {
                disks: names.iter().map(disk).collect(),
                ..Default::default()
            };
            recent.push(start + Duration::from_secs(second), reading);
            let line = |name: &str| {
                let read = |r: &Reading| r.disks.iter().find(|d| d.name == name)?.read;
                recent.line(read).iter().map(Vec::len).sum::<usize>()
            };
            (line("0 C:"), line("1 E:"))
        };
        assert_eq!(add(1, &["0 C:", "1 E:"]), (1, 1));
        // Windows gave no answer once, the disks are the same.
        assert_eq!(add(2, &[]), (1, 1));
        assert_eq!(add(3, &["0 C:", "1 E:"]), (2, 2));
        assert_eq!(add(4, &["0 C:"]), (3, 2));
        assert_eq!(add(5, &["0 C:", "1 E:"]), (4, 1));
    }

    /// The answer of Windows itself, unless it refuses to compare.
    fn formatted(counter: PDH_HCOUNTER) -> Option<Values> {
        let (mut bytes, mut count) = (0u32, 0u32);
        let format = PDH_FMT(PDH_FMT_DOUBLE.0 | NOCAP100);
        let mut ask = |items| unsafe {
            PdhGetFormattedCounterArrayW(counter, format, &mut bytes, &mut count, items);
            (bytes, count)
        };
        let mut buffer = vec![0u64; (ask(None).0 as usize).div_ceil(8) + 1];
        let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        let count = ask(Some(items)).1 as usize;
        let items = unsafe { std::slice::from_raw_parts(items, count) };
        let known = items.iter().filter(|i| valid(i.FmtValue.CStatus));
        let value = |i: &PDH_FMT_COUNTERVALUE_ITEM_W| unsafe {
            (
                i.szName.to_string().unwrap(),
                i.FmtValue.Anonymous.doubleValue,
            )
        };
        Some(known.map(value).collect()).filter(|v: &Values| !v.is_empty())
    }

    #[test]
    fn our_comparison_gives_the_numbers_of_windows() {
        let mut query = PDH_HQUERY::default();
        unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) };
        let mut counters = [
            w!(r"\Processor Information(*)\% Processor Time"),
            w!(r"\Processor Information(_Total)\% Processor Performance"),
            w!(r"\Memory\Free & Zero Page List Bytes"),
            w!(r"\PhysicalDisk(*)\% Idle Time"),
            w!(r"\PhysicalDisk(*)\Disk Read Bytes/sec"),
            w!(r"\PhysicalDisk(*)\Avg. Disk sec/Transfer"),
            w!(r"\Network Interface(*)\Bytes Received/sec"),
            w!(r"\Network Interface(*)\Current Bandwidth"),
            w!(r"\GPU Engine(*)\Utilization Percentage"),
            w!(r"\Energy Meter(*)\Power"),
        ]
        .map(|path| Counter::new(query, path));
        let mut compared = 0;
        for turn in 0..4 {
            unsafe { PdhCollectQueryData(query) };
            for (n, counter) in counters.iter_mut().enumerate() {
                let ours = counter.values();
                let Some(windows) = counter.handle.and_then(formatted) else {
                    continue;
                };
                for (name, value) in windows.iter().filter(|_| turn > 0) {
                    let own = ours.get(name).copied();
                    let near = own.is_some_and(|own| (own - value).abs() < 1e-6 * value.max(1.0));
                    assert!(near, "{n} {name}: {own:?} instead of {value}");
                    compared += 1;
                }
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        unsafe { PdhCloseQuery(query) };
        assert!(compared > 0);
        println!("{compared} values are the same");
    }

    #[test]
    fn the_free_memory_is_that_of_the_counter() {
        let mut query = PDH_HQUERY::default();
        unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) };
        let mut counter = Counter::new(query, w!(r"\Memory\Free & Zero Page List Bytes"));
        // Another program can take a lot between the two answers.
        let near = (0..10).any(|_| {
            unsafe { PdhCollectQueryData(query) };
            let theirs = counter.values().into_values().next().unwrap();
            let ours = memory().unwrap().free.unwrap() as f64;
            println!("{theirs} {ours}");
            (theirs - ours).abs() < 32.0 * 1024.0 * 1024.0
        });
        unsafe { PdhCloseQuery(query) };
        assert!(near);
    }

    #[test]
    fn this_computer_reports_plausible_values() {
        let mut monitor = Monitor::open();
        std::thread::sleep(Duration::from_millis(1100));
        let reading = monitor.read();
        let memory = reading.memory.unwrap();
        assert!(memory.available <= memory.total && memory.total > 0);
        if let Some(cpu) = reading.cpu {
            assert!((0.0..=100.0).contains(&cpu));
            assert_eq!(
                reading.cores.len(),
                std::thread::available_parallelism().unwrap().get()
            );
        }
    }
}
