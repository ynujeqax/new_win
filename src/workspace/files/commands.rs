//! Commands of installed programs in the menus, and the window that hides
//! some of them. The list is read by a worker and renewed after every menu.
use super::{model::entry_icon, *};
use crate::{message::commands as window, popup::Row};
use new_win::{
    files::{
        Entry,
        menu::{Hidden, Store},
    },
    native::shell::{
        commands::{self, Command, Place},
        templates::{self, Template},
    },
};

/// These numbers exist only in menus.
const FIRST: u16 = 20_000;
const LAST: u16 = FIRST + 999;
pub(super) const CUSTOMIZE: u16 = LAST + 1;
/// Rows of the menu under the New button.
const FIRST_KIND: u16 = CUSTOMIZE + 1;
/// The own row that the window can hide like those of programs.
const ELEVATED_KEY: &str = "new_win|runas";
pub(super) const SHIELD: &str = "\u{e83d}";
const TERMINAL: &str = "\u{e756}";
const PROGRAM: &str = "\u{e8a7}";
const ICON: i32 = 48;

type Icons = Vec<(PathBuf, Option<shell::Icon>)>;

#[derive(Default)]
pub(super) struct State {
    pub(super) list: Arc<Vec<Command>>,
    icons: Icons,
    pub(super) templates: Arc<Vec<Template>>,
    hidden: Hidden,
    reading: bool,
    #[cfg(test)]
    pub(super) store: Option<Store>,
}

pub(super) struct Update {
    /// Nothing after a save.
    list: Option<(Vec<Command>, Icons, Vec<Template>)>,
    hidden: io::Result<Hidden>,
}

impl State {
    pub(super) fn shows_elevated(&self) -> bool {
        !self.hidden.has(ELEVATED_KEY)
    }
}

pub(super) fn elevated(win: &Window) -> &'static str {
    win.tr("Run as administrator", "Запустити від імені адміністратора")
}

/// A kind of a new file.
pub(super) fn is_kind(id: u16) -> bool {
    id >= FIRST_KIND
}

pub(super) fn is_program(id: u16) -> bool {
    (FIRST..=LAST).contains(&id)
}

fn title(win: &Window, command: &Command) -> String {
    if !command.is_terminal() {
        return command.title.clone();
    }
    format!(
        "{} {}",
        win.tr("Open in", "Відкрити у"),
        command.app.trim_start_matches("Windows ")
    )
}

fn mark(command: &Command) -> &'static str {
    if command.is_terminal() {
        TERMINAL
    } else {
        PROGRAM
    }
}

/// "Current folder, Folders, Files", or only some of them.
fn places(win: &Window, command: &Command) -> String {
    let names = [
        (Place::Current, win.tr("Current folder", "Поточна папка")),
        (Place::Folder, win.tr("Folders", "Папки")),
        (Place::File, win.tr("Files", "Файли")),
    ];
    let shown = names.iter().filter(|(place, _)| command.is_for(*place));
    shown.map(|n| n.1).collect::<Vec<_>>().join(", ")
}

/// What the preview shows around the commands of programs. The first switch is
/// of the own row.
fn sample(win: &Window, list: &[Command], on: &[bool]) -> Vec<Row> {
    let row = |label: &str, mark| Row {
        id: 1,
        label: label.into(),
        name: label.into(),
        mark,
        enabled: true,
        ..Default::default()
    };
    let line = || Row {
        separator: true,
        ..Default::default()
    };
    let mut rows = vec![row(win.tr("Open", "Відкрити"), "\u{e8ad}")];
    if on[0] {
        rows.push(row(elevated(win), SHIELD));
    }
    rows.push(row(win.tr("Copy path", "Копіювати шлях"), "\u{e71b}"));
    rows.push(line());
    let shown = list.iter().zip(&on[1..]).filter(|(_, on)| **on);
    rows.extend(shown.map(|(command, _)| row(&title(win, command), mark(command))));
    rows.push(line());
    rows.push(row(win.tr("Refresh", "Оновити"), "\u{e72c}"));
    rows
}

impl Files {
    pub(super) fn command_store(&self) -> Option<Store> {
        #[cfg(test)]
        return self.commands.store.clone();
        #[cfg(not(test))]
        shell::data_dir().ok().map(Store)
    }

    /// Programs come and go, and another window may have saved its choice.
    pub(super) fn read_commands(&mut self) {
        if self.commands.reading {
            return;
        }
        let Some(store) = self.command_store() else {
            return;
        };
        self.commands.reading = self.jobs.submit(move || {
            let list = commands::list();
            let mut paths: Vec<_> = list.iter().map(|c| c.program.clone()).collect();
            paths.dedup();
            let icons = shell::file_icons(&paths, ICON);
            Reply::Commands(Box::new(Update {
                list: Some((list, icons, templates::list())),
                hidden: store.load(),
            }))
        });
    }

    pub(super) fn commands_ready(&mut self, win: &Window, update: Update) {
        let saving = update.list.is_none();
        if let Some((list, icons, templates)) = update.list {
            self.commands.templates = Arc::new(templates);
            self.commands.reading = false;
            self.commands.list = Arc::new(list);
            self.commands.icons = icons;
        }
        match update.hidden {
            Ok(hidden) => self.commands.hidden = hidden,
            Err(error) if saving => win.error(&format!(
                "{}\n\n{}",
                win.tr("Could not save the menu", "Не вдалося зберегти меню"),
                win.why(&error)
            )),
            // An unreadable choice hides nothing.
            Err(_) => {}
        }
    }

