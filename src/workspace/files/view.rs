use super::*;
use crate::{
    theme::{self, corner, size},
    workspace::{
        chrome::{Area, Face, PARTS, Parts, Text},
        controls::{self, Button, gallery},
    },
};
use new_win::files::Entry;

/// The list, the gallery and the panes, side by side.
const VIEWS: [i32; 3] = [37; 3];

pub(super) fn entry_type(win: &Window, entry: &Entry) -> String {
    if entry.link {
        win.tr("Link or placeholder", "Посилання або заповнювач")
            .into()
    } else if entry.folder {
        win.tr("Folder", "Папка").into()
    } else {
        file_kind(entry, win.uk())
    }
}

pub fn create(win: &mut Window) -> Result<()> {
    // Above the list it covers.
    win.edit(operations::NAME, ("Name", "Ім’я"), false)?;
    for (id, en, uk) in [
        (BACK, "←", "←"),
        (NEXT, "→", "→"),
        (UP, "↑", "↑"),
        (REFRESH, "↻", "↻"),
        (SPLIT, "Split", "Поділити"),
        (DETAILS, "Details", "Відомості"),
        (PREVIEW_BUTTON, "Preview", "Перегляд"),
        (PREVIEW_PREV, "Previous file", "Попередній файл"),
        (PREVIEW_NEXT, "Next file", "Наступний файл"),
        (ADD_TAB, "+", "+"),
        (PREV_TAB, "‹", "‹"),
        (NEXT_TAB, "›", "›"),
    ] {
        win.localized_button(id, (en, uk))?;
    }
    for id in (TAB..TAB_X_END).chain(MORE..=PLACE_MENU).chain(LABEL..INFO) {
        win.button(id, "")?;
    }
    win.button(PATH_MENU, "")?;
    win.button(ZOOM, "")?;
    for id in PANE_FIND..PANE_TOOLS_END {
        win.button(id, "")?;
    }
    win.button(TYPE_FILTER, "")?;
    win.button(VIEW_LIST, "")?;
    for id in operations::CUT..=operations::CREATE {
        win.button(id, "")?;
    }
    win.button(SHARE, "")?;
    win.button(GALLERY, "")?;
    for id in (NODE..NODE_END)
        .chain(LABELED..LABELED_END)
        .chain(GROUP..GROUP_END)
        .chain([SETTINGS])
    {
        win.button(id, "")?;
    }
    // Above the lists and the pages.
    win.button(OFFER_UNDO, "")?;
    win.panel_backing(OFFER)?;
    win.button(HOME_ADD, "")?;
    win.button(PAGE_EDIT, "")?;
    for id in PAGE_TITLE..=PAGE_LABELS {
        win.label(id)?;
        win.lettering(
            id,
            if id == PAGE_TITLE {
                Text::Title
            } else {
                Text::Section
            },
        );
    }
    for id in PAGE_PREV..CARD_END {
        win.button(id, "")?;
    }
    win.edit(
        ADDRESS,
        ("Folder path   ·   Ctrl L", "Адреса папки   ·   Ctrl L"),
        false,
    )?;
    crate::workspace::controls::path_edit(win.child(ADDRESS));
    win.edit(
        FIND,
        ("Filter here   ·   Ctrl F", "Фільтр   ·   Ctrl F"),
        false,
    )?;
    win.button(FIND_CLEAR, "")?;
    win.reader(PREVIEW, ("Quick preview", "Швидкий перегляд"))?;
    // Earlier children are higher in the Z order. Leave the sidebar above
    // its backing, and the backing above the list only in compact mode.
    for id in DETAIL_CLOSE..=DETAIL_LABEL {
        win.button(id, "")?;
    }
    for id in (INFO..TAB).chain(DETAIL_TITLE..PICTURE) {
        win.label(id)?;
    }
    win.panel_backing(DETAIL_STATE)?;
    win.panel_backing(DETAIL_BACKING)?;
    win.lettering(DETAIL_BACKING, Text::SideOver);
    for id in LIST..LABEL {
        win.list(id, &COLUMN_LABELS, &[2])?;
        win.name_table(id, ("Files and folders", "Файли й папки"));
        crate::workspace::controls::column_order(win.child(id), &columns::ORDER);
        crate::workspace::controls::sizable_columns(id);
    }
    for id in DIVIDER..DIVIDER_END {
        win.button(id, "")?;
    }
    saved::view::create(win)?;
    bin::create(win)?;
    browse::create(win)?;
    phone::create(win)?;
    queue::create(win)?;
    for (id, kind) in [(TASK, Text::Task), (TASK_NOTE, Text::TaskNote)] {
        win.label(id)?;
        win.lettering(id, kind);
    }
    for id in SMALLER..=LARGER {
        win.button(id, "")?;
    }
    win.button(TASK_STOP, "")?;
    win.label(EMPTY_TITLE)?;
    win.lettering(EMPTY_TITLE, Text::CenterTitle);
    win.label(EMPTY_NOTE)?;
    win.lettering(EMPTY_NOTE, Text::CenterNote);
    for id in [EMPTY_SEARCH, EMPTY_INSIDE]
        .into_iter()
        .chain(EMPTY_CLEAR..=EMPTY_RETRY)
        .chain([EMPTY_CREATE])
    {
        win.button(id, "")?;
    }
    win.label(STATUS)?;
    win.label(FREE)?;
    win.lettering(FREE, Text::StatusDrive);
    win.label(PREVIEW_NAME)?;
    win.lettering(PREVIEW_NAME, Text::Title);
    for id in PIC_MINUS..PIC_FIND {
        win.button(id, "")?;
    }
    win.edit(PIC_FIND, ("Find in the text", "Знайти в тексті"), false)?;
    win.number(PIC_PAGE, ("Page number", "Номер сторінки"))?;
    for id in PIC_TRACK..PIC_END {
        win.button(id, "")?;
    }
    for id in [operations::SHOW_ITEM, CARD_TRUST, CARD_SUM] {
        win.button(id, "")?;
    }
    for id in [PICTURE, PROPERTIES] {
        win.canvas(id)?;
        controls::picture::attach(win.child(id));
    }
    win.call_text(PROPERTIES);
    Ok(())
}

