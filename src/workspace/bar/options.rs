//! Taskbar settings: one panel above the bar. The values of a choice stand in
//! its row. The panel only reports a choice, the bar saves it.
use super::{
    flyout::{self, Item, Style},
    *,
};
use crate::{
    theme::{size, track, track_width},
    workspace::controls,
};
use new_win::{
    native::{displays, folders, startup},
    taskbar::{Grouping, Hide},
};

const CLOSE: u16 = flyout::FIRST_ID;
pub(super) const BACK: u16 = CLOSE + 1;
const HEIGHT: u16 = CLOSE + 2;
const ICONS: u16 = CLOSE + 3;
const GROUPING: u16 = CLOSE + 4;
const MIDDLE: u16 = CLOSE + 5;
const HIDE: u16 = CLOSE + 6;
const DESKTOP_BUTTON: u16 = CLOSE + 7;
const RIGHT_EDGE: u16 = CLOSE + 8;
const APPEARANCE: u16 = CLOSE + 9;
const LOADS: u16 = CLOSE + 10;
const KEYS: u16 = CLOSE + 11;
const STARTUP: u16 = CLOSE + 12;
const FOLDERS: u16 = CLOSE + 13;
pub(super) const WINDOWS: u16 = CLOSE + 14;
const SEARCH: u16 = CLOSE + 15;
const EXIT: u16 = CLOSE + 16;
const COPIES: u16 = CLOSE + 17;
const SHOTS: u16 = CLOSE + 18;
const SWITCHER: u16 = CLOSE + 19;
const DISPLAYS: u16 = CLOSE + 20;
/// The page of the keys.
pub(super) const KEYBOARD: u16 = CLOSE + 21;
/// The switches of the widgets, as `Role::WIDGETS` has them.
const WIDGETS: u16 = CLOSE + 22;
/// The values of a choice follow it, at most eight of each.
const VALUES: u16 = CLOSE + 100;
const WIDTH: i32 = 386;
const ROW: i32 = 39;

#[derive(Debug, PartialEq)]
pub(super) enum Action {
    Stay,
    Close,
    Save(Options),
    /// Windows keeps this one, not our settings.
    Startup(bool),
    /// Another program opens folders, and only it can give them back.
    Taken,
    Appearance,
    /// Back to the bar of Windows.
    Exit,
}

pub(super) struct View {
    pub panel: flyout::Panel,
    /// `LOADS`, `WINDOWS`, `KEYBOARD`, or 0 for the first page.
    page: u16,
    options: Options,
    startup: bool,
    taken: bool,
    order: Vec<u16>,
    /// The panel follows its settings only while the bar stays in place.
    place: Place,
}

/// The left, right and lower edge of the bar and its scale. Its height is one
/// of the settings.
type Place = ([i32; 3], u32);

/// A value of a choice.
struct Value {
    next: Options,
    /// What its button says.
    label: String,
    name: String,
    /// Why it cannot be used now.
    reason: Option<&'static str>,
}

/// The button of the value `n`.
fn button(choice: u16, n: usize) -> u16 {
    VALUES + (choice - CLOSE) * 8 + n as u16
}

/// The choice and the number of a value for its button.
fn value(id: u16) -> Option<(u16, usize)> {
    let n = id.checked_sub(VALUES)?;
    Some((CLOSE + n / 8, usize::from(n % 8)))
}

fn place(win: &Window) -> Place {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(win.handle, &mut r);
    }
    ([r.left, r.right, r.bottom], win.dpi())
}

/// The short and the whole name.
type Names = (&'static str, &'static str);

fn grouping(win: &Window, value: Grouping) -> Names {
    let same = |name| (name, name);
    match value {
        Grouping::Always => same(win.tr("Always", "Завжди")),
        Grouping::WhenFull => (
            win.tr("When full", "За потреби"),
            win.tr("When the taskbar is full", "Коли бракує місця"),
        ),
        Grouping::Never => same(win.tr("Never", "Ніколи")),
    }
}

fn hide(win: &Window, value: Hide) -> Names {
    let same = |name| (name, name);
    match value {
        Hide::Never => same(win.tr("Never", "Ніколи")),
        Hide::Covered => (
            win.tr("In the way", "Заважає"),
            win.tr(
                "When a window needs its place",
                "Коли її місце займає вікно",
            ),
        ),
        Hide::Always => same(win.tr("Always", "Завжди")),
    }
}

fn middle(win: &Window, value: Middle) -> Names {
    let same = |name| (name, name);
    match value {
        Middle::None => same(win.tr("Nothing", "Нічого")),
        Middle::NewWindow => same(win.tr("New window", "Нове вікно")),
        Middle::Close => (
            win.tr("Close", "Закрити"),
            win.tr("Close one window", "Закрити одне вікно"),
        ),
    }
}

