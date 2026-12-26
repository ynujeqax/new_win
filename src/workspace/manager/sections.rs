//! The pages beside the process list. Each one is a table that is read by a
//! worker. A selected row is followed by its identity, never by its position.
use super::{
    fields::{self, Columns, Fields},
    publishers::Publishers,
    rows::Mark,
    settings::BELOW,
    system::Overview,
    *,
};
use crate::{
    clipboard,
    theme::{sign, size},
    workspace::{
        chrome::{self, Face, Parts, Text},
        controls::{
            self, Branch, Button, Grid,
            chart::Runs,
            sheet::{Sheet, entry},
            spec::Spec,
        },
        launch,
        process_model::{Place, Row, by_letters, percent},
        window::Menu,
    },
};
use new_win::native::{
    connections::{self, Connection},
    details::{self, Detail},
    foreground,
    hardware::{Disk, Volume},
    local, quick,
    sensors::Kind,
    services::{self, Service},
    sessions::{self, End, Session},
    shell,
    startup::{self, Entry, Source},
};
mod hardware;
pub(super) mod launch;
pub(super) mod network;
mod reasons;
mod service;
pub(super) mod several;
mod tree;
mod users;
pub(super) mod volumes;
pub(super) use hardware::Devices;
pub(super) use service::account;
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    sync::Mutex,
};
use windows::Win32::UI::Controls::EM_SETSEL;

// What changes Windows. The tests only write it down.
#[cfg(not(test))]
use new_win::native::{
    services::{dependents as dependents_of, start, stop},
    startup::set_enabled,
};
#[cfg(test)]
use tests::{dependents_of, set_enabled, start, stop};

