//! Menus of commands. High contrast shows the same rows in a system menu.
use super::*;
use crate::{
    message::find::Item,
    popup::{self, Head, Look, Picture, Place, Row},
};

#[derive(Default)]
pub struct Menu {
    rows: Vec<Row>,
    look: Option<&'static Look>,
}

/// Optional details of the row that was just added.
pub struct Added<'a>(&'a mut Row);
impl Added<'_> {
    pub fn mark(self, mark: &'static str) -> Self {
        self.0.mark = mark;
        self
    }
    /// A coloured circle instead of a glyph.
    pub fn dot(self, color: u32) -> Self {
        self.0.dot = Some(color);
        self
    }
    /// The row is on or off and shows both states as a switch.
    pub fn switch(self) -> Self {
        self.0.switch = true;
        self
    }
    /// A switch that leaves the menu open. Its state is read after the menu.
    pub fn flip(self) -> std::rc::Rc<std::cell::Cell<bool>> {
        let state = std::rc::Rc::new(std::cell::Cell::new(self.0.checked));
        self.0.flip.insert(state).clone()
    }
    /// The icon of a program instead of a glyph.
    pub fn art(self, art: Option<std::rc::Rc<crate::surface::Surface>>) -> Self {
        self.0.art = art;
        self
    }
    /// The command can make everything else slow.
    pub fn care(self) -> Self {
        self.0.care = true;
        self
    }
    /// The command ends or removes something for good.
    pub fn danger(self) -> Self {
        self.0.danger = true;
        self
    }
}

