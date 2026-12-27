//! One process on a page of its own: an overview, what it has open and its
//! modules. A small window shows the overview as plain text. The sample is
//! read-only. Recheck the instance without replacing the displayed data or
//! redirecting a command to a new process that inherited its PID.
use super::*;
use crate::workspace::{
    chrome::{Area, Face, Parts, Text},
    controls::{
        self, Button, Grid,
        sheet::{self, Process as Drawing, Sheet, Tile},
    },
    process_model::Row,
};
use new_win::native::{about::About, details, local, shell, signature::Trust};
use processes::{InstanceWatch, Lifetime};

pub(super) const FIRST: u16 = sections::LAST + 1;
const ICON: u16 = FIRST;
pub(super) const TAB: u16 = FIRST + 1;
pub(super) const PRIORITY: u16 = FIRST + 4;
pub(super) const PROCESSORS: u16 = FIRST + 5;
pub(super) const END: u16 = FIRST + 6;
const COPY: u16 = FIRST + 7;
pub(super) const PARENT: u16 = FIRST + 8;
pub(super) const SHEET: u16 = FIRST + 9;
pub(super) const MODULES: u16 = FIRST + 10;
pub(super) const FIGURE: u16 = handles::CHECK + 1;
/// Shows what the process has open, from the block of the checked file.
pub(super) const INSPECT: u16 = FIGURE + sheet::FIGURES as u16;
/// The same as the arrow, by its name, above the handles.
pub(super) const RETURN: u16 = INSPECT + 1;
pub(super) const LAST: u16 = RETURN;
/// Where the overview starts.
const TOP: i32 = 177;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Overview,
    Handles,
    Modules,
}

impl Tab {
    /// In the order of the buttons.
    pub(super) const ALL: [Self; 3] = [Self::Overview, Self::Handles, Self::Modules];
}

/// A table under a line with a count and a filter. `below` stays free.
pub(super) fn table(
    win: &Window,
    a: &Area,
    [filter, count, list]: [u16; 3],
    below: i32,
    widths: &[i32],
) {
    let wide = (a.width / 2 - 20).min(410);
    let x = a.w - 33 - wide;
    win.field(filter, [x, TOP + 17, wide, 32], "\u{e721}");
    win.place(count, a.x + 24, TOP + 20, x - a.x - 34, 26);
    let grid = Grid {
        row: 42,
        icon: 21,
        name: 56,
        head: 56,
        lead: 2,
        inset: 6,
        trail: 9,
        second: None,
        end: 28,
        path: None,
        strong: true,
        large: false,
        cards: false,
    };
    controls::header_height(win.child(list), 36);
    controls::grid(win.child(list), list, grid);
    win.place(
        list,
        a.x + 1,
        TOP + 73,
        a.width - 2,
        a.h - TOP - 119 - below,
    );
    win.widths(list, widths);
}

