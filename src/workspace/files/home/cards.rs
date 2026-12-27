use super::{
    grid::{self, Page},
    *,
};
use crate::{
    theme::size,
    workspace::{
        chrome::{Area, Face, Text},
        controls::{Button, bare_width, button_width},
    },
};
use windows::Win32::UI::WindowsAndMessaging::{MSG, WM_LBUTTONDOWN};

#[derive(Default)]
pub(crate) struct Cards {
    pages: Vec<Page>,
    current: usize,
    wheel: i32,
    press: Option<Target>,
}

impl Cards {
    fn page(&self) -> Option<&Page> {
        self.pages.get(self.current)
    }

    pub(crate) fn index(&self, id: u16) -> Option<usize> {
        let page = self.page()?;
        let slot = usize::from(id.checked_sub(CARD)?);
        (slot < page.slots.len()).then_some(page.start + slot)
    }

    fn neighbor(&self, next: bool) -> Option<usize> {
        let n = self.current.checked_add_signed(if next { 1 } else { -1 })?;
        self.pages.get(n).map(|p| p.start)
    }
}

impl Files {
    pub(crate) fn cards_visible(&self) -> bool {
        self.preview.is_none() && self.tab().panes.len() == 1 && self.pane().is_page()
    }

    /// Favorites without anything to arrange.
    fn bare_favorites(&self) -> bool {
        self.pane().is_favorites() && self.saved.links(CollectionPage::Favorites).is_empty()
    }

    pub(crate) fn content_focus(&self) -> u16 {
        if self.phone_shown() {
            return self.phone_focus();
        }
        if !self.cards_visible() {
            return self.list();
        }
        let Some(page) = self.cards.page().filter(|p| !p.slots.is_empty()) else {
            // Nothing here can be found either.
            let empty = self.pane().filter.trim().is_empty();
            return if empty { MORE } else { FIND };
        };
        let current = self
            .pane()
            .selected()
            .filter(|n| (page.start..page.end()).contains(n))
            .unwrap_or(page.start);
        CARD + (current - page.start) as u16
    }

    pub(crate) fn hide_cards(&mut self, win: &Window) {
        if self.cards.pages.is_empty() {
            return;
        }
        self.cards = Cards::default();
        self.capacities.invalidate();
        self.folders.expire();
        self.pictures.clear();
        for id in PAGE_TITLE..CARD_END {
            win.hide(id);
        }
    }

