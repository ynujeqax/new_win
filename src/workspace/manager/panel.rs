//! The side panel about the users of one file. The heading and the commands
//! always stay, a lower window leaves out what is between them.
use super::{look::kind, *};
use crate::theme::{self, size};
use crate::workspace::{
    chrome::{Face, Text},
    controls::{
        Button, CARD,
        sheet::{
            Sheet,
            file::{Blank, Chosen, FACT, File},
        },
    },
};
use new_win::native::{file_use::FileUser, local};

const FACTS: i32 = 4;

/// The tops of the parts under the list, which ends at `list`.
#[derive(Debug, PartialEq, Eq)]
struct Places {
    /// No room for the picture of the file.
    low: bool,
    top: i32,
    list: i32,
    /// The line over the facts.
    line: Option<i32>,
    facts: Option<i32>,
    handles: Option<i32>,
    note: Option<i32>,
}

/// The last row of commands.
const LAST: i32 = 76;
/// A wider panel has the button for the handles in the row of the commands.
const BROAD: i32 = 480;
/// The first command names the chosen program, whose name can be long.
const MAIN: i32 = 240;
/// The height of the words in place of a list.
const BLANK: i32 = 200;
/// The one process that is not chosen here has no card, only its name with a
/// picture.
const SINGLE: i32 = 40;
/// From one part to the next as they are seen. Without room for it the panel
/// has `size::GAP`.
const FAR: i32 = 24;
/// What a card of the list and the facts have free over and under them.
const CARD_AIR: i32 = 4;
const FACT_AIR: i32 = 12;

const AGAIN: (&str, &str) = ("Check again", "Перевірити знову");
const CANCEL: (&str, &str) = ("Cancel check", "Скасувати перевірку");
const END: (&str, &str) = ("End task…", "Завершити…");

/// Commands one after another, in as many rows as they need. The last row
/// stands at `last`. Every one of them gets its left end, top and width.
fn rows(commands: &[(u16, i32)], room: i32, last: i32) -> Vec<(u16, [i32; 3])> {
    let (mut x, mut row) = (0, 0);
    let mut placed = Vec::new();
    for &(id, width) in commands {
        if x > 0 && x + width > room {
            (x, row) = (0, row + 1);
        }
        placed.push((id, [x, row * (34 + foot::APART), width]));
        x += width + foot::APART;
    }
    for (_, [_, y, _]) in &mut placed {
        *y += last - row * (34 + foot::APART);
    }
    placed
}

/// How many lines the words take in this width.
fn lines(win: &Window, text: &str, room: i32) -> i32 {
    let (mut count, mut line) = (1, String::new());
    for word in text.split(' ') {
        let longer = format!("{line}{word}");
        if !line.is_empty() && foot::name_width(win, &longer) > room {
            count += 1;
            line = format!("{word} ");
        } else {
            line = longer + " ";
        }
    }
    count
}

/// The commands begin at `main`. The advice is as high as its words need.
/// `button` is the one for the open handles under the facts. A list that is
/// lower than its place leaves the rest free over the commands.
fn places(h: i32, main: i32, advice: i32, button: bool, need: i32) -> Places {
    let low = h < 510;
    let top = if low { 170 } else { 306 };
    let fit = |(facts, handles, note): (bool, bool, bool), gap: i32| {
        let mut y = main;
        let mut put = |shown: bool, height: i32| {
            shown.then(|| {
                y -= height + gap;
                y
            })
        };
        let note = put(note, advice);
        let handles = put(handles && button, 34);
        let facts = put(facts, FACTS * FACT - FACT_AIR);
        let line = facts.map(|facts| facts + FACT_AIR - gap);
        let room = line.unwrap_or(y) - gap + CARD_AIR - top;
        // A row that is cut looks like a mistake. The scroll bar says that
        // there are more.
        let list = need.min(CARD.max(room / CARD * CARD));
        let up = |part: Option<i32>| part.map(|y| y - (room - list));
        let places = Places {
            low,
            top,
            list,
            line: up(line),
            facts: up(facts),
            handles: up(handles),
            note: up(note),
        };
        // The facts are about one program. To see that there is a second one
        // is worth more.
        let least = if facts.is_some() { 2 * CARD } else { CARD };
        (room >= list.max(need.min(least)), places)
    };
    let steps = [
        (true, true, true),
        (false, true, true),
        (false, true, false),
        (false, false, false),
    ];
    let fits = |&parts: &_| fit(parts, size::GAP).0;
    let parts = steps.into_iter().find(fits).unwrap_or_default();
    // The wider distance is not worth a row of the list.
    let (_, close) = fit(parts, size::GAP);
    match fit(parts, FAR) {
        (true, far) if far.list == close.list => far,
        _ => close,
    }
}

