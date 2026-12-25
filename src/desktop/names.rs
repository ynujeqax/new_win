//! At most one directory walk per menu. The worker sees the scope, never the
//! query. Apply its snapshot to the latest text only while still authorized.
use super::*;
use new_win::start::{menu::Names, names::Index as NameIndex};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) const TIMER: usize = 24;

#[derive(Default)]
pub(super) struct Scan {
    job: Option<Arc<AtomicBool>>,
}

impl Scan {
    pub(super) fn cancel(&self) {
        if let Some(stop) = &self.job {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Ui {
    pub(super) fn reset_names(&mut self) {
        self.scan.cancel();
        // Removing file hits can move a focused program just like adding hits.
        if self.menu.searches_names() && matches!(self.menu.names(), Names::Ready(_)) {
            self.update_targets(|ui| ui.menu.replace_names(Names::Disabled));
        } else {
            self.menu.replace_names(Names::Disabled);
        }
    }

    pub(super) fn search_names(&mut self) {
        if self.closing || !self.menu.searches_names() {
            self.reset_names();
            return;
        }
        if !matches!(self.menu.names(), Names::Disabled) {
            return;
        }
        let Some(scope) = self.scope.clone() else {
            if !self.loading && !self.saving {
                self.menu.replace_names(Names::Failed);
            }
            return;
        };
        if scope.roots().next().is_none() {
            return;
        }
        self.menu.replace_names(Names::Waiting);
        unsafe {
            SetTimer(Some(self.window.handle), TIMER, 150, None);
        }
        if self.scan.job.is_some() {
            // Wait for acknowledgment of cancellation before starting again.
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        if self.worker(move || {
            Reply::Names(NameIndex::scan(&scope, || {
                worker_stop.load(Ordering::Relaxed)
            }))
        }) {
            self.scan.job = Some(stop);
        } else {
            self.menu.replace_names(Names::Failed);
        }
    }

    pub(super) fn receive_names(&mut self, result: Option<NameIndex>) {
        let Some(stop) = self.scan.job.take() else {
            return;
        };
        if self.closing {
            return;
        }
        if stop.load(Ordering::Relaxed) {
            self.menu.replace_names(Names::Disabled);
            self.search_names();
            return;
        }
        if self.menu.searches_names() {
            self.update_targets(|ui| {
                ui.menu
                    .replace_names(result.map(Names::Ready).unwrap_or(Names::Failed));
            });
        }
    }

    pub(super) fn names_tick(&mut self) -> Result<()> {
        unsafe {
            let _ = KillTimer(Some(self.window.handle), TIMER);
        }
        if matches!(self.menu.names(), Names::Waiting) {
            self.menu.replace_names(Names::Scanning);
            self.redraw()?;
        }
        Ok(())
    }
}