    pub(crate) fn layout_cards(&mut self, win: &Window, a: Area) {
        self.fit_recent(win, a);
        let rows = &self.pane().view.links;
        // The page of a label looks the same, only nothing there is arranged.
        let label = self.pane().label_page();
        let favorites = !self.pane().is_home();
        let folders = rows.iter().take_while(|r| r.folder()).count();
        let recent = rows.iter().filter(|row| row.is_recent()).count();
        let mut pages = grid::pages(a, [folders, rows.len() - folders - recent], favorites);
        grid::add_rows(a, &mut pages, recent);
        let anchor = self.pane().selected().unwrap_or(self.pane().top);
        let current = pages
            .iter()
            .position(|p| anchor < p.end())
            .unwrap_or(pages.len() - 1);
        if !self.saved.busy() && !pages[current].slots.is_empty() {
            self.pane_mut().top = pages[current].start;
        }
        self.cards.pages = pages;
        self.cards.current = current;
        for id in [
            PREVIEW_BUTTON,
            SORT,
            PANE,
            DETAILS,
            PREVIEW_PREV,
            PREVIEW_NEXT,
            PREVIEW_NAME,
        ] {
            win.hide(id);
        }
        let left = a.x + 26;
        let right = a.w - 36;
        let y = if a.h >= 640 { 134 } else { 117 };
        let compact = a.width < 820;
        let name = match label {
            Some(_) => format!(
                "{}: {}",
                self.pane().page_title(win),
                win.tr("all folders", "усі папки")
            ),
            None => self.pane().page_title(win).to_string(),
        };
        win.text(PAGE_TITLE, &name);
        // The last mark ends where the cards do. Between what can be seen of
        // two buttons are 18 pixels for marks and 36 where one has words.
        let mut edge = right + 7;
        let mut after = None;
        for (id, icon, name) in [
            (MORE, "\u{e712}", win.tr("More actions", "Додаткові дії")),
            (SPLIT, "\u{e89f}", win.tr("Split pane", "Поділити область")),
            if favorites {
                (PAGE_EDIT, "\u{e70f}", win.tr("Manage", "Змінити"))
            } else {
                (PAGE_EDIT, "\u{e718}", win.tr("Edit pins", "Змінити список"))
            },
            (
                HOME_ADD,
                "\u{e8f4}",
                win.tr("Pin a folder", "Закріпити папку"),
            ),
            (
                PAGE_NEXT,
                "\u{e76c}",
                win.tr("Next page", "Наступна сторінка"),
            ),
            (
                PAGE_PREV,
                "\u{e76b}",
                win.tr("Previous page", "Попередня сторінка"),
            ),
        ] {
            let nothing = label.is_some() || self.bare_favorites();
            if favorites && id == HOME_ADD || nothing && id == PAGE_EDIT {
                win.hide(id);
                continue;
            }
            if matches!(id, PAGE_PREV | PAGE_NEXT) {
                if self.cards.pages.len() == 1 {
                    win.hide(id);
                    win.hide(PAGE_NUMBER);
                    continue;
                }
                win.enable(id, self.cards.neighbor(id == PAGE_NEXT).is_some());
            }
            let wide = id == HOME_ADD || id == PAGE_EDIT && (!compact || favorites);
            let width = if wide {
                bare_width(name, true)
            } else {
                size::TOOL
            };
            edge -= width + after.map_or(0, |other| if other == wide { 4 } else { 13 });
            after = Some(wide);
            win.tool(
                id,
                if wide { Face::Quiet } else { Face::Icon },
                icon,
                name,
                false,
            );
            let high = if wide { size::BUTTON } else { size::TOOL };
            win.place(id, edge, y + 1, width, high);
            if id == PAGE_NEXT {
                // The arrows have enough room of their own around it.
                let all = self.cards.pages.len();
                let text = format!("{} / {all}", current + 1);
                // As wide as on the last page, so the arrows do not move.
                let width = [&text, &format!("{all} / {all}")].map(|text| button_width(text));
                let width = width.into_iter().flatten().max().unwrap_or(40) + 2;
                edge -= width;
                win.lettering(PAGE_NUMBER, Text::StatusEnd);
                win.text(PAGE_NUMBER, &text);
                // One of the two spare pixels stands on each side.
                win.place(PAGE_NUMBER, edge, y, width - 1, 32);
                after = None;
            }
        }
        // Nothing but two small buttons stands beside the title of a label.
        let width = if label.is_some() { 360 } else { 260 };
        win.place(PAGE_TITLE, left + 1, y, width.min(edge - 5 - left - 1), 32);
        if favorites {
            win.hide(PAGE_QUEUE);
        }
        let page = &self.cards.pages[current];
        for (id, top, text) in [
            (
                PAGE_FOLDERS,
                page.folders,
                if favorites {
                    win.tr("Folders", "Папки")
                } else {
                    win.tr("Pinned folders", "Закріплені папки")
                },
            ),
            (
                PAGE_SECONDARY,
                page.rest,
                if favorites {
                    win.tr("Files", "Файли")
                } else {
                    win.tr("Drives and devices", "Диски й пристрої")
                },
            ),
            (
                PAGE_RECENT,
                page.recent,
                win.tr("Recent changes", "Останні зміни"),
            ),
        ] {
            if let Some(top) = top {
                win.lettering(id, Text::Section);
                win.text(id, text);
                win.place(id, left + 1, top, a.width - 53, 28);
            } else {
                win.hide(id);
            }
        }
        let refocus = (CARD..CARD_END).contains(&win.focused());
        let entry = self.content_focus();
        for (slot, id) in (CARD..CARD_END).enumerate() {
            let Some(&[x, y, w, h]) = page.slots.get(slot) else {
                win.hide(id);
                continue;
            };
            let n = page.start + slot;
            self.draw_card(win, n, &self.pane().view.links[n]);
            win.set_tab_stop(id, id == entry);
            win.place(id, x, y, w, h);
        }
        if refocus && win.focused() != entry {
            win.focus(entry);
        }
        if favorites {
            self.read_pictures();
        } else {
            self.read_space();
            self.read_folders();
        }
    }

    /// The way to the transfers at the right end of the strip. It says what the
    /// queue has to tell, if there is something. Returns its left edge.
    pub(crate) fn show_way(&self, win: &Window, [x, y, w, _]: [i32; 4]) -> i32 {
        let told = self.queue_text(win).map(|(_, text, _)| text);
        let usual = win.tr("View transfers", "Переглянути операції");
        let name = told.as_deref().unwrap_or(usual);
        win.tool(PAGE_QUEUE, Face::Link, "\u{e8ab}", name, false);
        // As wide as its words, with the same room on both sides.
        let wide = button_width(name).unwrap_or(130) + 45;
        let left = x + w + 13 - wide;
        win.place(PAGE_QUEUE, left, y + 1, wide, 26);
        left
    }

