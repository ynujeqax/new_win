//! Graphics load of every process, from the counters that Windows gives to
//! every user.
use super::performance::{self, Counter};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};
use windows::{
    Win32::{Foundation::ERROR_SUCCESS, System::Performance::*},
    core::{PCWSTR, w},
};

/// A longer pause is not averaged into one value.
const PAUSE: Duration = Duration::from_secs(6);

/// Percent of every engine that a process uses.
#[derive(Clone, Debug, Default)]
pub struct Load(HashMap<u32, BTreeMap<String, f64>>);

impl Load {
    /// Hundredths of a percent on the busiest engine. Processes add up on one
    /// engine, engines do not. None means that nothing was measured at all.
    pub fn of(&self, pids: impl IntoIterator<Item = u32>) -> Option<u32> {
        self.busiest(pids).map(|(load, _)| load)
    }

    /// The same with the kind of that engine, unless all of them are idle.
    pub fn busiest(&self, pids: impl IntoIterator<Item = u32>) -> Option<(u32, Option<&str>)> {
        if self.0.is_empty() {
            return None;
        }
        let mut engines: BTreeMap<&str, f64> = BTreeMap::new();
        for (engine, value) in pids.into_iter().filter_map(|p| self.0.get(&p)).flatten() {
            *engines.entry(engine).or_default() += value;
        }
        let (engine, top) = engines
            .into_iter()
            .filter(|(_, load)| *load > 0.0)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or_default();
        let load = (top.min(100.0) * 100.0).round() as u32;
        let kind = engine.split_once("_engtype_").map(|(_, kind)| kind);
        Some((load.max(u32::from(top > 0.0)), kind))
    }

    pub fn total(&self) -> Option<u32> {
        self.of(self.0.keys().copied())
    }

    /// "pid_4_luid_0x0_0xABCD_phys_0_eng_3_engtype_3D" is one process on one engine.
    pub fn from_counters(
        values: impl IntoIterator<Item = (String, f64)>,
        hardware: impl Fn(&str) -> bool,
    ) -> Self {
        let mut load = Self::default();
        for (name, value) in values {
            if let Some((pid, engine)) = name
                .strip_prefix("pid_")
                .and_then(|rest| rest.split_once("_luid_"))
                && let Ok(pid) = pid.parse()
                && let Some((adapter, _)) = engine.split_once("_phys_")
                && hardware(adapter)
            {
                let engines = load.0.entry(pid).or_default();
                *engines.entry(engine.to_owned()).or_default() += value;
            }
        }
        load
    }
}

pub struct Monitor {
    query: PDH_HQUERY,
    engines: Counter,
    at: Instant,
}

// A query has no thread affinity. The lock lets one worker use it at a time.
unsafe impl Send for Monitor {}

impl Drop for Monitor {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

impl Monitor {
    fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        let code = unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) };
        if code != ERROR_SUCCESS.0 {
            return None;
        }
        let mut engines = Counter::new(query, w!(r"\GPU Engine(*)\Utilization Percentage"));
        unsafe { PdhCollectQueryData(query) };
        engines.values();
        Some(Self {
            query,
            engines,
            at: Instant::now(),
        })
    }

    fn read(&mut self) -> Load {
        let paused = self.at.elapsed() > PAUSE;
        self.at = Instant::now();
        let code = unsafe { PdhCollectQueryData(self.query) };
        if code != ERROR_SUCCESS.0 || paused {
            return Load::default();
        }
        // The software renderer of Windows has counters too. Leave it out.
        let adapters = performance::adapters().ok();
        Load::from_counters(self.engines.values(), |id| {
            adapters
                .as_ref()
                .is_none_or(|known| known.keys().any(|k| k.eq_ignore_ascii_case(id)))
        })
    }
}

/// Call from a worker. The first call only starts the measurement.
pub fn read(monitor: &Mutex<Option<Monitor>>) -> Load {
    let mut slot = monitor.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(monitor) = slot.as_mut() {
        return monitor.read();
    }
    *slot = Monitor::open();
    Load::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processes_add_up_on_one_engine_and_engines_do_not() {
        let name = |pid, luid, engine| {
            let kind = ["3D", "Copy"][engine];
            format!("pid_{pid}_luid_0x0_{luid}_phys_0_eng_{engine}_engtype_{kind}")
        };
        let values = [
            (name(4, "0xA", 0), 30.0),
            (name(5, "0xA", 0), 20.0),
            (name(5, "0xA", 1), 45.0),
            (name(6, "0xA", 0), 0.001),
            (name(7, "0xB", 0), 90.0),
            ("damaged".into(), 90.0),
        ];
        let load = Load::from_counters(values, |id| id == "0x0_0xA");
        assert_eq!(load.of([4]), Some(3000));
        assert_eq!(load.of([5]), Some(4500));
        assert_eq!(load.of([4, 5]), Some(5000));
        assert_eq!(load.busiest([5]), Some((4500, Some("Copy"))));
        assert_eq!(load.busiest([4, 5]), Some((5000, Some("3D"))));
        assert_eq!(load.busiest([7]), Some((0, None)));
        // A trace of load is not a zero, a process without load is.
        assert_eq!(load.of([6]), Some(1));
        assert_eq!(load.of([7]), Some(0));
        assert_eq!(load.total(), Some(5000));
        assert_eq!(Load::default().of([4]), None);
    }

    #[test]
    fn the_first_reading_and_a_long_pause_have_no_values() {
        let slot = Mutex::new(None);
        assert!(read(&slot).0.is_empty());
        if let Some(monitor) = slot.lock().unwrap().as_mut() {
            monitor.at -= PAUSE + Duration::from_secs(1);
        }
        assert!(read(&slot).0.is_empty());
    }
}
