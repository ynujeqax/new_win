//! The widgets of the bar: load of the processor and of the graphics card,
//! memory in use and speed of the network. Nothing is measured until the user
//! chooses a value and beside a full screen program. A bar that hides itself
//! asks seldom, so that it comes back with its numbers. Only the bar of the
//! main display has them, so the counters are read once.
use super::*;
use crate::workspace::manager::{Feed, bits, size};
use new_win::{
    native::loads::{Loads as Values, Monitor, Wanted},
    tracking::Tracking,
};

/// Without an answer for so long the last value is no longer true.
const STALE: Duration = Duration::from_secs(5);
/// While the bar is hidden.
const SELDOM: Duration = Duration::from_secs(4);
/// Between the two moments of the first rate. A shorter time gives only noise.
const SPAN: Duration = Duration::from_millis(200);

pub(super) struct Answer {
    wanted: Wanted,
    monitor: Option<Monitor>,
    values: Values,
}

#[derive(Default)]
pub(super) struct Loads {
    wanted: Wanted,
    monitor: Option<Monitor>,
    busy: bool,
    asked: Option<Instant>,
    /// The last answer and its moment.
    known: Option<(Instant, Values)>,
    /// The history takes what is shown, if the user has chosen that.
    pub feed: Option<Feed>,
}

/// A file for pictures of a test build, such as `3 100 20.1 31.9 48.2 1.3`: two
/// loads, gigabytes in use and all of them, megabits that come and go.
fn made_up() -> Option<Values> {
    let file = std::env::var_os("NEW_WIN_TEST_LOADS").filter(|_| cfg!(feature = "test-profile"))?;
    let text = std::fs::read_to_string(file).ok()?;
    let mut numbers = text.split_whitespace().map(|word| word.parse::<f64>().ok());
    let mut next = |unit: f64| Some(numbers.next()?? * unit);
    Some(Values {
        cpu: next(1.0),
        gpu: next(1.0),
        memory: next(1024f64.powi(3)).zip(next(1024f64.powi(3))),
        network: next(125e3).zip(next(125e3)),
    })
}

fn measure(wanted: Wanted, known: Option<Monitor>) -> Answer {
    if let Some(values) = made_up() {
        return Answer {
            wanted,
            monitor: None,
            values,
        };
    }
    let mut monitor = known.unwrap_or_else(|| {
        // A rate needs two moments. This is the first one.
        let monitor = Monitor::new(wanted);
        std::thread::sleep(SPAN);
        monitor
    });
    let values = monitor.read();
    Answer {
        wanted,
        monitor: Some(monitor),
        values,
    }
}

pub(super) fn name(win: &Window, widget: Role) -> &'static str {
    match widget {
        Role::Gpu => win.tr("GPU load", "Навантаження GPU"),
        Role::Memory => win.tr("Memory in use", "Зайнята пам’ять"),
        Role::Traffic => win.tr("Network speed", "Швидкість мережі"),
        _ => win.tr("CPU load", "Навантаження CPU"),
    }
}

impl Loads {
    /// The text of the button and its full name.
    pub fn text(&self, win: &Window, role: Role) -> (String, String) {
        let share = |part: f64| win.percent(format_args!("{part:.0}"));
        let load = |part: f64| {
            let often = win.tr("updated every second", "оновлюється щосекунди");
            (share(part), format!("{} · {often}", share(part)))
        };
        let values = self.known.map(|k| k.1);
        let value = values.and_then(|v| match role {
            Role::Gpu => v.gpu.map(load),
            Role::Memory => v.memory.map(|(used, all)| {
                let part = share(100.0 * used / all);
                let of = win.tr("of", "із");
                let note = format!("{part} · {} {of} {}", size(win, used), size(win, all));
                (part, note)
            }),
            Role::Traffic => v.network.map(|(down, up)| {
                let speed = |bytes: f64| bits(win, bytes * 8.0);
                let (comes, goes) = (win.tr("receives", "приймає"), win.tr("sends", "надсилає"));
                let note = format!("{comes} {} · {goes} {}", speed(down), speed(up));
                (speed(down + up), note)
            }),
            _ => v.cpu.map(load),
        });
        let (label, note) = value.unwrap_or_else(|| {
            let why = match values {
                Some(_) => win.tr("Windows gives no value", "Windows не дає значення"),
                None => win.tr("measuring…", "вимірюю…"),
            };
            ("—".into(), why.into())
        });
        (label, format!("{} · {note}", name(win, role)))
    }

