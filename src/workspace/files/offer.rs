//! What has just been done, with a button that takes it back: over the
//! list, or at the end of the details.
use super::*;
use crate::{
    theme::size,
    workspace::{
        chrome::{self, Face, Offer as Look, Text},
        controls,
    },
};
use new_win::native::shell::undo::Undo;
use windows::Win32::{
    Foundation::POINT,
    UI::{
        Accessibility::NotifyWinEvent,
        WindowsAndMessaging::{
            EVENT_SYSTEM_ALERT, GetCursorPos, IsWindowVisible, OBJID_CLIENT, WindowFromPoint,
        },
    },
};

const LIFETIME: u32 = 10_000;
const CARD: i32 = 464;

/// Ctrl+Z works without it. It is about the latest change only.
pub(super) struct Offer {
    look: Look,
    text: String,
}

impl Files {
    pub(super) fn offer(&mut self, win: &Window, look: Look, text: String) {
        self.operations.offer = Some(Offer { look, text });
        win.timer(OFFER_TIMER, LIFETIME);
        self.detail(win);
        let note = win.child(OFFER);
        unsafe {
            if IsWindowVisible(note).as_bool() {
                NotifyWinEvent(EVENT_SYSTEM_ALERT, note, OBJID_CLIENT.0, 0);
            }
        }
    }

    pub(super) fn offer_recycled(&mut self, win: &Window, undo: &Undo) {
        let Some((first, count)) = undo.recycled() else {
            return;
        };
        let text = if count > 1 {
            let noun = win.noun(
                count as u64,
                ["item", "items"],
                ["об’єкт", "об’єкти", "об’єктів"],
            );
            if win.uk() {
                format!("До Кошика переміщено {count} {noun}")
            } else {
                format!("{count} {noun} moved to the Recycle Bin")
            }
        } else {
            Self::recycled_text(
                win,
                &first.file_name().unwrap_or_default().to_string_lossy(),
            )
        };
        self.offer(win, Look::Card, text);
    }

    /// The name is cut, so that the whole sentence is seen between the mark
    /// and the button.
    fn recycled_text(win: &Window, name: &str) -> String {
        let rest = win.tr("moved to the Recycle Bin", "переміщено до Кошика");
        let short = chrome::file_caption(name, |name| {
            let width = controls::bare_width(&format!("{name} {rest}"), false) - 32;
            width <= CARD - 52 - 126
        });
        format!("{} {rest}", short.as_deref().unwrap_or(name))
    }

    pub(super) fn end_offer(&mut self, win: &Window) {
        win.stop_timer(OFFER_TIMER);
        if self.operations.offer.take().is_some() {
            self.detail(win);
        }
    }

    pub(super) fn offer_timer(&mut self, win: &Window) {
        let mut point = POINT::default();
        let under = unsafe {
            let _ = GetCursorPos(&mut point);
            WindowFromPoint(point)
        };
        let used = win.focused() == OFFER_UNDO
            || [OFFER, OFFER_UNDO].iter().any(|&id| win.child(id) == under);
        if !used {
            self.end_offer(win);
        }
    }

    /// The end of the details, if the offer belongs there.
    pub(super) fn offer_strip(&self, win: &Window) -> Option<[i32; 4]> {
        let offer = self.operations.offer.as_ref()?;
        let pane = self.pane();
        let chosen = pane.grouped() || pane.entry().is_some();
        if matches!(offer.look, Look::Card) || !chosen || self.kept_here().is_some() {
            return None;
        }
        let side = self.side_panel(win)?;
        let (x, w) = (side.x + size::DETAILS, side.w - 2 * size::DETAILS);
        Some([x, side.y + side.h - 66, w, 48])
    }

