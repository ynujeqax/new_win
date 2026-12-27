//! What somebody wants to remember, and when: «нагадай завтра о 10 подзвонити»,
//! «remind me to call Ann on friday at 6 pm», «нагадай через 2 години чай».
use super::{
    dates,
    search::{fold, retyped},
    timer,
};
use crate::{
    native::clock,
    storage::{PrivateStore, Saved, Shared},
    taskbar::calendar::Date,
};
use std::io::{self, ErrorKind};

const HOUR: u32 = 60;
const DAY: u32 = 24 * HOUR;
/// A day without a time, and the times that have a name.
const MORNING: u16 = 9 * 60;
const NOON: u16 = 12 * 60;
const EVENING: u16 = 19 * 60;

/// More are never kept.
const MOST: usize = 100;
/// In letters, as many as the fields take.
const LONGEST: usize = 100;

/// A minute by the clock on the wall, so a change to summer time moves nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Moment {
    pub day: Date,
    pub minute: u16,
}

impl Moment {
    pub fn now() -> Option<Self> {
        let (day, minute) = clock::now()?;
        Some(Self { day, minute })
    }

    pub fn after(self, minutes: u32) -> Option<Self> {
        let all = u32::from(self.minute) + minutes;
        Some(Self {
            day: self.day.by(i16::try_from(all / DAY).ok()?)?,
            minute: (all % DAY) as u16,
        })
    }

    /// Minutes to a later moment, below zero to an earlier one.
    pub fn until(self, other: Self) -> i64 {
        i64::from(self.day.until(other.day)) * i64::from(DAY) + i64::from(other.minute)
            - i64::from(self.minute)
    }

    pub fn clock(self) -> String {
        format!("{:02}:{:02}", self.minute / 60, self.minute % 60)
    }

