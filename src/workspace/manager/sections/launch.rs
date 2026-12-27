//! What starts with Windows: the programs of the sign-in with their memory now,
//! more about the chosen one, and the services that other publishers added.
use super::*;
use crate::{theme::size, workspace::chrome::Area};

/// The table of the services.
pub(in super::super) const LIST: u16 = settings::LAST;

/// The columns stand in line with those of the table above, whose last two
/// leave their place to the description. All of these start by themselves.
pub(in super::super) const COLUMNS: [Caption; 4] = [
    ("Service", "Служба"),
    ("Publisher", "Видавець"),
    ("Now", "Зараз"),
    ("Description", "Опис"),
];
const TITLE: Caption = ("Services of other publishers", "Служби інших видавців");
/// The column with the memory, in both tables.
pub(super) const NOW: usize = 2;

const HEADER: i32 = 39;
const ROW: i32 = size::ROW_STEP;
/// The heading with its own space.
const HEADING: i32 = entry::HEADING;

/// These run other programs and scripts, so nobody knows whose one runs now.
const SHARED: [&str; 14] = [
    "cmd.exe",
    "conhost.exe",
    "cscript.exe",
    "explorer.exe",
    "java.exe",
    "javaw.exe",
    "mshta.exe",
    "node.exe",
    "powershell.exe",
    "pwsh.exe",
    "python.exe",
    "pythonw.exe",
    "rundll32.exe",
    "wscript.exe",
];

/// A process with a known file, in lower case.
struct Running {
    file: String,
    pid: u32,
    memory: Option<usize>,
}

pub(in super::super) struct Found {
    running: Option<Vec<Running>>,
    services: Vec<Service>,
}

#[derive(Default)]
pub(super) struct Launch {
    page: Page,
    found: Option<Found>,
    reading: bool,
    /// The user went to the settings of Windows to switch an app. It tells
    /// nobody, so the entries are read again and again until the page is left.
    pub(super) elsewhere: bool,
    /// How many lines both tables had at the last layout.
    laid: std::cell::Cell<(usize, usize)>,
}

