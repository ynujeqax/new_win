//! The panel of Win + V: everything that was copied, with a search. A click
//! puts a thing into the window that was in front.
mod qr;
mod ways;
mod whole;
use super::{
    flyout::{self, Art, Item, Panel, Style},
    *,
};
use crate::{
    clipboard::{
        self,
        list::{self, Content, Copied, List, Picture, Pins, Store},
    },
    theme::{self, size},
    workspace::{controls, window::Menu},
};
use new_win::{
    native::{
        clock, keys as native,
        local::image::{self, Bitmap},
    },
    start::{
        colors::{parse as color, ways},
        web::Site,
    },
};
use windows::Win32::UI::Controls::EM_SETSEL;

/// Programs write their formats one after another, and some copy twice.
pub(super) const READ: usize = 18;
pub(super) const PASTE: usize = 19;
const CLEAR: u16 = flyout::FIRST_ID;
pub(super) const SEARCH: u16 = CLEAR + 1;
/// Empties the field.
const WIPE: u16 = CLEAR + 2;
/// All kinds, and then each of them.
const KIND: u16 = CLEAR + 3;
/// A colour from the screen.
const PICK: u16 = CLEAR + 9;
const ROW: u16 = CLEAR + 10;
/// The page of one thing closes with the side button of the mouse.
pub(super) const BACK: u16 = whole::BACK;
const WIDTH: i32 = 400;
const FIELD: [i32; 4] = [12, 54, WIDTH - 24, size::FIELD];
const TOP: i32 = FIELD[1] + FIELD[3] + 14;
/// What the kinds below the field take.
const KINDS: i32 = size::FIELD + 9;
const HIGH: i32 = 56;
const VISIBLE: usize = 7;
/// A page does not wait longer for its picture.
const SHARP: Duration = Duration::from_millis(100);
/// What a row can show of a text, and much more than that.
const LETTERS: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Link,
    Picture,
    File,
}

impl Kind {
    const ALL: [Self; 4] = [Self::Text, Self::Link, Self::Picture, Self::File];

    /// The file of a picture is both.
    fn has(self, content: &Content) -> bool {
        match (self, content) {
            (Self::Text, Content::Text(text, _)) => site(text).is_none(),
            (Self::Link, Content::Text(text, _)) => site(text).is_some(),
            (Self::Picture, Content::Picture(_) | Content::Files(_, Some(_))) => true,
            (Self::File, Content::Files(..)) => true,
            _ => false,
        }
    }

    fn name(self, win: &Window) -> &'static str {
        match self {
            Self::Text => win.tr("Text", "Текст"),
            Self::Link => win.tr("Links", "Посилання"),
            Self::Picture => win.tr("Pictures", "Зображення"),
            Self::File => win.tr("Files", "Файли"),
        }
    }
}

#[derive(Default)]
pub(super) struct Copies {
    pub list: List,
    /// Keeps the list.
    on: bool,
    /// Windows tells about every change of the clipboard.
    hears: bool,
    /// Gets what is chosen. Not a window below the search of Start.
    into: HWND,
}

pub(super) struct View {
    pub panel: Panel,
    edit: HWND,
    words: String,
    /// The kinds to choose from, or none when all things are alike. They stay
    /// the same while the panel is open.
    kinds: Vec<Kind>,
    kind: Option<Kind>,
    /// The page of one thing, over the list.
    whole: Option<whole::Whole>,
    /// The row with the pointer on its eye, and whether that was pressed.
    eye: Option<u32>,
    pressed: bool,
    /// What the search has found.
    found: Vec<u32>,
    first: usize,
    /// The panel does not become lower while somebody types.
    rows: usize,
    arts: HashMap<u32, Option<Art>>,
    /// The keyboard is in the field.
    typing: bool,
    /// The field shows that. It has the keyboard from the start, but stays calm
    /// until the first letter, a key that goes to it or a click in it.
    lit: bool,
    wheel: i32,
}

fn site(text: &str) -> Option<Site> {
    let whole = ["http://", "https://"].iter().any(|scheme| {
        let start = text.trim().get(..scheme.len());
        start.is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    });
    Site::parse(text).filter(|_| whole)
}

/// In one line.
fn line(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.chars().take(LETTERS));
        if out.len() > LETTERS {
            break;
        }
    }
    out
}

/// The sign, the name and what it is.
fn about(win: &Window, copied: &Copied) -> (&'static str, String, String) {
    let (mark, name, kind) = match &copied.content {
        Content::Text(text, _) => {
            let (mark, kind) = if color(text).is_some() {
                ("\u{e790}", win.tr("Color", "Колір"))
            } else if site(text).is_some() {
                ("\u{e71b}", win.tr("Link", "Посилання"))
            } else {
                ("\u{e8d2}", win.tr("Text", "Текст"))
            };
            (mark, line(text), kind.to_owned())
        }
        Content::Files(files, small) => {
            let first = files[0].file_name().unwrap_or(files[0].as_os_str());
            let first = first.to_string_lossy();
            match files.len() - 1 {
                0 => {
                    let kind = match small {
                        Some(_) => win.tr("Picture file", "Файл зображення"),
                        None => win.tr("File or folder", "Файл або папка"),
                    };
                    ("\u{e8a5}", first.into_owned(), kind.into())
                }
                more => (
                    "\u{e8b7}",
                    if win.uk() {
                        format!("{first} і ще {more}")
                    } else {
                        format!("{first} and {more} more")
                    },
                    format!("{} {}", win.tr("Files:", "Файлів:"), files.len()),
                ),
            }
        }
        Content::Picture(picture) => (
            "\u{eb9f}",
            win.tr("Picture", "Зображення").into(),
            format!("{} × {}", picture.size.0, picture.size.1),
        ),
    };
    let day = |at| clock::mark(at, win.uk(), true);
    let now = std::time::SystemTime::now().duration_since(std::time::SystemTime::UNIX_EPOCH);
    let when = match copied.at {
        0 => None,
        at if now.is_ok_and(|now| day(now.as_secs()) == day(at)) => {
            clock::mark(at, win.uk(), false)
        }
        at => day(at),
    };
    let detail = match when {
        Some(when) => format!("{kind} · {when}"),
        None => kind,
    };
    (mark, name, detail)
}

/// The small picture of a picture or of a file with one, or the colour itself.
fn art(copied: &Copied) -> Option<Art> {
    let surface = match &copied.content {
        Content::Picture(Picture { small, .. }) | Content::Files(_, small) => {
            crate::surface::Surface::from_image(small.as_ref()?)
        }
        Content::Text(text, _) => {
            let [r, g, b] = color(text)?;
            crate::surface::Surface::from_image(&Bitmap {
                source: (1, 1),
                width: 1,
                height: 1,
                pixels: vec![b, g, r, 255],
            })
        }
    };
    Some(Art(Rc::new(surface?)))
}