fn title(win: &Window, id: u16) -> &'static str {
    match id {
        HEIGHT => win.tr("Height", "Висота"),
        ICONS => win.tr("App icons", "Значки програм"),
        GROUPING => win.tr("Group windows", "Групувати вікна"),
        MIDDLE => win.tr("Middle click", "Середня кнопка"),
        HIDE => win.tr("Hide taskbar", "Ховати панель"),
        LOADS => win.tr("Resource widgets", "Показники ресурсів"),
        WINDOWS => win.tr("Window buttons", "Кнопки вікон"),
        KEYBOARD => win.tr("Keys", "Клавіші"),
        _ => win.tr("Taskbar settings", "Параметри панелі завдань"),
    }
}

fn values(win: &Window, id: u16, now: Options) -> Vec<Value> {
    let size = |next: Options, size: u8, reason| Value {
        next,
        label: size.to_string(),
        name: format!("{size} px"),
        reason: (!next.valid()).then_some(reason),
    };
    let named = |next, (label, name): Names| Value {
        next,
        label: label.into(),
        name: name.into(),
        reason: None,
    };
    match id {
        HEIGHT => Options::HEIGHTS
            .map(|height| {
                let reason = win.tr("choose smaller icons first", "спочатку зменште значки");
                size(Options { height, ..now }, height, reason)
            })
            .into(),
        ICONS => Options::ICONS
            .map(|icon| {
                let reason = win.tr("needs a taller taskbar", "потрібна вища панель");
                size(Options { icon, ..now }, icon, reason)
            })
            .into(),
        GROUPING => [Grouping::Always, Grouping::WhenFull, Grouping::Never]
            .map(|value| {
                let next = Options {
                    grouping: value,
                    ..now
                };
                named(next, grouping(win, value))
            })
            .into(),
        MIDDLE => [Middle::None, Middle::NewWindow, Middle::Close]
            .map(|value| {
                let next = Options {
                    middle: value,
                    ..now
                };
                named(next, middle(win, value))
            })
            .into(),
        HIDE => [Hide::Never, Hide::Covered, Hide::Always]
            .map(|value| named(Options { hide: value, ..now }, hide(win, value)))
            .into(),
        _ => Vec::new(),
    }
}

/// The width of a value beside others. The chosen one is bold, and the others
/// stay when it changes.
pub(super) fn cell_width(text: &str) -> i32 {
    let wide = controls::themed(|t, dpi, _| {
        let wide = crate::ink::measure(t.caption, text).map_or(0, |(w, _)| w);
        (wide * 96 + dpi as i32 - 1) / dpi as i32
    });
    (wide + 16).max(37)
}

/// A choice with its values side by side. A value that is not possible now
/// says why.
fn choice(win: &Window, id: u16, y: i32, now: Options, v: &mut Vec<Item>) {
    let title = title(win, id);
    let label = match id {
        HEIGHT | ICONS => format!("{title}, px"),
        _ => title.into(),
    };
    v.push(Item::label([20, y, 200, 36], Style::Notice, label));
    let values = values(win, id, now);
    let widths: Vec<_> = values
        .iter()
        .map(|value| cell_width(&value.label))
        .collect();
    // It ends where the switches end.
    let whole = track_width(&widths);
    let (x, y) = (363 - whole, y + 2);
    v.push(Item::label([x, y, whole, size::FIELD], Style::Track, ""));
    let places = track([x, y], &widths);
    for (n, (value, place)) in values.into_iter().zip(places).enumerate() {
        let on = value.next == now;
        let state = match value.reason {
            Some(reason) => format!(" · {reason}"),
            None if on => format!(" · {}", win.tr("Selected", "Вибрано")),
            None => String::new(),
        };
        let style = Style::Cell {
            on,
            dead: value.reason.is_some(),
            more: value.reason.is_some()
                || value.name != value.label && !matches!(id, HEIGHT | ICONS),
        };
        let name = format!("{title} · {}{state}", value.name);
        let cell = Item::label(place, style, value.label);
        v.push(cell.button(button(id, n), name));
    }
}

/// The name of a group of rows, which begin below it.
fn heading(name: &str, y: &mut i32, v: &mut Vec<Item>) {
    v.push(Item::label([20, *y, 346, 18], Style::Hint(false), name));
    *y += 26;
}

/// The line between two groups.
fn rule(y: &mut i32, v: &mut Vec<Item>) {
    v.push(Item::label([20, *y + 8, 343, 1], Style::Rule, ""));
    *y += 21;
}

fn switch(win: &Window, id: u16, name: &str, on: bool, y: &mut i32, v: &mut Vec<Item>) {
    let state = if on {
        win.tr("On", "Увімкнено")
    } else {
        win.tr("Off", "Вимкнено")
    };
    v.push(
        Item::label([12, *y, 362, 36], Style::Switch(on), name)
            .button(id, format!("{name} · {state}")),
    );
    *y += ROW;
}

