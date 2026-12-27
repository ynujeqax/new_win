//! A single executable with independent, on-demand native windows.
mod bar;
mod chrome;
mod closing;
mod controls;
mod files;
mod manager;
mod process_model;
mod window;

use new_win::{
    native::{
        again,
        file_use::rights,
        tasks::{self, Surface},
        tray::stock,
    },
    start::paths::Item,
};
use std::{
    ffi::{OsStr, OsString},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Mutex, MutexGuard, PoisonError,
        mpsc::{self, Receiver, Sender},
    },
    thread::ThreadId,
    time::Duration,
};
use windows::{
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
    core::{Error, Result},
};

/// Ukrainian writes a decimal comma, a space before the percent and keeps the
/// unit on the line of its number. Give only the measured value, never a name
/// or a version.
fn amount(uk: bool, text: String) -> String {
    if !uk {
        return text;
    }
    text.replace('.', ",")
        .replace('%', "\u{a0}%")
        .replace(' ', "\u{a0}")
}

#[derive(Debug, PartialEq)]
enum Route {
    Bar,
    Start,
    StartSettings,
    /// Started by the taskbar, so that Start opens at once.
    StartAhead,
    /// Started by the taskbar. Brings the one of Windows back after it.
    AfterBar,
    Files(Option<PathBuf>),
    ReceiveTab,
    Select {
        folder: PathBuf,
        name: OsString,
    },
    Reveal(Item),
    Parent(Item),
    Processes,
    Performance(manager::Resource),
    Inspect(manager::Request),
    /// Started by Task Manager with administrator rights, only for an answer.
    FileUsers {
        server: u32,
        serial: u32,
        path: PathBuf,
    },
}

/// Windows writes the root of a disk as "D:\", where the backslash belongs to
/// the quotation mark. No path has such a mark, so the pair is put right here.
fn folder(arg: &OsStr) -> PathBuf {
    let text: Vec<u16> = arg.encode_wide().collect();
    match text.strip_suffix(&[u16::from(b'"')]) {
        Some(path) => OsString::from_wide(&[path, &[u16::from(b'\\')]].concat()).into(),
        None => arg.into(),
    }
}

fn parse(args: &[OsString]) -> Option<Route> {
    match args {
        [] => Some(Route::Bar),
        [arg] if arg == "--taskbar" => Some(Route::Bar),
        [arg] if arg == "--start" => Some(Route::Start),
        [arg] if arg == "--start-settings" => Some(Route::StartSettings),
        [arg] if arg == "--start-ahead" => Some(Route::StartAhead),
        [arg] if arg == AFTER_BAR => Some(Route::AfterBar),
        [arg] if arg == "--files" => Some(Route::Files(None)),
        [arg] if arg == "--receive-tab" => Some(Route::ReceiveTab),
        [arg, path] if arg == "--files" && !path.is_empty() => {
            Some(Route::Files(Some(folder(path))))
        }
        [arg, path] if arg == "--select" => {
            let path = Path::new(path);
            let name = path.file_name()?;
            if !path.is_absolute()
                || !path
                    .as_os_str()
                    .as_encoded_bytes()
                    .ends_with(name.as_encoded_bytes())
            {
                return None;
            }
            Some(Route::Select {
                folder: path.parent()?.to_owned(),
                name: name.to_owned(),
            })
        }
        [arg] if arg == "--processes" => Some(Route::Processes),
        [arg, kind] if arg == "--performance" => match kind.to_str()? {
            "cpu" => Some(Route::Performance(manager::Resource::Processor)),
            "gpu" => Some(Route::Performance(manager::Resource::Graphics)),
            "memory" => Some(Route::Performance(manager::Resource::Memory)),
            "network" => Some(Route::Performance(manager::Resource::Network)),
            _ => None,
        },
        [arg, stamp, path] if arg == "--reveal" => {
            Item::from_window_request(Path::new(path), stamp.to_str()?).map(Route::Reveal)
        }
        [arg, stamp, path] if arg == "--reveal-parent" => {
            let item = Item::from_window_request(Path::new(path), stamp.to_str()?)?;
            (item.is_directory() && item.path().file_name().is_some())
                .then_some(Route::Parent(item))
        }
        [arg, path] if arg == "--inspect" && !path.is_empty() => {
            Some(Route::Inspect(manager::Request::Path(path.into())))
        }
        [arg, stamp, path] if arg == "--inspect-item" => {
            manager::Request::checked(Path::new(path), stamp.to_str()?).map(Route::Inspect)
        }
        [arg, server, serial, path] if arg == rights::ROUTE && !path.is_empty() => {
            Some(Route::FileUsers {
                server: server.to_str()?.parse().ok()?,
                serial: serial.to_str()?.parse().ok()?,
                path: path.into(),
            })
        }
        _ => None,
    }
}