impl View {
    fn open(win: &Window, list: &List) -> Result<Self> {
        let title = win.tr("Copied", "Скопійоване");
        let all = list.find("");
        let mut kinds = Kind::ALL.to_vec();
        kinds.retain(|kind| all.iter().any(|one| kind.has(&one.content)));
        if kinds.len() < 2 {
            kinds.clear();
        }
        let mut view = Self {
            panel: Panel::new(win, 0, title)?,
            edit: HWND::default(),
            words: String::new(),
            kinds,
            kind: None,
            whole: None,
            eye: None,
            pressed: false,
            found: Vec::new(),
            first: 0,
            rows: 2,
            arts: HashMap::new(),
            // Nothing is chosen for the person who opens it.
            typing: true,
            lit: false,
            wheel: 0,
        };
        // Before the panel is shown, which takes a picture of all it has.
        let cue = win.tr("Search", "Пошук");
        view.edit = view.panel.field(win, SEARCH, FIELD, 40, cue)?;
        view.render(win, list, SEARCH, true)?;
        view.take_keyboard();
        // Comes back with the first letter.
        let _ = unsafe { HideCaret(Some(view.edit)) };
        Ok(view)
    }

    /// The field shows from now on that it has the keyboard.
    fn light(&mut self) {
        if !std::mem::replace(&mut self.lit, true) {
            let _ = unsafe { ShowCaret(Some(self.edit)) };
        }
    }

    /// The field is no button of the panel, so it gets the keyboard here.
    fn take_keyboard(&self) {
        if self.typing && !cfg!(test) {
            let _ = unsafe { SetFocus(Some(self.edit)) };
        }
    }

    fn id(&self, row: usize) -> u16 {
        ROW + row as u16
    }

    /// Where the rows begin.
    fn top(&self) -> i32 {
        TOP + if self.kinds.is_empty() { 0 } else { KINDS }
    }

