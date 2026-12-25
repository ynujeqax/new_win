//! What the Sensors page remembers: the lowest, the highest and the average
//! value of every sensor since the first reading. This page or the live
//! Performance page ask the sensors first. From then on they are asked now and
//! then on all other pages and in a minimized window too, or the highest value
//! after a game would not be the one of the game. Nothing is stored.
use super::{performance, *};
use crate::{
    theme::sign,
    workspace::controls::{chart::Runs, sheet::Sheet},
};
use new_win::native::{
    clock,
    performance::Recent,
    sensors::{Device, Kind, Limit, Limits, Monitor, Sensor},
};
use std::{
    collections::{HashMap, VecDeque},
    time::Duration,
};

const MINUTE: Duration = Duration::from_secs(60);
/// Nobody asked the sensors in between.
const GAP: Duration = Duration::from_secs(6);
/// Every five seconds while nobody looks. The timer of a second is not exact,
/// and a longer time would leave gaps in the charts.
const ASIDE: Duration = Duration::from_millis(4500);

/// A value and its second since 1970.
type Moment = (f64, u64);

/// What a sensor has shown so far.
struct Range {
    low: Moment,
    high: Moment,
    /// Every value multiplied by the seconds that it stands for.
    sum: f64,
    seconds: f64,
}

type Key = (String, usize);

#[derive(Default)]
pub(super) struct Sensors {
    /// Away while a worker reads.
    monitor: Option<Monitor>,
    pub(super) reading: bool,
    /// The last question.
    asked: Option<Instant>,
    devices: Vec<Device>,
    limits: Limits,
    range: HashMap<Key, Range>,
    recent: HashMap<Key, VecDeque<(Instant, f64)>>,
    /// The second since 1970 from which the ranges count.
    pub(super) since: Option<u64>,
    /// The last reading gave nothing.
    failed: bool,
}

pub(super) struct Shown {
    pub key: String,
    pub device: String,
    pub kind: Kind,
    /// Starts the rows of its device.
    pub first: bool,
    pub sensor: &'static str,
    /// What the device says about it, in words.
    pub limit: String,
    /// The colour of a value that has reached a limit of its device.
    pub alarm: Option<u32>,
    /// Now, lowest, average and highest.
    pub values: [Option<String>; 4],
    /// The lowest and the highest one with their time.
    pub moments: [String; 2],
    pub curve: Runs,
}

/// "02:57", or "24 Dec, 02:57" when it was not today.
pub(super) fn clock_of(at: u64, uk: bool) -> String {
    let today = clock::date(at) == clock::date(timeline::now() as u64);
    let text = match today {
        true => clock::mark(at, uk, false),
        false => clock::span(at, at, uk, false),
    };
    text.unwrap_or_default()
}

/// "82 °C at 02:57".
fn said_at(win: &Window, value: &str, at: u64) -> String {
    let time = clock_of(at, win.uk());
    let word = match win.uk() {
        _ if time.contains(',') => return format!("{value}, {time}"),
        false => "at",
        // The only hour that begins with a vowel.
        true if time.starts_with("11") => "об",
        true => "о",
    };
    format!("{value} {word} {time}")
}

/// The second since 1970 of a moment in the past.
fn second(at: Instant) -> u64 {
    (timeline::now() - at.elapsed().as_secs_f64()) as u64
}

/// The last minute from left to right. A part of something has the height of
/// the whole. Otherwise a steady value stays in the middle instead of filling
/// the height with its noise. Nothing here goes below zero, so zero is the
/// lowest line that a chart can have.
fn curve(points: &VecDeque<(Instant, f64)>, now: Instant, whole: Option<f64>) -> Runs {
    let (low, high) = points
        .iter()
        .fold((f64::MAX, f64::MIN), |r, p| (r.0.min(p.1), r.1.max(p.1)));
    let around = (high - low).max(high.abs() * 0.1).max(1.0) * 1.2;
    let span = whole.unwrap_or(around);
    let floor = whole.map_or(((low + high - span) / 2.0).max(0.0), |_| 0.0);
    let mut runs = Runs::new();
    let mut last: Option<(Instant, f64)> = None;
    let place = |at: Instant, value: f64| {
        let age = now.duration_since(at).as_secs_f32() / MINUTE.as_secs_f32();
        (1.0 - age, ((value - floor) / span) as f32)
    };
    for &(at, value) in points {
        let before = last.replace((at, value));
        let point = place(at, value);
        if point.0 < 0.0 {
            continue;
        }
        match before.filter(|b| at.duration_since(b.0) <= GAP) {
            Some(before) if runs.is_empty() => {
                // The line begins at the edge, between two readings.
                let old = place(before.0, before.1);
                let part = old.0 / (old.0 - point.0).min(-f32::EPSILON);
                runs.push(vec![(0.0, old.1 + (point.1 - old.1) * part), point]);
            }
            Some(_) => runs.last_mut().unwrap().push(point),
            None => runs.push(vec![point]),
        }
    }
    runs
}

