//! Windows services. Listing needs no special rights. Every command names one
//! service and reports the state Windows confirmed.
use super::desktops::Watch;
use std::{
    collections::HashMap,
    io,
    path::PathBuf,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{
            ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_NOT_ACTIVE, FILETIME, WIN32_ERROR,
        },
        System::{Registry::*, Services::*, SystemServices::SERVICE_USER_SERVICE},
        UI::Shell::IsUserAnAdmin,
    },
    core::{HSTRING, PCWSTR, PWSTR, Result, w},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    Stopped,
    Paused,
    /// Starting, stopping, pausing or resuming.
    Changing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    Automatic,
    Delayed,
    Manual,
    Disabled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    /// The identity. The display name can repeat or change with the language.
    pub name: String,
    pub title: String,
    pub state: State,
    pub pid: Option<u32>,
    pub can_stop: bool,
    /// None when Windows does not let this user read the configuration.
    pub start: Option<Start>,
    pub account: Option<String>,
    /// Runs for each person who signs in, under the account of that person.
    /// Windows names no account then.
    pub personal: bool,
    pub about: About,
}

/// What does not change while the service stays the same.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct About {
    pub description: Option<String>,
    /// The existing file that it runs in. Many services share one.
    pub program: Option<PathBuf>,
}

type Configuration = (Option<Start>, Option<String>, About);

/// By the name of the service, with the time when its key in the registry was
/// written last. The list is read every second, and asking about every service
/// on its own would take nearly all of the time, here and in Windows. The first
/// part is the time when these times were read.
static CONFIGURED: Mutex<Option<(Instant, Configured)>> = Mutex::new(None);
type Configured = HashMap<String, (u64, Configuration)>;

/// Where Windows keeps the services. Something else can be written below it.
const PLACE: PCWSTR = w!(r"SYSTEM\CurrentControlSet\Services");

/// Whether something was written there since the last call.
fn changed() -> bool {
    static WATCH: LazyLock<Option<Mutex<Watch>>> =
        LazyLock::new(|| Watch::new(HKEY_LOCAL_MACHINE, PLACE).map(Mutex::new));
    let watch = WATCH.as_ref().and_then(|watch| watch.lock().ok());
    watch.is_none_or(|watch| watch.changed())
}

struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

fn manager(access: u32) -> Result<Handle> {
    unsafe { OpenSCManagerW(None, None, access) }.map(Handle)
}

fn open(manager: &Handle, name: &str, access: u32) -> Result<Handle> {
    unsafe { OpenServiceW(manager.0, &HSTRING::from(name), access) }.map(Handle)
}

fn text(value: PWSTR) -> String {
    if value.is_null() {
        return String::new();
    }
    String::from_utf16_lossy(unsafe { value.as_wide() })
}

fn state(status: SERVICE_STATUS_CURRENT_STATE) -> State {
    match status {
        SERVICE_RUNNING => State::Running,
        SERVICE_STOPPED => State::Stopped,
        SERVICE_PAUSED => State::Paused,
        _ => State::Changing,
    }
}

/// Aligned storage for records that Windows fills with pointers into itself.
fn records(bytes: u32) -> Vec<u64> {
    vec![0; (bytes as usize).div_ceil(8)]
}

fn as_bytes(buffer: &mut [u64]) -> &mut [u8] {
    let len = size_of_val(buffer);
    unsafe { std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast(), len) }
}

/// What runs in one process.
#[derive(Clone, Debug, Default)]
pub struct Host {
    /// Its services, by the names that people see.
    pub titles: Vec<String>,
    /// Windows starts services in one process only under the same account.
    pub account: Option<String>,
    /// The first service, which the account was read from.
    name: String,
}

/// The first service of a process and its account.
type Accounts = HashMap<u32, (String, Option<String>)>;

