//! Addresses of the network adapters of this computer. All of it is known to
//! Windows already, nothing is sent to the network.
use std::{io, net::IpAddr};
use windows::Win32::{
    Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, NO_ERROR},
    NetworkManagement::{IpHelper::*, Ndis::NET_LUID_LH},
    Networking::WinSock::{
        AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS,
    },
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    /// A GUID without its brackets.
    pub id: String,
    /// The number that Windows gave it.
    pub luid: u64,
    /// The name of the device.
    pub name: String,
    pub addresses: Vec<IpAddr>,
    pub gateways: Vec<IpAddr>,
    pub dns: Vec<IpAddr>,
    /// Received and sent bytes. Windows counts them from the moment when the
    /// adapter was switched on: with the computer, or later.
    pub moved: Option<[u64; 2]>,
}

impl Adapter {
    pub fn is(&self, counter: &str) -> bool {
        counted(&self.name, counter)
    }

    /// Only what an adapter has moved is new every second.
    pub fn count(&mut self) {
        self.moved = moved(self.luid);
    }
}

/// The performance counters replace some characters in the name of an adapter.
fn plain(name: &str) -> impl Iterator<Item = char> {
    name.chars().map(|c| match c {
        '(' => '[',
        ')' => ']',
        '#' | '/' | '\\' => '_',
        c => c,
    })
}

pub fn counted(name: &str, counter: &str) -> bool {
    plain(name).eq(counter.chars())
}

pub(super) fn counter_name(name: &str) -> String {
    plain(name).collect()
}

fn address(from: &SOCKET_ADDRESS) -> Option<IpAddr> {
    let (at, length) = (from.lpSockaddr, from.iSockaddrLength as usize);
    if at.is_null() || length < size_of::<SOCKADDR_IN>() {
        return None;
    }
    unsafe {
        match (*at).sa_family {
            AF_INET => {
                let found = &*at.cast::<SOCKADDR_IN>();
                Some(IpAddr::from(found.sin_addr.S_un.S_addr.to_ne_bytes()))
            }
            AF_INET6 if length >= size_of::<SOCKADDR_IN6>() => {
                let found = &*at.cast::<SOCKADDR_IN6>();
                Some(IpAddr::from(found.sin6_addr.u.Byte))
            }
            _ => None,
        }
    }
}

/// Every item of a list of Windows, where each one leads to the next.
fn chain<'a, T>(mut at: *const T, next: fn(&T) -> *const T) -> Vec<&'a T> {
    let mut all = Vec::new();
    while let Some(item) = unsafe { at.as_ref() } {
        all.push(item);
        at = next(item);
    }
    all
}

pub fn list() -> io::Result<Vec<Adapter>> {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
    let mut size = 16 * 1024u32;
    // An adapter can appear between two questions.
    for _ in 0..4 {
        // Eight-byte cells keep the structures aligned.
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        size = size_of_val(&buffer[..]) as u32;
        let first = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        let code = unsafe {
            GetAdaptersAddresses(AF_UNSPEC.0.into(), flags, None, Some(first), &mut size)
        };
        if code == ERROR_NO_DATA.0 {
            return Ok(Vec::new());
        }
        if code == NO_ERROR.0 {
            let adapters = chain(first.cast_const(), |a| a.Next);
            // The texts and the addresses are copied while the buffer lives.
            return Ok(adapters.into_iter().map(read).collect());
        }
        if code != ERROR_BUFFER_OVERFLOW.0 {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
    }
    Err(io::ErrorKind::WouldBlock.into())
}

fn moved(luid: u64) -> Option<[u64; 2]> {
    let mut row = MIB_IF_ROW2 {
        InterfaceLuid: NET_LUID_LH { Value: luid },
        ..Default::default()
    };
    let known = unsafe { GetIfEntry2(&mut row) } == NO_ERROR;
    let bytes = [row.InOctets, row.OutOctets];
    (known && bytes != [0, 0]).then_some(bytes)
}

fn read(adapter: &IP_ADAPTER_ADDRESSES_LH) -> Adapter {
    let own = chain(adapter.FirstUnicastAddress.cast_const(), |a| a.Next);
    let gateways = chain(adapter.FirstGatewayAddress.cast_const(), |a| a.Next);
    let dns = chain(adapter.FirstDnsServerAddress.cast_const(), |a| a.Next);
    let name = unsafe { adapter.Description.to_string() };
    let id = unsafe { adapter.AdapterName.to_string() };
    let id = id.unwrap_or_default();
    let luid = unsafe { adapter.Luid.Value };
    Adapter {
        id: id.trim_matches(['{', '}']).into(),
        luid,
        name: name.unwrap_or_default(),
        addresses: own.iter().filter_map(|a| address(&a.Address)).collect(),
        gateways: gateways
            .iter()
            .filter_map(|a| address(&a.Address))
            .collect(),
        dns: dns.iter().filter_map(|a| address(&a.Address)).collect(),
        moved: moved(luid),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_adapters_have_names_and_the_loopback_its_address() -> io::Result<()> {
        let all = list()?;
        assert!(all.iter().all(|a| !a.name.is_empty()));
        let own: IpAddr = [127, 0, 0, 1].into();
        assert!(all.iter().any(|a| a.addresses.contains(&own)));
        // The bytes alone are those of the same adapter.
        for adapter in &all {
            let mut again = adapter.clone();
            again.count();
            let grown = adapter.moved.is_none_or(|before| {
                let now = again.moved.unwrap();
                now[0] >= before[0] && now[1] >= before[1]
            });
            assert!(grown, "{adapter:?} {again:?}");
        }
        Ok(())
    }

    #[test]
    fn a_counter_names_the_same_adapter_with_other_characters() {
        let adapter = Adapter {
            id: String::new(),
            luid: 0,
            name: "Some(R) Wi-Fi 7 a/b #2".into(),
            addresses: Vec::new(),
            gateways: Vec::new(),
            dns: Vec::new(),
            moved: None,
        };
        assert!(adapter.is("Some[R] Wi-Fi 7 a_b _2"));
        assert!(!adapter.is("Some[R] Wi-Fi 7 a_b"));
    }
}
