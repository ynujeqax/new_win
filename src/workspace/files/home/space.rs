//! Only the visible page requests capacity. One outstanding job per window,
//! including while a cancelled system call is finishing, and one drive per
//! job, so a slow stick holds back no other drive. F5 drops the cache.
use super::*;
use std::{collections::HashMap, sync::atomic::Ordering};
use windows::{
    Win32::{Storage::FileSystem::GetDriveTypeW, System::WindowsProgramming::DRIVE_REMOVABLE},
    core::PCWSTR,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Space {
    free: u64,
    total: u64,
    /// A stick or a card.
    pub(super) removable: bool,
}

impl Space {
    fn checked((free, total): (u64, u64), removable: bool) -> Option<Self> {
        (free <= total && total > 0).then_some(Self {
            free,
            total,
            removable,
        })
    }

    #[cfg_attr(test, allow(dead_code))]
    fn read(letter: u8) -> Option<Self> {
        let space = local::volume_space(letter)?;
        let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
        let kind = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
        Self::checked(space, kind == DRIVE_REMOVABLE)
    }

    pub(super) fn used(self) -> u16 {
        ((u128::from(self.total - self.free) * 10_000) / u128::from(self.total)) as u16
    }

    pub(super) fn text(self, win: &Window) -> String {
        let free = bytes(self.free, win.uk());
        let total = bytes(self.total, win.uk());
        if win.uk() {
            format!("Вільно {free} з {total}")
        } else {
            format!("{free} free of {total}")
        }
    }
}

pub(crate) type Readings = Vec<(u8, Option<Space>)>;
#[cfg(test)]
type Probe = fn(u8) -> Option<Space>;

#[derive(Default)]
pub(crate) struct Capacities {
    by_drive: HashMap<u8, Option<Space>>,
    job: Option<Token>,
    #[cfg(test)]
    pub(crate) probe: Option<Probe>,
}

impl Capacities {
    pub(crate) fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub(in crate::workspace::files) fn invalidate(&mut self) {
        if let Some(job) = &self.job {
            job.store(true, Ordering::Relaxed);
        }
        self.by_drive.clear();
    }
    pub(super) fn get(&self, path: &Path) -> Option<Space> {
        self.by_drive.get(&letter(path)?).copied().flatten()
    }
    /// The answer for this drive has not come yet.
    pub(super) fn waits(&self, path: &Path) -> bool {
        letter(path).is_some_and(|drive| !self.by_drive.contains_key(&drive))
    }
}

impl Drop for Capacities {
    fn drop(&mut self) {
        cancel(&mut self.job);
    }
}

fn letter(path: &Path) -> Option<u8> {
    match path.as_os_str().as_encoded_bytes() {
        [c @ b'A'..=b'Z', b':', b'\\'] => Some(*c),
        _ => None,
    }
}

impl Files {
    pub(super) fn read_space(&mut self) {
        if self.capacities.job.is_some() || self.saved.busy() {
            return;
        }
        #[cfg(not(test))]
        let probe = Space::read;
        #[cfg(test)]
        let Some(probe) = self.capacities.probe else {
            return;
        };
        let drives: Vec<_> = self
            .visible_drives()
            .filter_map(|(_, row)| letter(row.target.path()))
            .filter(|c| !self.capacities.by_drive.contains_key(c))
            .take(1)
            .collect();
        if drives.is_empty() {
            return;
        }
        let token = Token::default();
        let worker = token.clone();
        if self.jobs.submit(move || {
            let readings = drives
                .into_iter()
                .take_while(|_| !cancelled(&worker))
                .map(|c| (c, probe(c)))
                .collect();
            Reply::Space(worker, readings)
        }) {
            self.capacities.job = Some(token);
        }
    }

    pub(crate) fn space_ready(&mut self, win: &Window, token: &Token, readings: Readings) {
        if !self
            .capacities
            .job
            .as_ref()
            .is_some_and(|job| Arc::ptr_eq(job, token))
        {
            return;
        }
        self.capacities.job = None;
        let visible = self.cards_visible() && !win.minimized();
        if !cancelled(token) {
            self.capacities.by_drive.extend(readings);
            if visible {
                for (n, row) in self.visible_drives() {
                    self.draw_card(win, n, row);
                }
            }
        }
        if visible {
            // The user may have paged or refreshed while this job was running.
            self.read_space();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::start::settings::Language;
    use std::time::Duration;

    #[test]
    fn reject_unknown_totals_and_accept_the_full_range_without_overflow() {
        assert_eq!(Space::checked((0, 0), false), None);
        assert_eq!(Space::checked((11, 10), false), None);
        for (free, total, expected) in [
            (0, u64::MAX, 10000),
            (1, 4, 7500),
            (u64::MAX, u64::MAX, 0),
            (1, 3, 6666),
        ] {
            let space = Space::checked((free, total), false);
            assert_eq!(space.unwrap().used(), expected);
        }
        for path in [
            r"\\server\share",
            r"C:\file",
            r"C:",
            r"\\?\C:\",
            r"c:\",
            r"7:\",
        ] {
            assert_eq!(letter(Path::new(path)), None);
        }
    }

    fn drives() -> Result<(Window, Files)> {
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(640, 420)?;
        let tab = Tab::new(Pane::home(&win));
        let places = [r"Q:\", r"R:\", r"\\server\missing"]
            .map(|p| ("", "", "", p.into()))
            .to_vec();
        let mut f = Files::with_tab(&mut win, tab, places)?;
        f.capacities.probe = Some(|c| match c {
            b'Q' => Space::checked((2048, 8192), true),
            b'R' => None,
            _ => panic!("unexpected device"),
        });
        f.refresh_page_rows(&win);
        f.layout(&win);
        Ok((win, f))
    }

    fn take(f: &Files) -> (Token, Readings) {
        let Reply::Space(token, readings) =
            f.jobs.inbox.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!()
        };
        (token, readings)
    }

    #[test]
    fn one_visible_page_at_a_time_without_reusing_a_button_for_a_late_result() -> Result<()> {
        let (win, mut f) = drives()?;
        let (token, first) = take(&f);
        assert_eq!(first, [(b'Q', Space::checked((2048, 8192), true))]);
        f.page_cards(&win, true);
        let status = win.value(STATUS);
        assert!(status.starts_with("R:"));
        assert!(Arc::ptr_eq(f.capacities.job.as_ref().unwrap(), &token));
        f.space_ready(&win, &token, first);
        let (next, second) = take(&f);
        assert_eq!(second, [(b'R', None)]);
        f.space_ready(&win, &next, second);
        assert_eq!(win.value(STATUS), status);
        assert_eq!(win.value(CARD), r"Drive · R:\");
        f.page_cards(&win, false);
        assert_eq!(
            win.value(CARD),
            "Removable drive · Q:\\ · 2 KB free of 8 KB"
        );
        win.test_language(Language::Ukrainian);
        f.relabel(&win);
        let text = win.value(CARD);
        assert!(text.starts_with("Знімний диск"));
        assert!(text.contains("Вільно 2\u{a0}КБ з 8\u{a0}КБ"));
        f.page_cards(&win, true);
        assert!(f.capacities.job.is_none());
        f.page_cards(&win, true);
        assert!(f.capacities.job.is_none());
        Ok(())
    }

    #[test]
    fn drives_of_one_page_answer_one_after_another() -> Result<()> {
        let (win, mut f) = drives()?;
        let (token, old) = take(&f);
        win.resize_hidden(1184, 896)?;
        f.capacities.invalidate();
        f.layout(&win);
        assert_eq!(f.visible_drives().count(), 3);
        f.space_ready(&win, &token, old);
        let (token, first) = take(&f);
        assert_eq!(first, [(b'Q', Space::checked((2048, 8192), true))]);
        f.space_ready(&win, &token, first);
        assert!(win.value(CARD).contains("2 KB free of 8 KB"));
        let (token, second) = take(&f);
        assert_eq!(second, [(b'R', None)]);
        f.space_ready(&win, &token, second);
        assert!(!f.capacities.busy());
        Ok(())
    }

    #[test]
    fn repeated_invalidations_queue_at_most_one_new_job_and_discard_stale_replies() -> Result<()> {
        let (win, mut f) = drives()?;
        let (token, old) = take(&f);
        for _ in 0..5 {
            f.capacities.invalidate();
            f.layout(&win);
        }
        assert!(cancelled(&token));
        assert!(Arc::ptr_eq(f.capacities.job.as_ref().unwrap(), &token));
        f.space_ready(&win, &token, old.clone());
        let (active, latest) = take(&f);
        f.space_ready(&win, &token, old);
        assert!(f.capacities.by_drive.is_empty());
        assert!(Arc::ptr_eq(f.capacities.job.as_ref().unwrap(), &active));
        f.tab_mut().split();
        f.layout(&win);
        f.space_ready(&win, &active, latest);
        assert!(cancelled(&active));
        assert!(f.capacities.by_drive.is_empty());
        assert!(f.capacities.job.is_none());
        assert!(!win.tab_stop(CARD));
        Ok(())
    }
}
