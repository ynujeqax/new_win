use super::*;
use crate::workspace::{
    chrome::{self, Area},
    window::Menu,
};
use new_win::files::{
    Entry,
    bookmarks::{Collection, Link},
    split::Divider,
};
use windows::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::ScreenToClient,
    UI::WindowsAndMessaging::GetForegroundWindow,
};

// After the numbers of the columns in the menu.
const ASCENDING: u16 = 10;
const DESCENDING: u16 = 11;
/// The pins in the menu with all locations.
const PIN_ROWS: u16 = 21_000;

fn beside_rows(win: &Window, names: &[String], current: Option<&str>) -> Menu {
    let mut menu = Menu::default();
    menu.look(&crate::popup::FOLDERS);
    for (id, name) in (1..).zip(names.iter().take(BESIDE)) {
        let here = current.is_some_and(|c| c.eq_ignore_ascii_case(name));
        menu.option(id, name, here, true);
    }
    if names.len() > BESIDE {
        let all = preview::grouped(names.len() as u64, win.uk());
        menu.separator();
        let title = match win.uk() {
            true => format!("Усі папки: {all}"),
            false => format!("All folders: {all}"),
        };
        menu.action(BESIDE as u16 + 1, &title);
    }
    menu
}

// A row borrows a path, not a copy of every prefix of a deep directory.
// Use the committed location even if the edit holds an invalid draft.
fn path_rows(path: &Path) -> impl Iterator<Item = (&Path, &std::ffi::OsStr)> {
    path.ancestors()
        .take_while(|p| p.is_absolute())
        .map(|p| (p, p.file_name().unwrap_or(p.as_os_str())))
}

/// So many folders stand in a menu. The page has the rest.
const BESIDE: usize = 300;

/// The address was asked for the folders that lie beside one of its own.
pub(super) struct Beside {
    folder: PathBuf,
    /// The page that was open then.
    page: PathBuf,
    at: RECT,
}

/// The names of the folders in the parent of this one, which is always there.
fn read_beside(folder: &Path, hidden: bool) -> io::Result<Vec<String>> {
    let parent = folder.parent().ok_or(io::ErrorKind::NotFound)?;
    let listing = Listing::read(parent, || false)?;
    let this = folder.file_name().unwrap_or_default();
    let shown = |_, entry: &Entry| {
        entry.folder && (hidden || !entry.hidden || entry.name.eq_ignore_ascii_case(this))
    };
    let sort = Sort {
        column: Column::Name,
        descending: false,
    };
    let rows = listing.chosen_view(shown, sort, |_| None).into_iter();
    let name = |row: usize| listing.entries[row].name.to_str().map(str::to_owned);
    Ok(rows.filter_map(name).collect())
}

impl Files {
    pub(super) fn ask_beside(&mut self, win: &Window, folder: PathBuf, at: RECT) {
        let hidden = self.pane().hidden;
        let asked = folder.clone();
        let read = move || {
            let names = read_beside(&folder, hidden);
            Reply::Beside(folder, names)
        };
        if self.jobs.submit(read) {
            self.beside = Some(Beside {
                folder: asked,
                page: self.pane().location.path.clone(),
                at,
            });
        } else {
            win.error(win.tr("Could not read the folder", "Не вдалося прочитати папку"));
        }
    }

    pub(super) fn beside_ready(
        &mut self,
        win: &Window,
        folder: PathBuf,
        names: io::Result<Vec<String>>,
    ) {
        // A slow drive may answer when the person is already somewhere else.
        let asked = self.beside.take_if(|asked| asked.folder == folder);
        let Some(asked) = asked.filter(|asked| asked.page == self.pane().location.path) else {
            return;
        };
        let front = unsafe { GetForegroundWindow() };
        let away = !front.is_invalid() && front != win.handle;
        let (Some(parent), false) = (folder.parent(), away) else {
            return;
        };
        let Ok(names) = names else {
            win.error(win.tr("Could not read the folder", "Не вдалося прочитати папку"));
            return;
        };
        let current = folder.file_name().and_then(|name| name.to_str());
        let choice = match beside_rows(win, &names, current).below(win, asked.at) {
            Ok(choice) => choice,
            Err(error) => return win.error(&error.message()),
        };
        crate::workspace::controls::address::follow(None);
        let next = match usize::from(choice) {
            0 => return,
            n if n <= names.len().min(BESIDE) => parent.join(&names[n - 1]),
            _ => parent.to_owned(),
        };
        if next != self.pane().location.path {
            self.read(win, next, Move::Open);
            win.focus(self.content_focus());
        }
    }

