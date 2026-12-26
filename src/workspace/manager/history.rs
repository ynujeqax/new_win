//! App history: records while Task Manager is open and shows the sums. After the
//! window closes `background` can go on, never both at once.
use super::{sections::Section, settings::RETRY, *};
use crate::workspace::window::Menu;
use new_win::{
    load::Period,
    native::{clock, details, foreground, sessions, shell},
    tracking::Lease,
    usage::{self, History, Store, Totals, Tracker},
};
use std::{
    collections::HashMap,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const SAMPLE: Duration = Duration::from_secs(15);
/// How long the page says that a program is not running.
const NOTICE: Duration = Duration::from_secs(10);
const SAVE: Duration = Duration::from_secs(300);
/// A longer pause between two ticks means sleep or a stopped window.
const GAP: Duration = Duration::from_secs(5);
/// The bar gives the records back within a second or two.
const HANDOVER: Duration = Duration::from_secs(10);
const PERIODS: [u64; 3] = [24, 7 * 24, usage::DAYS * 24];

pub(super) struct Recorder {
    /// Missing in tests and when the folder is not known.
    store: Option<Store>,
    data: Option<History>,
    pub(super) error: Option<String>,
    focus: HashMap<PathBuf, Duration>,
    /// Away while a worker measures.
    tracker: Option<Tracker>,
    /// Off keeps only the load of the whole computer.
    pub(super) programs: bool,
    /// The sample on its way started before the history was cleared.
    discard: bool,
    /// A worker looks for the processes of the chosen program.
    finding: bool,
    /// The last chosen program that was not running, and when.
    stopped: Option<(PathBuf, Instant)>,
    ticked: Option<Instant>,
    sampled: Option<Instant>,
    saved: Instant,
    period: u64,
    pub(super) days: days::Board,
}

impl Default for Recorder {
    fn default() -> Self {
        Self {
            store: None,
            data: None,
            error: None,
            focus: HashMap::new(),
            tracker: Some(Tracker::default()),
            programs: true,
            discard: false,
            finding: false,
            stopped: None,
            ticked: None,
            sampled: None,
            saved: Instant::now(),
            period: usage::DAYS * 24,
            days: days::Board::default(),
        }
    }
}

pub(super) type Used = Vec<(PathBuf, Totals)>;
/// See `Shared::save_in`.
pub(super) type Kept = std::result::Result<bool, (io::Error, Option<u64>)>;

pub(super) fn unsaved(win: &Window, (error, since): (io::Error, Option<u64>)) -> String {
    use io::ErrorKind::*;
    let why = match error.kind() {
        StorageFull | QuotaExceeded => win.tr("the disk is full", "на диску немає місця").into(),
        PermissionDenied | ReadOnlyFilesystem => win
            .tr("the file cannot be written", "файл недоступний для запису")
            .into(),
        _ => win.why(&error),
    };
    let mut text = format!(
        "{}: {}. ",
        win.tr("The history is not saved", "Історію не записано"),
        why.trim_end_matches('.')
    );
    if let Some(at) = since.and_then(|at| clock::span(at, at, win.uk(), false)) {
        text += &format!("{} {at}. ", win.tr("Last saved:", "Останній запис:"));
    }
    text + win.tr(
        "Newer records are only in this window.",
        "Новіші дані є лише в цьому вікні.",
    )
}

/// Only the programs of this session. Other users have their own history.
fn own_programs() -> io::Result<Vec<details::Transfer>> {
    let session = sessions::of_process(std::process::id());
    let mut found = details::transfers()?;
    found.retain(|t| t.session == session);
    Ok(found)
}

pub(super) fn measure(tracker: &mut Tracker) -> io::Result<Used> {
    let found = own_programs()?;
    // Process start times count 100 ns from 1601.
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_or(0, |d| (d.as_nanos() / 100) as u64) + 116_444_736_000_000_000;
    Ok(tracker.sample(found, now))
}

/// The oldest process is first, it is usually the main one.
fn running(program: &Path) -> Result<Vec<Row>> {
    let session = sessions::of_process(std::process::id());
    let mut found = processes::snapshot()?;
    found.retain(|p| {
        p.started.is_some()
            && p.image.as_deref().is_some_and(|i| usage::same(i, program))
            && sessions::of_process(p.pid) == session
    });
    found.sort_by_key(|p| (p.started, p.pid));
    Ok(found.iter().map(|p| Row::sample(p, None)).collect())
}

/// Tells processes of one program apart: number, memory and start.
fn process_text(win: &Window, row: &Row) -> String {
    let mut text = format!("PID {}", row.pid.unwrap_or_default());
    if let Some(bytes) = row.memory {
        text += &format!("  ·  {}", rows::megabytes(bytes, win.uk()));
    }
    if let Some(Key::Process(_, started)) = row.key {
        // Process start times count 100 ns from 1601.
        let at = (started / 10_000_000).saturating_sub(11_644_473_600);
        if let Some(at) = clock::span(at, at, win.uk(), false) {
            text += &format!("  ·  {} {at}", win.tr("since", "з"));
        }
    }
    text
}

impl Recorder {
    pub(super) fn paused(&self) -> bool {
        self.data.as_ref().is_some_and(|d| d.paused)
    }

    /// False when the file could not be read.
    pub(super) fn known(&self) -> bool {
        self.data.is_some()
    }

    /// The sums are here but not in the file.
    fn unsaved(&self) -> bool {
        self.known() && self.error.is_some()
    }

    fn recording(&self) -> bool {
        self.known() && !self.paused() && self.programs
    }

    /// What the page says instead of rows.
    pub(super) fn nothing(&self, win: &Window) -> [&'static str; 3] {
        let title = win.tr("Nothing recorded yet", "Записів ще немає");
        let (title, note) = if !self.known() {
            (
                win.tr("The history cannot be read", "Історію не вдалося прочитати"),
                win.tr(
                    "Clear it in Settings to start again",
                    "Очистьте її в «Параметрах», щоб почати знову",
                ),
            )
        } else if self.recording() {
            (
                title,
                win.tr(
                    "Apps in use appear here within a minute",
                    "Програми, з якими ви працюєте, з’являться тут за хвилину",
                ),
            )
        } else {
            (
                title,
                win.tr(
                    "Recording is off. Turn it on in Settings.",
                    "Запис вимкнено. Увімкніть його в «Параметрах».",
                ),
            )
        };
        [Section::History.mark(), title, note]
    }

    /// The period of the page on the Performance page.
    pub(super) fn span(&self) -> Period {
        match self.period {
            24 => Period::Day,
            168 => Period::Week,
            _ => Period::Month,
        }
    }

    /// The time of the oldest record.
    pub(super) fn since(&self) -> Option<u64> {
        Some(self.data.as_ref()?.first()? * 3600)
    }

    /// The sums of the last hours and the first of them that has any.
    pub(super) fn sums(&self, hours: u64) -> Option<(Used, Option<u64>)> {
        let data = self.data.as_ref()?;
        let end = usage::hour() + 1;
        let start = end.saturating_sub(hours);
        let first = data.first().map(|first| first.max(start));
        Some((data.totals(start..end), first))
    }

    /// The sums of the hours from `first` until `end`.
    pub(super) fn between(&self, first: u64, end: u64) -> Used {
        let data = self.data.as_ref();
        data.map_or_else(Vec::new, |data| data.totals(first..end))
    }

    pub(super) fn size(&self) -> u64 {
        self.store.as_ref().map_or(0, Store::size)
    }

    pub(super) fn expire(&mut self, hour: u64, days: u64) {
        if let Some(data) = &mut self.data {
            data.expire(hour, days);
        }
    }

    fn record(&mut self, used: Used) {
        let Some(data) = &mut self.data else {
            return;
        };
        let hour = usage::hour();
        for (program, totals) in used {
            data.record(hour, &program, totals);
        }
        for (program, focus) in self.focus.drain() {
            let totals = Totals {
                focus,
                ..Default::default()
            };
            data.record(hour, &program, totals);
        }
    }
}

impl Recorder {
    /// Waits for the disk, because nothing comes after this.
    pub(super) fn keep(&mut self) {
        let Some(store) = self.store.clone() else {
            return;
        };
        if self.recording() {
            let used = self.tracker.as_mut().map(measure);
            self.record(used.and_then(io::Result::ok).unwrap_or_default());
        }
        // Without recording old sums may still have expired.
        if let Some(data) = &self.data {
            // The window is gone, there is nobody left to tell.
            let _ = store.save(data);
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.keep();
    }
}

/// For example "37 h 42 min". Hours are not turned into days.
pub(super) fn duration(win: &Window, time: Duration) -> String {
    let minutes = time.as_secs() / 60;
    let (h, min) = (win.tr("h", "год"), win.tr("min", "хв"));
    match (minutes / 60, minutes % 60) {
        (0, 0) if time.is_zero() => "0".into(),
        (0, 0) => format!("< 1 {min}"),
        (0, m) => format!("{m} {min}"),
        (hours, m) => format!("{hours} {h} {m:02} {min}"),
    }
}

fn period(win: &Window, hours: u64) -> &'static str {
    match hours {
        24 => win.tr("Last 24 hours", "24 години"),
        168 => win.tr("Last 7 days", "7 днів"),
        _ => win.tr("Last 30 days", "30 днів"),
    }
}

impl Manager {
    pub(super) fn start_history(&mut self, win: &Window) {
        if cfg!(test) {
            self.history.data = Some(History::default());
            self.start_timeline(win);
            return;
        }
        let folder = match shell::data_dir() {
            Ok(folder) => folder,
            Err(error) => {
                self.history.error = Some(error.message());
                self.start_timeline(win);
                return;
            }
        };
        let store = Store::new(folder.clone());
        self.history.store = Some(store.clone());
        let load = move || {
            // Held until this process is gone, also past the last save.
            std::mem::forget(Lease::wait(&folder, HANDOVER)?);
            if scene::on() {
                return Ok(scene::history());
            }
            store.load()
        };
        if !self.jobs.submit(move || Reply::History(load())) {
            self.history.error = Some(
                win.tr(
                    "Could not read the history.",
                    "Не вдалося прочитати історію.",
                )
                .into(),
            );
        }
    }

    pub(super) fn history_loaded(&mut self, win: &Window, data: io::Result<History>) {
        match data {
            Ok(data) => {
                self.history.data = Some(data);
                self.history.error = None;
                self.expire_records();
            }
            // Without the old sums nothing is recorded and nothing overwritten.
            Err(error) => self.history.error = Some(win.why(&error)),
        }
        // The graphs have the same owner, so they wait for it too.
        self.start_timeline(win);
        self.show_history(win);
        self.show_settings(win);
    }

    pub(super) fn tick_history(&mut self) {
        let now = Instant::now();
        let h = &mut self.history;
        let last = h.ticked.replace(now);
        if !h.recording() {
            return;
        }
        if let Some(elapsed) = last.map(|t| now - t).filter(|t| *t < GAP)
            && let Some(program) = foreground::program()
        {
            *h.focus.entry(program).or_default() += elapsed;
        }
        if h.sampled.is_some_and(|t| now - t < SAMPLE) {
            return;
        }
        let Some(mut tracker) = h.tracker.take() else {
            return;
        };
        h.sampled = Some(now);
        let started = self.jobs.submit(move || {
            let used = measure(&mut tracker);
            Reply::Used(tracker, used)
        });
        if !started {
            self.history.tracker = Some(Tracker::default());
        }
    }

    pub(super) fn history_used(&mut self, win: &Window, tracker: Tracker, used: io::Result<Used>) {
        let h = &mut self.history;
        if std::mem::take(&mut h.discard) {
            h.tracker = Some(Tracker::default());
            return;
        }
        h.tracker = Some(tracker);
        h.record(used.unwrap_or_default());
        if h.saved.elapsed() >= SAVE {
            self.save_history();
        }
        // A paused page keeps what it shows.
        if self.settings.data.refresh > 0 {
            self.show_history(win);
        }
    }

    /// False when nothing was started. The next save makes up for it.
    pub(super) fn save_history(&mut self) -> bool {
        let h = &mut self.history;
        h.saved = Instant::now();
        let (Some(store), Some(data)) = (h.store.clone(), h.data.clone()) else {
            return false;
        };
        let turn = store.turn();
        self.jobs
            .submit(move || Reply::HistorySaved(store.save_in(turn, &data)))
    }

    /// Only what was not saved, once for each press.
    pub(super) fn retry_saving(&mut self, win: &Window) {
        let note = win.tr("Saving the history again…", "Повторний запис історії…");
        if self.history.unsaved() && self.save_history() {
            self.history.error = Some(note.into());
        }
        if self.timeline.unsaved() && self.store_timeline() {
            self.timeline.error = Some(note.into());
        }
        self.show_history(win);
        if self.sections.shown == Some(Section::Performance) {
            self.render_performance(win);
        }
        self.show_settings(win);
    }

    /// The page shows only what is not saved of its own.
    pub(super) fn retry_offered(&self) -> bool {
        match self.sections.shown {
            Some(Section::History) => self.history.unsaved(),
            Some(Section::Performance) => self.timeline.period.is_some() && self.timeline.unsaved(),
            Some(Section::Settings) => self.history.unsaved() || self.timeline.unsaved(),
            _ => false,
        }
    }

    /// The button comes and goes with the failure.
    pub(super) fn show_retry(&mut self, win: &Window) {
        let Some(section) = self.sections.shown else {
            return;
        };
        if self.retry_offered() == win.placed(RETRY).is_some() {
            return;
        }
        // Keyboard focus must not stay on a command that just went away.
        if win.focused() == RETRY {
            win.focus(self.section_content(win, section));
        }
        self.layout(win);
    }

    pub(super) fn history_saved(&mut self, win: &Window, result: Kept) {
        if let Ok(false) = result {
            return;
        }
        self.history.error = result.err().map(|e| unsaved(win, e));
        self.show_retry(win);
        self.show_history(win);
        self.show_settings(win);
    }

    pub(super) fn show_history(&mut self, win: &Window) {
        if self.sections.shown == Some(Section::History) {
            self.read_section(win, Section::History);
        }
        // The panel of the Performance page has the same sums and names.
        self.refresh_side(win);
    }

    /// Opens the page with this program chosen and at least so many hours.
    pub(super) fn show_program(&mut self, win: &Window, program: &Path, hours: u64) {
        let period = PERIODS.into_iter().find(|&period| period >= hours);
        self.history.period = period.unwrap_or(usage::DAYS * 24);
        self.open_section(win, Section::History);
        // An old query would hide it.
        win.text(SEARCH, "");
        self.filter_changed(win);
        self.choose_line(win, Section::History, program.display().to_string());
    }

    /// The name that a program gives itself, or the one of its file.
    pub(super) fn program_name(&self, program: &Path) -> String {
        days::name(&self.model.names, program)
    }

    /// Leads from a program to the properties of its process.
    pub(super) fn find_program(&mut self, win: &Window) {
        let Some(program) = self.chosen_program().filter(|_| !self.history.finding) else {
            return;
        };
        self.history.finding = self.jobs.submit(move || {
            let found = running(&program);
            Reply::Running(program, found)
        });
        if !self.history.finding {
            let note = win.tr(
                "Could not look for its processes.",
                "Не вдалося знайти процеси програми.",
            );
            foot::say(win, note);
        }
    }

    pub(super) fn program_found(
        &mut self,
        win: &Window,
        program: PathBuf,
        found: Result<Vec<Row>>,
    ) {
        self.history.finding = false;
        let list = Section::History.list();
        // The user may have gone on to something else.
        let left = ![0, list].contains(&win.focused());
        if left || self.chosen_program().as_ref() != Some(&program) {
            return;
        }
        let mut rows = match found {
            Ok(rows) => rows,
            Err(error) => {
                let note = win.tr(
                    "Could not look for its processes.",
                    "Не вдалося знайти процеси програми.",
                );
                return foot::say(win, &format!("{note} {}", error.message()));
            }
        };
        let n = match rows.len() {
            0 => {
                self.history.stopped = Some((program, Instant::now()));
                return self.section_detail(win, Section::History);
            }
            1 => 0,
            _ => {
                let mut menu = Menu::default();
                menu.title(win.tr("Properties of a process", "Властивості процесу"));
                for (n, row) in rows.iter().enumerate() {
                    menu.option(n as u16 + 1, &process_text(win, row), false, true);
                }
                let Some(at) = win.row_anchor(list, win.selection(list)) else {
                    return;
                };
                match menu.at(win, at) {
                    Ok(0) => return,
                    Ok(id) => usize::from(id) - 1,
                    Err(error) => return win.error(&error.message()),
                }
            }
        };
        self.sections.shown = None;
        self.show_properties(win, rows.swap_remove(n), None);
        if let Some(page) = &mut self.properties {
            page.section = Some(Section::History);
        }
    }

    /// Programs with their sums in the time that the chart shows or has chosen.
    pub(super) fn history_rows(&mut self) -> Option<Used> {
        let h = &mut self.history;
        let data = h.data.as_ref()?;
        h.days.count(data, usage::hour(), h.period);
        Some(data.totals(h.days.hours()))
    }

    /// The first day with records, also outside the period.
    pub(super) fn history_since(&self, uk: bool) -> Option<String> {
        let first = self.history.data.as_ref()?.first()?;
        let moment = clock::moment(first * 3600, uk)?;
        Some(moment.split_once(", ")?.0.to_owned())
    }

    pub(super) fn history_cells(win: &Window, t: &Totals) -> [(String, u64); 4] {
        let time = |t: Duration| (duration(win, t), t.as_millis() as u64);
        let size = |n: u64| (performance::size(win, n as f64), n);
        [
            time(t.focus),
            time(t.processor),
            size(t.read),
            size(t.written),
        ]
    }

    /// An unreadable file can only be cleared.
    pub(super) fn history_clearable(&self) -> bool {
        let h = &self.history;
        match &h.data {
            Some(data) => !data.is_empty(),
            None => h.error.is_some(),
        }
    }

    /// The period, and the page that pauses and clears the records.
    pub(super) fn history_labels(&self, win: &Window) -> Vec<(&'static str, String, bool)> {
        let settings = win.tr("History settings", "Параметри історії");
        vec![
            (
                "\u{e70d}",
                period(win, self.history.period).into(),
                self.history.data.is_some(),
            ),
            ("\u{e9e9}", settings.into(), true),
        ]
    }

    /// Why there are no new records, or the path that its column has no room for.
    pub(super) fn history_note(&self, win: &Window) -> Option<String> {
        if let Some((program, at)) = &self.history.stopped
            && at.elapsed() < NOTICE
            && self.chosen_program().as_ref() == Some(program)
        {
            let note = win.tr(
                "This program is not running now.",
                "Ця програма зараз не працює.",
            );
            return Some(note.into());
        }
        if let Some(error) = &self.history.error {
            return Some(error.clone());
        }
        if self.history.paused() {
            let note = win.tr(
                "Recording is off in Settings.",
                "Запис вимкнено в розділі «Параметри».",
            );
            return Some(note.into());
        }
        if !self.history.programs {
            let note = win.tr(
                "App history is off in Settings.",
                "Історію програм вимкнено в розділі «Параметри».",
            );
            return Some(note.into());
        }
        let program = self.chosen_program()?;
        let hidden = Section::History.widths(win.area(640).width).last() == Some(&0);
        hidden.then(|| program.to_string_lossy().into_owned())
    }

    pub(super) fn history_action(&mut self, win: &Window, n: usize, button: u16) {
        match n {
            0 => {
                let mut menu = Menu::default();
                for (n, hours) in PERIODS.into_iter().enumerate() {
                    let checked = hours == self.history.period;
                    menu.option(n as u16 + 1, period(win, hours), checked, true);
                }
                match menu.show(win, button) {
                    Ok(0) => return,
                    Ok(n) => {
                        self.history.period = PERIODS[usize::from(n) - 1];
                        self.history.days.forget();
                    }
                    Err(error) => return win.error(&error.message()),
                }
                self.layout(win);
            }
            _ => return self.open_section(win, Section::Settings),
        }
        self.show_history(win);
    }

    pub(super) fn toggle_recording(&mut self) {
        let Some(data) = &mut self.history.data else {
            return;
        };
        data.paused = !data.paused;
        self.restart_recorder();
        self.save_history();
    }

    /// What runs during a pause is not made up for afterwards.
    pub(super) fn restart_recorder(&mut self) {
        self.history.focus.clear();
        self.history.discard = self.history.tracker.is_none();
        if !self.history.discard {
            self.history.tracker = Some(Tracker::default());
        }
        self.history.sampled = None;
    }

    pub(super) fn erase_history(&mut self) -> io::Result<()> {
        let empty = History::new(self.history.paused());
        let data = match &self.history.store {
            Some(store) => store.clear(empty)?,
            None => empty,
        };
        self.history.data = Some(data);
        self.history.error = None;
        self.restart_recorder();
        Ok(())
    }

    pub(super) fn clear_history(&mut self, win: &Window) {
        let text = win.tr(
            "Clear the app history?\n\nThe sums of all programs for all periods will be deleted from this PC. This cannot be undone.",
            "Очистити історію програм?\n\nПідсумки всіх програм за всі періоди буде видалено з цього ПК. Скасувати це неможливо.",
        );
        if !win.confirm_action(text, win.tr("Clear", "Очистити"), true) {
            return;
        }
        if let Err(error) = self.erase_history() {
            let note = win.tr(
                "Could not clear the history.",
                "Не вдалося очистити історію.",
            );
            win.error(&format!("{note}\n\n{}", win.why(&error)));
        }
    }
}

#[cfg(test)]
impl Recorder {
    /// So many seconds in front, and a minute of the processor.
    pub(super) fn test_record(&mut self, hour: u64, focus: u64) {
        let totals = Totals {
            focus: Duration::from_secs(focus),
            processor: Duration::from_secs(60),
            ..Default::default()
        };
        let data = self.data.as_mut().unwrap();
        data.record(hour, std::path::Path::new(r"C:\demo.exe"), totals);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn used(seconds: u64) -> Used {
        let totals = Totals {
            focus: Duration::from_secs(seconds),
            ..Default::default()
        };
        vec![(PathBuf::from(r"C:\demo.exe"), totals)]
    }

    #[test]
    fn programs_of_another_session_are_left_out() -> io::Result<()> {
        // Services run in a session of their own.
        let all = details::transfers()?.len();
        let own = own_programs()?;
        assert!(own.iter().any(|t| t.pid == std::process::id()));
        assert!(own.len() < all && own.iter().all(|t| t.pid > 4));
        Ok(())
    }

    #[test]
    fn times_are_rounded_down_and_small_ones_stay_visible() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        for (seconds, text) in [
            (0, "0"),
            (59, "< 1 min"),
            (3599, "59 min"),
            (3600, "1 h 00 min"),
            (135_720, "37 h 42 min"),
        ] {
            assert_eq!(duration(&win, Duration::from_secs(seconds)), text);
        }
        Ok(())
    }

    #[test]
    fn samples_appear_on_the_page_and_a_pause_drops_the_one_on_its_way() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(win.px(1584), win.px(960))?;
        m.open_section(&win, Section::History);
        let count = |m: &mut Manager| m.history_rows().unwrap().len();
        assert_eq!(count(&mut m), 0);
        m.history.tracker = None;
        m.history_used(&win, Tracker::default(), Ok(used(90)));
        assert_eq!(
            (count(&mut m), win.selection(Section::History.list())),
            (1, None)
        );
        // The next sample is still being measured when recording is paused.
        m.history.tracker = None;
        m.toggle_recording();
        assert!(m.history.paused());
        m.history_used(&win, Tracker::default(), Ok(used(90)));
        m.toggle_recording();
        let rows = m.history_rows().unwrap();
        assert_eq!(rows[0].1.focus, Duration::from_secs(90));
        // A question that was not confirmed changes nothing.
        m.clear_history(&win);
        assert_eq!(count(&mut m), 1);
        Ok(())
    }

    #[test]
    fn the_link_leads_to_the_graphs_of_the_same_period() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        for (hours, period) in PERIODS.into_iter().zip(&Period::ALL[1..]) {
            m.open_section(&win, Section::History);
            m.history.period = hours;
            m.event(&win, Event::Button(settings::LINK))?;
            assert_eq!(m.sections.shown, Some(Section::Performance));
            assert_eq!(m.timeline.period, Some(*period));
        }
        Ok(())
    }

    #[test]
    fn a_failed_save_stays_visible_until_one_succeeds() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        let full = || io::Error::from(io::ErrorKind::StorageFull);
        for (width, height) in [(1584, 960), (900, 640), (640, 420)] {
            win.resize_hidden(width, height)?;
            m.open_section(&win, Section::History);
            m.history_used(&win, Tracker::default(), Ok(used(90)));
            assert!(win.placed(RETRY).is_none());
            m.history_saved(&win, Err((full(), Some(1_700_000_000))));
            let note = win.value(DETAIL);
            assert!(note.starts_with("The history is not saved: the disk is full. Last saved: "));
            let ([x, _, w, _], retry) = (win.placed(DETAIL).unwrap(), win.placed(RETRY).unwrap());
            assert!(x + w <= retry[0] && retry[0] + retry[2] <= width);
            // Only the page with the failure and the settings speak of it.
            m.open_section(&win, Section::Performance);
            m.show_period(&win, new_win::load::Period::ALL.into_iter().next());
            assert!(win.placed(RETRY).is_none());
            m.timeline_saved(&win, Err((full(), None)));
            assert!(win.placed(RETRY).is_some() && !win.value(DETAIL).contains("Last saved"));
            m.open_section(&win, Section::Settings);
            assert!(win.placed(RETRY).is_some());
            // Nothing can be written here, so the failure stays.
            m.event(&win, Event::Button(RETRY))?;
            assert!(win.value(DETAIL).contains("the disk is full"));
            // A late save that was left out knows nothing of the newer one.
            m.history_saved(&win, Ok(false));
            m.timeline_saved(&win, Ok(false));
            assert!(m.history.unsaved() && m.timeline.unsaved());
            m.history_saved(&win, Ok(true));
            assert!(win.placed(RETRY).is_some());
            win.focus(RETRY);
            m.timeline_saved(&win, Ok(true));
            assert!(win.placed(RETRY).is_none() && win.focused() != RETRY);
            assert!(win.value(DETAIL).starts_with("new_win version "));
            assert_eq!(m.history_rows().unwrap().len(), 1);
        }
        Ok(())
    }

    #[test]
    fn a_history_that_cannot_be_read_is_never_recorded_over() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.history.data = None;
        m.history_loaded(&win, Err(io::ErrorKind::InvalidData.into()));
        m.tick_history();
        m.history_used(&win, Tracker::default(), Ok(used(90)));
        assert!(m.history.data.is_none() && m.history.error.is_some());
        assert!(!m.history_labels(&win)[0].2 && m.history_clearable());
        Ok(())
    }
}
