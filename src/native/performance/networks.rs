//! What the network adapters send and receive. Windows answers its performance
//! counters for all adapters at once and asks each driver, also where nothing is
//! connected, which took longer than all other counters together. So the bytes
//! of each connected one are read directly. The adapters and their names are
//! those of the counters, which are asked only where the list of all interfaces
//! leaves a doubt.
use super::{Network, Query, Values};
use crate::native::adapters;
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, NO_ERROR},
        NetworkManagement::{IpHelper::*, Ndis::*},
        Networking::WinSock::AF_UNSPEC,
    },
    core::w,
};

/// So long the list of adapters is good when Windows tells of no change.
const KNOWN: Duration = Duration::from_secs(30);

/// Grows when an adapter comes, goes or changes.
static CHANGES: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn changed(
    _: *const core::ffi::c_void,
    _: *const MIB_IPINTERFACE_ROW,
    _: MIB_NOTIFICATION_TYPE,
) {
    CHANGES.fetch_add(1, Relaxed);
}

/// An adapter that can be asked directly.
struct Link {
    /// The number that Windows gave it.
    id: u64,
    /// Received and sent until this moment.
    bytes: Option<(Instant, [u64; 2])>,
}

pub(super) struct Networks {
    /// Received, sent and the speed. Only where the counters were needed.
    counters: Option<Query>,
    /// By the names that the counters give. None where it is not clear which
    /// adapter has the name, so that only the counters know its values.
    links: BTreeMap<String, Option<Link>>,
    /// When the adapters were listed and how many changes there were before.
    read: Option<(Instant, u32)>,
    notice: HANDLE,
}

// The number of the notice belongs to no thread.
unsafe impl Send for Networks {}

impl Drop for Networks {
    fn drop(&mut self) {
        if !self.notice.is_invalid() {
            let _ = unsafe { CancelMibChangeNotify2(self.notice) };
        }
    }
}

impl Networks {
    pub(super) fn open() -> Self {
        let mut notice = HANDLE::default();
        let told =
            unsafe { NotifyIpInterfaceChange(AF_UNSPEC, Some(changed), None, false, &mut notice) };
        Self {
            counters: None,
            links: BTreeMap::new(),
            read: None,
            notice: if told == NO_ERROR {
                notice
            } else {
                HANDLE::default()
            },
        }
    }

    pub(super) fn read(&mut self) -> Vec<Network> {
        let changes = CHANGES.load(Relaxed);
        let good = |(at, before): (Instant, u32)| before == changes && at.elapsed() < KNOWN;
        let mut good = self.read.is_some_and(good);
        if good && !self.links.is_empty() && self.links.values().all(Option::is_some) {
            if let Some(all) = self.ask() {
                return all;
            }
            good = false;
        }
        if !good {
            let rows = table();
            if let Some(names) = clear(&rows) {
                self.read = Some((Instant::now(), changes));
                self.link(names.into_iter().map(|(name, id)| (name, Some(id))));
                // One that has gone in this moment is left out.
                let links = self.links.iter_mut();
                return links
                    .filter_map(|(name, link)| link.as_mut()?.ask(name))
                    .collect();
            }
        }
        let counted = self.count();
        if !good || !counted.iter().map(|n| &n.name).eq(self.links.keys()) {
            self.read = Some((Instant::now(), changes));
            self.find(&counted);
        }
        // The counters compare with the moment when they were read last, which
        // can be long ago, so the values that can be asked for are better.
        let links = self.links.iter_mut();
        let asked = links.map(|(name, link)| link.as_mut()?.ask(name));
        let all = counted.into_iter().zip(asked);
        all.map(|(counted, asked)| asked.unwrap_or(counted))
            .collect()
    }

    /// Every adapter directly. None when one of them is gone.
    fn ask(&mut self) -> Option<Vec<Network>> {
        let links = self.links.iter_mut();
        links.map(|(name, link)| link.as_mut()?.ask(name)).collect()
    }

