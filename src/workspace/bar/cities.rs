//! The page with the time in other cities. The chosen ones also stand below the
//! days of the calendar.
use super::{
    flyout::{self, Item, Panel, Style},
    *,
};
use crate::theme::size;
use new_win::start::cities::{self, MOST, Place};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;

pub(super) const BACK: u16 = flyout::FIRST_ID;
pub(super) const FIELD: u16 = BACK + 1;
/// The cities that the words in the field find.
const ROW: u16 = BACK + 2;
const FOUND: usize = 5;
/// The crosses of the chosen ones.
const CROSS: u16 = ROW + FOUND as u16;

const PLACE: [i32; 4] = [12, 54, calendar::SIZE.0 - 24, size::FIELD];
const TOP: i32 = 104;
const STEP: i32 = 54;
const HIGH: i32 = 48;

pub(super) struct View {
    pub panel: Panel,
    edit: HWND,
    words: String,
    /// The keyboard is in the field, and the field shows it.
    typing: bool,
    chosen: Vec<Place>,
    found: Vec<Place>,
}

fn chosen(win: &Window) -> Vec<Place> {
    win.bar_options().cities.into_iter().flatten().collect()
}

impl View {
    fn open(win: &Window, from: u16) -> Result<Self> {
        let mut panel = Panel::new(win, from, title(win))?;
        let cue = win.tr("Add a city", "Додати місто");
        let edit = panel.field(win, FIELD, PLACE, 10, cue)?;
        panel.types = edit;
        let mut view = Self {
            panel,
            edit,
            words: String::new(),
            typing: true,
            chosen: chosen(win),
            found: Vec::new(),
        };
        view.render(win, FIELD, false)?;
        view.keyboard();
        Ok(view)
    }

    /// The field is no button of the panel, so it gets the keyboard here.
    fn keyboard(&self) {
        match self.typing {
            true if cfg!(test) => {}
            true => _ = unsafe { SetFocus(Some(self.edit)) },
            false => self.panel.activate(),
        }
    }

    fn focused(&self) -> u16 {
        match self.typing {
            true => FIELD,
            false => self.panel.focused(),
        }
    }

    /// Where the keyboard can stand, from above.
    fn stops(&self) -> Vec<u16> {
        let rows = match self.searches() {
            true => ROW..ROW + self.found.len() as u16,
            false => CROSS..CROSS + self.chosen.len() as u16,
        };
        [FIELD].into_iter().chain(rows).collect()
    }

    fn searches(&self) -> bool {
        !self.words.trim().is_empty()
    }

    fn full(&self) -> bool {
        self.chosen.len() >= MOST
    }

    pub fn render(&mut self, win: &Window, focus: u16, keyboard: bool) -> Result<()> {
        self.found = match self.searches() && !self.full() {
            true => cities::begin(&self.words),
            false => Vec::new(),
        };
        self.found.truncate(FOUND);
        let stops = self.stops();
        let focus = match stops.contains(&focus) || focus == BACK {
            true => focus,
            // The next one took the place of the last one, or none is left.
            false => stops[stops.len() - 1],
        };
        self.typing = focus == FIELD;
        let v = self.items(win);
        self.panel.update(win, calendar::SIZE, v, focus, keyboard)
    }

    fn items(&self, win: &Window) -> Vec<Item> {
        let back = win.tr("Back to the days · Esc", "Назад до днів · Esc");
        let mut v = vec![
            Item::label([8, 12, 32, 32], Style::Glyph(17), "\u{e76b}").button(BACK, back),
            Item::label([47, 17, 280, 22], Style::Heading, title(win)),
            Item::label(PLACE, Style::Search(self.typing), "\u{e774}"),
        ];
        let searches = self.searches();
        let rows = if searches { &self.found } else { &self.chosen };
        for (n, city) in (0..).zip(rows) {
            let y = TOP + STEP * i32::from(n);
            let name = city.name(win.uk());
            let (time, about) = city.now(win.uk()).unwrap_or_default();
            let wide = PLACE[2] - if searches { 0 } else { 40 };
            let mut row = Item::label([12, y, wide, HIGH], Style::Device("\u{e774}"), name);
            let spoken = format!("{name}, {time}, {about}");
            (row.value, row.detail) = (time, about);
            if searches {
                let add = win.tr("Add", "Додати");
                v.push(row.button(ROW + n, format!("{spoken} · {add}")));
                continue;
            }
            v.push(row);
            let remove = format!("{} · {spoken}", win.tr("Remove", "Прибрати"));
            let place = [calendar::SIZE.0 - 44, y + 8, 32, 32];
            let cross = Item::label(place, Style::Tool(14), "\u{e711}");
            v.push(cross.button(CROSS + n, remove));
        }
        let lines: &[&str] = match (searches, rows.is_empty()) {
            (true, true) if self.full() => &[
                win.tr("Three cities are here already", "Тут уже є три міста"),
                win.tr(
                    "Remove one of them first.",
                    "Спочатку приберіть одне з них.",
                ),
            ],
            (true, true) => &[
                win.tr(
                    "This city is not on the list",
                    "Такого міста немає в списку",
                ),
                win.tr(
                    "Try a large one with the same time.",
                    "Спробуйте велике з таким самим часом.",
                ),
            ],
            (false, true) => &[
                win.tr("No cities yet", "Поки що міст немає"),
                win.tr(
                    "Up to three of them stand below the calendar.",
                    "До трьох із них стоятимуть під календарем.",
                ),
                win.tr("Write a name, for example:", "Напишіть назву, наприклад:"),
                win.tr("London", "Лондон"),
                win.tr("Tokyo", "Токіо"),
            ],
            _ => &[],
        };
        let mut y = TOP + 2;
        for (n, &text) in lines.iter().enumerate() {
            let style = if n == 0 { Style::Notice } else { Style::Muted };
            v.push(Item::label([20, y, 320, 20], style, text));
            y += if n == 0 { 26 } else { 22 };
        }
        v
    }