/// The colour of a temperature that has reached a limit of its device.
fn alarm(sensor: Sensor, value: f64, limit: Limit) -> Option<u32> {
    let reached = |limit: Option<f64>| limit.is_some_and(|limit| value >= limit);
    match sensor {
        Sensor::Temperature if reached(limit.most) => Some(sign::DANGER),
        Sensor::Temperature if reached(limit.warning) => Some(sign::WARNING),
        _ => None,
    }
}

impl Sensors {
    fn note(&mut self, key: Key, at: Instant, value: f64) {
        let points = self.recent.entry(key.clone()).or_default();
        // The sensors are asked less often while nobody looks, so the average
        // counts the time and not the readings.
        let before = points.back().map_or(Duration::ZERO, |last| at - last.0);
        let seconds = before.clamp(Duration::from_secs(1), GAP).as_secs_f64();
        points.push_back((at, value));
        self.widen(key, (value, second(at)), seconds);
    }

    fn widen(&mut self, key: Key, now: Moment, seconds: f64) {
        let range = self.range.entry(key).or_insert(Range {
            low: now,
            high: now,
            sum: 0.0,
            seconds: 0.0,
        });
        if now.0 < range.low.0 {
            range.low = now;
        }
        if now.0 > range.high.0 {
            range.high = now;
        }
        range.sum += now.0 * seconds;
        range.seconds += seconds;
    }

    /// The charts of the Performance page go on while other pages are open.
    /// Their readings fill the time between two questions to the sensors, so
    /// most lines are whole as soon as the page opens.
    fn fill(&mut self, recent: &Recent, devices: &[Device]) {
        let last = |points: &VecDeque<(Instant, f64)>| points.back().map(|p| p.0);
        let last = self.recent.values().filter_map(last).max();
        // One right beside a reading of the sensors would make a step in the line.
        let new = |at: &Instant| {
            (performance::SHORT..MINUTE).contains(&at.elapsed())
                && last.is_none_or(|last| at.duration_since(last) >= performance::SHORT)
        };
        for (at, reading) in recent.iter().filter(|(at, _)| new(at)) {
            for device in devices {
                for (n, (sensor, _)) in device.sensors.iter().enumerate() {
                    if let Some(value) = device.value_in(reading, *sensor) {
                        self.note((device.id.clone(), n), at, value);
                    }
                }
            }
            self.since.get_or_insert(second(at));
        }
    }

    fn update(&mut self, devices: Vec<Device>) {
        self.update_at(Instant::now(), devices);
    }

    fn update_at(&mut self, now: Instant, devices: Vec<Device>) {
        self.recent.retain(|_, points| {
            // One more reading tells where the line comes from.
            points.retain(|p| now.duration_since(p.0) < MINUTE + GAP);
            !points.is_empty()
        });
        for device in &devices {
            for (n, (_, value)) in device.sensors.iter().enumerate() {
                if let Some(value) = *value {
                    self.note((device.id.clone(), n), now, value);
                }
            }
        }
        self.since.get_or_insert(second(now));
        self.failed = false;
        self.devices = devices;
    }

    fn fresh(&self) -> bool {
        let last = |points: &VecDeque<(Instant, f64)>| points.back().map(|p| p.0);
        let last = self.recent.values().filter_map(last).max();
        !self.failed && self.known() && last.is_some_and(|at| at.elapsed() < performance::SHORT)
    }

    pub(super) fn known(&self) -> bool {
        !self.devices.is_empty()
    }

    /// The clock, the power and the temperature of a processor, a graphics card
    /// or a disk, each with its name, as far as Windows gives them.
    pub(super) fn vitals(
        &self,
        win: &Window,
        resource: performance::Resource,
    ) -> Vec<(&'static str, String)> {
        let kind = match resource {
            performance::Resource::Processor => Kind::Processor,
            performance::Resource::Graphics => Kind::Graphics,
            performance::Resource::Disk => Kind::Disk,
            _ => return Vec::new(),
        };
        let device = self.devices.iter().find(|d| d.kind == kind);
        device.map_or_else(Vec::new, |device| vitals(win, device))
    }

    /// The same of one of several graphics cards.
    pub(super) fn card(&self, win: &Window, luid: &str) -> Vec<(&'static str, String)> {
        let device = self.devices.iter().find(|d| d.is_card(luid));
        device.map_or_else(Vec::new, |device| vitals(win, device))
    }

    /// The model of a disk by its number.
    pub(super) fn disk(&self, number: &str) -> Option<String> {
        let own = |d: &&Device| {
            let mut id = d.id.split(' ');
            (id.next(), id.next()) == (Some("disk"), Some(number))
        };
        let name = self.devices.iter().find(own)?.name.clone();
        name.map(brief)
    }