/// Everything that only this panel has.
pub(super) const PARTS: [u16; 18] = [
    FILE_TITLE,
    BROWSE,
    DISMISS,
    FILE_NAME,
    SHOW_FILE,
    COPY_FILE,
    USERS_TITLE,
    RECHECK,
    USERS,
    CHOSEN,
    OWNER_PROPERTIES,
    FILE_NOTE,
    REVIEW,
    GO_TO_WINDOW,
    CHECK_AGAIN,
    END_USER,
    FILE_CARD,
    USER_FACTS,
];

/// What Tab stops at in this panel. Their places differ with its size.
pub(super) const STOPS: [u16; 11] = [
    DISMISS,
    BROWSE,
    SHOW_FILE,
    COPY_FILE,
    RECHECK,
    USERS,
    OWNER_PROPERTIES,
    REVIEW,
    GO_TO_WINDOW,
    CHECK_AGAIN,
    END_USER,
];

impl Manager {
    /// Where the keyboard goes when there is no process table.
    pub(super) fn file_content(&self, win: &Window) -> u16 {
        let ids = [USERS, SHOW_FILE, BROWSE];
        ids.into_iter()
            .find(|&id| win.tab_stop(id))
            .unwrap_or(USERS)
    }

    /// Files can show the checked file.
    pub(super) fn linked(&self) -> bool {
        self.origin || scene::on() || self.diagnostic_file().is_some()
    }

