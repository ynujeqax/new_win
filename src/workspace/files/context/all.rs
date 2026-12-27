//! Every command that can be used now in one window: to find one by a word and
//! to learn its keys.
use super::*;
use crate::message::find;

/// The row of a menu that opens the window.
pub(in crate::workspace::files) const ALL: u16 = 19_987;
// The other numbers are those of the buttons and rows that do the same.
const REOPEN: u16 = ALL - 1;
const WINDOW: u16 = REOPEN - 1;
const SELECT_ALL: u16 = WINDOW - 1;
const NEXT_PANE: u16 = SELECT_ALL - 1;
const LEFT: u16 = NEXT_PANE - 1;
const RIGHT: u16 = LEFT - 1;
const INVERT: u16 = 19_990;
const SIDE: u16 = INVERT + 1;
const DUPLICATE: u16 = SIDE + 1;
const OTHERS: u16 = DUPLICATE + 1;
const BEHIND: u16 = OTHERS + 1;

/// The menu that has a command.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum From {
    /// It is about something in the folder, or the folder itself.
    Target(usize),
    Window,
    Places,
}

impl Files {
    pub(in crate::workspace::files) fn all_command(&self, win: &Window, menu: &mut Menu) {
        menu.action(ALL, win.tr("All commands…\tF1", "Усі команди…\tF1"))
            .mark("\u{e8fd}");
    }

    pub(in crate::workspace::files) fn all_commands(&mut self, win: &Window) -> Result<()> {
        self.finish_filter(win);
        let shown = self.shown();
        let pins = self.saved.pins().clone();
        let pins = pins.items(Collection::Pinned);
        let (mut targets, items, sources) = self.every_command(win, pins);
        let Some(n) = find::show(win.handle, win.uk(), &items)? else {
            return Ok(());
        };
        self.read_commands();
        let id = items[n].row.id as u16;
        match sources[n] {
            From::Target(n) => {
                let (target, place) = targets.swap_remove(n);
                self.chosen(win, id, target, shown, place, None)?;
            }
            From::Window => self.window_command(win, id)?,
            From::Places => self.place_chosen(win, id, pins),
        }
        Ok(())
    }

    pub(super) fn every_command(
        &mut self,
        win: &Window,
        pins: &[Link],
    ) -> (Vec<(Target, Place)>, Vec<find::Item>, Vec<From>) {
        let pane = self.pane();
        let row = pane.selection.rows.first().copied().or(pane.selected());
        let item = row.and_then(|row| self.context_target(win, self.list(), Some(row)));
        let folder = self.folder_target(win);
        let (mut targets, mut menus, mut heads) = (Vec::new(), Vec::new(), Vec::new());
        for target in item.into_iter().chain(folder) {
            if let Some((menu, place)) = self.menu_for(win, &target) {
                heads.push(menu.heading().to_owned());
                menus.push((From::Target(targets.len()), menu));
                targets.push((target, place));
            }
        }
        menus.push((From::Window, self.window_rows(win)));
        let mut places = self.place_rows(win, pins);
        places.name(win.tr("Locations", "Розташування"));
        menus.push((From::Places, places));
        let (mut items, mut sources) = (Vec::<find::Item>::new(), Vec::new());
        for (from, menu) in menus {
            for item in menu.commands(win) {
                let id = item.row.id as u16;
                // The same thing in the menu of the file and in that of the folder.
                let twice = (from == From::Window || about_view(id))
                    && items.iter().any(|other| other.row.id == item.row.id)
                    || id == GALLERY && !targets.is_empty();
                if id != ALL && !twice {
                    items.push(item);
                    sources.push(from);
                }
            }
        }
        // The name of the file or of the folder tells equal commands apart.
        let names: Vec<_> = items.iter().map(|item| item.row.label.clone()).collect();
        for (item, from) in items.iter_mut().zip(&sources) {
            let own = matches!(from, From::Target(n) if heads[*n] == item.from);
            let mut equal = names.iter().filter(|name| **name == item.row.label);
            if own && equal.nth(1).is_none() {
                item.from.clear();
            }
        }
        (targets, items, sources)
    }

