//! Move the entire tab without rebinding the active native list controls.
//! Directory replies follow their pane's token, never its former position.
use super::*;
use crate::workspace::window::Menu;
use new_win::files::last;
use windows::Win32::Foundation::POINT;

/// More than anybody closes by mistake.
const CLOSED: usize = 20;

impl Files {
    /// Unlike a tab that has gone to another window, a closed one can come back.
    pub(super) fn close_tab(&mut self, win: &Window, index: usize) {
        if let Some(tab) = self.remove_tab(win, index) {
            self.keep_closed(win, index, tab);
        }
    }

    fn keep_closed(&mut self, win: &Window, index: usize, tab: Tab) {
        self.closed
            .push((index, tab.bare(win.tr("Folder", "Папка"))));
        if self.closed.len() > CLOSED {
            self.closed.remove(0);
        }
    }

    /// All tabs but one, or only those to the right of it. They come back one
    /// by one, from the left.
    pub(super) fn close_others(&mut self, win: &Window, stays: usize, right: bool) {
        self.leave_tab(win);
        let first = if right { stays + 1 } else { 0 };
        for index in (first..self.tabs.len()).rev().filter(|&n| n != stays) {
            let tab = self.tabs.remove(index);
            self.keep_closed(win, index, tab);
        }
        self.active = if right { self.active.min(stays) } else { 0 };
        self.show_tab(win);
    }

    /// Not while a folder is being read, or the copy would stay empty.
    pub(super) fn can_duplicate(&self, index: usize) -> bool {
        let mut panes = self.tabs[index].panes.iter();
        panes.all(|p| p.pending.is_none() && !p.depth.waiting())
    }

    /// The same folders once more, next to them.
    pub(super) fn duplicate_tab(&mut self, win: &Window, index: usize) {
        self.leave_tab(win);
        let tab = self.tabs[index].duplicate();
        self.active = index + 1;
        self.tabs.insert(self.active, tab);
        self.show_tab(win);
    }

    /// Before another tab comes on screen.
    fn leave_tab(&mut self, win: &Window) {
        self.cancel_handoff(win);
        self.finish_filter(win);
        self.remember_tab(win);
    }

    /// The first eight by their numbers and then the last one, as in a browser.
    pub(super) fn number_key(&mut self, win: &Window, key: VIRTUAL_KEY) {
        let last = self.tabs.len() - 1;
        let index = match key {
            VK_9 => last,
            _ => usize::from(key.0 - VK_1.0),
        };
        if index <= last && index != self.active {
            self.leave_tab(win);
            self.active = index;
            self.show_tab(win);
        }
    }

    /// For another window. One without a folder has nothing to come back to.
    pub(super) fn keep_tabs(&self) {
        let pane = |pane: &Pane| pane.location.folder().map_or_default(Path::to_owned);
        let tabs = self.tabs.iter().enumerate().map(|(n, tab)| last::Tab {
            front: n == self.active,
            left: tab.left,
            panes: tab.panes.iter().map(pane).collect(),
        });
        let tabs: Vec<_> = tabs
            .filter(|tab| tab.panes.iter().any(|p| !p.as_os_str().is_empty()))
            .collect();
        if let Some(store) = self.command_store().filter(|_| !tabs.is_empty()) {
            // Without them the window still has to close.
            let _ = last::keep(&store.0, tabs);
        }
    }

    /// The tabs of the window that was closed last.
    fn recall_tabs(&mut self, win: &Window) {
        let Some(store) = self.command_store() else {
            return;
        };
        let tabs = last::take(&store.0).unwrap_or_default();
        if tabs.is_empty() {
            return;
        }
        let alone = self.tabs.len() == 1 && self.tab().panes.len() == 1 && self.pane().is_home();
        let mut front = self.tabs.len();
        for old in tabs {
            let index = self.tabs.len();
            if old.front {
                front = index;
            }
            let panes = old.panes.into_iter().map(|path| {
                if path.as_os_str().is_empty() {
                    Pane::home(win)
                } else {
                    Pane::new(path, win.tr("Folder", "Папка"))
                }
            });
            let tab = Tab {
                panes: panes.collect(),
                left: old.left,
                ..Tab::new(Pane::home(win))
            };
            self.bring_tab(win, index, tab);
        }
        self.remember_tab(win);
        self.active = front;
        if alone {
            self.tabs.remove(0);
            self.active -= 1;
        }
        self.show_tab(win);
    }

    /// The tab that was closed last, in its old place.
    pub(super) fn reopen_tab(&mut self, win: &Window) {
        match self.closed.pop() {
            Some((index, tab)) => self.bring_tab(win, index, tab),
            None => self.recall_tabs(win),
        }
    }

    /// Its folders are read again.
    fn bring_tab(&mut self, win: &Window, index: usize, tab: Tab) {
        self.cancel_handoff(win);
        self.remember_tab(win);
        self.active = index.min(self.tabs.len());
        let pane = tab.active;
        self.tabs.insert(self.active, tab);
        self.show_tab(win);
        for index in 0..self.tab().panes.len() {
            self.activate_pane(win, index);
            self.action(win, REFRESH);
        }
        self.activate_pane(win, pane);
    }