    fn search<'a>(&self, list: &'a List) -> Vec<&'a Copied> {
        let mut found = list.find(&self.words);
        found.retain(|one| self.kind.is_none_or(|kind| kind.has(&one.content)));
        found
    }

    /// The button of the chosen kind.
    fn chosen(&self) -> u16 {
        let place = self.kinds.iter().position(|&kind| Some(kind) == self.kind);
        KIND + place.map_or(0, |n| n as u16 + 1)
    }

    /// The next or the previous kind.
    fn turn(&mut self, forward: bool) {
        let last = self.kinds.len();
        let now = usize::from(self.chosen() - KIND);
        let next = if forward {
            (now + 1).min(last)
        } else {
            now.saturating_sub(1)
        };
        self.choose(KIND + next as u16);
    }

    fn choose(&mut self, id: u16) {
        let place = usize::from(id - KIND).checked_sub(1);
        self.kind = place.and_then(|n| self.kinds.get(n).copied());
        self.first = 0;
    }

    fn kinds(&self, win: &Window, v: &mut Vec<Item>) {
        if self.kinds.is_empty() {
            return;
        }
        let names = std::iter::once(win.tr("All", "Усе"));
        let names: Vec<_> = names
            .chain(self.kinds.iter().map(|k| k.name(win)))
            .collect();
        let mut widths: Vec<_> = names.iter().map(|name| options::cell_width(name)).collect();
        // The track ends where the field does.
        let more = FIELD[2] - theme::track_width(&widths);
        let count = widths.len() as i32;
        for (n, wide) in (0..).zip(&mut widths) {
            *wide += more * (n + 1) / count - more * n / count;
        }
        let at = [FIELD[0], FIELD[1] + FIELD[3] + 9];
        v.push(Item::label(
            [at[0], at[1], FIELD[2], size::FIELD],
            Style::Track,
            "",
        ));
        for ((id, name), place) in (KIND..).zip(names).zip(theme::track(at, &widths)) {
            let on = id == self.chosen();
            let style = Style::Cell {
                on,
                dead: false,
                more: false,
            };
            let state = if on {
                win.tr(", selected", ", вибрано")
            } else {
                ""
            };
            v.push(Item::label(place, style, name).button(id, format!("{name}{state}")));
        }
    }

    /// The place of the eye of a shown row.
    fn eye_place(&self, place: usize, pinned: bool) -> [i32; 4] {
        let right = WIDTH - 12 - if pinned { 36 } else { 8 };
        let y = self.top() + HIGH * place as i32;
        [right - 28, y + (HIGH - 4 - 28) / 2, 28, 28]
    }

    /// The thing whose eye is at this point of the screen.
    fn eyed(&self, win: &Window, list: &List, p: POINT) -> Option<(u32, [i32; 4])> {
        let (px, py) = self.panel.local(win, p)?;
        let shown = self.found.iter().skip(self.first).take(VISIBLE).enumerate();
        shown
            .filter(|_| self.whole.is_none())
            .find_map(|(place, &id)| {
                let at = self.eye_place(place, list.get(id)?.pinned);
                let [x, y, w, h] = at;
                ((x..x + w).contains(&px) && (y..y + h).contains(&py)).then_some((id, at))
            })
    }

    /// Prepares the page of one thing. What a worker has to read for it comes
    /// back.
    fn look(&mut self, win: &Window, list: &List, id: u32) -> Option<whole::Source> {
        let copied = list.get(id)?;
        let small = self.arts.entry(id).or_insert_with(|| art(copied)).clone();
        let (page, source) = whole::Whole::new(win, copied, small);
        self.whole = Some(page);
        source
    }

    /// Shows the page that is prepared.
    fn show_whole(&mut self, win: &Window, list: &List, keyboard: bool) -> Result<()> {
        if self.whole.is_none() {
            return Ok(());
        }
        self.typing = false;
        self.eye = None;
        self.panel.part(None);
        let _ = unsafe { ShowWindow(self.edit, SW_HIDE) };
        self.render(win, list, whole::PASTE, keyboard)?;
        self.panel.activate();
        Ok(())
    }

    /// Back to the list, with the keyboard on the same thing.
    fn close_whole(&mut self, win: &Window, list: &List, keyboard: bool) -> Result<()> {
        let Some(page) = self.whole.take() else {
            return Ok(());
        };
        let _ = unsafe { ShowWindow(self.edit, SW_SHOWNA) };
        // It may be gone by now.
        let row = self.search(list).iter().position(|one| one.id == page.id);
        self.typing = row.is_none();
        self.render(win, list, row.map_or(SEARCH, |row| self.id(row)), keyboard)?;
        match self.typing {
            true => self.take_keyboard(),
            false => self.panel.activate(),
        }
        Ok(())
    }

    /// The row of a button.
    fn row(&self, id: u16) -> Option<usize> {
        let row = usize::from(id.checked_sub(ROW)?);
        (row < self.found.len()).then_some(row)
    }

    fn render(&mut self, win: &Window, list: &List, focus: u16, keyboard: bool) -> Result<()> {
        let found = self.search(list);
        self.found = found.iter().map(|one| one.id).collect();
        self.arts.retain(|id, _| self.found.contains(id));
        self.rows = self.rows.max(found.len().min(VISIBLE));
        // A row that has the keyboard is in sight.
        if let Some(row) = self.row(focus) {
            self.first = self.first.min(row).max((row + 1).saturating_sub(VISIBLE));
        }
        self.first = self.first.min(found.len().saturating_sub(VISIBLE));
        let top = self.top();
        let height = top + HIGH * self.rows as i32 + 8;
        if let Some(page) = &mut self.whole
            && let Some(copied) = list.get(page.id)
        {
            let heights = (height, top + HIGH * VISIBLE as i32 + 8);
            return page.render(win, &mut self.panel, copied, heights, focus, keyboard);
        }
        let name = win.tr(
            "Color from the screen · Win+Shift+C",
            "Колір з екрана · Win+Shift+C",
        );
        let mut v = vec![
            Item::label(
                [20, 17, WIDTH - 114, 22],
                Style::Heading,
                win.tr("Copied", "Скопійоване"),
            ),
            Item::label([WIDTH - 46, 12, 32, 32], Style::Tool(16), dropper::SIGN)
                .button(PICK, name),
        ];
        if list.has_loose() {
            let name = win.tr("Clear all except pinned", "Очистити все, крім закріпленого");
            v.push(
                Item::label([WIDTH - 80, 12, 32, 32], Style::Tool(16), "\u{e74d}")
                    .button(CLEAR, name),
            );
        }
        let used = self.typing && self.lit;
        v.push(Item::label(FIELD, Style::Search(used), "\u{e721}"));
        if !self.words.is_empty() {
            let [x, y, w, _] = FIELD;
            let name = win.tr("Clear search · Esc", "Очистити пошук · Esc");
            v.push(
                Item::label([x + w - 37, y + 3, 26, 26], Style::Glyph(22), "\u{ea39}")
                    .button(WIPE, name),
            );
        }
        self.kinds(win, &mut v);
        for (n, copied) in found.iter().enumerate().skip(self.first).take(VISIBLE) {
            let (mark, name, detail) = about(win, copied);
            let y = top + HIGH * (n - self.first) as i32;
            // Enter in the field takes this one.
            let next = self.typing && n == 0 && !self.words.trim().is_empty();
            let mut spoken = format!("{name}, {detail}");
            if copied.pinned {
                spoken += win.tr(", pinned", ", закріплено");
            }
            let place = [12, y, WIDTH - 24, HIGH - 4];
            let style = Style::Copied(mark, next, self.eye == Some(copied.id));
            let mut item = Item::label(place, style, name).button(self.id(n), spoken);
            item.detail = detail;
            if copied.pinned {
                item.value = "\u{e718}".into();
            }
            let art = self.arts.entry(copied.id).or_insert_with(|| art(copied));
            item.art = art.clone();
            v.push(item);
        }
        if found.is_empty() {
            let lines = match list.is_empty() {
                true => [
                    win.tr("Nothing copied yet", "Ще нічого не скопійовано"),
                    win.tr(
                        "Texts, pictures and files that you copy come here.",
                        "Тут будуть тексти, зображення та файли, які ви копіюєте.",
                    ),
                    win.tr(
                        "Everything stays in memory, except what you pin.",
                        "Усе лишається в пам’яті, крім того, що ви закріпите.",
                    ),
                ],
                false => [win.tr("Nothing found", "Нічого не знайдено"), "", ""],
            };
            for (n, text) in (0..).zip(lines).filter(|(_, text)| !text.is_empty()) {
                let style = if n == 0 { Style::Notice } else { Style::Muted };
                v.push(Item::label(
                    [20, top + 8 + 24 * n, WIDTH - 40, 20],
                    style,
                    text,
                ));
            }
        }
        if found.len() > VISIBLE {
            let track = HIGH * VISIBLE as i32 - 4;
            let part = |n: usize| track * n as i32 / found.len() as i32;
            let bar = [WIDTH - 7, top + part(self.first), 3, part(VISIBLE)];
            v.push(Item::label(bar, Style::Thumb, ""));
        }
        let focus = match self.row(focus) {
            _ if self.typing => SEARCH,
            Some(row) => self.id(row.clamp(self.first, self.first + VISIBLE - 1)),
            None if focus == CLEAR && list.has_loose() => CLEAR,
            None if matches!(focus, CLEAR | PICK) => PICK,
            None if (KIND..ROW).contains(&focus) && !self.kinds.is_empty() => self.chosen(),
            None if self.found.is_empty() => SEARCH,
            None => self.id(self.first),
        };
        self.panel.update(win, (WIDTH, height), v, focus, keyboard)
    }

    /// `SEARCH` for the field, else the button with the keyboard.
    fn focused(&self) -> u16 {
        match self.typing {
            true => SEARCH,
            false => self.panel.focused(),
        }
    }

    fn go(&mut self, win: &Window, list: &List, to: u16) -> Result<()> {
        self.typing = to == SEARCH;
        if self.typing {
            self.light();
        }
        self.render(win, list, to, true)?;
        self.take_keyboard();
        Ok(())
    }

    fn scroll(&mut self, win: &Window, list: &List, delta: i16) -> Result<()> {
        self.wheel += i32::from(delta);
        let steps = self.wheel / 120;
        self.wheel %= 120;
        if let Some(page) = &mut self.whole {
            return match page.scroll(-60 * steps) {
                true => self.render(win, list, self.panel.focused(), self.panel.keyboard()),
                false => Ok(()),
            };
        }
        let last = self.found.len().saturating_sub(VISIBLE);
        let to = (self.first as i64 - i64::from(steps)).clamp(0, last as i64) as usize;
        if to != self.first {
            self.first = to;
            // The keyboard goes along, or the row with it would come back.
            let focus = match self.row(self.panel.focused()) {
                Some(row) => self.id(row.clamp(to, to + VISIBLE - 1)),
                None => self.panel.focused(),
            };
            self.render(win, list, focus, self.panel.keyboard())?;
            self.point_at_eye(win, list)?;
        }
        Ok(())
    }

    /// The eye of a row lights up under the pointer and says what it does.
    fn point_at_eye(&mut self, win: &Window, list: &List) -> Result<()> {
        let eyed = match self.panel.hovered() {
            0 => None,
            _ => self.eyed(win, list, Panel::point()),
        };
        let eye = eyed.map(|(id, _)| id);
        let name = win.tr("Show all of it · Space", "Показати повністю · Пробіл");
        self.panel.part(eyed.map(|(_, at)| (name.to_owned(), at)));
        if std::mem::replace(&mut self.eye, eye) != eye {
            self.render(win, list, self.panel.focused(), self.panel.keyboard())?;
        }
        Ok(())
    }
}

