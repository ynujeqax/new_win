//! The tab with everything a process has open. It only shows, no handle of
//! another process is ever closed from here.
use super::{
    modules::{Lines, count_text},
    properties::Tab,
    *,
};
use crate::workspace::{
    chrome::{Area, Face, Text},
    controls::sheet::Sheet,
    launch,
    window::Menu,
};
use new_win::native::handles::{Handle, Handles, Kind};

pub(super) const FILTER: u16 = modules::COUNT + 1;
pub(super) const LIST: u16 = FILTER + 1;
pub(super) const COUNT: u16 = FILTER + 2;
const NOTE: u16 = FILTER + 3;
pub(super) const CHECK: u16 = FILTER + 4;

#[derive(Default)]
pub(super) struct Open {
    pub(super) found: Option<io::Result<Handles>>,
    pub(super) reading: bool,
    pub(super) selected: Option<usize>,
}

pub(super) fn create(win: &mut Window) -> Result<()> {
    win.button(CHECK, "")?;
    win.edit(
        FILTER,
        (
            "Filter by name, type, or path",
            "Фільтр за назвою, типом або шляхом",
        ),
        false,
    )?;
    win.later(LIST, |win| {
        let columns = &[
            ("Name", "Назва"),
            ("Type", "Тип"),
            ("Path or object", "Шлях або об’єкт"),
            ("Access", "Доступ"),
            ("Handle", "Дескриптор"),
        ];
        win.list(LIST, columns, &[])?;
        win.name_table(LIST, ("Open handles", "Відкриті дескриптори"));
        Ok(())
    });
    win.label(COUNT)?;
    win.lettering(COUNT, Text::Heading);
    win.canvas(NOTE)?;
    // Only words, no command.
    win.enable(NOTE, false);
    Ok(())
}

pub(super) fn kind(win: &Window, handle: &Handle) -> String {
    match handle.kind {
        Kind::File => win.tr("File", "Файл"),
        Kind::Folder => win.tr("Folder", "Папка"),
        Kind::Pipe => win.tr("Pipe", "Канал"),
        Kind::Device => win.tr("Device", "Пристрій"),
        Kind::Key => win.tr("Registry key", "Розділ реєстру"),
        Kind::Process => win.tr("Process", "Процес"),
        Kind::Thread => win.tr("Thread", "Потік"),
        // The rest has names only for programmers.
        Kind::Section | Kind::Other => &handle.kind_name,
    }
    .to_owned()
}

/// What the rights of an open file allow.
pub(super) fn file_access(win: &Window, mask: u32) -> &'static str {
    rights(win, mask, 1, 2 | 4)
}

pub(super) fn access(win: &Window, handle: &Handle) -> String {
    const SYNCHRONIZE: u32 = 0x10_0000;
    let (read, write) = match handle.kind {
        Kind::File | Kind::Folder | Kind::Pipe | Kind::Device | Kind::Key => (1, 2 | 4),
        Kind::Section => (4, 2),
        _ if handle.access == SYNCHRONIZE => return win.tr("Wait", "Очікування").into(),
        // Every type has its own meaning of these bits.
        _ => return format!("0x{:X}", handle.access),
    };
    rights(win, handle.access, read, write).into()
}

fn rights(win: &Window, mask: u32, read: u32, write: u32) -> &'static str {
    match (mask & read != 0, mask & write != 0) {
        (true, true) => win.tr("Read and write", "Читання й запис"),
        (true, false) => win.tr("Read", "Читання"),
        (false, true) => win.tr("Write", "Запис"),
        (false, false) => win.tr("Properties only", "Лише властивості"),
    }
}

pub(super) fn title(handle: &Handle) -> Option<&str> {
    let name = handle.name.as_deref()?;
    let end = name.trim_end_matches('\\').rsplit('\\').next();
    end.filter(|end| !end.is_empty()).or(Some(name))
}

pub(super) fn mark(handle: &Handle) -> &'static str {
    match handle.kind {
        Kind::File => "\u{e7c3}",
        Kind::Folder => "\u{e8b7}",
        _ => "\u{f156}",
    }
}

/// A path that the rest of the program can work with.
fn path(handle: &Handle) -> Option<PathBuf> {
    let name = handle.name.as_ref()?;
    let disk = name.as_bytes().get(1) == Some(&b':') || name.starts_with(r"\\");
    let file = matches!(handle.kind, Kind::File | Kind::Folder);
    (file && disk).then(|| name.into())
}