    pub(super) fn remove_tab(&mut self, win: &Window, index: usize) -> Option<Tab> {
        if index >= self.tabs.len() {
            return None;
        }
        if self.tabs.len() == 1 {
            win.close();
            return None;
        }
        let tab = self.tabs.remove(index);
        if index < self.active {
            self.active -= 1;
        }
        self.active = self.active.min(self.tabs.len() - 1);
        self.show_tab(win);
        Some(tab)
    }

    pub(super) fn move_tab(&mut self, win: &Window, from: usize, to: usize) {
        if from == to || from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        win.turn_page();
        let focus = win.focused();
        self.cancel_handoff(win);
        let old_offset = self.tab_offset;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = moved_index(self.active, from, to);
        self.newer = 0;
        self.layout_tabs(win, self.area(win).w);

        let base = match focus {
            TAB..TAB_END => TAB,
            TAB_X..TAB_X_END => TAB_X,
            _ => return,
        };
        let old = old_offset + usize::from(focus - base);
        let next = moved_index(old, from, to)
            .checked_sub(self.tab_offset)
            .filter(|&slot| slot < TAB_SLOTS)
            .map(|slot| base + slot as u16)
            .filter(|&id| win.tab_stop(id));
        win.focus(next.unwrap_or(self.list()));
    }

    pub(super) fn shift_tab(&mut self, win: &Window, index: usize, right: bool) {
        let to = index.saturating_add_signed(if right { 1 } else { -1 });
        self.move_tab(win, index, to);
    }

    pub(super) fn tab_menu(&mut self, win: &Window, id: u16, point: Option<POINT>) -> Result<()> {
        const LEFT: u16 = 1;
        const RIGHT: u16 = 2;
        const CLOSE: u16 = 3;
        const DETACH: u16 = 4;
        const REOPEN: u16 = 5;
        const DUPLICATE: u16 = 6;
        const OTHERS: u16 = 7;
        const BEHIND: u16 = 8;
        let slot = id - TAB;
        let Some(index) = self.tab_context(win, id, point) else {
            return Ok(());
        };
        let more = index + 1 < self.tabs.len();
        // The keys are for the tab on screen, not for the one of the menu.
        let keys = |name: &'static str| {
            let own = name.split('\t').next().unwrap_or_default();
            if index == self.active { name } else { own }
        };
        let mut menu = Menu::default();
        menu.option(
            DUPLICATE,
            win.tr("Duplicate tab", "Дублювати вкладку"),
            false,
            self.can_duplicate(index),
        )
        .mark("\u{e8c8}");
        menu.option(
            LEFT,
            keys(win.tr(
                "Move tab left\tCtrl+Shift+PgUp",
                "Перемістити вкладку ліворуч\tCtrl+Shift+PgUp",
            )),
            false,
            index > 0,
        )
        .mark("\u{e72b}");
        menu.option(
            RIGHT,
            keys(win.tr(
                "Move tab right\tCtrl+Shift+PgDn",
                "Перемістити вкладку праворуч\tCtrl+Shift+PgDn",
            )),
            false,
            more,
        )
        .mark("\u{e72a}");
        menu.option(
            DETACH,
            self.search_move_hint(win, index).unwrap_or_else(|| {
                win.tr("Move tab to a new window", "Перенести вкладку в нове вікно")
            }),
            false,
            self.handoff.is_none() && self.can_detach(index),
        )
        .mark("\u{e8a7}");
        menu.separator();
        let close = keys(win.tr("Close tab\tCtrl+W", "Закрити вкладку\tCtrl+W"));
        menu.action(CLOSE, close).mark("\u{e711}");
        menu.option(
            OTHERS,
            win.tr("Close other tabs", "Закрити інші вкладки"),
            false,
            self.tabs.len() > 1,
        )
        .mark("\u{f2d3}");
        menu.option(
            BEHIND,
            win.tr("Close tabs to the right", "Закрити вкладки праворуч"),
            false,
            more,
        )
        .mark("\u{f2d4}");
        menu.separator();
        self.reopen_command(win, &mut menu, REOPEN);
        let command = match point {
            Some(p) => menu.at(win, p)?,
            None => menu.show(win, id)?,
        };
        match command {
            LEFT | RIGHT => self.shift_tab(win, index, command == RIGHT),
            DETACH => self.detach(win, index),
            CLOSE => self.change(win, TAB_X + slot),
            REOPEN => self.reopen_tab(win),
            DUPLICATE => self.duplicate_tab(win, index),
            OTHERS | BEHIND => self.close_others(win, index, command == BEHIND),
            _ => {}
        }
        Ok(())
    }

    pub(super) fn reopen_command(&self, win: &Window, menu: &mut Menu, id: u16) {
        let earlier = self.closed.is_empty()
            && self
                .command_store()
                .is_some_and(|store| last::any(&store.0));
        let reopen = if earlier {
            win.tr(
                "Tabs of the last window\tCtrl+Shift+T",
                "Вкладки минулого вікна\tCtrl+Shift+T",
            )
        } else {
            win.tr(
                "Reopen closed tab\tCtrl+Shift+T",
                "Відкрити закриту вкладку\tCtrl+Shift+T",
            )
        };
        let can = earlier || !self.closed.is_empty();
        menu.option(id, reopen, false, can).mark("\u{e7a7}");
    }
}