    pub(super) fn path_menu(&mut self, win: &Window, at: Option<RECT>) -> Result<()> {
        // A pane has no button for it, only its address and Alt+Down.
        let from = if self.tab().panes.len() > 1 {
            ADDRESS
        } else {
            PATH_MENU
        };
        if self.pane().is_page() {
            return self.place_menu(win, from);
        }
        let path = &self.pane().location.path;
        let mut menu = Menu::default();
        for (id, (_, label)) in (1..=u16::MAX).zip(path_rows(path)) {
            menu.option(id, &label.to_string_lossy(), id == 1, id != 1);
        }
        let choice = match at {
            Some(place) => menu.below(win, place)?,
            None => menu.show(win, from)?,
        };
        crate::workspace::controls::address::follow(None);
        if choice > 1 {
            let Some((parent, _)) = path_rows(path).nth(usize::from(choice - 1)) else {
                return Ok(());
            };
            self.read(win, parent.to_owned(), Move::Open);
            win.focus(self.content_focus());
        }
        Ok(())
    }

    fn minimum_width(&self) -> i32 {
        if self.tab().panes.len() > 1 {
            Divider::Columns.minimum_span() + 16
        } else {
            640
        }
    }

    pub(super) fn area(&self, win: &Window) -> Area {
        win.area(self.minimum_width())
    }
    pub(super) fn metadata_visible(&self, win: &Window) -> bool {
        self.metadata_chosen(win) && (self.tab().panes.len() > 1 || !self.bare())
    }

    /// The details are switched on, though an empty folder does not show them.
    pub(super) fn metadata_chosen(&self, win: &Window) -> bool {
        if self.preview.is_some() || self.cards_visible() {
            return false;
        }
        let area = self.area(win);
        if self.tab().panes.len() > 1 {
            self.details && area.h >= 407
        } else if area.width < details::DOCK_WIDTH {
            self.compact_details
        } else {
            self.details
        }
    }

    pub(super) fn toggle_details(&mut self, win: &Window) {
        // Capture each pane before the strip takes space or the gallery
        // reflows. Preserve a deliberate scroll away from the focused row.
        let visible = std::array::from_fn::<_, 4, _>(|n| {
            let id = LIST + n as u16;
            let row = self.tab().panes.get(n)?.selection.focus?;
            win.row_visible(id, row).then_some((id, row))
        });
        if self.tab().panes.len() == 1 && self.area(win).width < details::DOCK_WIDTH {
            self.compact_details = !self.compact_details;
        } else {
            self.details = !self.details;
        }
        win.turn_page();
        self.layout(win);
        for (id, row) in visible.into_iter().flatten() {
            if win.tab_stop(id) {
                win.reveal_row(id, row);
            }
        }
        self.read_restored(win, READING);
    }

    pub(super) fn toggle_navigation(&mut self, win: &Window) -> Result<()> {
        let a = self.area(win);
        if !a.rail && (win.navigation.get() || a.w < 226 + self.minimum_width()) {
            return self.place_menu(win, chrome::MENU);
        }
        win.navigation.set(!a.rail);
        win.turn_page();
        self.layout(win);
        Ok(())
    }

    pub(super) fn open_place(&mut self, win: &Window, id: u16) {
        if id == HOME {
            self.visit_page(win, Move::Open, CollectionPage::Home);
        } else if id == FAVORITES {
            self.visit_page(win, Move::Open, CollectionPage::Favorites);
        } else if id == BIN_NAV {
            self.show_bin(win);
        } else if id == QUEUE_NAV {
            self.open_queue(win);
        } else if (PHONE_NAV..PHONE_NAV_END).contains(&id) {
            self.show_phone(win, id);
        } else if let Some(place) = self.places.get(usize::from(id - LOCATION)) {
            self.read(win, place.3.clone(), Move::Open);
            win.focus(self.content_focus());
        }
    }

