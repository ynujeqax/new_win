//! Temperatures, clocks, power and fans that Windows gives to every user. No
//! driver is installed. A sensor without a reading stays None.
use super::{
    hardware::{self, Gpu},
    machine,
    performance::{Counter, Disk, Reading, gpus},
};
use std::time::{Duration, Instant};
use windows::{
    Wdk::Graphics::Direct3D::*,
    Win32::{
        Foundation::{ERROR_SUCCESS, LUID},
        System::Performance::*,
    },
    core::{Error, HRESULT, PCWSTR, Result, w},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sensor {
    /// Percent of the time.
    Load,
    /// Degrees Celsius.
    Temperature,
    /// Hertz.
    Clock,
    /// Watts.
    Power,
    /// Percent of the power limit. Graphics drivers give no watts.
    PowerShare,
    /// Turns per minute.
    Fan,
    /// Bytes.
    Memory,
    /// Bytes per second.
    Read,
    Write,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Processor,
    Graphics,
    Disk,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// Stays the same for one device while this program runs.
    pub id: String,
    pub kind: Kind,
    pub name: Option<String>,
    pub sensors: Vec<(Sensor, Option<f64>)>,
}

impl Device {
    /// Whether it is the graphics card with this number in a reading of the
    /// whole computer.
    pub fn is_card(&self, luid: &str) -> bool {
        self.kind == Kind::Graphics && same(&self.id, luid)
    }

    /// The value of a sensor in a reading of the whole computer, which has some
    /// of the same counters.
    pub fn value_in(&self, reading: &Reading, sensor: Sensor) -> Option<f64> {
        match self.kind {
            Kind::Processor => match sensor {
                Sensor::Load => reading.cpu,
                Sensor::Clock => reading.megahertz.map(|n| n * 1e6),
                _ => None,
            },
            Kind::Graphics => {
                let gpu = reading.gpus.iter().find(|g| same(&self.id, &g.luid))?;
                match sensor {
                    Sensor::Load => gpu.load,
                    Sensor::Memory => gpu.dedicated,
                    _ => None,
                }
            }
            Kind::Disk => {
                // "0 C: D:" and "disk 0 ...".
                let number = self.id.split(' ').nth(1)?;
                let own = |d: &&Disk| d.name.split(' ').next() == Some(number);
                let disk = reading.disks.iter().find(own)?;
                match sensor {
                    Sensor::Read => disk.read,
                    Sensor::Write => disk.write,
                    _ => None,
                }
            }
        }
    }
}

/// Whether "luid_0x0_0x1_" is the adapter that the counters call "0x0_0x1_phys_0".
fn same(id: &str, luid: &str) -> bool {
    format!("luid_{luid}").eq_ignore_ascii_case(&format!("{id}phys_0"))
}

/// What a device itself says about one of its sensors.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Limit {
    /// From here on it is too warm.
    pub warning: Option<f64>,
    /// The most that it bears, or that it has.
    pub most: Option<f64>,
}

/// By the id of the device.
pub type Limits = Vec<(String, Sensor, Limit)>;

/// Adapters and disks are listed only so often. The temperature of a disk comes
/// with its list. A little less than ten seconds, as a timer is never exact.
const LIST_EVERY: Duration = Duration::from_millis(9500);
/// Rates compare two moments. Over a few milliseconds the power is noise and
/// would stay as the highest.
const SPAN: Duration = Duration::from_millis(100);
/// Longer than the slowest refresh. After it a rate would not be the present one.
const PAUSE: Duration = Duration::from_secs(7);

