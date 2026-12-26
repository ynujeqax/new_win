//! Graphics load of every process, from the counters that Windows gives to
//! every user.
use super::{
    loads::Cards,
    performance::{self, Engine, Gpu, Values},
};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

/// A longer pause is not averaged into one value.
const PAUSE: Duration = Duration::from_secs(6);
/// The parts of a window ask in nearly the same moment, and Windows takes longer
/// for these counters than for all others together. So they share one answer.
const SAME: Duration = Duration::from_millis(500);
/// Values over a shorter time than this are noise. They and those after a pause
/// are not shared for so long.
const SPAN: Duration = Duration::from_millis(90);
const SOON: Duration = Duration::from_millis(20);

/// Percent of every engine that a process uses.
#[derive(Clone, Debug, Default)]
pub struct Load(HashMap<u32, BTreeMap<Arc<str>, f64>>);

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

    /// From names such as "pid_4_luid_0x0_0xABCD_phys_0_eng_3_engtype_3D".
    pub fn from_counters(values: impl IntoIterator<Item = (String, f64)>) -> Self {
        let values = values.into_iter();
        let values = values.map(|(name, value)| (Engine::read(&name), value));
        let values: Vec<_> = values.collect();
        Self::of_engines(values.iter().map(|(e, value)| (e, *value)), |_| true)
    }

    /// The software renderer of Windows has counters too. Leave it out.
    fn of_hardware(values: Vec<(&Option<Engine>, f64)>) -> Self {
        let adapters = performance::adapters().ok();
        Self::of_engines(values, |id| {
            adapters
                .as_ref()
                .is_none_or(|known| known.keys().any(|k| k.eq_ignore_ascii_case(id)))
        })
    }

    fn of_engines<'a>(
        values: impl IntoIterator<Item = (&'a Option<Engine>, f64)>,
        hardware: impl Fn(&str) -> bool,
    ) -> Self {
        let mut load = Self::default();
        for (engine, value) in values {
            if let Some(engine) = engine
                && let Some((adapter, _)) = engine.card().split_once("_phys_")
                && hardware(adapter)
            {
                let engines = load.0.entry(engine.pid).or_default();
                *engines.entry(engine.name.clone()).or_default() += value;
            }
        }
        load
    }
}

pub struct Monitor {
    cards: Cards,
    at: Instant,
    /// The time that the last values cover. Zero before the first ones.
    span: Duration,
}

/// One for all parts of a window. Whoever comes first opens it.
pub type Shared = Arc<Mutex<Option<Monitor>>>;

impl Monitor {
    fn open() -> Option<Self> {
        Some(Self {
            cards: Cards::open()?,
            at: Instant::now(),
            span: Duration::ZERO,
        })
    }

    /// Since the last reading, or the values of that one when it was just now.
    fn values(&mut self) -> Vec<(&Option<Engine>, f64)> {
        let age = self.at.elapsed();
        let good = (SPAN..=PAUSE).contains(&self.span);
        if age < if good { SAME } else { SOON } {
            return match self.span {
                Duration::ZERO => Vec::new(),
                _ => self.cards.shares(),
            };
        }
        self.at = Instant::now();
        self.span = Duration::ZERO;
        if !self.cards.refresh() {
            return Vec::new();
        }
        self.span = age;
        self.cards.shares()
    }

    fn load(&mut self) -> Load {
        let load = Load::of_hardware(self.values());
        if self.span > PAUSE {
            return Load::default();
        }
        load
    }
}

fn with<T: Default>(monitor: &Mutex<Option<Monitor>>, work: impl FnOnce(&mut Monitor) -> T) -> T {
    let mut slot = monitor.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(monitor) = slot.as_mut() {
        return work(monitor);
    }
    *slot = Monitor::open();
    T::default()
}

/// Call from a worker. The first call only starts the measurement.
pub fn read(monitor: &Mutex<Option<Monitor>>) -> Load {
    with(monitor, Monitor::load)
}

/// The same for the graphics cards, also over a longer pause. `dedicated` has
/// the own memory of each.
pub(super) fn cards(monitor: &Mutex<Option<Monitor>>, dedicated: &Values) -> Vec<Gpu> {
    let load = |monitor: &mut Monitor| Some(performance::gpus(monitor.values(), dedicated));
    let known = with(monitor, load);
    known.unwrap_or_else(|| performance::gpus(Vec::new(), dedicated))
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
        let values = values.map(|(name, value): (String, f64)| (Engine::read(&name), value));
        let values = values.iter().map(|(engine, value)| (engine, *value));
        let load = Load::of_engines(values, |id| id == "0x0_0xA");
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
        let slot: Mutex<Option<Monitor>> = Mutex::new(None);
        assert!(read(&slot).0.is_empty());
        if let Some(monitor) = slot.lock().unwrap().as_mut() {
            monitor.at -= PAUSE + Duration::from_secs(1);
        }
        assert!(read(&slot).0.is_empty());
    }

    #[test]
    fn the_parts_of_a_window_share_one_reading() {
        let slot: Mutex<Option<Monitor>> = Mutex::new(None);
        let at = || slot.lock().unwrap().as_ref().map(|m| (m.at, m.span));
        read(&slot);
        std::thread::sleep(SPAN + SOON);
        cards(&slot, &Values::new());
        let first = at();
        assert!(first.is_some_and(|(_, span)| span >= SPAN));
        let load = read(&slot);
        assert_eq!(at(), first);
        assert!(load.0.is_empty() || !cards(&slot, &Values::new()).is_empty());
        std::thread::sleep(SAME);
        read(&slot);
        assert_ne!(at(), first);
    }
}
