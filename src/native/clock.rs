//! Use the current Windows clock, local time conventions and week origin.
//! Cache only the formatted minute. A change of the OS time invalidates it.
use crate::taskbar::calendar::Date;
use std::sync::Mutex;
use windows::{
    Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        Globalization::*,
        System::{
            SystemInformation::GetLocalTime,
            Time::{
                FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
                TzSpecificLocalTimeToSystemTime,
            },
        },
    },
    core::{PCWSTR, w},
};

fn locale(uk: bool) -> PCWSTR {
    if uk { w!("uk-UA") } else { w!("en-US") }
}
fn value(f: impl FnOnce(&mut [u16]) -> i32) -> Option<String> {
    let mut out = [0u16; 160];
    let n = f(&mut out);
    (n > 1).then(|| String::from_utf16_lossy(&out[..n as usize - 1]))
}

pub fn week_start() -> u16 {
    value(|out| unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IFIRSTDAYOFWEEK, Some(out)) })
        .and_then(|v| v.parse().ok())
        .filter(|&n| n < 7)
        .unwrap_or(0)
}

pub fn weekday(uk: bool, day: u16) -> String {
    value(|out| unsafe {
        GetLocaleInfoEx(
            locale(uk),
            LOCALE_SSHORTESTDAYNAME1 + u32::from(day % 7),
            Some(out),
        )
    })
    .unwrap_or_else(|| (day % 7 + 1).to_string())
}

fn date_text(date: Date, uk: bool, format: PCWSTR) -> String {
    let (year, month, day) = date.ymd();
    let value_date = SYSTEMTIME {
        wYear: year,
        wMonth: month,
        wDay: day,
        ..Default::default()
    };
    value(|out| unsafe {
        GetDateFormatEx(
            locale(uk),
            ENUM_DATE_FORMATS_FLAGS(0),
            Some(&value_date),
            format,
            Some(out),
            PCWSTR::null(),
        )
    })
    .unwrap_or_else(|| format!("{year:04}-{month:02}-{day:02}"))
}

pub fn month(date: Date, uk: bool) -> String {
    alone(date_text(date, uk, w!("MMMM yyyy")))
}
/// The same without its year.
pub fn month_name(date: Date, uk: bool) -> String {
    // Without a day the name of the month stands in its first case.
    alone(date_text(date, uk, w!("MMMM")))
}
/// Ukrainian names of months and days begin with a small letter, but not in a
/// line of their own.
fn alone(text: String) -> String {
    let mut rest = text.chars();
    let first = rest.next().into_iter().flat_map(char::to_uppercase);
    first.chain(rest).collect()
}
/// The local day and time of a moment in seconds since 1970, for example
/// "20 November 2026, 15:00".
pub fn moment(seconds: u64, uk: bool) -> Option<String> {
    let (date, here) = here(seconds)?;
    let date = date_text(date, uk, w!("d MMMM yyyy"));
    Some(format!("{date}, {:02}:{:02}", here.wHour, here.wMinute))
}

/// The time between two moments in seconds since 1970. Up to an hour ago only
/// the clock is named, with its seconds: "13:26:15 – 13:26:30". Otherwise
/// "20 Dec, 13:24 – 13:30". The same moment twice is named once.
pub fn span(from: u64, to: u64, uk: bool, near: bool) -> Option<String> {
    let text = |seconds, day: bool| {
        let (date, at) = here(seconds)?;
        let clock = format!("{:02}:{:02}", at.wHour, at.wMinute);
        Some(match (near, day) {
            (true, _) => format!("{clock}:{:02}", at.wSecond),
            (false, true) => format!("{}, {clock}", date_text(date, uk, w!("d MMM"))),
            (false, false) => clock,
        })
    };
    let first = text(from, true)?;
    if from == to {
        return Some(first);
    }
    let other = here(from)?.0 != here(to)?.0;
    Some(format!("{first} – {}", text(to, other)?))
}

/// The name of one moment on a time axis: "13:26", or "20 Dec" for whole days.
pub fn mark(seconds: u64, uk: bool, days: bool) -> Option<String> {
    let (date, at) = here(seconds)?;
    Some(if days {
        date_text(date, uk, w!("d MMM"))
    } else {
        format!("{:02}:{:02}", at.wHour, at.wMinute)
    })
}

/// The local day of a moment.
pub fn date(seconds: u64) -> Option<Date> {
    Some(here(seconds)?.0)
}

/// The same with the hour of that day.
pub fn day(seconds: u64) -> Option<(Date, u16)> {
    let (date, at) = here(seconds)?;
    Some((date, at.wHour))
}

/// The moment when a local day begins.
pub fn midnight(date: Date) -> Option<u64> {
    let (year, month, day) = date.ymd();
    let here = SYSTEMTIME {
        wYear: year,
        wMonth: month,
        wDay: day,
        ..Default::default()
    };
    let (mut utc, mut time) = (SYSTEMTIME::default(), FILETIME::default());
    unsafe {
        TzSpecificLocalTimeToSystemTime(None, &here, &mut utc).ok()?;
        SystemTimeToFileTime(&utc, &mut time).ok()?;
    }
    let ticks = u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    (ticks / 10_000_000).checked_sub(11_644_473_600)
}