/// The way to another page, and what it says now.
fn page(id: u16, name: &str, now: &str, y: &mut i32, v: &mut Vec<Item>) {
    let spoken = match now {
        "" => name.to_owned(),
        _ => format!("{name} · {now}"),
    };
    let mut row = Item::label([12, *y, 362, 36], Style::Choice, name).button(id, spoken);
    row.detail = now.into();
    v.push(row);
    *y += ROW;
}

impl View {
    pub fn open(win: &Window, from: u16) -> Result<Self> {
        let mut panel = flyout::Panel::new(win, from, title(win, 0))?;
        panel.least = Some(0);
        let mut view = Self {
            panel,
            page: 0,
            options: win.bar_options(),
            startup: startup::taskbar().unwrap_or(false),
            taken: folders::taken(),
            order: Vec::new(),
            place: place(win),
        };
        view.render(win, HEIGHT, false)?;
        Ok(view)
    }

    fn first_page(&self, win: &Window, v: &mut Vec<Item>) -> i32 {
        let o = self.options;
        let mut y = 61;
        heading(win.tr("Appearance", "Вигляд"), &mut y, v);
        for id in [HEIGHT, ICONS] {
            choice(win, id, y, o, v);
            y += ROW;
        }
        let shown = match o.widgets(win.uk()) {
            none if none.is_empty() => win.tr("Off", "Вимкнено").into(),
            on => on.join(", "),
        };
        page(LOADS, title(win, LOADS), &shown, &mut y, v);
        let name = win.tr("Virtual desktops button", "Кнопка віртуальних столів");
        switch(win, DESKTOP_BUTTON, name, o.desktops, &mut y, v);

        rule(&mut y, v);
        heading(win.tr("Behavior", "Поведінка"), &mut y, v);
        for id in [GROUPING, MIDDLE, HIDE] {
            choice(win, id, y, o, v);
            y += ROW;
        }
        let name = win.tr(
            "Right edge shows the desktop",
            "Правий край показує робочий стіл",
        );
        switch(win, RIGHT_EDGE, name, o.edge, &mut y, v);
        let shown = if o.displays {
            win.tr("On the display of the window", "На моніторі вікна")
        } else {
            win.tr("Main display only", "Лише на основному моніторі")
        };
        page(WINDOWS, title(win, WINDOWS), shown, &mut y, v);

        rule(&mut y, v);
        heading(
            win.tr("Together with Windows", "Разом із Windows"),
            &mut y,
            v,
        );
        let own = [
            ("Win", true),
            ("Win+S", o.search),
            ("Win+V", o.copies),
            ("Alt+Tab", o.switcher),
        ];
        let own: Vec<_> = own.iter().filter(|key| key.1).map(|key| key.0).collect();
        let shown = match o.keys {
            true => own.join(", "),
            false => win.tr("Off", "Вимкнено").into(),
        };
        page(KEYBOARD, title(win, KEYBOARD), &shown, &mut y, v);
        for (id, on, name) in [
            (
                SHOTS,
                o.shots,
                win.tr("Show a new screenshot", "Показувати новий знімок екрана"),
            ),
            (
                FOLDERS,
                o.folders && !self.taken,
                win.tr("Folders open in new_win", "Папки відкриває new_win"),
            ),
            (
                STARTUP,
                self.startup,
                win.tr("Start when I sign in", "Запускати при вході в Windows"),
            ),
        ] {
            switch(win, id, name, on, &mut y, v);
        }

        rule(&mut y, v);
        let name = win.tr("Start settings", "Параметри «Пуску»");
        page(APPEARANCE, name, "", &mut y, v);
        let name = win.tr(
            "Switch back to the Windows taskbar",
            "Повернути панель Windows",
        );
        page(EXIT, name, "", &mut y, v);
        y + 9
    }

    /// Which keys are ours, and what the others do.
    fn keys_page(win: &Window, o: Options, v: &mut Vec<Item>) -> i32 {
        let mut y = 53;
        let name = win.tr("Windows key opens new_win", "Клавіша Win відкриває new_win");
        switch(win, KEYS, name, o.keys, &mut y, v);
        let reason = win.tr("needs the Windows key", "потрібна клавіша Win");
        for (id, on, name) in [
            (
                SEARCH,
                o.search,
                win.tr("Win+S searches in new_win", "Win+S шукає в new_win"),
            ),
            (
                COPIES,
                o.copies,
                win.tr("Win+V shows what was copied", "Win+V показує скопійоване"),
            ),
            (
                SWITCHER,
                o.switcher,
                win.tr(
                    "Alt+Tab shows large pictures",
                    "Alt+Tab показує великі зображення",
                ),
            ),
        ] {
            if o.keys {
                switch(win, id, name, on, &mut y, v);
                continue;
            }
            let text = format!("{name} · {reason}");
            v.push(Item::label([20, y, 346, 36], Style::Muted, text));
            y += ROW;
        }
        if !o.keys {
            return y + 9;
        }
        rule(&mut y, v);
        heading(win.tr("Also", "А ще"), &mut y, v);
        for (name, keys) in [
            (win.tr("Files", "Провідник"), "Win+E"),
            (
                win.tr("Task Manager", "Диспетчер завдань"),
                "Ctrl+Shift+Esc",
            ),
            (win.tr("Quick settings", "Швидкі налаштування"), "Win+A"),
            (
                win.tr("A program by its place", "Програма за її місцем"),
                "Win+1…9",
            ),
            (
                win.tr("Window on top of others", "Вікно поверх інших"),
                "Win+Ctrl+T",
            ),
            (
                win.tr("Color from the screen", "Колір з екрана"),
                "Win+Shift+C",
            ),
            (
                win.tr("Part of the screen", "Частина екрана"),
                "Print Screen",
            ),
        ] {
            if keys == "Print Screen" && !o.shots {
                continue;
            }
            v.push(Item::label([20, y, 200, 30], Style::Notice, name));
            v.push(Item::label([190, y, 173, 30], Style::Keys, keys));
            y += 32;
        }
        y + 11
    }