/// The services of every process that runs some.
pub fn hosted() -> io::Result<HashMap<u32, Host>> {
    // The account of a process does not change, so each is asked for once.
    static KNOWN: Mutex<Option<Accounts>> = Mutex::new(None);
    let manager = manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE)?;
    let mut hosted = HashMap::<_, Host>::new();
    each(&manager, SERVICE_ACTIVE, |item| {
        let pid = item.ServiceStatusProcess.dwProcessId;
        let host = hosted.entry(pid).or_default();
        if host.titles.is_empty() {
            host.name = text(item.lpServiceName);
        }
        host.titles.push(text(item.lpDisplayName));
    })?;
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let known = known.get_or_insert_default();
    // The number of a process that has ended can come back for another one.
    known.retain(|pid, (name, _)| hosted.get(pid).is_some_and(|host| host.name == *name));
    for (pid, host) in &mut hosted {
        let (_, account) = known.entry(*pid).or_insert_with(|| {
            let (_, account, _) = configuration(&manager, &host.name);
            (host.name.clone(), account)
        });
        host.account.clone_from(account);
    }
    Ok(hosted)
}

pub fn list() -> io::Result<Vec<Service>> {
    let manager = manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE)?;
    // Hundreds of keys are not read again as long as nobody writes there. In
    // case a notice was lost they are sometimes.
    const AGAIN: Duration = Duration::from_secs(60);
    let changed = changed();
    let known = CONFIGURED.lock().ok().and_then(|mut all| all.take());
    let (at, mut before) = known.map_or_else(Default::default, |(at, all)| (Some(at), all));
    let at = at.filter(|at| !changed && at.elapsed() < AGAIN);
    let written = at.is_none().then(written);
    let at = at.unwrap_or_else(Instant::now);
    let mut configured = HashMap::with_capacity(before.len());
    let mut services = Vec::with_capacity(before.len());
    each(&manager, SERVICE_STATE_ALL, |item| {
        let status = &item.ServiceStatusProcess;
        let name = text(item.lpServiceName);
        let known = before.remove(&name);
        let time = match &written {
            Some(written) => written.get(&name.to_lowercase()).copied(),
            None => known.as_ref().map(|(at, _)| *at),
        };
        let known = known.filter(|(at, _)| Some(*at) == time);
        let known = known.map(|(_, known)| known);
        let known = known.unwrap_or_else(|| configuration(&manager, &name));
        // What Windows refused to tell once can work the next time.
        if let Some(time) = time.filter(|_| known.0.is_some()) {
            configured.insert(name.clone(), (time, known.clone()));
        }
        let (start, account, about) = known;
        services.push(Service {
            title: text(item.lpDisplayName),
            state: state(status.dwCurrentState),
            pid: (status.dwProcessId != 0).then_some(status.dwProcessId),
            can_stop: status.dwControlsAccepted & SERVICE_ACCEPT_STOP != 0,
            start,
            account,
            personal: status.dwServiceType.0 & SERVICE_USER_SERVICE != 0,
            about,
            name,
        });
    })?;
    if let Ok(mut all) = CONFIGURED.lock() {
        *all = Some((at, configured));
    }
    Ok(services)
}

/// When the registry key of every service was written last, by its name in small
/// letters. All that `configuration` tells is kept there.
fn written() -> HashMap<String, u64> {
    let mut written = HashMap::new();
    let mut key = HKEY::default();
    let open = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, PLACE, None, KEY_READ, &mut key) };
    if open.is_err() {
        return written;
    }
    // No name of a key is longer.
    let mut name = [0; 256];
    for n in 0.. {
        let (mut length, mut time) = (name.len() as u32, FILETIME::default());
        let start = Some(PWSTR(name.as_mut_ptr()));
        let last = Some(&raw mut time);
        let found = unsafe { RegEnumKeyExW(key, n, start, &mut length, None, None, None, last) };
        if found.is_err() {
            break;
        }
        let name = String::from_utf16_lossy(&name[..length as usize]).to_lowercase();
        let time = u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
        written.insert(name, time);
    }
    let _ = unsafe { RegCloseKey(key) };
    written
}

fn each(
    manager: &Handle,
    which: ENUM_SERVICE_STATE,
    mut take: impl FnMut(&ENUM_SERVICE_STATUS_PROCESSW),
) -> io::Result<()> {
    let mut resume = 0u32;
    // A service installed during the listing only makes another round.
    let mut buffer = records(256 * 1024);
    loop {
        let (mut needed, mut count) = (0u32, 0u32);
        let result = unsafe {
            EnumServicesStatusExW(
                manager.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                which,
                Some(as_bytes(&mut buffer)),
                &mut needed,
                &mut count,
                Some(&mut resume),
                PCWSTR::null(),
            )
        };
        if let Err(error) = &result
            && error.code() != windows::Win32::Foundation::ERROR_MORE_DATA.to_hresult()
        {
            return Err(error.clone().into());
        }
        let items = unsafe {
            std::slice::from_raw_parts(
                buffer.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                count as usize,
            )
        };
        items.iter().for_each(&mut take);
        if result.is_ok() {
            return Ok(());
        }
        if count == 0 {
            // One record alone did not fit.
            buffer = records(needed.max(buffer.len() as u32 * 16));
        }
    }
}

