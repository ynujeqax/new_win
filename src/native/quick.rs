//! What the quick settings panel reads and switches. A change counts only
//! after Windows confirms it, so every setter reads the value again.
//!
//! Do not disturb, night light and airplane mode have no documented
//! interface. They live in `hidden` and run only on the one Windows build
//! where they were checked. Elsewhere their tiles say so and open Settings.
pub mod bluetooth;
mod hidden;
pub mod wifi;
use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, OnceLock, PoisonError, mpsc},
    thread::sleep,
    time::{Duration, Instant},
};
use windows::{
    Devices::{
        Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice},
        Enumeration::DeviceInformation,
        Radios::{Radio, RadioKind, RadioState},
    },
    Networking::Connectivity::{
        ConnectionProfile, NetworkAuthenticationType, NetworkConnectivityLevel, NetworkInformation,
        NetworkStatusChangedEventHandler,
    },
    Win32::{
        Devices::Display::*,
        Foundation::{E_FAIL, ERROR_SERVICE_DISABLED, POINT, RECT, WIN32_ERROR},
        Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint},
        System::Power::{
            ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
        },
    },
    core::{Error, GUID, Result},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Toggle {
    Wifi,
    Bluetooth,
    Quiet,
    Airplane,
    Night,
    /// The screen stays on until this is off or the program ends.
    Awake,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    On,
    Off,
    /// A hardware switch, a driver or a policy keeps it off.
    Blocked,
    /// This computer has no such device.
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Network {
    pub name: String,
    pub wireless: bool,
    pub internet: bool,
    /// Without a password. Only for Wi-Fi.
    pub open: bool,
    /// From 0 to 4. Only for Wi-Fi.
    pub bars: Option<u8>,
    pub adapter: Option<GUID>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Radios {
    pub wifi: Power,
    pub bluetooth: Power,
    pub networks: Vec<Network>,
    /// Names of the connected Bluetooth devices.
    pub devices: Vec<String>,
}

/// Several adapters of one kind are switched together.
fn combine(states: impl Iterator<Item = RadioState>) -> Power {
    states.fold(Power::Missing, |found, state| match (found, state) {
        (Power::On, _) | (_, RadioState::On) => Power::On,
        (Power::Off, _) | (_, RadioState::Off) => Power::Off,
        _ => Power::Blocked,
    })
}

fn adapters() -> Result<Vec<(RadioKind, Radio)>> {
    let list = Radio::GetRadiosAsync()?.join()?;
    list.into_iter().map(|r| Ok((r.Kind()?, r))).collect()
}

fn power(adapters: &[(RadioKind, Radio)], kind: RadioKind) -> Power {
    let same = adapters.iter().filter(|(k, _)| *k == kind);
    combine(same.map(|(_, r)| r.State().unwrap_or(RadioState::Unknown)))
}

/// A file such as `wifi 2`, `wifi 4 offline`, `wired` or `none`, for pictures
/// of a test build.
fn made_up() -> Option<Vec<Network>> {
    let file =
        std::env::var_os("NEW_WIN_TEST_NETWORK").filter(|_| cfg!(feature = "test-profile"))?;
    let text = std::fs::read_to_string(file).ok()?;
    let network = Network {
        name: "Test network 1".into(),
        wireless: text.starts_with("wifi"),
        internet: !text.contains("offline"),
        open: false,
        bars: text.split_whitespace().nth(1).and_then(|n| n.parse().ok()),
        adapter: None,
    };
    let none = text.starts_with("none");
    Some(if none { Vec::new() } else { vec![network] })
}

/// Windows changes the state of a network in several steps within this time.
const SETTLES: Duration = Duration::from_secs(10);

static CHANGED: Mutex<Option<Instant>> = Mutex::new(None);
static WATCHED: OnceLock<bool> = OnceLock::new();

/// Windows tells when something about the networks changes.
fn watch_networks() {
    WATCHED.get_or_init(|| {
        let changed = NetworkStatusChangedEventHandler::new(|_| {
            *CHANGED.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
            Ok(())
        });
        NetworkInformation::NetworkStatusChanged(&changed).is_ok()
    });
}

/// Whether an answer of `networks` that was asked for at this moment is still
/// true. The strength of a wireless signal changes without a word.
pub fn networks_same(asked: Instant) -> bool {
    let changed = *CHANGED.lock().unwrap_or_else(PoisonError::into_inner);
    WATCHED.get() == Some(&true) && changed.is_none_or(|at| asked > at + SETTLES)
}

type Profiles = Vec<(ConnectionProfile, Network)>;

/// The network that leads to the internet comes first. The bar asks this again
/// and again, so nothing here may need the permission to know the location.
pub fn networks() -> Result<Vec<Network>> {
    if let Some(made_up) = made_up() {
        return Ok(made_up);
    }
    Ok(profiles()?
        .into_iter()
        .map(|(_, network)| network)
        .collect())
}

/// The same for the bar and its panel. As long as Windows tells of no change,
/// only the strength of a wireless signal is asked again, which costs far less.
pub fn networks_again() -> Result<Vec<Network>> {
    /// Windows does not tell of everything, so all is asked again after this.
    const RENEW: Duration = Duration::from_secs(30);
    static KNOWN: Mutex<Option<(Instant, Profiles)>> = Mutex::new(None);
    if let Some(made_up) = made_up() {
        return Ok(made_up);
    }
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let (asked, found) = known
        .take()
        .filter(|(asked, _)| asked.elapsed() < RENEW && networks_same(*asked))
        .and_then(|(asked, found)| Some((asked, signals(found)?)))
        .map_or_else(|| Ok::<_, Error>((Instant::now(), profiles()?)), Ok)?;
    let networks = found.iter().map(|(_, network)| network.clone()).collect();
    *known = Some((asked, found));
    Ok(networks)
}

/// None when a network does not answer as before.
fn signals(mut found: Profiles) -> Option<Profiles> {
    for (profile, network) in &mut found {
        if network.wireless {
            network.bars = Some(profile.GetSignalBars().ok()?.Value().ok()?);
        }
    }
    Some(found)
}

fn profiles() -> Result<Profiles> {
    watch_networks();
    let mut found = Vec::new();
    for profile in NetworkInformation::GetConnectionProfiles()? {
        let level = profile.GetNetworkConnectivityLevel()?;
        if level != NetworkConnectivityLevel::None {
            let wireless = profile.IsWlanConnectionProfile()?;
            let open = || {
                let settings = profile.NetworkSecuritySettings()?;
                Ok::<_, Error>(
                    settings.NetworkAuthenticationType()? == NetworkAuthenticationType::Open80211,
                )
            };
            let adapter = profile.NetworkAdapter().and_then(|a| a.NetworkAdapterId());
            let network = Network {
                name: profile.ProfileName()?.to_string_lossy(),
                wireless,
                internet: level == NetworkConnectivityLevel::InternetAccess,
                open: wireless && open().unwrap_or(false),
                bars: profile.GetSignalBars().and_then(|b| b.Value()).ok(),
                adapter: adapter.ok(),
            };
            found.push((profile, network));
        }
    }
    found.sort_by_key(|(_, n)| !n.internet);
    if cfg!(any(test, feature = "test-profile")) {
        // Pictures of a test build must not show where it ran.
        for (n, (_, network)) in found.iter_mut().enumerate() {
            network.name = format!("Test network {}", n + 1);
        }
    }
    Ok(found)
}

/// A device with both radio types answers twice under one address.
fn connected() -> Result<Vec<String>> {
    let mut found = BTreeMap::new();
    let status = BluetoothConnectionStatus::Connected;
    for query in [
        BluetoothDevice::GetDeviceSelectorFromConnectionStatus(status)?,
        BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(status)?,
    ] {
        for device in DeviceInformation::FindAllAsyncAqsFilter(&query)?.join()? {
            let id = device.Id()?.to_string_lossy();
            let address = id.rsplit('-').next().unwrap_or(&id).to_owned();
            found.insert(address, device.Name()?.to_string_lossy());
        }
    }
    Ok(found.into_values().collect())
}

pub fn radios() -> Result<Radios> {
    let adapters = adapters()?;
    let bluetooth = power(&adapters, RadioKind::Bluetooth);
    Ok(Radios {
        wifi: power(&adapters, RadioKind::WiFi),
        bluetooth,
        networks: networks_again()?,
        devices: match bluetooth {
            Power::On => connected()?,
            _ => Vec::new(),
        },
    })
}

/// `None` where this Windows cannot be asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modes {
    pub quiet: Option<Quiet>,
    pub airplane: Option<bool>,
    pub night: Option<bool>,
    pub awake: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quiet {
    Off,
    On,
    /// A rule of Windows, such as a game or a focus session, turned it on.
    Rule,
    /// The notification service of Windows is disabled on this computer.
    Stopped,
}

pub fn modes() -> Modes {
    Modes {
        quiet: match hidden::quiet() {
            Err(e) if e.code() == ERROR_SERVICE_DISABLED.to_hresult() => Some(Quiet::Stopped),
            answer => answer.ok(),
        },
        airplane: hidden::airplane().ok(),
        night: hidden::night().ok(),
        awake: awake().is_some(),
    }
}

/// Every taskbar of the program shows the same switch. The thread that keeps
/// the screen on ends with this sender.
fn awake() -> MutexGuard<'static, Option<mpsc::Sender<()>>> {
    static AWAKE: Mutex<Option<mpsc::Sender<()>>> = Mutex::new(None);
    AWAKE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Windows counts the request for the thread that made it, so it has its own.
fn set_awake(on: bool) -> Result<()> {
    let mut held = awake();
    if !on {
        *held = None;
    }
    if held.is_some() == on {
        return Ok(());
    }
    let (keep, ended) = mpsc::channel::<()>();
    let (tell, asked) = mpsc::channel();
    let work = move || {
        // Tests change nothing in Windows.
        let ask = |state| cfg!(test) || unsafe { SetThreadExecutionState(state) }.0 != 0;
        let _ = tell.send(ask(ES_CONTINUOUS
            | ES_SYSTEM_REQUIRED
            | ES_DISPLAY_REQUIRED));
        let _ = ended.recv();
        ask(ES_CONTINUOUS);
    };
    let name = "new_win.awake".into();
    std::thread::Builder::new().name(name).spawn(work)?;
    if !asked.recv().unwrap_or(false) {
        return Err(E_FAIL.into());
    }
    *held = Some(keep);
    Ok(())
}

/// One try takes a tenth of a second.
fn confirm(tries: u32, mut done: impl FnMut() -> bool) -> Result<()> {
    for _ in 0..tries {
        if done() {
            return Ok(());
        }
        sleep(Duration::from_millis(100));
    }
    Err(E_FAIL.into())
}

/// A test build shows the panel without taking the computer off the network.
#[cfg(any(test, feature = "test-profile"))]
fn radio(_: RadioKind, _: bool) -> Result<()> {
    Err(windows::Win32::Foundation::E_NOTIMPL.into())
}

#[cfg(not(any(test, feature = "test-profile")))]
fn radio(kind: RadioKind, on: bool) -> Result<()> {
    use windows::{Devices::Radios::RadioAccessStatus, Win32::Foundation::E_ACCESSDENIED};
    let (state, wanted) = match on {
        true => (RadioState::On, Power::On),
        false => (RadioState::Off, Power::Off),
    };
    let adapters = adapters()?;
    for (_, radio) in adapters.iter().filter(|(k, _)| *k == kind) {
        if radio.SetStateAsync(state)?.join()? != RadioAccessStatus::Allowed {
            return Err(E_ACCESSDENIED.into());
        }
    }
    confirm(30, || power(&adapters, kind) == wanted)
}

/// `E_ACCESSDENIED` means that the privacy settings or a policy refused.
pub fn switch(toggle: Toggle, on: bool) -> Result<()> {
    match toggle {
        Toggle::Wifi => radio(RadioKind::WiFi, on),
        Toggle::Bluetooth => radio(RadioKind::Bluetooth, on),
        Toggle::Quiet => {
            hidden::set_quiet(on)?;
            confirm(30, || hidden::quiet().is_ok_and(|q| (q == Quiet::On) == on))
        }
        Toggle::Airplane => {
            hidden::set_airplane(on)?;
            confirm(30, || hidden::airplane() == Ok(on))
        }
        Toggle::Night => {
            hidden::set_night(on)?;
            confirm(30, || hidden::night() == Ok(on))
        }
        Toggle::Awake => set_awake(on),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Projection {
    First,
    Duplicate,
    Extend,
    Second,
}

impl Projection {
    pub const ALL: [Self; 4] = [Self::First, Self::Duplicate, Self::Extend, Self::Second];

    fn flag(self) -> SET_DISPLAY_CONFIG_FLAGS {
        match self {
            Self::First => SDC_TOPOLOGY_INTERNAL,
            Self::Duplicate => SDC_TOPOLOGY_CLONE,
            Self::Extend => SDC_TOPOLOGY_EXTEND,
            Self::Second => SDC_TOPOLOGY_EXTERNAL,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screens {
    pub current: Option<Projection>,
    /// What Windows would accept with the displays connected now.
    pub choices: Vec<Projection>,
}

fn configure(flags: SET_DISPLAY_CONFIG_FLAGS) -> Result<()> {
    let code = unsafe { SetDisplayConfig(None, None, flags) };
    WIN32_ERROR(code as u32).ok()
}

pub fn screens() -> Result<Screens> {
    let flags = QDC_DATABASE_CURRENT;
    let (mut path_count, mut mode_count) = (0, 0);
    let mut topology = DISPLAYCONFIG_TOPOLOGY_ID::default();
    unsafe {
        GetDisplayConfigBufferSizes(flags, &mut path_count, &mut mode_count).ok()?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        QueryDisplayConfig(
            flags,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            Some(&mut topology),
        )
        .ok()?;
    }
    let current = match topology {
        DISPLAYCONFIG_TOPOLOGY_INTERNAL => Some(Projection::First),
        DISPLAYCONFIG_TOPOLOGY_CLONE => Some(Projection::Duplicate),
        DISPLAYCONFIG_TOPOLOGY_EXTEND => Some(Projection::Extend),
        DISPLAYCONFIG_TOPOLOGY_EXTERNAL => Some(Projection::Second),
        _ => None,
    };
    let accepted = |p: &Projection| configure(SDC_VALIDATE | p.flag()).is_ok();
    let mut choices = Projection::ALL.to_vec();
    choices.retain(|p| Some(*p) == current || accepted(p));
    Ok(Screens { current, choices })
}

pub fn project(to: Projection) -> Result<()> {
    if cfg!(any(test, feature = "test-profile")) {
        return Err(windows::Win32::Foundation::E_NOTIMPL.into());
    }
    configure(SDC_APPLY | to.flag())?;
    confirm(30, || screens().is_ok_and(|s| s.current == Some(to)))
}

/// The display under the taskbar that opened the panel.
/// shortcut: only DDC/CI, which external displays have. The built-in display
/// of a laptop needs WMI, add it when the program runs on one.
struct Monitor(PHYSICAL_MONITOR);

impl Drop for Monitor {
    fn drop(&mut self) {
        let handle = self.0.hPhysicalMonitor;
        let _ = unsafe { DestroyPhysicalMonitor(handle) };
    }
}

impl Monitor {
    fn at(bounds: RECT) -> Result<Self> {
        let middle = POINT {
            x: (bounds.left + bounds.right) / 2,
            y: (bounds.top + bounds.bottom) / 2,
        };
        unsafe {
            let monitor = MonitorFromPoint(middle, MONITOR_DEFAULTTONEAREST);
            let mut count = 0;
            GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut count)?;
            let mut found = vec![PHYSICAL_MONITOR::default(); count as usize];
            GetPhysicalMonitorsFromHMONITOR(monitor, &mut found)?;
            // Duplicated displays share one place. The first one answers.
            let mut found = found.into_iter().map(Self);
            found.next().ok_or_else(|| Error::from(E_FAIL))
        }
    }

    /// Lowest, current and highest value.
    fn range(&self) -> Result<(u32, u32, u32)> {
        let (mut low, mut now, mut high) = (0, 0, 0);
        // The cable is slow and an answer is sometimes lost.
        for _ in 0..3 {
            let handle = self.0.hPhysicalMonitor;
            if unsafe { GetMonitorBrightness(handle, &mut low, &mut now, &mut high) } != 0
                && low < high
                && (low..=high).contains(&now)
            {
                return Ok((low, now, high));
            }
            sleep(Duration::from_millis(50));
        }
        Err(E_FAIL.into())
    }
}

fn percent((low, now, high): (u32, u32, u32)) -> u8 {
    let span = u64::from(high - low);
    ((u64::from(now - low) * 100 + span / 2) / span) as u8
}

fn level((low, _, high): (u32, u32, u32), percent: u8) -> u32 {
    let span = u64::from(high - low);
    low + ((span * u64::from(percent.min(100)) + 50) / 100) as u32
}

pub fn brightness(bounds: RECT) -> Result<u8> {
    Monitor::at(bounds)?.range().map(percent)
}

/// The value that the display reports afterwards.
pub fn set_brightness(bounds: RECT, to: u8) -> Result<u8> {
    let monitor = Monitor::at(bounds)?;
    let value = level(monitor.range()?, to);
    if unsafe { SetMonitorBrightness(monitor.0.hPhysicalMonitor, value) } == 0 {
        return Err(E_FAIL.into());
    }
    monitor.range().map(percent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapters_of_one_kind_count_as_one_switch() {
        use RadioState as R;
        let of = |states: &[R]| combine(states.iter().copied());
        assert_eq!(of(&[]), Power::Missing);
        assert_eq!(of(&[R::Off, R::On]), Power::On);
        assert_eq!(of(&[R::Disabled, R::Off]), Power::Off);
        assert_eq!(of(&[R::Disabled]), Power::Blocked);
        assert_eq!(of(&[R::Unknown]), Power::Blocked);
    }

    #[test]
    fn the_screen_stays_on_until_the_switch_is_off() {
        for on in [true, true, false, false, true, false] {
            switch(Toggle::Awake, on).unwrap();
            assert_eq!(awake().is_some(), on);
        }
    }

    #[test]
    fn brightness_uses_the_range_of_the_display() {
        assert_eq!(percent((0, 46, 100)), 46);
        assert_eq!(percent((20, 20, 220)), 0);
        for p in 0..=100 {
            let value = level((20, 0, 220), p);
            assert_eq!(percent((20, value, 220)), p);
        }
        assert_eq!(level((0, 0, 100), 255), 100);
    }

    #[test]
    fn the_bar_hears_the_same_about_the_networks_as_the_panel() {
        let still = |mut all: Vec<Network>| {
            all.iter_mut().for_each(|n| n.bars = None);
            all
        };
        // The second and the third answer come from the known networks.
        for _ in 0..3 {
            let again = networks_again().unwrap();
            assert_eq!(still(again), still(networks().unwrap()));
        }
    }

    /// Only reads. Prints what this computer answers and how fast.
    #[test]
    #[ignore = "asks the real radios and the real display"]
    fn what_this_computer_answers() {
        fn timed<T: std::fmt::Debug>(name: &str, read: impl FnOnce() -> T) {
            let start = std::time::Instant::now();
            let answer = read();
            println!("{name} {} ms {answer:?}", start.elapsed().as_millis());
        }
        timed("radios", || {
            radios().map(|mut r| {
                // Names of networks and devices are private.
                r.networks
                    .iter_mut()
                    .for_each(|n| n.name = n.name.len().to_string());
                r.devices.iter_mut().for_each(|n| *n = n.len().to_string());
                r
            })
        });
        timed("quiet", hidden::quiet);
        timed("airplane", hidden::airplane);
        timed("night", hidden::night);
        timed("screens", screens);
        timed("brightness", || brightness(RECT::default()));
    }

    /// Switches both modes and puts each back.
    #[test]
    #[ignore = "changes do not disturb and night light for a moment"]
    fn the_modes_switch_and_return() {
        for toggle in [Toggle::Night, Toggle::Quiet] {
            if toggle == Toggle::Quiet && modes().quiet == Some(Quiet::Stopped) {
                println!("the notification service is disabled");
                continue;
            }
            let read = || match toggle {
                Toggle::Quiet => hidden::quiet().unwrap() == Quiet::On,
                _ => hidden::night().unwrap(),
            };
            let before = read();
            switch(toggle, !before).unwrap();
            let changed = read();
            sleep(Duration::from_millis(1500));
            switch(toggle, before).unwrap();
            assert_ne!(changed, before);
            assert_eq!(read(), before);
        }
    }
}