    /// The test scene has a whole minute and a wide range from the start.
    pub(super) fn recall(&mut self) {
        self.limits = scene::limits();
        self.recent.clear();
        let now = Instant::now();
        for back in (0..=62_u32).rev() {
            let at = now - Duration::from_secs(back.into());
            self.update_at(at, scene::sensors(f64::from(back)));
        }
        // The two earliest values only widen the range.
        let whole = MINUTE + Duration::from_millis(900);
        self.recent
            .values_mut()
            .for_each(|points| points.retain(|p| p.0.elapsed() < whole));
    }

    /// The values in sight start the new ranges, so the table never goes empty.
    pub(super) fn reset(&mut self) {
        self.range.clear();
        let now = second(Instant::now());
        self.since = Some(now);
        for device in self.devices.clone() {
            for (n, (_, value)) in device.sensors.iter().enumerate() {
                if let Some(value) = *value {
                    self.widen((device.id.clone(), n), (value, now), 1.0);
                }
            }
        }
    }

    /// What the device itself says about a sensor.
    fn limit(&self, id: &str, sensor: Sensor) -> Limit {
        let mut own = self.limits.iter().filter(|l| l.0 == id && l.1 == sensor);
        own.next().map(|l| l.2).unwrap_or_default()
    }

    /// Whether the sensor has ever given a value.
    fn seen(&self, device: &Device, n: usize) -> bool {
        self.range.contains_key(&(device.id.clone(), n))
    }

    /// Sensors without a value are left out, `missing` names them.
    pub(super) fn shown(&self, win: &Window) -> Vec<Shown> {
        let mut rows: Vec<Shown> = Vec::new();
        let now = Instant::now();
        for device in &self.devices {
            let mut first = true;
            for (n, (sensor, value)) in device.sensors.iter().enumerate() {
                let key = (device.id.clone(), n);
                let Some(range) = self.range.get(&key) else {
                    continue;
                };
                let points = self.recent.get(&key);
                let text = |v: f64| value_text(win, device.kind, *sensor, v);
                let limit = self.limit(&device.id, *sensor);
                let whole = match sensor {
                    Sensor::Load | Sensor::PowerShare => Some(100.0),
                    Sensor::Memory => limit.most,
                    _ => None,
                };
                let alarm = value.and_then(|value| alarm(*sensor, value, limit));
                rows.push(Shown {
                    key: format!("{}\n{n}", device.id),
                    device: title(win, device),
                    kind: device.kind,
                    first: std::mem::take(&mut first),
                    sensor: short(win, *sensor),
                    limit: limit_text(win, device.kind, *sensor, limit, alarm.is_some()),
                    alarm,
                    curve: points.map(|p| curve(p, now, whole)).unwrap_or_default(),
                    values: [
                        value.map(text),
                        Some(text(range.low.0)),
                        Some(text(range.sum / range.seconds)),
                        Some(text(range.high.0)),
                    ],
                    moments: [range.low, range.high]
                        .map(|(value, at)| said_at(win, &text(value), at)),
                });
            }
        }
        rows
    }