    /// The name of the way from the checked file to Files.
    pub(super) fn way_back(&self, win: &Window) -> &'static str {
        if self.origin {
            win.tr("Return to Files", "Повернутися")
        } else {
            win.tr("Show in Files", "До Провідника")
        }
    }

    /// The word of the button that starts the check or stops a slow one.
    fn again(&self, win: &Window) -> &'static str {
        let slow = self.slow && self.checking();
        let (en, uk) = if slow { CANCEL } else { AGAIN };
        win.tr(en, uk)
    }

    /// `left` and `width` are the whole panel with its margins.
    pub(super) fn layout_file(&self, win: &Window, left: i32, width: i32, h: i32) {
        let listed = self.listed();
        let limited = self.limited();
        // Words, lines, cards and buttons all begin and end here.
        let (x, c) = (left + size::INNER, width - 2 * size::INNER);
        let handles = win.tr("Inspect open handles", "Переглянути дескриптори");
        let handles_width = foot::command_width(win, handles, true);
        let broad = c > BROAD;
        let single = listed && self.single(win).is_some();
        // The table beside has a button for the handles of its own.
        let beside = listed && self.has_button(win);
        // As wide as its words.
        let mut commands = vec![(if limited { REVIEW } else { GO_TO_WINDOW }, MAIN)];
        if broad {
            commands.push((OWNER_PROPERTIES, handles_width));
        }
        // The command beside it stays when a slow check gives it another name.
        let again = [AGAIN, CANCEL].map(|(en, uk)| win.tr(en, uk));
        let again = again.map(|name| foot::command_width(win, name, false));
        let end = foot::command_width(win, win.tr(END.0, END.1), false);
        commands.extend([(CHECK_AGAIN, again[0].max(again[1])), (END_USER, end)]);
        let commands = rows(&commands, c, h - LAST);

        if let Some(Ok(data)) = &self.report {
            self.look.users.set(data.report.users.len() as i32);
        }
        let need = if single {
            SINGLE
        } else {
            CARD * self.look.users.get().max(1)
        };
        let advice = 22 + 22 * lines(win, &self.advice(win), c - 47);
        let p = places(h, commands[0].1[1], advice, !beside && !broad, need);
        // The only command of a page without a list.
        let only = |name: &str| {
            let wide = foot::command_width(win, name, true);
            let top = p.top + if p.low { 0 } else { 44 };
            [left + (width - wide) / 2, (top + BLANK).min(h - 83), wide]
        };
        let right = left + width;
        let tool = |id, mark, name, at: i32| {
            win.tool(id, Face::SideTool, mark, name, false);
            win.place(id, at, 72, 28, 28);
        };
        // The marks at the right end stand under each other.
        let last = right - 39;
        let close = win.tr("Close file details", "Закрити перевірку файла");
        tool(DISMISS, "\u{e8bb}", close, right - 40);
        let mut end = right - 40;

        let browse = win.tr("Choose file…", "Вибрати файл…");
        // Without an answer another file is the only way on.
        let another = !listed && !matches!(self.report, Some(Ok(_)));
        if another {
            win.draw_button(BROWSE, browse, sheet(browse, Sheet::Primary("\u{e8b7}")));
            let [x, y, w] = only(browse);
            win.place(BROWSE, x, y, w, 34);
        } else {
            // The cross beside it is smaller than other marks.
            end -= size::MARKS - 2;
            tool(BROWSE, "\u{e8b7}", browse, end);
        }
        match p.handles {
            _ if !listed || beside => win.hide(OWNER_PROPERTIES),
            None if !broad => {
                end -= size::MARKS;
                tool(OWNER_PROPERTIES, "\u{f168}", handles, end);
            }
            under => {
                let look = sheet(handles, Sheet::Plain("\u{f168}"));
                win.draw_button(OWNER_PROPERTIES, handles, look);
                if let Some(y) = under {
                    win.place(OWNER_PROPERTIES, x, y, handles_width, 34);
                }
            }
        }
        win.place(FILE_TITLE, x, 70, end - x - 8, 32);

        let known = self.file.is_some();
        let linked = self.linked();
        let free = !limited && matches!(&self.report, Some(Ok(data)) if data.empty());
        let back = self.way_back(win);
        // The link has 5 at both ends, its mark stands under the close button.
        let link = foot::name_width(win, back) + 31;
        let copy = if p.low && linked && !free {
            right - link - 65
        } else {
            last
        };
        if p.low {
            win.hide(FILE_CARD);
            win.lettering(FILE_NAME, Text::SidePath);
            win.place(FILE_NAME, x, 106, copy - size::GAP - x, 22);
        } else {
            win.place(FILE_CARD, x, 123, c, 76);
            win.lettering(FILE_NAME, Text::SideFolder);
            win.place(FILE_NAME, x, 215, c - 32, 24);
            win.rule([x, 254, c, 1]);
        }
        if known {
            let name = win.tr("Copy path", "Копіювати шлях");
            win.tool(COPY_FILE, Face::SideTool, "\u{e8c8}", name, false);
            win.place(COPY_FILE, copy, if p.low { 104 } else { 214 }, 26, 26);
        } else {
            win.hide(COPY_FILE);
        }
        if limited {
            let waiting = matches!(self.rights, rights::Rights::Waiting);
            let review = if waiting {
                win.tr("Waiting for approval…", "Очікуємо дозволу…")
            } else {
                win.tr("Review permissions", "Перевірити дозволи")
            };
            win.draw_button(REVIEW, review, sheet(review, Sheet::Primary("\u{e83d}")));
            win.enable(REVIEW, !waiting);
            if !listed {
                let [x, y, w] = only(review);
                win.place(REVIEW, x, y, w, 34);
            }
        } else {
            win.hide(REVIEW);
        }
        win.enable(SHOW_FILE, linked);
        if !linked {
            win.hide(SHOW_FILE);
        } else if free {
            win.draw_button(SHOW_FILE, back, sheet(back, Sheet::Primary("\u{e838}")));
            let [x, y, w] = only(back);
            win.place(SHOW_FILE, x, y, w, 34);
        } else {
            win.tool(SHOW_FILE, Face::SideLink, "\u{e8ad}", back, false);
            let [at, y] = if p.low {
                [right - 14 - link, 105]
            } else {
                // Its words begin where the name of the file does.
                [x + 85, 172]
            };
            win.place(SHOW_FILE, at, y, link, 24);
        }
        if known {
            let head = p.top - 38;
            win.place(USERS_TITLE, x, head, c - 40, 28);
            let word = self.again(win);
            win.draw_button(CHECK_AGAIN, word, sheet(word, Sheet::Plain("")));
        } else {
            win.hide(USERS_TITLE);
        }
        // Under a list there is a command that does the same.
        if known && !listed {
            let again = win.tr(AGAIN.0, AGAIN.1);
            win.tool(RECHECK, Face::SideTool, "\u{e777}", again, false);
            win.place(RECHECK, last, p.top - 37, 26, 26);
        } else {
            win.hide(RECHECK);
        }
        if !listed {
            for id in [
                USERS,
                CHOSEN,
                GO_TO_WINDOW,
                CHECK_AGAIN,
                END_USER,
                FILE_NOTE,
            ] {
                win.hide(id);
            }
            let bottom = if another || linked || limited {
                h - 93
            } else {
                h - 20
            };
            let top = p.top + if p.low { 0 } else { 44 };
            win.place(USER_FACTS, x, top, c, (bottom - top).min(BLANK));
            return self.show_state(win);
        }
        if single {
            win.hide(USERS);
            win.place(CHOSEN, x, p.top, c, p.list);
        } else {
            win.hide(CHOSEN);
            // Its cards have a free pixel on both sides.
            win.place(USERS, x - 1, p.top, c + 2, p.list);
            crate::workspace::controls::fit_columns(win.child(USERS), &[(1, 0)], 0);
        }
        if let Some((line, y)) = p.line.zip(p.facts) {
            win.rule([x, line, c, 1]);
            win.place(USER_FACTS, x, y, c, FACTS * FACT);
        } else {
            win.hide(USER_FACTS);
        }
        match p.note {
            Some(y) => win.place(FILE_NOTE, x, y, c, advice),
            None => win.hide(FILE_NOTE),
        }
        if limited {
            win.hide(GO_TO_WINDOW);
        }
        for (id, [at, y, w]) in commands {
            win.place(id, x + at, y, w, 34);
        }
        self.show_state(win);
    }

    /// What the panel says now. The places depend only on the answer and on
    /// `single`.
    pub(super) fn show_state(&self, win: &Window) {
        let title = win.tr("Who uses this file", "Хто використовує файл");
        win.text(FILE_TITLE, title);
        self.show_card(win);
        let ready = self.file.is_some() && !self.checking();
        win.enable(RECHECK, ready);
        win.enable(CHECK_AGAIN, ready || self.slow);
        win.text(USERS_TITLE, &self.list_title(win));
        if self.listed() {
            self.show_chosen(win);
        } else {
            let blank = self.blank(win);
            let text = format!("{}\n{}", blank.title, blank.text);
            win.text(FILE_NOTE, &text);
            win.draw_button(USER_FACTS, &text, sheet("", Sheet::Blank(blank)));
        }
    }

    fn show_card(&self, win: &Window) {
        let path = self.file.as_ref().map(Request::path);
        let name = match path {
            Some(path) => path.file_name().unwrap_or(path.as_os_str()),
            None => win.tr("No file", "Файл не вибрано").as_ref(),
        };
        let name = name.to_string_lossy().into_owned();
        let mut about = path.map_or(String::new(), |path| kind(win, path));
        if let Some(size) = self.look.size {
            about += &format!("  ·  {}", performance::size(win, size as f64));
        }
        let text = format!("{name}, {about}");
        let card = File {
            picture: self.look.picture.clone(),
            cover: self.look.cover,
            name,
            about,
        };
        win.draw_button(FILE_CARD, &text, sheet("", Sheet::File(card)));
        let path = path.map(|path| path.to_string_lossy());
        win.text(FILE_NAME, path.as_deref().unwrap_or(""));
    }

    fn list_title(&self, win: &Window) -> String {
        match &self.report {
            None if self.checking() => win.tr("Checking file use…", "Перевіряємо файл…").into(),
            Some(Ok(data)) if data.limited() => {
                win.tr("Partial results", "Перевірено частково").into()
            }
            // The table beside has all of them and says how many.
            Some(Ok(_)) if self.single(win).is_some() => {
                win.tr("Selected process", "Вибраний процес").into()
            }
            Some(Ok(data)) if !data.report.users.is_empty() => {
                let label = win.tr("May be using it", "Можливо, використовують");
                format!("{label}: {}", data.report.users.len())
            }
            Some(Ok(data)) if data.free() => {
                win.tr("No matches found", "Збігів не знайдено").into()
            }
            _ => win.tr("No result", "Немає результату").into(),
        }
    }

    fn blank(&self, win: &Window) -> Blank {
        const DONE: (&str, u32) = ("\u{e930}", 0x6be1bd);
        const CARE: (&str, u32) = ("\u{e946}", 0xffca89);
        let ((mark, color), title, text) = match &self.report {
            _ if self.file.is_none() => (
                ("\u{e8a5}", theme::accented(theme::LAVENDER)),
                win.tr(
                    "Select exactly one local file",
                    "Виберіть один локальний файл",
                ),
                win.tr(
                    "Drop it anywhere in this window. No program will be closed.",
                    "Його можна перетягнути в це вікно. Програми залишаться відкритими.",
                )
                .into(),
            ),
            Some(Ok(data)) if data.free() => (
                DONE,
                win.tr("No matches this time", "Цього разу збігів не знайдено"),
                if self.origin {
                    win.tr(
                        "Try the operation again in Files.",
                        "Повторіть дію у Провіднику.",
                    )
                } else {
                    win.tr(
                        "The file may still be in use.",
                        "Файл усе ще може бути зайнятий.",
                    )
                }
                .into(),
            ),
            Some(Ok(data)) if data.limited() => (
                CARE,
                win.tr("The result is incomplete", "Результат неповний"),
                self.rights_note(win),
            ),
            Some(Ok(data)) => (
                CARE,
                win.tr("The result is incomplete", "Результат неповний"),
                format!(
                    "{} 0x{:X}",
                    win.tr("System flags", "Системні прапорці"),
                    data.report.reboot_reasons
                ),
            ),
            Some(Err(error)) if error.kind() == io::ErrorKind::Interrupted => (
                CARE,
                win.tr("Check cancelled", "Перевірку скасовано"),
                win.tr(
                    "You can check the file again.",
                    "Файл можна перевірити знову.",
                )
                .into(),
            ),
            Some(Err(error)) => (
                CARE,
                win.tr("Could not check the file", "Не вдалося перевірити файл"),
                failure(win, error),
            ),
            None => (
                CARE,
                win.tr("Inspection unavailable", "Перевірка недоступна"),
                win.tr("Try again later.", "Спробуйте пізніше.").into(),
            ),
        };
        Blank {
            mark,
            color,
            title: title.into(),
            text,
        }
    }

    fn show_single(&self, win: &Window, user: &FileUser, owner: Option<&Row>) {
        let icons = self.look.icons.borrow();
        let image = owner.and_then(|row| row.image.as_ref());
        let chosen = Chosen {
            icon: image.and_then(|path| icons.get(path)?.clone()),
            glyph: rows::PROGRAM,
            name: user.application.clone(),
            // Its number is in the table beside.
            about: user.service.clone(),
        };
        let text = format!("{}, {}", chosen.name, chosen.about);
        let text = text.trim_end_matches([',', ' ']);
        win.draw_button(CHOSEN, text, sheet("", Sheet::Chosen(chosen)));
    }

    /// The process chosen in the list and what can be done with it.
    fn show_chosen(&self, win: &Window) {
        let data = self.report.as_ref().and_then(|r| r.as_ref().ok());
        let chosen = win.selection(USERS);
        let user = data
            .zip(chosen)
            .and_then(|(data, n)| Some((data, n, data.report.users.get(n)?)));
        // The report still has the closed programs, but nothing can be done.
        let closed = self.users_gone();
        let confirmed = !closed && user.is_some_and(|(data, n, _)| data.confirmed(n));
        let owner = user
            .filter(|_| confirmed)
            .and_then(|(data, n, _)| data.owner(n));
        let windows = match user {
            Some((_, _, u)) if confirmed => scene::windows(u.pid, u.started),
            _ => Vec::new(),
        };
        let gone = [
            (GO_TO_WINDOW, windows.is_empty()),
            (OWNER_PROPERTIES, owner.is_none()),
            (END_USER, owner.is_none()),
        ];
        if gone.contains(&(win.focused(), true)) {
            win.focus(self.owners(win));
        }
        for (id, gone) in gone {
            win.enable(id, !gone);
        }

        let dash = || "—".to_owned();
        let unknown = || win.tr("Not confirmed", "Не підтверджено").to_owned();
        let window = match windows.as_slice() {
            [] if confirmed => win
                .tr("No available window", "Немає доступного вікна")
                .into(),
            [] => dash(),
            [one] => one.clone(),
            [first, rest @ ..] => {
                format!("{} {} {}", first, win.tr("and", "та ще"), rest.len())
            }
        };
        let process = match (owner, user) {
            (Some(row), _) => row.label.trim().to_owned(),
            (None, Some(_)) if closed => win.tr("Closed", "Закрито").into(),
            (None, Some(_)) => unknown(),
            _ => dash(),
        };
        let program = owner.and_then(|row| row.image.as_deref());
        let publisher = self.sections.publishers.text(win, program);
        let access = match user.filter(|_| owner.is_some()) {
            Some((_, _, u)) => match self.look.access.get(&(u.pid, u.started)) {
                Some(Some(mask)) => handles::file_access(win, *mask).into(),
                Some(None) => unknown(),
                None => win.tr("Checking…", "Перевіряється…").into(),
            },
            None => dash(),
        };
        let mut last = (win.tr("Access", "Доступ"), access);
        if let (Some(_), Some((_, _, u))) = (self.single(win), user) {
            self.show_single(win, u, owner);
            // The table beside has a column for the access.
            let started = local::short_filetime(u.started, win.uk());
            last = (
                win.tr("Started", "Запущено"),
                started.unwrap_or_else(unknown),
            );
        }
        let facts = vec![
            (win.tr("Window", "Вікно"), window),
            (win.tr("Process", "Процес"), process),
            (
                win.tr("Publisher", "Видавець"),
                publisher.unwrap_or_else(dash),
            ),
            last,
        ];
        let text: Vec<_> = facts
            .iter()
            .map(|(name, value)| format!("{name}: {value}"))
            .collect();
        win.draw_button(USER_FACTS, &text.join("\n"), sheet("", Sheet::Pairs(facts)));

        let go = match user {
            Some((_, _, u)) if !u.application.is_empty() => {
                format!("{} {}", win.tr("Switch to", "Перейти до"), u.application)
            }
            _ => String::new(),
        };
        // A long name would lose its end.
        let go = if go.is_empty() || foot::command_width(win, &go, true) > MAIN {
            win.tr("Switch to window", "Перейти до вікна").into()
        } else {
            go
        };
        win.draw_button(GO_TO_WINDOW, &go, sheet(&go, Sheet::Primary("\u{ecaa}")));
        let end = win.tr(END.0, END.1);
        win.draw_button(END_USER, end, sheet(end, Sheet::Danger("", true)));
        let mark = if self.limited() {
            "\u{ea19}"
        } else {
            "\u{e946}"
        };
        win.lettering(FILE_NOTE, Text::SideAdvice(mark));
        win.text(FILE_NOTE, &self.advice(win));
    }

    fn advice(&self, win: &Window) -> String {
        let Some(Ok(data)) = &self.report else {
            return String::new();
        };
        if data.limited() {
            return self.rights_note(win);
        }
        if data.complete() && data.approved {
            return win
                .tr(
                    "Checked with administrator rights. A listed app may not be the one blocking the file. Save your work before ending it.",
                    "Перевірено з правами адміністратора. Програма у списку може й не блокувати файл. Збережіть роботу, перш ніж її завершувати.",
                )
                .into();
        }
        if data.complete() {
            return win
                .tr(
                    "A listed app may not be the one blocking the file. Save your work and close the file in the app before ending it.",
                    "Програма у списку може й не блокувати файл. Збережіть роботу й закрийте файл у програмі, перш ніж її завершувати.",
                )
                .into();
        }
        let mut text = String::new();
        if data.approved {
            text += win.tr(
                "Checked with administrator rights. ",
                "Перевірено з правами адміністратора. ",
            );
        }
        text += win.tr(
            "Some processes are not available. The list may be incomplete.",
            "Деякі процеси недоступні. Перелік може бути неповним.",
        );
        if data.report.reboot_reasons != 0 {
            let flags = win.tr("System flags", "Системні прапорці");
            text += &format!(" {flags}: 0x{:X}.", data.report.reboot_reasons);
        }
        text
    }
}

