//! Load of the whole computer for up to 30 days, as averages of short parts of
//! time. It never says which program was running. The file is encrypted for
//! this Windows user.
use crate::storage::{PrivateStore, Saved, Shared};
use std::{collections::BTreeMap, io};

/// Processor, memory, graphics, disk and network, in this order.
pub const METRICS: usize = 5;
/// A longer reading would hide a pause.
const LONGEST: f64 = 60.0;

pub type Store = Shared<History>;

impl Saved for History {
    const FILE: PrivateStore<Self> = PrivateStore {
        name: "load.v1",
        lock: "load.lock",
        limit: 4 * 1024 * 1024,
        encode,
        decode,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period {
    Hour,
    Day,
    Week,
    Month,
}

impl Period {
    pub const ALL: [Self; 4] = [Self::Hour, Self::Day, Self::Week, Self::Month];

    /// Seconds of the whole period.
    pub fn span(self) -> u64 {
        [3600, 86_400, 604_800, 2_592_000][self as usize]
    }

    /// Seconds of one point.
    pub fn step(self) -> u64 {
        [15, 360, 3600, 10_800][self as usize]
    }
}

/// An average weighted by the time that was really measured.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Part {
    seconds: f64,
    sum: f64,
    top: f64,
}

impl Part {
    fn add(&mut self, seconds: f64, value: f64) {
        self.top = if self.seconds > 0.0 {
            self.top.max(value)
        } else {
            value
        };
        self.seconds += seconds;
        self.sum += value * seconds;
    }
}

/// Every period keeps its own parts, so no average is made of averages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History([BTreeMap<u64, [Part; METRICS]>; Period::ALL.len()]);

#[derive(Debug, Default, PartialEq)]
pub struct Line {
    /// Unbroken runs of points. The first number goes from 0, the start of the
    /// period, to 1, now.
    pub runs: Vec<Vec<(f64, f64)>>,
    pub average: Option<f64>,
    pub top: Option<f64>,
    /// Seconds that were measured.
    pub covered: f64,
}

impl History {
    /// One reading that covers the time between two moments in Unix seconds.
    pub fn record(&mut self, from: f64, to: f64, values: [Option<f64>; METRICS]) {
        if !(from >= 0.0 && to > from && to - from <= LONGEST) {
            return;
        }
        for (period, parts) in Period::ALL.into_iter().zip(&mut self.0) {
            let step = period.step() as f64;
            for slot in (from / step) as u64..=(to / step) as u64 {
                let start = slot as f64 * step;
                let seconds = to.min(start + step) - from.max(start);
                if seconds <= 0.0 {
                    continue;
                }
                let part = parts.entry(slot).or_default();
                for (part, value) in part.iter_mut().zip(values) {
                    if let Some(value) = value.filter(|v| v.is_finite()) {
                        part.add(seconds, value);
                    }
                }
            }
        }
    }