    /// The sensors that never gave a value, in one line.
    pub(super) fn missing(&self, win: &Window) -> Option<String> {
        let mut names: Vec<String> = Vec::new();
        for device in &self.devices {
            for (n, (sensor, _)) in device.sensors.iter().enumerate() {
                if self.seen(device, n) {
                    continue;
                }
                let name = name(win, device.kind, *sensor);
                let other = |d: &&Device| {
                    let same = d.sensors.iter().position(|s| s.0 == *sensor);
                    d.kind == device.kind && same.is_some_and(|n| self.seen(d, n))
                };
                // Another device of the same kind has it.
                let name = match self.devices.iter().find(other) {
                    Some(_) => format!("{name} ({})", sections::tidy(title(win, device))),
                    None => name.into(),
                };
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        let start = win.tr("Windows gives no readings for", "Windows не дає значень");
        (!names.is_empty()).then(|| format!("{start}: {}", names.join(", ")))
    }

    /// Whether everything is fine: how far the temperatures are from the limits
    /// that the devices themselves have. None when no device names one, or when
    /// the last reading failed and nobody knows.
    pub(super) fn verdict(&self, win: &Window) -> Option<(String, Sheet)> {
        if self.failed {
            return None;
        }
        /// A temperature with a limit.
        struct Heat {
            name: String,
            now: f64,
            high: f64,
            limit: Limit,
            /// The lower one of its limits.
            bound: f64,
        }
        let heat = |device: &Device| {
            let sensor = Sensor::Temperature;
            let n = device.sensors.iter().position(|s| s.0 == sensor)?;
            let limit = self.limit(&device.id, sensor);
            Some(Heat {
                name: sections::tidy(title(win, device)),
                now: device.sensors[n].1?,
                high: self.range.get(&(device.id.clone(), n))?.high.0,
                limit,
                bound: limit.warning.or(limit.most)?,
            })
        };
        let all: Vec<Heat> = self.devices.iter().filter_map(heat).collect();
        let room = |heat: &Heat| heat.bound - heat.now;
        // A dangerous one comes before one that is only further past a warning.
        let calm = |heat: &Heat| heat.limit.most.is_none_or(|most| heat.now < most);
        let near = all.iter().min_by(|a, b| {
            let order = calm(a).cmp(&calm(b));
            order.then(room(a).total_cmp(&room(b)))
        })?;
        let text = |value| value_text(win, Kind::Disk, Sensor::Temperature, value);
        let uk = win.uk();
        let (words, mark, color) = match alarm(Sensor::Temperature, near.now, near.limit) {
            Some(color) => {
                let (name, now, bound) = (&near.name, text(near.now), text(near.bound));
                let words = match (color == sign::DANGER, uk) {
                    (true, true) => format!("{name}: небезпечна температура   ·   {now}"),
                    (true, false) => format!("{name} is dangerously hot   ·   {now}"),
                    (false, true) => {
                        format!("{name} перегрівається   ·   {now}, межа {bound}")
                    }
                    (false, false) => {
                        format!("{name} is too warm   ·   {now}, its limit is {bound}")
                    }
                };
                (words, "\u{e7ba}", color)
            }
            // Everything is fine now, and it is good to know that it was not.
            None if let Some(past) = all.iter().find(|heat| heat.high >= heat.bound) => {
                let (name, high, bound) = (&past.name, text(past.high), text(past.bound));
                let words = if uk {
                    format!("{name}: зараз у нормі   ·   було {high}, межа {bound}")
                } else {
                    format!("{name} is fine now   ·   it reached {high}, its limit is {bound}")
                };
                (words, "\u{e946}", sign::NOTE)
            }
            None => {
                let (name, room) = (&near.name, text(room(near)));
                // Not every device has a limit, the processor never does, so
                // the words name only what was compared.
                let words = if uk {
                    format!("{name}: до межі {room}")
                } else {
                    format!("{name} is {room} below its limit")
                };
                (words, "\u{e73e}", sign::GOOD)
            }
        };
        Some((words, Sheet::Verdict(mark, color)))
    }
}

/// "limit 82 °C", "up to 3,200 RPM", "of 12 GB", "share of the limit". The
/// colour of a warning is not enough alone, so words say it too.
fn limit_text(win: &Window, kind: Kind, sensor: Sensor, limit: Limit, reached: bool) -> String {
    let text = |value| value_text(win, kind, sensor, value);
    match (sensor, limit.warning, limit.most) {
        (Sensor::Temperature, Some(value), _) | (Sensor::Temperature, None, Some(value)) => {
            let value = text(value);
            match (win.uk(), reached) {
                (false, false) => format!("limit {value}"),
                (false, true) => format!("limit {value} reached"),
                (true, false) => format!("межа {value}"),
                (true, true) => format!("межу {value} досягнуто"),
            }
        }
        (Sensor::Memory, _, Some(value)) => format!("{} {}", win.tr("of", "із"), text(value)),
        (Sensor::PowerShare, ..) => win.tr("share of the limit", "частка від межі").into(),
        (_, _, Some(value)) => format!("{} {}", win.tr("up to", "до"), text(value)),
        _ => String::new(),
    }
}

/// The name of a device without its maker, which is clear from its kind.
pub(super) fn brief(name: String) -> String {
    let name = sections::tidy(name);
    match name.split_once(' ') {
        Some(("AMD" | "NVIDIA" | "Intel", model)) => model.into(),
        _ => name,
    }
}

fn title(win: &Window, device: &Device) -> String {
    let kind = match device.kind {
        Kind::Processor => win.tr("CPU", "Процесор"),
        Kind::Graphics => win.tr("GPU", "Відеокарта"),
        Kind::Disk => win.tr("Storage", "Накопичувач"),
    };
    device.name.clone().unwrap_or_else(|| kind.into())
}

/// The name of a sensor inside a sentence, together with its device.
fn name(win: &Window, kind: Kind, sensor: Sensor) -> &'static str {
    let (en, uk) = match (sensor, kind) {
        (Sensor::Temperature, Kind::Processor) => ("CPU temperature", "температура процесора"),
        (Sensor::Temperature, Kind::Graphics) => ("GPU temperature", "температура відеокарти"),
        (Sensor::Temperature, Kind::Disk) => ("disk temperature", "температура диска"),
        (Sensor::Fan, Kind::Processor) => ("CPU fan", "вентилятор процесора"),
        (Sensor::Fan, _) => ("GPU fan", "вентилятор відеокарти"),
        (Sensor::Power | Sensor::PowerShare, Kind::Processor) => {
            ("CPU power", "потужність процесора")
        }
        (Sensor::Power | Sensor::PowerShare, _) => ("GPU power", "потужність відеокарти"),
        (Sensor::Clock, Kind::Processor) => ("CPU clock", "частота процесора"),
        (Sensor::Clock, _) => ("GPU clock", "частота відеокарти"),
        (Sensor::Load, Kind::Processor) => ("CPU load", "навантаження процесора"),
        (Sensor::Load, _) => ("GPU load", "навантаження відеокарти"),
        (Sensor::Memory, _) => ("video memory", "відеопам’ять"),
        (Sensor::Read | Sensor::Write, _) => ("disk speed", "швидкість диска"),
    };
    win.tr(en, uk)
}

/// The name below the name of its device.
fn short(win: &Window, sensor: Sensor) -> &'static str {
    let (en, uk) = match sensor {
        Sensor::Load => ("Load", "Навантаження"),
        Sensor::Temperature => ("Temperature", "Температура"),
        Sensor::Clock => ("Clock speed", "Частота"),
        Sensor::Power | Sensor::PowerShare => ("Power", "Потужність"),
        Sensor::Fan => ("Fan", "Вентилятор"),
        Sensor::Memory => ("VRAM", "Відеопам’ять"),
        Sensor::Read => ("Read", "Читання"),
        Sensor::Write => ("Write", "Запис"),
    };
    win.tr(en, uk)
}

