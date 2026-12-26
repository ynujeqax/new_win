//! What has just been done, with a button that takes it back: a small notice
//! in the lower right corner of the files.
use super::*;
use crate::{
    surface::halo,
    theme::corner,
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
const HEIGHT: i32 = 36;
const WIDEST: i32 = 380;
/// To the edges of the list. The bar that scrolls stays free.
const MARGIN: i32 = 14;
/// Before the words, with the mark.
const START: i32 = 36;
/// Around the button, and between it and the words.
const INNER: i32 = 5;
const GAP: i32 = 12;
/// A name with less room than this tells nothing.
const NAME: i32 = 60;

/// Ctrl+Z works without it. It is about the latest change only.
pub(super) struct Offer {
    look: Look,
    /// What the text tells about, if it is one item. It is cut, so that the
    /// whole sentence is seen.
    name: String,
    text: String,
}

/// How wide the words of the notice are.
fn wide(text: &str) -> i32 {
    controls::button_width(text).unwrap_or(WIDEST)
}

impl Offer {
    fn words(&self, win: &Window, room: i32) -> String {
        let Self { name, text, .. } = self;
        if name.is_empty() {
            return text.clone();
        }
        let whole = |name: &str| format!("{name} {text}");
        match chrome::file_caption(name, |name| wide(&whole(name)) <= room) {
            None => whole(name),
            Some(short) if room - wide(text) >= NAME => whole(&short),
            _ => win
                .tr("Moved to the Recycle Bin", "Переміщено до Кошика")
                .into(),
        }
    }
}

impl Files {
    pub(super) fn offer(&mut self, win: &Window, look: Look, name: &str, text: String) {
        let name = name.to_owned();
        self.operations.offer = Some(Offer { look, name, text });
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
        let name = first.file_name().unwrap_or_default().to_string_lossy();
        let (name, text) = if count > 1 {
            let noun = win.noun(
                count as u64,
                ["item", "items"],
                ["об’єкт", "об’єкти", "об’єктів"],
            );
            let text = if win.uk() {
                format!("До Кошика переміщено {count} {noun}")
            } else {
                format!("{count} {noun} moved to the Recycle Bin")
            };
            ("", text)
        } else {
            let text = win.tr("moved to the Recycle Bin", "переміщено до Кошика");
            (&*name, text.to_owned())
        };
        self.offer(win, Look::Recycled, name, text);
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

    /// Where the files are: the only list, or the last one of several.
    fn offer_place(&self, win: &Window) -> [i32; 4] {
        let (a, tab) = (self.area(win), self.tab());
        if tab.panes.len() == 1 {
            let end = self.side_panel(win).map_or(a.x + a.width, |s| s.x);
            return [a.x, 157, end - a.x, a.h - 203];
        }
        let bottom = if self.metadata_visible(win) { 78 } else { 0 };
        let (width, height) = (a.width - 16, Self::grid_height(a.h, bottom));
        let (x, y, w, h) = if tab.zoomed || !self.grid_fits(win) {
            (0, 0, width, height)
        } else {
            tab.bounds(tab.panes.len() - 1, width, height)
        };
        [a.x + 8 + x, 110 + y, w, h]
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
        let undo = win.tr("Undo", "Повернути");
        let button = wide(undo) + 20;
        let end = GAP + button + INNER;
        let [left, top, width, height] = self.offer_place(win);
        let room = (width - 2 * MARGIN).min(WIDEST) - START - end;
        let words = offer.words(win, room);
        let w = START + wide(&words).min(room) + end;
        let (x, y) = (left + width - MARGIN - w, top + height - MARGIN - HEIGHT);
        // Not a point is cut off the last letter at any scale.
        win.lettering(OFFER, Text::Offer(offer.look, end - 4));
        if win.value(OFFER) != words {
            win.text(OFFER, &words);
        }
        win.tool(OFFER_UNDO, Face::Offer(offer.look), "", undo, false);
        win.place(
            OFFER_UNDO,
            x + w - INNER - button,
            y + INNER,
            button,
            HEIGHT - 2 * INNER,
        );
        // The rows go on around its round corners.
        if win.placed(OFFER).is_none_or(|old| old[2] != w) {
            win.hide(OFFER);
            let size = (win.px(x + w) - win.px(x), win.px(y + HEIGHT) - win.px(y));
            let shape = halo::Shape::all(size, win.px(corner::CARD));
            halo::clip(win.child(OFFER), &[shape]);
        }
        win.place(OFFER, x, y, w, HEIGHT);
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
            let rest = win.tr("moved to the Recycle Bin", "переміщено до Кошика");
            let said = |name: &str, room| {
                let offer = Offer {
                    look: Look::Recycled,
                    name: name.into(),
                    text: rest.into(),
                };
                let text = offer.words(&win, room);
                assert!(wide(&text) <= room, "{text}");
                text
            };
            assert_eq!(said("b.txt", 240), format!("b.txt {rest}"));
            for name in ["IMG_20261224_183015_1.jpg", "WWWWWWWWWWWWWWWWWWWWWW.xlsx"] {
                let text = said(name, 240);
                assert!(text.contains('…') && text.ends_with(rest), "{text}");
                assert!(text.contains(&name[name.len() - 4..]), "{text}");
                // Without room for a name the sentence goes on without it.
                let text = said(name, wide(rest) + 20);
                assert_eq!(text.to_lowercase(), rest.to_lowercase());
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
        assert!(
            win.placed(OFFER)
                .is_some_and(|[_, _, w, h]| w < 330 && h == 36)
        );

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
        files.offer(&win, Look::Renamed, "", "2 items renamed".into());
        assert!(win.placed(OFFER).is_some() && win.placed(DETAIL_VIEW).is_some());
        files.event(&win, Event::Timer(OFFER_TIMER))?;
        assert!(win.placed(OFFER).is_none());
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
