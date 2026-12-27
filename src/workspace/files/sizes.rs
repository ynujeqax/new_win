use super::*;
use crate::workspace::{chrome::Face, window::Menu};
use new_win::files::sizes::{Mode, Store};
use std::{
    collections::VecDeque,
    ffi::{OsStr, OsString},
    sync::atomic::Ordering,
    time::{Duration, SystemTime},
};

use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetForegroundWindow};

const DELAY: Duration = Duration::from_millis(400);
/// The list has to stand still before other folders are measured.
const STILL: Duration = Duration::from_secs(1);
/// Shorter work would only move the list down and up again.
const LONG: Duration = Duration::from_millis(400);

const VISIBLE_NOW: u16 = 10;
const STOP: u16 = 11;

/// Folders of one list that were asked for together.
struct Batch {
    path: PathBuf,
    left: VecDeque<OsString>,
    total: usize,
    since: Instant,
    shown: bool,
}

/// Folders that are measured without being selected.
#[derive(Default)]
pub(super) struct Auto {
    mode: Mode,
    /// The current scan belongs to such a folder.
    running: bool,
    /// The selection started the last scan of its folder, not a command.
    unasked: bool,
    asked: Option<Batch>,
    /// The place of the strip about them, when it is on screen.
    strip: Option<[i32; 4]>,
    /// The selected folder waits until copying and other programs are done.
    later: bool,
    /// Nothing starts by itself here until something else is selected.
    halted: Option<PathBuf>,
    /// The first row and the number of rows, and since when.
    still: Option<(usize, usize, Instant)>,
    #[cfg(test)]
    pub(super) store: Option<Store>,
}

/// What the details can tell about the size of the chosen folder.
pub(super) enum Amount {
    /// Measured at this time, and whether the folder has changed since.
    Known(local::Size, SystemTime, bool),
    Coming,
    /// Why there is none.
    Without(&'static str),
    /// Nothing measures this folder without a command.
    Never,
}

impl Files {
    pub(super) fn chosen_size(&self, win: &Window) -> Amount {
        Amount::Without(match self.pane().measurement() {
            Some(Measurement::Ready(size, time)) => return Amount::Known(size, time, false),
            Some(Measurement::Old(size, time)) => return Amount::Known(size, time, true),
            _ if self.size_requested() => return Amount::Coming,
            Some(Measurement::Stopped) => win.tr("Stopped", "Зупинено"),
            Some(Measurement::Busy) => win.tr("Busy · try again", "Зайнято · повторіть пізніше"),
            Some(Measurement::Unavailable) => win.tr("Unavailable", "Недоступно"),
            None if self.sizes.later && self.queue.working() => {
                win.tr("After copying", "Після копіювання")
            }
            None if self.sizes.later => return Amount::Coming,
            None => return Amount::Never,
        })
    }

    /// The chosen folders are measured by a command.
    pub(super) fn measuring_group(&self) -> bool {
        self.pane().grouped() && self.batch().is_some()
    }

    /// A person rests on this folder, so nothing is left to wait for.
    pub(super) fn hurry_size(&mut self, win: &Window) {
        if self.size_due.is_some() {
            self.size_due = Some(Instant::now());
            self.size_timer(win);
        }
    }

    pub(super) fn can_measure(&self) -> bool {
        let pane = self.pane();
        (self.preview.is_none() || self.facts_shown())
            && pane.ready()
            && pane.search_item().is_none()
            && pane.entry().is_some_and(|e| e.folder && !e.link)
    }

    /// The card with the properties of a folder tells its size, also when
    /// folders are measured only by a command.
    pub(super) fn measure_facts(&mut self, win: &Window) {
        let pane = self.pane();
        if self.can_measure()
            && !pane.measuring_selected()
            && !matches!(pane.measurement(), Some(Measurement::Ready(..)))
        {
            // The folder of the card goes before the others.
            self.stop_size(win);
            self.sizes.unasked = false;
            self.start_size(win);
        }
    }

    pub(super) fn can_measure_group(&self) -> bool {
        let pane = self.pane();
        self.can_measure_list()
            && pane.grouped()
            && pane.selection.rows.iter().any(|&row| pane.is_folder(row))
    }

    fn can_measure_list(&self) -> bool {
        let pane = self.pane();
        self.preview.is_none() && pane.ready() && !pane.is_page() && !pane.depth.active()
    }

