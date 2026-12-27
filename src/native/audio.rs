//! All Core Audio interfaces live on a single background MTA for as long as
//! the sound panel is open. Only immutable values leave this thread.
use super::{
    processes,
    shell::{app_id, take_string},
    tasks::AppKey,
};
use crate::taskbar::audio::*;
use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::AcqRel},
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::{Duration, Instant},
};
use windows::{
    Security::Authorization::AppCapabilityAccess::{AppCapability, AppCapabilityAccessStatus},
    Win32::{
        Devices::FunctionDiscovery::{PKEY_Device_FriendlyName, PKEY_DeviceInterface_FriendlyName},
        Foundation::{E_FAIL, PROPERTYKEY, S_OK},
        Media::Audio::{Endpoints::*, *},
        System::{
            Com::{StructuredStorage::*, *},
            WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        },
    },
    core::{
        BOOL, GUID, HRESULT, HSTRING, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, PWSTR, Ref,
        Result, implement,
    },
};

/// Windows has no documented call for the choice of the device. Its own
/// settings use this interface, unchanged since Windows 7.
const POLICY: GUID = GUID::from_u128(0x870AF99C_171D_4F9E_AF0D_E63DF40C2BC9);

#[allow(non_snake_case, dead_code)]
mod raw {
    use super::*;

    // The methods before the only one used here are never called.
    #[windows::core::interface("F8679F50-850A-41CF-9C72-430F290290C8")]
    pub unsafe trait Policy: IUnknown {
        fn GetMixFormat(&self) -> HRESULT;
        fn GetDeviceFormat(&self) -> HRESULT;
        fn ResetDeviceFormat(&self) -> HRESULT;
        fn SetDeviceFormat(&self) -> HRESULT;
        fn GetProcessingPeriod(&self) -> HRESULT;
        fn SetProcessingPeriod(&self) -> HRESULT;
        fn GetShareMode(&self) -> HRESULT;
        fn SetShareMode(&self) -> HRESULT;
        fn GetPropertyValue(&self) -> HRESULT;
        fn SetPropertyValue(&self) -> HRESULT;
        pub fn SetDefaultEndpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
    }
}