fn configuration(manager: &Handle, name: &str) -> Configuration {
    let read = || -> Result<Configuration> {
        let service = open(manager, name, SERVICE_QUERY_CONFIG)?;
        let mut needed = 0;
        // Windows documents 8 KiB as the largest possible answer.
        let mut buffer = records(8192);
        let config = buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
        unsafe { QueryServiceConfigW(service.0, Some(config), 8192, &mut needed)? };
        let config = unsafe { &*config };
        let start = match config.dwStartType {
            SERVICE_AUTO_START if delayed(&service) => Some(Start::Delayed),
            SERVICE_AUTO_START => Some(Start::Automatic),
            SERVICE_DEMAND_START => Some(Start::Manual),
            SERVICE_DISABLED => Some(Start::Disabled),
            _ => None,
        };
        let account = text(config.lpServiceStartName);
        let about = About {
            description: description(&service),
            program: super::run::program(&text(config.lpBinaryPathName)),
        };
        Ok((start, (!account.is_empty()).then_some(account), about))
    };
    read().unwrap_or_default()
}

/// In the language of Windows and as one line.
fn description(service: &Handle) -> Option<String> {
    // Windows documents 8 KiB as the largest possible answer.
    let mut buffer = records(8192);
    let (kind, mut needed) = (SERVICE_CONFIG_DESCRIPTION, 0);
    unsafe { QueryServiceConfig2W(service.0, kind, Some(as_bytes(&mut buffer)), &mut needed) }
        .ok()?;
    let found = unsafe { &*buffer.as_ptr().cast::<SERVICE_DESCRIPTIONW>() };
    let words = text(found.lpDescription);
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    // Windows gives back the place of words that it could not find.
    (!words.is_empty() && !words.starts_with('@')).then_some(words)
}

fn delayed(service: &Handle) -> bool {
    let mut buffer = records(size_of::<SERVICE_DELAYED_AUTO_START_INFO>() as u32);
    let mut needed = 0;
    unsafe {
        QueryServiceConfig2W(
            service.0,
            SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
            Some(as_bytes(&mut buffer)),
            &mut needed,
        )
    }
    .is_ok_and(|()| buffer[0] as u32 != 0)
}

/// Whether this program has the rights that most services ask for.
pub fn allowed() -> bool {
    unsafe { IsUserAnAdmin() }.as_bool()
}

/// Running services that Windows stops together with this one.
pub fn dependents(name: &str) -> io::Result<Vec<String>> {
    let manager = manager(SC_MANAGER_CONNECT)?;
    let service = open(&manager, name, SERVICE_ENUMERATE_DEPENDENTS)?;
    let (mut needed, mut count) = (0, 0);
    // The first call only asks for the size.
    let sized = unsafe {
        EnumDependentServicesW(service.0, SERVICE_ACTIVE, None, 0, &mut needed, &mut count)
    };
    if sized.is_ok() {
        return Ok(Vec::new());
    }
    let mut buffer = records(needed);
    let first = buffer.as_mut_ptr().cast::<ENUM_SERVICE_STATUSW>();
    unsafe {
        EnumDependentServicesW(
            service.0,
            SERVICE_ACTIVE,
            Some(first),
            needed,
            &mut needed,
            &mut count,
        )?;
        Ok(std::slice::from_raw_parts(first, count as usize)
            .iter()
            .map(|item| text(item.lpServiceName))
            .collect())
    }
}

const PATIENCE: Duration = Duration::from_secs(30);

/// Waits until Windows confirms the state. Call from a worker.
pub fn start(name: &str) -> io::Result<()> {
    let manager = manager(SC_MANAGER_CONNECT)?;
    let service = open(&manager, name, SERVICE_START | SERVICE_QUERY_STATUS)?;
    let asked = unsafe { StartServiceW(service.0, None) };
    unless(asked, ERROR_SERVICE_ALREADY_RUNNING)?;
    settle(&service, State::Running)
}