impl Open {
    fn all(&self) -> &[Handle] {
        match &self.found {
            Some(Ok(all)) => &all.found,
            _ => &[],
        }
    }

    fn shown(&self, win: &Window) -> Vec<&Handle> {
        let wanted = win.value(FILTER).trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&wanted);
        self.all()
            .iter()
            .filter(|h| h.name.as_deref().is_some_and(has) || has(&kind(win, h)))
            .collect()
    }

    fn chosen(&self) -> Option<&Handle> {
        let value = self.selected?;
        self.all().iter().find(|h| h.value == value)
    }

    /// The file that can be checked for its users.
    fn file(&self) -> Option<PathBuf> {
        path(self.chosen().filter(|h| h.kind == Kind::File)?)
    }

    pub(super) fn render(&self, win: &Window) {
        let shown = self.shown(win);
        let rows = shown.iter().map(|h| {
            let kind = kind(win, h);
            let text = vec![
                title(h).map_or_else(|| kind.clone(), str::to_owned),
                kind,
                h.name.clone().unwrap_or_else(|| "—".into()),
                access(win, h),
                format!("0x{:04X}", h.value),
            ];
            (mark(h), text, None)
        });
        let selected = self
            .selected
            .and_then(|value| shown.iter().position(|h| h.value == value));
        win.rows(LIST, Rc::new(Lines(rows.collect())), selected, false);
        let total = self.found.as_ref().map(|f| f.as_ref().ok());
        let mut text = count_text(
            win,
            total.map(|all| all.map(|all| all.found.len())),
            shown.len(),
            (
                ["handle", "handles"],
                ["дескриптор", "дескриптори", "дескрипторів"],
            ),
            win.tr(
                "Windows does not show what this process has open.",
                "Windows не показує, що відкрив цей процес.",
            ),
        );
        let hidden = total.flatten().map_or(0, |all| all.unavailable);
        if hidden > 0 {
            text += &format!("  ·  {hidden} {}", win.tr("unavailable", "недоступно"));
        }
        win.text(COUNT, &text);
        self.show_choice(win);
    }

    fn show_choice(&self, win: &Window) {
        let ready = self.file().is_some();
        let note = if ready || self.chosen().is_none() {
            win.tr(
                "Open handles can indicate which apps may be blocking a file operation.",
                "Відкриті дескриптори показують, яка програма може тримати файл.",
            )
        } else {
            win.tr(
                "Only a file with a known path can be checked.",
                "Перевірити можна лише файл із відомим шляхом.",
            )
        };
        // The button ends 27 before the frame.
        let button = Sheet::Advice(27 + check_width(win) + 14);
        foot::draw(win, NOTE, note.into(), button);
        if !ready && win.focused() == CHECK {
            win.focus(LIST);
        }
        win.enable(CHECK, ready);
    }

    pub(super) fn why_off(&self, win: &Window) -> &'static str {
        match self.chosen() {
            Some(_) => win.tr(
                "Only a file with a known path can be checked",
                "Перевірити можна лише файл із відомим шляхом",
            ),
            None => win.tr(
                "Choose an open file first",
                "Спершу виберіть відкритий файл",
            ),
        }
    }

    pub(super) fn layout(&self, win: &Window, a: &Area) {
        // A low window keeps the check in the menu of a row.
        let band = if a.h >= 600 { 99 } else { 0 };
        let name = (a.width / 5).clamp(180, 271);
        let kind = (a.width / 9).clamp(110, 149);
        let access = (a.width / 6).clamp(130, 210);
        // The number says the least about the file.
        let value = if a.width < 700 {
            0
        } else {
            (a.width / 9).clamp(112, 143)
        };
        let rest = (a.width - 2 - name - kind - access - value).max(120);
        let widths = [name, kind, rest, access, value];
        properties::table(win, a, [FILTER, COUNT, LIST], band, &widths);
        if band > 0 {
            let label = check(win);
            let (y, wide) = (a.h - 129, check_width(win));
            win.tool(CHECK, Face::Tool, "\u{e9f9}", label, false);
            win.place(CHECK, a.w - 48 - wide, y + 11, wide, 32);
            win.place(NOTE, a.x + 21, y, a.width - 42, 55);
        } else {
            win.hide(CHECK);
            win.hide(NOTE);
        }
        self.render(win);
    }
}

fn check(win: &Window) -> &'static str {
    win.tr("Who uses a file", "Хто використовує файл")
}

fn check_width(win: &Window) -> i32 {
    foot::command_width(win, check(win), true)
}