    /// The minute or the settings changed.
    pub fn follow(&mut self, win: &Window) -> Result<()> {
        self.chosen = chosen(win);
        self.render(win, self.focused(), self.panel.keyboard())
    }

    fn typed(&mut self, win: &Window) -> Result<()> {
        let words = Window::content(self.edit);
        if words == self.words {
            return Ok(());
        }
        self.words = words;
        self.render(win, FIELD, true)
    }

    /// An empty field, true if it was not.
    fn wipe(&mut self, win: &Window) -> Result<bool> {
        let used = !std::mem::take(&mut self.words).is_empty();
        unsafe { SetWindowTextW(self.edit, &HSTRING::new()) }?;
        self.render(win, FIELD, true)?;
        self.keyboard();
        Ok(used)
    }

    /// The new list after a click, if it changes.
    fn click(&mut self, win: &Window, id: u16, keyboard: bool) -> Result<Option<Vec<Place>>> {
        let mut next = self.chosen.clone();
        let row = match id {
            // Enter takes the first one.
            FIELD => 0,
            ROW..CROSS => id - ROW,
            CROSS.. if usize::from(id - CROSS) < next.len() => {
                next.remove(usize::from(id - CROSS));
                self.chosen.clone_from(&next);
                self.render(win, id, keyboard)?;
                self.keyboard();
                return Ok(Some(next));
            }
            _ => return Ok(None),
        };
        let Some(&city) = self.found.get(usize::from(row)) else {
            self.render(win, FIELD, keyboard)?;
            self.keyboard();
            return Ok(None);
        };
        let new = !next.contains(&city);
        if new {
            next.push(city);
            self.chosen.clone_from(&next);
        }
        self.wipe(win)?;
        Ok(new.then_some(next))
    }
}

fn title(win: &Window) -> &'static str {
    win.tr("Other cities", "Інші міста")
}

impl Bar {
    pub(super) fn cities_panel(&mut self, win: &Window, from: u16) -> Result<()> {
        self.hide_panel(win);
        self.overlay = Some(Overlay::Cities(View::open(win, from)?));
        self.mark_panel(win, from);
        Ok(())
    }

    pub(super) fn cities_click(&mut self, win: &Window, id: u16, keyboard: bool) -> Result<()> {
        if id == BACK {
            return self.turn_panel(win, |bar| bar.clock_panel(win));
        }
        // The last change is still on its way to the file.
        if self.saving {
            return Ok(());
        }
        let Some(Overlay::Cities(view)) = &mut self.overlay else {
            return Ok(());
        };
        if let Some(next) = view.click(win, id, keyboard)? {
            let cities = std::array::from_fn(|n| next.get(n).copied());
            let now = win.bar_options();
            self.save_options(win, Options { cities, ..now });
        }
        Ok(())
    }

    pub(super) fn cities_typed(&mut self, win: &Window) {
        if let Some(Overlay::Cities(view)) = &mut self.overlay
            && view.typed(win).is_err()
        {
            self.hide_panel(win);
        }
    }