fn vitals(win: &Window, device: &Device) -> Vec<(&'static str, String)> {
    let value = |wanted| {
        let mut sensors = device.sensors.iter();
        let value = sensors.find(|s| s.0 == wanted)?.1?;
        Some(value_text(win, device.kind, wanted, value))
    };
    [
        (Sensor::Clock, win.tr("Clock speed", "Частота")),
        (Sensor::Power, win.tr("Power", "Потужність")),
        (Sensor::Temperature, win.tr("Temperature", "Температура")),
    ]
    .into_iter()
    .filter_map(|(sensor, name)| Some((name, value(sensor)?)))
    .collect()
}

fn value_text(win: &Window, kind: Kind, sensor: Sensor, value: f64) -> String {
    let whole = |unit: &str| format!("{} {unit}", rows::grouped(value.round() as u64, win.uk()));
    let text = match sensor {
        Sensor::Temperature => format!("{value:.0} °C"),
        Sensor::Clock if kind == Kind::Graphics => {
            let value = rows::grouped((value / 1e6).round() as u64, win.uk());
            format!("{value} {}", win.tr("MHz", "МГц"))
        }
        Sensor::Clock => format!("{:.2} {}", value / 1e9, win.tr("GHz", "ГГц")),
        Sensor::Power if value < 10.0 => format!("{value:.1} {}", win.tr("W", "Вт")),
        Sensor::Power => whole(win.tr("W", "Вт")),
        Sensor::Load | Sensor::PowerShare => format!("{value:.0}%"),
        Sensor::Fan => whole(win.tr("RPM", "об/хв")),
        Sensor::Memory => performance::size(win, value),
        Sensor::Read | Sensor::Write => performance::bytes(win, value),
    };
    // The comma of a large number is no decimal point.
    amount(win.uk(), text)
}

impl Manager {
    pub(super) fn read_sensors(&mut self, win: &Window) {
        if self.sensors.reading {
            return;
        }
        // Another page has just asked. A speed over so short a time is noise.
        if self.sensors.fresh() {
            if self.sections.shown == Some(Section::Sensors) {
                self.show_sensors(win, None);
            }
            return;
        }
        let monitor = self.sensors.monitor.take();
        self.sensors.asked = Some(Instant::now());
        let shown = self.sections.shown;
        let aside =
            win.minimized() || !matches!(shown, Some(Section::Sensors | Section::Performance));
        self.sensors.reading = self.jobs.submit(move || {
            let monitor = monitor.map_or_else(Monitor::open, Ok);
            Reply::Sensors(monitor.map(|mut monitor| {
                let devices = monitor.sample(aside);
                (Box::new(monitor), devices)
            }))
        });
        if !self.sensors.known() && self.sections.shown == Some(Section::Sensors) {
            self.show_sensors(win, None);
        }
    }

    /// Goes on with what somebody has once looked at. A paused window pauses
    /// this too.
    pub(super) fn tick_sensors(&mut self, win: &Window) {
        let sensors = &self.sensors;
        let due = sensors.asked.is_some_and(|at| at.elapsed() >= ASIDE);
        if due && sensors.known() && self.settings.data.refresh > 0 {
            self.read_sensors(win);
        }
    }

    pub(super) fn sensors_read(
        &mut self,
        win: &Window,
        result: Result<(Box<Monitor>, Vec<Device>)>,
    ) {
        self.sensors.reading = false;
        let error = match result {
            Ok((monitor, devices)) => {
                self.sensors.limits = monitor.limits().clone();
                self.sensors.monitor = Some(*monitor);
                self.sensors_found(win, devices);
                None
            }
            Err(error) => {
                self.sensors.failed = true;
                Some(error.message())
            }
        };
        if self.sections.shown == Some(Section::Sensors) {
            self.show_sensors(win, error);
        }
    }

