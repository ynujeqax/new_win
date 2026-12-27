//! Gregorian date navigation has no authority to change the system clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    year: u16,
    month: u16,
    day: u16,
}

fn days(year: u16, month: u16) -> u16 {
    match month {
        2 if year.is_multiple_of(400) || year.is_multiple_of(4) && !year.is_multiple_of(100) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl Date {
    pub fn new(year: u16, month: u16, day: u16) -> Option<Self> {
        ((1601..=9999).contains(&year)
            && (1..=12).contains(&month)
            && (1..=days(year, month)).contains(&day))
        .then_some(Self { year, month, day })
    }

    pub fn ymd(self) -> (u16, u16, u16) {
        (self.year, self.month, self.day)
    }

    /// Days since the first of January, which is zero.
    fn of_year(self) -> u16 {
        let before: u16 = (1..self.month).map(|m| days(self.year, m)).sum();
        before + self.day - 1
    }

    /// Days since the first of January of the year 1, a Monday.
    fn number(self) -> u32 {
        let y = u32::from(self.year) - 1;
        y * 365 + y / 4 - y / 100 + y / 400 + u32::from(self.of_year())
    }

    /// Monday is zero, as in LOCALE_IFIRSTDAYOFWEEK.
    pub fn weekday(self) -> u16 {
        (self.number() % 7) as u16
    }

    /// Days from this date to another one, negative for an earlier one.
    pub fn until(self, other: Self) -> i32 {
        other.number() as i32 - self.number() as i32
    }

    /// The number of the week by ISO 8601: it begins on Monday, and the first
    /// one of a year is the one with its first Thursday.
    pub fn week(self) -> u16 {
        let thursday = self.by(3 - self.weekday() as i16).unwrap_or(self);
        thursday.of_year() / 7 + 1
    }

    pub fn month_by(self, n: i16) -> Option<Self> {
        let at = i32::from(self.year) * 12 + i32::from(self.month) - 1 + i32::from(n);
        let y = u16::try_from(at.div_euclid(12)).ok()?;
        let m = 1 + at.rem_euclid(12) as u16;
        Self::new(y, m, self.day.min(days(y, m)))
    }

    pub fn by(self, n: i16) -> Option<Self> {
        let mut start = Self { day: 1, ..self };
        let mut index = i32::from(self.day) - 1 + i32::from(n);
        while index < 0 {
            start = start.month_by(-1)?;
            index += i32::from(days(start.year, start.month));
        }
        loop {
            let max = i32::from(days(start.year, start.month));
            if index < max {
                return Some(Self {
                    day: (index + 1) as u16,
                    ..start
                });
            }
            index -= max;
            start = start.month_by(1)?;
        }
    }
}

/// So many are always shown. A month needs four to six, the days of the next one
/// fill the rest.
pub const WEEKS: u16 = 6;

pub struct Calendar {
    pub today: Date,
    pub selected: Date,
    week_start: u16,
    preferred_day: Option<u16>,
}

impl Calendar {
    pub fn new(today: Date, start: u16) -> Self {
        Self {
            today,
            selected: today,
            week_start: start % 7,
            preferred_day: None,
        }
    }
    pub fn week_start(&self) -> u16 {
        self.week_start
    }
    pub fn update(&mut self, today: Date) {
        self.today = today;
        if self.preferred_day.is_none() {
            self.selected = today;
        }
    }
    pub fn choose(&mut self, next: Option<Date>) {
        if let Some(day) = next {
            self.selected = day;
            self.preferred_day = Some(day.day);
        }
    }
    pub fn page(&mut self, delta: i16) {
        if let Some(mut next) = self.selected.month_by(delta) {
            let wanted = *self.preferred_day.get_or_insert(self.selected.day);
            next.day = wanted.min(days(next.year, next.month));
            self.selected = next;
        }
    }
    /// To this month of the same year, or to the same month of this year.
    pub fn turn(&mut self, year: u16, month: u16) {
        let from = i32::from(self.selected.year) * 12 + i32::from(self.selected.month);
        let to = i32::from(year) * 12 + i32::from(month);
        if let Ok(delta) = i16::try_from(to - from)
            && delta != 0
        {
            self.page(delta);
        }
    }
    pub fn reset(&mut self) {
        self.preferred_day = None;
        self.selected = self.today;
    }
    pub fn column(&self, date: Date) -> u16 {
        (date.weekday() + 7 - self.week_start) % 7
    }
    fn offset(&self) -> u16 {
        self.column(Date {
            day: 1,
            ..self.selected
        })
    }
    pub fn slot(&self, date: Date) -> u16 {
        self.offset() + date.day - 1
    }
    pub fn cell(&self, index: u16) -> Option<Date> {
        Date {
            day: 1,
            ..self.selected
        }
        .by(index as i16 - self.offset() as i16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn d(y: u16, m: u16, d: u16) -> Date {
        Date::new(y, m, d).unwrap()
    }
    #[test]
    fn month_arrows_recover_the_preferred_day_until_an_explicit_selection() {
        let mut c = Calendar::new(d(2024, 1, 31), 0);
        c.page(1);
        assert_eq!(c.selected, d(2024, 2, 29));
        c.update(d(2024, 2, 1));
        c.page(1);
        assert_eq!(c.selected, d(2024, 3, 31));
        c.page(-1);
        c.choose(c.selected.by(-1));
        c.page(1);
        assert_eq!(c.selected, d(2024, 3, 28));
        c.reset();
        c.page(1);
        assert_eq!(c.selected, d(2024, 3, 1));
    }
    #[test]
    fn weeks_and_distances_cross_the_end_of_a_year() {
        for (date, week) in [
            (d(2026, 12, 24), 52),
            (d(2026, 12, 31), 53),
            (d(2027, 1, 3), 53),
            (d(2027, 1, 4), 1),
            (d(2024, 12, 30), 1),
            (d(2023, 1, 1), 52),
        ] {
            assert_eq!(date.week(), week, "{date:?}");
        }
        assert_eq!(d(2026, 12, 24).until(d(2027, 1, 1)), 8);
        assert_eq!(d(2024, 3, 1).until(d(2024, 2, 28)), -2);
        assert_eq!(d(2026, 5, 5).until(d(2026, 5, 5)), 0);
    }
    #[test]
    fn december_2026_and_changed_first_weekday() {
        let day = d(2026, 12, 20);
        let mut view = Calendar::new(day, 0);
        assert_eq!(view.slot(day), 20);
        assert_eq!(view.cell(0), Some(d(2026, 11, 30)));
        assert_eq!(view.cell(34), Some(d(2027, 1, 3)));
        view.week_start = 6;
        assert_eq!(view.column(day), 0);
    }
    #[test]
    fn leap_day_adjacent_month_and_midnight_preserve_selection() {
        assert!(Date::new(2100, 2, 29).is_none());
        assert_eq!(d(2000, 2, 28).by(1), Some(d(2000, 2, 29)));
        assert_eq!(d(2024, 1, 31).month_by(1), Some(d(2024, 2, 29)));
        assert!(d(1601, 1, 1).by(-1).is_none());
        assert!(d(9999, 12, 31).by(1).is_none());
        let mut v = Calendar::new(d(2021, 2, 1), 0);
        v.update(d(2021, 2, 2));
        assert_eq!(v.selected, v.today);
        v.choose(Some(d(2026, 3, 31)));
        v.update(d(2026, 4, 1));
        assert_eq!(v.selected, d(2026, 3, 31));
        v.reset();
        assert_eq!(v.selected, v.today);
    }

    #[test]
    fn all_weeks_and_months_in_a_gregorian_cycle_are_addressable() {
        for year in 2000..2400 {
            for month in 1..=12 {
                let last = d(year, month, days(year, month));
                for start in 0..7 {
                    let model = Calendar::new(last, start);
                    assert!(model.slot(last) < WEEKS * 7);
                    assert_eq!(model.cell(model.slot(last)), Some(last));
                    assert_eq!(model.cell(0).unwrap().weekday(), start);
                }
            }
        }
    }
}
