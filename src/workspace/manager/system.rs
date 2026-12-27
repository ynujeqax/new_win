//! Which Windows this is, whether it is protected and what happened to it. The
//! devices have a page of their own. A small window shows the same as a table.
use super::{sections::Section, week, *};
use crate::{
    theme::{sign, size},
    workspace::{
        chrome::Area,
        controls::{
            Button,
            sheet::{
                Sheet,
                listing::{self, Line, Listing},
                week::{self as strips, Week},
            },
        },
    },
};
use new_win::native::{
    absence::{self, Absence},
    clock,
    failures::{self, Failure, Kind, MemoryCheck},
    installed::{self, Program},
    machine::{self, Machine},
    protection::{self, Accounts, Health, Protection},
    shell,
};
use std::time::{SystemTime, UNIX_EPOCH};

const EDITION: u16 = activity::LIST + 1;
const WINDOWS: u16 = EDITION + 1;
const PROTECTION: u16 = EDITION + 2;
const WEEK: u16 = EDITION + 3;
const FAILURES: u16 = EDITION + 4;
const PROGRAMS: u16 = EDITION + 5;
const TOOLS: u16 = EDITION + 6;
/// The first row of the list of tools.
pub(super) const TOOL: u16 = EDITION + 7;
/// What the failures can mean, below them.
const WHY: u16 = TOOL + 6;
pub(super) const LAST: u16 = WHY;
const WHY_TOOL: u16 = WHY - TOOL;
/// The check of the memory has no row of its own.
const MEMORY: u16 = WHY_TOOL + 1;
/// The room for it.
const WHY_HIGH: i32 = size::NAV + 3;
/// Below the line under the title of the page. Without a second line of words
/// it stands as far from the buttons as the edge above them.
pub(super) const TOP: i32 = 123;
/// Between two columns, and the widest one that is still easy to read across.
const GUTTER: i32 = 48;
const COLUMN: i32 = 520;
/// More would only repeat what the settings of Windows list.
const PROGRAM_LINES: usize = 24;

/// What a line of the table says, which a small window shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Entry {
    /// The heading of the lines below it.
    Title,
    /// With the colour of its value, when it tells a state.
    Fact(Option<u32>),
    /// Opens a tool of Windows, by its place among them.
    Tool(u16),
}

/// None and an empty list mark what Windows did not tell.
pub(super) struct Overview {
    pub machine: Machine,
    pub protection: Protection,
    /// When the computer was off or asleep.
    pub absences: Vec<Absence>,
    /// The log of Windows can refuse to be read.
    pub failures: Option<Vec<Failure>>,
    pub check: Option<MemoryCheck>,
    pub programs: Vec<Program>,
    /// The first and the last second that the records cover.
    pub records: (f64, f64),
}

pub(super) fn now() -> f64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0.0, |d| d.as_secs_f64())
}

pub(super) fn read() -> Overview {
    let machine = machine::read();
    let absences = absence::read().unwrap_or_default();
    // An older record belongs to the system before this one.
    let first = absence::since().unwrap_or_else(now);
    let known = machine.installed.map_or(first, |at| first.max(at as f64));
    let mut failures = failures::read().ok();
    if let Some(all) = &mut failures {
        all.retain(|f| machine.installed.is_none_or(|at| f.at >= at as f64));
    }
    Overview {
        machine,
        protection: protection::read(),
        absences,
        failures,
        check: failures::memory_check(),
        programs: installed::latest(PROGRAM_LINES),
        records: (known, now()),
    }
}

pub(super) fn create(win: &mut Window) -> Result<()> {
    for id in EDITION..=TOOLS {
        win.canvas(id)?;
        // Only words, no command.
        win.enable(id, false);
    }
    for id in TOOL..=LAST {
        win.button(id, "")?;
    }
    Ok(())
}