    pub(crate) fn visible_cards(&self) -> impl Iterator<Item = (usize, &Row)> {
        let rows = &self.pane().view.links;
        self.cards
            .page()
            .into_iter()
            .flat_map(|page| page.start..page.end())
            .filter_map(|n| rows.get(n).map(|row| (n, row)))
    }

    pub(crate) fn visible_drives(&self) -> impl Iterator<Item = (usize, &Row)> {
        self.visible_cards()
            .filter(|(_, row)| matches!(row.target, Target::Drive(_)))
    }

    pub(crate) fn draw_card(&self, win: &Window, n: usize, row: &Row) {
        let Some(page) = self.cards.page() else {
            return;
        };
        let id = CARD + (n - page.start) as u16;
        let path = row.target.path();
        let mut name = format!("{} · {}", row.kind, path.display());
        let mut dot = self.pane().label_page().map(|label| label.color());
        let mut thumbnail = std::rc::Weak::new();
        let file = || {
            let file = path.file_name().unwrap_or_default().to_owned();
            new_win::files::Entry::named(file, false, 0, None)
        };
        let (caption, detail, face) = match &row.target {
            Target::Drive(_) => {
                let space = self.capacities.get(path);
                let detail = if let Some(space) = space {
                    let kind = if space.removable {
                        win.tr("Removable drive", "Знімний диск")
                    } else {
                        win.tr("Local Disk", "Локальний диск")
                    };
                    let text = space.text(win);
                    name = format!("{kind} · {} · {text}", path.display());
                    text
                } else {
                    row.kind.to_owned()
                };
                (
                    self.drives.title(win, path),
                    detail,
                    Face::DriveCard {
                        used: space.map(|s| s.used()),
                        waits: self.capacities.waits(path),
                    },
                )
            }
            Target::Recent(_) => {
                let (mark, tint) = model::entry_icon(&file());
                dot = Some(tint);
                let (folder, time) = match &row.change {
                    Some((folder, time)) => (folder.as_str(), local::short_date(*time, win.uk())),
                    None => ("", None),
                };
                let time = time.unwrap_or_default();
                name = format!("{} · {folder} · {time}", row.name);
                let caption = format!("{}\n{folder}\n{time}", row.name);
                (caption, mark.to_owned(), Face::RecentRow)
            }
            Target::Link(item) if !item.is_directory() => {
                // The tile is the one of the gallery.
                let file = file();
                let (mark, tint) = model::entry_icon(&file);
                dot = Some(tint);
                if let Some(picture) = self.pictures.get(&row.target) {
                    thumbnail = std::rc::Rc::downgrade(picture);
                }
                let caption = format!("{}\n{}", row.name, model::file_kind(&file, win.uk()));
                (caption, mark.to_owned(), Face::FileCard)
            }
            Target::Link(_) => {
                let drive = drives::letter(path).filter(|_| self.pane().is_home());
                let caption = match (drive, self.folders.get(path)) {
                    (Some(_), Some(Some(inside))) => {
                        let text = match inside.count {
                            0 => win.tr("Empty", "Порожня").to_owned(),
                            count => queue::items(win, count),
                        };
                        name += &format!(" · {text}");
                        text
                    }
                    // The number comes to this place in a moment.
                    (Some(_), None) => String::new(),
                    // The name of the card tells the whole path.
                    (Some(drive), _) => {
                        let root = format!("{}:", char::from(drive));
                        self.drives.title(win, Path::new(&root))
                    }
                    (None, _) => path.parent().unwrap_or(path).to_string_lossy().into_owned(),
                };
                (row.name.clone(), caption, Face::FolderCard(row.glyph()))
            }
        };
        win.draw_button(
            id,
            &name,
            Button {
                label: caption,
                glyph: detail,
                dot,
                thumbnail,
                active: self.pane().selected() == Some(n),
                frame: Some(face),
                ..Default::default()
            },
        );
    }

    pub(crate) fn track_card(&mut self, id: u16, msg: &MSG) {
        if msg.message == WM_LBUTTONDOWN {
            self.cards.press = self
                .cards
                .index(id)
                .and_then(|n| self.pane().view.links.get(n))
                .map(|r| r.target.clone());
        }
    }