    /// What stands at the left end of the bar.
    fn loads_page(win: &Window, o: Options, v: &mut Vec<Item>) -> i32 {
        let mut y = 53;
        let on = [o.cpu, o.gpu, o.memory, o.network];
        for ((id, role), on) in (WIDGETS..).zip(Role::WIDGETS).zip(on) {
            switch(win, id, loads::name(win, role), on, &mut y, v);
        }
        let text = win.tr(
            "A click on one opens its chart in Task Manager.",
            "Клацання по показнику відкриває його графік.",
        );
        v.push(Item::label([20, y + 1, 346, 20], Style::Notice, text));
        y + 33
    }

    /// Where the buttons of windows are, and the displays that are connected.
    fn windows_page(win: &Window, on: bool, all: &[displays::Display], v: &mut Vec<Item>) -> i32 {
        let name = win.tr(
            "Each display shows its own windows",
            "Кожен монітор показує свої вікна",
        );
        let state = if on {
            win.tr("On", "Увімкнено")
        } else {
            win.tr("Off", "Вимкнено")
        };
        v.push(
            Item::label([12, 53, 362, 36], Style::Switch(on), name)
                .button(DISPLAYS, format!("{name} · {state}")),
        );
        let text = if on {
            win.tr(
                "Start and pinned programs stay on the main one.",
                "«Пуск» і закріплене лишаються на основному.",
            )
        } else {
            win.tr(
                "The main display has the buttons of all windows.",
                "Кнопки всіх вікон є лише на основному моніторі.",
            )
        };
        v.push(Item::label([20, 91, 346, 20], Style::Notice, text));
        v.push(Item::label(
            [20, 125, 346, 18],
            Style::Hint(false),
            win.tr("Connected displays", "Під’єднані монітори"),
        ));
        let mut others = 1;
        for (n, display) in all.iter().enumerate() {
            let name = if display.primary {
                win.tr("Main display", "Основний монітор").to_owned()
            } else {
                others += 1;
                format!("{} {others}", win.tr("Display", "Монітор"))
            };
            let r = display.bounds;
            let rect = [12, 149 + ROW * n as i32, 362, 36];
            let mut item = Item::label(rect, Style::Listed("\u{e7f4}"), name);
            item.detail = format!("{} × {}", r.right - r.left, r.bottom - r.top);
            v.push(item);
        }
        149 + ROW * all.len() as i32 + 12
    }

    pub fn render(&mut self, win: &Window, focus: u16, keyboard: bool) -> Result<()> {
        let mut v = Vec::new();
        let mut left = 20;
        if self.page != 0 {
            v.push(
                Item::label([8, 12, 32, 32], Style::Glyph(17), "\u{e76b}")
                    .button(BACK, win.tr("Back", "Назад")),
            );
            left = 47;
        }
        v.push(Item::label(
            [left, 17, WIDTH - left - 50, 22],
            Style::Heading,
            title(win, self.page),
        ));
        v.push(
            Item::label([WIDTH - 43, 12, 32, 32], Style::Glyph(16), "\u{f00a}")
                .button(CLOSE, win.tr("Close", "Закрити")),
        );
        let height = match self.page {
            0 => self.first_page(win, &mut v),
            KEYBOARD => Self::keys_page(win, self.options, &mut v),
            LOADS => Self::loads_page(win, self.options, &mut v),
            _ => Self::windows_page(win, self.options.displays, &displays::list()?, &mut v),
        };
        self.order = v.iter().map(|item| item.id).filter(|&id| id != 0).collect();
        let focus = self.chosen(win, focus).unwrap_or(focus);
        let focus = if self.order.contains(&focus) {
            focus
        } else {
            self.order[0]
        };
        self.panel.update(win, (WIDTH, height), v, focus, keyboard)
    }