    pub fn expire(&mut self, now: f64, days: u64) {
        for (period, parts) in Period::ALL.into_iter().zip(&mut self.0) {
            let slot = now as u64 / period.step();
            let kept = period.span().min(days * 86_400) / period.step();
            // A clock that goes back does not take the last records with it, but
            // one that was wrong for a while must not leave parts for ever. When
            // most parts are ahead of it, it is wrong now and they are right.
            let last = slot + 86_400 / period.step();
            let late = parts.range(last + 1..).count() * 2 > parts.len();
            parts.retain(|n, _| *n + kept >= slot && (late || *n <= last));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(BTreeMap::is_empty)
    }

    /// The first moment with a reading in a period, in Unix seconds.
    pub fn since(&self, period: Period, now: f64) -> Option<u64> {
        let start = (now as u64).saturating_sub(period.span()) / period.step();
        let (slot, _) = self.0[period as usize].range(start..).next()?;
        Some(slot * period.step())
    }

    pub fn line(&self, period: Period, metric: usize, now: f64) -> Line {
        let (step, span) = (period.step() as f64, period.span() as f64);
        let start = now - span;
        let place = |at: f64| ((at - start) / span).clamp(0.0, 1.0);
        let mut line = Line::default();
        let mut whole = Part::default();
        let mut last = None;
        let first = (start.max(0.0) / step) as u64;
        for (&slot, parts) in self.0[period as usize].range(first..=(now / step) as u64) {
            let part = parts[metric];
            if part.seconds <= 0.0 {
                continue;
            }
            let value = part.sum / part.seconds;
            let left = slot as f64 * step;
            // A run reaches the edges of its first and last part. This also
            // keeps a single part between two gaps visible.
            if last.is_none_or(|n| n + 1 != slot) {
                line.runs.push(vec![(place(left), value)]);
            } else if let Some(run) = line.runs.last_mut() {
                run.pop();
            }
            if let Some(run) = line.runs.last_mut() {
                run.push((place(left + step / 2.0), value));
                run.push((place(left + step), value));
            }
            last = Some(slot);
            whole.top = whole.top.max(part.top);
            // After the clock went back the same part is measured twice.
            let seconds = part.seconds.min(step);
            whole.sum += value * seconds;
            whole.seconds += seconds;
        }
        if whole.seconds > 0.0 {
            line.average = Some(whole.sum / whole.seconds);
            line.top = Some(whole.top);
            line.covered = whole.seconds;
        }
        line
    }
}

fn encode(data: &History) -> String {
    use std::fmt::Write;
    let mut text = String::from("load.v1\n");
    for (level, parts) in data.0.iter().enumerate() {
        for (slot, parts) in parts {
            let _ = write!(text, "{level}\t{slot}");
            for p in parts {
                // The shortest form of a number that reads back as the same.
                let _ = write!(text, "\t{}\t{}\t{}", p.seconds, p.sum, p.top);
            }
            text.push('\n');
        }
    }
    text
}

fn decode(bytes: &[u8]) -> io::Result<History> {
    let parse = || {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut lines = text.strip_suffix('\n')?.split('\n');
        if lines.next()? != "load.v1" {
            return None;
        }
        let mut data = History::default();
        for line in lines {
            let mut items = line.split('\t');
            let level: usize = items.next()?.parse().ok()?;
            let slot: u64 = items.next()?.parse().ok()?;
            let mut parts = [Part::default(); METRICS];
            for part in &mut parts {
                let mut number = || {
                    let n: f64 = items.next()?.parse().ok()?;
                    (n.is_finite() && n >= 0.0).then_some(n)
                };
                *part = Part {
                    seconds: number()?,
                    sum: number()?,
                    top: number()?,
                };
            }
            // A far slot would overflow when it is turned into seconds.
            if items.next().is_some()
                || slot > u64::from(u32::MAX)
                || data.0.get_mut(level)?.insert(slot, parts).is_some()
            {
                return None;
            }
        }
        Some(data)
    };
    parse().ok_or_else(|| io::ErrorKind::InvalidData.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: [Option<f64>; METRICS] = [None; METRICS];

    fn cpu(value: f64) -> [Option<f64>; METRICS] {
        let mut values = NONE;
        values[0] = Some(value);
        values
    }

    #[test]
    fn an_average_follows_the_measured_time_and_a_peak_stays() {
        let mut data = History::default();
        data.record(3600.0, 3610.0, cpu(20.0));
        data.record(3610.0, 3615.0, cpu(80.0));
        for period in Period::ALL {
            let line = data.line(period, 0, 3620.0);
            assert_eq!((line.average, line.top), (Some(40.0), Some(80.0)));
            assert_eq!((line.covered, line.runs.len()), (15.0, 1));
        }
        assert_eq!(data.line(Period::Hour, 1, 3620.0), Line::default());
        assert_eq!(data.since(Period::Hour, 3620.0), Some(3600));
    }

    #[test]
    fn every_period_has_whole_steps() {
        assert!(Period::ALL.iter().all(|p| p.span() % p.step() == 0));
        assert_eq!(
            Period::ALL.map(|p| p.span() / p.step()),
            [240, 240, 168, 240]
        );
    }

    #[test]
    fn a_reading_is_split_at_the_edge_and_a_pause_leaves_a_gap() {
        let mut data = History::default();
        data.record(10.0, 20.0, cpu(50.0));
        let parts = &data.0[0];
        assert_eq!((parts[&0][0].seconds, parts[&1][0].seconds), (5.0, 5.0));
        assert_eq!(data.line(Period::Hour, 0, 3600.0).runs.len(), 1);
        // The part between 30 and 45 has no reading.
        data.record(46.0, 50.0, cpu(70.0));
        // Longer than a reading can be, backwards and before 1970.
        data.record(100.0, 200.0, cpu(1.0));
        data.record(300.0, 290.0, cpu(1.0));
        data.record(-5.0, 5.0, cpu(1.0));
        let runs = data.line(Period::Hour, 0, 3600.0).runs;
        assert_eq!(runs.len(), 2);
        // The single part is as wide as its time.
        let (left, right) = (runs[1][0].0, runs[1][2].0);
        assert!(((right - left) - 15.0 / 3600.0).abs() < 1e-9);
        assert!(runs.iter().flatten().all(|p| (0.0..=1.0).contains(&p.0)));
    }

    #[test]
    fn a_clock_moved_either_way_counts_no_time_twice_and_loses_nothing() {
        let mut data = History::default();
        let minutes = |data: &mut History, from: f64, load: f64| {
            for n in 0..30 {
                let at = from + f64::from(n) * 60.0;
                data.record(at, at + 60.0, cpu(load));
            }
        };
        let start = 1_800_000_000.0;
        minutes(&mut data, start, 20.0);
        let before = data.line(Period::Hour, 0, start + 1800.0);
        assert_eq!((before.covered, before.average), (1800.0, Some(20.0)));

        // Back by half an hour: the same half hour is measured again.
        data.expire(start, 30);
        minutes(&mut data, start, 40.0);
        let again = data.line(Period::Hour, 0, start + 1800.0);
        assert_eq!((again.covered, again.average), (1800.0, Some(30.0)));
        assert_eq!((again.top, again.runs.len()), (Some(40.0), 1));

        // Forward by ten minutes: a gap, not a line of zeros.
        minutes(&mut data, start + 2400.0, 40.0);
        let later = data.line(Period::Hour, 0, start + 4200.0);
        assert_eq!((later.covered, later.runs.len()), (3000.0, 2));
        assert!(later.runs.iter().flatten().all(|p| p.1 >= 30.0));

        // What is ahead of the clock is not shown, but it is still there.
        data.expire(start + 1800.0, 30);
        let now = data.line(Period::Hour, 0, start + 1800.0 - 1.0);
        assert_eq!(now.covered, 1800.0);
        assert_eq!(data.line(Period::Hour, 0, start + 4200.0), later);
        // A clock that is far behind does not take them either, and one that
        // was far ahead leaves nothing.
        let mut whole = data.clone();
        data.expire(start - 200_000.0, 30);
        assert!(data == whole);
        minutes(&mut data, start + 9_000_000.0, 40.0);
        data.expire(start + 4200.0, 30);
        whole.expire(start + 4200.0, 30);
        assert!(data == whole);
    }

    #[test]
    fn old_parts_expire_and_text_gives_back_the_same_numbers() {
        let mut data = History::default();
        let mut values = cpu(1.0 / 3.0);
        values[4] = Some(9.4e6);
        data.record(1_000_000.1, 1_000_007.7, values);
        assert_eq!(decode(encode(&data).as_bytes()).unwrap(), data);
        data.expire(1_000_000.0 + 7200.0, 30);
        assert!(data.0[0].is_empty() && !data.0[1].is_empty());
        let mut short = data.clone();
        short.expire(1_000_000.0 + 200_000.0, 1);
        data.expire(1_000_000.0 + 200_000.0, 30);
        assert!(short.is_empty() && !data.is_empty());
        data.expire(1_000_000.0 + 2_700_000.0, 30);
        assert!(data.is_empty());
        for text in [
            "",
            "load.v1",
            "load.v2\n",
            "load.v1\n0\t1\t1\t1\t1\n",
            "load.v1\n9\t1\t1\t1\t1\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\n",
            "load.v1\n0\t1\tNaN\t1\t1\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\n",
            "load.v1\n0\t1\t-1\t1\t1\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\n",
        ] {
            assert!(decode(text.as_bytes()).is_err(), "{text:?}");
        }
    }

    #[test]
    fn a_smaller_file_after_a_pause_still_has_every_chart() {
        let mut data = History::default();
        let mut at = 1_800_000_007.0;
        for n in 0..180 {
            data.record(at, at + 10.0, cpu(f64::from(n % 90)));
            at += 10.0;
        }
        let whole = encode(&data).len();
        for hours in [0.0, 0.3, 0.8, 1.0, 5.0, 23.7, 25.0, 170.0, 719.0] {
            let now = at + hours * 3600.0;
            let mut kept = data.clone();
            kept.expire(now, 30);
            for period in Period::ALL {
                assert_eq!(kept.line(period, 0, now), data.line(period, 0, now));
            }
            assert_eq!(kept.line(Period::Month, 0, now).covered, 1800.0);
            assert!(hours < 1.0 || encode(&kept).len() < whole / 4);
        }
    }

    #[test]
    fn thirty_full_days_fit_into_the_file() {
        let mut data = History::default();
        let values = [Some(100.0 / 3.0); METRICS];
        let mut at = 1_800_000_000.0;
        for _ in 0..30 * 24 * 60 {
            data.record(at, at + 60.0, values);
            at += 60.0;
        }
        data.expire(at, 30);
        let size = encode(&data).len() as u64;
        assert!(size < <History as Saved>::FILE.limit / 4, "{size}");
    }
}