pub struct Monitor {
    query: PDH_HQUERY,
    load: Counter,
    engines: Counter,
    frequency: Counter,
    performance: Counter,
    energy: Counter,
    read: Counter,
    write: Counter,
    dedicated: Counter,
    processor: Option<String>,
    graphics: Vec<Gpu>,
    disks: Vec<(hardware::Disk, Limit)>,
    limits: Limits,
    listed: Option<Instant>,
    at: Option<Instant>,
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
        let mut query = PDH_HQUERY::default();
        let code = unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) };
        if code != ERROR_SUCCESS.0 {
            return Err(Error::from_hresult(HRESULT(code as i32)));
        }
        let add = |path| Counter::new(query, path);
        Ok(Self {
            query,
            load: add(w!(r"\Processor Information(_Total)\% Processor Time")),
            engines: add(w!(r"\GPU Engine(*)\Utilization Percentage")),
            frequency: add(w!(r"\Processor Information(_Total)\Processor Frequency")),
            performance: add(w!(
                r"\Processor Information(_Total)\% Processor Performance"
            )),
            energy: add(w!(r"\Energy Meter(*)\Power")),
            read: add(w!(r"\PhysicalDisk(*)\Disk Read Bytes/sec")),
            write: add(w!(r"\PhysicalDisk(*)\Disk Write Bytes/sec")),
            dedicated: add(w!(r"\GPU Adapter Memory(*)\Dedicated Usage")),
            processor: machine::read().processor,
            graphics: Vec::new(),
            disks: Vec::new(),
            limits: Vec::new(),
            listed: None,
            at: None,
        })
    }

    /// Those of the last sample.
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Call from a worker, at most about once a second. When `aside`, nobody
    /// looks at the values now. Then one of several graphics cards that does
    /// nothing is left alone, as a laptop turns such a card off and a question
    /// could keep it awake.
    pub fn sample(&mut self, aside: bool) -> Vec<Device> {
        if self.at.is_none_or(|at| at.elapsed() > PAUSE) {
            unsafe { PdhCollectQueryData(self.query) };
            for counter in [
                &mut self.load,
                &mut self.engines,
                &mut self.performance,
                &mut self.energy,
                &mut self.read,
                &mut self.write,
            ] {
                counter.values();
            }
            std::thread::sleep(SPAN);
        }
        // After a failure the counters below have no values.
        unsafe { PdhCollectQueryData(self.query) };
        self.at = Some(Instant::now());
        let listed = self.listed;
        if listed.is_none_or(|at| at.elapsed() >= LIST_EVERY) {
            self.listed = self.at;
            if !aside || listed.is_none() {
                self.graphics = hardware::graphics();
            }
            let limited = |disk: hardware::Disk| {
                let heat = hardware::heat(disk.number);
                let limit = Limit {
                    warning: heat.warning.map(f64::from),
                    most: heat.critical.map(f64::from),
                };
                (disk, limit)
            };
            self.disks = hardware::disks().into_iter().map(limited).collect();
        }
        self.limits.clear();
        let first = |counter: &mut Counter| counter.values().into_values().next();
        let clock = first(&mut self.frequency)
            .zip(first(&mut self.performance))
            .map(|(megahertz, percent)| megahertz * percent * 10_000.0);
        let mut devices = vec![Device {
            id: "cpu".into(),
            kind: Kind::Processor,
            name: self.processor.clone(),
            sensors: vec![
                (Sensor::Load, first(&mut self.load).map(|n| n.min(100.0))),
                // Windows has no source for these two without a driver.
                (Sensor::Temperature, None),
                (Sensor::Clock, clock),
                (Sensor::Power, package_power(self.energy.values())),
                (Sensor::Fan, None),
            ],
        }];
        let dedicated = self.dedicated.values();
        let loads = gpus(&self.engines.values(), &dedicated);
        let several = self.graphics.len() > 1;
        devices.extend(self.graphics.iter().map(|gpu| {
            let id = format!("luid_0x{:08X}_0x{:08X}_", gpu.luid.0, gpu.luid.1);
            let used = dedicated
                .iter()
                .find(|(name, _)| name.to_ascii_lowercase().contains(&id.to_ascii_lowercase()))
                .map(|(_, bytes)| *bytes);
            let load = loads.iter().find(|g| same(&id, &g.luid));
            let load = load.and_then(|g| g.load);
            let idle = aside && several && load.is_none_or(|load| load <= 0.0);
            let (found, limits) = graphics(gpu, !idle);
            let mut sensors = vec![(Sensor::Load, load)];
            sensors.extend(found);
            sensors.push((Sensor::Memory, used));
            let limits = limits
                .into_iter()
                .map(|(sensor, l)| (id.clone(), sensor, l));
            self.limits.extend(limits);
            Device {
                id,
                kind: Kind::Graphics,
                name: Some(gpu.name.clone()),
                sensors,
            }
        }));
        let (read, write) = (self.read.values(), self.write.values());
        devices.extend(self.disks.iter().map(|(disk, limit)| {
            // The counters are called "0 C: D:".
            let of = |values: &std::collections::BTreeMap<String, f64>| {
                let number = disk.number.to_string();
                values
                    .iter()
                    .find(|(name, _)| name.split(' ').next() == Some(number.as_str()))
                    .map(|(_, value)| *value)
            };
            let id = format!("disk {} {:?} {:?}", disk.number, disk.model, disk.size);
            self.limits.push((id.clone(), Sensor::Temperature, *limit));
            Device {
                id,
                kind: Kind::Disk,
                name: disk.model.clone(),
                sensors: vec![
                    (Sensor::Temperature, disk.celsius.map(f64::from)),
                    (Sensor::Read, of(&read)),
                    (Sensor::Write, of(&write)),
                ],
            }
        }));
        devices
    }
}

/// Milliwatts of whole processors. Their cores are listed too and must not be
/// counted twice.
fn package_power(values: impl IntoIterator<Item = (String, f64)>) -> Option<f64> {
    values
        .into_iter()
        .filter(|(name, value)| name.to_ascii_uppercase().ends_with("_PKG") && *value > 0.0)
        .map(|(_, milliwatts)| milliwatts / 1000.0)
        .reduce(|a, b| a + b)
}

fn ask<T: Default>(adapter: u32, kind: KMTQUERYADAPTERINFOTYPE) -> Option<T> {
    let mut data = T::default();
    let mut request = D3DKMT_QUERYADAPTERINFO {
        hAdapter: adapter,
        Type: kind,
        pPrivateDriverData: (&raw mut data).cast(),
        PrivateDriverDataSize: size_of::<T>() as u32,
    };
    let status = unsafe { D3DKMTQueryAdapterInfo(&mut request) };
    status.is_ok().then_some(data)
}

