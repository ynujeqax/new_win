//! What a page needs before it is shown, so that it appears with everything in
//! place and does not fill up in front of the user.
use super::*;
use new_win::native::{foreground, shell};
use std::{
    collections::hash_map::Entry,
    sync::{Mutex, mpsc::RecvTimeoutError},
};

/// The time between the first two samples, as a rate needs two moments.
pub(super) const SPAN: Duration = Duration::from_millis(100);
/// The window comes without its numbers rather than later than this.
pub(super) const FIRST: Duration = Duration::from_millis(600);
/// The same for another page. The last one stays on the display meanwhile.
const NEXT: Duration = Duration::from_millis(150);
/// The same for a page that names who signed its files.
const SIGNED: Duration = Duration::from_millis(400);
/// How long a page keeps the numbers that it came with, at least.
const CALM: Duration = Duration::from_millis(400);

pub(in crate::workspace) type Look = (PathBuf, Option<shell::Icon>, version::Description);

/// The list of processes as it looks from the first moment.
pub(super) struct Opening {
    samples: [Result<Sample>; 2],
    looks: Vec<Look>,
}

/// Call from a worker.
pub(super) fn sample(monitor: &Mutex<Option<engines::Monitor>>) -> Result<Sample> {
    if scene::on() {
        return Ok(scene::processes());
    }
    let mut sample = counted()?;
    sample.graphics = engines::read(monitor);
    Ok(sample)
}

/// The processes without the load of the graphics. The ticks of the computer
/// belong to the same moment as theirs, and those counters take longer.
fn counted() -> Result<Sample> {
    if scene::on() {
        return Ok(scene::processes());
    }
    let (rows, mut system) = processes::read(|_| true)?;
    system.windows = foreground::windows();
    Ok(Sample {
        rows,
        system,
        at: Instant::now(),
        graphics: Default::default(),
    })
}

/// The same for the card of a widget, which asks for the graphics seldom and for
/// neither the windows nor the economy.
pub(in crate::workspace) fn plain(
    monitor: Option<&Mutex<Option<engines::Monitor>>>,
) -> Result<Sample> {
    if scene::on() {
        return Ok(scene::processes());
    }
    let (rows, system) = processes::read_plain()?;
    Ok(Sample {
        rows,
        system,
        at: Instant::now(),
        graphics: monitor.map(engines::read).unwrap_or_default(),
    })
}

/// The icon and the names that a program gives itself.
pub(in crate::workspace) fn look(files: &[PathBuf], side: i32) -> Vec<Look> {
    let icons = shell::file_icons(files, side);
    let about = |path: &PathBuf| {
        if scene::on() {
            scene::describe(path)
        } else {
            version::describe(path)
        }
    };
    let looks = icons.into_iter().map(|(path, icon)| {
        let about = about(&path);
        (path, icon, about)
    });
    looks.collect()
}

/// The first of the two moments, on its way while the window is still being made.
pub(super) struct Early(std::thread::JoinHandle<Result<Sample>>);

impl Early {
    pub(super) fn read() -> Option<Self> {
        let work = std::thread::Builder::new().spawn(counted);
        work.ok().map(Self)
    }
}

fn open(early: Option<Early>, monitor: &Mutex<Option<engines::Monitor>>, side: i32) -> Opening {
    let early = early.and_then(|early| early.0.join().ok());
    let first = early.unwrap_or_else(counted);
    let read = first.as_ref().map_or_else(|_| Instant::now(), |s| s.at);
    let images = first.iter().flat_map(|s| s.rows.iter());
    let files: std::collections::BTreeSet<_> = images.filter_map(|p| p.image.clone()).collect();
    let files: Vec<_> = files.into_iter().collect();
    let looks = std::thread::scope(|scope| {
        // Opens the counters, which measure from then on.
        scope.spawn(|| engines::read(monitor));
        let part = files.len().div_ceil(4).max(1);
        let jobs: Vec<_> = files
            .chunks(part)
            .map(|part| scope.spawn(move || look(part, side)))
            .collect();
        let found = jobs.into_iter().filter_map(|job| job.join().ok());
        found.flatten().collect()
    });
    std::thread::sleep(SPAN.saturating_sub(read.elapsed()));
    Opening {
        samples: [first, sample(monitor)],
        looks,
    }
}

impl Manager {
    /// Reads the list of processes while the window is still being built.
    pub(super) fn read_opening(&mut self, win: &Window, early: Option<Early>) {
        let (monitor, side) = (self.engines.clone(), win.px(18));
        let read = move || Reply::Opening(Box::new(open(early, &monitor, side)));
        self.reading = self.jobs.submit(read);
    }

