//! Explicit probes belong to one visible selection. A successful check
//! never substitutes for the identity checks at the next open.
use super::*;
use new_win::start::paths::Issue;
use std::sync::atomic::Ordering;

pub(super) struct Probe {
    token: Token,
    item: Link,
    opening: bool,
}

pub(super) type Report = std::result::Result<(), Issue>;

impl State {
    pub(crate) fn clear_reports(&mut self) {
        self.reports.clear();
    }

    /// Whether the user has asked about a line. The column with the answers
    /// would be empty before that. Opening a line tells its state below.
    pub(super) fn checked(&self) -> bool {
        !self.reports.is_empty() || self.probe.as_ref().is_some_and(|p| !p.opening)
    }

    pub(super) fn availability(&self, win: &Window, item: &Link) -> &'static str {
        if self.probe.as_ref().is_some_and(|p| &p.item == item) {
            return win.tr("Checking…", "Перевірка…");
        }
        match self.reports.get(item.path()) {
            None => "",
            Some(Ok(())) => win.tr("Available", "Доступно"),
            Some(Err(Issue::Changed)) => win.tr("Changed", "Змінено"),
            Some(Err(Issue::Denied)) => win.tr("Access denied", "Немає доступу"),
            Some(Err(_)) => win.tr("Unavailable", "Недоступно"),
        }
    }

    pub(super) fn message(&self, win: &Window, item: &Link) -> String {
        let notice = match self.reports.get(item.path()) {
            Some(Err(Issue::Denied)) => win.tr(
                "Access denied. Check permissions.",
                "Немає доступу. Перевірте дозволи.",
            ),
            Some(Err(_)) => win.tr(
                "Item changed or unavailable. Shift+F5 to check again.",
                "Об’єкт змінився або недоступний. Shift+F5 для перевірки.",
            ),
            _ => return item.path().to_string_lossy().into_owned(),
        };
        format!("{notice}   ·   {}", item.path().display())
    }
}

impl Files {
    pub(super) fn begin_probe(&mut self, win: &Window, token: Token, item: Link, opening: bool) {
        self.saved.probe = Some(Probe {
            token,
            item,
            opening,
        });
        self.saved.error = None;
        win.focus(SAVED);
        self.relabel_saved(win);
    }

    pub(super) fn check_saved(&mut self, win: &Window, item: Link) {
        let token = Token::default();
        let job = token.clone();
        let target = item.clone();
        if self.jobs.submit(move || {
            let report = if cancelled(&job) {
                Err(Issue::Unavailable)
            } else {
                target.verify()
            };
            Reply::Availability(job, report)
        }) {
            self.begin_probe(win, token, item, false);
        } else {
            self.saved.error = Some(("Could not start the check.", "Не вдалося почати перевірку."));
            self.saved_detail(win);
        }
    }

    pub(crate) fn cancel_probe(&mut self) {
        if let Some(probe) = self.saved.probe.take() {
            probe.token.store(true, Ordering::Relaxed);
            if probe.opening
                && self
                    .pane()
                    .pending
                    .as_ref()
                    .is_some_and(|p| p.matches(&probe.token))
            {
                self.pane_mut().cancel_read();
                self.pane_mut().message.clear();
            }
        }
    }

    fn same_selection(&self, win: &Window, probe: &Probe) -> bool {
        self.selected_saved(win)
            .is_some_and(|(_, item)| item == &probe.item)
            && win.value(SAVED_FIND) == self.saved.filter
    }

    pub(crate) fn saved_selection(&mut self, win: &Window) {
        if self
            .saved
            .probe
            .as_ref()
            .is_some_and(|p| !self.same_selection(win, p))
        {
            self.cancel_probe();
            self.relabel_saved(win);
        } else {
            self.saved_detail(win);
        }
    }

    pub(crate) fn availability_ready(&mut self, win: &Window, token: &Token, result: Report) {
        if let Some(p) = self
            .saved
            .probe
            .take_if(|p| !p.opening && Arc::ptr_eq(token, &p.token))
        {
            if self.same_selection(win, &p) {
                self.saved.reports.insert(p.item.path().to_owned(), result);
            }
            self.relabel_saved(win);
        }
    }

    pub(crate) fn accept_saved_read(
        &mut self,
        win: &Window,
        token: &Token,
        result: &io::Result<Listing>,
    ) -> bool {
        let Some(probe) = self
            .saved
            .probe
            .as_ref()
            .filter(|p| p.opening && Arc::ptr_eq(token, &p.token))
        else {
            return true;
        };
        let current = self.same_selection(win, probe)
            && self
                .pane()
                .pending
                .as_ref()
                .is_some_and(|p| p.matches(token));
        if current && result.is_ok() {
            self.saved.probe = None;
            self.end_preview(win);
            return true;
        }
        if current && let Err(error) = result {
            let issue = match error.kind() {
                io::ErrorKind::PermissionDenied => Issue::Denied,
                _ => Issue::Unavailable,
            };
            self.saved
                .reports
                .insert(probe.item.path().to_owned(), Err(issue));
        }
        self.cancel_probe();
        self.relabel_saved(win);
        false
    }
}
