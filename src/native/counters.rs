//! Counters of a set that a driver gives, asked for without PDH. That library
//! first reads the names of all counters of Windows, which takes a tenth of a
//! second in every process, and then twice as long for each answer.
use windows::{
    Win32::{
        Foundation::{ERROR_NO_DATA, ERROR_NOT_ENOUGH_MEMORY, ERROR_SUCCESS, HANDLE},
        System::Performance::*,
    },
    core::{GUID, PCWSTR},
};

pub(super) struct Set {
    query: HANDLE,
    buffer: Vec<u64>,
}

// A query has no thread affinity. It is only ever used by one worker at a time.
unsafe impl Send for Set {}

impl Drop for Set {
    fn drop(&mut self) {
        unsafe { PerfCloseQueryHandle(self.query) };
    }
}

impl Set {
    /// One counter of every instance. The numbers are those of the manifest that
    /// the driver has registered. None when Windows knows no such set.
    pub(super) fn open(set: GUID, counter: u32) -> Option<Self> {
        Self::of(set, &[counter], "*")
    }

    /// Several counters of one instance or, with a star, of all of them.
    pub(super) fn of(set: GUID, counters: &[u32], instance: &str) -> Option<Self> {
        /// The name of the wanted instances follows, in cells of eight bytes.
        #[repr(C)]
        struct Wanted(PERF_COUNTER_IDENTIFIER, [u16; 8]);
        let mut query = HANDLE::default();
        if unsafe { PerfOpenQueryHandle(PCWSTR::null(), &mut query) } != ERROR_SUCCESS.0 {
            return None;
        }
        let opened = Self {
            query,
            buffer: Vec::new(),
        };
        let mut name = [0; 8];
        // A zero has to stay at the end.
        for (to, from) in name[..7].iter_mut().zip(instance.encode_utf16()) {
            *to = from;
        }
        let wanted = |&counter: &u32| {
            let id = PERF_COUNTER_IDENTIFIER {
                CounterSetGuid: set,
                Size: size_of::<Wanted>() as u32,
                CounterId: counter,
                InstanceId: u32::MAX,
                ..Default::default()
            };
            Wanted(id, name)
        };
        let mut all: Vec<Wanted> = counters.iter().map(wanted).collect();
        let size = size_of_val(&all[..]) as u32;
        let code = unsafe { PerfAddCounters(query, all.as_mut_ptr().cast(), size) };
        let known = all.iter().all(|w| w.0.Status == ERROR_SUCCESS.0);
        (code == ERROR_SUCCESS.0 && known).then_some(opened)
    }

    /// Gives the name and the number of every instance, and answers with the
    /// moment in units of 100 ns, which has a beginning of its own.
    pub(super) fn read(&mut self, mut each: impl FnMut(&[u16], u64)) -> Option<f64> {
        self.read_all(|_, name, number| each(name, number))
    }

    /// The same with the place that the counter has among the wanted ones. An
    /// instance that was asked for by its name comes without it.
    pub(super) fn read_all(&mut self, each: impl FnMut(usize, &[u16], u64)) -> Option<f64> {
        let mut filled = 0;
        // The set of instances can grow between the two calls.
        for _ in 0..4 {
            let size = size_of_val(&self.buffer[..]) as u32;
            let to = (size > 0).then_some(self.buffer.as_mut_ptr().cast());
            let code = unsafe { PerfQueryCounterData(self.query, to, size, &mut filled) };
            if code == ERROR_NOT_ENOUGH_MEMORY.0 {
                // Some room for the next programs.
                self.buffer.resize(filled as usize / 7 + 1, 0);
                continue;
            }
            if code != ERROR_SUCCESS.0 {
                return None;
            }
            let cells = self.buffer.as_ptr().cast::<u32>();
            let count = (filled as usize / 4).min(self.buffer.len() * 2);
            return parse(unsafe { std::slice::from_raw_parts(cells, count) }, each);
        }
        None
    }
}

