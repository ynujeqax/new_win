//! The page of the calendar with everything to be reminded of. One field takes
//! the words together with the time, and says below how it understands them.
use super::*;
use new_win::start::reminders::{self, Again, Moment, Reminder, Reminders};
use windows::Win32::UI::{Controls::EM_SETSEL, Input::KeyboardAndMouse::SetFocus};

pub(super) const BACK: u16 = FINAL_PART + 2;
pub const FIELD: u16 = BACK + 1;
pub(super) const ADD: u16 = BACK + 2;
const ROW: u16 = BACK + 3;
/// The rows of the whole list, and as many crosses.
const CROSS: u16 = ROW + MOST;
const MOST: u16 = 100;
pub(super) const LAST: u16 = CROSS + MOST - 1;

const WIDE: i32 = SIZE.0 - 24;
const PLACE: [i32; 4] = [12, 54, WIDE, size::FIELD];
const TOP: i32 = 150;
const STEP: i32 = 54;
const HIGH: i32 = 48;
const VISIBLE: usize = 5;

pub struct Notes {
    edit: HWND,
    words: String,
    /// The day that was chosen in the calendar, for words without a day.
    day: Date,
    /// The keyboard is in the field, and the field shows it.
    typing: bool,
    /// The one whose words are in the field to be changed.
    changes: Option<Reminder>,
    first: usize,
    wheel: i32,
}

/// What the bar has to do with the list.
pub enum Action {
    Add(Option<Reminder>, Reminder),
    Remove(Reminder),
}

impl Notes {
    pub fn open(win: &Window, panel: &flyout::Panel, day: Date, list: &Reminders) -> Result<Self> {
        let cue = win.tr("Call Ann at 10", "Подзвонити Олі о 10");
        let edit = panel.field(win, FIELD, PLACE, 10, cue)?;
        // The first one of that day is on top.
        let before = list.iter().filter(|one| one.at.day < day).count();
        Ok(Self {
            edit,
            words: String::new(),
            day,
            typing: true,
            changes: None,
            first: before,
            wheel: 0,
        })
    }

    pub fn close(self) {
        let _ = unsafe { DestroyWindow(self.edit) };
    }

    pub fn typing(&self) -> bool {
        self.typing
    }

    /// The field is no button of the panel, so it gets the keyboard here.
    pub fn take_keyboard(&self) {
        if !cfg!(test) {
            let _ = unsafe { SetFocus(Some(self.edit)) };
        }
    }

    /// Another text in the field, true if it is new.
    pub fn typed(&mut self) -> bool {
        let words = Window::content(self.edit);
        let new = words != self.words;
        self.typing |= new;
        self.words = words;
        new
    }

    /// An empty field, true if it was not.
    pub fn wipe(&mut self) -> bool {
        let used = !self.words.is_empty() || self.changes.is_some();
        self.changes = None;
        self.write("");
        used
    }

    fn write(&mut self, words: &str) {
        self.words = words.into();
        self.typing = true;
        let _ = unsafe { SetWindowTextW(self.edit, &HSTRING::from(words)) };
        let end = words.encode_utf16().count();
        let (from, to) = (WPARAM(end), LPARAM(end as isize));
        unsafe { SendMessageW(self.edit, EM_SETSEL, Some(from), Some(to)) };
    }

    fn asked(&self) -> Option<Reminder> {
        reminders::on_day(&self.words, Moment::now()?, self.day)
    }

    /// What a button of the page asks for. None after a change of the page itself.
    pub fn click(&mut self, win: &Window, id: u16, list: &Reminders) -> Option<Action> {
        if id == ADD || id == FIELD {
            self.typing = true;
            let asked = self.asked().filter(|_| !self.words.trim().is_empty())?;
            return Some(Action::Add(self.changes.clone(), asked));
        }
        let at = |first| list.iter().nth(usize::from(id.checked_sub(first)?));
        if id >= CROSS {
            return at(CROSS).cloned().map(Action::Remove);
        }
        let one = at(ROW)?.clone();
        let (year, month, day) = one.at.day.ymd();
        let when = match (one.again, Moment::now()) {
            (Again::Never, _) | (_, None) => {
                format!("{day}.{month:02}.{year} {}", one.at.typed())
            }
            (_, Some(now)) => {
                let (said, typed) = (one.at.clock(), one.at.typed());
                one.written(now, win.uk()).replace(&said, &typed)
            }
        };
        self.write(format!("{when} {}", one.text).trim_end());
        self.changes = Some(one);
        None
    }

    pub fn scroll(&mut self, delta: i16, list: &Reminders) -> bool {
        self.wheel += i32::from(delta);
        let steps = self.wheel / 120;
        self.wheel %= 120;
        let last = list.iter().len().saturating_sub(VISIBLE) as i32;
        let to = (self.first as i32 - steps).clamp(0, last) as usize;
        std::mem::replace(&mut self.first, to) != to
    }

    /// The button with the keyboard, or `FIELD`.
    pub fn focused(&self, panel: &flyout::Panel) -> u16 {
        match self.typing {
            true => FIELD,
            false => panel.focused(),
        }
    }

