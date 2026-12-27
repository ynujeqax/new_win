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
const PROPERTIES: u16 = 342;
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
/// The height of a fact about the network in use.
const FACT: i32 = 29;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    Tiles,
    Wifi,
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
    /// The network with its details open.
    chosen: Option<String>,
    /// The network in use whose facts are open, and what Windows answered.
    details: Option<(String, Option<Details>)>,
    copied: bool,
    work: Option<Work>,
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
            Page::Bluetooth => known.paired.is_none(),
        };
        let recent = |asked: Instant| asked.elapsed() < Duration::from_millis(200);
        missing && self.asked.is_some_and(recent)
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
            Item::label([8, 12, 32, 32], Style::Glyph(17), "\u{e76b}")
                .button(BACK, win.tr("Back", "Назад")),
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
        let mut v = self.head(win, known, width);
        let mut height = match self.pages.now {
            Page::Bluetooth => self.bluetooth(win, known, width, &mut v),
            _ => self.wifi(win, known, width, &mut v),
        };
        if let Some(notice) = &self.notice {
            let rect = [20, height - 12, width - 40, 20];
            v.push(Item::label(rect, Style::Notice, notice));
            height += 20;
        }
        self.order = v.iter().map(|item| item.id).filter(|&id| id != 0).collect();
        let row = self.order.iter().find(|&&id| id >= ROW);
        let focus = match row {
            _ if self.order.contains(&focus) => focus,
            // The row has gone or scrolled away.
            Some(&row) if focus >= ROW || focus == JOIN => row,
            _ => BACK,
        };
        self.panel.update(win, (width, height), v, focus, keyboard)
    }

    fn wifi(&mut self, win: &Window, known: &Known, width: i32, v: &mut Vec<Item>) -> i32 {
        let wide = width - 24;
        let mut y = 57;
        let now = known.current();
        // The next connection has another speed and address, even with this name.
        let ended = |d: &mut (String, _)| now.is_none_or(|n| n.name != d.0);
        self.pages.details.take_if(ended);
        if let Some(now) = now {
            let open = self.pages.details.as_ref();
            let more = if open.is_some() { 3 * FACT } else { 0 };
            v.push(Item::label([12, y, wide, 101 + more], Style::Card, ""));
            let mark = signal(now.bars.unwrap_or(4));
            v.push(Item::label([26, y + 16, 20, 20], Style::Sign, mark));
            let name = [58, y + 9, width - 84, 20];
            v.push(Item::label(name, Style::Name, &now.name));
            let state = match (&self.pages.work, now.internet, now.open) {
                (Some(Work::Leave), ..) => win.tr("Disconnecting…", "Від’єднання…"),
                (_, false, _) => win.tr(
                    "Connected without internet",
                    "Під’єднано без доступу до інтернету",
                ),
                (_, true, true) => win.tr("Connected, open", "Під’єднано, без пароля"),
                (_, true, false) => win.tr("Connected, secured", "Під’єднано, захищено"),
            };
            v.push(Item::label(
                [58, y + 29, width - 84, 18],
                Style::Muted,
                state,
            ));
            // Above the buttons: the panel grows upwards, so they stay under
            // the pointer.
            if let Some((_, answer)) = open {
                let none = Details::default();
                let rows = facts(win, answer.as_ref().unwrap_or(&none));
                for (n, (name, value)) in (0..).zip(rows) {
                    let y = y + 52 + FACT * n;
                    let value = value.unwrap_or_else(|| {
                        let text = match answer {
                            Some(_) => win.tr("Unavailable", "Недоступно"),
                            None => win.tr("Checking…", "Перевірка…"),
                        };
                        text.into()
                    });
                    v.push(Item::label([58, y, 80, FACT], Style::Fact, name));
                    let rect = [140, y, width - 198, FACT];
                    v.push(Item::label(rect, Style::Label, value));
                }
                if answer.as_ref().is_some_and(|d| d.address.is_some()) {
                    let (mark, name) = match self.pages.copied {
                        true => ("\u{e73e}", win.tr("Copied", "Скопійовано")),
                        false => (
                            "\u{e8c8}",
                            win.tr("Copy the IPv4 address", "Копіювати адресу IPv4"),
                        ),
                    };
                    let rect = [width - 56, y + 52 + 2 * FACT, 30, FACT];
                    v.push(Item::label(rect, Style::Tool(14), mark).button(COPY, name));
                }
            }
            let text = win.tr("Properties", "Властивості");
            let (mark, name) = match open {
                None => ("\u{e70d}", text),
                Some(_) => (
                    "\u{e70e}",
                    win.tr("Hide the properties", "Сховати властивості"),
                ),
            };
            y += more;
            v.push(
                Item::label(
                    [width - 139 - FRAMES - 118, y + 57, 118, 32],
                    Style::Plain(mark),
                    text,
                )
                .button(PROPERTIES, name),
            );
            let text = win.tr("Disconnect", "Від’єднатися");
            v.push(
                Item::label([width - 139, y + 57, 113, 32], Style::Push, text)
                    .button(LEAVE, format!("{text} · {}", now.name)),
            );
            y += 121;
        }
        let others = known.others();
        let silent = known.silent(win, Toggle::Wifi, self.busy);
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
        if silent.is_none() {
            v.push(
                Item::label([width - 47, y - 9, 32, 32], Style::Tool(15), "\u{e895}")
                    .button(SEARCH, win.tr("Search again", "Шукати знову")),
            );
        }
        y += 24;
        let line = |y, text: &str| Item::label([20, y + 8, width - 40, 20], Style::Notice, text);
        let empty = match (&silent, &known.nearby) {
            (Some(text), _) => Some(text.clone()),
            (None, None) => Some(
                win.tr(
                    "Searching. Windows may ask for a permission.",
                    "Пошук. Windows може попросити дозвіл.",
                )
                .into(),
            ),
            (None, Some(List::Failed)) => Some(
                win.tr("Windows did not answer", "Windows не відповіла")
                    .into(),
            ),
            (None, Some(List::Found(_))) if others.is_empty() => Some(
                match self.pages.searching {
                    true => win.tr("Searching…", "Пошук…"),
                    false => win.tr("No other networks nearby", "Інших мереж поруч немає"),
                }
                .into(),
            ),
            _ => None,
        };
        if let Some(text) = empty {
            v.push(line(y, &text));
            y += 38;
        } else if known.nearby == Some(List::Denied) {
            // Windows keeps its own list, and it works without this permission.
            v.push(line(
                y,
                win.tr(
                    "Windows gives this list only to programs",
                    "Windows дає цей список лише програмам,",
                ),
            ));
            v.push(line(
                y + 20,
                win.tr(
                    "that may know the location of the computer.",
                    "яким дозволено знати розташування.",
                ),
            ));
            y += 58;
            for (id, mark, text) in [
                (
                    WINDOWS_LIST,
                    "\u{e701}",
                    win.tr("Open the list of Windows", "Відкрити список Windows"),
                ),
                (
                    LOCATION,
                    "\u{e713}",
                    win.tr("Location permission", "Дозвіл на розташування"),
                ),
            ] {
                v.push(Item::label([12, y, wide, 36], Style::Entry(mark), text).button(id, text));
                y += 38;
            }
        } else {
            self.pages.top = self.pages.top.min(others.len().saturating_sub(VISIBLE));
            let top = self.pages.top;
            let from = y;
            for network in others.iter().skip(top).take(VISIBLE) {
                y += self.network(win, network, [12, y, wide], v);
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
        v.push(Item::label([18, y + 8, width - 36, 1], Style::Rule, ""));
        let text = win.tr("Network settings", "Параметри мережі");
        v.push(
            Item::label([12, y + 20, wide, 32], Style::Entry("\u{e713}"), text).button(FOOT, text),
        );
        y + 68
    }

    /// Returns the height that the row took.
    fn network(
        &mut self,
        win: &Window,
        network: &Found,
        [x, y, wide]: [i32; 3],
        v: &mut Vec<Item>,
    ) -> i32 {
        let key = network.key();
        let id = self.pages.row(&key);
        let kind = match network.secured {
            true => win.tr("Secured", "Захищена"),
            false => win.tr("Open", "Відкрита"),
        };
        let joining = self.pages.work == Some(Work::Join(key.clone()));
        let open = self.pages.chosen.as_ref() == Some(&key);
        if open {
            v.push(Item::label([x, y, wide, 100], Style::Card, ""));
        }
        let style = Style::Fold(signal(network.bars), open);
        let name = format!("{} · {kind} · {}/4", network.name, network.bars);
        let mut row = Item::label([x, y, wide, 36], style, &network.name).button(id, name);
        row.detail = match joining {
            true => win.tr("Connecting…", "З’єднання…").into(),
            false => kind.into(),
        };
        v.push(row);
        if !open {
            return 38;
        }
        let about = match (network.blocked, network.saved(), network.secured) {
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
        };
        let rect = [x + 36, y + 37, wide - 48, 18];
        v.push(Item::label(rect, Style::Muted, about));
        if !network.blocked {
            let text = match network.saved() || !network.secured {
                true => win.tr("Connect", "З’єднатися"),
                false => win.tr("Connect…", "З’єднатися…"),
            };
            v.push(
                Item::label([x + wide - 127, y + 60, 113, 32], Style::Push, text)
                    .button(JOIN, format!("{text} · {}", network.name)),
            );
        }
        102
    }

    fn bluetooth(&mut self, win: &Window, known: &Known, width: i32, v: &mut Vec<Item>) -> i32 {
        let wide = width - 24;
        let mut y = 63;
        let silent = known.silent(win, Toggle::Bluetooth, self.busy);
        if let Some(text) = &silent {
            v.push(Item::label([20, y, width - 40, 20], Style::Notice, text));
            y += 34;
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
            v.push(Item::label([20, y + 8, width - 40, 1], Style::Rule, ""));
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
        v.push(Item::label([18, y + 8, width - 36, 1], Style::Rule, ""));
        let text = win.tr("Add a device", "Додати пристрій");
        v.push(
            Item::label([12, y + 20, wide, 32], Style::Entry("\u{e710}"), text).button(FOOT, text),
        );
        y + 68
    }
}

impl Bar {
    pub(super) fn quick_page(&mut self, win: &Window, page: Page, keyboard: bool) -> Result<()> {
        let Some((view, known)) = self.quick_view() else {
            return Ok(());
        };
        let from = view.pages.now;
        let work = view.pages.work.take();
        view.pages = Pages {
            now: page,
            work,
            ..Default::default()
        };
        view.notice = None;
        view.panel.turns = true;
        view.pages.asked = match page {
            Page::Tiles => None,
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
        Ok(())
    }

    /// The first answer is what Windows remembers. A new search follows it.
    pub(super) fn read_page(&mut self) {
        let Some((view, _)) = self.quick_view() else {
            return;
        };
        match view.pages.now {
            Page::Tiles => {}
            Page::Wifi => {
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
        if view.pages.now != Page::Wifi {
            return false;
        }
        view.pages.searching = more;
        if more && !cfg!(test) {
            self.quick_job(|| Answer::Nearby(wifi::search(), true));
        }
        changed || !more
    }

    pub(super) fn detailed(&mut self, answer: Details) -> bool {
        let Some((view, _)) = self.quick_view() else {
            return false;
        };
        let place = view.pages.details.as_mut();
        place.is_some_and(|(_, details)| details.replace(answer.clone()) != Some(answer))
    }

    /// Opens or closes the facts about the network in use.
    fn show_details(&mut self, win: &Window, keyboard: bool) -> Result<()> {
        let Some((view, known)) = self.quick_view() else {
            return Ok(());
        };
        let Some(now) = known.current() else {
            return Ok(());
        };
        let adapter = now.adapter;
        let old = view.pages.details.take();
        let open = old.is_none_or(|d| d.0 != now.name);
        view.pages.details = open.then(|| (now.name.clone(), None));
        view.pages.copied = false;
        view.render(win, known, PROPERTIES, keyboard)?;
        if open && !cfg!(test) {
            self.quick_job(move || Answer::Details(wifi::details(adapter)));
        }
        Ok(())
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
            match work {
                Some(Work::Join(_)) => win.tr(
                    "Could not connect. Check the saved password.",
                    "Не вдалося з’єднатися. Перевірте пароль.",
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
            view.pages.chosen = None;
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
        let chosen = view.pages.chosen.as_ref();
        let Some(network) = known
            .others()
            .into_iter()
            .find(|n| Some(&n.key()) == chosen)
        else {
            return Ok(());
        };
        if !network.saved() && network.secured {
            self.quick_settings(win, Command::Networks);
            return Ok(());
        }
        if !network.secured {
            let text = match win.uk() {
                true => format!(
                    "З’єднатися з відкритою мережею «{}»?\nПароля немає, тож люди поруч можуть бачити незахищений трафік, а назву міг узяти хто завгодно.",
                    network.name
                ),
                false => format!(
                    "Connect to the open network “{}”?\nIt has no password, so people nearby can see unprotected traffic, and anyone could have taken this name.",
                    network.name
                ),
            };
            let agreed = win.confirm_action(&text, win.tr("Connect", "З’єднатися"), true);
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
            BACK => self.quick_page(win, Page::Tiles, keyboard)?,
            SWITCH if page == Page::Wifi => self.flip(win, Toggle::Wifi, keyboard)?,
            SWITCH => self.flip(win, Toggle::Bluetooth, keyboard)?,
            PROPERTIES => self.show_details(win, keyboard)?,
            COPY => self.copy_address(win, keyboard)?,
            FOOT if page == Page::Wifi => self.quick_settings(win, Command::Network),
            FOOT => self.quick_settings(win, Command::Bluetooth),
            WINDOWS_LIST => self.quick_settings(win, Command::Networks),
            LOCATION => self.quick_settings(win, Command::Location),
            SEARCH => {
                self.read_page();
                self.quick_render(win)?;
            }
            LEAVE if free => self.leave(win)?,
            JOIN if free => self.join(win)?,
            _ if page == Page::Wifi => {
                let key = view.pages.key(id).cloned();
                if key.is_some() && free {
                    let same = view.pages.chosen == key;
                    view.pages.chosen = key.filter(|_| !same);
                    view.notice = None;
                    view.render(win, known, id, keyboard)?;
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
        if view.pages.now == Page::Wifi && (id >= ROW || id == JOIN) && focus != JOIN && focus < ROW
        {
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
        assert_eq!((r.left, r.top), (p(2181), p(958)));
        assert_eq!((r.right - r.left, r.bottom - r.top), (p(367), p(422)));
        assert_eq!(button(&mut bar, ROW), (p(12), p(202), p(343), p(36)));
        assert_eq!(button(&mut bar, ROW + 3), (p(12), p(316), p(343), p(36)));
        assert_eq!(button(&mut bar, FOOT), (p(12), p(374), p(343), p(32)));
        bar.quick_click(&win, ROW + 3, false)?;
        assert!(view(&mut bar).order.contains(&JOIN));
        assert_eq!(view(&mut bar).pages.work, None);
        // An open network asks first, and questions are declined in tests.
        bar.quick_click(&win, JOIN, false)?;
        assert_eq!(view(&mut bar).pages.work, None);
        // The same place connects again, so leaving needs no question.
        bar.quick_click(&win, LEAVE, false)?;
        assert_eq!(view(&mut bar).pages.work, Some(Work::Leave));
        bar.quick_ready(&win, Answer::Worked(Err(E_FAIL.into())))?;
        bar.quick_click(&win, ROW, false)?;
        bar.quick_click(&win, JOIN, false)?;
        assert!(matches!(view(&mut bar).pages.work, Some(Work::Join(_))));
        bar.quick_ready(&win, Answer::Worked(Err(E_FAIL.into())))?;
        assert!(view(&mut bar).notice.is_some() && view(&mut bar).pages.work.is_none());
        bar.quick_key(&win, VK_ESCAPE, false)?;
        assert_eq!(view(&mut bar).pages.now, Page::Tiles);
        assert_eq!(view(&mut bar).panel.focused(), MORE + WIFI);
        Ok(())
    }

    #[test]
    fn the_properties_open_in_the_card_and_keep_the_buttons_in_place() -> Result<()> {
        let (win, mut bar) = opened()?;
        page(&mut bar, &win, Page::Wifi)?;
        bar.quick_ready(&win, Answer::Nearby(four(), true))?;
        let on_screen = |bar: &mut Bar| place(bar).top + button(bar, PROPERTIES).1;
        let (height, at) = (place(&mut bar), on_screen(&mut bar));
        let height = height.bottom - height.top;
        bar.quick_click(&win, PROPERTIES, true)?;
        let r = place(&mut bar);
        assert_eq!(r.bottom - r.top, height + win.px(3 * FACT));
        assert_eq!(on_screen(&mut bar), at);
        // There is nothing to copy before Windows answers.
        assert!(!view(&mut bar).order.contains(&COPY));
        bar.quick_ready(&win, Answer::Details(wifi::sample_details()))?;
        assert!(view(&mut bar).order.contains(&COPY));
        assert_eq!(view(&mut bar).panel.focused(), PROPERTIES);
        bar.quick_ready(&win, Answer::Details(Details::default()))?;
        assert!(!view(&mut bar).order.contains(&COPY));
        // Another network does not inherit them, nor does the next connection
        // to this one.
        for name in ["Other", "Studio"] {
            if let Some(Some(r)) = &mut bar.known.radios {
                r.networks[0].name = name.into();
            }
            bar.quick_render(&win)?;
            let r = place(&mut bar);
            assert_eq!(r.bottom - r.top, height);
        }
        for shown in [true, false] {
            bar.quick_click(&win, PROPERTIES, true)?;
            assert_eq!(view(&mut bar).pages.details.is_some(), shown);
        }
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
        assert_eq!(view(&mut bar).panel.focused(), ROW + 2);
        assert!(view(&mut bar).order.contains(&JOIN));
        // It goes out of reach with its details.
        bar.quick_ready(&win, Answer::Nearby(List::Found(Vec::new()), true))?;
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
        for _ in 0..12 {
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
        bar.quick_ready(&win, Answer::Paired(Some(Vec::new())))?;
        assert_eq!(view(&mut bar).order, [BACK, SWITCH, FOOT]);
        Ok(())
    }
}