fn length(win: &Window, seconds: u64) -> String {
    let minutes = seconds / 60;
    let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    let (hour, minute) = (win.tr("h", "год"), win.tr("min", "хв"));
    if days > 0 {
        let noun = win.noun(days, ["day", "days"], ["день", "дні", "днів"]);
        return format!("{days}\u{a0}{noun} {hours}\u{a0}{hour}");
    }
    if hours > 0 {
        return format!("{hours}\u{a0}{hour} {minutes}\u{a0}{minute}");
    }
    format!("{minutes}\u{a0}{minute}")
}

/// Moments of the last month need no year.
pub(super) fn moment(win: &Window, at: f64) -> String {
    clock::span(at as u64, at as u64, win.uk(), false).unwrap_or_else(|| "—".into())
}

fn plain(name: &'static str, value: Option<String>) -> Option<Line> {
    Some(Line {
        name: name.into(),
        value: value?,
        mark: None,
        tone: None,
    })
}

/// The names that a search for the reason needs.
fn screen_name(code: u32) -> Option<&'static str> {
    Some(match code {
        0x0a => "IRQL_NOT_LESS_OR_EQUAL",
        0x1a => "MEMORY_MANAGEMENT",
        0x1e => "KMODE_EXCEPTION_NOT_HANDLED",
        0x3b => "SYSTEM_SERVICE_EXCEPTION",
        0x50 => "PAGE_FAULT_IN_NONPAGED_AREA",
        0x7e => "SYSTEM_THREAD_EXCEPTION_NOT_HANDLED",
        0x9f => "DRIVER_POWER_STATE_FAILURE",
        0xd1 => "DRIVER_IRQL_NOT_LESS_OR_EQUAL",
        0xef => "CRITICAL_PROCESS_DIED",
        0x116 => "VIDEO_TDR_FAILURE",
        0x124 => "WHEA_UNCORRECTABLE_ERROR",
        0x133 => "DPC_WATCHDOG_VIOLATION",
        0x139 => "KERNEL_SECURITY_CHECK_FAILURE",
        _ => return None,
    })
}

impl Overview {
    fn edition(&self) -> String {
        let name = self.machine.windows.clone();
        name.unwrap_or_else(|| "Windows".into())
    }

    fn version(&self, win: &Window) -> Option<String> {
        let version = self.machine.version.as_ref()?;
        let Some((name, build)) = version.split_once(" (") else {
            return Some(version.clone());
        };
        Some(format!(
            "{} {name}, {} {}",
            win.tr("Version", "Версія"),
            win.tr("OS build", "збірка"),
            build.trim_end_matches(')')
        ))
    }

    fn windows(&self, win: &Window) -> Listing {
        let m = &self.machine;
        let day = |at: u64| {
            let text = clock::moment(at, win.uk())?;
            Some(text.rsplit_once(", ")?.0.to_owned())
        };
        let started = (now() - m.uptime.as_secs_f64()).max(0.0);
        let switch = |on| {
            win.tr(
                ["Off", "On"][on as usize],
                ["Вимкнено", "Увімкнено"][on as usize],
            )
        };
        let kind = m.architecture.as_ref().map(|a| match a.as_str() {
            "x64" | "ARM64" => format!("{}, {a}", win.tr("64-bit", "64-розрядна")),
            _ => a.clone(),
        });
        let lines = [
            plain(
                win.tr("Installed", "Встановлено"),
                m.installed.and_then(day),
            ),
            plain(
                win.tr("Last start", "Останній запуск"),
                Some(moment(win, started)),
            ),
            plain(
                win.tr("Running for", "Працює без перезапуску"),
                Some(length(win, m.uptime.as_secs())),
            ),
            plain(
                win.tr("Fast startup", "Швидкий запуск"),
                m.fast_startup.map(|on| switch(on).into()),
            ),
            plain(win.tr("Power plan", "План живлення"), m.power_plan.clone()),
            plain(win.tr("System type", "Тип системи"), kind),
            plain(win.tr("Windows folder", "Папка Windows"), m.folder.clone()),
        ];
        Listing {
            title: "Windows",
            lines: lines.into_iter().flatten().collect(),
            names: false,
            empty: "",
        }
    }

