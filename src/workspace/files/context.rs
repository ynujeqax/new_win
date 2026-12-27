//! Resolve the owner before showing a popup. While it is open Windows
//! dispatches native messages, and our controller defers its event queue.
use super::*;
use crate::popup::Picture;
use crate::workspace::{controls::Rows, window::Menu};
use new_win::files::bookmarks::{Collection, Link};
use new_win::native::shell::{
    commands::{Command, Place},
    templates::Template,
};
use std::{rc::Rc, sync::Arc};
use windows::Win32::Foundation::POINT;
pub(super) mod all;
mod hit;
mod pages;
mod paths;
use hit::Hit;

pub(super) enum Press {
    View(Hit),
    Saved(saved::MenuHit),
}

pub(super) const COPY_PATH: u16 = PIC_END;

pub(super) fn copy_path(win: &Window, path: &Path) -> bool {
    paths::copy(win, paths::single(path))
}

pub(super) fn copy_text(win: &Window, text: String) -> bool {
    paths::copy(win, Ok(text))
}

// Numbers of rows in submenus that are counted from one.
const SORT_ROWS: u16 = 19_900;
const LABEL_ROWS: u16 = SORT_ROWS + 20;
const LIST_VIEW: u16 = LABEL_ROWS + 20;
const GALLERY_VIEW: u16 = LIST_VIEW + 1;
const TYPE_ROWS: u16 = GALLERY_VIEW + 1;
const TYPE_ROWS_END: u16 = TYPE_ROWS + 20;

/// What the numbers of an open menu mean, even if newer lists arrive.
struct Shown {
    programs: Arc<Vec<Command>>,
    kinds: Arc<Vec<Template>>,
    labels: Option<(Vec<new_win::files::labels::Key>, labels::Common)>,
}

struct Target {
    hit: Hit,
    subject: Subject,
}

#[derive(Debug, PartialEq, Eq)]
enum Subject {
    Background,
    Item(PathBuf),
    Group(Vec<usize>),
}

impl Hit {
    fn active_folder(&self, files: &Files) -> bool {
        let pane = files.pane();
        self.control == files.list()
            && files.handoff.is_none()
            && files.arrival.is_none()
            && !files.filter_pending
            && files.preview.is_none()
            && pane.ready()
            && self.current(pane)
    }
}

impl Target {
    fn matches(&self, files: &Files, win: &Window) -> bool {
        let pane = files.pane();
        self.hit.active_folder(files)
            && match &self.subject {
                Subject::Background => true,
                Subject::Item(path) => {
                    pane.selected() == win.selection(self.hit.control)
                        && pane.path().as_ref() == Some(path)
                }
                Subject::Group(rows) => rows == &pane.selection.rows && files.group_matches(win),
            }
    }
}

impl Files {
    fn context_target(&mut self, win: &Window, id: u16, row: Option<usize>) -> Option<Target> {
        let pane = self.tab().panes.get(usize::from(id.checked_sub(LIST)?))?;
        if self.preview.is_some() || !pane.ready() || pane.is_page() {
            return None;
        }
        let hit = Hit::new(id, pane, row);
        // select synchronizes the full native selection. Reuse that snapshot
        // until the popup returns, then check the control again in matches.
        self.select(win, id);
        self.finish_filter(win);
        let pane = self.pane();
        if !hit.active_folder(self) {
            return None;
        }
        let subject = match row {
            None => Subject::Background,
            Some(n) if pane.grouped() => {
                pane.view.entry(n)?;
                pane.selection.rows.binary_search(&n).ok()?;
                Subject::Group(pane.selection.rows.clone())
            }
            Some(n) if pane.selected() == Some(n) => Subject::Item(pane.path()?),
            Some(_) => return None,
        };
        Some(Target { hit, subject })
    }

    fn folder_target(&self, win: &Window) -> Option<Target> {
        let pane = self.pane();
        let target = Target {
            hit: Hit::new(self.list(), pane, None),
            subject: Subject::Background,
        };
        (pane.location.folder()?.is_absolute() && target.matches(self, win)).then_some(target)
    }

    /// The button is about the folder on screen, never about the selection.
    pub(super) fn more_menu(&mut self, win: &Window, from: u16) -> Result<()> {
        self.finish_filter(win);
        let shown = self.shown();
        if let Some(target) = self.folder_target(win) {
            let chosen = self.folder_menu(win).show(win, from)?;
            self.read_commands();
            return self.chosen(win, chosen, target, shown, Place::Current, None);
        }
        // A page has no folder. Only the window and its tabs are left.
        let mut menu = Menu::default();
        self.window_commands(win, &mut menu);
        self.all_command(win, &mut menu);
        match menu.show(win, from)? {
            0 => {}
            commands::CUSTOMIZE => self.customize(win),
            all::ALL => self.all_commands(win)?,
            id => self.action(win, id),
        }
        Ok(())
    }