    pub(super) fn place_name(&self, win: &Window, p: &Place) -> String {
        if p.0.is_empty() {
            self.drives.title(win, &p.3)
        } else {
            win.tr(p.0, p.1).to_string()
        }
    }
    pub(super) fn place_rows(&self, win: &Window, pins: &[Link]) -> Menu {
        let mut menu = Menu::default();
        menu.option(HOME, win.tr("Home", "Головна"), self.pane().is_home(), true)
            .mark("\u{e80f}");
        menu.option(
            FAVORITES,
            win.tr("Favorites", "Обране"),
            self.pane().is_favorites(),
            true,
        )
        .mark("\u{e734}");
        let queue = queue::title(win);
        menu.option(QUEUE_NAV, queue, self.queue_shown(), true)
            .mark("\u{e8ab}");
        menu.separator();
        for (n, pin) in pins.iter().enumerate() {
            menu.option(
                PIN_ROWS + n as u16,
                &saved::view::link_name(win, pin),
                pin.path() == self.pane().location.path,
                !pin.path().as_os_str().is_empty(),
            )
            .mark(pin.standard().map_or("\u{e8b7}", |folder| folder.glyph()));
        }
        if !pins.is_empty() {
            menu.separator();
        }
        let drives = self
            .places
            .iter()
            .enumerate()
            .filter(|(_, p)| p.0.is_empty());
        for (n, p) in drives {
            menu.option(
                LOCATION + n as u16,
                &self.place_name(win, p),
                p.3 == self.pane().location.path,
                true,
            )
            .mark(p.2);
        }
        for (id, name) in self.phones() {
            menu.option(id, name, self.phone_active(id), true)
                .mark("\u{e8ea}");
        }
        menu.option(BIN_NAV, bin::title(win), self.bin_shown(), true)
            .mark("\u{e74d}");
        let labels = labels::used();
        if !labels.is_empty() {
            menu.separator();
        }
        for label in labels {
            let current = self.pane().label_page() == Some(label);
            menu.option(
                LABELED + label as u16,
                labels::name(label, win.uk()),
                current,
                true,
            )
            .dot(label.color());
        }
        menu.separator();
        menu.option(SETTINGS, win.tr("Settings", "Параметри"), false, true)
            .mark("\u{e713}");
        menu
    }

    pub(super) fn place_menu(&mut self, win: &Window, id: u16) -> Result<()> {
        let list = self.saved.pins().clone();
        let pins = list.items(Collection::Pinned);
        let key = self.place_rows(win, pins).show(win, id)?;
        self.place_chosen(win, key, pins);
        Ok(())
    }

    pub(super) fn place_chosen(&mut self, win: &Window, key: u16, pins: &[Link]) {
        if key == SETTINGS {
            crate::workspace::launch(win, "--start-settings", None);
        } else if (LABELED..LABELED_END).contains(&key) {
            // The sidebar only narrows the folder on screen. This is a menu of
            // places, so the row goes to one.
            let label = labels::Label::ALL[usize::from(key - LABELED)];
            self.visit_page(win, Move::Open, CollectionPage::Label(label));
        } else if matches!(
            key,
            FAVORITES | BIN_NAV | QUEUE_NAV | PLACE..PLACE_END | PHONE_NAV..PHONE_NAV_END
        ) {
            self.open_place(win, key);
        } else if let Some(pin) = key
            .checked_sub(PIN_ROWS)
            .and_then(|n| pins.get(usize::from(n)))
        {
            self.open_pin(win, pin.clone());
        }
    }

