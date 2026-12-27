//! Load of the whole computer: every resource as a block with its curve, or one
//! of them with all of its parts. The last minute is measured only while the
//! page is on screen, longer periods come from the timeline. A pause stays
//! visible as a gap.
use super::{
    cursor::Board,
    processor::View,
    sections::{ACTION, LIST},
    sensors::Sensors,
    timeline::{self, Timeline},
    *,
};
use crate::{
    theme::size,
    workspace::{
        chrome::Area,
        controls::{
            Button,
            chart::{self, Chart, Look, Part, Plot, Runs, Strip, fact_text},
        },
    },
};
use new_win::{
    load::Period,
    native::{
        hardware, machine,
        performance::{
            self as readings, Disk as Drive, Monitor, Network as Adapter, Reading, Recent,
        },
    },
};
use std::{collections::HashSet, time::Duration};

/// The block of the processor, or the page of one resource.
pub(super) const FIRST: u16 = LIST;
/// The blocks of the other resources.
pub(super) const SECOND: u16 = sections::TABLES_END + 1;
const BLOCKS_END: u16 = SECOND + 3;
pub(super) const PERIODS: std::ops::RangeInclusive<u16> = BLOCKS_END + 1..=BLOCKS_END + 5;
/// The panel beside the charts, see `side`.
pub(super) const SIDE: u16 = BLOCKS_END + 6;
pub(super) const END: u16 = SIDE + side::COUNT - 1;
/// The top of the blocks and of the panel, below the periods.
pub(super) const TOP: i32 = 104 + size::GAP;
/// Four blocks side by side are not narrower than this.
const NARROW: i32 = 225;
/// The last minute takes only readings that cover less than this.
const LONG: Duration = Duration::from_secs(7);
/// Two moments closer than this measure noise: the processor counts its time
/// in steps of 16 ms.
pub(super) const SHORT: Duration = Duration::from_millis(500);
/// After a longer pause, such as sleep, the counters start again.
const SLEEP: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resource {
    Processor,
    Memory,
    Graphics,
    Disk,
    Network,
}

use Resource::*;

impl Resource {
    pub(super) const ALL: [Self; 5] = [Processor, Memory, Graphics, Disk, Network];

    pub(super) fn title(self) -> (&'static str, &'static str) {
        match self {
            Processor => ("CPU", "Процесор"),
            Memory => ("Memory", "Пам’ять"),
            Graphics => ("GPU", "Відеокарта"),
            Disk => ("Disk", "Диск"),
            Network => ("Network", "Мережа"),
        }
    }

    pub(super) fn icon(self) -> char {
        match self {
            Processor => '\u{eea1}',
            Memory => '\u{eea0}',
            Graphics => '\u{e950}',
            Disk => '\u{eda2}',
            Network => '\u{e968}',
        }
    }

    pub(in crate::workspace) fn color(self) -> u32 {
        match self {
            Processor => 0xbdb0ff,
            Memory => 0x83ccff,
            Graphics => 0x6be1bd,
            Disk => 0xffca89,
            Network => 0xff98b7,
        }
    }

    /// What its chart measures, for a page that already has its name as the
    /// title.
    fn measure(self) -> (&'static str, &'static str) {
        match self {
            Processor | Graphics | Disk => ("Load", "Навантаження"),
            Memory => ("In use", "Використано"),
            Network => ("Throughput", "Швидкість передавання"),
        }
    }

    fn unit(self) -> fn(&Window, f64) -> String {
        match self {
            Memory => gigabytes,
            Network => bits,
            _ => share,
        }
    }

    /// Several disks, adapters or connections give the busiest one. Adding them
    /// would count virtual devices twice.
    pub(super) fn load(self, r: &Reading) -> Option<f64> {
        match self {
            Processor => r.cpu,
            Memory => r
                .memory
                .map(|m| (m.total - m.available.min(m.total)) as f64),
            Graphics => r.graphics(),
            Disk => busiest(r.disks.iter().map(|d| d.active)),
            Network => busiest(r.networks.iter().map(traffic)),
        }
    }

    /// The same of one card, disk or adapter. The others have no devices.
    fn load_of(self, r: &Reading, device: Option<&str>) -> Option<f64> {
        match self {
            Processor | Memory => self.load(r),
            Graphics => {
                let device = device?;
                r.gpus.iter().find(|g| g.luid == device)?.load
            }
            Disk => {
                let device = device?;
                r.disks.iter().find(|d| d.name == device)?.active
            }
            Network => flow(r, Network, device?),
        }
    }
}

/// The traffic of one adapter or disk.
fn flow(r: &Reading, resource: Resource, name: &str) -> Option<f64> {
    match resource {
        Network => traffic(r.networks.iter().find(|n| n.name == name)?),
        _ => {
            let disk = r.disks.iter().find(|d| d.name == name)?;
            Some(disk.read? + disk.write?)
        }
    }
}

/// What it receives or reads, and what it sends or writes.
fn direction(r: &Reading, resource: Resource, name: &str, n: usize) -> Option<f64> {
    if resource == Network {
        let own = r.networks.iter().find(|a| a.name == name)?;
        return [own.received, own.sent][n].map(|bytes| bytes * 8.0);
    }
    let own = r.disks.iter().find(|d| d.name == name)?;
    [own.read, own.write][n]
}

fn busiest(values: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    values.flatten().reduce(f64::max)
}

/// Bits per second in both directions.
fn traffic(n: &Adapter) -> Option<f64> {
    Some((n.received? + n.sent?) * 8.0)
}

/// The upper edges of a scale. Their quarters are short numbers too.
const EDGES: [f64; 5] = [1.0, 1.6, 2.0, 4.0, 6.0];

/// "VideoDecode" becomes "Video decode", "Compute_0" is the first of its kind.
pub(super) fn engine_name(name: &str) -> String {
    let mut text = String::new();
    for c in name.strip_suffix("_0").unwrap_or(name).chars() {
        if c.is_uppercase() && text.ends_with(char::is_lowercase) {
            text.push(' ');
            text.extend(c.to_lowercase());
        } else {
            text.push(if c == '_' { ' ' } else { c });
        }
    }
    text
}

/// The next edge with zeros, so the scale does not jump on every reading.
pub(in crate::workspace) fn ceiling(value: f64) -> f64 {
    let mut step = 100_000.0;
    loop {
        if let Some(edge) = EDGES.into_iter().find(|edge| value <= edge * step) {
            return edge * step;
        }
        step *= 10.0;
    }
}

/// The same for bytes, whose units grow by 1024.
pub(super) fn byte_ceiling(value: f64) -> f64 {
    let mut unit = 1024.0;
    while value > 600.0 * unit {
        unit *= 1024.0;
    }
    let steps = [1.0, 10.0, 100.0].into_iter();
    let mut edges = steps.flat_map(|step| EDGES.map(|edge| edge * step * unit));
    edges.find(|&edge| value <= edge).unwrap_or(1024.0 * unit)
}

/// The names of the five lines of a scale, from "16 Mbps" down to "0".
fn scale(uk: bool, top: &str) -> Vec<String> {
    let end = top.find(|c: char| !c.is_ascii_digit() && !".,".contains(c));
    let (number, unit) = top.split_at(end.unwrap_or(top.len()));
    let edge: f64 = number.replace(',', ".").parse().unwrap_or(0.0);
    let line = |quarter: u32| {
        let text = format!("{:.2}", edge * f64::from(quarter) / 4.0);
        let text = text.trim_end_matches('0').trim_end_matches('.');
        let unit = if quarter == 4 || unit == "%" {
            unit
        } else {
            ""
        };
        amount(uk, format!("{text}{unit}"))
    };
    (0..=4).rev().map(line).collect()
}

/// The upper edge of a scale for a speed, how to read the speed and by how much
/// its units grow.
type Unit = (fn(f64) -> f64, fn(&Window, f64) -> String, f64);
const BITS: Unit = (ceiling, bits, 1000.0);
const BYTES: Unit = (byte_ceiling, bytes, 1024.0);

/// The upper edges of such a scale with the longest names. No digit is wider
/// than a 4.
fn longest(win: &Window, (_, read, base): Unit) -> Vec<String> {
    let edge = |power| read(win, 400.0 * base.powi(power));
    (1..=3).map(edge).collect()
}

/// How long a disk takes to answer. One that nobody asks has no time, and "0.0"
/// would look like a broken sensor.
fn delay(win: &Window, disk: &Drive) -> Option<String> {
    if disk.read.zip(disk.write) == Some((0.0, 0.0)) {
        return Some("—".into());
    }
    let unit = win.tr("ms", "мс");
    let text = match disk.seconds_per_transfer? * 1000.0 {
        ..0.05 => format!("<\u{a0}0.1 {unit}"),
        long => format!("{long:.1} {unit}"),
    };
    Some(amount(win.uk(), text))
}

/// The time axis of the last minute.
fn minute(win: &Window) -> ([String; 2], Vec<String>) {
    let marks = ["50", "40", "30", "20", "10"].map(str::to_owned);
    let ends = [win.tr("60 s", "60 с"), win.tr("Now", "Зараз")];
    (ends.map(str::to_owned), marks.into())
}