pub(super) struct Runtime(std::marker::PhantomData<*mut ()>);
impl Runtime {
    pub(super) fn enter() -> Result<Self> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        Ok(Self(std::marker::PhantomData))
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

pub struct Audio {
    enumerator: IMMDeviceEnumerator,
    news: Option<News>,
    _runtime: Runtime,
}

/// What stays true until Windows tells of a change.
struct News {
    client: IMMNotificationClient,
    bell: Receiver<()>,
    routes: RefCell<[Option<Known>; 2]>,
}

/// The devices of one direction, the one in use and its volume.
struct Known {
    at: Instant,
    route: Route,
    device: IMMDevice,
    volume: Volume,
}

impl Drop for Audio {
    fn drop(&mut self) {
        if let Some(news) = &self.news {
            let _ = unsafe {
                self.enumerator
                    .UnregisterEndpointNotificationCallback(&news.client)
            };
        }
    }
}

fn text(value: Result<PWSTR>) -> Option<String> {
    let raw = unsafe { take_string(value.ok()?).ok()? };
    raw.into_string().ok().filter(|s| !s.is_empty())
}

fn describe(id: String, device: &IMMDevice) -> Device {
    let Ok(store) = (unsafe { device.OpenPropertyStore(STGM_READ) }) else {
        return Device {
            id,
            ..Default::default()
        };
    };
    let string = |key: &PROPERTYKEY| unsafe {
        let mut value = store.GetValue(key).ok()?;
        let result = text(PropVariantToStringAlloc(&value));
        let _ = PropVariantClear(&mut value);
        result
    };
    let form = unsafe {
        store
            .GetValue(&PKEY_AudioEndpoint_FormFactor)
            .map_or(UnknownFormFactor, |mut value| {
                let form = PropVariantToUInt32WithDefault(&value, UnknownFormFactor.0 as u32);
                let _ = PropVariantClear(&mut value);
                EndpointFormFactor(form as i32)
            })
    };
    Device {
        id,
        name: string(&PKEY_Device_FriendlyName).unwrap_or_default(),
        adapter: string(&PKEY_DeviceInterface_FriendlyName),
        kind: match form {
            f if f == Speakers => Kind::Speakers,
            f if f == Headphones || f == Headset => Kind::Headphones,
            f if f == DigitalAudioDisplayDevice => Kind::Display,
            f if f == Microphone => Kind::Microphone,
            _ => Kind::Other,
        },
    }
}
fn endpoint(flow: Flow) -> EDataFlow {
    match flow {
        Flow::Input => eCapture,
        Flow::Output => eRender,
    }
}
fn percent(level: f32) -> Option<u8> {
    if !(0.0..=1.0).contains(&level) {
        return None;
    }
    Some((level * 100.0).round() as u8)
}
fn mic_allowed() -> bool {
    // Do not ask Windows for a grant or open an audio capture stream.
    AppCapability::Create(&HSTRING::from("microphone"))
        .and_then(|c| c.CheckAccess())
        .is_ok_and(|a| a == AppCapabilityAccessStatus::Allowed)
}

enum Volume {
    Endpoint(IAudioEndpointVolume),
    Session(ISimpleAudioVolume),
}
/// A file with a volume such as `37` or `0 muted`, for pictures of a test build.
fn made_up() -> Option<Level> {
    let file = std::env::var_os("NEW_WIN_TEST_SOUND").filter(|_| cfg!(feature = "test-profile"))?;
    let text = std::fs::read_to_string(file).ok()?;
    let mut words = text.split_whitespace();
    Some(Level {
        percent: words.next()?.parse().ok()?,
        muted: words.next().is_some(),
    })
}

impl Volume {
    fn read(&self) -> Option<Level> {
        if let (Self::Endpoint(_), Some(level)) = (self, made_up()) {
            return Some(level);
        }
        let (value, mute) = unsafe {
            match self {
                Self::Endpoint(v) => (v.GetMasterVolumeLevelScalar().ok()?, v.GetMute().ok()?),
                Self::Session(v) => (v.GetMasterVolume().ok()?, v.GetMute().ok()?),
            }
        };
        Some(Level {
            percent: percent(value)?,
            muted: mute.as_bool(),
        })
    }

    /// Whether this process itself plays it.
    fn own(&self) -> bool {
        let Self::Session(v) = self else { return false };
        let session = v.cast::<IAudioSessionControl2>();
        let pid = session.and_then(|session| unsafe { session.GetProcessId() });
        pid.is_ok_and(|pid| pid == std::process::id())
    }

