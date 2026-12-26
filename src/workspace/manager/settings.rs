//! Settings of Task Manager: how often it refreshes, what the history keeps and
//! for how long, and whether it goes on after the window closes. Only what
//! really works is here. A load shown on the bar does not feed the history.
use super::{sections::Section, *};
use crate::popup;
use crate::surface::Surface as Pixels;
use crate::theme::size;
use crate::workspace::{
    bar::paint::{Mark, brand},
    chrome::Area,
    controls::{
        self, Button,
        sheet::{
            Sheet,
            listing::{self, Line, Listing},
            setting::{EDGE, End, Setting},
        },
    },
    window::Menu,
};
use new_win::{
    native::{clock, shell, tasks, tray::Own},
    tracking::{Background, DAYS, INTERVALS, PAGES, Store, Tracking},
    usage,
};
use std::time::Duration;
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, GetWindowRect, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SetWindowPos, WINDOW_EX_STYLE, WS_EX_TOPMOST,
};

const REFRESHING: u16 = sections::TABLES_END;
pub(super) const RECORDING: u16 = system::LAST + 1;
const KEEPING: u16 = RECORDING + 1;
pub(super) const PROGRAMS: u16 = RECORDING + 2;
pub(super) const CLEAR: u16 = RECORDING + 3;
/// At the foot of every page that has a related one.
pub(super) const LINK: u16 = RECORDING + 4;
/// What the history takes on the disk, and since when.
const STORED: u16 = RECORDING + 5;
const BACKGROUND: u16 = RECORDING + 6;
const ICON: u16 = RECORDING + 7;
/// At the foot of every page that shows a history which was not saved.
pub(super) const RETRY: u16 = RECORDING + 8;
/// Below the table of a page: a remark, or more about the chosen line.
pub(super) const BELOW: u16 = RECORDING + 9;
const PAGE: u16 = RECORDING + 10;
const TOP: u16 = RECORDING + 11;
const KEYS: u16 = RECORDING + 12;
/// The headings of the two groups of lines.
const GROUPS: [u16; 2] = [RECORDING + 13, RECORDING + 14];
/// The second table of Startup has the next number.
pub(super) const LAST: u16 = RECORDING + 15;
/// The window comes first, the history after it.
const ROWS: [[u16; 4]; 2] = [
    [REFRESHING, PAGE, TOP, ICON],
    [RECORDING, PROGRAMS, BACKGROUND, KEEPING],
];
const EXPIRE: Duration = Duration::from_secs(300);
/// A heading, and the space between the two groups.
const HEAD: i32 = 38;
const GAP: i32 = 24;

/// What goes on with the processor and the graphics card on the taskbar.
fn widgets_note(win: &Window, shown: (bool, bool)) -> &'static str {
    match shown {
        (false, false) => win.tr(
            "Nothing is recorded after closing: no widget is on",
            "Після закриття запису не буде: показники вимкнено",
        ),
        (true, false) => win.tr(
            "Only the CPU is recorded after this window closes",
            "Після закриття вікна пишеться лише процесор",
        ),
        (false, true) => win.tr(
            "Only the GPU is recorded after this window closes",
            "Після закриття вікна пишеться лише відеокарта",
        ),
        (true, true) => win.tr(
            "Only CPU and GPU are recorded after this window closes",
            "Після закриття пишуться лише процесор і відеокарта",
        ),
    }
}

/// The height of a line when both groups have a heading.
fn step(a: &Area) -> i32 {
    (a.h - 46 - 158 - 2 * HEAD - GAP - 6) / ROWS.as_flattened().len() as i32
}

/// Low lines need the room of the headings.
fn headed(a: &Area) -> bool {
    step(a) >= 46
}

pub(super) struct Settings {
    /// Missing in tests and when the folder is not known.
    store: Option<Store>,
    pub(super) data: Tracking,
    /// The file could not be read. The next change replaces it.
    error: Option<String>,
    pub(super) news: super::update::News,
    ticks: u64,
    /// Unix time of the last reading of the open page.
    read: u64,
    expired: Instant,
    /// The icon in the notification area. It goes together with this window.
    icon: Option<Own>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            store: None,
            data: Tracking::default(),
            error: None,
            news: Default::default(),
            ticks: 0,
            read: 0,
            expired: Instant::now(),
            icon: None,
        }
    }
}

pub(super) fn create(win: &mut Window) -> Result<()> {
    let rows = ROWS.into_iter().flatten();
    for id in rows.chain([CLEAR]) {
        win.button(id, "")?;
    }
    for id in GROUPS.into_iter().chain([STORED, KEYS, BELOW]) {
        win.canvas(id)?;
        // Only words, no command.
        win.enable(id, false);
    }
    Ok(())
}