impl Bar {
    /// Hears what is copied, or forgets it, as the settings say.
    pub(super) fn follow_copies(&mut self, win: &Window) {
        #[cfg(feature = "test-profile")]
        if let Some(file) = std::env::var_os("NEW_WIN_TEST_COPIES") {
            self.copies.list = Pins::invented(file.as_ref());
        }
        if !win.primary() || !clipboard::allowed() {
            return;
        }
        let options = win.bar_options();
        let on = options.keys && options.copies;
        native::take_copies(on);
        let hears = on || options.shots;
        if hears != self.copies.hears {
            self.copies.hears = list::follow(win.handle, hears) && hears;
        }
        if on == self.copies.on {
            return;
        }
        self.copies.on = on;
        self.copies.list = List::default();
        if on && let Some(folder) = self.pins.folder.clone() {
            self.jobs.submit(move || {
                let pins = Store::new(folder).load().unwrap_or_default();
                Reply::Kept(pins.pictured())
            });
        }
        if matches!(self.overlay, Some(Overlay::Copies(_))) {
            self.hide_panel(win);
        }
    }

    pub(super) fn kept(&mut self, win: &Window, pins: Pins) {
        if self.copies.on {
            self.copies.list = List::with(pins);
            self.renew_copies(win);
        }
    }

    pub(super) fn read_copied(&mut self, win: &Window) {
        win.stop_timer(READ);
        let (all, shots) = (self.copies.on, win.bar_options().shots);
        if self.copies.hears {
            self.jobs.submit(move || {
                let read = list::read(HWND::default(), all).ok().flatten();
                let taken = read.as_ref().and_then(|(content, screen)| match content {
                    Content::Picture(picture) if shots && *screen => shot::Taken::new(picture),
                    _ => None,
                });
                Reply::Copied(read.map(|(content, _)| content), taken)
            });
        }
    }

    pub(super) fn copied(
        &mut self,
        win: &Window,
        content: Option<Content>,
        taken: Option<shot::Taken>,
    ) {
        let content = content.filter(|_| self.copies.on);
        let listed = content.map(|content| self.copies.list.add(content));
        if listed.is_some() {
            self.renew_copies(win);
        }
        if let Some(taken) = taken {
            self.shot_panel(win, taken, listed);
        }
    }

    fn copies_view(&mut self) -> Option<(&mut View, &List)> {
        match &mut self.overlay {
            Some(Overlay::Copies(view)) => Some((view, &self.copies.list)),
            _ => None,
        }
    }

    /// The keyboard stays on the same thing while others come and go.
    fn renew_copies(&mut self, win: &Window) {
        let Some((view, list)) = self.copies_view() else {
            return;
        };
        let id = view.panel.focused();
        if let Some(page) = &view.whole {
            let keyboard = view.panel.keyboard();
            let done = match list.get(page.id) {
                Some(_) => view.render(win, list, id, keyboard),
                None => view.close_whole(win, list, keyboard),
            };
            if done.is_err() {
                self.hide_panel(win);
            }
            return;
        }
        let known = view.row(id).map(|row| view.found[row]);
        let now = view.search(list);
        let place = now.iter().position(|one| Some(one.id) == known);
        let focus = place.map_or(id, |row| view.id(row));
        let keyboard = view.panel.keyboard();
        let done = match now.is_empty() {
            true => view.go(win, list, SEARCH),
            false => view.render(win, list, focus, keyboard),
        };
        if done.is_err() {
            self.hide_panel(win);
        }
    }

    pub(super) fn copies_panel(&mut self, win: &Window) -> Result<()> {
        self.remember_front(win);
        // A text that Start searches for is not meant for the window below it.
        self.copies.into = match keys::start() {
            None => self.front,
            Some(_) => HWND::default(),
        };
        self.hide_panel(win);
        self.dismiss(win);
        let view = View::open(win, &self.copies.list)?;
        self.overlay = Some(Overlay::Copies(Box::new(view)));
        Ok(())
    }

    /// Another text in the field.
    pub(super) fn copies_typed(&mut self, win: &Window) {
        let Some((view, list)) = self.copies_view() else {
            return;
        };
        let words = Window::content(view.edit);
        if words == view.words {
            return;
        }
        view.words = words;
        view.typing = true;
        view.light();
        view.first = 0;
        if view.render(win, list, SEARCH, true).is_err() {
            self.hide_panel(win);
        }
    }

    pub(super) fn copies_scroll(&mut self, win: &Window, delta: i16) -> Result<()> {
        let Some((view, list)) = self.copies_view() else {
            return Ok(());
        };
        view.scroll(win, list, delta)
    }

    pub(super) fn copies_pointer(&mut self, win: &Window, id: u16, msg: u32) -> Result<()> {
        let Some((view, list)) = self.copies_view() else {
            return Ok(());
        };
        view.panel.pointer(id, msg);
        if view.whole.is_some() {
            return Ok(());
        }
        view.point_at_eye(win, list)?;
        if msg == WM_LBUTTONDOWN {
            view.pressed = view.eye.is_some();
        }
        // The ground of the panel takes the keyboard from nobody.
        if msg == WM_LBUTTONDOWN && id >= CLEAR && id != WIPE {
            let before = (view.typing, view.lit);
            view.typing = id == SEARCH;
            if view.typing {
                view.light();
            }
            if before != (view.typing, view.lit) {
                view.render(win, list, id, false)?;
            }
        }
        Ok(())
    }

    pub(super) fn copies_click(&mut self, win: &Window, id: u16) -> Result<()> {
        if id == CLEAR {
            self.copies.list.clear();
            return self.copies_changed(win, SEARCH);
        }
        if id == WIPE {
            return self.copies_wiped(win);
        }
        if id == PICK {
            self.pick_color(win);
            return Ok(());
        }
        let Some((view, list)) = self.copies_view() else {
            return Ok(());
        };
        if view.whole.is_some() {
            return self.whole_click(win, id);
        }
        if (KIND..ROW).contains(&id) {
            view.choose(id);
            view.typing = false;
            return view.render(win, list, id, view.panel.keyboard());
        }
        // Pressed or released beside the eye, it is a click on neither.
        let pressed = std::mem::take(&mut view.pressed);
        match (pressed, view.eye) {
            (true, Some(eye)) => return self.look_at(win, eye, false),
            (true, None) => return Ok(()),
            _ => {}
        }
        self.paste_row(win, id, false);
        Ok(())
    }

    /// The page of one thing, and a worker that reads its picture. The page
    /// comes with it, and only a large one is there in the small size first.
    fn look_at(&mut self, win: &Window, id: u32, keyboard: bool) -> Result<()> {
        let Some((view, list)) = self.copies_view() else {
            return Ok(());
        };
        if list.get(id).is_none() {
            return Ok(());
        }
        if let Some(source) = view.look(win, list, id) {
            self.jobs.submit(move || Reply::Enlarged(id, source.read()));
            let began = Instant::now();
            while began.elapsed() < SHARP && self.page_waits() {
                std::thread::sleep(Duration::from_millis(1));
                self.ready(win);
            }
        }
        let Some((view, list)) = self.copies_view() else {
            return Ok(());
        };
        if let Some(page) = &mut view.whole {
            page.waits = false;
        }
        view.show_whole(win, list, keyboard)
    }