/// The open tab, the others, the least width of both and the gap after a tab.
const TAB_OPEN: i32 = 182;
const TAB_IDLE: i32 = 175;
const TAB_LEAST: i32 = 120;
const TAB_GAP: i32 = 5;

/// The command to create, when it has room for its name.
fn create_width(win: &Window) -> i32 {
    if win.uk() { 112 } else { 83 }
}

impl Pane {
    pub(super) fn render_selection(&self, win: &Window, id: u16, reveal: bool) {
        crate::workspace::controls::table(
            win.child(id),
            id,
            self.view.clone(),
            &self.selection,
            reveal,
        );
        let column = COLUMNS.iter().position(|&c| c == self.sort.column);
        crate::workspace::controls::sorted(
            win.child(id),
            id,
            column.unwrap_or(0),
            self.sort.descending,
        );
        columns::fit(win, id, self);
    }

    /// The name of the folder as the sidebar tells it. The address keeps the
    /// real path.
    pub(super) fn shown_name(&self, win: &Window, places: &[Place]) -> std::borrow::Cow<'_, str> {
        let path = self.location.path.as_os_str();
        let here = |p: &&Place| !p.0.is_empty() && p.3.as_os_str().eq_ignore_ascii_case(path);
        match places.iter().find(here) {
            Some(place) => win.tr(place.0, place.1).into(),
            None => self.tab_name(win),
        }
    }

    pub(super) fn render_table(&self, win: &Window, id: u16) {
        self.render_selection(win, id, false);
        if self.view.len() > 0 {
            win.restore_first_row(id, self.top.min(self.view.len() - 1));
        }
    }
}

impl Files {
    pub(super) fn relabel(&mut self, win: &Window) {
        self.relabel_saved(win);
        if self.bin_shown() {
            self.bin_filter(win);
        }
        if self.archive_shown() {
            self.browse_filter(win);
        }
        if self.phone_shown() {
            self.phone_filter(win);
        }
        self.refresh_page_rows(win);
        let name = win.tr("Folder", "Папка");
        for pane in self.tabs.iter().flat_map(|t| &t.panes) {
            pane.view.set_folder_label(name);
        }
        for id in LIST..LABEL {
            win.repaint(id);
        }
        self.sync(win);
    }

    pub(super) fn title(&self, win: &Window) {
        let p = self.pane();
        let path = if self.bin_shown() {
            bin::title(win).into()
        } else if self.queue_shown() {
            queue::title(win).into()
        } else if self.archive_shown() {
            self.archive_name().into()
        } else if self.phone_shown() {
            self.phone_name().into()
        } else {
            p.display_path(win)
        };
        win.text(
            0,
            &format!("new_win · {} · {path}", win.tr("Files", "Провідник")),
        );
    }

    pub(super) fn sync(&self, win: &Window) {
        self.panel.reset();
        self.title(win);
        let p = self.pane();
        controls::address_of_phone(self.phone_shown());
        let address = if self.archive_shown() {
            self.archive_address().into()
        } else if self.phone_shown() {
            self.phone_address().into()
        } else {
            p.display_address(win)
        };
        if !crate::workspace::controls::composing(ADDRESS) && win.value(ADDRESS) != address {
            win.text(ADDRESS, &address);
        }
        if !self.filter_pending
            && !crate::workspace::controls::composing(FIND)
            && win.value(FIND) != p.filter
        {
            win.text(FIND, &p.filter);
        }
        // The panes have little room, so their field names only the action.
        let filter = win.tr("Search", "Пошук");
        let name = p.shown_name(win, &self.places);
        let cue = if p.is_page() {
            // Only what is on the page, never the files behind it.
            win.tr("Filter this page", "Фільтр сторінки").to_owned()
        } else if self.tab().panes.len() > 1 {
            filter.to_owned()
        } else if win.uk() {
            format!("{filter}: {name}")
        } else {
            format!("{filter} {name}")
        };
        controls::cue(win.child(FIND), &format!("{cue}{PARTS}Ctrl F"));
        self.detail(win);
    }

    pub(super) fn render_tables(&self, win: &Window) {
        for n in 0..4 {
            let id = LIST + n as u16;
            if let Some(p) = self.tab().panes.get(n) {
                p.render_table(win, id);
            } else {
                win.rows(id, std::rc::Rc::new(Directory::default()), None, false);
            }
        }
    }

    pub(super) fn detail(&self, win: &Window) {
        self.show_detail(win);
        self.describe_off(win);
    }