    pub(super) fn size_requested(&self) -> bool {
        self.size_due.is_some() || self.pending_size || self.pane().measuring_selected()
    }

    pub(super) fn schedule_size(&mut self, win: &Window) {
        self.sizes.halted = None;
        self.sizes.later = false;
        if self.sizes.mode != Mode::Manual
            && self.can_measure()
            && !win.minimized()
            && !matches!(self.pane().measurement(), Some(Measurement::Ready(..)))
        {
            self.size_due = Some(Instant::now() + DELAY);
            win.timer(SIZE_TIMER, DELAY.as_millis() as u32);
        }
    }

    pub(super) fn size_timer(&mut self, win: &Window) {
        // KillTimer cannot recall a message already queued by Windows.
        let Some(due) = self.size_due else {
            win.stop_timer(SIZE_TIMER);
            return;
        };
        let left = due.saturating_duration_since(Instant::now());
        if !left.is_zero() {
            win.timer(SIZE_TIMER, left.as_millis().max(1) as u32);
            return;
        }
        if !self.calm(win) {
            self.stop_size(win);
            self.sizes.later = true;
            self.detail(win);
            return;
        }
        self.sizes.unasked = true;
        self.start_size(win);
    }

    /// Copying has begun. Only a scan that a person asked for goes on beside it.
    pub(super) fn yield_size(&mut self, win: &Window) {
        if self.scan.as_ref().is_none_or(cancelled) {
            return;
        }
        if self.sizes.running {
            if self.sizes.asked.is_none() {
                self.stop_size(win);
            }
        } else if self.sizes.unasked {
            self.stop_size(win);
            self.sizes.later = true;
            self.detail(win);
        }
    }

    /// Copying and other programs go first.
    fn calm(&self, win: &Window) -> bool {
        !self.queue.working() && in_front(win)
    }

    pub(super) fn resume_size(&mut self, win: &Window) {
        if self.sizes.later && self.calm(win) {
            self.schedule_size(win);
            self.panel.wake(win);
        }
    }

    /// A folder that is chosen again after a way back has no size yet.
    pub(super) fn measure_restored(&mut self, win: &Window) {
        if self.pane().measurement().is_none()
            && !self.size_requested()
            && !self.sizes.later
            && self.sizes.halted.is_none()
        {
            self.schedule_size(win);
            self.hurry_size(win);
        }
    }

    pub(super) fn size_later(&self) -> bool {
        self.sizes.later
    }

    pub(super) fn size_command(&mut self, win: &Window, id: u16) {
        if id == MEASURE && self.can_measure_group() {
            if self.group_matches(win) {
                self.measure_rows(win, self.pane().selection.rows.clone());
            }
            return;
        }
        if !self.settle_selection(win) || !self.can_measure() {
            return;
        }
        if id == STOP_MEASURE && self.size_requested() {
            self.stop_size(win);
            if self.pane().measurement().is_none() {
                self.pane().begin_size();
                self.pane_mut().finish_size(Measurement::Stopped);
            }
            self.halt_sizes();
            self.pane_mut().message = win.tr("Calculation stopped", "Обчислення зупинено").into();
            win.repaint(self.list());
            self.detail(win);
        } else if id == MEASURE && !self.size_requested() {
            // The selected folder goes before the others.
            self.stop_size(win);
            self.pane_mut().message.clear();
            self.sizes.unasked = false;
            self.start_size(win);
        }
    }

    pub(super) fn stop_size(&mut self, win: &Window) {
        win.stop_timer(SIZE_TIMER);
        self.size_due = None;
        self.sizes.later = false;
        self.pending_size = false;
        if let Some(scan) = &self.scan {
            // Keep the slot until the worker actually returns.
            scan.store(true, Ordering::Relaxed);
        }
        if self.pane().measuring() {
            self.pane().cancel_size();
            win.repaint(self.list());
        }
    }

    pub(super) fn start_size(&mut self, win: &Window) {
        win.stop_timer(SIZE_TIMER);
        self.size_due = None;
        self.sizes.later = false;
        if win.minimized()
            || !self.can_measure()
            || self.pane().selected() != win.selection(self.list())
        {
            self.detail(win);
            return;
        }
        let Some(target) = self.pane().listed() else {
            return;
        };
        if let Some(scan) = &self.scan {
            self.pending_size = cancelled(scan);
            self.detail(win);
            return;
        }
        self.pane().begin_size();
        self.scan_size(win, target);
    }