/// Refuses while other running services depend on it. The caller has to name
/// and stop those first.
pub fn stop(name: &str) -> io::Result<()> {
    let manager = manager(SC_MANAGER_CONNECT)?;
    let service = open(&manager, name, SERVICE_STOP | SERVICE_QUERY_STATUS)?;
    let mut status = SERVICE_STATUS::default();
    let asked = unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) };
    unless(asked, ERROR_SERVICE_NOT_ACTIVE)?;
    settle(&service, State::Stopped)
}

/// The service was already in the wanted state, for example since the question.
fn unless(asked: Result<()>, already: WIN32_ERROR) -> Result<()> {
    asked.or_else(|e| {
        if e.code() == already.to_hresult() {
            Ok(())
        } else {
            Err(e)
        }
    })
}

fn settle(service: &Handle, expected: State) -> io::Result<()> {
    let start = Instant::now();
    loop {
        let mut status = SERVICE_STATUS::default();
        unsafe { QueryServiceStatus(service.0, &mut status)? };
        match state(status.dwCurrentState) {
            now if now == expected => return Ok(()),
            State::Changing if start.elapsed() < PATIENCE => {}
            State::Changing => return Err(io::ErrorKind::TimedOut.into()),
            // It started and gave up at once, or refused to stop.
            _ => return Err(io::Error::other("the service did not change its state")),
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_is_named_by_the_services_that_run_in_it() {
        let hosted = hosted().unwrap();
        assert!(!hosted.contains_key(&0) && hosted.len() > 5);
        for service in list().unwrap() {
            let own = service.pid.and_then(|pid| hosted.get(&pid));
            // Another one can start or stop between the two readings.
            if service.state == State::Running && own.is_some_and(|o| o.titles.len() > 1) {
                let own = own.unwrap();
                assert_eq!(own.account, service.account, "{}", service.name);
                return assert!(own.titles.contains(&service.title));
            }
        }
    }

    #[test]
    fn only_a_service_of_a_person_who_signs_in_can_be_without_an_account_and_say_why() {
        let services = list().unwrap();
        let personal: Vec<_> = services.iter().filter(|s| s.personal).collect();
        // Windows always has some, such as the one of the clipboard.
        assert!(!personal.is_empty() && personal.len() < services.len() / 2);
        assert!(
            services
                .iter()
                .filter(|s| !s.personal)
                .any(|s| s.account.is_some())
        );
        for service in personal {
            assert_eq!(service.account, None, "{}", service.name);
        }
    }

    #[test]
    fn services_say_what_they_do_and_which_program_they_are() {
        let services = list().unwrap();
        let known = |f: fn(&Service) -> bool| services.iter().filter(|s| f(s)).count();
        assert!(known(|s| s.about.description.is_some()) * 2 > services.len());
        assert!(known(|s| s.about.program.is_some()) * 2 > services.len());
        for service in &services {
            let words = service.about.description.as_deref().unwrap_or_default();
            assert!(!words.starts_with('@') && !words.contains('\n'), "{words}");
        }
    }

    // Only reads. No test may start or stop a service of this computer.
    #[test]
    fn the_list_names_every_service_once_and_agrees_with_its_state() {
        let services = list().unwrap();
        // The second time the registry is not read, unless somebody wrote there.
        for (before, now) in services.iter().zip(&list().unwrap()) {
            let about = |s: &Service| (s.name.clone(), s.start, s.account.clone(), s.about.clone());
            assert_eq!(about(before), about(now));
        }
        let mut names: Vec<_> = services.iter().map(|s| s.name.to_lowercase()).collect();
        names.sort();
        let count = names.len();
        names.dedup();
        assert!(count > 20 && names.len() == count);
        for service in &services {
            assert_eq!(
                service.state == State::Stopped,
                service.pid.is_none(),
                "{service:?}"
            );
        }
        let rpc = services.iter().find(|s| s.name == "RpcSs").unwrap();
        assert_eq!(
            (rpc.state, rpc.start),
            (State::Running, Some(Start::Automatic))
        );
        // Windows hides the dependents of its core services from normal users.
        let named = services
            .iter()
            .filter_map(|s| dependents(&s.name).ok())
            .find(|names| !names.is_empty())
            .unwrap();
        assert!(named.iter().all(|n| names.contains(&n.to_lowercase())));
        assert!(dependents("no such service").is_err());
    }
}