/// The pages in the order of the menu. The first one is the list of processes.
fn page_name(win: &Window, page: u64) -> &'static str {
    match page
        .checked_sub(1)
        .and_then(|n| Section::ALL.get(n as usize))
    {
        Some(section) => section.name(win),
        None => win.tr("Processes", "Процеси"),
    }
}

fn interval(win: &Window, seconds: u64) -> String {
    if seconds == 0 {
        return win.tr("Pause", "Пауза").into();
    }
    let noun = win.noun(
        seconds,
        ["second", "seconds"],
        ["секунда", "секунди", "секунд"],
    );
    format!("{seconds} {noun}")
}

fn background(win: &Window, choice: Background) -> &'static str {
    match choice {
        Background::Adaptive => win.tr("Adaptive", "Адаптивно"),
        Background::Widgets => win.tr("Taskbar widgets", "Показники панелі"),
        Background::Off => win.tr("Off", "Вимкнено"),
    }
}

pub(super) fn term(win: &Window, days: u64) -> String {
    if days == 1 {
        return win.tr("24 hours", "24 години").into();
    }
    format!(
        "{days} {}",
        win.noun(days, ["day", "days"], ["день", "дні", "днів"])
    )
}

const KEYS_SHOWN: usize = 8;

/// What works without the mouse and stands nowhere else.
fn keys(win: &Window) -> Listing {
    let all: [(&str, &str); KEYS_SHOWN] = [
        (win.tr("Refresh now", "Оновити зараз"), "F5"),
        (
            win.tr("Pause the processes", "Зупинити список процесів"),
            win.tr("Hold Ctrl", "Тримати Ctrl"),
        ),
        (win.tr("End the chosen task", "Завершити вибране"), "Delete"),
        (win.tr("Properties", "Властивості"), "Alt+Enter"),
        (win.tr("Sort the list", "Сортувати список"), "Ctrl+Shift+S"),
        (win.tr("Next page", "Наступна сторінка"), "Ctrl+Tab"),
        (
            win.tr("Previous page", "Попередня сторінка"),
            "Ctrl+Shift+Tab",
        ),
        (
            win.tr("Next part of the window", "Наступна частина вікна"),
            "F6",
        ),
    ];
    let line = |(name, keys): (&str, &str)| Line {
        name: name.into(),
        value: keys.into(),
        mark: None,
        tone: None,
    };
    Listing {
        title: win.tr("Keys", "Клавіші"),
        lines: all.into_iter().map(line).collect(),
        names: false,
        empty: "",
    }
}

impl Manager {
    /// Read before anything else, so the first save cannot replace a choice.
    pub(super) fn start_settings(&mut self, win: &Window) {
        if cfg!(test) {
            return;
        }
        let s = &mut self.settings;
        match shell::data_dir() {
            Ok(folder) => {
                let store = Store::new(folder);
                match store.load() {
                    Ok(data) => s.data = data,
                    Err(error) => s.error = Some(win.why(&error)),
                }
                s.store = Some(store);
                new_win::native::release::forget();
            }
            Err(error) => s.error = Some(error.message()),
        }
        self.history.programs = self.settings.data.programs;
    }

    /// The icon follows the choice and the language. False when there is none.
    pub(super) fn show_icon(&mut self, win: &Window) -> bool {
        let tip = win.tr("Task Manager", "Диспетчер завдань");
        match &self.settings.icon {
            _ if !self.settings.data.icon => self.settings.icon = None,
            Some(icon) => icon.rename(tip),
            // Tests never touch the notification area of Windows.
            None if cfg!(test) => {}
            None => {
                let mut picture = None;
                let side = win.px(16);
                controls::themed(|t, _, _| {
                    picture = Pixels::handle(side, |dc| {
                        brand(dc, Mark::Manager, t, t.text, (0, 0), side);
                    });
                });
                let icon = picture.and_then(|icon| Own::new(win.handle, icon, tip).ok());
                self.settings.icon = icon;
                return self.settings.icon.is_some();
            }
        }
        true
    }

    /// Above all other windows, or among them again.
    pub(super) fn stay_on_top(&self, win: &Window) -> bool {
        let layer = match self.settings.data.top {
            true => HWND_TOPMOST,
            false => HWND_NOTOPMOST,
        };
        // Without the last word Windows reports success and moves nothing.
        let same = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        let _ = unsafe { SetWindowPos(win.handle, Some(layer), 0, 0, 0, 0, same) };
        let style = unsafe { GetWindowLongPtrW(win.handle, GWL_EXSTYLE) } as u32;
        WINDOW_EX_STYLE(style).contains(WS_EX_TOPMOST) == self.settings.data.top
    }

    /// The page that a new window begins with, unless it is the list.
    pub(super) fn first_page(&self) -> Option<Section> {
        let page = usize::from(self.settings.data.page);
        Section::ALL.get(page.checked_sub(1)?).copied()
    }

