//! Page actions never reuse the path of a directory listing. The captured
//! view must survive both the secondary press and the native menu.
use super::{middle::Aim, *};

const UNLABEL: u16 = 1;

impl Hit {
    fn page_matches(&self, f: &Files, win: &Window) -> bool {
        let p = f.pane();
        !f.filter_pending
            && f.handoff.is_none()
            && f.arrival.is_none()
            && f.preview.is_none()
            && p.ready()
            && self.row.is_some()
            && p.selected() == self.row
            && self.current(p)
            && if f.cards_visible() {
                f.cards.index(self.control) == self.row
            } else {
                f.list() == self.control && win.selection(self.control) == self.row
            }
    }
}

impl Files {
    fn select_page_target(&mut self, win: &Window, id: u16, point: Option<POINT>) -> Option<Hit> {
        let hit = self.take_context(win, id, point)?;
        let row = hit.row?;
        if self.cards_visible() {
            self.choose_card(win, row);
        } else {
            let p = self.tab().panes.get(usize::from(id.checked_sub(LIST)?))?;
            if !p.is_page() || win.selection(id) != Some(row) {
                return None;
            }
            self.select(win, id);
            win.focus(id);
        }
        hit.page_matches(self, win).then_some(hit)
    }

    pub(crate) fn page_menu(&mut self, win: &Window, id: u16, point: Option<POINT>) -> Result<()> {
        let Some(hit) = self.select_page_target(win, id, point) else {
            return Ok(());
        };
        let link = self.page_pin();
        let label = self.pane().label_page();
        let mut menu = Menu::default();
        let open = match link {
            None => win.tr("Open drive\tEnter", "Відкрити диск\tEnter"),
            Some(item) if item.is_directory() => {
                win.tr("Open folder\tEnter", "Відкрити папку\tEnter")
            }
            _ => win.tr("Open\tEnter", "Відкрити\tEnter"),
        };
        menu.action(OPEN_ITEM, open).mark("\u{e8b7}");
        let row = hit.row.and_then(|n| self.pane().view.links.get(n));
        let aside = row.and_then(|row| Aim::target(&row.target));
        if aside.is_some() {
            Self::aside_command(win, &mut menu);
        }
        self.elevated_command(win, &mut menu);
        if link.is_some_and(|item| !item.is_directory()) {
            menu.action(
                operations::SHOW_ITEM,
                win.tr("Show in folder", "Показати в папці"),
            )
            .mark("\u{e8b7}");
        }
        let Some(link_row) = hit.row.and_then(|n| self.pane().view.links.get(n)) else {
            return Ok(());
        };
        let path = link_row.target.path();
        menu.action(COPY_PATH, win.tr("Copy path", "Копіювати шлях"))
            .mark("\u{e71b}");
        self.look_command(win, &mut menu);
        if link.is_some() {
            menu.option(
                PROPERTIES,
                win.tr("Properties\tAlt+Enter", "Властивості\tAlt+Enter"),
                false,
                self.can_show_properties(),
            )
            .mark("\u{e946}");
            menu.separator();
            if label.is_some() {
                menu.action(UNLABEL, win.tr("Remove label", "Зняти мітку"))
                    .mark("\u{e711}");
            }
        }
        if link.is_some() && label.is_none() {
            let (manage, remove) = if self.pane().is_home() {
                (
                    win.tr("Edit pins", "Змінити список"),
                    win.tr("Unpin folder", "Відкріпити від бічної панелі"),
                )
            } else {
                (
                    win.tr("Manage Favorites", "Змінити обране"),
                    win.tr("Remove from Favorites", "Прибрати з обраного"),
                )
            };
            menu.action(PAGE_EDIT, manage).mark("\u{e70f}");
            menu.option(SAVED_REMOVE, remove, false, !self.saved.busy())
                .mark("\u{e77a}");
        }
        let command = if let Some(at) = point {
            menu.at(win, at)?
        } else if self.cards_visible() {
            menu.show(win, id)?
        } else if let Some(at) = win.row_anchor(id, hit.row) {
            menu.at(win, at)?
        } else {
            return Ok(());
        };
        if hit.page_matches(self, win) {
            match command {
                OPEN_ITEM => self.open_page_item(win),
                OPEN_TAB => {
                    if let Some(aim) = aside {
                        self.open_aside(win, aim, true);
                    }
                }
                ELEVATED => {
                    self.open_elevated(win);
                }
                operations::SHOW_ITEM => {
                    if let Some(item) = self.page_link().cloned() {
                        self.read_link(win, item);
                    }
                }
                COPY_PATH => {
                    copy_path(win, path);
                }
                PREVIEW_BUTTON | PROPERTIES => self.action(win, command),
                PAGE_EDIT => self.edit_page(win),
                SAVED_REMOVE => self.remove_page_link(win),
                UNLABEL => self.unlabel_page_link(win),
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{MSG, WM_RBUTTONDOWN};
    #[test]
    fn page_menu_rejects_a_reused_card_and_a_changed_selection() -> Result<()> {
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1060, 650)?;
        let tab = Tab::new(Pane::home(&win));
        let mut f = Files::with_tab(&mut win, tab, vec![])?;
        f.places
            .extend(["Q:\\", "R:\\"].map(|p| ("", "", "", p.into())));
        f.refresh_page_rows(&win);
        f.layout(&win);
        let msg = MSG {
            message: WM_RBUTTONDOWN,
            ..Default::default()
        };
        f.track_context(&win, CARD, &msg);
        f.places.reverse();
        f.refresh_page_rows(&win);
        assert!(f.select_page_target(&win, CARD, Some(msg.pt)).is_none());
        assert_eq!(f.pane().selected(), None);
        f.track_context(&win, CARD, &msg);
        assert!(f.select_page_target(&win, CARD + 1, Some(msg.pt)).is_none());
        f.track_context(&win, CARD + 1, &msg);
        let hit = f.select_page_target(&win, CARD + 1, Some(msg.pt)).unwrap();
        assert_eq!(f.pane().selected(), Some(1));
        assert!(hit.page_matches(&f, &win));
        f.choose_card(&win, 0);
        assert!(!hit.page_matches(&f, &win));
        let keyboard = f.select_page_target(&win, CARD, None).unwrap();
        assert!(keyboard.page_matches(&f, &win));
        f.tab_mut().split();
        f.refresh_page_rows(&win);
        f.layout(&win);
        assert!(!keyboard.page_matches(&f, &win));
        let id = LIST + 1;
        win.rows(id, f.tab().panes[1].view.clone(), Some(1), true);
        let other = f.select_page_target(&win, id, None).unwrap();
        assert_eq!(f.list(), id);
        assert!(other.page_matches(&f, &win));
        win.rows(id, f.tab().panes[1].view.clone(), Some(0), true);
        assert!(!other.page_matches(&f, &win));
        f.filter_pending = true;
        assert!(f.select_page_target(&win, id, None).is_none());
        assert!(f.pane().pending.is_none());
        Ok(())
    }
}