    fn window_commands(&self, win: &Window, menu: &mut Menu) {
        if self.pane().view.multiple() && self.preview.is_none() {
            menu.option(GALLERY, self.view_label(win), false, self.pane().ready())
                .mark("\u{f0e2}");
        }
        self.layout_commands(win, menu);
        menu.action(ADD_TAB, win.tr("New tab\tCtrl+T", "Нова вкладка\tCtrl+T"))
            .mark("\u{e710}");
        menu.action(
            CLOSE_TAB,
            win.tr("Close tab\tCtrl+W", "Закрити вкладку\tCtrl+W"),
        )
        .mark("\u{e711}");
        self.customize_command(win, menu);
    }

    fn shown(&self) -> Shown {
        Shown {
            programs: self.commands_shown(),
            kinds: self.kinds_shown(),
            labels: self.label_subject(),
        }
    }

    fn folder_menu(&self, win: &Window) -> Menu {
        let pane = self.pane();
        let mut menu = Menu::default();
        let note = trail(&pane.location.path).unwrap_or_else(|| {
            let network = pane.location.path.to_string_lossy().starts_with(r"\\");
            match network {
                true => win.tr("Network", "Мережа"),
                false => win.tr("Drive", "Диск"),
            }
            .into()
        });
        let picture = if pane.on_drive_root() {
            Picture::Glyph(pane.location_icon(), 0xdfdfdf)
        } else {
            Picture::Folder(model::folder_mark(&pane.location.path).0)
        };
        menu.head(
            &pane.shown_name(win, &self.places, &self.drives),
            note,
            picture,
        );
        menu.sub(win.tr("New", "Створити"), 0, self.create_rows(win))
            .mark("\u{e8f4}");
        self.folder_changes(win, &mut menu);
        menu.action(
            COPY_PATH,
            win.tr("Copy path\tCtrl+Shift+C", "Копіювати шлях\tCtrl+Shift+C"),
        )
        .mark("\u{e71b}");
        self.program_commands(win, &mut menu, Place::Current);

        let mut view = Menu::default();
        if pane.view.multiple() {
            for (id, name, on, mark) in [
                (
                    LIST_VIEW,
                    win.tr("List\tCtrl+Shift+6", "Список\tCtrl+Shift+6"),
                    !pane.gallery,
                    "\u{e8fd}",
                ),
                (
                    GALLERY_VIEW,
                    win.tr("Gallery\tCtrl+Shift+2", "Галерея\tCtrl+Shift+2"),
                    pane.gallery,
                    "\u{f0e2}",
                ),
            ] {
                view.option(id, name, on, pane.ready()).mark(mark);
            }
            view.separator();
        }
        self.layout_commands(win, &mut view);
        view.separator();
        self.hidden_command(win, &mut view);
        menu.sub(win.tr("View", "Вигляд"), 0, view).mark("\u{f0e2}");
        menu.sub(
            win.tr("Sort by", "Сортування"),
            SORT_ROWS,
            self.sort_rows(win),
        )
        .mark("\u{e8cb}");
        menu.sub(
            win.tr("Filter by type", "Фільтр за типом"),
            TYPE_ROWS,
            self.type_rows(win),
        )
        .mark("\u{e71c}");
        menu.action(REFRESH, win.tr("Refresh\tF5", "Оновити\tF5"))
            .mark("\u{e72c}");
        let across = self.across().filter(|_| !pane.depth.active());
        if let Some((number, _)) = across {
            let name = win.tr(
                "Select what differs from pane",
                "Вибрати відмінне від панелі",
            );
            menu.option(
                operations::DIFFERENT,
                &format!("{name} {number}"),
                false,
                pane.view.multiple(),
            )
            .mark("\u{e762}");
        }
        if pane.same.is_some() {
            let name = win.tr("Select extra copies", "Вибрати зайві копії");
            menu.option(operations::EXTRA, name, false, pane.view.len() > 0)
                .mark("\u{e762}");
        }
        menu.separator();
        self.save_commands(win, &mut menu, true);
        self.customize_command(win, &mut menu);
        self.all_command(win, &mut menu);
        menu
    }