/// Windows documents hertz, but the AMD driver answers in megahertz. No engine
/// runs at less than a megahertz, so the size of the number tells them apart.
fn hertz(value: u64) -> f64 {
    let value = value as f64;
    if value < 1e6 { value * 1e6 } else { value }
}

type Graphics = ([(Sensor, Option<f64>); 4], [(Sensor, Limit); 4]);

fn graphics(gpu: &Gpu, ask_it: bool) -> Graphics {
    let mut open = D3DKMT_OPENADAPTERFROMLUID {
        AdapterLuid: LUID {
            HighPart: gpu.luid.0,
            LowPart: gpu.luid.1,
        },
        ..Default::default()
    };
    let (mut now, mut limits, mut engine) = (None, None, None);
    if ask_it && unsafe { D3DKMTOpenAdapterFromLuid(&mut open) }.is_ok() {
        let adapter = open.hAdapter;
        now = ask::<D3DKMT_ADAPTER_PERFDATA>(adapter, KMTQAITYPE_ADAPTERPERFDATA);
        limits = ask::<D3DKMT_ADAPTER_PERFDATACAPS>(adapter, KMTQAITYPE_ADAPTERPERFDATA_CAPS);
        // The first engine is the one that draws.
        engine = ask::<D3DKMT_NODE_PERFDATA>(adapter, KMTQAITYPE_NODEPERFDATA);
        let close = D3DKMT_CLOSEADAPTER { hAdapter: adapter };
        let _ = unsafe { D3DKMTCloseAdapter(&close) };
    }
    // Drivers answer zero for what they do not measure. A fan may really
    // stand still, so its limit tells whether there is one.
    let known = |n: f64| (n > 0.0).then_some(n);
    let fan = limits.is_some_and(|l| l.MaxFanRPM > 0);
    let most = |most| Limit {
        most,
        warning: None,
    };
    let tenth = |n: u32| known(f64::from(n) / 10.0);
    let bounds = [
        (
            Sensor::Temperature,
            Limit {
                warning: limits.and_then(|l| tenth(l.TemperatureWarning)),
                most: limits.and_then(|l| tenth(l.TemperatureMax)),
            },
        ),
        (
            Sensor::Clock,
            most(engine.and_then(|n| known(hertz(n.MaxFrequency)))),
        ),
        (
            Sensor::Fan,
            most(limits.and_then(|l| known(l.MaxFanRPM.into()))),
        ),
        (Sensor::Memory, most(known(gpu.memory as f64))),
    ];
    let values = [
        (
            Sensor::Temperature,
            now.and_then(|n| known(f64::from(n.Temperature) / 10.0)),
        ),
        (
            Sensor::Clock,
            engine.and_then(|n| known(hertz(n.Frequency))),
        ),
        (
            Sensor::PowerShare,
            now.and_then(|n| known(f64::from(n.Power) / 10.0)),
        ),
        (
            Sensor::Fan,
            now.filter(|n| fan || n.FanRPM > 0).map(|n| n.FanRPM.into()),
        ),
    ];
    (values, bounds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_is_found_by_its_own_number_among_several() {
        let device = |id: &str, kind| Device {
            id: id.into(),
            kind,
            name: None,
            sensors: Vec::new(),
        };
        let first = device("luid_0x00000000_0x0000abcd_", Kind::Graphics);
        let second = device("luid_0x00000000_0x0000abce_", Kind::Graphics);
        let luid = "0x00000000_0x0000ABCD_phys_0";
        assert!(first.is_card(luid));
        assert!(!second.is_card(luid));
        assert!(!device(&first.id, Kind::Disk).is_card(luid));
    }

    #[test]
    fn a_clock_in_megahertz_and_in_hertz_is_the_same() {
        assert_eq!(hertz(600), hertz(600_000_000));
        assert_eq!(hertz(0), 0.0);
    }

    #[test]
    fn cores_are_not_added_to_their_package() {
        let values = |list: &[(&str, f64)]| -> Vec<_> {
            list.iter().map(|(n, v)| ((*n).to_owned(), *v)).collect()
        };
        let one = [
            ("RAPL_Package0_Core0_CORE", 3000.0),
            ("RAPL_Package0_PKG", 33_500.0),
            ("_Total", 0.0),
        ];
        assert_eq!(package_power(values(&one)), Some(33.5));
        assert_eq!(package_power(values(&[("_Total", 0.0)])), None);
    }

    #[test]
    fn this_computer_has_a_processor_clock_and_a_disk() {
        let mut monitor = Monitor::open().unwrap();
        let devices = monitor.sample(false);
        let cpu = &devices[0];
        assert!(cpu.name.is_some());
        let clock = cpu.sensors.iter().find(|s| s.0 == Sensor::Clock);
        assert!(clock.unwrap().1.is_some_and(|hz| hz > 1e8));
        assert!(devices.iter().any(|d| d.kind == Kind::Disk));
        let mut ids: Vec<_> = devices.iter().map(|d| &d.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), devices.len());
    }
}
