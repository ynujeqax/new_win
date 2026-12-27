//! Keep the folders on screen current. A changed folder is read again in the
//! background and replaces the list only while nothing else is going on.
use super::*;
use crate::workspace::{controls, window::held};
use new_win::files::changes::Changes;
use std::{sync::Weak, time::Duration};

pub(super) const PERIOD: Duration = Duration::from_millis(400);
/// A folder that never rests may use at most a tenth of the time.
const REST: u32 = 10;
const LONGEST_REST: Duration = Duration::from_secs(30);
/// A minimized window keeps its pictures so long. Most come back sooner, and
/// then nothing has to be read again.
pub(super) const KEEPS: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct Watch {
    job: Option<(Token, Weak<Listing>, Instant)>,
    pub due: Option<Instant>,
    pub settings: Settings,
    /// The quick look has changed the folder under itself, so the list is read
    /// again without waiting for the end of the look.
    pub follow: bool,
    /// The file that comes back and is shown again.
    pub back: Option<String>,
    /// Since when the window is minimized. Nothing is read for it.
    pub away: Option<Instant>,
}

/// Another window can change the labels and the saved lists. Windows tells when
/// something in their folder is new, and only then the files are looked at.
#[derive(Default)]
pub(super) struct Settings {
    changes: Option<Changes>,
    /// What has not been looked at since.
    pub labels: bool,
    pub links: bool,
}

impl Settings {
    /// Without a watch, for example before the folder exists, everything counts
    /// as new.
    fn notice(&mut self, folder: impl FnOnce() -> Option<PathBuf>) {
        if self.changes.as_ref().is_some_and(|changes| !changes.seen()) {
            return;
        }
        // The next watch begins before the look, so nothing is lost in between.
        self.changes = folder().and_then(|folder| Changes::watch_here(&folder));
        (self.labels, self.links) = (true, true);
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some((token, ..)) = &self.job {
            token.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

impl Files {
    pub(super) fn can_replace_list(&self, win: &Window) -> bool {
        !win.minimized()
            && !held(VK_LBUTTON)
            && !held(VK_RBUTTON)
            && (self.preview.is_none() || self.watch.follow)
            && self.scan.is_none()
            && self.size_due.is_none()
            && self.marquee.is_none()
            && self.sizing.is_none()
            && self.tab_drag.is_none()
            && self.handoff.is_none()
            && self.arrival.is_none()
            && !self.dragging_saved()
            && !self.dragging_pin()
            && !self.filter_pending
            && !self.launching
            && self.operations.idle()
    }

    fn pane_to_watch(&self, win: &Window, index: usize) -> bool {
        let pane = &self.tab().panes[index];
        !pane.is_page()
            && pane.ready()
            && !pane.depth.active()
            && !pane.order_pending()
            && !controls::Selection::pending(win.child(LIST + index as u16))
    }

    pub(super) fn watch_timer(&mut self, win: &Window) {
        let long = self.watch.away.is_some_and(|at| at.elapsed() >= KEEPS);
        if long && self.thumbnails.busy() {
            self.refresh_thumbnails(win);
        }
        self.check_cut(win);
        self.show_batch(win);
        self.resume_size(win);
        // Tests keep the lists elsewhere.
        let folder = || shell::data_dir().ok().filter(|_| !cfg!(test));
        self.watch.settings.notice(folder);
        if self.watch.settings.labels && self.can_replace_list(win) {
            self.watch.settings.labels = !self.check_labels();
        }
        // The pins are beside every page.
        if self.watch.settings.links && !win.minimized() && !held(VK_LBUTTON) && !held(VK_RBUTTON) {
            self.watch.settings.links = !self.check_links();
        }
        self.watch_home(win);
        if self.watch.job.is_some()
            || self.watch.due.is_some_and(|due| Instant::now() < due)
            || !self.can_replace_list(win)
        {
            return;
        }
        let Some(index) = (0..self.tab().panes.len()).find(|&i| {
            self.pane_to_watch(win, i) && self.tab().panes[i].location.listing.changed()
        }) else {
            self.next_size(win);
            return;
        };
        let location = &self.tab().panes[index].location;
        let path = location.path.clone();
        let listing = Arc::downgrade(&location.listing);
        let token = Token::default();
        let job = token.clone();
        let started = Instant::now();
        // Without a thread the old listing stays marked for the next tick.
        if self
            .jobs
            .tracked(move || {
                let result = Listing::read(&path, || cancelled(&job));
                Reply::Refreshed(path, result)
            })
            .is_ok()
        {
            self.watch.job = Some((token, listing, started));
        }
    }

    /// The window comes back. What its folders got meanwhile belongs to its
    /// first picture, or the rows would move right after it.
    pub(super) fn catch_up(&mut self, win: &Window) {
        for _ in 0..self.tab().panes.len() {
            self.watch.due = None;
            self.watch_timer(win);
            self.settle(win, TURNING, |f, _| f.watch.job.is_some());
        }
    }

    pub(super) fn refreshed(&mut self, win: &Window, path: PathBuf, result: io::Result<Listing>) {
        let Some((_, listing, started)) = self.watch.job.take() else {
            return;
        };
        self.watch.due = Some(Instant::now() + (started.elapsed() * REST).min(LONGEST_REST));
        // The user went elsewhere or is busy with the list. Its mark remains.
        let Some(index) = self
            .tab()
            .panes
            .iter()
            .position(|p| Arc::as_ptr(&p.location.listing) == listing.as_ptr())
            .filter(|&i| self.can_replace_list(win) && self.pane_to_watch(win, i))
        else {
            return;
        };
        let id = LIST + index as u16;
        let active = self.tab().active == index;
        let follow = active && std::mem::take(&mut self.watch.follow);
        let old = &self.tab().panes[index].location.listing;
        // Reading a picture can mark its folder too. Replacing an equal list
        // would drop that picture, read it again and never come to rest.
        if let Ok(new) = &result
            && old.renew(new)
        {
            return;
        }
        let pane = &mut self.tab_mut().panes[index];
        if win.tab_stop(id) {
            pane.top = win.first_row(id);
        }
        match result {
            Ok(listing) => pane.replace_listing(path, listing),
            Err(e) => {
                pane.unavailable = true;
                pane.message = format!(
                    "{} {}",
                    win.tr(empty::CLOSED.0, empty::CLOSED.1),
                    win.why(&e)
                );
            }
        }
        pane.render_table(win, id);
        if active {
            self.sync(win);
        }
        self.drives.stale = true;
        if follow {
            self.behind = None;
        }
        self.layout(win);
        self.dispatch_inside(win);
        if follow {
            self.follow_look(win);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_are_looked_at_only_after_a_change() -> io::Result<()> {
        let folder = std::env::temp_dir().join(format!("nw-settings-{}", std::process::id()));
        let mut settings = Settings::default();
        let mut news = |wait: u64| {
            std::thread::sleep(Duration::from_millis(wait));
            settings.notice(|| Some(folder.clone()));
            std::mem::take(&mut settings.links) && std::mem::take(&mut settings.labels)
        };
        assert!(news(0) && news(0), "there is no folder yet");
        std::fs::create_dir_all(&folder)?;
        assert!(news(0) && !news(50) && !news(0));
        for text in ["one", "two"] {
            // As the store does it.
            std::fs::write(folder.join("new"), text)?;
            std::fs::rename(folder.join("new"), folder.join("list"))?;
            assert!((0..40).any(|_| news(25)), "{text}");
            while news(50) {}
        }
        drop(settings);
        std::fs::remove_dir_all(folder)
    }
}