    /// One file or folder.
    fn item_menu(&self, win: &Window, row: usize, place: Place) -> Menu {
        let pane = self.pane();
        let mut menu = Menu::default();
        if let Some(entry) = pane.view.entry(row) {
            let kind = view::entry_type(win, entry);
            let size = pane.view.value(row, 2);
            let note = match size.chars().any(|c| c.is_ascii_digit()) {
                true => format!("{kind}  ·  {size}"),
                false => kind,
            };
            let picture = if entry.folder {
                let mark = pane.view.icon(row).map_or("", |(mark, _)| mark);
                Picture::Folder(mark)
            } else if let Some(image) = pane
                .view
                .thumbnail(row)
                // The head shows it small, far from the size of a tile.
                .or_else(|| {
                    let sign = pane.view.sign(row, true)?;
                    Some(Rc::new(sign.shrunk(win.px(48))?))
                })
            {
                Picture::Image(image)
            } else {
                let (mark, color) = model::entry_icon(entry);
                Picture::Glyph(mark, color)
            };
            menu.head(&entry.name.to_string_lossy(), note, picture);
        }
        menu.option(
            OPEN_ITEM,
            win.tr("Open\tEnter", "Відкрити\tEnter"),
            false,
            !self.launching,
        )
        .mark("\u{e8ad}");
        self.elevated_command(win, &mut menu);
        if self.selected_folder(win).is_some() {
            let mut places = Menu::default();
            self.folder_commands(win, &mut places);
            menu.sub(win.tr("Open in", "Відкрити в"), 0, places)
                .mark("\u{e8b7}");
        }
        if self.is_archive() && pane.search_item().is_none() {
            menu.option(
                operations::OPEN_OUTSIDE,
                win.tr("Open in its program", "Відкрити у своїй програмі"),
                false,
                !self.launching,
            )
            .mark("\u{ecaa}");
        }
        if pane.search_item().is_some_and(|i| !i.is_directory()) {
            menu.action(
                operations::SHOW_ITEM,
                win.tr("Show in folder", "Показати в папці"),
            )
            .mark("\u{e8b7}");
        }
        self.item_commands(win, &mut menu);
        menu.separator();
        self.change_commands(win, &mut menu, true, LABEL_ROWS);
        self.program_commands(win, &mut menu, place);
        self.save_commands(win, &mut menu, false);
        menu.separator();
        self.size_command_row(win, &mut menu);
        self.properties_command(win, &mut menu);
        self.customize_command(win, &mut menu);
        menu
    }

    fn group_menu(&self, win: &Window, summary: GroupSummary) -> Menu {
        let pane = self.pane();
        let mut menu = Menu::default();
        let [_, _, size, ..] = pane.group_lines(win, summary);
        menu.head(
            &bin::noun(win, pane.selection.rows.len()),
            size,
            Picture::Glyph("\u{e8c8}", 0xc0c0c0),
        );
        if self.chosen_pair().is_some() {
            self.look_command(win, &mut menu);
            menu.separator();
        }
        self.change_commands(win, &mut menu, false, LABEL_ROWS);
        self.size_command_row(win, &mut menu);
        self.properties_command(win, &mut menu);
        self.customize_command(win, &mut menu);
        menu
    }

    /// Runs a command of an open menu, if the menu is still about the same thing.
    fn chosen(
        &mut self,
        win: &Window,
        command: u16,
        target: Target,
        shown: Shown,
        place: Place,
        at: Option<POINT>,
    ) -> Result<()> {
        // A folder may be read again while the menu is open. What concerns only
        // the view still works then.
        let view = target.hit.control == self.list() && about_view(command);
        if command == 0 || !view && !target.matches(self, win) {
            return Ok(());
        }
        match command {
            OPEN_ITEM => self.activate(win),
            ELEVATED => {
                self.open_elevated(win);
            }
            operations::OPEN_OUTSIDE => self.open_outside(win),
            operations::SHOW_ITEM => {
                if let Some(item) = self.pane().search_item().cloned() {
                    self.read_link(win, item);
                }
            }
            COPY_PATH => {
                paths::copy(win, target.subject.text(self.pane()));
            }
            LIST_VIEW | GALLERY_VIEW => {
                if self.pane().gallery != (command == GALLERY_VIEW) {
                    self.switch_view(win, command == GALLERY_VIEW);
                }
            }
            HIDDEN => self.hidden_items(win),
            SYSTEM => self.system_items(win),
            SIZES => self.sizes_menu(win, at)?,
            WIDTHS => self.reset_widths(win),
            FIT_WIDTHS => self.fit_width(win, self.list(), 0),
            SHOW_COLUMN..SHOW_COLUMN_END => self.switch_column(win, command - SHOW_COLUMN),
            start_pins::PIN | start_pins::UNPIN => {
                if let Some(path) = self.subject_folder(target.subject) {
                    self.change_start(win, &path, command == start_pins::PIN);
                }
            }
            commands::CUSTOMIZE => self.customize(win),
            all::ALL => self.all_commands(win)?,
            SORT_ROWS..LABEL_ROWS => self.sort_chosen(win, command - SORT_ROWS),
            TYPE_ROWS..TYPE_ROWS_END => self.type_chosen(win, command - TYPE_ROWS),
            LABEL_ROWS..LIST_VIEW => {
                if let Some((keys, common)) = shown.labels {
                    self.label_chosen(win, command - LABEL_ROWS, keys, common);
                }
            }
            id if commands::is_program(id) => {
                if let Some(path) = self.subject_folder(target.subject) {
                    self.run_command(win, &shown.programs, id, place, path);
                }
            }
            copies::ROWS..copies::ROWS_END => self.copy_pictures(win, command - copies::ROWS),
            operations::NEW_FOLDER => self.create_chosen(win, command, &shown.kinds),
            id if commands::is_kind(id) => self.create_chosen(win, id, &shown.kinds),
            id => self.action(win, id),
        }
        Ok(())
    }

