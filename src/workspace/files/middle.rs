//! The middle button of the mouse, as in a browser: a folder opens in a tab
//! behind this one, and a tab closes.
use super::*;
use crate::workspace::{controls, window::Menu};
use new_win::{files::bookmarks::Link, native::shell::operations::Source};
use windows::Win32::{
    Foundation::POINT,
    Graphics::Gdi::ClientToScreen,
    UI::WindowsAndMessaging::{MSG, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_MBUTTONUP},
};

/// What was pressed. The button has to be released over the same thing.
pub(super) enum Aim {
    /// The place of a tab in the row, and how many there are.
    Tab(u16, usize),
    Folder(PathBuf, Option<reads::Expected>),
    Page(CollectionPage),
}

impl Aim {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Tab(a, all), Self::Tab(b, now)) => a == b && all == now,
            (Self::Folder(a, _), Self::Folder(b, _)) => a == b,
            (Self::Page(a), Self::Page(b)) => a == b,
            _ => false,
        }
    }

    pub(super) fn link(link: &Link) -> Option<Self> {
        match link {
            Link::Standard(_, path) => {
                (!path.as_os_str().is_empty()).then(|| Self::Folder(path.clone(), None))
            }
            Link::Item(item) => Self::item(item),
        }
    }

    pub(super) fn target(target: &home::Target) -> Option<Self> {
        match target {
            home::Target::Link(link) => Self::link(link),
            home::Target::Drive(path) => Some(Self::Folder(path.clone(), None)),
            home::Target::Recent(_) => None,
        }
    }

    fn item(item: &Item) -> Option<Self> {
        let expected = Some(reads::Expected::Item(item.clone()));
        item.is_directory()
            .then(|| Self::Folder(item.path().to_owned(), expected))
    }
}

impl Files {
    pub(super) fn middle_pointer(&mut self, win: &Window, id: u16, msg: &MSG) -> bool {
        match msg.message {
            WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => self.middle = self.aim(win, id, msg),
            WM_MBUTTONUP => {
                let pressed = self.middle.take();
                let Some(aim) = self
                    .aim(win, id, msg)
                    .filter(|aim| pressed.is_some_and(|old| old.same(aim)))
                else {
                    return false;
                };
                self.open_aside(win, aim, false);
                return true;
            }
            _ => {}
        }
        false
    }

    /// The command for a folder that is not a row of the open one.
    pub(super) fn aside_command(win: &Window, menu: &mut Menu) {
        menu.action(
            OPEN_TAB,
            win.tr("Open in new tab", "Відкрити в новій вкладці"),
        )
        .mark("\u{e710}");
    }

    /// In a tab next to this one, on screen at once or behind it.
    pub(super) fn open_aside(&mut self, win: &Window, aim: Aim, front: bool) {
        let (pane, expected) = match aim {
            Aim::Tab(slot, _) => return self.action(win, TAB_X + slot),
            Aim::Folder(path, expected) => {
                let pane = Pane::new(path, win.tr("Folder", "Папка"));
                (pane, Some(expected))
            }
            Aim::Page(page) => {
                let mut pane = Pane::home(win);
                let position = pane.position();
                pane.location.visit_page(Move::Open, page, position);
                pane.location.clear_history();
                (pane, None)
            }
        };
        if front {
            self.cancel_handoff(win);
            self.finish_filter(win);
            self.remember_tab(win);
            self.active += 1;
            self.tabs.insert(self.active, Tab::new(pane));
            self.show_tab(win);
            if let Some(expected) = expected {
                self.initial_read(win, None, expected);
            }
            return;
        }
        // The tabs behind stand in the order in which they were opened.
        win.turn_page();
        self.newer += 1;
        let index = (self.active + self.newer).min(self.tabs.len());
        self.tabs.insert(index, Tab::new(pane));
        self.layout_tabs(win, self.area(win).w);
        if let Some(expected) = expected {
            self.read_behind(win, index, expected);
        }
    }