    fn set(&self, c: Change) -> bool {
        // A test changes no sound but its own.
        if cfg!(any(test, feature = "test-profile")) && !self.own() {
            return false;
        }
        let scalar = |n| f32::from(n) / 100.0;
        let event = std::ptr::null();
        unsafe {
            match (self, c) {
                (Self::Endpoint(v), Change::Volume(n)) => {
                    v.SetMasterVolumeLevelScalar(scalar(n), event)
                }
                (Self::Endpoint(v), Change::Mute(m)) => v.SetMute(m, event),
                (Self::Session(v), Change::Volume(n)) => v.SetMasterVolume(scalar(n), event),
                (Self::Session(v), Change::Mute(m)) => v.SetMute(m, event),
            }
            .is_ok()
        }
    }
}

fn master(device: &IMMDevice) -> Option<Volume> {
    unsafe { device.Activate(CLSCTX_ALL, None) }
        .ok()
        .map(Volume::Endpoint)
}

fn session_image(session: &IAudioSessionControl2) -> Option<std::path::PathBuf> {
    unsafe {
        if session.IsSystemSoundsSession() == S_OK {
            return None;
        }
        processes::identity(session.GetProcessId().ok()?)?.1
    }
}

/// Whether the program with this button on the bar has opened the session.
fn owned(session: &IAudioSessionControl2, app: &AppKey) -> bool {
    match app {
        AppKey::Image(path) => {
            session_image(session).is_some_and(|image| image.as_os_str().eq_ignore_ascii_case(path))
        }
        AppKey::App(id) => {
            let pid = unsafe { session.GetProcessId() };
            let own = pid.ok().and_then(app_id);
            own.is_some_and(|own| own.eq_ignore_ascii_case(id))
        }
        _ => false,
    }
}

fn session_name(session: &IAudioSessionControl2, uk: bool) -> String {
    unsafe {
        if session.IsSystemSoundsSession() == S_OK {
            return if uk {
                "Системні звуки"
            } else {
                "System sounds"
            }
            .into();
        }
        if let Some(name) = text(session.GetDisplayName()).filter(|n| !n.starts_with('@')) {
            return name;
        }
        if let Ok(pid) = session.GetProcessId() {
            if let Some((_, Some(file))) = processes::identity(pid)
                && let Some(name) = super::version::program_name(&file)
                    .or_else(|| Some(file.file_stem()?.to_string_lossy().into_owned()))
            {
                return name;
            }
            return format!("PID {pid}");
        }
    }
    if uk { "Програма" } else { "App" }.into()
}

/// The alarm of Windows, once.
pub fn ring() {
    use windows::core::w;
    let how = SND_ALIAS | SND_ASYNC;
    let _ = unsafe { PlaySoundW(w!("Notification.Looping.Alarm"), None, how) };
}

/// `None` for a session whose program is gone. One that is paused stays.
fn silent(state: AudioSessionState) -> Option<bool> {
    (state != AudioSessionStateExpired).then_some(state != AudioSessionStateActive)
}

fn sessions(device: &IMMDevice) -> Option<Vec<(String, IAudioSessionControl2, bool)>> {
    managed(&unsafe { device.Activate(CLSCTX_ALL, None) }.ok()?)
}

fn managed(manager: &IAudioSessionManager2) -> Option<Vec<(String, IAudioSessionControl2, bool)>> {
    unsafe {
        let list = manager.GetSessionEnumerator().ok()?;
        let count = list.GetCount().ok()?.clamp(0, 2048);
        let mut rows = Vec::new();
        for i in 0..count {
            let Ok(session) = list
                .GetSession(i)
                .and_then(|s| s.cast::<IAudioSessionControl2>())
            else {
                continue;
            };
            let Some(silent) = session.GetState().ok().and_then(silent) else {
                continue;
            };
            if let Some(id) = text(session.GetSessionInstanceIdentifier()) {
                rows.push((id, session, silent));
            }
        }
        Some(rows)
    }
}

fn mixer(
    id: &str,
    device: &IMMDevice,
    uk: bool,
    wanted: impl Fn(&IAudioSessionControl2) -> bool,
) -> Option<Vec<Control>> {
    let mut rows: Vec<_> = sessions(device)?
        .into_iter()
        .filter(|(_, session, _)| wanted(session))
        .filter_map(|(instance, session, silent)| {
            let level = Volume::Session(session.cast().ok()?).read()?;
            Some(Control {
                target: Target::Session {
                    endpoint: id.to_owned(),
                    instance,
                },
                name: session_name(&session, uk),
                image: session_image(&session),
                level,
                silent,
            })
        })
        .collect();
    rows.sort_by_cached_key(|row| row.name.to_lowercase());
    Some(rows)
}

/// Windows calls this on its own threads, which must not wait.
#[implement(
    IAudioEndpointVolumeCallback,
    IMMNotificationClient,
    IAudioSessionNotification,
    IAudioSessionEvents
)]
struct Bell {
    ring: Sender<()>,
    /// Whether the names and the list of the devices matter too.
    names: bool,
    /// The devices or their sessions are not what they were.
    moved: Arc<AtomicBool>,
}

impl Bell {
    fn ring(&self, on: bool) -> Result<()> {
        if on {
            let _ = self.ring.send(());
        }
        Ok(())
    }
    fn ring_moved(&self) -> Result<()> {
        self.moved.store(true, std::sync::atomic::Ordering::Release);
        self.ring(true)
    }
}

impl IAudioSessionNotification_Impl for Bell_Impl {
    fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Result<()> {
        self.ring_moved()
    }
}

impl IAudioSessionEvents_Impl for Bell_Impl {
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnStateChanged(&self, _: AudioSessionState) -> Result<()> {
        self.ring_moved()
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        self.ring_moved()
    }
}

