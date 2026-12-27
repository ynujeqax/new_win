//! Days asked for in words: «через 45 днів», «3 weeks ago», «до 1 вересня»,
//! «days until 25.12». Anything else stays a search.
use super::{
    calculation::{About, Answer, plural},
    search::{fold, retyped},
};
use crate::{native::clock, taskbar::calendar::Date};

/// Both languages, because the question need not be in that of the interface.
const MONTHS: [[&str; 3]; 12] = [
    ["january", "січень", "січня"],
    ["february", "лютий", "лютого"],
    ["march", "березень", "березня"],
    ["april", "квітень", "квітня"],
    ["may", "травень", "травня"],
    ["june", "червень", "червня"],
    ["july", "липень", "липня"],
    ["august", "серпень", "серпня"],
    ["september", "вересень", "вересня"],
    ["october", "жовтень", "жовтня"],
    ["november", "листопад", "листопада"],
    ["december", "грудень", "грудня"],
];

const UNTIL: &[&str] = &[
    "how many days until ",
    "how many days till ",
    "days until ",
    "days till ",
    "until ",
    "till ",
    "скільки днів до ",
    "скільки до ",
    "днів до ",
    "до ",
];

/// What the text asks for, also when it was typed in the other layout.
pub fn answer(text: &str, uk: bool, today: Date) -> Option<Answer> {
    let text = fold(text);
    asked(&text, uk, today).or_else(|| asked(&retyped(&text)?.0, uk, today))
}

fn asked(text: &str, uk: bool, today: Date) -> Option<Answer> {
    if let Some(day) = UNTIL.iter().find_map(|word| text.strip_prefix(word)) {
        let day = date(day, today)?;
        let count = today.until(day);
        let days = |n: u32| {
            let n = n.to_string();
            let word = match uk {
                true => plural("день дні днів", &n),
                false if n == "1" => "day",
                false => "days",
            };
            format!("{n} {word}")
        };
        let display = match (count, uk) {
            (0, true) => "Сьогодні".into(),
            (0, false) => "Today".into(),
            (1.., _) => days(count.unsigned_abs()),
            (_, true) => format!("{} тому", days(count.unsigned_abs())),
            (_, false) => format!("{} ago", days(count.unsigned_abs())),
        };
        return Some(found(display, clock::long_date(day, uk)));
    }
    let day = shifted(text, today)?;
    Some(found(clock::words(day, uk), clock::day_name(day, uk)))
}

/// «in 45 days», «тиждень тому».
pub(super) fn shifted(text: &str, today: Date) -> Option<Date> {
    let (sign, length) = if let Some(length) = text.strip_prefix("in ") {
        (1, length)
    } else if let Some(length) = text.strip_prefix("через ") {
        (1, length)
    } else if let Some(length) = text.strip_suffix(" from now") {
        (1, length)
    } else {
        let past = text.strip_suffix(" ago");
        (-1, past.or_else(|| text.strip_suffix(" тому"))?)
    };
    let (count, unit) = match length.split_once(' ') {
        Some(("a" | "an" | "one", unit)) => (1, unit),
        Some((count, unit)) => (count.parse::<u16>().ok()?, unit),
        None => (1, length),
    };
    let count = sign * i16::try_from(count).ok()?;
    match unit {
        "day" | "days" | "день" | "дні" | "днів" => today.by(count),
        "week" | "weeks" | "тиждень" | "тижні" | "тижнів" => {
            today.by(count.checked_mul(7)?)
        }
        "month" | "months" | "місяць" | "місяці" | "місяців" => {
            today.month_by(count)
        }
        "year" | "years" | "рік" | "роки" | "років" => {
            today.month_by(count.checked_mul(12)?)
        }
        _ => None,
    }
}

fn found(display: String, detail: String) -> Answer {
    Answer {
        number: display.clone(),
        with_unit: display.clone(),
        display,
        detail,
        about: About::Day,
    }
}

