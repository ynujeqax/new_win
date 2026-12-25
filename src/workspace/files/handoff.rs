//! A new child prepares a hidden window. An existing window stages the tab
//! and explicitly acknowledges adoption. Until then the source stays intact.
mod arrival;
pub(super) use arrival::{Arrival, Delivery};

use super::*;
use new_win::files::transfer::{MAX_BYTES, State};
use new_win::native::tasks::tab_pipe::{Channel, Peer, Signal};
use std::{
    io::{Read, Write},
    os::windows::io::AsRawHandle,
    process::{Command, Stdio},
    sync::{atomic::Ordering, mpsc},
    time::Duration,
};
use windows::Win32::{
    Foundation::{HANDLE, HWND, POINT},
    Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType},
    UI::WindowsAndMessaging::{AllowSetForegroundWindow, GetForegroundWindow},
};

const TIMEOUT: Duration = Duration::from_secs(15);
const ACCEPT_TIME: Duration = Duration::from_secs(3);
const POLL_MS: u32 = 15;
const READY: &[u8; 1] = b"R";
const SHOW: &[u8; 1] = b"Y";

pub(super) struct Pending {
    index: usize,
    token: Token,
    deadline: Instant,
    awaiting: Option<Channel>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.token.store(true, Ordering::Relaxed);
    }
}

pub(super) struct Offer {
    snapshot: State,
    commit: Commit,
}

enum Commit {
    Child(io::PipeWriter),
    Existing(Channel),
}