    pub(super) fn sensors_found(&mut self, win: &Window, devices: Vec<Device>) {
        let first = !self.sensors.known();
        if scene::on() {
            self.sensors.recall();
        } else {
            self.sensors.fill(&self.performance.recent, &devices);
            self.sensors.update(devices);
        }
        // Later ones appear with the next reading of the load, which comes in the
        // same second, or the charts would be painted twice.
        if self.sections.shown == Some(Section::Performance)
            && (first || self.settings.data.refresh == 0)
        {
            self.render_performance(win);
        }
    }

    pub(super) fn reset_sensors(&mut self, win: &Window) {
        let text = win.tr(
            "Reset the lowest, average and highest values?\n\nThey start again from the present ones.",
            "Скинути найменші, середні й найбільші значення?\n\nВони почнуться знову з теперішніх.",
        );
        if win.confirm_action(text, win.tr("Reset", "Скинути"), false) {
            self.sensors.reset();
            self.show_sensors(win, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(id: &str, celsius: Option<f64>) -> Vec<Device> {
        vec![Device {
            id: id.into(),
            kind: Kind::Disk,
            name: None,
            sensors: vec![(Sensor::Temperature, celsius)],
        }]
    }

    #[test]
    fn a_closed_page_leaves_a_gap_and_a_steady_value_stays_in_the_middle() {
        let now = Instant::now();
        let start = now - Duration::from_secs(40);
        let at = |s| (start + Duration::from_secs(s), 48.0);
        let runs = curve(&[at(0), at(2), at(20), at(40)].into(), now, None);
        let sizes: Vec<_> = runs.iter().map(Vec::len).collect();
        assert_eq!(sizes, [2, 1, 1]);
        assert!(runs.iter().flatten().all(|p| (p.1 - 0.5).abs() < 0.01));
        assert!((runs[0][0].0 - 1.0 / 3.0).abs() < 0.01 && runs[2][0].0 > 0.99);
        // A disk that does nothing has its line at the bottom.
        let idle = [(start, 0.0), (now, 0.0)];
        let runs = curve(&idle.into(), now, None);
        assert!(runs.iter().flatten().all(|p| p.1 == 0.0));
    }

    #[test]
    fn a_whole_minute_begins_at_the_edge_and_a_share_has_the_height_of_all() {
        let now = Instant::now();
        let at = |back, value| (now - Duration::from_secs(back), value);
        let runs = curve(
            &[at(64, 9.0), at(61, 10.0), at(59, 30.0)].into(),
            now,
            Some(40.0),
        );
        assert_eq!(runs.len(), 1);
        let [first, second] = runs[0][..] else {
            panic!("{runs:?}")
        };
        // Halfway between the two readings around the edge.
        assert!(first.0 == 0.0 && (first.1 - 0.5).abs() < 0.01, "{first:?}");
        assert!((second.1 - 0.75).abs() < 0.01);
    }

    #[test]
    fn the_verdict_knows_only_the_limits_of_the_devices() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let mut s = Sensors::default();
        s.update(disk("a", Some(40.0)));
        // Without a limit nobody can say whether 40 °C are fine.
        assert!(s.verdict(&win).is_none());
        let limit = Limit {
            warning: Some(82.0),
            most: Some(85.0),
        };
        s.limits = vec![("a".into(), Sensor::Temperature, limit)];
        let mut told = |celsius| {
            s.update(disk("a", Some(celsius)));
            let (words, sheet) = s.verdict(&win).unwrap();
            let Sheet::Verdict(_, color) = sheet else {
                panic!("{words}")
            };
            let row = s.shown(&win).remove(0);
            assert_eq!(row.sensor, "Temperature");
            assert!(row.limit.starts_with("limit 82 °C"));
            assert_eq!(row.limit.ends_with("reached"), row.alarm.is_some());
            (words, color, row.alarm)
        };
        let fine = "Storage is 34 °C below its limit";
        assert_eq!(told(48.0), (fine.into(), sign::GOOD, None));
        let (words, color, alarm) = told(82.0);
        assert!(words.starts_with("Storage is too warm"), "{words}");
        assert_eq!((color, alarm), (sign::WARNING, Some(sign::WARNING)));
        assert_eq!(told(86.0).1, sign::DANGER);
        // Fine again, but the page remembers.
        let (words, color, alarm) = told(50.0);
        assert!(words.starts_with("Storage is fine now"), "{words}");
        assert!(words.contains("reached 86 °C"), "{words}");
        assert_eq!((color, alarm), (sign::NOTE, None));
        // The first is further past its warning, only the second is in danger.
        let mut two = disk("a", Some(84.0));
        two.extend(disk("b", Some(90.5)));
        two[1].name = Some("Other".into());
        s.update(two);
        let most = Limit {
            warning: None,
            most: Some(90.0),
        };
        s.limits.push(("b".into(), Sensor::Temperature, most));
        let (words, _) = s.verdict(&win).unwrap();
        assert!(words.starts_with("Other is dangerously hot"), "{words}");
        // An old value says nothing about now.
        s.failed = true;
        assert!(s.verdict(&win).is_none());
        Ok(())
    }

    #[test]
    fn a_sensor_without_a_value_stands_in_the_line_below_the_table() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let mut s = Sensors::default();
        s.update(disk("a", Some(40.0)));
        assert_eq!(s.missing(&win), None);
        let mut two = disk("a", Some(40.0));
        two.extend(disk("b", None));
        s.update(two);
        assert_eq!(s.shown(&win).len(), 1);
        let line = s.missing(&win).unwrap();
        assert!(line.ends_with(": disk temperature (Storage)"), "{line}");
        s = Sensors::default();
        s.update(disk("b", None));
        let line = s.missing(&win).unwrap();
        assert!(line.ends_with(": disk temperature"), "{line}");
        Ok(())
    }

    #[test]
    fn readings_of_the_performance_page_fill_the_time_before() {
        use new_win::native::performance::Reading;
        let mut recent = Recent::default();
        let now = Instant::now();
        for (back, load) in [(30, 10.0), (20, 90.0), (10, 20.0), (0, 80.0)] {
            let reading = Reading {
                cpu: Some(load),
                ..Default::default()
            };
            recent.push(now - Duration::from_secs(back), reading);
        }
        let processor = || {
            vec![Device {
                id: "cpu".into(),
                kind: Kind::Processor,
                name: None,
                sensors: vec![(Sensor::Load, Some(30.0)), (Sensor::Power, Some(50.0))],
            }]
        };
        let mut s = Sensors::default();
        s.fill(&recent, &processor());
        s.update(processor());
        let points = |s: &Sensors, n| s.recent[&("cpu".to_owned(), n)].len();
        assert_eq!((points(&s, 0), points(&s, 1)), (4, 1));
        let range = &s.range[&("cpu".to_owned(), 0)];
        assert_eq!((range.low.0, range.high.0), (10.0, 90.0));
        // The first one counts for a second, the others for no more than a gap.
        assert_eq!(range.seconds.round(), 19.0);
        assert_eq!((range.sum / range.seconds).round(), 45.0);
        // The highest load has its own time.
        assert!((9..=11).contains(&(range.high.1 - range.low.1)));
        assert!(second(now) - s.since.unwrap() >= 29);
        // Nothing comes twice.
        s.fill(&recent, &processor());
        assert_eq!(points(&s, 0), 4);
    }

    #[test]
    fn other_pages_go_on_with_the_sensors_and_leave_no_gap() {
        use new_win::native::performance::Reading;
        let now = Instant::now();
        let mut recent = Recent::default();
        for back in (0..=12_u32).rev() {
            let reading = Reading {
                cpu: Some(f64::from(back)),
                ..Default::default()
            };
            recent.push(now - Duration::from_secs(back.into()), reading);
        }
        let device = || Device {
            id: "cpu".into(),
            kind: Kind::Processor,
            name: None,
            sensors: vec![(Sensor::Load, Some(50.0)), (Sensor::Power, Some(60.0))],
        };
        let mut s = Sensors::default();
        // Every five seconds, as the sensors are asked while nobody looks.
        for back in [10, 5, 0] {
            s.fill(&recent, &[device()]);
            s.update_at(now - Duration::from_secs(back), vec![device()]);
        }
        let runs = |n| {
            let points = &s.recent[&("cpu".to_owned(), n)];
            curve(points, now, None).len()
        };
        assert_eq!((runs(0), runs(1)), (1, 1));
    }

    #[test]
    fn a_window_that_nobody_looks_at_asks_only_what_was_once_shown() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        let long = Instant::now() - Duration::from_secs(5);
        let asks = |m: &mut Manager| {
            m.sensors.asked = Some(long);
            m.sensors.reading = false;
            m.tick_sensors(&win);
            m.sensors.asked != Some(long)
        };
        assert!(!asks(&mut m), "nobody has opened the page");
        m.sensors.update_at(long, disk("a", Some(40.0)));
        assert!(asks(&mut m));
        m.settings.data.refresh = 0;
        assert!(!asks(&mut m), "the window is paused");
        m.settings.data.refresh = 1;
        m.sensors.asked = Some(Instant::now());
        m.sensors.reading = false;
        m.tick_sensors(&win);
        assert!(!m.sensors.reading, "it is too early");
        Ok(())
    }

