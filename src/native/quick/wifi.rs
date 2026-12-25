//! Wi-Fi networks around the computer. Passwords never pass through this
//! program: Windows asks for them in its own window.
//!
//! The list of networks tells where the computer is. The first request makes
//! Windows ask the user for the permission, so only their own click on the list
//! may lead here. A test build never asks: it has made-up networks.
use super::{Network, confirm, networks};
use std::{collections::BTreeMap, slice, thread::sleep, time::Duration};
use windows::{
    Networking::{Connectivity::NetworkInformation, HostNameType},
    Win32::{
        Foundation::{ERROR_ACCESS_DENIED, HANDLE, WIN32_ERROR},
        NetworkManagement::WiFi::*,
    },
    core::{GUID, PCWSTR, Result},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub adapter: GUID,
    ssid: Vec<u8>,
    /// Windows keeps the password and the settings under this name.
    profile: Option<String>,
    pub name: String,
    pub secured: bool,
    /// From 1 to 4.
    pub bars: u8,
    pub connected: bool,
    /// A policy or the adapter does not allow this network.
    pub blocked: bool,
}

impl Found {
    pub fn saved(&self) -> bool {
        self.profile.is_some()
    }
    /// The same network keeps its key while its signal changes.
    pub fn key(&self) -> String {
        format!("{:?} {} {:?}", self.adapter, self.secured, self.ssid)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum List {
    /// Windows gives the list only to programs that may know the location.
    Denied,
    Failed,
    Found(Vec<Found>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Band {
    Ghz2,
    Ghz5,
    Ghz6,
}

/// The connection in use. A part is missing where Windows does not tell it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Details {
    /// Megabits in a second.
    pub speed: Option<u64>,
    pub band: Option<Band>,
    /// The IPv4 address of this computer.
    pub address: Option<String>,
}

const TEST: bool = cfg!(any(test, feature = "test-profile"));

struct Client(HANDLE);

impl Drop for Client {
    fn drop(&mut self) {
        unsafe { WlanCloseHandle(self.0, None) };
    }
}

struct Memory<T>(*mut T);

impl<T> Drop for Memory<T> {
    fn drop(&mut self) {
        unsafe { WlanFreeMemory(self.0.cast()) };
    }
}

fn check(code: u32) -> Result<()> {
    WIN32_ERROR(code).ok()
}

fn text(units: &[u16]) -> String {
    let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

impl Client {
    fn open() -> Result<Self> {
        let (mut version, mut handle) = (0, HANDLE::default());
        check(unsafe { WlanOpenHandle(2, None, &mut version, &mut handle) })?;
        Ok(Self(handle))
    }

    fn adapters(&self) -> Result<Vec<GUID>> {
        let mut list = std::ptr::null_mut();
        check(unsafe { WlanEnumInterfaces(self.0, None, &mut list) })?;
        let list = Memory(list);
        // The array continues behind the one declared element.
        let all = unsafe {
            let first = (&raw const (*list.0).InterfaceInfo).cast::<WLAN_INTERFACE_INFO>();
            slice::from_raw_parts(first, (*list.0).dwNumberOfItems as usize)
        };
        Ok(all.iter().map(|i| i.InterfaceGuid).collect())
    }

    fn found(&self, adapter: GUID) -> Result<Vec<Found>> {
        let mut list = std::ptr::null_mut();
        check(unsafe { WlanGetAvailableNetworkList(self.0, &adapter, 0, None, &mut list) })?;
        let list = Memory(list);
        let all = unsafe {
            let first = (&raw const (*list.0).Network).cast::<WLAN_AVAILABLE_NETWORK>();
            slice::from_raw_parts(first, (*list.0).dwNumberOfItems as usize)
        };
        Ok(all.iter().map(|n| read(adapter, n)).collect())
    }

    /// The channel of the access point that the adapter talks to.
    fn band(&self, adapter: GUID) -> Result<Option<Band>> {
        let (mut size, mut now) = (0, std::ptr::null_mut());
        let current = wlan_intf_opcode_current_connection;
        check(unsafe {
            WlanQueryInterface(self.0, &adapter, current, None, &mut size, &mut now, None)
        })?;
        let now = Memory(now.cast::<WLAN_CONNECTION_ATTRIBUTES>());
        if (size as usize) < size_of::<WLAN_CONNECTION_ATTRIBUTES>() {
            return Ok(None);
        }
        let point = unsafe { (*now.0).wlanAssociationAttributes.dot11Bssid };
        let mut list = std::ptr::null_mut();
        check(unsafe {
            let any = dot11_BSS_type_any;
            WlanGetNetworkBssList(self.0, &adapter, None, any, false, None, &mut list)
        })?;
        let list = Memory(list);
        let all = unsafe {
            let first = (&raw const (*list.0).wlanBssEntries).cast::<WLAN_BSS_ENTRY>();
            slice::from_raw_parts(first, (*list.0).dwNumberOfItems as usize)
        };
        let found = all.iter().find(|p| p.dot11Bssid == point);
        Ok(found.and_then(|p| band(p.ulChCenterFrequency)))
    }
}

/// Windows gives the middle of the channel in kilohertz.
fn band(frequency: u32) -> Option<Band> {
    match frequency / 1000 {
        2_400..2_500 => Some(Band::Ghz2),
        4_900..5_925 => Some(Band::Ghz5),
        5_925..=7_125 => Some(Band::Ghz6),
        _ => None,
    }
}

fn read(adapter: GUID, n: &WLAN_AVAILABLE_NETWORK) -> Found {
    let length = (n.dot11Ssid.uSSIDLength as usize).min(n.dot11Ssid.ucSSID.len());
    let ssid = n.dot11Ssid.ucSSID[..length].to_vec();
    let saved = n.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0;
    Found {
        adapter,
        name: String::from_utf8_lossy(&ssid).replace(char::is_control, " "),
        ssid,
        profile: saved.then(|| text(&n.strProfileName)),
        secured: n.bSecurityEnabled.as_bool(),
        bars: (n.wlanSignalQuality.min(100).div_ceil(25)).max(1) as u8,
        connected: n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
        blocked: !n.bNetworkConnectable.as_bool(),
    }
}

/// Windows lists a saved network twice, with its profile and without it.
/// Networks without a name cannot be chosen from a list. Strong ones come first.
fn gather(all: Vec<Found>) -> Vec<Found> {
    let mut found = BTreeMap::<String, Found>::new();
    for next in all.into_iter().filter(|n| !n.name.trim().is_empty()) {
        let key = next.key();
        let Some(old) = found.remove(&key) else {
            found.insert(key, next);
            continue;
        };
        let bars = old.bars.max(next.bars);
        let connected = old.connected || next.connected;
        let best = if old.saved() { old } else { next };
        found.insert(
            key,
            Found {
                bars,
                connected,
                ..best
            },
        );
    }
    let mut found: Vec<_> = found.into_values().collect();
    found.sort_by_key(|n| {
        (
            !n.connected,
            std::cmp::Reverse(n.bars),
            n.name.to_lowercase(),
        )
    });
    found
}

fn all() -> Result<Vec<Found>> {
    if TEST {
        if std::env::var_os("NEW_WIN_TEST_WIFI").is_none() {
            return Err(ERROR_ACCESS_DENIED.into());
        }
        let network = |n: usize| {
            sample(
                &format!("Test {n}"),
                4 - (n / 2 % 4) as u8,
                n % 3 != 2,
                n == 0,
            )
        };
        return Ok((0..12).map(network).collect());
    }
    let client = Client::open()?;
    let mut found = Vec::new();
    for adapter in client.adapters()? {
        found.extend(client.found(adapter)?);
    }
    Ok(gather(found))
}

/// What Windows remembers from its last search.
pub fn list() -> List {
    match all() {
        Ok(found) => List::Found(found),
        Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => List::Denied,
        Err(_) => List::Failed,
    }
}

fn speed(adapter: GUID) -> Result<Option<u64>> {
    for profile in NetworkInformation::GetConnectionProfiles()? {
        if let Ok(found) = profile.NetworkAdapter()
            && found.NetworkAdapterId()? == adapter
        {
            return Ok(Some(found.InboundMaxBitsPerSecond()? / 1_000_000));
        }
    }
    Ok(None)
}

fn address(adapter: GUID) -> Result<Option<String>> {
    for name in NetworkInformation::GetHostNames()? {
        let place = name.IPInformation().and_then(|i| i.NetworkAdapter());
        if name.Type()? == HostNameType::Ipv4
            && let Ok(found) = place
            && found.NetworkAdapterId()? == adapter
        {
            return Ok(Some(name.CanonicalName()?.to_string_lossy()));
        }
    }
    Ok(None)
}

/// Asked once for each look, not all the time: the band needs the same
/// permission as the list, and Windows shows every use of it.
pub fn details(adapter: Option<GUID>) -> Details {
    if TEST {
        let shown = std::env::var_os("NEW_WIN_TEST_WIFI").is_some();
        return if shown {
            sample_details()
        } else {
            Details::default()
        };
    }
    let Some(adapter) = adapter else {
        return Details::default();
    };
    let near = Client::open().and_then(|client| client.band(adapter));
    Details {
        speed: speed(adapter).unwrap_or_default(),
        band: near.unwrap_or_default(),
        address: address(adapter).unwrap_or_default(),
    }
}

/// A new search. Adapters finish it within four seconds.
pub fn search() -> List {
    let start = || {
        let client = Client::open()?;
        for adapter in client.adapters()? {
            check(unsafe { WlanScan(client.0, &adapter, None, None, None) })?;
        }
        Ok::<_, windows::core::Error>(())
    };
    if !TEST && start().is_ok() {
        sleep(Duration::from_secs(4));
    }
    list()
}

fn joined(all: &[Network], adapter: GUID, name: &str) -> bool {
    all.iter()
        .any(|n| n.wireless && n.adapter == Some(adapter) && n.name == name)
}

/// A saved network or an open one. `E_ACCESSDENIED` means a refusal by Windows.
/// shortcut: a wrong saved password looks like a network out of reach. Listen to
/// WlanRegisterNotification when the two must be told apart.
pub fn connect(to: &Found) -> Result<()> {
    if TEST {
        return Err(windows::Win32::Foundation::E_NOTIMPL.into());
    }
    let client = Client::open()?;
    let mut ssid = DOT11_SSID {
        uSSIDLength: to.ssid.len() as u32,
        ..Default::default()
    };
    ssid.ucSSID[..to.ssid.len()].copy_from_slice(&to.ssid);
    let profile: Option<Vec<u16>> = to
        .profile
        .as_ref()
        .map(|p| p.encode_utf16().chain([0]).collect());
    let request = WLAN_CONNECTION_PARAMETERS {
        wlanConnectionMode: match (&profile, to.secured) {
            (Some(_), _) => wlan_connection_mode_profile,
            (None, true) => wlan_connection_mode_discovery_secure,
            (None, false) => wlan_connection_mode_discovery_unsecure,
        },
        strProfile: profile
            .as_ref()
            .map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
        pDot11Ssid: &mut ssid,
        dot11BssType: dot11_BSS_type_any,
        ..Default::default()
    };
    check(unsafe { WlanConnect(client.0, &to.adapter, &request, None) })?;
    confirm(200, || {
        // Windows calls the connection by its profile.
        let name = to.profile.as_ref().unwrap_or(&to.name);
        networks().is_ok_and(|all| joined(&all, to.adapter, name))
    })
}

/// Windows does not return to the network until the user connects again.
pub fn disconnect(adapter: GUID, name: &str) -> Result<()> {
    if TEST {
        return Err(windows::Win32::Foundation::E_NOTIMPL.into());
    }
    let client = Client::open()?;
    // The user may have moved to another network in the meantime.
    if !joined(&networks()?, adapter, name) {
        return Ok(());
    }
    check(unsafe { WlanDisconnect(client.0, &adapter, None) })?;
    confirm(50, || {
        networks().is_ok_and(|all| !joined(&all, adapter, name))
    })
}

/// A made-up network for tests.
#[doc(hidden)]
pub fn sample(name: &str, bars: u8, secured: bool, saved: bool) -> Found {
    Found {
        adapter: GUID::from_u128(1),
        ssid: name.into(),
        profile: saved.then(|| name.into()),
        name: name.into(),
        secured,
        bars,
        connected: false,
        blocked: false,
    }
}

/// The same for the connection in use.
#[doc(hidden)]
pub fn sample_details() -> Details {
    Details {
        speed: Some(866),
        band: Some(Band::Ghz5),
        address: Some("192.0.2.20".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_network_is_listed_once_with_its_saved_profile_and_best_signal() {
        let mut current = sample("Home", 2, true, true);
        current.connected = true;
        let list = gather(vec![
            sample("Cafe", 3, false, false),
            sample("Home", 4, true, false),
            current,
            sample(" ", 4, true, false),
            sample("Cafe", 1, true, false),
            sample("Attic", 3, false, false),
        ]);
        let names: Vec<_> = list
            .iter()
            .map(|n| (&n.name[..], n.bars, n.secured))
            .collect();
        assert_eq!(
            names,
            [
                ("Home", 4, true),
                ("Attic", 3, false),
                ("Cafe", 3, false),
                ("Cafe", 1, true)
            ]
        );
        assert!(list[0].saved() && list[0].connected);
    }

    #[test]
    fn a_record_of_windows_is_read_within_its_bounds() {
        let mut raw = WLAN_AVAILABLE_NETWORK::default();
        raw.dot11Ssid.uSSIDLength = 99;
        raw.dot11Ssid.ucSSID = *b"0123456789abcdef0123456789abcdef";
        raw.wlanSignalQuality = 250;
        let network = read(GUID::zeroed(), &raw);
        assert_eq!((network.name.len(), network.bars), (32, 4));
        assert!(network.blocked && !network.saved());
        raw.wlanSignalQuality = 0;
        assert_eq!(read(GUID::zeroed(), &raw).bars, 1);
    }

    #[test]
    fn channels_belong_to_three_bands() {
        let of = |mhz: u32| band(mhz * 1000);
        assert_eq!([2_412, 2_484].map(of), [Some(Band::Ghz2); 2]);
        assert_eq!([5_180, 5_885].map(of), [Some(Band::Ghz5); 2]);
        assert_eq!([5_955, 7_115].map(of), [Some(Band::Ghz6); 2]);
        assert_eq!([0, 3_600, 60_480].map(of), [None; 3]);
    }

    #[test]
    fn a_test_never_asks_windows() {
        assert_eq!((list(), search()), (List::Denied, List::Denied));
        assert_eq!(details(Some(GUID::from_u128(1))), Details::default());
        assert!(connect(&sample("Nowhere", 1, false, false)).is_err());
        assert!(disconnect(GUID::zeroed(), "Nowhere").is_err());
    }
}