    /// The one after the active pane, in the order on screen.
    pub(super) fn next_pane(&mut self, win: &Window) {
        let rank = self.tab().active_number() % self.tab().panes.len();
        let index = self.tab().visual_order()[rank];
        self.activate_pane(win, index);
    }
    pub(super) fn activate_pane(&mut self, win: &Window, n: usize) {
        if n >= self.tab().panes.len() {
            return;
        }
        self.finish_filter(win);
        self.end_preview(win);
        if n != self.tab().active {
            self.stop_size(win);
            self.tab_mut().active = n;
            win.turn_page();
            self.sync(win);
            self.layout(win);
        }
        win.focus(self.content_focus());
    }

    /// One step back or forward in the pane below the mouse, which becomes the
    /// active one. Nothing happens where there is no way.
    pub(super) fn travel_at(&mut self, win: &Window, back: bool, at: Option<POINT>) {
        // Leaving the field accepts a good name, as a click on the button does.
        self.finish_name(win, false);
        let below = at.filter(|_| self.preview.is_none());
        if let Some(n) = below.and_then(|at| self.pane_below(win, at))
            && n != self.tab().active
        {
            if !self.tab().panes[n].location.leads(back) {
                return;
            }
            self.activate_pane(win, n);
        }
        self.travel(win, back);
    }

    /// The same for the keyboard. A page over the folder counts as one step,
    /// and the quick look goes to the file before or after.
    pub(super) fn travel(&mut self, win: &Window, back: bool) {
        match self.preview {
            None => self.action(win, if back { BACK } else { NEXT }),
            Some(Preview::Picture(_)) => self.step_preview(win, !back),
            Some(_) if !back => {}
            Some(Preview::Archive) => self.browse_up(win),
            Some(Preview::Phone) => self.phone_up(win),
            Some(_) => self.leave_page(win),
        }
    }

    fn pane_below(&self, win: &Window, mut at: POINT) -> Option<usize> {
        let tab = self.tab();
        if tab.panes.len() == 1 || tab.zoomed || !self.grid_fits(win) {
            return None;
        }
        let _ = unsafe { ScreenToClient(win.handle, &mut at) };
        (0..tab.panes.len()).find(|&n| {
            let list = win.placed(LIST + n as u16);
            let name = win.placed(LABEL + n as u16);
            [list, name].into_iter().flatten().any(|[x, y, w, h]| {
                let (left, top) = (win.px(x), win.px(y));
                (left..left + win.px(w)).contains(&at.x) && (top..top + win.px(h)).contains(&at.y)
            })
        })
    }

    pub(super) fn pane_menu(&mut self, win: &Window) -> Result<()> {
        let mut menu = Menu::default();
        for (rank, &i) in self.tab().visual_order().iter().enumerate() {
            let p = &self.tab().panes[i];
            menu.option(
                i as u16 + 1,
                &format!("{}   {}\tAlt+{}", rank + 1, p.display_path(win), rank + 1),
                i == self.tab().active,
                true,
            );
        }
        if let Some(n) = menu.show(win, PANE)?.checked_sub(1) {
            self.activate_pane(win, usize::from(n))
        }
        Ok(())
    }
    pub(super) fn sort_menu(&mut self, win: &Window) -> Result<()> {
        let chosen = self.sort_rows(win).show(win, SORT)?;
        self.sort_chosen(win, chosen);
        Ok(())
    }

    pub(super) fn sort_rows(&self, win: &Window) -> Menu {
        let sort = self.pane().sort;
        let mut menu = Menu::default();
        // "Sorting: by name". The titles of the columns do not go on like that
        // in Ukrainian.
        for (i, name) in [
            (0, win.tr("Name", "За іменем")),
            (3, win.tr("Modified", "За датою зміни")),
            (5, win.tr("Created", "За датою створення")),
            (1, win.tr("Type", "За типом")),
            (4, win.tr("Label", "За міткою")),
            (2, win.tr("Size", "За розміром")),
        ] {
            menu.option(i as u16 + 1, name, COLUMNS[i] == sort.column, true);
        }
        menu.separator();
        menu.option(
            ASCENDING,
            win.tr("Ascending", "За зростанням"),
            !sort.descending,
            true,
        );
        menu.option(
            DESCENDING,
            win.tr("Descending", "За спаданням"),
            sort.descending,
            true,
        );
        menu
    }