    /// What the window can do in any folder and on any page.
    fn window_rows(&self, win: &Window) -> Menu {
        let pane = self.pane();
        let mut menu = Menu::default();
        for (id, name, mark) in [
            (BACK, win.tr("Back\tAlt+←", "Назад\tAlt+←"), "\u{e72b}"),
            (NEXT, win.tr("Forward\tAlt+→", "Вперед\tAlt+→"), "\u{e72a}"),
            (UP, win.tr("Up\tAlt+↑", "Вище\tAlt+↑"), "\u{e74a}"),
        ] {
            menu.option(id, name, false, win.enabled(id)).mark(mark);
        }
        menu.action(REFRESH, win.tr("Refresh\tF5", "Оновити\tF5"))
            .mark("\u{e72c}");
        let name = win.tr("Enter an address\tCtrl+L", "Ввести адресу\tCtrl+L");
        menu.action(ADDRESS, name).mark("\u{e70f}");
        menu.action(FIND, win.tr("Search\tCtrl+F", "Пошук\tCtrl+F"))
            .mark("\u{e721}");
        let folder = !pane.is_page() && self.preview.is_none();
        menu.option(
            SELECT_ALL,
            win.tr("Select all\tCtrl+A", "Вибрати все\tCtrl+A"),
            false,
            folder && pane.ready() && pane.view.multiple(),
        )
        .mark("\u{e8b3}");
        menu.option(
            INVERT,
            win.tr(
                "Invert selection\tCtrl+Shift+A",
                "Вибрати навпаки\tCtrl+Shift+A",
            ),
            false,
            folder && pane.ready() && pane.view.multiple(),
        )
        .mark("\u{e8b3}");
        menu.option(
            DETAILS,
            win.tr("Details", "Відомості"),
            self.metadata_visible(win),
            folder,
        )
        .mark("\u{e946}");
        menu.action(SIDE, win.tr("Navigation", "Навігація"))
            .mark("\u{e700}");
        self.window_commands(win, &mut menu);
        let (tabs, at) = (self.tabs.len(), self.active);
        for (id, name, mark, can) in [
            (
                NEXT_TAB,
                win.tr("Next tab\tCtrl+Tab", "Наступна вкладка\tCtrl+Tab"),
                "\u{e76c}",
                tabs > 1,
            ),
            (
                PREV_TAB,
                win.tr(
                    "Previous tab\tCtrl+Shift+Tab",
                    "Попередня вкладка\tCtrl+Shift+Tab",
                ),
                "\u{e76b}",
                tabs > 1,
            ),
            (
                LEFT,
                win.tr(
                    "Move tab left\tCtrl+Shift+PgUp",
                    "Перемістити вкладку ліворуч\tCtrl+Shift+PgUp",
                ),
                "\u{e72b}",
                at > 0,
            ),
            (
                RIGHT,
                win.tr(
                    "Move tab right\tCtrl+Shift+PgDn",
                    "Перемістити вкладку праворуч\tCtrl+Shift+PgDn",
                ),
                "\u{e72a}",
                at + 1 < tabs,
            ),
            (
                DUPLICATE,
                win.tr("Duplicate tab", "Дублювати вкладку"),
                "\u{e8c8}",
                self.can_duplicate(at),
            ),
            (
                OTHERS,
                win.tr("Close other tabs", "Закрити інші вкладки"),
                "\u{f2d3}",
                tabs > 1,
            ),
            (
                BEHIND,
                win.tr("Close tabs to the right", "Закрити вкладки праворуч"),
                "\u{f2d4}",
                at + 1 < tabs,
            ),
            (
                NEXT_PANE,
                win.tr("Next pane\tF6", "Наступна область\tF6"),
                "\u{e89f}",
                self.tab().panes.len() > 1,
            ),
            (
                WINDOW,
                win.tr("New window\tCtrl+N", "Нове вікно\tCtrl+N"),
                "\u{e78b}",
                pane.ready(),
            ),
        ] {
            menu.option(id, name, false, can).mark(mark);
        }
        self.reopen_command(win, &mut menu, REOPEN);
        menu
    }

    pub(super) fn window_command(&mut self, win: &Window, id: u16) -> Result<()> {
        match id {
            ADDRESS | FIND => self.edit_field(win, id),
            SELECT_ALL => {
                win.focus(self.list());
                self.select_all_rows(win, self.list());
            }
            INVERT => {
                win.focus(self.list());
                self.invert_rows(win, self.list());
            }
            SIDE => self.toggle_navigation(win)?,
            REOPEN => self.reopen_tab(win),
            LEFT | RIGHT => self.shift_tab(win, self.active, id == RIGHT),
            DUPLICATE => self.duplicate_tab(win, self.active),
            OTHERS | BEHIND => self.close_others(win, self.active, id == BEHIND),
            NEXT_PANE => self.next_pane(win),
            WINDOW => self.duplicate_window(win),
            commands::CUSTOMIZE => self.customize(win),
            // Four panes at most, without the menu of the button.
            id => self.action(win, id),
        }
        Ok(())
    }
}
