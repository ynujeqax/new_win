use super::{
    flyout::{self, Item, Style},
    *,
};
use crate::{theme::size, workspace::controls};
use new_win::{
    native::clock,
    taskbar::calendar::{Calendar, Date, WEEKS},
};

const PREV: u16 = flyout::FIRST_ID;
const NEXT: u16 = PREV + 1;
const TODAY: u16 = PREV + 2;
const DAY: u16 = PREV + 3;
const FINAL_DAY: u16 = DAY + WEEKS * 7 - 1;
const HEAD: u16 = FINAL_DAY + 1;
pub(super) const TIMERS: u16 = HEAD + 1;
/// The months of a year, or as many years.
const PART: u16 = TIMERS + 1;
const PARTS: u16 = 12;
const FINAL_PART: u16 = PART + PARTS - 1;
/// They fill the place of the days: the first one, the steps and the columns.
const CORNER: [i32; 2] = [20, 67];
const APART: [i32; 2] = [108, 73];
const ACROSS: u16 = 3;

/// The first day, and from one day to the next. The place of a day is the same
/// in every month, and so are the panel and its arrows under the pointer.
const FIRST: [i32; 2] = [21, 95];
const STEP: [i32; 2] = [46, 43];
/// The line below the days.
const LINE: i32 = FIRST[1] + STEP[1] * WEEKS as i32 + 11;
const SIZE: (i32, i32) = (360, LINE + 65);

/// A click on the heading goes from the days to the months and the years.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Days,
    Months,
    Years,
}

impl Page {
    /// How many months an arrow goes.
    fn step(self) -> i16 {
        match self {
            Self::Days => 1,
            Self::Months => 12,
            Self::Years => 12 * PARTS as i16,
        }
    }

    fn arrows(self, win: &Window) -> [&'static str; 2] {
        match self {
            Self::Days => [
                win.tr("Previous month", "Попередній місяць"),
                win.tr("Next month", "Наступний місяць"),
            ],
            Self::Months => [
                win.tr("Previous year", "Попередній рік"),
                win.tr("Next year", "Наступний рік"),
            ],
            Self::Years => [
                win.tr("Earlier years", "Раніші роки"),
                win.tr("Later years", "Пізніші роки"),
            ],
        }
    }

    /// The month or the year in one of the twelve places.
    fn part(self, c: &Calendar, n: u16) -> Option<Date> {
        let (year, month, _) = c.selected.ymd();
        match self {
            Self::Days => None,
            Self::Months => Date::new(year, n + 1, 1),
            Self::Years => Date::new(year - year % PARTS + n, month, 1),
        }
    }
}

/// Before the days: where the time is and the way to another one.
fn head(win: &Window, c: &Calendar, page: Page) -> Vec<Item> {
    let year = c.selected.ymd().0;
    let (title, wider) = match page {
        Page::Days => (
            clock::month(c.selected, win.uk()),
            win.tr("Choose a month", "Вибрати місяць"),
        ),
        Page::Months => (year.to_string(), win.tr("Choose a year", "Вибрати рік")),
        Page::Years => {
            let first = year - year % PARTS;
            let back = win.tr("Back to the days", "Назад до днів");
            (format!("{first} – {}", first + PARTS - 1), back)
        }
    };
    let wide = controls::themed(|t, dpi, _| {
        let wide = crate::ink::measure(t.heading, &title).map_or(180, |(w, _)| w);
        (wide * 96 + dpi as i32 - 1) / dpi as i32
    }) + 36;
    let mut v = Vec::with_capacity(60);
    let head = Item::label(
        [12, 13, wide, 30],
        Style::Title(page == Page::Years),
        &title,
    );
    v.push(head.button(HEAD, format!("{title} · {wider}")));
    let marks = [(PREV, 286, "\u{e76b}", -1), (NEXT, 316, "\u{e76c}", 1)];
    for ((id, x, mark, way), name) in marks.into_iter().zip(page.arrows(win)) {
        if c.selected.month_by(way * page.step()).is_some() {
            // Their grounds are 26 wide, so 4 is between them.
            v.push(Item::label([x, 13, 30, 30], Style::Glyph(15), mark).button(id, name));
        }
    }
    v
}

