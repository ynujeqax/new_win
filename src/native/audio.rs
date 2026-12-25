//! All Core Audio interfaces live on a single background MTA for as long as
//! the sound panel is open. Only immutable values leave this thread.
use super::{processes, shell::take_string};
use crate::taskbar::audio::*;
use std::{
    sync::mpsc::{RecvTimeoutError, Sender, channel},
    time::Duration,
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
        GUID, HRESULT, HSTRING, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, PWSTR, Result,
        implement,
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

struct Runtime(std::marker::PhantomData<*mut ()>);
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

pub struct Audio {
    enumerator: IMMDeviceEnumerator,
    _runtime: Runtime,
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

    #[cfg(not(any(test, feature = "test-profile")))]
    fn set(&self, c: Change) -> bool {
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
    #[cfg(any(test, feature = "test-profile"))]
    fn set(&self, _: Change) -> bool {
        false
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

/// `None` for a session whose program is gone. One that is paused stays.
fn silent(state: AudioSessionState) -> Option<bool> {
    (state != AudioSessionStateExpired).then_some(state != AudioSessionStateActive)
}

fn sessions(device: &IMMDevice) -> Option<Vec<(String, IAudioSessionControl2, bool)>> {
    unsafe {
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None).ok()?;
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

fn mixer(id: &str, device: &IMMDevice, uk: bool) -> Option<Vec<Control>> {
    let mut rows: Vec<_> = sessions(device)?
        .into_iter()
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
#[implement(IAudioEndpointVolumeCallback, IMMNotificationClient)]
struct Bell(Sender<()>);

impl IAudioEndpointVolumeCallback_Impl for Bell_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

impl IMMNotificationClient_Impl for Bell_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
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
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        let runtime = Runtime(std::marker::PhantomData);
        let enumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        Ok(Self {
            enumerator,
            _runtime: runtime,
        })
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
    fn devices(&self, flow: Flow) -> Option<Vec<Device>> {
        unsafe {
            let list = self
                .enumerator
                .EnumAudioEndpoints(endpoint(flow), DEVICE_STATE_ACTIVE)
                .ok()?;
            let count = list.GetCount().ok()?.min(1024);
            Some(
                (0..count)
                    .filter_map(|i| {
                        let endpoint = list.Item(i).ok()?;
                        let id = text(endpoint.GetId())?;
                        Some(describe(id, &endpoint))
                    })
                    .collect(),
            )
        }
    }
    fn route(&self, flow: Flow) -> (Route, Option<IMMDevice>) {
        let mut route = Route {
            devices: self.devices(flow).unwrap_or_default(),
            ..Default::default()
        };
        let Some((id, device)) = self.current(flow) else {
            return (route, None);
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
        route.master = master(&device).and_then(|v| v.read()).map(|level| Control {
            target,
            name,
            image: None,
            level,
            silent: false,
        });
        (route, Some(device))
    }
    pub fn snapshot(&self, uk: bool, with_sessions: bool, meter: bool) -> Snapshot {
        let (output, speaker) = self.route(Flow::Output);
        let (input, microphone) = self.route(Flow::Input);
        let sessions = if with_sessions {
            output
                .active
                .as_deref()
                .zip(speaker.as_ref())
                .and_then(|(id, d)| mixer(id, d, uk))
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

    /// Reports the volume of the output now and after each change, until
    /// `report` refuses. `None` means that the computer has no output.
    pub fn follow(report: impl Fn(Option<Level>) -> bool) {
        let Ok(audio) = Self::connect() else { return };
        let (ring, bell) = channel();
        let devices: IMMNotificationClient = Bell(ring.clone()).into();
        let volume: IAudioEndpointVolumeCallback = Bell(ring).into();
        let registered = unsafe {
            audio
                .enumerator
                .RegisterEndpointNotificationCallback(&devices)
        };
        let mut heard: Option<(String, Volume)> = None;
        let mut last = None;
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
                if !report(level) {
                    break;
                }
            }
            // Windows tells about each change. The slow look is for a driver
            // that does not.
            match bell.recv_timeout(Duration::from_secs(4)) {
                Ok(()) => while bell.try_recv().is_ok() {},
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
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
        self.set_default(flow, id).is_ok()
            && self.current(flow).is_some_and(|(current, _)| current == id)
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
        let volume: IAudioEndpointVolumeCallback = Bell(ring).into();
        unsafe { volume.OnNotify(std::ptr::null_mut()) }.unwrap();
        assert_eq!(bell.try_recv(), Ok(()));
        let told = std::cell::Cell::new(0);
        Audio::follow(|level| {
            told.set(told.get() + 1);
            assert!(level.is_none_or(|l| l.percent <= 100));
            false
        });
        assert!(told.get() <= 1);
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