    fn protection(&self, win: &Window) -> Listing {
        let p = &self.protection;
        let on = || (win.tr("On", "Увімкнено"), Some(sign::GOOD));
        let off = || (win.tr("Off", "Вимкнено"), Some(sign::WARNING));
        let switch = |state: bool| if state { on() } else { off() };
        let health = |state: Health| match state {
            Health::Good => on(),
            Health::Unwatched => (
                win.tr("No data from Windows", "Windows не має даних"),
                Some(sign::WARNING),
            ),
            Health::Poor => (
                win.tr("Needs attention", "Потребує уваги"),
                Some(sign::WARNING),
            ),
            Health::Snoozed => (win.tr("Paused", "Призупинено"), Some(sign::WARNING)),
        };
        let chip = |version: u8| match version {
            0 => (win.tr("Missing", "Немає"), Some(sign::WARNING)),
            1 => ("1.2", Some(sign::WARNING)),
            _ => ("2.0", Some(sign::GOOD)),
        };
        let accounts = |state: Accounts| match state {
            Accounts::Asks => on(),
            Accounts::Silent => (win.tr("Never asks", "Не запитує"), Some(sign::WARNING)),
            Accounts::Off => off(),
        };
        // Only an old update needs its year.
        let day = |at: u64| {
            let date = clock::date(at)?;
            let old = now() - at as f64 > 300.0 * 86_400.0;
            Some(match old {
                true => clock::full_date(date, win.uk()),
                false => clock::short_date(date, win.uk()),
            })
        };
        let updated = match p.updates.restart {
            true => Some((
                win.tr("Restart needed", "Потрібен перезапуск").to_owned(),
                Some(sign::WARNING),
            )),
            false => p.updates.last.and_then(day).map(|day| (day, None)),
        };
        let all = [
            (win.tr("Antivirus", "Антивірус"), p.antivirus.map(health)),
            (win.tr("Firewall", "Брандмауер"), p.firewall.map(health)),
            (
                win.tr("User Account Control", "Контроль облікових записів"),
                p.accounts.map(accounts),
            ),
            (
                win.tr("Secure Boot", "Безпечне завантаження"),
                p.secure_boot.map(switch),
            ),
            (
                win.tr("Security chip (TPM)", "Модуль безпеки TPM"),
                p.chip.map(chip),
            ),
            (
                win.tr("Memory integrity", "Цілісність пам’яті"),
                p.memory.map(switch),
            ),
        ];
        let all = all.map(|(name, state)| (name, state.map(|(value, tone)| (value.into(), tone))));
        let last = (win.tr("Last update", "Останнє оновлення"), updated);
        let lines = all.into_iter().chain([last]).filter_map(|(name, state)| {
            let (value, tone) = state?;
            Some(Line {
                name: name.into(),
                value,
                mark: None,
                tone,
            })
        });
        Listing {
            title: win.tr("Protection", "Захист"),
            lines: lines.collect(),
            names: false,
            empty: "",
        }
    }

    fn failed(&self) -> bool {
        self.failures.as_ref().is_some_and(|f| !f.is_empty())
    }