fn percent(win: &Window, value: Option<f64>) -> String {
    value.map_or("—".into(), |v| {
        win.percent(format_args!("{:.0}", v.clamp(0.0, 100.0)))
    })
}

fn scaled(uk: bool, value: f64, units: [&str; 4], base: f64) -> String {
    let mut value = value.max(0.0);
    let mut unit = 0;
    while value >= base && unit < 3 {
        value /= base;
        unit += 1;
    }
    let digits = usize::from(value < 100.0 && (value * 10.0).round() % 10.0 > 0.0);
    amount(uk, format!("{value:.digits$} {}", units[unit]))
}

pub(in crate::workspace) fn bits(win: &Window, value: f64) -> String {
    scaled(
        win.uk(),
        value,
        if win.uk() {
            ["біт/с", "кбіт/с", "Мбіт/с", "Гбіт/с"]
        } else {
            ["bps", "kbps", "Mbps", "Gbps"]
        },
        1000.0,
    )
}

pub(super) fn bytes(win: &Window, value: f64) -> String {
    scaled(
        win.uk(),
        value,
        if win.uk() {
            ["Б/с", "КБ/с", "МБ/с", "ГБ/с"]
        } else {
            ["B/s", "KB/s", "MB/s", "GB/s"]
        },
        1024.0,
    )
}

pub(in crate::workspace) fn size(win: &Window, value: f64) -> String {
    size_in(win.uk(), value)
}

pub(super) fn size_in(uk: bool, value: f64) -> String {
    scaled(
        uk,
        value,
        if uk {
            ["Б", "КБ", "МБ", "ГБ"]
        } else {
            ["B", "KB", "MB", "GB"]
        },
        1024.0,
    )
}

fn share(win: &Window, value: f64) -> String {
    percent(win, Some(value))
}

pub(super) fn gigabytes(win: &Window, value: f64) -> String {
    let unit = win.tr("GB", "ГБ");
    amount(win.uk(), format!("{:.1} {unit}", value / 1_073_741_824.0))
}

/// "8.4 / 12 GB"
pub(super) fn part_of(win: &Window, used: f64, all: f64) -> String {
    let used = gigabytes(win, used);
    let used = used.split(char::is_whitespace).next().unwrap_or_default();
    format!("{used} / {}", sections::capacity(win, all as u64))
}

/// The buttons of all blocks in the order of the resources.
pub(super) fn blocks() -> impl Iterator<Item = u16> {
    [FIRST].into_iter().chain(SECOND..=BLOCKS_END)
}

/// What the blocks have together.
pub(super) fn area(a: &Area) -> [i32; 4] {
    let width = a.width - side::width(a) - 43;
    [a.x + 22, TOP, width, a.h - 46 - size::GAP - TOP]
}

/// The processor over the whole width and the others below it, in one row or in
/// two.
pub(super) fn places([x, y, w, h]: [i32; 4]) -> [[i32; 4]; 5] {
    let gap = size::GAP;
    let columns = if w >= 4 * NARROW + 3 * gap { 4 } else { 2 };
    let rows = 4 / columns;
    let first = h * if rows == 1 { 45 } else { 36 } / 100;
    let edge = |n| (w + gap) * n / columns;
    let line = |n| first + gap + (h - first) * n / rows;
    std::array::from_fn(|n| {
        let Some(n) = n.checked_sub(1) else {
            return [x, y, w, first];
        };
        let (row, column) = (n as i32 / columns, n as i32 % columns);
        let (left, top) = (edge(column), line(row));
        let (wide, high) = (edge(column + 1) - left, line(row + 1) - top);
        [x + left, y + top, wide - gap, high - gap]
    })
}

/// Whether two facts fit side by side into a block only with short names.
fn narrow(win: &Window, resource: Resource) -> bool {
    places(area(&win.area(640)))[resource as usize][2] < chart::NARROW
}

/// What stays the same while the page is open.
#[derive(Clone)]
struct Devices {
    processor: Option<String>,
    installed: Option<u64>,
    slots: Vec<Option<hardware::Module>>,
    graphics: Vec<hardware::Gpu>,
}

/// What a worker brings back. The monitor returns for the next reading.
pub(super) struct Sample {
    monitor: Monitor,
    devices: Devices,
    at: Instant,
    /// The page was open.
    live: bool,
    /// The last one is the newest.
    taken: Vec<Taken>,
}

struct Taken {
    reading: Reading,
    /// Unix time.
    end: f64,
    seconds: f64,
}

impl Devices {
    fn pretend(&mut self) {
        self.processor = scene::machine().processor;
        self.installed = scene::machine().installed_memory;
        self.slots = scene::modules();
        self.graphics = scene::graphics();
    }

    /// The own memory of a graphics card. Its number is "0x0_0xABCD" and more.
    fn video(&self, luid: &str) -> Option<u64> {
        let mut parts = luid.split('_').map(|part| {
            let digits = part.strip_prefix("0x")?;
            u32::from_str_radix(digits, 16).ok()
        });
        let luid = (parts.next()??.cast_signed(), parts.next()??);
        let card = self.graphics.iter().find(|g| g.luid == luid)?;
        Some(card.memory).filter(|&n| n > 0)
    }

    fn module(&self) -> Option<&hardware::Module> {
        self.slots.iter().flatten().next()
    }

    /// Speed, slots in use, form factor and what the hardware keeps.
    fn memory(&self, win: &Window, total: u64) -> [Option<String>; 4] {
        let module = self.module();
        let speed = module.and_then(|m| m.speed);
        let speed = speed.map(|n| amount(win.uk(), format!("{n} {}", win.tr("MT/s", "МТ/с"))));
        let used = self.slots.iter().flatten().count();
        let slots = (used > 0).then(|| {
            let of = win.tr("of", "з");
            format!("{used} {of} {}", self.slots.len())
        });
        let form = module.and_then(|m| m.form).map(str::to_owned);
        let kept = self.installed.and_then(|n| n.checked_sub(total));
        let kept = kept.filter(|&n| n > 0);
        [speed, slots, form, kept.map(|n| size(win, n as f64))]
    }
}

#[derive(Default)]
pub(super) struct Performance {
    pub(super) recent: Recent,
    monitor: Option<Monitor>,
    devices: Option<Devices>,
    at: Option<Instant>,
    pub(super) detail: Option<Resource>,
    pub(super) view: View,
    /// The card, the disk and the adapter that the blocks are about, in the
    /// order of the resources.
    leaders: [Option<String>; 5],
    /// The disk and the adapter that the user has chosen.
    chosen: [Option<String>; 2],
    /// The engines that have worked, each with its graphics card.
    engines: HashSet<(String, String)>,
    pub(super) reading: bool,
    error: Option<String>,
    pub(super) board: Board,
}

fn read(
    known: Option<(Monitor, Instant)>,
    engines: engines::Shared,
    devices: Option<Devices>,
    live: bool,
) -> Box<Sample> {
    let fresh = known.is_none();
    let (mut monitor, mut at) = known.unwrap_or_else(|| (Monitor::beside(engines), Instant::now()));
    let age = at.elapsed();
    let mut taken = Vec::new();
    let mut take = |monitor: &mut Monitor| {
        let reading = monitor.read();
        let last = std::mem::replace(&mut at, Instant::now());
        taken.push(Taken {
            reading,
            end: timeline::now(),
            seconds: (at - last).as_secs_f64(),
        });
        at
    };
    // What was not on screen belongs to the longer periods only.
    let long = live && age > LONG;
    if long {
        take(&mut monitor);
    }
    if fresh || long {
        // Without the pause the first rate is noise.
        std::thread::sleep(reading::SPAN);
    }
    let at = take(&mut monitor);
    Box::new(Sample {
        devices: devices.unwrap_or_else(|| {
            let machine = machine::read();
            Devices {
                processor: machine.processor,
                installed: machine.installed_memory,
                slots: hardware::slots(),
                graphics: hardware::graphics(),
            }
        }),
        at,
        live,
        taken,
        monitor,
    })
}

pub(super) fn create(win: &mut Window) -> Result<()> {
    for id in blocks().chain(SIDE..=END) {
        win.canvas(id)?;
    }
    Ok(())
}

impl Performance {
    /// Logical processors in the newest reading.
    pub(super) fn threads(&self) -> usize {
        self.recent.latest().map_or(0, |r| r.cores.len())
    }

    /// Nothing is being read and the last reading is at least this old.
    pub(super) fn idle_for(&self, time: Duration) -> bool {
        !self.reading && self.at.is_none_or(|at| at.elapsed() >= time)
    }