const COUNT: u16 = 13;
pub(super) const FORESEE: usize = 5;
pub(super) const NAV: u16 = 26;
pub(super) const ACTION: u16 = NAV + COUNT;
pub(super) const LIST: u16 = ACTION + 4;
pub(super) const TABLES_END: u16 = LIST + COUNT - 1;
pub(super) const LAST: u16 = tweaks::LAST;
const ACTIONS: std::ops::Range<u16> = ACTION..LIST;
/// A column of the services, whose groups come first.
const STATUS: usize = 3;
pub(super) const PROGRAMS_CUE: Caption = (
    "Search by name, publisher, or PID   ·   Ctrl F",
    "Пошук за назвою, видавцем або PID   ·   Ctrl F",
);
pub(super) const PROCESSES_CUE: Caption = (
    "Search by name, publisher, command, PID, or port   ·   Ctrl F",
    "Пошук за назвою, видавцем, командою, PID або портом   ·   Ctrl F",
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Section {
    /// Charts instead of a table. The first one takes the place of the list.
    Performance,
    /// Shown from the memory of the recorder, no worker reads it.
    History,
    Startup,
    Users,
    Details,
    Services,
    Network,
    Storage,
    Hardware,
    Sensors,
    System,
    /// Switches of Windows instead of a table.
    Tweaks,
    /// Lines with a choice instead of a table.
    Settings,
}

use Section::*;

type Caption = (&'static str, &'static str);

impl Section {
    pub(super) const ALL: [Self; COUNT as usize] = [
        Performance,
        History,
        Startup,
        Users,
        Details,
        Services,
        Network,
        Storage,
        Hardware,
        Sensors,
        System,
        Tweaks,
        Settings,
    ];

    pub(super) fn at(id: u16, first: u16) -> Option<Self> {
        Self::ALL.get(usize::from(id.checked_sub(first)?)).copied()
    }

    pub(super) fn list(self) -> u16 {
        LIST + self as u16
    }

    /// The group of the navigation column.
    fn group(self) -> Option<usize> {
        match self {
            Startup | Users | Details | Services => Some(0),
            Network | Storage | Hardware | Sensors | System | Tweaks => Some(1),
            Performance | History | Settings => None,
        }
    }

    pub(super) fn name(self, win: &Window) -> &'static str {
        let (en, uk) = self.title();
        win.tr(en, uk)
    }

    fn title(self) -> Caption {
        match self {
            Performance => ("Performance", "Продуктивність"),
            History => ("App history", "Історія програм"),
            Startup => ("Startup", "Автозавантаження"),
            Users => ("Users", "Користувачі"),
            Details => ("Details", "Подробиці"),
            Services => ("Services", "Служби"),
            Network => ("Network", "Мережа"),
            Storage => ("Storage", "Накопичувачі"),
            Hardware => ("Hardware", "Обладнання"),
            Sensors => ("Sensors", "Датчики"),
            System => ("System info", "Відомості про систему"),
            Tweaks => ("Windows settings", "Параметри Windows"),
            Settings => ("Settings", "Параметри"),
        }
    }

    pub(super) fn mark(self) -> &'static str {
        match self {
            Performance => "\u{e9d9}",
            History => "\u{e81c}",
            Startup => "\u{e945}",
            Users => "\u{e716}",
            Details => "\u{f168}",
            Services => "\u{e9e9}",
            Network => "\u{e968}",
            Storage => "\u{eda2}",
            Hardware => "\u{eea1}",
            Sensors => "\u{e9ca}",
            System => "\u{e946}",
            Tweaks => "\u{f0e2}",
            Settings => "\u{e713}",
        }
    }

    pub(super) fn columns(self) -> (&'static [Caption], &'static [usize]) {
        match self {
            Performance | Tweaks | Settings => (&[], &[]),
            History => (
                &[
                    ("App", "Програма"),
                    ("Foreground", "У фокусі"),
                    ("CPU time", "Час процесора"),
                    // With everything else that a program reads, see `hint`.
                    ("Data read", "Прочитано даних"),
                    ("Data written", "Записано даних"),
                    ("Path", "Шлях"),
                ],
                &[1, 2, 3, 4],
            ),
            Startup => (
                &[
                    ("App", "Програма"),
                    ("Publisher", "Видавець"),
                    ("Now", "Зараз"),
                    ("Status", "Стан"),
                    ("Starts for", "Для кого"),
                ],
                &[],
            ),
            Users => (
                &[
                    ("Process", "Процес"),
                    ("PID", "PID"),
                    ("Status", "Стан"),
                    ("CPU", "CPU"),
                    ("Memory", "Пам’ять"),
                    ("GPU", "GPU"),
                    ("All I/O", "Ввід-вивід"),
                ],
                &[1, 3, 4, 5, 6],
            ),
            Details => (
                &[
                    ("Name", "Назва"),
                    ("PID", "PID"),
                    ("Status", "Стан"),
                    ("User name", "Користувач"),
                    ("CPU", "CPU"),
                    ("Memory", "Пам’ять"),
                    ("Handles", "Дескриптори"),
                    ("Threads", "Потоки"),
                    ("Base priority", "Пріоритет"),
                    ("Architecture", "Архітектура"),
                    ("CPU time", "Час процесора"),
                    ("Data read", "Прочитано даних"),
                    ("Data written", "Записано даних"),
                    ("Started", "Запущено"),
                    ("Path", "Шлях"),
                    ("Description", "Опис"),
                ],
                &[1, 4, 5, 6, 7, 10, 11, 12],
            ),
            Services => (
                &[
                    ("Name", "Назва"),
                    ("Description", "Опис"),
                    ("PID", "PID"),
                    ("Status", "Стан"),
                    ("Startup type", "Тип запуску"),
                    ("Log on as", "Обліковий запис"),
                ],
                &[2],
            ),
            Network => (
                &[
                    ("App", "Програма"),
                    ("PID", "PID"),
                    ("Protocol", "Протокол"),
                    ("Remote address", "Віддалена адреса"),
                    ("Local address", "Локальна адреса"),
                    ("Status", "Стан"),
                ],
                &[1],
            ),
            // The rows are drawn as a whole, a screen reader has the columns.
            Storage => (
                &[
                    ("Volume", "Том"),
                    ("Free", "Вільно"),
                    ("Size", "Розмір"),
                    ("Used", "Зайнято"),
                    ("File system", "Файлова система"),
                    ("Recycle Bin", "Кошик"),
                    ("Disk", "Диск"),
                    ("Warning", "Попередження"),
                ],
                &[1, 2, 3, 5],
            ),
            Hardware => {
                const FACT: Caption = ("Details", "Характеристики");
                const PAGE: Caption = ("Opens", "Відкриває");
                let columns = &[
                    ("Device", "Пристрій"),
                    FACT,
                    FACT,
                    FACT,
                    FACT,
                    FACT,
                    FACT,
                    PAGE,
                ];
                (columns, &[])
            }
            Sensors => (
                &[
                    ("Sensor", "Датчик"),
                    ("Now", "Зараз"),
                    ("Minimum", "Найменше"),
                    ("Average", "Середнє"),
                    ("Maximum", "Найбільше"),
                    ("Last 60 seconds", "Останні 60 секунд"),
                ],
                &[1, 2, 3, 4],
            ),
            System => (&[("Item", "Елемент"), ("Value", "Значення")], &[]),
        }
    }

    pub(super) fn widths(self, width: i32) -> Vec<i32> {
        // The volumes are drawn by this program and have no such bar.
        let width = if self == Storage {
            width
        } else {
            without_bar(width)
        };
        // The usual widths, and what the names and the values need.
        let (fixed, least): (&[i32], &[i32]) = match self {
            Performance | Tweaks | Settings => return Vec::new(),
            // A path that shows only its first folders says nothing.
            History if width < 1200 => {
                (&[372, 137, 199, 212, 227, 0], &[200, 116, 100, 104, 104, 0])
            }
            History => (
                &[340, 137, 160, 170, 170, 379],
                &[200, 137, 150, 150, 150, 300],
            ),
            Startup => (&[400, 330, 216, 210, 200], &[210, 170, 170, 150, 168]),
            Users => {
                // The name takes the rest, as in the list of processes.
                let part = |n: i32| n * width / 1356;
                // A suspended process says so after its name. The speeds go
                // away first, as on the card and in the list of processes.
                let mut widths = if width < 734 {
                    vec![0, 0, 0, 72, 110, 72, 0]
                } else if width < 850 {
                    vec![0, 66, 0, 72, 110, 72, 0]
                } else if width < 900 {
                    vec![0, 66, 0, 72, 110, 72, 106]
                } else {
                    vec![0, 90, 0, part(130).max(92), part(222), part(223), part(221)]
                };
                widths[0] = (width - widths.iter().sum::<i32>()).max(130);
                return widths;
            }
            // The user can choose others.
            Details => return Fields::default().widths(width, false),
            // What a service does needs the most words.
            Services => (
                &[390, 434, 84, 116, 205, 172],
                &[280, 250, 84, 116, 205, 172],
            ),
            Network => (
                &[355, 98, 230, 227, 215, 168],
                &[254, 78, 169, 152, 150, 133],
            ),
            // The rows are drawn as a whole.
            Storage => {
                // Four times anything stays whole at every scale of Windows.
                let mut widths = vec![width / 32 * 4; 8];
                widths[0] += width - widths.iter().sum::<i32>();
                return widths;
            }
            Hardware => return hardware::widths(width),
            Sensors => {
                // The values stand beside their names. The chart has the rest,
                // and never less than a third.
                let (value, least, average) = match width {
                    // The limit beside a name says more than the lowest value.
                    ..NARROW => (86, 0, 0),
                    NARROW..900 => (86, 86, 0),
                    900..1200 => (100, 100, 0),
                    _ => (118, 118, 118),
                };
                let values = 2 * value + least + average;
                let name = (width * 2 / 3 - values).clamp(130, 330);
                let chart = width - name - values;
                return vec![name, value, least, average, value, chart];
            }
            // The names of programs and of failures are long, their dates short.
            System => (&[360, 230], &[360, 230]),
        };
        let (mut widths, mut least) = (fixed.to_vec(), least.to_vec());
        let (room, mut all) = (width, widths.iter().sum::<i32>());
        // In a narrow window every column gives a part of its width, and before
        // that is too much the less important ones go. Other tables scroll.
        let spare: &[usize] = match self {
            History => &[5, 4, 3],
            Startup => &[4, 1],
            Services => &[5, 2, 4],
            Network => &[4, 1, 2],
            _ => &[],
        };
        for &n in spare {
            if room >= (all * 7 / 10).max(least.iter().sum()) {
                break;
            }
            all -= std::mem::take(&mut widths[n]);
            least[n] = 0;
        }
        if room >= all {
            super::fields::widen(&mut widths, room);
        } else if self != System {
            super::fields::narrow(&mut widths, &least, room);
        }
        widths
    }

    /// Where the table begins, the height of its header and its own measures.
    fn table(self) -> (i32, usize, Grid) {
        let grid = Grid {
            row: 40,
            icon: 22,
            name: 54,
            head: 54,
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
        match self {
            History => (
                148,
                39,
                Grid {
                    row: size::ROW_STEP,
                    trail: 26,
                    path: Some(5),
                    ..grid
                },
            ),
            Startup => (
                148,
                39,
                Grid {
                    row: size::ROW_STEP,
                    ..grid
                },
            ),
            Details => (
                148,
                39,
                Grid {
                    row: size::ROW_STEP,
                    trail: 26,
                    ..grid
                },
            ),
            Services => (
                148,
                39,
                Grid {
                    row: size::ROW_STEP,
                    trail: 26,
                    ..grid
                },
            ),
            Network => (
                150,
                38,
                Grid {
                    row: 35,
                    icon: 32,
                    name: 65,
                    head: 65,
                    trail: 35,
                    ..grid
                },
            ),
            // Beside the processes, without a header.
            Storage => (
                150,
                0,
                Grid {
                    row: controls::meter::ROW,
                    ..grid
                },
            ),
            // Blocks instead of rows, without a header.
            Hardware => (142, 0, grid),
            Sensors => (
                148,
                43,
                Grid {
                    row: 46,
                    icon: 51,
                    // In line with the names of the devices.
                    name: 81,
                    head: 81,
                    lead: 6,
                    inset: 9,
                    trail: 24,
                    end: 26,
                    strong: false,
                    large: true,
                    ..grid
                },
            ),
            // The first row stands under a card with the session.
            Users => (
                148,
                38,
                Grid {
                    row: size::ROW_STEP,
                    icon: 32,
                    name: 64,
                    head: 64,
                    trail: 37,
                    ..grid
                },
            ),
            // Its rows have no marks.
            System => (
                system::TOP + 10,
                38,
                Grid {
                    head: 20,
                    trail: 26,
                    ..grid
                },
            ),
            _ => (150, 38, Grid { trail: 26, ..grid }),
        }
    }

    /// The order of the lines has a meaning and stays.
    pub(super) fn fixed(self) -> bool {
        matches!(self, Hardware | Sensors | System | Storage)
    }

    /// The cells that the search field looks at. The last text is a path for
    /// the pages of programs. The other pages lead to one that has lines.
    pub(super) fn searched(self) -> &'static [usize] {
        match self {
            History => &[0, 5],
            Startup => &[0, 1],
            Details => &[0, 1, 15, 14],
            Services => &[0, 1, 2],
            Users => &[0, 1],
            Network => &[0, 1, 2, 3, 4],
            Storage => &[0],
            Hardware => &[0, 1, 2, 3, 4, 5, 6],
            Sensors => &[0],
            Performance | System | Tweaks | Settings => &[],
        }
    }

    /// The rest changes only by itself or by a command of this page.
    fn live(self) -> bool {
        matches!(
            self,
            Performance | Users | Details | Services | Network | Sensors
        )
    }

    pub(super) fn cue(self) -> Caption {
        match self {
            Performance | Hardware | Sensors | System => (
                "Search hardware and sensors   ·   Ctrl F",
                "Пошук обладнання й датчиків   ·   Ctrl F",
            ),
            History => (
                "Search by name or path   ·   Ctrl F",
                "Пошук за назвою або шляхом   ·   Ctrl F",
            ),
            Startup => (
                "Search by name or command   ·   Ctrl F",
                "Пошук за назвою або командою   ·   Ctrl F",
            ),
            Services => (
                "Search by name, description, or PID   ·   Ctrl F",
                "Пошук за назвою, описом або PID   ·   Ctrl F",
            ),
            Details => PROCESSES_CUE,
            _ => PROGRAMS_CUE,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Cell {
    Text(String),
    Number(String, u64),
    Missing,
}

impl Cell {
    fn number(n: u64) -> Self {
        Self::Number(n.to_string(), n)
    }

    fn maybe(text: Option<String>) -> Self {
        text.map_or(Self::Missing, Self::Text)
    }

    fn shown(&self) -> &str {
        match self {
            Self::Text(text) | Self::Number(text, _) => text,
            Self::Missing => "—",
        }
    }

    /// Missing values stay at the end in both directions.
    fn compare(&self, other: &Self, descending: bool) -> Ordering {
        let order = match (self, other) {
            (Self::Missing, Self::Missing) => return Ordering::Equal,
            (Self::Missing, _) => return Ordering::Greater,
            (_, Self::Missing) => return Ordering::Less,
            (Self::Number(_, a), Self::Number(_, b)) => a.cmp(b),
            (a, b) => by_letters(a.shown(), b.shown()),
        };
        if descending { order.reverse() } else { order }
    }
}

enum Subject {
    Service(Service),
    Startup(Entry),
    /// One process, or a program with several of them.
    Process(Box<Row>),
    /// Names the sensors below it.
    Device(Kind),
    Part(hardware::Part, Rc<Spec>, Option<hardware::Counter>),
    Sensor(Gauge),
    Connection(network::Link),
    /// A program of the history, whose path is the key of the line.
    Program,
    Overview(system::Entry),
    Other,
}

/// How the line of a sensor looks.
struct Gauge {
    kind: Kind,
    curve: Runs,
    /// What the device says about the sensor, after its name.
    limit: String,
    /// The value has reached a limit of the device.
    alarm: Option<u32>,
    /// The lowest and the highest value with their time.
    moments: [String; 2],
}

struct Line {
    key: String,
    cells: Vec<Cell>,
    subject: Subject,
}

impl Line {
    /// The key of a process begins with it. As text 10 would come before 9.
    fn pid(&self) -> Option<u32> {
        self.key.split([' ', '\n']).next()?.parse().ok()
    }

    /// Whether every word of a query in lower case is somewhere in this line. A
    /// number has to be the whole PID.
    fn found(&self, section: Section, query: &str, model: &Model) -> bool {
        let companies = &model.companies;
        let company = match (section, section.searched().last()) {
            (History | Details, Some(&path)) => companies.get(Path::new(self.cells[path].shown())),
            _ => match &self.subject {
                Subject::Process(row) => row.image.as_ref().and_then(|i| companies.get(i)),
                Subject::Connection(link) => link.program.as_ref().and_then(|p| companies.get(p)),
                _ => None,
            },
        };
        let file = match &self.subject {
            Subject::Connection(link) => link.file.as_deref(),
            // Stands below the table, and only for the chosen line.
            Subject::Startup(entry) => Some(&*entry.command),
            // Stands after the name. That one runs, as nearly all do, is no
            // answer to a word.
            Subject::Process(row) if section == Details && (row.hung || row.paused > 0) => {
                Some(self.cells[fields::STATE].shown())
            }
            _ => None,
        };
        // The program may have a better name in the table than its entry.
        let entry = match &self.subject {
            Subject::Startup(entry) => Some(&*entry.name),
            _ => None,
        };
        let cells = match &self.subject {
            // It sums up the lines below, which are searched themselves.
            Subject::Connection(_) if self.is_head() => &[0],
            _ => section.searched(),
        };
        let texts = cells.iter().filter_map(|&n| match &self.cells[n] {
            Cell::Text(text) => Some(&**text),
            _ => None,
        });
        // A number has another space before its unit than people type.
        let texts: Vec<_> = texts
            .chain([company.map(|c| &**c), file, entry].into_iter().flatten())
            .map(|text| text.to_lowercase().replace('\u{a0}', " "))
            .collect();
        let process = match &self.subject {
            Subject::Process(row) if section == Details => match row.key {
                Some(Key::Process(pid, started)) => Some((pid, Some(started))),
                _ => row.pid.map(|pid| (pid, None)),
            },
            _ => None,
        };
        let has = |word: &str| {
            let number =
                |&n: &usize| matches!(&self.cells[n], Cell::Number(text, _) if text == word);
            texts.iter().any(|text| text.contains(word))
                || cells.iter().any(number)
                || process.is_some_and(|p| model.clues.found(word, query, p))
        };
        has(query) || query.split_whitespace().all(has)
    }

    fn program(&self) -> Option<PathBuf> {
        match &self.subject {
            Subject::Startup(entry) => entry.program.clone(),
            Subject::Service(service) => service.about.program.clone(),
            _ => None,
        }
    }

    /// Of the lines below it, up to the next one.
    fn is_head(&self) -> bool {
        match &self.subject {
            Subject::Process(row) => row.group.is_some(),
            Subject::Connection(link) => link.role == network::Role::Head,
            subject => matches!(subject, Subject::Device(_)),
        }
    }

    fn is_suspended(&self) -> bool {
        matches!(&self.subject, Subject::Process(row) if row.paused > 0)
    }

    /// A process or a connection below its program.
    fn is_child(&self) -> bool {
        match &self.subject {
            Subject::Process(row) => row.child,
            Subject::Connection(link) => link.role == network::Role::Child,
            _ => false,
        }
    }

    /// Neither below another line nor above others.
    fn is_alone(&self) -> bool {
        match &self.subject {
            Subject::Process(row) => !row.child && row.group.is_none(),
            Subject::Connection(link) => link.role == network::Role::Alone,
            _ => false,
        }
    }

    /// How many processes the line stands for.
    fn processes(&self) -> usize {
        match &self.subject {
            Subject::Process(row) if !row.child => row.group.map_or(1, |(count, _)| count),
            _ => 0,
        }
    }
}

pub(super) enum Data {
    /// The second value counts the places that could not be read.
    Startup(Vec<Entry>, usize),
    Users(Vec<Usage>, Sample),
    Details(Vec<Detail>, processes::System, Instant),
    Services(Vec<Service>),
    Network(Vec<(Connection, Option<String>)>, Vec<network::Around>),
    Storage(Vec<Disk>, Vec<Volume>, volumes::More),
    Hardware(Box<Devices>),
    System(Box<Overview>),
}

pub(super) struct Usage {
    pub session: Session,
    pub administrator: Option<bool>,
    pub members: Vec<processes::Process>,
}

/// What a command could not finish.
pub(super) enum Failure {
    Unchanged(io::Error),
    /// Nothing shows that the session is still the chosen one.
    OtherSession,
    /// The program of Windows did not start.
    NotOpened,
    NoStartup,
    NoSettings,
    /// These services were stopped and stay stopped.
    Partly(String, io::Error),
}

#[derive(Clone, Copy)]
enum Command {
    Start,
    Stop,
    Restart,
}

#[derive(Default)]
struct Page {
    lines: Vec<Line>,
    /// What the query leaves out.
    hidden: Vec<Line>,
    query: String,
    /// Stays while its line is hidden, no command works on it then.
    selected: Option<String>,
    sort: usize,
    descending: bool,
    /// The devices whose sensors are not shown, by the key of their line.
    folded: HashSet<String>,
    /// Every process stands below the one that started it.
    tree: bool,
    /// Places that the next order keeps, while the mouse is over the lines.
    before: HashMap<String, usize>,
    /// The order of all lines, while the query hides some of them.
    places: HashMap<String, usize>,
    /// The next reading makes the lines again also when it says nothing new:
    /// they have kept their places, or their words are in another language.
    stale: bool,
    /// Whether the lines were shown in high contrast, which has other words.
    contrast: bool,
    reading: bool,
    /// A command is running. A second one has to wait.
    busy: bool,
    /// How many lines there are, in words.
    count: String,
    read: bool,
    unread: usize,
    error: Option<String>,
}

pub(super) struct Sections {
    pub(super) shown: Option<Section>,
    pub(super) system: Option<Box<Overview>>,
    pub(super) columns: Columns,
    pub(super) publishers: Publishers,
    users: Vec<Usage>,
    /// The one on the card, also when it has ended.
    session: Option<Session>,
    /// The programs of a session that show their processes.
    unfolded: HashSet<PathBuf>,
    pub(super) around: Vec<network::Around>,
    talk: network::Talk,
    pub(super) drives: volumes::Drives,
    /// What kind of computer this is, for the Hardware page.
    computer: String,
    pages: [Page; COUNT as usize],
    launch: launch::Launch,
    pub(super) tweaks: tweaks::Shown,
    /// When one click on a line has opened another page.
    pub(super) led: Option<u32>,
    /// Groups of the navigation column that the user has closed. A window too
    /// low for their captions shows all pages.
    closed: [bool; 2],
}

impl Default for Sections {
    fn default() -> Self {
        let mut pages: [Page; COUNT as usize] = Default::default();
        let history = &mut pages[History as usize];
        // The programs in use for the longest time come first.
        (history.sort, history.descending) = (1, true);
        let services = &mut pages[Services as usize];
        (services.sort, services.descending) = (STATUS, true);
        let details = &mut pages[Details as usize];
        (details.sort, details.descending) = (4, true);
        let users = &mut pages[Users as usize];
        (users.sort, users.descending) = (3, true);
        let network = &mut pages[Network as usize];
        (network.sort, network.descending) = (network::STATE, true);
        Self {
            shown: None,
            system: None,
            columns: Default::default(),
            publishers: Default::default(),
            users: Default::default(),
            session: None,
            unfolded: Default::default(),
            around: Default::default(),
            talk: Default::default(),
            drives: Default::default(),
            computer: String::new(),
            pages,
            launch: Default::default(),
            tweaks: Default::default(),
            led: None,
            closed: Default::default(),
        }
    }
}

impl Sections {
    /// The settings have changed, and with them maybe the words of all pages.
    pub(super) fn renew(&mut self) {
        self.pages.iter_mut().for_each(|page| page.stale = true);
    }
}

/// The number of processes, and how many of them are suspended.
pub(super) fn with_suspended(win: &Window, all: String, paused: usize) -> String {
    match paused {
        0 => all,
        n if win.uk() => format!("{all}, призупинено {n}"),
        n => format!("{all}, {n} suspended"),
    }
}

pub(super) fn denied(error: &io::Error) -> bool {
    // Windows reports the same refusal as a plain code and as an HRESULT.
    matches!(error.raw_os_error(), Some(5 | -2_147_024_891))
}

pub(super) fn read(
    section: Section,
    monitor: &Mutex<Option<engines::Monitor>>,
) -> io::Result<Data> {
    if scene::on()
        && let Some(data) = scene::section(section)
    {
        return Ok(data);
    }
    Ok(match section {
        Performance | History | Sensors | Tweaks | Settings => {
            return Err(io::ErrorKind::Unsupported.into());
        }
        Startup => {
            let mut entries = Vec::new();
            let mut unread = 0;
            for source in Source::ALL {
                match startup::list(source) {
                    Ok(found) => entries.extend(found),
                    Err(_) => unread += 1,
                }
            }
            Data::Startup(entries, unread)
        }
        Users => {
            let mut usage: Vec<_> = sessions::list()?
                .into_iter()
                .map(|session| Usage {
                    administrator: sessions::administrator(&session.user),
                    session,
                    members: Vec::new(),
                })
                .collect();
            let sample = reading::sample(monitor)?;
            for process in &sample.rows {
                let owner = sample.system.sessions.get(&process.pid);
                if let Some(user) = usage.iter_mut().find(|u| Some(&u.session.id) == owner) {
                    user.members.push(process.clone());
                }
            }
            Data::Users(usage, sample)
        }
        Details => {
            let (rows, mut system) = details::list()?;
            system.windows = foreground::windows();
            Data::Details(rows, system, Instant::now())
        }
        Services => Data::Services(services::list()?),
        Network => {
            let names = processes::names()?;
            Data::Network(
                connections::list()?
                    .into_iter()
                    .map(|c| (c, names.get(&c.pid).cloned()))
                    .collect(),
                network::around(),
            )
        }
        Storage => volumes::read(),
        Hardware => Data::Hardware(Box::new(hardware::read())),
        System => Data::System(Box::new(system::read())),
    })
}

fn run(command: Command, name: &str, dependents: &[String]) -> Result<(), Failure> {
    // Stopped here and not started again.
    let mut down: Vec<&str> = Vec::new();
    let mut work = || -> io::Result<()> {
        if matches!(command, Command::Start) {
            return start(name);
        }
        for name in dependents.iter().map(String::as_str).chain([name]) {
            stop(name)?;
            down.push(name);
        }
        if matches!(command, Command::Restart) {
            while let Some(name) = down.last() {
                start(name)?;
                down.pop();
            }
        }
        Ok(())
    };
    work().map_err(|error| match down.as_slice() {
        [] => Failure::Unchanged(error),
        names => Failure::Partly(names.join("\n"), error),
    })
}

type Result<T, E = Error> = std::result::Result<T, E>;

/// What a table says when the search leaves nothing of it.
pub(super) fn no_matches(win: &Window) -> [&'static str; 3] {
    [
        "\u{f002}",
        win.tr("No matches", "Збігів немає"),
        win.tr("Esc clears the search", "Esc очищає пошук"),
    ]
}

fn process_state(win: &Window, row: &Row) -> &'static str {
    match (row.paused > 0, row.efficient) {
        _ if row.hung => win.tr("Not responding", "Не відповідає"),
        (true, _) => win.tr("Suspended", "Призупинено"),
        (_, true) => win.tr("Efficiency", "Ефективність"),
        _ => win.tr("Running", "Працює"),
    }
}

/// CPU, working set, GPU and traffic. Without a value for every process the sum
/// is only the least that the session uses.
fn load_cells(win: &Window, load: [Option<u64>; 4], partial: [bool; 4]) -> [Cell; 4] {
    let texts: [fn(&Window, u64) -> String; 4] = [
        |win, n| percent(Some(n as u32), win.uk()),
        |win, n| rows::megabytes(n as usize, win.uk()),
        |win, n| percent(Some(n as u32), win.uk()),
        |win, n| performance::bytes(win, n as f64),
    ];
    std::array::from_fn(|i| {
        load[i].map_or(Cell::Missing, |n| {
            let sign = if partial[i] { "≥\u{a0}" } else { "" };
            Cell::Number(format!("{sign}{}", texts[i](win, n)), n)
        })
    })
}

fn detail_lines(
    win: &Window,
    details: Vec<Detail>,
    system: &processes::System,
    model: &Model,
) -> Vec<Line> {
    details
        .into_iter()
        .map(|d| {
            let p = d.process;
            let started = p.started;
            let cpu = started.and_then(|s| model.cpu(&Key::Process(p.pid, s)));
            let memory = p.working_set.map(|n| n as u64);
            let number = |n: u32| Cell::Number(rows::grouped(n.into(), win.uk()), n.into());
            let text = |t: Option<&str>| Cell::maybe(t.map(str::to_owned));
            let row = Row {
                paused: system.paused.contains(&p.pid).into(),
                hung: system.windows.get(&p.pid) == Some(&true),
                place: Place {
                    parent: d.parent,
                    ..Default::default()
                },
                ..Row::sample(&p, cpu)
            };
            let state = process_state(win, &row);
            let bytes = |n: usize| {
                p.bytes.map_or(Cell::Missing, |b| {
                    Cell::Number(performance::size(win, b[n] as f64), b[n])
                })
            };
            let time = |ticks: u64| {
                let s = ticks / 10_000_000;
                format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
            };
            let date = started.and_then(|at| local::short_filetime(at, win.uk()));
            // Many processes have the same file. Its services tell them apart.
            let about = match d.services.is_empty() {
                true => Some(model.title(p.pid, &p.name)).filter(|title| *title != p.name),
                false => Some(d.services.join(", ")),
            };
            Line {
                key: format!("{}\n{started:?}", p.pid),
                cells: vec![
                    Cell::Text(p.name.clone()),
                    Cell::number(p.pid.into()),
                    Cell::Text(state.into()),
                    Cell::maybe(d.user.map(|name| service::account(win, &name))),
                    cpu.map_or(Cell::Missing, |n| {
                        Cell::Number(percent(cpu, win.uk()), n.into())
                    }),
                    memory.map_or(Cell::Missing, |n| {
                        Cell::Number(rows::megabytes(n as usize, win.uk()), n)
                    }),
                    p.handles.map_or(Cell::Missing, number),
                    number(p.threads),
                    text(d.priority.map(|p| control::label(win, p))),
                    text(d.architecture),
                    p.cpu_ticks
                        .map_or(Cell::Missing, |n| Cell::Number(time(n), n)),
                    bytes(0),
                    bytes(1),
                    date.zip(started)
                        .map_or(Cell::Missing, |(text, at)| Cell::Number(text, at)),
                    Cell::maybe(p.image.as_ref().map(|i| i.display().to_string())),
                    Cell::maybe(about),
                ],
                subject: Subject::Process(Box::new(row)),
            }
        })
        .collect()
}

/// Powers of 1024 under the names that Windows itself uses.
pub(super) fn capacity(win: &Window, bytes: u64) -> String {
    let gigabytes = bytes as f64 / 1_073_741_824.0;
    if gigabytes < 1.0 {
        return performance::size(win, bytes as f64);
    }
    let text = if gigabytes >= 1000.0 {
        let text = format!("{:.2}", gigabytes / 1024.0);
        let text = text.trim_end_matches('0').trim_end_matches('.');
        format!("{text} {}", win.tr("TB", "ТБ"))
    } else if gigabytes >= 10.0 || gigabytes.fract() == 0.0 {
        format!("{gigabytes:.0} {}", win.tr("GB", "ГБ"))
    } else {
        format!("{gigabytes:.1} {}", win.tr("GB", "ГБ"))
    };
    amount(win.uk(), text)
}

/// A narrower table of the sensors has no lowest values.
const NARROW: i32 = 760;

/// In high contrast Windows draws the scroll bar of a table beside its columns.
pub(super) fn without_bar(width: i32) -> i32 {
    width - if controls::high_contrast() { 18 } else { 0 }
}

fn disk_text(win: &Window, disk: &Disk) -> String {
    let number = format!("{} {}", win.tr("Disk", "Диск"), disk.number);
    [
        disk.model.clone().or(Some(number)),
        disk.size.map(|n| capacity(win, n)),
        disk.bus.map(str::to_owned),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("   ·   ")
}

/// Names as people know them, without the marks and the legal form.
pub(super) fn tidy(name: String) -> String {
    let name = name
        .replace("ASUSTeK COMPUTER INC.", "ASUS")
        .replace("(TM)", "")
        .replace("(R)", "");
    let name = name
        .split_once("-Core Processor")
        .map_or(&*name, |(name, _)| {
            name.trim_end_matches(|c: char| c.is_ascii_digit())
        });
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn system_lines(win: &Window, overview: &Overview) -> Vec<Line> {
    overview
        .lines(win)
        .into_iter()
        .enumerate()
        .map(|(n, (name, value, entry))| Line {
            key: n.to_string(),
            cells: vec![Cell::Text(name), Cell::Text(value)],
            subject: Subject::Overview(entry),
        })
        .collect()
}

impl Page {
    /// Nothing is known, and the last reading failed.
    fn failed(&self) -> bool {
        !self.read && self.error.is_some()
    }

    fn sort(&mut self) {
        let (column, descending) = (self.sort, self.descending);
        let before = std::mem::take(&mut self.before);
        // New lines go below the known ones.
        let place = |line: &Line| before.get(&line.key).copied().unwrap_or(usize::MAX);
        // The key of these is not the name that their line begins with.
        fn title(line: &Line) -> Option<&str> {
            use Subject::{Connection, Process, Program, Service, Startup};
            let named = matches!(
                line.subject,
                Service(_) | Startup(_) | Program | Process(_) | Connection(_)
            );
            named.then(|| line.cells[0].shown())
        }
        let titled = |a: &Line, b: &Line| match (title(a), title(b)) {
            (Some(a), Some(b)) => by_letters(a, b),
            (a, b) => a.is_some().cmp(&b.is_some()),
        };
        // Many programs were never in front. The busiest of them come first.
        let busier = |a: &Line, b: &Line| match (&a.subject, &b.subject) {
            (Subject::Program, Subject::Program) => a.cells[2].compare(&b.cells[2], true),
            _ => Ordering::Equal,
        };
        let order = |a: &Line, b: &Line| {
            (place(a).cmp(&place(b)))
                .then_with(|| a.cells[column].compare(&b.cells[column], descending))
                .then_with(|| busier(a, b))
                .then_with(|| titled(a, b))
                .then_with(|| (a.pid(), &a.key).cmp(&(b.pid(), &b.key)))
        };
        if !self.lines.iter().any(Line::is_child) {
            return self.lines.sort_by(order);
        }
        // The processes stay below their program.
        let mut blocks: Vec<Vec<Line>> = Vec::new();
        for line in std::mem::take(&mut self.lines) {
            match blocks.last_mut().filter(|_| line.is_child()) {
                Some(block) => block.push(line),
                None => blocks.push(vec![line]),
            }
        }
        for block in &mut blocks {
            block[1..].sort_by(order);
        }
        blocks.sort_by(|a, b| order(&a[0], &b[0]));
        self.lines = blocks.into_iter().flatten().collect();
    }

    /// Shows the lines that fit the query, in order.
    fn narrow(&mut self, section: Section, model: &Model) {
        self.lines.append(&mut self.hidden);
        // A line that was hidden goes back below its device or program.
        let places = std::mem::take(&mut self.places);
        if !places.is_empty() {
            self.lines.sort_by_key(|line| places.get(&line.key));
        }
        if !section.fixed() {
            self.sort();
        }
        let query = self.query.trim().to_lowercase().replace('\u{a0}', " ");
        if section == Details && self.tree {
            return self.grow(&query, model);
        }
        if section == Storage || query.is_empty() && self.folded.is_empty() {
            return;
        }
        let keys = self.lines.iter().map(|line| line.key.clone());
        self.places = keys.zip(0..).collect();
        // The head of a tree stays with what was found below it, and all that
        // is below a head that was found.
        let mut found: Vec<_> = self
            .lines
            .iter()
            .map(|line| line.found(section, &query, model))
            .collect();
        let mut head = None;
        for (n, line) in self.lines.iter().enumerate() {
            if line.is_alone() {
                head = None;
            }
            if query.is_empty() {
                // Only a search looks at what is folded.
                if line.is_head() {
                    head = Some((n, !self.folded.contains(&line.key)));
                }
                found[n] = line.is_head() || head.is_none_or(|(_, open)| open);
                continue;
            }
            if line.is_head() {
                head = Some((n, found[n]));
            } else if let Some((at, whole)) = head {
                found[n] |= whole;
                found[at] |= found[n];
            }
        }
        let mut found = found.into_iter();
        (self.lines, self.hidden) = std::mem::take(&mut self.lines)
            .into_iter()
            .partition(|_| found.next().unwrap_or_default());
    }

    /// The next sorting leaves the lines where they are.
    fn hold(&mut self) {
        let keys = self.lines.iter().map(|l| l.key.clone());
        self.before = keys.zip(0..).collect();
    }

    fn fill(&mut self, lines: Vec<Line>) {
        self.lines = lines;
        self.hidden.clear();
        self.places.clear();
    }

    fn is_folded(&self, key: &str) -> bool {
        self.query.trim().is_empty() && self.folded.contains(key)
    }

    /// Whether the selected line still exists.
    fn known(&self) -> bool {
        let mut lines = self.lines.iter().chain(&self.hidden);
        lines.any(|line| self.selected.as_ref() == Some(&line.key))
    }

    fn index(&self) -> Option<usize> {
        let key = self.selected.as_ref()?;
        self.lines.iter().position(|line| line.key == *key)
    }

    fn subject(&self) -> Option<&Subject> {
        Some(&self.lines[self.index()?].subject)
    }
}

/// The room of the title of a page with the space after it.
fn title_width(title: &str) -> i32 {
    // Without the own font every letter takes about this much.
    let letters = || 11 * title.chars().count() as i32;
    14 + controls::title_width(title).unwrap_or_else(letters)
}

/// The width of a command at the top of a page, the `n`th from the left.
fn label_width(win: &Window, section: Section, n: usize, name: &str, mark: bool) -> i32 {
    let wide = |name| foot::command_width(win, name, mark);
    match (section, n) {
        // The word changes with the chosen line, the place does not.
        (Startup, 1) => {
            wide(win.tr("Enable", "Увімкнути")).max(wide(win.tr("Disable", "Вимкнути")))
        }
        _ => wide(name),
    }
}

fn group_title(win: &Window, group: usize) -> &'static str {
    match group {
        0 => win.tr("Manage", "Керування"),
        _ => win.tr("System", "Система"),
    }
}

pub(super) fn create(win: &mut Window) -> windows::core::Result<()> {
    for id in ACTIONS.chain(performance::PERIODS) {
        win.button(id, "")?;
    }
    // What stands over a table comes before it for Tab as well.
    performance::create(win)?;
    for section in Section::ALL
        .into_iter()
        .filter(|s| !matches!(s, Performance | Tweaks | Settings))
    {
        win.later(section.list(), move |win| {
            let (list, (columns, numeric)) = (section.list(), section.columns());
            win.list(list, columns, numeric)?;
            let name = match section {
                Storage => volumes::VOLUMES,
                _ => section.title(),
            };
            win.name_table(list, name);
            match section {
                Details => controls::movable_columns(win.child(list)),
                Hardware => win.tall_rows(list),
                _ => {}
            }
            Ok(())
        });
    }
    activity::create(win);
    volumes::create(win)?;
    system::create(win)?;
    settings::create(win)?;
    tweaks::create(win)?;
    launch::create(win);
    Ok(())
}

impl Sections {
    pub(super) fn start_as_tree(&mut self) {
        self.pages[Details as usize].tree = true;
    }

    pub(super) fn reads(&self, section: Section) -> bool {
        self.pages[section as usize].reading
    }

    pub(super) fn query(&self, section: Section) -> String {
        self.pages[section as usize].query.trim().to_lowercase()
    }
}

impl Manager {
    /// Whether this is the table of a page that lists single processes.
    pub(super) fn details_visible(&self, id: u16) -> bool {
        let shown = self.sections.shown;
        shown.is_some_and(|s| matches!(s, Details | Users) && id == s.list())
    }

    /// The arrows at both ends of the line of a device.
    pub(super) fn device_pointer(&mut self, win: &Window, row: usize, msg: &MSG) -> bool {
        let page = &mut self.sections.pages[Sensors as usize];
        let Some(line) = page.lines.get(row).filter(|line| line.is_head()) else {
            return false;
        };
        let x = i32::from(msg.lParam.0 as i16);
        if (win.px(10)..win.px(45)).contains(&x) {
            return self.fold(win, Sensors, row, None);
        }
        let mut r = RECT::default();
        let known = unsafe { GetClientRect(msg.hwnd, &mut r) }.is_ok();
        if !known || msg.hwnd != win.child(Sensors.list()) || x < r.right - win.px(50) {
            return false;
        }
        page.selected = Some(line.key.clone());
        self.open_sensor(win);
        true
    }

    /// Hides or shows what is below a device or a program.
    pub(super) fn fold(
        &mut self,
        win: &Window,
        section: Section,
        row: usize,
        open: Option<bool>,
    ) -> bool {
        let page = &mut self.sections.pages[section as usize];
        let branch = |line: &Line| line.place().is_some_and(|place| place.below.is_some());
        let line = page.lines.get(row);
        let Some(line) = line.filter(|line| line.is_head() || branch(line)) else {
            return false;
        };
        let key = line.key.clone();
        let now = !page.is_folded(&key);
        if open.unwrap_or(!now) == now {
            return true;
        }
        let head = Some(key.clone());
        if now {
            page.folded.insert(key);
        } else {
            page.folded.remove(&key);
        }
        page.narrow(section, &self.model);
        if page.selected.is_some() && page.index().is_none() {
            // The chosen line is out of sight now.
            page.selected = head;
        }
        if section == Sensors {
            self.layout(win);
        }
        self.render_section(win, section);
        true
    }

    /// The path of the selected program of the history.
    pub(super) fn chosen_program(&self) -> Option<PathBuf> {
        if self.sections.shown != Some(History) || self.properties.is_some() {
            return None;
        }
        let page = &self.sections.pages[History as usize];
        Some(page.lines.get(page.index()?)?.key.clone().into())
    }

    pub(super) fn chosen_process(&self) -> Option<&Row> {
        if self.sections.shown == Some(Storage) {
            return self.chosen_active();
        }
        match self.sections.pages[self.sections.shown? as usize].subject()? {
            Subject::Process(row) if row.group.is_none() => Some(row),
            _ => None,
        }
    }

    /// The places in a line that its table shows.
    pub(super) fn shown_columns(&self, section: Section) -> Vec<usize> {
        match section {
            Details => self.sections.columns.fields.shown(),
            _ => (0..section.columns().0.len()).collect(),
        }
    }

    /// The table must not stay in the order of a column that is gone.
    pub(super) fn sort_by_shown(&mut self) {
        let shown = self.shown_columns(Details);
        let page = self.page(Details);
        if !shown.contains(&page.sort) {
            (page.sort, page.descending) = (0, false);
            page.sort();
        }
    }

    pub(super) fn render_details(&mut self, win: &Window) {
        self.render_section(win, Details);
    }

    pub(super) fn sorted(&self, section: Section) -> (usize, bool) {
        let page = &self.sections.pages[section as usize];
        (page.sort, page.descending)
    }

    pub(super) fn sorted_details(&self) -> (usize, bool) {
        self.sorted(Details)
    }

    fn page(&mut self, section: Section) -> &mut Page {
        &mut self.sections.pages[section as usize]
    }

    pub(super) fn open_section(&mut self, win: &Window, section: Section) {
        if self.sections.user().is_none() {
            self.sections.session = None;
        }
        // Leaves the file panel and the properties with their own cleanup.
        self.leave(win, false);
        self.performance.board.release();
        // Whoever comes back has done with the settings of Windows.
        self.sections.launch.elsewhere = false;
        let page = self.page(Startup);
        if section == Startup && page.selected.is_none() {
            // The names that came since the reading have moved the lines.
            page.selected = page.lines.first().map(|l| l.key.clone());
        }
        self.sections.shown = Some(section);
        self.show_query(win);
        self.layout(win);
        self.render_section(win, section);
        self.read_section(win, section);
        if section == Storage {
            self.open_activity(win);
        }
        // A small window has the speeds under the title.
        if band::resource(section).is_some() {
            self.read_performance(win);
        }
        win.focus(self.section_content(win, section));
    }

    /// Ctrl+Tab also works without the navigation column.
    pub(super) fn next_section(&mut self, win: &Window, back: bool) {
        let count = usize::from(COUNT) + 1;
        let now = self.sections.shown.map_or(0, |s| s as usize + 1);
        let next = (now + if back { count - 1 } else { 1 }) % count;
        match next.checked_sub(1) {
            Some(n) => self.open_section(win, Section::ALL[n]),
            None => self.switch(win, false),
        }
    }

    pub(super) fn tick_section(&mut self, win: &Window, section: Section) {
        if sight::unseen(win) {
            return;
        }
        if section == Storage {
            self.read_activity();
            self.read_volumes_again(win);
            self.measure_folders(win);
        }
        if section == System {
            self.tick_system(win);
        }
        if section == Startup {
            self.read_launch();
            if self.sections.launch.elsewhere {
                self.read_section(win, section);
            }
        }
        if section.live() {
            self.read_section(win, section);
        }
    }

    pub(super) fn read_section(&mut self, win: &Window, section: Section) {
        self.page_read();
        if section == Details {
            self.apply_columns(win);
        }
        if section == Settings {
            return self.show_settings(win);
        }
        if section == Tweaks {
            return self.read_tweaks(win);
        }
        if section == Performance {
            self.read_side(win);
            return self.read_performance(win);
        }
        if section == History {
            return self.read_history(win);
        }
        if section == Sensors {
            return self.read_sensors(win);
        }
        if section == Startup {
            self.read_launch();
        }
        if self.page(section).reading {
            return;
        }
        let monitor = self.engines.clone();
        let started = self
            .jobs
            .submit(move || Reply::Section(section, read(section, &monitor)));
        self.page(section).reading = started;
        if !started {
            foot::say(
                win,
                win.tr(
                    "Could not start refresh.",
                    "Не вдалося запустити оновлення.",
                ),
            );
        }
    }

    /// The mouse goes to the name of the page and will rest there in a moment.
    pub(super) fn startup_pointer(&self, win: &Window, id: u16, msg: &MSG) {
        let read = self.sections.pages[Startup as usize].read;
        if msg.message == WM_MOUSEMOVE && id == NAV + Startup as u16 && !read {
            win.timer(FORESEE, 50);
        }
    }

    /// Reads the startup list and its publishers while the mouse rests on the
    /// name of the page: together the signatures take longer than a page may
    /// wait. Most people never open it, and all those files are large.
    pub(super) fn foresee_publishers(&mut self, win: &Window) {
        win.stop_timer(FORESEE);
        let page = &mut self.sections.pages[Startup as usize];
        let rests = controls::hovering(NAV + Startup as u16);
        if rests && !page.read && !page.reading && page.error.is_none() {
            let read = || Reply::Section(Startup, read(Startup, &Default::default()));
            page.reading = self.jobs.submit(read);
            self.read_launch();
        }
    }

    pub(super) fn show_sensors(&mut self, win: &Window) {
        let rows = self.sensors.shown(win);
        let page = self.page(Sensors);
        let before = page.lines.len();
        page.fill(Vec::new());
        for row in rows {
            if row.first {
                let mut cells = vec![Cell::Text(String::new()); 6];
                cells[0] = Cell::Text(tidy(row.device));
                page.lines.push(Line {
                    key: format!("{}\ndevice", row.key),
                    cells,
                    subject: Subject::Device(row.kind),
                });
            }
            let mut cells = vec![Cell::Text(match &*row.limit {
                "" => row.sensor.into(),
                limit => format!("{}, {limit}", row.sensor),
            })];
            cells.extend(row.values.map(Cell::maybe));
            // The chart has no text of its own.
            cells.push(Cell::Text(String::new()));
            page.lines.push(Line {
                key: row.key,
                cells,
                subject: Subject::Sensor(Gauge {
                    kind: row.kind,
                    curve: row.curve,
                    limit: row.limit,
                    alarm: row.alarm,
                    moments: row.moments,
                }),
            });
        }
        page.read = !page.lines.is_empty();
        page.error = None;
        let page = &mut self.sections.pages[Sensors as usize];
        page.narrow(Sensors, &self.model);
        // The remark stands right below the last line, and names a new device
        // also when it adds no line.
        let told = win.placed(BELOW).map(|_| win.value(BELOW));
        let other = !page.lines.is_empty() && told != self.sensors.missing(win);
        if page.lines.len() != before || other {
            self.layout(win);
        }
        self.render_section(win, Sensors);
    }

    fn read_history(&mut self, win: &Window) {
        if let Some(rows) = self.history_rows() {
            let lines = rows
                .into_iter()
                .map(|(path, totals)| {
                    let numbers = Self::history_cells(win, &totals);
                    let mut cells = vec![Cell::Text(days::name(&self.model.names, &path))];
                    cells.extend(numbers.map(|(text, n)| Cell::Number(text, n)));
                    cells.push(Cell::Text(path.display().to_string()));
                    Line {
                        key: path.display().to_string(),
                        cells,
                        subject: Subject::Program,
                    }
                })
                .collect();
            let page = self.page(History);
            page.fill(lines);
            page.read = true;
        }
        let page = &mut self.sections.pages[History as usize];
        page.narrow(History, &self.model);
        if !page.known() {
            page.selected = None;
        }
        let failed = self.history.error.clone();
        self.page(History).error = failed.filter(|_| !self.history.known());
        self.show_days(win);
        self.render_section(win, History);
    }

    pub(super) fn section_read(&mut self, win: &Window, section: Section, data: io::Result<Data>) {
        if let Ok(Data::Details(details, system, at)) = &data {
            // The model measures the CPU share between two samples.
            self.model.update(Sample {
                rows: details.iter().map(|d| d.process.clone()).collect(),
                system: system.clone(),
                at: *at,
                graphics: Default::default(),
            });
        }
        // Hardly ever is there a change, and without one nothing to draw.
        if let Ok(Data::Services(found)) = &data
            && self.page(section).same(found)
        {
            self.page(section).reading = false;
            if self.sections.shown == Some(section) {
                self.section_detail(win, section);
            }
            return;
        }
        let mut programs = Vec::new();
        let steady = self.pointing(section.list());
        let page = &mut self.sections.pages[section as usize];
        page.reading = false;
        page.stale = steady;
        page.contrast = controls::high_contrast();
        let before = page.read.then_some(page.lines.len());
        match data {
            Ok(data) => {
                page.unread = 0;
                let lines = match data {
                    Data::Startup(entries, unread) => {
                        page.unread = unread;
                        programs = entries.iter().filter_map(|e| e.program.clone()).collect();
                        let (launch, publishers) =
                            (&self.sections.launch, &self.sections.publishers);
                        launch.entries(win, entries, publishers, &self.model)
                    }
                    Data::Users(users, sample) => {
                        self.model.update(sample);
                        users::choose(&mut self.sections.session, &users);
                        self.sections.users = users;
                        let (users, chosen) = (&self.sections.users, &self.sections.session);
                        let user = users::shown(users, chosen.as_ref());
                        user.map_or_else(Vec::new, |user| {
                            users::lines(win, user, &self.sections.unfolded, &self.model)
                        })
                    }
                    Data::Details(details, system, _) => {
                        detail_lines(win, details, &system, &self.model)
                    }
                    Data::Services(services) => service::lines(win, services),
                    Data::Network(connections, around) => {
                        self.sections.around = around;
                        let (lines, talk) = network::lines(win, connections, &self.model);
                        self.sections.talk = talk;
                        page.close_programs(&lines);
                        lines
                    }
                    Data::Storage(disks, volumes, more) => {
                        let lines = volumes::lines(win, &disks, volumes, &more.bins);
                        self.sections.drives.take(disks, more.health);
                        lines
                    }
                    Data::Hardware(devices) => {
                        let computer = hardware::computer(win, &devices.firmware);
                        self.sections.computer = computer;
                        hardware::lines(win, &devices)
                    }
                    Data::System(overview) => {
                        let lines = system_lines(win, &overview);
                        self.sections.system = Some(overview);
                        lines
                    }
                };
                if steady {
                    page.hold();
                }
                if !page.read && self.sections.shown == Some(section) {
                    win.turn_page();
                }
                page.fill(lines);
                if page.tree && !page.folded.is_empty() {
                    let keys: HashSet<_> = page.lines.iter().map(|line| &line.key).collect();
                    page.folded.retain(|key| keys.contains(key));
                }
                page.narrow(section, &self.model);
                page.read = true;
                page.error = None;
                if !page.known() {
                    if section == Details && page.selected.is_some() {
                        self.several = Default::default();
                    }
                    page.selected = None;
                    let shown = self.sections.shown == Some(section);
                    if section == Hardware || section == Startup && shown {
                        // Hardware has no header that could show the focus, and
                        // more about a program stands below the table.
                        page.selected = page.lines.first().map(|l| l.key.clone());
                    }
                }
            }
            // The last good list stays readable beside the reason.
            Err(e) => page.error = Some(win.why(&e)),
        }
        if section == Details {
            self.keep_several(section.list());
        }
        if self.sections.shown == Some(section) {
            let page = self.page(section);
            let other = before != page.read.then_some(page.lines.len());
            if section == System || section == Storage && other {
                // The upper table is as high as its lines. The drawing of the
                // computer has its data from the layout.
                self.layout(win);
            }
            if section == Storage {
                self.measure_folders(win);
            }
            self.render_section(win, section);
            // Another page can choose a line before this one has any.
            if before.is_none()
                && let Some(row) = self.page(section).index()
            {
                win.reveal_row(section.list(), row);
            }
        }
        if section == Details {
            self.ask_clues(true);
        }
        if self.sections.launch.elsewhere {
            // The list comes again and again now. What is known stays known.
            for program in programs {
                self.ask_publisher(program);
            }
        } else if !programs.is_empty() {
            self.ask_publishers(programs);
        }
    }

    /// New numbers of the computer, as a drawing or as a table.
    pub(super) fn show_system(&mut self, win: &Window) {
        if let Some(overview) = &self.sections.system {
            let lines = system_lines(win, overview);
            self.page(System).fill(lines);
        }
        if !self.layout_system(win, &win.area(640)) {
            self.render_section(win, System);
        }
    }

    pub(super) fn render_section(&mut self, win: &Window, section: Section) {
        if section == Performance {
            return self.render_performance(win);
        }
        if section == Settings {
            return self.show_settings(win);
        }
        if section == Tweaks {
            return self.show_tweaks(win);
        }
        if section == Startup {
            self.fit_launch(win);
            self.render_launch(win);
        }
        let icons = self.icons.shared();
        let lines = &self.sections.pages[section as usize].lines;
        let shown = self.shown_columns(section);
        let mark = |line| self.mark(win, section, &shown, line);
        let marks: Vec<_> = lines.iter().map(mark).collect();
        let talk = network::summary(win, self.sections.talk);
        let disk = (section == Storage).then(|| self.storage_summary(win));
        let users = self.sections.users.iter();
        let sessions: Vec<_> = users.map(|u| u.session.user.clone()).collect();
        let page = self.page(section);
        let mut rows: Vec<Vec<String>> = page
            .lines
            .iter()
            .map(|line| {
                shown
                    .iter()
                    .map(|&n| line.cells[n].shown().to_owned())
                    .collect()
            })
            .collect();
        // Without smaller letters a second name needs brackets.
        let brackets = section == Services && controls::high_contrast();
        for (cells, mark) in rows.iter_mut().zip::<&Vec<Mark>>(&marks) {
            let end = mark.suffix.as_str();
            if brackets && !end.is_empty() {
                let name = cells[0].strip_suffix(end).unwrap_or(&cells[0]).trim_end();
                cells[0] = format!("{name} ({end})");
            } else if !cells[0].ends_with(end) {
                cells[0] = format!("{} {end}", cells[0]);
            }
        }
        // The field looks for processes there, not for one of a few volumes.
        let narrowed = section != Storage && !page.query.trim().is_empty();
        let processes = |lines: &[Line]| lines.iter().map(Line::processes).sum::<usize>();
        let (n, hidden) = match section {
            Users if narrowed => (processes(&page.lines), processes(&page.hidden)),
            Details if !narrowed => (rows.len() + page.hidden.len(), 0),
            _ => {
                let ways = page.lines.iter().filter(|line| line.is_way()).count();
                (rows.len() - ways, page.hidden.len() + ways)
            }
        };
        let (n, total) = (n as u64, (n + hidden) as u64);
        let failed = page.failed();
        let empty = rows.is_empty() && (page.read || failed);
        let nothing = self.history.nothing(win);
        let members = self.sections.user().map_or(0, |u| u.members.len()) as u64;
        let since = self.history_since(win.uk());
        let running = self.launch_summary(win);
        let (list, one) = (section.list(), self.page(section).index());
        let choice = self.chosen(list, one);
        let page = self.page(section);
        let rows = Rc::new(rows::Lines {
            rows,
            marks,
            icons,
            several: section == Details,
        });
        let sort = page.sort;
        controls::table(win.child(list), list, rows, &choice, false);
        if !section.fixed() {
            let at = shown.iter().position(|&n| n == sort);
            let at = at.unwrap_or(usize::MAX);
            controls::sorted(win.child(list), list, at, page.descending);
        }
        let words = match section {
            _ if !empty => None,
            History if failed || !narrowed => Some(nothing),
            _ if failed => Some([
                section.mark(),
                win.tr("Could not read this list", "Не вдалося прочитати список"),
                win.tr("F5 tries again", "F5 спробує ще раз"),
            ]),
            _ if narrowed => Some(no_matches(win)),
            Startup => Some([
                section.mark(),
                win.tr("No startup apps", "Програм в автозавантаженні немає"),
                "",
            ]),
            Network => Some([
                section.mark(),
                win.tr(
                    "No connections or open ports",
                    "Немає з’єднань і відкритих портів",
                ),
                "",
            ]),
            _ => None,
        };
        controls::vacant(win.child(list), list, words);
        let count = |en, uk: [&'static str; 3]| {
            if !narrowed {
                return format!("{n} {}", win.noun(n, en, uk));
            }
            let one = match section {
                Services => "служби",
                Details | Users => "процесу",
                _ => "програми",
            };
            let noun = win.noun(total, en, [one, uk[2], uk[2]]);
            format!("{n} {} {total} {noun}", win.tr("of", "з"))
        };
        let programs = ["програма", "програми", "програм"];
        // The parts of the line at the foot. A narrowed page counts in both.
        let part = match section {
            Startup => count(["app", "apps"], programs),
            Users if !narrowed => {
                let n = members;
                let noun = ["процес", "процеси", "процесів"];
                format!("{n} {}", win.noun(n, ["process", "processes"], noun))
            }
            Services => count(["service", "services"], ["служба", "служби", "служб"]),
            Network => network::count(win, page, narrowed),
            Hardware => count(["device", "devices"], ["пристрій", "пристрої", "пристроїв"]),
            Details | Users => count(["process", "processes"], ["процес", "процеси", "процесів"]),
            History => count(["app", "apps"], programs),
            Storage | Sensors | System | Performance | Tweaks | Settings => String::new(),
        };
        let summary = match section {
            _ if narrowed && !part.is_empty() => part.clone(),
            History => since.map_or_else(String::new, |day| {
                format!("{} {day}", win.tr("Records since", "Записи з"))
            }),
            Startup => running,
            Users if !page.read => String::new(),
            Users => {
                let users: HashSet<_> = sessions.iter().collect();
                let n = users.len() as u64;
                let noun = win.noun(
                    n,
                    ["signed-in user", "signed-in users"],
                    [
                        "користувач у системі",
                        "користувачі в системі",
                        "користувачів у системі",
                    ],
                );
                let all = sessions.len() as u64;
                if all == 1 {
                    let nobody = win.tr(
                        "Nobody else is signed in",
                        "Більше ніхто не ввійшов у систему",
                    );
                    nobody.into()
                } else if all == n {
                    format!("{n} {noun}")
                } else {
                    let sessions = ["сеанс", "сеанси", "сеансів"];
                    let sessions = win.noun(all, ["session", "sessions"], sessions);
                    format!("{n} {noun}, {all} {sessions}")
                }
            }
            Details if page.read => {
                let all = page.lines.iter().chain(&page.hidden);
                with_suspended(win, part.clone(), all.filter(|l| l.is_suspended()).count())
            }
            Details => String::new(),
            Services if page.read => {
                format!("{part}, {}", service::running(win, page.running()))
            }
            Services => String::new(),
            Network if page.read => talk,
            Network => String::new(),
            Storage => disk.unwrap_or_default(),
            Hardware => self.sections.computer.clone(),
            // The headings right below would only say it again.
            System | Performance | Tweaks | Settings | Sensors => String::new(),
        };
        // A small window has no chart that would say how fast it is.
        let small = section == Network && band::shown(section, &win.area(640)).is_none();
        let speeds = small.then(|| self.performance.speeds(win)).flatten();
        let summary = match speeds {
            Some(speeds) if !summary.is_empty() => format!("{summary}   ·   {speeds}"),
            _ => summary,
        };
        let verdict = (section == Sensors).then(|| self.sensors.verdict(win));
        match verdict.flatten() {
            Some((words, sheet)) => foot::draw(win, SUMMARY, words, sheet),
            None => foot::about(win, &summary),
        }
        self.sections.pages[section as usize].count = part;
        self.section_detail(win, section);
        if section == Users {
            self.render_session(win);
        }
        self.load_icons(win);
    }

    /// The program whose icon a line has.
    fn file(&self, line: &Line) -> Option<PathBuf> {
        match &line.subject {
            Subject::Startup(entry) => entry.program.clone(),
            Subject::Service(service) => {
                let program = service.about.program.as_ref();
                // The icon of the common host would say nothing.
                program.filter(|p| !service::hosted(p)).cloned()
            }
            Subject::Process(row) => self.model.sign(row),
            Subject::Program => Some((&line.key).into()),
            // The line above has the picture of the program.
            Subject::Connection(link) if link.role != network::Role::Child => link.program.clone(),
            _ => None,
        }
    }

    /// `shown` has the columns of the page.
    fn mark(&self, win: &Window, section: Section, shown: &[usize], line: &Line) -> Mark {
        const GREEN: u32 = 0x6be1bd;
        let tint = |column, on: bool| on.then_some((column, GREEN));
        match &line.subject {
            Subject::Startup(entry) => Mark {
                tint: Some((3, if entry.enabled { GREEN } else { 0xaeaeae })),
                ..Mark::program(self.file(line))
            },
            Subject::Service(service) => Mark {
                file: self.file(line),
                icon: Some(service::ICON),
                suffix: service::short(service).into(),
                tint: match service.state {
                    services::State::Running => Some((3, GREEN)),
                    services::State::Stopped => Some((3, 0xaeaeae)),
                    _ => None,
                },
                ..Default::default()
            },
            Subject::Process(row) => {
                let color = match (row.paused, row.efficient) {
                    _ if row.hung => Some(sign::DANGER),
                    (0, false) => None,
                    (0, true) => Some(rows::GRAPHICS),
                    _ => Some(rows::TRAFFIC),
                };
                let state = shown.iter().position(|&n| n == fields::STATE);
                let tree = section == Details && self.as_tree();
                let zeros = (0..).zip(shown).filter_map(|(at, &n)| {
                    matches!(line.cells[n], Cell::Number(_, 0)).then_some(1u32 << at)
                });
                Mark {
                    tint: state.zip(color),
                    zeros: zeros.sum(),
                    branch: (section == Users || tree).then_some(
                        match row.group.map(|g| g.1).or(row.place.below) {
                            Some(true) => Branch::Open,
                            Some(false) => Branch::Closed,
                            None if row.child => Branch::Child,
                            None => Branch::Leaf,
                        },
                    ),
                    depth: tree.then_some(row.place.depth),
                    way: tree && row.place.way,
                    // The column of the states says the same.
                    suffix: match state.filter(|_| section == Details) {
                        Some(_) => String::new(),
                        None => users::suffix(win, row),
                    },
                    state: match (row.hung, row.paused) {
                        (true, _) => Some(("\u{e7ba}", sign::DANGER)),
                        (_, 0) => None,
                        _ => Some(("\u{e769}", rows::TRAFFIC)),
                    },
                    ..Mark::program(self.file(line))
                }
            }
            Subject::Device(kind) => Mark {
                icon: Some(match kind {
                    Kind::Processor => ("\u{eea1}", rows::CPU),
                    Kind::Graphics => ("\u{e950}", rows::GRAPHICS),
                    Kind::Disk => ("\u{eda2}", rows::TRAFFIC),
                }),
                band: true,
                branch: Some(
                    match self.sections.pages[Sensors as usize].is_folded(&line.key) {
                        true => Branch::Closed,
                        false => Branch::Open,
                    },
                ),
                link: Some(""),
                ..Default::default()
            },
            Subject::Part(part, spec, counter) => hardware::mark(*part, spec, counter.as_ref()),
            Subject::Sensor(gauge) => {
                // The colour of a disk is the one of a warning, so a value has a
                // colour only when it is one.
                const PLAIN: u32 = 0xf2f2f2;
                let color = gauge.alarm.unwrap_or(match gauge.kind {
                    Kind::Processor => rows::CPU,
                    Kind::Graphics => rows::GRAPHICS,
                    Kind::Disk => rows::TRAFFIC,
                });
                let value = gauge.alarm.unwrap_or(PLAIN);
                Mark {
                    // Keeps the name in line with the name of the device.
                    icon: Some(("", color)),
                    tint: (line.cells[1] != Cell::Missing).then_some((1, value)),
                    curve: Some((5, gauge.curve.clone(), color)),
                    suffix: gauge.limit.clone(),
                    hints: [2, 4].into_iter().zip(gauge.moments.clone()).collect(),
                    ..Default::default()
                }
            }
            Subject::Program => Mark::program(self.file(line)),
            Subject::Overview(entry) => match *entry {
                system::Entry::Title => Mark {
                    band: true,
                    ..Default::default()
                },
                system::Entry::Fact(tone) => Mark {
                    tint: tone.map(|tone| (1, tone)),
                    ..Default::default()
                },
                system::Entry::Tool(_) => Mark {
                    link: Some(""),
                    ..Default::default()
                },
            },
            Subject::Connection(link) => {
                use network::Role;
                let name = line.cells[0].shown();
                let page = &self.sections.pages[Network as usize];
                Mark {
                    tint: tint(network::STATE, link.connected),
                    branch: Some(match link.role {
                        Role::Head if page.is_folded(&line.key) => Branch::Closed,
                        Role::Head => Branch::Open,
                        Role::Child => Branch::Child,
                        Role::Alone => Branch::Leaf,
                    }),
                    suffix: match link.role {
                        Role::Head => name[name.rfind('(').unwrap_or(name.len())..].into(),
                        _ => String::new(),
                    },
                    ..match link.role {
                        Role::Child => Mark {
                            icon: Some(("\u{e71b}", 0xaeaeae)),
                            ..Default::default()
                        },
                        _ => Mark::program(self.file(line)),
                    }
                }
            }
            Subject::Other if section == Storage => Mark {
                meter: Some(volumes::meter(win, line, self.sections.drives.several())),
                ..Default::default()
            },
            Subject::Other => Mark::default(),
        }
    }

    /// The text of the search field on the page in sight.
    pub(super) fn query(&self) -> &str {
        match self.sections.shown {
            Some(section) => &self.sections.pages[section as usize].query,
            None => &self.model.filter,
        }
    }

    /// Every page keeps its own query.
    pub(super) fn show_query(&self, win: &Window) {
        if win.value(SEARCH) != self.query() {
            win.text(SEARCH, self.query());
        }
    }

    /// Chooses the line with this key and brings it on screen.
    pub(super) fn choose_line(&mut self, win: &Window, section: Section, key: String) {
        let page = self.page(section);
        page.selected = Some(key);
        let row = page.index();
        self.render_section(win, section);
        if let Some(row) = row {
            win.reveal_row(section.list(), row);
        }
    }

    pub(super) fn section_query(&mut self, win: &Window, section: Section) {
        let query = win.value(SEARCH);
        if section.searched().is_empty() {
            return self.search_elsewhere(win, section, &query);
        }
        let page = &mut self.sections.pages[section as usize];
        if page.query == query {
            return;
        }
        // The words below the sensors stand right under the last one.
        let moves = query.is_empty() != page.query.is_empty() || section == Sensors;
        page.query = query;
        if section == Users {
            self.unfold_found(win);
        }
        let page = &mut self.sections.pages[section as usize];
        page.narrow(section, &self.model);
        let selected = page.index();
        if section == Startup {
            self.narrow_launch();
        }
        if moves {
            self.layout(win);
        }
        self.render_section(win, section);
        if section == Storage {
            self.render_activity(win);
        }
        if let Some(row) = selected {
            win.reveal_row(section.list(), row);
        }
        self.ask_clues(false);
    }

    /// The commands and ports are known now, which can find more lines.
    pub(super) fn narrow_details(&mut self, win: &Window) {
        let steady = self.pointing(Details.list());
        let page = &mut self.sections.pages[Details as usize];
        if steady {
            page.hold();
        }
        page.narrow(Details, &self.model);
        self.render_details(win);
    }

    /// A page without lines hands the query to the one that has them.
    fn search_elsewhere(&mut self, win: &Window, section: Section, query: &str) {
        if query.is_empty() {
            return;
        }
        if matches!(section, Tweaks | Settings) {
            self.switch(win, false);
        } else {
            self.open_section(win, Hardware);
        }
        win.text(SEARCH, query);
        win.focus(SEARCH);
        let end = query.encode_utf16().count();
        controls::send(win.child(SEARCH), EM_SETSEL, end, end as isize);
    }

    /// The programs whose icons a page shows.
    pub(super) fn section_files(&self, win: &Window, section: Section) -> Vec<PathBuf> {
        if section == Performance {
            return self.side_files(win);
        }
        let page = &self.sections.pages[section as usize];
        // What is on screen goes first. A search needs the others too.
        page.lines
            .iter()
            .chain(&page.hidden)
            .filter_map(|line| self.file(line))
            .chain(
                self.activity_files()
                    .into_iter()
                    .filter(|_| section == Storage),
            )
            .chain(self.launch_files().filter(|_| section == Startup))
            .collect()
    }

    pub(super) fn section_detail(&self, win: &Window, section: Section) {
        self.section_foot(win, section);
        if section == Startup {
            self.show_entry(win);
        }
        if section == Services {
            self.fit_service(win);
        }
        self.section_actions(win, section);
        if matches!(section, Details | Services) {
            self.show_link(win);
        }
    }

    fn section_foot(&self, win: &Window, section: Section) {
        let locked = |s: &Subject| matches!(s, Subject::Startup(e) if e.source.everyone());
        let packaged = |s: &Subject| matches!(s, Subject::Startup(e) if e.source == Source::Store);
        let page = &self.sections.pages[section as usize];
        if let Some(error) = &page.error {
            let failed = win.tr("Update failed", "Помилка оновлення");
            let parts = [failed, error];
            // The middle of an empty page says already that it failed. For the
            // history it says what to do, and the reason would not help.
            let parts = match section {
                _ if page.read => &parts[..],
                History => &[],
                _ => &parts[1..],
            };
            return foot::show(win, false, parts, None);
        }
        if !page.read {
            return foot::say(win, win.tr("Reading…", "Зчитування…"));
        }
        let query = page.query.trim();
        if !query.is_empty() && !section.searched().is_empty() {
            return foot::narrowed(win, query);
        }
        if section == History
            && let Some(note) = self.history_note(win)
        {
            return foot::say(win, &note);
        }
        let (live, pulse) = self.pulse(win);
        let several = self.several().len();
        let selected = several::count(win, several.max(1));
        let chosen = page.index().is_some() || several > 0;
        let mut parts: Vec<String> = match section {
            History => {
                let covers = win.tr(
                    "Foreground time counts only the active window",
                    "Час у фокусі має лише активне вікно",
                );
                vec![pulse, page.count.clone(), covers.into()]
            }
            Startup => {
                let lines = page.lines.iter().chain(&page.hidden);
                let on = lines.filter(|l| matches!(&l.subject, Subject::Startup(e) if e.enabled));
                let on = format!("{} {}", on.count(), win.tr("enabled", "увімкнено"));
                // The words under the title have the number of all.
                vec![pulse, on]
            }
            Users => vec![pulse, page.count.clone()],
            Details if chosen => vec![pulse, selected],
            Details => vec![pulse],
            Services if chosen => vec![pulse],
            Services => {
                let choose = win.tr(
                    "Choose a service to start or stop it",
                    "Виберіть службу, щоб запустити чи зупинити її",
                );
                vec![pulse, choose.into()]
            }
            Network => vec![pulse, page.count.clone()],
            Storage => {
                let covers = win.tr(
                    "The speeds of processes include files, network and devices",
                    "Швидкості процесів охоплюють файли, мережу та пристрої",
                );
                vec![pulse, covers.into()]
            }
            Hardware => vec![page.count.clone()],
            Sensors => {
                let narrow = without_bar(win.area(640).width - 2) < NARROW;
                let words = match narrow {
                    true => win.tr("Maximum since", "Найбільше з"),
                    false => win.tr("Minimum and maximum since", "Найменше й найбільше з"),
                };
                // The keyboard has no hint over a cell, so the foot says it.
                let chosen = page.index().and_then(|n| match &page.lines[n].subject {
                    Subject::Sensor(gauge) => {
                        let [low, high] = &gauge.moments;
                        let name = page.lines[n].cells[0].shown();
                        let name = name.split(',').next().unwrap_or_default();
                        Some(match win.uk() {
                            true => format!("{name}: від {low} до {high}"),
                            false => format!("{name}: from {low} to {high}"),
                        })
                    }
                    _ => None,
                });
                let since = self.sensors.since.map(|at| {
                    let time = super::sensors::clock_of(at, win.uk());
                    format!("{words} {time}")
                });
                let since = since.filter(|_| !narrow || chosen.is_none());
                [pulse].into_iter().chain(since).chain(chosen).collect()
            }
            System => vec![
                win.tr(
                    "Copied details hold no serial numbers or user names",
                    "Скопійовані відомості не містять серійних номерів та імен користувачів",
                )
                .into(),
            ],
            Performance | Tweaks | Settings => return,
        };
        if page.unread > 0 {
            let note = win.tr(
                "Some places could not be read",
                "Деякі місця не вдалося прочитати",
            );
            parts.push(note.into());
        }
        let end = match section {
            Startup if page.subject().is_some_and(packaged) => Some((
                "",
                win.tr(
                    "Windows switches this app in its own settings",
                    "Цю програму перемикають у параметрах Windows",
                ),
            )),
            Startup if page.subject().is_some_and(locked) && !services::allowed() => Some((
                "\u{ea18}",
                win.tr(
                    "This entry needs administrator rights",
                    "Для цього запису потрібні права адміністратора",
                ),
            )),
            Startup => Some((
                "",
                win.tr(
                    "Changes apply at next sign-in",
                    "Зміни діятимуть з наступного входу",
                ),
            )),
            Services if !services::allowed() => Some((
                "\u{ea18}",
                win.tr(
                    "Some actions require administrator rights",
                    "Деякі дії потребують прав адміністратора",
                ),
            )),
            Details if self.names_missing() && !services::allowed() => Some((
                "\u{ea18}",
                win.tr(
                    "Windows names other accounts only with administrator rights",
                    "Інші облікові записи Windows називає лише з правами адміністратора",
                ),
            )),
            _ => None,
        };
        let live = live
            && matches!(
                section,
                History | Startup | Users | Details | Services | Network | Storage | Sensors
            );
        let parts: Vec<_> = parts.iter().map(String::as_str).collect();
        foot::show(win, live, &parts, end);
    }

    /// Whether the table shows a process whose owner Windows does not name.
    fn names_missing(&self) -> bool {
        let shown = self.shown_columns(Details).contains(&fields::USER);
        let lines = &self.sections.pages[Details as usize].lines;
        shown && lines.iter().any(|l| l.cells[fields::USER] == Cell::Missing)
    }

    /// The commands at the top. Where they would cover the title the marks go
    /// first and then the command that has another way. It has no name then.
    fn labels(&self, win: &Window, section: Section) -> Vec<(&'static str, String, bool)> {
        let mut labels = self.commands(win, section);
        let spare = match section {
            Services => Some(0),
            Details => Some(1),
            Startup | Users => None,
            _ => return labels,
        };
        let a = win.area(640);
        let find = if section == Details {
            aiming::SIDE + foot::APART
        } else {
            0
        };
        let room = a.width - 43 - title_width(section.name(win)) + foot::APART - find;
        let fits = |labels: &[(&str, String, bool)]| {
            let shown = (0..).zip(labels).filter(|(_, label)| !label.1.is_empty());
            let widths = shown.map(|(n, (mark, name, _))| {
                label_width(win, section, n, name, !mark.is_empty()) + foot::APART
            });
            widths.sum::<i32>() <= room
        };
        if !fits(&labels) {
            labels.iter_mut().for_each(|label| label.0 = "");
        }
        if let Some(n) = spare.filter(|_| !fits(&labels)) {
            labels[n].1.clear();
        }
        labels
    }

    /// The mark, the name and whether it can be used now.
    fn commands(&self, win: &Window, section: Section) -> Vec<(&'static str, String, bool)> {
        let page = &self.sections.pages[section as usize];
        let free = !page.busy;
        let copy = (
            "\u{e8c8}",
            win.tr("Copy details", "Копіювати відомості").into(),
            page.read,
        );
        match (section, page.subject()) {
            (Startup, subject) => {
                let entry = match subject {
                    Some(Subject::Startup(entry)) => Some(entry),
                    _ => None,
                };
                let (glyph, label) = match entry {
                    // Windows asks for the choice again on its own page.
                    Some(e) if e.source == Source::Store => {
                        let label = if e.enabled {
                            win.tr("Disable…", "Вимкнути…")
                        } else {
                            win.tr("Enable…", "Увімкнути…")
                        };
                        ("\u{e8a7}", label)
                    }
                    Some(e) if !e.enabled => ("\u{e7e8}", win.tr("Enable", "Увімкнути")),
                    _ => ("\u{e7e8}", win.tr("Disable", "Вимкнути")),
                };
                let found = entry.is_some_and(|e| e.program.is_some());
                let place = win.tr("Open file location", "Розташування файла");
                vec![
                    ("\u{e838}", place.into(), found),
                    (glyph, label.into(), free && entry.is_some()),
                ]
            }
            (Services, subject) => {
                let (state, can_stop, disabled) = match subject {
                    Some(Subject::Service(s)) => (
                        Some(s.state),
                        s.can_stop,
                        s.start == Some(services::Start::Disabled),
                    ),
                    _ => (None, false, false),
                };
                let stopped = state == Some(services::State::Stopped);
                vec![
                    (
                        "\u{e8a7}",
                        win.tr("Windows Services", "Служби Windows").into(),
                        free,
                    ),
                    (
                        "\u{e768}",
                        win.tr("Start", "Запустити").into(),
                        free && stopped && !disabled,
                    ),
                    (
                        "\u{e922}",
                        win.tr("Stop…", "Зупинити…").into(),
                        free && can_stop,
                    ),
                    (
                        "\u{e777}",
                        win.tr("Restart…", "Перезапустити…").into(),
                        free && can_stop && !disabled,
                    ),
                ]
            }
            (Details, _) => {
                let known = self.chosen_process().is_some_and(|row| row.key.is_some());
                vec![
                    (
                        "\u{e71d}",
                        win.tr("Select columns", "Вибрати колонки").into(),
                        true,
                    ),
                    (
                        "\u{eea1}",
                        win.tr("Set affinity…", "Процесори…").into(),
                        known,
                    ),
                    (
                        "\u{e70d}",
                        win.tr("Set priority", "Пріоритет").into(),
                        known,
                    ),
                ]
            }
            (History, _) => self.history_labels(win),
            (Sensors, _) => vec![(
                "\u{e7ad}",
                win.tr("Reset min / max", "Скинути мін / макс").into(),
                page.read,
            )],
            (System, _) => vec![copy],
            (Hardware, _) => vec![("\u{e9ca}", Sensors.name(win).into(), true), copy],
            (Performance, _) => self.timeline_labels(win),
            (Network | Storage, _) => {
                let device = self.device_label(win, section);
                let several = device.is_some();
                let mut labels = vec![
                    ("\u{e70d}", device.unwrap_or_default(), several),
                    (
                        "\u{e9d9}",
                        win.tr("Performance", "Продуктивність").into(),
                        true,
                    ),
                ];
                if section == Storage {
                    let clean = win.tr("Free up space", "Звільнити місце");
                    labels.push(("\u{e8a7}", clean.into(), free));
                }
                labels
            }
            (Users, _) => {
                let session = self.sections.user().map(|u| &u.session);
                vec![
                    (
                        "\u{f3b1}",
                        win.tr("Disconnect…", "Від’єднати…").into(),
                        free && session.is_some_and(|s| s.active),
                    ),
                    (
                        "\u{e8f8}",
                        win.tr("Sign out…", "Вийти…").into(),
                        free && session.is_some(),
                    ),
                ]
            }
            (Tweaks | Settings, _) => Vec::new(),
        }
    }

    pub(super) fn section_actions(&self, win: &Window, section: Section) {
        for (id, (mark, label, enabled)) in ACTIONS.zip(self.labels(win, section)) {
            let main = section == Storage && id == volumes::FREE_UP;
            win.tool(id, Face::Tool, mark, &label, main);
            // Keyboard focus must not stay on a command that just went away.
            if !enabled && win.focused() == id {
                win.focus(self.section_content(win, section));
            }
            win.enable(id, enabled);
        }
    }

    pub(super) fn hide_sections(&self, win: &Window) {
        for id in (ACTION..=LAST).chain(volumes::IDS) {
            win.hide(id);
        }
    }

    /// From one page of the column to the next, less in a low window.
    pub(super) fn navigation_step(win: &Window) -> i32 {
        ((win.area(640).h - 69) / (1 + i32::from(COUNT))).clamp(26, 37)
    }

    pub(super) fn layout_navigation(&self, win: &Window) {
        // The captions of the design fit only in a tall window.
        const GAPS: [i32; 2] = [51, 50];
        let rows = 1 + i32::from(COUNT);
        let gaps = GAPS.iter().sum::<i32>();
        let grouped = win.tab_stop(PROCS) && win.area(640).h >= 80 + 37 * rows + gaps;
        // The last page stands at the bottom, apart from the others.
        let height = win.area(640).h;
        let step = Self::navigation_step(win);
        let mut top = 59 + step;
        if !grouped {
            win.hide(GROUP);
            win.hide(GROUPS_END);
        }
        for section in Section::ALL {
            let id = NAV + section as u16;
            if !win.tab_stop(PROCS) {
                win.hide(id);
                continue;
            }
            if section == Settings && height - 52 >= top + 14 {
                top = height - 52;
                win.rule([16, top - 13, 183, 1]);
            }
            if let Some(group) = section.group().filter(|_| grouped) {
                let closed = self.sections.closed[group];
                if matches!(section, Startup | Network) {
                    self.navigation_caption(win, group);
                    let gap = GAPS[group];
                    win.place(GROUP + group as u16, 9, top + gap - 36, 198, 30);
                    top += if closed { step } else { gap };
                }
                if closed {
                    win.hide(id);
                    continue;
                }
            }
            let (en, uk) = section.title();
            win.tool(
                id,
                Face::Nav,
                section.mark(),
                win.tr(en, uk),
                self.sections.shown == Some(section),
            );
            win.place(id, 9, top, 198, step - 3);
            top += step;
        }
    }

    /// A closed group with the open page inside is marked in place of it.
    fn navigation_caption(&self, win: &Window, group: usize) {
        let title = group_title(win, group);
        let open = !self.sections.closed[group];
        let state = if open {
            win.tr("expanded", "розгорнуто")
        } else {
            win.tr("collapsed", "згорнуто")
        };
        let inside = self.sections.shown.and_then(Section::group) == Some(group);
        win.draw_button(
            GROUP + group as u16,
            &format!("{title}, {state}"),
            Button {
                label: title.into(),
                frame: Some(Face::Group { open }),
                active: inside && !open,
                ..Default::default()
            },
        );
    }

    /// The column, or its pages in a menu where the window has no room for it.
    pub(super) fn show_navigation(&mut self, win: &Window) -> Result<()> {
        let hide = win.tab_stop(PROCS);
        win.navigation.set(!hide);
        win.turn_softly();
        self.layout(win);
        if hide || win.tab_stop(PROCS) {
            return Ok(());
        }
        let id = self.navigation_menu(win).show(win, chrome::MENU)?;
        if id == PROCS {
            self.switch(win, false);
        } else if let Some(section) = Section::at(id, NAV) {
            self.open_section(win, section);
        }
        Ok(())
    }

    fn navigation_menu(&self, win: &Window) -> Menu {
        let mut menu = Menu::default();
        let shown = self.sections.shown;
        let processes = win.tr("Processes", "Процеси");
        let here = shown.is_none() && self.properties.is_none() && !self.file_page;
        menu.option(PROCS, processes, here, true).mark("\u{e81e}");
        for section in Section::ALL {
            match section {
                Startup | Network => {
                    menu.title(group_title(win, usize::from(section == Network)));
                }
                Settings => menu.separator(),
                _ => {}
            }
            let (en, uk) = section.title();
            let here = shown == Some(section) && self.properties.is_none();
            menu.option(NAV + section as u16, win.tr(en, uk), here, true)
                .mark(section.mark());
        }
        menu
    }

    pub(super) fn toggle_navigation(&mut self, win: &Window, id: u16, close: Option<bool>) {
        let closed = &mut self.sections.closed[usize::from(id - GROUP)];
        let next = close.unwrap_or(!*closed);
        if std::mem::replace(closed, next) != next {
            win.turn_softly();
            self.layout(win);
        }
    }

    pub(super) fn layout_section(&self, win: &Window, section: Section) {
        for id in (PROCS..NAV).chain(ACTION..=LAST).chain(volumes::IDS) {
            if !matches!(id, PROCS | TITLE | SUMMARY | DETAIL | NEW_TASK)
                && id != section.list()
                && !(section == Storage && (id == activity::LIST || volumes::IDS.contains(&id)))
                && !(section == Users && id == users::CARD)
                && !(section == History && id == days::DAYS)
                && !(section == Startup && matches!(id, BELOW | launch::LIST))
                && !(section == Services && id == BELOW)
                && !matches!(id, SEARCH | CLEAR_SEARCH)
                && !((band::belongs(id) || id == BELOW) && band::resource(section).is_some())
            {
                win.hide(id);
            }
        }
        for id in panel::PARTS.into_iter().chain(scope::PARTS) {
            win.hide(id);
        }
        let a = win.area(640);
        let side = match section {
            Performance => side::width(&a),
            _ => 0,
        };
        win.frame(
            a,
            Parts {
                right: side,
                bottom: 0,
                side_y: 55,
                separator: match section {
                    Performance => 0,
                    System => system::TOP - 1,
                    _ => 139,
                },
                status: true,
            },
        );
        self.layout_search(win);
        if a.rail {
            let name = win.tr("Processes", "Процеси");
            win.tool(PROCS, Face::Nav, "\u{e81e}", name, false);
            win.place(PROCS, 9, 59, 198, Self::navigation_step(win) - 3);
        } else {
            win.hide(PROCS);
        }
        let end = a.w - 10 - side;
        let labels = self.labels(win, section);
        let resource = self.performance.detail.filter(|_| section == Performance);
        let (en, uk) = resource.map_or(section.title(), |r| r.title());
        let title = win.tr(en, uk);
        // A chosen resource is a page of its own with a way back.
        let left = a.x + if resource.is_some() { 61 } else { 22 };
        let title_width = title_width(title);
        let mut x = end - 21;
        let mut labels: Vec<_> = labels.iter().enumerate().rev().collect();
        if section == Performance {
            // The period stands at the end, the kind of charts before it.
            labels.reverse();
        }
        for (n, (mark, label, _)) in labels {
            if label.is_empty() {
                continue;
            }
            let width = label_width(win, section, n, label, !mark.is_empty());
            if section == Performance && n == 0 {
                let start = end - 21 - timeline::periods_width();
                if start - left >= title_width {
                    x = start - foot::APART;
                    self.layout_periods(win, start);
                    continue;
                }
            }
            x -= width;
            win.place(ACTION + n as u16, x, 72, width, 32);
            x -= foot::APART;
        }
        if section == Details {
            x = aiming::place(win, x) - foot::APART;
        }
        win.tab_by_place(ACTIONS.chain(performance::PERIODS));
        self.section_actions(win, section);
        // Only the page of the users switches off what stands there.
        if section != Users {
            win.enable(performance::FIRST, true);
        }
        let kind = match resource {
            Some(_) => Text::Inner,
            None => Text::Title,
        };
        win.lettering(TITLE, kind);
        win.text(TITLE, title);
        let (head, line) = match section {
            Performance if resource.is_some() => (75, 116),
            Performance => (74, 106),
            _ => (74, 104),
        };
        win.place(TITLE, left, head, title_width.min(x - left), 29);
        if resource.is_some() {
            let name = win.tr("All resources", "Усі ресурси");
            win.tool(PROPERTY_BACK, Face::Icon, "\u{e76b}", name, false);
            win.place(PROPERTY_BACK, a.x + 17, 73, 31, 31);
        }
        let high = if section == Performance { 28 } else { 20 };
        if section == System {
            // It has no words here and would cover the line under the title.
            win.hide(SUMMARY);
        } else {
            win.place(SUMMARY, a.x + 22, line, end - 18 - a.x - 22, high);
        }
        self.layout_foot(win, end);
        if section == Performance {
            return self.layout_performance(win);
        }
        if section == Settings {
            return self.layout_settings(win, &a);
        }
        if section == Tweaks {
            return self.layout_tweaks(win, &a);
        }
        if section == System && self.layout_system(win, &a) {
            return win.hide(section.list());
        }
        let list = win.child(section.list());
        let (first, header, mut grid) = section.table();
        let top = first
            + if section == Users {
                if a.width < 900 {
                    grid.trail = 14;
                }
                self.layout_session(win, &a)
            } else if section == History {
                self.layout_days(win, &a)
            } else {
                self.layout_band(win, section, &a)
            };
        if section == Sensors && a.width < 900 {
            grid.trail = 12;
        }
        if section == Details {
            let tree = self.as_tree();
            let fields = &self.sections.columns.fields;
            if fields.tight(without_bar(a.width - 2), tree) {
                grid.trail = fields::TIGHT;
            }
            if tree {
                // As on the page of the network, with a place for the arrows.
                (grid.icon, grid.name, grid.head) = (32, 65, 65);
            }
            let shown = self.shown_columns(section);
            grid.path = shown.iter().position(|&n| n == fields::PATH);
        }
        controls::header_height(list, header);
        controls::grid(list, section.list(), grid);
        if section == Storage {
            self.layout_storage(win, &a, top);
            return self.render_band(win, section);
        }
        let widths = if section == Details {
            self.apply_columns(win);
            let fields = &self.sections.columns.fields;
            fields.widths(without_bar(a.width - 2), self.as_tree())
        } else {
            section.widths(a.width - 2)
        };
        let mut height = a.h - 46 - top;
        // Without a line the table needs its place to say that nothing matches.
        let found = !self.sections.pages[section as usize].lines.is_empty();
        let missing = (section == Sensors && found).then(|| self.sensors.missing(win));
        let missing = missing.flatten();
        // What the table leaves for the words below it.
        let below = match section {
            Sensors if missing.is_some() => {
                let lines = self.sections.pages[section as usize].lines.len() as i32;
                // Some pixels more, the rows are rounded one by one.
                let whole = header as i32 + grid.row * lines + 14;
                a.h - top - whole.min(height - 30)
            }
            _ => 0,
        };
        if section == Startup {
            height = self.layout_launch(win, &a, top, &widths);
        } else if section == Services {
            height = self.layout_service(win, &a, top);
        } else if below > 0 {
            height = a.h - below - top;
            let left = a.x + 22;
            win.place(BELOW, left, a.h - below + 3, end - 21 - left, 18);
        } else if band::shown(section, &a).is_none() {
            win.hide(BELOW);
        }
        if let Some(words) = missing {
            foot::remark(win, "\u{e946}", &words);
        }
        // The outline of the work area stays visible on both sides.
        win.place(section.list(), a.x + 1, top, a.width - 2, height);
        self.render_band(win, section);
        win.widths(section.list(), &widths);
    }

    pub(super) fn section_selected(&mut self, win: &Window, section: Section) {
        let row = win.selection(section.list());
        let page = self.page(section);
        page.selected = row.and_then(|n| page.lines.get(n)).map(|l| l.key.clone());
        if section == Details && !self.choose_several(win, section.list()) {
            self.keep_several(section.list());
            self.render_section(win, section);
        }
        self.section_detail(win, section);
    }

    pub(super) fn section_column(&mut self, win: &Window, section: Section, column: usize) {
        let Some(&column) = self.shown_columns(section).get(column) else {
            return;
        };
        if section.fixed() {
            return;
        }
        let page = self.page(section);
        page.descending = if page.sort == column {
            !page.descending
        } else {
            // The largest consumers come first.
            match section {
                Details => matches!(column, 4..=7 | 10..=13),
                Users => column >= 3,
                History => matches!(column, 1..=4),
                Services => column == STATUS,
                Network => column == network::STATE,
                Startup => column == launch::NOW,
                _ => false,
            }
        };
        page.sort = column;
        page.sort();
        self.render_section(win, section);
    }

    pub(super) fn section_action(&mut self, win: &Window, section: Section, id: u16) {
        if id == settings::RETRY {
            return self.retry_saving(win);
        }
        if id == settings::LINK {
            return self.follow_link(win);
        }
        if section == Performance {
            return self.performance_action(win, id);
        }
        if section == Settings {
            return self.setting(win, id);
        }
        if section == Tweaks {
            return self.switch_tweak(win, id);
        }
        if (system::TOOL..=system::LAST).contains(&id) {
            return self.system_tool(win, id - system::TOOL);
        }
        if section == Users && id == users::CARD {
            return self.choose_session(win);
        }
        if section == History && id == days::DAYS {
            return self.choose_day(win);
        }
        if band::resource(section).is_some() {
            const PERFORMANCE: u16 = ACTION + 1;
            return match id {
                ACTION => self.choose_device(win, section, id),
                PERFORMANCE | performance::FIRST => self.open_resource(win, section),
                _ if section == Storage => self.storage_action(win, id),
                _ => {}
            };
        }
        let Some(n) = id.checked_sub(ACTION).map(usize::from) else {
            return;
        };
        if !self.labels(win, section).get(n).is_some_and(|l| l.2) {
            return;
        }
        match (section, self.page(section).subject()) {
            (Hardware, _) if n == 0 => self.open_section(win, Sensors),
            (System | Hardware, _) => self.copy_section(win, section),
            (History, _) => self.history_action(win, n, id),
            (Sensors, _) => self.reset_sensors(win),
            (Details, _) => {
                let done = match n {
                    0 => self.choose_columns(win, id),
                    1 => self.choose_processors(win, |question| {
                        crate::message::affinity::show(win.handle, win.uk(), question)
                    }),
                    _ => self.choose_priority(win, |menu| menu.show(win, id)),
                };
                if let Err(error) = done {
                    win.error(&error.message());
                }
            }
            (Startup, Some(Subject::Startup(entry))) if n == 0 => {
                launch(win, "--select", entry.program.as_deref());
            }
            (Startup, Some(Subject::Startup(entry))) if entry.source == Source::Store => {
                self.sections.launch.elsewhere = true;
                self.act(win, section, || {
                    let opened = shell::open_page(shell::Page::Startup);
                    opened.then_some(()).ok_or(Failure::NoStartup)
                });
            }
            (Startup, Some(Subject::Startup(entry))) => {
                let entry = entry.clone();
                self.act(win, section, move || {
                    set_enabled(&entry, !entry.enabled)
                        .map(drop)
                        .map_err(Failure::Unchanged)
                });
            }
            (Users, _) => {
                let Some(session) = self.sections.user().map(|u| u.session.clone()) else {
                    return;
                };
                let how = if n == 0 {
                    End::Disconnect
                } else {
                    End::SignOut
                };
                self.end_session(win, session, how);
            }
            (Services, _) if n == 0 => self.act(win, section, || {
                let opened = shell::run_tool(shell::Tool::Services);
                opened.then_some(()).ok_or(Failure::NotOpened)
            }),
            (Services, Some(Subject::Service(service))) => {
                let service = service.clone();
                let command = [Command::Start, Command::Stop, Command::Restart][n - 1];
                self.command_service(win, service, command);
            }
            _ => {}
        }
    }

    /// The measurements of the selected device, or all of them.
    pub(super) fn open_sensor(&mut self, win: &Window) {
        use performance::Resource;
        let resource = match self.page(Sensors).subject() {
            Some(Subject::Device(kind) | Subject::Sensor(Gauge { kind, .. })) => Some(match kind {
                Kind::Processor => Resource::Processor,
                Kind::Graphics => Resource::Graphics,
                Kind::Disk => Resource::Disk,
            }),
            _ => None,
        };
        self.open_section(win, Performance);
        self.show_resource(win, resource);
    }

    /// The second half of a double click on a line that opens another page with
    /// one click. It must not do anything on that page.
    pub(super) fn second_press(&mut self, msg: &MSG) -> bool {
        if !matches!(msg.message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
            return false;
        }
        let patience = unsafe { GetDoubleClickTime() };
        let last = self.sections.led.take();
        last.is_some_and(|last| msg.time.wrapping_sub(last) <= patience)
    }

    /// The chosen tool of Windows, where the page is a table.
    pub(super) fn open_tool(&mut self, win: &Window) {
        if let Some(&Subject::Overview(system::Entry::Tool(tool))) = self.page(System).subject() {
            self.system_tool(win, tool);
        }
    }

    /// The page that measures the selected device.
    pub(super) fn open_device(&mut self, win: &Window) {
        use performance::Resource;
        if self.sections.shown != Some(Hardware) {
            return;
        }
        use hardware::Part;
        let Some(Subject::Part(part, _, counter)) = self.page(Hardware).subject() else {
            return;
        };
        let (part, counter) = (*part, counter.clone());
        let Some(page) = part.page(counter.as_ref()) else {
            return;
        };
        let resource = match part {
            Part::Processor => Resource::Processor,
            Part::Graphics => Resource::Graphics,
            Part::Memory => Resource::Memory,
            Part::Disk => Resource::Disk,
            Part::Network(_) => Resource::Network,
            Part::Board | Part::Screen | Part::Sound => return,
        };
        if let Some(counter) = counter {
            self.performance
                .choose_like(resource, |name| counter.is(name));
        }
        self.open_section(win, page);
        if page == Performance {
            self.show_resource(win, Some(resource));
        }
    }

    fn end_session(&mut self, win: &Window, session: Session, how: End) {
        if !session.known() {
            return self.explain(win, &Failure::OtherSession);
        }
        let own = sessions::of_process(std::process::id()) == Some(session.id);
        let (question, note, action) = match how {
            End::Disconnect => (
                win.tr("Disconnect this session?", "Від’єднати сеанс?"),
                win.tr(
                    "Its programs keep running. The user can sign in again and go on.",
                    "Програми сеансу працюватимуть далі. Користувач зможе ввійти знову й продовжити.",
                ),
                win.tr("Disconnect", "Від’єднати"),
            ),
            End::SignOut => (
                win.tr("Sign out this session?", "Завершити сеанс?"),
                win.tr(
                    "All programs of the session will be closed. Unsaved changes will be lost.",
                    "Усі програми сеансу буде закрито. Незбережені зміни буде втрачено.",
                ),
                win.tr("Sign out", "Вийти"),
            ),
        };
        let number = win.tr("session", "сеанс");
        let mut text = format!(
            "{question}\n\n{}, {number} {}\n\n",
            session.user, session.id
        );
        if own {
            text += win.tr("This is your own session. ", "Це ваш власний сеанс. ");
        }
        text += note;
        if win.confirm_action(&text, action, true) {
            self.act(win, Users, move || {
                sessions::end(&session, how).map_err(|error| match error.kind() {
                    io::ErrorKind::NotFound => Failure::OtherSession,
                    _ => Failure::Unchanged(error),
                })
            });
        }
    }

    fn command_service(&mut self, win: &Window, service: Service, command: Command) {
        let mut dependents = Vec::new();
        if !matches!(command, Command::Start) {
            // Without the list the question would hide what else stops.
            dependents = match dependents_of(&service.name) {
                Ok(names) => names,
                Err(error) => return self.explain(win, &Failure::Unchanged(error)),
            };
            let (question, action) = if matches!(command, Command::Stop) {
                (
                    win.tr("Stop this service?", "Зупинити службу?"),
                    win.tr("Stop", "Зупинити"),
                )
            } else {
                (
                    win.tr("Restart this service?", "Перезапустити службу?"),
                    win.tr("Restart", "Перезапустити"),
                )
            };
            let mut text = format!("{question}\n\n{}", service.title);
            // Some services have no other name than their own.
            if service.title != service.name {
                text += &format!("\n{}", service.name);
            }
            if !dependents.is_empty() {
                let also = win.tr(
                    "These services depend on it and will stop too:",
                    "Від неї залежать інші служби, вони теж зупиняться:",
                );
                text += &format!("\n\n{also}\n{}", dependents.join("\n"));
            }
            if !win.confirm_action(&text, action, true) {
                return;
            }
        }
        self.act(win, Services, move || {
            run(command, &service.name, &dependents)
        });
    }

    fn act(
        &mut self,
        win: &Window,
        section: Section,
        work: impl FnOnce() -> Result<(), Failure> + Send + 'static,
    ) {
        let started = self
            .jobs
            .submit(move || Reply::Acted(section, work().err()));
        self.page(section).busy = started;
        self.section_actions(win, section);
        if !started {
            win.error(win.tr(
                "Could not start the operation.",
                "Не вдалося розпочати дію.",
            ));
        }
    }

    pub(super) fn acted(&mut self, win: &Window, section: Section, failure: Option<Failure>) {
        self.page(section).busy = false;
        // An older reading may still be on its way. The next one is complete.
        self.read_section(win, section);
        if self.sections.shown == Some(section) {
            self.section_actions(win, section);
        }
        if let Some(failure) = failure {
            self.explain(win, &failure);
        }
    }

    fn explain(&self, win: &Window, failure: &Failure) {
        let (note, error) = match failure {
            Failure::OtherSession => {
                return win.error(win.tr(
                    "Nothing was done.\n\nWindows does not confirm that this is still the same session. Refresh the list and try again.",
                    "Дію не виконано.\n\nWindows не підтверджує, що це той самий сеанс. Оновіть список і спробуйте ще раз.",
                ));
            }
            Failure::NotOpened => {
                return win.error(win.tr(
                    "Windows could not open its list of services.",
                    "Windows не змогла відкрити свій список служб.",
                ));
            }
            Failure::NoStartup => {
                return win.error(win.tr(
                    "Windows could not open its startup settings.",
                    "Windows не змогла відкрити параметри автозавантаження.",
                ));
            }
            Failure::NoSettings => {
                return win.error(win.tr(
                    "Windows could not open its storage settings.",
                    "Windows не змогла відкрити параметри сховища.",
                ));
            }
            Failure::Partly(names, error) => {
                return win.error(&format!(
                    "{}\n\n{}\n{names}\n\n{}",
                    win.tr(
                        "Windows could not finish the operation.",
                        "Windows не змогла завершити дію.",
                    ),
                    win.tr(
                        "These services are stopped now:",
                        "Ці служби зараз зупинено:",
                    ),
                    win.why(error),
                ));
            }
            Failure::Unchanged(error) if denied(error) => (
                win.tr(
                    "Administrator rights are required.",
                    "Потрібні права адміністратора.",
                ),
                error,
            ),
            Failure::Unchanged(error) => (
                win.tr(
                    "Windows could not finish the operation.",
                    "Windows не змогла завершити дію.",
                ),
                error,
            ),
        };
        win.error(&format!("{note}\n\n{}", win.why(error)));
    }

    /// All values of a page, a line of text for every line of its table.
    fn section_text(&self, section: Section) -> String {
        let text: Vec<_> = self.sections.pages[section as usize]
            .lines
            .iter()
            .filter(|line| !matches!(line.subject, Subject::Overview(system::Entry::Tool(_))))
            .map(|line| {
                // The arrow of a device is no fact about it.
                let facts = line.cells.len() - usize::from(section == Hardware);
                let values: Vec<_> = line.cells[1..facts]
                    .iter()
                    .filter(|cell| **cell != Cell::Missing)
                    .map(Cell::shown)
                    .filter(|text| !text.is_empty())
                    .collect();
                if values.is_empty() {
                    let part = matches!(line.subject, Subject::Overview(system::Entry::Title));
                    let space = if part { "\r\n" } else { "" };
                    return format!("{space}{}", line.cells[0].shown());
                }
                // The name of a device has a colon already.
                let colon = if section == Hardware { "  ·  " } else { ": " };
                let name = line.cells[0].shown();
                format!("{name}{colon}{}", values.join("  ·  "))
            })
            .collect();
        text.join("\r\n").trim_start().to_owned()
    }

    fn copy_section(&self, win: &Window, section: Section) {
        copy_text(win, &self.section_text(section));
    }

    pub(super) fn section_key(
        &mut self,
        win: &Window,
        section: Section,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> bool {
        if mods.plain() && self.chart_key(win, key, id) {
            return true;
        }
        if section == Performance && mods.plain() && self.side_key(win, key, id) {
            return true;
        }
        if section == History && mods.plain() && self.days_key(win, key, id) {
            return true;
        }
        match key {
            VK_F5 => {
                if section == Storage {
                    self.sections.drives.forget_sizes();
                }
                self.read_section(win, section);
            }
            VK_F if mods.ctrl && win.tab_stop(SEARCH) => win.select_all(SEARCH),
            VK_ESCAPE if !self.query().is_empty() => win.text(SEARCH, ""),
            VK_ESCAPE if id == SEARCH => win.focus(self.section_content(win, section)),
            // The field looks for processes there.
            VK_RETURN | VK_DOWN if id == SEARCH && section == Storage => {
                self.enter_activity(win);
            }
            VK_ESCAPE if section == History => self.release_day(win),
            VK_RETURN | VK_DOWN if id == SEARCH => {
                let page = self.page(section);
                if page.index().is_none()
                    && let Some(first) = page.lines.iter().find(|line| !line.is_way())
                {
                    page.selected = Some(first.key.clone());
                    self.render_section(win, section);
                }
                win.focus(self.section_content(win, section));
            }
            VK_C if mods.ctrl
                && matches!(section, System | Hardware | Sensors)
                && (id == section.list() || section == System) =>
            {
                self.copy_section(win, section);
            }
            VK_DELETE if (self.details_visible(id) || id == activity::LIST) && mods.plain() => {
                self.end_processes(win);
            }
            VK_RETURN | VK_LEFT | VK_RIGHT if id == Users.list() => {
                let open = (key != VK_RETURN).then_some(key == VK_RIGHT);
                if !self.unfold(win, win.selection(id), open) && key == VK_RETURN {
                    self.open_properties(win);
                }
            }
            VK_RETURN if id == Details.list() => self.open_properties(win),
            VK_LEFT | VK_RIGHT if id == Details.list() && mods.plain() => {
                return self.tree_key(win, key == VK_RIGHT);
            }
            VK_RETURN if id == Hardware.list() => self.open_device(win),
            VK_RETURN if id == System.list() => self.open_tool(win),
            VK_RETURN if id == Sensors.list() => self.open_sensor(win),
            VK_RETURN if id == Services.list() => self.open_host(win),
            VK_RETURN if id == launch::LIST => self.open_service(win),
            VK_LEFT | VK_RIGHT if id == Sensors.list() => {
                let row = win.selection(id);
                let open = Some(key == VK_RIGHT);
                return row.is_some_and(|row| self.fold(win, Sensors, row, open));
            }
            VK_RETURN | VK_LEFT | VK_RIGHT if id == Network.list() => {
                let open = (key != VK_RETURN).then_some(key == VK_RIGHT);
                let row = win.selection(id);
                return row.is_some_and(|row| self.fold(win, Network, row, open));
            }
            VK_RETURN if id == Storage.list() => self.open_volume(win),
            VK_C if mods.ctrl && id == Storage.list() => self.copy_volume(win),
            VK_RETURN if id == activity::LIST => self.open_properties(win),
            VK_RETURN if id == History.list() => self.find_program(win),
            VK_ESCAPE if section == Performance => self.performance_back(win),
            VK_ESCAPE => {}
            _ => return false,
        }
        true
    }
}

/// The foot says whether it worked.
fn copy_text(win: &Window, text: &str) {
    let copied = clipboard::copy(win.handle, text).is_ok();
    win.text(
        DETAIL,
        if copied {
            win.tr("Copied", "Скопійовано")
        } else {
            win.tr("Could not copy", "Не вдалося скопіювати")
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The picture of a new page against every control on its own, on a
    /// desktop that is never shown. Contrast is a setting of the process.
    #[test]
    fn no_control_is_missing_in_the_picture_of_a_page() {
        use windows::Win32::UI::Controls::{LVM_ENSUREVISIBLE, LVM_GETITEMCOUNT, LVM_SCROLL};
        const NAME: &str =
            "workspace::manager::sections::tests::no_control_is_missing_in_the_picture_of_a_page";
        const CONTRAST: &str = "NEW_WIN_TEST_CONTRAST";
        let work = || {
            let mut win = Window::isolated(Surface::Manager).unwrap();
            let mut m = Manager::new(&mut win).unwrap();
            let mut wrong = Vec::new();
            for (w, h) in [(1584, 960), (1000, 640), (640, 480)] {
                win.conceal();
                win.resize_hidden(w, h).unwrap();
                win.unhide();
                let mut check = |win: &Window, page: String| {
                    win.finish_page();
                    let (stale, covered) = (win.stale(), win.covered());
                    if !stale.is_empty() || !covered.is_empty() {
                        wrong.push(format!("{w} {page}: {stale:?} {covered:?}"));
                    }
                };
                for section in Section::ALL {
                    m.open_section(&win, section);
                    check(&win, format!("{section:?} empty"));
                    if let Ok(data) = read(section, &m.engines) {
                        m.section_read(&win, section, Ok(data));
                        check(&win, format!("{section:?}"));
                        // The rows and the header away from their first place.
                        let list = win.child(section.list());
                        let last = controls::send(list, LVM_GETITEMCOUNT, 0, 0) - 1;
                        controls::send(list, LVM_ENSUREVISIBLE, last.max(0) as usize, 0);
                        controls::send(list, LVM_SCROLL, 30, 0);
                        check(&win, format!("{section:?} moved"));
                    }
                }
                for resource in performance::Resource::ALL {
                    m.open_section(&win, Performance);
                    m.show_resource(&win, Some(resource));
                    check(&win, format!("{resource:?}"));
                }
                m.show_resource(&win, None);
                m.history.error = Some("Not saved".into());
                for section in [History, Performance, Settings] {
                    m.open_section(&win, section);
                    m.show_retry(&win);
                    check(&win, format!("{section:?} with an error"));
                }
                m.history.error = None;
                m.switch(&win, false);
                let Ok(Data::Users(_, sample)) = read(Users, &m.engines) else {
                    panic!("no processes");
                };
                m.model.update(sample);
                m.render(&win, false);
                check(&win, "processes".into());
                for query in ["e", ""] {
                    win.text(SEARCH, query);
                    m.event(&win, Event::Change(SEARCH)).unwrap();
                    check(&win, format!("search {query}"));
                }
                m.selected = m.model.rows.iter().find_map(|r| match r.key {
                    Some(Key::Process(..)) => r.key.clone(),
                    _ => None,
                });
                m.open_properties(&win);
                for tab in properties::Tab::ALL {
                    m.open_tab(&win, tab);
                    check(&win, format!("{tab:?}"));
                }
                m.switch(&win, true);
                check(&win, "no file".into());
                m.receive_report(&win, Ok(inspection::tests::two_users(false)));
                check(&win, "file".into());
            }
            assert!(wrong.is_empty(), "{wrong:#?}");
        };
        std::thread::spawn(move || crate::message::tests::unseen(work))
            .join()
            .unwrap();
        if std::env::var_os(CONTRAST).is_none() {
            use std::os::windows::process::CommandExt;
            use windows::Win32::System::Threading::CREATE_NO_WINDOW;
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAME, "--nocapture"])
                .env(CONTRAST, "1")
                .creation_flags(CREATE_NO_WINDOW.0)
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "with contrast: {text}");
            let text = String::from_utf8_lossy(&output.stdout);
            assert!(text.contains("1 passed"), "{text}");
        }
    }

    static CHANGES: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn change(text: String) {
        CHANGES.lock().unwrap().push(text);
    }
    thread_local! {
        /// What Windows refuses in the test of this thread, which keeps its
        /// own list of changes.
        static REFUSED: std::cell::RefCell<Option<(&'static str, Vec<String>)>> = const { std::cell::RefCell::new(None) };
    }
    fn command(text: String) -> io::Result<()> {
        REFUSED.with_borrow_mut(|own| {
            match own {
                None => change(text),
                Some((refused, _)) if *refused == text => {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                Some((_, done)) => done.push(text),
            }
            Ok(())
        })
    }
    pub(super) fn start(name: &str) -> io::Result<()> {
        command(format!("start {name}"))
    }
    pub(super) fn stop(name: &str) -> io::Result<()> {
        command(format!("stop {name}"))
    }

    #[test]
    fn a_failure_names_the_services_that_are_left_stopped() {
        let left = |refused, command| {
            REFUSED.set(Some((refused, Vec::new())));
            let result = run(command, "Main", &["A".into(), "B".into()]);
            let left = match result {
                Ok(()) => "all".into(),
                Err(Failure::Unchanged(_)) => String::new(),
                Err(Failure::Partly(names, _)) => names,
                Err(_) => panic!("another failure"),
            };
            (left, REFUSED.take().unwrap().1.join(", "))
        };
        let up = "stop A, stop B, stop Main, start Main, start B, start A";
        for (refused, command, names, done) in [
            ("", Command::Stop, "all", &up[..25]),
            ("", Command::Restart, "all", up),
            ("stop A", Command::Stop, "", ""),
            ("stop B", Command::Stop, "A", &up[..6]),
            ("stop Main", Command::Restart, "A\nB", &up[..14]),
            ("start Main", Command::Restart, "A\nB\nMain", &up[..25]),
            ("start A", Command::Restart, "A", &up[..46]),
            ("start Main", Command::Start, "", ""),
        ] {
            assert_eq!(
                left(refused, command),
                (names.into(), done.into()),
                "{refused}"
            );
        }
    }
    pub(super) fn dependents_of(name: &str) -> io::Result<Vec<String>> {
        Ok(vec![format!("{name}-child")])
    }
    pub(super) fn set_enabled(entry: &Entry, on: bool) -> io::Result<Entry> {
        change(format!("{} {on}", entry.name));
        Ok(entry.clone())
    }

    /// A new page is drawn aside, and meanwhile Windows says that the window
    /// is hidden. No action may take that for a no.
    #[test]
    fn actions_ask_and_work_while_the_next_page_is_drawn_aside() {
        use std::{
            os::windows::process::CommandExt,
            process::{Command, Stdio},
        };
        use windows::Win32::System::Threading::CREATE_NO_WINDOW;
        let work = || {
            let mut win = Window::isolated(Surface::Manager).unwrap();
            let mut m = Manager::new(&mut win).unwrap();
            win.resize_hidden(1584, 960).unwrap();
            win.unhide();
            let ask = |m: &mut Manager, act: &dyn Fn(&mut Manager)| {
                crate::message::tests::agree(|| {
                    win.turn_page();
                    act(m);
                })
            };
            let choose = |m: &mut Manager, section: Section, data| {
                m.open_section(&win, section);
                m.section_read(&win, section, Ok(data));
                win.rows(
                    section.list(),
                    Rc::new(vec![vec![String::new(); 6]]),
                    Some(0),
                    false,
                );
                m.event(&win, Event::Selection(section.list())).unwrap();
            };
            let done = |count: usize| {
                let start = Instant::now();
                while CHANGES.lock().unwrap().len() < count {
                    assert!(start.elapsed().as_secs() < 20);
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                CHANGES.lock().unwrap().split_off(0)
            };

            let running = service("Demo", Some(7), services::State::Running);
            choose(&mut m, Services, Data::Services(vec![running]));
            let asked = ask(&mut m, &|m| m.section_action(&win, Services, ACTION + 2));
            assert_eq!(asked, ["Stop this service?"]);
            assert_eq!(done(2), ["stop Demo-child", "stop Demo"]);

            // Switching a startup entry can be undone, so it does not ask.
            let entry = Entry {
                source: Source::UserRun,
                name: "Demo".into(),
                title: None,
                command: r"C:\Demo.exe".into(),
                program: None,
                enabled: true,
                more: false,
            };
            choose(&mut m, Startup, Data::Startup(vec![entry], 0));
            let asked = ask(&mut m, &|m| m.section_action(&win, Startup, ACTION + 1));
            assert!(asked.is_empty());
            assert_eq!(done(1), ["Demo false"]);

            // Waits for its input to close, so it ends with the test.
            let mut child = Command::new(r"C:\Windows\System32\cmd.exe")
                .args(["/d", "/c", "set /p x="])
                .creation_flags(CREATE_NO_WINDOW.0)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            let pid = child.id();
            let Ok(Data::Users(_, mut sample)) = read(Users, &m.engines) else {
                panic!("no processes");
            };

            // Windows never gives this number, so no session can be ended.
            let mut gone = sessions::list().unwrap().remove(0);
            gone.id = u32::MAX;
            let known = gone.known();
            let end = |m: &mut Manager, n: u16| {
                let usage = Usage {
                    session: gone.clone(),
                    administrator: None,
                    members: Vec::new(),
                };
                let sample = Sample {
                    rows: Vec::new(),
                    graphics: Default::default(),
                    system: Default::default(),
                    at: Instant::now(),
                };
                choose(m, Users, Data::Users(vec![usage], sample));
                ask(m, &|m| m.section_action(&win, Users, ACTION + n))
            };
            for (n, question) in ["Disconnect this session?", "Sign out this session?"]
                .into_iter()
                .enumerate()
                .filter(|_| known)
            {
                assert_eq!(end(&mut m, n as u16), [question]);
                let failure = loop {
                    let limit = std::time::Duration::from_secs(20);
                    if let Reply::Acted(_, failure) = m.jobs.inbox.recv_timeout(limit).unwrap() {
                        break failure;
                    }
                };
                // It has already ended, which is what the user wanted.
                assert!(failure.is_none());
                m.acted(&win, Users, None);
            }

            sample.rows.retain(|row| row.pid == pid);
            m.switch(&win, false);
            m.model.update(sample);
            m.selected = m.model.rows[0].key.clone();
            m.render(&win, true);
            assert!(child.try_wait().unwrap().is_none());
            let asked = ask(&mut m, &|m| m.end_processes(&win));
            assert!(
                asked.len() == 1 && asked[0].starts_with("End "),
                "{asked:?}"
            );
            let start = Instant::now();
            while child.try_wait().unwrap().is_none() {
                assert!(start.elapsed().as_secs() < 20);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        std::thread::spawn(move || crate::message::tests::unseen(work))
            .join()
            .unwrap();
    }

    pub(super) fn service(name: &str, pid: Option<u32>, state: services::State) -> Service {
        Service {
            name: name.into(),
            title: format!("Title {name}"),
            state,
            pid,
            can_stop: state == services::State::Running,
            start: Some(services::Start::Manual),
            account: None,
            personal: false,
            about: Default::default(),
        }
    }

    #[test]
    fn a_moving_mouse_keeps_the_lines_in_place_for_a_moment() -> windows::core::Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        let disk = |name: &str, n: u64| Line {
            key: name.into(),
            cells: vec![Cell::Text(name.into()), Cell::number(n)],
            subject: Subject::Other,
        };
        let at = |message, x| MSG {
            message,
            pt: POINT { x, y: 9 },
            ..Default::default()
        };
        let table = Details.list();
        assert!(!m.pointing(table));
        m.filter_pointer(&win, table, &at(WM_MOUSEMOVE, 5));
        assert!(m.pointing(table) && !m.pointing(TABLE));
        // The same point again is not a movement.
        let past = Instant::now().checked_sub(AIMING).unwrap();
        m.mouse.as_mut().unwrap().2 = past;
        m.filter_pointer(&win, table, &at(WM_MOUSEMOVE, 5));
        assert!(!m.pointing(table));
        m.filter_pointer(&win, table, &at(WM_MOUSEMOVE, 6));
        assert!(m.pointing(table));
        m.filter_pointer(
            &win,
            table,
            &at(windows::Win32::UI::Controls::WM_MOUSELEAVE, 6),
        );
        assert!(!m.pointing(table));

        let mut page = Page {
            sort: 1,
            descending: true,
            ..Default::default()
        };
        let keys = |page: &Page| page.lines.iter().map(|l| l.key.clone()).collect::<String>();
        page.fill(vec![disk("a", 9), disk("b", 5)]);
        page.sort();
        assert_eq!(keys(&page), "ab");
        page.before = [("a".into(), 0), ("b".into(), 1)].into();
        page.fill(vec![disk("c", 8), disk("b", 7), disk("a", 1)]);
        page.sort();
        assert_eq!(keys(&page), "abc");
        page.sort();
        assert_eq!(keys(&page), "cba");
        Ok(())
    }

    #[test]
    fn a_startup_entry_without_its_program_can_only_be_switched() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.sections.shown = Some(Startup);
        m.layout(&win);
        let entry = |name: &str, program: Option<&str>| Entry {
            source: Source::UserRun,
            name: name.into(),
            title: None,
            command: format!(r"C:\{name}.exe -x"),
            program: program.map(Into::into),
            enabled: true,
            more: false,
        };
        let entries = vec![entry("a", None), entry("b", Some(r"C:\missing\b.exe"))];
        m.section_read(&win, Startup, Ok(Data::Startup(entries, 0)));
        let list = Startup.list();
        let state = |m: &mut Manager, row| -> Result<([bool; 2], [Cell; 2])> {
            let rows = vec![vec![String::new(); 5]; 2];
            win.rows(list, Rc::new(rows), Some(row), false);
            m.event(&win, Event::Selection(list))?;
            let on = [0, 1].map(|n| win.tab_stop(ACTION + n));
            let line = &m.sections.pages[Startup as usize].lines[row];
            Ok((on, [1, 2].map(|n| line.cells[n].clone())))
        };
        let missing = Cell::Text("File not found".into());
        assert_eq!(state(&mut m, 0)?, ([false, true], [Cell::Missing, missing]));
        assert!(win.value(BELOW).starts_with(r"Command: C:\a.exe -x"));
        let checking = Cell::Text("Checking…".into());
        // What runs now is not known yet.
        assert_eq!(state(&mut m, 1)?, ([true, true], [checking, Cell::Missing]));
        Ok(())
    }

    #[test]
    fn only_a_chosen_session_can_be_ended() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.sections.shown = Some(Users);
        m.layout(&win);
        let enabled = |win: &Window| [0, 1].map(|n| win.tab_stop(ACTION + n));
        let Some(session) = sessions::list()?.into_iter().find(|s| s.active) else {
            return Ok(()); // Nobody is signed in on a build server.
        };
        let process = |pid, ticks, memory| processes::Process {
            pid,
            name: format!("app{}.exe", pid % 10),
            started: Some(1),
            threads: 1,
            cpu_ticks: ticks,
            working_set: memory,
            handles: None,
            bytes: None,
            efficient: false,
            image: (pid < 3_000_000_003).then(|| r"C:\app.exe".into()),
        };
        let start = Instant::now();
        let read = |m: &mut Manager, second: u64, ids: &[u32]| {
            let user = |id, members| {
                let mut session = session.clone();
                session.id = id;
                Usage {
                    session,
                    administrator: Some(true),
                    members,
                }
            };
            let mb = |n: usize| Some(n * 1_048_576);
            let first = vec![
                process(3_000_000_001, Some(second * 10), mb(5)),
                process(3_000_000_002, Some(second * 30), mb(7)),
                process(3_000_000_003, None, None),
            ];
            let members = |id| if id == 7 { first.clone() } else { Vec::new() };
            let users = ids.iter().map(|&id| user(id, members(id))).collect();
            let system = processes::System {
                total_ticks: Some(second * 100),
                ..Default::default()
            };
            let sample = Sample {
                rows: first,
                graphics: Default::default(),
                system,
                at: start + std::time::Duration::from_secs(second),
            };
            m.section_read(&win, Users, Ok(Data::Users(users, sample)));
        };
        let list = Users.list();
        let shown = |m: &Manager| -> Vec<String> {
            let lines = &m.sections.pages[Users as usize].lines;
            lines.iter().map(|l| l.cells[0].shown().into()).collect()
        };
        read(&mut m, 1, &[7, 8]);
        read(&mut m, 2, &[7, 8]);
        // One user with two sessions.
        assert_eq!(win.value(SUMMARY), "1 signed-in user, 2 sessions");
        let chosen = |m: &Manager| m.sections.user().map(|u| u.session.id);
        m.show_session(&win, 1);
        assert_eq!((chosen(&m), enabled(&win)), (Some(7), [true; 2]));
        // One process could not be measured, so the sums are the least.
        let card = win.value(users::CARD);
        for text in [
            session.user.as_str(),
            "Administrator, signed in ",
            "Session 7",
            "Active",
            "CPU ≥\u{a0}40.0%",
            "Memory ≥\u{a0}0.0 GB",
        ] {
            assert!(card.contains(text), "{card}");
        }
        // Nothing happens without the answer of the user.
        m.section_action(&win, Users, ACTION + 1);
        assert!(!m.page(Users).busy);

        // The processes of a program stay below it, the unknown one at the end.
        let [a, b, c] = [1, 2, 3].map(|n| format!("app{n}.exe"));
        assert_eq!(shown(&m), [format!("{a} (2)"), c.clone()]);
        let key =
            |m: &mut Manager, key| m.section_key(&win, Users, key, list, Modifiers::default());
        m.page(Users).selected = Some(m.page(Users).lines[0].key.clone());
        m.render_section(&win, Users);
        assert!(m.chosen_process().is_none(), "a program is not a process");
        assert!(key(&mut m, VK_RIGHT));
        assert_eq!(shown(&m), [format!("{a} (2)"), b, a.clone(), c.clone()]);
        m.page(Users).selected = Some(m.page(Users).lines[1].key.clone());
        assert_eq!(m.chosen_process().unwrap().pid, Some(3_000_000_002));
        read(&mut m, 3, &[7, 8]);
        assert_eq!(m.chosen_process().unwrap().pid, Some(3_000_000_002));
        // A closed program takes the place of its chosen process.
        assert!(m.unfold(&win, Some(0), Some(false)));
        assert_eq!(m.page(Users).index(), Some(0));
        assert!(!m.unfold(&win, Some(1), None), "nothing to open");

        // A PID opens the program that has it.
        win.text(SEARCH, "3000000001");
        m.section_query(&win, Users);
        assert_eq!(shown(&m), [format!("{a} (2)"), a.clone()]);
        assert!(win.value(SUMMARY).ends_with("of 3 processes"));
        win.text(SEARCH, "");
        m.section_query(&win, Users);
        assert_eq!(shown(&m).len(), 4);

        // No other session takes the place of one that has ended.
        read(&mut m, 4, &[8]);
        assert_eq!((chosen(&m), enabled(&win)), (None, [false; 2]));
        assert!(shown(&m).is_empty() && win.value(users::CARD).contains("has ended"));
        m.show_session(&win, 1);
        assert_eq!((chosen(&m), enabled(&win)), (Some(8), [true; 2]));
        Ok(())
    }

    #[test]
    fn missing_values_stay_last_in_both_directions() {
        let cells = [Cell::Missing, Cell::number(10), Cell::number(9)];
        for descending in [false, true] {
            let mut order: Vec<_> = cells.iter().collect();
            order.sort_by(|a, b| a.compare(b, descending));
            assert_eq!(*order[2], Cell::Missing);
            assert_eq!(order[0].shown(), if descending { "10" } else { "9" });
        }
    }

    #[test]
    fn a_selected_service_keeps_its_commands_after_sorting_and_refresh() -> Result<()> {
        use services::State::*;
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.sections.shown = Some(Services);
        m.layout(&win);
        let list = Services.list();
        assert!(win.tab_stop(list) && !win.tab_stop(TABLE) && win.tab_stop(SEARCH));
        assert!(win.tab_stop(NAV) && !win.tab_stop(ACTION + 1));

        let data = vec![service("b", Some(7), Running), service("a", None, Stopped)];
        m.section_read(&win, Services, Ok(Data::Services(data)));
        win.rows(
            list,
            Rc::new(vec![vec![String::new(); 6]; 2]),
            Some(0),
            false,
        );
        m.event(&win, Event::Selection(list))?;
        assert_eq!(
            m.sections.pages[Services as usize].selected.as_deref(),
            Some("b")
        );
        let enabled = |win: &Window| [1, 2, 3].map(|n| win.tab_stop(ACTION + n));
        assert_eq!(enabled(&win), [false, true, true]);
        // A narrow window keeps the commands of the service.
        win.resize_hidden(640, 420)?;
        m.layout(&win);
        assert_eq!(enabled(&win), [false, true, true]);
        win.resize_hidden(1584, 960)?;
        m.layout(&win);

        // It moved to the first row and stopped meanwhile.
        m.event(&win, Event::Column(list, 0))?;
        m.event(&win, Event::Column(list, 0))?;
        assert_eq!(win.selection(list), Some(0));
        let data = vec![service("b", None, Stopped), service("a", None, Stopped)];
        m.section_read(&win, Services, Ok(Data::Services(data)));
        assert_eq!(win.selection(list), Some(0));
        assert_eq!(enabled(&win), [true, false, false]);

        // It is gone. Its place must not pass to another service.
        let data = vec![service("a", None, Stopped)];
        m.section_read(&win, Services, Ok(Data::Services(data)));
        assert_eq!((win.selection(list), enabled(&win)), (None, [false; 3]));
        m.section_read(&win, Services, Err(io::ErrorKind::TimedOut.into()));
        assert_eq!(m.sections.pages[Services as usize].lines.len(), 1);
        Ok(())
    }

    #[test]
    fn high_contrast_puts_the_short_name_of_a_service_in_brackets() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.open_section(&win, Services);
        let titled = |name: &str, title: &str| Service {
            title: title.into(),
            ..service(name, None, services::State::Stopped)
        };
        let all = vec![
            titled("BFE", "Base Filtering Engine"),
            // This one has no second name.
            titled("Power", "Power"),
        ];
        let show = |m: &mut Manager| {
            m.section_read(&win, Services, Ok(Data::Services(all.clone())));
            [0, 1].map(|row| controls::shown(Services.list(), row, 0))
        };
        assert_eq!(show(&mut m), ["Base Filtering Engine BFE", "Power"]);
        controls::test_contrast();
        assert_eq!(show(&mut m), ["Base Filtering Engine (BFE)", "Power"]);
        Ok(())
    }

    #[test]
    fn every_page_keeps_its_own_query_and_its_selected_line() -> Result<()> {
        use services::State::*;
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Services);
        let list = Services.list();
        let data = || {
            let services = vec![
                service("Audio", Some(7), Running),
                service("Backup", Some(77), Running),
                service("Clock", None, Stopped),
            ];
            Ok(Data::Services(services))
        };
        m.section_read(&win, Services, data());
        m.page(Services).selected = Some("Clock".into());
        let search = |m: &mut Manager, text: &str| {
            win.text(SEARCH, text);
            m.event(&win, Event::Change(SEARCH))
        };
        search(&mut m, " back")?;
        assert_eq!(m.page(Services).lines.len(), 1);
        assert!(win.value(SUMMARY).starts_with("1 of 3 services"));
        assert!(win.tab_stop(CLEAR_SEARCH));
        // No command may reach the service that is out of sight.
        assert!([1, 2, 3].iter().all(|n| !win.tab_stop(ACTION + n)));
        m.section_read(&win, Services, data());
        assert_eq!(m.page(Services).lines.len(), 1);
        search(&mut m, "7")?;
        assert_eq!(m.page(Services).lines[0].key, "Audio");
        search(&mut m, "nothing")?;
        assert!(win.value(DETAIL).contains("Search for “nothing”"));
        assert_eq!(controls::vacant_words(list).unwrap()[1], "No matches");

        m.open_section(&win, Details);
        assert_eq!(win.value(SEARCH), "");
        m.open_section(&win, Hardware);
        assert!(win.tab_stop(SEARCH) && !win.tab_stop(CLEAR_SEARCH));
        m.switch(&win, false);
        assert_eq!((win.value(SEARCH), m.model.filter.len()), ("".into(), 0));
        m.open_section(&win, Services);
        assert_eq!(win.value(SEARCH), "nothing");
        assert!(m.key(&win, VK_ESCAPE, list));
        m.event(&win, Event::Change(SEARCH))?;
        assert_eq!(win.selection(list), Some(2));
        assert!(win.tab_stop(ACTION + 1) && !win.tab_stop(CLEAR_SEARCH));

        search(&mut m, "audio")?;
        assert!(m.key(&win, VK_RETURN, SEARCH));
        assert_eq!(m.page(Services).selected.as_deref(), Some("Audio"));
        Ok(())
    }

    #[test]
    fn a_screen_reader_hears_the_open_page_and_the_name_of_every_table() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.switch(&win, false);
        assert_eq!(win.test_spoken(PROCS)?[0], "Processes, selected");
        assert_eq!(win.test_spoken(TABLE)?[0], "Processes");
        for section in Section::ALL {
            m.open_section(&win, section);
            let open = format!("{}, selected", section.title().0);
            assert_eq!(win.test_spoken(NAV + section as u16)?[0], open);
            assert_eq!(win.test_spoken(PROCS)?[0], "Processes");
            if !matches!(section, Performance | Tweaks | Settings) {
                // The page has a table of processes too.
                let name = match section {
                    Storage => "Volumes",
                    _ => section.title().0,
                };
                assert_eq!(win.test_spoken(section.list())?[0], name);
            }
        }
        let live = *performance::PERIODS.start();
        m.open_section(&win, Performance);
        assert_eq!(win.test_spoken(live)?[0], "Last 60 seconds, selected");
        win.test_language(new_win::start::settings::Language::Ukrainian);
        assert_eq!(win.test_spoken(TABLE)?[0], "Процеси");
        // Every table of the window has a name, on whatever page it is.
        for id in win.all_tables() {
            assert!(!win.test_spoken(id)?[0].is_empty(), "{id}");
        }
        Ok(())
    }

    #[test]
    fn a_table_is_made_with_its_page_and_has_the_place_for_tab_that_it_would_have() -> Result<()> {
        let stops = |early: bool, width: i32| -> Result<Vec<Vec<u16>>> {
            let mut win = Window::isolated(Surface::Manager)?;
            let mut m = Manager::new(&mut win)?;
            win.resize_hidden(width, 960)?;
            if early {
                // All of them one after the other, the last one first, as each
                // goes before those with the same place.
                win.child(activity::LIST);
                for section in Section::ALL.into_iter().rev() {
                    if !matches!(section, Performance | Tweaks | Settings) {
                        win.child(section.list());
                    }
                }
                win.child(launch::LIST);
            }
            m.switch(&win, false);
            let made = win.tables.borrow().len();
            assert_eq!(made, if early { 13 } else { 1 });
            let pages = [Network, Storage, Details, Startup].into_iter();
            let pages = pages.chain(Section::ALL).map(|section| {
                m.open_section(&win, section);
                win.stops()
            });
            Ok(pages.collect())
        };
        for width in [1584, 700] {
            assert_eq!(stops(false, width)?, stops(true, width)?);
        }
        Ok(())
    }

    #[test]
    fn every_section_opens_reads_this_computer_and_returns_to_processes() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        for width in [1584, 700] {
            win.resize_hidden(width, 700)?;
            m.switch(&win, false);
            for section in Section::ALL {
                m.next_section(&win, false);
                assert_eq!(m.sections.shown, Some(section));
                if matches!(section, Performance | History | Sensors | Tweaks | Settings) {
                    continue;
                }
                let data = read(section, &m.engines);
                m.section_read(&win, section, data);
                let page = &m.sections.pages[section as usize];
                assert!(page.read && page.error.is_none());
                assert!(section == Startup || !page.lines.is_empty(), "{section:?}");
                let columns = section.columns().0.len();
                assert!(page.lines.iter().all(|l| l.cells.len() == columns));
                let shown = m.shown_columns(section).len();
                assert_eq!(section.widths(1000).len(), shown);
                assert!(Sensors.widths(width - 21).iter().sum::<i32>() <= width - 21);
                for section in [Users, History, Startup, Services, Network, Storage] {
                    let all: i32 = section.widths(width - 21).iter().sum();
                    assert!(all <= width - 21, "{section:?} {width}: {all}");
                }
                let [x, _, w, _] = win.placed(TITLE).unwrap();
                let first = ACTIONS.filter_map(|id| win.placed(id)).map(|r| r[0]).min();
                let end = first.unwrap_or(width);
                assert!(w > 60 && x + w <= end, "{section:?} {width}");
                assert!(win.tab_stop(m.section_content(&win, section)));
            }
            m.next_section(&win, false);
            assert!(m.sections.shown.is_none() && win.tab_stop(TABLE));
            assert!(!win.tab_stop(System.list()) && !win.tab_stop(ACTION));
        }
        Ok(())
    }

    #[test]
    fn a_closed_group_hides_its_pages_but_not_the_open_one() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Services);
        let nav = |section: Section| win.placed(NAV + section as u16);
        assert_eq!(nav(Startup).unwrap()[1], 221);
        assert_eq!(win.placed(GROUP), Some([9, 185, 198, 30]));
        let network = nav(Network).unwrap()[1];

        m.event(&win, Event::Button(GROUP))?;
        assert!(win.value(GROUP).ends_with(", collapsed"));
        assert_eq!(m.sections.shown, Some(Services));
        assert!(win.tab_stop(Services.list()));
        assert!(!win.tab_stop(NAV + Startup as u16) && !win.tab_stop(NAV + Services as u16));
        assert_eq!(nav(Network).unwrap()[1], network - 4 * 37 - 14);
        // The arrows only close or only open.
        assert!(m.key(&win, VK_LEFT, GROUP));
        assert!(!win.tab_stop(NAV + Startup as u16));
        // A low window has no captions, so nothing may stay hidden there.
        win.resize_hidden(1584, 600)?;
        m.layout(&win);
        assert!(!win.tab_stop(GROUP) && win.tab_stop(NAV + Startup as u16));
        // Nor may one page lie over the next one.
        win.resize_hidden(1584, 530)?;
        m.layout(&win);
        let pages = (0..COUNT).map(|n| NAV + n);
        let places: Vec<_> = std::iter::once(PROCS)
            .chain(pages)
            .map(|id| win.placed(id).unwrap())
            .collect();
        let apart = |two: &[[i32; 4]]| two[0][1] + two[0][3] < two[1][1];
        assert!(places.windows(2).all(apart), "{places:?}");
        win.resize_hidden(1584, 960)?;
        m.layout(&win);
        assert!(m.key(&win, VK_RIGHT, GROUP));
        assert!(win.value(GROUP).ends_with(", expanded"));
        assert_eq!(nav(Network).unwrap()[1], network);
        // Without the column its captions go away as well.
        win.resize_hidden(700, 960)?;
        m.layout(&win);
        assert!(!win.tab_stop(GROUP) && !win.tab_stop(GROUPS_END));
        Ok(())
    }

    #[test]
    fn a_narrow_window_offers_all_pages_in_a_menu() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.layout(&win);
        m.event(&win, Event::Navigation)?;
        assert!(!win.tab_stop(PROCS));
        m.event(&win, Event::Navigation)?;
        assert!(win.tab_stop(PROCS));
        win.resize_hidden(800, 960)?;
        m.layout(&win);
        // The column must come back with the room for it, whatever was pressed.
        for _ in 0..2 {
            m.event(&win, Event::Navigation)?;
            assert!(!win.tab_stop(PROCS) && win.navigation.get());
        }
        let menu = m.navigation_menu(&win);
        let labels = menu.labels();
        assert_eq!(labels.len(), 1 + usize::from(COUNT) + 2);
        assert_eq!(
            labels[..4],
            ["Processes", "Performance", "App history", "Manage"]
        );
        assert_eq!(labels.last(), Some(&"Settings"));
        Ok(())
    }

    #[test]
    fn column_names_fit_a_middle_window() {
        use new_win::start::settings::Language;
        let theme = crate::theme::Theme::new(96);
        for section in [History, Startup, Details] {
            for ((en, uk), width) in section.columns().0.iter().zip(section.widths(1006)) {
                for name in [en, uk].into_iter().filter(|_| width > 0) {
                    let (wide, _) = crate::ink::measure(theme.small, name).unwrap();
                    assert!(wide + 18 <= width, "{name}: {wide} of {width}");
                }
            }
        }
        for (priority, _) in new_win::native::process_control::Priority::ALL {
            let win = Window::isolated(Surface::Manager).unwrap();
            for language in [Language::English, Language::Ukrainian] {
                win.test_language(language);
                let name = control::label(&win, priority);
                let (wide, _) = crate::ink::measure(theme.note, name).unwrap();
                // It is the last column.
                let room = Details.widths(1006)[8] - 9 - Details.table().2.end;
                assert!(wide <= room, "{name}: {wide} of {room}");
            }
        }
        // The accounts of Windows itself beside its services.
        for account in ["LocalSystem", "LocalService", "NetworkService"] {
            let win = Window::isolated(Surface::Manager).unwrap();
            for language in [Language::English, Language::Ukrainian] {
                win.test_language(language);
                let name = service::account(&win, account);
                let (wide, _) = crate::ink::measure(theme.note, &name).unwrap();
                let room = Details.widths(1006)[3] - 9 - fields::TIGHT;
                assert!(wide <= room, "{name}: {wide} of {room}");
            }
        }
        // A window of 760 has the protocol without the addresses beside it.
        let (trail, widths) = (Network.table().2.trail, Network.widths(738));
        for ((en, uk), width) in Network.columns().0.iter().zip(widths) {
            for name in [en, uk].into_iter().filter(|_| width > 0) {
                let (wide, _) = crate::ink::measure(theme.small, name).unwrap();
                assert!(9 + wide + trail <= width, "{name}: {wide} of {width}");
            }
        }
        // The numbers of processes beside Files.
        for section in [Details, Services, Network] {
            let widths = section.widths(1006);
            let trail = match section {
                Details => fields::TIGHT,
                _ => section.table().2.trail,
            };
            assert!(widths.iter().sum::<i32>() <= 1006);
            let (wide, _) = crate::ink::measure(theme.note, "99999").unwrap();
            for &n in section.columns().1.iter().filter(|&&n| n < widths.len()) {
                assert!(9 + wide + trail <= widths[n], "{section:?} {n}");
            }
        }
    }

    #[test]
    fn a_device_leads_to_the_page_that_measures_it() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        let devices = || {
            Ok(Data::Hardware(Box::new(Devices {
                machine: new_win::native::machine::Machine {
                    processor: Some("AMD Ryzen 7 9700X 8-Core Processor".into()),
                    board: Some("ASUSTeK COMPUTER INC. B850".into()),
                    ..Default::default()
                },
                ..Default::default()
            })))
        };
        let list = Hardware.list();
        m.open_section(&win, Hardware);
        m.section_read(&win, Hardware, devices());
        let lines = &m.sections.pages[Hardware as usize].lines;
        let name = "CPU: AMD Ryzen 7 9700X";
        assert_eq!(lines[0].cells[0], Cell::Text(name.into()));
        assert_eq!(
            lines[2].cells[0],
            Cell::Text("Motherboard: ASUS B850".into())
        );
        // The board has no measurements.
        win.rows(
            list,
            Rc::new(vec![vec![String::new(); 3]; 3]),
            Some(2),
            false,
        );
        m.event(&win, Event::Selection(list))?;
        m.event(&win, Event::Open(list, 2))?;
        assert_eq!(m.sections.shown, Some(Hardware));
        win.rows(
            list,
            Rc::new(vec![vec![String::new(); 3]; 3]),
            Some(0),
            false,
        );
        m.event(&win, Event::Selection(list))?;
        assert!(m.key_with_modifiers(&win, VK_RETURN, list, Modifiers::default()));
        assert_eq!(m.sections.shown, Some(Performance));
        // A second click of a double click arrives after the page has changed.
        m.event(&win, Event::Open(list, 0))?;
        assert_eq!(m.sections.shown, Some(Performance));
        Ok(())
    }

    #[test]
    fn one_click_anywhere_in_a_line_with_an_arrow_opens_its_page() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(win.px(1584), win.px(960))?;
        // The list takes the release while it looks for the start of a drag.
        let click = |m: &mut Manager, row: usize| -> Result<()> {
            let id = Hardware.list();
            m.open_section(&win, Hardware);
            m.section_read(&win, Hardware, Ok(scene::section(Hardware).unwrap()));
            win.finish_page();
            win.take_events();
            let list = win.child(id);
            let bounds = controls::row_bounds(list, row).unwrap();
            let (x, y) = (bounds.left + win.px(400), (bounds.top + bounds.bottom) / 2);
            let point = LPARAM((y << 16 | x) as isize);
            unsafe { PostMessageW(Some(list), WM_LBUTTONUP, WPARAM(0), point)? };
            controls::send(list, WM_LBUTTONDOWN, 1, point.0);
            let mut up = MSG::default();
            unsafe {
                if PeekMessageW(&mut up, Some(list), WM_LBUTTONUP, WM_LBUTTONUP, PM_REMOVE)
                    .as_bool()
                {
                    DispatchMessageW(&up);
                }
            }
            for event in win.take_events() {
                m.event(&win, event)?;
            }
            Ok(())
        };
        let _keys = crate::test_input::Keys::plain()?;
        click(&mut m, 0)?;
        assert_eq!(m.sections.shown, Some(Performance));
        // The second half of a double click pins no point of the chart there.
        let chart = performance::FIRST;
        let press = |time| MSG {
            hwnd: win.child(chart),
            message: WM_LBUTTONDOWN,
            time,
            ..Default::default()
        };
        let now = unsafe { GetMessageTime() } as u32;
        assert!(m.filter_pointer(&win, chart, &press(now.wrapping_add(50))));
        assert!(!m.performance.board.pinned());
        assert!(m.sections.led.is_none());
        // Nothing measures the motherboard, a click only chooses it.
        let lines = &m.sections.pages[Hardware as usize].lines;
        let board = lines
            .iter()
            .position(|line| matches!(&line.subject, Subject::Part(hardware::Part::Board, ..)));
        click(&mut m, board.unwrap())?;
        assert_eq!(m.sections.shown, Some(Hardware));
        assert_eq!(win.selection(Hardware.list()), board);
        assert!(m.sections.led.is_none());
        Ok(())
    }

    #[test]
    fn a_program_in_the_history_gets_its_own_name_once_it_is_known() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.open_section(&win, History);
        let file = PathBuf::from(r"C:\demo.exe");
        let used = new_win::usage::Totals {
            read: 5000,
            ..Default::default()
        };
        m.history_used(&win, Default::default(), Ok(vec![(file.clone(), used)]));
        assert_eq!(m.page(History).lines[0].cells[0].shown(), "demo.exe");
        let about = version::Description {
            name: Some("Demo".into()),
            company: None,
        };
        let looks = vec![(file, None, about)];
        m.jobs.out.send(Reply::Icons(looks)).unwrap();
        m.ready(&win);
        assert_eq!(m.page(History).lines[0].cells[0].shown(), "Demo");
        Ok(())
    }

    #[test]
    fn programs_with_the_same_time_stand_by_their_work_and_then_by_name() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.open_section(&win, History);
        let used = |name: &str, focus, processor| {
            let totals = new_win::usage::Totals {
                focus: std::time::Duration::from_secs(focus),
                processor: std::time::Duration::from_secs(processor),
                read: 1,
                ..Default::default()
            };
            (PathBuf::from(name), totals)
        };
        let all = vec![
            used(r"C:\1\zip.exe", 0, 0),
            used(r"C:\2\Backup.exe", 0, 5),
            used(r"C:\3\audio.exe", 0, 0),
            used(r"C:\4\Player.exe", 9, 1),
            used(r"C:\5\compiler.exe", 0, 70),
        ];
        m.history_used(&win, Default::default(), Ok(all));
        let names = |m: &mut Manager| {
            let lines = m.page(History).lines.iter();
            lines
                .map(|l| l.cells[0].shown().to_owned())
                .collect::<Vec<_>>()
        };
        let order = [
            "Player.exe",
            "compiler.exe",
            "Backup.exe",
            "audio.exe",
            "zip.exe",
        ];
        assert_eq!(names(&mut m), order);
        // The other direction turns only the chosen column.
        m.event(&win, Event::Column(History.list(), 1))?;
        let order = [
            "compiler.exe",
            "Backup.exe",
            "audio.exe",
            "zip.exe",
            "Player.exe",
        ];
        assert_eq!(names(&mut m), order);
        Ok(())
    }

    #[test]
    fn a_program_of_the_history_leads_to_its_running_process() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, History);
        // The test itself is a program that runs.
        let program = std::env::current_exe()?;
        let used = new_win::usage::Totals {
            read: 5000,
            ..Default::default()
        };
        m.history_used(&win, Default::default(), Ok(vec![(program.clone(), used)]));
        let list = History.list();
        m.page(History).selected = Some(program.display().to_string());
        m.render_section(&win, History);
        win.focus(list);
        assert_eq!(m.chosen_program().as_ref(), Some(&program));

        let usual = win.value(DETAIL);
        m.program_found(&win, program.clone(), Ok(Vec::new()));
        assert!(m.properties.is_none());
        assert_ne!(win.value(DETAIL), usual);

        m.find_program(&win);
        let wait = std::time::Duration::from_secs(20);
        let (asked, found) = loop {
            if let Reply::Running(asked, found) = m.jobs.inbox.recv_timeout(wait).unwrap() {
                break (asked, found?);
            }
        };
        let own = |r: &&Row| r.pid == Some(std::process::id());
        let row = found.iter().find(own).unwrap().clone();
        // An answer for a program that is no longer chosen changes nothing.
        m.program_found(&win, r"C:\other.exe".into(), Ok(vec![row.clone()]));
        assert!(m.properties.is_none());
        m.program_found(&win, asked, Ok(vec![row.clone()]));
        assert_eq!(m.properties.as_ref().unwrap().row.key, row.key);
        m.event(&win, Event::Button(PROPERTY_BACK))?;
        assert_eq!(m.sections.shown, Some(History));
        assert_eq!(m.chosen_program(), Some(program));
        Ok(())
    }

    #[test]
    fn a_chosen_process_keeps_its_identity_and_properties_return_to_it() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Details);
        let detail = |pid, started| Detail {
            services: Vec::new(),
            parent: None,
            process: processes::Process {
                pid,
                started: Some(started),
                name: "demo.exe".into(),
                cpu_ticks: Some(0),
                working_set: Some(1),
                handles: None,
                bytes: None,
                efficient: false,
                threads: 1,
                image: None,
            },
            user: None,
            priority: None,
            architecture: None,
        };
        let data = |rows| Ok(Data::Details(rows, Default::default(), Instant::now()));
        let list = Details.list();
        let far = 4_000_000_000;
        m.section_read(
            &win,
            Details,
            data(vec![detail(far, 1), detail(far + 1, 1)]),
        );
        let blank = Rc::new(vec![vec![String::new(); 10]; 2]);
        win.rows(list, blank, Some(1), false);
        m.event(&win, Event::Selection(list))?;
        assert_eq!(m.selected_row(&win).unwrap().pid, Some(far + 1));
        assert!(win.tab_stop(ACTION + 1) && win.tab_stop(ACTION + 2));

        assert!(m.key_with_modifiers(&win, VK_RETURN, list, Modifiers::default()));
        assert!(m.properties.is_some() && !win.tab_stop(list));
        m.close_properties(&win);
        assert!(m.details_visible(list) && m.selected_row(&win).is_some());

        // The same number with another start time is another process.
        m.section_read(
            &win,
            Details,
            data(vec![detail(far, 1), detail(far + 1, 2)]),
        );
        assert!(m.selected_row(&win).is_none() && !win.tab_stop(ACTION + 1));

        // The menu of a held process offers to let it go on.
        let system = processes::System {
            paused: [far].into(),
            ..Default::default()
        };
        let lines = detail_lines(&win, vec![detail(far, 1)], &system, &m.model);
        assert_eq!(lines[0].cells[fields::STATE].shown(), "Suspended");
        assert!(matches!(&lines[0].subject, Subject::Process(row) if row.paused == 1));

        // The search finds it by that word, but nothing by the usual state.
        let lines = detail_lines(
            &win,
            vec![detail(far, 1), detail(far + 1, 1)],
            &system,
            &m.model,
        );
        for (query, count) in [("suspend", 1), ("running", 0), ("demo", 2)] {
            let found = |l: &&Line| l.found(Details, query, &m.model);
            assert_eq!(lines.iter().filter(found).count(), count, "{query}");
        }
        Ok(())
    }

    #[test]
    fn the_commands_leave_the_title_whole_at_every_width() -> Result<()> {
        use new_win::start::settings::Language;
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        for language in [Language::English, Language::Ukrainian] {
            win.test_language(language);
            for section in [Startup, Users, Details, Services] {
                m.open_section(&win, section);
                let count = m.commands(&win, section).len();
                // The first ones are the marks, the second the whole names.
                let mut before = (0, 0);
                for width in [640, 700, 760, 860, 1000, 1240] {
                    win.resize_hidden(width, 600)?;
                    m.layout(&win);
                    let [left, _, wide, _] = win.placed(TITLE).unwrap();
                    assert_eq!(wide, title_width(section.name(&win)), "{section:?}");
                    let places = (0..count as u16).filter_map(|n| win.placed(ACTION + n));
                    let first = places.clone().map(|p| p[0]).min().unwrap();
                    assert!(left + wide <= first, "{section:?} {width}");
                    // More room never takes something away.
                    let labels = m.labels(&win, section);
                    let marks = labels.iter().filter(|l| !l.0.is_empty()).count();
                    let now = (marks, places.count());
                    assert!(now.0 >= before.0 && now.1 >= before.1);
                    before = now;
                }
                assert_eq!(before, (count, count), "{section:?}");
            }
        }
        Ok(())
    }

    #[test]
    fn a_page_that_could_not_be_read_says_it_once_and_names_the_key() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        let failed = || io::Error::other("The reason");
        for section in [Startup, Users, Details, Services, Network, Sensors] {
            m.open_section(&win, section);
            m.section_read(&win, section, Err(failed()));
            let words = controls::vacant_words(section.list()).unwrap();
            assert_eq!(words[0], section.mark());
            assert_eq!(words[1..], ["Could not read this list", "F5 tries again"]);
            assert_eq!(win.value(DETAIL), "The reason", "{section:?}");
            assert!(!win.value(SUMMARY).contains('0'), "{section:?}");
            assert!(section != Users || win.placed(users::CARD).is_none());
        }
        // The history has its own words, and the raw reason would add nothing.
        m.history = Default::default();
        m.history.error = Some("The reason".into());
        m.open_section(&win, History);
        let words = controls::vacant_words(History.list()).unwrap();
        assert_eq!(words[1], "The history cannot be read");
        assert_eq!(win.value(DETAIL), "");
        // The card comes back with the first people that are known.
        m.open_section(&win, Users);
        let data = scene::section(Users).unwrap();
        m.section_read(&win, Users, Ok(data));
        assert!(win.placed(users::CARD).is_some());
        // Old lines stay, so the bottom line alone tells of the failure.
        m.open_section(&win, Services);
        let all = vec![service("a", None, services::State::Stopped)];
        m.section_read(&win, Services, Ok(Data::Services(all)));
        m.section_read(&win, Services, Err(failed()));
        assert!(controls::vacant_words(Services.list()).is_none());
        assert_eq!(win.value(DETAIL), "Update failed  |  The reason");
        Ok(())
    }

    #[test]
    fn a_zero_is_quiet() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Details);
        // The processor share is known from the second reading on.
        for later in [0, 1] {
            let Some(Data::Details(all, system, at)) = scene::section(Details) else {
                unreachable!()
            };
            let data = Data::Details(all, system, at + Duration::from_secs(later));
            m.section_read(&win, Details, Ok(data));
        }
        let shown = m.shown_columns(Details);
        let page = &m.sections.pages[Details as usize];
        let mut quiet = 0;
        for line in &page.lines {
            let mark = m.mark(&win, Details, &shown, line);
            for (at, &n) in shown.iter().enumerate() {
                let zero = matches!(line.cells[n], Cell::Number(_, 0));
                assert_eq!(mark.zeros >> at & 1 == 1, zero);
                quiet += u32::from(zero);
            }
        }
        assert!(quiet > 0);
        Ok(())
    }

    #[test]
    fn another_disk_under_the_same_number_brings_its_own_values() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Storage);
        let read = |m: &mut Manager, model: &str, letter: &str, label: &str, celsius| {
            let disk = Disk {
                number: 1,
                model: Some(model.into()),
                size: Some(500_107_862_016),
                bus: Some("USB"),
                celsius,
            };
            let volume = Volume {
                letter: letter.into(),
                label: label.into(),
                file_system: "NTFS".into(),
                total: 32 << 30,
                free: 3 << 29,
                disk: Some(1),
            };
            let data = Data::Storage(vec![disk], vec![volume], Default::default());
            m.section_read(&win, Storage, Ok(data));
            let lines = &m.sections.pages[Storage as usize].lines;
            let cells = lines[0].cells.iter().map(Cell::shown);
            let mut all = cells.collect::<Vec<_>>().join("|");
            all += &win.value(SUMMARY);
            let (_, facts) = m.disk_facts(&win, Some("1 E:".into()));
            all.extend(facts.into_iter().map(|(_, value)| value));
            (lines.len(), all)
        };
        let (count, old) = read(&mut m, "Old", "E:", "Photos", Some(41));
        assert!(
            count == 1 && old.contains("Old") && old.contains("41"),
            "{old}"
        );
        m.page(Storage).selected = Some("E:".into());
        // The same number and letter, but nothing of the first one stays.
        let (count, new) = read(&mut m, "New", "E:", "Backup", None);
        assert!(count == 1 && new.contains("New") && new.contains("Backup"));
        for gone in ["Old", "Photos", "41"] {
            assert!(!new.contains(gone), "{gone}: {new}");
        }
        // With another letter nothing stays chosen.
        read(&mut m, "New", "F:", "Backup", None);
        assert_eq!(m.page(Storage).index(), None);
        Ok(())
    }

    #[test]
    fn a_failed_copy_is_told() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, System);
        // Such a text is refused before the clipboard is opened.
        let text = Cell::Text("Windows\0".into());
        m.page(System).lines = vec![Line {
            key: "edition".into(),
            cells: vec![Cell::Text("Edition".into()), text],
            subject: Subject::Other,
        }];
        assert!(m.page(System).lines[0].cells[1].shown().contains('\0'));
        m.copy_section(&win, System);
        assert_eq!(win.value(DETAIL), "Could not copy");
        Ok(())
    }

    #[test]
    fn a_file_request_leaves_the_section() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Network);
        m.event(&win, Event::Processes)?;
        assert!(m.sections.shown.is_none() && m.processes_visible(&win));
        // The query of the open list stays, an old one goes.
        let search = |m: &mut Manager| {
            win.text(SEARCH, "demo");
            m.filter_changed(&win);
        };
        search(&mut m);
        m.event(&win, Event::Processes)?;
        assert_eq!(
            (win.value(SEARCH).as_str(), m.model.filter.as_str()),
            ("demo", "demo")
        );
        m.open_section(&win, Network);
        search(&mut m);
        m.event(&win, Event::Button(PROCS))?;
        assert_eq!(win.value(SEARCH), "demo");
        m.open_section(&win, Network);
        m.event(&win, Event::Processes)?;
        assert!(win.value(SEARCH).is_empty() && m.model.filter.is_empty());
        assert_eq!(m.sections.query(Network), "demo");
        m.open_section(&win, Network);
        assert!(!m.processes_visible(&win));
        let file = Request::Path(std::env::current_exe().unwrap());
        m.event(&win, Event::Inspect(Some(file)))?;
        assert!(m.sections.shown.is_none() && m.file_page && win.tab_stop(USERS));
        Ok(())
    }
}