    /// The latest first. A program that failed several times has one line.
    fn failures(&self, win: &Window, most: usize, narrow: bool) -> Listing {
        let mut lines: Vec<Line> = Vec::new();
        let all = self.failures.as_deref().unwrap_or_default();
        let mut found: Vec<&Failure> = Vec::new();
        for failure in all.iter().rev() {
            if failure.stops() || found.iter().all(|f| f.kind != failure.kind) {
                found.push(failure);
            }
        }
        // Without room for all, a failure of Windows matters more, and the last
        // line counts the others.
        let more = match found.len() {
            all if all > most => all + 1 - most.max(1),
            _ => 0,
        };
        found.sort_by_key(|f| !f.stops());
        found.truncate(found.len() - more);
        found.sort_by(|a, b| b.at.total_cmp(&a.at));
        for failure in found {
            let count = match failure.stops() {
                true => 1,
                false => all.iter().filter(|f| f.kind == failure.kind).count() as u64,
            };
            let (mut name, mark) = match &failure.kind {
                Kind::BlueScreen(code) => {
                    let title = win.tr("Blue screen", "Синій екран");
                    let mut text = format!("{title} 0x{code:X}");
                    if let Some(name) = screen_name(*code).filter(|_| !narrow) {
                        text += &format!(", {name}");
                    }
                    (text, ('\u{e783}', sign::DANGER))
                }
                Kind::Stopped if narrow => (
                    win.tr("Unexpected shutdown", "Неочікуване вимкнення")
                        .into(),
                    ('\u{e783}', sign::DANGER),
                ),
                Kind::Stopped => (
                    win.tr(
                        "The PC turned off without shutting down",
                        "ПК вимкнувся без завершення роботи",
                    )
                    .into(),
                    ('\u{e783}', sign::DANGER),
                ),
                // How often it was stands after it and must not be cut.
                Kind::Crash(program) if narrow && win.uk() => {
                    (format!("{program}: збій"), ('\u{e7ba}', sign::WARNING))
                }
                Kind::Crash(program) => (
                    format!("{program} {}", win.tr("crashed", "аварійно закрилася")),
                    ('\u{e7ba}', sign::WARNING),
                ),
                Kind::Hang(program) => (
                    format!("{program} {}", win.tr("froze", "зависла")),
                    ('\u{e7ba}', sign::WARNING),
                ),
            };
            if count > 1 {
                let times = win.noun(count, ["time", "times"], ["раз", "рази", "разів"]);
                name += &format!(", {count}\u{a0}{times}");
            }
            lines.push(Line {
                name,
                value: moment(win, failure.at),
                mark: Some(mark),
                tone: None,
            });
        }
        if more > 0 {
            lines.push(Line {
                name: match win.uk() {
                    true => format!("Ще {more} у «Перегляді подій»"),
                    false => format!("{more} more in Event Viewer"),
                },
                value: String::new(),
                mark: None,
                tone: None,
            });
        }
        Listing {
            title: win.tr("Failures in 30 days", "Збої за 30 днів"),
            lines,
            names: true,
            empty: match self.failures {
                Some(_) => win.tr(
                    "Windows and programs worked without failures",
                    "Windows і програми працювали без збоїв",
                ),
                None => win.tr(
                    "Windows did not let the log of failures be read",
                    "Windows не дала прочитати журнал збоїв",
                ),
            },
        }
    }

    fn programs(&self, win: &Window, most: usize) -> Listing {
        let lines = self.programs.iter().take(most).map(|p| Line {
            name: p.name.clone(),
            value: clock::short_date(p.on, win.uk()),
            mark: None,
            tone: None,
        });
        Listing {
            title: win.tr("Recently installed", "Нещодавно встановлено"),
            lines: lines.collect(),
            names: true,
            empty: win.tr("The list of programs is empty", "Список програм порожній"),
        }
    }

    fn week(&self, win: &Window, count: i16) -> Week {
        let now = self.records.1;
        let dates = week::dates(now as u64, count);
        let failures = self.failures.as_deref().unwrap_or_default();
        let days = week::days(&dates, self.records, &self.absences, failures);
        let title = match count {
            7 => win.tr("Last 7 days", "Останні 7 днів"),
            14 => win.tr("Last 14 days", "Останні 14 днів"),
            _ => win.tr("Last days", "Останні дні"),
        };
        Week {
            title,
            names: [
                win.tr("On", "Працює"),
                win.tr("Asleep", "Сон"),
                win.tr("Failure", "Збій"),
            ],
            days: days
                .into_iter()
                .map(|day| strips::Day {
                    name: clock::weekday_date(day.date, win.uk()),
                    time: match day.on {
                        // The last second of the day belongs to it as well.
                        Some(on) if on + 60 > 86_400 => format!("24\u{a0}{}", win.tr("h", "год")),
                        Some(on) => length(win, on),
                        None => win.tr("no records", "немає записів").into(),
                    },
                    spans: day.spans,
                    failures: day.failures,
                })
                .collect(),
        }
    }