    fn show_detail(&self, win: &Window) {
        self.show_free(win);
        self.show_offer(win);
        self.type_chip(win);
        self.find_changed(win);
        if self.saved_group().is_some() {
            self.saved_detail(win);
            return;
        }
        if self.bin_shown() {
            self.title(win);
            self.bin_detail(win);
            return;
        }
        if self.queue_shown() {
            self.title(win);
            self.queue_detail(win);
            return;
        }
        if self.archive_shown() {
            self.title(win);
            self.browse_detail(win);
            return;
        }
        if self.phone_shown() {
            self.title(win);
            self.phone_detail(win);
            return;
        }
        let p = self.pane();
        win.enable(BACK, p.location.leads(true));
        win.enable(NEXT, p.location.leads(false));
        win.enable(UP, p.location.folder().and_then(Path::parent).is_some());
        win.enable(SPLIT, self.tab().panes.len() > 1 || self.tab().can_split());
        if p.is_page() && self.preview.is_none() && self.handoff.is_none() {
            self.page_detail(win);
            return;
        }
        let file = p.ready() && p.entry().is_some_and(|e| !e.folder && !e.link);
        self.enable_commands(win);
        win.enable(PREVIEW_BUTTON, file || self.preview.is_some());
        let mut lines: [String; 6] = Default::default();
        if let Some(summary) = p.group_summary() {
            lines = p.group_lines(win, summary);
        } else if let Some(entry) = p.entry() {
            lines[0] = entry.name.to_string_lossy().into_owned();
            lines[1] = entry_type(win, entry);
            lines[2] = if p.measuring_selected() {
                win.tr("Calculating…", "Обчислюю…").into()
            } else if let Some(measurement) = p.measurement() {
                match measurement {
                    Measurement::Stopped => win.tr("Stopped", "Зупинено").into(),
                    Measurement::Busy => win
                        .tr("Busy · try again", "Зайнято · повторіть пізніше")
                        .into(),
                    Measurement::Unavailable => win.tr("Unavailable", "Недоступно").into(),
                    Measurement::Ready(size, time) | Measurement::Old(size, time) => {
                        if let Some(date) = local::short_date(time, win.uk()) {
                            lines[4] = date;
                        }
                        if size.skipped > 0 {
                            lines[5] = size.skipped.to_string();
                        }
                        let amount = if let Some(n) = size.exact_bytes() {
                            bytes(n, win.uk())
                        } else {
                            format!(
                                "{} {}",
                                win.tr("At least", "Щонайменше"),
                                lower_bound(size.bytes, win.uk())
                            )
                        };
                        format!(
                            "{amount}  ·  {} {}",
                            size.files,
                            win.noun(
                                size.files as u64,
                                ["file", "files"],
                                ["файл", "файли", "файлів"],
                            )
                        )
                    }
                }
            } else {
                entry
                    .size
                    .map(|n| bytes(n, win.uk()))
                    .unwrap_or_else(|| "—".to_string())
            };
            lines[3] = entry
                .modified
                .and_then(|time| local::short_date(time, win.uk()))
                .unwrap_or_default();
            if let Some(n) = entry.size {
                lines[4] = format!(
                    "{n} {}",
                    win.noun(n, ["byte", "bytes"], ["байт", "байти", "байтів"])
                );
            }
        } else {
            lines[0] = p.shown_name(win, &self.places).into_owned();
            // The status already counts the rows of the list.
            lines[1] = if p.unavailable {
                win.tr("Folder unavailable", "Папка недоступна").into()
            } else if !p.ready() {
                win.tr("Reading…", "Читаю…").into()
            } else {
                self.folder_line(win)
            };
        }
        if self.facts_shown() {
            self.show_facts(win, &lines);
            return;
        }
        let details = self.metadata_visible(win);
        if details {
            self.show_details(win, &lines);
        } else {
            for (n, s) in lines.iter().enumerate() {
                win.text(INFO + n as u16, s);
            }
        }
        let count = p.view.len();
        let skipped = p.current_listing().skipped;
        // The strip along the bottom already tells about the selection.
        let told = self.tab().panes.len() > 1 && details && skipped == 0;
        let status = if self.committing() {
            win.tr("Confirming transfer…", "Підтвердження перенесення…")
                .into()
        } else if self.handoff.is_some() {
            win.tr(
                "Moving tab…   ·   Esc to cancel",
                "Перенесення вкладки…   ·   Esc для скасування",
            )
            .into()
        } else if p.unavailable && self.empty_state(win) == Some(empty::Empty::Unavailable) {
            // The page has the reason in the middle.
            String::new()
        } else if !p.message.is_empty() {
            p.message.clone()
        } else if p.unavailable {
            win.tr("Folder unavailable", "Папка недоступна").into()
        } else if told
            && !p.depth.active()
            && p.inside.is_none()
            && p.same.is_none()
            && (count > 0 || p.grouped())
        {
            String::new()
        } else if p.grouped() {
            let mut text = format!(
                "{} · {} {} {count}   ·   {}",
                win.tr("Selected", "Вибрано"),
                p.selection.rows.len(),
                win.tr("of", "із"),
                lines[2]
            );
            if skipped != 0 {
                text.push_str(&format!(
                    "   ·   {skipped} {}",
                    win.tr("unavailable", "недоступні")
                ));
            }
            text
        } else if let Some(text) = p.same_status(win) {
            text
        } else if let Some(text) = p.inside_status(win) {
            text
        } else if p.depth.active() {
            p.search_status(win, count)
        } else if count == 0 && skipped == 0 && p.filtered() {
            // The middle of the page tells it.
            String::new()
        } else if count == 0 && skipped == 0 && p.has_items() {
            win.tr("All items are hidden", "Усі об’єкти приховані")
                .into()
        } else {
            let partial = if skipped > 0 {
                format!("   ·   {skipped} {}", win.tr("unavailable", "недоступні"))
            } else {
                String::new()
            };
            // The address already shows the path. Say what is selected instead.
            let chosen = match p.entry() {
                Some(entry) => {
                    let mut text = format!("   ·   1 {}", win.tr("selected", "вибрано"));
                    if let Some(size) = entry.size.filter(|_| !entry.folder) {
                        text.push_str(&format!("   ·   {}", bytes(size, win.uk())));
                    }
                    text
                }
                None => String::new(),
            };
            // Only pictures are on show.
            let (en, uk) = if p.kind == KindFilter::Images {
                (
                    ["image", "images"],
                    ["зображення", "зображення", "зображень"],
                )
            } else {
                (["item", "items"], ["об’єкт", "об’єкти", "об’єктів"])
            };
            let noun = win.noun(count as u64, en, uk);
            format!("{count} {noun}{partial}{chosen}")
        };
        // Below several panes there is a note of a few short lines.
        let lines = match details && self.tab().panes.len() > 1 {
            true => status.replace(PARTS, "\n"),
            false => status,
        };
        win.text(STATUS, &lines);
    }

