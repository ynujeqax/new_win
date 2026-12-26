use super::{
    flyout::{self, Item, Style},
    *,
};
use crate::theme::size;
use new_win::{
    native::clock,
    taskbar::calendar::{Calendar, Date},
};

const PREV: u16 = flyout::FIRST_ID;
const NEXT: u16 = PREV + 1;
const TODAY: u16 = PREV + 2;
const DAY: u16 = PREV + 3;
const FINAL_DAY: u16 = DAY + 41;

fn items(win: &Window, c: &Calendar) -> Vec<Item> {
    let uk = win.uk();
    let mut v = Vec::with_capacity(57);
    v.push(Item::label(
        [20, 17, 253, 22],
        Style::Heading,
        clock::month(c.selected, uk),
    ));
    for (id, x, mark, name, delta) in [
        (
            PREV,
            286,
            "\u{e76b}",
            win.tr("Previous month", "Попередній місяць"),
            -1,
        ),
        (
            NEXT,
            316,
            "\u{e76c}",
            win.tr("Next month", "Наступний місяць"),
            1,
        ),
    ] {
        if c.selected.month_by(delta).is_some() {
            // Their grounds are 26 wide, so 4 is between them.
            v.push(Item::label([x, 13, 30, 30], Style::Glyph(15), mark).button(id, name));
        }
    }
    for i in 0..7 {
        v.push(Item::label(
            [20 + 46 * i32::from(i), 67, 44, 18],
            Style::Weekday,
            clock::weekday(uk, (c.week_start() + i) % 7),
        ));
    }
    // Six weeks share the place of five. A taller panel would grow upwards and
    // take the arrows away from the pointer.
    let weeks = i32::from(c.weeks());
    for i in 0..c.weeks() * 7 {
        let Some(date) = c.cell(i) else { continue };
        let current = date == c.today;
        let selected = date == c.selected;
        let adjacent = date.ymd().1 != c.selected.ymd().1;
        let mut name = clock::long_date(date, uk);
        if current {
            name.push_str(win.tr(", today", ", сьогодні"))
        }
        if selected {
            name.push_str(win.tr(", selected", ", вибрано"))
        }
        let bounds = [
            21 + 46 * i32::from(i % 7),
            95 + 215 * i32::from(i / 7) / weeks,
            46 - size::APART,
            215 / weeks - size::APART,
        ];
        v.push(
            Item::label(
                bounds,
                Style::Day {
                    current,
                    selected,
                    adjacent,
                },
                date.ymd().2.to_string(),
            )
            .button(DAY + i, name),
        );
    }
    v.push(Item::label([20, 321, 320, 1], Style::Rule, ""));
    v.push(Item::label(
        [20, 332, 240, 20],
        Style::Text,
        clock::long_date(c.selected, uk),
    ));
    v.push(Item::label([20, 353, 240, 18], Style::Muted, about(win, c)));
    if c.selected != c.today {
        let today = win.tr("Today", "Сьогодні");
        v.push(Item::label([269, 336, 72, 32], Style::Link, today).button(TODAY, today));
    }
    v
}

/// How far the chosen day is, and its week where weeks begin on Monday.
fn about(win: &Window, c: &Calendar) -> String {
    let days = c.today.until(c.selected);
    let count = u64::from(days.unsigned_abs());
    let noun = win.noun(count, ["day", "days"], ["день", "дні", "днів"]);
    let mut text = match (days, win.uk()) {
        (0, _) => win.tr("Today", "Сьогодні").to_owned(),
        (1, _) => win.tr("Tomorrow", "Завтра").to_owned(),
        (-1, _) => win.tr("Yesterday", "Учора").to_owned(),
        (1.., true) => format!("Через {count} {noun}"),
        (_, true) => format!("{count} {noun} тому"),
        (1.., false) => format!("In {count} {noun}"),
        (_, false) => format!("{count} {noun} ago"),
    };
    if c.week_start() == 0 {
        let week = win.tr("week", "тиждень");
        text += &format!(" · {week} {}", c.selected.week());
    }
    text
}

pub struct View {
    pub panel: flyout::Panel,
    state: Calendar,
    wheel: i32,
}