/// The twelve months or years.
fn parts(win: &Window, c: &Calendar, page: Page) -> impl Iterator<Item = Item> {
    let same = move |a: Date, b: Date| {
        let ((ay, am, _), (by, bm, _)) = (a.ymd(), b.ymd());
        ay == by && (am == bm || page == Page::Years)
    };
    (0..PARTS).filter_map(move |n| {
        let date = page.part(c, n)?;
        let name = match page {
            Page::Years => date.ymd().0.to_string(),
            _ => clock::month_name(date, win.uk()),
        };
        let (column, row) = (i32::from(n % ACROSS), i32::from(n / ACROSS));
        let place = [
            CORNER[0] + APART[0] * column,
            CORNER[1] + APART[1] * row,
            APART[0] - size::APART,
            APART[1] - size::APART,
        ];
        let style = Style::Period {
            current: same(date, c.today),
            selected: same(date, c.selected),
        };
        Some(Item::label(place, style, &name).button(PART + n, name))
    })
}

fn items(win: &Window, c: &Calendar, page: Page) -> Vec<Item> {
    let mut v = head(win, c, page);
    match page {
        Page::Days => v.extend(days(win, c)),
        _ => v.extend(parts(win, c, page)),
    }
    v.extend(foot(win, c));
    v
}