impl IAudioEndpointVolumeCallback_Impl for Bell_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        self.ring(true)
    }
}

impl IMMNotificationClient_Impl for Bell_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.ring_moved()
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        self.ring(self.names)
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        self.ring(self.names)
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        self.ring(true)
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        self.ring(self.names)
    }
}

/// The microphones with their sessions. A program that listens has a session
/// that is active. Nothing here listens itself.
struct Ears {
    created: IAudioSessionNotification,
    states: IAudioSessionEvents,
    managers: Vec<IAudioSessionManager2>,
    sessions: Vec<IAudioSessionControl2>,
}

impl Ears {
    /// With the names of the programs that listen now. Windows tells `bell`
    /// about every change after that.
    fn open(audio: &Audio, bell: impl Fn() -> Bell) -> (Self, Vec<String>) {
        let mut ears = Self {
            created: bell().into(),
            states: bell().into(),
            managers: Vec::new(),
            sessions: Vec::new(),
        };
        let mut names = Vec::new();
        for device in audio.active(Flow::Input).unwrap_or_default() {
            unsafe {
                let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                    continue;
                };
                let _ = manager.RegisterSessionNotification(&ears.created);
                for (_, session, _) in managed(&manager).unwrap_or_default() {
                    let _ = session.RegisterAudioSessionNotification(&ears.states);
                    if session.GetState() == Ok(AudioSessionStateActive) {
                        names.push(session_name(&session, false));
                    }
                    ears.sessions.push(session);
                }
                ears.managers.push(manager);
            }
        }
        names.sort();
        names.dedup();
        (ears, names)
    }
}

impl Drop for Ears {
    fn drop(&mut self) {
        for session in &self.sessions {
            let _ = unsafe { session.UnregisterAudioSessionNotification(&self.states) };
        }
        for manager in &self.managers {
            let _ = unsafe { manager.UnregisterSessionNotification(&self.created) };
        }
    }
}

/// Starts or ends the messages of one output.
fn listen(
    output: Option<(String, Volume)>,
    callback: &IAudioEndpointVolumeCallback,
    on: bool,
) -> Option<(String, Volume)> {
    if let Some((_, Volume::Endpoint(volume))) = &output {
        let _ = unsafe {
            if on {
                volume.RegisterControlChangeNotify(callback)
            } else {
                volume.UnregisterControlChangeNotify(callback)
            }
        };
    }
    output
}

impl Audio {
    pub fn connect() -> Result<Self> {
        let runtime = Runtime::enter()?;
        let enumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        Ok(Self {
            enumerator,
            news: None,
            _runtime: runtime,
        })
    }

    /// For many readings in a row. The devices are looked up again only when
    /// Windows tells of a change, which costs far less.
    pub fn watching(mut self) -> Self {
        let (ring, bell) = channel();
        let client: IMMNotificationClient = Bell {
            ring,
            names: true,
            moved: Default::default(),
        }
        .into();
        let watched = unsafe {
            self.enumerator
                .RegisterEndpointNotificationCallback(&client)
        };
        self.news = watched.is_ok().then(|| News {
            client,
            bell,
            routes: Default::default(),
        });
        self
    }