pub(super) fn hide(win: &Window) {
    for id in FILTER..=CHECK {
        win.hide(id);
    }
}

impl Manager {
    /// Only when somebody looks: every open object is asked for its name.
    pub(super) fn read_handles(&mut self) {
        let Some(page) = &mut self.properties else {
            return;
        };
        if page.tab != Tab::Handles || page.open.reading {
            return;
        }
        if let Some(key @ Key::Process(pid, started)) = page.row.key.clone() {
            page.open.reading = self
                .jobs
                .submit(move || Reply::Handles(key, scene::handles(pid, started)));
        }
    }

    pub(super) fn show_handles(&mut self, win: &Window, key: Key, found: io::Result<Handles>) {
        if let Some(page) = self.properties.as_mut().filter(|p| p.row.key == Some(key)) {
            page.open.reading = false;
            let first = page.open.found.is_none();
            // The last answer of a process that has ended is still useful.
            if found.is_ok() || page.open.all().is_empty() {
                page.open.found = Some(found);
            }
            page.open.render(win);
            if let Some(row) = win.selection(LIST).filter(|_| first) {
                win.reveal_row(LIST, row);
            }
        }
    }

    pub(super) fn handle_selected(&mut self, win: &Window) {
        if let Some(page) = &mut self.properties {
            let row = win.selection(LIST);
            let value = row.and_then(|n| page.open.shown(win).get(n).map(|h| h.value));
            page.open.selected = value;
            page.open.show_choice(win);
        }
    }

    pub(super) fn check_handle(&mut self, win: &Window) {
        if let Some(file) = self.properties.as_ref().and_then(|p| p.open.file()) {
            self.inspect(win, Some(Request::Path(file)));
        }
    }

    pub(super) fn handle_menu(&mut self, win: &Window, point: Option<POINT>) -> Result<()> {
        const USAGE: u16 = 1;
        const LOCATION: u16 = 2;
        const COPY: u16 = 3;
        self.handle_selected(win);
        let index = win.selection(LIST);
        let chosen = self.properties.as_ref().and_then(|p| p.open.chosen());
        let (Some(index), Some(handle)) = (index, chosen.cloned()) else {
            return Ok(());
        };
        if point.is_some_and(|p| win.row_at(LIST, p) != Some(index)) {
            return Ok(());
        }
        let path = path(&handle);
        let mut menu = Menu::default();
        let file = path.is_some() && handle.kind == Kind::File;
        menu.option(USAGE, check(win), false, file).mark("\u{e9f9}");
        let label = win.tr("Open file location", "Відкрити розташування файла");
        menu.option(LOCATION, label, false, path.is_some())
            .mark("\u{e8b7}");
        let label = win.tr("Copy path or name", "Копіювати шлях або назву");
        menu.option(COPY, label, false, handle.name.is_some())
            .mark("\u{e8c8}");
        let Some(at) = point.or_else(|| win.row_anchor(LIST, Some(index))) else {
            return Ok(());
        };
        match menu.at(win, at)? {
            USAGE => self.check_handle(win),
            LOCATION => launch(win, "--select", path.as_deref()),
            COPY => crate::clipboard::copy(win.handle, &handle.name.unwrap_or_default())?,
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_file_on_a_disk_can_be_checked() {
        let handle = |kind, name: Option<&str>| Handle {
            value: 4,
            access: 0,
            kind,
            kind_name: "File".into(),
            name: name.map(str::to_owned),
        };
        let file = handle(Kind::File, Some(r"D:\Orbit\Hero.png"));
        assert_eq!(title(&file), Some("Hero.png"));
        assert_eq!(title(&handle(Kind::Folder, Some(r"D:\"))), Some("D:"));
        assert_eq!(title(&handle(Kind::Other, None)), None);
        let checked = |h: Handle| {
            let open = Open {
                selected: Some(h.value),
                found: Some(Ok(Handles {
                    found: vec![h],
                    unavailable: 0,
                })),
                reading: false,
            };
            open.file()
        };
        assert_eq!(checked(file), Some(r"D:\Orbit\Hero.png".into()));
        for other in [
            handle(Kind::Folder, Some(r"D:\Orbit")),
            handle(Kind::File, Some(r"\Device\HarddiskVolume9\x")),
            handle(Kind::Key, Some(r"HKLM\SOFTWARE")),
            handle(Kind::File, None),
        ] {
            assert_eq!(checked(other), None);
        }
    }
}
