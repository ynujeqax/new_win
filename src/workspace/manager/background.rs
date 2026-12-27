//! Keeps the history while Task Manager is closed. The main bar carries this
//! thread. Only the holder of the lease records, so no moment counts twice, and
//! while Task Manager is open it alone changes the choices, the pause and the
//! records themselves.
//! The bar also gives the loads it shows. The mode for its widgets records only
//! those and measures nothing itself.
//! shortcut: the adaptive mode measures apart from the bar, join them when both
//! together cost too much.
use super::{history, performance::Resource, timeline};
use new_win::{
    load,
    native::{
        displays, foreground,
        loads::{Loads, Overview},
        tasks::{self, Surface},
    },
    tracking::{self, Background as Mode, Lease},
    usage::{self, Totals, Tracker},
};
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc::{RecvTimeoutError, Sender, channel},
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime},
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SHUTTINGDOWN};

/// The active program is looked up this often.
const TICK: Duration = Duration::from_secs(1);
/// Without anything to record only the dates of two files are read.
const IDLE: Duration = Duration::from_secs(5);
/// A longer pause between two ticks means sleep.
const GAP: Duration = Duration::from_secs(5);
const SAMPLE: Duration = Duration::from_secs(15);
/// Beside a full screen program. The history takes no longer readings.
const SELDOM: Duration = Duration::from_secs(50);
const SAVE: Duration = Duration::from_secs(300);

/// Without a load from the bar for so long its widgets are off or covered.
const SILENT: Duration = SAVE;

/// What the bar shows. None ends the thread.
pub(in crate::workspace) type Feed = Sender<Option<Loads>>;

pub(in crate::workspace) struct Background(Option<(Feed, JoinHandle<()>)>);

impl Background {
    pub(in crate::workspace) fn start(folder: PathBuf) -> Self {
        let (feed, news) = channel();
        let thread = std::thread::Builder::new()
            .name("new_win.history".into())
            .spawn(move || {
                let mut state = State::new(folder);
                let mut due = Instant::now() + state.pause();
                loop {
                    match news.recv_timeout(due.saturating_duration_since(Instant::now())) {
                        Ok(Some(loads)) => state.shown(loads, Instant::now()),
                        Err(RecvTimeoutError::Timeout) => {
                            let manager = tasks::own_window(Surface::Manager).is_some();
                            state.step(manager, Instant::now());
                            due = Instant::now() + state.pause();
                        }
                        Ok(None) | Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                state.close();
            });
        Self(thread.ok().map(|thread| (feed, thread)))
    }

    /// For the loads that the bar shows.
    pub(in crate::workspace) fn feed(&self) -> Option<Feed> {
        self.0.as_ref().map(|(feed, _)| feed.clone())
    }
}

impl Drop for Background {
    /// Waits for the last records to reach the disk.
    fn drop(&mut self) {
        if let Some((feed, thread)) = self.0.take() {
            let _ = feed.send(None);
            let _ = thread.join();
        }
    }
}

/// When the choices and the pause were last written.
type Stamp = [Option<SystemTime>; 2];

struct State {
    folder: PathBuf,
    /// The files that gave no reason to record.
    refused: Option<Stamp>,
    /// The last load from the bar.
    heard: Option<Instant>,
    session: Option<Session>,
}

impl State {
    fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            refused: None,
            heard: None,
            session: None,
        }
    }

    fn pause(&self) -> Duration {
        if self.session.is_some() { TICK } else { IDLE }
    }

    fn stamp(&self) -> Stamp {
        ["tracking.v1", "usage.v1"].map(|name| {
            let data = fs::metadata(self.folder.join(name));
            data.and_then(|d| d.modified()).ok()
        })
    }

    fn silent(&self, now: Instant) -> bool {
        self.heard
            .is_none_or(|at| now.saturating_duration_since(at) >= SILENT)
    }

    /// The bar shows a new load.
    fn shown(&mut self, loads: Loads, now: Instant) {
        if self.silent(now) {
            // This may be what the choice waits for.
            self.refused = None;
        }
        self.heard = Some(now);
        if let Some(session) = &mut self.session {
            session.shown(loads, now);
        }
    }

    fn step(&mut self, manager: bool, now: Instant) {
        let silent = self.silent(now);
        if manager {
            self.close();
        } else if let Some(session) = &mut self.session {
            session.tick(now);
            if silent && session.choice.background == Mode::Widgets {
                self.close();
            }
        } else {
            let stamp = self.stamp();
            if self.refused == Some(stamp) {
                return;
            }
            match Session::open(&self.folder, silent) {
                Ok(Some(session)) => self.session = Some(session),
                // Task Manager writes its last records.
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Ok(None) | Err(_) => self.refused = Some(stamp),
            }
        }
    }