    pub(super) fn sort_chosen(&mut self, win: &Window, id: u16) {
        let sort = self.pane().sort;
        match id {
            0 => {}
            id @ (ASCENDING | DESCENDING) => {
                self.apply_sort(
                    win,
                    Sort {
                        descending: id == DESCENDING,
                        ..sort
                    },
                );
            }
            id => {
                if let Some(&column) = COLUMNS.get(usize::from(id - 1)) {
                    self.sort_column(win, column, false);
                }
            }
        }
    }

    pub(super) fn sort_column(&mut self, win: &Window, column: Column, toggle: bool) {
        let current = self.pane().sort;
        let descending = if current.column == column {
            current.descending ^ toggle
        } else {
            matches!(column, Column::Size | Column::Modified | Column::Created)
        };
        self.apply_sort(win, Sort { column, descending });
    }

    pub(super) fn apply_sort(&mut self, win: &Window, sort: Sort) {
        if self.pane().sort == sort {
            return;
        }
        self.finish_filter(win);
        let id = self.list();
        let pane = self.pane_mut();
        pane.sort = sort;
        pane.rebuild();
        pane.render_selection(win, id, true);
        self.keep_look();
        self.detail(win);
    }

    /// The folder is shown like that the next time too. What is only a part of
    /// it, as after a search, says nothing about the whole.
    fn keep_look(&self) {
        let pane = self.pane();
        let (Some(looks), Some(folder), false) =
            (&self.looks, pane.location.folder(), pane.filtered())
        else {
            return;
        };
        let (sort, gallery) = (pane.sort, pane.gallery);
        looks.choose(folder, looks::Look { sort, gallery });
        let looks = looks.clone();
        self.jobs.submit(move || {
            // Without the file it still counts in this window.
            let _ = looks.write();
            Reply::Look
        });
    }

    pub(super) fn grid_height(height: i32, bottom: i32) -> i32 {
        height - 129 - if bottom == 0 { 27 } else { bottom }
    }

    pub(super) fn grid_fits(&self, win: &Window) -> bool {
        let area = self.area(win);
        let bottom = if self.metadata_visible(win) { 78 } else { 0 };
        area.width >= self.minimum_width()
            && (self.tab().panes.len() <= 2
                || Self::grid_height(area.h, bottom) >= Divider::Left.minimum_span())
    }

