//! Reminders wait in a file of their own. When the time of one has come, it stands
//! among the timers that are over, so it has their button and their card.
use super::*;
use new_win::start::reminders::{Again, Moment, Reminder, Reminders, Store};

/// So many are shown at once. The others come when these are answered.
const SHOWN: usize = 5;

#[derive(Default)]
pub(super) struct Known {
    store: Option<Store>,
    pub list: Reminders,
    /// Changes that are not written yet. Only the answer to the last one tells
    /// how things are.
    writing: usize,
}

impl Bar {
    /// Reads them after the start of the bar and after a change by Start.
    pub(super) fn load_reminders(&mut self) {
        let Some(folder) = self.pins.folder.clone() else {
            return;
        };
        let store = self
            .reminders
            .store
            .get_or_insert_with(|| Store::new(folder));
        let store = store.clone();
        self.reminders.writing += 1;
        let sent = self
            .jobs
            .submit(move || Reply::Reminders(store.load().map_err(|_| None)));
        if !sent {
            self.reminders.writing -= 1;
        }
    }

    /// Changes what is shown at once, and then the file.
    pub(super) fn change_reminders(
        &mut self,
        win: &Window,
        edit: impl Fn(&mut Reminders) + Send + 'static,
    ) {
        let before = self.reminders.list.clone();
        edit(&mut self.reminders.list);
        self.renew_reminders(win);
        let ticket = self.writers.upgrade();
        self.reminders.writing += 1;
        let store = self.reminders.store.clone();
        let sent = store.is_some_and(|store| {
            self.jobs.submit(move || {
                let _ticket = ticket;
                Reply::Reminders(store.change(edit).map_err(|_| Some(before)))
            })
        });
        if !sent {
            self.reminders.writing -= 1;
        }
    }

    pub(super) fn reminders_ready(
        &mut self,
        win: &Window,
        answer: std::result::Result<Reminders, Option<Reminders>>,
    ) {
        self.reminders.writing = self.reminders.writing.saturating_sub(1);
        match answer {
            Ok(list) if self.reminders.writing == 0 => self.reminders.list = list,
            Ok(_) => return,
            // Not even the file can tell now, so nothing new is shown.
            Err(None) => return,
            Err(Some(before)) => {
                self.reminders.list = before;
                win.error(win.tr(
                    "Could not save the reminder\nTry again.",
                    "Не вдалося зберегти нагадування\nСпробуйте ще раз.",
                ));
            }
        }
        self.renew_reminders(win);
    }

    /// Shows those whose time has come, and rings for the new ones.
    pub(super) fn renew_reminders(&mut self, win: &Window) {
        let Some(now) = Moment::now() else {
            return;
        };
        let known = self.timers.len();
        let due = self.reminders.list.due(now);
        self.timers
            .retain(|one| one.due.as_ref().is_none_or(|one| due.contains(one)));
        let mut changed = self.timers.len() != known;
        let mut rings = false;
        for one in due.iter().take(SHOWN) {
            if !self.timers.iter().any(|t| t.due.as_ref() == Some(one)) {
                self.timers.push(timers::Timer::due(&self.timers, one));
                (changed, rings) = (true, true);
            }
        }
        if changed {
            self.timers_changed(win, rings);
        }
        self.show_reminders(win);
    }

    /// Comes often. The clock of Windows decides, so sleep makes nothing late.
    pub(super) fn watch_reminders(&mut self, win: &Window) {
        if self.reminders.list.is_empty() {
            return;
        }
        let due = Moment::now().map_or(0, |now| self.reminders.list.due(now).len());
        let shown = self.timers.iter().filter(|t| t.due.is_some()).count();
        if due.min(SHOWN) != shown {
            self.renew_reminders(win);
        }
    }

    pub(super) fn put_off(&mut self, win: &Window, one: Reminder, minutes: u32) {
        let now = Moment::now();
        let Some((now, at)) = now.and_then(|now| Some((now, now.after(minutes)?))) else {
            return;
        };
        self.change_reminders(win, move |list| {
            list.answer(&one, now);
            let (again, text) = (Again::Never, one.text.clone());
            list.add(Reminder { at, again, text });
        });
    }

    pub(super) fn answer_reminder(&mut self, win: &Window, one: Reminder) {
        if let Some(now) = Moment::now() {
            self.change_reminders(win, move |list| list.answer(&one, now));
        }
    }

    pub(super) fn forget_reminder(&mut self, win: &Window, one: Reminder) {
        self.change_reminders(win, move |list| list.remove(&one));
    }

    /// The open calendar with the newest list.
    fn show_reminders(&mut self, win: &Window) {
        if let Some(Overlay::Calendar(view)) = &mut self.overlay
            && view.remind(win, &self.reminders.list).is_err()
        {
            self.hide_panel(win);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(bar: &mut Bar, win: &Window) {
        let start = Instant::now();
        while bar.reminders.writing > 0 {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
            bar.ready(win);
        }
    }

    #[test]
    fn a_reminder_waits_in_its_file_until_somebody_answers() -> Result<()> {
        let folder = std::env::temp_dir().join(format!("nw-remind-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let store = Store::new(folder.clone());
        let now = Moment::now().unwrap();
        let one = |day: i16, text: &str| Reminder {
            at: Moment {
                day: now.day.by(day).unwrap(),
                ..now
            },
            again: Again::Never,
            text: text.into(),
        };
        store.change(|all| {
            all.add(one(-1, "Call Ann"));
            all.add(one(1, "Later"));
        })?;

        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        bar.pins.folder = Some(folder.clone());
        bar.layout(&win);
        // The bar was off yesterday, so it tells it now.
        bar.load_reminders();
        wait(&mut bar, &win);
        let names =
            |bar: &Bar| -> Vec<String> { bar.timers.iter().map(|t| t.name.clone()).collect() };
        assert_eq!(names(&bar), ["Call Ann"]);
        bar.event(&win, Event::Timer(POLL))?;
        assert!(matches!(bar.overlay, Some(Overlay::Timers(_))));
        // It stays in the file while nobody has answered.
        assert_eq!(store.load()?.iter().len(), 2);
        let late = bar.reminders.list.due(now)[0].clone();
        bar.put_off(&win, late, 10);
        assert!(names(&bar).is_empty() && bar.panel().is_none());
        wait(&mut bar, &win);
        let kept = store.load()?;
        assert!((9..=11).contains(&now.until(kept.iter().next().unwrap().at)));

        // Start adds another one, whose time has come at once.
        store.change(|all| all.add(one(0, "Tea")))?;
        bar.event(&win, Event::RemindersChanged)?;
        wait(&mut bar, &win);
        assert_eq!(names(&bar), ["Tea"]);
        bar.forget_reminder(&win, one(0, "Tea"));
        wait(&mut bar, &win);
        assert_eq!(store.load()?, bar.reminders.list);
        assert_eq!(bar.reminders.list.iter().len(), 2);
        std::fs::remove_dir_all(folder)?;
        Ok(())
    }
}
