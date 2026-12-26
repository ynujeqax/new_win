//! Close a program as its own close button does and start it again. Whatever
//! keeps it open or running ends the attempt, so no second copy appears. Its
//! command line is never repeated.
use super::*;
use crate::{
    message::process::{Kind, Question},
    workspace::closing::{Closing, Step},
};
use new_win::native::{
    about,
    processes::{InstanceWatch, Lifetime},
    shell,
    tasks::{AppKey, Task, pins::Pin},
};
use std::time::Duration;

pub(super) const WATCH: usize = 2;
/// A program may save its state after its last window.
const EXIT: Duration = Duration::from_secs(10);

pub(super) enum Restart {
    /// Looking for a way to start it again.
    Checking,
    Closing(Closing, InstanceWatch, Pin),
    /// Its windows are gone, the process is not yet.
    Ending(Instant, InstanceWatch, Pin),
    Starting,
}

/// How Windows starts this program. A file without an entry of its own counts
/// only when it was started without arguments, otherwise it may be a host that
/// runs something else.
fn known(pid: u32, started: u64, windows: &[Task]) -> Option<Pin> {
    let first = windows.first()?;
    let AppKey::Image(image) = &first.app else {
        return None;
    };
    // The Windows shell itself.
    if image.file_name()?.eq_ignore_ascii_case("explorer.exe") {
        return None;
    }
    let pin = shell::pin(first.target.window()?, first.app.clone())?;
    (!pin.id.is_empty() || about::plain_start(pid, started)).then_some(pin)
}

impl Manager {
    pub(super) fn restart(&mut self, win: &Window) {
        let Some((pid, started, _)) = self.target(win).filter(|_| self.restart.is_none()) else {
            return;
        };
        let sent = self.jobs.submit(move || {
            let windows = tasks::for_process(pid, started).unwrap_or_default();
            Reply::Restartable(pid, started, known(pid, started, &windows))
        });
        self.restart = sent.then_some(Restart::Checking);
    }

    pub(super) fn restartable(&mut self, win: &Window, pid: u32, started: u64, pin: Option<Pin>) {
        let Some(pin) = pin else {
            self.restart = None;
            return win.error(win.tr(
                "This program cannot be started again\nNothing was closed.",
                "Невідомо, як знову запустити цю програму\nНічого не закрито.",
            ));
        };
        let file = pin.image().and_then(|p| p.file_name());
        let file = file.map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let windows = tasks::for_process(pid, started).unwrap_or_default();
        let question = Question {
            title: format!("{} {}?", win.tr("Restart", "Перезапустити"), pin.name),
            about: format!(
                "{} {}",
                pin.name,
                win.tr(
                    "will close and open again.",
                    "закриється й відкриється знову."
                )
            ),
            image: pin.image(),
            name: &file,
            window: windows.first().map_or(String::new(), |t| t.title.clone()),
            side: format!("PID {pid}"),
            members: &[],
            open: false,
            warning: ending::loss(win),
            kind: Kind::Danger,
            action: win.tr("Restart", "Перезапустити"),
            refuse: None,
        };
        let agreed = ending::asked(win, &question);
        self.restart = None;
        if !agreed {
            return;
        }
        // The question may have been open for a while.
        let windows = tasks::for_process(pid, started).unwrap_or_default();
        let Some(watch) = InstanceWatch::open(pid, started) else {
            // It has closed by itself, so only the second half is left.
            self.restart = self.start_again(pin);
            return;
        };
        match Closing::start(windows.iter().map(|t| t.target).collect()) {
            Some(closing) => {
                self.restart = Some(Restart::Closing(closing, watch, pin));
                win.timer(WATCH, 60);
            }
            None => self.not_closed(win),
        }
    }

    fn not_closed(&self, win: &Window) {
        win.error(win.tr(
            "The program stays open\nIt was not restarted.",
            "Програма лишилася відкритою\nЇї не перезапущено.",
        ));
    }

    fn start_again(&self, pin: Pin) -> Option<Restart> {
        let sent = self.jobs.submit(move || {
            let result = shell::launch_pin(&pin);
            Reply::Restarted(pin.name, result)
        });
        sent.then_some(Restart::Starting)
    }

    pub(super) fn watch_restart(&mut self, win: &Window) {
        self.restart = match self.restart.take() {
            Some(Restart::Closing(mut closing, watch, pin)) => match closing.step() {
                Step::Waiting => Some(Restart::Closing(closing, watch, pin)),
                Step::Closed => Some(Restart::Ending(Instant::now(), watch, pin)),
                Step::Stayed => {
                    win.stop_timer(WATCH);
                    return self.not_closed(win);
                }
            },
            Some(Restart::Ending(since, watch, pin)) => match watch.poll() {
                Lifetime::Exited(_) => {
                    win.stop_timer(WATCH);
                    self.start_again(pin)
                }
                Lifetime::Running if since.elapsed() < EXIT => {
                    Some(Restart::Ending(since, watch, pin))
                }
                _ => {
                    win.stop_timer(WATCH);
                    return win.error(win.tr(
                        "The program still runs in the background\nIts windows are closed. It was not started again.",
                        "Програма далі працює у фоні\nЇї вікна закрито. Знову її не запущено.",
                    ));
                }
            },
            other => {
                win.stop_timer(WATCH);
                other
            }
        };
    }

    pub(super) fn restarted(&mut self, win: &Window, name: &str, result: Result<()>) {
        self.restart = None;
        if let Err(error) = result {
            let text = win.tr(
                "The program is closed, but did not start again",
                "Програму закрито, але знову вона не запустилася",
            );
            win.error(&format!("{text}\n{name}\n\n{}", win.why(&error.into())));
        }
        self.refresh(win);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::windows::process::CommandExt,
        process::{Child, Command, Stdio},
    };
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    /// Waits for its input to close, so it ends with the test.
    fn child() -> (Child, InstanceWatch) {
        let child = Command::new(r"C:\Windows\System32\cmd.exe")
            .args(["/d", "/c", "set /p x="])
            // The tests have no console, so a new one would be on the screen.
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let started = processes::identity(child.id()).unwrap().0;
        let watch = InstanceWatch::open(child.id(), started).unwrap();
        (child, watch)
    }

    #[test]
    fn starts_only_after_the_old_process_has_ended() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        let pin = || Pin {
            app: AppKey::Image(r"C:\no such folder\program.exe".into()),
            id: String::new(),
            name: "Program".into(),
        };
        let (mut one, watch) = child();
        m.restart = Some(Restart::Ending(Instant::now(), watch, pin()));
        m.watch_restart(&win);
        assert!(matches!(m.restart, Some(Restart::Ending(..))));
        drop(one.stdin.take());
        one.wait()?;
        m.watch_restart(&win);
        assert!(matches!(m.restart, Some(Restart::Starting)));
        // The program is gone. The attempt ends with an error, not with a wait.
        let start = Instant::now();
        while m.restart.is_some() {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
            m.ready(&win);
        }

        // One that stays in the background gets no second copy.
        let (mut two, watch) = child();
        let long_ago = Instant::now() - EXIT;
        m.restart = Some(Restart::Ending(long_ago, watch, pin()));
        m.watch_restart(&win);
        assert!(m.restart.is_none());
        drop(two.stdin.take());
        two.wait()?;
        Ok(())
    }
}
