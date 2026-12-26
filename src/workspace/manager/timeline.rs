//! The longer periods of the Performance page. Readings are kept while Task
//! Manager is open, one every 15 seconds when another page is shown, and after
//! that by `background`. Pausing the app history pauses this as well.
use super::{sections::Section, *};
use crate::{
    theme::{size, track, track_width},
    workspace::{
        chrome::Face,
        controls::{Button, chart::Gap},
        window::Menu,
    },
};
use new_win::{
    load::{History, Line, METRICS, Period, Store},
    native::{
        absence::{self, Absence, Kind},
        clock, shell,
    },
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SAMPLE: Duration = Duration::from_secs(15);
/// The periods side by side.
const PERIODS: [i32; 5] = [57; 5];
const SAVE: Duration = Duration::from_secs(300);
/// How often the open page asks Windows again when the computer was off. It
/// could have slept since.
const LOOK: Duration = Duration::from_secs(300);

pub(super) fn periods_width() -> i32 {
    track_width(&PERIODS)
}

pub(super) struct Timeline {
    /// Missing in tests and when the folder is not known.
    store: Option<Store>,
    data: Option<History>,
    pub(super) error: Option<String>,
    saved: Instant,
    /// None shows the last minute.
    pub(super) period: Option<Period>,
    away: Vec<Absence>,
    /// When that was read.
    looked: Option<Instant>,
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            store: None,
            data: None,
            error: None,
            saved: Instant::now(),
            away: Vec::new(),
            looked: None,
            period: None,
        }
    }
}

impl Timeline {
    pub(super) fn keep(&self) {
        if let (Some(store), Some(data)) = (&self.store, &self.data) {
            // The window is gone, there is nobody left to tell.
            let _ = store.save(data);
        }
    }
}

impl Drop for Timeline {
    fn drop(&mut self) {
        self.keep();
    }
}

pub(super) fn now() -> f64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0.0, |d| d.as_secs_f64())
}

fn title(win: &Window, period: Option<Period>) -> &'static str {
    match period {
        None => win.tr("Last 60 seconds", "Останні 60 секунд"),
        Some(Period::Hour) => win.tr("Last hour", "Остання година"),
        Some(Period::Day) => win.tr("Last 24 hours", "Останні 24 години"),
        Some(Period::Week) => win.tr("Last 7 days", "Останні 7 днів"),
        Some(Period::Month) => win.tr("Last 30 days", "Останні 30 днів"),
    }
}

/// The last minute comes first.
pub(super) fn periods() -> impl Iterator<Item = Option<Period>> {
    [None].into_iter().chain(Period::ALL.map(Some))
}

/// The two ends of the time axis.
pub(super) fn ends(win: &Window, period: Period) -> [String; 2] {
    let now = now() as u64;
    [now.saturating_sub(period.span()), now].map(|at| {
        let text = match period {
            Period::Day => clock::span(at, at, win.uk(), false),
            _ => clock::mark(at, win.uk(), period != Period::Hour),
        };
        text.unwrap_or_default()
    })
}

/// The times at the lines between the two ends of the time axis.
pub(super) fn marks(win: &Window, period: Period) -> Vec<String> {
    let count = [6_u64, 8, 7, 6][period as usize];
    let days = matches!(period, Period::Week | Period::Month);
    let name = |n| {
        let away = period.span() * (count - n) / count;
        let at = (now() as u64).saturating_sub(away);
        let name = clock::mark(at, win.uk(), days).unwrap_or_default();
        // The ends name the month of a week.
        match name.split_once(' ') {
            Some((day, _)) if period == Period::Week => day.into(),
            _ => name,
        }
    };
    (1..count).map(name).collect()
}

/// The sign and the name of a time without records. Most of it has to have the
/// reason: a part of a chart begins a little before and the user signs in later.
fn reason(win: &Window, away: &[Absence], from: f64, to: f64) -> (&'static str, &'static str) {
    let share = |kind| {
        let same = away.iter().filter(|a| a.kind == kind);
        let common = same.map(|a| (a.to.min(to) - a.from.max(from)).max(0.0));
        common.sum::<f64>() / (to - from)
    };
    let (off, asleep) = (share(Kind::Off), share(Kind::Asleep));
    if off + asleep < 0.8 {
        ("", win.tr("No records", "Записів немає"))
    } else if off >= asleep {
        ("\u{e708}", win.tr("PC off", "ПК вимкнено"))
    } else {
        ("\u{e708}", win.tr("Sleep", "Сон"))
    }
}

