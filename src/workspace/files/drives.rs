//! Names of the drives and the free space where the open folder lies. Both
//! come from a worker, because even a local disk can be slow to answer.
use super::*;
use crate::workspace::{chrome::Text, controls};
use std::{
    collections::HashMap,
    path::{Component, Prefix},
};

/// Below this width the state of the folder needs the whole line.
const WIDE: i32 = 420;
const WIDTH: i32 = 220;

type Probe = fn(u8) -> Option<(u64, u64)>;

#[derive(Default)]
pub(super) struct Drives {
    names: HashMap<u8, String>,
    naming: bool,
    free: Option<(u8, Option<u64>)>,
    busy: bool,
    /// The folder was read again, so its disk can have other free space.
    pub stale: bool,
    watch: Option<shell::phone::Watch>,
    /// Where the status bar is now, unless the details take its place.
    pub strip: Option<[i32; 4]>,
    #[cfg(test)]
    pub probe: Option<Probe>,
}

pub(super) fn letter(path: &Path) -> Option<u8> {
    match path.components().next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => Some(drive.to_ascii_uppercase()),
            _ => None,
        },
        _ => None,
    }
}

impl Drives {
    pub(super) fn busy(&self) -> bool {
        self.busy || self.naming
    }

    pub(super) fn name(&self, path: &Path) -> Option<&str> {
        self.names.get(&letter(path)?).map(String::as_str)
    }

    /// The name with the letter after it.
    pub(super) fn title(&self, win: &Window, path: &Path) -> String {
        format!(
            "{} ({})",
            self.name(path).unwrap_or(win.tr("Drive", "Диск")),
            path.to_string_lossy().trim_end_matches('\\')
        )
    }

    #[cfg(not(test))]
    fn probe(&self) -> Option<Probe> {
        Some(local::volume_space)
    }

    #[cfg(test)]
    fn probe(&self) -> Option<Probe> {
        self.probe
    }
}

impl Files {
    pub(super) fn watch_drives(&mut self) {
        let send = self.jobs.sender();
        let told = move || send(Reply::DriveMoved);
        self.drives.watch = shell::phone::Watch::new(shell::phone::VOLUME, told).ok();
    }

    pub(super) fn drive_moved(&self) {
        self.jobs.submit(|| Reply::Places(shell::places()));
        // A new disk can get its letter a little later.
        self.jobs.submit(|| {
            std::thread::sleep(std::time::Duration::from_secs(2));
            Reply::Places(shell::places())
        });
    }

    pub(super) fn places_ready(&mut self, win: &Window, places: Vec<Place>) {
        // Another disk can have the letter of the last one.
        self.read_names();
        if self.places == places {
            return;
        }
        self.places = places;
        self.capacities.invalidate();
        self.folders.expire();
        let page = self.pane().is_page();
        if page {
            // The bars of the other drives must not go and come back.
            win.turn_page();
        }
        self.refresh_page_rows(win);
        if page {
            self.await_page(win);
        } else {
            self.layout(win);
        }
    }

    /// Without a worker the drives keep their letters.
    pub(super) fn read_names(&mut self) {
        // Tests count the jobs of a window and must not depend on real disks.
        if cfg!(test) {
            return;
        }
        let drives: Vec<_> = self
            .places
            .iter()
            .filter(|p| p.0.is_empty())
            .filter_map(|p| letter(&p.3))
            .collect();
        self.drives.naming = self.jobs.submit(move || {
            Reply::DriveNames(
                drives
                    .into_iter()
                    .filter_map(|drive| Some((drive, local::volume_name(drive)?)))
                    .collect(),
            )
        });
    }

    pub(super) fn names_ready(&mut self, win: &Window, names: HashMap<u8, String>) {
        controls::name_drives(names.clone());
        self.drives.naming = false;
        self.drives.names = names;
        self.places(win, self.area(win));
        self.show_free(win);
        win.repaint(ADDRESS);
        for n in 0..4 {
            win.repaint(LABEL + n);
        }
        if self.cards_visible() {
            for (n, row) in self.visible_drives() {
                self.draw_card(win, n, row);
            }
        } else {
            self.refresh_page_rows(win);
        }
    }

