//! One window per secondary display. Each has its own UI thread and DPI-scaled
//! fonts. It shows programs only when every display has its own.
use super::*;
pub(super) use new_win::native::displays;
use std::{
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
    thread::{Builder, JoinHandle},
};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromRect, MonitorFromWindow};

#[derive(Default)]
pub(super) struct Mirrors {
    active: HashMap<String, (Sender<()>, JoinHandle<()>)>,
}

impl Mirrors {
    pub(super) fn sync(&mut self, writers: &Writers) {
        let Ok(list) = displays::list() else { return };
        self.active.retain(|name, (_, worker)| {
            !worker.is_finished() && list.iter().any(|d| !d.primary && d.name == *name)
        });
        for display in list.into_iter().filter(|d| !d.primary) {
            let name = display.name.clone();
            if self.active.contains_key(&name) {
                continue;
            }
            let (keep, stop) = mpsc::channel();
            let writers = writers.clone();
            let task = Builder::new().name("new_win.status".into()).spawn(move || {
                if let Ok(win) = Window::status(display) {
                    let _ = run(win, Some(stop), writers);
                }
            });
            if let Ok(handle) = task {
                self.active.insert(name, (keep, handle));
            }
        }
    }
}

/// The windows that belong on this bar.
pub(super) fn here(win: &Window, mut tasks: Vec<Task>) -> Vec<Task> {
    if win.bar_options().displays {
        // A bar that hides is somewhere else, its place is not.
        let own = unsafe { MonitorFromRect(&win.bounds.get(), MONITOR_DEFAULTTONEAREST) };
        // Windows knows where a minimized window comes back.
        let on = |w| unsafe { MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST) };
        tasks.retain(|t| t.target.existing().is_some_and(|w| on(w) == own));
    }
    tasks
}

impl Bar {
    pub(super) fn has_programs(&self, win: &Window) -> bool {
        win.primary() || win.bar_options().displays
    }

    /// A preview was dropped on another display.
    pub(super) fn send_window(&mut self, win: &Window, target: Target, at: POINT) {
        self.dismiss(win);
        let Some(window) = target.window() else {
            return;
        };
        if displays::send(window, at).is_ok() {
            target.activate(false);
        } else {
            // A program with more rights keeps its window where it is.
            self.command_error(win)
        }
        self.tick(win, true);
    }

    pub(super) fn follow_displays(&mut self, win: &Window) {
        if win.primary() {
            // The windows of the others come or go.
            self.foreground = 0;
        } else if win.bar_options().displays {
            win.watch_windows();
        } else if self.inventory.update(Vec::new()) {
            self.layout(win);
        }
    }
}

pub(super) fn disconnected(stop: &Option<Receiver<()>>) -> bool {
    stop.as_ref()
        .is_some_and(|rx| matches!(rx.try_recv(), Err(TryRecvError::Disconnected)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_display_shows_programs_only_when_each_has_its_own() -> Result<()> {
        for displays in [false, true] {
            let options = new_win::taskbar::Options {
                displays,
                ..Default::default()
            };
            let mut win = Window::second(options, 1920)?;
            let mut bar = Bar::build(&mut win, None, Default::default())?;
            win.resize_hidden(1920, 48)?;
            bar.layout(&win);
            assert_eq!(bar.has_programs(&win), displays);
            // Neither Start nor a closed pin.
            assert!(bar.layout.find(Role::Start).is_none() && win.placed(FIRST).is_none());
            let task = |title: &str| Task {
                target: tasks::Target::capture(win.handle).unwrap(),
                app: AppKey::Image(r"C:\no such folder\one.exe".into()),
                title: title.into(),
                active: false,
            };
            // With one display every window is on this one.
            let tasks = here(&win, vec![task("One")]);
            assert_eq!(tasks.len(), 1);
            if !displays {
                continue;
            }
            bar.jobs.out.send(Reply::Inventory(Ok(tasks))).unwrap();
            bar.ready(&win);
            let [x, _, width, _] = win.placed(FIRST).unwrap();
            assert_eq!(x + width / 2, 960);
            assert!(win.value(FIRST).starts_with("One"));
            assert!(bar.layout.find(Role::Start).is_none());

            // A preview goes to another display, but not by its cross.
            bar.show(&win, FIRST, 0, false);
            let cards = bar.popup.as_mut().unwrap();
            let own = cards.tasks[0];
            for (id, there, moves) in [
                (preview::CARD, true, true),
                (preview::CARD, false, false),
                (preview::CLOSE, true, false),
            ] {
                assert_eq!(cards.carry(id, WM_LBUTTONDOWN, false), None);
                assert_eq!(cards.carry(id, WM_MOUSEMOVE, there), None);
                let sent = cards.carry(id, WM_LBUTTONUP, there);
                assert_eq!(sent, moves.then_some(own));
            }
        }
        Ok(())
    }
}