    /// One resource over a longer period, on the scale of the last minute.
    fn long(
        &self,
        win: &Window,
        resource: Resource,
        (period, past): (Period, &Timeline),
        sensors: &Sensors,
    ) -> Chart {
        let line = past.line(period, resource as usize);
        let peak = line.runs.iter().flatten().map(|p| p.1).fold(0.0, f64::max);
        let read = resource.unit();
        let shown = |value: f64| read(win, value);
        let top = match resource {
            Memory => {
                let memory = self.recent.latest().and_then(|r| r.memory);
                memory.map_or(peak, |m| m.total as f64).max(1.0)
            }
            Network => ceiling(peak),
            _ => 100.0,
        };
        let or_dash = |value: Option<f64>| value.map_or("—".into(), shown);
        // The device and what it does now are the same as in the last minute.
        let plot = Plot {
            scale: scale(win.uk(), &shown(top)),
            full: top,
            gaps: past.gaps(win, period, &line.runs),
            runs: line
                .runs
                .iter()
                .map(|run| {
                    let point = |&(x, y): &(f64, f64)| (x as f32, (y / top) as f32);
                    run.iter().map(point).collect()
                })
                .collect(),
            ..self.overall(win, resource, sensors)
        };
        let time = |seconds| history::duration(win, Duration::from_secs_f64(seconds));
        let facts = if line.average.is_none() {
            Vec::new()
        } else if self.detail.is_some() {
            vec![
                (win.tr("Average", "Середнє"), or_dash(line.average)),
                (win.tr("Peak", "Пік"), or_dash(line.top)),
                (
                    win.tr("Time with records", "Час із записами"),
                    time(line.covered),
                ),
            ]
        } else {
            let average = if narrow(win, resource) {
                win.tr("avg", "сер.")
            } else {
                win.tr("average", "середнє")
            };
            vec![
                (average, or_dash(line.average)),
                (win.tr("peak", "пік"), or_dash(line.top)),
            ]
        };
        Chart {
            now: Some(win.tr("now", "зараз")),
            color: resource.color(),
            plots: vec![plot],
            facts: facts
                .into_iter()
                .map(|(name, value)| (name.into(), value))
                .collect(),
            strip: None,
            hint: Default::default(),
            late: Default::default(),
            still: Default::default(),
            ends: timeline::ends(win, period),
            marks: timeline::marks(win, period),
            look: self.look(resource),
        }
    }

    fn look(&self, resource: Resource) -> Look {
        if self.detail.is_some() {
            Look::Page
        } else {
            Look::Block(resource.icon())
        }
    }

    fn runs(&self, top: f64, value: impl Fn(&Reading) -> Option<f64>) -> Runs {
        self.recent
            .line(value)
            .into_iter()
            .map(|run| {
                run.into_iter()
                    .map(|(x, y)| (x as f32, (y / top.max(1.0)) as f32))
                    .collect()
            })
            .collect()
    }

    fn peak(&self, value: impl Fn(&Reading) -> Option<f64>) -> f64 {
        let runs = self.recent.line(value);
        ceiling(runs.iter().flatten().map(|p| p.1).fold(0.0, f64::max))
    }

    /// Chooses what each block is about: the device with the most load in the
    /// last minute. Another one has to be clearly busier, or two equal ones
    /// would take turns every second.
    fn follow_leaders(&mut self) {
        self.leaders = Resource::ALL.map(|resource| {
            let sums = self.sums(resource, |r, name| resource.load_of(r, Some(name)));
            let known = self.leader(resource);
            let known = sums.iter().find(|s| Some(s.1) == known).copied();
            let all = sums.iter().copied();
            let most = all.reduce(|a, b| if b.0 > a.0 { b } else { a })?;
            if most.0 == 0.0 && resource != Graphics {
                return self.main_device(resource);
            }
            let known = known.filter(|known| known.0 * 1.1 >= most.0);
            Some(known.unwrap_or(most).1.to_owned())
        });
    }

    fn leader(&self, resource: Resource) -> Option<&str> {
        self.leaders[resource as usize].as_deref()
    }

    /// The short name of the device that a block measures.
    fn device_name(&self, win: &Window, resource: Resource, sensors: &Sensors) -> Option<String> {
        let devices = self.devices.as_ref();
        match resource {
            Processor => devices?.processor.clone().map(sensors::brief),
            Memory => {
                let devices = devices?;
                let size = devices.installed.map(|n| sections::capacity(win, n));
                let kind = devices.module().and_then(|m| m.kind).map(str::to_owned);
                let parts: Vec<_> = size.into_iter().chain(kind).collect();
                Some(parts.join(" "))
            }
            Graphics => {
                let own = self.leader(Graphics)?;
                let mut cards = self.recent.latest()?.gpus.iter();
                let name = cards.find(|g| g.luid == own)?.name.clone();
                name.map(sensors::brief)
            }
            Disk => {
                let name = self.leader(Disk)?;
                let (number, letters) = name.split_once(' ').unwrap_or((name, ""));
                let model = sensors.disk(number);
                Some(model.unwrap_or_else(|| letters.into()))
            }
            Network => self.leader(Network).map(|name| sensors::brief(name.into())),
        }
    }

    /// What a block says quietly beside its name: values of this moment that its
    /// curve does not show.
    fn aside(&self, win: &Window, resource: Resource, sensors: &Sensors) -> Vec<(String, String)> {
        let Some(latest) = self.recent.latest() else {
            return Vec::new();
        };
        let leader = self.leader(resource);
        let own = |name: &String| Some(&**name) == leader;
        let rate = |name: &str, value: Option<f64>, read: fn(&Window, f64) -> String| {
            Some((name.into(), read(win, value?)))
        };
        match resource {
            Processor | Graphics => {
                let values = match leader.filter(|_| latest.gpus.len() > 1) {
                    Some(card) => sensors.card(win, card),
                    None => sensors.vitals(win, resource),
                };
                // The units say what they are.
                let values = values.into_iter();
                values.map(|(_, text)| (String::new(), text)).collect()
            }
            Memory => {
                let part = |m: &readings::Memory| {
                    let free = gigabytes(win, m.available as f64);
                    (win.tr("available", "доступно").into(), free)
                };
                latest.memory.iter().map(part).collect()
            }
            Disk => {
                let disk = latest.disks.iter().find(|d| own(&d.name));
                let [read, write] = disk.map_or([None; 2], |d| [d.read, d.write]);
                let [reads, writes] = if narrow(win, Disk) {
                    ["чит.", "зап."]
                } else {
                    ["читає", "пише"]
                };
                [
                    rate(win.tr("read", reads), read, bytes),
                    rate(win.tr("write", writes), write, bytes),
                ]
                .into_iter()
                .flatten()
                .collect()
            }
            Network => {
                let adapter = latest.networks.iter().find(|n| own(&n.name));
                let [down, up] = adapter.map_or([None; 2], |n| {
                    [n.received, n.sent].map(|speed| speed.map(|v| v * 8.0))
                });
                [rate("↓", down, bits), rate("↑", up, bits)]
                    .into_iter()
                    .flatten()
                    .collect()
            }
        }
    }

    fn overall(&self, win: &Window, resource: Resource, sensors: &Sensors) -> Plot {
        let latest = self.recent.latest();
        let load = |r: &Reading| resource.load_of(r, self.leader(resource));
        let now = latest.and_then(load);
        let missing = || "—".to_owned();
        let (top, value, edge) = match resource {
            Memory => {
                let total = latest
                    .and_then(|r| r.memory)
                    .map_or(1.0, |m| m.total as f64);
                let value = now.map_or_else(missing, |v| gigabytes(win, v));
                (total, value, gigabytes(win, total))
            }
            Network => {
                let top = self.peak(load);
                (
                    top,
                    now.map_or_else(missing, |v| bits(win, v)),
                    bits(win, top),
                )
            }
            _ => (100.0, percent(win, now), "100%".into()),
        };
        // The page of one resource says both above its chart.
        let ((en, uk), note) = match self.detail {
            Some(_) => (resource.measure(), None),
            None => (resource.title(), self.device_name(win, resource, sensors)),
        };
        Plot {
            name: win.tr(en, uk).into(),
            note: note.unwrap_or_default(),
            value,
            scale: scale(win.uk(), &edge),
            longest: match resource {
                Network => longest(win, BITS),
                _ => Vec::new(),
            },
            runs: self.runs(top, load),
            full: top,
            read: resource.unit(),
            gaps: Vec::new(),
        }
    }

    fn part(
        &self,
        win: &Window,
        (name, note): (String, String),
        value: impl Fn(&Reading) -> Option<f64>,
    ) -> Plot {
        Plot {
            name,
            note,
            value: percent(win, self.recent.latest().and_then(&value)),
            scale: scale(win.uk(), "100%"),
            longest: Vec::new(),
            runs: self.runs(100.0, value),
            full: 100.0,
            read: share,
            gaps: Vec::new(),
        }
    }

    /// A speed on a scale that follows it.
    fn speed(
        &self,
        win: &Window,
        (name, note): (String, String),
        unit: Unit,
        value: impl Fn(&Reading) -> Option<f64>,
    ) -> Plot {
        let (edge, read, _) = unit;
        let runs = self.recent.line(&value);
        let top = edge(runs.iter().flatten().map(|p| p.1).fold(0.0, f64::max));
        let now = self.recent.latest().and_then(&value);
        Plot {
            name,
            note,
            value: now.map_or("—".into(), |v| read(win, v)),
            scale: scale(win.uk(), &read(win, top)),
            longest: longest(win, unit),
            runs: self.runs(top, value),
            full: top,
            read,
            gaps: Vec::new(),
        }
    }