    /// The item, or the folder on screen without one.
    fn subject_folder(&self, subject: Subject) -> Option<PathBuf> {
        match subject {
            Subject::Item(path) => Some(path),
            _ => self.pane().location.folder().map(Path::to_owned),
        }
    }

    /// Ctrl+Shift+C: the paths of the selection, or the folder without one.
    /// Whether anything was copied.
    pub(super) fn copy_chosen_path(&self, win: &Window) -> bool {
        let pane = self.pane();
        if !pane.ready() || self.filter_pending {
            return false;
        }
        let subject = if pane.grouped() {
            Subject::Group(pane.selection.rows.clone())
        } else {
            pane.path().map_or(Subject::Background, Subject::Item)
        };
        paths::copy(win, subject.text(pane))
    }
    pub(super) fn context_menu(
        &mut self,
        win: &Window,
        id: u16,
        point: Option<POINT>,
    ) -> Result<()> {
        if self
            .tab()
            .panes
            .get(usize::from(id - LIST))
            .is_some_and(Pane::is_page)
        {
            return self.page_menu(win, id, point);
        }
        let Some(hit) = self.take_context(win, id, point) else {
            return Ok(());
        };
        let row = hit.row;
        // Ctrl+navigation can leave keyboard focus on an unselected row.
        // Shift+F10 acts on that row, just like a secondary click on it.
        if point.is_none()
            && let Some(n) = row
            && !Selection::contains(win.child(id), n)
        {
            let pane = &self.tab().panes[usize::from(id - LIST)];
            win.rows(id, pane.view.clone(), Some(n), true);
        }
        let Some(target) = self.context_target(win, id, row) else {
            return Ok(());
        };
        win.focus(id);
        let Some(at) = point.or_else(|| win.row_anchor(id, row)) else {
            return Ok(());
        };
        let shown = self.shown();
        let Some((menu, place)) = self.menu_for(win, &target) else {
            return Ok(());
        };
        let command = menu.at(win, at)?;
        self.read_commands();
        self.chosen(win, command, target, shown, place, Some(at))
    }

    /// The menu about it, and what it is for other programs.
    fn menu_for(&self, win: &Window, target: &Target) -> Option<(Menu, Place)> {
        let place = match &target.subject {
            Subject::Item(_) if self.selected_folder(win).is_some() => Place::Folder,
            Subject::Item(_) => Place::File,
            _ => Place::Current,
        };
        let menu = match (&target.subject, target.hit.row) {
            (Subject::Group(_), _) => self.group_menu(win, self.pane().group_summary()?),
            (Subject::Item(_), row) => self.item_menu(win, row?, place),
            (Subject::Background, _) => self.folder_menu(win),
        };
        Some((menu, place))
    }
}

fn about_view(id: u16) -> bool {
    matches!(
        id,
        LIST_VIEW
            | GALLERY_VIEW
            | HIDDEN
            | SYSTEM
            | SIZES
            | WIDTHS
            | FIT_WIDTHS
            | SHOW_COLUMN..SHOW_COLUMN_END
            | REFRESH
            | SPLIT
            | ZOOM
            | MERGE
            | commands::CUSTOMIZE
            | all::ALL
            | SORT_ROWS..LABEL_ROWS
            | TYPE_ROWS..TYPE_ROWS_END
    )
}

/// "C: / … / Projects / Orbit" over the folder. None at the root of a drive.
pub(super) fn trail(path: &Path) -> Option<String> {
    use std::path::Component;
    let parts: Vec<_> = path
        .parent()?
        .components()
        .filter(|part| !matches!(part, Component::RootDir))
        .map(|part| part.as_os_str().to_string_lossy())
        .collect();
    Some(match &parts[..] {
        [first, .., a, b] if parts.len() > 4 => format!("{first} / … / {a} / {b}"),
        _ => parts.join(" / "),
    })
}
#[cfg(test)]
mod tests;
