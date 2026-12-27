//! Pages of the quick settings panel: Wi-Fi networks and Bluetooth devices.
//! Looking at a page changes nothing. Windows asks for passwords and pairs new
//! devices in its own windows.
use super::*;
use new_win::native::quick::{
    bluetooth::{self, Device, Kind},
    wifi::{self, Band, Details, Found, List},
};

pub(in crate::workspace::bar) const BACK: u16 = 340;
const SWITCH: u16 = 341;
const CURRENT: u16 = 342;
const LEAVE: u16 = 343;
const SEARCH: u16 = 344;
const FOOT: u16 = 345;
const JOIN: u16 = 346;
const WINDOWS_LIST: u16 = 347;
const LOCATION: u16 = 348;
const COPY: u16 = 349;
/// Rows keep their numbers while the page is open.
const ROW: u16 = 1000;
/// More networks than this scroll under the pointer.
const VISIBLE: usize = 8;
/// The height of a fact about a network, as in the details of Files.
const FACT: i32 = 29;
/// Where the page of the network in use ends with all of its facts.
const ABOUT: i32 = 53 + 5 * FACT + 56;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    Tiles,
    Wifi,
    /// One of the networks, or the one in use.
    Network,
    Bluetooth,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Work {
    Join(String),
    Leave,
    Remove(String),
}

/// What belongs to an open page.
#[derive(Default)]
pub(super) struct Pages {
    pub now: Page,
    /// Keys of the rows in the order of their numbers.
    seen: Vec<String>,
    /// The first visible network.
    top: usize,
    /// The network that has the page. None for the one in use.
    about: Option<String>,
    /// The network in use, and what Windows answered about it.
    details: Option<(String, Option<Details>)>,
    copied: bool,
    work: Option<Work>,
    /// The work is over, and the next look at the networks shows it.
    done: bool,

    searching: bool,
    /// When the page asked for its first list.
    pub asked: Option<Instant>,
}

impl Pages {
    /// The page is not on the screen yet, because its first list may still come.
    pub(super) fn waits(&self, known: &Known) -> bool {
        let missing = match self.now {
            Page::Tiles => false,
            Page::Wifi => known.nearby.is_none(),
            Page::Network => {
                self.about.is_none() && self.details.as_ref().is_some_and(|d| d.1.is_none())
            }
            Page::Bluetooth => known.paired.is_none(),
        };
        let recent = |asked: Instant| asked.elapsed() < Duration::from_millis(200);
        missing && self.asked.is_some_and(recent)
    }
    /// Whether this look is the first one after a finished work.
    pub(super) fn settled(&mut self) -> bool {
        let done = std::mem::take(&mut self.done);
        self.work.take_if(|_| done).is_some()
    }
    fn row(&mut self, key: &str) -> u16 {
        let n = self.seen.iter().position(|k| k == key);
        ROW + n.unwrap_or_else(|| {
            self.seen.push(key.into());
            self.seen.len() - 1
        }) as u16
    }
    fn key(&self, id: u16) -> Option<&String> {
        self.seen.get(usize::from(id.checked_sub(ROW)?))
    }
}

pub(in crate::workspace::bar) fn signal(bars: u8) -> &'static str {
    match bars {
        0 => "\u{e871}",
        1 => "\u{e872}",
        2 | 3 => "\u{e873}",
        _ => "\u{e701}",
    }
}

/// A changing signal must not move a row away from the pointer.
fn settle(old: Option<&List>, new: List) -> List {
    match (old, new) {
        (Some(List::Found(old)), List::Found(mut new)) => {
            let old: Vec<_> = old.iter().map(Found::key).collect();
            new.sort_by_key(|n| old.iter().position(|k| *k == n.key()).unwrap_or(old.len()));
            List::Found(new)
        }
        (_, new) => new,
    }
}

impl Known {
    pub(super) fn current(&self) -> Option<&Network> {
        if self.radio(Toggle::Wifi) != Some(Power::On) {
            return None;
        }
        wireless(self.radios.as_ref()?.as_ref()?)
    }

    /// The network in use has its own place above the list.
    fn others(&self) -> Vec<&Found> {
        let current = self.current().map(|n| &n.name);
        match &self.nearby {
            Some(List::Found(all)) => all
                .iter()
                .filter(|n| !n.connected && Some(&n.name) != current)
                .collect(),
            _ => Vec::new(),
        }
    }

    fn other(&self, key: &str) -> Option<&Found> {
        self.others().into_iter().find(|n| n.key() == key)
    }

    /// Why there is nothing to list, if the radio is the reason.
    fn silent(&self, win: &Window, of: Toggle, busy: Option<(Toggle, bool)>) -> Option<String> {
        if let Some((_, on)) = busy.filter(|(now, _)| *now == of) {
            return Some(
                if on {
                    win.tr("Turning on…", "Увімкнення…")
                } else {
                    win.tr("Turning off…", "Вимкнення…")
                }
                .into(),
            );
        }
        let airplane = self.modes.and_then(|m| m.airplane) == Some(true);
        let wifi = of == Toggle::Wifi;
        Some(
            match self.radio(of) {
                Some(Power::On) => return None,
                None if self.loading(of) => win.tr("Checking…", "Перевірка…"),
                Some(Power::Off) if airplane => {
                    win.tr("Airplane mode is on", "Увімкнено режим «У літаку»")
                }
                Some(Power::Off) if wifi => win.tr("Wi-Fi is off", "Wi-Fi вимкнено"),
                Some(Power::Off) => win.tr("Bluetooth is off", "Bluetooth вимкнено"),
                Some(Power::Missing) => win.tr(
                    "This computer has no such adapter",
                    "У цьому комп’ютері немає такого адаптера",
                ),
                Some(Power::Blocked) => win.tr(
                    "A switch, a driver or a policy keeps it off",
                    "Вимкнено перемикачем, драйвером або політикою",
                ),
                None => win.tr("Windows did not answer", "Windows не відповіла"),
            }
            .into(),
        )
    }
}

fn security(win: &Window, secured: bool) -> &'static str {
    match secured {
        true => win.tr("Secured", "Захищена"),
        false => win.tr("Open", "Відкрита"),
    }
}