    /// The disks, or the adapters with traffic in the last minute: Windows keeps
    /// a record for every slot of a removed card.
    fn members(&self, resource: Resource) -> Vec<&str> {
        let moved = self.moved(resource).into_iter();
        let used = moved.filter(|m| resource != Network || m.0 > 0.0);
        used.map(|m| m.1).collect()
    }

    /// The only disk or adapter. The line under the title says what it is.
    fn single(&self, resource: Resource) -> Option<String> {
        match (&self.members(resource)[..], resource) {
            ([name], Disk | Network) => Some((*name).into()),
            ([], Network) => self.main_device(Network),
            _ => None,
        }
    }

    /// Whether a line under the title says what the chosen resource is. Several
    /// cards, disks or adapters do it themselves.
    fn titled(&self) -> bool {
        self.detail.is_some_and(|r| match r {
            Disk | Network => self.single(r).is_some(),
            Graphics => self.recent.latest().is_none_or(|now| now.gpus.len() < 2),
            Processor | Memory => true,
        })
    }

    /// The only disk or adapter from both of its sides.
    fn sides(&self, win: &Window, resource: Resource, name: &str) -> Vec<Plot> {
        let plain = |en, uk| (win.tr(en, uk).to_owned(), String::new());
        if resource == Disk {
            let (en, uk) = Disk.measure();
            let active = |r: &Reading| r.disks.iter().find(|d| d.name == name)?.active;
            let speed = plain("Transfer rate", "Швидкість передавання");
            return vec![
                self.part(win, plain(en, uk), active),
                self.speed(win, speed, BYTES, |r| flow(r, Disk, name)),
            ];
        }
        let own = |r: &Reading| r.networks.iter().find(|n| n.name == name).cloned();
        let (receive, send) = (plain("Receive", "Отримання"), plain("Send", "Надсилання"));
        vec![
            self.speed(win, receive, BITS, |r| Some(own(r)?.received? * 8.0)),
            self.speed(win, send, BITS, |r| Some(own(r)?.sent? * 8.0)),
        ]
    }

    /// Whether an engine has a chart. A card has many that nobody ever uses.
    fn working(&self, gpu: &readings::Gpu, n: usize) -> bool {
        let own = |(engine, _): &(String, f64)| (gpu.luid.clone(), engine.clone());
        n == 0 || self.engines.contains(&own(&gpu.engines[n]))
    }

    /// An engine that has worked once keeps its chart, so the charts do not come
    /// and go.
    fn note_engines(&mut self) {
        let gpus = self.recent.latest().into_iter().flat_map(|r| &r.gpus);
        let engines = gpus.flat_map(|gpu| gpu.engines.iter().map(move |e| (&gpu.luid, e)));
        // Less is shown as 0%.
        let busy = engines.filter(|(_, (_, load))| *load >= 0.5);
        let busy: Vec<_> = busy
            .map(|(luid, (name, _))| (luid.clone(), name.clone()))
            .collect();
        self.engines.extend(busy);
    }

    /// The processors, engines, disks or connections one by one.
    fn parts(&self, win: &Window, resource: Resource, sensors: &Sensors) -> Vec<Plot> {
        let Some(latest) = self.recent.latest() else {
            return Vec::new();
        };
        if let Some(name) = self.single(resource) {
            return self.sides(win, resource, &name);
        }
        match resource {
            Memory => Vec::new(),
            Processor if self.view == View::Overall => Vec::new(),
            Processor => {
                let count = latest.cores.len();
                let cores = processor::cores(count).filter(|_| self.view == View::Cores);
                let word = match cores {
                    Some(_) => win.tr("Core", "Ядро"),
                    None => win.tr("CPU", "Потік"),
                };
                let cores = cores.unwrap_or_else(|| (0..count).map(|n| vec![n]).collect());
                let plot = |(n, threads): (usize, &Vec<usize>)| {
                    self.part(win, (format!("{word} {n}"), String::new()), |r| {
                        processor::load(threads, &r.cores)
                    })
                };
                cores.iter().enumerate().map(plot).collect()
            }
            Graphics => {
                let several = latest.gpus.len() > 1;
                let engines = latest.gpus.iter().flat_map(|gpu| {
                    let device = gpu.name.clone().filter(|_| several).unwrap_or_default();
                    let working = gpu.engines.iter().enumerate();
                    let working = working.filter(|(n, _)| self.working(gpu, *n));
                    working.map(move |(_, (engine, _))| (&gpu.luid, engine, device.clone()))
                });
                engines
                    .map(|(luid, engine, device)| {
                        self.part(win, (engine_name(engine), device), |r| {
                            let gpu = r.gpus.iter().find(|g| g.luid == *luid)?;
                            Some(gpu.engines.iter().find(|e| e.0 == *engine)?.1)
                        })
                    })
                    .collect()
            }
            Disk => latest
                .disks
                .iter()
                .map(|disk| {
                    let rate = |v: Option<f64>| v.map_or("—".into(), |v| bytes(win, v));
                    let (number, letters) = disk.name.split_once(' ').unwrap_or((&disk.name, ""));
                    let note = format!(
                        "{letters}   {} {}   {} {}",
                        win.tr("read", "читає"),
                        rate(disk.read),
                        win.tr("write", "пише"),
                        rate(disk.write)
                    );
                    let same = |d: &&Drive| d.name == disk.name;
                    let model = sensors.disk(number);
                    let model =
                        model.unwrap_or_else(|| format!("{} {number}", win.tr("Disk", "Диск")));
                    self.part(win, (model, note.trim().into()), |r| {
                        r.disks.iter().find(same)?.active
                    })
                })
                .collect(),
            Network => {
                let members = self.members(Network);
                let used = latest.networks.iter();
                used.filter(|n| members.contains(&&*n.name))
                    .map(|n| {
                        let rate = |v: Option<f64>| v.map_or("—".into(), |v| bits(win, v * 8.0));
                        let note = format!("↓ {}   ↑ {}", rate(n.received), rate(n.sent));
                        self.speed(win, (n.name.clone(), note), BITS, |r| {
                            flow(r, Network, &n.name)
                        })
                    })
                    .collect()
            }
        }
    }

    #[cfg(test)]
    pub(super) fn take(&mut self, reading: Reading) {
        self.recent.push(Instant::now(), reading);
        self.note_engines();
        self.follow_leaders();
    }

    /// Whether an adapter has a link. Without one Windows measures its speed
    /// as zero.
    pub(super) fn linked(&self, name: &str) -> bool {
        let latest = self.recent.latest();
        let own = latest.and_then(|r| r.networks.iter().find(|n| n.name == name));
        own.is_some_and(|n| n.bits_per_second.is_none_or(|speed| speed > 0.0))
    }

    /// The disks or the adapters with what they moved in the last minute.
    fn moved(&self, resource: Resource) -> Vec<(f64, &str)> {
        self.sums(resource, |r, name| flow(r, resource, name))
    }

    /// The cards, disks or adapters with the sum of a value in the last minute.
    fn sums(
        &self,
        resource: Resource,
        value: impl Fn(&Reading, &str) -> Option<f64>,
    ) -> Vec<(f64, &str)> {
        let Some(latest) = self.recent.latest() else {
            return Vec::new();
        };
        let names: Vec<&str> = match resource {
            Graphics => latest.gpus.iter().map(|g| &*g.luid).collect(),
            Disk => latest.disks.iter().map(|d| &*d.name).collect(),
            Network => latest.networks.iter().map(|n| &*n.name).collect(),
            Processor | Memory => Vec::new(),
        };
        let sum = |name: &str| -> f64 {
            let runs = self.recent.line(|r| value(r, name));
            runs.iter().flatten().map(|p| p.1).sum()
        };
        names.into_iter().map(|name| (sum(name), name)).collect()
    }

    /// Every disk has read or written in the last minute.
    pub(super) fn disks_work(&self) -> bool {
        let all = self.moved(Disk);
        !all.is_empty() && all.iter().all(|disk| disk.0 > 0.0)
    }

    /// The chosen disk or adapter while Windows measures it, otherwise the one
    /// with the most traffic. The first of several quiet ones stays.
    pub(super) fn main_device(&self, resource: Resource) -> Option<String> {
        let moved = self.moved(resource);
        let chosen = self.chosen[usize::from(resource == Network)].as_deref();
        let chosen = moved.iter().find(|m| Some(m.1) == chosen).copied();
        let most = || {
            let all = moved.iter().copied();
            let rank = |m: (f64, &str)| (m.0, resource == Network && self.linked(m.1));
            all.reduce(|a, b| if rank(b) > rank(a) { b } else { a })
        };
        Some(chosen.or_else(most)?.1.to_owned())
    }

    /// What can be chosen. Windows keeps a record for every slot of a removed
    /// card, so an adapter without a link and any traffic is left out.
    pub(super) fn choices(&self, resource: Resource) -> Vec<String> {
        let main = self.main_device(resource);
        let moved = self.moved(resource).into_iter();
        let used = moved.filter(|&(sum, name)| {
            resource != Network || sum > 0.0 || self.linked(name) || Some(name) == main.as_deref()
        });
        used.map(|(_, name)| name.to_owned()).collect()
    }