fn days(win: &Window, c: &Calendar) -> Vec<Item> {
    let uk = win.uk();
    let mut v = Vec::with_capacity(49);
    for i in 0..7 {
        v.push(Item::label(
            [20 + STEP[0] * i32::from(i), 67, 44, 18],
            Style::Weekday,
            clock::weekday(uk, (c.week_start() + i) % 7),
        ));
    }
    for i in 0..WEEKS * 7 {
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
            FIRST[0] + STEP[0] * i32::from(i % 7),
            FIRST[1] + STEP[1] * i32::from(i / 7),
            STEP[0] - size::APART,
            STEP[1] - size::APART,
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
    v
}

/// The chosen day in words, the way back to today and the timers.
fn foot(win: &Window, c: &Calendar) -> Vec<Item> {
    let mut v = vec![
        Item::label([20, LINE, 320, 1], Style::Rule, ""),
        Item::label(
            [20, LINE + 11, 208, 20],
            Style::Text,
            clock::long_date(c.selected, win.uk()),
        ),
        Item::label([20, LINE + 32, 208, 18], Style::Muted, about(win, c)),
    ];
    if c.selected != c.today {
        let today = win.tr("Today", "Сьогодні");
        v.push(Item::label([232, LINE + 15, 72, 32], Style::Link, today).button(TODAY, today));
    }
    let timers = win.tr("Timers", "Таймери");
    let place = [310, LINE + 15, 32, 32];
    v.push(Item::label(place, Style::Tool(17), "\u{e916}").button(TIMERS, timers));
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
    page: Page,
    /// The page that the panel shows now, by the name above it.
    shown: String,
    wheel: i32,
}

impl View {
    fn selected(&self) -> u16 {
        let (year, month, _) = self.state.selected.ymd();
        match self.page {
            Page::Days => DAY + self.state.slot(self.state.selected),
            Page::Months => PART + month - 1,
            Page::Years => PART + year % PARTS,
        }
    }
    pub fn render(&mut self, win: &Window, focus: u16, keyboard: bool) -> Result<()> {
        let v = items(win, &self.state, self.page);
        if self.shown != v[0].label {
            self.shown.clone_from(&v[0].label);
            self.panel.turns = true;
        }
        let own = matches!(focus, PREV | NEXT | TODAY | HEAD | TIMERS);
        let focus = if own && self.available(focus) {
            focus
        } else {
            self.selected()
        };
        self.panel.update(win, SIZE, v, focus, keyboard)
    }
    fn available(&self, id: u16) -> bool {
        match id {
            PREV => self.month_by(-1).is_some(),
            NEXT => self.month_by(1).is_some(),
            TODAY => self.state.selected != self.state.today,
            _ => true,
        }
    }
    fn month_by(&self, way: i16) -> Option<Date> {
        self.state.selected.month_by(way * self.page.step())
    }
    pub fn midnight(&mut self, win: &Window, day: Date) -> Result<()> {
        if day != self.state.today {
            self.state.update(day);
            self.render(win, self.panel.focused(), false)?;
        }
        Ok(())
    }
    /// The wheel turns the months, or what the page shows.
    pub fn scroll(&mut self, win: &Window, delta: i16) -> Result<()> {
        self.wheel += i32::from(delta);
        let steps = self.wheel / 120;
        self.wheel %= 120;
        let id = if steps > 0 { PREV } else { NEXT };
        if steps != 0 && self.available(id) {
            self.state.page(-steps as i16 * self.page.step());
            self.render(win, self.selected(), false)?;
        }
        Ok(())
    }
    /// Back to the days, true if they were not there.
    pub fn back(&mut self, win: &Window) -> Result<bool> {
        let before = std::mem::replace(&mut self.page, Page::Days);
        if before != Page::Days {
            self.render(win, self.selected(), self.panel.keyboard())?;
        }
        Ok(before != Page::Days)
    }
    pub fn click(&mut self, win: &Window, id: u16, keyboard: bool) -> Result<()> {
        match id {
            PREV => self.state.page(-self.page.step()),
            NEXT => self.state.page(self.page.step()),
            TODAY => {
                self.page = Page::Days;
                self.state.reset()
            }
            HEAD => {
                self.page = match self.page {
                    Page::Days => Page::Months,
                    Page::Months => Page::Years,
                    Page::Years => Page::Days,
                }
            }
            PART..=FINAL_PART => {
                let Some(date) = self.page.part(&self.state, id - PART) else {
                    return Ok(());
                };
                self.state.turn(date.ymd().0, date.ymd().1);
                self.page = match self.page {
                    Page::Years => Page::Months,
                    _ => Page::Days,
                };
                return self.render(win, self.selected(), keyboard);
            }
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
                let mut order = vec![HEAD, PREV, NEXT, self.selected(), TODAY, TIMERS];
                order.retain(|id| self.available(*id));
                self.panel.tab(win, &order, shift);
                return Ok(true);
            }
            VK_RETURN | VK_SPACE => {
                self.click(win, self.panel.focused(), true)?;
                return Ok(true);
            }
            VK_PRIOR | VK_NEXT => {
                let way = if key == VK_PRIOR { -1 } else { 1 };
                self.state.page(way * self.page.step());
                self.render(win, self.selected(), true)?;
                return Ok(true);
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN if self.page != Page::Days => {
                let one = if self.page == Page::Months { 1 } else { 12 };
                self.state.page(match key {
                    VK_LEFT => -one,
                    VK_RIGHT => one,
                    VK_UP => -one * ACROSS as i16,
                    _ => one * ACROSS as i16,
                });
                self.render(win, self.selected(), true)?;
                return Ok(true);
            }
            _ if self.page != Page::Days => return Ok(false),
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
            page: Page::Days,
            shown: String::new(),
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
    fn hidden_native_calendar_tracks_focus_and_keeps_its_places() -> Result<()> {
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
        assert_eq!(r.bottom - r.top, p(429));
        assert_eq!(r.right, p(2560) - p(12));
        assert_eq!(r.bottom, p(1392) - p(12));
        assert_eq!(view.panel.focused(), DAY + 20);
        // Each month has its place, and a click goes back to its days.
        view.click(&win, HEAD, false)?;
        assert_eq!((view.page, view.panel.focused()), (Page::Months, HEAD));
        assert!(view.key(&win, VK_UP, false)?);
        assert_eq!(view.state.selected, day(9, 20));
        view.click(&win, HEAD, false)?;
        assert_eq!((view.page, view.panel.focused()), (Page::Years, HEAD));
        view.click(&win, NEXT, false)?;
        assert_eq!(view.state.selected, Date::new(2038, 9, 20).unwrap());
        view.click(&win, PREV, false)?;
        view.click(&win, PART + 11, false)?;
        assert_eq!(view.page, Page::Months);
        view.click(&win, PART + 1, false)?;
        assert_eq!(view.state.selected, Date::new(2027, 2, 20).unwrap());
        assert_eq!((view.page, rect(hwnd)), (Page::Days, r));
        view.click(&win, HEAD, false)?;
        assert!(view.back(&win)? && !view.back(&win)?);
        view.state = Calendar::new(day(12, 20), 0);
        view.render(&win, 0, false)?;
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
        assert_eq!(rect(hwnd), r);
        // Months of six, four and five weeks have the same places.
        let places = || {
            let ids = (DAY..=FINAL_DAY).chain([PREV, NEXT]);
            let place = |id| rect(unsafe { GetDlgItem(Some(hwnd), i32::from(id)) }.unwrap());
            ids.map(place).collect::<Vec<_>>()
        };
        let before = places();
        let state = std::mem::replace(&mut view.state, Calendar::new(day(12, 20), 0));
        for (year, month) in [(2027, 1), (2027, 2), (2028, 11), (2026, 8)] {
            // Today, another day beside it, and one of the next month.
            view.state.choose(Date::new(year, month, 27));
            view.render(&win, 0, true)?;
            assert_eq!(
                (rect(hwnd), places()),
                (r, before.clone()),
                "{year}-{month}"
            );
        }
        view.state = state;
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