/// The name of every fact and its value, if it is known.
fn facts(win: &Window, details: &Details) -> [(&'static str, Option<String>); 3] {
    let speed = details.speed.map(|n| {
        let unit = win.tr("Mbps", "Мбіт/с");
        format!("{n}\u{a0}{unit}")
    });
    let band = details.band.map(|band| match band {
        Band::Ghz2 => win.tr("2.4\u{a0}GHz", "2,4\u{a0}ГГц"),
        Band::Ghz5 => win.tr("5\u{a0}GHz", "5\u{a0}ГГц"),
        Band::Ghz6 => win.tr("6\u{a0}GHz", "6\u{a0}ГГц"),
    });
    [
        (win.tr("Speed", "Швидкість"), speed),
        (win.tr("Band", "Діапазон"), band.map(Into::into)),
        (
            win.tr("IPv4 address", "Адреса IPv4"),
            details.address.clone(),
        ),
    ]
}

fn device(win: &Window, kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::Audio => ("\u{e7f6}", win.tr("Audio", "Звук")),
        Kind::Mouse => ("\u{e962}", win.tr("Mouse", "Миша")),
        Kind::Keyboard => ("\u{e765}", win.tr("Keyboard", "Клавіатура")),
        Kind::Phone => ("\u{e8ea}", win.tr("Phone", "Телефон")),
        Kind::Computer => ("\u{e7f3}", win.tr("Computer", "Комп’ютер")),
        Kind::Other => ("\u{e702}", win.tr("Device", "Пристрій")),
    }
}

impl View {
    fn head(&self, win: &Window, known: &Known, width: i32) -> Vec<Item> {
        let back = Item::label([8, 12, 32, 32], Style::Glyph(17), "\u{e76b}")
            .button(BACK, win.tr("Back", "Назад"));
        if self.pages.now == Page::Network {
            let other = self.pages.about.as_ref().and_then(|key| known.other(key));
            let name = match other {
                Some(network) => Some(&network.name),
                None => known.current().map(|n| &n.name),
            };
            let name = name.cloned().unwrap_or_default();
            let title = Item::label([47, 17, width - 67, 22], Style::Heading, name);
            return vec![back, title];
        }
        let (of, title) = match self.pages.now {
            Page::Bluetooth => (Toggle::Bluetooth, "Bluetooth"),
            _ => (Toggle::Wifi, "Wi-Fi"),
        };
        let on = known.state(of) == Some(true);
        let state = match on {
            true => win.tr("On", "Увімкнено"),
            false => win.tr("Off", "Вимкнено"),
        };
        vec![
            back,
            Item::label([47, 17, width - 120, 22], Style::Heading, title),
            Item::label([width - 65, 12, 54, 32], Style::Switch(on), "")
                .button(SWITCH, format!("{title} · {state}")),
        ]
    }

    pub(super) fn list(
        &mut self,
        win: &Window,
        known: &Known,
        width: i32,
        focus: u16,
        keyboard: bool,
    ) -> Result<()> {
        // The next connection has another speed and address, even with this name.
        let now = known.current();
        let ended = |d: &mut (String, _)| now.is_none_or(|n| n.name != d.0);
        self.pages.details.take_if(ended);
        let there = match &self.pages.about {
            Some(key) => known.other(key).is_some(),
            None => now.is_some(),
        };
        if self.pages.now == Page::Network && !there {
            // It is out of reach, or it is the one in use by now.
            self.pages.now = Page::Wifi;
        }
        let mut v = self.head(win, known, width);
        let height = match self.pages.now {
            Page::Bluetooth => self.bluetooth(win, known, width, &mut v),
            Page::Network => self.network(win, known, width, &mut v),
            _ => self.wifi(win, known, width, &mut v),
        };
        self.order = v.iter().map(|item| item.id).filter(|&id| id != 0).collect();
        let row = self.order.iter().find(|&&id| id >= ROW);
        let focus = match row {
            _ if self.order.contains(&focus) => focus,
            // The row has gone or scrolled away.
            Some(&row) if focus >= ROW => row,
            _ => BACK,
        };
        self.panel.update(win, (width, height), v, focus, keyboard)
    }

    fn wifi(&mut self, win: &Window, known: &Known, width: i32, v: &mut Vec<Item>) -> i32 {
        let wide = width - 24;
        let mut y = 57;
        let now = known.current();
        if let Some(now) = now {
            let state = match (&self.pages.work, now.internet, now.open) {
                (Some(Work::Leave), ..) => win.tr("Disconnecting…", "Від’єднання…"),
                (_, false, _) => win.tr(
                    "Connected without internet",
                    "Під’єднано без доступу до інтернету",
                ),
                (_, true, true) => win.tr("Connected, open", "Під’єднано, без пароля"),
                (_, true, false) => win.tr("Connected, secured", "Під’єднано, захищено"),
            };
            let mark = signal(now.bars.unwrap_or(4));
            let style = Style::Row {
                current: true,
                mark,
            };
            let mut row = Item::label([12, y, wide, 48], style, &now.name)
                .button(CURRENT, format!("{} · {state}", now.name));
            row.detail = state.into();
            row.value = "\u{e76c}".into();
            v.push(row);
            y += 68;
        }
        let others = known.others();
        if let Some(text) = known.silent(win, Toggle::Wifi, self.busy) {
            // The networks of the last look are not there any more.
            v.push(Item::label(
                [20, y + 6, width - 40, 20],
                Style::Notice,
                text,
            ));
            return self.foot(win, width, y + 44, v);
        }
        let mut title = win.tr("Available networks", "Доступні мережі").to_owned();
        if others.len() > VISIBLE {
            title += &format!(" · {}", others.len());
        }
        // The ground of the button beside it stays away from the first row.
        v.push(Item::label(
            [20, y - 2, width - 80, 18],
            Style::Hint(false),
            title,
        ));
        v.push(
            Item::label([width - 47, y - 9, 32, 32], Style::Tool(15), "\u{e895}")
                .button(SEARCH, win.tr("Search again", "Шукати знову")),
        );
        y += 24;
        let empty = match &known.nearby {
            None => Some(win.tr(
                "Searching. Windows may ask for a permission.",
                "Пошук. Windows може попросити дозвіл.",
            )),
            Some(List::Failed) => Some(win.tr("Windows did not answer", "Windows не відповіла")),
            Some(List::Denied) => Some(win.tr(
                "The list needs access to the location",
                "Для списку потрібен доступ до розташування",
            )),
            Some(List::Found(_)) if others.is_empty() => Some(match self.pages.searching {
                true => win.tr("Searching…", "Пошук…"),
                false => win.tr("No other networks nearby", "Інших мереж поруч немає"),
            }),
            _ => None,
        };
        if let Some(text) = empty {
            let rect = [20, y + 8, width - 40, 20];
            v.push(Item::label(rect, Style::Notice, text));
            y += 38;
            if known.nearby == Some(List::Denied) {
                // Windows keeps its own list, and it works without this
                // permission.
                for (id, mark, text) in [
                    (
                        LOCATION,
                        "\u{e713}",
                        win.tr("Allow access to the location", "Дозволити доступ"),
                    ),
                    (
                        WINDOWS_LIST,
                        "\u{e701}",
                        win.tr("Open the list of Windows", "Відкрити список Windows"),
                    ),
                ] {
                    let row = Item::label([12, y, wide, 36], Style::Entry(mark), text);
                    v.push(row.button(id, text));
                    y += 38;
                }
            }
        } else {
            self.pages.top = self.pages.top.min(others.len().saturating_sub(VISIBLE));
            let top = self.pages.top;
            let from = y;
            for network in others.iter().skip(top).take(VISIBLE) {
                let key = network.key();
                let id = self.pages.row(&key);
                let kind = security(win, network.secured);
                let style = Style::Entry(signal(network.bars));
                let name = format!("{} · {kind} · {}/4", network.name, network.bars);
                let mut row = Item::label([12, y, wide, 36], style, &network.name).button(id, name);
                row.detail = match self.pages.work == Some(Work::Join(key)) {
                    true => win.tr("Connecting…", "Під’єднання…").into(),
                    false => kind.into(),
                };
                v.push(row);
                y += 38;
            }
            if others.len() > VISIBLE {
                let (all, shown) = (others.len() as i32, VISIBLE as i32);
                let track = y - from - 2;
                let bar = [
                    width - 7,
                    from + track * top as i32 / all,
                    3,
                    track * shown / all,
                ];
                v.push(Item::label(bar, Style::Thumb, ""));
            }
        }
        // The page of the network in use needs as much.
        let least = if now.is_some() { ABOUT } else { 0 };
        self.foot(win, width, y.max(least), v)
    }