fn lower(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// Call from a worker.
fn find() -> Found {
    let rows = if scene::on() {
        Ok(scene::processes().rows)
    } else {
        processes::read_plain().map(|found| found.0)
    };
    let running = |p: processes::Process| {
        Some(Running {
            file: lower(p.image.as_deref()?),
            pid: p.pid,
            memory: p.working_set,
        })
    };
    let services = match read(Services, &Default::default()) {
        Ok(Data::Services(all)) => all,
        _ => Vec::new(),
    };
    let own = |s: &Service| {
        matches!(
            s.start,
            Some(services::Start::Automatic | services::Start::Delayed)
        ) && s
            .about
            .program
            .as_deref()
            .is_some_and(|p| !service::hosted(p))
    };
    Found {
        running: rows
            .ok()
            .map(|r| r.into_iter().filter_map(running).collect()),
        services: services.into_iter().filter(own).collect(),
    }
}

/// The program that an updater of the Squirrel kind opens. It stands in a
/// folder with its version beside the updater.
fn started(command: &str) -> Option<String> {
    let (_, rest) = command.split_once("--processStart")?;
    let rest = rest.trim_start_matches("AndWait");
    let name = rest.trim_start_matches([' ', '=', '"']);
    let name = name.split(['"', ' ']).next()?.to_lowercase();
    (!name.is_empty()).then_some(name)
}

fn now(win: &Window, running: Option<&Found>, belongs: impl Fn(&Running) -> bool) -> Cell {
    let Some(all) = running.and_then(|f| f.running.as_ref()) else {
        return Cell::Missing;
    };
    let own: Vec<_> = all.iter().filter(|r| belongs(r)).collect();
    if own.is_empty() {
        return Cell::Number(win.tr("Not running", "Не працює").into(), 0);
    }
    let word = win.tr("Running", "Працює");
    match own
        .iter()
        .filter_map(|r| r.memory)
        .reduce(usize::saturating_add)
    {
        Some(bytes) => {
            let memory = rows::megabytes(bytes, win.uk());
            Cell::Number(format!("{word}, {memory}"), bytes.max(1) as u64)
        }
        None => Cell::Number(word.into(), 1),
    }
}

fn entry_now(win: &Window, found: Option<&Found>, entry: &Entry) -> Cell {
    let Some(program) = &entry.program else {
        return Cell::Text(win.tr("File not found", "Файл не знайдено").into());
    };
    let file = lower(program);
    let (folder, name) = file.rsplit_once('\\').unwrap_or_default();
    if SHARED.contains(&name) {
        return Cell::Missing;
    }
    let started = started(&entry.command);
    let own = |r: &Running| {
        r.file == file
            || started.as_deref().is_some_and(|name| {
                let inside = r.file.strip_prefix(folder);
                inside
                    .and_then(|rest| rest.strip_suffix(name))
                    .is_some_and(|rest| rest.starts_with('\\') && rest.ends_with('\\'))
            })
    };
    // A service can run from the same file, and has a line of its own below.
    let services = found.map_or(&[][..], |f| &f.services);
    let service = |r: &Running| services.iter().any(|s| s.pid == Some(r.pid));
    now(win, found, |r| own(r) && !service(r))
}

/// What the table calls an entry. Its own name can be one that only its
/// publisher understands, such as "RtkAudUService".
fn title(entry: &Entry, names: &HashMap<PathBuf, String>) -> String {
    if let Some(title) = &entry.title {
        return title.clone();
    }
    let name = match entry.source {
        // It begins with the folder of the task.
        Source::UserTask | Source::MachineTask => entry.name.rsplit('\\').next(),
        _ => None,
    };
    let name = name.unwrap_or(&entry.name);
    let name = match name
        .len()
        .checked_sub(4)
        .and_then(|n| name.split_at_checked(n))
    {
        Some((name, end)) if end.eq_ignore_ascii_case(".lnk") => name,
        _ => name,
    };
    let own = entry.program.as_ref().filter(|program| {
        // The file belongs to what starts the program, not to the program.
        let file = lower(program);
        let file = file.rsplit('\\').next().unwrap_or_default();
        !SHARED.contains(&file) && started(&entry.command).is_none()
    });
    let Some(own) = own.and_then(|program| names.get(program)) else {
        return name.into();
    };
    let letters = |text: &str| -> String {
        let letters = text.chars().filter(|c| c.is_alphanumeric());
        letters.flat_map(char::to_lowercase).collect()
    };
    let spaces = |text: &str| text.matches(' ').count();
    let (short, long) = (letters(name), letters(own));
    // "AB Download Manager" and "Discord" are better than what these files say:
    // "ABDownloadManager" and "Discord - https://discord.com/".
    let better = if short == long {
        spaces(name) >= spaces(own)
    } else {
        !short.is_empty() && long.starts_with(&short)
    };
    if better { name } else { own }.into()
}

/// Windows signs drivers of others with a name of its own. Those name their
/// company in the file.
fn publisher(
    win: &Window,
    publishers: &Publishers,
    companies: &HashMap<PathBuf, String>,
    program: Option<&Path>,
) -> Option<String> {
    let name = publishers.text(win, program)?;
    let company = program.filter(|_| publishers::vouched(&name));
    let company = company.and_then(|p| companies.get(p)).cloned();
    Some(company.unwrap_or(name))
}

impl Sections {
    /// Whether the first memory of the programs is still on its way.
    pub(in super::super) fn launching(&self) -> bool {
        self.launch.reading && self.launch.found.is_none()
    }
}

impl Launch {
    pub(super) fn entries(
        &self,
        win: &Window,
        entries: Vec<Entry>,
        publishers: &Publishers,
        model: &Model,
    ) -> Vec<Line> {
        let line = |e: Entry| {
            let state = if e.enabled {
                win.tr("Enabled", "Увімкнено")
            } else {
                win.tr("Disabled", "Вимкнено")
            };
            let scope = if e.source.everyone() {
                win.tr("All users", "Усі користувачі")
            } else {
                win.tr("Current user", "Поточний користувач")
            };
            let program = e.program.as_deref();
            Line {
                key: format!("{:?}\n{}", e.source, e.name),
                cells: vec![
                    Cell::Text(title(&e, &model.names)),
                    Cell::maybe(publisher(win, publishers, &model.companies, program)),
                    entry_now(win, self.found.as_ref(), &e),
                    Cell::Text(state.into()),
                    Cell::Text(scope.into()),
                ],
                subject: Subject::Startup(e),
            }
        };
        entries.into_iter().map(line).collect()
    }

    /// The first services come all together. One after another they would push
    /// apart the rows that are there already.
    fn incomplete(&self, publishers: &Publishers) -> bool {
        let services = self.found.iter().flat_map(|f| &f.services);
        let mut programs = services.filter_map(|s| s.about.program.as_deref());
        let none = self.page.lines.is_empty() && self.page.hidden.is_empty();
        none && programs.any(|p| !publishers.knows(p))
    }

    /// Only those whose publisher is known and is not Microsoft.
    fn services(
        &self,
        win: &Window,
        publishers: &Publishers,
        companies: &HashMap<PathBuf, String>,
    ) -> Vec<Line> {
        let found = self.found.as_ref();
        let services = found.map_or(&[][..], |f| &f.services);
        let other = |s: &&Service| {
            let program = s.about.program.as_deref();
            program.is_some_and(|p| publishers.foreign(p))
        };
        let line = |s: &Service| {
            let program = s.about.program.as_deref();
            let name = match service::short(s) {
                "" => service::title(s).to_owned(),
                // Without smaller letters a second name needs brackets.
                short if controls::high_contrast() => format!("{} ({short})", service::title(s)),
                short => format!("{} {short}", service::title(s)),
            };
            Line {
                key: s.name.clone(),
                cells: vec![
                    Cell::Text(name),
                    Cell::maybe(publisher(win, publishers, companies, program)),
                    now(win, found, |r| Some(r.pid) == s.pid),
                    Cell::maybe(service::about(s)),
                ],
                subject: Subject::Service(s.clone()),
            }
        };
        services.iter().filter(other).map(line).collect()
    }
}

fn table(rows: i32) -> i32 {
    // The line of the header, and a little room below the last row.
    HEADER + 2 + ROW * rows + 4
}

/// Whether a page so wide has room for both facts on one line.
fn beside(a: &Area) -> bool {
    a.width >= 1343
}

/// The facts with the space above them.
const fn facts_high(beside: bool) -> i32 {
    size::GAP + entry::high(beside)
}

/// The height of the upper table, whether the facts have room, and the height
/// of the lower table. The lower one goes away first, then the facts.
fn share(room: i32, facts: i32, entries: i32, services: i32) -> (i32, bool, Option<i32>) {
    // The words of an empty table need some room too.
    let (facts, entries) = match entries {
        0 => (0, 4),
        n => (facts, n),
    };
    let least = table(entries.min(3));
    let left = room - facts - HEADING;
    // One line and a part of the next say that there are services at all.
    if services > 0 && left >= least + table(1) {
        let above = table(entries).min((left - table(services.min(2))).max(least));
        // Whole rows, as something follows below them.
        let above = table((above - table(0)) / ROW);
        return (above, facts > 0, Some(table(services).min(left - above)));
    }
    if facts > 0 && room - facts >= least {
        let rows = (room - facts - table(0)) / ROW;
        return (table(entries.min(rows)), true, None);
    }
    (table(entries).min(room), false, None)
}

pub(super) fn create(win: &Window) {
    win.later(LIST, make);
}

fn make(win: &Window) -> windows::core::Result<()> {
    win.list(LIST, &COLUMNS, &[])?;
    win.name_table(LIST, TITLE);
    let list = win.child(LIST);
    controls::header_height(list, HEADER as usize);
    // The arrow at the end of a row needs its own place.
    let grid = controls::Grid {
        end: 56,
        ..Startup.table().2
    };
    controls::grid(list, LIST, grid);
    Ok(())
}

impl Manager {
    pub(super) fn read_launch(&mut self) {
        let launch = &mut self.sections.launch;
        if !launch.reading {
            launch.reading = self.jobs.submit(|| Reply::Launch(find()));
        }
    }

    pub(in super::super) fn launch_read(&mut self, win: &Window, found: Found) {
        let files = found
            .services
            .iter()
            .filter_map(|s| s.about.program.clone());
        let files: Vec<_> = files.collect();
        let launch = &mut self.sections.launch;
        launch.reading = false;
        launch.found = Some(found);
        for file in files {
            self.ask_publisher(file);
        }
        self.show_launch(win);
    }

    /// New memory or a new publisher for both tables.
    pub(in super::super) fn show_launch(&mut self, win: &Window) {
        let steady = [Startup.list(), LIST].map(|id| self.pointing(id));
        let page = &mut self.sections.pages[Startup as usize];
        let lines = std::mem::take(&mut page.lines);
        let hidden = std::mem::take(&mut page.hidden);
        let keys = lines.iter().map(|l| l.key.clone());
        let above: HashMap<_, _> = keys.zip(0..).collect();
        let entries = lines.into_iter().chain(hidden).filter_map(|l| {
            let Subject::Startup(entry) = l.subject else {
                return None;
            };
            Some(entry)
        });
        let (launch, publishers) = (&self.sections.launch, &self.sections.publishers);
        let companies = &self.model.companies;
        let entries = launch.entries(win, entries.collect(), publishers, &self.model);
        let services = match launch.incomplete(publishers) {
            true => vec![],
            false => launch.services(win, publishers, companies),
        };

        let page = &mut self.sections.pages[Startup as usize];
        page.fill(entries);
        if steady[0] {
            page.before = above;
        }
        page.narrow(Startup, &self.model);
        let query = page.query.clone();
        let page = &mut self.sections.launch.page;
        if steady[1] {
            page.before = page.lines.iter().map(|l| l.key.clone()).zip(0..).collect();
        }
        page.fill(services);
        page.query = query;
        page.narrow(Startup, &self.model);
        if self.sections.shown == Some(Startup) {
            self.render_section(win, Startup);
        }
    }

    /// The same query for the table below.
    pub(super) fn narrow_launch(&mut self) {
        let query = self.sections.pages[Startup as usize].query.clone();
        let page = &mut self.sections.launch.page;
        page.query = query;
        page.narrow(Startup, &self.model);
    }

    /// Each table ends after its last line, so another number of lines moves
    /// what stands below.
    pub(super) fn fit_launch(&mut self, win: &Window) {
        let launch = &self.sections.launch;
        let lines = self.sections.pages[Startup as usize].lines.len();
        if launch.laid.get() != (lines, launch.page.lines.len()) {
            self.layout(win);
        }
    }

    /// Returns the height of the upper table.
    pub(super) fn layout_launch(&self, win: &Window, a: &Area, top: i32, widths: &[i32]) -> i32 {
        let launch = &self.sections.launch;
        let lines = self.sections.pages[Startup as usize].lines.len();
        let counts = (lines, launch.page.lines.len());
        launch.laid.set(counts);
        let (room, high) = (a.h - 46 - top, facts_high(beside(a)));
        let (height, facts, services) = share(room, high, counts.0 as i32, counts.1 as i32);
        let below = if facts { high } else { 0 } + services.map_or(0, |_| HEADING);
        if below > 0 {
            // Without the facts the canvas begins with the space of the heading.
            let gap = if facts { size::GAP } else { 0 };
            let y = top + height + gap;
            win.place(BELOW, a.x + 22, y, a.width - 43, below - gap);
        } else {
            win.hide(BELOW);
        }
        match services {
            Some(high) => {
                win.place(LIST, a.x + 1, top + height + below, a.width - 2, high);
                let last: i32 = widths[NOW + 1..].iter().sum();
                // There the words would run under the arrow.
                let arrow = if controls::high_contrast() { 28 } else { 0 };
                win.widths(LIST, &[&widths[..=NOW], &[last - arrow]].concat());
            }
            None => {
                if win.focused() == LIST {
                    win.focus(Startup.list());
                }
                win.hide(LIST);
            }
        }
        // The heading comes and goes with the table below it.
        self.show_entry(win);
        height
    }

    pub(super) fn render_launch(&self, win: &Window) {
        let page = &self.sections.launch.page;
        let row = |l: &Line| l.cells.iter().map(|c| c.shown().to_owned()).collect();
        let mark = |l: &Line| Mark {
            file: l.program(),
            icon: Some(service::ICON),
            link: Some(""),
            suffix: match &l.subject {
                Subject::Service(s) => service::short(s).into(),
                _ => String::new(),
            },
            ..Default::default()
        };
        let rows = rows::Lines {
            rows: page.lines.iter().map(row).collect(),
            marks: page.lines.iter().map(mark).collect(),
            icons: self.icons.shared(),
            several: false,
        };
        win.rows(LIST, Rc::new(rows), page.index(), false);
        controls::sorted(win.child(LIST), LIST, page.sort, page.descending);
    }

    /// What the table does not say about the chosen program.
    pub(super) fn show_entry(&self, win: &Window) {
        if win.placed(BELOW).is_none() {
            return;
        }
        let page = &self.sections.pages[Startup as usize];
        let mut facts = Vec::new();
        let chosen = page.index().map(|n| &page.lines[n]);
        if chosen.is_none() && !page.lines.is_empty() {
            let note = win.tr(
                "Choose an app to see what starts it",
                "Виберіть програму, щоб побачити, що її запускає",
            );
            facts.push(("", note.to_owned()));
        }
        if let Some(line) = chosen
            && let Subject::Startup(entry) = &line.subject
        {
            let command = win.tr("Command", "Команда");
            let mut place = entry.place();
            if line.cells[0].shown() != entry.name {
                // The table has a better name, here is the one to look for.
                place += &format!(r"\{}", entry.name);
            }
            let folder = win.tr("Startup folder", "Папка автозавантаження");
            let program = entry.program.as_ref().map(|p| p.display().to_string());
            facts = match entry.source {
                Source::UserFolder | Source::MachineFolder => vec![
                    (command, program.unwrap_or_else(|| entry.command.clone())),
                    (folder, place),
                ],
                Source::Store => vec![
                    (command, entry.command.clone()),
                    (win.tr("Package", "Пакет"), entry.place()),
                ],
                Source::UserTask | Source::MachineTask => {
                    // It has the name already.
                    let mut place = entry.place();
                    if entry.more {
                        let also = win.tr(
                            "also starts at other times",
                            "запускається не лише при вході",
                        );
                        place += &format!("   ·   {also}");
                    }
                    let task = win.tr("Scheduled task", "Заплановане завдання");
                    vec![(command, entry.command.clone()), (task, place)]
                }
                _ => vec![
                    (command, entry.command.clone()),
                    (win.tr("Registry", "Реєстр"), place),
                ],
            };
        }
        let title = win.tr(TITLE.0, TITLE.1);
        let title = win.placed(LIST).map(|_| title);
        let words = facts.iter().map(|(name, value)| match name.is_empty() {
            true => value.clone(),
            false => format!("{name}: {value}"),
        });
        let words: Vec<_> = words.chain(title.map(str::to_owned)).collect();
        let area = win.area(640);
        // Below the words of the third column.
        let column = || Startup.widths(area.width - 2)[..NOW].iter().sum::<i32>() - 12;
        let sheet = entry::Entry {
            facts,
            second: beside(&area).then(column),
            title,
        };
        foot::draw(win, BELOW, words.join("\n"), Sheet::Entry(sheet));
    }

    /// How many of the programs run now and what they take together.
    pub(super) fn launch_summary(&self, win: &Window) -> String {
        let page = &self.sections.pages[Startup as usize];
        let found = self.sections.launch.found.as_ref();
        if !page.read || found.is_none_or(|f| f.running.is_none()) {
            return String::new();
        }
        let mut programs = HashSet::new();
        let (mut on, mut all, mut bytes) = (0, 0, 0);
        for line in page.lines.iter().chain(&page.hidden) {
            all += 1;
            if let Cell::Number(_, memory @ 1..) = line.cells[NOW] {
                on += 1;
                // Two entries can start one program.
                if programs.insert(line.program()) {
                    bytes += memory;
                }
            }
        }
        if all == 0 {
            return String::new();
        }
        let memory = match bytes >> 30 {
            0 => rows::megabytes(bytes as usize, win.uk()),
            _ => performance::gigabytes(win, bytes as f64),
        };
        let mut text = if win.uk() {
            let verb = win.noun(on, ["", ""], ["працює", "працюють", "працює"]);
            format!("Зараз {verb} {on} з {all}")
        } else {
            format!("{on} of {all} running now")
        };
        if on > 0 {
            text += &format!(", {} {memory}", win.tr("using", "разом"));
        }
        text
    }

    /// The programs of both tables.
    pub(in super::super) fn startup_files(&self) -> impl Iterator<Item = PathBuf> {
        let page = &self.sections.pages[Startup as usize];
        let lines = page.lines.iter().chain(&page.hidden);
        lines.filter_map(Line::program).chain(self.launch_files())
    }

    pub(super) fn launch_files(&self) -> impl Iterator<Item = PathBuf> {
        let page = &self.sections.launch.page;
        let lines = page.lines.iter().chain(&page.hidden);
        lines.filter_map(Line::program)
    }

    pub(in super::super) fn launch_selected(&mut self, win: &Window) {
        let page = &mut self.sections.launch.page;
        let line = win.selection(LIST).and_then(|n| page.lines.get(n));
        page.selected = line.map(|l| l.key.clone());
    }

    pub(in super::super) fn launch_order(&self) -> (usize, bool) {
        let page = &self.sections.launch.page;
        (page.sort, page.descending)
    }

    pub(in super::super) fn launch_column(&mut self, win: &Window, column: usize) {
        let page = &mut self.sections.launch.page;
        let other = page.sort != column;
        page.descending = if other {
            column == NOW
        } else {
            !page.descending
        };
        page.sort = column;
        page.sort();
        self.render_launch(win);
    }

    /// A press on a line of the services.
    pub(in super::super) fn launch_pointer(&mut self, win: &Window, id: u16, msg: &MSG) -> bool {
        if id != LIST || msg.hwnd != win.child(LIST) {
            return false;
        }
        let row = win.row_at(LIST, msg.pt);
        let page = &mut self.sections.launch.page;
        let Some(line) = row.and_then(|n| page.lines.get(n)) else {
            return false;
        };
        page.selected = Some(line.key.clone());
        self.sections.led = Some(msg.time);
        self.open_service(win);
        true
    }

    /// Leads from a service of the table to the page with all of them.
    pub(in super::super) fn open_service(&mut self, win: &Window) {
        let chosen = &self.sections.launch.page;
        let Some(name) = chosen.index().map(|n| chosen.lines[n].key.clone()) else {
            return;
        };
        let page = &mut self.sections.pages[Services as usize];
        page.selected = Some(name);
        // An old search could hide it.
        page.query.clear();
        page.narrow(Services, &self.model);
        self.open_section(win, Services);
        if let Some(row) = self.sections.pages[Services as usize].index() {
            win.reveal_row(Services.list(), row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::manager::sections::tests::service;
    use new_win::native::signature::{Signature, Trust};
    use windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN;

    fn entry(name: &str, command: &str, program: Option<&str>) -> Entry {
        Entry {
            source: Source::UserRun,
            name: name.into(),
            title: None,
            command: command.into(),
            program: program.map(Into::into),
            enabled: true,
            more: false,
        }
    }

    fn found(running: &[(&str, u32, usize)], services: Vec<Service>) -> Found {
        let one = |&(file, pid, memory): &(&str, u32, usize)| Running {
            file: file.to_lowercase(),
            pid,
            memory: Some(memory << 20),
        };
        Found {
            running: Some(running.iter().map(one).collect()),
            services,
        }
    }

    #[test]
    fn both_tables_keep_a_sensible_height_and_the_lower_one_goes_first() {
        const FACTS: i32 = facts_high(false);
        let share = |room, entries, services| share(room, FACTS, entries, services);
        // Everything fits, and both tables end after their last line.
        let all = table(4) + FACTS + HEADING + table(9);
        assert_eq!(share(all, 4, 9), (table(4), true, Some(table(9))));
        assert_eq!(share(all + 300, 4, 9), (table(4), true, Some(table(9))));
        // The lower table scrolls first, then the upper one.
        let (above, facts, below) = share(all - 100, 4, 9);
        assert_eq!(
            (above, facts, below),
            (table(4), true, Some(table(9) - 100))
        );
        let (above, facts, below) = share(600, 20, 9);
        assert!(facts && above >= table(4) && below.unwrap() >= table(2));
        assert_eq!((above - table(0)) % ROW, 0, "whole lines");
        assert_eq!(above + FACTS + HEADING + below.unwrap(), 600);
        // A smaller window.
        let least = table(3) + FACTS + HEADING + table(1);
        assert_eq!(share(least, 20, 9), (table(3), true, Some(table(1))));
        let (above, _, below) = share(least + ROW, 20, 9);
        assert_eq!((above, below), (table(3), Some(table(2))));
        assert_eq!(share(least - 1, 4, 9), (table(4), true, None));
        assert_eq!(share(table(3) + FACTS - 1, 4, 9), (table(4), false, None));
        assert_eq!(share(150, 20, 9), (150, false, None));
        // Without programs there is nothing to say about one.
        assert_eq!(share(all, 0, 1), (table(4), false, Some(table(1))));
        assert_eq!(share(all, 2, 0), (table(2), true, None));
    }

    #[test]
    fn a_program_runs_when_its_own_file_does() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        const UPDATE: &str = r"C:\Apps\Chat\Update.exe";
        let all = found(
            &[
                (r"C:\Apps\Play.exe", 5, 100),
                (r"C:\Apps\Play.exe", 6, 20),
                (r"C:\Apps\Chat\app-1.2\Chat.exe", 7, 300),
                (r"C:\Windows\System32\cmd.exe", 8, 9),
                (r"C:\Apps\Sound.exe", 9, 26),
                (r"C:\Apps\Sound.exe", 10, 20),
                (r"C:\Apps\Card.exe", 11, 30),
            ],
            vec![
                service("Sound", Some(9), services::State::Running),
                service("Card", Some(11), services::State::Running),
            ],
        );
        let now = |command: &str, program: Option<&str>| {
            let cell = entry_now(&win, Some(&all), &entry("a", command, program));
            cell.shown().to_owned()
        };
        assert_eq!(now("", Some(r"c:\apps\PLAY.exe")), "Running, 120 MB");
        assert_eq!(now("", Some(r"C:\Other\Play.exe")), "Not running");
        // The service from the same file is not what this entry started.
        assert_eq!(now("", Some(r"C:\Apps\Sound.exe")), "Running, 20 MB");
        assert_eq!(now("", Some(r"C:\Apps\Card.exe")), "Not running");
        let updater = format!("\"{UPDATE}\" --processStart \"Chat.exe\" --silent");
        assert_eq!(now(&updater, Some(UPDATE)), "Running, 300 MB");
        let updater = format!("{UPDATE} --processStart Play.exe");
        assert_eq!(now(&updater, Some(UPDATE)), "Not running");
        // Another command of the system may have started this one.
        assert_eq!(now("", Some(r"C:\Windows\System32\cmd.exe")), "—");
        assert_eq!(now(r"C:\gone.exe", None), "File not found");
        let unknown = entry_now(&win, None, &entry("a", "", Some(UPDATE)));
        assert_eq!(unknown, Cell::Missing);
        for (command, name) in [
            ("a.exe --processStart=Slack.exe", Some("slack.exe")),
            ("a.exe --processStartAndWait b.exe", Some("b.exe")),
            ("a.exe --processStart", None),
            ("a.exe -x", None),
        ] {
            assert_eq!(started(command).as_deref(), name, "{command}");
        }
        Ok(())
    }

    #[test]
    fn an_entry_has_the_name_of_its_program_unless_its_own_is_better() {
        let own = |name: &str, command: &str, file: &str, own: &str| {
            let names = [(PathBuf::from(file), own.to_owned())].into();
            title(&entry(name, command, Some(file)), &names)
        };
        let named = |name: &str, says: &str| own(name, "", r"C:\a.exe", says);
        let realtek = "Realtek HD Audio Universal Service";
        assert_eq!(named("RtkAudUService", realtek), realtek);
        assert_eq!(
            named("WallpaperEngine", "Wallpaper Engine"),
            "Wallpaper Engine"
        );
        let (short, long) = ("Discord", "Discord - https://discord.com/");
        assert_eq!(named(short, long), short);
        let (short, long) = ("AB Download Manager", "ABDownloadManager");
        assert_eq!(named(short, long), short);
        // The default value of a key has no name.
        assert_eq!(named("", "Demo"), "Demo");
        // The folder of a task is no part of its name.
        let task = |says: &str| {
            let file = r"C:\a.exe";
            let mut entry = entry(r"\Demo\Demo Player", "", Some(file));
            entry.source = Source::UserTask;
            title(&entry, &[(PathBuf::from(file), says.to_owned())].into())
        };
        assert_eq!(task("DemoPlayer - https://demo.example/"), "Demo Player");
        assert_eq!(task("Realtek"), "Realtek");
        // A file in the folder, and a program that nobody has asked yet.
        assert_eq!(named("Demo.LNK", "Demo Player"), "Demo");
        let unknown = |name: &str| title(&entry(name, "", None), &HashMap::new());
        assert_eq!(
            (unknown("a.lnk"), unknown("a.bat")),
            ("a".into(), "a.bat".into())
        );
        assert_eq!(unknown("ї.ї"), "ї.ї");
        // What starts the program says nothing about it.
        let updater = "Update.exe --processStart Chat.exe";
        assert_eq!(own("Chat", updater, r"C:\Update.exe", "Updater"), "Chat");
        let host = r"C:\Windows\System32\cmd.exe";
        assert_eq!(
            own("Backup", "", host, "Windows Command Processor"),
            "Backup"
        );
    }

    #[test]
    fn the_foot_says_in_advance_that_an_entry_needs_an_administrator() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Startup);
        let own = entry("Own", r"C:\Own.exe", Some(r"C:\Own.exe"));
        let shared = Entry {
            source: Source::MachineRun,
            ..entry("RtkSvc", r"C:\rtk.exe -s", Some(r"C:\rtk.exe"))
        };
        m.section_read(&win, Startup, Ok(Data::Startup(vec![own, shared], 0)));
        assert!(win.value(DETAIL).ends_with("Changes apply at next sign-in"));
        let about = version::Description {
            name: Some("Sound of the card".into()),
            company: None,
        };
        let looks = vec![(r"C:\rtk.exe".into(), None, about)];
        m.receive(&win, Reply::Icons(looks));
        let line = &m.page(Startup).lines[1];
        assert_eq!(line.cells[0].shown(), "Sound of the card");
        let key = line.key.clone();
        m.choose_line(&win, Startup, key);
        let locked = win
            .value(DETAIL)
            .ends_with("This entry needs administrator rights");
        assert_eq!(locked, !services::allowed());
        // The name in the registry stays there to read and to search for.
        assert!(win.value(BELOW).contains(r"CurrentVersion\Run\RtkSvc"));
        win.text(SEARCH, "rtksvc");
        m.event(&win, Event::Change(SEARCH))?;
        assert_eq!(m.page(Startup).lines.len(), 1);
        Ok(())
    }

    #[test]
    fn an_app_from_a_package_is_left_to_the_settings_of_windows() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Startup);
        let app = Entry {
            source: Source::Store,
            title: Some("Demo".into()),
            enabled: false,
            ..entry(r"Demo_1234\Task", r"C:\Demo.exe", Some(r"C:\Demo.exe"))
        };
        m.section_read(&win, Startup, Ok(Data::Startup(vec![app], 0)));
        assert_eq!(m.page(Startup).lines[0].cells[0].shown(), "Demo");
        // Nobody has chosen it yet.
        assert_eq!(win.value(BELOW), "Choose an app to see what starts it");
        assert!(m.page(Startup).selected.is_none() && win.switched_off(ACTION + 1));
        m.choose_first(&win, Startup);
        assert_eq!(
            win.value(BELOW),
            "Command: C:\\Demo.exe\nPackage: Demo_1234"
        );
        // Pressing it would open them, so the test only reads its name.
        assert_eq!(win.value(ACTION + 1), "Enable…");
        let foot = win.value(DETAIL);
        assert!(foot.ends_with("Windows switches this app in its own settings"));

        // The switch of a task is one for all of its times.
        let task = Entry {
            source: Source::UserTask,
            more: true,
            ..entry(r"\Demo\Update", r"C:\Demo.exe", None)
        };
        m.section_read(&win, Startup, Ok(Data::Startup(vec![task], 0)));
        m.choose_first(&win, Startup);
        let said = "Scheduled task: \\Demo\\Update   ·   also starts at other times";
        assert!(win.value(BELOW).ends_with(said), "{}", win.value(BELOW));
        Ok(())
    }

    #[test]
    fn services_of_others_stand_below_and_lead_to_their_page() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Startup);
        let play = entry("Play", r"C:\Play.exe -x", Some(r"C:\Play.exe"));
        let gone = entry("Gone", r"C:\Gone.exe", None);
        let entries = vec![play, gone];
        m.section_read(&win, Startup, Ok(Data::Startup(entries, 0)));
        let of = |name: &str, file: &str, pid| {
            let mut service = service(name, pid, services::State::Running);
            service.start = Some(services::Start::Delayed);
            service.about.program = Some(file.into());
            service
        };
        let list = vec![
            of("Theirs", r"C:\theirs.exe", Some(9)),
            of("Driver", r"C:\driver.exe", None),
            of("Windows", r"C:\windows.exe", Some(10)),
        ];
        let running = [(r"C:\Play.exe", 5, 100), (r"C:\theirs.exe", 9, 40)];
        m.launch_read(&win, found(&running, list.clone()));
        // No service without a known publisher.
        assert!(win.placed(LIST).is_none());
        let vouched = "Microsoft Windows Hardware Compatibility Publisher";
        let file = PathBuf::from(r"C:\driver.exe");
        m.model.companies.insert(file, "Driver Ltd".into());
        for (file, name) in [
            (r"C:\theirs.exe", "Theirs Ltd"),
            (r"C:\driver.exe", vouched),
            (r"C:\windows.exe", "Microsoft Windows"),
        ] {
            // Nor before all of them are known.
            m.show_publishers(&win);
            assert!(win.placed(LIST).is_none());
            let signature = Signature {
                trust: Trust::Valid,
                publisher: Some(name.into()),
            };
            m.publisher_known(file.into(), signature);
        }
        m.show_publishers(&win);
        let shown = |m: &Manager| {
            let lines = m.sections.launch.page.lines.iter();
            let cells = lines.map(|l| [0, 1, 2].map(|n| l.cells[n].shown().to_owned()));
            cells.collect::<Vec<_>>()
        };
        assert_eq!(
            shown(&m),
            [
                ["Title Driver", "Driver Ltd", "Not running"],
                ["Title Theirs", "Theirs Ltd", "Running, 40 MB"],
            ]
        );
        assert_eq!(win.value(SUMMARY), "1 of 2 running now, using 100 MB");
        // Both tables end after their lines, one below the other.
        let [_, top, _, high] = win.placed(Startup.list()).unwrap();
        let [_, below, _, words] = win.placed(BELOW).unwrap();
        let [_, second, _, _] = win.placed(LIST).unwrap();
        assert!(top + high < below && below + words <= second && high < 200);
        assert!(win.tab_stop(LIST));
        m.choose_first(&win, Startup);
        let text = win.value(BELOW);
        assert!(text.contains(r"Command: C:\Gone.exe") && text.contains("CurrentVersion\\Run"));
        assert!(text.ends_with("Services of other publishers"));
        // A lower window has no room for the second table and its heading.
        for (height, both) in [(460, false), (960, true)] {
            win.resize_hidden(1584, height)?;
            m.layout(&win);
            assert_eq!(win.placed(LIST).is_some(), both);
            assert!(win.placed(BELOW).is_some());
            let heading = "Services of other publishers";
            assert_eq!(win.value(BELOW).ends_with(heading), both);
        }

        // The largest first, and the search looks at both tables.
        m.event(&win, Event::Column(LIST, NOW))?;
        assert_eq!(shown(&m)[0][1], "Theirs Ltd");
        win.text(SEARCH, "theirs");
        m.event(&win, Event::Change(SEARCH))?;
        assert_eq!(shown(&m).len(), 1);
        assert!(m.page(Startup).lines.is_empty() && win.tab_stop(LIST));
        win.text(SEARCH, "-x");
        m.event(&win, Event::Change(SEARCH))?;
        assert_eq!(m.page(Startup).lines.len(), 1);
        assert!(!win.tab_stop(LIST));
        win.text(SEARCH, "");
        m.event(&win, Event::Change(SEARCH))?;
        assert!(win.tab_stop(LIST));

        // The search of the other page must not hide the service.
        m.page(Services).query = "nothing".into();
        m.sections.launch.page.selected = Some("Theirs".into());
        assert!(m.key(&win, VK_RETURN, LIST));
        assert_eq!(m.sections.shown, Some(Services));
        assert_eq!(win.value(SEARCH), "");
        let more = (0..80).map(|n| of(&format!("A{n:02}"), r"C:\windows.exe", None));
        let list = more.chain(list).collect();
        m.section_read(&win, Services, Ok(Data::Services(list)));
        assert_eq!(m.page(Services).selected.as_deref(), Some("Theirs"));
        assert!(!win.tab_stop(LIST));
        // It is in sight although the list was not read before.
        let row = win.selection(Services.list()).unwrap();
        assert!(row > 60 && win.row_visible(Services.list(), row));
        Ok(())
    }

    #[test]
    fn one_press_opens_a_service_and_a_table_without_room_gives_the_focus_back() {
        let work = || {
            let mut win = Window::isolated(Surface::Manager).unwrap();
            let mut m = Manager::new(&mut win).unwrap();
            win.resize_hidden(1584, 960).unwrap();
            win.unhide();
            m.open_section(&win, Startup);
            let mut theirs = service("Theirs", None, services::State::Stopped);
            theirs.about.program = Some(r"C:\theirs.exe".into());
            m.launch_read(&win, found(&[], vec![theirs]));
            let unsigned = Signature {
                trust: Trust::Missing,
                publisher: None,
            };
            m.publisher_known(r"C:\theirs.exe".into(), unsigned);
            m.show_publishers(&win);
            win.focus(LIST);
            assert_eq!(win.focused(), LIST);
            win.resize_hidden(900, 420).unwrap();
            m.layout(&win);
            assert!(win.placed(LIST).is_none());
            assert_eq!(win.focused(), Startup.list());

            win.resize_hidden(1584, 960).unwrap();
            m.layout(&win);
            win.finish_page();
            let press = |id, time| {
                // The anchor of a menu is the bottom of the row.
                let mut pt = win.row_anchor(id, Some(0)).unwrap();
                pt.y -= win.px(6);
                MSG {
                    hwnd: win.child(id),
                    message: WM_LBUTTONDOWN,
                    pt,
                    time,
                    ..Default::default()
                }
            };
            assert!(m.filter_pointer(&win, LIST, &press(LIST, 1000)));
            assert_eq!(m.sections.shown, Some(Services));
            assert_eq!(m.page(Services).selected.as_deref(), Some("Theirs"));
            let list = vec![service("Other", None, services::State::Stopped)];
            m.section_read(&win, Services, Ok(Data::Services(list)));
            win.finish_page();
            // The second half of a double click, and a press much later.
            let id = Services.list();
            assert!(m.filter_pointer(&win, id, &press(id, 1050)));
            assert!(!m.filter_pointer(&win, id, &press(id, 9000)));
        };
        std::thread::spawn(move || crate::message::tests::unseen(work))
            .join()
            .unwrap();
    }
}