    pub(super) fn read_free(&mut self) {
        let (Some(probe), Some(drive)) = (
            self.drives.probe(),
            self.pane().location.folder().and_then(letter),
        ) else {
            return;
        };
        let known = self.drives.free.is_some_and(|(of, _)| of == drive);
        if self.drives.busy || known && !self.drives.stale {
            return;
        }
        self.drives.stale = false;
        self.drives.busy = self
            .jobs
            .submit(move || Reply::Free(drive, probe(drive).map(|(free, _)| free)));
    }

    pub(super) fn free_ready(&mut self, win: &Window, drive: u8, free: Option<u64>) {
        self.drives.busy = false;
        self.drives.free = Some((drive, free));
        // The user may have gone to another disk in the meantime.
        self.read_free();
        self.show_free(win);
    }

    fn free_text(&self, win: &Window) -> Option<String> {
        let pane = self.pane();
        if self.saved_group().is_some() || self.preview.is_some() || !pane.message.is_empty() {
            return None;
        }
        let path = pane.location.folder()?;
        let drive = letter(path)?;
        let (_, free) = self.drives.free.filter(|(of, _)| *of == drive)?;
        let free = bytes(free?, win.uk());
        let root = format!("{}:", char::from(drive));
        let name = self.drives.name(path).unwrap_or(&root);
        Some(if win.uk() {
            format!("Вільно {free} на {name}")
        } else {
            format!("{free} free on {name}")
        })
    }