    /// What the performance counters say, in the order of the names.
    fn count(&mut self) -> Vec<Network> {
        if self.counters.is_none() {
            self.counters = Query::open(&[
                w!(r"\Network Interface(*)\Bytes Received/sec"),
                w!(r"\Network Interface(*)\Bytes Sent/sec"),
                w!(r"\Network Interface(*)\Current Bandwidth"),
            ]);
        }
        let all = self.counters.as_mut().and_then(Query::read);
        let Some(Ok([received, sent, bandwidth])) = all.map(<[Values; 3]>::try_from) else {
            return Vec::new();
        };
        bandwidth
            .into_iter()
            .map(|(name, bits)| Network {
                received: received.get(&name).copied(),
                sent: sent.get(&name).copied(),
                bits_per_second: Some(bits),
                name,
            })
            .collect()
    }

    /// Looks for the adapters that the counters name.
    fn find(&mut self, counted: &[Network]) {
        let rows = table();
        self.link(counted.iter().map(|Network { name, .. }| {
            let mut own = rows.iter().filter(|r| adapters::counted(&r.name, name));
            // Two devices of the same kind can share a name.
            let (first, other) = (own.next(), own.next());
            let id = first.filter(|_| other.is_none()).map(|row| row.id);
            (name.clone(), id)
        }));
    }

    /// Goes on with the adapters that were known before.
    fn link(&mut self, all: impl Iterator<Item = (String, Option<u64>)>) {
        let mut before = std::mem::take(&mut self.links);
        let links = all.map(|(name, id)| {
            let before = before.remove(&name).flatten();
            let link = id.map(|id| match before {
                Some(link) if link.id == id => link,
                _ => Link { id, bytes: None },
            });
            (name, link)
        });
        self.links = links.collect();
    }
}

impl Link {
    fn ask(&mut self, name: &str) -> Option<Network> {
        let mut row = MIB_IF_ROW2 {
            InterfaceLuid: NET_LUID_LH { Value: self.id },
            ..Default::default()
        };
        if unsafe { GetIfEntry2Ex(MibIfEntryNormalWithoutStatistics, &mut row) } != NO_ERROR {
            return None;
        }
        // Without a link the bytes stay as they are, and only the driver knows
        // them.
        let up = row.OperStatus == IfOperStatusUp;
        if (up || self.bytes.is_none()) && unsafe { GetIfEntry2(&mut row) } != NO_ERROR {
            return None;
        }
        let at = Instant::now();
        let before = self.bytes;
        let now = match before {
            Some((_, bytes)) if !up => bytes,
            _ => [row.InOctets, row.OutOctets],
        };
        self.bytes = Some((at, now));
        // The driver counts from zero when it starts again.
        let rate = |n: usize| {
            let (then, bytes) = before?;
            let passed = at.duration_since(then).as_secs_f64();
            (passed > 0.0).then(|| now[n].saturating_sub(bytes[n]) as f64 / passed)
        };
        Some(Network {
            name: name.into(),
            received: rate(0),
            sent: rate(1),
            // The largest number means that the speed is not known.
            bits_per_second: Some(match row.TransmitLinkSpeed {
                u64::MAX => 0.0,
                bits => bits as f64,
            }),
        })
    }
}

/// One of all interfaces.
struct Row {
    name: String,
    id: u64,
    /// Belongs to a device, or to a driver that says so.
    hardware: bool,
    /// Stands over an adapter and repeats its traffic.
    filter: bool,
    here: bool,
}

/// The adapters by the names that the counters give them. The counters leave
/// out filters, the loopback and what waits for its first use, such as the
/// ports for a VPN. None when it is not sure that they have an adapter, when
/// two have the same name, or when Windows gave no list.
fn clear(rows: &[Row]) -> Option<BTreeMap<String, u64>> {
    let mut names = BTreeMap::new();
    for row in rows.iter().filter(|r| !r.filter && (r.hardware || r.here)) {
        let name = adapters::counter_name(&row.name);
        if !row.hardware || names.insert(name, row.id).is_some() {
            return None;
        }
    }
    (!rows.is_empty()).then_some(names)
}