    fn aim(&self, win: &Window, id: u16, msg: &MSG) -> Option<Aim> {
        if (TAB..TAB_X_END).contains(&id) {
            return Some(Aim::Tab((id - TAB) % TAB_SLOTS as u16, self.tabs.len()));
        }
        if self.handoff.is_some() || self.arrival.is_some() {
            return None;
        }
        if id == ADDRESS {
            // A folder of an archive or of a phone has no tab of its own.
            let own = !self.archive_shown() && !self.phone_shown();
            let folder = own.then(|| {
                let x = i32::from(msg.lParam.0 as i16);
                controls::address::folder_at(win.child(ADDRESS), x)
            });
            return Some(Aim::Folder(folder??, None));
        }
        if let Some(aim) = self.side_aim(id) {
            return Some(aim);
        }
        if self.preview.is_some() {
            return None;
        }
        let (pane, row) = if self.cards_visible() {
            (self.pane(), self.cards.index(id)?)
        } else {
            let pane = self.tab().panes.get(usize::from(id.checked_sub(LIST)?))?;
            let mut at = POINT {
                x: i32::from(msg.lParam.0 as i16),
                y: i32::from((msg.lParam.0 >> 16) as i16),
            };
            let _ = unsafe { ClientToScreen(msg.hwnd, &mut at) };
            (pane, win.row_at(id, at)?)
        };
        if !pane.ready() {
            return None;
        }
        if pane.is_page() {
            return Aim::target(&pane.view.links.get(row)?.target);
        }
        match pane.source(row)? {
            Source::Found(item) => Aim::item(&item),
            Source::Listed(row) => row.is_directory().then(|| {
                Aim::Folder(
                    row.path().to_owned(),
                    Some(reads::Expected::Row(row.clone())),
                )
            }),
            Source::Named(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use windows::core::Result;

    #[test]
    fn the_middle_button_opens_folders_behind_and_closes_tabs() -> Result<()> {
        let root = std::env::temp_dir().join(format!("nw-middle-{}", std::process::id()));
        for name in ["One", "Two"] {
            fs::create_dir_all(root.join(name).join("Inner"))?;
        }
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1200, 700)?;
        let places = ["One", "Two"].map(|name| ("", "", "", root.join(name)));
        let mut f = Files::new(&mut win, root.clone(), places.to_vec())?;
        let send = |f: &mut Files, message, id| {
            let msg = MSG {
                hwnd: win.child(id),
                message,
                ..Default::default()
            };
            f.filter_pointer(&win, id, &msg)
        };
        f.layout(&win);
        let front = f.pane().location.path.clone();
        for id in [LOCATION, LOCATION + 1] {
            assert!(!send(&mut f, WM_MBUTTONDOWN, id));
            assert!(send(&mut f, WM_MBUTTONUP, id));
        }
        let paths = |f: &Files| -> Vec<_> {
            let path = |tab: &Tab| tab.pane().location.path.clone();
            f.tabs.iter().map(path).collect()
        };
        let all = [front.clone(), root.join("One"), root.join("Two")];
        assert_eq!((f.active, paths(&f)), (0, all.to_vec()));
        while f.tabs[1..].iter().any(|tab| tab.pane().pending.is_some()) {
            if let Reply::Directory(token, movement, path, result) = f.next_reply() {
                f.directory(&win, token, movement, path, result);
            }
        }
        assert!(f.tabs[1..].iter().all(|tab| tab.pane().ready()));
        assert_eq!(f.tabs[2].pane().view.len(), 1);

        // Released over another tab the button does nothing.
        assert!(!send(&mut f, WM_MBUTTONDOWN, TAB + 1));
        assert!(!send(&mut f, WM_MBUTTONUP, TAB + 2));
        assert!(!send(&mut f, WM_MBUTTONUP, TAB + 1));
        assert_eq!(f.tabs.len(), 3);
        // The second press of a quick pair comes as a double click.
        for kind in [WM_MBUTTONDOWN, WM_MBUTTONDBLCLK] {
            assert!(!send(&mut f, kind, TAB + 1));
            assert!(send(&mut f, WM_MBUTTONUP, TAB_X + 1));
        }
        assert_eq!((f.active, paths(&f)), (0, vec![front]));
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