    pub(super) fn program_commands(
        &self,
        win: &Window,
        menu: &mut crate::workspace::window::Menu,
        place: Place,
    ) {
        menu.separator();
        let numbered = (FIRST..=LAST).zip(self.commands.list.iter());
        for (id, command) in numbered {
            if command.is_for(place) && !self.commands.hidden.has(&command.key) {
                // A tab would start the shortcut.
                let title = title(win, command).replace('\t', " ");
                menu.option(id, &title, false, !self.launching)
                    .mark(mark(command));
            }
        }
        menu.separator();
    }

    /// A folder, or an empty document of a kind known to Windows.
    pub(super) fn create_menu(&mut self, win: &Window) -> Result<()> {
        let kinds = self.kinds_shown();
        let chosen = self.create_rows(win).show(win, operations::CREATE)?;
        self.read_commands();
        self.create_chosen(win, chosen, &kinds);
        Ok(())
    }

    pub(super) fn create_rows(&self, win: &Window) -> crate::workspace::window::Menu {
        let mut menu = crate::workspace::window::Menu::default();
        menu.action(
            operations::NEW_FOLDER,
            win.tr("Folder\tCtrl+Shift+N", "Папка\tCtrl+Shift+N"),
        )
        .mark("\u{e8f4}");
        menu.separator();
        for (id, kind) in (FIRST_KIND..).zip(self.commands.templates.iter()) {
            let name = format!("new.{}", kind.extension);
            let (glyph, _) = entry_icon(&Entry::named(name.into(), false, 0, None));
            menu.action(id, &format!("{}\t.{}", kind.title, kind.extension))
                .mark(glyph);
        }
        menu
    }

    /// Like commands_shown, for the kinds of new files.
    pub(super) fn kinds_shown(&self) -> Arc<Vec<Template>> {
        self.commands.templates.clone()
    }

    pub(super) fn create_chosen(&mut self, win: &Window, chosen: u16, kinds: &[Template]) {
        match chosen {
            0 => {}
            operations::NEW_FOLDER => self.change_files(win, chosen),
            id => {
                if let Some(kind) = kinds.get(usize::from(id - FIRST_KIND)) {
                    self.new_file(win, kind.clone());
                }
            }
        }
    }

    /// The numbers in an open menu belong to this list, not to a newer one.
    pub(super) fn commands_shown(&self) -> Arc<Vec<Command>> {
        self.commands.list.clone()
    }

    pub(super) fn customize_command(
        &self,
        win: &Window,
        menu: &mut crate::workspace::window::Menu,
    ) {
        menu.separator();
        menu.action(CUSTOMIZE, win.tr("Customize menu…", "Налаштувати меню…"))
            .mark("\u{e9e9}");
    }

    /// `target` is what the menu was for.
    pub(super) fn run_command(
        &mut self,
        win: &Window,
        list: &[Command],
        id: u16,
        place: Place,
        target: PathBuf,
    ) {
        let Some(command) = list.get(usize::from(id - FIRST)).cloned() else {
            return;
        };
        let listed = self.pane().listed().filter(|item| item.path() == target);
        let name = title(win, &command);
        self.submit_open(win, move || {
            if let Some(listed) = listed {
                listed.verify()?;
            }
            let meta = target.metadata()?;
            if meta.is_dir() == (place == Place::File) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            // Tests check the item but never start a program.
            if cfg!(test) {
                return Ok(());
            }
            command
                .run(place, &target)
                .map_err(|e| io::Error::other(format!("{name}: {e}")))
        });
    }

    pub(super) fn customize(&mut self, win: &Window) {
        let list = self.commands.list.clone();
        let icon = |command: &Command| {
            let found = self
                .commands
                .icons
                .iter()
                .find(|i| i.0 == command.program)?;
            crate::surface::Surface::from_icon(found.1.as_ref()?)
        };
        let own = window::Item {
            name: elevated(win).into(),
            about: win
                .tr(
                    "Programs, installers, scripts",
                    "Програми, інсталятори, скрипти",
                )
                .into(),
            icon: None,
            mark: SHIELD,
            visible: self.commands.shows_elevated(),
        };
        let programs = list.iter().map(|command| window::Item {
            name: title(win, command),
            about: format!("{}   ·   {}", command.app, places(win, command)),
            icon: icon(command),
            mark: TERMINAL,
            visible: !self.commands.hidden.has(&command.key),
        });
        let items: Vec<_> = std::iter::once(own).chain(programs).collect();
        let question = window::Question {
            items: &items,
            menu: &|on| sample(win, &list, on),
        };
        win.finish_page();
        match window::show(win.handle, win.uk(), &question) {
            Ok(Some(on)) => {
                let keys = list.iter().map(|command| command.key.as_str());
                let keys = std::iter::once(ELEVATED_KEY).chain(keys);
                let changed = keys.zip(&items).zip(on);
                let changed = changed
                    .filter(|((_, item), on)| item.visible != *on)
                    .map(|((key, _), on)| (key.to_owned(), !on))
                    .collect();
                self.save_commands_shown(win, changed);
            }
            Ok(None) => {}
            Err(error) => win.error(&error.message()),
        }
    }

    fn save_commands_shown(&mut self, win: &Window, changes: Vec<(String, bool)>) {
        let started = self.command_store().is_some_and(|store| {
            self.jobs.submit(move || {
                Reply::Commands(Box::new(Update {
                    list: None,
                    hidden: store.save(&changes),
                }))
            })
        });
        if !started {
            win.error(win.tr("Could not save the menu", "Не вдалося зберегти меню"));
        }
    }
}

#[cfg(test)]
mod tests;