pub(super) fn create(win: &mut Window) -> Result<()> {
    for id in (TAB..SHEET).chain(FIGURE..=RETURN) {
        win.button(id, "")?;
    }
    win.edit(
        modules::FILTER,
        (
            "Filter by module or publisher",
            "Фільтр за модулем або видавцем",
        ),
        false,
    )?;
    win.later(modules::LIST, |win| {
        let columns = &[
            ("Module", "Модуль"),
            ("Folder", "Папка"),
            ("Publisher", "Видавець"),
            ("Version", "Версія"),
            ("Signature", "Підпис"),
        ];
        win.list(modules::LIST, columns, &[])?;
        win.name_table(modules::LIST, ("Modules", "Модулі"));
        Ok(())
    });
    win.label(modules::COUNT)?;
    win.lettering(modules::COUNT, Text::Heading);
    handles::create(win)?;
    win.canvas(ICON)?;
    // Only a picture. The name stands next to it.
    win.enable(ICON, false);
    win.canvas(SHEET)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Status {
    Confirmed,
    NoPath,
    Unconfirmed,
    Reused,
    Exited(Option<u64>),
}

pub(super) struct Properties {
    pub row: Row,
    top: usize,
    pub(super) source_file: Option<PathBuf>,
    /// It has a handle of that file open. Without one it may only be loaded
    /// or be mentioned by Windows.
    holds: bool,
    /// The picture of that file, when it was known.
    preview: Option<Rc<crate::surface::Surface>>,
    status: Status,
    about: Option<About>,
    /// The first reading of the details has not finished.
    checking: bool,
    icon: Option<Rc<crate::surface::Surface>>,
    pub tab: Tab,
    pub modules: modules::Modules,
    pub open: handles::Open,
    watch: Option<InstanceWatch>,
    /// The last two samples of this process alone.
    model: Model,
    measuring: bool,
    /// The resources are measured again and again.
    live: bool,
    /// The page to return to.
    pub(super) section: Option<Section>,
}

pub(super) fn verify(
    row: &Row,
    identity: impl FnOnce(u32) -> Option<(u64, Option<PathBuf>)>,
) -> Status {
    let Some(Key::Process(pid, start)) = row.key else {
        return Status::Unconfirmed;
    };
    if row.pid != Some(pid) {
        return Status::Unconfirmed;
    }
    let Some((current, image)) = identity(pid) else {
        return Status::Unconfirmed;
    };
    if current != start {
        return Status::Reused;
    }
    if image.is_some() && image != row.image {
        return Status::Unconfirmed;
    }
    if image.is_some_and(|p| p.is_absolute() && p.file_name().is_some()) {
        Status::Confirmed
    } else {
        Status::NoPath
    }
}

fn or_dash(value: Option<String>) -> String {
    value.unwrap_or_else(|| "—".into())
}

fn parent_text(about: &About) -> Option<String> {
    let parent = about.parent.as_ref()?;
    Some(format!("{}   (PID {})", parent.name, parent.pid))
}

/// What the program is, then how it runs.
fn facts(win: &Window, about: Option<&About>) -> [(&'static str, String); 7] {
    let yes = |value: Option<bool>, on: &str, off: &str| {
        or_dash(value.map(|v| if v { on } else { off }.to_owned()))
    };
    let processors = about.and_then(|a| a.processors).map(|(own, all)| {
        let (own, all) = (own.count_ones(), all.count_ones());
        let en = ["logical processor", "logical processors"];
        let uk = [
            "логічний процесор",
            "логічні процесори",
            "логічних процесорів",
        ];
        if own == all {
            let name = win.noun(u64::from(all), en, uk);
            format!("{} {all} {name}", win.tr("All", "Усі"))
        } else if win.uk() {
            format!("{own} з {all} {}", uk[2])
        } else {
            format!("{own} of {all} {}", en[1])
        }
    });
    let signature = about.and_then(|a| a.signature.as_ref());
    [
        (
            win.tr("Publisher", "Видавець"),
            or_dash(signature.and_then(|s| s.publisher.clone())),
        ),
        (
            win.tr("File version", "Версія файла"),
            or_dash(about.and_then(|a| a.version.clone())),
        ),
        (
            win.tr("Architecture", "Архітектура"),
            or_dash(about.and_then(|a| a.architecture).map(str::to_owned)),
        ),
        (
            win.tr("Elevated", "Підвищені права"),
            yes(
                about.and_then(|a| a.elevated),
                win.tr("Yes", "Так"),
                win.tr("No", "Ні"),
            ),
        ),
        (
            win.tr("Priority", "Пріоритет"),
            or_dash(
                about
                    .and_then(|a| a.priority)
                    .map(|p| control::label(win, p).to_owned()),
            ),
        ),
        (win.tr("Affinity", "Процесори"), or_dash(processors)),
        (
            win.tr("Efficiency mode", "Режим ефективності"),
            yes(
                about.and_then(|a| a.efficiency),
                win.tr("On", "Увімкнено"),
                win.tr("Off", "Вимкнено"),
            ),
        ),
    ]
}

fn about_text(win: &Window, about: &About) -> String {
    let trust = about.signature.as_ref().map(|s| s.trust);
    let trust = modules::trust(win, trust.unwrap_or(Trust::Unknown));
    let mut text = format!(
        "\r\n\r\n{}\r\n{}\r\n\r\n{}    {}\r\n{}    {trust}",
        win.tr("Command line", "Командний рядок"),
        or_dash(about.command.clone()),
        win.tr("Parent process", "Батьківський процес"),
        or_dash(parent_text(about)),
        win.tr("Digital signature", "Цифровий підпис"),
    );
    for (name, value) in facts(win, Some(about)) {
        text += &format!("\r\n{name}    {value}");
    }
    text
}

impl Properties {
    /// The open tab has nothing to show yet.
    pub(super) fn waits(&self) -> bool {
        match self.tab {
            Tab::Overview => self.checking,
            Tab::Handles => self.open.reading && self.open.found.is_none(),
            Tab::Modules => {
                matches!(self.row.key, Some(Key::Process(..))) && self.modules.found.is_none()
            }
        }
    }

    pub(super) fn can_reveal(&self) -> bool {
        self.status == Status::Confirmed
    }

    fn alive(&self) -> bool {
        matches!(self.status, Status::Confirmed | Status::NoPath)
    }

    fn started(&self, win: &Window) -> Option<String> {
        match self.row.key {
            Some(Key::Process(_, time)) => local::short_filetime(time, win.uk()),
            _ => None,
        }
    }

    /// The rows of the overview that can have a button at the end.
    fn program(&self, win: &Window) -> Vec<(&'static str, String)> {
        let about = self.about.as_ref();
        let path = self.row.image.as_ref();
        let path = path.map(|p| p.to_string_lossy().into_owned());
        let mut rows = vec![
            (win.tr("Location", "Розташування"), or_dash(path)),
            (
                win.tr("Command line", "Командний рядок"),
                // A line break would hide the rest.
                or_dash(about.and_then(|a| a.command.as_ref()).map(|c| {
                    c.chars()
                        .map(|c| if c.is_control() { ' ' } else { c })
                        .collect()
                })),
            ),
            (
                win.tr("Parent process", "Батьківський процес"),
                or_dash(about.and_then(parent_text)),
            ),
        ];
        if let Some(path) = &self.source_file
            && !self.offers(&win.area(640))
        {
            let name = win.tr("Checked file", "Перевірений файл");
            rows.push((name, path.to_string_lossy().into_owned()));
        }
        rows
    }

    fn drawing(&self, win: &Window) -> Drawing {
        let about = self.about.as_ref();
        let trust = about.and_then(|a| a.signature.as_ref()).map(|s| s.trust);
        let color = match trust {
            Some(Trust::Valid) => 0x6be1bd,
            Some(Trust::Invalid) => 0xffa8b0,
            _ => 0xc0c0c0,
        };
        let valid = trust == Some(Trust::Valid);
        let mark = if valid { '\u{e83d}' } else { '\u{ea18}' };
        let trust = match trust {
            None if self.checking => win.tr("Checking…", "Перевіряється…"),
            Some(Trust::Valid) => win.tr("Valid signature", "Дійсний підпис"),
            trust => modules::trust(win, trust.unwrap_or(Trust::Unknown)),
        };
        let mut facts: Vec<_> = facts(win, about).into();
        facts.push((win.tr("Started", "Запущено"), or_dash(self.started(win))));
        let file = self.source_file.as_ref();
        let file = file.filter(|_| self.offers(&win.area(640)));
        let file = file.and_then(|p| p.file_name());
        Drawing {
            titles: [
                win.tr("Executable", "Виконуваний файл"),
                win.tr("Digital signature", "Цифровий підпис"),
                self.resources_title(win),
            ],
            program: self.program(win),
            rows: self.rows(&win.area(640)).unwrap_or_default(),
            signature: (mark, trust, color),
            facts,
            file: file.map(|name| sheet::Held {
                name: name.to_string_lossy().into_owned(),
                note: if self.holds {
                    win.tr(
                        "This process has a file handle open",
                        "Цей процес тримає файл відкритим",
                    )
                } else {
                    win.tr(
                        "Windows lists this process among the users of the file",
                        "Windows називає цей процес серед тих, що використовують файл",
                    )
                },
                picture: self.preview.clone(),
            }),
        }
    }

    fn resources_title(&self, win: &Window) -> &'static str {
        match (self.live, self.alive()) {
            (false, _) => win.tr("Resources when opened", "Ресурси на момент відкриття"),
            (true, true) => win.tr("Resources", "Ресурси"),
            (true, false) => win.tr("Last known resources", "Останні відомі ресурси"),
        }
    }

    fn figures(&self, win: &Window) -> [Tile; sheet::FIGURES as usize] {
        let row = &self.row;
        let tile = |icon, color, name, value| Tile {
            icon,
            color,
            name,
            value,
        };
        let count = |n: Option<usize>| or_dash(n.map(|n| n.to_string()));
        let memory = row.memory.map(|n| rows::megabytes(n, win.uk()));
        let handles = self.about.as_ref().and_then(|a| a.handles);
        [
            tile('\u{eea1}', 0xbdb0ff, "CPU", percent(row.cpu, win.uk())),
            tile(
                '\u{eea0}',
                0x83ccff,
                win.tr("Memory", "Пам’ять"),
                or_dash(memory),
            ),
            tile('\u{e950}', 0x6be1bd, "GPU", percent(row.graphics, win.uk())),
            tile(
                '\u{f168}',
                0xffca89,
                win.tr("Open handles", "Дескриптори"),
                count(handles.map(|n| n as usize)),
            ),
            tile(
                '\u{e74c}',
                0xffa8b0,
                win.tr("Modules", "Модулі"),
                count(self.modules.count()),
            ),
        ]
    }

    fn show_figures(&self, win: &Window) {
        for (n, tile) in (0..).zip(self.figures(win)) {
            let place = if n < 3 {
                win.tr("Load of the computer", "Навантаження ПК")
            } else {
                win.tr("Open the list", "Відкрити список")
            };
            let label = format!("{}: {}. {place}", tile.name, tile.value);
            if win.value(FIGURE + n) != label {
                let button = Button {
                    sheet: Some(Rc::new(Sheet::Figure(tile))),
                    ..Default::default()
                };
                win.draw_button(FIGURE + n, &label, button);
            }
        }
    }

    /// The lowest window has no room for the drawing and shows plain text.
    fn rows(&self, a: &Area) -> Option<(i32, i32)> {
        let row = self.source_file.is_some() && !self.offers(a);
        sheet::rows(3 + usize::from(row), a.h - TOP - 47)
    }

    /// The checked file has a block below the resources. A lower window names
    /// it in a row.
    fn offers(&self, a: &Area) -> bool {
        let below = sheet::HELD.0 + sheet::HELD.1 + 8;
        self.source_file.is_some() && a.width >= 700 && a.h - TOP - 47 >= below
    }

    pub(super) fn content(&self, win: &Window) -> u16 {
        match self.tab {
            Tab::Modules => modules::LIST,
            Tab::Handles => handles::LIST,
            // A frame around the whole drawing would be louder than its text.
            Tab::Overview if self.rows(&win.area(640)).is_some() => TAB,
            Tab::Overview => PROPERTY_TEXT,
        }
    }

    /// Fill the page with what is known now.
    pub(super) fn show(&self, win: &Window) {
        let user = self.about.as_ref().and_then(|a| a.user.as_deref());
        let user = user.map(|name| sections::account(win, name));
        let pid = or_dash(self.row.pid.map(|pid| pid.to_string()));
        let mut line = format!("PID {pid}");
        if let Some(user) = user {
            line += &format!("    ·    {user}");
        }
        foot::draw(win, SUMMARY, line, Sheet::Remark(""));
        let sheet = |sheet| Button {
            sheet: Some(Rc::new(sheet)),
            ..Default::default()
        };
        win.draw_button(ICON, "", sheet(Sheet::Picture(self.icon.clone())));
        let text = self.description(win);
        win.draw_button(SHEET, &text, sheet(Sheet::Process(self.drawing(win))));
        if win.value(PROPERTY_TEXT) != text {
            win.text(PROPERTY_TEXT, &text);
        }
        self.show_figures(win);
        self.show_status(win);
    }

    fn status_now(&mut self) -> Status {
        if matches!(self.status, Status::Reused | Status::Exited(_)) {
            return self.status;
        }
        if let Some(watch) = &self.watch {
            match watch.poll() {
                Lifetime::Running if self.can_reveal() => return self.status,
                Lifetime::Exited(at) => {
                    self.watch = None;
                    return Status::Exited(at);
                }
                Lifetime::Unknown => self.watch = None,
                Lifetime::Running => {}
            }
        }
        verify(&self.row, scene::identity)
    }

    fn description(&self, win: &Window) -> String {
        let row = &self.row;
        let start = self.started(win);
        let memory = row
            .memory
            .map(|n| format!("{:.1} {}", n as f64 / 1048576.0, win.tr("MB", "МБ")))
            .map(|text| amount(win.uk(), text));
        let path = row.image.as_ref().map(|p| p.to_string_lossy());
        let mut text = format!(
            "{}    {}\r\nPID    {}\r\n{}    {}\r\n\r\n{}\r\n{}\r\n\r\n{}\r\nCPU    {}\r\n{}    {}\r\n{}    {}",
            win.tr("Process", "Процес"),
            row.label.trim_start(),
            row.pid.map_or_else(|| "—".into(), |pid| pid.to_string()),
            win.tr("Started", "Запущено"),
            start.as_deref().unwrap_or("—"),
            win.tr("Executable", "Виконуваний файл"),
            path.as_deref().unwrap_or("—"),
            if self.live {
                self.resources_title(win)
            } else if self.source_file.is_some() {
                win.tr("File check sample", "Вимір під час перевірки файла")
            } else {
                win.tr("Last sample from the list", "Останній вимір зі списку")
            },
            percent(row.cpu, win.uk()),
            win.tr("Working set", "Робочий набір"),
            memory.as_deref().unwrap_or("—"),
            win.tr("Threads", "Потоки"),
            row.threads
        );
        if let Some(about) = &self.about {
            text.push_str(&about_text(win, about));
        }
        if let Some(path) = &self.source_file {
            text.push_str("\r\n\r\n");
            text.push_str(win.tr("Checked file", "Перевірений файл"));
            text.push_str("\r\n");
            text.push_str(&path.to_string_lossy());
        }
        text
    }

    /// Why a command of this page is grey.
    pub(super) fn why_off(&self, win: &Window, id: u16) -> Option<&'static str> {
        Some(match (id, self.status) {
            (handles::CHECK, _) => self.open.why_off(win),
            (COPY | PARENT, _) if self.about.is_none() && self.checking => {
                win.tr("Still reading", "Ще зчитується")
            }
            (PARENT, _) if self.source_file.is_some() => win.tr(
                "Not offered from a file check",
                "Недоступно під час перевірки файла",
            ),
            (PARENT, _) => win.tr(
                "The parent process was not found",
                "Батьківський процес не знайдено",
            ),
            (OPEN_LOCATION | PRIORITY..=COPY, Status::Reused | Status::Exited(_)) => {
                win.tr("This process has ended", "Цей процес завершено")
            }
            (COPY, _) => win.tr(
                "Windows does not show the command line",
                "Windows не показує командний рядок",
            ),
            (OPEN_LOCATION, Status::NoPath) => win.tr(
                "Windows does not show the program file",
                "Windows не показує файл програми",
            ),
            (OPEN_LOCATION | PRIORITY..COPY, _) => win.tr(
                "This process is not confirmed",
                "Цей процес не підтверджено",
            ),
            _ => return None,
        })
    }

    fn show_status(&self, win: &Window) {
        let about = self.about.as_ref();
        let focused = win.focused();
        for (id, ready) in [
            (OPEN_LOCATION, self.can_reveal()),
            (PRIORITY, self.alive()),
            (PROCESSORS, self.alive()),
            (END, self.alive()),
            (COPY, about.is_some_and(|a| a.command.is_some())),
            // The way back from a file check leads to its own process.
            (
                PARENT,
                self.source_file.is_none() && about.is_some_and(|a| a.parent.is_some()),
            ),
        ] {
            if !ready && focused == id {
                win.focus(self.content(win));
            }
            win.enable(id, ready);
        }
        let status = match self.status {
            Status::Confirmed => {
                let running = win.tr("Running", "Працює");
                let signed = win.tr(
                    "Signature status is shown where available",
                    "Стан підпису показано там, де він відомий",
                );
                let note = (self.tab == Tab::Modules).then_some(("", signed));
                return foot::show(win, true, &[running], note);
            }
            Status::NoPath => win.tr("File path unavailable", "Шлях до файла недоступний"),
            Status::Unconfirmed => win.tr(
                "Windows does not show whether this process still runs",
                "Windows не показує, чи цей процес ще працює",
            ),
            Status::Reused | Status::Exited(_) => win.tr("Process ended", "Процес завершено"),
        };
        let time = match self.status {
            Status::Exited(Some(at)) => local::short_filetime(at, win.uk()),
            _ => None,
        };
        let parts: Vec<_> = [status].into_iter().chain(time.as_deref()).collect();
        foot::show(win, false, &parts, None);
    }

    pub(super) fn layout(&self, win: &Window) {
        let a = win.area(640);
        for id in [
            FILE,
            SEARCH,
            CLEAR_SEARCH,
            REFRESH,
            CHOOSE,
            TABLE,
            STATUS_FILE,
        ]
        .into_iter()
        .chain(panel::PARTS)
        .chain(scope::PARTS)
        {
            win.hide(id);
        }
        win.frame(
            a,
            Parts {
                right: 0,
                bottom: 0,
                side_y: 55,
                separator: TOP - 1,
                status: true,
            },
        );
        if a.rail {
            win.tool(
                PROCS,
                Face::Nav,
                "\u{e81e}",
                win.tr("Processes", "Процеси"),
                true,
            );
            win.place(PROCS, 9, 59, 198, Manager::navigation_step(win) - 3);
        } else {
            win.hide(PROCS);
        }
        win.tool(
            PROPERTY_BACK,
            Face::Icon,
            "\u{e76b}",
            if self.source_file.is_some() {
                win.tr("Back to file check", "До перевірки файла")
            } else {
                win.tr("Back to list", "До списку")
            },
            false,
        );
        win.place(PROPERTY_BACK, a.x + 16, 76, 30, 30);
        let row = &self.row;
        let file = row.image.as_ref().and_then(|p| p.file_name());
        let name = file.map_or(row.label.trim_start().into(), |n| n.to_string_lossy());
        win.place(ICON, a.x + 60, 75, 32, 32);
        let rows = self.rows(&a).filter(|_| self.tab == Tab::Overview);
        let sheet = rows.is_some();
        let mut right = a.w - 31;
        let checked = self.source_file.is_some() && self.tab == Tab::Handles;
        if checked {
            let name = win.tr("Back to file check", "До перевірки файла");
            let width = foot::command_width(win, name, true);
            right -= width;
            win.tool(RETURN, Face::Tool, "\u{e9f9}", name, false);
            win.place(RETURN, right, 75, width, 32);
            right -= foot::APART;
        } else {
            win.hide(RETURN);
        }
        for (id, mark, (en, uk), least) in [
            (END, "", ("End task…", "Завершити процес…"), 0),
            (PROCESSORS, "\u{eea1}", ("Set affinity…", "Процесори…"), 760),
            (PRIORITY, "\u{e70d}", ("Set priority", "Пріоритет"), 760),
        ] {
            // The process list has the same commands in its menu.
            if a.width < least || checked {
                win.hide(id);
                continue;
            }
            let label = win.tr(en, uk);
            if mark.is_empty() {
                foot::draw(win, id, label.into(), Sheet::Danger("", false));
            } else {
                win.tool(id, Face::Tool, mark, label, false);
            }
            let width = foot::command_width(win, label, !mark.is_empty());
            right -= width;
            win.place(id, right, 75, width, 32);
            right -= foot::APART;
        }
        let folder = if self.source_file.is_some() {
            win.tr("Show executable", "Показати файл програми")
        } else {
            win.tr("Open file location", "Відкрити розташування файла")
        };
        // Beside the other commands it has a frame like them.
        let button = Button {
            glyph: "\u{e838}".into(),
            frame: Some(if sheet { Face::Icon } else { Face::Tool }),
            ..Default::default()
        };
        win.draw_button(OPEN_LOCATION, folder, button);
        let (first, step) = rows.unwrap_or_default();
        let row = |n| TOP + first - 15 + n * step;
        let end = a.w - 66;
        if sheet {
            win.place(OPEN_LOCATION, end, row(0), 30, 30);
        } else if self.tab != Tab::Overview {
            win.hide(OPEN_LOCATION);
        } else {
            right -= 32;
            win.place(OPEN_LOCATION, right, 75, 32, 32);
            right -= foot::APART;
        }
        win.lettering(TITLE, Text::Program);
        win.text(TITLE, &name);
        let left = a.x + 105;
        win.place(TITLE, left, 72, right - left, 25);
        // Clear of the title, whose letters reach its last row of pixels.
        win.place(SUMMARY, left, 97, right - left, 20);
        let mut x = a.x + 25;
        for (id, tab, (en, uk)) in [
            (TAB, Tab::Overview, ("Overview", "Огляд")),
            (
                TAB + 1,
                Tab::Handles,
                ("Open handles", "Відкриті дескриптори"),
            ),
            (TAB + 2, Tab::Modules, ("Modules", "Модулі")),
        ] {
            let label = win.tr(en, uk);
            let button = Button {
                label: label.into(),
                sheet: Some(Rc::new(Sheet::Tab(self.tab == tab))),
                ..Default::default()
            };
            win.draw_button(id, label, button);
            // Without the own font every letter takes about this much.
            let width = controls::tab_width(label, self.tab == tab);
            let width = width.unwrap_or(9 * label.chars().count() as i32);
            win.place(id, x - 8, 135, width + 16, 40);
            x += width + 34;
        }
        for (id, mark, (en, uk), n) in [
            (
                COPY,
                "\u{e8c8}",
                ("Copy command line", "Копіювати командний рядок"),
                1,
            ),
            (
                PARENT,
                "\u{e8a7}",
                ("Open parent process", "Відкрити батьківський процес"),
                2,
            ),
        ] {
            if sheet {
                win.tool(id, Face::Icon, mark, win.tr(en, uk), false);
                win.place(id, end, row(n), 30, 30);
            } else {
                win.hide(id);
            }
        }
        if sheet {
            win.place(SHEET, a.x + 17, TOP, a.width - 34, a.h - TOP - 47);
        } else {
            win.hide(SHEET);
        }
        let below = sheet::resources(self.program(win).len(), a.h - TOP - 47);
        for n in 0..sheet::FIGURES {
            let id = FIGURE + n as u16;
            let (x, wide) = sheet::column(n, a.width - 34);
            match below.filter(|_| sheet) {
                Some(y) => win.place(id, a.x + 18 + x, TOP + y + 69, wide - 1, 96),
                None => win.hide(id),
            }
        }
        if sheet && self.offers(&a) {
            let label = win.tr("Inspect open handles", "Переглянути дескриптори");
            let wide = foot::name_width(win, label) + 59;
            win.tool(INSPECT, Face::Tool, "\u{f168}", label, false);
            win.place(INSPECT, a.w - 50 - wide, TOP + sheet::HELD.0 + 18, wide, 32);
        } else {
            win.hide(INSPECT);
        }
        if self.tab == Tab::Overview && !sheet {
            let top = TOP + 10;
            win.place(PROPERTY_TEXT, a.x + 16, top, a.width - 32, a.h - top - 56);
        } else {
            win.hide(PROPERTY_TEXT);
        }
        if self.tab == Tab::Modules {
            // Versions and results are short but useless when cut.
            let name = (a.width * 306 / 1356).clamp(190, 306);
            let version = if a.width < 700 {
                0
            } else {
                (a.width * 158 / 1356).clamp(100, 158)
            };
            let state = (a.width * 166 / 1356).clamp(110, 166);
            let rest = (a.width - 2 - name - version - state).max(200);
            let folder = (rest * 439 / 726).min(rest - 136);
            table(
                win,
                &a,
                [modules::FILTER, modules::COUNT, modules::LIST],
                0,
                &[name, folder, rest - folder, version, state],
            );
            self.modules.render(win);
        } else {
            for id in [modules::FILTER, modules::COUNT, modules::LIST] {
                win.hide(id);
            }
        }
        if self.tab == Tab::Handles {
            self.open.layout(win, &a);
        } else {
            handles::hide(win);
        }
        // The sheet lies under its commands and stays the last one.
        let commands = (TAB..SHEET).chain(FIGURE..=RETURN);
        win.tab_by_place([PROPERTY_BACK, OPEN_LOCATION].into_iter().chain(commands));
        self.show(win);
    }
}