    pub(super) fn choose(&mut self, resource: Resource, name: String) {
        self.chosen[usize::from(resource == Network)] = Some(name);
    }

    /// The same for a device that another page knows.
    pub(super) fn choose_like(&mut self, resource: Resource, is: impl Fn(&str) -> bool) {
        let moved = self.moved(resource);
        let name = moved.iter().find(|m| is(m.1)).map(|m| m.1.to_owned());
        if let Some(name) = name {
            self.choose(resource, name);
        }
    }

    /// What the main adapter receives and sends now.
    pub(super) fn speeds(&self, win: &Window) -> Option<String> {
        let (latest, name) = self.recent.latest().zip(self.main_device(Network))?;
        let [down, up] = [0, 1].map(|n| direction(latest, Network, &name, n));
        let (down, up) = (bits(win, down?), bits(win, up?));
        Some(format!("↓ {down}   ↑ {up}"))
    }

    /// The main device with a curve for each direction, and what else Windows
    /// measures about it. What it does not measure is left out.
    pub(super) fn device(
        &self,
        win: &Window,
        resource: Resource,
    ) -> (Chart, Vec<(&'static str, String)>) {
        const IN: u32 = 0x83ccff;
        let main = self.main_device(resource);
        let latest = self.recent.latest().zip(main.as_deref());
        let of = |n: usize| {
            let name = main.as_deref();
            move |r: &Reading| direction(r, resource, name?, n)
        };
        let lines = [0, 1].map(|n| self.recent.line(of(n)));
        let peak = lines.iter().flatten().flatten().map(|p| p.1);
        let peak = peak.fold(0.0, f64::max);
        let mut facts = Vec::new();
        let unit = if resource == Network { BITS } else { BYTES };
        let (edge, read, _) = unit;
        let top = edge(peak);
        let names;
        if resource == Network {
            names = [win.tr("Receive", "Отримання"), win.tr("Send", "Надсилання")];
            let own = latest.and_then(|(r, name)| r.networks.iter().find(|n| n.name == name));
            let speed = own.and_then(|n| n.bits_per_second).filter(|&v| v > 0.0);
            let name = win.tr("Link speed", "Швидкість каналу");
            facts.extend(speed.map(|v| (name, bits(win, v))));
        } else {
            names = [win.tr("Read", "Читання"), win.tr("Write", "Запис")];
            let own = latest.and_then(|(r, name)| r.disks.iter().find(|d| d.name == name));
            let active = own.and_then(|d| d.active);
            let name = win.tr("Load", "Навантаження");
            facts.extend(active.map(|v| (name, percent(win, Some(v)))));
            let time = own.and_then(|d| delay(win, d));
            let name = win.tr("Response time", "Час відповіді");
            facts.extend(time.map(|text| (name, text)));
        }
        let plot = |n: usize| {
            let now = latest.and_then(|(r, name)| direction(r, resource, name, n));
            Plot {
                name: names[n].into(),
                note: String::new(),
                value: now.map_or("—".into(), |v| read(win, v)),
                scale: scale(win.uk(), &read(win, top)),
                longest: longest(win, unit),
                runs: self.runs(top, of(n)),
                full: top,
                read,
                gaps: Vec::new(),
            }
        };
        let (ends, marks) = minute(win);
        let chart = Chart {
            now: None,
            color: IN,
            plots: vec![plot(0), plot(1)],
            facts: Vec::new(),
            strip: None,
            hint: Default::default(),
            late: self.board.glide.late(),
            still: Default::default(),
            ends,
            marks,
            look: Look::Band(resource.color()),
        };
        (chart, facts)
    }

    /// What the chosen resource is, for the line under the title.
    fn about(&self, win: &Window, long: bool, sensors: &Sensors) -> Option<String> {
        let (latest, devices) = (self.recent.latest()?, self.devices.as_ref()?);
        let parts: Vec<String> = match self.detail? {
            Processor => {
                let threads = latest.cores.len();
                let text = match processor::cores(threads) {
                    Some(cores) if win.uk() => {
                        format!("{} ядер   /   {threads} логічних процесорів", cores.len())
                    }
                    Some(cores) => {
                        format!("{} cores   /   {threads} logical processors", cores.len())
                    }
                    None if win.uk() => format!("{threads} логічних процесорів"),
                    None => format!("{threads} logical processors"),
                };
                let name = devices.processor.clone().map(sections::tidy);
                name.into_iter().chain([text]).collect()
            }
            Memory => {
                let module = devices.module();
                let size = devices.installed.map(|n| sections::capacity(win, n));
                let kind = module.and_then(|m| m.kind).map(str::to_owned);
                let speed = latest.memory.map(|m| devices.memory(win, m.total));
                let speed = speed.and_then(|[speed, ..]| speed);
                size.into_iter().chain(kind).chain(speed).collect()
            }
            Graphics => match &latest.gpus[..] {
                [gpu] => {
                    let all = gpu.engines.len();
                    let shown = (0..all).filter(|&n| self.working(gpu, n)).count();
                    // They are known for the last minutes only.
                    let engines = (shown < all && !long).then(|| {
                        if win.uk() {
                            let verb = ["працював", "працювали", "працювало"];
                            let verb = win.noun(shown as u64, ["", ""], verb);
                            format!("{verb} {shown} з {all} блоків")
                        } else {
                            format!("{shown} of {all} engines used")
                        }
                    });
                    let name = gpu.name.clone().map(sections::tidy);
                    name.into_iter().chain(engines).collect()
                }
                _ => Vec::new(),
            },
            Disk => {
                let name = self.single(Disk)?;
                let (number, letters) = name.split_once(' ').unwrap_or((&name, ""));
                let model = sensors.disk(number);
                let number = || format!("{} {number}", win.tr("Disk", "Диск"));
                let letters = Some(letters.to_owned()).filter(|l| !l.is_empty());
                [model.unwrap_or_else(number)]
                    .into_iter()
                    .chain(letters)
                    .collect()
            }
            Network => {
                let name = self.single(Network)?;
                let own = latest.networks.iter().find(|n| n.name == name);
                let speed = own.and_then(|n| n.bits_per_second).filter(|s| *s > 0.0);
                let speed = speed.map(|speed| {
                    let link = win.tr("Link speed", "Швидкість каналу");
                    format!("{link} {}", bits(win, speed))
                });
                [name].into_iter().chain(speed).collect()
            }
        };
        (!parts.is_empty()).then(|| parts.join("   ·   "))
    }

    fn facts(&self, win: &Window, resource: Resource, sensors: &Sensors) -> Vec<(String, String)> {
        let Some(latest) = self.recent.latest() else {
            return Vec::new();
        };
        let size = |v: u64| gigabytes(win, v as f64);
        let mut facts: Vec<(String, String)> = Vec::new();
        let mut fact = |name: &str, value| facts.push((name.into(), value));
        match resource {
            Processor => {
                // One chart of the whole processor has the number itself.
                if self.view != View::Overall {
                    let used = win.tr("Load", "Навантаження");
                    fact(used, percent(win, latest.cpu));
                }
                for (name, value) in sensors.vitals(win, resource) {
                    fact(name, value);
                }
            }
            Graphics => {
                // Which card they belong to is clear only with one.
                let one = latest.gpus.len() == 1;
                for (name, value) in sensors.vitals(win, resource).into_iter().filter(|_| one) {
                    fact(name, value);
                }
                for gpu in &latest.gpus {
                    let Some(own) = gpu.dedicated else { continue };
                    let devices = self.devices.as_ref();
                    let all = devices.and_then(|d| d.video(&gpu.luid));
                    let text = match all {
                        Some(all) => part_of(win, own, all as f64),
                        None => gigabytes(win, own),
                    };
                    match gpu.name.clone().filter(|_| !one) {
                        Some(name) => fact(&sensors::brief(name), text),
                        None => fact(win.tr("VRAM", "Відеопам’ять"), text),
                    }
                }
            }
            Memory => {
                let Some(m) = latest.memory else {
                    return Vec::new();
                };
                let devices = self.devices.as_ref();
                // The line under the title names the speed.
                let [_, slots, form, kept] =
                    devices.map_or_else(Default::default, |d| d.memory(win, m.total));
                fact(win.tr("Available", "Доступно"), size(m.available));
                fact(
                    win.tr("Committed", "Виділено"),
                    part_of(win, m.committed as f64, m.commit_limit as f64),
                );
                fact(win.tr("Cached", "Кеш"), size(m.cached));
                if let Some(kept) = kept {
                    // A longer name would be cut in a small window.
                    fact(win.tr("Hardware reserved", "Віддано обладнанню"), kept);
                }
                if let Some(slots) = slots {
                    fact(win.tr("Slots in use", "Зайнято гнізд"), slots);
                }
                if let Some(form) = form {
                    fact(win.tr("Form factor", "Формфактор"), form);
                }
                let pool = |v: u64| super::performance::size(win, v as f64);
                fact(
                    win.tr("Paged pool", "Вивантажуваний пул"),
                    pool(m.paged_pool),
                );
                fact(
                    win.tr("Non-paged pool", "Невивантажуваний пул"),
                    pool(m.nonpaged_pool),
                );
            }
            Disk => {
                let own = self.single(Disk);
                let own = own.and_then(|name| latest.disks.iter().find(|d| d.name == name));
                if let Some(disk) = own {
                    if let Some(read) = disk.read {
                        fact(win.tr("Read speed", "Швидкість читання"), bytes(win, read));
                    }
                    if let Some(write) = disk.write {
                        fact(win.tr("Write speed", "Швидкість запису"), bytes(win, write));
                    }
                    if let Some(time) = delay(win, disk) {
                        fact(win.tr("Response time", "Час відповіді"), time);
                    }
                    for (name, value) in sensors.vitals(win, resource) {
                        fact(name, value);
                    }
                }
            }
            Network => {}
        }
        facts
    }

    /// All of the physical memory, without counting any of it twice.
    fn strip(&self, win: &Window) -> Option<Strip> {
        let memory = self.recent.latest()?.memory?;
        let free = memory.free?;
        let part = |color, name, bytes: u64| Part {
            color,
            name,
            value: gigabytes(win, bytes as f64),
            size: bytes as f64,
        };
        let used = memory.total.saturating_sub(memory.available);
        Some(Strip {
            title: win.tr("Memory composition", "Склад пам’яті"),
            parts: vec![
                part(Memory.color(), win.tr("In use", "Використано"), used),
                part(
                    0x7263a0,
                    win.tr("Standby", "У резерві"),
                    memory.available - free,
                ),
                part(0x373737, win.tr("Free", "Вільно"), free),
            ],
        })
    }

    fn chart(&self, win: &Window, resource: Resource, sensors: &Sensors) -> Chart {
        let alone = self.detail.is_some();
        let mut plots = if alone {
            self.parts(win, resource, sensors)
        } else {
            Vec::new()
        };
        if plots.is_empty() {
            plots.push(self.overall(win, resource, sensors));
        }
        let (ends, marks) = minute(win);
        Chart {
            now: None,
            color: resource.color(),
            plots,
            facts: if alone {
                self.facts(win, resource, sensors)
            } else {
                self.aside(win, resource, sensors)
            },
            strip: self.strip(win).filter(|_| alone && resource == Memory),
            hint: Default::default(),
            late: self.board.glide.late(),
            still: Default::default(),
            ends,
            marks,
            look: self.look(resource),
        }
    }

    /// The right end of the last minute in Unix seconds.
    pub(super) fn end(&self) -> f64 {
        let age = self.recent.end().map(|at| at.elapsed().as_secs_f64());
        timeline::now() - age.unwrap_or(0.0)
    }

    /// All resources side by side, or the chosen one on the whole page.
    fn canvases(&self) -> Vec<(u16, Resource)> {
        match self.detail {
            Some(resource) => vec![(FIRST, resource)],
            None => blocks().zip(Resource::ALL).collect(),
        }
    }

    fn render(&self, win: &Window, past: &Timeline, sensors: &Sensors) {
        let show = |id, chart: Rc<Chart>, point: Option<String>| {
            let mut name = Vec::new();
            for plot in &chart.plots {
                let now = chart.now.map(|now| format!("{now} ")).unwrap_or_default();
                name.push(format!("{} {now}{}", plot.name, plot.value));
                name.extend((!plot.note.is_empty()).then(|| plot.note.clone()));
            }
            let parts = chart.strip.iter().flat_map(|s| &s.parts);
            name.extend(parts.map(|p| format!("{} {}", p.name, p.value)));
            name.extend(chart.facts.iter().map(fact_text));
            name.extend(point);
            let button = Button {
                chart: Some(chart),
                ..Default::default()
            };
            win.draw_button(id, &name.join(", "), button);
        };
        // Nothing moves under a pinned point.
        if !self.board.pinned() {
            let chart = |(id, resource)| match past.period {
                Some(period) => (id, self.long(win, resource, (period, past), sensors)),
                None => (id, self.chart(win, resource, sensors)),
            };
            let charts = self.canvases().into_iter().map(chart).collect();
            let end = past.period.map_or_else(|| self.end(), |_| timeline::now());
            self.board.show(charts, end, past.period);
        }
        let point = self.board.mark(win);
        for (id, chart) in self.board.charts() {
            let point = point.as_ref().filter(|p| p.0 == id).map(|p| p.1.clone());
            show(id, chart, point);
        }
    }
}

impl Manager {
    pub(super) fn read_performance(&mut self, win: &Window) {
        self.measure_performance(win, true);
    }