    /// `focus` can be on a row that is gone.
    pub fn go(&mut self, focus: u16, list: &Reminders) -> u16 {
        let count = list.iter().len() as u16;
        self.typing = focus == FIELD || focus >= ROW && count == 0;
        if self.typing {
            return FIELD;
        }
        let (first, row) = match focus {
            CROSS.. => (CROSS, focus - CROSS),
            ROW.. => (ROW, focus - ROW),
            _ => return focus,
        };
        let row = row.min(count - 1);
        self.first = self
            .first
            .min(row.into())
            .max(usize::from(row + 1).saturating_sub(VISIBLE));
        first + row
    }

    /// Where a key goes to. None if it is not for the page.
    pub fn key(&self, key: VIRTUAL_KEY, shift: bool, focus: u16, list: &Reminders) -> Option<u16> {
        let count = list.iter().len() as u16;
        let row = match focus {
            CROSS.. => Some(focus - CROSS),
            ROW.. => Some(focus - ROW),
            _ => None,
        };
        let same = |row: u16| {
            if focus >= CROSS {
                CROSS + row
            } else {
                ROW + row
            }
        };
        Some(match key {
            VK_TAB => {
                let mut stops = vec![FIELD, ADD];
                if count > 0 {
                    let row = row.unwrap_or(self.first as u16);
                    stops.extend([ROW + row, CROSS + row]);
                }
                stops.push(BACK);
                let here = stops.iter().position(|&id| id == focus).unwrap_or(0);
                let step = if shift { stops.len() - 1 } else { 1 };
                stops[(here + step) % stops.len()]
            }
            VK_DOWN if count > 0 => row.map_or(ROW + self.first as u16, |row| same(row + 1)),
            VK_UP => match row {
                Some(row @ 1..) => same(row - 1),
                _ => FIELD,
            },
            _ => return None,
        })
    }

    pub fn row(focus: u16) -> Option<u16> {
        (ROW..CROSS).contains(&focus).then(|| focus - ROW + CROSS)
    }