    fn current(&self, flow: Flow) -> Option<(String, IMMDevice)> {
        let device = unsafe {
            self.enumerator
                .GetDefaultAudioEndpoint(endpoint(flow), eMultimedia)
        }
        .ok()?;
        let id = text(unsafe { device.GetId() })?;
        Some((id, device))
    }
    fn active(&self, flow: Flow) -> Option<Vec<IMMDevice>> {
        unsafe {
            let list = self
                .enumerator
                .EnumAudioEndpoints(endpoint(flow), DEVICE_STATE_ACTIVE)
                .ok()?;
            let count = list.GetCount().ok()?.min(1024);
            Some((0..count).filter_map(|i| list.Item(i).ok()).collect())
        }
    }
    fn devices(&self, flow: Flow) -> Option<Vec<Device>> {
        let all = self.active(flow)?.into_iter();
        let named = |device: IMMDevice| Some(describe(text(unsafe { device.GetId() })?, &device));
        Some(all.filter_map(named).collect())
    }
    /// The devices with the level of now.
    fn route(&self, flow: Flow) -> (Route, Option<IMMDevice>) {
        /// Should Windows not tell of something.
        const RENEW: Duration = Duration::from_secs(5);
        let Some(news) = &self.news else {
            let (route, device, _) = self.read_route(flow);
            return (route, device);
        };
        let mut routes = news.routes.borrow_mut();
        if news.bell.try_iter().count() > 0 {
            *routes = Default::default();
        }
        let slot = &mut routes[flow as usize];
        if let Some(known) = slot.take_if(|k| k.at.elapsed() < RENEW)
            && let Some(level) = known.volume.read()
        {
            let mut route = known.route.clone();
            if let Some(master) = &mut route.master {
                master.level = level;
            }
            let device = known.device.clone();
            *slot = Some(known);
            return (route, Some(device));
        }
        let at = Instant::now();
        let (route, device, volume) = self.read_route(flow);
        *slot = device.clone().zip(volume).map(|(device, volume)| Known {
            at,
            route: route.clone(),
            device,
            volume,
        });
        (route, device)
    }
    fn read_route(&self, flow: Flow) -> (Route, Option<IMMDevice>, Option<Volume>) {
        let mut route = Route {
            devices: self.devices(flow).unwrap_or_default(),
            ..Default::default()
        };
        let Some((id, device)) = self.current(flow) else {
            return (route, None, None);
        };
        // The device in use comes first.
        let active = match route.devices.iter().position(|d| d.id == id) {
            Some(n) => route.devices.remove(n),
            None => describe(id.clone(), &device),
        };
        let name = active.name.clone();
        route.devices.insert(0, active);
        route.active = Some(id.clone());
        let target = match flow {
            Flow::Input => Target::Input(id),
            Flow::Output => Target::Output(id),
        };
        let volume = master(&device);
        let level = volume.as_ref().and_then(Volume::read);
        route.master = level.map(|level| Control {
            target,
            name,
            image: None,
            level,
            silent: false,
        });
        (route, Some(device), volume.filter(|_| level.is_some()))
    }
    pub fn snapshot(&self, uk: bool, with_sessions: bool, meter: bool) -> Snapshot {
        let (output, speaker) = self.route(Flow::Output);
        let (input, microphone) = self.route(Flow::Input);
        let sessions = if with_sessions {
            output
                .active
                .as_deref()
                .zip(speaker.as_ref())
                .and_then(|(id, d)| mixer(id, d, uk, |_| true))
        } else {
            None
        };
        let peak = if meter && mic_allowed() {
            microphone.and_then(|device| unsafe {
                let m: IAudioMeterInformation = device.Activate(CLSCTX_ALL, None).ok()?;
                percent(m.GetPeakValue().ok()?)
            })
        } else {
            None
        };
        Snapshot {
            output,
            input,
            sessions,
            peak,
        }
    }

    /// Every session of one program on the output in use. Most have one.
    pub fn of(&self, app: &AppKey, uk: bool) -> Vec<Control> {
        self.current(Flow::Output)
            .and_then(|(id, device)| mixer(&id, &device, uk, |session| owned(session, app)))
            .unwrap_or_default()
    }