fn table() -> Vec<Row> {
    let mut table = std::ptr::null_mut();
    let code = unsafe { GetIfTable2Ex(MibIfTableNormalWithoutStatistics, &mut table) };
    if code != NO_ERROR || table.is_null() {
        return Vec::new();
    }
    unsafe {
        let count = (*table).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), count);
        let read = |row: &MIB_IF_ROW2| {
            let end = row.Description.iter().position(|&c| c == 0);
            let end = end.unwrap_or(row.Description.len());
            let flags = row.InterfaceAndOperStatusFlags._bitfield;
            Row {
                name: String::from_utf16_lossy(&row.Description[..end]),
                id: row.InterfaceLuid.Value,
                hardware: flags & 1 != 0,
                filter: flags & 2 != 0,
                here: row.OperStatus != IfOperStatusNotPresent && row.Type != MIB_IF_TYPE_LOOPBACK,
            }
        };
        let all = rows.iter().map(read).collect();
        FreeMibTable(table.cast());
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All values of one second, from Windows itself and from the adapters.
    #[test]
    fn the_adapters_say_the_same_as_the_counters() {
        let (mut counters, mut direct) = (Networks::open(), Networks::open());
        counters.count();
        direct.read();
        // The second reading is the first one that asks nothing but the adapters.
        for _ in 0..2 {
            std::thread::sleep(Duration::from_millis(1000));
            let (theirs, ours) = (counters.count(), direct.read());
            assert_eq!(theirs.len(), ours.len());
            for (theirs, ours) in theirs.iter().zip(&ours) {
                println!("{theirs:?}\n{ours:?}");
                assert_eq!(theirs.name, ours.name);
                assert_eq!(theirs.bits_per_second, ours.bits_per_second);
                for (theirs, ours) in [(theirs.received, ours.received), (theirs.sent, ours.sent)] {
                    // They look at the same bytes a moment later.
                    let (theirs, ours) = (theirs.unwrap(), ours.unwrap());
                    let near = (theirs - ours).abs() <= 0.2 * theirs.max(ours) + 65_536.0;
                    assert!(near, "{ours} instead of {theirs}");
                }
            }
        }
        if !direct.links.is_empty() {
            assert!(direct.ask().is_some() || direct.links.values().any(Option::is_none));
        }
    }

    #[test]
    fn the_counters_are_asked_only_when_an_adapter_leaves_a_doubt() {
        let row = |name: &str, id, [hardware, filter, here]: [bool; 3]| Row {
            name: name.into(),
            id,
            hardware,
            filter,
            here,
        };
        let mut rows = vec![
            row("Card (R) #2", 1, [true, false, true]),
            row("Card (R) #2-Filter-0000", 2, [false, true, true]),
            row("Card (R) #3", 3, [true, false, false]),
            row("WAN Miniport (IP)", 4, [false, false, false]),
        ];
        let names: Vec<_> = clear(&rows).unwrap().into_iter().collect();
        let wanted = [("Card [R] _2".into(), 1), ("Card [R] _3".into(), 3)];
        assert_eq!(names, wanted);
        // A VPN is connected.
        rows[3].here = true;
        assert!(clear(&rows).is_none());
        rows[3] = row("Card (R) #3", 4, [true, false, true]);
        assert!(clear(&rows).is_none());
        assert!(clear(&[]).is_none());
    }

    #[test]
    fn an_adapter_that_goes_away_is_asked_for_again() {
        let mut networks = Networks::open();
        let before: Vec<_> = networks.read().into_iter().map(|n| n.name).collect();
        let ids = |all: &Networks| -> Vec<_> {
            let links = all.links.values();
            links.map(|link| link.as_ref().map(|l| l.id)).collect()
        };
        let known = ids(&networks);
        for link in networks.links.values_mut().flatten() {
            link.id = u64::MAX;
        }
        let after: Vec<_> = networks.read().into_iter().map(|n| n.name).collect();
        assert_eq!((before, known), (after, ids(&networks)));
    }
}