    pub(super) fn layout_tabs(&mut self, win: &Window, w: i32) {
        let origin = if w >= 820 { 216 } else { 92 };
        // Before the window buttons there is a place to drag the window.
        let free = (w - origin - 134 - 32 - 42).max(TAB_LEAST);
        let most = |room: i32| {
            let fit = (room + TAB_GAP) / (TAB_LEAST + TAB_GAP);
            (fit.max(1) as usize).min(TAB_SLOTS)
        };
        let overflow = self.tabs.len() > most(free);
        let room = free - if overflow { 2 * size::MARKS } else { 0 };
        let slots = self.tabs.len().min(most(room));
        self.tab_offset = self
            .tab_offset
            .min(self.active)
            .max((self.active + 1).saturating_sub(slots))
            .min(self.tabs.len() - slots);
        let others = slots as i32 - 1;
        let usual = TAB_OPEN + others * (TAB_IDLE + TAB_GAP);
        // Too many tabs share the place equally.
        let equal = (usual > room).then(|| (room - others * TAB_GAP) / slots as i32);
        let mut left = origin;
        for n in 0..TAB_SLOTS {
            let id = TAB + n as u16;
            let close = TAB_X + n as u16;
            if n >= slots {
                win.hide(id);
                win.hide(close);
                continue;
            }
            let i = self.tab_offset + n;
            let open = i == self.active;
            let pane = self.tabs[i].pane();
            let own = match self.preview {
                Some(Preview::Bin) if open => Some((bin::title(win).to_owned(), "\u{e74d}")),
                Some(Preview::Transfers) if open => {
                    Some((queue::title(win).to_owned(), "\u{e8ab}"))
                }
                Some(Preview::Archive) if open => Some((self.archive_name(), "\u{e7b8}")),
                Some(Preview::Phone) if open => Some((self.phone_name(), "\u{e8ea}")),
                _ => None,
            };
            let mark = own.as_ref().map(|(_, mark)| *mark);
            let label = match &own {
                Some((title, _)) => title.as_str().into(),
                None => pane.shown_name(win, &self.places),
            };
            win.draw_button(
                id,
                &if own.is_some() {
                    label.clone()
                } else {
                    pane.display_path(win)
                },
                Button {
                    label: label.to_string(),
                    active: open,
                    glyph: mark.unwrap_or(pane.location_icon()).into(),
                    frame: Some(Face::Tab),
                    pair: close,
                    ..Default::default()
                },
            );
            let width = equal.unwrap_or(if open { TAB_OPEN } else { TAB_IDLE });
            win.place(id, left, 10, width - 36, 35);
            // The keys close only the open tab.
            let keys = if open { " · Ctrl+W" } else { "" };
            let name = format!("{} {label}{keys}", win.tr("Close tab", "Закрити вкладку"));
            win.draw_button(
                close,
                &name,
                Button {
                    label: name.clone(),
                    active: open,
                    glyph: "\u{e8bb}".into(),
                    frame: Some(Face::TabClose),
                    pair: id,
                    ..Default::default()
                },
            );
            win.place(close, left + width - 36, 10, 36, 35);
            left += width + TAB_GAP;
        }
        let edge = left - TAB_GAP;
        win.tool(
            ADD_TAB,
            Face::Caption,
            "\u{e710}",
            win.tr("New tab · Ctrl+T", "Нова вкладка · Ctrl+T"),
            false,
        );
        win.place(ADD_TAB, edge + 12, 12, size::TOOL, size::TOOL);
        if overflow {
            for (id, x, mark, name) in [
                (
                    PREV_TAB,
                    edge + 12 + size::MARKS,
                    "\u{e76b}",
                    win.tr("Previous tab", "Попередня вкладка"),
                ),
                (
                    NEXT_TAB,
                    edge + 12 + 2 * size::MARKS,
                    "\u{e76c}",
                    win.tr("Next tab", "Наступна вкладка"),
                ),
            ] {
                win.tool(id, Face::Caption, mark, name, false);
                win.place(id, x, 12, size::TOOL, size::TOOL)
            }
        } else {
            win.hide(PREV_TAB);
            win.hide(NEXT_TAB);
        }
    }

    /// The path line of a single pane.
    fn path_fields(&self, win: &Window, a: Area) {
        const Y: i32 = 66;
        // A narrow line keeps only the way back and forward.
        let wide = a.width >= 580;
        for (n, (id, mark, name)) in [
            (BACK, "\u{e72b}", win.tr("Back · Alt+←", "Назад · Alt+←")),
            (
                NEXT,
                "\u{e72a}",
                win.tr("Forward · Alt+→", "Вперед · Alt+→"),
            ),
            (UP, "\u{e74a}", win.tr("Up · Alt+↑", "Вище · Alt+↑")),
            (REFRESH, "\u{e72c}", win.tr("Refresh · F5", "Оновити · F5")),
        ]
        .into_iter()
        .enumerate()
        {
            if !wide && n >= 2 {
                win.hide(id);
                continue;
            }
            win.tool(id, Face::Icon, mark, name, false);
            let x = a.x + if wide { 11 } else { 4 } + size::MARKS * n as i32;
            win.place(id, x, Y + 1, 30, 30);
        }
        let end = self.find_field(win, a) - 9;
        let page = self.pane().is_page();
        let mark = if page {
            self.pane().location_icon()
        } else {
            "\u{eda2}"
        };
        let left = a.x + if wide { 151 } else { 76 };
        win.field_with_inset(ADDRESS, [left, Y, end - left, 32], mark, 36);
        win.tool(
            PATH_MENU,
            Face::FieldIcon,
            "\u{e70d}",
            if page {
                win.tr("Locations · Alt+↓", "Розташування · Alt+↓")
            } else {
                win.tr("Folder hierarchy · Alt+↓", "Батьківські папки · Alt+↓")
            },
            false,
        );
        win.place(PATH_MENU, end - 31, Y + 3, 28, 26);
    }

    /// The search of a single pane. Returns its left edge.
    fn find_field(&self, win: &Window, a: Area) -> i32 {
        let end = a.x + a.width - 16;
        let width = (a.width * 2 / 7).clamp(200, 274);
        let bounds = [end - width, 66, width, 32];
        if win.value(FIND).is_empty() {
            win.hide(FIND_CLEAR);
            win.field(FIND, bounds, "\u{e721}");
        } else {
            win.field_with_inset(FIND, bounds, "\u{e721}", 40);
            let name = win.tr("Clear search · Esc", "Очистити пошук · Esc");
            win.tool(FIND_CLEAR, Face::FieldIcon, "\u{ea39}", name, false);
            win.place(FIND_CLEAR, end - 37, 69, 26, 26);
        }
        end - width
    }