impl View {
    fn selected(&self) -> u16 {
        DAY + self.state.slot(self.state.selected)
    }
    pub fn render(&mut self, win: &Window, focus: u16, keyboard: bool) -> Result<()> {
        let v = items(win, &self.state);
        let focus = if matches!(focus, PREV | NEXT | TODAY) && self.available(focus) {
            focus
        } else {
            self.selected()
        };
        self.panel.update(win, (360, 386), v, focus, keyboard)
    }
    fn available(&self, id: u16) -> bool {
        match id {
            PREV => self.state.selected.month_by(-1).is_some(),
            NEXT => self.state.selected.month_by(1).is_some(),
            TODAY => self.state.selected != self.state.today,
            _ => true,
        }
    }
    pub fn midnight(&mut self, win: &Window, day: Date) -> Result<()> {
        if day != self.state.today {
            self.state.update(day);
            self.render(win, self.panel.focused(), false)?;
        }
        Ok(())
    }
    /// The wheel turns the months.
    pub fn scroll(&mut self, win: &Window, delta: i16) -> Result<()> {
        self.wheel += i32::from(delta);
        let steps = self.wheel / 120;
        self.wheel %= 120;
        let id = if steps > 0 { PREV } else { NEXT };
        if steps != 0 && self.available(id) {
            self.state.page(-steps as i16);
            self.render(win, self.selected(), false)?;
        }
        Ok(())
    }
    pub fn click(&mut self, win: &Window, id: u16, keyboard: bool) -> Result<()> {
        match id {
            PREV => self.state.page(-1),
            NEXT => self.state.page(1),
            TODAY => self.state.reset(),
            DAY..=FINAL_DAY => self.state.choose(self.state.cell(id - DAY)),
            _ => return Ok(()),
        }
        self.render(win, id, keyboard)
    }
    pub fn key(&mut self, win: &Window, key: VIRTUAL_KEY, shift: bool) -> Result<bool> {
        let selected = self.state.selected;
        let col = self.state.column(selected) as i16;
        let jump = match key {
            VK_TAB => {
                let mut order = vec![PREV, NEXT, self.selected(), TODAY];
                order.retain(|id| self.available(*id));
                self.panel.tab(win, &order, shift);
                return Ok(true);
            }
            VK_RETURN | VK_SPACE => {
                self.click(win, self.panel.focused(), true)?;
                return Ok(true);
            }
            VK_PRIOR | VK_NEXT => {
                self.state.page(if key == VK_PRIOR { -1 } else { 1 });
                self.render(win, self.selected(), true)?;
                return Ok(true);
            }
            VK_LEFT => -1,
            VK_RIGHT => 1,
            VK_UP => -7,
            VK_DOWN => 7,
            VK_HOME => -col,
            VK_END => 6 - col,
            _ => return Ok(false),
        };
        self.state.choose(selected.by(jump));
        self.render(win, self.selected(), true)?;
        Ok(true)
    }
}