    /// Reports the volume of the output now and after each change, until
    /// `report` refuses. `None` means that the computer has no output. Tells
    /// also which programs listen to a microphone, once this changes.
    pub fn follow(report: impl Fn(Option<Level>) -> bool, listening: impl Fn(Vec<String>)) {
        let Ok(audio) = Self::connect() else { return };
        let (ring, bell) = channel();
        let moved = Arc::new(AtomicBool::new(true));
        let new = || Bell {
            ring: ring.clone(),
            names: false,
            moved: moved.clone(),
        };
        let devices: IMMNotificationClient = new().into();
        let volume: IAudioEndpointVolumeCallback = new().into();
        let (mut ears, mut listeners) = (None, Vec::new());
        let registered = unsafe {
            audio
                .enumerator
                .RegisterEndpointNotificationCallback(&devices)
        };
        // Windows tells about each change. The slow look is for a driver that
        // does not, and one that was caught is asked more often.
        let mut pause = Duration::from_secs(30);
        let (mut told, mut last) = (true, None);
        let mut heard: Option<(String, Volume)> = None;
        loop {
            let now = audio.current(Flow::Output);
            if now.as_ref().map(|n| &n.0) != heard.as_ref().map(|h| &h.0) {
                listen(heard.take(), &volume, false);
                heard = listen(
                    now.and_then(|(id, device)| Some((id, master(&device)?))),
                    &volume,
                    true,
                );
            }
            let level = heard.as_ref().and_then(|(_, v)| v.read());
            if last != Some(level) {
                last = Some(level);
                if !told {
                    pause = Duration::from_secs(4);
                }
                if !report(level) {
                    break;
                }
            }
            if moved.swap(false, AcqRel) {
                let (next, names) = Ears::open(&audio, new);
                // The earlier ones hear until the new ones do.
                ears.replace(next);
                if names != listeners {
                    listeners.clone_from(&names);
                    listening(names);
                }
            }
            told = match bell.recv_timeout(pause) {
                Ok(()) => {
                    while bell.try_recv().is_ok() {}
                    true
                }
                Err(RecvTimeoutError::Timeout) => false,
                Err(RecvTimeoutError::Disconnected) => break,
            };
        }
        drop(ears);
        listen(heard, &volume, false);
        if registered.is_ok() {
            let _ = unsafe {
                audio
                    .enumerator
                    .UnregisterEndpointNotificationCallback(&devices)
            };
        }
    }

    fn resolve(&self, target: &Target) -> Option<Volume> {
        let (id, device) = self.current(target.flow())?;
        if id != target.endpoint() {
            return None;
        }
        match target {
            Target::Session { instance, .. } => {
                let (_, session, _) = sessions(&device)?
                    .into_iter()
                    .find(|(v, ..)| v == instance)?;
                Some(Volume::Session(session.cast().ok()?))
            }
            _ => master(&device),
        }
    }
    /// Make a device the one that programs use. The device for calls stays.
    /// True once Windows names it as the current one.
    #[cfg(not(any(test, feature = "test-profile")))]
    pub fn choose(&self, flow: Flow, id: &str) -> bool {
        let set = self.set_default(flow, id).is_ok();
        // The word of Windows about it may come only after the next reading.
        if let Some(news) = &self.news {
            news.routes.take();
        }
        set && self.current(flow).is_some_and(|(current, _)| current == id)
    }
    #[cfg(any(test, feature = "test-profile"))]
    pub fn choose(&self, _: Flow, _: &str) -> bool {
        false
    }
    #[cfg_attr(feature = "test-profile", allow(dead_code))]
    fn set_default(&self, flow: Flow, id: &str) -> Result<()> {
        // It could be gone by now, and Windows would keep its name.
        let devices = self.devices(flow).unwrap_or_default();
        if !devices.iter().any(|d| d.id == id) {
            return Err(E_FAIL.into());
        }
        let id = HSTRING::from(id);
        unsafe {
            let policy: raw::Policy = CoCreateInstance(&POLICY, None, CLSCTX_ALL)?;
            for role in [eConsole, eMultimedia] {
                policy.SetDefaultEndpoint(PCWSTR(id.as_ptr()), role).ok()?;
            }
        }
        Ok(())
    }

