//! When this computer was on, asleep and failed during the last days.
use new_win::{
    native::{
        absence::{Absence, Kind},
        clock,
        failures::Failure,
    },
    taskbar::calendar::Date,
};

/// One local day. Its parts run from 0 at midnight to 1 at the next one.
#[derive(Debug, PartialEq)]
pub(super) struct Day {
    pub date: Date,
    /// The computer was on, or asleep when the last value is true.
    pub spans: Vec<(f32, f32, bool)>,
    pub failures: Vec<f32>,
    /// Seconds without sleep. None before anything is known.
    pub on: Option<u64>,
}

/// The last local days with their first and last second, today first.
pub(super) fn dates(now: u64, count: i16) -> Vec<(Date, f64, f64)> {
    let Some(today) = clock::date(now) else {
        return Vec::new();
    };
    (0..count)
        .filter_map(|n| {
            let date = today.by(-n)?;
            let end = clock::midnight(date.by(1)?)?;
            Some((date, clock::midnight(date)? as f64, end as f64))
        })
        .collect()
}

/// Everything between `known` and `now` that has no other name was a time with
/// the computer on.
pub(super) fn days(
    dates: &[(Date, f64, f64)],
    (known, now): (f64, f64),
    absences: &[Absence],
    failures: &[Failure],
) -> Vec<Day> {
    let mut away: Vec<_> = absences
        .iter()
        .map(|a| (a.from, a.to, a.kind == Kind::Asleep))
        .chain(
            failures
                .iter()
                .filter_map(|f| Some((f.at, f.until?, false))),
        )
        .collect();
    away.sort_by(|a, b| a.0.total_cmp(&b.0));
    let stops = |f: &&Failure| f.stops();
    let one = |&(date, from, to): &(Date, f64, f64)| {
        let part = |at: f64| ((at - from) / (to - from)) as f32;
        let (start, end) = (from.max(known), to.min(now));
        let mut spans = Vec::new();
        let mut on = 0.0;
        let mut at = start;
        let mut push = |a: f64, b: f64, asleep: bool| {
            if b > a {
                on += if asleep { 0.0 } else { b - a };
                spans.push((part(a), part(b), asleep));
            }
        };
        for &(gone, back, asleep) in &away {
            let (gone, back) = (gone.clamp(start, end.max(start)), back.min(end));
            push(at, gone, false);
            if asleep {
                push(gone.max(at), back, true);
            }
            at = at.max(back);
        }
        push(at, end, false);
        Day {
            date,
            spans,
            failures: failures
                .iter()
                .filter(stops)
                .filter(|f| (from..to).contains(&f.at))
                .map(|f| part(f.at))
                .collect(),
            on: (end > start).then_some(on as u64),
        }
    };
    dates.iter().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::native::failures;

    #[test]
    fn a_day_is_on_between_its_absences_and_nothing_is_said_before_the_records() {
        let date = |day| Date::new(2026, 12, day).unwrap();
        // Days of a thousand seconds.
        let dates = [
            (date(24), 3000.0, 4000.0),
            (date(23), 2000.0, 3000.0),
            (date(22), 1000.0, 2000.0),
            (date(21), 0.0, 1000.0),
        ];
        let absence = |kind, from, to| Absence { kind, from, to };
        let absences = [
            absence(Kind::Off, 1750.0, 2250.0),
            absence(Kind::Asleep, 2500.0, 2750.0),
        ];
        let failure = failures::Failure {
            kind: failures::Kind::Stopped,
            at: 3250.0,
            until: Some(3500.0),
        };
        let found = days(&dates, (1500.0, 3750.0), &absences, &[failure]);
        let spans: Vec<_> = found.iter().map(|d| d.spans.clone()).collect();
        assert_eq!(
            spans,
            [
                vec![(0.0, 0.25, false), (0.5, 0.75, false)],
                vec![(0.25, 0.5, false), (0.5, 0.75, true), (0.75, 1.0, false)],
                vec![(0.5, 0.75, false)],
                vec![],
            ]
        );
        let on: Vec<_> = found.iter().map(|d| d.on).collect();
        assert_eq!(on, [Some(500), Some(500), Some(250), None]);
        assert_eq!(found[0].failures, [0.25]);
        assert!(found[1..].iter().all(|d| d.failures.is_empty()));
    }

    #[test]
    fn the_last_days_follow_each_other_without_a_gap() {
        // The night of 25 October 2026 has an hour more in Ukraine.
        let dates = dates(1_793_000_000, 7);
        assert_eq!(dates.len(), 7);
        for pair in dates.windows(2) {
            assert_eq!(pair[1].2, pair[0].1);
            assert!((82_800.0..=90_000.0).contains(&(pair[0].2 - pair[0].1)));
        }
    }
}