    pub(super) fn measure_performance(&mut self, win: &Window, live: bool) {
        let page = &mut self.performance;
        // A page that opens or F5 may come right after the timer.
        if !page.idle_for(SHORT) {
            return;
        }
        let known = page.monitor.take().zip(page.at);
        let known = known.filter(|(_, at)| at.elapsed() < SLEEP);
        let (engines, devices) = (self.engines.clone(), page.devices.clone());
        page.reading = self
            .jobs
            .submit(move || Reply::Performance(read(known, engines, devices, live)));
        if !page.reading && live {
            page.error = Some(
                win.tr(
                    "Could not start refresh.",
                    "Не вдалося запустити оновлення.",
                )
                .into(),
            );
            if self.sections.shown == Some(Section::Performance) {
                self.render_performance(win);
            }
        }
    }

    pub(super) fn performance_read(&mut self, win: &Window, mut sample: Box<Sample>) {
        let page = &mut self.performance;
        page.reading = false;
        let step = page.at.map(|at| sample.at.saturating_duration_since(at));
        if !self.history.paused() {
            for one in &sample.taken {
                let values = Resource::ALL.map(|r| r.load(&one.reading));
                self.timeline.record(one.end, one.seconds, values);
            }
        }
        // Longer readings would look like an exact moment.
        if sample.live
            && let Some(last) = sample.taken.pop()
        {
            page.recent.push(sample.at, last.reading);
        }
        if scene::on() {
            page.recent = scene::minute(sample.at);
            sample.devices.pretend();
        }
        page.note_engines();
        page.follow_leaders();
        page.monitor = Some(sample.monitor);
        page.devices = Some(sample.devices);
        page.at = Some(sample.at);
        page.error = None;
        self.save_timeline();
        self.start_glide(win, step);
        if !sight::unseen(win) {
            self.show_reading(win);
        }
    }

    /// Draws the charts of the open page.
    pub(super) fn show_reading(&mut self, win: &Window) {
        match self.sections.shown {
            Some(Section::Performance) => {
                self.look_away();
                self.render_performance(win);
            }
            Some(section) => {
                // A second device can come and go.
                if band::resource(section).is_some()
                    && win.tab_stop(sections::ACTION) != self.device_label(win, section).is_some()
                {
                    self.layout(win);
                }
                self.render_band(win, section);
            }
            None => {}
        }
    }

    pub(super) fn render_performance(&self, win: &Window) {
        let page = &self.performance;
        page.render(win, &self.timeline, &self.sensors);
        let about = page.about(win, self.timeline.period.is_some(), &self.sensors);
        foot::about(win, &about.unwrap_or_default());
        if page.detail.is_some() && win.placed(SUMMARY).is_some() != page.titled() {
            // The number of cards, disks or adapters has changed.
            self.layout(win);
        }
        if let Some(error) = page.error.as_ref().or(self.side.error.as_ref()) {
            foot::say(win, error);
        } else if page.board.pinned() {
            let note = win.tr(
                "The point is pinned and the charts wait. A click or Esc releases it.",
                "Точку закріплено, графіки не оновлюються. Клік або Esc відпускає її.",
            );
            foot::say(win, note);
        } else if self.timeline.period.is_some() {
            let (pace, note) = (self.timeline.pace(win), self.timeline_note(win));
            foot::show(win, false, &[&pace, &note], None);
        } else {
            let (live, pulse) = self.pulse(win);
            let pace = self.pace(win);
            let parts: Vec<_> = [&*pulse].into_iter().chain(pace.as_deref()).collect();
            foot::show(win, live, &parts, None);
        }
        self.section_actions(win, Section::Performance);
    }

    pub(super) fn layout_performance(&self, win: &Window) {
        let a = win.area(640);
        let [left, _, width, _] = area(&a);
        win.enable(SECOND, true);
        match self.performance.detail {
            None => {
                win.hide(SUMMARY);
                for (id, [x, y, w, h]) in blocks().zip(places(area(&a))) {
                    win.place(id, x, y, w, h);
                }
            }
            Some(_) => {
                let top = if self.performance.titled() {
                    win.rule([left, 155, width, 1]);
                    163
                } else {
                    win.hide(SUMMARY);
                    TOP - 6
                };
                for id in SECOND..=BLOCKS_END {
                    win.hide(id);
                }
                win.place(FIRST, left - 6, top, width + 12, a.h - 54 - top);
            }
        }
        self.layout_side(win, &a);
    }