    /// Everything that the page shows, for the table and for copying, in the
    /// order of the drawn page.
    pub(super) fn lines(&self, win: &Window) -> Vec<(String, String, Entry)> {
        let mut windows = self.windows(win);
        let version = self.machine.version.clone();
        let first = [
            plain(win.tr("Edition", "Випуск"), Some(self.edition())),
            plain(win.tr("Version", "Версія"), version),
        ];
        windows.lines.splice(0..0, first.into_iter().flatten());
        let heading = |title: &str| (title.to_owned(), String::new(), Entry::Title);
        let said = |part: Listing| {
            let none = part.lines.is_empty();
            let none = none.then(|| (part.empty.into(), String::new(), Entry::Fact(None)));
            let facts = part.lines.into_iter();
            let facts = facts.map(|line| (line.name, line.value, Entry::Fact(line.tone)));
            [heading(part.title)].into_iter().chain(none).chain(facts)
        };
        let tools = (0..).zip(tools(win));
        let tools = tools.map(|(n, (_, name))| (name.into(), String::new(), Entry::Tool(n)));
        let why = self.failed().then(|| {
            let name = why(win).into();
            (name, String::new(), Entry::Tool(WHY_TOOL))
        });
        said(windows)
            .chain(said(self.protection(win)))
            .chain([heading(tools_title(win))])
            .chain(tools)
            .chain(said(self.failures(win, usize::MAX, false)))
            .chain(why)
            .chain(said(self.programs(win, PROGRAM_LINES)))
            .collect()
    }
}

fn draw(win: &Window, id: u16, text: &str, sheet: Sheet) {
    let button = Button {
        label: text.lines().next().unwrap_or_default().into(),
        sheet: Some(Rc::new(sheet)),
        ..Default::default()
    };
    win.draw_button(id, text, button);
}

fn tools_title(win: &Window) -> &'static str {
    win.tr("Windows tools", "Засоби Windows")
}

fn why(win: &Window) -> &'static str {
    win.tr("What this can mean", "Що це може означати")
}

