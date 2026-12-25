//! Keep the folders on screen current. A changed folder is read again in the
//! background and replaces the list only while nothing else is going on.
use super::*;
use crate::workspace::{controls, window::held};
use std::{sync::Weak, time::Duration};

pub(super) const PERIOD: Duration = Duration::from_millis(400);
/// A folder that never rests may use at most a tenth of the time.
const REST: u32 = 10;
const LONGEST_REST: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct Watch {
    job: Option<(Token, Weak<Listing>, Instant)>,
    due: Option<Instant>,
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
            && self.preview.is_none()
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
        self.check_cut(win);
        self.show_batch(win);
        self.resume_size(win);
        if self.can_replace_list(win) {
            self.check_labels();
        }
        // The pins are beside every page.
        if !win.minimized() && !held(VK_LBUTTON) && !held(VK_RBUTTON) {
            self.check_links();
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
                    win.tr("Could not open the folder.", "Не вдалося відкрити папку."),
                    crate::message::reason(&e)
                );
            }
        }
        pane.render_table(win, id);
        if active {
            self.sync(win);
        }
        self.drives.stale = true;
        self.layout(win);
    }
}