    fn scan_size(&mut self, win: &Window, target: local::Listed) {
        let token = Token::default();
        self.scan = Some(token.clone());
        if !self
            .jobs
            .submit(move || Reply::Size(token.clone(), target.size(|| cancelled(&token))))
        {
            self.scan = None;
            self.record_size(win, Measurement::Unavailable);
            return;
        }
        win.repaint(self.list());
        self.detail(win);
    }

    pub(super) fn show_size(
        &mut self,
        win: &Window,
        token: Token,
        result: io::Result<local::Size>,
    ) {
        if !self.scan.as_ref().is_some_and(|s| Arc::ptr_eq(s, &token)) {
            return;
        }
        self.scan = None;
        let auto = std::mem::take(&mut self.sizes.running);
        let busy = matches!(&result, Err(e) if e.kind() == io::ErrorKind::WouldBlock);
        if auto && busy {
            // Another window is at work. Try again when the list rested.
            self.pane().cancel_size();
            self.sizes.still = None;
            win.repaint(self.list());
        } else if !cancelled(&token) {
            let measurement = match result {
                Ok(size) => Measurement::Ready(size, SystemTime::now()),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => Measurement::Busy,
                Err(_) => Measurement::Unavailable,
            };
            self.record_size(win, measurement);
            if auto {
                self.batch_step(win);
            }
        }
        if std::mem::take(&mut self.pending_size) {
            self.start_size(win);
        } else if auto {
            self.next_size(win);
        }
    }

    fn halt_sizes(&mut self) {
        self.sizes.asked = None;
        self.sizes.halted = Some(self.pane().location.path.clone());
    }

    /// The folders of these rows without a size, or all of them again.
    fn measure_rows(&mut self, win: &Window, rows: Vec<usize>) {
        let pane = self.pane();
        let folders: Vec<_> = rows.into_iter().filter(|&n| pane.is_folder(n)).collect();
        let unknown =
            |&&row: &&usize| !matches!(pane.view.measured(row), Some(Measurement::Ready(..)));
        let mut chosen: Vec<_> = folders.iter().filter(unknown).copied().collect();
        if chosen.is_empty() {
            chosen = folders;
        }
        let left: VecDeque<_> = chosen
            .iter()
            .filter_map(|&row| pane.view.entry(row)?.known_as().cloned())
            .collect();
        if left.is_empty() {
            return;
        }
        let batch = Batch {
            path: pane.location.path.clone(),
            total: left.len(),
            left,
            since: Instant::now(),
            shown: false,
        };
        self.stop_size(win);
        self.pane_mut().message.clear();
        self.sizes.asked = Some(batch);
        self.layout(win);
        self.next_size(win);
    }

    pub(super) fn stop_sizes(&mut self, win: &Window) {
        self.stop_size(win);
        self.halt_sizes();
        self.pane_mut().message = win.tr("Calculation stopped", "Обчислення зупинено").into();
        self.layout(win);
    }

    fn batch(&self) -> Option<&Batch> {
        let path = &self.pane().location.path;
        self.sizes.asked.as_ref().filter(|b| b.path == *path)
    }

    pub(super) fn batch_shown(&self) -> bool {
        self.can_measure_list() && self.batch().is_some_and(|b| b.shown)
    }

    pub(super) fn show_batch(&mut self, win: &Window) {
        if self.marquee.is_none()
            && let Some(batch) = &mut self.sizes.asked
            && !batch.shown
            && batch.since.elapsed() >= LONG
        {
            batch.shown = true;
            self.layout(win);
        }
    }

    /// The first folder of the batch is done with, whatever the result.
    fn batch_step(&mut self, win: &Window) {
        if self.batch().is_some()
            && let Some(batch) = &mut self.sizes.asked
        {
            batch.left.pop_front();
            if let Some(area) = self.sizes.strip {
                self.draw_batch(win, area);
            }
        }
    }

    /// The row of the next folder. One that has left the list is not counted.
    fn batch_row(&mut self) -> Option<usize> {
        loop {
            let row = self.pane().folder_row(self.batch()?.left.front()?);
            if row.is_some() {
                return row;
            }
            let batch = self.sizes.asked.as_mut()?;
            batch.left.pop_front();
            batch.total -= 1;
        }
    }