    /// False for what the field itself does with a key.
    pub(super) fn cities_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        shift: bool,
    ) -> Result<bool> {
        let Some(Overlay::Cities(view)) = &mut self.overlay else {
            return Ok(false);
        };
        let focus = view.focused();
        let mut stops = view.stops();
        if key == VK_TAB {
            stops.push(BACK);
        }
        let here = stops.iter().position(|&id| id == focus).unwrap_or(0);
        let to = match key {
            VK_ESCAPE => {
                if !view.wipe(win)? {
                    self.cities_click(win, BACK, true)?;
                }
                return Ok(true);
            }
            VK_SPACE | VK_DELETE if focus == FIELD => return Ok(false),
            VK_RETURN | VK_SPACE => {
                self.cities_click(win, focus, true)?;
                return Ok(true);
            }
            VK_DELETE if focus >= CROSS => {
                self.cities_click(win, focus, true)?;
                return Ok(true);
            }
            VK_TAB if shift => (here + stops.len() - 1) % stops.len(),
            VK_TAB => (here + 1) % stops.len(),
            VK_DOWN => (here + 1).min(stops.len() - 1),
            VK_UP => here.saturating_sub(1),
            _ => return Ok(false),
        };
        view.render(win, stops[to], true)?;
        view.keyboard();
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(bar: &Bar) -> &View {
        match &bar.overlay {
            Some(Overlay::Cities(view)) => view,
            _ => panic!("no cities"),
        }
    }

    fn write(bar: &mut Bar, win: &Window, words: &str) -> Result<()> {
        unsafe { SetWindowTextW(view(bar).edit, &HSTRING::from(words)) }?;
        bar.event(win, Event::Change(FIELD))
    }

    fn names(bar: &Bar) -> Vec<&str> {
        view(bar).chosen.iter().map(|one| one.name(false)).collect()
    }

    #[test]
    fn cities_are_found_added_and_removed_with_the_keyboard() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        bar.layout(&win);
        bar.click(&win, CLOCK)?;
        bar.click(&win, calendar::CITIES)?;
        assert_eq!((view(&bar).focused(), names(&bar).len()), (FIELD, 0));
        // Without words Enter adds nothing.
        assert!(bar.key(&win, VK_RETURN, FIELD));
        // What a real program reads again from its file.
        let saved = |bar: &mut Bar| {
            let mut now = win.bar_options();
            let list = view(bar).chosen.clone();
            now.cities = std::array::from_fn(|n| list.get(n).copied());
            win.test_bar_options(now);
            bar.saving = false;
            bar.follow_settings(&win);
        };
        for (words, count) in [("tok", 1), ("нью", 1), ("Лонд", 1)] {
            write(&mut bar, &win, words)?;
            assert_eq!(view(&bar).found.len(), count, "{words}");
            assert!(!bar.key(&win, VK_SPACE, FIELD), "it belongs to the field");
            assert!(bar.key(&win, VK_RETURN, FIELD));
            assert_eq!(
                (view(&bar).focused(), view(&bar).searches()),
                (FIELD, false)
            );
            saved(&mut bar);
        }
        assert_eq!(names(&bar), ["Tokyo", "New York", "London"]);
        // No fourth one.
        write(&mut bar, &win, "paris")?;
        assert!(view(&bar).found.is_empty());
        assert!(bar.key(&win, VK_RETURN, FIELD) && names(&bar).len() == MOST);
        assert!(bar.key(&win, VK_ESCAPE, FIELD) && !view(&bar).searches());
        // The keyboard goes through the crosses.
        assert!(bar.key(&win, VK_DOWN, FIELD) && bar.key(&win, VK_DOWN, CROSS));
        assert_eq!(view(&bar).focused(), CROSS + 1);
        assert!(bar.key(&win, VK_DELETE, CROSS + 1));
        saved(&mut bar);
        assert_eq!(names(&bar), ["Tokyo", "London"]);
        assert!(bar.key(&win, VK_RETURN, CROSS + 1));
        saved(&mut bar);
        assert_eq!((names(&bar), view(&bar).focused()), (vec!["Tokyo"], CROSS));
        for to in [BACK, FIELD, CROSS, FIELD, BACK] {
            let back = to == FIELD && view(&bar).focused() == CROSS;
            let last = to == BACK && view(&bar).focused() == FIELD;
            let mods = Modifiers {
                shift: back || last,
                ..Default::default()
            };
            assert!(bar.cities_key(&win, VK_TAB, mods.shift)?);
            assert_eq!(view(&bar).focused(), to);
        }
        // The same one twice is one.
        write(&mut bar, &win, "токіо")?;
        assert!(bar.key(&win, VK_RETURN, FIELD));
        assert_eq!((names(&bar), bar.saving), (vec!["Tokyo"], false));

        // Escape goes back to the days, where the city has a row that leads here.
        assert!(bar.key(&win, VK_ESCAPE, FIELD));
        assert!(matches!(bar.overlay, Some(Overlay::Calendar(_))));
        let row = bar.panel().unwrap().child(calendar::CITY).unwrap();
        assert!(Window::content(row).starts_with("Tokyo, "));
        bar.click(&win, calendar::CITY)?;
        assert_eq!(names(&bar), ["Tokyo"]);
        Ok(())
    }
}