fn expect(mut from: impl Read, expected: &[u8; 1]) -> io::Result<()> {
    let mut byte = [0];
    from.read_exact(&mut byte)?;
    if &byte != expected {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

fn prepare(
    snapshot: State,
    token: &Token,
    source: usize,
    destination: Option<(Peer, POINT)>,
    deadline: Instant,
) -> io::Result<Offer> {
    let bytes = snapshot.pack()?;
    if cancelled(token) || Instant::now() >= deadline {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let (commit, pid) = if let Some((peer, point)) = destination {
        let channel = Channel::offer(
            HWND(source as *mut _),
            peer,
            point,
            &bytes,
            deadline,
            || cancelled(token),
        )?;
        if peer.window().is_none() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        (Commit::Existing(channel), peer.pid())
    } else {
        prepare_child(&bytes, token)?
    };
    // The source of a last-tab move can disappear before the receiver
    // activates. Grant permission only while we own the foreground.
    unsafe {
        if GetForegroundWindow().0 as usize == source && !cancelled(token) {
            let _ = AllowSetForegroundWindow(pid);
        }
    }
    Ok(Offer { snapshot, commit })
}

fn prepare_child(bytes: &[u8], token: &Token) -> io::Result<(Commit, u32)> {
    let (input, mut commit) = io::pipe()?;
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--receive-tab")
        .stdin(input)
        .stdout(Stdio::piped())
        .spawn()?;
    commit.write_all(&(bytes.len() as u32).to_le_bytes())?;
    commit.write_all(bytes)?;
    expect(child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?, READY)?;
    if cancelled(token) || child.try_wait()?.is_some() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    Ok((Commit::Child(commit), child.id()))
}

fn read_frame(mut input: impl Read) -> io::Result<Vec<u8>> {
    let mut size = [0; 4];
    input.read_exact(&mut size)?;
    let len = u32::from_le_bytes(size) as usize;
    if !(1..=MAX_BYTES).contains(&len) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = vec![0; len];
    input.read_exact(&mut data)?;
    Ok(data)
}

fn pipe(handle: impl AsRawHandle) -> bool {
    unsafe { GetFileType(HANDLE(handle.as_raw_handle())) == FILE_TYPE_PIPE }
}

// A direct command with no pipes, a timeout, a closed sender or a bad frame
// must never produce an empty Files window or an orphaned error dialog.
pub(in crate::workspace) fn receive_tab() -> Result<()> {
    if !pipe(io::stdin()) || !pipe(io::stdout()) {
        return Ok(());
    }
    let deadline = Instant::now() + TIMEOUT;
    let (frame, received) = mpsc::sync_channel(1);
    let (show, decision) = mpsc::sync_channel(1);
    if std::thread::Builder::new()
        .spawn(move || {
            let mut input = io::stdin().lock();
            if let Ok(bytes) = read_frame(&mut input)
                && frame.send(bytes).is_ok()
                && expect(input, SHOW).is_ok()
            {
                let _ = show.send(());
            }
        })
        .is_err()
    {
        return Ok(());
    }
    let Ok(bytes) = received.recv_timeout(TIMEOUT) else {
        return Ok(());
    };
    let Ok(state) = State::unpack(&bytes, || Instant::now() >= deadline) else {
        return Ok(());
    };
    let Ok(mut win) = Window::new(Surface::Files) else {
        return Ok(());
    };
    let tab = Tab::restore(state, win.tr("Folder", "Папка"));
    let Ok(mut files) = Files::with_tab(&mut win, tab, shell::places()) else {
        return Ok(());
    };
    files.sync(&win);
    files.layout(&win);
    files.render_tables(&win);
    let mut output = io::stdout().lock();
    if Instant::now() >= deadline
        || output.write_all(READY).is_err()
        || output.flush().is_err()
        || decision.recv_timeout(TIMEOUT).is_err()
    {
        return Ok(());
    }
    drop(output);
    files.prepare_pages(&win);
    let initial = files.content_focus();
    win.pump(&mut files, initial)
}

impl Files {
    pub(super) fn committing(&self) -> bool {
        self.handoff.as_ref().is_some_and(|p| p.awaiting.is_some())
    }

    pub(super) fn can_detach(&self, index: usize) -> bool {
        self.preview.is_none()
            && self.arrival.is_none()
            && !self.launching
            && self.tab_drag.is_none()
            && self.sizing.is_none()
            && !super::super::controls::composing(ADDRESS)
            && !super::super::controls::composing(FIND)
            && self.tabs.get(index).is_some_and(|tab| {
                tab.panes
                    .iter()
                    // A failed refresh can leave an older listing visible.
                    // Never let a replacement at that path stand in for it.
                    .all(|pane| pane.ready() && !pane.measuring() && !pane.depth.active())
            })
    }

    fn remember_view(&mut self, win: &Window, index: usize) {
        if self.active == index {
            for (n, p) in self.tab_mut().panes.iter_mut().enumerate() {
                let id = LIST + n as u16;
                if win.tab_stop(id) {
                    p.top = win.first_row(id);
                }
            }
        }
    }

    pub(super) fn detach(&mut self, win: &Window, index: usize) {
        self.transfer(win, index, None)
    }

    pub(super) fn transfer(
        &mut self,
        win: &Window,
        index: usize,
        destination: Option<(Peer, POINT)>,
    ) {
        if self.handoff.is_some() || !self.can_detach(index) {
            return;
        }
        if index == self.active {
            self.finish_filter(win);
        }
        self.remember_view(win, index);
        let snapshot = self.tabs[index].snapshot();
        let token = Token::default();
        let deadline = Instant::now() + TIMEOUT;
        self.handoff = Some(Pending {
            index,
            token: token.clone(),
            deadline,
            awaiting: None,
        });
        let source = win.handle.0 as usize;
        if !win.try_timer(HANDOFF_TIMER, TIMEOUT.as_millis() as u32)
            || !self.jobs.submit(move || {
                let result = prepare(snapshot, &token, source, destination, deadline);
                Reply::Prepared(token, result)
            })
        {
            self.move_failed(win);
            return;
        }
        self.detail(win);
    }

    pub(super) fn cancel_handoff(&mut self, win: &Window) {
        if let Some(pending) = self.handoff.take() {
            win.stop_timer(HANDOFF_TIMER);
            if pending.awaiting.is_some() {
                unsafe {
                    let _ = EnableWindow(win.handle, true);
                }
            }
            self.detail(win);
        }
    }

    fn move_failed(&mut self, win: &Window) {
        self.cancel_handoff(win);
        win.text(
            STATUS,
            win.tr(
                "Could not move this tab. Check the destination and local folders.",
                "Вкладку не перенесено. Перевірте цільове вікно й локальні папки.",
            ),
        );
    }

    pub(super) fn handoff_timer(&mut self, win: &Window) {
        let Some(pending) = &self.handoff else { return };
        if let Some(channel) = &pending.awaiting {
            match channel.poll(Signal::Accepted) {
                Ok(Some(())) => return self.complete_move(win, pending.index),
                Ok(None) => {}
                Err(_) => return self.move_failed(win),
            }
        }
        if Instant::now() >= pending.deadline {
            self.move_failed(win);
        }
    }

    pub(super) fn prepared(&mut self, win: &Window, token: Token, result: io::Result<Offer>) {
        let Some(pending) = self
            .handoff
            .as_ref()
            .filter(|p| Arc::ptr_eq(&p.token, &token))
        else {
            return;
        };
        let index = pending.index;
        let Ok(offer) = result else {
            return self.move_failed(win);
        };
        if Instant::now() >= pending.deadline || !self.can_detach(index) {
            return self.move_failed(win);
        }
        self.remember_view(win, index);
        if (self.active == index && self.filter_pending)
            || !self.tabs[index].unchanged(&offer.snapshot)
        {
            self.cancel_handoff(win);
            return;
        }
        match offer.commit {
            Commit::Child(mut pipe) => {
                // READY guarantees that the child drained the whole frame.
                if pipe.write_all(SHOW).is_err() {
                    return self.move_failed(win);
                }
                self.complete_move(win, index);
            }
            Commit::Existing(mut channel) => {
                if !win.try_timer(HANDOFF_TIMER, POLL_MS) || channel.signal(Signal::Commit).is_err()
                {
                    return self.move_failed(win);
                }
                // Do not overwrite edits between the final vote and receipt.
                // The receiver has a shorter decision window than the sender.
                let pending = self.handoff.as_mut().unwrap();
                pending.deadline = Instant::now() + ACCEPT_TIME + Duration::from_secs(1);
                pending.awaiting = Some(channel);
                unsafe {
                    let _ = EnableWindow(win.handle, false);
                }
                self.detail(win);
            }
        }
    }

    fn complete_move(&mut self, win: &Window, index: usize) {
        self.cancel_handoff(win);
        if index == self.active {
            self.stop_size(win);
            self.remove_tab(win, index);
        } else {
            self.tabs.remove(index);
            self.active -= usize::from(index < self.active);
            self.layout_tabs(win, self.area(win).w);
        }
    }
}

#[cfg(test)]
mod tests;