    pub(crate) fn card_properties(&mut self, win: &Window, id: u16) {
        if !self.filter_pending
            && self.handoff.is_none()
            && self.pane().pending.is_none()
            && !self.saved.busy()
            && let Some(n) = self.cards.index(id)
            && matches!(
                self.pane().view.links.get(n).map(|r| &r.target),
                Some(Target::Link(_) | Target::Recent(_))
            )
        {
            self.choose_card(win, n);
            self.properties(win);
        }
    }

    pub(crate) fn card_click(&mut self, win: &Window, id: u16) {
        let pressed = self.cards.press.take();
        if !self.cards_visible()
            || self.pane().pending.is_some()
            || self.filter_pending
            || self.handoff.is_some()
        {
            return;
        }
        let Some(n) = self.cards.index(id) else {
            return;
        };
        let Some(row) = self.pane().view.links.get(n) else {
            return;
        };
        // An asynchronous refresh can reuse this button for a different item.
        if pressed.as_ref().is_some_and(|old| old != &row.target) {
            return;
        }
        self.choose_card(win, n);
        self.open_page_item(win);
    }

    pub(crate) fn choose_card(&mut self, win: &Window, n: usize) {
        if n >= self.pane().view.links.len() {
            return;
        }
        let old = self.content_focus();
        self.pane_mut().select_one(Some(n));
        if self.pane().pending.is_none() {
            self.pane_mut().message.clear();
        }
        if self
            .cards
            .page()
            .is_some_and(|page| (page.start..page.end()).contains(&n))
        {
            let next = self.content_focus();
            if old != next {
                self.mark_card(win, old, false);
            }
            self.mark_card(win, next, true);
        } else {
            self.layout_cards(win, self.area(win));
        }
        self.page_detail(win);
        win.focus(self.content_focus());
    }

    fn mark_card(&self, win: &Window, id: u16, selected: bool) {
        win.set_tab_stop(id, selected);
        crate::workspace::controls::set_button_active(id, selected);
        win.repaint(id);
    }

    pub(crate) fn remember_focused_card(&mut self, win: &Window) -> bool {
        if !self.cards_visible() {
            return false;
        }
        let Some(n) = self.cards.index(win.focused()) else {
            return false;
        };
        self.pane_mut().select_one(Some(n));
        true
    }

    pub(crate) fn page_cards(&mut self, win: &Window, next: bool) {
        if let Some(n) = self.cards.neighbor(next) {
            self.choose_card(win, n);
        }
    }

    pub(crate) fn wheel_cards(&mut self, win: &Window, delta: i16) {
        self.cards.wheel += i32::from(delta);
        let turns = self.cards.wheel / 120;
        self.cards.wheel %= 120;
        if turns != 0 {
            let goal = self
                .cards
                .current
                .saturating_add_signed(-turns as isize)
                .min(self.cards.pages.len().saturating_sub(1));
            if goal != self.cards.current
                && let Some(page) = self.cards.pages.get(goal)
            {
                self.choose_card(win, page.start);
            }
        }
    }

    pub(crate) fn card_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> bool {
        if !mods.plain() || self.tab_drag.is_some() || self.handoff.is_some() {
            return false;
        }
        let Some(n) = self.cards.index(id) else {
            return false;
        };
        let Some(page) = self.cards.page() else {
            return false;
        };
        let len = self.pane().view.links.len();
        let next = match key {
            VK_HOME => Some(0),
            VK_END => len.checked_sub(1),
            VK_LEFT => n.checked_sub(1),
            VK_RIGHT => (n + 1 < len).then_some(n + 1),
            VK_UP => page
                .vertical(n - page.start, false)
                .or_else(|| page.start.checked_sub(1)),
            VK_DOWN => page
                .vertical(n - page.start, true)
                .or_else(|| (page.end() < len).then_some(page.end())),
            VK_PRIOR | VK_NEXT => self.cards.neighbor(key == VK_NEXT),
            VK_SPACE => {
                self.cards.press = None;
                if !self.filter_pending && self.pane().pending.is_none() && !self.saved.busy() {
                    self.choose_card(win, n);
                    self.preview(win);
                }
                return true;
            }
            VK_RETURN => {
                self.cards.press = None;
                self.card_click(win, id);
                return true;
            }
            VK_BACK => {
                self.action(win, BACK);
                return true;
            }
            _ => return false,
        };
        if let Some(n) = next {
            self.choose_card(win, n);
        }
        true
    }
}