    /// One network: the facts, as in the details of Files, and what can be done.
    fn network(&mut self, win: &Window, known: &Known, width: i32, v: &mut Vec<Item>) -> i32 {
        let mut rows: Vec<(&str, String)> = Vec::new();
        let status = win.tr("Status", "Стан");
        let safety = win.tr("Security", "Захист");
        let mut note = None;
        let mut buttons = Vec::new();
        if let Some(network) = self.pages.about.as_ref().and_then(|key| known.other(key)) {
            let joining = self.pages.work == Some(Work::Join(network.key()));
            let state = match joining {
                true => win.tr("Connecting…", "Під’єднання…"),
                false => win.tr("Not connected", "Не під’єднано"),
            };
            rows.push((status, state.into()));
            rows.push((safety, security(win, network.secured).into()));
            note = Some(match (network.blocked, network.saved(), network.secured) {
                (true, ..) => win.tr(
                    "Windows does not allow this network",
                    "Windows не дозволяє цю мережу",
                ),
                (_, true, _) => win.tr("Saved on this computer", "Збережена на цьому комп’ютері"),
                (_, _, true) => win.tr(
                    "Windows will ask for the password",
                    "Пароль запитає Windows",
                ),
                _ => win.tr(
                    "No password. People nearby can see the traffic.",
                    "Без пароля. Трафік видно тим, хто поруч.",
                ),
            });
            if !network.blocked {
                let text = match network.saved() || !network.secured {
                    true => win.tr("Connect", "Під’єднатися"),
                    false => win.tr("Connect…", "Під’єднатися…"),
                };
                buttons.push((JOIN, text, format!("{text} · {}", network.name)));
            }
        } else if let Some(now) = known.current() {
            let state = match (&self.pages.work, now.internet) {
                (Some(Work::Leave), _) => win.tr("Disconnecting…", "Від’єднання…"),
                (_, false) => win.tr("No internet", "Без інтернету"),
                (_, true) => win.tr("Connected", "Під’єднано"),
            };
            rows.push((status, state.into()));
            rows.push((safety, security(win, !now.open).into()));
            let text = win.tr("Disconnect", "Від’єднатися");
            buttons.push((LEAVE, text, format!("{text} · {}", now.name)));
            let answer = self.pages.details.as_ref().and_then(|d| d.1.as_ref());
            match answer {
                // What Windows does not tell has no row.
                Some(details) => {
                    let known = facts(win, details).into_iter();
                    rows.extend(known.filter_map(|(name, value)| Some((name, value?))));
                }
                None => {
                    let later = win.tr("Checking…", "Перевірка…");
                    let all = facts(win, &Details::default()).into_iter();
                    rows.extend(all.map(|(name, _)| (name, later.into())));
                }
            }
            if answer.is_some_and(|d| d.address.is_some()) {
                let text = match self.pages.copied {
                    true => win.tr("Copied", "Скопійовано"),
                    false => win.tr("Copy address", "Копіювати адресу"),
                };
                buttons.push((COPY, text, text.into()));
            }
        }
        let mut y = 53;
        for (name, value) in rows {
            v.push(Item::label([20, y, 110, FACT], Style::Fact, name));
            v.push(Item::label(
                [130, y, width - 150, FACT],
                Style::Value,
                value,
            ));
            y += FACT;
        }
        if let Some(note) = note {
            v.push(Item::label([20, y + 8, width - 40, 18], Style::Muted, note));
            y += 26;
        }
        y += 12;
        let mut x = 20;
        let works = self.pages.work.is_some();
        for (id, text, name) in buttons {
            let (wide, dead) = if id == COPY {
                (140, false)
            } else {
                (113, works)
            };
            v.push(Item::label([x, y, wide, 32], Style::Push(dead), text).button(id, name));
            x += wide + FRAMES;
        }
        self.foot(win, width, y + 44, v)
    }

    /// The way to the settings of Windows. It stays where it is while the page
    /// is open, so nothing jumps when a list gets shorter or another page comes.
    fn foot(&self, win: &Window, width: i32, mut y: i32, v: &mut Vec<Item>) -> i32 {
        const HEIGHT: i32 = 68;
        if let Some(notice) = &self.notice {
            let rect = [20, y, width - 40, 20];
            v.push(Item::label(rect, Style::Notice, notice));
            y += 28;
        }
        let y = y.max(self.panel.least.unwrap_or_default() - HEIGHT);
        let (mark, text) = match self.pages.now {
            Page::Bluetooth => ("\u{e710}", win.tr("Add a device", "Додати пристрій")),
            _ => ("\u{e713}", win.tr("Network settings", "Параметри мережі")),
        };
        v.push(Item::label([18, y + 8, width - 36, 1], Style::Rule, ""));
        let row = Item::label([12, y + 20, width - 24, 32], Style::Entry(mark), text);
        v.push(row.button(FOOT, text));
        y + HEIGHT
    }