fn restore_source(win: &Window, list: u16, top: usize) {
    // A resize while the list was hidden can put its selection below the
    // previous viewport. Preserve the offset whenever the selection fits.
    let first = win.selection(list).map_or(top, |selected| {
        let height = win.full_rows(list).saturating_sub(1);
        top.clamp(selected.saturating_sub(height), selected)
    });
    win.restore_first_row(list, first);
    win.focus(list);
}

impl Manager {
    pub(super) fn open_properties(&mut self, win: &Window) {
        if !self.processes_visible(win) && self.sections.shown.is_none() {
            return;
        }
        let Some(row) = self.selected_row(win).filter(|r| r.pid.is_some()).cloned() else {
            return;
        };
        let section = self.sections.shown.take();
        self.show_properties(win, row, None);
        if let Some(page) = &mut self.properties {
            page.section = section;
        }
    }

    pub(super) fn show_properties(&mut self, win: &Window, row: Row, source_file: Option<PathBuf>) {
        let status = verify(&row, scene::identity);
        if source_file.is_some() && !matches!(status, Status::Confirmed | Status::NoPath) {
            win.focus(self.owners(win));
            for id in [OWNER_PROPERTIES, GO_TO_WINDOW, END_USER] {
                win.enable(id, false);
            }
            win.text(
                FILE_NOTE,
                win.tr(
                    "Process no longer verified. Check the file again.",
                    "Процес більше не підтверджено. Перевірте файл знову.",
                ),
            );
            return;
        }
        let watch = match row.key {
            Some(Key::Process(pid, started)) if row.pid == Some(pid) => {
                InstanceWatch::open(pid, started)
            }
            _ => None,
        };
        let holds = match row.key {
            Some(Key::Process(pid, started)) => {
                matches!(self.look.access.get(&(pid, started)), Some(Some(_)))
            }
            _ => false,
        };
        self.first_click = None;
        win.turn_page();
        self.arriving = true;
        for filter in [modules::FILTER, handles::FILTER] {
            win.text(filter, "");
        }
        self.properties = Some(Properties {
            row,
            top: win.first_row(if source_file.is_some() { USERS } else { TABLE }),
            preview: self.look.picture.clone().filter(|_| source_file.is_some()),
            source_file,
            holds,
            status,
            about: None,
            checking: false,
            icon: None,
            tab: Tab::Overview,
            modules: Default::default(),
            open: Default::default(),
            watch,
            model: Model::default(),
            measuring: false,
            live: false,
            section: None,
        });
        self.layout(win);
        self.focus_content(win);
        self.read_about(win);
        self.read_modules();
    }

