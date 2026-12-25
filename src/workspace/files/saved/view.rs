use super::*;
use crate::theme::size;
use crate::workspace::{
    chrome::{Area, Face},
    controls::Rows,
};
use browse::Command;

/// The lines of a list with the signs of what they lead to.
struct Lines(Vec<([String; 4], (&'static str, u32), bool)>);

impl Rows for Lines {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn value(&self, row: usize, column: usize) -> String {
        let line = self.0.get(row).and_then(|line| line.0.get(column));
        line.cloned().unwrap_or_default()
    }
    fn is_folder(&self, row: usize) -> bool {
        self.0.get(row).is_some_and(|line| line.2)
    }
    fn icon(&self, row: usize) -> Option<(&'static str, u32)> {
        Some(self.0.get(row)?.1)
    }
}

pub(crate) fn create(win: &mut Window) -> Result<()> {
    // The Tab key follows this order, so it is the one on screen.
    for id in [PINNED, FAVORITES, SAVED_REFRESH] {
        win.button(id, "")?;
    }
    win.edit(
        SAVED_FIND,
        ("Filter   ·   Ctrl F", "Фільтр   ·   Ctrl F"),
        false,
    )?;
    for id in [SAVED_OPEN, SAVED_UP, SAVED_DOWN, SAVED_REMOVE, SAVED_CHECK] {
        win.button(id, "")?;
    }
    win.list(
        SAVED,
        &[
            ("Name", "Ім’я"),
            ("Type", "Тип"),
            ("Status", "Стан"),
            ("Path", "Шлях"),
        ],
        &[],
    )?;
    win.name_table(SAVED, ("Pinned and favorites", "Закріплене й обране"));
    Ok(())
}

/// The folders of Windows have a name in the language of the window.
pub(crate) fn link_name(win: &Window, link: &Link) -> String {
    if let Some(standard) = link.standard() {
        let (en, uk) = standard.names();
        return win.tr(en, uk).to_owned();
    }
    let path = link.path();
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

impl Files {
    pub(super) fn saved_commands(
        &self,
        win: &Window,
        item: Option<&Link>,
    ) -> [(u16, &'static str, &'static str); 6] {
        let open = if item.is_some_and(|i| !i.is_directory()) {
            win.tr("Show in folder", "Показати в папці")
        } else {
            win.tr("Open folder", "Відкрити папку")
        };
        let (unpin, remove) = if self.saved_group() == Some(Pinned) {
            ("\u{e77a}", win.tr("Unpin folder", "Відкріпити папку"))
        } else {
            let name = win.tr("Remove from Favorites", "Прибрати з обраного");
            ("\u{e738}", name)
        };
        [
            (SAVED_OPEN, "\u{e8b7}", open),
            (SAVED_UP, "\u{e74a}", win.tr("Move up", "Вище")),
            (SAVED_DOWN, "\u{e74b}", win.tr("Move down", "Нижче")),
            (SAVED_REMOVE, unpin, remove),
            (
                SAVED_CHECK,
                "\u{e73e}",
                win.tr(
                    "Check availability\tShift+F5",
                    "Перевірити доступність\tShift+F5",
                ),
            ),
            (
                SAVED_REFRESH,
                "\u{e72c}",
                win.tr("Refresh\tF5", "Оновити\tF5"),
            ),
        ]
    }

    pub(crate) fn saved_rows(&mut self, win: &Window, selected: Option<&Link>) {
        let Some(group) = self.saved_group() else {
            return;
        };
        self.saved.filter = win.value(SAVED_FIND);
        let query = self.saved.filter.trim().to_lowercase();
        self.saved.visible.clear();
        let mut rows = Vec::new();
        let mut selection = None;
        if let Some(data) = &self.saved.data {
            for (index, item) in data.items(group).iter().enumerate() {
                let name = link_name(win, item);
                if !query.is_empty() && !name.to_lowercase().contains(&query) {
                    continue;
                }
                if selected == Some(item) {
                    selection = Some(rows.len());
                }
                self.saved.visible.push(index);
                let kind = if item.is_directory() {
                    win.tr("Folder", "Папка")
                } else {
                    win.tr("File", "Файл")
                };
                let file = item.path().file_name().unwrap_or_default().to_owned();
                let file = new_win::files::Entry::named(file, item.is_directory(), 0, None);
                let line = [
                    name,
                    kind.to_owned(),
                    self.saved.availability(win, item).to_owned(),
                    item.path().to_string_lossy().into_owned(),
                ];
                rows.push((line, model::entry_icon(&file), file.folder));
            }
        }
        win.rows(SAVED, Rc::new(Lines(rows)), selection, true);
        self.saved_widths(win, group);
        self.saved_detail(win);
        self.saved_empty(win);
    }

    /// Tells how the first line comes here.
    pub(crate) fn saved_empty(&self, win: &Window) {
        let Some(group) = self.saved_group() else {
            return;
        };
        let a = self.area(win);
        let bare = self.saved.visible.is_empty() && !self.saved.busy();
        // Without lines only the names of the columns stay over the words.
        let height = if bare { 40 } else { a.h - 203 };
        win.place(SAVED, a.x, 157, a.width, height);
        if !bare {
            win.hide(EMPTY_TITLE);
            win.hide(EMPTY_NOTE);
            return;
        }
        let some = |data: &Arc<Bookmarks>| !data.items(group).is_empty();
        let (mark, words) = if let Some(error) = self.saved.error {
            ("\u{e7ba}", [win.tr(error.0, error.1), ""])
        } else if self.saved.data.as_ref().is_some_and(some) {
            let title = win.tr("No matches", "Збігів немає");
            let note = win.tr(
                "Press Esc to clear the filter",
                "Натисніть Esc, щоб очистити фільтр",
            );
            ("\u{f002}", [title, note])
        } else {
            let state = match group {
                Pinned => empty::Empty::Home,
                Favorites => empty::Empty::Favorites,
            };
            (state.mark(), [state.title(win), state.hint(win)])
        };
        empty::notice(win, [a.x, 197, a.width, a.h - 243], mark, words, false);
    }

    pub(crate) fn saved_filter(&mut self, win: &Window) {
        if self.saved.filter != win.value(SAVED_FIND) {
            self.cancel_probe();
            self.relabel_saved(win);
        }
    }

    pub(crate) fn relabel_saved(&mut self, win: &Window) {
        let selected = self.selected_saved(win).map(|(_, item)| item.clone());
        self.saved_rows(win, selected.as_ref());
    }

    pub(crate) fn saved_detail(&self, win: &Window) {
        let Some(group) = self.saved_group() else {
            return;
        };
        let busy = self.saved.task.is_some() || self.saved.probe.is_some();
        let selected = self.selected_saved(win);
        let count = self
            .saved
            .data
            .as_ref()
            .map_or(0, |data| data.items(group).len());
        let reorder = !busy && self.saved.filter.trim().is_empty();
        for (id, mark, name) in self.saved_commands(win, selected.map(|(_, item)| item)) {
            // The words of the button, or of its hint with the keys.
            let named = win.placed(id).is_some_and(|[_, _, w, _]| w > size::FIELD);
            let name = match name.split_once('\t') {
                Some((name, _)) if named => name.to_owned(),
                _ => name.replace('\t', " · "),
            };
            if id == SAVED_REFRESH {
                win.tool(id, Face::Icon, mark, &name, false);
            } else {
                let command = Command {
                    id,
                    mark,
                    name: &name,
                    main: id == SAVED_OPEN,
                    apart: false,
                };
                Self::command(win, &command, named);
            }
            win.enable(
                id,
                match id {
                    SAVED_REFRESH => self.saved.task.is_none(),
                    SAVED_UP => reorder && selected.is_some_and(|(i, _)| i > 0),
                    SAVED_DOWN => reorder && selected.is_some_and(|(i, _)| i + 1 < count),
                    _ => !busy && selected.is_some(),
                },
            );
        }
        let status = if self.dragging_saved() {
            win.tr(
                "Drop between rows   ·   Esc to cancel",
                "Відпустіть між рядками   ·   Esc для скасування",
            )
            .to_owned()
        } else if self.saved.probe.is_some() {
            win.tr(
                "Checking location…   ·   Esc to cancel",
                "Перевірка розташування…   ·   Esc для скасування",
            )
            .to_owned()
        } else if busy {
            win.tr(BUSY.0, BUSY.1).to_owned()
        } else if let Some((en, uk)) = self.saved.error {
            win.tr(en, uk).to_owned()
        } else if let Some((_, item)) = selected {
            self.saved.message(win, item)
        } else {
            format!(
                "{} / {count}   ·   {}",
                self.saved.visible.len(),
                win.tr(
                    "Enter to open   ·   Esc to return",
                    "Enter для переходу   ·   Esc для повернення"
                )
            )
        };
        win.text(STATUS, &status);
    }

    pub(crate) fn saved_layout(&self, win: &Window, a: Area, group: Collection) {
        Self::hide_browsing(win);
        let title = match group {
            Pinned => win.tr("Pinned folders", "Закріплені папки"),
            Favorites => win.tr("Favorites", "Обране"),
        };
        let right = a.x + a.width - 16;
        let search = (a.width * 2 / 7).clamp(200, 274);
        let left = right - search - 9 - size::TOOL;
        win.place(SAVED_REFRESH, left, 67, size::TOOL, size::TOOL);
        win.field(SAVED_FIND, [right - search, 66, search, 32], "\u{e721}");
        Self::page_title(win, a, title, left);
        // As wide as for a file, so the buttons never jump between the lines.
        let commands = self.saved_commands(win, None).map(|(id, mark, name)| {
            let name = match id {
                SAVED_OPEN if group == Favorites => win.tr("Show in folder", "Показати в папці"),
                _ => name.split_once('\t').map_or(name, |(name, _)| name),
            };
            Command {
                id,
                mark,
                name,
                main: id == SAVED_OPEN,
                apart: id == SAVED_CHECK,
            }
        });
        // The last of them stands beside the search field.
        Self::command_row(win, a, &commands[..commands.len() - 1]);
        self.saved_detail(win);
        self.saved_empty(win);
        self.saved_widths(win, group);
    }

    /// Only folders can be pinned, so their kind would be the same word in
    /// every line.
    fn saved_widths(&self, win: &Window, group: Collection) {
        let a = self.area(win);
        let name = (a.width / 3).clamp(140, 380);
        let kind = if group == Pinned { 0 } else { 86 };
        let state = if self.saved.checked() { 130 } else { 0 };
        // Without the bar of a long list.
        let width = columns::width_of(win, SAVED).unwrap_or(a.width);
        let path = (width - name - kind - state).max(140);
        win.widths(SAVED, &[name, kind, state, path]);
    }

    pub(crate) fn saved_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> Option<bool> {
        let Modifiers { ctrl, alt, shift } = mods;
        match key {
            VK_ESCAPE if self.saved.probe.is_some() => {
                self.cancel_probe();
                self.relabel_saved(win);
            }
            VK_ESCAPE if !win.value(SAVED_FIND).is_empty() => {
                win.text(SAVED_FIND, "");
                self.saved_filter(win);
                win.focus(SAVED);
            }
            VK_ESCAPE => self.end_preview(win),
            VK_LEFT if alt => self.end_preview(win),
            VK_BACK if id == SAVED => self.end_preview(win),
            VK_F if ctrl => win.select_all(SAVED_FIND),
            VK_F5 => self.saved_action(win, if shift { SAVED_CHECK } else { SAVED_REFRESH }),
            VK_RETURN if id == SAVED_FIND => win.focus(SAVED),
            VK_RETURN if id == SAVED && !alt => self.saved_action(win, SAVED_OPEN),
            VK_UP | VK_DOWN if ctrl && id == SAVED => {
                self.saved_action(win, if key == VK_UP { SAVED_UP } else { SAVED_DOWN })
            }
            VK_DELETE if id == SAVED && mods.plain() => self.saved_action(win, SAVED_REMOVE),
            VK_SPACE | VK_BACK | VK_RETURN => return Some(false),
            VK_H if ctrl => return Some(true),
            _ => return None,
        }
        Some(true)
    }
}