    fn bluetooth(&mut self, win: &Window, known: &Known, width: i32, v: &mut Vec<Item>) -> i32 {
        let wide = width - 24;
        let mut y = 63;
        if let Some(text) = known.silent(win, Toggle::Bluetooth, self.busy) {
            // What was connected is not any more.
            v.push(Item::label([20, y, width - 40, 20], Style::Notice, text));
            return self.foot(win, width, y + 38, v);
        }
        let paired = known.paired.as_ref();
        let all = paired.and_then(Option::as_ref).map_or(&[][..], |d| &d[..]);
        let (near, far): (Vec<_>, Vec<_>) = all.iter().partition(|d| d.connected);
        let title = |y, text| Item::label([20, y + 1, width - 40, 18], Style::Hint(false), text);
        if !near.is_empty() {
            v.push(title(y, win.tr("Connected", "Під’єднані")));
            y += 25;
            for d in near {
                let (mark, kind) = device(win, d.kind);
                let charge = d.charge.map(|charge| win.percent(charge));
                let mut name = format!("{} · {kind}", d.name);
                if let Some(charge) = &charge {
                    name += &format!(" · {} {charge}", win.tr("battery", "заряд"));
                }
                let id = self.pages.row(&d.address);
                let style = Style::Device(mark);
                let mut row = Item::label([12, y, wide, 48], style, &d.name).button(id, name);
                row.detail = kind.into();
                row.value = charge.unwrap_or_default();
                v.push(row);
                y += 53;
            }
            v.push(Item::label([18, y + 8, width - 36, 1], Style::Rule, ""));
            y += 23;
        }
        if !far.is_empty() || all.is_empty() {
            v.push(title(y, win.tr("Paired devices", "Спарені пристрої")));
            y += 31;
        }
        if all.is_empty() {
            let text = match paired {
                None => win.tr("Checking…", "Перевірка…"),
                Some(None) => win.tr("Windows did not answer", "Windows не відповіла"),
                Some(Some(_)) => win.tr("No paired devices", "Спарених пристроїв немає"),
            };
            v.push(Item::label([20, y, width - 40, 20], Style::Notice, text));
            y += 37;
        }
        for d in far {
            let (mark, kind) = device(win, d.kind);
            let id = self.pages.row(&d.address);
            let removing = self.pages.work == Some(Work::Remove(d.address.clone()));
            let state = match removing {
                true => win.tr("Removing…", "Видалення…"),
                false => win.tr("Not connected", "Не під’єднано"),
            };
            let mut row = Item::label([12, y, wide, 36], Style::Listed(mark), &d.name)
                .button(id, format!("{} · {kind} · {state}", d.name));
            row.detail = state.into();
            v.push(row);
            y += 38;
        }
        self.foot(win, width, y, v)
    }
}

impl Bar {
    pub(super) fn quick_page(&mut self, win: &Window, page: Page, keyboard: bool) -> Result<()> {
        let Some((view, known)) = self.quick_view() else {
            return Ok(());
        };
        let from = view.pages.now;
        let (work, done) = (view.pages.work.take(), view.pages.done);
        view.pages = Pages {
            now: page,
            work,
            done,
            ..Default::default()
        };
        view.notice = None;
        view.pages.asked = match page {
            Page::Tiles | Page::Network => None,
            Page::Wifi => known.nearby.is_none().then(Instant::now),
            Page::Bluetooth => known.paired.is_none().then(Instant::now),
        };
        let focus = match (page, from) {
            (Page::Tiles, Page::Bluetooth) => MORE + BLUETOOTH,
            (Page::Tiles, _) => MORE + WIFI,
            _ => BACK,
        };
        // A first list comes at once, and the page is shown together with it.
        if cfg!(test) || view.pages.asked.is_none() {
            view.render(win, known, focus, keyboard)?;
        }
        self.read_page();
        if page == Page::Wifi {
            self.ask_details();
        }
        Ok(())
    }

    /// The page of a network, or of the one in use.
    fn open_network(&mut self, win: &Window, about: Option<String>, keyboard: bool) -> Result<()> {
        if about.is_none() {
            self.ask_details();
        }
        let Some((view, known)) = self.quick_view() else {
            return Ok(());
        };
        view.pages.now = Page::Network;
        view.pages.about = about;
        view.pages.copied = false;
        view.pages.asked = Some(Instant::now());
        view.notice = None;
        // The page comes together with its facts.
        if cfg!(test) || !view.pages.waits(known) {
            view.pages.asked = None;
            view.render(win, known, BACK, keyboard)?;
        }
        Ok(())
    }

    /// One page back: from a network to the list, from a list to the tiles.
    pub(super) fn page_back(&mut self, win: &Window, keyboard: bool) -> Result<()> {
        let Some((view, known)) = self.quick_view() else {
            return Ok(());
        };
        if view.pages.now != Page::Network {
            return self.quick_page(win, Page::Tiles, keyboard);
        }
        view.pages.now = Page::Wifi;
        view.pages.asked = None;
        view.notice = None;
        let focus = match view.pages.about.take() {
            Some(key) => view.pages.row(&key),
            None => CURRENT,
        };
        view.render(win, known, focus, keyboard)
    }

    /// The first answer is what Windows remembers. A new search follows it.
    pub(super) fn read_page(&mut self) {
        let Some((view, _)) = self.quick_view() else {
            return;
        };
        match view.pages.now {
            Page::Tiles => {}
            Page::Wifi | Page::Network => {
                if !std::mem::replace(&mut view.pages.searching, true) && !cfg!(test) {
                    self.quick_job(|| Answer::Nearby(wifi::list(), false));
                }
            }
            Page::Bluetooth => self.read_devices(),
        }
    }

    pub(super) fn read_devices(&mut self) {
        let Some((view, _)) = self.quick_view() else {
            return;
        };
        if view.pages.now == Page::Bluetooth && !cfg!(test) {
            self.quick_job(|| Answer::Paired(bluetooth::devices().ok()));
        }
    }