/// The answer for each counter, one after the other. Everything in it has whole
/// cells of four bytes.
fn parse(cells: &[u32], mut each: impl FnMut(usize, &[u16], u64)) -> Option<f64> {
    let cell = |at: usize| cells.get(at).copied();
    let long = |at: usize| Some(u64::from(cell(at)?) | u64::from(cell(at + 1)?) << 32);
    // PERF_COUNTER_DATA begins with the size of the number.
    let number = |at: usize| {
        Some(match cell(at)? {
            4 => Some(u64::from(cell(at + 2)?)),
            8 => Some(long(at + 2)?),
            _ => None,
        })
    };
    // PERF_DATA_HEADER has the moment and how often the clock ticks a second.
    let (counters, at, ticks) = (cell(1)?, long(2)?, long(6)?);
    let mut block = size_of::<PERF_DATA_HEADER>() / 4;
    for counter in 0..counters as usize {
        // PERF_COUNTER_HEADER with the size of all that belongs to the counter.
        let (status, kind) = (cell(block)?, PerfCounterDataType(cell(block + 1)? as i32));
        let mut next = block + size_of::<PERF_COUNTER_HEADER>() / 4;
        block += (cell(block + 2)? as usize / 4).max(4);
        match kind {
            // The set is there, but now nothing that it could count.
            _ if status == ERROR_NO_DATA.0 => continue,
            _ if status != ERROR_SUCCESS.0 => return None,
            PERF_SINGLE_COUNTER => {
                if let Some(n) = number(next)? {
                    each(counter, &[], n);
                }
            }
            PERF_MULTIPLE_INSTANCES => {
                // PERF_MULTI_INSTANCES.
                let count = cell(next + 1)?;
                next += 2;
                for _ in 0..count {
                    // PERF_INSTANCE_HEADER with the name, then the number. Each
                    // begins with its size.
                    let data = next + (cell(next)? as usize / 4).max(2);
                    let name = cells.get(next + 2..data)?;
                    let name =
                        unsafe { std::slice::from_raw_parts(name.as_ptr().cast(), name.len() * 2) };
                    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
                    if let Some(n) = number(data)? {
                        each(counter, &name[..end], n);
                    }
                    next = data + (cell(data + 1)? as usize / 4).max(2);
                }
            }
            _ => return None,
        }
    }
    (ticks > 0).then(|| at as f64 * 1e7 / ticks as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_read_to_its_end_and_a_cut_one_is_refused() {
        let mut cells = vec![0, 2, 300, 0, 0, 0, 100, 0, 0, 0, 0, 0];
        // One instance that was asked for by its name, with a short number.
        cells.extend([0, PERF_SINGLE_COUNTER.0 as u32, 28, 0, 4, 12, 7]);
        cells.extend([0, PERF_MULTIPLE_INSTANCES.0 as u32, 84, 0, 0, 2]);
        // "ab" with the number 5, and "c" with 2 to the power of 32.
        cells.extend([16, 7, 0x0062_0061, 0, 8, 16, 5, 0]);
        cells.extend([12, 8, 0x63, 8, 16, 0, 1]);
        let read = |cells: &[u32]| {
            let mut found = Vec::new();
            let at = parse(cells, |counter, name, n| {
                found.push((counter, String::from_utf16_lossy(name), n))
            });
            (at, found)
        };
        let all = vec![
            (0, String::new(), 7),
            (1, "ab".to_owned(), 5),
            (1, "c".to_owned(), 1 << 32),
        ];
        assert_eq!(read(&cells), (Some(3e7), all.clone()));
        assert_eq!(read(&cells[..cells.len() - 1]), (None, all[..2].to_vec()));
        // The first counter has nothing to count now, which is no failure.
        cells[12] = ERROR_NO_DATA.0;
        assert_eq!(read(&cells), (Some(3e7), all[1..].to_vec()));
        // Windows says that the set is gone.
        cells[12] = 1168;
        assert_eq!(read(&cells), (None, Vec::new()));
        assert_eq!(read(&[]), (None, Vec::new()));
    }

    #[test]
    fn a_set_that_nobody_gives_is_not_opened() {
        assert!(Set::open(GUID::from_u128(1), 1).is_none());
    }
}