/// Where Windows shows and changes what the page tells about.
fn tools(win: &Window) -> [(char, &'static str); 6] {
    [
        ('\u{ea18}', win.tr("Windows Security", "Безпека Windows")),
        ('\u{e895}', win.tr("Windows Update", "Оновлення Windows")),
        (
            '\u{e71d}',
            win.tr("Installed apps", "Інстальовані програми"),
        ),
        ('\u{e964}', win.tr("Device Manager", "Диспетчер пристроїв")),
        ('\u{eda2}', win.tr("Disk Management", "Керування дисками")),
        ('\u{e81c}', win.tr("Event Viewer", "Перегляд подій")),
    ]
}

impl Manager {
    fn drawn_system(&self, a: &Area) -> Option<&Overview> {
        let overview = self.sections.system.as_ref()?;
        (a.width >= 900 && a.h >= 640).then_some(overview)
    }

    /// What takes the focus when a page opens.
    pub(super) fn section_content(&self, win: &Window, section: Section) -> u16 {
        if section == Section::System && self.drawn_system(&win.area(640)).is_some() {
            TOOL
        } else {
            // On the settings page this is its first line.
            section.list()
        }
    }

    /// False leaves the page to the table.
    pub(super) fn layout_system(&self, win: &Window, a: &Area) -> bool {
        let Some(overview) = self.drawn_system(a) else {
            return false;
        };
        // In line with the title of the page and with the end of its buttons.
        let (left, bottom) = (a.x + 22, a.h - 46 - size::GAP);
        let width = a.width - 43;
        let gutter = if width < 1100 { 32 } else { GUTTER };
        let columns = ((width + gutter) / (COLUMN + gutter)).clamp(3, 4);
        let column = ((width + gutter) / columns - gutter).min(COLUMN + 60);
        let x = |n: i32| left + n * (column + gutter);
        // The columns from the first one up to this one.
        let wide = |n: i32| n * (column + gutter) - gutter;

        // A low window has the version beside the name.
        let low = a.h < 860;
        let edition = overview.edition();
        let version = overview.version(win).unwrap_or_default();
        let text = format!("{edition}\r\n{version}");
        let (gap, high) = if low { (12, 34) } else { (22, 62) };
        draw(win, EDITION, &text, Sheet::Edition(version));
        win.place(EDITION, left, TOP + gap, width, high);

        let part = |id, (x, y, w, h): (i32, i32, i32, i32), part: Listing| {
            draw(win, id, &part.words(), Sheet::Listing(part));
            win.place(id, x, y, w, h);
        };
        let top = TOP + gap + high + if low { 22 } else { 30 };
        let facts = listing::height(7);
        part(WINDOWS, (x(0), top, column, facts), overview.windows(win));
        part(
            PROTECTION,
            (x(1), top, column, facts),
            overview.protection(win),
        );
        draw(win, TOOLS, tools_title(win), Sheet::Title);
        win.place(TOOLS, x(2) - 2, top, column, 32);
        for (n, (mark, name)) in (0..).zip(tools(win)) {
            let id = TOOL + n;
            draw(win, id, name, Sheet::Action(mark));
            // The mark stands in line with the heading, its light goes beyond.
            let y = top + listing::HEAD - 3 + i32::from(n) * size::NAV;
            win.place(id, x(2) - 10, y, column.min(300), size::NAV);
        }

        let next = top + facts + if low { 22 } else { size::SECTION };
        // A high window has two weeks, unless nothing is known of the first one.
        let known = (overview.records.1 - overview.records.0) / 86_400.0;
        let room = (bottom - next - strips::height(0)) / strips::STEP;
        let days = room
            .min(if room >= 22 && known > 13.0 { 14 } else { 7 })
            .max(0);
        let week = overview.week(win, days as i16);
        let mut text = week.title.to_owned();
        for day in &week.days {
            text += &format!("\r\n{}: {}", day.name, day.time);
            if !day.failures.is_empty() {
                text += &format!(", {}: {}", week.names[2], day.failures.len());
            }
        }
        let spanned = if columns == 4 { 3 } else { 2 };
        draw(win, WEEK, &text, Sheet::Week(week));
        win.place(WEEK, left, next, wide(spanned), strips::height(days));

        let lines = |high: i32| ((high - listing::HEAD) / listing::STEP).max(0) as usize;
        let fits = |from: i32| lines(bottom - from);
        // The way to the reasons needs room below the failures.
        let explained = |from: i32| match overview.failed() {
            true => lines(bottom - from - WHY_HIGH),
            false => fits(from),
        };
        let show_why = |x: i32, y: i32| {
            draw(win, WHY, why(win), Sheet::Action('\u{e946}'));
            win.place(WHY, x - 10, y + 3, column.min(300), size::NAV);
        };
        // The new programs stand in the last column, the failures below the week
        // or, where there is no room, in the place of the programs.
        let below = next + strips::height(days) + size::SECTION;
        let end = columns - 1;
        let start = if columns == 4 { top } else { next };
        let most = fits(start).min(PROGRAM_LINES);
        let column_part = |id, listing: Listing| {
            let high = listing::height(listing.lines.len());
            part(id, (x(end), start, column, high), listing);
        };
        // One line of several would only count the others.
        let all = overview.failures(win, usize::MAX, false).lines.len();
        let mut reasons = None;
        if explained(below) >= all.clamp(1, 2) {
            let failures = overview.failures(win, explained(below), false);
            let high = listing::height(failures.lines.len());
            reasons = Some((left, below + high));
            part(FAILURES, (left, below, wide(spanned), high), failures);
            column_part(PROGRAMS, overview.programs(win, most));
        } else if overview.failures.as_ref().is_none_or(|f| !f.is_empty()) {
            let room = explained(start);
            let most = if room > 0 { most.min(room) } else { most };
            let failures = overview.failures(win, most, column < 440);
            let high = listing::height(failures.lines.len());
            reasons = (room > 0).then_some((x(end), start + high));
            column_part(FAILURES, failures);
            win.hide(PROGRAMS);
        } else {
            column_part(PROGRAMS, overview.programs(win, most));
            win.hide(FAILURES);
        }
        match reasons.filter(|_| overview.failed()) {
            Some((x, y)) => show_why(x, y),
            None => {
                if win.focused() == WHY {
                    win.focus(TOOL);
                }
                win.hide(WHY);
            }
        }
        true
    }

    /// The uptime goes on while the page is open. The rest does not change.
    pub(super) fn tick_system(&mut self, win: &Window) {
        let Some(overview) = &mut self.sections.system else {
            return;
        };
        if scene::on() {
            return;
        }
        let before = overview.machine.uptime.as_secs() / 60;
        overview.machine.uptime = machine::uptime();
        overview.records.1 = now();
        if before != overview.machine.uptime.as_secs() / 60 {
            self.show_system(win);
        }
    }

    /// The memory is only checked after the question of Windows about the
    /// restart.
    fn explain_failures(&self, win: &Window) {
        let Some(overview) = &self.sections.system else {
            return;
        };
        let failures = overview.failures.as_deref().unwrap_or_default();
        let Some(meaning) = causes::meaning(win, failures, overview.check) else {
            return;
        };
        let check = win.tr("Check the memory…", "Перевірити пам’ять…");
        let agreed = win.explain(
            (why(win), &meaning.body, &meaning.note),
            meaning.memory.then_some(check),
        );
        if agreed {
            self.system_tool(win, MEMORY);
        }
    }

    pub(super) fn system_tool(&self, win: &Window, tool: u16) {
        let opened = match tool {
            WHY_TOOL => return self.explain_failures(win),
            MEMORY => shell::run_tool(shell::Tool::Memory),
            0 => shell::open_page(shell::Page::Security),
            1 => shell::open_page(shell::Page::Updates),
            2 => shell::open_page(shell::Page::Programs),
            3 => shell::run_tool(shell::Tool::Devices),
            4 => shell::run_tool(shell::Tool::Disks),
            _ => shell::run_tool(shell::Tool::Events),
        };
        if !opened {
            win.error(win.tr(
                "Windows could not open this tool.",
                "Windows не вдалося відкрити цей засіб.",
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overview() -> Overview {
        let failure = |kind, at| Failure {
            kind,
            at,
            until: None,
        };
        let crash = || Kind::Crash("a.exe".into());
        Overview {
            machine: machine::read(),
            protection: Protection::default(),
            absences: Vec::new(),
            check: None,
            failures: Some(vec![
                failure(crash(), 1_798_000_000.0),
                failure(Kind::BlueScreen(0x3b), 1_798_010_000.0),
                failure(crash(), 1_798_020_000.0),
                failure(Kind::Hang("a.exe".into()), 1_798_030_000.0),
            ]),
            programs: Vec::new(),
            records: (1_797_900_000.0, 1_798_040_000.0),
        }
    }

    #[test]
    fn a_program_that_failed_twice_has_one_line_with_the_last_time() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let listing = overview().failures(&win, 9, false);
        let names: Vec<_> = listing.lines.iter().map(|l| l.name.as_str()).collect();
        let screen = "Blue screen 0x3B, SYSTEM_SERVICE_EXCEPTION";
        assert_eq!(
            names,
            ["a.exe froze", "a.exe crashed, 2\u{a0}times", screen]
        );
        assert_eq!(listing.lines[1].value, moment(&win, 1_798_020_000.0));
        let short = overview().failures(&win, 2, true).lines;
        let names: Vec<_> = short.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Blue screen 0x3B", "2 more in Event Viewer"]);
        // Only what has no line is counted.
        assert_eq!(overview().failures(&win, 3, true).lines.len(), 3);
        Ok(())
    }

    #[test]
    fn a_log_that_was_not_read_is_no_month_without_failures() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let mut none = overview();
        none.failures = Some(Vec::new());
        let calm = none.failures(&win, 9, false).empty;
        none.failures = None;
        let refused = none.failures(&win, 9, false).empty;
        assert_ne!(refused, calm);
        let lines = none.lines(&win);
        assert!(lines.iter().any(|l| l.0 == refused));
        Ok(())
    }

    #[test]
    fn a_small_window_has_every_part_under_its_heading() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let mut all = overview();
        all.protection.memory = Some(false);
        all.protection.updates.restart = true;
        all.programs = vec![Program {
            name: "Git".into(),
            on: clock::date(1_798_000_000).unwrap(),
        }];
        let lines = all.lines(&win);
        let of = |wanted| lines.iter().filter(move |l| l.2 == wanted);
        let titles: Vec<_> = of(Entry::Title).map(|l| l.0.as_str()).collect();
        let parts = [
            "Windows",
            "Protection",
            "Windows tools",
            "Failures in 30 days",
            "Recently installed",
        ];
        assert_eq!(titles, parts);
        let amber: Vec<_> = of(Entry::Fact(Some(sign::WARNING)))
            .map(|l| (l.0.as_str(), l.1.as_str()))
            .collect();
        let expected = [
            ("Memory integrity", "Off"),
            ("Last update", "Restart needed"),
        ];
        assert_eq!(amber, expected);
        assert_eq!(lines.last().unwrap().0, "Git");
        assert_eq!(of(Entry::Tool(5)).next().unwrap().0, "Event Viewer");
        assert_eq!(of(Entry::Tool(WHY_TOOL)).count(), 1);
        all.failures = Some(Vec::new());
        assert!(all.lines(&win).iter().all(|l| l.2 != Entry::Tool(WHY_TOOL)));
        Ok(())
    }

    #[test]
    fn an_old_update_has_its_year() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let mut all = overview();
        let mut last = |days: f64| {
            all.protection.updates.last = Some((now() - days * 86_400.0) as u64);
            let line = all.protection(&win).lines.pop().unwrap();
            assert_eq!((&*line.name, line.tone), ("Last update", None));
            line.value.split(' ').count()
        };
        assert_eq!((last(3.0), last(400.0)), (2, 3));
        Ok(())
    }

    #[test]
    fn a_large_window_draws_the_system_and_a_small_one_lists_it() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        for (size, drawn) in [
            ((2560, 1392), true),
            ((1580, 960), true),
            ((1240, 760), true),
            ((700, 700), false),
        ] {
            win.resize_hidden(size.0, size.1)?;
            m.open_section(&win, Section::System);
            m.section_read(
                &win,
                Section::System,
                Ok(sections::Data::System(Box::new(overview()))),
            );
            for id in [EDITION, WINDOWS, PROTECTION, WEEK, FAILURES, TOOL, LAST] {
                assert_eq!(win.placed(id).is_some(), drawn, "{size:?} {id}");
            }
            assert_eq!(win.tab_stop(TOOL), drawn);
            assert_eq!(win.tab_stop(Section::System.list()), !drawn);
            assert!(!drawn || win.value(FAILURES).contains("Blue screen 0x3B"));
            assert!(!drawn || win.value(EDITION).contains("Windows"));
        }
        // Nothing has to be explained after a month without failures.
        win.resize_hidden(1580, 960)?;
        m.open_section(&win, Section::System);
        let mut calm = overview();
        calm.failures = Some(Vec::new());
        let calm = sections::Data::System(Box::new(calm));
        m.section_read(&win, Section::System, Ok(calm));
        assert!(win.placed(WHY).is_none() && win.placed(PROGRAMS).is_some());
        Ok(())
    }
}
