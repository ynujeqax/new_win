mod paths;
mod results;
use crate::theme::size;
use new_win::{
    native::shell::Icon,
    start::{
        App,
        appearance::Appearance,
        calculation::{About, Answer, Issue},
        menu::{Later, Menu, Names, Slot, View},
        reminders,
        search::Reason,
        settings::Language,
    },
};
use std::{collections::HashMap, rc::Rc};
use windows::Win32::Foundation::HWND;

pub const EDIT: u16 = 1;
pub const CLEAR: u16 = 2;
pub const ALL: u16 = 3;
pub const PREV: u16 = 4;
pub const NEXT: u16 = 5;
pub const LANGUAGE: u16 = 6;
pub const CLOSE: u16 = 7;
pub const COPY: u16 = 8;
pub const COPY_NUMBER: u16 = 9;
pub const FIRST: u16 = 10;
pub const SORT: u16 = FIRST + 24;
pub const TRACK: u16 = SORT + 1;
pub const PAGE: u16 = TRACK + 1;
pub const WEB: u16 = PAGE + 1;
pub const ALTERNATIVE: u16 = WEB + 1;
pub const PRIMARY: u16 = ALTERNATIVE + 1;
pub const PATH_ALT: u16 = PRIMARY + 1;
pub const SECONDARY: u16 = PATH_ALT + 1;
pub const RELATED: u16 = SECONDARY + 1;
pub const MORE_ACTIONS: u16 = RELATED + 1;
pub const PIN: u16 = MORE_ACTIONS + 1;
pub const POWER: u16 = PIN + 8;
pub const APPEARANCE: u16 = POWER + 1;
/// The button below a search without results while no folder is chosen.
pub const MY_FILES: u16 = APPEARANCE + 1;
pub const PANEL: u16 = MY_FILES + 1;
pub const INPUT: u16 = PANEL + 1;
pub const APPLY: u16 = PANEL + 2;
pub const DISMISS: u16 = PANEL + 3;
pub const BACKWARD: u16 = PANEL + 4;
pub const FORWARD: u16 = PANEL + 5;
pub const ADD: u16 = PANEL + 6;
pub const ERASE: u16 = PANEL + 7;
pub const UNDO: u16 = PANEL + 9;
pub const ITEM: u16 = PANEL + 10;
pub const LIMIT: u16 = ITEM + 8;
pub const REMOVE: u16 = LIMIT;
pub const PANEL_END: u16 = REMOVE + 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    Idle,
    Loading,
    LoadFailed,
    Partial,
    NoAccess,
    Recovered,
    Damaged,
    Saving,
    SaveFailed,
    Conflict,
    Pinned,
    Unpinned,
    TaskbarPinned,
    TaskbarUnpinned,
    TaskbarUnknown,
    TaskbarFull,
    FolderMissing,
    FolderDenied,
    Restored,
    Moved,
    GroupCreated,
    GroupChanged,
    Ungrouped,
    Unavailable,
    Launching,
    LaunchFailed,
    Choose,
    Copied,
    CopyFailed,
    PasteFailed,
    PasteLimit,
    HistoryError,
    LocationsSaved,
    CheckingLocation,
    NameChanged,
    LocationsFailed,
    LocationsFull,
    LocationDuplicate,
    LocationDenied,
    OpenedWithoutHistory,
    PowerFailed,
    AppearanceSaved,
    Imported,
}