    /// The button for clearing comes with the first letter.
    pub(super) fn find_changed(&self, win: &Window) {
        let shown = win.placed(FIND_CLEAR).is_some();
        if win.placed(FIND).is_some()
            && self.tab().panes.len() == 1
            && shown == win.value(FIND).is_empty()
        {
            self.find_field(win, self.area(win));
        }
    }

    /// The address inside a pane, with the two buttons that every pane has.
    fn pane_fields(&self, win: &Window, n: usize, [x, y, width]: [i32; 3], one: bool) {
        let tab = self.tab();
        let pane = &tab.panes[n];
        let active = n == tab.active;
        let (left, mut end) = (x + 8, x + width - 8);
        if active && tab.zoomed {
            let name = self.zoom_label(win);
            let wide = controls::command_width(name, false);
            win.tool(ZOOM, Face::Tool, "", name, false);
            win.place(ZOOM, end - wide, y, wide, size::FIELD);
            end -= wide + size::FRAMES;
        } else if active {
            win.hide(ZOOM);
        }
        let area = [left, y, end - left, 32];
        let searching = active && pane.searching;
        let (mark, name) = if searching {
            (
                "\u{e8bb}",
                win.tr("Clear filter · Esc", "Очистити фільтр · Esc"),
            )
        } else if pane.filtered() {
            (
                "\u{e721}",
                win.tr(
                    "Edit active filter · Ctrl+F",
                    "Змінити активний фільтр · Ctrl+F",
                ),
            )
        } else {
            (
                "\u{e721}",
                win.tr("Filter here · Ctrl+F", "Фільтр · Ctrl+F"),
            )
        };
        let more = win.tr("More actions", "Додаткові дії");
        for (id, x, mark, name) in [
            (PANE_FIND + n as u16, end - 59, mark, name),
            (PANE_MORE + n as u16, end - 29, "\u{e712}", more),
        ] {
            win.tool(id, Face::FieldIcon, mark, name, false);
            win.place(id, x, y + 4, 24, 24);
        }
        let caption = LABEL + n as u16;
        let mark = if pane.is_page() {
            pane.location_icon()
        } else {
            "\u{e74a}"
        };
        if !active {
            win.tool(caption, Face::Path, mark, &pane.display_path(win), false);
            win.place(caption, left + 1, y + 1, end - 65 - left, 30);
            return;
        }
        win.hide(caption);
        if searching {
            for id in [UP, PANE, ADDRESS] {
                win.hide(id);
            }
            win.field_with_inset(FIND, area, "\u{e721}", 65);
            return;
        }
        win.hide(FIND);
        let (number, total) = (tab.active_number(), tab.panes.len());
        let place = pane.shown_name(win, &self.places);
        let name = if win.uk() {
            format!("Область {number} з {total}, {place}, активна")
        } else {
            format!("Pane {number} of {total}, {place}, active")
        };
        // Only one of the panes has room, or was asked for.
        let label = match (one, win.uk()) {
            (true, true) => format!("{number} з {total}"),
            (true, false) => format!("{number} of {total}"),
            (false, true) => "Активна".into(),
            (false, false) => "Active".into(),
        };
        let size = controls::tiny_width(&label).unwrap_or(44) + 12;
        win.draw_button(
            PANE,
            &name,
            Button {
                label,
                frame: Some(Face::FieldIcon),
                ..Default::default()
            },
        );
        win.place(PANE, end - 66 - size, y + 4, size, 24);
        if pane.is_page() {
            win.hide(UP);
        } else {
            let name = win.tr("Up · Alt+↑", "Вище · Alt+↑");
            win.tool(UP, Face::FieldIcon, mark, name, false);
            win.place(UP, left + 7, y + 4, 24, 24);
        }
        win.field_with_inset(ADDRESS, area, mark, 66 + size);
    }

    /// Where Details, the views and Sort begin, and how wide Sort is. The line
    /// before Details has 24 pixels to what can be seen on both sides, and so
    /// have the words of Sort to the views. Only its mark is in a narrow
    /// toolbar.
    fn toolbar_end(&self, win: &Window, a: Area) -> [i32; 4] {
        let details = a.w - 22 - if win.uk() { 114 } else { 93 };
        let sort = if a.width < 860 {
            size::TOOL
        } else {
            controls::bare_width(Self::sort_name(win), true)
        };
        let (view, end) = match self.view_width(a) {
            // Only the mark that divides the pane.
            0 if self.tab().panes.len() == 1 => (details - 56, details - 60),
            // The button is on, and what is seen of it is its ground.
            0 => (details - 64, details - 72),
            view => (details - 33 - view, details - 41 - view),
        };
        [details, view, end - sort, sort]
    }