    pub(super) fn show_offer(&self, win: &Window) {
        let covered = self.preview.is_some() || self.saved_group().is_some() || self.own_page();
        let Some(offer) = self.operations.offer.as_ref().filter(|_| !covered) else {
            if win.focused() == OFFER_UNDO {
                win.focus(self.content_focus());
            }
            win.hide(OFFER_UNDO);
            win.hide(OFFER);
            return;
        };
        let strip = self.offer_strip(win);
        let look = if strip.is_some() {
            offer.look
        } else {
            Look::Card
        };
        let [x, y, w, h] = strip.unwrap_or_else(|| {
            let a = self.area(win);
            let end = self.side_panel(win).map_or(a.x + a.width, |s| s.x);
            let w = (end - a.x - 24).min(CARD);
            let bottom = if self.tab().panes.len() > 1 && self.metadata_visible(win) {
                78
            } else {
                0
            };
            [a.x + (end - a.x - w) / 2, a.h - 137 - bottom, w, 65]
        });
        let (high, gap) = match look {
            Look::Card => (32, 17),
            _ => (30, 9),
        };
        win.lettering(OFFER, Text::Offer(look));
        if win.value(OFFER) != offer.text {
            win.text(OFFER, &offer.text);
        }
        let name = win.tr("Undo", "Повернути");
        let wide = controls::command_width(name, false);
        win.tool(OFFER_UNDO, Face::Offer(look), "", name, false);
        win.place(
            OFFER_UNDO,
            x + w - gap - wide,
            y + (h - high) / 2,
            wide,
            high,
        );
        win.place(OFFER, x, y, w, h);
        win.repaint(OFFER);
    }