impl Menu {
    pub fn action(&mut self, id: u16, title: &str) -> Added<'_> {
        self.option(id, title, false, true)
    }
    pub fn title(&mut self, text: &str) {
        self.rows.push(Row {
            label: text.into(),
            title: true,
            ..Default::default()
        });
    }
    /// Another look than the usual one of the window.
    pub fn look(&mut self, look: &'static Look) {
        self.look = Some(look);
    }
    /// A title over the rows that are there.
    pub fn name(&mut self, text: &str) {
        let rows = std::mem::take(&mut self.rows);
        self.title(text);
        self.separator();
        self.rows.extend(rows);
    }
    /// Names the object of the menu, with a second line under it.
    pub fn head(&mut self, title: &str, note: String, picture: Picture) {
        self.rows.push(Row {
            label: title.into(),
            head: Some(Head { note, picture }),
            ..Default::default()
        });
        self.separator();
    }
    /// A row with a menu of its own. Its numbers follow `base`.
    pub fn sub(&mut self, title: &str, base: u16, mut menu: Menu) -> Added<'_> {
        for row in menu.rows.iter_mut().filter(|row| !row.separator) {
            row.id += usize::from(base);
        }
        self.rows.push(Row {
            label: title.into(),
            enabled: true,
            sub: menu.rows,
            ..Default::default()
        });
        Added(self.rows.last_mut().unwrap())
    }
    pub fn separator(&mut self) {
        self.rows.push(Row {
            separator: true,
            ..Default::default()
        });
    }
    pub fn option(&mut self, id: u16, title: &str, checked: bool, enabled: bool) -> Added<'_> {
        let (label, hint) = title.split_once('\t').unwrap_or((title, ""));
        self.rows.push(Row {
            id: id.into(),
            label: label.into(),
            hint: hint.into(),
            checked,
            enabled,
            ..Default::default()
        });
        Added(self.rows.last_mut().unwrap())
    }

    /// The name of what the menu is for.
    pub fn heading(&self) -> &str {
        self.rows.first().map_or("", |row| &row.label)
    }

    /// All that can be chosen now in one list, without the menus in the menu.
    pub fn commands(mut self, win: &Window) -> Vec<Item> {
        fn add(rows: Vec<Row>, mut from: String, mark: &'static str, all: &mut Vec<Item>) {
            for mut row in rows {
                if row.head.is_some() || row.title {
                    from = row.label;
                } else if !row.sub.is_empty() {
                    add(row.sub, row.label, row.mark, all);
                } else if row.enabled {
                    if !row.marked() {
                        row.mark = mark;
                    }
                    let from = from.clone();
                    all.push(Item { row, from });
                }
            }
        }
        speak(win, &mut self.rows);
        let mut all = Vec::new();
        add(self.rows, String::new(), "", &mut all);
        all
    }

    #[cfg(test)]
    pub fn labels(&self) -> Vec<&str> {
        let rows = self.rows.iter().filter(|row| !row.separator);
        rows.map(|row| row.label.as_str()).collect()
    }

    pub fn show(self, win: &Window, id: u16) -> Result<u16> {
        let mut at = POINT::default();
        unsafe {
            if let Some(&target) = win.children.borrow().get(&id) {
                let mut r = RECT::default();
                GetWindowRect(target, &mut r)?;
                if win.surface != Surface::Bar {
                    return self.popup(win, Place::Below(r));
                }
                at.x = (r.left + r.right) / 2;
            } else {
                GetCursorPos(&mut at)?;
            }
            let mut bar = RECT::default();
            GetWindowRect(win.handle, &mut bar)?;
            at.y = bar.top - win.px(12);
        }
        self.popup(win, Place::Above(at))
    }

    /// Below a place of the screen.
    pub fn below(self, win: &Window, place: RECT) -> Result<u16> {
        self.popup(win, Place::Below(place))
    }

    /// Over a button that is near the bottom of the window.
    pub fn over(self, win: &Window, id: u16) -> Result<u16> {
        let mut r = RECT::default();
        unsafe { GetWindowRect(win.child(id), &mut r)? };
        self.popup(win, Place::Over(r))
    }

    pub fn at(self, win: &Window, point: POINT) -> Result<u16> {
        self.popup(win, Place::At(point))
    }

    /// The rows of the menu with this title.
    #[cfg(test)]
    pub fn labels_of(&self, title: &str) -> Vec<&str> {
        let owner = self.rows.iter().find(|row| row.label == title);
        let rows = owner.into_iter().flat_map(|row| &row.sub);
        rows.filter(|row| !row.separator)
            .map(|row| row.label.as_str())
            .collect()
    }

    /// Every number that can be the answer.
    #[cfg(test)]
    pub fn ids(&self) -> Vec<usize> {
        fn add(rows: &[Row], ids: &mut Vec<usize>) {
            for row in rows {
                match (row.separator || row.head.is_some(), row.sub.is_empty()) {
                    (true, _) => {}
                    (_, true) => ids.push(row.id),
                    _ => add(&row.sub, ids),
                }
            }
        }
        let mut ids = Vec::new();
        add(&self.rows, &mut ids);
        ids
    }

    fn popup(mut self, win: &Window, place: Place) -> Result<u16> {
        if self.rows.is_empty() || cfg!(test) {
            return Ok(0);
        }
        win.finish_page();
        speak(win, &mut self.rows);
        // A button opens a short list of choices, unless it names an object.
        let choice = matches!(place, Place::Below(_)) && self.rows[0].head.is_none();
        let look = self.look.unwrap_or(match win.surface {
            Surface::Bar => &popup::BAR,
            _ if choice => &popup::CHOICE,
            Surface::Files => &popup::FILES,
            Surface::Manager => &popup::PROCESS,
            Surface::Start => &popup::START,
        });
        popup::show(win.handle, self.rows, place, look).map(|id| id as u16)
    }
}

/// What a screen reader says for every row.
fn speak(win: &Window, rows: &mut [Row]) {
    for row in rows {
        row.name = row.label.clone();
        if !row.sub.is_empty() {
            row.name.push_str(win.tr(", submenu", ", підменю"));
            speak(win, &mut row.sub);
        }
        let (on, off) = (win.tr(", on", ", увімкнено"), win.tr(", off", ", вимкнено"));
        row.flipped = format!("{}{}", row.name, if row.checked { off } else { on });
        if row.checked {
            row.name.push_str(on);
        } else if row.switch || row.flip.is_some() {
            row.name.push_str(off);
        }
        if !row.hint.is_empty() {
            row.name.push_str(", ");
            row.name.push_str(&row.hint);
        }
    }
}