    /// Show what was really saved, above a bar of any height. False means that
    /// the bar has moved, for example to another display.
    pub fn follow(&mut self, win: &Window) -> Result<bool> {
        if self.place != place(win) {
            return Ok(false);
        }
        self.options = win.bar_options();
        self.startup = startup::taskbar().unwrap_or(false);
        self.taken = folders::taken();
        self.render(win, self.panel.focused(), self.panel.keyboard())?;
        Ok(true)
    }

    fn open_page(&mut self, win: &Window, page: u16, keyboard: bool) -> Result<Action> {
        let from = std::mem::replace(&mut self.page, page);
        let focus = if page == 0 { from } else { BACK };
        self.panel.turns = true;
        self.render(win, focus, keyboard)?;
        Ok(Action::Stay)
    }

    /// The button of the current value.
    fn chosen(&self, win: &Window, choice: u16) -> Option<u16> {
        let mut all = values(win, choice, self.options).into_iter();
        Some(button(choice, all.position(|v| v.next == self.options)?))
    }

    fn choose(&self, win: &Window, choice: u16, n: usize) -> Action {
        match values(win, choice, self.options).into_iter().nth(n) {
            Some(value) if value.reason.is_none() && value.next != self.options => {
                Action::Save(value.next)
            }
            _ => Action::Stay,
        }
    }

    /// Where Tab stops: once in each choice, whose values the arrows go through.
    fn stops(&self, win: &Window) -> Vec<u16> {
        let focus = self.panel.focused();
        let here = value(focus).map(|(choice, _)| choice);
        let stop = |id| match value(id) {
            Some((choice, _)) if here == Some(choice) => id == focus,
            Some((choice, _)) => self.chosen(win, choice) == Some(id),
            None => true,
        };
        self.order.iter().copied().filter(|&id| stop(id)).collect()
    }

    pub fn click(&mut self, win: &Window, id: u16, keyboard: bool) -> Result<Action> {
        if !self.order.contains(&id) {
            return Ok(Action::Stay);
        }
        if let Some((choice, n)) = value(id) {
            let action = self.choose(win, choice, n);
            if action == Action::Stay {
                self.panel.tell(id);
            }
            return Ok(action);
        }
        let mut next = self.options;
        match id {
            CLOSE => return Ok(Action::Close),
            BACK => return self.open_page(win, 0, keyboard),
            LOADS | WINDOWS | KEYBOARD => return self.open_page(win, id, keyboard),
            APPEARANCE => return Ok(Action::Appearance),
            EXIT => return Ok(Action::Exit),
            STARTUP => return Ok(Action::Startup(!self.startup)),
            DESKTOP_BUTTON => next.desktops = !next.desktops,
            RIGHT_EDGE => next.edge = !next.edge,
            KEYS => next.keys = !next.keys,
            SEARCH => next.search = !next.search,
            COPIES => next.copies = !next.copies,
            SHOTS => next.shots = !next.shots,
            SWITCHER => next.switcher = !next.switcher,
            DISPLAYS => next.displays = !next.displays,
            _ if (WIDGETS..WIDGETS + 4).contains(&id) => {
                let on = match id - WIDGETS {
                    0 => &mut next.cpu,
                    1 => &mut next.gpu,
                    2 => &mut next.memory,
                    _ => &mut next.network,
                };
                *on = !*on;
            }
            FOLDERS if self.taken => return Ok(Action::Taken),
            FOLDERS => next.folders = !next.folders,
            _ => return Ok(Action::Stay),
        }
        Ok(Action::Save(next))
    }

    pub fn key(&mut self, win: &Window, key: VIRTUAL_KEY, shift: bool) -> Result<Action> {
        match key {
            VK_ESCAPE if self.page == 0 => return Ok(Action::Close),
            VK_ESCAPE => return self.open_page(win, 0, true),
            VK_TAB => self.panel.tab(win, &self.stops(win), shift),
            VK_DOWN => self.panel.tab(win, &self.stops(win), false),
            VK_UP => self.panel.tab(win, &self.stops(win), true),
            VK_LEFT | VK_RIGHT => {
                let focus = self.panel.focused();
                let next = focus.wrapping_add_signed(if key == VK_LEFT { -1 } else { 1 });
                if value(focus).is_some() && self.order.contains(&next) {
                    self.panel.tab(win, &[focus, next], false);
                }
            }
            VK_RETURN | VK_SPACE => return self.click(win, self.panel.focused(), true),
            _ => return Ok(Action::Stay),
        }
        self.panel.tell(self.panel.focused());
        Ok(Action::Stay)
    }
}

impl Bar {
    pub(super) fn settings_panel(&mut self, win: &Window) -> Result<()> {
        let from = [CLOCK, STATUS, REST]
            .into_iter()
            .find(|&id| self.layout.slots.iter().any(|s| status::id(s.role) == id))
            .unwrap_or(CLOCK);
        self.hide_panel(win);
        self.overlay = Some(Overlay::Settings(View::open(win, from)?));
        self.mark_panel(win, from);
        Ok(())
    }

