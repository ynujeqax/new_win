//! How busy the disks are, from the numbers that Windows keeps for each of them.
//! Its performance counters have the same numbers and are slower to ask.
use super::Disk;
use crate::native::{
    hardware::{self, Work},
    loads,
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use windows::Win32::Storage::FileSystem::GetLogicalDrives;

/// Two disks can exchange their letters, which nothing else tells.
const KNOWN: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(in crate::native) struct Disks {
    /// By its path, as another disk can come under the same number.
    last: HashMap<String, Work>,
    letters: Vec<(char, Vec<u32>)>,
    /// When the letters were read and which there were.
    read: Option<(Instant, u32)>,
}

impl Disks {
    /// Since the last reading, in the order of the numbers. A disk has its first
    /// values with its second reading.
    pub(in crate::native) fn read(&mut self) -> Vec<Disk> {
        let work = hardware::disk_work();
        let drives = unsafe { GetLogicalDrives() };
        let good = |(at, before): (Instant, u32)| before == drives && at.elapsed() < KNOWN;
        let known = work.len() == self.last.len()
            && work.iter().all(|now| self.last.contains_key(&now.path));
        if !known || !self.read.is_some_and(good) {
            self.letters = hardware::disk_letters();
            self.read = Some((Instant::now(), drives));
        }
        let mut disks: Vec<(u32, Disk)> = Vec::new();
        for now in &work {
            if let Some(before) = self.last.get(&now.path) {
                disks.push((now.number, rates(self.name(now.number), before, now)));
            }
        }
        disks.sort_by_key(|(number, _)| *number);
        self.last = work
            .into_iter()
            .map(|now| (now.path.clone(), now))
            .collect();
        disks.into_iter().map(|(_, disk)| disk).collect()
    }

    /// The number and the letters, as the performance counters name a disk.
    fn name(&self, number: u32) -> String {
        let mut name = number.to_string();
        for (letter, disks) in &self.letters {
            if disks.contains(&number) {
                name.extend([' ', *letter, ':']);
            }
        }
        name
    }
}

fn rates(name: String, before: &Work, now: &Work) -> Disk {
    let passed = now.at.saturating_duration_since(before.at).as_secs_f64();
    // The clock of the computer can be set between the two moments.
    let (idle, moment) = now.times();
    let steps = moment - before.times().1;
    let real = (passed * 1e7) as i64;
    let steps = if (steps - real).abs() < real / 10 {
        steps
    } else {
        real
    };
    let (now, before) = (&now.counts, &before.counts);
    // The numbers start again when the driver does.
    let rate =
        |now: i64, before: i64| (passed > 0.0).then(|| (now - before).max(0) as f64 / passed);
    let count = |now: u32, before: u32| f64::from(now.wrapping_sub(before));
    let transfers =
        count(now.ReadCount, before.ReadCount) + count(now.WriteCount, before.WriteCount);
    let time = now.ReadTime - before.ReadTime + now.WriteTime - before.WriteTime;
    Disk {
        name,
        active: loads::busy((idle, steps), (before.IdleTime, 0)),
        read: rate(now.BytesRead, before.BytesRead),
        write: rate(now.BytesWritten, before.BytesWritten),
        seconds_per_transfer: Some(if transfers > 0.0 {
            time.max(0) as f64 / 1e7 / transfers
        } else {
            0.0
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Ioctl::DISK_PERFORMANCE;

    #[test]
    fn rates_need_two_moments_and_survive_a_new_clock_and_a_new_driver() {
        let start = Instant::now();
        let work = |seconds: u64, clock: i64, counts: DISK_PERFORMANCE| Work {
            path: "a".into(),
            number: 0,
            at: start + Duration::from_secs(seconds),
            counts: DISK_PERFORMANCE {
                QueryTime: clock,
                ..counts
            },
        };
        let first = DISK_PERFORMANCE {
            BytesRead: 1000,
            BytesWritten: 500,
            ReadTime: 10_000,
            WriteTime: 0,
            IdleTime: 5_000_000,
            ReadCount: u32::MAX,
            WriteCount: 7,
            ..Default::default()
        };
        let second = DISK_PERFORMANCE {
            BytesRead: 5000,
            BytesWritten: 2500,
            ReadTime: 30_000,
            WriteTime: 20_000,
            IdleTime: 20_000_000,
            ReadCount: 1,
            WriteCount: 9,
            ..Default::default()
        };
        let wanted = Disk {
            name: "0".into(),
            active: Some(25.0),
            read: Some(2000.0),
            write: Some(1000.0),
            seconds_per_transfer: Some(0.001),
        };
        let before = work(0, 100, first);
        let rates = |now: &Work| rates("0".into(), &before, now);
        assert_eq!(rates(&work(2, 20_000_100, second)), wanted);
        // Somebody has set the clock back by an hour.
        assert_eq!(rates(&work(2, -36_000_000_000, second)), wanted);
        let new = rates(&work(2, 20_000_100, Default::default()));
        assert_eq!((new.read, new.write), (Some(0.0), Some(0.0)));
        assert_eq!(rates(&work(0, 100, first)).read, None);
    }

    #[test]
    fn a_disk_is_called_by_its_number_and_all_its_letters() {
        let disks = Disks {
            letters: vec![('C', vec![0]), ('D', vec![0]), ('E', vec![2, 10])],
            ..Default::default()
        };
        assert_eq!(disks.name(0), "0 C: D:");
        assert_eq!(
            (disks.name(1), disks.name(10)),
            ("1".into(), "10 E:".into())
        );
    }
}