pub fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match parse(&args) {
        Some(Route::Bar) => bar::open(),
        Some(Route::Start) => start(false),
        Some(Route::StartSettings) => start(true),
        Some(Route::StartAhead) => {
            // Nobody asked for a window, so nobody needs a message. A click
            // starts it the usual way.
            match crate::desktop::open(false, true) {
                Ok(true) => start_ahead(),
                Ok(false) => {}
                Err(error) => crate::failures::ended(&error),
            }
            Ok(())
        }
        Some(Route::AfterBar) => {
            after_bar();
            Ok(())
        }
        Some(Route::Files(path)) => files::open(path, None),
        Some(Route::ReceiveTab) => files::receive_tab(),
        Some(Route::Select { folder, name }) => files::open(Some(folder), Some(name)),
        Some(Route::Reveal(item)) => files::reveal(item),
        Some(Route::Parent(item)) => files::reveal_parent(item),
        Some(Route::Processes) => manager::open(None),
        Some(Route::Performance(page)) => manager::open(Some(manager::Request::Graph(page))),
        Some(Route::Inspect(path)) => manager::open(Some(path)),
        Some(Route::FileUsers {
            server,
            serial,
            path,
        }) => {
            // Task Manager sees that the answer did not come and says so.
            let _ = rights::answer(server, serial, &path);
            Ok(())
        }
        None => Err(Error::new(
            E_INVALIDARG,
            "Use --taskbar, --start, --start-settings, --files [folder], --select <absolute path>, --processes, --performance <cpu|gpu|memory|network> or --inspect <file>.",
        )),
    }
}

fn start(settings: bool) -> Result<()> {
    if crate::desktop::open(settings, false)? {
        start_ahead();
    }
    Ok(())
}

const AFTER_BAR: &str = "--after-taskbar";

/// Waits for the end of the bar, also by a crash or by force. The bar of
/// Windows is hidden until then, and nobody else could show it.
fn after_bar() {
    if let Some(end) = tasks::bar_end() {
        end();
    }
    // The next one may already run and hide it again.
    if tasks::own_window(Surface::Bar).is_none()
        && let Ok(folder) = new_win::native::shell::data_dir()
    {
        stock::bring_back(&folder);
    }
}

/// Hides the bar of Windows as long as the answer lives.
fn hide_stock() -> Option<stock::Away> {
    let folder = new_win::native::shell::data_dir().ok()?;
    let keeper = || {
        Command::new(std::env::current_exe()?)
            .arg(AFTER_BAR)
            .spawn()
    };
    stock::Away::new(folder, keeper)
}

/// Prepares the next Start while the taskbar runs.
fn start_ahead() {
    if tasks::own_window(Surface::Bar).is_some() {
        let _ = spawn_component("--start-ahead", None);
    }
}

pub(crate) fn reveal(item: &Item) -> std::io::Result<()> {
    spawn_checked("--reveal", item)
}

pub(crate) fn reveal_parent(item: &Item) -> std::io::Result<()> {
    spawn_checked("--reveal-parent", item)
}

pub(crate) fn diagnose(item: &Item) -> std::io::Result<()> {
    spawn_checked("--inspect-item", item)
}

/// Show a file in its folder, in a new window of Files.
pub(crate) fn select(path: &Path) -> std::io::Result<()> {
    spawn_component("--select", Some(path))
}

fn spawn_checked(route: &str, item: &Item) -> std::io::Result<()> {
    let stamp = item.stamp();
    if Item::from_window_request(item.path(), &stamp).as_ref() != Some(item) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    tasks::starting();
    again::start(&[route.as_ref(), stamp.as_ref(), item.path().as_os_str()])
}

pub(crate) fn spawn_component(arg: &str, path: Option<&Path>) -> std::io::Result<()> {
    // Start and the bar take care of themselves.
    if !arg.starts_with("--start") && arg != "--taskbar" {
        tasks::starting();
    }
    let mut arguments = vec![arg.as_ref()];
    arguments.extend(path.map(Path::as_os_str));
    again::start(&arguments)
}