    /// The page of a thing is not on the screen yet.
    fn page_waits(&mut self) -> bool {
        let page = self.copies_view().and_then(|(view, _)| view.whole.as_ref());
        page.is_some_and(|page| page.waits)
    }

    pub(super) fn enlarged(&mut self, win: &Window, id: u32, picture: Option<Bitmap>) {
        let Some((view, list)) = self.copies_view() else {
            return;
        };
        let page = view.whole.as_mut().filter(|page| page.id == id);
        let Some(page) = page else {
            return;
        };
        let waits = std::mem::take(&mut page.waits);
        if let Some(picture) = picture {
            page.enlarge(&picture);
            if !waits {
                let _ = view.render(win, list, view.panel.focused(), view.panel.keyboard());
            }
        }
    }

    fn whole_click(&mut self, win: &Window, id: u16) -> Result<()> {
        let Some((view, list)) = self.copies_view() else {
            return Ok(());
        };
        let Some(copied) = view.whole.as_ref().and_then(|page| list.get(page.id)) else {
            return view.close_whole(win, list, view.panel.keyboard());
        };
        let (one, pinned) = (copied.id, copied.pinned);
        let way = view.whole.as_ref().and_then(|page| page.way(id));
        if let Some(way) = way {
            let content = Content::Text(way.to_owned(), Vec::new());
            self.paste_content(win, content, true);
            return Ok(());
        }
        match id {
            whole::PASTE => self.paste_copied(win, one, false),
            whole::OTHER => match &copied.content {
                Content::Text(text, _) if let Some(link) = site(text) => self.open_link(win, link),
                Content::Picture(_) => self.copied_above(win, one),
                _ => self.paste_copied(win, one, true),
            },
            whole::DRAW => self.copied_drawn(win, one),
            whole::PIN => self.pin_copied(win, one, !pinned),
            whole::REMOVE => {
                view.close_whole(win, list, view.panel.keyboard())?;
                if let Some((view, _)) = self.copies_view()
                    && let Some(row) = view.found.iter().position(|&id| id == one)
                {
                    let row = view.id(row);
                    self.remove_copied(win, row)?;
                }
            }
            _ => view.close_whole(win, list, view.panel.keyboard())?,
        }
        Ok(())
    }

    fn copied_above(&mut self, win: &Window, id: u32) {
        let content = self.copies.list.get(id).map(|one| &one.content);
        if let Some(Content::Picture(picture)) = content {
            self.keep_above(win, picture.clone(), shot::name(win));
        }
    }

    fn copied_drawn(&mut self, win: &Window, id: u32) {
        let content = self.copies.list.get(id).map(|one| &one.content);
        if let Some(Content::Picture(picture)) = content {
            self.draw_on(win, picture.clone(), shot::name(win), None);
        }
    }

    fn open_link(&mut self, win: &Window, link: Site) {
        self.hide_panel(win);
        // No test opens a browser.
        self.start_job(win, move || {
            cfg!(test) || shell::open_uri(link.url()).is_ok()
        });
    }