    fn sort_name(win: &Window) -> &'static str {
        win.tr("Sort", "Сортування")
    }

    /// The free place between the file commands and Sort.
    fn toolbar_space(&self, win: &Window, a: Area) -> (i32, i32) {
        let left = a.x
            + match a.width {
                820.. => 16 + create_width(win) + 24 + 6 * size::MARKS + 13 + 30,
                // Share needs 740.
                740.. => 11 + 8 * size::MARKS,
                _ => 11 + 7 * size::MARKS,
            };
        (left, self.toolbar_end(win, a)[2])
    }

    /// What narrows the list, before Sort. A whole folder has no such chip.
    fn type_chip(&self, win: &Window) {
        let p = self.pane();
        let narrowed = p.filtered()
            || p.depth.active()
            || p.inside.is_some()
            || p.kind != KindFilter::All
            || p.label.is_some();
        if !narrowed || p.is_page() || self.preview.is_some() {
            if win.focused() == TYPE_FILTER {
                win.focus(self.content_focus());
            }
            return win.hide(TYPE_FILTER);
        }
        let mark = match (p.label, p.kind) {
            (Some(_), _) => "\u{e8ec}",
            (_, KindFilter::Images) => "\u{eb9f}",
            _ => "\u{e71c}",
        };
        let name = Self::narrowed_by(win, p);
        let words = controls::button_width(&name).unwrap_or(0);
        let width = (words + 21 + 28).max(110);
        let (left, right) = self.toolbar_space(win, self.area(win));
        let y = if self.tab().panes.len() > 1 { 66 } else { 114 };
        // "All types" narrows nothing.
        let on = p.kind != KindFilter::All
            || p.label.is_some()
            || p.inside.is_some()
            || p.same.is_some();
        if right - 8 - width >= left + 8 {
            win.tool(TYPE_FILTER, Face::Tool, mark, &name, on);
            win.place(TYPE_FILTER, right - 8 - width, y + 2, width, 28);
        } else {
            // A mark that is on has a frame.
            let gap = match self.toolbar_end(win, self.area(win))[3] {
                _ if on => 8,
                size::TOOL => 4,
                _ => 13,
            };
            win.tool(TYPE_FILTER, Face::Icon, mark, &name, on);
            win.place(TYPE_FILTER, right - gap - 30, y + 1, 30, 30);
        }
    }
    /// Everything that belongs to the folder under a page of its own.
    pub(super) fn hide_browsing(win: &Window) {
        for id in [
            BACK,
            NEXT,
            UP,
            REFRESH,
            PATH_MENU,
            ADDRESS,
            FIND,
            FIND_CLEAR,
            TYPE_FILTER,
            ZOOM,
            PREVIEW_PREV,
            PREVIEW_NEXT,
            MORE,
            PANE,
            DETAILS,
            SPLIT,
            SORT,
        ]
        .into_iter()
        .chain(PANE_FIND..PANE_TOOLS_END)
        {
            win.hide(id);
        }
    }

    fn hide_commands(win: &Window) {
        for id in (operations::CUT..=operations::CREATE).chain([VIEW_LIST, GALLERY, SHARE]) {
            win.hide(id);
        }
    }

    /// Enable only commands that would act on the current selection.
    fn enable_commands(&self, win: &Window) {
        let p = self.pane();
        let ready = p.ready() && !p.is_page() && self.preview.is_none();
        let some = ready && (p.grouped() || p.entry().is_some());
        for (id, enabled) in [
            (operations::CREATE, ready),
            (operations::PASTE, ready),
            (operations::CUT, some),
            (operations::COPY, some),
            (operations::RECYCLE, some),
            (operations::RENAME, some && self.can_rename()),
            (SHARE, self.can_share()),
        ] {
            win.enable(id, enabled);
        }
    }

    /// Width of the list and gallery switch, which also holds the split
    /// command. Zero when only the split command is available.
    fn view_width(&self, a: Area) -> i32 {
        if !self.pane().is_page() && self.preview.is_none() && a.width >= 740 {
            theme::track_width(&VIEWS)
        } else {
            0
        }
    }

    /// Returns the left edge after the last command.
    fn file_commands(&self, win: &Window, x: i32, y: i32, wide: bool, share: bool) -> i32 {
        use operations::{COPY, CREATE, CUT, PASTE, RECYCLE, RENAME};
        let create = win.tr("New folder or file", "Створити папку або файл");
        let label = if wide {
            win.tr("New", "Створити")
        } else {
            ""
        };
        win.draw_button(
            CREATE,
            create,
            Button {
                label: label.into(),
                glyph: "\u{e710}".into(),
                frame: Some(if wide { Face::Tool } else { Face::Icon }),
                ..Default::default()
            },
        );
        let long = create_width(win);
        let mut x = x;
        if !wide {
            win.place(CREATE, x, y + 1, size::TOOL, size::TOOL);
            x += size::MARKS;
        } else {
            // As high as the views in the same row.
            win.place(CREATE, x, y, long, size::FIELD);
            x += long;
            // 15 pixels to the frame, and to the mark inside the next button.
            win.rule([x + 15, y + 7, 1, 18]);
            x += 24;
        }
        for (id, mark, name) in [
            (CUT, "\u{e8c6}", win.tr("Cut · Ctrl+X", "Вирізати · Ctrl+X")),
            (
                COPY,
                "\u{e8c8}",
                win.tr("Copy · Ctrl+C", "Копіювати · Ctrl+C"),
            ),
            (
                PASTE,
                "\u{e77f}",
                win.tr("Paste · Ctrl+V", "Вставити · Ctrl+V"),
            ),
            (
                RENAME,
                "\u{e70f}",
                win.tr("Rename · F2", "Перейменувати · F2"),
            ),
            (SHARE, "\u{e72d}", win.tr("Share", "Поділитися")),
            (
                RECYCLE,
                "\u{e74d}",
                win.tr("Move to Recycle Bin · Del", "Перемістити до Кошика · Del"),
            ),
        ] {
            if id == SHARE && !share {
                win.hide(id);
                continue;
            }
            win.tool(id, Face::Icon, mark, name, false);
            win.place(id, x, y + 1, 30, 30);
            x += size::MARKS;
        }
        x
    }

    fn toolbar(&self, win: &Window, a: Area, multiple: bool) {
        for id in [PREVIEW_PREV, PREVIEW_NEXT, PREVIEW_NAME] {
            win.hide(id);
        }
        let [details, left, sort, sort_width] = self.toolbar_end(win, a);
        let wide = a.width >= 820;
        let y = if multiple { 66 } else { 114 };
        let page = self.pane().is_page();
        // Marks without frames stand under the way back.
        let mut x = a.x + if wide && !page { 16 } else { 11 };
        win.hide(PREVIEW_BUTTON);
        if !page {
            x = self.file_commands(win, x, y, wide, a.width >= 740);
            if wide {
                // As far from the mark before it as from the one after it.
                win.rule([x + 4, y + 7, 1, 18]);
                x += 13;
            }
        } else if self.pane().is_home() {
            x += size::MARKS;
        }
        let more = win.tr("More actions", "Додаткові дії");
        win.tool(MORE, Face::Icon, "\u{e712}", more, false);
        win.place(MORE, x, y + 1, 30, 30);
        win.tool(
            DETAILS,
            Face::Toggle,
            "\u{e8a0}",
            win.tr("Details", "Відомості"),
            self.metadata_chosen(win),
        );
        win.place(DETAILS, details, y, a.w - 22 - details, 32);
        win.rule([details - 9, y + 7, 1, 18]);
        let view = self.view_width(a);
        win.tool(
            SPLIT,
            if view == 0 { Face::Icon } else { Face::Segment },
            "\u{e89f}",
            if multiple {
                win.tr("Pane layout", "Схема областей")
            } else {
                win.tr("Split pane", "Поділити область")
            },
            multiple,
        );
        if view == 0 {
            win.hide(VIEW_LIST);
            win.hide(GALLERY);
            win.place(SPLIT, left, y + 1, 30, 30);
        } else {
            win.well([left, y, view, size::FIELD]);
            let mut places = theme::track([left, y], &VIEWS);
            let mut place = |id| {
                if let Some([x, y, w, h]) = places.next() {
                    win.place(id, x, y, w, h);
                }
            };
            let both = self.pane().view.multiple();
            let gallery = both && self.pane().gallery;
            for (id, mark, active) in [
                (VIEW_LIST, "\u{e8fd}", !gallery && !multiple),
                (GALLERY, "\u{f0e2}", gallery && !multiple),
            ] {
                let name = if id == VIEW_LIST {
                    win.tr("List · Ctrl+Shift+6", "Список · Ctrl+Shift+6")
                } else {
                    win.tr("Gallery · Ctrl+Shift+2", "Галерея · Ctrl+Shift+2")
                };
                win.tool(id, Face::Segment, mark, name, active);
                win.enable(id, both && self.pane().ready());
                place(id);
            }
            place(SPLIT);
        }
        if page {
            win.hide(PREVIEW_BUTTON);
            win.hide(SORT);
            win.tool(
                HOME_ADD,
                Face::Icon,
                "\u{e8f4}",
                win.tr("Pin a folder", "Закріпити папку"),
                false,
            );
            if self.pane().is_home() {
                win.place(HOME_ADD, a.x + 11, y + 1, 30, 30);
            } else {
                win.hide(HOME_ADD);
            }
            let name = if self.pane().is_home() {
                win.tr("Edit pins", "Змінити список")
            } else {
                win.tr("Manage", "Змінити")
            };
            win.tool(PAGE_EDIT, Face::Quiet, "", name, false);
            let width = controls::bare_width(name, false);
            if self.pane().label_page().is_some() {
                win.hide(PAGE_EDIT);
            } else {
                win.place(PAGE_EDIT, left - 8 - width, y, width, 32);
            }
            return;
        }
        let narrow = sort_width == size::TOOL;
        win.tool(
            SORT,
            if narrow { Face::Icon } else { Face::Quiet },
            "\u{e8cb}",
            Self::sort_name(win),
            false,
        );
        let (top, high) = if narrow {
            (y + 1, size::TOOL)
        } else {
            (y, size::FIELD)
        };
        win.place(SORT, sort, top, sort_width, high);
    }
    pub(super) fn layout(&mut self, win: &Window) {
        self.cancel_marquee(win);
        if win.minimized() {
            return;
        }
        self.panel.invalidate();
        self.show_landing();
        if self.layout_picture(win) || self.layout_facts(win) {
            return;
        }
        win.turn_page();
        for id in (PICTURE..PIC_END).chain([
            PREVIEW,
            PROPERTIES,
            operations::SHOW_ITEM,
            CARD_TRUST,
            CARD_SUM,
        ]) {
            win.hide(id);
        }
        let a = self.area(win);
        let (w, h) = (a.w, a.h);
        let multiple = self.tab().panes.len() > 1;
        let preview = self.preview.is_some();
        let saved = self.saved_group();
        let bin = self.bin_shown();
        let archive = self.archive_shown();
        let phone = self.phone_shown();
        let from_card = (CARD..CARD_END).contains(&win.focused());
        if self.preview.is_some() || self.pane().is_page() || saved.is_some() {
            Self::hide_commands(win);
        }
        if !bin {
            for id in [BIN, BIN_FIND].into_iter().chain(BIN_REFRESH..=BIN_SHOW) {
                win.hide(id);
            }
        }
        if !archive {
            for id in ARC..=ARC_NOTE {
                win.hide(id);
            }
        }
        if !phone {
            for id in PHONE..PHONE_END {
                win.hide(id);
            }
        }
        let queue = self.queue_shown();
        if !queue {
            self.hide_queue(win);
        }
        let short_header = !bin && !archive && !phone && multiple;
        if !multiple && a.width >= details::DOCK_WIDTH {
            self.compact_details = false;
        }
        let details = self.metadata_visible(win);
        let side = self.side_panel(win);
        let right = side.filter(|s| !s.overlay).map_or(0, |s| s.w);
        if let Some(s) = side.filter(|s| s.overlay) {
            win.place_over(DETAIL_BACKING, [s.x, s.y, s.w, s.h], corner::CARD);
        } else {
            win.hide(DETAIL_BACKING);
        }
        let bottom = if details && multiple { 78 } else { 0 };
        let bare = bin && self.bin_bare();
        let quiet = queue && self.queue_quiet() || bin && self.bin_quiet();
        win.frame(
            a,
            Parts {
                right,
                bottom,
                side_y: 157,
                separator: if queue {
                    queue::TOP - 1
                } else if phone || bare || !bin && !archive && self.cards_visible() {
                    110
                } else if short_header {
                    // Every pane has a frame of its own.
                    0
                } else {
                    156
                },
                status: bottom == 0 && !quiet,
            },
        );
        self.layout_tabs(win, w);
        self.places(win, a);
        if !self.cards_visible() {
            self.hide_cards(win);
        }
        if !self.pane().is_page() || preview {
            win.hide(HOME_ADD);
            win.hide(PAGE_EDIT);
        }
        if saved.is_none() {
            for id in SAVED..=SAVED_CHECK {
                win.hide(id);
            }
        }
        if let Some(group) = saved {
            self.saved_layout(win, a, group);
        } else if bin {
            self.bin_layout(win, a);
        } else if archive {
            self.browse_layout(win, a);
        } else if phone {
            self.phone_layout(win, a);
        } else if queue {
            self.queue_layout(win, a);
        } else if self.cards_visible() {
            self.layout_cards(win, a);
        } else {
            self.toolbar(win, a, multiple);
        }
        if bin || queue || archive || phone || saved.is_some() {
            // They have their own first line.
        } else if !short_header {
            self.path_fields(win, a);
        } else {
            // Every pane has its own address without room for these.
            for id in [BACK, NEXT, REFRESH, PATH_MENU, FIND_CLEAR] {
                win.hide(id);
            }
        }
        self.drives.strip = (bottom == 0 && !quiet).then(|| {
            win.lettering(STATUS, Text::Status);
            let end = side.map_or(w - 10, |s| s.x);
            [a.x + 18, h - 42, end - a.x - 36, 28]
        });
        self.read_free();
        if let Some([x, y, w, h]) = self.drives.strip {
            win.place(STATUS, x, y, w, h);
        } else if quiet {
            win.hide(STATUS);
        }
        self.layout_grid(win, a, right, bottom);
        // The grid hides the words of its own empty folder.
        if saved.is_some() {
            self.saved_empty(win);
        }
        if bin {
            self.bin_empty(win, a);
        }
        if archive {
            self.browse_empty(win, a);
        }
        if phone {
            self.phone_empty(win, a);
        }
        if queue {
            self.queue_empty(win, a);
        }
        self.refresh_cached_views(win);
        self.layout_info(win, a, bottom);
        self.detail(win);
        if from_card && !preview && !self.cards_visible() {
            win.focus(self.list());
        }
    }

    pub(super) fn layout_grid(&mut self, win: &Window, a: Area, right: i32, bottom: i32) {
        let h = a.h;
        let preview = self.preview.is_some() || self.cards_visible();
        let multiple = self.tab().panes.len() > 1;
        let height = Self::grid_height(h, bottom);
        let mut empty = None;
        let mut strip = None;
        let mut tiles = self.tiles.room;
        if self.cards_visible() {
            let y = if h >= 640 { 174 } else { 153 };
            empty = Some([a.x, y, a.width, h - y - 46]);
        }
        let one = multiple && (self.tab().zoomed || !self.grid_fits(win));
        let mut frames = Vec::new();
        if !multiple || preview {
            win.hide(PANE);
        }
        for n in 0..4 {
            let id = LIST + n as u16;
            let caption = LABEL + n as u16;
            let active = n == self.tab().active;
            let Some(p) = self
                .tab()
                .panes
                .get(n)
                .filter(|_| !preview && (!one || active))
            else {
                win.hide(id);
                win.hide(caption);
                win.hide(PANE_FIND + n as u16);
                win.hide(PANE_MORE + n as u16);
                continue;
            };
            let (x, y, width, height) = if !multiple {
                (a.x, 157, a.width - right, h - 203)
            } else if one {
                (a.x + 8, 110, a.width - 16, height)
            } else {
                let (x, y, w, h) = self.tab().bounds(n, a.width - 16, height);
                (a.x + 8 + x, 110 + y, w, h)
            };
            controls::muted_rows(win.child(id), multiple && !active);
            let (x, width, head, mut rows_height) = if multiple {
                frames.push(([x, y, width, height], active));
                self.pane_fields(win, n, [x, y + 8, width], one);
                // The list keeps clear of the frame and its round corners.
                (x + 1, width - 2, 47, height - 47 - 5)
            } else {
                for id in [caption, PANE_FIND, PANE_MORE, ZOOM] {
                    win.hide(id);
                }
                (x, width, 0, height)
            };
            if active && self.empty_state(win).is_some() {
                // Keep the native list header and keyboard focus available.
                let names = if self.bare() { 0 } else { 40 };
                let free = self.side_panel(win).map_or(width, |s| s.x - x);
                empty = Some([x, y + head + names, free, rows_height - names]);
                rows_height = names.max(1);
            }
            let mut head = head;
            if active && empty.is_none() && width >= 352 && rows_height >= 240 && self.batch_shown()
            {
                strip = Some([x + 16, y + head + 18, width - 32, 60]);
                head += 93;
                rows_height -= 93;
            }
            let grid = p.gallery && p.view.multiple() && p.view.len() > 0;
            let handle = win.child(id);
            let prior = win.first_row(id);
            let before = gallery::grid(handle).map(|g| g.columns(handle));
            if active {
                tiles = (width, rows_height);
            }
            let size = grid.then_some(self.tiles.value);
            let changed = gallery::configure(handle, id, size, width, rows_height, win.dpi());
            let active_grid = gallery::grid(handle);
            let (left, top) = if active_grid.is_some() {
                gallery::Grid::insets(rows_height)
            } else {
                (0, 0)
            };
            win.place(
                id,
                x + left,
                y + head + top,
                width - left,
                rows_height - top,
            );
            let reflow = before != active_grid.map(|g| g.columns(handle));
            if (changed || reflow) && p.view.len() > 0 {
                win.restore_first_row(id, prior.min(p.view.len() - 1));
            }
            if active_grid.is_some() {
                continue;
            }
            columns::fit(win, id, p);
        }
        win.panes(frames);
        self.tiles.room = tiles;
        // The empty message occupies the rest of the pane, below the
        // shortened native list. Keep its exact client bounds for menus.
        self.empty_area = empty.map(|[x, y, w, h]| windows::Win32::Foundation::RECT {
            left: win.px(x),
            top: win.px(y),
            right: win.px(x + w),
            bottom: win.px(y + h),
        });
        self.layout_batch(win, strip);
        self.layout_empty(win, empty);
        self.layout_dividers(win, a, height, multiple && !preview && !one);
    }

    fn layout_info(&self, win: &Window, a: Area, bottom: i32) {
        let h = a.h;
        if !self.metadata_visible(win) || self.pane().is_page() {
            details::hide(win);
        }
        if bottom > 0 && self.pane().is_page() {
            let y = h - 77;
            let section = (a.width - 72) / 3;
            win.lettering(STATUS, Text::SideNote);
            win.place(STATUS, a.x + 18 + 2 * (section + 18), y, section, 52);
            for n in 0..4 {
                win.lettering(INFO + n, if n == 0 { Text::SideName } else { Text::Side });
                win.place(
                    INFO + n,
                    a.x + 18 + (section + 18) * i32::from(n / 2),
                    y + 26 * i32::from(n % 2),
                    section,
                    26,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