    /// Whether a new measurement is due. Forgets what is no longer true.
    fn due(&mut self, wanted: Wanted, hidden: bool, now: Instant) -> bool {
        if self.wanted != wanted {
            *self = Self {
                wanted,
                busy: self.busy,
                feed: self.feed.take(),
                ..Self::default()
            };
        }
        let passed = |at: Instant| now.saturating_duration_since(at);
        // A game or sleep. The average of that time is not the load now.
        if self.asked.is_some_and(|at| passed(at) > STALE) {
            self.monitor = None;
            self.known = None;
        }
        let pause = match hidden {
            true => SELDOM,
            false => Duration::from_secs(Tracking::default().refresh),
        };
        wanted != Wanted::default()
            && !self.busy
            // The timer of the bar is not exact.
            && self.asked.is_none_or(|at| passed(at) + Duration::from_millis(200) >= pause)
    }

    fn take(&mut self, answer: Answer, now: Instant) {
        self.busy = false;
        // Another choice was made in the meantime.
        if answer.wanted == self.wanted {
            self.monitor = answer.monitor;
            self.known = Some((now, answer.values));
            if let Some(feed) = &self.feed {
                let _ = feed.send(Some(answer.values));
            }
        }
    }
}

impl Bar {
    pub(super) fn poll_loads(&mut self, win: &Window) {
        let shown = |role| self.layout.find(role).is_some();
        let wanted = Wanted {
            cpu: shown(Role::Cpu),
            gpu: shown(Role::Gpu),
            memory: shown(Role::Memory),
            network: shown(Role::Traffic),
        };
        let now = Instant::now();
        let before = self.loads.known.is_some();
        if self.loads.due(wanted, self.hidden(), now) {
            self.loads.asked = Some(now);
            let monitor = self.loads.monitor.take();
            self.loads.busy = self
                .jobs
                .submit(move || Reply::Loads(measure(wanted, monitor)));
        }
        if before && self.loads.known.is_none() {
            self.draw_loads(win);
        }
    }

    pub(super) fn loads_ready(&mut self, win: &Window, answer: Answer) {
        self.loads.take(answer, Instant::now());
        self.draw_loads(win);
    }