    pub(super) fn offer_key(&mut self, win: &Window, key: VIRTUAL_KEY) -> bool {
        match key {
            VK_RETURN => self.change_files(win, operations::UNDO),
            VK_ESCAPE => {
                win.focus(self.content_focus());
                self.end_offer(win);
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::start::settings::Language;
    use std::{fs, time::Duration};
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

    #[test]
    fn the_sentence_about_a_long_name_keeps_its_end() -> Result<()> {
        let win = Window::isolated(Surface::Files)?;
        for language in [Language::English, Language::Ukrainian] {
            win.test_language(language);
            let rest = win.tr(" moved to the Recycle Bin", " переміщено до Кошика");
            assert_eq!(Files::recycled_text(&win, "b.txt"), format!("b.txt{rest}"));
            for name in ["IMG_20261224_183015.jpg", "WWWWWWWWWWWWWWWWWWWWWW.xlsx"] {
                let text = Files::recycled_text(&win, name);
                assert!(text.contains('…') && text.ends_with(rest), "{text}");
                assert!(text.contains(&name[name.len() - 4..]), "{text}");
                assert!(controls::bare_width(&text, false) - 32 <= 286, "{text}");
            }
        }
        Ok(())
    }

    #[test]
    fn a_file_comes_back_from_the_recycle_bin_selected() -> Result<()> {
        let root = std::env::temp_dir().join(format!("nw-offer-{}", std::process::id()));
        let _swept = shell::bin::Swept::new(&root);
        fs::create_dir_all(&root).unwrap();
        for name in ["a.txt", "b.txt"] {
            fs::write(root.join(name), name).unwrap();
        }
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1584, 960)?;
        let mut files = Files::new(&mut win, root.clone(), vec![])?;
        files.sync(&win);
        files.initial_read(&win, None, None);
        settle(&mut files, &win, |f| f.pane().ready());
        assert!(win.placed(OFFER).is_none());
        win.rows(LIST, files.pane().view.clone(), Some(1), true);
        files.select(&win, LIST);
        files.change_files(&win, operations::RECYCLE);
        settle(&mut files, &win, |f| f.operations.offer.is_some());
        assert!(!root.join("b.txt").exists());
        assert_eq!(win.value(OFFER), "b.txt moved to the Recycle Bin");
        let [x, _, w, h] = win.placed(OFFER).unwrap();
        let end = files.side_panel(&win).map_or(1574, |s| s.x);
        assert!((w, h) == (464, 65) && (2 * x + w - 217 - end).abs() <= 2);

        // The button works from another tab too.
        files.action(&win, ADD_TAB);
        files.event(&win, Event::Button(OFFER_UNDO))?;
        settle(&mut files, &win, |_| root.join("b.txt").exists());
        assert!(win.placed(OFFER).is_none() && win.placed(OFFER_UNDO).is_none());
        files.active = 0;
        files.show_tab(&win);
        files.action(&win, REFRESH);
        settle(&mut files, &win, |f| f.pane().ready());

        win.rows(LIST, files.pane().view.clone(), Some(1), true);
        files.select(&win, LIST);
        files.change_files(&win, operations::RECYCLE);
        settle(&mut files, &win, |f| f.operations.offer.is_some());
        assert!(files.offer_key(&win, VK_RETURN));
        settle(&mut files, &win, |f| {
            f.pane().ready() && f.pane().entry().is_some_and(|e| e.name == "b.txt")
        });
        assert!(root.join("b.txt").exists() && win.placed(OFFER).is_none());

        // The time is over, and the change can still be taken back.
        files.offer(&win, Look::Done, "2 items renamed".into());
        let [x, _, _, h] = win.placed(OFFER).unwrap();
        assert!(h == 48 && x > files.side_panel(&win).unwrap().x);
        assert!(win.placed(DETAIL_VIEW).is_none());
        files.event(&win, Event::Timer(OFFER_TIMER))?;
        assert!(win.placed(OFFER).is_none() && win.placed(DETAIL_VIEW).is_some());
        drop(files);
        fs::remove_dir_all(root).unwrap();
        Ok(())
    }

    #[test]
    fn the_quick_look_deletes_a_file_goes_on_and_brings_it_back() -> Result<()> {
        let root = std::env::temp_dir().join(format!("nw-look-{}", std::process::id()));
        let _swept = shell::bin::Swept::new(&root);
        fs::create_dir_all(&root).unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            fs::write(root.join(name), name).unwrap();
        }
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1584, 960)?;
        let mut f = Files::new(&mut win, root.clone(), vec![])?;
        f.sync(&win);
        f.initial_read(&win, None, None);
        settle(&mut f, &win, |f| f.pane().ready());
        let here = |f: &Files| {
            f.pane()
                .entry()
                .map(|e| e.name.to_string_lossy().into_owned())
        };
        let shows = |f: &Files, name: &str, count: usize| {
            let look = matches!(f.preview, Some(Preview::Picture(_)));
            look && f.preview_job.is_none()
                && !f.watch.follow
                && here(f).is_some_and(|n| n == name)
                && f.pane().view.len() == count
        };
        win.rows(LIST, f.pane().view.clone(), Some(1), true);
        f.select(&win, LIST);
        f.preview(&win);
        settle(&mut f, &win, |f| shows(f, "b.txt", 3));
        assert!(win.tab_stop(PIC_BIN));

        // The words of a search in the text are not a file.
        assert!(!f.key(&win, VK_DELETE, PIC_FIND) && here(&f).unwrap() == "b.txt");
        assert!(f.key(&win, VK_DELETE, PREVIEW));
        settle(&mut f, &win, |f| shows(f, "c.txt", 2));
        assert!(!root.join("b.txt").exists() && root.join("c.txt").exists());
        assert!(win.value(PREVIEW) == "c.txt" && win.value(PICTURE).contains("Ctrl+Z"));
        let enabled = |id| unsafe { IsWindowEnabled(win.child(id)).as_bool() };
        assert!(enabled(PREVIEW_PREV) && !enabled(PREVIEW_NEXT));
        // After the last file comes the one before it.
        f.event(&win, Event::Button(PIC_BIN))?;
        settle(&mut f, &win, |f| shows(f, "a.txt", 1));
        assert!(!root.join("c.txt").exists() && !enabled(PREVIEW_PREV));

        f.bring_back(&win);
        settle(&mut f, &win, |f| shows(f, "c.txt", 2));
        assert!(root.join("c.txt").exists() && !win.value(PICTURE).contains("Ctrl+Z"));
        assert!(win.value(PREVIEW) == "c.txt" && win.selection(LIST) == Some(1));
        f.bring_back(&win);
        settle(&mut f, &win, |f| shows(f, "b.txt", 3));
        // Nothing else is taken back from here.
        f.bring_back(&win);
        assert!(!f.watch.follow && f.operations.idle());

        // Without another file the folder is on show again.
        for name in ["a.txt", "c.txt"] {
            fs::remove_file(root.join(name)).unwrap();
        }
        f.end_preview(&win);
        f.action(&win, REFRESH);
        settle(&mut f, &win, |f| {
            f.pane().ready() && f.pane().view.len() == 1
        });
        win.rows(LIST, f.pane().view.clone(), Some(0), true);
        f.select(&win, LIST);
        f.preview(&win);
        settle(&mut f, &win, |f| shows(f, "b.txt", 1));
        f.recycle_shown(&win);
        settle(&mut f, &win, |f| f.operations.offer.is_some());
        assert!(f.preview.is_none() && !root.join("b.txt").exists());
        assert!(win.placed(OFFER).is_some() && !f.watch.follow);
        drop(f);
        fs::remove_dir_all(root).unwrap();
        Ok(())
    }

    #[track_caller]
    fn settle(files: &mut Files, win: &Window, done: impl Fn(&Files) -> bool) {
        for _ in 0..300 {
            files.ready(win);
            if done(files) && files.operations.settled() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the change did not finish");
    }
}
