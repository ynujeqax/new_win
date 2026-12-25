//! Receive into private state first. Re-check the actual drop point in this
//! window before voting, and once more before adopting the prepared tab.
use super::*;
use crate::workspace::controls;
use windows::Win32::UI::WindowsAndMessaging::{SetForegroundWindow, WindowFromPoint};

pub(in crate::workspace::files) struct Arrival {
    token: Token,
    deadline: Instant,
    staged: Option<Staged>,
}

impl Drop for Arrival {
    fn drop(&mut self) {
        self.token.store(true, Ordering::Relaxed);
    }
}

pub(in crate::workspace::files) struct Delivery {
    channel: Channel,
    point: POINT,
    state: State,
}

struct Staged {
    channel: Channel,
    point: POINT,
    index: usize,
    tab: Tab,
}

impl Files {
    fn available(&self, win: &Window) -> bool {
        self.handoff.is_none()
            && self.tab_drag.is_none()
            && self.sizing.is_none()
            && self.preview.is_none()
            && !self.launching
            && !self.pane().measuring()
            && !win.minimized()
            && unsafe { IsWindowEnabled(win.handle) }.as_bool()
            && !controls::composing(ADDRESS)
            && !controls::composing(FIND)
    }

    pub(in crate::workspace::files) fn invited(
        &mut self,
        win: &Window,
        source: usize,
        serial: u32,
    ) {
        if self.arrival.is_some() || source == win.handle.0 as usize || !self.available(win) {
            return;
        }
        let Some(peer) = Peer::capture(HWND(source as *mut _)) else {
            return;
        };
        if peer.pid() == std::process::id() {
            return;
        }
        let deadline = Instant::now() + TIMEOUT;
        let token = Token::default();
        self.arrival = Some(Arrival {
            token: token.clone(),
            deadline,
            staged: None,
        });
        if !win.try_timer(ARRIVAL_TIMER, TIMEOUT.as_millis() as u32)
            || !self.jobs.submit(move || {
                let stopped = || cancelled(&token) || Instant::now() >= deadline;
                let delivery = Channel::receive(peer, serial, deadline, stopped).and_then(
                    |(channel, point, bytes)| {
                        let state = State::unpack(&bytes, stopped)?;
                        Ok(Delivery {
                            channel,
                            point,
                            state,
                        })
                    },
                );
                Reply::Arrival(token, delivery)
            })
        {
            self.cancel_arrival(win);
        }
    }

    pub(in crate::workspace::files) fn cancel_arrival(&mut self, win: &Window) {
        win.stop_timer(ARRIVAL_TIMER);
        self.arrival = None;
    }

    fn insertion(&self, win: &Window, point: POINT) -> Option<usize> {
        if !self.available(win) {
            return None;
        }
        let here = unsafe { WindowFromPoint(point) };
        let gap = drag::gap(win.handle, here, point)?;
        let index = gap
            .slot
            .map(|slot| self.tab_offset + slot)
            .unwrap_or(self.tabs.len());
        (index <= self.tabs.len()).then_some(index)
    }

    pub(in crate::workspace::files) fn receive_offer(
        &mut self,
        win: &Window,
        token: Token,
        result: io::Result<Delivery>,
    ) {
        let Some(pending) = self
            .arrival
            .as_ref()
            .filter(|p| Arc::ptr_eq(&p.token, &token))
        else {
            return;
        };
        let Ok(Delivery {
            mut channel,
            point,
            state,
        }) = result
        else {
            return self.cancel_arrival(win);
        };
        let Some(index) = self.insertion(win, point) else {
            return self.cancel_arrival(win);
        };
        let tab = Tab::restore(state, win.tr("Folder", "Папка"));
        if Instant::now() >= pending.deadline
            || self.tabs.try_reserve(1).is_err()
            || !win.try_timer(ARRIVAL_TIMER, POLL_MS)
            || channel.signal(Signal::Ready).is_err()
        {
            return self.cancel_arrival(win);
        }
        let pending = self.arrival.as_mut().unwrap();
        pending.deadline = Instant::now() + ACCEPT_TIME;
        pending.staged = Some(Staged {
            channel,
            point,
            index,
            tab,
        });
    }

    pub(in crate::workspace::files) fn arrival_timer(&mut self, win: &Window) {
        let Some(pending) = &mut self.arrival else {
            return;
        };
        if Instant::now() >= pending.deadline {
            return self.cancel_arrival(win);
        }
        let Some(staged) = &pending.staged else {
            return;
        };
        match staged.channel.poll(Signal::Commit) {
            Ok(None) => return,
            Err(_) => return self.cancel_arrival(win),
            Ok(Some(())) => {}
        }
        let Staged {
            mut channel,
            point,
            index,
            tab,
        } = pending.staged.take().unwrap();
        self.cancel_arrival(win);
        if self.insertion(win, point) != Some(index) {
            return;
        }
        // No UI callbacks until the provisional insertion is acknowledged.
        // A broken pipe leaves even the destination's pending edits intact.
        self.tabs.insert(index, tab);
        if channel.signal(Signal::Accepted).is_err() {
            self.tabs.remove(index);
            return;
        }
        self.active += usize::from(index <= self.active);
        self.finish_filter(win);
        self.remember_tab(win);
        self.active = index;
        self.show_tab(win);
        unsafe {
            let _ = SetForegroundWindow(win.handle);
        }
    }
}