    fn focus_content(&self, win: &Window) {
        if let Some(page) = &self.properties {
            win.focus(page.content(win));
        }
    }

    fn read_about(&mut self, win: &Window) {
        let Some(page) = &mut self.properties else {
            return;
        };
        let Some(key @ Key::Process(pid, started)) = page.row.key.clone() else {
            return;
        };
        let image = page.row.image.clone();
        let side = win.px(32);
        page.checking =
            self.jobs
                .submit(move || match scene::about(pid, started, image.as_deref()) {
                    Ok(about) => {
                        let mut icons = image.map(|path| shell::file_icons(&[path], side));
                        let icon = icons.as_mut().and_then(|found| found.pop()?.1);
                        Reply::About(key, about.into(), icon)
                    }
                    Err(_) => Reply::NoAbout(key),
                });
        page.show(win);
    }

    fn read_modules(&mut self) {
        let Some(page) = &self.properties else {
            return;
        };
        if let Some(key @ Key::Process(pid, started)) = page.row.key.clone() {
            self.jobs
                .submit(move || Reply::Modules(key, scene::loaded(pid, started)));
        }
    }

    pub(super) fn no_about(&mut self, win: &Window, key: Key) {
        if let Some(page) = self.properties.as_mut().filter(|p| p.row.key == Some(key)) {
            page.checking = false;
            page.show(win);
        }
    }