/// A day without a year is the next one.
pub(super) fn date(text: &str, today: Date) -> Option<Date> {
    let (day, month, year) = match text {
        "new year" | "the new year" | "нового року" => (1, 1, None),
        "christmas" | "різдва" => (25, 12, None),
        _ => {
            let parts: Vec<&str> = text
                .split(['.', ' ', ',', '-'])
                .filter(|part| !part.is_empty())
                .collect();
            match *parts.as_slice() {
                [year, month, day] if year.len() == 4 => {
                    (day.parse().ok()?, number(month)?, Some(year.parse().ok()?))
                }
                [a, b, ref rest @ ..] if rest.len() <= 1 => {
                    let (day, month) = match a.parse() {
                        Ok(day) => (day, number(b)?),
                        Err(_) => (b.parse().ok()?, named(a)?),
                    };
                    let year = rest.first().filter(|year| year.len() == 4);
                    if rest.len() == 1 && year.is_none() {
                        return None;
                    }
                    (day, month, year.map(|year| year.parse()).transpose().ok()?)
                }
                _ => return None,
            }
        }
    };
    if year.is_some() {
        return Date::new(year?, month, day);
    }
    let this = today.ymd().0;
    // The 29th of February may be up to eight years away.
    (this..=this.saturating_add(8))
        .filter_map(|year| Date::new(year, month, day))
        .find(|day| *day >= today)
}

fn number(month: &str) -> Option<u16> {
    named(month).or_else(|| month.parse().ok())
}

/// The first three letters are enough, as in «25 dec» and «1 вер».
fn named(month: &str) -> Option<u16> {
    let known = |name: &&str| month.chars().count() >= 3 && name.starts_with(month);
    let at = MONTHS.iter().position(|names| names.iter().any(known))?;
    Some(at as u16 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(text: &str, uk: bool) -> Option<[String; 2]> {
        let today = Date::new(2026, 12, 27).unwrap();
        answer(text, uk, today).map(|a| [a.display, a.detail])
    }

    #[test]
    fn a_day_so_far_away_is_named_with_its_weekday() {
        for (text, day, name) in [
            ("in 45 days", "10 February 2027", "Wednesday"),
            ("45 days from now", "10 February 2027", "Wednesday"),
            ("in a week", "3 January 2027", "Sunday"),
            ("3 weeks ago", "6 December 2026", "Sunday"),
            ("in 2 months", "27 February 2027", "Saturday"),
            ("1 year ago", "27 December 2025", "Saturday"),
        ] {
            assert_eq!(ask(text, false).unwrap(), [day, name], "{text}");
        }
        for text in ["через 45 днів", "xthtp 45 lysd", "Через  45  днів"] {
            assert_eq!(
                ask(text, true).unwrap(),
                ["10 лютого 2027", "Середа"],
                "{text}"
            );
        }
        assert_eq!(ask("тиждень тому", true).unwrap()[0], "20 грудня 2026");
    }

    #[test]
    fn the_days_until_a_date_are_counted() {
        for (text, uk, count) in [
            ("до 1 вересня", true, "248 днів"),
            ("скільки днів до 28.12", true, "1 день"),
            ("до нового року", true, "5 днів"),
            ("до 27 грудня", true, "Сьогодні"),
            ("days until 25 dec", false, "363 days"),
            ("until september 1, 2027", false, "248 days"),
            ("until 2027-01-17", false, "21 days"),
            ("until 28 dec", false, "1 day"),
            ("until 25.12.2026", false, "2 days ago"),
            ("until 29.2", false, "429 days"),
        ] {
            assert_eq!(ask(text, uk).unwrap()[0], count, "{text}");
        }
        let day = ask("до 1 вересня", true).unwrap();
        assert_eq!(day[1], "Середа, 1 вересня 2027");
    }

    #[test]
    fn other_words_stay_a_search() {
        for text in [
            "in",
            "in design",
            "in 5 min",
            "in 45",
            "in 99999 days",
            "in 40000 years",
            "до",
            "до побачення",
            "until dawn",
            "until 31.2",
            "until 5",
            "until 1.2.3",
            "ago",
            "days",
            "45 days",
            "1 вересня",
            "через",
            "через 5",
        ] {
            assert_eq!(ask(text, false), None, "{text}");
        }
    }
}