/// A day with its place in the week: "Thu, 24 Dec".
pub fn weekday_date(date: Date, uk: bool) -> String {
    date_text(date, uk, w!("ddd, d MMM"))
}

/// A day without its year: "24 Dec".
pub fn short_date(date: Date, uk: bool) -> String {
    date_text(date, uk, w!("d MMM"))
}

pub fn year(seconds: u64) -> Option<u16> {
    Some(here(seconds)?.1.wYear)
}

fn here(seconds: u64) -> Option<(Date, SYSTEMTIME)> {
    let ticks = seconds
        .checked_add(11_644_473_600)?
        .checked_mul(10_000_000)?;
    let time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut here) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        FileTimeToSystemTime(&time, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut here).ok()?;
    }
    Some((Date::new(here.wYear, here.wMonth, here.wDay)?, here))
}

/// "25 Jun 2024".
pub fn full_date(date: Date, uk: bool) -> String {
    date_text(date, uk, w!("d MMM yyyy"))
}
/// The present date as Windows writes it, and the date in words with the time.
pub fn written(uk: bool) -> Vec<String> {
    let now = unsafe { GetLocalTime() };
    let short = value(|out| unsafe {
        GetDateFormatEx(
            PCWSTR::null(),
            DATE_SHORTDATE,
            Some(&now),
            PCWSTR::null(),
            Some(out),
            PCWSTR::null(),
        )
    });
    let long = Date::new(now.wYear, now.wMonth, now.wDay).map(|date| {
        let date = date_text(date, uk, w!("d MMMM yyyy"));
        format!("{date}, {:02}:{:02}", now.wHour, now.wMinute)
    });
    short.into_iter().chain(long).collect()
}
/// "25 June 2024".
pub fn words(date: Date, uk: bool) -> String {
    date_text(date, uk, w!("d MMMM yyyy"))
}
/// "Tuesday".
pub fn day_name(date: Date, uk: bool) -> String {
    alone(date_text(date, uk, w!("dddd")))
}
pub fn long_date(date: Date, uk: bool) -> String {
    alone(date_text(date, uk, w!("dddd, d MMMM yyyy")))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    pub today: Date,
    pub clock: String,
    pub date: String,
}
type Key = (Date, u16, u16, bool);
static CACHE: Mutex<Option<(Key, Reading)>> = Mutex::new(None);

pub fn invalidate() {
    if let Ok(mut cache) = CACHE.lock() {
        *cache = None;
    }
}

/// The time now as the program writes it itself, whatever the format of Windows.
pub fn time() -> String {
    let now = unsafe { GetLocalTime() };
    format!("{:02}:{:02}", now.wHour, now.wMinute)
}

/// The same as seconds since midnight.
pub fn second() -> u32 {
    let now = unsafe { GetLocalTime() };
    let [hour, minute, second] = [now.wHour, now.wMinute, now.wSecond].map(u32::from);
    (hour * 60 + minute) * 60 + second
}

pub fn local(uk: bool) -> Option<Reading> {
    let now = unsafe { GetLocalTime() };
    let date = Date::new(now.wYear, now.wMonth, now.wDay)?;
    let key = (date, now.wHour, now.wMinute, uk);
    let mut cache = CACHE.lock().ok()?;
    if let Some((stamp, result)) = cache.as_ref()
        && *stamp == key
    {
        return Some(result.clone());
    }
    let clock = value(|out| unsafe {
        GetTimeFormatEx(
            PCWSTR::null(),
            TIME_NOSECONDS,
            Some(&now),
            PCWSTR::null(),
            Some(out),
        )
    })
    .unwrap_or_else(|| format!("{:02}:{:02}", now.wHour, now.wMinute));
    let result = Reading {
        today: date,
        clock,
        date: date_text(date, uk, w!("ddd, d MMM")),
    };
    *cache = Some((key, result.clone()));
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_mark_names_the_clock_or_the_day() {
        let noon = 1_766_232_000;
        let clock = mark(noon, true, false).unwrap();
        assert!(moment(noon, true).unwrap().ends_with(&clock));
        let day = mark(noon, true, true).unwrap();
        assert!(day.starts_with("20") && !day.contains(':'), "{day}");
    }

    #[test]
    fn the_date_is_copied_in_figures_and_in_words() {
        let year = unsafe { GetLocalTime() }.wYear;
        let texts = written(true);
        assert_eq!(texts.len(), 2);
        assert!(
            texts[0].contains(&format!("{:02}", year % 100)),
            "{texts:?}"
        );
        assert!(texts[1].contains(&year.to_string()) && texts[1].contains(':'));
    }

    #[test]
    fn locale_clock_day_labels_and_month_are_non_empty() {
        let d = Date::new(2026, 12, 20).unwrap();
        assert!(week_start() < 7);
        for uk in [true, false] {
            let r = local(uk).unwrap();
            assert!(!r.clock.trim().is_empty() && !r.date.trim().is_empty());
            let name = long_date(d, uk);
            assert!(name.contains("20") && name.contains("2026"));
            assert!(month(d, uk).contains("2026"));
            assert!(month(d, uk).starts_with(char::is_uppercase));
            assert_eq!(
                (0..7)
                    .map(|n| weekday(uk, n))
                    .collect::<std::collections::HashSet<_>>()
                    .len(),
                7
            );
        }
        invalidate();
    }
}