impl Notice {
    pub(super) fn message(self, uk: bool) -> &'static str {
        let (en, ua) = match self {
            Self::Idle => ("", ""),
            Self::Loading => ("Reading apps…", "Читаємо список програм…"),
            Self::LoadFailed => (
                "Can't read apps. Press F5 to retry.",
                "Не вдалося прочитати програми. Повторити — F5.",
            ),
            Self::Partial => (
                "Some apps were unavailable. Refresh with F5.",
                "Частина програм недоступна. Оновити — F5.",
            ),
            Self::NoAccess => (
                "Settings unavailable. Read only.",
                "Параметри недоступні. Лише читання.",
            ),
            Self::Damaged => (
                "Settings were damaged. Using defaults.",
                "Налаштування пошкоджено. Діють стандартні.",
            ),
            Self::Recovered => (
                "Using backup settings.",
                "Використано резервні налаштування.",
            ),
            Self::Saving => ("Saving…", "Зберігаємо…"),
            Self::SaveFailed => (
                "Could not save. No changes applied.",
                "Не вдалося зберегти. Зміни не застосовано.",
            ),
            Self::Conflict => (
                "Settings changed in another window. Press F5.",
                "Параметри змінено в іншому вікні. Оновити — F5.",
            ),
            Self::Pinned => ("Pinned to Start", "Закріплено в меню «Пуск»"),
            Self::Unpinned => ("Unpinned", "Відкріплено"),
            Self::TaskbarPinned => ("Pinned to taskbar", "Закріплено на панелі завдань"),
            Self::TaskbarUnpinned => ("Unpinned from taskbar", "Відкріплено від панелі завдань"),
            Self::TaskbarUnknown => (
                "Open this app, then pin its taskbar button.",
                "Відкрийте програму й закріпіть її кнопку на панелі.",
            ),
            Self::TaskbarFull => (
                "The taskbar is full. Unpin an app first.",
                "Панель заповнена. Спершу відкріпіть програму.",
            ),
            Self::FolderMissing => (
                "This folder is gone or its disk is not connected.",
                "Папки вже немає або її диск не під’єднано.",
            ),
            Self::FolderDenied => (
                "Only a folder on this PC can be pinned.",
                "Закріпити можна лише папку на цьому ПК.",
            ),
            Self::GroupCreated => ("Group created", "Групу створено"),
            Self::GroupChanged => ("Group updated", "Групу оновлено"),
            Self::Ungrouped => (
                "Group removed, pins kept",
                "Групу розгруповано, закріплення збережено",
            ),
            Self::Restored => ("Change undone", "Зміну скасовано"),
            Self::Moved => ("Pin moved", "Закріплення переміщено"),
            Self::Unavailable => (
                "App unavailable. Refresh with F5 or unpin.",
                "Програма недоступна. Оновіть через F5 або відкріпіть.",
            ),
            Self::Launching => ("Opening…", "Відкриваємо…"),
            Self::LaunchFailed => (
                "Unable to open this app. Refresh with F5.",
                "Не вдалося відкрити програму. Оновити — F5.",
            ),
            Self::Copied => ("Copied", "Скопійовано"),
            Self::Imported => ("Preferences imported", "Налаштування імпортовано"),
            Self::AppearanceSaved => ("Settings saved", "Параметри збережено"),
            Self::PowerFailed => (
                "Windows did not accept the request.",
                "Windows не прийняла запит.",
            ),
            Self::OpenedWithoutHistory => (
                "App opened. Could not save the query.",
                "Програму відкрито. Не вдалося записати запит.",
            ),
            Self::LocationsSaved => ("Search folders saved", "Папки пошуку збережено"),
            Self::CheckingLocation => ("Checking folder…", "Перевіряємо папку…"),
            Self::NameChanged => (
                "Item changed or unavailable · F5 to refresh",
                "Об’єкт змінився або недоступний · Оновити — F5",
            ),
            Self::LocationsFailed => (
                "Search folders unavailable. Retry with F5.",
                "Папки пошуку недоступні. Повторити — F5.",
            ),
            Self::LocationsFull => (
                "Remove a folder first (limit 32).",
                "Спершу приберіть папку зі списку (межа 32).",
            ),
            Self::LocationDuplicate => ("Folder already listed", "Папка вже у списку"),
            Self::LocationDenied => (
                "Folder excluded or unavailable",
                "Папку виключено або вона недоступна",
            ),
            Self::HistoryError => (
                "History unavailable. Press F5 to retry.",
                "Історія недоступна. Повторити — F5.",
            ),
            Self::PasteFailed => (
                "Could not paste. Try again.",
                "Не вдалося вставити текст. Повторіть спробу.",
            ),
            Self::PasteLimit => (
                "Search text is too long.",
                "Задовгий текст для поля пошуку.",
            ),
            Self::CopyFailed => (
                "Could not copy. Try again.",
                "Не вдалося скопіювати. Повторіть спробу.",
            ),
            Self::Choose => (
                "Choose a result with ↑ or ↓, then press Enter.",
                "Виберіть результат стрілками ↑ ↓ і натисніть Enter.",
            ),
        };
        if uk { ua } else { en }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Tile,
    Add,
    Group,
    Row,
    Path {
        directory: bool,
    },
    Catalog,
    Track(new_win::start::menu::catalog::Scroll),
    Button,
    /// A button with a frame. The main one beside it is a `Toggle` in the accent.
    Frame,
    /// One of the values of a setting, on `Frame::tracks`.
    Value,
    Toggle,
    Danger,
    /// The safe answer of a question.
    Calm,
    /// Words at one side of a panel, the ones at the right in the accent.
    Side {
        right: bool,
    },
    Power,
    PowerRow,
    Web,
    Primary,
    /// A command with its icon at the left.
    Action(&'static str),
    Gear,
    OpenCatalog,
    Back,
    Symbol,
    Switch(bool),
    /// A row that opens more. What it is set to stands below its name.
    More,
    Swatch(u8),
    Slider(u8),
    Clear,
}

pub type Bounds = (i32, i32, i32, i32);

/// What a label of the appearance page says.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Name,
    Note,
    Value,
}

#[derive(Clone)]
pub struct Control {
    pub id: u16,
    pub bounds: Bounds,
    pub text: String,
    pub subtitle: String,
    pub name: String,
    /// The glyph of something that has no icon of its own.
    pub mark: &'static str,
    pub kind: Kind,
    /// The first members of a group: the icon, or the glyph of a command.
    pub preview: Vec<(Option<Rc<Icon>>, &'static str)>,
    pub icon: Option<Rc<Icon>>,
    pub accent: bool,
    pub disabled: bool,
    pub hint: bool,
}

impl Control {
    pub fn new(id: u16, bounds: Bounds, text: &str) -> Self {
        Self {
            id,
            bounds,
            text: text.into(),
            name: text.into(),
            subtitle: String::new(),
            mark: "",
            kind: Kind::Button,
            preview: Vec::new(),
            icon: None,
            accent: false,
            disabled: false,
            hint: false,
        }
    }