    pub(super) fn layout_batch(&mut self, win: &Window, area: Option<[i32; 4]>) {
        self.sizes.strip = area;
        if let Some(area) = area {
            self.draw_batch(win, area);
            return;
        }
        if win.focused() == TASK_STOP {
            win.focus(self.list());
        }
        for id in [TASK, TASK_NOTE, TASK_STOP] {
            win.hide(id);
        }
    }

    fn draw_batch(&self, win: &Window, [x, y, w, h]: [i32; 4]) {
        let Some(batch) = self.batch() else {
            return;
        };
        let (done, total) = (batch.total - batch.left.len(), batch.total);
        let stop = x + w - 129;
        // A narrow page keeps the words and gives up the track.
        let long = (stop - 33 - (x + 49) - 330).min(354);
        let track = (long >= 80).then(|| {
            let part = (done * long as usize / total.max(1)) as i32;
            ([stop - 33 - long, y + 27, long, 5], part)
        });
        win.task([x, y, w, h], track);
        win.text(
            TASK,
            win.tr("Calculating folder sizes", "Обчислюю розміри папок"),
        );
        let note = if win.uk() {
            format!("Перевірено папок: {done} із {total}. Можна працювати далі.")
        } else {
            format!("{done} of {total} folders scanned. You can keep browsing.")
        };
        win.text(TASK_NOTE, &note);
        let end = track.map_or(stop - 10, |([left, ..], _)| left - 20);
        win.place(TASK, x + 49, y + 9, end - x - 49, 22);
        win.place(TASK_NOTE, x + 49, y + 31, end - x - 49, 20);
        let name = win.tr("Stop scan", "Зупинити");
        win.tool(TASK_STOP, Face::Task, "", name, false);
        win.place(TASK_STOP, stop, y + 15, 110, 30);
    }

    /// One more folder on screen, if there is nothing better to do. A list
    /// that has changed is read again first.
    pub(super) fn next_size(&mut self, win: &Window) {
        let pane = self.pane();
        let path = &pane.location.path;
        let asked = self.batch().is_some();
        let auto = self.sizes.mode == Mode::Visible && self.sizes.halted.as_ref() != Some(path);
        if !asked && !auto {
            self.sizes.asked = None;
            return;
        }
        let id = self.list();
        let len = pane.view.len();
        if !self.can_replace_list(win)
            || !pane.ready()
            || pane.is_page()
            || pane.depth.active()
            || pane.location.listing.changed()
            || Selection::pending(win.child(id))
        {
            return;
        }
        let top = win.first_row(id);
        let still = match self.sizes.still {
            Some((row, count, since)) if (row, count) == (top, len) => since,
            _ => Instant::now(),
        };
        let rests = still.elapsed() >= STILL;
        let next = if asked {
            self.batch_row()
        } else {
            (top..len)
                .take_while(|&row| win.row_visible(id, row))
                .find(|&row| pane.wants_size(row))
        };
        self.sizes.still = Some((top, len, still));
        let Some(row) = next else {
            if asked {
                self.sizes.asked = None;
                self.layout(win);
            }
            return;
        };
        if !asked && !(rests && self.calm(win)) {
            return;
        }
        let Some(target) = self.pane().listed_row(row) else {
            return;
        };
        self.pane().begin_size_of(Some(row));
        self.sizes.running = true;
        self.scan_size(win, target);
        if self.scan.is_none() {
            self.sizes.running = false;
            self.batch_step(win);
        }
    }

    pub(super) fn size_store(&self) -> Option<Store> {
        #[cfg(test)]
        return self.sizes.store.clone();
        #[cfg(not(test))]
        shell::data_dir().ok().map(Store)
    }

    pub(super) fn read_sizes(&self) {
        if let Some(store) = self.size_store() {
            self.jobs
                .submit(move || Reply::SizeMode(false, store.load()));
        }
    }

    pub(super) fn sizes_ready(&mut self, win: &Window, saving: bool, mode: io::Result<Mode>) {
        match mode {
            Ok(mode) => self.sizes.mode = mode,
            Err(error) if saving => win.error(&format!(
                "{}\n\n{}",
                win.tr("Could not save the choice", "Не вдалося зберегти вибір"),
                win.why(&error)
            )),
            // An unreadable choice leaves the careful one.
            Err(_) => {}
        }
    }