    #[test]
    fn a_fan_that_stands_still_is_not_a_missing_one() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let fan = |turns| {
            let mut one = disk("a", None);
            one[0].kind = Kind::Graphics;
            one[0].sensors = vec![(Sensor::Fan, turns)];
            let mut s = Sensors::default();
            s.update(one);
            (s.shown(&win), s.missing(&win))
        };
        let (rows, missing) = fan(None);
        assert!(rows.is_empty() && missing.unwrap().ends_with("GPU fan"));
        let (rows, missing) = fan(Some(0.0));
        let values = &rows[0].values;
        assert!(values.iter().all(|v| v.as_deref() == Some("0 RPM")));
        assert_eq!(missing, None);
        Ok(())
    }

    #[test]
    fn a_chart_names_the_model_and_only_the_values_that_are_known() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let short = [
            ("NVIDIA GeForce RTX 5070", "GeForce RTX 5070"),
            ("Samsung 990 PRO", "Samsung 990 PRO"),
        ];
        for (name, model) in short {
            assert_eq!(brief(name.into()), model);
        }
        let mut found = disk("disk 1 abc", None);
        found[0].name = Some("Samsung 990 PRO".into());
        found.push(Device {
            id: "cpu".into(),
            kind: Kind::Processor,
            name: None,
            sensors: vec![
                (Sensor::Temperature, None),
                (Sensor::Power, Some(67.0)),
                (Sensor::Clock, Some(4.83e9)),
            ],
        });
        let mut s = Sensors::default();
        s.update(found);
        assert_eq!(s.disk("1").as_deref(), Some("Samsung 990 PRO"));
        assert_eq!(s.disk("0"), None);
        let cpu = s.vitals(&win, performance::Resource::Processor);
        let clock = ("Clock speed", "4.83 GHz".to_owned());
        assert_eq!(cpu, [clock, ("Power", "67 W".into())]);
        assert!(s.vitals(&win, performance::Resource::Graphics).is_empty());
        Ok(())
    }

    #[test]
    fn a_device_opens_its_measurements() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1400, 900)?;
        let list = sections::Section::Sensors.list();
        for keyboard in [false, true] {
            m.open_section(&win, sections::Section::Sensors);
            m.sensors.update(disk("a", Some(40.0)));
            m.show_sensors(&win, None);
            m.layout(&win);
            // The line of the device leads there, no button repeats it.
            assert!(!win.tab_stop(sections::ACTION + 1));
            let rows = Rc::new(vec![vec![String::new(); 6]; 2]);
            win.rows(list, rows, Some(1), false);
            m.event(&win, Event::Selection(list))?;
            if keyboard {
                assert!(m.key_with_modifiers(&win, VK_RETURN, list, Modifiers::default()));
            } else {
                m.event(&win, Event::Open(list, 1))?;
            }
            assert_eq!(m.sections.shown, Some(sections::Section::Performance));
            // One device has one chart.
            assert!(win.placed(performance::SECOND).is_none());
        }
        Ok(())
    }

    #[test]
    fn the_line_of_missing_sensors_follows_the_last_row_and_gives_way_to_no_matches() -> Result<()>
    {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1400, 900)?;
        m.open_section(&win, sections::Section::Sensors);
        let mut found = disk("a", Some(40.0));
        let more = [(Sensor::Read, Some(0.0)), (Sensor::Write, None)];
        found[0].sensors.extend(more);
        m.sensors.update(found);
        m.show_sensors(&win, None);
        let list = sections::Section::Sensors.list();
        let mut seek = |text: &str| {
            win.text(SEARCH, text);
            m.event(&win, Event::Change(SEARCH))?;
            let table = win.placed(list).unwrap()[3];
            Ok::<_, Error>((table, win.placed(settings::BELOW)))
        };
        let (all, line) = seek("")?;
        assert!(line.is_some());
        let (one, line) = seek("temp")?;
        assert!(one < all && line.is_some(), "{one} {all}");
        // The message needs the place of the table.
        let (none, line) = seek("tempest")?;
        assert!(none > 300 && line.is_none(), "{none}");
        assert_eq!(seek("")?.0, all);
        // A new disk without a single value adds words and no line.
        let mut found = m.sensors.devices.clone();
        found.extend(disk("b", None));
        m.sensors.update(found);
        m.show_sensors(&win, None);
        let line = win.value(settings::BELOW);
        assert!(line.ends_with("disk temperature (Storage)"), "{line}");
        Ok(())
    }

    #[test]
    fn a_range_survives_a_missing_value_and_belongs_to_one_device() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let mut s = Sensors::default();
        for value in [Some(40.0), Some(35.0), Some(52.0), None] {
            s.update(disk("a", value));
        }
        let row = s.shown(&win).remove(0);
        assert_eq!(
            (row.device.as_str(), row.sensor),
            ("Storage", "Temperature")
        );
        let known = ["35 °C", "42 °C", "52 °C"].map(|text| Some(text.to_owned()));
        assert_eq!((&row.values[0], &row.values[1..]), (&None, &known[..]));
        // Another disk under the same place starts its own range.
        s.update(disk("b", Some(20.0)));
        s.update(disk("b", Some(30.0)));
        assert_eq!(s.shown(&win)[0].values[1].as_deref(), Some("20 °C"));
        // The table stays, only its ranges begin again.
        s.reset();
        let row = s.shown(&win).remove(0);
        assert!(row.values.iter().all(|v| v.as_deref() == Some("30 °C")));
        assert!(s.since.is_some());
        s.update(disk("a", None));
        assert!(s.shown(&win).is_empty());
        Ok(())
    }
}