    pub(super) fn show_resource(&mut self, win: &Window, resource: Option<Resource>) {
        self.performance.detail = resource;
        self.performance.board.release();
        // It names more programs, or fewer, and begins in their exact order.
        self.side.sort();
        self.follow_programs(&self.model.programs());
        self.layout(win);
        self.render_performance(win);
    }

    pub(super) fn performance_action(&mut self, win: &Window, id: u16) {
        if (ACTION..LIST).contains(&id) {
            return self.timeline_action(win, usize::from(id - ACTION), id);
        }
        if PERIODS.contains(&id) {
            let n = usize::from(id - PERIODS.start());
            return self.show_period(win, timeline::periods().nth(n).flatten());
        }
        if self.side_action(win, id) {
            return;
        }
        if self.performance.detail.is_none()
            && let Some((_, resource)) = blocks().zip(Resource::ALL).find(|b| b.0 == id)
        {
            self.show_resource(win, Some(resource));
        }
    }

    pub(super) fn performance_back(&mut self, win: &Window) {
        let left = |b: &(u16, Resource)| Some(b.1) == self.performance.detail;
        if let Some((block, _)) = blocks().zip(Resource::ALL).find(left) {
            self.show_resource(win, None);
            if win.focused() == FIRST {
                win.focus(block);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_and_units_stay_readable() {
        assert_eq!(scale(false, "16 Mbps"), ["16 Mbps", "12", "8", "4", "0"]);
        assert_eq!(scale(true, "1,6 М")[1..], ["1,2", "0,8", "0,4", "0"]);
        assert_eq!(scale(false, "100%")[1..], ["75%", "50%", "25%", "0%"]);
        assert_eq!(scale(true, "100%")[..2], ["100\u{a0}%", "75\u{a0}%"]);
        assert_eq!(ceiling(0.0), 100_000.0);
        assert_eq!(ceiling(100_001.0), 160_000.0);
        assert_eq!(ceiling(940_000_000.0), 1e9);
        assert_eq!(byte_ceiling(0.0), 1024.0);
        assert_eq!(byte_ceiling(3.0 * 1048576.0), 4.0 * 1048576.0);
        assert_eq!(byte_ceiling(700.0 * 1024.0), 1048576.0);
        let units = ["B", "K", "M", "G"];
        assert_eq!(scaled(false, 0.0, units, 1000.0), "0 B");
        assert_eq!(scaled(true, 9_400_000.0, units, 1000.0), "9,4\u{a0}M");
        assert_eq!(scaled(false, 5e13, units, 1000.0), "50000 G");
    }

    #[test]
    fn blocks_fill_their_place_without_touching() {
        for area in [
            [238, 118, 1268, 812],
            [32, 118, 636, 520],
            [32, 118, 576, 242],
        ] {
            let [x, y, w, h] = area;
            let places = places(area);
            assert_eq!(places[0][..3], [x, y, w]);
            for (n, a) in places.iter().enumerate() {
                assert!(a[0] >= x && a[0] + a[2] <= x + w);
                assert!(a[1] >= y && a[1] + a[3] <= y + h);
                for b in &places[n + 1..] {
                    let beside = a[0] + a[2] + size::GAP <= b[0];
                    let above = a[1] + a[3] + size::GAP <= b[1];
                    assert!(beside || above, "{a:?} {b:?}");
                }
            }
            let [last_x, last_y, last_w, last_h] = places[4];
            assert_eq!([last_x + last_w, last_y + last_h], [x + w, y + h]);
        }
    }

    #[test]
    fn a_missing_counter_is_never_zero_and_the_busiest_device_wins() {
        let disk = |active| Drive {
            active,
            ..Default::default()
        };
        let reading = Reading {
            disks: vec![disk(None), disk(Some(7.0)), disk(Some(3.0))],
            ..Default::default()
        };
        assert_eq!(Disk.load(&reading), Some(7.0));
        assert_eq!(Graphics.load(&reading), None);
        assert_eq!(Memory.load(&reading), None);
    }

    #[test]
    fn a_disk_that_nobody_asks_has_no_response_time() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let shown = |moved, seconds| {
            let disk = Drive {
                read: Some(moved),
                write: Some(0.0),
                seconds_per_transfer: seconds,
                ..Default::default()
            };
            delay(&win, &disk)
        };
        assert_eq!(shown(0.0, Some(0.0)).as_deref(), Some("—"));
        assert_eq!(shown(1e6, Some(0.00002)).as_deref(), Some("<\u{a0}0.1 ms"));
        assert!(shown(1e6, Some(0.0021)).unwrap().starts_with("2.1"));
        assert_eq!(shown(1e6, None), None);
        Ok(())
    }

    #[test]
    fn only_what_works_has_a_chart_and_a_single_device_has_two() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let adapter = |name: &str, bytes| Adapter {
            name: name.into(),
            received: Some(bytes),
            sent: Some(0.0),
            ..Default::default()
        };
        let names = |page: &Performance, resource| -> Vec<_> {
            let parts = page.parts(&win, resource, &Sensors::default());
            parts.into_iter().map(|p| p.name).collect()
        };
        let mut page = Performance::default();
        // Traffic of the last minute counts, a slot that never had any does not.
        for bytes in [5.0, 0.0] {
            page.take(Reading {
                networks: vec![adapter("a", bytes), adapter("b", 0.0), adapter("c", 9.0)],
                ..Default::default()
            });
        }
        assert_eq!(names(&page, Network), ["a", "c"]);
        page.detail = Some(Network);
        assert!(!page.titled());
        let disk = |name: &str| Drive {
            name: name.into(),
            read: Some(1024.0),
            write: Some(2048.0),
            ..Default::default()
        };
        let engine = |name: &str, load| (name.to_owned(), load);
        let mut page = Performance::default();
        for load in [40.0, 0.0] {
            page.take(Reading {
                networks: vec![adapter("a", 0.0), adapter("b", 0.0)],
                disks: vec![disk("0 C:")],
                gpus: vec![readings::Gpu {
                    engines: vec![
                        engine("3D", 0.0),
                        engine("Copy", load),
                        engine("Timer", 0.2),
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            });
        }
        // A quiet adapter is still the one of this computer.
        assert_eq!(names(&page, Network), ["Receive", "Send"]);
        assert_eq!(names(&page, Disk), ["Load", "Transfer rate"]);
        let speed = page.parts(&win, Disk, &Sensors::default()).remove(1);
        assert_eq!((speed.value, speed.full), ("3 KB/s".into(), 4096.0));
        let facts = page.facts(&win, Disk, &Sensors::default());
        assert_eq!(facts.len(), 2);
        // An engine keeps its chart after its work.
        assert_eq!(names(&page, Graphics), ["3D", "Copy"]);
        page.detail = Some(Disk);
        assert!(page.titled());
        Ok(())
    }

    #[test]
    fn a_block_stays_with_the_device_that_worked_most_in_the_last_minute() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1584, 960)?;
        let sensors = Sensors::default();
        let mut page = Performance::default();
        let mut take = |[one, two]: [f64; 2]| {
            let card = |n: u32, load| readings::Gpu {
                luid: format!("0x0_0x{n}"),
                name: Some(format!("Card {n}")),
                load: Some(load),
                ..Default::default()
            };
            let disk = |name: &str, active| Drive {
                name: name.into(),
                active: Some(active),
                read: Some(active * 1024.0),
                write: Some(0.0),
                ..Default::default()
            };
            let adapter = |name: &str, bytes| Adapter {
                name: name.into(),
                received: Some(bytes * 125.0),
                sent: Some(0.0),
                ..Default::default()
            };
            page.take(Reading {
                gpus: vec![card(1, one), card(2, two)],
                disks: vec![disk("0 C:", one), disk("1 D:", two)],
                networks: vec![adapter("Wi-Fi", one), adapter("VPN", two)],
                ..Default::default()
            });
            [Graphics, Disk, Network].map(|resource| {
                let plot = page.overall(&win, resource, &sensors);
                let end = plot.runs.last().and_then(|run| run.last());
                // The curve belongs to the same device as the number.
                let end = f64::from(end.unwrap().1) * plot.full;
                assert_eq!((plot.read)(&win, end), plot.value);
                format!("{} {}", plot.note, plot.value)
            })
        };
        assert_eq!(take([0.0, 0.0])[0], "Card 1 0%");
        let first = ["Card 1 40%", "C: 40%", "Wi-Fi 40 kbps"];
        assert_eq!(take([40.0, 10.0]), first);
        // The other one is busier at this second only.
        let calm = ["Card 1 30%", "C: 30%", "Wi-Fi 30 kbps"];
        assert_eq!(take([30.0, 50.0]), calm);
        // Now it has done a little more in all, then clearly more.
        assert_eq!(take([30.0, 44.0]), calm);
        let other = ["Card 2 60%", "D: 60%", "VPN 60 kbps"];
        assert_eq!(take([0.0, 60.0]), other);
        assert_eq!(take([0.0, 60.0]), other);
        // What it reads is about the same disk.
        let facts = page.aside(&win, Disk, &sensors);
        assert_eq!(facts[0], ("read".into(), "60 KB/s".into()));
        Ok(())
    }

    #[test]
    fn a_line_of_the_hardware_opens_the_page_at_its_own_device() -> Result<()> {
        use sections::{Data, Section};
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        let disk = |name: &str, active| Drive {
            name: name.into(),
            active: Some(active),
            read: Some(active * 1024.0),
            write: Some(0.0),
            ..Default::default()
        };
        // The first one works, so the page alone would be about it.
        m.performance.take(Reading {
            disks: vec![disk("0 C:", 50.0), disk("1 D: E:", 1.0)],
            ..Default::default()
        });
        let main = |m: &Manager| m.performance.main_device(Disk);
        assert_eq!(main(&m).as_deref(), Some("0 C:"));
        m.open_section(&win, Section::Hardware);
        let Some(Data::Hardware(mut all)) = scene::section(Section::Hardware) else {
            panic!("no hardware")
        };
        let mut second = all.drives[0].clone();
        second.disk.number = 1;
        all.drives = vec![all.drives[0].clone(), second];
        // After the processor, the card and the memory.
        let row = all.cards.len() + 3;
        m.section_read(&win, Section::Hardware, Ok(Data::Hardware(all)));
        let list = Section::Hardware.list();
        let blank = Rc::new(vec![vec![String::new(); 3]; row + 1]);
        win.rows(list, blank, Some(row), false);
        m.event(&win, Event::Selection(list))?;
        m.open_device(&win);
        assert_eq!(m.sections.shown, Some(Section::Storage));
        assert_eq!(main(&m).as_deref(), Some("1 D: E:"));
        Ok(())
    }

    #[test]
    fn the_scale_of_a_speed_keeps_room_for_its_longest_edge() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        assert_eq!(longest(&win, BITS), ["400 kbps", "400 Mbps", "400 Gbps"]);
        for (unit, peak) in [(BITS, 390e6), (BYTES, 390.0 * 1_048_576.0)] {
            let (edge, read, _) = unit;
            assert!(longest(&win, unit).contains(&read(&win, edge(peak))));
        }
        Ok(())
    }

    #[test]
    fn the_memory_page_names_every_part_once_and_the_modules() -> Result<()> {
        const GB: u64 = 1 << 30;
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Section::Performance);
        let module = hardware::Module {
            maker: None,
            kind: Some("DDR5"),
            form: Some("DIMM"),
            size: 16 * GB,
            speed: Some(6000),
        };
        m.performance.devices = Some(Devices {
            graphics: Vec::new(),
            processor: None,
            installed: Some(32 * GB),
            slots: vec![Some(module), None],
        });
        let memory = new_win::native::performance::Memory {
            total: 31 * GB,
            available: 17 * GB,
            free: Some(17 * GB),
            ..Default::default()
        };
        let reading = Reading {
            memory: Some(memory),
            ..Default::default()
        };
        m.performance.recent.push(Instant::now(), reading);
        m.show_resource(&win, Some(Memory));
        let shown = win.value(FIRST);
        // An empty part is named as well.
        for part in [
            "In use 14.0 GB, Standby 0.0 GB, Free 17.0 GB",
            "Available 17.0 GB",
            "Hardware reserved 1 GB, Slots in use 1 of 2, Form factor DIMM",
        ] {
            assert!(shown.contains(part), "{shown}");
        }
        // The line under the title has the speed, so the facts leave it out.
        assert_eq!(win.value(SUMMARY), "32 GB   ·   DDR5   ·   6000 MT/s");
        assert!(!shown.contains("6000"), "{shown}");
        m.show_resource(&win, None);
        let shown = win.value(SECOND);
        assert_eq!(shown, "Memory 14.0 GB, 32 GB DDR5, available 17.0 GB");
        m.show_resource(&win, Some(Memory));
        // Without the counter there is no strip instead of a wrong one.
        let reading = Reading {
            memory: Some(new_win::native::performance::Memory {
                free: None,
                ..memory
            }),
            ..Default::default()
        };
        m.performance.recent.push(Instant::now(), reading);
        assert!(m.performance.strip(&win).is_none());
        // The real numbers of this computer add up.
        m.performance_read(&win, read(None, Default::default(), None, true));
        let now = m.performance.recent.latest().unwrap().memory.unwrap();
        assert!(now.free.is_some_and(|free| free <= now.available));
        println!("{}", win.value(FIRST));
        Ok(())
    }