    pub(super) fn open_tab(&mut self, win: &Window, tab: Tab) {
        if let Some(page) = &mut self.properties {
            page.tab = tab;
            self.arriving = true;
            self.layout(win);
            self.check_modules();
            self.read_handles();
        }
    }

    pub(super) fn property_action(&mut self, win: &Window, id: u16) -> Result<()> {
        let Some(page) = &self.properties else {
            return Ok(());
        };
        match id {
            TAB..PRIORITY => self.open_tab(win, Tab::ALL[usize::from(id - TAB)]),
            RETURN => self.close_properties(win),
            handles::CHECK => self.check_handle(win),
            PRIORITY => {
                let mut r = RECT::default();
                unsafe { GetWindowRect(win.child(PRIORITY), &mut r)? };
                // It ends where the button does.
                let at = POINT {
                    x: r.right - win.px(266),
                    y: r.bottom + win.px(8),
                };
                self.choose_priority(win, |menu| menu.at(win, at))?;
                self.read_about(win);
            }
            PROCESSORS => {
                self.choose_processors(win, |question| {
                    crate::message::affinity::show(win.handle, win.uk(), question)
                })?;
                self.read_about(win);
            }
            END => {
                self.end_processes(win);
                self.check_properties(win);
            }
            COPY => {
                if let Some(command) = page.about.as_ref().and_then(|a| a.command.as_ref()) {
                    crate::clipboard::copy(win.handle, command)?;
                }
            }
            PARENT => self.open_parent(win),
            INSPECT => {
                self.open_tab(win, Tab::Handles);
                self.focus_content(win);
            }
            FIGURE..INSPECT => {
                use performance::Resource;
                let resource = match id - FIGURE {
                    0 => Resource::Processor,
                    1 => Resource::Memory,
                    2 => Resource::Graphics,
                    n => {
                        let tab = [Tab::Handles, Tab::Modules][usize::from(n) - 3];
                        self.open_tab(win, tab);
                        self.focus_content(win);
                        return Ok(());
                    }
                };
                self.open_section(win, Section::Performance);
                self.show_resource(win, Some(resource));
            }
            _ => {}
        }
        Ok(())
    }