    /// Counts the seconds and says when the open page needs new readings. The
    /// history has its own pace.
    pub(super) fn tick_settings(&mut self) -> bool {
        if self.settings.expired.elapsed() >= EXPIRE {
            self.expire_records();
        }
        let s = &mut self.settings;
        s.ticks += 1;
        s.data.refresh > 0 && s.ticks.is_multiple_of(s.data.refresh)
    }

    /// The rows stay where they are while Ctrl is held, as in the Task Manager of
    /// Windows. Returns whether the page has to be read now.
    pub(super) fn keep_still(&mut self, win: &Window, due: bool) -> bool {
        let details = self.sections.shown == Some(Section::Details) && self.properties.is_none();
        let still = (details || self.processes_visible(win))
            && self.settings.data.refresh > 0
            && held(VK_CONTROL)
            && (cfg!(test) || unsafe { GetForegroundWindow() } == win.handle);
        let before = std::mem::replace(&mut self.still, still);
        if still && !before {
            match self.sections.shown {
                Some(section) => self.section_detail(win, section),
                None => self.detail(win),
            }
        }
        // What was missed comes at once.
        !still && (due || before)
    }

    /// Old records also go while nothing new is recorded.
    pub(super) fn expire_records(&mut self) {
        let days = self.settings.data.days;
        self.settings.expired = Instant::now();
        self.history.expire(usage::hour(), days);
        self.timeline.expire(timeline::now(), days);
    }

    pub(super) fn page_read(&mut self) {
        self.settings.read = timeline::now() as u64;
    }

    /// How often the numbers change, unless it is the usual second.
    pub(super) fn pace(&self, win: &Window) -> Option<String> {
        match self.settings.data.refresh {
            0 | 1 => None,
            n if win.uk() => Some(format!("Оновлення кожні {n} с")),
            n => Some(format!("Updated every {n} seconds")),
        }
    }

    /// Said in place of the pace while the page waits for a command.
    pub(super) fn frozen(&self, win: &Window) -> String {
        if self.still {
            let words = ("Paused while Ctrl is held", "Пауза, поки натиснуто Ctrl");
            return win.tr(words.0, words.1).into();
        }
        if self.settings.data.refresh > 0 {
            return String::new();
        }
        let time = clock::moment(self.settings.read, win.uk()).unwrap_or_default();
        let time = time.rsplit(", ").next().unwrap_or_default();
        format!("{} {time}", win.tr("Paused at", "Пауза з"))
    }