    pub fn apply(&self, request: &Request) -> bool {
        let target = &request.control.target;
        let Some(v) = self.resolve(target) else {
            return false;
        };
        let Some(actual) = v.read() else { return false };
        // An endpoint may have changed during session enumeration. Never
        // redirect an old request to the current default.
        if self
            .current(target.flow())
            .is_none_or(|(id, _)| id != target.endpoint())
        {
            return false;
        }
        request.apply(target, actual, |c| v.set(c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn percent_rejects_invalid_samples() {
        assert_eq!(percent(0.0), Some(0));
        assert_eq!(percent(0.641), Some(64));
        assert_eq!(percent(1.0), Some(100));
        assert_eq!(percent(-0.1), None);
        assert_eq!(percent(f32::NAN), None);
    }
    #[test]
    fn a_paused_program_stays_in_the_mixer_until_it_is_gone() {
        assert_eq!(silent(AudioSessionStateActive), Some(false));
        assert_eq!(silent(AudioSessionStateInactive), Some(true));
        assert_eq!(silent(AudioSessionStateExpired), None);
    }
    #[test]
    fn the_volume_is_told_at_once_and_after_a_word_of_windows() {
        let (ring, bell) = channel();
        let moved = Arc::new(AtomicBool::new(false));
        let new = || Bell {
            ring: ring.clone(),
            names: false,
            moved: moved.clone(),
        };
        let volume: IAudioEndpointVolumeCallback = new().into();
        unsafe { volume.OnNotify(std::ptr::null_mut()) }.unwrap();
        assert_eq!(bell.try_recv(), Ok(()));
        assert!(!moved.swap(false, AcqRel));
        let session: IAudioSessionEvents = new().into();
        unsafe { session.OnStateChanged(AudioSessionStateActive) }.unwrap();
        assert_eq!(bell.try_recv(), Ok(()));
        assert!(moved.swap(false, AcqRel));
        let told = std::cell::Cell::new(0);
        let report = |level: Option<Level>| {
            told.set(told.get() + 1);
            assert!(level.is_none_or(|l| l.percent <= 100));
            false
        };
        Audio::follow(report, |_| ());
        assert!(told.get() <= 1);
        // The messages of the real microphones start and end without a word.
        if let Ok(audio) = Audio::connect() {
            let (ears, _) = Ears::open(&audio, new);
            let inputs = audio.devices(Flow::Input).unwrap_or_default().len();
            assert!(ears.managers.len() <= inputs);
        }
    }
    #[test]
    fn known_devices_are_read_anew_after_a_word_of_windows() {
        let Ok(audio) = Audio::connect().map(Audio::watching) else {
            return;
        };
        let news = audio.news.as_ref().unwrap();
        let read = || {
            let from = Instant::now();
            let (route, _) = audio.route(Flow::Output);
            let known = news.routes.borrow()[Flow::Output as usize]
                .as_ref()
                .map(|k| k.at >= from);
            (route.devices, route.active, known)
        };
        let (devices, active, first) = read();
        let real = Audio::connect().unwrap().route(Flow::Output).0;
        assert_eq!((&devices, &active), (&real.devices, &real.active));
        // A computer without an output has nothing to keep.
        if first.is_none() {
            return;
        }
        // Another program may change something just now.
        let kept = (0..20).any(|_| read() == (devices.clone(), active.clone(), Some(false)));
        assert!(kept);
        unsafe { news.client.OnDeviceAdded(PCWSTR::null()) }.unwrap();
        assert_eq!(read(), (devices, active, Some(true)));
    }
    /// Windows knows the interface and refuses a device that does not exist.
    #[test]
    fn a_device_that_is_gone_is_never_chosen() {
        let Ok(audio) = Audio::connect() else { return };
        let before = [Flow::Output, Flow::Input].map(|f| audio.current(f).map(|c| c.0));
        assert!(audio.set_default(Flow::Output, "nothing").is_err());
        let policy: raw::Policy = unsafe { CoCreateInstance(&POLICY, None, CLSCTX_ALL) }.unwrap();
        let id = HSTRING::from("nothing");
        let answer = unsafe { policy.SetDefaultEndpoint(PCWSTR(id.as_ptr()), eMultimedia) };
        assert!(answer.is_err(), "{answer:?}");
        let after = [Flow::Output, Flow::Input].map(|f| audio.current(f).map(|c| c.0));
        assert_eq!(before, after);
    }
    #[test]
    fn read_only_inventory_without_microphone_meter_or_writes() {
        let Ok(audio) = Audio::connect() else { return };
        let snapshot = audio.snapshot(true, true, false);
        assert!(snapshot.peak.is_none());
        for control in snapshot
            .output
            .master
            .iter()
            .chain(snapshot.input.master.iter())
            .chain(snapshot.sessions.iter().flatten())
        {
            assert_eq!(snapshot.find(&control.target), Some(control));
            assert!(control.level.percent <= 100);
            assert!(!control.target.endpoint().is_empty());
        }
    }
}