    /// The keys of the page of one thing. All of them end here.
    fn whole_key(&mut self, win: &Window, key: VIRTUAL_KEY, mods: Modifiers) -> Result<()> {
        let Some((view, list)) = self.copies_view() else {
            return Ok(());
        };
        let Some(page) = &mut view.whole else {
            return Ok(());
        };
        let (one, focus) = (page.id, view.panel.focused());
        if let Some(by) = whole::Whole::step(key) {
            return match page.scroll(by) {
                true => view.render(win, list, focus, view.panel.keyboard()),
                false => Ok(()),
            };
        }
        match key {
            VK_ESCAPE | VK_SPACE | VK_BACK => view.close_whole(win, list, true)?,
            VK_RETURN if focus != whole::PASTE && !mods.shift => self.whole_click(win, focus)?,
            VK_RETURN => self.paste_copied(win, one, mods.shift),
            VK_DELETE => self.whole_click(win, whole::REMOVE)?,
            VK_TAB => {
                let order = whole::Whole::order(&view.panel);
                view.panel.tab(win, &order, mods.shift);
            }
            // The one before it in the list, and the next one.
            VK_LEFT | VK_RIGHT => {
                let row = view.found.iter().position(|&id| id == one);
                let next = row.and_then(|row| match key {
                    VK_LEFT => row.checked_sub(1),
                    _ => Some(row + 1),
                });
                if let Some(&id) = next.and_then(|row| view.found.get(row)) {
                    self.look_at(win, id, true)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Everything is in the list again, and the keyboard is in the field.
    fn copies_wiped(&mut self, win: &Window) -> Result<()> {
        if let Some((view, _)) = self.copies_view() {
            unsafe { SetWindowTextW(view.edit, windows::core::w!(""))? };
        }
        self.copies_typed(win);
        match self.copies_view() {
            Some((view, list)) => view.go(win, list, SEARCH),
            None => Ok(()),
        }
    }

    fn copies_changed(&mut self, win: &Window, focus: u16) -> Result<()> {
        let Some((view, list)) = self.copies_view() else {
            return Ok(());
        };
        let to = match view.search(list).len() {
            0 => SEARCH,
            count => focus.min(view.id(count - 1)),
        };
        view.go(win, list, to)
    }

    fn paste_row(&mut self, win: &Window, id: u16, plain: bool) {
        let Some((view, list)) = self.copies_view() else {
            return;
        };
        // Enter in the field takes the first thing that the words have found.
        let row = match id {
            SEARCH => (!view.words.trim().is_empty()).then_some(0),
            _ => view.row(id),
        };
        let id = row.and_then(|row| view.found.get(row).copied());
        if let Some(id) = id.filter(|&id| list.get(id).is_some()) {
            self.paste_copied(win, id, plain);
        }
    }

    fn paste_copied(&mut self, win: &Window, id: u32, plain: bool) {
        if let Some(content) = self.copies.list.get(id).map(|one| one.content.clone()) {
            self.paste_content(win, content, plain);
        }
    }

    fn paste_content(&mut self, win: &Window, content: Content, plain: bool) {
        self.hide_panel(win);
        if !clipboard::allowed() {
            return;
        }
        let owner = win.handle.0 as usize;
        let write = move || list::write(HWND(owner as *mut _), &content, plain).is_ok();
        if !self.jobs.submit(move || Reply::Placed(write())) {
            self.command_error(win);
        }
    }

    /// Puts something into the clipboard and pastes it nowhere.
    pub(super) fn copy_content(&mut self, win: &Window, content: Content) {
        if !clipboard::allowed() {
            return self.written(win, true);
        }
        let owner = win.handle.0 as usize;
        let write = move || list::write(HWND(owner as *mut _), &content, false).is_ok();
        if !self.jobs.submit(move || Reply::Written(write())) {
            self.marks_kept(win, marks::Way::Copy, false);
            self.command_error(win);
        }
    }

    pub(super) fn written(&mut self, win: &Window, done: bool) {
        self.marks_kept(win, marks::Way::Copy, done);
        match done {
            true => self.say(win, "\u{e73e}", win.tr("Copied", "Скопійовано")),
            false => self.command_error(win),
        }
    }

    /// The clipboard has it. The window in front gets it after its keyboard.
    pub(super) fn placed(&mut self, win: &Window, done: bool) {
        if !done {
            return self.command_error(win);
        }
        if !self.copies.into.is_invalid() && self.overlay.is_none() {
            bring(self.copies.into);
            win.timer(PASTE, 60);
        }
    }

    pub(super) fn paste(&mut self, win: &Window) {
        win.stop_timer(PASTE);
        let into = std::mem::take(&mut self.copies.into);
        // In another window it stays in the clipboard for Ctrl + V.
        if !into.is_invalid() && unsafe { GetForegroundWindow() } == into {
            native::paste();
        }
    }

    fn pin_copied(&mut self, win: &Window, id: u32, on: bool) {
        let Some(content) = self.copies.list.get(id).map(|one| one.content.clone()) else {
            return;
        };
        if !self.copies.list.pin(id, on) {
            return win.error(win.tr(
                "Too many things are pinned. Unpin one first.",
                "Закріплено забагато. Спершу відкріпіть щось.",
            ));
        }
        self.renew_copies(win);
        let picture = matches!(content, Content::Picture(_));
        if let Some(folder) = self
            .pins
            .folder
            .clone()
            .filter(|_| !picture && self.copies.on)
        {
            self.start_job(win, move || {
                let change = |pins: &mut Pins| pins.set(&content, on);
                Store::new(folder).change(change).is_ok()
            });
        }
    }

    fn remove_copied(&mut self, win: &Window, id: u16) -> Result<()> {
        let Some((view, list)) = self.copies_view() else {
            return Ok(());
        };
        let Some(copied) = view.row(id).and_then(|row| list.get(view.found[row])) else {
            return Ok(());
        };
        let (copied, pinned) = (copied.id, copied.pinned);
        if pinned {
            self.pin_copied(win, copied, false);
        }
        self.copies.list.remove(copied);
        self.copies_changed(win, id)
    }

    pub(super) fn copies_context(
        &mut self,
        win: &Window,
        id: u16,
        point: Option<POINT>,
    ) -> Result<()> {
        let Some((view, list)) = self.copies_view() else {
            return Ok(());
        };
        let Some(copied) = view.row(id).and_then(|row| list.get(view.found[row])) else {
            return Ok(());
        };
        let copied = copied.clone();
        if view.typing {
            view.go(win, list, id)?;
        }
        let at = point.or_else(|| view.panel.below(id)).unwrap_or_default();
        view.panel.part(None);
        let (looks, link) = match &copied.content {
            Content::Text(text, looks) => (!looks.is_empty(), site(text)),
            _ => (false, None),
        };
        let mut menu = Menu::default();
        menu.action(1, win.tr("Paste\tEnter", "Вставити\tEnter"))
            .mark("\u{e77f}");
        if looks {
            let text = win.tr(
                "Paste only the text\tShift+Enter",
                "Вставити лише текст\tShift+Enter",
            );
            menu.action(2, text).mark("\u{e8d2}");
        }
        if link.is_some() {
            menu.action(3, win.tr("Open link", "Відкрити посилання"))
                .mark("\u{e71b}");
        }
        let all = win.tr("Show all of it\tSpace", "Показати повністю\tПробіл");
        menu.action(6, all).mark("\u{e890}");
        if let Content::Picture(_) = copied.content {
            let above = win.tr("Keep above all windows", "Тримати поверх усіх вікон");
            menu.action(7, above).mark(above::SIGN);
            let draw = win.tr("Draw on it", "Малювати на ньому");
            menu.action(8, draw).mark(marks::SIGN);
        }
        menu.separator();
        match copied.pinned {
            false => menu.action(4, win.tr("Pin", "Закріпити")).mark("\u{e718}"),
            true => menu
                .action(4, win.tr("Unpin", "Відкріпити"))
                .mark("\u{e77a}"),
        };
        menu.action(
            5,
            win.tr("Remove from the list\tDel", "Вилучити зі списку\tDel"),
        )
        .mark("\u{e74d}");
        let choice = menu.at(win, at)?;
        let Some((view, _)) = self.copies_view() else {
            return Ok(());
        };
        view.panel.activate();
        // The list can have changed behind the menu.
        let row = view.found.iter().position(|&one| one == copied.id);
        let Some(id) = row.map(|row| view.id(row)) else {
            return Ok(());
        };
        match (choice, link) {
            (1, _) => self.paste_row(win, id, false),
            (2, _) => self.paste_row(win, id, true),
            (3, Some(link)) => self.open_link(win, link),
            (6, _) => self.look_at(win, copied.id, false)?,
            (7, _) => self.copied_above(win, copied.id),
            (8, _) => self.copied_drawn(win, copied.id),
            (4, _) => self.pin_copied(win, copied.id, !copied.pinned),
            (5, _) => self.remove_copied(win, id)?,
            _ => {}
        }
        Ok(())
    }

    /// False for what the field itself does with a key.
    pub(super) fn copies_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        mods: Modifiers,
    ) -> Result<bool> {
        let Some((view, list)) = self.copies_view() else {
            return Ok(false);
        };
        if view.whole.is_some() {
            self.whole_key(win, key, mods)?;
            return Ok(true);
        }
        let focus = view.focused();
        let kinds = (KIND..PICK).contains(&focus);
        let row = view.row(focus);
        let last = view.found.len().checked_sub(1);
        let to = |row: usize| last.map_or(SEARCH, |last| ROW + row.min(last) as u16);
        let next = match key {
            VK_ESCAPE if view.words.is_empty() => {
                self.hide_panel(win);
                return Ok(true);
            }
            VK_ESCAPE => {
                self.copies_wiped(win)?;
                return Ok(true);
            }
            VK_RETURN | VK_SPACE if matches!(focus, CLEAR | PICK) => {
                self.copies_click(win, focus)?;
                return Ok(true);
            }
            VK_RETURN if kinds => to(0),
            VK_RETURN => {
                self.paste_row(win, focus, mods.shift);
                return Ok(true);
            }
            VK_TAB => {
                // The field, the kinds, the list and the buttons.
                let mut stops = vec![SEARCH];
                let chosen = view.chosen();
                stops.extend((!view.kinds.is_empty()).then_some(chosen));
                stops.extend(last.map(|_| to(view.first)));
                let row_at = stops.len() - 1;
                stops.extend(list.has_loose().then_some(CLEAR));
                stops.push(PICK);
                let here = match row {
                    Some(_) => row_at,
                    None => stops.iter().position(|&id| id == focus).unwrap_or(0),
                };
                let step = if mods.shift { stops.len() - 1 } else { 1 };
                stops[(here + step) % stops.len()]
            }
            VK_DOWN => to(row.map_or(0, |row| row + 1)),
            VK_UP => row.and_then(|row| row.checked_sub(1)).map_or(SEARCH, to),
            VK_NEXT => to(row.unwrap_or(0) + VISIBLE),
            VK_PRIOR => to(row.unwrap_or(0).saturating_sub(VISIBLE)),
            _ if view.typing => return Ok(false),
            VK_LEFT | VK_RIGHT if !view.kinds.is_empty() => {
                view.turn(key == VK_RIGHT);
                // On the kinds the keyboard goes along, in the list it stays there.
                match kinds || view.search(list).is_empty() {
                    true => view.chosen(),
                    false => ROW,
                }
            }
            VK_HOME => to(0),
            VK_END => to(usize::MAX),

            VK_SPACE => {
                if let Some(id) = row.and_then(|row| view.found.get(row).copied()) {
                    self.look_at(win, id, true)?;
                }
                return Ok(true);
            }
            VK_DELETE => {
                self.remove_copied(win, focus)?;
                return Ok(true);
            }
            // A letter goes on with the search from everywhere.
            _ if !mods.ctrl && !mods.alt => {
                let letter = unsafe { MapVirtualKeyW(key.0.into(), MAPVK_VK_TO_CHAR) };
                let back = key == VK_BACK;
                if letter & 0xffff < 32 && !back {
                    return Ok(false);
                }
                view.go(win, list, SEARCH)?;
                let end = view.words.encode_utf16().count();
                let scan = unsafe { MapVirtualKeyW(key.0.into(), MAPVK_VK_TO_VSC) };
                unsafe {
                    let (from, to) = (WPARAM(end), LPARAM(end as isize));
                    SendMessageW(view.edit, EM_SETSEL, Some(from), Some(to));
                    let about = LPARAM((scan << 16 | 1) as isize);
                    PostMessageW(Some(view.edit), WM_KEYDOWN, WPARAM(key.0.into()), about)?;
                }
                return Ok(true);
            }
            _ => return Ok(false),
        };
        view.go(win, list, next)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(win: &mut Window) -> Result<Bar> {
        let mut bar = Bar::build(win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        bar.layout(win);
        for n in 0..9 {
            let text = format!("line {n}");
            bar.copies.list.add(Content::Text(text, Vec::new()));
        }
        let files = [r"C:\Work\plan.txt", r"C:\Work\b.txt"].map(Into::into);
        bar.copies.list.add(Content::files(files.to_vec()));
        for text in [" #8a7cff ", "https://example.com/a", "example.com"] {
            bar.copies.list.add(Content::Text(text.into(), Vec::new()));
        }
        Ok(bar)
    }
    fn view(bar: &Bar) -> &View {
        match &bar.overlay {
            Some(Overlay::Copies(view)) => view,
            _ => panic!("the list is open"),
        }
    }
    fn spoken(bar: &Bar, id: u16) -> String {
        Window::content(view(bar).panel.child(id).unwrap())
    }

    #[test]
    fn a_text_a_link_a_color_and_files_say_what_they_are() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = filled(&mut win)?;
        bar.copies_panel(&win)?;
        let start = |id, words: &str| {
            let text = spoken(&bar, id);
            assert!(text.starts_with(words), "{text}");
        };
        start(ROW, "example.com, Text · ");
        start(ROW + 1, "https://example.com/a, Link · ");
        start(ROW + 2, "#8a7cff, Color · ");
        start(ROW + 3, "plan.txt and 1 more, Files: 2 · ");
        start(ROW + 4, "line 8, Text · ");
        assert!(!view(&bar).panel.contains(ROW + VISIBLE as u16));
        assert_eq!(line(" one\r\n\ttwo  "), "one two");
        assert!(line(&"a".repeat(1 << 20)).len() <= LETTERS + 1);
        Ok(())
    }

    #[test]
    fn the_keyboard_walks_through_the_list_searches_and_removes() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = filled(&mut win)?;
        bar.copies_panel(&win)?;
        let none = Modifiers::default();
        let shift = Modifiers {
            shift: true,
            ..none
        };
        // Nothing is chosen at first, so Enter pastes nothing.
        assert_eq!((view(&bar).focused(), view(&bar).lit), (SEARCH, false));
        assert!(bar.copies_key(&win, VK_RETURN, none)?);
        assert!(bar.overlay.is_some());
        for (key, mods, focus) in [
            (VK_DOWN, none, ROW),
            (VK_UP, none, SEARCH),
            (VK_DOWN, none, ROW),
            (VK_END, none, ROW + 12),
            (VK_DOWN, none, ROW + 12),
            (VK_UP, none, ROW + 11),
            (VK_PRIOR, none, ROW + 4),
            (VK_TAB, none, CLEAR),
            (VK_TAB, none, PICK),
            (VK_TAB, none, SEARCH),
            (VK_TAB, shift, PICK),
            (VK_HOME, none, ROW),
        ] {
            assert!(bar.copies_key(&win, key, mods)?);
            assert_eq!(view(&bar).focused(), focus, "{key:?}");
        }
        // The first one goes, and the next takes its place.
        bar.copies_key(&win, VK_DELETE, none)?;
        assert!(spoken(&bar, ROW).starts_with("https://"));
        assert_eq!(view(&bar).focused(), ROW);

        let edit = view(&bar).edit;
        unsafe { SetWindowTextW(edit, windows::core::w!("LINE 3"))? };
        bar.event(&win, Event::Change(SEARCH))?;
        assert_eq!((view(&bar).found.len(), view(&bar).focused()), (1, SEARCH));
        assert!(!bar.copies_key(&win, VK_HOME, none)?, "the field has it");
        assert!(view(&bar).lit && view(&bar).panel.contains(WIPE));
        bar.event(&win, Event::Button(WIPE))?;
        assert!(!view(&bar).panel.contains(WIPE));
        unsafe { SetWindowTextW(edit, windows::core::w!("LINE 3"))? };
        bar.event(&win, Event::Change(SEARCH))?;
        assert!(bar.copies_key(&win, VK_ESCAPE, none)?);
        assert_eq!((view(&bar).found.len(), view(&bar).focused()), (12, SEARCH));
        bar.copies_key(&win, VK_ESCAPE, none)?;
        assert!(bar.overlay.is_none());
        Ok(())
    }

    #[test]
    fn a_kind_shows_only_its_things_and_stays_for_the_search() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = filled(&mut win)?;
        let none = Modifiers::default();
        bar.copies_panel(&win)?;
        // Texts, links and files. There is no picture, so nothing asks for one.
        let kinds = [Kind::Text, Kind::Link, Kind::File];
        assert!(view(&bar).kinds == kinds);
        bar.event(&win, Event::Button(KIND + 2))?;
        assert_eq!(view(&bar).found.len(), 1);
        assert!(spoken(&bar, ROW).starts_with("https://"));
        assert_eq!(spoken(&bar, KIND + 2), "Links, selected");
        assert_eq!(view(&bar).panel.focused(), KIND + 2);
        for (key, focus, found) in [
            (VK_RIGHT, KIND + 3, 1),
            (VK_RIGHT, KIND + 3, 1),
            (VK_LEFT, KIND + 2, 1),
            (VK_LEFT, KIND + 1, 11),
            (VK_DOWN, ROW, 11),
            (VK_RIGHT, ROW, 1),
            (VK_LEFT, ROW, 11),
            (VK_LEFT, ROW, 13),
        ] {
            bar.copies_key(&win, key, none)?;
            assert_eq!(
                (view(&bar).focused(), view(&bar).found.len()),
                (focus, found)
            );
        }
        bar.event(&win, Event::Button(KIND + 1))?;
        unsafe { SetWindowTextW(view(&bar).edit, windows::core::w!("example"))? };
        bar.event(&win, Event::Change(SEARCH))?;
        assert_eq!(view(&bar).found.len(), 1);
        assert!(spoken(&bar, ROW).starts_with("example.com, Text"));
        bar.hide_panel(&win);
        // Things that are all alike need no choice.
        bar.copies.list = List::default();
        for text in ["a", "b"] {
            bar.copies.list.add(Content::Text(text.into(), Vec::new()));
        }
        bar.copies_panel(&win)?;
        assert!(!view(&bar).panel.contains(KIND));
        Ok(())
    }

    #[test]
    fn space_shows_all_of_a_thing_and_goes_back_to_it() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = filled(&mut win)?;
        let none = Modifiers::default();
        let long = "word ".repeat(9000);
        bar.copies.list.add(Content::Text(long, Vec::new()));
        bar.copies_panel(&win)?;
        let page = |bar: &Bar| view(bar).whole.as_ref().map(|page| page.id);
        for key in [VK_DOWN, VK_DOWN, VK_SPACE] {
            bar.copies_key(&win, key, none)?;
        }
        let second = view(&bar).found[1];
        assert_eq!(page(&bar), Some(second));
        let open = |bar: &Bar| view(bar).panel.contains(whole::OTHER);
        assert!(!open(&bar), "a text without a look");
        assert!(!view(&bar).panel.contains(ROW) && !view(&bar).panel.contains(KIND));
        bar.copies_key(&win, VK_RIGHT, none)?;
        assert!(open(&bar), "a link opens");
        // The long one before them can be scrolled, but not above its beginning.
        for _ in 0..4 {
            bar.copies_key(&win, VK_LEFT, none)?;
        }
        assert_eq!(page(&bar), Some(view(&bar).found[0]));
        let scroll = |bar: &mut Bar, by| {
            let (view, _) = bar.copies_view().unwrap();
            view.whole.as_mut().unwrap().scroll(by)
        };
        assert!(!scroll(&mut bar, -20) && scroll(&mut bar, 20));
        bar.copies_key(&win, VK_END, none)?;
        assert!(!scroll(&mut bar, 20));
        // Back with the side button of the mouse, on the same row.
        bar.event(&win, Event::Travel(true, None))?;
        assert_eq!((page(&bar), view(&bar).panel.focused()), (None, ROW));
        assert!(view(&bar).panel.contains(KIND));
        bar.copies_key(&win, VK_SPACE, none)?;
        let count = view(&bar).found.len();
        bar.copies_key(&win, VK_DELETE, none)?;
        assert_eq!((page(&bar), view(&bar).found.len()), (None, count - 1));
        // What disappears behind the page closes it.
        bar.copies_key(&win, VK_SPACE, none)?;
        assert!(page(&bar).is_some());
        bar.copies.list.clear();
        bar.renew_copies(&win);
        assert_eq!((page(&bar), view(&bar).focused()), (None, SEARCH));
        Ok(())
    }

    #[test]
    fn the_page_of_a_picture_comes_with_the_picture_itself() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = filled(&mut win)?;
        let bitmap = |(width, height): (u32, u32)| Bitmap {
            source: (300, 200),
            width,
            height,
            pixels: vec![200; (width * height * 4) as usize],
        };
        let png = image::png_of(&bitmap((300, 200))).unwrap();
        let id = bar.copies.list.add(Content::Picture(Picture {
            png: png.into(),
            size: (300, 200),
            small: Some(bitmap((30, 20)).into()),
        }));
        bar.copies_panel(&win)?;
        bar.look_at(&win, id, true)?;
        let page = view(&bar).whole.as_ref().unwrap();
        assert_eq!((page.picture(), page.waits), (Some((300, 200)), false));
        assert_eq!(view(&bar).panel.focused(), whole::PASTE);
        Ok(())
    }