    /// A program, a folder or a page of Windows on its tile.
    pub fn pin(
        id: u16,
        bounds: Bounds,
        app: &App,
        lang: Language,
        icons: &HashMap<String, Rc<Icon>>,
    ) -> Self {
        Self {
            icon: icons.get(&app.id).cloned(),
            mark: app.command().map_or("", results::glyph),
            ..Self::new(id, bounds, app.label(lang))
        }
    }
}

#[derive(Default)]
pub struct Overlay {
    pub toast: bool,
    pub compact: bool,
    pub modal: bool,
    pub detail: Vec<String>,
    pub divider: i32,
    pub rect: Bounds,
    /// The icon of a question.
    pub mark: &'static str,
    pub title: String,
    pub footer: String,
    /// The height of what is below the footer.
    pub low: i32,
}

impl Frame {
    /// Whether a panel or a menu lies above this control and darkens it.
    pub fn beneath(&self, id: u16) -> bool {
        id < PANEL && self.dimmed().is_some()
    }

    /// Whether a panel or a menu darkens the window, and the footer with it. The
    /// list of the power button leaves the footer with the button bright.
    pub fn dimmed(&self) -> Option<bool> {
        let overlay = self.overlay.as_ref();
        let compact = overlay.is_some_and(|l| l.compact);
        (compact || self.veil.is_some() || overlay.is_some_and(|l| l.modal)).then_some(!compact)
    }
}

impl Overlay {
    pub fn radius(&self) -> i32 {
        match (self.toast, self.compact) {
            (true, _) => 10,
            (_, true) => 12,
            _ => 16,
        }
    }
}

pub struct Card {
    /// The ground of the answer.
    pub plate: Bounds,
    /// Of the rows below, when there is room for them.
    pub heading: &'static str,
    /// The colour that the answer is about.
    pub swatch: Option<[u8; 3]>,
    pub mark: &'static str,
    pub title: String,
    pub value: String,
    pub detail: String,
}

impl Card {
    /// `left` and `top` are the corner of its ground, which goes with the field.
    fn build(
        answer: &Answer,
        uk: bool,
        (w, h): (i32, i32),
        (left, top): (i32, i32),
        controls: &mut Vec<Control>,
    ) -> Self {
        let units = answer.number != answer.with_unit;
        let inline = h >= 261 + top && w >= 480 && answer.display.chars().count() <= 21;
        let wide = w - 2 * left;
        let half = (wide - size::FRAMES) / 2;
        let below = (top + 140).min(h - 121);
        let mut copy = Control::new(
            COPY,
            if inline {
                let width = if uk { 114 } else { 92 };
                // Without a line below it, the number stands in the middle.
                let y = top + if units { 61 } else { 67 };
                (w - left - 19 - width, y, width, 34)
            } else {
                (left, below, wide - size::FRAMES - half, 34)
            },
            if uk { "Копіювати" } else { "Copy" },
        );
        copy.name = format!("{} {}", copy.text, answer.display);
        copy.kind = Kind::Toggle;
        copy.mark = "\u{e8c8}";
        controls.push(copy);
        if units {
            let mut number = Control::new(
                COPY_NUMBER,
                if inline {
                    (left, (top + 181).min(h - 121), wide, 40)
                } else {
                    (left + wide - half, below, half, 34)
                },
                // Under the card nothing else says what happens to the number.
                match (uk, inline) {
                    (true, true) => "Копіювати лише число",
                    (true, false) => "Лише число",
                    (false, true) => "Copy the number only",
                    (false, false) => "Number only",
                },
            );
            number.name = format!(
                "{} {}",
                if uk {
                    "Копіювати число"
                } else {
                    "Copy number"
                },
                answer.number
            );
            number.kind = if inline {
                Kind::Action("\u{e8c8}")
            } else {
                Kind::Toggle
            };
            controls.push(number);
        }
        // The first row below a unit is its number.
        let rows = [
            (
                SECONDARY,
                "\u{e8ef}",
                if uk {
                    "Калькулятор"
                } else {
                    "Calculator"
                },
            ),
            (
                RELATED,
                "\u{f001}",
                if uk {
                    "Перетворення одиниць"
                } else {
                    "Unit conversion"
                },
            ),
        ];
        let mut heading = "";
        for (row, (id, mark, text)) in (i32::from(units)..2).zip(rows) {
            let y = top + 181 + 42 * row;
            if inline && y + 40 <= h - 64 {
                heading = if uk { "Засоби" } else { "Tools" };
                let mut tool = Control::new(id, (left, y, wide, 40), text);
                tool.kind = Kind::Action(mark);
                controls.push(tool);
            }
        }
        let title = match (units, uk) {
            _ if answer.about == About::Day => ["Date", "Дата"][usize::from(uk)],
            _ if matches!(answer.about, About::Color(_)) => ["Color", "Колір"][usize::from(uk)],
            (true, true) => "Перетворення одиниць",
            (true, false) => "Unit conversion",
            (false, true) => "Калькулятор",
            (false, false) => "Calculator",
        };
        let room = if inline { 132 } else { h - 129 - top };
        Self {
            plate: (left, top, wide, room.min(132)),
            heading,
            swatch: match answer.about {
                About::Color(rgb) => Some(rgb),
                _ => None,
            },
            mark: match (&answer.about, units) {
                (About::Color(_), _) => "\u{ef3c}",
                (About::Day, _) => "\u{e787}",
                (About::Time(_), _) => "\u{e823}",
                (About::Sum, true) => "\u{f001}",
                (About::Sum, false) => "\u{e8ef}",
            },
            title: match &answer.about {
                About::Time(title) => title.clone(),
                _ => title.into(),
            },
            value: answer.display.clone(),
            detail: answer.detail.clone(),
        }
    }
}

pub struct Frame {
    pub marker: super::drag::Marker,
    pub title: String,
    pub labels: Vec<(Bounds, String, Tone)>,
    /// Lines between the parts of the appearance page.
    pub lines: Vec<Bounds>,
    /// What the values of one setting lie on.
    pub tracks: Vec<Bounds>,
    pub appearance: Appearance,
    pub hide_search: bool,
    pub search_shift: i32,
    /// Windows puts the glass below the pixels that let light through.
    pub translucent: bool,
    /// The glass of new_win is a part of the ground. This is the window and the
    /// first point of the menu on the screen.
    pub glass: Option<(HWND, (i32, i32))>,
    pub card: Option<Card>,
    pub result: Option<results::Presentation>,
    pub overlay: Option<Overlay>,
    pub pad: i32,
    pub covered: bool,
    /// Icons are on their way. Until then their places are empty.
    pub late: bool,
    pub dpi: u32,
    pub width: i32,
    pub height: i32,
    pub reserve_height: i32,
    pub pin_opacity: u8,
    /// The tile whose menu is open. It stands out, and the rest is darker.
    pub veil: Option<u16>,
    pub controls: Vec<Control>,
    pub status: String,
    /// The icon above `empty`.
    pub sign: &'static str,
    pub empty: String,
    pub hint: String,
    pub search_name: &'static str,
    pub query_present: bool,
    pub page: String,
}

impl Frame {
    /// The place of the search field.
    pub fn field(&self) -> Bounds {
        if self.appearance.large {
            (24, 24 - self.search_shift, self.width - 48, 42)
        } else {
            (22, 20, self.width - 44, 32)
        }
    }
    /// The upper edge of the words on an empty page.
    pub fn middle(&self) -> i32 {
        87 + (self.height - 247) / 3
    }
    /// The line below them, which says what to do.
    pub fn explanation(&self) -> Bounds {
        (16, self.middle() + 73, self.width - 32, 20)
    }
    /// The place of a notice. On an empty page without room below the words it
    /// replaces the explanation.
    pub fn notice(&self) -> Bounds {
        let pins = |c: &Control| matches!(c.kind, Kind::Tile | Kind::Group) && c.id < PANEL;
        let top = if self.search_shift > 0 && self.controls.iter().any(pins) {
            55
        } else {
            self.height - self.appearance.footer() - 24
        };
        let words = self.explanation();
        let taken = |b: Bounds| b.1 < top + 22 && top < b.1 + b.3;
        if !self.empty.is_empty() && (taken(words) || self.controls.iter().any(|c| taken(c.bounds)))
        {
            return words;
        }
        (16, top, self.width - 32, 22)
    }
    pub fn build(
        menu: &Menu,
        dpi: u32,
        message: Notice,
        icons: &HashMap<String, Rc<Icon>>,
    ) -> Self {
        let w = menu.layout.width;
        let h = menu.height();
        let appearance = menu.settings.appearance;
        let search_shift = if appearance.large && h < 272 { 12 } else { 0 };
        let base = h - appearance.footer() + (appearance.footer() - 56) / 2;
        let uk = menu.settings.language == Language::Ukrainian;
        let tr = |en, ua| if uk { ua } else { en };
        let home = menu.view() == View::Home;
        let catalog_view = menu.view() == View::Catalog;
        let mut controls = Vec::new();
        if !menu.query().is_empty() {
            let mut clear = Control::new(
                CLEAR,
                if appearance.large {
                    (w - 68, 24 - search_shift, 44, 42)
                } else {
                    (w - 62, 20, 40, 32)
                },
                "×",
            );
            clear.name = tr("Clear search", "Очистити пошук").into();
            clear.kind = Kind::Clear;
            controls.push(clear);
        }
        let mut empty = "";
        let mut hint = "";
        // The explanation has only one line.
        let narrow = w < 376;
        let mut card = None;
        if let Some(calculation) = menu.calculation() {
            match calculation {
                Ok(answer) => {
                    let g = menu.layout.results();
                    let corner = (g.left, g.top + 6);
                    card = Some(Card::build(answer, uk, (w, h), corner, &mut controls));
                }
                Err(issue) => {
                    empty = match issue {
                        Issue::ZeroDivision => {
                            tr("Cannot divide by zero", "Не можна ділити на нуль")
                        }
                        Issue::Incomplete => tr("Complete the expression", "Завершіть вираз"),
                        Issue::Decimal => tr(
                            "Use a decimal point without digit grouping",
                            "Використайте один десятковий роздільник",
                        ),
                        Issue::Incompatible => tr("Incompatible units", "Несумісні одиниці"),
                        Issue::Limit => tr(
                            "Expression or result exceeds the supported range",
                            "Вираз або результат поза допустимими межами",
                        ),
                    };
                    if let Some(clear) = controls.iter_mut().find(|c| c.id == CLEAR) {
                        clear.name = format!("{}. {}", empty, clear.name)
                    }
                }
            }
        } else if menu.visible() == 0 && message != Notice::Loading {
            if home {
                empty = tr("No pinned apps", "Немає закріплених програм");
                hint = tr(
                    "Pin an app from All apps to put it here.",
                    "Виберіть програму в розділі «Усі програми» й закріпіть її.",
                );
            } else if catalog_view && message != Notice::LoadFailed {
                empty = tr("No apps yet", "Ще немає програм");
            } else if message != Notice::LoadFailed {
                empty = tr("Nothing found", "Нічого не знайдено");
                hint = if narrow {
                    tr("Check the spelling", "Перевірте написання")
                } else {
                    tr(
                        "Check the spelling or try another word",
                        "Перевірте написання або спробуйте інше слово",
                    )
                };
            }
        }
        if catalog_view {
            let layout = menu.layout.catalog();
            let name = if menu.descending() {
                tr("Name Z–A", "Назва Я–А")
            } else {
                tr("Name A–Z", "Назва А–Я")
            };
            let mut sort = Control::new(SORT, (w - 139, layout.top - 34, 112, 28), name);
            sort.name = format!("{} · {name}", tr("Sort", "Сортування"));
            sort.kind = Kind::Toggle;
            sort.mark = if menu.descending() {
                "\u{f005}"
            } else {
                "\u{f004}"
            };
            controls.push(sort);
        }
        if home || catalog_view {
            for i in 0..menu.visible() {
                let (app, available) = match menu.slot(i) {
                    Some(Slot::App { app, available, .. }) => (app, available),
                    Some(Slot::Group(group)) => {
                        let mut c = Control::new(FIRST + i as u16, menu.bounds(i), &group.name);
                        c.kind = Kind::Group;
                        c.preview = menu
                            .group_preview(group)
                            .map(|app| {
                                let mark = app.command().map_or("", results::glyph);
                                (icons.get(&app.id).cloned(), mark)
                            })
                            .collect();
                        c.name = format!(
                            "{}, {} ({})",
                            group.name,
                            tr("Group", "Група"),
                            group.members.len()
                        );
                        controls.push(c);
                        continue;
                    }

                    _ => continue,
                };
                let lang = menu.settings.language;
                let mut target = Control::pin(FIRST + i as u16, menu.bounds(i), app, lang, icons);
                if menu.has_duplicate_name(&app.name) {
                    target.hint = true;
                    target.name = format!("{}, {}", app.name, app.id);
                }
                target.kind = if catalog_view {
                    Kind::Catalog
                } else {
                    Kind::Tile
                };
                if !available && message != Notice::Loading {
                    target.text = format!("!  {}", app.name);
                    target.name = format!("{}, {}", app.name, tr("Unavailable", "Недоступно"));
                }
                controls.push(target);
            }
        }
        let mut status = message.message(uk).to_string();
        if menu.searches_names() {
            let note = match menu.names() {
                Names::Waiting => Some(""),
                Names::Scanning => Some(tr("Indexing files…", "Індексуємо файли…")),
                Names::Ready(index) if index.partial() => Some(tr(
                    "Some locations skipped · F5 to retry",
                    "Перевірено не всі місця · Повторити — F5",
                )),
                Names::Failed => Some(tr(
                    "File search unavailable · Retry with F5",
                    "Пошук файлів недоступний · Повторити — F5",
                )),
                // The folders are not known while they are being saved.
                Names::Disabled if !empty.is_empty() && message != Notice::Saving => {
                    // The words and their icon take the 116 px above, see `paint`.
                    let top = 87 + (h - 247) / 3 + 116;
                    if top + 32 < h - appearance.footer() {
                        hint = if narrow {
                            tr(
                                "No folder to search is chosen",
                                "Не вибрано папок для пошуку",
                            )
                        } else {
                            tr(
                                "Files were not searched because no folder is chosen",
                                "Файли не перевірено, бо не вибрано жодної папки",
                            )
                        };
                        let text = tr("Search my files", "Шукати в моїх файлах");
                        let place = ((w - 240) / 2, top, 240, 32);
                        let mut offer = Control::new(MY_FILES, place, text);
                        offer.kind = Kind::Toggle;
                        offer.mark = "\u{e721}";
                        offer.accent = true;
                        // Which ones, before the button is pressed.
                        offer.name = tr(
                            "Search my files: Desktop, Documents, Downloads, Pictures",
                            "Шукати в моїх файлах: Робочий стіл, Документи, Завантаження, Зображення",
                        )
                        .into();
                        offer.hint = true;
                        controls.push(offer);
                    } else {
                        hint = tr("Shift+F10 · Search folders", "Shift+F10 · Папки пошуку");
                    }
                    None
                }
                Names::Ready(_) | Names::Disabled => None,
            };
            if let Some(note) = note {
                if menu.visible() == 0 {
                    empty = note;
                    hint = "";
                } else if status.is_empty()
                    || (message == Notice::LocationsSaved && !note.is_empty())
                {
                    status = note.into();
                }
            }
        }
        let result =
            if menu.view() == View::Results && menu.calculation().is_none() && menu.visible() > 0 {
                Some(results::render(menu, &mut controls, icons, &mut status))
            } else {
                None
            };
        if let Some(scroll) = menu.scroll() {
            let name = format!(
                "{} {} / {}",
                tr("Page", "Сторінка"),
                menu.page() + 1,
                menu.pages()
            );
            let mut track = Control::new(
                TRACK,
                // The last pixel belongs to the outline of the menu.
                (w - 16, menu.layout.catalog().top + 4, 15, scroll.track),
                &name,
            );
            track.kind = Kind::Track(scroll);
            controls.push(track);
        }
        let all = if menu.details() {
            tr("Results", "Результати")
        } else if home {
            tr("All apps", "Усі програми")
        } else if menu.view() == View::Results {
            if menu.source_catalog() {
                tr("Back to all apps", "До всіх програм")
            } else {
                tr("Back to pins", "До закріплень")
            }
        } else {
            tr("Back to pins", "До закріплень")
        };
        let short = w < 496;
        let mut catalog = Control::new(
            ALL,
            if short {
                (13, base + 11, 34, 34)
            } else {
                (13, base + 9, 160, 38)
            },
            all,
        );
        catalog.kind = if home { Kind::OpenCatalog } else { Kind::Back };
        catalog.hint = short;
        controls.push(catalog);
        let mut page = String::new();
        // The scrollbar already says where the page is. A narrow menu has room
        // for a button with its number, which also works without a wheel.
        if menu.pages() > 1 && !menu.details() && (menu.scroll().is_none() || w < 376) {
            page = format!("{}  /  {}", menu.page() + 1, menu.pages());
            if w < 376 {
                let mut pager = Control::new(PAGE, (w / 2 - 27, base + 12, 54, 32), &page);
                pager.name = format!("{} {page}", tr("Choose page", "Вибрати сторінку"));
                pager.kind = Kind::Toggle;
                controls.push(pager);
                page.clear();
            } else {
                // Both arrows keep their places, the last page only dims one.
                let mut back = Control::new(PREV, (w / 2 - 64, base + 12, 32, 32), "‹");
                back.name = tr("Previous page", "Попередня сторінка").into();
                back.disabled = menu.page() == 0;
                let mut next = Control::new(NEXT, (w / 2 + 32, base + 12, 32, 32), "›");
                next.name = tr("Next page", "Наступна сторінка").into();
                next.disabled = menu.page() + 1 >= menu.pages();
                controls.extend([back, next]);
            }
        }
        if menu.view() == View::Results {
            let width = if w >= 600 {
                194
            } else {
                (w / 2 - 96).clamp(84, 164)
            };
            let name = match menu.settings.web {
                Some(engine) => format!("{} {}", tr("Search", "Шукати в"), engine.name()),
                None => tr("Search the web", "Шукати в інтернеті").into(),
            };
            let mut web = Control::new(WEB, (w - 13 - width, base + 11, width, 34), &name);
            if width < 176 {
                web.text = tr("Web", "Веб").into();
                web.hint = true;
            }
            web.kind = Kind::Web;
            controls.push(web);
        } else {
            let mut gear = Control::new(
                APPEARANCE,
                (w - 102, base + 11, 34, 34),
                tr("Start settings", "Параметри «Пуску»"),
            );
            gear.kind = Kind::Gear;
            controls.push(gear);
            let mut power =
                Control::new(POWER, (w - 56, base + 11, 34, 34), tr("Power", "Живлення"));
            power.kind = Kind::Power;
            controls.push(power);
        }
        let status = if message == Notice::Idle && catalog_view {
            tr("All apps", "Усі програми")
        } else {
            status.as_str()
        };
        let sign = if home || catalog_view {
            "\u{e718}"
        } else if menu.calculation().is_some() {
            "\u{e8ef}"
        } else if matches!(menu.names(), Names::Waiting | Names::Scanning) {
            "\u{e721}"
        } else {
            "\u{f002}"
        };
        Self {
            appearance,
            marker: Default::default(),
            title: String::new(),
            labels: Vec::new(),
            lines: Vec::new(),
            tracks: Vec::new(),
            sign,
            hide_search: false,
            search_shift,
            translucent: false,
            glass: None,
            card,
            result,
            overlay: None,
            pad: 0,
            covered: false,
            late: false,
            dpi,
            width: w,
            height: h,
            reserve_height: h,
            pin_opacity: 0,
            veil: None,
            controls,
            status: status.into(),
            empty: empty.into(),
            hint: hint.into(),
            page,
            query_present: !menu.query().is_empty(),
            search_name: tr(
                "Search apps, files and settings",
                "Пошук програм, файлів і параметрів",
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::start::{menu::Layout, settings::Settings};
    fn render(width: i32, height: i32, large: bool, q: &str) -> Frame {
        let mut settings = Settings::default();
        settings.appearance.large = large;
        let mut menu = Menu::new(Layout::fit(width + 24, height + 24), settings);
        menu.set_query(q.to_owned());
        Frame::build(&menu, 96, Notice::Idle, &HashMap::new())
    }
    #[test]
    fn has_five_centered_cells_two_available_group_marks_and_a_quiet_footer() {
        use new_win::start::{
            App,
            groups::{Group, Pin},
            search::Index,
        };
        let app = |i: usize| App {
            id: i.to_string(),
            name: format!("App {i}"),
        };
        let mut pins: Vec<_> = (1..6).map(|n| Pin::App(app(n))).collect();
        let group = Group {
            id: 1,
            name: "Mess".into(),
            members: vec![app(7), app(9), app(6), app(8)],
        };
        pins[1] = Pin::Group(group.clone());
        let mut menu = Menu::new(
            Layout::fit(2560, 1392),
            Settings {
                pins,
                ..Default::default()
            },
        );
        menu.replace_catalog(Index::new((1..10).filter(|&n| n != 7).map(app).collect()));
        assert_eq!(
            menu.group_preview(&group).cloned().collect::<Vec<_>>(),
            [app(9), app(6)]
        );
        let f = Frame::build(&menu, 96, Notice::Idle, &HashMap::new());
        let get = |id| f.controls.iter().find(|c| c.id == id).unwrap();
        assert_eq!((f.width, f.height), (640, 248));
        for n in 0..5 {
            assert_eq!(get(FIRST + n).bounds, (80 + 96 * i32::from(n), 79, 96, 88));
        }
        assert_eq!(get(FIRST + 1).preview.len(), 2);
        assert_eq!(get(ALL).bounds, (13, 201, 160, 38));
        assert_eq!(get(APPEARANCE).bounds, (538, 203, 34, 34));
        assert_eq!(get(POWER).bounds, (584, 203, 34, 34));
        assert!(f.status.is_empty() && f.controls.iter().all(|c| c.id != LANGUAGE));
    }

    /// Only the row of pins and the pages depend on their number.
    #[test]
    fn any_number_of_pins_stays_in_the_middle_over_the_same_footer() {
        use new_win::start::App;
        for n in [0, 1, 2, 3, 4, 5, 6, 7, 12, 13, 17, 18, 19, 27, 36, 37, 99] {
            let mut settings = Settings::default();
            for i in 0..n {
                settings = settings.toggled(&App {
                    id: i.to_string(),
                    name: format!("App {i}"),
                });
            }
            let menu = Menu::new(Layout::fit(2560, 1392), settings);
            let f = Frame::build(&menu, 96, Notice::Idle, &HashMap::new());
            let height = match n {
                0..=6 => 248,
                7..=12 => 336,
                _ => 424,
            };
            assert_eq!((f.width, f.height), (640, height), "{n}");
            let row: Vec<_> = f
                .controls
                .iter()
                .filter(|c| (FIRST..SORT).contains(&c.id))
                .map(|c| c.bounds)
                .collect();
            assert_eq!(row.len(), n.min(18));
            if (1..=6).contains(&n) {
                let last = row[n - 1];
                assert_eq!((row[0].0 + last.0 + last.2) / 2, 320, "{n}");
            }
            if n == 5 {
                assert_eq!(row[2].0 + row[2].2 / 2, 320);
            }
            // Below the pins nothing moves, and nothing else is there.
            let mut below: Vec<_> = f
                .controls
                .iter()
                .filter(|c| !(FIRST..SORT).contains(&c.id))
                .map(|c| (c.id, c.bounds.0, height - c.bounds.1))
                .collect();
            below.sort();
            let mut expected = vec![(ALL, 13, 47), (POWER, 584, 45), (APPEARANCE, 538, 45)];
            if n > 18 {
                expected.extend([(PREV, 256, 44), (NEXT, 352, 44)]);
            }
            expected.sort();
            assert_eq!(below, expected, "{n}");
        }
    }

    #[test]
    fn results_do_not_cover_each_other_or_offer_invalid_actions() {
        for (w, large) in [320, 400, 479, 480, 590, 640, 736]
            .into_iter()
            .flat_map(|w| [(w, false), (w, true)])
        {
            for h in [248, 330, 332, 344, 346, 424, 512] {
                for (q, n) in [
                    ("1+1", 1),
                    ("1 MiB in B", 2),
                    ("1/0", 0),
                    ("(2+", 0),
                    ("1.2.3+1", 0),
                ] {
                    let f = render(w, h, large, q);
                    let (w, h) = (f.width, f.height);
                    assert_eq!(f.card.is_some(), n > 0);
                    assert_eq!(
                        f.controls
                            .iter()
                            .filter(|c| matches!(c.id, COPY | COPY_NUMBER))
                            .count(),
                        n
                    );
                    if let Some(card) = &f.card {
                        let (left, top, width, height) = card.plate;
                        let (x, y, fw, fh) = f.field();
                        assert_eq!((left, width), (x, fw));
                        assert!(top > y + fh);
                        for c in f.controls.iter().filter(|c| c.id != CLEAR) {
                            let (x, y, cw, ch) = c.bounds;
                            let on = y > top && y + ch < top + height && x + cw < left + width;
                            assert!(on || y >= top + height, "{} {w}×{h} {large}", c.id);
                        }
                    }
                    for (i, c) in f.controls.iter().enumerate() {
                        let (x, y, cw, ch) = c.bounds;
                        assert!(
                            x >= 0 && y >= 0 && x + cw <= w && y + ch <= h && cw > 0 && ch > 0,
                            "{} {:?}",
                            c.id,
                            c.bounds
                        );
                        for other in &f.controls[..i] {
                            let (ox, oy, ow, oh) = other.bounds;
                            assert!(
                                x + cw <= ox || ox + ow <= x || y + ch <= oy || oy + oh <= y,
                                "{} overlaps {} at {w}×{h}",
                                c.id,
                                other.id
                            );
                        }
                    }
                }
            }
        }
        // The answer stands 19 px below the field in both sizes of the menu.
        for (w, h, large, place) in [
            (640, 424, false, (507, 132, 92, 34)),
            (736, 512, true, (601, 146, 92, 34)),
        ] {
            let f = render(w, h, large, "2.5 GiB in MiB");
            let button = f.controls.iter().find(|c| c.id == COPY).unwrap();
            assert_eq!(button.bounds, place);
            assert_eq!(button.name, "Copy 2,560 MiB");
            let (_, y, _, fh) = f.field();
            assert_eq!(f.card.unwrap().plate.1, y + fh + 19);
            let f = render(w, h, large, "2+2");
            let button = f.controls.iter().find(|c| c.id == COPY).unwrap();
            assert_eq!(button.bounds.1, place.1 + 6);
            assert_eq!(f.card.unwrap().detail, "");
        }
    }

    #[test]
    fn both_sizes_of_the_menu_say_what_the_other_matches_are() {
        for (w, h, large) in [(640, 424, false), (736, 512, true)] {
            let f = render(w, h, large, "display");
            let row = |id| f.controls.iter().find(|c| c.id == id).unwrap().bounds;
            let (best, next) = (row(FIRST), row(FIRST + 1));
            let headings = &f.result.as_ref().unwrap().headings;
            let ((_, y, _, height), text) = &headings[1];
            assert_eq!(text, "Related settings");
            assert!(best.1 + best.3 < *y && y + height <= next.1, "{large}");
        }
    }

    /// Every size, view and notice: the outline stays whole and a notice
    /// stands on nothing.
    #[test]
    fn no_control_touches_the_outline_and_no_notice_lies_on_other_words() {
        use new_win::start::{App, search::Index};
        let apps: Vec<_> = (0..60)
            .map(|i| App {
                id: i.to_string(),
                name: format!("App {i}"),
            })
            .collect();
        let apart = |a: Bounds, b: Bounds| {
            a.0 + a.2 <= b.0 || b.0 + b.2 <= a.0 || a.1 + a.3 <= b.1 || b.1 + b.3 <= a.1
        };
        for (w, h) in [(640, 424), (640, 332), (496, 300), (432, 248), (320, 248)] {
            for pins in [0, 1, 5, 12, 40] {
                for look in 0..8 {
                    let mut settings = Settings::default();
                    settings.appearance.large = look & 1 > 0;
                    settings.appearance.compact = look & 2 > 0;
                    settings.appearance.labels = look & 4 > 0;
                    for app in &apps[..pins] {
                        settings = settings.toggled(app);
                    }
                    let mut menu = Menu::new(Layout::fit(w + 24, h + 24), settings);
                    menu.replace_catalog(Index::new(apps.clone()));
                    for view in 0..3 {
                        match view {
                            1 => menu.toggle_catalog(),
                            2 => menu.set_query("nothing like this".into()),
                            _ => {}
                        }
                        let f = Frame::build(&menu, 96, Notice::AppearanceSaved, &HashMap::new());
                        let state = format!("{w}×{h}, {pins} pins, look {look}, view {view}");
                        for c in &f.controls {
                            let (x, y, cw, ch) = c.bounds;
                            let inside = x > 0 && y > 0 && x + cw < f.width && y + ch < f.height;
                            assert!(inside, "{} {:?} {state}", c.id, c.bounds);
                        }
                        if f.result.is_some() || f.controls.iter().any(|c| c.id == SORT) {
                            continue;
                        }
                        let notice = f.notice();
                        for c in &f.controls {
                            assert!(apart(notice, c.bounds), "{} {:?} {state}", c.id, c.bounds);
                        }
                        assert!(apart(notice, f.field()), "{state}");
                        if !f.empty.is_empty() {
                            let words = (16, f.middle(), f.width - 32, 68);
                            assert!(apart(notice, words), "{state}");
                            assert!(notice == f.explanation() || apart(notice, f.explanation()));
                        }
                    }
                }
            }
        }
    }
}