    pub(super) fn settings_action(&mut self, win: &Window, action: Result<Action>) {
        match action {
            Ok(Action::Stay) => {}
            Ok(Action::Save(next)) => self.save_options(win, next),
            Ok(Action::Startup(on)) => {
                let result = startup::set_taskbar(on);
                self.follow_settings(win);
                if let Err(error) = result {
                    let title = win.tr(
                        "Sign-in start was not changed",
                        "Запуск при вході не змінено",
                    );
                    win.error(&format!("{title}\n{}", win.why(&error)));
                }
            }
            Ok(Action::Taken) => win.error(win.tr(
                "Another program opens your folders.\nTurn this off in that program first.",
                "Папки відкриває інша програма.\nСпершу вимкніть це в ній.",
            )),
            Ok(Action::Appearance) => {
                self.hide_panel(win);
                launch(win, "--start-settings", None);
            }
            Ok(Action::Exit) => {
                self.hide_panel(win);
                let text = win.tr(
                    "Switch back to the Windows taskbar?\nThe new_win taskbar closes. To bring it back, open new_win again.",
                    "Повернути панель Windows?\nПанель new_win закриється. Щоб повернути її, відкрийте new_win знову.",
                );
                if win.confirm_action(text, win.tr("Switch back", "Повернути"), false) {
                    self.exit_bar(win);
                } else if self.settings_panel(win).is_err() {
                    self.command_error(win);
                }
            }
            Ok(Action::Close) | Err(_) => self.hide_panel(win),
        }
    }

