//! The newest files of the pinned folders, below the cards of Home. Only as
//! many as have room there, so they never add a page.
use super::*;
use crate::workspace::{chrome::Area, window::Menu};
use context::COPY_PATH;
use windows::Win32::Foundation::POINT;

/// Those that have room below the cards. A filter only takes some of the
/// files away that would be on the page without it.
pub(super) fn below(
    newest: &[Row],
    a: Area,
    all: [usize; 2],
    shown: [usize; 2],
    filter: &str,
) -> Vec<Row> {
    let there = newest.iter().take(grid::room(a, all));
    let matching = there.filter(|row| row.matches(filter));
    matching.take(grid::room(a, shown)).cloned().collect()
}

impl Files {
    /// How many pins and drives Home has without a filter.
    pub(super) fn home_cards(&self) -> [usize; 2] {
        let pins = self.saved.links(CollectionPage::Home).iter();
        [
            pins.filter(|pin| has_place(pin)).count(),
            self.places.iter().filter(|p| p.0.is_empty()).count(),
        ]
    }

    /// The same with the files below them, which only the cards have.
    pub(super) fn home_total(&self, win: &Window) -> usize {
        let cards = self.home_cards();
        let mut total = cards.iter().sum();
        if self.tab().panes.len() == 1 {
            let newest = self.folders.newest(self.saved.links(CollectionPage::Home));
            total += newest.len().min(grid::room(self.area(win), cards));
        }
        total
    }

    pub(super) fn newest_rows(&self, win: &Window) -> Vec<Row> {
        let pins = self.saved.links(CollectionPage::Home);
        let newest = self.folders.newest(pins).into_iter();
        newest
            .map(|(file, pin)| {
                let link = Link::Item(file.item.clone());
                Row {
                    name: saved::view::link_name(win, &link),
                    target: Target::Recent(link),
                    kind: win.tr("File", "Файл"),
                    change: Some((saved::view::link_name(win, pin), file.modified)),
                }
            })
            .collect()
    }

    /// Another size of the window has room for another number of files.
    pub(super) fn fit_recent(&mut self, win: &Window, a: Area) {
        // The answer to a change of the lists is for the rows as they are.
        if !self.pane().is_home() || self.saved.busy() {
            return;
        }
        let pane = self.pane();
        let links = &pane.view.links;
        let cards = links.iter().take_while(|row| !row.is_recent()).count();
        let folders = links.iter().take_while(|row| row.folder()).count();
        let fresh = below(
            &self.newest_rows(win),
            a,
            self.home_cards(),
            [folders, cards - folders],
            &pane.filter.trim().to_lowercase(),
        );
        if links[cards..] == fresh[..] {
            return;
        }
        let mut rows = links[..cards].to_vec();
        rows.extend(fresh);
        let held = pane.selected().is_some() && (CARD..CARD_END).contains(&win.focused());
        let pane = self.pane_mut();
        pane.set_page_rows(rows);
        pane.render_table(win, LIST);
        if held && pane.selected().is_none() {
            // Enter must not activate the new occupant of a removed row.
            win.focus(FIND);
        }
    }

    pub(crate) fn is_recent_card(&self, id: u16) -> bool {
        let row = self.cards.index(id);
        row.and_then(|n| self.pane().view.links.get(n))
            .is_some_and(Row::is_recent)
    }

    pub(crate) fn recent_menu(
        &mut self,
        win: &Window,
        id: u16,
        point: Option<POINT>,
    ) -> Result<()> {
        let Some(n) = self.tab_context(win, id, point) else {
            return Ok(());
        };
        self.choose_card(win, n);
        let Some(link) = self.page_pin().cloned() else {
            return Ok(());
        };
        let mut menu = Menu::default();
        menu.action(OPEN_ITEM, win.tr("Open\tEnter", "Відкрити\tEnter"))
            .mark("\u{e8ad}");
        self.elevated_command(win, &mut menu);
        menu.action(
            operations::SHOW_ITEM,
            win.tr("Show in folder", "Показати в папці"),
        )
        .mark("\u{e8b7}");
        menu.action(COPY_PATH, win.tr("Copy path", "Копіювати шлях"))
            .mark("\u{e71b}");
        if self.can_preview_selection() {
            menu.action(
                PREVIEW_BUTTON,
                win.tr("Quick preview\tSpace", "Швидкий перегляд\tПробіл"),
            )
            .mark("\u{e890}");
        }
        menu.option(
            PROPERTIES,
            win.tr("Properties\tAlt+Enter", "Властивості\tAlt+Enter"),
            false,
            self.can_show_properties(),
        )
        .mark("\u{e946}");
        let command = match point {
            Some(at) => menu.at(win, at)?,
            None => menu.show(win, id)?,
        };
        // The files can change while the menu is open.
        if !self.cards_visible()
            || self.filter_pending
            || self.handoff.is_some()
            || self.arrival.is_some()
            || !self.pane().ready()
            || self.page_pin() != Some(&link)
        {
            return Ok(());
        }
        match (command, link.item()) {
            (OPEN_ITEM, _) => self.open_page_item(win),
            (ELEVATED, _) => {
                self.open_elevated(win);
            }
            (operations::SHOW_ITEM, Some(item)) => {
                self.read_link(win, item.clone());
            }
            (COPY_PATH, _) => {
                context::copy_path(win, link.path());
            }
            (PREVIEW_BUTTON | PROPERTIES, _) => self.action(win, command),
            _ => {}
        }
        Ok(())
    }
}