fn sheet(label: &str, sheet: Sheet) -> Button {
    Button {
        label: label.into(),
        sheet: Some(Rc::new(sheet)),
        ..Default::default()
    }
}

fn failure(win: &Window, error: &io::Error) -> String {
    // Not ready, no such device, no volume of an open file, not connected.
    const GONE: [i32; 4] = [21, 433, 1006, 1167];
    let code = error.raw_os_error().map(|code| code & 0xffff);
    let note = match error.kind() {
        _ if code.is_some_and(|code| GONE.contains(&code)) => win.tr(
            "The drive was disconnected. The check is not complete.",
            "Диск від’єднано. Перевірку не завершено.",
        ),
        io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput => win.tr(
            "Choose a regular file on a local fixed disk.",
            "Потрібен звичайний файл на локальному стаціонарному диску.",
        ),
        io::ErrorKind::PermissionDenied => win.tr(
            "Access was denied. Results are unavailable.",
            "У доступі відмовлено. Результат недоступний.",
        ),
        io::ErrorKind::NotFound => win.tr(
            "The file was moved or removed.",
            "Файл переміщено або видалено.",
        ),
        io::ErrorKind::InvalidData => {
            return win
                .tr(
                    "File changed. Select the file again.",
                    "Файл змінився. Виберіть файл знову.",
                )
                .into();
        }
        _ => win.tr("Inspection failed.", "Помилка перевірки."),
    };
    format!("{note}  {}", win.why(error))
}

