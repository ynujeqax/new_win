//! Move the entire tab without rebinding the active native list controls.
//! Directory replies follow their pane's token, never its former position.
use super::*;
use crate::workspace::window::Menu;
use windows::Win32::Foundation::POINT;

impl Files {
    pub(super) fn remove_tab(&mut self, win: &Window, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if self.tabs.len() == 1 {
            win.close();
            return;
        }
        self.tabs.remove(index);
        if index < self.active {
            self.active -= 1;
        }
        self.active = self.active.min(self.tabs.len() - 1);
        self.show_tab(win);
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
        let slot = id - TAB;
        let Some(index) = self.tab_context(win, id, point) else {
            return Ok(());
        };
        let mut menu = Menu::default();
        menu.option(
            LEFT,
            win.tr("Move tab left", "Перемістити вкладку ліворуч"),
            false,
            index > 0,
        )
        .mark("\u{e72b}");
        menu.option(
            RIGHT,
            win.tr("Move tab right", "Перемістити вкладку праворуч"),
            false,
            index + 1 < self.tabs.len(),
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
        // The key closes the tab on screen, not the one of the menu.
        let close = if index == self.active {
            win.tr("Close tab\tCtrl+W", "Закрити вкладку\tCtrl+W")
        } else {
            win.tr("Close tab", "Закрити вкладку")
        };
        menu.action(CLOSE, close).mark("\u{e711}");
        let command = match point {
            Some(p) => menu.at(win, p)?,
            None => menu.show(win, id)?,
        };
        match command {
            LEFT | RIGHT => self.shift_tab(win, index, command == RIGHT),
            DETACH => self.detach(win, index),
            CLOSE => self.change(win, TAB_X + slot),
            _ => {}
        }
        Ok(())
    }
}