    #[test]
    fn the_eye_of_a_row_opens_its_page_instead_of_pasting() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = filled(&mut win)?;
        bar.copies_panel(&win)?;
        let third = view(&bar).found[2];
        let (shown, _) = bar.copies_view().unwrap();
        (shown.eye, shown.pressed) = (Some(third), true);
        bar.event(&win, Event::Button(ROW + 2))?;
        assert_eq!(view(&bar).whole.as_ref().map(|page| page.id), Some(third));
        bar.event(&win, Event::Button(whole::BACK))?;
        // A press that ends beside the eye does nothing.
        bar.copies_view().unwrap().0.pressed = true;
        bar.event(&win, Event::Button(ROW + 2))?;
        assert!(bar.overlay.is_some() && view(&bar).whole.is_none());
        bar.event(&win, Event::Button(ROW + 2))?;
        assert!(bar.overlay.is_none());
        Ok(())
    }

    #[test]
    fn clearing_keeps_what_is_pinned_and_a_click_closes_the_list() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = filled(&mut win)?;
        bar.copies_panel(&win)?;
        let last = *view(&bar).found.last().unwrap();
        bar.copies_key(&win, VK_DOWN, Modifiers::default())?;
        bar.pin_copied(&win, last, true);
        assert!(spoken(&bar, ROW).starts_with("line 0, "));
        assert!(spoken(&bar, ROW).ends_with(", pinned"));
        // The keyboard is still on the same thing.
        assert_eq!(view(&bar).focused(), ROW + 1);
        bar.event(&win, Event::Button(CLEAR))?;
        assert_eq!(view(&bar).found, [last]);
        assert!(!view(&bar).panel.contains(CLEAR));
        bar.event(&win, Event::Button(ROW))?;
        assert!(bar.overlay.is_none());
        // Without anything there is still something to read.
        bar.copies.list = List::default();
        bar.copies_panel(&win)?;
        assert_eq!(view(&bar).focused(), SEARCH);
        assert!(bar.copies_key(&win, VK_RETURN, Modifiers::default())?);
        assert!(bar.overlay.is_some());
        Ok(())
    }
}