    /// The day as people say it: «Tomorrow, 10:00», «12 Jan, 10:00».
    pub fn written(self, now: Self, uk: bool) -> String {
        let day = match (now.day.until(self.day), uk) {
            (-1, true) => "Учора".into(),
            (-1, false) => "Yesterday".into(),
            (0, true) => "Сьогодні".into(),
            (0, false) => "Today".into(),
            (1, true) => "Завтра".into(),
            (1, false) => "Tomorrow".into(),
            // Nobody takes it for another year.
            (-300..=300, _) => clock::weekday_date(self.day, uk),
            _ => clock::full_date(self.day, uk),
        };
        format!("{day}, {}", self.clock())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Reminder {
    pub at: Moment,
    /// Empty when only the time was named.
    pub text: String,
}

/// In the order of their time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reminders(Vec<Reminder>);

pub type Store = Shared<Reminders>;

const HEADER: &str = "new_win.reminders.v1";

impl Saved for Reminders {
    const FILE: PrivateStore<Self> = PrivateStore {
        name: "reminders.v1",
        lock: "reminders.lock",
        limit: 128 * 1024,
        encode,
        decode,
    };
}

fn encode(data: &Reminders) -> String {
    let line = |one: &Reminder| {
        let (year, month, day) = one.at.day.ymd();
        format!("{year}\t{month}\t{day}\t{}\t{}\n", one.at.minute, one.text)
    };
    format!("{HEADER}\n{}", data.0.iter().map(line).collect::<String>())
}

fn decode(bytes: &[u8]) -> io::Result<Reminders> {
    let read = |text: &str| {
        let line = |line: &str| {
            let mut parts = line.splitn(5, '\t');
            let mut number = || parts.next()?.parse::<u16>().ok();
            let day = Date::new(number()?, number()?, number()?)?;
            let minute = number()?;
            let at = Moment { day, minute };
            let text = parts.next()?.to_owned();
            let one = Reminder { at, text };
            (u32::from(minute) < DAY && one.fits()).then_some(one)
        };
        let all = Reminders(text.lines().skip(1).map(line).collect::<Option<_>>()?);
        // Also checks the header and that nothing was left out.
        (all.0.len() <= MOST && encode(&all) == text).then_some(all)
    };
    let text = std::str::from_utf8(bytes).ok();
    text.and_then(read).ok_or(ErrorKind::InvalidData.into())
}

impl Reminder {
    fn fits(&self) -> bool {
        self.text.chars().count() <= LONGEST && !self.text.contains(char::is_control)
    }
}

impl Reminders {
    pub fn iter(&self) -> std::slice::Iter<'_, Reminder> {
        self.0.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn is_full(&self) -> bool {
        self.0.len() >= MOST
    }

    /// The same one twice is one.
    pub fn add(&mut self, one: Reminder) {
        if one.fits() && !self.is_full() && !self.0.contains(&one) {
            let place = self.0.partition_point(|other| *other < one);
            self.0.insert(place, one);
        }
    }

    pub fn remove(&mut self, one: &Reminder) {
        self.0.retain(|other| other != one);
    }

    /// Those whose time has come.
    pub fn due(&self, now: Moment) -> &[Reminder] {
        &self.0[..self.0.partition_point(|one| one.at <= now)]
    }

    pub fn on(&self, day: Date) -> &[Reminder] {
        let from = self.0.partition_point(|one| one.at.day < day);
        let to = self.0.partition_point(|one| one.at.day <= day);
        &self.0[from..to]
    }
}

/// What a text of Start asks for, also when it was typed in the other layout.
/// Without a time it is an hour from now, so that everybody finds out that it
/// works.
pub fn parse(text: &str, now: Moment) -> Option<Reminder> {
    let asked = |text: &str| {
        let words: Vec<&str> = text.split_whitespace().collect();
        let (first, mut rest) = words.split_first()?;
        if !ASKS.contains(&fold(first).trim_end_matches(',')) {
            return None;
        }
        if let [me, others @ ..] = rest
            && ["me", "мені"].contains(&fold(me).trim_end_matches(','))
        {
            rest = others;
        }
        read(rest, now, now.day)
    };
    asked(text).or_else(|| asked(&retyped(text)?.0))
}

const ASKS: [&str; 6] = [
    "нагадай",
    "нагадати",
    "нагадування",
    "remind",
    "reminder",
    "нагадайте",
];

/// The same for a field that is only for reminders, where a day is chosen.
pub fn on_day(text: &str, now: Moment, day: Date) -> Option<Reminder> {
    let words: Vec<&str> = text.split_whitespace().collect();
    read(&words, now, day)
}

/// The day and the time stand before the rest or after it, or one at each end.
fn read(mut words: &[&str], now: Moment, chosen: Date) -> Option<Reminder> {
    // «sunday at 10 o'clock» has no longer part than «in half an hour».
    const PART: usize = 4;
    let mut when = When::default();
    let lengths = |words: &[&str]| (1..=words.len().min(PART)).rev();
    while let Some(n) = lengths(words).find(|&n| when.take(&words[..n], now)) {
        words = &words[n..];
    }
    while let Some(n) = lengths(words).find(|&n| when.take(&words[words.len() - n..], now)) {
        words = &words[..words.len() - n];
    }
    // «remind me to call» and «нагадай, що треба» name it after that word.
    if let [first, rest @ ..] = words
        && !rest.is_empty()
        && ["to", "that", "що"].contains(&fold(first).as_str())
    {
        words = rest;
    }
    let text = words.join(" ");
    let mark = |c: char| matches!(c, ',' | '.' | ':' | ';' | '-' | '–' | '—') || c.is_whitespace();
    let mut letters = text
        .trim_start_matches(mark)
        .trim_end_matches([',', '-', ' '])
        .chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    let text = first.chain(letters).take(LONGEST).collect();
    Some(Reminder {
        at: when.moment(now, chosen)?,
        text,
    })
}

#[derive(Clone, Copy, PartialEq)]
enum On {
    Day(Date),
    /// The next such day, Monday is zero.
    Week(u16),
}

/// What the words have said about the time so far.
#[derive(Default)]
struct When {
    on: Option<On>,
    minute: Option<u16>,
    /// A length from now needs neither of them.
    after: Option<Moment>,
}

impl When {
    /// Whether these words together are a day or a time that was not known yet.
    fn take(&mut self, words: &[&str], now: Moment) -> bool {
        let text = fold(&words.join(" ")).replace(['’', 'ʼ', '`'], "'");
        let text = text.trim_end_matches([',', ':']);
        if self.after.is_some() {
            return false;
        }
        if self.on.is_none()
            && let Some(on) = day(text, now.day)
        {
            self.on = Some(on);
            return true;
        }
        if self.minute.is_none()
            && let Some(minute) = minute(text)
        {
            self.minute = Some(minute);
            return true;
        }
        if self.on.is_none() && self.minute.is_none() {
            self.after = length(text).and_then(|minutes| now.after(minutes));
        }
        self.after.is_some()
    }

    /// Never a moment that is over. A time alone is the next one.
    fn moment(self, now: Moment, chosen: Date) -> Option<Moment> {
        if self.after.is_some() {
            return self.after;
        }
        let later = |day, minute| Some(Moment { day, minute }).filter(|at| *at > now);
        let hour = || now.after(HOUR);
        match (self.on, self.minute) {
            (Some(On::Day(day)), Some(minute)) => later(day, minute),
            (Some(On::Day(day)), None) => {
                later(day, MORNING).or_else(|| hour().filter(|_| day == now.day))
            }
            (Some(On::Week(day)), minute) => (0..=7)
                .filter_map(|n| now.day.by(n))
                .filter(|date| date.weekday() == day)
                .find_map(|date| later(date, minute.unwrap_or(MORNING))),
            (None, Some(minute)) if chosen != now.day => later(chosen, minute),
            (None, Some(minute)) => {
                later(now.day, minute).or_else(|| later(now.day.by(1)?, minute))
            }
            (None, None) if chosen != now.day => later(chosen, MORNING),
            (None, None) => hour(),
        }
    }
}

/// Monday first. The Ukrainian names also as after «у».
const WEEK: [&[&str]; 7] = [
    &["monday", "понеділок"],
    &["tuesday", "вівторок"],
    &["wednesday", "середа", "середу"],
    &["thursday", "четвер"],
    &["friday", "п'ятниця", "п'ятницю"],
    &["saturday", "субота", "суботу"],
    &["sunday", "неділя", "неділю"],
];

fn day(text: &str, today: Date) -> Option<On> {
    let after = |n| today.by(n).map(On::Day);
    match text {
        "today" | "сьогодні" => return after(0),
        "tomorrow" | "завтра" => return after(1),
        "the day after tomorrow" | "післязавтра" => return after(2),
        _ => {}
    }
    let bare = ["on ", "next ", "у ", "в ", "во "]
        .iter()
        .find_map(|word| text.strip_prefix(word))
        .unwrap_or(text);
    if let Some(day) = WEEK.iter().position(|names| names.contains(&bare)) {
        return Some(On::Week(day as u16));
    }
    if let Some(date) = dates::shifted(text, today).filter(|date| *date > today) {
        return Some(On::Day(date));
    }
    // «2 10» alone is no date.
    let sure = bare.contains('.') || bare.contains(char::is_alphabetic) || bare.len() == 10;
    sure.then(|| dates::date(bare, today))
        .flatten()
        .map(On::Day)
}

fn minute(text: &str) -> Option<u16> {
    match text {
        "in the morning" | "morning" | "вранці" | "зранку" | "уранці" => {
            return Some(MORNING);
        }
        "at noon" | "noon" | "опівдні" | "вдень" | "удень" => return Some(NOON),
        "in the evening" | "evening" | "tonight" | "ввечері" | "увечері" => {
            return Some(EVENING);
        }
        _ => {}
    }
    let said = ["at ", "о ", "об "]
        .iter()
        .find_map(|word| text.strip_prefix(word));
    let bare = said.unwrap_or(text);
    let (timer::Length::Until(minute), rest) = timer::moment(bare)? else {
        return None;
    };
    // «6 вечора» is «6 pm».
    let hour = minute / 60;
    let minute = match rest.trim_end_matches('.') {
        "" | "год" | "година" | "годині" | "o'clock" | "ранку" | "ночі" => {
            minute
        }
        "вечора" | "дня" if (1..12).contains(&hour) => minute + 12 * 60,
        "вечора" | "дня" => minute,
        _ => return None,
    };
    // A number alone may be anything: «2 tickets».
    let clear = said.is_some() || bare.contains([':', 'm', 'р', 'в', 'д', 'н']);
    clear.then_some(minute as u16)
}

/// «in 20 min», «через годину», «in half an hour». In minutes.
fn length(text: &str) -> Option<u32> {
    let rest = ["in ", "через ", "after "]
        .iter()
        .find_map(|word| text.strip_prefix(word))?;
    match rest {
        "an hour" | "hour" | "годину" => return Some(HOUR),
        "half an hour" | "пів години" | "півгодини" => return Some(HOUR / 2),
        "a minute" | "хвилину" => return Some(1),
        _ => {}
    }
    let (seconds, "") = timer::words(rest)? else {
        return None;
    };
    // At least a minute, and no further than the list of a timer goes.
    let minutes = seconds.div_ceil(60);
    (1..=30 * DAY).contains(&minutes).then_some(minutes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sunday, 27 December 2026, 10:20.
    fn now() -> Moment {
        moment(2026, 12, 27, 10 * 60 + 20)
    }

    fn moment(year: u16, month: u16, day: u16, minute: u16) -> Moment {
        let day = Date::new(year, month, day).unwrap();
        Moment { day, minute }
    }

    fn ask(text: &str) -> Option<(String, String)> {
        let found = parse(text, now())?;
        let (_, month, day) = found.at.day.ymd();
        Some((format!("{day}.{month} {}", found.at.clock()), found.text))
    }

    #[test]
    fn the_time_stands_before_the_words_or_after_them() {
        for (text, at, name) in [
            (
                "нагадай завтра о 10 подзвонити Олі",
                "28.12 10:00",
                "Подзвонити Олі",
            ),
            (
                "нагадай подзвонити Олі завтра о 10",
                "28.12 10:00",
                "Подзвонити Олі",
            ),
            (
                "Нагадай мені завтра подзвонити Олі об 11:30",
                "28.12 11:30",
                "Подзвонити Олі",
            ),
            ("нагадай о 18:30 вийти", "27.12 18:30", "Вийти"),
            ("нагадай о 7 ранку зарядка", "28.12 07:00", "Зарядка"),
            ("нагадай о 7 вечора зарядка", "27.12 19:00", "Зарядка"),
            ("нагадай о 9 зарядка", "28.12 09:00", "Зарядка"),
            ("нагадай через 20 хв чай", "27.12 10:40", "Чай"),
            ("нагадай через годину", "27.12 11:20", ""),
            ("нагадай через 2 дні о 15:00 звіт", "29.12 15:00", "Звіт"),
            ("нагадай у п’ятницю о 18 кіно", "1.1 18:00", "Кіно"),
            ("нагадай в неділю о 12 обід", "27.12 12:00", "Обід"),
            ("нагадай в неділю обід", "3.1 09:00", "Обід"),
            (
                "нагадай 5 травня привітати маму",
                "5.5 09:00",
                "Привітати маму",
            ),
            ("нагадай 28.12 о 8 бігти", "28.12 08:00", "Бігти"),
            (
                "нагадай сьогодні ввечері полити квіти",
                "27.12 19:00",
                "Полити квіти",
            ),
            ("нагадай, що завтра свято", "27.12 11:20", "Завтра свято"),
            ("нагадай купити 2 квитки", "27.12 11:20", "Купити 2 квитки"),
            ("нагадай", "27.12 11:20", ""),
            (
                "remind me to call Ann on friday at 6 pm",
                "1.1 18:00",
                "Call Ann",
            ),
            (
                "remind me tomorrow at 10 to call Ann",
                "28.12 10:00",
                "Call Ann",
            ),
            ("remind me in half an hour: tea", "27.12 10:50", "Tea"),
            ("remind me in 10 tea", "27.12 10:30", "Tea"),
            ("Remind me 10:30 stand up", "27.12 10:30", "Stand up"),
            (
                "remind me in the evening to water the flowers",
                "27.12 19:00",
                "Water the flowers",
            ),
            (
                "reminder may 5 at 9am birthday of Ann",
                "5.5 09:00",
                "Birthday of Ann",
            ),
            ("remind me at 23:59", "27.12 23:59", ""),
            // In the other layout: «нагадай завтра о 10 чай».
            ("yfuflfq pfdnhf j 10 xfq", "28.12 10:00", "Чай"),
        ] {
            let expected = (at.to_owned(), name.to_owned());
            assert_eq!(ask(text), Some(expected), "{text}");
        }
        for text in [
            "",
            "нагад",
            "нагадаймо завтра",
            "reminders",
            "remind me today at 9 to run",
            "нагадай сьогодні о 8 бігти",
            "нагадай 1.1.2020 свято",
            "завтра о 10 подзвонити",
        ] {
            assert_eq!(ask(text), None, "{text}");
        }
    }

    #[test]
    fn a_chosen_day_needs_only_the_time() {
        let day = Date::new(2027, 1, 12).unwrap();
        let ask = |text: &str| on_day(text, now(), day).map(|one| (one.at, one.text));
        let at = |minute| moment(2027, 1, 12, minute);
        assert_eq!(ask("10:30 dentist"), Some((at(630), "Dentist".into())));
        assert_eq!(ask("dentist at 9"), Some((at(540), "Dentist".into())));
        assert_eq!(ask("Стоматолог"), Some((at(540), "Стоматолог".into())));
        // Another day in the words is the one that counts.
        let other = moment(2026, 12, 28, 540);
        assert_eq!(ask("завтра кіно"), Some((other, "Кіно".into())));
        let past = Date::new(2026, 12, 20).unwrap();
        assert_eq!(on_day("10:30 tea", now(), past), None);
    }

    #[test]
    fn they_stand_in_the_order_of_their_time_and_are_read_again() -> io::Result<()> {
        let one = |at, text: &str| Reminder {
            at,
            text: text.into(),
        };
        let first = one(moment(2026, 12, 27, 620), "Чай\u{301} | Tea");
        let second = one(moment(2026, 12, 28, 0), "");
        let mut all = Reminders::default();
        for each in [&second, &first, &first] {
            all.add(each.clone());
        }
        all.add(one(now(), "a\nb"));
        assert_eq!(all.0, [first.clone(), second.clone()]);
        assert_eq!(decode(encode(&all).as_bytes())?, all);
        assert_eq!(all.due(now()), std::slice::from_ref(&first));
        assert_eq!(all.on(second.at.day), std::slice::from_ref(&second));
        for bad in [
            "",
            "new_win.reminders.v1\n2026\t2\t30\t1\tx\n",
            "new_win.reminders.v1\n2026\t2\t3\t1440\tx\n",
        ] {
            assert!(decode(bad.as_bytes()).is_err(), "{bad}");
        }
        all.remove(&first);
        assert_eq!(all.0, [second]);
        Ok(())
    }

    #[test]
    fn a_moment_is_written_as_people_say_it() {
        let text = |at: Moment| at.written(now(), false);
        assert_eq!(text(moment(2026, 12, 28, 600)), "Tomorrow, 10:00");
        assert_eq!(text(moment(2026, 12, 26, 65)), "Yesterday, 01:05");
        assert_eq!(text(moment(2026, 12, 30, 600)), "Wed, 30 Dec, 10:00");
        assert_eq!(text(moment(2027, 1, 12, 600)), "Tue, 12 Jan, 10:00");
        assert_eq!(text(moment(2027, 12, 12, 600)), "12 Dec 2027, 10:00");
        assert_eq!(now().until(moment(2026, 12, 28, 0)), 820);
        assert_eq!(now().after(820), Some(moment(2026, 12, 28, 0)));
    }
}
