//! One status-only window per secondary display. Each has its own UI thread
//! and DPI-scaled fonts. Only the primary bar enumerates and groups windows.
use super::*;
use new_win::native::displays;
use std::{
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
    thread::{Builder, JoinHandle},
};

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

pub(super) fn disconnected(stop: &Option<Receiver<()>>) -> bool {
    stop.as_ref()
        .is_some_and(|rx| matches!(rx.try_recv(), Err(TryRecvError::Disconnected)))
}
