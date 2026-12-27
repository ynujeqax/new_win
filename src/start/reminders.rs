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
        clock::at(self.minute)
    }

    /// The same for a field, which has to understand it again: some languages
    /// have their own words for the halves of a day.
    pub fn typed(self) -> String {
        let said = self.clock();
        let read = fold(&said);
        match timer::moment(&read) {
            Some((timer::Length::Until(at), "")) if at == u32::from(self.minute) => said,
            _ => format!("{:02}:{:02}", self.minute / 60, self.minute % 60),
        }
    }

    /// The day as people say it: «Tomorrow, 10:00», «12 Jan, 10:00».
    pub fn written(self, now: Self, uk: bool) -> String {
        format!("{}, {}", self.day_name(now, uk), self.clock())
    }

    pub fn day_name(self, now: Self, uk: bool) -> String {
        match (now.day.until(self.day), uk) {
            (-1, true) => "Учора".into(),
            (-1, false) => "Yesterday".into(),
            (0, true) => "Сьогодні".into(),
            (0, false) => "Today".into(),
            (1, true) => "Завтра".into(),
            (1, false) => "Tomorrow".into(),
            // Nobody takes it for another year.
            (-300..=300, _) => clock::weekday_date(self.day, uk),
            _ => clock::full_date(self.day, uk),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Again {
    #[default]
    Never,
    Daily,
    /// From Monday to Friday.
    Workdays,
    Weekly,
}

/// As they are in the file.
const AGAIN: [(Again, &str); 4] = [
    (Again::Never, "once"),
    (Again::Daily, "daily"),
    (Again::Workdays, "workdays"),
    (Again::Weekly, "weekly"),
];

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Reminder {
    pub at: Moment,
    pub again: Again,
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
        let again = AGAIN.iter().find(|(again, _)| *again == one.again);
        let again = again.map_or("", |(_, word)| word);
        let minute = one.at.minute;
        format!("{year}\t{month}\t{day}\t{minute}\t{again}\t{}\n", one.text)
    };
    format!("{HEADER}\n{}", data.0.iter().map(line).collect::<String>())
}

fn decode(bytes: &[u8]) -> io::Result<Reminders> {
    let read = |text: &str| {
        let line = |line: &str| {
            let mut parts = line.splitn(6, '\t');
            let mut number = || parts.next()?.parse::<u16>().ok();
            let day = Date::new(number()?, number()?, number()?)?;
            let minute = number()?;
            let at = Moment { day, minute };
            let again = parts.next()?;
            let (again, _) = *AGAIN.iter().find(|(_, word)| *word == again)?;
            let text = parts.next()?.to_owned();
            let one = Reminder { at, again, text };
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

    /// When it comes: «Tomorrow, 10:00», «Every Friday, 18:00».
    pub fn written(&self, now: Moment, uk: bool) -> String {
        let day = match (self.again, uk) {
            (Again::Never, _) => return self.at.written(now, uk),
            (Again::Daily, true) => "Щодня",
            (Again::Daily, false) => "Every day",
            (Again::Workdays, true) => "У будні",
            (Again::Workdays, false) => "On weekdays",
            (Again::Weekly, _) => EVERY[usize::from(self.at.day.weekday())][usize::from(uk)],
        };
        format!("{day}, {}", self.at.clock())
    }

    /// The same one at its next time.
    fn next(&self, now: Moment) -> Option<Self> {
        let day = |day: Date| match self.again {
            Again::Never => false,
            Again::Daily => true,
            Again::Workdays => day.weekday() < 5,
            Again::Weekly => day.weekday() == self.at.day.weekday(),
        };
        let days = (0..=7).filter_map(|n| now.day.by(n)).filter(|d| day(*d));
        let mut times = days.map(|day| Moment { day, ..self.at });
        let at = times.find(|at| *at > now)?;
        Some(Self { at, ..self.clone() })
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

    /// Somebody has seen it. One that comes again waits for its next time.
    pub fn answer(&mut self, one: &Reminder, now: Moment) {
        self.remove(one);
        if let Some(next) = one.next(now) {
            self.add(next);
        }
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
    let again = when.again;
    let at = when.moment(now, chosen)?;
    Some(Reminder { at, again, text })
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
    again: Again,
}

impl When {
    /// Whether these words together are a day or a time that was not known yet.
    fn take(&mut self, words: &[&str], now: Moment) -> bool {
        let text = fold(&words.join(" ")).replace(['’', 'ʼ', '`'], "'");
        let text = text.trim_end_matches([',', ':']);
        if self.again == Again::Never
            && let Some((again, on)) = every(text)
            && (on.is_none() || self.on.is_none() && self.after.is_none())
        {
            self.again = again;
            self.on = self.on.or(on);
            return true;
        }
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
        // The first time that comes again needs no words of its own.
        let first = |chosen: Date| {
            let (again, minute) = (self.again, self.minute.unwrap_or(MORNING));
            let text = String::new();
            let at = Moment {
                day: chosen,
                minute,
            };
            let start = chosen.by(-1).map(|day| Moment {
                day,
                minute: DAY as u16,
            });
            let from = start.filter(|_| chosen > now.day).unwrap_or(now);
            Some(Reminder { at, again, text }.next(from)?.at)
        };
        match (self.on, self.minute) {
            (Some(On::Day(day)), _) if self.again != Again::Never => first(day),
            (None, _) if self.again != Again::Never => first(chosen),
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

const EVERY: [[&str; 2]; 7] = [
    ["Every Monday", "Щопонеділка"],
    ["Every Tuesday", "Щовівторка"],
    ["Every Wednesday", "Щосереди"],
    ["Every Thursday", "Щочетверга"],
    ["Every Friday", "Щоп’ятниці"],
    ["Every Saturday", "Щосуботи"],
    ["Every Sunday", "Щонеділі"],
];

/// How often, and on which day of the week if it is one.
fn every(text: &str) -> Option<(Again, Option<On>)> {
    match text {
        "every day" | "daily" | "щодня" | "щоденно" | "кожного дня" | "кожен день" =>
        {
            return Some((Again::Daily, None));
        }
        "on weekdays" | "weekdays" | "every weekday" | "у будні" | "в будні" | "по буднях"
        | "щобудня" => return Some((Again::Workdays, None)),
        "every week" | "weekly" | "щотижня" | "кожного тижня" | "кожен тиждень" =>
        {
            return Some((Again::Weekly, None));
        }
        _ => {}
    }
    let bare = ["every ", "що", "кожного ", "кожної ", "кожен ", "кожну "]
        .iter()
        .find_map(|word| text.strip_prefix(word))?;
    let named = |n: &usize| {
        let of = fold(EVERY[*n][1]).replace(['’', 'ʼ'], "'");
        WEEK[*n].contains(&bare) || of.strip_prefix("що") == Some(bare)
    };
    let day = (0..WEEK.len()).find(named)?;
    Some((Again::Weekly, Some(On::Week(day as u16))))
}

/// Words that belong to a day or a time: «tickets for tomorrow», «квитки на завтра».
fn plain(text: &str) -> &str {
    let words = ["for ", "by ", "на ", "до "];
    let rest = words.iter().find_map(|word| text.strip_prefix(word));
    rest.unwrap_or(text)
}

fn day(text: &str, today: Date) -> Option<On> {
    let after = |n| today.by(n).map(On::Day);
    let text = plain(text);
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
    let text = plain(text);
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
        let (hour, minute) = (found.at.minute / 60, found.at.minute % 60);
        Some((format!("{day}.{month} {hour:02}:{minute:02}"), found.text))
    }

    /// "Tomorrow, 10:00" with the time as Windows writes it here.
    fn here(written: &str) -> String {
        let (day, time) = written.rsplit_once(", ").unwrap();
        let (hour, minute) = time.split_once(':').unwrap();
        let minute = hour.parse::<u16>().unwrap() * 60 + minute.parse::<u16>().unwrap();
        format!("{day}, {}", clock::at(minute))
    }

    #[test]
    fn a_field_understands_every_time_that_is_written_into_it() {
        for minute in [0, 5, 59, 60, 719, 720, 725, 785, 1439] {
            let one = moment(2027, 1, 12, minute);
            let again = on_day(&format!("{} tea", one.typed()), now(), one.day);
            assert_eq!(again.unwrap().at, one, "{}", one.typed());
        }
    }

    #[test]
    fn some_come_again_and_again() {
        for (text, at, written, name) in [
            (
                "нагадай щодня о 10 пити воду",
                "28.12 10:00",
                "Щодня, 10:00",
                "Пити воду",
            ),
            (
                "нагадай пити воду щодня о 11",
                "27.12 11:00",
                "Щодня, 11:00",
                "Пити воду",
            ),
            (
                "нагадай по буднях о 9:30 стендап",
                "28.12 09:30",
                "У будні, 09:30",
                "Стендап",
            ),
            (
                "нагадай щоп'ятниці о 18 звіт",
                "1.1 18:00",
                "Щоп’ятниці, 18:00",
                "Звіт",
            ),
            (
                "нагадай кожної неділі о 12 обід",
                "27.12 12:00",
                "Щонеділі, 12:00",
                "Обід",
            ),
            (
                "нагадай щотижня о 9 сміття",
                "3.1 09:00",
                "Щонеділі, 09:00",
                "Сміття",
            ),
            ("нагадай щодня чай", "28.12 09:00", "Щодня, 09:00", "Чай"),
            (
                "remind me every day at 8 pm to read",
                "27.12 20:00",
                "Every day, 20:00",
                "Read",
            ),
            (
                "remind me on weekdays at 9 stand-up",
                "28.12 09:00",
                "On weekdays, 09:00",
                "Stand-up",
            ),
            (
                "remind me to call Ann every friday",
                "1.1 09:00",
                "Every Friday, 09:00",
                "Call Ann",
            ),
            (
                "remind me every monday at 10: plan",
                "28.12 10:00",
                "Every Monday, 10:00",
                "Plan",
            ),
        ] {
            assert_eq!(ask(text), Some((at.to_owned(), name.to_owned())), "{text}");
            let one = parse(text, now()).unwrap();
            let uk = text.starts_with('н');
            let written = here(written);
            assert_eq!(one.written(now(), uk), written);
            // The field of the calendar takes the same words again.
            let again = on_day(&format!("{written} {name}"), now(), now().day);
            assert_eq!(again, Some(one));
        }
        // Not even its words are lost when it is no day.
        let (_, name) = ask("нагадай щось купити").unwrap();
        assert_eq!(name, "Щось купити");
    }

    #[test]
    fn an_answer_waits_for_the_next_time() {
        let mut one = parse("remind me every weekday at 9 tea", now()).unwrap();
        // It rang on Thursday, and the computer was off since then.
        one.at = moment(2026, 12, 24, 540);
        let mut all = Reminders::default();
        all.add(one.clone());
        all.answer(&one, now());
        let next = all.iter().next().unwrap().clone();
        assert_eq!((next.at, all.iter().len()), (moment(2026, 12, 28, 540), 1));
        all.answer(&next, moment(2027, 1, 1, 541));
        assert_eq!(all.iter().next().unwrap().at, moment(2027, 1, 4, 540));
        let once = parse("remind me at 23:00 tea", now()).unwrap();
        let mut all = Reminders::default();
        all.add(once.clone());
        all.answer(&once, moment(2026, 12, 27, 1380));
        assert!(all.is_empty());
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
            (
                "нагадай купити квитки на завтра",
                "28.12 09:00",
                "Купити квитки",
            ),
            ("нагадай оплатити до 18:00", "27.12 18:00", "Оплатити"),
            ("remind me to pay by friday", "1.1 09:00", "Pay"),
            (
                "нагадай купити квитки на 10",
                "27.12 11:20",
                "Купити квитки на 10",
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
            again: Again::Never,
            text: text.into(),
        };
        let mut first = one(moment(2026, 12, 27, 620), "Чай\u{301} | Tea");
        first.again = Again::Workdays;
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
            "new_win.reminders.v1\n2026\t2\t30\t1\tonce\tx\n",
            "new_win.reminders.v1\n2026\t2\t3\t1440\tonce\tx\n",
            "new_win.reminders.v1\n2026\t2\t3\t1\tyearly\tx\n",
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
        assert_eq!(text(moment(2026, 12, 28, 600)), here("Tomorrow, 10:00"));
        assert_eq!(text(moment(2026, 12, 26, 65)), here("Yesterday, 01:05"));
        assert_eq!(text(moment(2026, 12, 30, 600)), here("Wed, 30 Dec, 10:00"));
        assert_eq!(text(moment(2027, 1, 12, 600)), here("Tue, 12 Jan, 10:00"));
        assert_eq!(text(moment(2027, 12, 12, 600)), here("12 Dec 2027, 10:00"));
        assert_eq!(now().until(moment(2026, 12, 28, 0)), 820);
        assert_eq!(now().after(820), Some(moment(2026, 12, 28, 0)));
    }
}
