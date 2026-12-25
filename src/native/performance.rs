//! Current load of the whole computer, read from the Windows performance
//! counters. A counter that is missing or has no value yet stays None, so a
//! gap is never drawn as zero load.
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Mutex,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::ERROR_SUCCESS,
        Graphics::Dxgi::*,
        System::{Performance::*, ProcessStatus::*},
    },
    core::{Error, PCWSTR, Result, w},
};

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

type Values = BTreeMap<String, f64>;

/// PDH_FMT_NOCAP100, missing from the bindings.
const NOCAP100: u32 = 0x8000;

/// What Windows counted at one moment, by the name of the instance.
type Counted = BTreeMap<String, PDH_RAW_COUNTER>;

/// The values come from the two last answers of Windows, compared here. Its own
/// comparison refuses all instances as soon as one program with a window has
/// closed and another one has opened between the two moments.
pub(super) struct Counter {
    handle: Option<PDH_HCOUNTER>,
    last: Counted,
}

impl Counter {
    pub(super) fn new(query: PDH_HQUERY, path: PCWSTR) -> Self {
        let mut counter = PDH_HCOUNTER::default();
        let code = unsafe { PdhAddEnglishCounterW(query, path, 0, &mut counter) };
        Self {
            handle: (code == ERROR_SUCCESS.0).then_some(counter),
            last: Counted::new(),
        }
    }

    /// Call once after every collection of the query. A rate has its first
    /// value after the second one.
    pub(super) fn values(&mut self) -> Values {
        // After a failure the next answer is compared with the one before it.
        let Some((counter, now)) = self.handle.and_then(|c| Some((c, counted(c)?))) else {
            return Values::new();
        };
        let before = std::mem::replace(&mut self.last, now);
        let value = |(name, now): (&String, &PDH_RAW_COUNTER)| {
            Some((name.clone(), compare(counter, now, before.get(name))?))
        };
        self.last.iter().filter_map(value).collect()
    }
}

fn valid(status: u32) -> bool {
    status == PDH_CSTATUS_VALID_DATA || status == PDH_CSTATUS_NEW_DATA
}