    fn draw_loads(&mut self, win: &Window) {
        let mut changed = false;
        for role in Role::WIDGETS {
            // The name has the number too.
            if let Some(slot) = self.layout.find(role)
                && win.value(status::id(role)) != self.loads.text(win, role).1
            {
                self.system_button(win, &slot);
                changed = true;
            }
        }
        if changed {
            // It repeats the number of the button under the pointer.
            self.renew_hint(win);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: Wanted = Wanted {
        cpu: true,
        gpu: true,
        memory: false,
        network: false,
    };

    fn values(cpu: Option<f64>, gpu: Option<f64>) -> Values {
        Values {
            cpu,
            gpu,
            ..Default::default()
        }
    }

    fn answer(wanted: Wanted, values: Values) -> Answer {
        Answer {
            wanted,
            monitor: None,
            values,
        }
    }

    #[test]
    fn nothing_is_measured_until_chosen_and_an_old_value_is_not_kept() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let (feed, history) = channel();
        let mut loads = Loads {
            feed: Some(feed),
            ..Default::default()
        };
        let due = |loads: &mut Loads, wanted, now| loads.due(wanted, false, now);
        assert!(!due(&mut loads, Wanted::default(), start));
        let both = BOTH;
        assert!(due(&mut loads, both, start));
        let shown = values(Some(12.0), None);
        loads.take(answer(both, shown), start);
        assert_eq!(history.try_recv(), Ok(Some(shown)));
        (loads.busy, loads.asked) = (true, Some(start));
        assert!(
            !due(&mut loads, both, at(1500)),
            "one measurement at a time"
        );
        loads.take(answer(both, values(Some(32.0), None)), at(1500));
        assert!(!due(&mut loads, both, at(400)) && due(&mut loads, both, at(1000)));
        // A hidden bar asks seldom, but often enough to keep its numbers.
        assert!(!loads.due(both, true, at(3500)) && loads.due(both, true, at(4000)));
        assert!(loads.known.is_some());

        // The answer for the previous choice comes late.
        let gpu = Wanted { cpu: false, ..BOTH };
        assert!(due(&mut loads, gpu, at(1600)) && loads.known.is_none());
        loads.take(answer(both, values(Some(9.0), Some(9.0))), at(1700));
        assert!(loads.known.is_none());

        loads.asked = Some(at(1700));
        loads.take(answer(gpu, values(None, Some(73.0))), at(1800));
        assert!(loads.known.is_some());
        // A game has covered the bar for a minute.
        assert!(due(&mut loads, gpu, at(61_800)) && loads.known.is_none());
    }

    #[test]
    fn a_value_a_missing_value_and_the_first_moment_read_differently() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        win.test_language(new_win::start::settings::Language::Ukrainian);
        let _bar = Bar::build(&mut win, None, Writers::new())?;
        let mut loads = Loads::default();
        let text = |loads: &Loads, role| loads.text(&win, role);
        assert_eq!(text(&loads, Role::Cpu).0, "—");
        assert!(text(&loads, Role::Cpu).1.contains("вимірюю"));
        let gigabytes = |n: f64| n * 1024f64.powi(3);
        let shown = Values {
            memory: Some((gigabytes(20.1), gigabytes(32.0))),
            network: Some((6e6, 25e3)),
            ..values(Some(31.6), None)
        };
        loads.known = Some((Instant::now(), shown));
        let (label, name) = text(&loads, Role::Cpu);
        assert_eq!(label, "32\u{a0}%");
        assert_eq!(name, "Навантаження CPU · 32\u{a0}% · оновлюється щосекунди");
        let (label, name) = text(&loads, Role::Gpu);
        assert_eq!(label, "—");
        assert!(name.contains("не дає") && !name.contains('0'));
        let plain = |text: String| text.replace('\u{a0}', " ");
        let (label, name) = text(&loads, Role::Memory);
        assert_eq!(plain(label), "63 %");
        let whole = "Зайнята пам’ять · 63 % · 20,1 ГБ із 32 ГБ";
        assert_eq!(plain(name), whole);
        let (label, name) = text(&loads, Role::Traffic);
        assert_eq!(plain(label), "48,2 Мбіт/с");
        let whole = "Швидкість мережі · приймає 48 Мбіт/с · надсилає 200 кбіт/с";
        assert_eq!(plain(name), whole);
        Ok(())
    }

    #[test]
    fn every_widget_that_is_on_stands_on_the_bar() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        win.resize_hidden(1920, 48)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        let on = new_win::taskbar::Options {
            cpu: true,
            gpu: true,
            memory: true,
            network: true,
            ..Default::default()
        };
        win.test_bar_options(on);
        bar.layout(&win);
        for role in Role::WIDGETS {
            let slot = bar.layout.find(role).unwrap();
            assert!(win.value(status::id(role)).starts_with(name(&win, role)));
            assert!(slot.width > 50);
        }
        Ok(())
    }

    #[test]
    #[ignore = "reads the counters of this computer"]
    fn all_values_come_from_this_computer() {
        let all = Wanted {
            memory: true,
            network: true,
            ..BOTH
        };
        let started = Instant::now();
        let first = measure(all, None);
        println!("first {:?} in {:?}", first.values, started.elapsed());
        let mut monitor = first.monitor;
        for v in std::iter::once(first.values).chain((0..3).map(|_| {
            std::thread::sleep(Duration::from_secs(1));
            let started = Instant::now();
            let next = measure(all, monitor.take());
            println!("{:?} in {:?}", next.values, started.elapsed());
            monitor = next.monitor;
            next.values
        })) {
            assert!(v.cpu.is_some_and(|v| v <= 100.0) && v.gpu.is_some_and(|v| v <= 100.0));
            assert!(v.memory.is_some() && v.network.is_some());
        }
    }
}