/// The times without records. The first and the last part of a period can be
/// shorter than the others and are no gaps.
pub(super) fn gaps(
    win: &Window,
    period: Period,
    runs: &[Vec<(f64, f64)>],
    (now, away): (f64, &[Absence]),
) -> Vec<Gap> {
    let span = period.span() as f64;
    let least = period.step() as f64 / span * 0.99;
    let ends = |run: &Vec<(f64, f64)>| Some((run.first()?.0, run.last()?.0));
    let mut from = 0.0;
    let mut gaps = Vec::new();
    for (start, end) in runs.iter().filter_map(ends).chain([(1.0, 1.0)]) {
        if start - from >= least {
            let at = |x: f64| now - span * (1.0 - x);
            let (mark, name) = reason(win, away, at(from), at(start));
            gaps.push(Gap {
                from: from as f32,
                to: start as f32,
                mark,
                name,
                length: history::duration(win, Duration::from_secs_f64((start - from) * span)),
            });
        }
        from = end;
    }
    gaps
}

impl Timeline {
    pub(super) fn gaps(&self, win: &Window, period: Period, runs: &[Vec<(f64, f64)>]) -> Vec<Gap> {
        gaps(win, period, runs, (now(), &self.away))
    }

    pub(super) fn line(&self, period: Period, metric: usize) -> Line {
        let data = self.data.as_ref();
        data.map_or_else(Line::default, |d| d.line(period, metric, now()))
    }

    pub(super) fn record(&mut self, end: f64, seconds: f64, values: [Option<f64>; METRICS]) {
        if let Some(data) = &mut self.data {
            data.record(end - seconds, end, values);
        }
    }

    pub(super) fn expire(&mut self, now: f64, days: u64) {
        if let Some(data) = &mut self.data {
            data.expire(now, days);
        }
    }

    /// The time of the oldest record.
    pub(super) fn since(&self) -> Option<u64> {
        self.data.as_ref()?.since(Period::Month, now())
    }

    pub(super) fn size(&self) -> u64 {
        self.store.as_ref().map_or(0, Store::size)
    }

    /// The records are here but not in the file.
    pub(super) fn unsaved(&self) -> bool {
        self.data.is_some() && self.error.is_some()
    }

    /// The time that one point of a chart stands for.
    pub(super) fn pace(&self, win: &Window) -> String {
        let time = match self.period {
            None => win.tr("1 sec", "1 с"),
            Some(Period::Hour) => win.tr("15 sec", "15 с"),
            Some(Period::Day) => win.tr("6 min", "6 хв"),
            Some(Period::Week) => win.tr("1 h", "1 год"),
            Some(Period::Month) => win.tr("3 h", "3 год"),
        };
        format!("{time} {}", win.tr("per sample", "на точку"))
    }
}

impl Manager {
    pub(super) fn start_timeline(&mut self, win: &Window) {
        if cfg!(test) {
            self.timeline.data = Some(History::default());
            return;
        }
        let store = match shell::data_dir() {
            Ok(folder) => Store::new(folder),
            Err(error) => {
                self.timeline.error = Some(error.message());
                return;
            }
        };
        self.timeline.store = Some(store.clone());
        if !self.jobs.submit(move || {
            Reply::TimelineLoaded(if scene::on() {
                Ok(scene::load())
            } else {
                store.load()
            })
        }) {
            let note = win.tr(
                "Could not read the history.",
                "Не вдалося прочитати історію.",
            );
            self.timeline.error = Some(note.into());
        }
    }

    pub(super) fn timeline_loaded(&mut self, win: &Window, data: io::Result<History>) {
        match data {
            Ok(data) => {
                self.timeline.data = Some(data);
                self.expire_records();
            }
            // Without the old parts nothing is recorded and nothing overwritten.
            Err(error) => self.timeline.error = Some(win.why(&error)),
        }
        self.show_timeline(win);
    }