    pub(super) fn nearby(&mut self, list: List, last: bool) -> bool {
        let new = Some(settle(self.known.nearby.as_ref(), list));
        let changed = self.known.nearby != new;
        self.known.nearby = new;
        let more = !last && matches!(self.known.nearby, Some(List::Found(_)));
        let Some((view, _)) = self.quick_view() else {
            return false;
        };
        if !matches!(view.pages.now, Page::Wifi | Page::Network) {
            return false;
        }
        view.pages.searching = more;
        if more && !cfg!(test) {
            self.quick_job(|| Answer::Nearby(wifi::search(), true));
        }
        changed || !more
    }

    pub(super) fn detailed(&mut self, name: &str, answer: Details) -> bool {
        let Some((view, _)) = self.quick_view() else {
            return false;
        };
        let place = view.pages.details.as_mut().filter(|d| d.0 == name);
        place.is_some_and(|(_, details)| details.replace(answer.clone()) != Some(answer))
    }

    /// Once for each connection while the pages are open, and ahead of its own
    /// page.
    fn ask_details(&mut self) {
        let Some((view, known)) = self.quick_view() else {
            return;
        };
        let Some(now) = known.current() else {
            return;
        };
        let (name, adapter) = (now.name.clone(), now.adapter);
        if view.pages.details.as_ref().is_some_and(|d| d.0 == name) {
            return;
        }
        view.pages.details = Some((name.clone(), None));
        if !cfg!(test) {
            self.quick_job(move || Answer::Details(name, wifi::details(adapter)));
        }
    }

    fn copy_address(&mut self, win: &Window, keyboard: bool) -> Result<()> {
        let Some((view, known)) = self.quick_view() else {
            return Ok(());
        };
        let details = view.pages.details.as_ref().and_then(|d| d.1.as_ref());
        // Tests share the clipboard with the person at the computer.
        if let Some(text) = details.and_then(|d| d.address.as_ref())
            && !cfg!(test)
        {
            view.pages.copied = crate::clipboard::copy(win.handle, text).is_ok();
            let failed = win.tr("Could not copy", "Не вдалося скопіювати");
            view.notice = (!view.pages.copied).then(|| failed.into());
            view.render(win, known, COPY, keyboard)?;
        }
        Ok(())
    }

    pub(super) fn worked(&mut self, win: &Window, result: Result<()>) {
        let Some((view, _)) = self.quick_view() else {
            return;
        };
        let work = view.pages.work.take();
        view.notice = result.is_err().then(|| {
            match &work {
                Some(Work::Join(_)) => win.tr(
                    "Could not connect. Check the saved password.",
                    "Не вдалося під’єднатися. Перевірте пароль.",
                ),
                Some(Work::Remove(_)) => win.tr(
                    "Windows did not remove the device",
                    "Windows не видалила пристрій",
                ),
                _ => win.tr(
                    "Windows did not confirm the change. Try again.",
                    "Windows не підтвердила зміну. Спробуйте ще раз.",
                ),
            }
            .into()
        });
        if result.is_ok() {
            // The page tells the same until Windows shows the new state.
            (view.pages.work, view.pages.done) = (work, true);
        }
        self.read_quick(win);
        self.read_page();
    }

    fn start_work(
        &mut self,
        win: &Window,
        work: Work,
        job: impl FnOnce() -> Result<()> + Send + 'static,
    ) -> Result<()> {
        let Some((view, _)) = self.quick_view() else {
            return Ok(());
        };
        view.pages.work = Some(work);
        view.notice = None;
        self.quick_render(win)?;
        if !cfg!(test) && !self.quick_job(move || Answer::Worked(job())) {
            self.quick_ready(win, Answer::Worked(Err(E_FAIL.into())))?;
        }
        Ok(())
    }

    fn join(&mut self, win: &Window) -> Result<()> {
        let Some((view, known)) = self.quick_view() else {
            return Ok(());
        };
        let about = view.pages.about.as_ref();
        let Some(network) = about.and_then(|key| known.other(key)) else {
            return Ok(());
        };
        if !network.saved() && network.secured {
            self.quick_settings(win, Command::Networks);
            return Ok(());
        }
        if !network.secured {
            let text = match win.uk() {
                true => format!(
                    "Під’єднатися до відкритої мережі «{}»?\nПароля немає, тож люди поруч можуть бачити незахищений трафік, а назву міг узяти хто завгодно.",
                    network.name
                ),
                false => format!(
                    "Connect to the open network “{}”?\nIt has no password, so people nearby can see unprotected traffic, and anyone could have taken this name.",
                    network.name
                ),
            };
            let agreed = win.confirm_action(&text, win.tr("Connect", "Під’єднатися"), true);
            view.panel.activate();
            if !agreed {
                return Ok(());
            }
        }
        let network = network.clone();
        let work = Work::Join(network.key());
        self.start_work(win, work, move || wifi::connect(&network))
    }

    fn leave(&mut self, win: &Window) -> Result<()> {
        let Some((_, known)) = self.quick_view() else {
            return Ok(());
        };
        let Some(Network {
            name,
            adapter: Some(adapter),
            ..
        }) = known.current().cloned()
        else {
            return Ok(());
        };
        self.start_work(win, Work::Leave, move || wifi::disconnect(adapter, &name))
    }

    /// shortcut: Windows has no common way for programs to connect a paired
    /// device, so its own page does it. Sound devices have one, add it when there
    /// is a device to test with.
    fn device_menu(&mut self, win: &Window, id: u16, found: Device) -> Result<()> {
        let mut menu = Menu::default();
        if found.kind == Kind::Audio {
            menu.action(1, win.tr("Sound settings", "Параметри звуку"))
                .mark("\u{e995}");
        }
        let text = match found.connected {
            true => win.tr("Disconnect in Windows…", "Від’єднати у Windows…"),
            false => win.tr("Connect in Windows…", "Під’єднати у Windows…"),
        };
        menu.action(2, text).mark("\u{e713}");
        menu.separator();
        menu.action(3, win.tr("Remove device…", "Видалити пристрій…"))
            .mark("\u{e74d}")
            .danger();
        let Some((view, _)) = self.quick_view() else {
            return Ok(());
        };
        let point = view.panel.below(id).unwrap_or_else(Panel::point);
        let picked = menu.at(win, point)?;
        view.panel.activate();
        match picked {
            1 => {
                self.hide_panel(win);
                self.sound_panel(win, true);
            }
            2 => self.quick_settings(win, Command::Bluetooth),
            3 => return self.remove_device(win, found),
            _ => {}
        }
        Ok(())
    }