    pub(super) fn set_sizes(&mut self, win: &Window, mode: Mode) {
        self.sizes.mode = mode;
        self.sizes.halted = None;
        if mode != Mode::Visible && self.sizes.running || mode == Mode::Manual {
            self.stop_size(win);
            self.detail(win);
        }
        let started = self.size_store().is_some_and(|store| {
            self.jobs
                .submit(move || Reply::SizeMode(true, store.save(mode)))
        });
        if !started {
            win.error(win.tr("Could not save the choice", "Не вдалося зберегти вибір"));
        }
    }

    pub(super) fn sizes_menu(&mut self, win: &Window, at: Option<POINT>) -> Result<()> {
        const MODES: [(Mode, &str, &str); 3] = [
            (Mode::Selected, "Selected folder", "Вибрана папка"),
            (Mode::Visible, "Visible folders", "Видимі папки"),
            (Mode::Manual, "Only manually", "Лише вручну"),
        ];
        let mut menu = Menu::default();
        menu.title(win.tr("Calculate folder sizes", "Обчислювати розміри папок"));
        menu.separator();
        for (id, (mode, en, uk)) in (1..).zip(MODES) {
            menu.option(id, win.tr(en, uk), self.sizes.mode == mode, true);
        }
        menu.separator();
        if self.sizes.running || self.batch().is_some() {
            menu.action(STOP, win.tr("Stop calculation", "Зупинити обчислення"))
                .mark("\u{e71a}");
        } else {
            menu.option(
                VISIBLE_NOW,
                win.tr(
                    "Calculate visible folders now",
                    "Обчислити видимі папки зараз",
                ),
                false,
                self.can_measure_list(),
            )
            .mark("\u{eda2}");
        }
        let path = self.pane().location.path.clone();
        let chosen = match at {
            Some(at) => menu.at(win, at)?,
            None => menu.show(win, MORE)?,
        };
        match chosen {
            0 => self.read_sizes(),
            STOP => self.stop_sizes(win),
            VISIBLE_NOW if self.pane().location.path == path => {
                let id = self.list();
                let rows = (win.first_row(id)..self.pane().view.len())
                    .take_while(|&row| win.row_visible(id, row))
                    .collect();
                self.measure_rows(win, rows);
            }
            id => {
                if let Some((mode, ..)) = MODES.get(usize::from(id - 1)) {
                    self.set_sizes(win, *mode);
                }
            }
        }
        Ok(())
    }

    fn record_size(&mut self, win: &Window, result: Measurement) {
        let id = self.list();
        let old = self.pane().selected();
        if win.selection(id) != old {
            self.pane().cancel_size();
            win.repaint(id);
            self.select(win, id);
            return;
        }
        let folder = self.pane().scanned();
        self.pane_mut().finish_size(result);
        self.hint.measurement_changed(win, id);
        if self.marquee.is_none() && self.pane().order_pending() && !win.over_rows(id) {
            self.apply_size_order(win, id);
        } else {
            win.repaint(id);
        }
        if let (Some(folder), Measurement::Ready(..)) = (folder, result) {
            self.share_size(win, &folder, result);
        }
        self.detail(win);
    }

    /// Another pane with the same list does not say that the size is unknown.
    fn share_size(&mut self, win: &Window, folder: &OsStr, result: Measurement) {
        let (path, active) = (self.pane().location.path.clone(), self.list());
        let mut told = Vec::new();
        for (id, pane) in (LIST..).zip(&mut self.tab_mut().panes) {
            if id != active
                && pane.location.path == path
                && pane.ready()
                && !pane.is_page()
                && let Some(row) = pane.folder_row(folder)
            {
                pane.begin_size_of(Some(row));
                pane.finish_size(result);
                win.repaint(id);
                told.push(id);
            }
        }
        for id in told {
            if self.marquee.is_none() && !win.over_rows(id) {
                self.apply_size_order(win, id);
            }
        }
    }

    pub(super) fn apply_size_order(&mut self, win: &Window, id: u16) {
        let Some(pane) = self.tab_mut().panes.get_mut(usize::from(id - LIST)) else {
            return;
        };
        if !pane.order_pending() || pane.selection.rows != Selection::read(win.child(id)).rows {
            return;
        }
        pane.apply_size_order(win.first_row(id), win.full_rows(id));
        pane.render_table(win, id);
    }
}

/// A game or another program in front is not slowed down.
pub(super) fn in_front(win: &Window) -> bool {
    cfg!(test) || unsafe { GetForegroundWindow() } == win.handle
}

impl Drop for Files {
    fn drop(&mut self) {
        cancel(&mut self.scan);
    }
}

#[cfg(test)]
mod tests;
