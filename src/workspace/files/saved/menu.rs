//! A completed load or removal can repopulate the very same visible row.
use super::*;
use context::{COPY_PATH, Press};

pub(in crate::workspace::files) struct MenuHit {
    group: Collection,
    row: usize,
    index: usize,
    data: std::sync::Weak<Bookmarks>,
}

impl MenuHit {
    fn current(&self, files: &Files, win: &Window) -> bool {
        files.saved_group() == Some(self.group)
            && !files.saved.busy()
            && win.selection(SAVED) == Some(self.row)
            && files.saved.visible.get(self.row) == Some(&self.index)
            && files
                .saved
                .data
                .as_ref()
                .is_some_and(|data| self.data.ptr_eq(&Arc::downgrade(data)))
            && win.value(SAVED_FIND) == files.saved.filter
    }
}

impl Files {
    pub(in crate::workspace::files) fn saved_hit(
        &self,
        win: &Window,
        pt: Option<POINT>,
    ) -> Option<MenuHit> {
        let group = self.saved_group()?;
        if self.saved.busy() || win.value(SAVED_FIND) != self.saved.filter {
            return None;
        }
        let row = match pt {
            Some(p) => win.row_at(SAVED, p)?,
            None => win.selection(SAVED)?,
        };
        Some(MenuHit {
            group,
            row,
            index: *self.saved.visible.get(row)?,
            data: Arc::downgrade(self.saved.data.as_ref()?),
        })
    }

    pub(super) fn saved_target(&mut self, win: &Window, pt: Option<POINT>) -> Option<MenuHit> {
        let pressed = self.context_press.take();
        let hit = if let Some(point) = pt {
            let Some(Press::Saved(hit)) = pressed else {
                return None;
            };
            if win.row_at(SAVED, point) != Some(hit.row) {
                return None;
            }
            hit
        } else {
            self.saved_hit(win, None)?
        };
        hit.current(self, win).then_some(hit)
    }

    pub(in crate::workspace::files) fn saved_menu(
        &mut self,
        win: &Window,
        pt: Option<POINT>,
    ) -> Result<()> {
        let Some(hit) = self.saved_target(win, pt) else {
            return Ok(());
        };
        let Some(at) = pt.or_else(|| win.row_anchor(SAVED, Some(hit.row))) else {
            return Ok(());
        };
        let Some((_, item)) = self.selected_saved(win) else {
            return Ok(());
        };
        let mut menu = Menu::default();
        for (id, mark, name) in self.saved_commands(win, Some(item)) {
            menu.option(id, name, false, win.tab_stop(id)).mark(mark);
            if id == SAVED_OPEN {
                menu.action(COPY_PATH, win.tr("Copy path", "Копіювати шлях"))
                    .mark("\u{e71b}");
            }
        }
        let id = menu.at(win, at)?;
        if id != 0 && hit.current(self, win) {
            if id == COPY_PATH {
                context::copy_path(win, item.path());
            } else {
                self.saved_action(win, id);
            }
        }
        Ok(())
    }
}
