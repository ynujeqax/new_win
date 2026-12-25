//! Hands the selected files to the Share window of Windows.
use super::*;
use crate::workspace::window::Menu;
use shell::share;

impl Files {
    /// Programs accept files, not folders or links.
    pub(super) fn can_share(&self) -> bool {
        let pane = self.pane();
        let file = |&row: &usize| pane.view.entry(row).is_some_and(|e| !e.folder && !e.link);
        self.preview.is_none()
            && pane.ready()
            && !pane.is_page()
            && !pane.selection.rows.is_empty()
            && pane.selection.rows.iter().all(file)
    }

    pub(super) fn share_command(&self, win: &Window, menu: &mut Menu) {
        if self.can_share() {
            menu.action(SHARE, win.tr("Share…", "Поділитися…"))
                .mark("\u{e72d}");
        }
    }

    pub(super) fn share(&mut self, win: &Window) {
        if !self.can_share() {
            return;
        }
        let Some(sources) = self.sources(win) else {
            return;
        };
        if !self
            .jobs
            .submit(move || Reply::Share(share::prepare(&sources)))
        {
            self.share_failed(win, &io::ErrorKind::Other.into());
        }
    }

    pub(super) fn share_ready(&mut self, win: &Window, files: io::Result<share::Files>) {
        self.sharing = None;
        // The answer may come after the user has left the window.
        if win.minimized() || cfg!(test) {
            return;
        }
        match files.and_then(|files| Ok(share::show(win.handle, files)?)) {
            Ok(session) => self.sharing = Some(session),
            Err(error) => self.share_failed(win, &error),
        }
    }

    fn share_failed(&self, win: &Window, error: &io::Error) {
        let text = match error.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::InvalidData => {
                win.tr(NEEDS_REFRESH.0, NEEDS_REFRESH.1)
            }
            _ => win.tr(
                "Windows could not open the Share window.",
                "Windows не змогла відкрити вікно «Поділитися».",
            ),
        };
        win.error(&format!("{text}\n\n{}", crate::message::reason(&error)));
    }
}