    pub fn items(&mut self, win: &Window, list: &Reminders) -> Vec<Item> {
        let back = win.tr("Back to the days · Esc", "Назад до днів · Esc");
        let title = win.tr("Reminders", "Нагадування");
        let mut v = vec![
            Item::label([8, 12, 32, 32], Style::Glyph(17), "\u{e76b}").button(BACK, back),
            Item::label([47, 17, 280, 22], Style::Heading, title),
            Item::label(PLACE, Style::Search(self.typing), "\u{ea8f}"),
        ];
        let add = match self.changes {
            Some(_) => win.tr("Save", "Зберегти"),
            None => win.tr("Add", "Додати"),
        };
        let wide = super::super::options::cell_width(add) + 12;
        let y = PLACE[1] + PLACE[3] + size::FRAMES;
        let place = [SIZE.0 - 12 - wide, y, wide, 30];
        v.push(Item::label(place, Style::Push(false), add).button(ADD, add));
        let now = Moment::now();
        let when = match (self.asked(), now) {
            (Some(one), Some(now)) => one.written(now, win.uk()),
            _ => win.tr("This time is over", "Цей час уже минув").into(),
        };
        v.push(Item::label(
            [20, y + 6, place[0] - 32, 18],
            Style::Muted,
            when,
        ));
        v.push(Item::label([20, TOP - 11, 320, 1], Style::Rule, ""));
        let count = list.iter().len();
        self.first = self.first.min(count.saturating_sub(VISIBLE));
        for (n, one) in list.iter().enumerate().skip(self.first).take(VISIBLE) {
            let y = TOP + STEP * (n - self.first) as i32;
            let name = match one.text.is_empty() {
                true => win.tr("Reminder", "Нагадування"),
                false => &one.text,
            };
            let when = now.map_or(String::new(), |now| one.written(now, win.uk()));
            let remove = format!("{} · {name}", win.tr("Remove", "Прибрати"));
            let change = win.tr("Change", "Змінити");
            let place = [12, y, WIDE - 40, HIGH];
            let mut row = Item::label(place, Style::Device("\u{ea8f}"), name)
                .button(ROW + n as u16, format!("{name}, {when} · {change}"));
            row.detail = when;
            v.push(row);
            let place = [SIZE.0 - 44, y + 8, 32, 32];
            let cross = Item::label(place, Style::Tool(14), "\u{e711}");
            v.push(cross.button(CROSS + n as u16, remove));
        }
        if count == 0 {
            let typed = |minute| {
                Moment {
                    day: self.day,
                    minute,
                }
                .typed()
            };
            let lines = [
                win.tr("Nothing to be reminded of", "Поки що нагадувань немає"),
                win.tr(
                    "Write what and when, for example:",
                    "Напишіть, що й коли, наприклад:",
                ),
                win.tr("tea in 20 min", "чай через 20 хв"),
                &format!(
                    "{} {}",
                    win.tr("meeting on Friday at", "зустріч у п’ятницю о"),
                    typed(870)
                ),
                win.tr("Ann’s birthday 5 May", "день народження Олі 5 травня"),
                &format!(
                    "{} {}",
                    win.tr("a walk every day at", "прогулянка щодня о"),
                    typed(1080)
                ),
            ];
            let mut y = TOP + 2;
            for (n, text) in lines.into_iter().enumerate() {
                let style = if n == 0 { Style::Notice } else { Style::Muted };
                v.push(Item::label([20, y, 320, 20], style, text));
                y += if n == 0 { 26 } else { 22 };
            }
        }
        if count > VISIBLE {
            let track = STEP * VISIBLE as i32 - (STEP - HIGH);
            let part = |n: usize| track * n as i32 / count as i32;
            let bar = [SIZE.0 - 7, TOP + part(self.first), 3, part(VISIBLE)];
            v.push(Item::label(bar, Style::Thumb, ""));
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(bar: &mut Bar, win: &Window, words: &str) -> Result<()> {
        let Some(Overlay::Calendar(view)) = &bar.overlay else {
            panic!("no calendar")
        };
        let edit = view.notes.as_ref().unwrap().edit;
        unsafe { SetWindowTextW(edit, &HSTRING::from(words)) }?;
        bar.event(win, Event::Change(FIELD))
    }

    fn focused(bar: &Bar) -> u16 {
        match &bar.overlay {
            Some(Overlay::Calendar(view)) => view.focused(),
            _ => 0,
        }
    }

    fn texts(bar: &Bar) -> Vec<&str> {
        let list = bar.reminders.list.iter();
        list.map(|one| one.text.as_str()).collect()
    }

    #[test]
    fn reminders_are_added_changed_and_removed_with_the_keyboard() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        bar.layout(&win);
        bar.click(&win, CLOCK)?;
        assert!(bar.key(&win, VK_RIGHT, 0));
        bar.click(&win, NOTES)?;
        assert_eq!(focused(&bar), FIELD);
        // Nothing is added without words.
        assert!(bar.key(&win, VK_RETURN, FIELD));
        assert!(bar.reminders.list.is_empty());
        for words in ["10:30 dentist", "in 3 days call Ann"] {
            write(&mut bar, &win, words)?;
            // A space belongs to the field.
            assert!(!bar.key(&win, VK_SPACE, FIELD));
            assert!(bar.key(&win, VK_RETURN, FIELD));
        }
        assert_eq!(texts(&bar), ["Dentist", "Call Ann"]);
        let today = Moment::now().unwrap().day;
        let first = bar.reminders.list.iter().next().unwrap().at;
        // The day that was chosen before.
        assert_eq!((first.day, first.minute), (today.by(1).unwrap(), 630));
        // Down to the second row, whose words come back into the field.
        assert!(bar.key(&win, VK_DOWN, FIELD) && bar.key(&win, VK_DOWN, ROW));
        assert_eq!(focused(&bar), ROW + 1);
        assert!(bar.key(&win, VK_RETURN, ROW + 1));
        write(&mut bar, &win, "tomorrow at 9 call Kate")?;
        assert!(bar.key(&win, VK_RETURN, FIELD));
        assert_eq!(texts(&bar), ["Call Kate", "Dentist"]);
        // The crosses are beside the rows.
        assert!(bar.key(&win, VK_DOWN, FIELD) && bar.key(&win, VK_DELETE, ROW));
        assert_eq!((texts(&bar), focused(&bar)), (vec!["Dentist"], CROSS));
        assert!(bar.key(&win, VK_SPACE, CROSS));
        assert_eq!(
            (bar.reminders.list.is_empty(), focused(&bar)),
            (true, FIELD)
        );
        // Escape empties the field, then goes back to the days, then closes.
        write(&mut bar, &win, "tea")?;
        for open in [true, true, false] {
            assert!(bar.key(&win, VK_ESCAPE, FIELD));
            assert_eq!(bar.panel().is_some(), open);
        }
        Ok(())
    }

    #[test]
    fn a_long_list_is_scrolled_and_its_days_are_marked() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        bar.layout(&win);
        let today = Moment::now().unwrap().day;
        for n in 1..=8 {
            bar.reminders.list.add(Reminder {
                at: Moment {
                    day: today.by(n).unwrap(),
                    minute: 600,
                },
                again: Again::Never,
                text: n.to_string(),
            });
        }
        bar.click(&win, CLOCK)?;
        bar.click(&win, NOTES)?;
        let hwnd = bar.panel().unwrap().hwnd;
        let shows = |bar: &Bar, n| bar.panel().unwrap().contains(ROW + n);
        assert!(shows(&bar, 0) && shows(&bar, 4) && !shows(&bar, 5));
        bar.event(&win, Event::Scroll(hwnd, -240))?;
        assert!(!shows(&bar, 1) && shows(&bar, 6));
        assert!(bar.key(&win, VK_UP, ROW + 2));
        bar.click(&win, BACK)?;
        assert!(bar.panel().unwrap().contains(NOTES));
        Ok(())
    }
}