    pub(super) fn show_free(&self, win: &Window) {
        // A card lies over the folder and its strip.
        let covered = matches!(
            self.preview,
            Some(Preview::Picture(_) | Preview::Properties | Preview::Link(_))
        );
        let Some([x, y, w, h]) = self.drives.strip.filter(|_| !covered) else {
            self.show_slider(win, [0; 4]);
            return win.hide(FREE);
        };
        let size = self.show_slider(win, [x, y, w, h]);
        if self.cards_visible() && self.pane().is_home() {
            // Here the link to the transfers tells about them itself.
            win.hide(FREE);
            let way = self.show_way(win, [x, y, w, h]);
            return win.place(STATUS, x, y, way - 12 - x, h);
        }
        let w = w - size;
        let text = self
            .queue_text(win)
            .or_else(|| self.browse_size(win))
            .or_else(|| self.phone_status(win))
            .or_else(|| Some((Text::StatusDrive, self.free_text(win)?, WIDTH)))
            .filter(|(kind, ..)| size == 0 || !matches!(kind, Text::StatusDrive));
        match text.filter(|&(.., width)| w >= WIDE - WIDTH + width) {
            Some((kind, text, width)) => {
                win.lettering(FREE, kind);
                win.text(FREE, &text);
                win.place(STATUS, x, y, w - width - 12, h);
                win.place(FREE, x + w - width, y, width, h);
                win.repaint(FREE);
            }
            None => {
                win.hide(FREE);
                win.place(STATUS, x, y, w, h);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::start::settings::Language;
    use std::time::Duration;

    #[test]
    fn a_new_disk_appears_by_itself_and_leaves_again() -> Result<()> {
        let place = |path: &str| ("", "", "\u{eda2}", PathBuf::from(path));
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1184, 896)?;
        let tab = Tab::new(Pane::new(r"C:\missing".into(), "Folder"));
        let mut f = Files::with_tab(&mut win, tab, vec![place(r"Q:\")])?;
        f.layout(&win);
        let second = LOCATION + 1;
        assert!(win.placed(second).is_none());
        f.places_ready(&win, vec![place(r"Q:\"), place(r"R:\")]);
        assert!(win.placed(second).is_some());
        assert!(win.value(second).contains("R:"));
        // The Home page shows it too.
        f.event(&win, Event::Button(HOME))?;
        let drives = |f: &Files| {
            let rows = f.pane().view.links.iter();
            rows.filter(|row| row.is_drive()).count()
        };
        assert_eq!(drives(&f), 2);
        f.places_ready(&win, vec![place(r"Q:\")]);
        assert_eq!(drives(&f), 1);
        assert!(win.placed(second).is_none());
        Ok(())
    }

    /// On Home, at every width and in both languages.
    fn check_way(win: &Window, f: &mut Files, words: [&str; 2]) -> Result<()> {
        for (language, text) in [Language::English, Language::Ukrainian]
            .into_iter()
            .zip(words)
        {
            win.test_language(language);
            for w in [640, 866, 1184, 1584] {
                win.resize_hidden(w, 640)?;
                f.layout(win);
                assert_eq!(win.value(PAGE_QUEUE), text);
                assert!(win.tab_stop(PAGE_QUEUE) && win.placed(FREE).is_none());
                let [x, y, width, height] = win.placed(PAGE_QUEUE).unwrap();
                let [left, _, size, _] = win.placed(STATUS).unwrap();
                assert!(size > 100 && left + size < x, "{w} {text}");
                assert!(x + width <= w && y + height <= 640, "{w} {text}");
            }
        }
        win.test_language(Language::English);
        f.layout(win);
        Ok(())
    }

    #[test]
    fn on_home_one_link_leads_to_the_transfers_and_tells_about_them() -> Result<()> {
        let root = std::env::temp_dir().join(format!("nw-way-{}", std::process::id()));
        for (folder, text) in [("from", "new"), ("to", "old")] {
            std::fs::create_dir_all(root.join(folder))?;
            std::fs::write(root.join(folder).join("a.txt"), text)?;
        }
        let mut win = Window::isolated(Surface::Files)?;
        let tab = Tab::new(Pane::home(&win));
        let mut f = Files::with_tab(&mut win, tab, vec![("", "", "", r"Q:\".into())])?;
        let usual = ["View transfers", "Переглянути операції"];
        check_way(&win, &mut f, usual)?;

        // The question about the equal name stays open, so nothing is replaced.
        let files = vec![root.join("from").join("a.txt")];
        f.receive_files(&win, files, root.join("to"), false, None);
        let asks = [
            "A transfer needs your choice",
            "Операція чекає на ваш вибір",
        ];
        for _ in 0..500 {
            f.ready(&win);
            f.queue_changed(&win);
            if win.value(PAGE_QUEUE) == asks[0] {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        check_way(&win, &mut f, asks)?;
        // The other pages have the usual line, and the link is not there.
        f.event(&win, Event::Button(FAVORITES))?;
        assert!(win.placed(PAGE_QUEUE).is_none());
        assert_eq!(win.value(FREE), asks[0]);
        assert!(win.placed(FREE).is_some());
        f.event(&win, Event::Button(HOME))?;
        assert!(win.placed(FREE).is_none());
        f.event(&win, Event::Button(PAGE_QUEUE))?;
        assert!(f.queue_shown() && win.placed(PAGE_QUEUE).is_none());
        f.end_preview(&win);

        f.queue = Default::default();
        check_way(&win, &mut f, usual)?;
        assert_eq!(std::fs::read(root.join("to").join("a.txt"))?, b"old");
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn only_a_drive_letter_names_a_disk() {
        for (path, expected) in [
            (r"C:\Windows", Some(b'C')),
            (r"d:\", Some(b'D')),
            (r"\\?\E:\folder", Some(b'E')),
            (r"\\server\share\folder", None),
            ("folder", None),
            ("", None),
        ] {
            assert_eq!(letter(Path::new(path)), expected, "{path}");
        }
    }

    #[test]
    fn the_status_bar_names_the_disk_and_yields_to_a_message() -> Result<()> {
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1200, 700)?;
        let places = vec![("", "", "", r"Q:\".into())];
        let mut f = Files::new(&mut win, r"Q:\Folder".into(), places)?;
        f.drives.probe = Some(|drive| (drive == b'Q').then_some((2048, 8192)));
        f.layout(&win);
        f.layout(&win);
        assert!(win.placed(FREE).is_none());
        let Reply::Free(drive, free) = f.jobs.inbox.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!()
        };
        f.free_ready(&win, drive, free);
        assert_eq!(win.value(FREE), "2 KB free on Q:");
        assert!(win.placed(FREE).is_some());
        assert!(f.jobs.inbox.try_recv().is_err());
        f.names_ready(&win, HashMap::from([(b'Q', "Work".into())]));
        assert_eq!(win.value(FREE), "2 KB free on Work");
        assert_eq!(win.value(LOCATION), "Work (Q:), collapsed");
        f.pane_mut().message = "Could not open the folder.".into();
        f.detail(&win);
        assert!(win.placed(FREE).is_none());
        // A folder that was read again asks once more.
        f.drives.stale = true;
        f.layout(&win);
        assert!(f.jobs.inbox.recv_timeout(Duration::from_secs(5)).is_ok());
        Ok(())
    }
}