    pub(super) fn zoom_label(&self, win: &Window) -> &'static str {
        if !self.tab().zoomed {
            win.tr("Focus this pane", "Розгорнути цю область")
        } else if self.grid_fits(win) {
            win.tr("Show all panes", "Показати всі області")
        } else {
            win.tr("Exit focus mode", "Відновити області")
        }
    }

    pub(super) fn layout_commands(&self, win: &Window, menu: &mut Menu) {
        let tab = self.tab();
        let split = match tab.panes.len() {
            1 => win.tr("Split pane", "Поділити область"),
            4 => win.tr(
                "Four panes already open",
                "В одній вкладці вже чотири області",
            ),
            _ => win.tr("Add pane", "Додати область"),
        };
        menu.option(SPLIT, split, false, tab.can_split())
            .mark("\u{e89f}");
        if tab.panes.len() > 1 {
            menu.option(
                ZOOM,
                self.zoom_label(win),
                false,
                tab.zoomed || self.grid_fits(win),
            )
            .mark(if tab.zoomed { "\u{e73f}" } else { "\u{e740}" });
            menu.action(MERGE, win.tr("Close pane", "Закрити область"))
                .mark("\u{e711}");
        }
    }

    pub(super) fn layout_menu(&mut self, win: &Window) -> Result<()> {
        let mut menu = Menu::default();
        self.layout_commands(win, &mut menu);
        let command = menu.show(win, SPLIT)?;
        if command != 0 {
            self.action(win, command);
        }
        Ok(())
    }

    pub(super) fn folder_commands(&self, win: &Window, menu: &mut Menu) {
        menu.option(
            OPEN_PANE,
            win.tr("Open in new pane", "Відкрити в новій області"),
            false,
            self.tab().can_split(),
        )
        .mark("\u{e89f}");
        Self::aside_command(win, menu);
        menu.action(
            OPEN_WINDOW,
            win.tr("Open in new window", "Відкрити в новому вікні"),
        )
        .mark("\u{e8a7}");
    }

    /// The quick look at a file, or the map of a folder.
    pub(super) fn look_command(&self, win: &Window, menu: &mut Menu) {
        if self.chosen_pair().is_some() {
            menu.action(
                PREVIEW_BUTTON,
                win.tr("Compare\tSpace", "Порівняти\tПробіл"),
            )
            .mark(COMPARE_MARK);
            return;
        }
        let (name, glyph) = if self.maps_selection() {
            (
                win.tr("What takes the room\tSpace", "Що займає місце\tПробіл"),
                MAP_MARK,
            )
        } else {
            (
                win.tr("Quick preview\tSpace", "Швидкий перегляд\tПробіл"),
                "\u{e890}",
            )
        };
        if self.can_preview_selection() {
            menu.action(PREVIEW_BUTTON, name).mark(glyph);
        }
    }

    pub(super) fn item_commands(&self, win: &Window, menu: &mut Menu) {
        let p = self.pane();
        let file = p.ready() && p.entry().is_some_and(|e| !e.folder && !e.link);
        self.look_command(win, menu);
        self.compare_command(win, menu);
        if file {
            menu.action(CHECK, win.tr("Who uses this file", "Хто використовує файл"))
                .mark("\u{e773}");
        }
    }

    pub(super) fn properties_command(&self, win: &Window, menu: &mut Menu) {
        menu.option(
            PROPERTIES,
            win.tr("Properties\tAlt+Enter", "Властивості\tAlt+Enter"),
            false,
            self.can_show_properties(),
        )
        .mark("\u{e946}");
    }

    pub(super) fn size_command_row(&self, win: &Window, menu: &mut Menu) {
        if self.size_requested() {
            menu.action(
                STOP_MEASURE,
                win.tr("Stop calculation", "Зупинити обчислення"),
            )
            .mark("\u{e71a}");
        } else if self.can_measure() || self.can_measure_group() {
            menu.action(MEASURE, win.tr("Calculate size", "Обчислити розмір"))
                .mark("\u{eda2}");
        }
    }

    pub(super) fn hidden_command(&self, win: &Window, menu: &mut Menu) {
        if self.pane().is_page() {
            return;
        }
        menu.option(
            HIDDEN,
            win.tr("Hidden items\tCtrl+H", "Приховані об’єкти\tCtrl+H"),
            self.pane().hidden,
            true,
        )
        .mark("\u{ed1a}");
        menu.option(
            SYSTEM,
            win.tr("Windows system files", "Системні файли Windows"),
            self.pane().hidden && self.pane().system,
            self.pane().hidden,
        )
        .mark("\u{e713}");
        menu.action(SIZES, win.tr("Folder sizes…", "Розміри папок…"))
            .mark("\u{eda2}");
        // The header and its menu need a mouse.
        if let Some(columns) = self.columns_menu(win, self.list()) {
            menu.sub(win.tr("Columns", "Колонки"), 0, columns)
                .mark("\u{e71d}");
        }
    }

    pub(super) fn switch_view(&mut self, win: &Window, gallery: bool) {
        self.finish_filter(win);
        if !self.pane().view.multiple() || self.preview.is_some() || !self.pane().ready() {
            return;
        }
        self.cancel_handoff(win);
        self.hint.dismiss(win);
        let id = self.list();
        if self.pane().gallery == gallery {
            win.focus(id);
            return;
        }
        let pane = self.pane_mut();
        pane.top = win.first_row(id);
        let visible_focus = pane.selection.focus.filter(|&n| win.row_visible(id, n));
        pane.gallery = gallery;
        self.keep_look();
        win.turn_page();
        self.layout(win);
        if let Some(row) = visible_focus {
            win.reveal_row(id, row);
        }
        win.focus(id);
        self.await_page(win);
    }

    pub(super) fn view_label(&self, win: &Window) -> &'static str {
        if self.pane().gallery {
            win.tr("List\tCtrl+Shift+6", "Список\tCtrl+Shift+6")
        } else {
            win.tr("Gallery\tCtrl+Shift+2", "Галерея\tCtrl+Shift+2")
        }
    }

    pub(super) fn hidden_items(&mut self, win: &Window) {
        self.show_more(win, |pane| pane.hidden = !pane.hidden);
    }

    pub(super) fn system_items(&mut self, win: &Window) {
        self.show_more(win, |pane| pane.system = !pane.system);
    }

    fn show_more(&mut self, win: &Window, change: impl FnOnce(&mut Pane)) {
        if self.pane().is_page() || self.pane().unavailable {
            return;
        }
        self.end_preview(win);
        self.finish_filter(win);
        self.stop_size(win);
        if self.pane().depth.active() {
            let pos = self.pane().search_position();
            self.pane_mut().depth = search::Depth::request(pos);
        }
        change(self.pane_mut());
        self.pane_mut().rebuild();
        let pane = self.pane();
        pane.render_selection(win, self.list(), true);
        self.layout(win);
        self.dispatch_search(win);
        self.dispatch_inside(win);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_arrow_of_the_address_names_the_folders_beside() -> Result<()> {
        use std::fs;
        use windows::{
            Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, SetFileAttributesW},
            core::HSTRING,
        };
        let root = std::env::temp_dir().join(format!("nw-beside-{}", std::process::id()));
        for name in ["Beta", "alpha", "Unseen", "Kept"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        fs::write(root.join("a file"), "x").unwrap();
        for name in ["Unseen", "Kept"] {
            let path = HSTRING::from(root.join(name).as_path());
            unsafe { SetFileAttributesW(&path, FILE_ATTRIBUTE_HIDDEN) }?;
        }
        // The folder of the address is always among them, no other hidden one.
        let names = read_beside(&root.join("kept"), false).unwrap();
        assert_eq!(names, ["alpha", "Beta", "Kept"]);
        assert_eq!(read_beside(&root.join("Beta"), true).unwrap().len(), 4);
        assert!(read_beside(&root.join(r"none\x"), false).is_err());
        assert!(read_beside(Path::new(r"C:\"), false).is_err());

        let win = Window::isolated(Surface::Files)?;
        let few = beside_rows(&win, &names, Some("BETA"));
        assert_eq!(few.labels(), names);
        let many: Vec<_> = (0..1234).map(|n| n.to_string()).collect();
        let many = beside_rows(&win, &many, None);
        assert_eq!(many.labels().len(), BESIDE + 1);
        assert_eq!(many.labels()[BESIDE], "All folders: 1,234");
        assert_eq!(many.ids().last(), Some(&(BESIDE + 1)));
        fs::remove_dir_all(root).unwrap();
        Ok(())
    }

    #[test]
    fn the_first_click_in_the_address_takes_all_of_it() -> Result<()> {
        use crate::workspace::controls::send;
        use windows::Win32::UI::Controls::EM_GETSEL;
        use windows::Win32::UI::WindowsAndMessaging::*;
        crate::message::tests::unseen(|| {
            let mut win = Window::isolated(Surface::Files)?;
            win.resize_hidden(1200, 700)?;
            let tab = Tab::new(Pane::home(&win));
            let mut f = Files::with_tab(&mut win, tab, vec![])?;
            f.sync(&win);
            f.layout(&win);
            let _ = unsafe { ShowWindow(win.handle, SW_SHOWNOACTIVATE) };
            crate::message::tests::activate(win.handle);
            let field = win.child(ADDRESS);
            let chosen = || {
                let ends = send(field, EM_GETSEL, 0, 0);
                (ends & 0xffff, ends >> 16)
            };
            let mouse = |message, x: i32| {
                let held = usize::from(message != WM_LBUTTONUP);
                send(field, message, held, (12 << 16 | x) as isize);
            };
            let all = win.value(ADDRESS).encode_utf16().count() as isize;
            assert_eq!((win.value(ADDRESS).as_str(), all), ("Home", 4));

            // The frame above the text and around the mark belongs to the field.
            for id in [ADDRESS, FIND] {
                let mut area = RECT::default();
                unsafe { GetWindowRect(win.child(id), &mut area)? };
                let over = |x, y| {
                    let mut at = POINT { x, y };
                    let _ = unsafe { ScreenToClient(win.handle, &mut at) };
                    chrome::field_at(win.handle, at) == Some(win.child(id))
                };
                assert!(over(area.left - 14, area.top - 5) && over(area.left, area.bottom + 4));
                assert!(!over(area.left, area.top - 12) && !over(area.left - 40, area.top));
            }

            // As far as the end of the name, not at a letter in the middle.
            win.focus(CARD);
            mouse(WM_LBUTTONDOWN, 200);
            mouse(WM_LBUTTONUP, 200);
            assert_eq!(chosen(), (0, all));
            // The field has the focus now, so the next click sets the caret.
            mouse(WM_LBUTTONDOWN, 200);
            mouse(WM_LBUTTONUP, 200);
            assert_eq!(chosen(), (all, all));

            // A drag from the very first press takes only its part.
            win.focus(CARD);
            mouse(WM_LBUTTONDOWN, 200);
            mouse(WM_MOUSEMOVE, 20);
            mouse(WM_LBUTTONUP, 20);
            let (from, to) = chosen();
            assert!(from > 0 && to == all, "{from} {to}");

            for (key, held) in [
                (
                    VK_L,
                    Modifiers {
                        ctrl: true,
                        ..Default::default()
                    },
                ),
                (
                    VK_D,
                    Modifiers {
                        alt: true,
                        ..Default::default()
                    },
                ),
                (VK_F4, Modifiers::default()),
            ] {
                win.focus(CARD);
                send(field, windows::Win32::UI::Controls::EM_SETSEL, 0, 0);
                assert!(f.key_with_modifiers(&win, key, CARD, held));
                assert_eq!((win.focused(), chosen()), (ADDRESS, (0, all)));
            }
            Ok(())
        })
    }

    #[test]
    fn a_pasted_path_can_have_quotes_and_spaces_around_it() {
        for text in [
            r"C:\a b\c.exe",
            "  C:\\a b\\c.exe \r\n",
            "\"C:\\a b\\c.exe\"",
            " \" C:\\a b\\c.exe \" ",
        ] {
            assert_eq!(typed_path(text), Path::new(r"C:\a b\c.exe"), "{text:?}");
        }
        assert_eq!(typed_path(" \"\" "), Path::new(""));
        for (text, path) in [
            ("C:/a/./x/../b/", r"C:\a\b"),
            ("c:/", r"c:\"),
            (r"\\pc\share\", r"\\pc\share\"),
            (r"\\pc/share/a/", r"\\pc\share\a"),
            // From the open folder, which is known only later.
            ("a/b", "a/b"),
        ] {
            assert_eq!(typed_path(text).as_os_str(), path, "{text:?}");
        }
    }

    #[test]
    fn hierarchy_keeps_unc_roots_unicode_and_repeated_names_distinct() {
        for root in [r"C:\", r"\\host\share\", r"\\?\C:\", r"\\?\UNC\host\share\"] {
            let path = Path::new(root).join(r"тест & 🧭\data\data");
            let rows: Vec<_> = path_rows(&path).collect();
            assert_eq!(rows.len(), 4);
            assert_eq!(rows[0].0, path);
            assert_eq!(rows[1].0, path.parent().unwrap());
            assert_eq!(rows[0].1, rows[1].1);
            assert_eq!(rows[2].1, "тест & 🧭");
            assert_eq!(rows[3].0, Path::new(root));
            assert_eq!(rows[3].1, Path::new(root).as_os_str());
        }
        assert_eq!(path_rows(Path::new("relative")).count(), 0);
    }
}