    /// Keep an open settings panel after its own change.
    pub(super) fn follow_settings(&mut self, win: &Window) {
        self.follow_keys(win);
        self.follow_folders(win);
        let kept = match &mut self.overlay {
            Some(Overlay::Settings(view)) => view.follow(win).unwrap_or(false),
            Some(Overlay::Cities(view)) => view.follow(win).is_ok(),
            _ => false,
        };
        if !kept {
            self.hide_panel(win);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_way_to_the_look_of_start_is_a_row_like_the_others() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        win.resize_hidden(1440, 48)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        bar.layout(&win);
        bar.settings_panel(&win)?;
        let row = |id| {
            let mut r = RECT::default();
            let hwnd = bar.panel().unwrap().child(id).unwrap();
            unsafe { GetWindowRect(hwnd, &mut r) }.unwrap();
            (r.left, r.right, r.top)
        };
        let (above, own, last) = (row(STARTUP), row(APPEARANCE), row(EXIT));
        assert_eq!(own, (above.0, above.1, above.2 + win.px(ROW + 21)));
        assert_eq!(last, (own.0, own.1, own.2 + win.px(ROW)));
        Ok(())
    }

    #[test]
    fn the_values_of_a_choice_fit_beside_its_name_in_both_languages() -> Result<()> {
        use new_win::start::settings::Language;
        for language in [Language::English, Language::Ukrainian] {
            let mut win = Window::isolated(Surface::Bar)?;
            win.resize_hidden(1440, 48)?;
            let _bar = Bar::build(&mut win, None, Writers::new())?;
            win.test_language(language);
            for id in [HEIGHT, ICONS, GROUPING, MIDDLE, HIDE] {
                let mut row = Vec::new();
                choice(&win, id, 0, Options::default(), &mut row);
                let (name, track) = (&row[0], &row[1]);
                let wide = controls::themed(|t, dpi, _| {
                    let (wide, _) = crate::ink::measure(t.body, &name.label).unwrap();
                    wide * 96 / dpi as i32
                });
                assert!(wide > 20, "the font is there");
                assert!(20 + wide + 8 <= track.rect[0], "{}", name.label);
                let end = |item: &Item| item.rect[0] + item.rect[2];
                let apart = |two: &[Item]| two[1].rect[0] - end(&two[0]);
                assert!(row[2..].windows(2).all(|two| apart(two) == size::APART));
                assert_eq!(row[2].rect[0] - track.rect[0], size::WELL);
                assert_eq!(end(track) - end(row.last().unwrap()), size::WELL);
                assert_eq!(end(track), 363);
            }
            let now = Options {
                keys: true,
                shots: true,
                ..Options::default()
            };
            let mut page = Vec::new();
            View::keys_page(&win, now, &mut page);
            let from = page.iter().position(|item| item.label == "Win+E").unwrap() - 1;
            for row in page[from..].chunks(2) {
                let taken = controls::themed(|t, dpi, _| {
                    let wide = |font, text| crate::ink::measure(font, text).unwrap().0;
                    let caps = row[1].label.split('+').map(|key| wide(t.small, key));
                    let caps: i32 = caps.map(|wide| wide * 96 / dpi as i32 + 18).sum();
                    wide(t.body, &row[0].label) * 96 / dpi as i32 + caps
                });
                assert!((60..330).contains(&taken), "{}: {taken}", row[0].label);
            }
            for on in [true, false] {
                let mut page = Vec::new();
                View::windows_page(&win, on, &[], &mut page);
                for item in page.iter().filter(|item| item.rect[2] == 346) {
                    let wide = controls::themed(|t, dpi, _| {
                        let (wide, _) = crate::ink::measure(t.body, &item.label).unwrap();
                        wide * 96 / dpi as i32
                    });
                    assert!(wide < item.rect[2], "{}", item.label);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn a_short_value_says_the_rest_in_a_hint() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        win.resize_hidden(1440, 48)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        bar.layout(&win);
        bar.settings_panel(&win)?;
        let Some(Overlay::Settings(view)) = &mut bar.overlay else {
            panic!()
        };
        view.options.height = 40;
        view.render(&win, HEIGHT, false)?;
        let mut hint = |id, n| view.panel.rested(button(id, n));
        assert_eq!(hint(HEIGHT, 1), None);
        assert_eq!(hint(GROUPING, 0), None);
        let full = "Group windows · When the taskbar is full";
        assert_eq!(hint(GROUPING, 1).as_deref(), Some(full));
        let dead = "App icons · 28 px · needs a taller taskbar";
        assert_eq!(hint(ICONS, 2).as_deref(), Some(dead));
        // A press takes a hint away, but not the reason why nothing happens.
        let told = |view: &View| view.panel.unnamed().map(|(_, text)| text);
        view.panel.pointer(button(ICONS, 2), WM_LBUTTONDOWN);
        assert_eq!(told(view), None);
        view.click(&win, button(ICONS, 2), false)?;
        assert_eq!(told(view).as_deref(), Some(dead));
        view.panel.pointer(button(ICONS, 1), WM_MOUSEMOVE);
        assert_eq!(told(view), None);
        // The keyboard brings the same hints.
        view.render(&win, ICONS, true)?;
        for hint in [Some(dead), None] {
            let key = if hint.is_some() { VK_RIGHT } else { VK_LEFT };
            view.key(&win, key, false)?;
            assert_eq!(told(view).as_deref(), hint);
        }
        Ok(())
    }

    #[test]
    fn values_stand_in_their_row_and_only_a_real_change_is_reported() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        win.resize_hidden(1440, 48)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        bar.layout(&win);
        bar.settings_panel(&win)?;
        let now = win.bar_options();
        let Some(Overlay::Settings(view)) = &mut bar.overlay else {
            panic!()
        };
        assert_eq!(view.panel.focused(), button(HEIGHT, 1), "48 is current");
        let said = |view: &View, id| Window::content(view.panel.child(id).unwrap());
        assert_eq!(said(view, button(HEIGHT, 1)), "Height · 48 px · Selected");
        assert_eq!(view.click(&win, button(HEIGHT, 1), true)?, Action::Stay);
        assert_eq!(
            view.click(&win, button(HEIGHT, 2), true)?,
            Action::Save(Options { height: 56, ..now })
        );
        view.options.height = 40;
        view.render(&win, ICONS, true)?;
        assert_eq!(
            said(view, button(ICONS, 2)),
            "App icons · 28 px · needs a taller taskbar"
        );
        assert_eq!(view.click(&win, button(ICONS, 2), true)?, Action::Stay);
        view.options = now;
        // The arrows go through the values, Tab goes to the next setting.
        view.render(&win, HEIGHT, true)?;
        for (key, focus) in [
            (VK_RIGHT, button(HEIGHT, 2)),
            (VK_RIGHT, button(HEIGHT, 3)),
            (VK_RIGHT, button(HEIGHT, 3)),
            (VK_DOWN, button(ICONS, 1)),
            (VK_LEFT, button(ICONS, 0)),
            (VK_LEFT, button(ICONS, 0)),
            (VK_TAB, LOADS),
            (VK_UP, button(ICONS, 1)),
            (VK_UP, button(HEIGHT, 1)),
            (VK_UP, CLOSE),
            (VK_RIGHT, CLOSE),
        ] {
            assert_eq!(view.key(&win, key, false)?, Action::Stay);
            assert_eq!(view.panel.focused(), focus);
        }
        assert_eq!(
            view.click(&win, button(GROUPING, 2), false)?,
            Action::Save(Options {
                grouping: Grouping::Never,
                ..now
            })
        );
        assert_eq!(view.click(&win, button(GROUPING, 3), false)?, Action::Stay);
        view.click(&win, WINDOWS, true)?;
        assert_eq!((view.page, view.panel.focused()), (WINDOWS, BACK));
        let each = Options {
            displays: true,
            ..now
        };
        assert_eq!(view.click(&win, DISPLAYS, true)?, Action::Save(each));
        assert_eq!(view.key(&win, VK_ESCAPE, false)?, Action::Stay);
        assert_eq!((view.page, view.panel.focused()), (0, WINDOWS));
        let area = |primary, right| displays::Display {
            name: String::new(),
            primary,
            bounds: RECT {
                right,
                bottom: 1080,
                ..Default::default()
            },
            work: RECT::default(),
        };
        let mut items = Vec::new();
        let all = [area(false, 1920), area(true, 2560), area(false, 1280)];
        View::windows_page(&win, false, &all, &mut items);
        let shown: Vec<_> = items[3..]
            .iter()
            .map(|i| (i.label.as_str(), i.detail.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("Display 2", "1920 × 1080"),
                ("Main display", "2560 × 1080"),
                ("Display 3", "1280 × 1080"),
            ]
        );
        assert_eq!(
            view.choose(&win, HIDE, 1),
            Action::Save(Options {
                hide: Hide::Covered,
                ..now
            })
        );
        assert_eq!(view.click(&win, LOADS, true)?, Action::Stay);
        assert_eq!((view.page, view.panel.focused()), (LOADS, BACK));
        let gpu = Options { gpu: true, ..now };
        assert_eq!(view.click(&win, WIDGETS + 1, true)?, Action::Save(gpu));
        let network = Options {
            network: true,
            ..now
        };
        assert_eq!(view.click(&win, WIDGETS + 3, true)?, Action::Save(network));
        assert_eq!(view.key(&win, VK_ESCAPE, false)?, Action::Stay);
        assert_eq!((view.page, view.panel.focused()), (0, LOADS));
        assert_eq!(view.click(&win, KEYBOARD, true)?, Action::Stay);
        assert_eq!((view.page, view.panel.focused()), (KEYBOARD, BACK));
        assert_eq!(
            view.click(&win, KEYS, false)?,
            Action::Save(Options {
                keys: !now.keys,
                ..now
            })
        );
        view.options.keys = true;
        view.render(&win, SEARCH, true)?;
        assert_eq!(view.panel.focused(), SEARCH);
        assert_eq!(
            view.click(&win, SEARCH, true)?,
            Action::Save(Options {
                keys: true,
                search: false,
                ..now
            })
        );
        view.options.keys = false;
        view.render(&win, KEYS, true)?;
        assert!(!view.order.contains(&SEARCH), "needs the keys of Windows");
        let mut items = Vec::new();
        View::keys_page(&win, view.options, &mut items);
        let search = win.tr("Win+S searches in new_win", "");
        let row = items.iter().find(|i| i.label.starts_with(search)).unwrap();
        assert!(row.label.ends_with("needs the Windows key"));
        assert!(items.iter().all(|i| i.label != "Win+E"), "it does nothing");
        view.options = now;
        assert_eq!(view.key(&win, VK_ESCAPE, false)?, Action::Stay);
        assert_eq!((view.page, view.panel.focused()), (0, KEYBOARD));
        view.taken = false;
        let explorer = Options {
            folders: false,
            ..now
        };
        assert_eq!(view.click(&win, FOLDERS, false)?, Action::Save(explorer));
        view.taken = true;
        assert_eq!(view.click(&win, FOLDERS, false)?, Action::Taken);
        view.startup = false;
        assert_eq!(view.click(&win, STARTUP, false)?, Action::Startup(true));
        assert_eq!(view.key(&win, VK_ESCAPE, false)?, Action::Close);
        bar.event(&win, Event::Layout)?;
        assert!(bar.panel().is_some(), "the bar did not move");
        win.resize_hidden(1200, 48)?;
        bar.event(&win, Event::Layout)?;
        assert!(bar.panel().is_none());

        // The panel stays open and goes up with the bar.
        bar.settings_panel(&win)?;
        let above = |bar: &mut Bar, height| -> Result<i32> {
            win.resize_hidden(1200, height)?;
            // The lower edge of the bar is at the edge of the screen.
            let (mut r, mut panel) = (RECT::default(), RECT::default());
            unsafe {
                GetWindowRect(win.handle, &mut r)?;
                let (y, still) = (-9000 - win.px(height), SWP_NOACTIVATE | SWP_NOZORDER);
                SetWindowPos(win.handle, None, r.left, y, 0, 0, still | SWP_NOSIZE)?;
                GetWindowRect(win.handle, &mut r)?;
            }
            if bar.panel().is_none() {
                bar.settings_panel(&win)?;
            }
            bar.event(&win, Event::Layout)?;
            let hwnd = bar.panel().expect("the panel stays").hwnd;
            unsafe { GetWindowRect(hwnd, &mut panel)? };
            Ok(r.top - panel.bottom)
        };
        bar.hide_panel(&win);
        let gap = above(&mut bar, 48)?;
        for height in [64, 40, 56] {
            assert_eq!(above(&mut bar, height)?, gap);
        }
        Ok(())
    }
}
