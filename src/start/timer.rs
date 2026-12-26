//! A countdown asked for in words: «таймер 10», «timer 1:30», «таймер 1 год 20 хв».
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

/// The seconds that the text asks for, also when it was typed in the other layout.
pub fn parse(text: &str) -> Option<u32> {
    asked(&fold(text)).or_else(|| asked(&retyped(text)?.0))
}

fn asked(text: &str) -> Option<u32> {
    let rest = ["таймер", "timer"]
        .iter()
        .find_map(|word| text.strip_prefix(word))?;
    if rest.starts_with(char::is_alphabetic) {
        return None;
    }
    let rest = rest.trim();
    let seconds = match rest {
        "" => USUAL,
        _ if rest.contains(':') => clock(rest)?,
        _ => words(rest)?,
    };
    (1..=LONGEST).contains(&seconds).then_some(seconds)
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

fn words(mut text: &str) -> Option<u32> {
    let mut seconds = 0u32;
    while !text.is_empty() {
        let digits = text.find(|c: char| !c.is_ascii_digit());
        let (number, rest) = text.split_at(digits.unwrap_or(text.len()));
        let rest = rest.trim_start();
        let letters = rest.find(|c: char| !c.is_alphabetic());
        let (unit, rest) = rest.split_at(letters.unwrap_or(rest.len()));
        let one = [(HOURS, 3600), (MINUTES, 60), (SECONDS, 1)]
            .iter()
            .find_map(|(names, one)| names.contains(&unit).then_some(*one))?;
        let part = number.parse::<u32>().ok()?.checked_mul(one)?;
        seconds = seconds.checked_add(part)?;
        text = rest.trim_start_matches(['.', ' ']);
    }
    Some(seconds)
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
            assert_eq!(parse(text), Some(seconds), "{text}");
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
            "timer 10 cats",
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
