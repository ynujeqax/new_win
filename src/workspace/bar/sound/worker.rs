use super::{Page, Request, Snapshot};
use crate::workspace::window::WAKE;
use new_win::native::{
    audio::Audio,
    media::{Command, Media, Playing},
    shell::{self, Icon},
};
use new_win::taskbar::audio::{Device, Flow};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, SyncSender},
};
use std::time::Duration;
use windows::Win32::{Foundation::*, UI::WindowsAndMessaging::PostMessageW};

pub(super) enum Job {
    Refresh {
        page: Page,
        uk: bool,
        /// The side of the icons of the programs in pixels.
        side: i32,
        writes: Vec<Request>,
        choice: Option<Choice>,
        taps: Vec<Tap>,
    },
    Finish(Vec<Request>, Option<Choice>, Vec<Tap>),
}
/// The device that the user wants instead of the current one.
pub(super) type Choice = (Flow, Device);
/// A button of what was playing when the user pressed it.
pub(super) type Tap = (Playing, Command);

pub(super) struct Reading {
    pub page: Page,
    pub data: Option<Snapshot>,
    /// The icons of programs that were not seen before.
    pub icons: Vec<(PathBuf, Option<Icon>)>,
    /// The outer `None` means that nobody asked, or that the answer is late.
    pub playing: Option<Option<Playing>>,
    pub failed: Vec<String>,
}

pub(super) struct Worker {
    tx: SyncSender<Job>,
    rx: Receiver<Reading>,
    alive: Arc<AtomicBool>,
    pub busy: bool,
}

/// The shell needs a thread of another kind than the sound does.
fn load(images: &[PathBuf], side: i32) -> Vec<(PathBuf, Option<Icon>)> {
    if images.is_empty() {
        return Vec::new();
    }
    let read = || shell::file_icons(images, side);
    std::thread::scope(|s| s.spawn(read).join()).unwrap_or_default()
}

impl Worker {
    pub(super) fn channels() -> (Self, Receiver<Job>, mpsc::Sender<Reading>) {
        // One outstanding refresh and one reserved slot for the final batch.
        let (tx, requests) = mpsc::sync_channel(2);
        let (out, rx) = mpsc::channel();
        (
            Self {
                tx,
                rx,
                alive: Arc::new(AtomicBool::new(true)),
                busy: false,
            },
            requests,
            out,
        )
    }

    pub fn start(hwnd: HWND) -> Option<Self> {
        let (worker, requests, out) = Self::channels();
        let destination = hwnd.0 as usize;
        let running = worker.alive.clone();
        std::thread::Builder::new()
            .name("new_win.audio".into())
            .spawn(move || {
                let mut audio = None;
                // Below the sound, whose end also leaves COM.
                let mut media = None;
                let mut last_ok = false;
                let mut seen = Vec::new();
                while let Ok(job) = requests.recv() {
                    let (poll, writes, choice, taps) = match job {
                        Job::Refresh {
                            page,
                            uk,
                            side,
                            writes,
                            choice,
                            taps,
                        } => {
                            if audio.is_none() {
                                audio = Audio::connect().map(Audio::watching).ok();
                            }
                            (Some((page, uk, side)), writes, choice, taps)
                        }
                        // Mirror View::accept: do not continue an optimistic
                        // sequence after a failed write or a lost connection.
                        Job::Finish(writes, choice, taps) if last_ok => {
                            (None, writes, choice, taps)
                        }
                        Job::Finish(..) => break,
                    };
                    let mut failed = Vec::new();
                    // A slider that moves does not wait for a program.
                    let calm = writes.is_empty();
                    for request in writes {
                        if !audio.as_ref().is_some_and(|a| a.apply(&request)) {
                            failed.push(request.control.name);
                        }
                    }
                    if let Some((flow, device)) = choice
                        && !audio.as_ref().is_some_and(|a| a.choose(flow, &device.id))
                    {
                        failed.push(device.title().to_owned());
                    }
                    for (playing, command) in taps {
                        let media = media.get_or_insert_with(Media::connect);
                        if audio.is_none() || !media.press(&playing.app, command) {
                            let names = [playing.program, playing.title, playing.app];
                            failed.extend(names.into_iter().find(|name| !name.is_empty()));
                        }
                    }
                    let Some((page, uk, side)) = poll else { break };
                    last_ok = audio.is_some() && failed.is_empty();
                    if !running.load(Ordering::Acquire) {
                        continue;
                    }
                    let data = audio
                        .as_ref()
                        .map(|a| a.snapshot(uk, page == Page::Mixer, page == Page::Input));
                    let sessions = data.iter().filter_map(|d| d.sessions.as_ref()).flatten();
                    let from = seen.len();
                    for image in sessions.filter_map(|c| c.image.as_ref()) {
                        if !seen.contains(image) {
                            seen.push(image.clone());
                        }
                    }
                    let icons = load(&seen[from..], side);
                    let playing = (page == Page::Output && calm && audio.is_some())
                        .then(|| {
                            let media = media.get_or_insert_with(Media::connect);
                            media.side = side as u32 * super::view::COVER as u32 / 24;
                            media.read()
                        })
                        .flatten();
                    let reading = Reading {
                        page,
                        data,
                        icons,
                        playing,
                        failed,
                    };
                    if out.send(reading).is_err() {
                        continue;
                    }
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(destination as *mut _)),
                            WAKE,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            })
            .ok()?;
        Some(worker)
    }
    pub fn finish(self, writes: Vec<Request>, choice: Option<Choice>, taps: Vec<Tap>) {
        self.alive.store(false, Ordering::Release);
        if !writes.is_empty() || choice.is_some() || !taps.is_empty() {
            let _ = self.tx.try_send(Job::Finish(writes, choice, taps));
        }
    }
    pub fn send(&mut self, job: Job) -> bool {
        if self.busy || self.tx.try_send(job).is_err() {
            return false;
        }
        self.busy = true;
        true
    }
    pub fn take(&mut self) -> Result<Reading, mpsc::TryRecvError> {
        let reading = self.rx.try_recv()?;
        self.busy = false;
        Ok(reading)
    }
    /// An answer that is later than this comes with `take`.
    pub fn wait(&mut self, patience: Duration) -> Option<Reading> {
        let reading = self.rx.recv_timeout(patience).ok()?;
        self.busy = false;
        Some(reading)
    }
}