    #[test]
    fn a_page_that_opens_right_after_a_reading_takes_no_other_one() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.performance_read(&win, read(None, Default::default(), None, true));
        m.open_section(&win, Section::Performance);
        assert!(!m.performance.reading);
        std::thread::sleep(SHORT);
        m.read_section(&win, Section::Performance);
        assert!(m.performance.reading);
        Ok(())
    }

    #[test]
    fn a_longer_period_shows_its_records_beside_the_values_of_now() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Section::Performance);
        // The periods are buttons, or one with a menu when there is no room.
        win.test_language(new_win::start::settings::Language::Ukrainian);
        win.resize_hidden(640, 700)?;
        m.layout(&win);
        assert!(win.tab_stop(ACTION) != win.tab_stop(*PERIODS.end()));
        win.test_language(new_win::start::settings::Language::English);
        win.resize_hidden(1584, 960)?;
        m.layout(&win);
        assert!(!win.tab_stop(ACTION));
        m.event(&win, Event::Button(PERIODS.start() + 2))?;
        assert_eq!(m.timeline.period, Some(Period::Day));
        assert_eq!(win.value(FIRST), "CPU now —");
        let values = [Some(25.0), None, Some(50.0), None, Some(2e6)];
        m.timeline.record(timeline::now(), 10.0, values);
        m.render_performance(&win);
        assert_eq!(win.value(FIRST), "CPU now —, average 25%, peak 25%");
        // Without records there is nothing to say about the time before now.
        assert_eq!(win.value(SECOND), "Memory now —");
        m.event(&win, Event::Button(BLOCKS_END))?;
        let shown = win.value(FIRST);
        assert!(shown.starts_with("Throughput now —"), "{shown}");
        assert!(shown.contains("Average 2 Mbps"), "{shown}");
        assert!(shown.ends_with("Time with records < 1 min"), "{shown}");
        // A pause of the app history stops this one as well.
        m.show_period(&win, None);
        m.toggle_recording();
        m.performance_read(&win, read(None, Default::default(), None, true));
        let line = m.timeline.line(Period::Day, 0);
        assert!((line.covered - 10.0).abs() < 0.01);
        Ok(())
    }

    #[test]
    fn the_taskbar_opens_the_graph_of_a_load_from_any_page_and_again() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.switch(&win, true);
        for _ in 0..2 {
            m.event(&win, Event::Inspect(Some(Request::Graph(Graphics))))?;
            assert_eq!(m.sections.shown, Some(Section::Performance));
            assert_eq!(m.performance.detail, Some(Graphics));
            assert!(!m.file_page && m.file.is_none());
        }
        Ok(())
    }

    #[test]
    fn a_resource_opens_from_its_block_and_escape_returns_to_all_of_them() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        for width in [1584, 700] {
            win.resize_hidden(width, 700)?;
            m.open_section(&win, Section::Performance);
            m.performance_read(&win, read(None, Default::default(), None, true));
            assert!(m.performance.recent.latest().is_some());
            assert!(!win.tab_stop(TABLE));
            assert!(!win.tab_stop(ACTION) && win.tab_stop(*PERIODS.end()));
            for (id, resource) in blocks().zip(Resource::ALL) {
                let block = m.performance.overall(&win, resource, &m.sensors);
                let name = format!("{} {}", block.name, block.value);
                assert!(win.value(id).starts_with(&name), "{}", win.value(id));
                assert!(win.tab_stop(id));
                let [x, _, w, _] = win.placed(id).unwrap();
                assert!(w > 90 && x + w <= width);
                m.event(&win, Event::Button(id))?;
                assert_eq!(m.performance.detail, Some(resource));
                // The whole page belongs to it, with a way back.
                assert!(win.tab_stop(FIRST) && win.tab_stop(PROPERTY_BACK));
                assert!((SECOND..=BLOCKS_END).all(|id| win.placed(id).is_none()));
                m.event(&win, Event::Button(PROPERTY_BACK))?;
                assert!(m.performance.detail.is_none() && win.tab_stop(SECOND));
            }
            // A hidden window takes the keyboard only while it draws a page.
            new_win::native::tasks::hold(win.handle, true);
            win.focus(SECOND);
            m.event(&win, Event::Button(SECOND))?;
            assert_eq!(win.focused(), FIRST);
            let none = Modifiers::default();
            assert!(m.key_with_modifiers(&win, VK_ESCAPE, FIRST, none));
            assert!(m.performance.detail.is_none() && win.tab_stop(SECOND));
            // The keyboard is where it was before.
            assert_eq!(win.focused(), SECOND);
            new_win::native::tasks::hold(win.handle, false);
            m.switch(&win, false);
            assert!(blocks().all(|id| !win.tab_stop(id)) && win.tab_stop(TABLE));
        }
        Ok(())
    }
}