fn launch(win: &window::Window, arg: &str, path: Option<&Path>) {
    if let Err(e) = spawn_component(arg, path) {
        win.error(&format!(
            "{}\n{}",
            win.tr(
                "Could not start the component.",
                "Не вдалося запустити компонент."
            ),
            win.why(&e)
        ));
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// Threads that have done their work and wait for more, the last one at the end.
/// To start one takes longer than what the bar measures every second.
static IDLE: Mutex<Vec<(ThreadId, Sender<Job>)>> = Mutex::new(Vec::new());
/// How long they wait.
const PATIENCE: Duration = Duration::from_secs(5);

fn idle() -> MutexGuard<'static, Vec<(ThreadId, Sender<Job>)>> {
    IDLE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn work(mut job: Job) -> std::io::Result<()> {
    let free = idle().pop();
    if let Some((_, worker)) = free {
        match worker.send(job) {
            Ok(()) => return Ok(()),
            Err(back) => job = back.0,
        }
    }
    let thread = std::thread::Builder::new().name("new_win.worker".into());
    thread.spawn(move || {
        let mut job = job;
        let me = std::thread::current().id();
        let (own, next) = mpsc::channel();
        loop {
            job();
            idle().push((me, own.clone()));
            job = match next.recv_timeout(PATIENCE) {
                Ok(job) => job,
                Err(_) => {
                    let mut idle = idle();
                    if let Some(n) = idle.iter().position(|(id, _)| *id == me) {
                        idle.remove(n);
                        return;
                    }
                    drop(idle);
                    // Somebody has just chosen this one.
                    let Ok(job) = next.recv() else { return };
                    job
                }
            };
        }
    })?;
    Ok(())
}

/// Only a wake-up crosses the native message boundary. No heap pointers are
/// sent to a window which might have been destroyed and its handle reused.
pub(crate) use chrome::file_caption;

struct Mailbox<T> {
    destination: usize,
    out: Sender<T>,
    inbox: Receiver<T>,
}

impl<T: Send + 'static> Mailbox<T> {
    fn new(handle: HWND) -> Self {
        let (out, inbox) = mpsc::channel();
        Self {
            destination: handle.0 as usize,
            out,
            inbox,
        }
    }
    /// Sends answers from a thread that lives on.
    fn sender(&self) -> impl Fn(T) + Send + Sync + 'static {
        let out = self.out.clone();
        let destination = self.destination;
        move |answer| {
            if out.send(answer).is_ok() {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(destination as *mut _)),
                        window::WAKE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
    }
    fn submit(&self, job: impl FnOnce() -> T + Send + 'static) -> bool {
        let send = self.sender();
        work(Box::new(move || send(job()))).is_ok()
    }
    /// A thread of its own that somebody can wait for.
    fn tracked(
        &self,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> std::io::Result<std::thread::JoinHandle<()>> {
        let send = self.sender();
        std::thread::Builder::new()
            .name("new_win.worker".into())
            .spawn(move || send(job()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worker_does_the_next_work_and_a_failed_one_is_not_missed() {
        let (send, seen) = mpsc::channel();
        let ask = |fails: bool| {
            let send = send.clone();
            let job = move || {
                send.send(std::thread::current().id()).unwrap();
                assert!(!fails, "this one is meant to fail");
            };
            work(Box::new(job)).unwrap();
            seen.recv().unwrap()
        };
        let first = ask(false);
        // Other tests may take the free one in the meantime.
        let again = (0..200).any(|_| {
            std::thread::sleep(Duration::from_millis(5));
            ask(false) == first
        });
        assert!(again);
        ask(true);
        for _ in 0..20 {
            ask(false);
        }
    }

    #[test]
    fn the_route_for_file_users_needs_two_numbers_and_a_path() {
        let args = |all: [&str; 4]| parse(&all.map(OsString::from));
        let found = args(["--file-users", "12", "3", r"C:\a b.txt"]);
        let expected = Route::FileUsers {
            server: 12,
            serial: 3,
            path: r"C:\a b.txt".into(),
        };
        assert_eq!(found, Some(expected));
        assert_eq!(args(["--file-users", "-1", "3", "a"]), None);
        assert_eq!(args(["--file-users", "12", "x", "a"]), None);
        assert_eq!(args(["--file-users", "12", "3", ""]), None);
    }

    #[test]
    fn parent_route_accepts_only_checked_non_root_folders() {
        let stamp = format!("d{:048x}", 1);
        let path = Path::new(r"C:\Test & Демо\Project");
        let folder = Item::from_request(path, &stamp).unwrap();
        let args = |stamp: &str, path: &Path| {
            [
                "--reveal-parent".into(),
                stamp.into(),
                path.as_os_str().to_owned(),
            ]
        };
        assert_eq!(parse(&args(&stamp, path)), Some(Route::Parent(folder)));
        assert!(parse(&args(&stamp, Path::new(r"C:\"))).is_none());
        assert!(parse(&args(&stamp.replacen('d', "f", 1), path)).is_none());
        assert!(parse(&args("bad", path)).is_none());
        assert!(parse(&args(&stamp, Path::new(r"relative\folder"))).is_none());
    }

    #[test]
    fn checked_routes_take_only_a_local_item_and_fixed_width_identity() {
        let exe = std::env::current_exe().unwrap();
        let item = new_win::start::paths::Query::parse(exe.to_str().unwrap())
            .unwrap()
            .unwrap()
            .resolve()
            .unwrap();
        let stamp = item.stamp();
        let path = item.path().as_os_str().to_owned();
        let args = ["--reveal".into(), stamp.clone().into(), path.clone()];
        assert_eq!(parse(&args), Some(Route::Reveal(item.clone())));
        assert_eq!(
            parse(&["--inspect-item".into(), stamp.clone().into(), path.clone()]),
            Some(Route::Inspect(manager::Request::Checked(item.clone())))
        );
        let directory = stamp.replacen('f', "d", 1);
        assert!(parse(&["--inspect-item".into(), directory.into(), path.clone()]).is_none());
        assert!(parse(&["--inspect-item".into(), path.clone()]).is_none());
        assert!(parse(&args[..2]).is_none());
        for bad in [
            String::new(),
            "f".repeat(48),
            "x".repeat(49),
            "f".repeat(50),
            format!("🌀{}", "f".repeat(45)),
            format!("f+{}", "0".repeat(47)),
        ] {
            assert!(parse(&["--reveal".into(), bad.into(), path.clone()]).is_none());
        }
        for bad in [
            "file.txt",
            r"C:\",
            r"C:\a\..\b",
            r"\\?\C:\a",
            r"\\server\a",
            r"C:\nul.txt",
            r"C:\a:stream",
        ] {
            assert!(parse(&["--reveal".into(), stamp.clone().into(), bad.into()]).is_none());
        }
        let mut wrong = stamp.into_bytes();
        wrong[1] = if wrong[1] == b'0' { b'1' } else { b'0' };
        let wrong = String::from_utf8(wrong).unwrap();
        let foreign = Item::from_request(item.path(), &wrong).unwrap();
        assert_eq!(foreign.verify(), Err(new_win::start::paths::Issue::Changed));
    }

    #[test]
    fn select_requires_one_absolute_item_and_preserves_its_name_as_data() {
        for invalid in [
            "",
            ".",
            "--start",
            "report.txt",
            r"C:\",
            r"C:\folder\.",
            r"C:\folder\",
            r"C:\folder\..",
        ] {
            assert_eq!(parse(&["--select".into(), invalid.into()]), None);
        }
        for (given, path) in [
            (r"C:\a b", r"C:\a b"),
            ("D:\"", r"D:\"),
            ("C:\\a b\"", r"C:\a b\"),
        ] {
            assert_eq!(
                parse(&["--files".into(), given.into()]),
                Some(Route::Files(Some(path.into())))
            );
        }
        assert_eq!(parse(&["--select".into()]), None);
        assert_eq!(
            parse(&["--select".into(), r"C:\file".into(), "--inspect".into()]),
            None
        );
        for folder in [
            r"C:\",
            r"C:\folder & name",
            r"\\host\share\data",
            r"\\?\C:\long",
        ] {
            let name = "мій звіт & 😀.txt";
            let arg = Path::new(folder).join(name).into_os_string();
            assert_eq!(
                parse(&["--select".into(), arg]),
                Some(Route::Select {
                    folder: folder.into(),
                    name: name.into()
                })
            );
        }
    }

    #[test]
    fn routes_reject_extra_commands_and_preserve_path_arguments() {
        assert_eq!(parse(&["--receive-tab".into()]), Some(Route::ReceiveTab));
        assert!(parse(&["--receive-tab".into(), "folder".into()]).is_none());
        assert_eq!(parse(&[]), Some(Route::Bar));
        assert_eq!(parse(&["--start".into()]), Some(Route::Start));
        assert_eq!(parse(&["--start-ahead".into()]), Some(Route::StartAhead));
        let graph = |kind: &str| parse(&["--performance".into(), kind.into()]);
        let gpu = Route::Performance(manager::Resource::Graphics);
        let network = Route::Performance(manager::Resource::Network);
        assert_eq!((graph("gpu"), graph("disk")), (Some(gpu), None));
        assert_eq!(graph("network"), Some(network));
        assert_eq!(parse(&["--inspect".into()]), None);
        assert_eq!(parse(&["--files".into(), "".into()]), None);
        assert_eq!(
            parse(&["--files".into(), "C:\\".into(), "--start".into()]),
            None
        );
        let path = OsString::from(r"C:\folder & name\мій звіт.txt");
        assert_eq!(
            parse(&["--inspect".into(), path.clone()]),
            Some(Route::Inspect(manager::Request::Path(path.into())))
        );
    }
}
