//! A countdown asked for in words: «таймер 10», «timer 1:30», «таймер 1 год 20 хв»,
//! «таймер до 18:30», and with a name after the time: «timer 10 tea».
use super::search::{fold, retyped};
use std::fmt::Write;

/// What the word alone means, so that everybody finds out that it works.
const USUAL: u32 = 5 * 60;
pub const LONGEST: u32 = 24 * 3600;

const HOURS: &[&str] = &[
    "h",
    "hr",
    "hour",
    "hours",
    "г",
    "год",
    "година",
    "годину",
    "години",
    "годин",
];
const MINUTES: &[&str] = &[
    "",
    "m",
    "min",
    "mins",
    "minute",
    "minutes",
    "х",
    "хв",
    "хвилина",
    "хвилину",
    "хвилини",
    "хвилин",
];
const SECONDS: &[&str] = &[
    "s",
    "sec",
    "secs",
    "second",
    "seconds",
    "с",
    "сек",
    "секунда",
    "секунду",
    "секунди",
    "секунд",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Length {
    /// So many seconds.
    For(u32),
    /// Until this minute of the day.
    Until(u32),
}

impl Length {
    /// In seconds, from this second of the day.
    pub fn seconds(self, now: u32) -> u32 {
        match self {
            Self::For(seconds) => seconds,
            Self::Until(minute) => match (minute * 60 + LONGEST - now % LONGEST) % LONGEST {
                0 => LONGEST,
                left => left,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub length: Length,
    /// What it is for, or nothing.
    pub name: String,
}

/// What the text asks for, also when it was typed in the other layout.
pub fn parse(text: &str) -> Option<Asked> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let read = |folded: &str, typed: &str| {
        let (length, name) = asked(folded)?;
        // The name keeps the capital letters that somebody typed.
        let from = typed.chars().count().checked_sub(name.chars().count())?;
        let name: String = typed.chars().skip(from).collect();
        let mut name = name
            .trim_start_matches(|c: char| !c.is_alphanumeric())
            .chars();
        let first = name.next().into_iter().flat_map(char::to_uppercase);
        let name = first.chain(name).collect();
        Some(Asked { length, name })
    };
    read(&fold(&text), &text).or_else(|| {
        let (other, _) = retyped(&text)?;
        read(&other, &other)
    })
}

/// The time, and what is left of the text after it.
fn asked(text: &str) -> Option<(Length, &str)> {
    let rest = ["таймер", "timer"]
        .iter()
        .find_map(|word| text.strip_prefix(word))?;
    if rest.starts_with(char::is_alphabetic) {
        return None;
    }
    let rest = rest.trim_start();
    if rest.is_empty() {
        return Some((Length::For(USUAL), rest));
    }
    if let Some(rest) = after(rest, &["до", "о", "об", "until", "till", "at"]) {
        return moment(rest);
    }
    let rest = after(rest, &["на", "for"]).unwrap_or(rest);
    let (first, others) = rest.split_once(' ').unwrap_or((rest, ""));
    let (seconds, rest) = match first.contains(':') {
        true => (clock(first)?, others),
        false => words(rest)?,
    };
    let possible = (1..=LONGEST).contains(&seconds);
    possible.then_some((Length::For(seconds), rest))
}

/// The text after one of these words.
fn after<'a>(text: &'a str, words: &[&str]) -> Option<&'a str> {
    let (first, rest) = text.split_once(' ')?;
    words.contains(&first).then_some(rest)
}

/// «18:30», «18.30», «18» or «6:30 pm».
pub(super) fn moment(text: &str) -> Option<(Length, &str)> {
    let end = text.find(|c: char| !c.is_ascii_digit() && !matches!(c, ':' | '.'));
    let (clock, rest) = text.split_at(end.unwrap_or(text.len()));
    let (hour, minute) = match clock.split_once([':', '.']) {
        Some((hour, minute)) if minute.len() == 2 => (hour, minute),
        Some(_) => return None,
        None => (clock, "0"),
    };
    let (hour, minute) = (hour.parse::<u32>().ok()?, minute.parse::<u32>().ok()?);
    let rest = rest.trim_start();
    let half = |word| {
        let rest = rest.strip_prefix(word)?;
        (!rest.starts_with(char::is_alphabetic)).then_some(rest)
    };
    let (hour, rest) = match (half("am"), half("pm"), hour) {
        (Some(rest), _, 1..=12) => (hour % 12, rest),
        (_, Some(rest), 1..=12) => (hour % 12 + 12, rest),
        (None, None, _) => (hour, rest),
        _ => return None,
    };
    (hour < 24 && minute < 60).then_some((Length::Until(hour * 60 + minute), rest))
}

/// «1:30» are minutes and seconds, «1:30:00» are hours too.
fn clock(text: &str) -> Option<u32> {
    let mut parts = text.split(':').map(|part| part.parse::<u32>().ok());
    let mut seconds = parts.next()??;
    let mut count = 1;
    for part in parts {
        let part = part.filter(|&part| part < 60)?;
        seconds = seconds.checked_mul(60)?.checked_add(part)?;
        count += 1;
    }
    (count <= 3).then_some(seconds)
}

pub(super) fn words(mut text: &str) -> Option<(u32, &str)> {
    let mut seconds = None;
    while text.starts_with(|c: char| c.is_ascii_digit()) {
        let digits = text.find(|c: char| !c.is_ascii_digit());
        let (number, close) = text.split_at(digits.unwrap_or(text.len()));
        let next = close.trim_start();
        let letters = next.find(|c: char| !c.is_alphabetic());
        let (unit, rest) = next.split_at(letters.unwrap_or(next.len()));
        let one = [(HOURS, 3600), (MINUTES, 60), (SECONDS, 1)]
            .iter()
            .find_map(|(names, one)| names.contains(&unit).then_some(*one));
        let (one, rest) = match one {
            Some(one) => (one, rest),
            // «timer 5 min 2 eggs»
            None if seconds.is_some() => break,
            // «timer 10 tea», but not «timer 10x».
            None if close.len() > next.len() => (60, next),
            None => return None,
        };
        let part = number.parse::<u32>().ok()?.checked_mul(one)?;
        seconds = Some(seconds.unwrap_or(0u32).checked_add(part)?);
        text = rest.trim_start_matches(['.', ' ']);
    }
    Some((seconds?, text))
}

/// «1 год 20 хв», without the parts that are zero.
pub fn written(seconds: u32, uk: bool) -> String {
    let parts = [
        (seconds / 3600, if uk { "год" } else { "h" }),
        (seconds / 60 % 60, if uk { "хв" } else { "min" }),
        (seconds % 60, if uk { "с" } else { "s" }),
    ];
    let mut text = String::new();
    for (number, unit) in parts.into_iter().filter(|part| part.0 > 0) {
        let gap = if text.is_empty() { "" } else { " " };
        let _ = write!(text, "{gap}{number} {unit}");
    }
    text
}

/// What is left, for the bar: «9:58» or «1:05:00».
pub fn left(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match hours {
        0 => format!("{minutes}:{seconds:02}"),
        _ => format!("{hours}:{minutes:02}:{seconds:02}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_can_have_a_name_or_be_a_moment_of_the_day() {
        use Length::{For, Until};
        for (text, length, name) in [
            ("timer 10 tea", For(600), "Tea"),
            ("Таймер на 10 хв  Чай для Олі", For(600), "Чай для Олі"),
            ("timer for 1h 20m - call Ann", For(4800), "Call Ann"),
            ("timer 1:30 eggs", For(90), "Eggs"),
            ("timer 5 min 2 eggs", For(300), "2 eggs"),
            ("таймер 10 cats", For(600), "Cats"),
            ("таймер до 18:30", Until(1110), ""),
            ("таймер до 18.30 вийти", Until(1110), "Вийти"),
            ("таймер о 7", Until(420), ""),
            ("timer until 6 pm", Until(1080), ""),
            ("timer at 12:05am bed", Until(5), "Bed"),
            // In the other layout: «таймер 10 чай».
            ("nfqvth 10 xfq", For(600), "Чай"),
        ] {
            let name = name.to_owned();
            assert_eq!(parse(text), Some(Asked { length, name }), "{text}");
        }
        for text in [
            "timer until",
            "timer until tea",
            "timer until 24:00",
            "timer until 18:3",
            "timer until 13 pm",
            "timer 10x",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
        // Later today, or the same time tomorrow.
        let noon = 12 * 3600;
        assert_eq!(Until(12 * 60 + 1).seconds(noon + 5), 55);
        assert_eq!(Until(12 * 60).seconds(noon + 5), LONGEST - 5);
        assert_eq!(Until(12 * 60).seconds(noon), LONGEST);
    }

    #[test]
    fn a_time_is_understood_in_both_languages_and_nothing_else_is() {
        for (text, seconds) in [
            ("таймер", 300),
            ("timer 10", 600),
            ("Таймер  10 хв", 600),
            ("таймер 1:30", 90),
            ("timer 1:05:00", 3900),
            ("таймер 1 год 20 хв", 4800),
            ("таймер 1 год 20", 4800),
            ("timer 1h20m", 4800),
            ("timer 90s", 90),
            ("таймер 45 сек.", 45),
            ("timer10", 600),
            // The same keys in the other layout.
            ("nfqvth 10", 600),
            ("ешьук 10", 600),
            ("timer 24h", LONGEST),
        ] {
            let asked = Asked {
                length: Length::For(seconds),
                name: String::new(),
            };
            assert_eq!(parse(text), Some(asked), "{text}");
        }
        for text in [
            "",
            "10",
            "time",
            "timers",
            "таймери",
            "timer 0",
            "timer 25h",
            "timer x",
            "timer 1:60",
            "timer 1:2:3:4",
            "timer :30",
            "timer 99999999999",
            "timer 4294967295h",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
        assert_eq!(written(4830, true), "1 год 20 хв 30 с");
        assert_eq!(written(600, false), "10 min");
        assert_eq!((left(598), left(3900)), ("9:58".into(), "1:05:00".into()));
        assert_eq!(left(0), "0:00");
    }
}