    /// The open page takes its own readings, more often than this.
    pub(super) fn tick_timeline(&mut self, win: &Window) {
        let t = &self.timeline;
        if t.store.is_some()
            && t.data.is_some()
            && !self.history.paused()
            && self.performance.idle_for(SAMPLE)
        {
            self.measure_performance(win, false);
        }
    }

    pub(super) fn save_timeline(&mut self) {
        if self.timeline.saved.elapsed() >= SAVE {
            self.store_timeline();
        }
    }

    /// False when nothing was started. The next save makes up for it.
    pub(super) fn store_timeline(&mut self) -> bool {
        let t = &mut self.timeline;
        t.saved = Instant::now();
        let (Some(store), Some(data)) = (t.store.clone(), t.data.clone()) else {
            return false;
        };
        let turn = store.turn();
        self.jobs
            .submit(move || Reply::TimelineSaved(store.save_in(turn, &data)))
    }

    pub(super) fn timeline_saved(&mut self, win: &Window, result: history::Kept) {
        if let Ok(false) = result {
            return;
        }
        self.timeline.error = result.err().map(|e| history::unsaved(win, e));
        self.show_retry(win);
        self.show_timeline(win);
    }

    fn show_timeline(&self, win: &Window) {
        if self.sections.shown == Some(Section::Performance) {
            self.render_performance(win);
        }
        self.show_settings(win);
    }

    pub(super) fn timeline_note(&self, win: &Window) -> String {
        if let Some(error) = &self.timeline.error {
            return error.clone();
        }
        if self.history.paused() {
            return win
                .tr(
                    "Recording is off in Settings.",
                    "Запис вимкнено в розділі «Параметри».",
                )
                .into();
        }
        if matches!(self.timeline.period, Some(Period::Week | Period::Month)) {
            return win
                .tr(
                    "Gaps indicate periods without data",
                    "Прогалини означають час без записів",
                )
                .into();
        }
        let days = settings::term(win, self.settings.data.days);
        if win.uk() {
            format!("Зберігається на цьому ПК {days}")
        } else {
            format!("Stored locally for {days}")
        }
    }

    /// An unreadable file can only be cleared.
    pub(super) fn timeline_clearable(&self) -> bool {
        let t = &self.timeline;
        match &t.data {
            Some(data) => !data.is_empty(),
            None => t.error.is_some(),
        }
    }

    /// The period, and for the processor what its chart shows.
    pub(super) fn timeline_labels(&self, win: &Window) -> Vec<(&'static str, String, bool)> {
        let period = title(win, self.timeline.period);
        let mut labels = vec![("\u{e70d}", period.into(), true)];
        if self.view_offered() {
            let label = self.performance.view.label(win);
            labels.push(("\u{e70d}", label.into(), true));
        }
        labels
    }

    /// The periods side by side, as in the design.
    pub(super) fn layout_periods(&self, win: &Window, x: i32) {
        win.well([x, 72, periods_width(), size::FIELD]);
        let short = [
            win.tr("Live", "Зараз"),
            win.tr("1 h", "1 год"),
            win.tr("24 h", "24 год"),
            win.tr("7 d", "7 дн"),
            win.tr("30 d", "30 дн"),
        ];
        let places = performance::PERIODS.zip(track([x, 72], &PERIODS));
        for ((id, [x, y, w, h]), (label, period)) in places.zip(short.into_iter().zip(periods())) {
            let button = Button {
                label: label.into(),
                active: period == self.timeline.period,
                frame: Some(Face::Segment),
                ..Default::default()
            };
            win.draw_button(id, title(win, period), button);
            win.place(id, x, y, w, h);
        }
    }

    pub(super) fn timeline_action(&mut self, win: &Window, n: usize, button: u16) {
        if n == 1 && self.view_offered() {
            if let Err(error) = self.choose_view(win, button) {
                win.error(&error.message());
            }
            return;
        }
        let mut menu = Menu::default();
        for (n, period) in (1..).zip(periods()) {
            menu.option(n, title(win, period), period == self.timeline.period, true);
        }
        match menu.show(win, button) {
            Ok(0) => {}
            Ok(n) => {
                let chosen = periods().nth(usize::from(n) - 1);
                self.show_period(win, chosen.flatten());
            }
            Err(error) => win.error(&error.message()),
        }
    }