    /// The real state below the choice.
    fn background_note(&self, win: &Window, recording: bool) -> &'static str {
        let shown = win.bar_options();
        let widgets = self.settings.data.background == Background::Widgets;
        if self.settings.data.background == Background::Off {
            win.tr(
                "Nothing is recorded after this window closes",
                "Після закриття вікна запису не буде",
            )
        } else if !recording {
            win.tr(
                "Nothing is recorded while PC history is off",
                "Запису немає, поки історію ПК вимкнено",
            )
        } else if tasks::own_window(Surface::Bar).is_none() {
            win.tr(
                "Needs the new_win taskbar. It is not running now.",
                "Потрібна панель завдань new_win. Зараз вона не працює.",
            )
        } else if widgets {
            widgets_note(win, (shown.cpu, shown.gpu))
        } else {
            win.tr(
                "Short records go on after this window closes",
                "Стислий запис триває й після закриття вікна",
            )
        }
    }

    fn setting_lines(&self, win: &Window) -> [(u16, Setting, bool); 8] {
        let data = &self.settings.data;
        let known = self.history.known();
        let recording = known && !self.history.paused();
        let line = |icon, name: &str, note: &str, end| Setting {
            icon,
            name: name.into(),
            note: note.into(),
            end,
            last: false,
        };
        let mut lines = [
            (
                REFRESHING,
                line(
                    '\u{ec92}',
                    win.tr("Refresh interval", "Інтервал оновлення"),
                    if data.refresh == 0 {
                        win.tr(
                            "Pages wait for F5. The history is still recorded.",
                            "Сторінки чекають на F5. Запис історії триває.",
                        )
                    } else {
                        win.tr(
                            "How often graphs and lists change",
                            "Як часто змінюються графіки й списки",
                        )
                    },
                    End::Choice(interval(win, data.refresh)),
                ),
                true,
            ),
            (
                BACKGROUND,
                line(
                    '\u{e9d9}',
                    win.tr("Background monitoring", "Фоновий збір"),
                    self.background_note(win, recording),
                    End::Choice(background(win, data.background).into()),
                ),
                true,
            ),
            (
                RECORDING,
                line(
                    '\u{e81c}',
                    win.tr("PC history", "Історія ПК"),
                    if !known {
                        win.tr(
                            "The history cannot be read. Clear it to start again.",
                            "Історію не вдалося прочитати. Очистьте її, щоб почати знову.",
                        )
                    } else if recording {
                        win.tr(
                            "Keep the graphs of this PC after a restart",
                            "Зберігати графіки цього ПК і після перезапуску",
                        )
                    } else {
                        win.tr(
                            "Nothing new is saved. Older records still expire.",
                            "Нового запису немає. Давніші записи й далі видаляються за строком.",
                        )
                    },
                    End::Switch(recording),
                ),
                known,
            ),
            (
                KEEPING,
                line(
                    '\u{e8bf}',
                    win.tr("Keep history for", "Зберігати історію"),
                    win.tr(
                        "Older records are deleted automatically",
                        "Давніші записи видаляються самі",
                    ),
                    End::Choice(term(win, data.days)),
                ),
                true,
            ),
            (
                PROGRAMS,
                line(
                    '\u{e9d2}',
                    win.tr("App history", "Історія програм"),
                    if known && !recording {
                        win.tr("Turn on PC history first", "Спершу ввімкніть історію ПК")
                    } else {
                        win.tr(
                            "Keep the totals of every app",
                            "Зберігати підсумки кожної програми",
                        )
                    },
                    End::Switch(recording && data.programs),
                ),
                recording,
            ),
            (
                ICON,
                line(
                    '\u{e8a9}',
                    win.tr("Show system tray icon", "Значок у системному треї"),
                    win.tr(
                        "Opens Task Manager from the icons beside the clock",
                        "Відкриває Диспетчер зі значків біля годинника",
                    ),
                    End::Switch(data.icon),
                ),
                true,
            ),
            (
                PAGE,
                line(
                    '\u{e8fd}',
                    win.tr("First page", "Перша сторінка"),
                    win.tr(
                        "Task Manager opens on this page",
                        "З неї починається Диспетчер",
                    ),
                    End::Choice(page_name(win, data.page.into()).into()),
                ),
                true,
            ),
            (
                TOP,
                line(
                    '\u{e718}',
                    win.tr("Always on top", "Поверх усіх вікон"),
                    win.tr(
                        "Watch the load while another program is in use",
                        "Видно навантаження під час роботи в іншій програмі",
                    ),
                    End::Switch(data.top),
                ),
                true,
            ),
        ];
        // Without the headings all lines are one group.
        let ends = ROWS.map(|ids| ids[ids.len() - 1]);
        let ends = &ends[usize::from(!headed(&win.area(640)))..];
        for (id, line, _) in &mut lines {
            line.last = ends.contains(id);
        }
        lines
    }

    /// What can be cleared: the computer and the programs.
    fn clearable(&self) -> [bool; 2] {
        [self.timeline_clearable(), self.history_clearable()]
    }

    pub(super) fn show_settings(&self, win: &Window) {
        if self.sections.shown != Some(Section::Settings) {
            return;
        }
        for (id, line, enabled) in self.setting_lines(win) {
            let state = match &line.end {
                End::Switch(true) => win.tr(": on", ": увімкнено").into(),
                End::Switch(false) => win.tr(": off", ": вимкнено").into(),
                End::Choice(value) => format!(": {value}"),
            };
            let name = format!("{}{state}. {}", line.name, line.note);
            let button = Button {
                sheet: Some(Rc::new(Sheet::Setting(line))),
                ..Default::default()
            };
            win.draw_button(id, &name, button);
            win.enable(id, enabled);
        }
        let label = self.clear_label(win);
        let button = Button {
            label: label.into(),
            sheet: Some(Rc::new(Sheet::Danger("\u{e74d}", false))),
            ..Default::default()
        };
        win.draw_button(CLEAR, label, button);
        let clearable = self.clearable().contains(&true);
        // Keyboard focus must not stay on a command that just went away.
        if !clearable && win.focused() == CLEAR {
            win.focus(REFRESHING);
        }
        win.enable(CLEAR, clearable);
        foot::about(win, win.tr("Changes apply at once", "Зміни діють одразу"));
        let titles = [win.tr("Window", "Вікно"), win.tr("History", "Історія")];
        for (id, text) in GROUPS.into_iter().zip(titles) {
            foot::draw(win, id, text.into(), Sheet::Title);
        }
        for (id, part) in [(STORED, self.stored(win)), (KEYS, keys(win))] {
            foot::draw(win, id, part.words(), Sheet::Listing(part));
        }
        let failed = [
            &self.settings.error,
            &self.history.error,
            &self.timeline.error,
        ];
        let failed = failed.into_iter().find_map(|e| e.as_deref());
        let version = format!(
            "new_win {} {}",
            win.tr("version", "версія"),
            env!("CARGO_PKG_VERSION")
        );
        let news = self.settings.news.words(win);
        match (failed, &news) {
            (Some(failed), _) => foot::say(win, failed),
            (None, Some(news)) => foot::show(win, false, &[&version, news], None),
            (None, None) => foot::say(win, &version),
        }
        self.section_actions(win, Section::Settings);
    }

    /// What the history has written, and since when.
    fn stored(&self, win: &Window) -> Listing {
        let (graphs, programs) = (&self.timeline, &self.history);
        let parts = [
            (
                win.tr("PC history", "Історія ПК"),
                graphs.since(),
                graphs.size(),
            ),
            (
                win.tr("App history", "Історія програм"),
                programs.since(),
                programs.size(),
            ),
        ];
        let line = |(name, since, size): (&str, Option<u64>, u64)| {
            let mut name = name.to_owned();
            if let Some(day) = since.and_then(clock::date) {
                let day = clock::short_date(day, win.uk());
                name += &format!(" {} {day}", win.tr("since", "з"));
            }
            Line {
                name,
                value: performance::size(win, size as f64),
                mark: None,
                tone: None,
            }
        };
        Listing {
            title: win.tr("Stored on this PC", "Збережено на цьому ПК"),
            lines: parts.into_iter().filter(|p| p.2 > 0).map(line).collect(),
            names: false,
            empty: win.tr("Nothing yet", "Ще нічого"),
        }
    }

    pub(super) fn layout_settings(&self, win: &Window, a: &Area) {
        // From the title of the page to the end of the buttons beside it.
        let (left, width) = (a.x + 22, a.width - 43);
        // The history and the keys stand beside the lines or not at all. The
        // explanations of the lines must stay whole.
        let beside = width >= 1060;
        let column = if beside {
            (width - 380 - 64).min(860)
        } else {
            width
        };
        let headed = headed(a);
        let step = match headed {
            true => step(a).min(64),
            false => ((a.h - 46 - 140) / ROWS.as_flattened().len() as i32).clamp(27, 64),
        };
        let mut top = if headed { 158 } else { 140 };
        for (title, ids) in GROUPS.into_iter().zip(ROWS) {
            if headed {
                win.place(title, left - 2, top, column, 32);
                top += HEAD;
            } else {
                win.hide(title);
            }
            for id in ids {
                // The light under the mouse goes beyond the words.
                win.place(id, left - EDGE, top, column + 2 * EDGE, step);
                top += step;
            }
            top += if headed { GAP } else { 0 };
        }
        // A line has a rule or none, as the headings come and go.
        self.show_settings(win);

        let clear = foot::name_width(win, self.clear_label(win)) + 16 + 7 + 32;
        if !beside {
            win.hide(STORED);
            win.hide(KEYS);
            win.place(CLEAR, left + width - clear, 72, clear, 32);
            return win.tab_by_place(ROWS.into_iter().flatten().chain([CLEAR]));
        }
        let x = left + column + 64;
        let wide = (width - column - 64).min(480);
        let stored = listing::height(self.stored(win).lines.len());
        win.place(STORED, x, 158, wide, stored);
        win.place(CLEAR, x, 158 + stored + 14, clear, 32);
        win.tab_after(CLEAR, ROWS[1][3]);
        let next = 158 + stored + 14 + 32 + size::SECTION;
        win.place(KEYS, x, next, wide, listing::height(KEYS_SHOWN));
    }

    fn clear_label(&self, win: &Window) -> &'static str {
        win.tr("Clear history…", "Очистити історію…")
    }

    pub(super) fn setting(&mut self, win: &Window, id: u16) {
        let data = self.settings.data;
        match id {
            REFRESHING => {
                let shown = |n| interval(win, n);
                if let Some(refresh) = self.choose(win, id, &INTERVALS, data.refresh, shown) {
                    self.keep_settings(win, Tracking { refresh, ..data });
                }
            }
            BACKGROUND => {
                let all = Background::ALL;
                let now = all.iter().position(|&b| b == data.background);
                let shown = |n| background(win, all[n as usize]).into();
                let now = now.unwrap_or_default() as u64;
                if let Some(n) = self.choose(win, id, &[0, 1, 2], now, shown) {
                    let background = all[n as usize];
                    self.keep_settings(win, Tracking { background, ..data });
                }
            }
            RECORDING => self.toggle_recording(),
            KEEPING => {
                let shown = |n| term(win, n);
                if let Some(days) = self.choose(win, id, &DAYS, data.days, shown) {
                    self.keep_for(win, days);
                }
            }
            PROGRAMS => {
                let programs = !data.programs;
                if self.keep_settings(win, Tracking { programs, ..data }) {
                    self.history.programs = programs;
                    self.restart_recorder();
                }
            }
            ICON => {
                let icon = !data.icon;
                if self.keep_settings(win, Tracking { icon, ..data }) && !self.show_icon(win) {
                    win.error(win.tr(
                        "Windows did not accept the icon.",
                        "Windows не прийняла значок.",
                    ));
                    self.keep_settings(win, data);
                }
            }
            PAGE => {
                let shown = |n| page_name(win, n).into();
                // The settings are no page to begin with.
                let all: Vec<_> = (0..PAGES.into()).collect();
                if let Some(page) = self.choose(win, id, &all, data.page.into(), shown) {
                    let page = page as u8;
                    self.keep_settings(win, Tracking { page, ..data });
                }
            }
            TOP => {
                let top = !data.top;
                if self.keep_settings(win, Tracking { top, ..data }) && !self.stay_on_top(win) {
                    win.error(win.tr(
                        "Windows did not keep the window on top.",
                        "Windows не втримала вікно поверх інших.",
                    ));
                    self.keep_settings(win, data);
                }
            }
            CLEAR => self.choose_clearing(win),
            _ => return,
        }
        self.show_settings(win);
    }

    /// A menu under the field at the end of the line.
    fn choose(
        &self,
        win: &Window,
        id: u16,
        choices: &[u64],
        now: u64,
        shown: impl Fn(u64) -> String,
    ) -> Option<u64> {
        let mut menu = Menu::default();
        menu.look(&popup::CHOICE);
        for (n, &choice) in (1..).zip(choices) {
            menu.option(n, &shown(choice), choice == now, true);
        }
        let mut r = windows::Win32::Foundation::RECT::default();
        let picked = unsafe { GetWindowRect(win.child(id), &mut r) }.and_then(|()| {
            // It is wider than the field and ends where the field does.
            let at = POINT {
                x: r.right - win.px(217 + EDGE),
                y: (r.top + r.bottom) / 2 + win.px(22),
            };
            menu.at(win, at)
        });
        match picked {
            Ok(0) => None,
            Ok(n) => Some(choices[usize::from(n) - 1]).filter(|&n| n != now),
            Err(error) => {
                win.error(&error.message());
                None
            }
        }
    }

    /// False leaves everything as it was.
    fn keep_settings(&mut self, win: &Window, next: Tracking) -> bool {
        let s = &mut self.settings;
        let saved = match &s.store {
            None => Ok(()),
            Some(store) if s.error.is_some() => store.clear(next).map(drop),
            Some(store) => store.save(&next),
        };
        if let Err(error) = saved {
            let note = win.tr(
                "Could not save the settings.",
                "Не вдалося зберегти параметри.",
            );
            win.error(&format!("{note}\n\n{}", win.why(&error)));
            return false;
        }
        if s.store.is_some() {
            s.error = None;
        }
        s.data = next;
        true
    }

    fn keep_for(&mut self, win: &Window, days: u64) {
        let data = self.settings.data;
        if days < data.days {
            let term = term(win, days);
            let text = if win.uk() {
                format!(
                    "Зберігати історію {term}?\n\nДавніші записи про ПК і програми буде видалено з цього ПК зараз. Скасувати це неможливо, довший строк їх не поверне."
                )
            } else {
                format!(
                    "Keep the history for {term}?\n\nOlder records of the PC and of apps will be deleted from this PC now. This cannot be undone, a longer term does not bring them back."
                )
            };
            if !win.confirm_action(&text, win.tr("Delete older", "Видалити давніші"), true)
            {
                return;
            }
        }
        if self.keep_settings(win, Tracking { days, ..data }) {
            self.expire_records();
            self.save_history();
            self.store_timeline();
        }
    }

    fn choose_clearing(&mut self, win: &Window) {
        let [computer, programs] = self.clearable();
        let mut menu = Menu::default();
        for (n, (en, uk), enabled) in [
            (1, ("PC history…", "Історія ПК…"), computer),
            (2, ("App history…", "Історія програм…"), programs),
            (3, ("Both…", "Обидва…"), computer && programs),
        ] {
            menu.option(n, win.tr(en, uk), false, enabled).danger();
        }
        match menu.show(win, CLEAR) {
            Ok(1) => self.clear_timeline(win),
            Ok(2) => self.clear_history(win),
            Ok(3) => self.clear_both(win),
            Ok(_) => {}
            Err(error) => win.error(&error.message()),
        }
    }

    fn clear_both(&mut self, win: &Window) {
        let text = win.tr(
            "Clear the whole history?\n\nThe performance records and the sums of all programs for all periods will be deleted from this PC. This cannot be undone. The settings stay.",
            "Очистити всю історію?\n\nЗаписи продуктивності й підсумки всіх програм за всі періоди буде видалено з цього ПК. Скасувати це неможливо. Параметри залишаться.",
        );
        if !win.confirm_action(text, win.tr("Clear", "Очистити"), true) {
            return;
        }
        let mut failed = Vec::new();
        for (name, result) in [
            (win.tr("PC history", "Історія ПК"), self.erase_timeline()),
            (
                win.tr("App history", "Історія програм"),
                self.erase_history(),
            ),
        ] {
            if let Err(error) = result {
                failed.push(format!("{name}: {}", win.why(&error)));
            }
        }
        if !failed.is_empty() {
            let note = win.tr("This was not cleared.", "Це не вдалося очистити.");
            win.error(&format!("{note}\n\n{}", failed.join("\n")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::controls::sheet::setting::note_room;
    use new_win::start::settings::Language;

    #[test]
    fn every_line_fits_its_window_and_the_switches_depend_on_each_other() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        for language in [Language::English, Language::Ukrainian] {
            win.test_language(language);
            for (w, h) in [(1584, 960), (1240, 760), (640, 420)] {
                win.resize_hidden(w, h)?;
                m.open_section(&win, Section::Settings);
                let mut end = 139;
                let mut right = 0;
                for id in ROWS.into_iter().flatten() {
                    let [x, y, width, height] = win.placed(id).unwrap();
                    assert!(y >= end && x + width <= w, "{id} {w}");
                    (end, right) = (y + height, x + width);
                }
                assert!(end <= h - 46, "{end} {h}");
                assert!(win.placed(CLEAR).is_some() && win.placed(REFRESH).is_none());
                // What is stored stands beside the lines, never over them.
                assert_eq!(win.placed(STORED).is_some(), w == 1584);
                for id in [STORED, KEYS] {
                    let clear =
                        |[x, y, w2, h2]: [i32; 4]| x >= right && x + w2 <= w && y + h2 <= h - 46;
                    assert!(win.placed(id).is_none_or(clear), "{id} {w}");
                }
            }
        }
        win.test_language(Language::English);
        m.show_settings(&win);
        assert!(win.value(PROGRAMS).starts_with("App history: on"));
        assert!(
            win.value(BACKGROUND)
                .starts_with("Background monitoring: Adaptive")
        );
        m.settings.data.background = Background::Widgets;
        m.show_settings(&win);
        assert!(
            win.value(BACKGROUND)
                .starts_with("Background monitoring: Taskbar widgets. ")
        );
        m.settings.data.background = Background::Adaptive;
        assert_eq!(
            m.background_note(&win, false),
            "Nothing is recorded while PC history is off"
        );
        assert!(m.timeline_note(&win).starts_with("Stored locally for"));
        m.settings.data.background = Background::Off;
        m.event(&win, Event::Button(RECORDING))?;
        assert!(m.history.paused());
        assert!(win.value(RECORDING).starts_with("PC history: off"));
        let programs = win.value(PROGRAMS);
        assert!(programs.starts_with("App history: off"));
        assert!(programs.contains("Turn on PC history first"), "{programs}");
        m.event(&win, Event::Button(RECORDING))?;
        m.event(&win, Event::Button(PROGRAMS))?;
        assert!(!m.history.paused() && !m.history.programs);
        assert!(win.value(ICON).starts_with("Show system tray icon: off"));
        m.event(&win, Event::Button(ICON))?;
        assert!(win.value(ICON).starts_with("Show system tray icon: on"));
        assert!(win.tab_stop(LINK) && !win.tab_stop(STORED));
        m.open_section(&win, Section::History);
        assert!(win.placed(TOP).is_none() && !win.tab_stop(CLEAR));
        Ok(())
    }

    #[test]
    fn every_explanation_is_whole_and_only_the_end_of_a_group_has_no_rule() -> Result<()> {
        let theme = crate::theme::Theme::new(96);
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        // The second width is the least one with the keys beside the lines.
        for (w, h, ends) in [
            (700, 700, vec![ICON, KEEPING]),
            (1330, 760, vec![ICON, KEEPING]),
            (700, 420, vec![KEEPING]),
        ] {
            win.resize_hidden(w, h)?;
            m.open_section(&win, Section::Settings);
            assert_eq!(win.placed(KEYS).is_some(), w == 1330);
            let width = win.placed(REFRESHING).unwrap()[2];
            for language in [Language::English, Language::Ukrainian] {
                win.test_language(language);
                let mut notes = Vec::new();
                for background in [Background::Off, Background::Widgets, Background::Adaptive] {
                    m.settings.data.background = background;
                    notes.extend([false, true].map(|on| m.background_note(&win, on).to_owned()));
                }
                for shown in [(false, false), (true, false), (false, true), (true, true)] {
                    notes.push(widgets_note(&win, shown).into());
                }
                for refresh in [0, 1] {
                    m.settings.data.refresh = refresh;
                    let lines = m.setting_lines(&win);
                    let right = |l: &(u16, Setting, bool)| l.1.last == ends.contains(&l.0);
                    assert!(lines.iter().all(right), "{w} {h}");
                    notes.extend(lines.into_iter().map(|l| l.1.note));
                }
                for note in notes {
                    let (wide, _) = crate::ink::measure(theme.body, &note).unwrap();
                    let room = note_room(width);
                    assert!(wide <= room, "{note}: {wide} of {room}");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn the_window_stays_on_top_until_the_line_is_off_again() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.open_section(&win, Section::Settings);
        let above = || {
            let style = unsafe { GetWindowLongPtrW(win.handle, GWL_EXSTYLE) };
            WINDOW_EX_STYLE(style as u32).contains(WS_EX_TOPMOST)
        };
        assert!(!above() && win.value(TOP).starts_with("Always on top: off"));
        m.event(&win, Event::Button(TOP))?;
        assert!(above() && win.value(TOP).starts_with("Always on top: on"));
        m.event(&win, Event::Button(TOP))?;
        assert!(!above());
        Ok(())
    }

    #[test]
    fn a_window_begins_with_the_chosen_page() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        assert_eq!(m.first_page(), None);
        let mut names = Vec::new();
        for page in 0..PAGES {
            m.settings.data.page = page;
            names.push(m.first_page().map_or("Processes", |s| s.name(&win)));
            assert_eq!(names.last(), Some(&page_name(&win, page.into())));
        }
        assert_eq!(names[1], "Performance");
        assert!(!names.contains(&"Settings"));
        Ok(())
    }

    #[test]
    fn the_icon_is_solid_inside_and_clear_at_its_round_corners() -> Result<()> {
        let _win = Window::isolated(Surface::Manager)?;
        let mut icon = None;
        controls::themed(|t, _, _| {
            icon = Pixels::handle(32, |dc| {
                brand(dc, Mark::Manager, t, t.text, (0, 0), 32);
            });
        });
        let icon = icon.unwrap();
        let shown = Pixels::from_handle(icon).unwrap();
        unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyIcon(icon) }?;
        assert_eq!(shown.sample(0, 0) >> 24, 0);
        let left = shown.sample(2, 16);
        assert!((0xff700000..0xff900000).contains(&left), "{left:x}");
        assert!((0..8).any(|x| (1..255).contains(&(shown.sample(x, 2) >> 24))));
        Ok(())
    }

    #[test]
    fn the_interval_counts_ticks_and_a_pause_leaves_a_note() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        let due = |m: &mut Manager| (0..10).filter(|_| m.tick_settings()).count();
        for (refresh, times) in [(1, 10), (2, 5), (5, 2), (0, 0)] {
            assert!(m.frozen(&win).is_empty());
            m.settings.data.refresh = refresh;
            assert_eq!(due(&mut m), times);
        }
        assert!(m.frozen(&win).starts_with("Paused at"));
        Ok(())
    }

    #[test]
    fn the_processes_stand_still_while_ctrl_is_held() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.settings.data.refresh = 5;
        assert!(m.keep_still(&win, true) && !m.keep_still(&win, false));
        {
            let _keys = crate::test_input::Keys::with(Some(VK_CONTROL))?;
            assert!(!m.keep_still(&win, true) && !m.keep_still(&win, true));
            assert!(!m.pulse(&win).0 && win.value(DETAIL).contains("Ctrl"));
            // The charts of another page go on.
            m.open_section(&win, Section::Performance);
            assert!(m.keep_still(&win, true));
            m.open_section(&win, Section::Details);
            assert!(!m.keep_still(&win, true));
        }
        // The first tick afterwards reads, although the interval is longer.
        let _keys = crate::test_input::Keys::plain()?;
        assert!(m.keep_still(&win, false) && !m.keep_still(&win, false));
        assert!(m.pulse(&win).0);
        Ok(())
    }

    #[test]
    fn a_shorter_term_and_clearing_remove_records_of_both_kinds() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        let day = 86_400.0;
        let fill = |m: &mut Manager| {
            for age in [10.0, 0.0] {
                let at = timeline::now() - age * day;
                m.timeline.record(at, 1.0, [Some(1.0); 5]);
                m.history.test_record(usage::hour() - age as u64 * 24, 60);
            }
        };
        fill(&mut m);
        let programs = |m: &Manager| m.history_since(false);
        let old = programs(&m);
        assert!(old.is_some());
        // Without a yes nothing is deleted.
        m.keep_for(&win, 7);
        assert_eq!((m.settings.data.days, programs(&m)), (30, old.clone()));
        m.settings.data.days = 7;
        m.expire_records();
        assert!(programs(&m).is_some() && programs(&m) != old);
        assert_eq!(m.clearable(), [true, true]);
        m.erase_timeline()?;
        assert_eq!(m.clearable(), [false, true]);
        m.erase_history()?;
        assert_eq!(m.clearable(), [false, false]);
        Ok(())
    }
}