/// The line under the name of a program in the list.
pub(super) fn line(win: &Window, user: &FileUser, verified: bool) -> String {
    let mut text = format!("PID {}", user.pid);
    if !user.service.is_empty() {
        text += &format!("  ·  {}", user.service);
    }
    if !verified {
        text += "  ·  ";
        text += win.tr("unconfirmed", "не підтверджено");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lower_window_leaves_out_the_middle_but_never_the_list_or_the_commands() {
        // Two users in the window of the design: every part is as far from the
        // next one, and what is left is over the commands.
        assert_eq!(
            places(960, 841, 88, true, 2 * CARD),
            Places {
                low: false,
                top: 306,
                list: 136,
                line: Some(462),
                facts: Some(474),
                handles: Some(614),
                note: Some(672),
            }
        );
        for need in [SINGLE, CARD, 2 * CARD, 20 * CARD] {
            let mut left_out = 0;
            for h in (420..1500).rev() {
                let main = h - LAST - foot::APART - 34;
                let p = places(h, main, 88, true, need);
                let least = if p.facts.is_some() { 2 * CARD } else { CARD };
                assert!(p.list >= need.min(least) && p.list <= need, "{h}: {p:?}");
                let parts = [p.facts, p.note, p.handles];
                let missing = parts.iter().filter(|part| part.is_none()).count();
                assert!(p.low || missing >= left_out, "{h}: {p:?}");
                left_out = if p.low { 0 } else { missing };
                let mut end = p.top + p.list - CARD_AIR;
                let mut gaps = Vec::new();
                for (top, height, air) in [
                    (p.line, 0, 0),
                    (p.facts, FACTS * FACT, FACT_AIR),
                    (p.handles, 34, 0),
                    (p.note, 88, 0),
                ] {
                    if let Some(top) = top {
                        gaps.push(top + air - end);
                        end = top + height - air;
                    }
                }
                let gap = gaps.first().copied().unwrap_or(FAR);
                assert!(gap == FAR || gap == size::GAP, "{h}: {p:?}");
                assert!(gaps.iter().all(|&g| g == gap), "{h}: {gaps:?}");
                assert!(end + gap.min(size::GAP) <= main, "{h}: {p:?}");
                // The table beside can have that button.
                let other = places(h, main, 88, false, need);
                assert!(other.handles.is_none(), "{h}: {other:?}");
            }
        }
    }

    #[test]
    fn commands_go_on_in_the_next_row_and_end_in_the_last_one() {
        let commands = [(1, 240), (2, 200), (3, 120), (4, 100)];
        let at = |room| rows(&commands, room, 500).into_iter().map(|(_, at)| at);
        assert!(at(700).eq([
            [0, 500, 240],
            [249, 500, 200],
            [458, 500, 120],
            [587, 500, 100]
        ]));
        assert!(at(500).eq([
            [0, 457, 240],
            [249, 457, 200],
            [0, 500, 120],
            [129, 500, 100]
        ]));
    }
}