fn counted(counter: PDH_HCOUNTER) -> Option<Counted> {
    let (mut bytes, mut count) = (0u32, 0u32);
    // The set of instances can grow between the two calls.
    for _ in 0..4 {
        // Names follow the records in the same buffer.
        let mut buffer = vec![0u64; (bytes as usize).div_ceil(8)];
        let items = buffer.as_mut_ptr().cast::<PDH_RAW_COUNTER_ITEM_W>();
        let items = (!buffer.is_empty()).then_some(items);
        let code = unsafe { PdhGetRawCounterArrayW(counter, &mut bytes, &mut count, items) };
        if code == PDH_MORE_DATA {
            continue;
        }
        if code != ERROR_SUCCESS.0 || buffer.is_empty() {
            return None;
        }
        let items = buffer.as_ptr().cast::<PDH_RAW_COUNTER_ITEM_W>();
        let items = unsafe { std::slice::from_raw_parts(items, count as usize) };
        let mut counted = Counted::new();
        for item in items.iter().filter(|item| valid(item.RawValue.CStatus)) {
            let Ok(name) = (unsafe { item.szName.to_string() }) else {
                continue;
            };
            // Two equal devices can share one name.
            let mut key = name.clone();
            let mut n = 2;
            while counted.contains_key(&key) {
                key = format!("{name} #{n}");
                n += 1;
            }
            counted.insert(key, item.RawValue);
        }
        return Some(counted);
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

pub struct Monitor {
    query: PDH_HQUERY,
    processor: Counter,
    free: Counter,
    frequency: Counter,
    performance: Counter,
    disk_idle: Counter,
    disk_read: Counter,
    disk_write: Counter,
    disk_time: Counter,
    received: Counter,
    sent: Counter,
    bandwidth: Counter,
    engines: Counter,
    dedicated: Counter,
}

// A query has no thread affinity. It is only ever used by one worker at a time.
unsafe impl Send for Monitor {}

impl Drop for Monitor {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

impl Monitor {
    pub fn open() -> Result<Self> {
        Self::with(true, true, true)
    }

    /// Only the load of the processor or of the graphics cards.
    pub fn loads(cpu: bool, gpu: bool) -> Result<Self> {
        Self::with(cpu, gpu, false)
    }

    fn with(cpu: bool, gpu: bool, rest: bool) -> Result<Self> {
        let mut query = PDH_HQUERY::default();
        let code = unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) };
        if code != ERROR_SUCCESS.0 {
            return Err(Error::from_hresult(windows::core::HRESULT(code as i32)));
        }
        let only = |wanted, path| {
            if wanted {
                Counter::new(query, path)
            } else {
                Counter {
                    handle: None,
                    last: Counted::new(),
                }
            }
        };
        let add = |path| only(rest, path);
        let mut monitor = Self {
            query,
            processor: only(cpu, w!(r"\Processor Information(*)\% Processor Time")),
            free: add(w!(r"\Memory\Free & Zero Page List Bytes")),
            frequency: add(w!(r"\Processor Information(_Total)\Processor Frequency")),
            performance: add(w!(
                r"\Processor Information(_Total)\% Processor Performance"
            )),
            disk_idle: add(w!(r"\PhysicalDisk(*)\% Idle Time")),
            disk_read: add(w!(r"\PhysicalDisk(*)\Disk Read Bytes/sec")),
            disk_write: add(w!(r"\PhysicalDisk(*)\Disk Write Bytes/sec")),
            disk_time: add(w!(r"\PhysicalDisk(*)\Avg. Disk sec/Transfer")),
            received: add(w!(r"\Network Interface(*)\Bytes Received/sec")),
            sent: add(w!(r"\Network Interface(*)\Bytes Sent/sec")),
            bandwidth: add(w!(r"\Network Interface(*)\Current Bandwidth")),
            engines: only(gpu, w!(r"\GPU Engine(*)\Utilization Percentage")),
            dedicated: add(w!(r"\GPU Adapter Memory(*)\Dedicated Usage")),
        };
        // Rates compare two moments. This is the first one.
        monitor.read();
        Ok(monitor)
    }

    /// Call from a worker, at most about once a second.
    pub fn read(&mut self) -> Reading {
        let mut reading = Reading {
            memory: memory(),
            ..Default::default()
        };
        if unsafe { PdhCollectQueryData(self.query) } != ERROR_SUCCESS.0 {
            return reading;
        }
        (reading.cpu, reading.cores) = processors(&self.processor.values());
        let free = self.free.values().into_values().next();
        if let Some(memory) = &mut reading.memory {
            // The two numbers are read one after the other.
            memory.free = free.map(|bytes| (bytes as u64).min(memory.available));
        }
        reading.megahertz = self
            .frequency
            .values()
            .into_values()
            .next()
            .zip(self.performance.values().into_values().next())
            .map(|(base, percent)| base * percent / 100.0);
        reading.disks = disks(
            &self.disk_idle.values(),
            &self.disk_read.values(),
            &self.disk_write.values(),
            &self.disk_time.values(),
        );
        let (received, sent) = (self.received.values(), self.sent.values());
        reading.networks = self
            .bandwidth
            .values()
            .into_iter()
            .map(|(name, bits)| Network {
                received: received.get(&name).copied(),
                sent: sent.get(&name).copied(),
                bits_per_second: Some(bits),
                name,
            })
            .collect();
        reading.gpus = gpus(&self.engines.values(), &self.dedicated.values());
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

fn processors(values: &Values) -> (Option<f64>, Vec<Option<f64>>) {
    let mut cores: Vec<((u32, u32), f64)> = values
        .iter()
        .filter_map(|(name, &value)| {
            let (group, number) = name.split_once(',')?;
            Some((
                (group.parse().ok()?, number.parse().ok()?),
                value.min(100.0),
            ))
        })
        .collect();
    // Text order would put 10 before 2.
    cores.sort_by_key(|(id, _)| *id);
    (
        values.get("_Total").map(|v| v.min(100.0)),
        cores.into_iter().map(|(_, value)| Some(value)).collect(),
    )
}

fn disks(idle: &Values, read: &Values, write: &Values, time: &Values) -> Vec<Disk> {
    let mut disks: Vec<Disk> = read
        .iter()
        .filter(|(name, _)| *name != "_Total")
        .map(|(name, &bytes)| Disk {
            name: name.clone(),
            // Windows can report slightly more than 100 % idle.
            active: idle.get(name).map(|v| (100.0 - v).clamp(0.0, 100.0)),
            read: Some(bytes),
            write: write.get(name).copied(),
            seconds_per_transfer: time.get(name).copied(),
        })
        .collect();
    let number = |d: &Disk| {
        let digits = d.name.split(' ').next().unwrap_or_default();
        digits.parse::<u32>().unwrap_or(u32::MAX)
    };
    disks.sort_by_key(number);
    disks
}

/// "pid_4_luid_0x0_0xABCD_phys_0_eng_3_engtype_3D" holds one process on one
/// engine. Processes add up, engines do not.
pub(super) fn gpus(engines: &Values, dedicated: &Values) -> Vec<Gpu> {
    let mut adapters: BTreeMap<String, BTreeMap<(u32, String), f64>> = BTreeMap::new();
    for (name, value) in engines {
        let Some((_, rest)) = name.split_once("_luid_") else {
            continue;
        };
        let Some((luid, engine)) = rest.split_once("_eng_") else {
            continue;
        };
        let Some((number, kind)) = engine.split_once("_engtype_") else {
            continue;
        };
        let Ok(number) = number.parse() else { continue };
        *adapters
            .entry(luid.to_owned())
            .or_default()
            .entry((number, kind.to_owned()))
            .or_default() += value;
    }
    for name in dedicated.keys() {
        if let Some(luid) = name.strip_prefix("luid_") {
            adapters.entry(luid.to_owned()).or_default();
        }
    }
    adapters
        .into_iter()
        .map(|(luid, engines)| {
            let engines: Vec<_> = engines
                .into_iter()
                .map(|((_, kind), value)| (kind, value.min(100.0)))
                .collect();
            Gpu {
                load: engines.iter().map(|(_, v)| *v).reduce(f64::max),
                dedicated: dedicated.get(&format!("luid_{luid}")).copied(),
                engines,
                name: None,
                luid,
            }
        })
        .collect()
}

/// Asking for the adapters takes longer than reading all their counters.
struct Adapters {
    factory: IDXGIFactory1,
    names: BTreeMap<String, String>,
}

// The objects of DXGI have no thread affinity.
unsafe impl Send for Adapters {}

/// Hardware adapters by the same identifier the counters use.
pub(super) fn adapters() -> Result<BTreeMap<String, String>> {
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
    *known = Some(Adapters {
        factory,
        names: names.clone(),
    });
    Ok(names)
}

fn memory() -> Option<Memory> {
    let mut info = PERFORMANCE_INFORMATION::default();
    let size = size_of::<PERFORMANCE_INFORMATION>() as u32;
    unsafe { K32GetPerformanceInfo(&mut info, size) }
        .ok()
        .ok()?;
    let bytes = |pages: usize| pages as u64 * info.PageSize as u64;
    Some(Memory {
        total: bytes(info.PhysicalTotal),
        available: bytes(info.PhysicalAvailable),
        committed: bytes(info.CommitTotal),
        commit_limit: bytes(info.CommitLimit),
        cached: bytes(info.SystemCache),
        paged_pool: bytes(info.KernelPaged),
        nonpaged_pool: bytes(info.KernelNonpaged),
        free: None,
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
    fn processors_follow_their_numbers_and_missing_totals_stay_missing() {
        let (total, cores) = processors(&values(&[
            ("0,10", 10.0),
            ("0,2", 2.0),
            ("0,_Total", 50.0),
            ("1,0", 130.0),
        ]));
        assert_eq!(total, None);
        assert_eq!(cores, [Some(2.0), Some(10.0), Some(100.0)]);
    }

    #[test]
    fn gpu_load_adds_processes_but_not_engines() {
        let gpus = gpus(
            &values(&[
                ("pid_1_luid_0x0_0xA_phys_0_eng_0_engtype_3D", 20.0),
                ("pid_2_luid_0x0_0xA_phys_0_eng_0_engtype_3D", 15.0),
                ("pid_2_luid_0x0_0xA_phys_0_eng_1_engtype_Copy", 30.0),
                ("broken", 99.0),
            ]),
            &values(&[("luid_0x0_0xA_phys_0", 7.0), ("luid_0x0_0xB_phys_0", 0.0)]),
        );
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].load, Some(35.0));
        assert_eq!(gpus[0].dedicated, Some(7.0));
        assert_eq!(gpus[0].engines.len(), 2);
        assert_eq!(gpus[1].load, None);
    }

    #[test]
    fn disks_keep_their_numbers_and_clamp_idle_time() {
        let read = values(&[("10 E:", 1.0), ("2 D:", 2.0), ("_Total", 3.0)]);
        let disks = disks(
            &values(&[("2 D:", 100.4)]),
            &read,
            &Values::new(),
            &Values::new(),
        );
        assert_eq!(disks[0].name, "2 D:");
        assert_eq!((disks[0].active, disks[0].write), (Some(0.0), None));
        assert_eq!((disks[1].name.as_str(), disks[1].active), ("10 E:", None));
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
    fn this_computer_reports_plausible_values() {
        let mut monitor = Monitor::open().unwrap();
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