impl Bar {
    pub(super) fn clock_panel(&mut self, win: &Window) -> Result<()> {
        self.status.refresh(win);
        let Some(today) = self.status.today else {
            self.command_error(win);
            return Ok(());
        };
        let from = [CLOCK, STATUS, REST]
            .into_iter()
            .find(|&id| self.layout.slots.iter().any(|s| status::id(s.role) == id))
            .unwrap_or(CLOCK);
        let panel = flyout::Panel::new(win, from, win.tr("Calendar", "Календар"))?;
        let mut view = View {
            panel,
            state: Calendar::new(today, clock::week_start()),
            wheel: 0,
        };
        view.render(win, view.selected(), false)?;
        self.overlay = Some(Overlay::Calendar(view));
        self.mark_panel(win, from);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn day(m: u16, d: u16) -> Date {
        Date::new(2026, m, d).unwrap()
    }
    fn rect(handle: HWND) -> RECT {
        let mut r = RECT::default();
        unsafe { GetWindowRect(handle, &mut r) }.unwrap();
        r
    }
    #[test]
    fn hidden_native_calendar_tracks_focus_and_anchors_the_extra_week() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        let p = |u| win.px(u);
        // A test window is never shown or raised.
        unsafe {
            SetWindowPos(
                win.handle,
                None,
                0,
                p(1392),
                p(2560),
                p(48),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
        }
        win.bounds.set(RECT {
            left: 0,
            top: 0,
            right: p(2560),
            bottom: p(1440),
        });
        bar.layout(&win);
        bar.click(&win, CLOCK)?;
        let Some(Overlay::Calendar(view)) = &mut bar.overlay else {
            panic!()
        };
        assert!(!unsafe { IsWindowVisible(view.panel.hwnd) }.as_bool());
        view.state = Calendar::new(day(12, 20), 0);
        view.render(&win, 0, false)?;
        let hwnd = view.panel.hwnd;
        let r = rect(hwnd);
        assert_eq!(r.right - r.left, p(360));
        assert_eq!(r.bottom - r.top, p(386));
        assert_eq!(r.right, p(2560) - p(12));
        assert_eq!(r.bottom, p(1392) - p(12));
        assert_eq!(view.panel.focused(), DAY + 20);
        assert!(view.key(&win, VK_TAB, true)?);
        assert_eq!(view.panel.focused(), NEXT);
        assert!(view.key(&win, VK_TAB, false)?);
        assert_eq!(view.panel.focused(), DAY + 20);
        let cell = rect(unsafe { GetDlgItem(Some(hwnd), i32::from(DAY + 20)) }?);
        assert_eq!(cell.left - r.left, p(297));
        assert_eq!(cell.top - r.top, p(181));
        assert_eq!(cell.bottom - r.top, p(220));
        assert_eq!(cell.right - r.left, p(339));
        view.click(&win, DAY, false)?;
        assert_eq!(view.state.selected, day(11, 30));
        // The sixth week leaves the panel and its arrows where they are.
        assert_eq!(rect(hwnd), r);
        let cell = |i| rect(unsafe { GetDlgItem(Some(hwnd), i32::from(DAY + i)) }.unwrap());
        assert!((0..35).all(|i| cell(i).bottom <= cell(i + 7).top));
        assert!(cell(41).bottom <= r.top + p(321));
        view.key(&win, VK_NEXT, false)?;
        assert_eq!(view.state.selected, day(12, 30));
        view.key(&win, VK_HOME, false)?;
        assert_eq!(view.state.selected, day(12, 28));
        view.key(&win, VK_END, false)?;
        assert_eq!(view.state.selected, Date::new(2027, 1, 3).unwrap());
        view.key(&win, VK_LEFT, false)?;
        view.key(&win, VK_UP, false)?;
        assert_eq!(view.state.selected, day(12, 26));
        view.midnight(&win, day(12, 21))?;
        assert_eq!(view.state.selected, day(12, 26));
        assert!(view.available(TODAY));
        view.scroll(&win, -60)?;
        view.scroll(&win, -60)?;
        assert_eq!(view.state.selected, Date::new(2027, 1, 26).unwrap());
        view.click(&win, TODAY, false)?;
        assert_eq!(view.state.selected, day(12, 21));
        assert!(!view.available(TODAY));
        assert!(bar.key(&win, VK_ESCAPE, DAY));
        assert!(bar.panel().is_none());
        assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
        bar.click(&win, CLOCK)?;
        let Some(Overlay::Calendar(view)) = &bar.overlay else {
            panic!()
        };
        assert_eq!(view.state.selected, clock::local(win.uk()).unwrap().today);
        bar.event(&win, Event::Dismiss(hwnd))?;
        assert!(bar.panel().is_some());
        bar.click(&win, CLOCK)?;
        assert!(bar.panel().is_none());

        bar.click(&win, CLOCK)?;
        bar.event(&win, Event::Dismiss(win.handle))?;
        assert!(bar.panel().is_none());

        // A press takes the foreground from the panel before the click comes.
        bar.click(&win, CLOCK)?;
        let hwnd = bar.panel().unwrap().hwnd;
        bar.pointer(&win, CLOCK, WM_LBUTTONDOWN);
        bar.event(&win, Event::Dismiss(hwnd))?;
        bar.click(&win, CLOCK)?;
        assert!(bar.panel().is_none());
        bar.pointer(&win, CLOCK, WM_LBUTTONDOWN);
        bar.click(&win, CLOCK)?;
        assert!(bar.panel().is_some());
        Ok(())
    }
}