    fn remove_device(&mut self, win: &Window, found: Device) -> Result<()> {
        let input = matches!(found.kind, Kind::Mouse | Kind::Keyboard);
        let text = match win.uk() {
            true => format!(
                "Видалити «{}»?\nЩоб користуватися пристроєм знову, його доведеться спарити заново.{}",
                found.name,
                if input {
                    " Якщо це ваша єдина миша чи клавіатура, керувати комп’ютером буде нічим."
                } else {
                    ""
                }
            ),
            false => format!(
                "Remove “{}”?\nTo use the device again, you will have to pair it again.{}",
                found.name,
                if input {
                    " If this is your only mouse or keyboard, you will not be able to control the computer."
                } else {
                    ""
                }
            ),
        };
        let agreed = win.confirm_action(&text, win.tr("Remove", "Видалити"), true);
        if let Some((view, _)) = self.quick_view() {
            view.panel.activate();
        }
        if !agreed {
            return Ok(());
        }
        let work = Work::Remove(found.address.clone());
        self.start_work(win, work, move || bluetooth::remove(&found))
    }

    pub(super) fn page_click(&mut self, win: &Window, id: u16, keyboard: bool) -> Result<()> {
        let Some((view, known)) = self.quick_view() else {
            return Ok(());
        };
        let page = view.pages.now;
        let free = view.pages.work.is_none();
        match id {
            BACK => self.page_back(win, keyboard)?,
            SWITCH if page == Page::Wifi => self.flip(win, Toggle::Wifi, keyboard)?,
            SWITCH => self.flip(win, Toggle::Bluetooth, keyboard)?,
            CURRENT => self.open_network(win, None, keyboard)?,
            COPY => self.copy_address(win, keyboard)?,
            FOOT if page == Page::Bluetooth => self.quick_settings(win, Command::Bluetooth),
            FOOT => self.quick_settings(win, Command::Network),
            WINDOWS_LIST => self.quick_settings(win, Command::Networks),
            LOCATION => self.quick_settings(win, Command::Location),
            SEARCH => {
                self.read_page();
                self.quick_render(win)?;
            }
            LEAVE if free => self.leave(win)?,
            JOIN if free => self.join(win)?,
            _ if page == Page::Wifi => {
                if let Some(key) = view.pages.key(id).cloned() {
                    self.open_network(win, Some(key), keyboard)?;
                }
            }
            _ if free => {
                let all = known.paired.iter().flatten().flatten();
                let key = view.pages.key(id);
                if let Some(found) = all.into_iter().find(|d| Some(&d.address) == key).cloned() {
                    self.device_menu(win, id, found)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Whether the page has rows that the wheel can bring up.
    pub(super) fn page_scroll(&mut self, win: &Window, delta: i16) -> Result<bool> {
        let Some((view, known)) = self.quick_view() else {
            return Ok(false);
        };
        let count = known.others().len();
        if view.pages.now != Page::Wifi || count <= VISIBLE {
            return Ok(false);
        }
        view.wheel.1 += i32::from(delta);
        let steps = view.wheel.1 / 120;
        view.wheel.1 %= 120;
        let last = count - VISIBLE;
        let to = (view.pages.top as i64 - i64::from(steps)).clamp(0, last as i64) as usize;
        if to != view.pages.top {
            view.pages.top = to;
            let (focus, keyboard) = (view.panel.focused(), view.panel.keyboard());
            view.render(win, known, focus, keyboard)?;
        }
        Ok(true)
    }

    /// Arrows walk through everything, also through the rows out of sight.
    pub(super) fn page_arrow(&mut self, win: &Window, down: bool) -> Result<()> {
        let Some((view, known)) = self.quick_view() else {
            return Ok(());
        };
        let id = view.panel.focused();
        let Some(n) = view.order.iter().position(|&o| o == id) else {
            return Ok(());
        };
        let to = match down {
            true => (n + 1).min(view.order.len() - 1),
            false => n.saturating_sub(1),
        };
        let mut focus = view.order[to];
        if view.pages.now == Page::Wifi && id >= ROW && focus < ROW {
            let rows: Vec<_> = known.others().iter().map(|n| n.key()).collect();
            let top = view.pages.top;
            let next = match down {
                true => (top + VISIBLE < rows.len()).then_some((top + 1, top + VISIBLE)),
                false => top.checked_sub(1).map(|top| (top, top)),
            };
            if let Some((top, row)) = next {
                view.pages.top = top;
                focus = view.pages.row(&rows[row]);
            }
        }
        view.render(win, known, focus, true)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{opened, view};
    use super::*;

    fn four() -> List {
        List::Found(vec![
            wifi::sample("Workshop", 4, true, true),
            wifi::sample("Home 5G", 4, true, false),
            wifi::sample("Studio Guest", 1, true, false),
            wifi::sample("Atrium", 1, false, false),
        ])
    }

    fn page(bar: &mut Bar, win: &Window, page: Page) -> Result<()> {
        bar.quick_page(win, page, false)
    }

    fn place(bar: &mut Bar) -> RECT {
        let mut r = RECT::default();
        unsafe { GetWindowRect(view(bar).panel.hwnd, &mut r) }.unwrap();
        r
    }

    fn button(bar: &mut Bar, id: u16) -> (i32, i32, i32, i32) {
        let window = place(bar);
        let mut r = RECT::default();
        let hwnd = view(bar).panel.child(id).unwrap();
        unsafe { GetWindowRect(hwnd, &mut r) }.unwrap();
        (
            r.left - window.left,
            r.top - window.top,
            r.right - r.left,
            r.bottom - r.top,
        )
    }

    #[test]
    fn has_the_drawn_place_and_looking_never_connects() -> Result<()> {
        let (win, mut bar) = opened()?;
        let p = |v| win.px(v);
        bar.quick_click(&win, MORE + WIFI, true)?;
        assert_eq!(view(&mut bar).pages.now, Page::Wifi);
        bar.quick_ready(&win, Answer::Nearby(four(), true))?;
        let r = place(&mut bar);
        assert_eq!((r.left, r.top), (p(2181), p(1011)));
        assert_eq!((r.right - r.left, r.bottom - r.top), (p(367), p(369)));
        assert_eq!(button(&mut bar, CURRENT), (p(12), p(57), p(343), p(48)));
        assert_eq!(button(&mut bar, ROW), (p(12), p(149), p(343), p(36)));
        assert_eq!(button(&mut bar, ROW + 3), (p(12), p(263), p(343), p(36)));
        assert_eq!(button(&mut bar, FOOT), (p(12), p(321), p(343), p(32)));
        bar.quick_click(&win, ROW + 3, false)?;
        assert!(view(&mut bar).order.contains(&JOIN));
        assert_eq!(view(&mut bar).pages.work, None);
        // An open network asks first, and questions are declined in tests.
        bar.quick_click(&win, JOIN, false)?;
        assert_eq!(view(&mut bar).pages.work, None);
        bar.quick_click(&win, BACK, true)?;
        assert_eq!(view(&mut bar).panel.focused(), ROW + 3);
        // The same place connects again, so leaving needs no question.
        bar.quick_click(&win, CURRENT, false)?;
        bar.quick_click(&win, LEAVE, false)?;
        assert_eq!(view(&mut bar).pages.work, Some(Work::Leave));
        bar.quick_ready(&win, Answer::Worked(Err(E_FAIL.into())))?;
        bar.quick_click(&win, BACK, false)?;
        assert_eq!(view(&mut bar).panel.focused(), CURRENT);
        bar.quick_click(&win, ROW, false)?;
        bar.quick_click(&win, JOIN, false)?;
        assert!(matches!(view(&mut bar).pages.work, Some(Work::Join(_))));
        bar.quick_ready(&win, Answer::Worked(Err(E_FAIL.into())))?;
        assert!(view(&mut bar).notice.is_some() && view(&mut bar).pages.work.is_none());
        bar.quick_key(&win, VK_ESCAPE, false)?;
        assert_eq!(view(&mut bar).pages.now, Page::Wifi);
        bar.quick_key(&win, VK_ESCAPE, false)?;
        assert_eq!(view(&mut bar).pages.now, Page::Tiles);
        assert_eq!(view(&mut bar).panel.focused(), MORE + WIFI);
        Ok(())
    }

    #[test]
    fn nothing_moves_when_a_network_opens_and_its_facts_come() -> Result<()> {
        let (win, mut bar) = opened()?;
        page(&mut bar, &win, Page::Wifi)?;
        bar.quick_ready(&win, Answer::Nearby(four(), true))?;
        let seen = |bar: &mut Bar| (place(bar), button(bar, BACK), button(bar, FOOT));
        let before = seen(&mut bar);
        bar.quick_click(&win, CURRENT, true)?;
        assert_eq!(view(&mut bar).pages.now, Page::Network);
        assert_eq!(seen(&mut bar), before);
        // There is nothing to copy before Windows answers.
        assert!(!view(&mut bar).order.contains(&COPY));
        let leave = button(&mut bar, LEAVE);
        let tell = |name: &str, details| Answer::Details(name.into(), details);
        bar.quick_ready(&win, tell("Other", wifi::sample_details()))?;
        assert!(!view(&mut bar).order.contains(&COPY));
        bar.quick_ready(&win, tell("Studio", wifi::sample_details()))?;
        assert!(view(&mut bar).order.contains(&COPY));
        assert_eq!((seen(&mut bar), button(&mut bar, LEAVE)), (before, leave));
        // What Windows does not tell has no row and no words.
        let unknown = Details {
            band: None,
            ..wifi::sample_details()
        };
        bar.quick_ready(&win, tell("Studio", unknown))?;
        assert_eq!(button(&mut bar, LEAVE).1, leave.1 - win.px(FACT));
        assert_eq!(seen(&mut bar), before);
        // A shorter list leaves its place free.
        bar.quick_click(&win, BACK, true)?;
        bar.quick_ready(&win, Answer::Nearby(List::Found(Vec::new()), true))?;
        assert_eq!(seen(&mut bar), before);
        // Another network does not inherit the facts and has no open page yet.
        bar.quick_click(&win, CURRENT, true)?;
        if let Some(Some(r)) = &mut bar.known.radios {
            r.networks[0].name = "Other".into();
        }
        bar.quick_render(&win)?;
        assert!(view(&mut bar).pages.details.is_none());
        Ok(())
    }

    #[test]
    fn a_finished_work_shows_until_windows_tells_the_new_state() -> Result<()> {
        let (win, mut bar) = opened()?;
        page(&mut bar, &win, Page::Wifi)?;
        bar.quick_ready(&win, Answer::Nearby(four(), true))?;
        bar.quick_click(&win, CURRENT, false)?;
        bar.quick_click(&win, LEAVE, false)?;
        bar.quick_ready(&win, Answer::Worked(Ok(())))?;
        assert_eq!(view(&mut bar).pages.work, Some(Work::Leave));
        let mut radios = bar.known.radios.clone().unwrap();
        radios.as_mut().unwrap().networks.clear();
        bar.quick_ready(&win, Answer::Radios(radios))?;
        assert_eq!(view(&mut bar).pages.work, None);
        // There is no network in use any more, so its page is over.
        assert_eq!(view(&mut bar).pages.now, Page::Wifi);
        assert!(!view(&mut bar).order.contains(&CURRENT));
        Ok(())
    }

    #[test]
    fn facts_of_a_network_have_the_units_of_the_language() -> Result<()> {
        let win = Window::isolated(Surface::Bar)?;
        let values = |details: &Details| facts(&win, details).map(|f| f.1);
        let known = |text: [&str; 3]| text.map(|t| Some(t.to_owned()));
        let mut details = wifi::sample_details();
        let english = ["866\u{a0}Mbps", "5\u{a0}GHz", "192.0.2.20"];
        assert_eq!(values(&details), known(english));
        win.test_language(new_win::start::settings::Language::Ukrainian);
        details.band = Some(Band::Ghz2);
        let ukrainian = ["866\u{a0}Мбіт/с", "2,4\u{a0}ГГц", "192.0.2.20"];
        assert_eq!(values(&details), known(ukrainian));
        assert_eq!(values(&Details::default()), [None, None, None]);
        Ok(())
    }

    #[test]
    fn a_changed_signal_keeps_the_rows_and_the_focus() -> Result<()> {
        let (win, mut bar) = opened()?;
        page(&mut bar, &win, Page::Wifi)?;
        bar.quick_ready(&win, Answer::Nearby(four(), true))?;
        bar.quick_click(&win, ROW + 2, true)?;
        bar.quick_ready(
            &win,
            Answer::Nearby(
                List::Found(vec![
                    wifi::sample("New", 4, true, false),
                    wifi::sample("Studio Guest", 4, true, false),
                    wifi::sample("Home 5G", 2, true, false),
                ]),
                true,
            ),
        )?;
        let names: Vec<_> = bar.known.others().iter().map(|n| n.name.clone()).collect();
        assert_eq!(names, ["Home 5G", "Studio Guest", "New"]);
        assert!(view(&mut bar).order.contains(&JOIN));
        bar.quick_click(&win, BACK, true)?;
        bar.quick_ready(&win, Answer::Nearby(four(), true))?;
        assert_eq!(view(&mut bar).panel.focused(), ROW + 2);
        // It goes out of reach, and its page with it.
        bar.quick_click(&win, ROW + 2, true)?;
        bar.quick_ready(&win, Answer::Nearby(List::Found(Vec::new()), true))?;
        assert_eq!(view(&mut bar).pages.now, Page::Wifi);
        assert_eq!(view(&mut bar).panel.focused(), BACK);
        Ok(())
    }

    #[test]
    fn arrows_and_the_wheel_reach_every_network() -> Result<()> {
        let (win, mut bar) = opened()?;
        page(&mut bar, &win, Page::Wifi)?;
        let many = (0..12).map(|n| wifi::sample(&format!("N{n}"), 3, true, false));
        bar.quick_ready(&win, Answer::Nearby(List::Found(many.collect()), true))?;
        let rows = |bar: &mut Bar| view(bar).order.iter().filter(|&&id| id >= ROW).count();
        assert_eq!(rows(&mut bar), VISIBLE);
        bar.quick_click(&win, ROW, true)?;
        bar.quick_click(&win, BACK, true)?;
        for _ in 0..11 {
            bar.quick_key(&win, VK_DOWN, false)?;
        }
        assert_eq!((view(&mut bar).pages.top, rows(&mut bar)), (4, VISIBLE));
        let focus = view(&mut bar).panel.focused();
        assert!(view(&mut bar).pages.key(focus).unwrap().contains("49, 49"));
        bar.quick_key(&win, VK_DOWN, false)?;
        assert_eq!(view(&mut bar).panel.focused(), FOOT);
        assert!(bar.page_scroll(&win, 480)?);
        assert_eq!(view(&mut bar).pages.top, 0);
        Ok(())
    }

    #[test]
    fn every_reason_for_an_empty_list_has_its_own_words() -> Result<()> {
        let (win, mut bar) = opened()?;
        page(&mut bar, &win, Page::Wifi)?;
        bar.quick_ready(&win, Answer::Nearby(List::Denied, false))?;
        let order = view(&mut bar).order.clone();
        assert!(order.contains(&WINDOWS_LIST) && order.contains(&LOCATION));
        // A refusal is not asked about again without the user.
        assert!(!view(&mut bar).pages.searching);
        let mut words = Vec::new();
        for power in [Power::Off, Power::Missing, Power::Blocked] {
            if let Some(Some(r)) = &mut bar.known.radios {
                r.wifi = power;
            }
            words.push(bar.known.silent(&win, Toggle::Wifi, None).unwrap());
        }
        if let Some(Some(r)) = &mut bar.known.radios {
            r.wifi = Power::Off;
        }
        bar.known.modes.as_mut().unwrap().airplane = Some(true);
        words.push(bar.known.silent(&win, Toggle::Wifi, None).unwrap());
        assert!((0..4).all(|i| !words[..i].contains(&words[i])));
        // No list and no current network while the radio is off.
        bar.quick_render(&win)?;
        let order = &view(&mut bar).order;
        assert_eq!(order[..], [BACK, SWITCH, FOOT]);
        // Nor a title of the networks that are not there.
        let (view, known) = bar.quick_view().unwrap();
        let mut all = Vec::new();
        view.wifi(&win, known, 367, &mut all);
        let shown: Vec<_> = all.iter().map(|i| &*i.label).collect();
        let foot = win.tr("Network settings", "Параметри мережі");
        assert_eq!(shown, [&*words[3], "", foot]);
        Ok(())
    }

    #[test]
    fn has_the_drawn_place_and_never_shows_an_unknown_charge() -> Result<()> {
        let (win, mut bar) = opened()?;
        let p = |v| win.px(v);
        bar.quick_click(&win, MORE + BLUETOOTH, true)?;
        let list = vec![
            bluetooth::sample("Studio headphones", Kind::Audio, Some(86), true),
            bluetooth::sample("MX Master", Kind::Mouse, None, true),
            bluetooth::sample("Keyboard", Kind::Keyboard, None, false),
            bluetooth::sample("Phone", Kind::Phone, None, false),
        ];
        bar.quick_ready(&win, Answer::Paired(Some(list.clone())))?;
        let r = place(&mut bar);
        assert_eq!((r.left, r.top), (p(2181), p(988)));
        assert_eq!((r.right - r.left, r.bottom - r.top), (p(367), p(392)));
        assert_eq!(button(&mut bar, ROW), (p(12), p(88), p(343), p(48)));
        assert_eq!(button(&mut bar, ROW + 1), (p(12), p(141), p(343), p(48)));
        assert_eq!(button(&mut bar, ROW + 2), (p(12), p(248), p(343), p(36)));
        assert_eq!(button(&mut bar, ROW + 3), (p(12), p(286), p(343), p(36)));
        assert_eq!(button(&mut bar, FOOT), (p(12), p(344), p(343), p(32)));
        // Menus are closed and questions are declined in tests.
        bar.quick_click(&win, ROW + 1, false)?;
        bar.remove_device(&win, list[1].clone())?;
        assert_eq!(view(&mut bar).pages.work, None);
        // Nothing is connected while Bluetooth is off.
        if let Some(Some(r)) = &mut bar.known.radios {
            r.bluetooth = Power::Off;
        }
        bar.quick_render(&win)?;
        assert_eq!(view(&mut bar).order, [BACK, SWITCH, FOOT]);
        if let Some(Some(r)) = &mut bar.known.radios {
            r.bluetooth = Power::On;
        }
        bar.quick_render(&win)?;
        assert_eq!(view(&mut bar).order.len(), 7);
        bar.quick_ready(&win, Answer::Paired(Some(Vec::new())))?;
        assert_eq!(view(&mut bar).order, [BACK, SWITCH, FOOT]);
        Ok(())
    }
}