    /// The page of a longer period names the reasons of its gaps.
    pub(super) fn look_away(&mut self) {
        let t = &mut self.timeline;
        if !cfg!(test) && t.period.is_some() && t.looked.is_none_or(|at| at.elapsed() >= LOOK) {
            t.looked = Some(Instant::now());
            let read = || {
                Reply::Absences(if scene::on() {
                    scene::absences()
                } else {
                    absence::read().unwrap_or_default()
                })
            };
            self.jobs.submit(read);
        }
    }

    pub(super) fn absences_read(&mut self, win: &Window, away: Vec<Absence>) {
        if self.timeline.away != away {
            self.timeline.away = away;
            self.show_timeline(win);
        }
    }

    pub(super) fn show_period(&mut self, win: &Window, period: Option<Period>) {
        self.timeline.period = period;
        self.look_away();
        self.performance.board.release();
        self.layout(win);
        self.show_timeline(win);
        if period.is_none() {
            // The panel has not followed the programs in the meantime.
            self.read_side(win);
        }
        self.refresh_side(win);
    }

    pub(super) fn erase_timeline(&mut self) -> io::Result<()> {
        let empty = History::default();
        let data = match &self.timeline.store {
            Some(store) => store.clear(empty)?,
            None => empty,
        };
        self.timeline.data = Some(data);
        self.timeline.error = None;
        Ok(())
    }

    pub(super) fn clear_timeline(&mut self, win: &Window) {
        let text = win.tr(
            "Clear the performance history?\n\nThe records of the processor, memory, graphics, disk and network for all periods will be deleted from this PC. This cannot be undone. The app history stays.",
            "Очистити історію продуктивності?\n\nЗаписи процесора, пам’яті, відеокарти, диска й мережі за всі періоди буде видалено з цього ПК. Скасувати це неможливо. Історія програм залишиться.",
        );
        if !win.confirm_action(text, win.tr("Clear", "Очистити"), true) {
            return;
        }
        match self.erase_timeline() {
            Ok(()) => {
                self.layout(win);
                self.show_timeline(win);
            }
            Err(error) => {
                let note = win.tr(
                    "Could not clear the history.",
                    "Не вдалося очистити історію.",
                );
                win.error(&format!("{note}\n\n{}", win.why(&error)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_without_records_has_a_length_and_every_line_a_name() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let runs = [
            vec![(0.25, 1.0), (0.5, 1.0)],
            vec![(0.75, 1.0), (0.999, 1.0)],
        ];
        let day = 86_400.0;
        let away = [
            (Kind::Off, 0.0, 0.23),
            (Kind::Off, 0.5, 0.55),
            (Kind::Asleep, 0.7, 0.75),
        ];
        let away = away.map(|(kind, from, to)| Absence {
            kind,
            from: from * day,
            to: to * day,
        });
        let found = gaps(&win, Period::Day, &runs, (day, &away));
        let names: Vec<_> = found.iter().map(|g| (g.name, g.mark.is_empty())).collect();
        // Nobody knows why most of the second one has no records.
        assert_eq!(names, [("PC off", false), ("No records", true)]);
        let found: Vec<_> = found.iter().map(|g| (g.from, g.to, &*g.length)).collect();
        assert_eq!(
            found,
            [(0.0, 0.25, "6 h 00 min"), (0.5, 0.75, "6 h 00 min")]
        );
        // Before the first record nothing is known about the whole period.
        assert_eq!(gaps(&win, Period::Hour, &[], (day, &[])).len(), 1);
        for (period, count) in Period::ALL.into_iter().zip([5, 7, 6, 5]) {
            let names = marks(&win, period);
            assert_eq!(names.len(), count);
            assert!(names.iter().all(|n| !n.is_empty()));
        }
        Ok(())
    }

    #[test]
    fn an_unreadable_history_can_only_be_cleared_and_is_not_recorded_over() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        assert!(!m.timeline_clearable());
        m.timeline.record(now(), 1.5, [Some(1.0); METRICS]);
        assert!(m.timeline_clearable());
        m.timeline.data = None;
        m.timeline_loaded(&win, Err(io::ErrorKind::InvalidData.into()));
        m.timeline.record(now(), 1.5, [Some(1.0); METRICS]);
        assert!(m.timeline.data.is_none() && m.timeline_clearable());
        Ok(())
    }
}