    pub(super) fn opened(&mut self, win: &Window, found: Opening) {
        self.learn(found.looks);
        self.name_parts(win);
        let [first, second] = found.samples;
        if let Ok(first) = first {
            self.model.update(first);
        }
        self.receive(win, Reply::Processes(second));
    }

    /// Says which of the own processes is the window that somebody looks for.
    pub(super) fn name_parts(&mut self, win: &Window) {
        if cfg!(test) || scene::on() {
            return;
        }
        self.model.parts.clear();
        self.model.signs.clear();
        for (pid, part) in tasks::own_parts() {
            let name = match part {
                Surface::Bar => win.tr("Taskbar", "Панель завдань"),
                Surface::Files => win.tr("Files", "Провідник"),
                Surface::Manager => win.tr("Task Manager", "Диспетчер завдань"),
                Surface::Start => win.tr("Start", "Пуск"),
            };
            let Entry::Vacant(named) = self.model.parts.entry(pid) else {
                continue;
            };
            named.insert(name.into());
            if let Some(key) = self.icons.own(part, win.px(18)) {
                self.model.signs.insert(pid, key);
            }
        }
    }

    pub(super) fn learn(&mut self, looks: Vec<Look>) {
        for (path, icon, about) in looks {
            self.icons.receive(path.clone(), icon);
            if let Some(company) = about.company {
                self.model.companies.insert(path.clone(), company);
            }
            if let Some(name) = about.name {
                self.model.names.insert(path, name);
            }
        }
    }

    /// Whether the numbers of the open page are still on their way.
    fn waits(&self) -> bool {
        if let Some(page) = &self.properties {
            return page.waits();
        }
        if self.file_page {
            return self.inspecting;
        }
        let own = |section| self.sections.reads(section);
        let live = self.performance.reading;
        self.icons.loading
            || match self.sections.shown {
                None => self.reading,
                Some(Section::Performance) => live || self.sensors.reading || self.reading,
                Some(Section::Sensors) => self.sensors.reading,
                Some(Section::Network) => live || own(Section::Network),
                Some(Section::Storage) => live || self.activity.reading || own(Section::Storage),
                Some(Section::Startup) => {
                    own(Section::Startup)
                        || self.sections.launching()
                        || self.sections.publishers.wanting()
                }
                Some(section) => own(section),
            }
    }

    /// The page that was asked for appears complete.
    pub(super) fn arrive(&mut self, win: &Window) {
        let signed = self.sections.shown == Some(Section::Startup);
        self.settle(win, if signed { SIGNED } else { NEXT });
        self.arrived = Some(Instant::now());
    }

    /// A page that has just come is not read again by the next tick: its rows
    /// would change places before anybody has looked at them.
    pub(super) fn just_arrived(&self) -> bool {
        self.arrived.is_some_and(|at| at.elapsed() < CALM)
    }

    /// Takes the answers of the workers until the open page has its own.
    pub(super) fn settle(&mut self, win: &Window, limit: Duration) {
        let end = Instant::now() + limit;
        loop {
            if !self.waits() {
                // The services come with their publishers, and only then their
                // files are looked at.
                self.show_publishers(win);
                if !self.waits() {
                    return;
                }
            }
            match self
                .jobs
                .inbox
                .recv_timeout(end.saturating_duration_since(Instant::now()))
            {
                Ok(reply) => self.receive(win, reply),
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
            }
        }
        self.show_publishers(win);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_waits_for_its_own_answers_and_not_for_ever() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.open_section(&win, Section::Services);
        assert!(m.waits());
        m.settle(&win, Duration::from_secs(20));
        assert!(!m.waits());
        m.switch(&win, false);
        m.settle(&win, Duration::from_secs(20));
        // Nobody answers this one.
        m.reading = true;
        let start = Instant::now();
        m.settle(&win, Duration::from_millis(50));
        assert!(m.waits() && start.elapsed() < Duration::from_secs(5));
        Ok(())
    }

    #[test]
    fn a_page_that_has_just_come_keeps_its_numbers_for_a_moment() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.settings.data.refresh = 1;
        m.arrived = Some(Instant::now());
        m.event(&win, Event::Timer(TICK))?;
        assert!(!m.reading);
        m.arrived = Instant::now().checked_sub(CALM);
        m.event(&win, Event::Timer(TICK))?;
        assert!(m.reading);
        Ok(())
    }
}