    fn close(&mut self) {
        if let Some(mut session) = self.session.take() {
            session.sample(Instant::now());
            session.save();
        }
        self.refused = None;
    }
}

struct Session {
    choice: tracking::Tracking,
    computer: (load::Store, load::History),
    programs: (usage::Store, usage::History),
    focus: HashMap<PathBuf, Duration>,
    tracker: Tracker,
    monitor: Option<Overview>,
    /// The last load from the bar that was recorded.
    heard: Option<Instant>,
    ticked: Instant,
    sampled: Instant,
    saved: Instant,
    /// The last one to go, after the files are written.
    _lease: Lease,
}

impl Session {
    /// None when the user has turned this off or has paused the history, or
    /// when the choice is only the loads of the bar and it shows none.
    fn open(folder: &Path, silent: bool) -> io::Result<Option<Self>> {
        let mut choice = tracking::Store::new(folder.into()).load()?;
        let adaptive = choice.background == Mode::Adaptive;
        if choice.background == Mode::Off || !adaptive && silent {
            return Ok(None);
        }
        choice.programs &= adaptive;
        let lease = Lease::take(folder)?;
        let (computer, programs) = (
            load::Store::new(folder.into()),
            usage::Store::new(folder.into()),
        );
        // Without the old records nothing is recorded and nothing overwritten.
        let (loads, sums) = (computer.load()?, programs.load()?);
        if sums.paused {
            return Ok(None);
        }
        let now = Instant::now();
        let mut session = Self {
            choice,
            computer: (computer, loads),
            programs: (programs, sums),
            focus: HashMap::new(),
            tracker: Tracker::default(),
            monitor: adaptive.then(Overview::open),
            heard: None,
            ticked: now,
            sampled: now,
            saved: now,
            _lease: lease,
        };
        if choice.programs {
            let _ = history::measure(&mut session.tracker);
        }
        Ok(Some(session))
    }