    fn open_parent(&mut self, win: &Window) {
        let Some(page) = &self.properties else {
            return;
        };
        let Some(parent) = page.about.as_ref().and_then(|a| a.parent.as_ref()) else {
            return;
        };
        let row = self.model.sampled(parent);
        let row = row.unwrap_or_else(|| Row::sample(parent, None));
        let (top, section) = (page.top, page.section);
        self.show_properties(win, row, None);
        // The way back still leads to the list.
        if let Some(page) = &mut self.properties {
            page.top = top;
            page.section = section;
        }
    }

    pub(super) fn property_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> bool {
        let Some(page) = &self.properties else {
            return false;
        };
        let tab = page.tab;
        let next = |back| {
            let count = Tab::ALL.len();
            Tab::ALL[(tab as usize + if back { count - 1 } else { 1 }) % count]
        };
        let on_tab = matches!(id, TAB..PRIORITY);
        match key {
            VK_TAB if mods.ctrl && !mods.alt => {
                self.open_tab(win, next(mods.shift));
                self.focus_content(win);
            }
            VK_LEFT | VK_RIGHT if on_tab && mods.plain() => {
                let to = next(key == VK_LEFT);
                self.open_tab(win, to);
                win.focus(TAB + to as u16);
            }
            VK_F if mods.ctrl && tab == Tab::Modules => win.select_all(modules::FILTER),
            VK_F if mods.ctrl && tab == Tab::Handles => win.select_all(handles::FILTER),
            VK_RETURN | VK_DOWN if matches!(id, modules::FILTER | handles::FILTER) => {
                win.focus(page.content(win));
            }
            VK_ESCAPE
                if matches!(id, modules::FILTER | handles::FILTER) && !win.value(id).is_empty() =>
            {
                win.text(id, "");
            }
            VK_ESCAPE => self.close_properties(win),
            VK_F5 => {
                self.check_properties(win);
                self.read_about(win);
                self.read_modules();
                self.read_handles();
            }
            _ => return false,
        }
        true
    }

    pub(super) fn show_about(
        &mut self,
        win: &Window,
        key: Key,
        about: About,
        icon: Option<shell::Icon>,
    ) {
        if let Some(page) = &mut self.properties
            && page.row.key == Some(key)
        {
            page.about = Some(about);
            page.checking = false;
            page.icon = icon
                .and_then(|icon| crate::surface::Surface::from_icon(&icon))
                .map(Rc::new);
            page.show(win);
        }
    }

    pub(super) fn check_properties(&mut self, win: &Window) {
        let Some(page) = &mut self.properties else {
            return;
        };
        if win.minimized() {
            return;
        }
        let next = page.status_now();
        if page.status != next {
            page.status = next;
            page.show(win);
        }
    }

    /// Measures this process alone, and only while its resources are in sight.
    pub(super) fn read_resources(&mut self, win: &Window) {
        let Some(page) = &mut self.properties else {
            return;
        };
        let Some(key @ Key::Process(pid, started)) = page.row.key.clone() else {
            return;
        };
        if page.measuring || !page.alive() || sight::unseen(win) || !win.tab_stop(FIGURE) {
            return;
        }
        let monitor = self.engines.clone();
        page.measuring = self.jobs.submit(move || {
            let sample = if scene::on() {
                Ok(scene::processes())
            } else {
                processes::read(|found| found == pid)
                    .map(|(rows, system)| Sample {
                        rows,
                        at: Instant::now(),
                        graphics: engines::read(&monitor),
                        system,
                    })
                    .map_err(Into::into)
            };
            Reply::Resources(key, details::handle_count(pid, started), sample)
        });
    }