    fn tick(&mut self, now: Instant) {
        let elapsed = now - self.ticked;
        self.ticked = now;
        if self.choice.programs
            && elapsed < GAP
            && let Some(program) = foreground::program()
        {
            *self.focus.entry(program).or_default() += elapsed;
        }
        if elapsed >= GAP {
            // The rates start again, so the pause gets no values.
            if let Some(monitor) = &mut self.monitor {
                monitor.read();
            }
            self.sampled = now;
        }
        let age = now - self.sampled;
        if age >= SAMPLE && (age >= SELDOM || !displays::filled()) {
            self.sample(now);
        }
        // The process may not see the end of a session.
        let leaving = unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) } != 0;
        if leaving || now - self.saved >= SAVE {
            if leaving {
                self.sample(now);
            }
            self.save();
        }
    }

    fn shown(&mut self, loads: Loads, now: Instant) {
        if self.choice.background != Mode::Widgets {
            return;
        }
        // The first value after a pause of the bar covers one refresh.
        let passed = self.heard.map(|at| now.saturating_duration_since(at));
        let passed = passed.filter(|&p| p < GAP).unwrap_or(TICK);
        self.heard = Some(now);
        let end = timeline::now();
        let values = Resource::ALL.map(|r| match r {
            Resource::Processor => loads.cpu,
            Resource::Graphics => loads.gpu,
            Resource::Memory => loads.memory.map(|(used, _)| used),
            // In bits, as its page has them.
            Resource::Network => loads.network.map(|(down, up)| (down + up) * 8.0),
            Resource::Disk => None,
        });
        let start = end - passed.as_secs_f64();
        self.computer.1.record(start, end, values);
    }

    fn sample(&mut self, now: Instant) {
        let seconds = (now - self.sampled).as_secs_f64();
        self.sampled = now;
        if let Some(monitor) = &mut self.monitor {
            let reading = monitor.read();
            let end = timeline::now();
            let values = Resource::ALL.map(|r| r.load(&reading));
            self.computer.1.record(end - seconds, end, values);
        }
        if !self.choice.programs {
            return;
        }
        let hour = usage::hour();
        for (program, totals) in history::measure(&mut self.tracker).unwrap_or_default() {
            self.programs.1.record(hour, &program, totals);
        }
        for (program, focus) in self.focus.drain() {
            let totals = Totals {
                focus,
                ..Default::default()
            };
            self.programs.1.record(hour, &program, totals);
        }
    }

    /// A failure is made up for by the next save.
    fn save(&mut self) {
        self.saved = Instant::now();
        self.computer.1.expire(timeline::now(), self.choice.days);
        let _ = self.computer.0.save(&self.computer.1);
        // Nothing about programs changes in the other mode.
        if self.choice.background == Mode::Adaptive {
            self.programs.1.expire(usage::hour(), self.choice.days);
            let _ = self.programs.0.save(&self.programs.1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::tracking::Tracking;

    #[test]
    fn only_one_side_records_and_only_what_the_user_chose() -> io::Result<()> {
        let folder = std::env::temp_dir().join(format!("new_win-history-{}", std::process::id()));
        let mut state = State::new(folder.clone());
        let choices = tracking::Store::new(folder.clone());
        choices.load()?;
        choices.save(&Tracking {
            background: Mode::Off,
            ..Default::default()
        })?;
        state.step(false, Instant::now());
        assert!(state.session.is_none(), "the user turned it off");
        // Without a choice of the user it is on.
        fs::remove_file(folder.join("tracking.v1"))?;
        // Task Manager has the lease a little longer than its window.
        let lease = Lease::take(&folder)?;
        state.step(false, Instant::now());
        assert!(state.session.is_none());
        drop(lease);
        state.step(false, Instant::now());
        assert!(Lease::take(&folder).is_err());

        let session = state.session.as_mut().unwrap();
        session.sample(session.sampled + Duration::from_secs(15));
        let demo = PathBuf::from(r"C:\demo.exe");
        session.focus.insert(demo.clone(), Duration::from_secs(7));
        // Task Manager opens. Everything is on the disk when the lease is free.
        state.step(true, Instant::now());
        assert!(state.session.is_none());
        let lease = Lease::take(&folder)?;
        assert!(!load::Store::new(folder.clone()).load()?.is_empty());
        let programs = usage::Store::new(folder.clone());
        let mut data = programs.load()?;
        let rows = data.totals(0..usage::hour() + 1);
        let row = rows.iter().find(|(p, _)| *p == demo).unwrap();
        assert_eq!(row.1.focus, Duration::from_secs(7));

        // A pause made there also counts here.
        data.paused = true;
        programs.save(&data)?;
        drop(lease);
        state.step(false, Instant::now());
        assert!(state.session.is_none() && state.refused.is_some());
        fs::remove_dir_all(folder)
    }

    #[test]
    fn without_sums_of_programs_only_the_computer_is_recorded() -> io::Result<()> {
        let folder = std::env::temp_dir().join(format!("new_win-private-{}", std::process::id()));
        let mut state = State::new(folder.clone());
        let choices = tracking::Store::new(folder.clone());
        choices.load()?;
        choices.save(&Tracking {
            programs: false,
            ..Default::default()
        })?;
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        // The second round is the next time that the user signs in.
        for round in [0, 100] {
            state.step(false, at(round));
            for n in 1..=20 {
                state.step(false, at(round + n));
            }
            let session = state.session.as_ref().unwrap();
            assert!(!session.choice.programs && session.focus.is_empty());
            state.close();
            state = State::new(folder.clone());
        }
        assert!(!choices.load()?.programs);
        assert!(!load::Store::new(folder.clone()).load()?.is_empty());
        let programs = usage::Store::new(folder.clone()).load()?;
        assert!(programs.is_empty());
        fs::remove_dir_all(folder)
    }

    #[test]
    fn the_mode_for_widgets_records_only_what_the_bar_shows() -> io::Result<()> {
        let folder = std::env::temp_dir().join(format!("new_win-widgets-{}", std::process::id()));
        let mut state = State::new(folder.clone());
        let choices = tracking::Store::new(folder.clone());
        choices.load()?;
        choices.save(&Tracking {
            background: Mode::Widgets,
            ..Default::default()
        })?;
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        state.step(false, start);
        assert!(state.session.is_none(), "no widgets, nothing to record");
        // The user turns the processor on. Its file has not changed.
        let shown = Loads {
            cpu: Some(40.0),
            network: Some((1000.0, 250.0)),
            ..Default::default()
        };
        state.shown(shown, at(1));
        state.step(false, at(2));
        let session = state.session.as_ref().unwrap();
        assert!(session.monitor.is_none() && !session.choice.programs);
        for n in 3..60 {
            state.shown(shown, at(n));
            state.step(false, at(n));
        }
        // The widget is off again.
        state.step(false, at(59 + SILENT.as_secs()));
        assert!(state.session.is_none());
        let data = load::Store::new(folder.clone()).load()?;
        for (n, resource) in Resource::ALL.into_iter().enumerate() {
            let line = data.line(load::Period::ALL[0], n, timeline::now());
            let any = !line.runs.is_empty();
            let on = matches!(resource, Resource::Processor | Resource::Network);
            assert_eq!(any, on, "{resource:?}");
        }
        let programs = usage::Store::new(folder.clone()).load()?;
        assert!(programs.is_empty());
        fs::remove_dir_all(folder)
    }
}