    pub(super) fn resources_read(
        &mut self,
        win: &Window,
        key: Key,
        handles: Option<u32>,
        sample: Result<Sample>,
    ) {
        let Some(page) = self.properties.as_mut() else {
            return;
        };
        if page.row.key.as_ref() != Some(&key) {
            return;
        }
        page.measuring = false;
        let Ok(sample) = sample else { return };
        let own = sample
            .rows
            .iter()
            .find(|p| p.started.map(|started| Key::Process(p.pid, started)) == Some(key.clone()));
        let Some(own) = own.cloned() else { return };
        page.model.update(sample);
        // Load needs two samples. Until then the first values stay.
        if page.model.overall.is_none() {
            return;
        }
        let Some(row) = page.model.sampled(&own) else {
            return;
        };
        page.row = Row {
            label: std::mem::take(&mut page.row.label),
            title: std::mem::take(&mut page.row.title),
            image: page.row.image.take(),
            ..row
        };
        if let (Some(about), Some(_)) = (&mut page.about, handles) {
            about.handles = handles;
        }
        if !std::mem::replace(&mut page.live, true) {
            return page.show(win);
        }
        page.show_figures(win);
    }

    pub(super) fn close_properties(&mut self, win: &Window) {
        let Some(page) = self.properties.take() else {
            return;
        };
        win.turn_page();
        win.text(PROPERTY_TEXT, "");
        if let Some(section) = page.section {
            return self.open_section(win, section);
        }
        self.arriving = true;
        self.layout(win);
        // The list and the line below the title are from before the page. The
        // row stays chosen even when nothing but its place is known of it.
        self.render_at(win, win.selection(TABLE), false);
        self.refresh(win);
        if page.source_file.is_some() && self.file_page {
            self.user_detail(win);
            restore_source(win, USERS, page.top);
            win.focus(self.owners(win));
        } else if self.processes_visible(win) {
            restore_source(win, TABLE, page.top);
        } else {
            win.focus(self.file_content(win));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::native::{about, handles as native_handles, modules as native_modules};
    use new_win::start::settings::Language;

    #[test]
    fn properties_keep_the_view_and_never_adopt_a_reused_pid() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1000, 520)?;
        let mut m = Manager::new(&mut win)?;
        m.layout(&win);
        let prefix = format!(r"C:\{}\", "довга назва\\".repeat(30));
        let rows = (1..=60)
            .map(|i| processes::Process {
                pid: 3_000_000_000 + i,
                started: Some(133_000_000_000_000_000),
                name: format!("demo-{i:02}.exe"),
                image: Some(format!("{prefix}demo-{i:02}.exe").into()),
                cpu_ticks: None,
                working_set: Some(1048576),
                handles: None,
                bytes: None,
                efficient: false,
                threads: 7,
            })
            .collect();
        m.model.filter = "demo-".into();
        win.text(SEARCH, &m.model.filter);
        m.model.update(Sample {
            rows,
            at: Instant::now(),
            graphics: Default::default(),
            system: Default::default(),
        });
        m.selected = m.model.rows[45].key.clone();
        m.render(&win, true);
        let top = win.first_row(TABLE);
        assert!(top > 0);
        m.open_properties(&win);
        let page = m.properties.as_ref().unwrap();
        assert!(win.placed(TABLE).is_none() && win.placed(PROPERTY_TEXT).is_some());
        let body = win.value(PROPERTY_TEXT);
        assert!(body.contains(&prefix) && body.contains("1.0 MB"));
        assert!(body.contains("CPU    —") && body.contains("Threads    7"));
        let image = page.row.image.clone();
        assert_eq!(
            verify(&page.row, |_| Some((
                133_000_000_000_000_000,
                image.clone()
            ))),
            Status::Confirmed
        );
        assert_eq!(
            verify(&page.row, |_| Some((133_000_000_000_000_000, None))),
            Status::NoPath
        );
        assert_eq!(verify(&page.row, |_| Some((5, image))), Status::Reused);
        assert_eq!(verify(&page.row, |_| None), Status::Unconfirmed);
        assert!(!unsafe { IsWindowEnabled(win.child(OPEN_LOCATION)) }.as_bool());
        assert_eq!(view::section_target(&win, PROPERTY_TEXT, false), PROCS);
        assert_eq!(
            view::section_target(&win, PROPERTY_TEXT, true),
            PROPERTY_BACK
        );
        assert_eq!(
            view::section_target(&win, OPEN_LOCATION, false),
            PROPERTY_TEXT
        );
        let page = m.properties.as_mut().unwrap();
        page.status = Status::Exited(Some(133_000_000_000_000_000));
        page.show_status(&win);
        assert!(!page.can_reveal());
        assert_eq!(page.status_now(), page.status);
        assert!(win.value(DETAIL).contains("Process ended"));
        // The arrow at the top leads back, the foot has no link for it.
        assert!(win.placed(settings::LINK).is_none());
        m.reading = true;
        m.jobs
            .out
            .send(Reply::Processes(Ok(Sample {
                rows: vec![],
                at: Instant::now(),
                graphics: Default::default(),
                system: Default::default(),
            })))
            .unwrap();
        m.ready(&win);
        assert_eq!(win.value(PROPERTY_TEXT), body);
        win.test_language(Language::Ukrainian);
        win.resize_hidden(640, 420)?;
        m.layout(&win);
        assert!(win.value(PROPERTY_TEXT).contains("Потоки    7"));
        for (from, to) in [
            (PROPERTY_BACK, PROPERTY_TEXT),
            (PROPERTY_TEXT, NEW_TASK),
            (NEW_TASK, PROPERTY_BACK),
        ] {
            assert_eq!(view::section_target(&win, from, false), to);
            assert_eq!(view::section_target(&win, to, true), from);
        }
        let [x, _, w, _] = win.placed(TITLE).unwrap();
        assert!(x + w <= win.placed(OPEN_LOCATION).unwrap()[0]);
        win.resize_hidden(1000, 520)?;
        assert!(m.key(&win, VK_ESCAPE, PROPERTY_TEXT));
        assert!(m.properties.is_none() && win.value(PROPERTY_TEXT).is_empty());
        assert_eq!(win.value(SEARCH), "demo-");
        assert_eq!(win.selection(TABLE), Some(45));
        assert_eq!(win.first_row(TABLE), top);
        m.open_properties(&win);
        m.reading = true;
        m.event(&win, Event::Processes)?;
        assert!(m.properties.is_none() && win.placed(TABLE).is_some());
        Ok(())
    }

    #[test]
    fn resources_are_measured_again_and_lead_to_their_pages() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1584, 960)?;
        let mut m = Manager::new(&mut win)?;
        let own = std::process::id();
        let found = processes::snapshot_where(|pid| pid == own)?;
        let mut row = Row::sample(&found[0], None);
        row.memory = Some(1);
        let key = row.key.clone().unwrap();
        m.show_properties(&win, row, None);
        assert!(win.tab_stop(FIGURE));
        assert!(win.value(SHEET).contains("Last sample from the list"));
        for live in [false, true] {
            // The ticks of the whole computer have to move on.
            std::thread::sleep(std::time::Duration::from_millis(60));
            m.read_resources(&win);
            let wait = std::time::Duration::from_secs(20);
            let (key, handles, sample) = loop {
                let reply = m.jobs.inbox.recv_timeout(wait).unwrap();
                if let Reply::Resources(key, handles, sample) = reply {
                    break (key, handles, sample);
                }
            };
            m.resources_read(&win, key, handles, sample);
            assert_eq!(m.properties.as_ref().unwrap().live, live);
        }
        let page = m.properties.as_ref().unwrap();
        assert!(page.row.cpu.is_some() && page.row.memory > Some(1));
        assert_eq!(page.row.key, Some(key));
        assert!(!win.value(FIGURE).contains('—'));
        assert!(!win.value(SHEET).contains("Last sample from the list"));
        // The values stay when the process has gone.
        m.properties.as_mut().unwrap().status = Status::Exited(None);
        m.read_resources(&win);
        assert!(!m.properties.as_ref().unwrap().measuring);
        m.event(&win, Event::Button(FIGURE + 3))?;
        assert_eq!(m.properties.as_ref().unwrap().tab, Tab::Handles);
        assert_eq!(win.test_spoken(TAB)?[0], "Overview");
        assert_eq!(win.test_spoken(TAB + 1)?[0], "Open handles, selected");
        assert!(!win.tab_stop(FIGURE));
        m.event(&win, Event::Button(FIGURE + 1))?;
        assert!(m.properties.is_none());
        assert_eq!(m.sections.shown, Some(Section::Performance));
        Ok(())
    }

    #[test]
    fn details_of_a_process_come_later_and_only_for_the_same_one() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.layout(&win);
        let pid = std::process::id();
        let (started, image) = processes::identity(pid).unwrap();
        m.model.update(Sample {
            rows: vec![processes::Process {
                pid,
                started: Some(started),
                name: "test.exe".into(),
                image: image.clone(),
                cpu_ticks: None,
                working_set: None,
                handles: None,
                bytes: None,
                efficient: false,
                threads: 1,
            }],
            at: Instant::now(),
            graphics: Default::default(),
            system: Default::default(),
        });
        m.selected = m.model.rows[0].key.clone();
        m.render(&win, true);
        m.open_properties(&win);
        let before = win.value(PROPERTY_TEXT);
        assert!(!before.contains("Command line"));
        let about = about::read(pid, started, image.as_deref())?;
        m.show_about(&win, Key::Process(pid, started + 1), about.clone(), None);
        assert_eq!(win.value(PROPERTY_TEXT), before);
        m.show_about(&win, Key::Process(pid, started), about, None);
        let text = win.value(PROPERTY_TEXT);
        assert!(text.contains("Command line") && text.contains("Not signed"));
        assert!(text.contains("Publisher    —"), "{text}");

        // A large window draws the same facts and has the second tab.
        win.resize_hidden(1584, 960)?;
        m.layout(&win);
        assert!(win.placed(PROPERTY_TEXT).is_none() && win.tab_stop(SHEET));
        assert_eq!(win.value(SHEET), text);
        assert!(win.tab_stop(COPY) && win.tab_stop(END));
        // A lower one has the rows closer together, and only the lowest has text.
        for (height, drawn) in [(546, true), (545, false), (960, true)] {
            win.resize_hidden(1584, height)?;
            m.layout(&win);
            assert_eq!(win.tab_stop(SHEET), drawn, "{height}");
            assert_eq!(win.placed(PROPERTY_TEXT).is_none(), drawn, "{height}");
        }
        let found = native_modules::list(pid, started);
        let count = found.as_ref().unwrap().len();
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        assert!(m.key_with_modifiers(&win, VK_TAB, SHEET, ctrl));
        let path = std::env::current_exe().unwrap().with_extension("handles");
        let file = std::fs::File::create(&path).unwrap();
        m.show_handles(
            &win,
            Key::Process(pid, started),
            native_handles::list(pid, started),
        );
        drop(file);
        std::fs::remove_file(&path).unwrap();
        assert!(win.tab_stop(handles::LIST) && !win.tab_stop(handles::CHECK));
        win.text(
            handles::FILTER,
            &path.file_name().unwrap().to_string_lossy(),
        );
        m.event(&win, Event::Change(handles::FILTER))?;
        assert!(win.value(handles::COUNT).starts_with("1 of"));
        unsafe {
            SendMessageW(
                win.child(handles::LIST),
                WM_KEYDOWN,
                Some(WPARAM(usize::from(VK_DOWN.0))),
                None,
            );
        }
        m.event(&win, Event::Selection(handles::LIST))?;
        assert!(win.tab_stop(handles::CHECK));
        assert!(m.key_with_modifiers(&win, VK_TAB, handles::LIST, ctrl));
        m.show_modules(&win, Key::Process(pid, started), found);
        assert!(win.tab_stop(modules::LIST) && win.placed(SHEET).is_none());
        assert!(win.value(modules::COUNT).starts_with(&count.to_string()));
        win.text(modules::FILTER, "ntdll");
        m.event(&win, Event::Change(modules::FILTER))?;
        assert!(win.value(modules::COUNT).starts_with("1 of"));
        assert!(m.key(&win, VK_ESCAPE, modules::FILTER));
        assert!(win.value(modules::FILTER).is_empty() && m.properties.is_some());
        assert!(m.key(&win, VK_ESCAPE, modules::LIST));
        assert!(m.properties.is_none() && !win.tab_stop(modules::LIST));
        Ok(())
    }
}
