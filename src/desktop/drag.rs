//! Native capture is obtained only after the drag threshold. The button owns
//! shorter presses so a normal click keeps its usual accessibility semantics.
use super::*;
use new_win::start::reorder::{Reorder, Target};
use std::time::Instant;
use windows::Win32::UI::{Accessibility::NotifyWinEvent, HiDpi::GetSystemMetricsForDpi};

const TIMER: usize = 20;

#[derive(Default)]
pub(super) struct Drag {
    armed: Option<(u16, POINT)>,
    moving: Option<Reorder>,
    pointer: Option<POINT>,
    reveal: Option<usize>,
}

#[derive(Default)]
pub(super) struct Marker {
    pub faded: Option<u16>,
    pub insertion: Option<(u16, bool)>,
    pub merge: Option<u16>,
}

fn past_threshold(start: POINT, current: POINT, system: (i32, i32), dpi: u32) -> bool {
    let minimum = pixels(5, dpi);
    (start.x - current.x).abs() >= system.0.max(minimum)
        || (start.y - current.y).abs() >= system.1.max(minimum)
}

impl Drag {
    pub fn active(&self) -> bool {
        self.moving.is_some()
    }
    pub fn visual(&self, menu: &Menu, frame: &mut Frame) {
        let Some(moving) = &self.moving else { return };
        let base = menu.page() * menu.layout.capacity(View::Home);
        let slot = |index: usize| {
            (base..base + menu.visible())
                .contains(&index)
                .then(|| FIRST + (index - base) as u16)
        };
        let uk = menu.settings.language == Language::Ukrainian;
        frame.marker.faded = slot(moving.from);
        let tr = |en, ua| if uk { ua } else { en };
        frame.status = match moving.target {
            Some(Target::Insert { at, after }) => {
                let mark = slot(at);
                frame.marker.insertion = mark.map(|id| (id, after));
                let pos = moving.position().unwrap_or(moving.from) + 1;
                let count = menu.count();
                let status = if uk {
                    format!("Позиція {pos} із {count} · Enter — зберегти · Esc — скасувати")
                } else {
                    format!("Position {pos} of {count} · Enter to save · Esc to cancel")
                };
                if self.pointer.is_none()
                    && let Some(c) = frame.controls.iter_mut().find(|c| Some(c.id) == mark)
                {
                    c.name = format!("{} · {status}", moving.source().label());
                }
                if self.pointer.is_some() {
                    if uk {
                        format!("Позиція {pos} із {count} · Esc — скасувати")
                    } else {
                        format!("Position {pos} of {count} · Esc to cancel")
                    }
                } else {
                    status
                }
            }
            Some(Target::Merge(at)) => {
                frame.marker.merge = slot(at);
                let pin = &menu.settings.pins[at];
                let action = if pin.group().is_some() {
                    tr("Add to", "Додати до")
                } else {
                    tr("Create a group with", "Створити групу з")
                };
                format!("{action} «{}»", pin.label())
            }
            None => tr("Release to cancel", "Відпустіть, щоб скасувати").into(),
        };
    }
}

impl Ui {
    fn movable(&self, id: u16) -> bool {
        (FIRST..SORT).contains(&id)
            && !self.busy()
            && self.group.is_none()
            && self.editor.is_none()
            && !self.power.open()
            && !self.log.open
            && self.menu.view() == View::Home
            && self.menu.visible() > usize::from(id - FIRST)
    }

    pub(super) fn begin_move(&mut self, id: u16) {
        if self.movable(id) {
            self.window.hide_hint();
            self.drag.moving = Reorder::begin(&self.menu, usize::from(id - FIRST));
            self.next_focus = Some(id);
        }
    }

    fn end_move(&mut self, commit: bool) {
        self.drag.armed = None;
        let Some(moving) = self.drag.moving.take() else {
            return;
        };
        self.pressed = None;
        if !commit {
            self.window.end_ghost();
        }
        unsafe {
            let _ = KillTimer(Some(self.window.handle), TIMER);
            if self.drag.pointer.take().is_some() && GetCapture() == self.window.handle {
                let _ = ReleaseCapture();
            }
        }
        let cap = self.menu.layout.capacity(View::Home);
        self.menu.reveal_pin(moving.from);
        self.next_focus = Some(FIRST + (moving.from % cap) as u16);
        if commit
            && !self.busy()
            && let Some(change) = moving.finish(&self.menu)
        {
            let action = if change
                .group
                .is_some_and(|g| self.menu.settings.group(g).is_none())
            {
                Notice::GroupCreated
            } else {
                Notice::Moved
            };
            self.save(change.settings, action);
            if self.saving {
                self.drag.reveal = Some(change.index);
                self.reopen_group = change.group;
            }
        }
    }

    pub(super) fn lost_capture(&mut self) {
        self.drag.armed = None;
        // TrackPopupMenu may have sent WM_CANCELMODE before returning "Move".
        if self.drag.pointer.is_some() {
            self.cancel_move();
        }
    }

    pub(super) fn cancel_move(&mut self) {
        self.end_move(false)
    }

    pub(super) fn finish_move_write(&mut self, ok: bool) {
        if let Some(i) = self.drag.reveal.take()
            && ok
            && self.menu.view() == View::Home
        {
            self.menu.reveal_pin(i);
            self.next_focus = Some(FIRST + (i % self.menu.layout.capacity(View::Home)) as u16);
        }
    }

    fn move_key(&mut self, key: VIRTUAL_KEY, repeat: bool) -> Result<()> {
        let cols = self.menu.layout.columns as isize;
        let page = self.menu.layout.capacity(View::Home) as isize;
        let delta = match key {
            VK_ESCAPE => {
                self.cancel_move();
                return self.redraw();
            }
            _ if self.drag.pointer.is_some() => return Ok(()),
            VK_RETURN if !repeat => {
                self.end_move(true);
                return self.redraw();
            }
            VK_HOME => isize::MIN,
            VK_END => isize::MAX,
            VK_RIGHT => 1,
            VK_LEFT => -1,
            VK_UP => -cols,
            VK_DOWN => cols,
            VK_NEXT => page,
            VK_PRIOR => -page,
            _ => return Ok(()),
        };
        let Some(moving) = &mut self.drag.moving else {
            return Ok(());
        };
        moving.keyboard(&mut self.menu, delta);
        let i = moving.position().unwrap_or(moving.from);
        let id = FIRST + (i % page as usize) as u16;
        self.next_focus = Some(id);
        self.redraw()?;
        unsafe {
            NotifyWinEvent(
                EVENT_OBJECT_NAMECHANGE,
                self.window.child(id),
                OBJID_CLIENT.0,
                0,
            );
        }
        Ok(())
    }

    fn move_pointer(&mut self, pt: POINT, force: bool, released: bool) -> Result<()> {
        let Some(point) = self.window.menu_point(pt, self.menu.height()) else {
            self.cancel_move();
            return self.redraw();
        };
        let Some(moving) = &mut self.drag.moving else {
            return Ok(());
        };
        self.drag.pointer = Some(pt);
        let old = (moving.target, self.menu.page());
        let wait = moving.pointer(&mut self.menu, point, Instant::now());
        let changed = old != (moving.target, self.menu.page());
        if released {
            self.end_move(true);
            return self.redraw();
        }
        unsafe {
            let _ = KillTimer(Some(self.window.handle), TIMER);
            if let Some(left) = wait {
                SetTimer(
                    Some(self.window.handle),
                    TIMER,
                    left.as_millis().max(1) as u32,
                    None,
                );
            }
        }
        self.window.move_ghost(pt);
        if force || changed {
            self.redraw()?
        }
        Ok(())
    }

    pub(super) fn drag_message(&mut self, id: u16, msg: &MSG) -> Result<bool> {
        if msg.message == WM_TIMER && msg.hwnd == self.window.handle && msg.wParam.0 == TIMER {
            if let Some(p) = self.drag.pointer {
                self.move_pointer(p, false, false)?
            }
            return Ok(true);
        }
        if self.drag.active() {
            match msg.message {
                WM_KEYDOWN | WM_SYSKEYDOWN => self.move_key(
                    VIRTUAL_KEY(msg.wParam.0 as u16),
                    msg.lParam.0 & (1 << 30) != 0,
                )?,
                WM_CHAR | WM_MOUSEWHEEL | WM_LBUTTONDBLCLK => {}
                WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                    self.cancel_move();
                    self.redraw()?;
                }
                WM_MOUSEMOVE | WM_LBUTTONUP if self.drag.pointer.is_some() => {
                    if unsafe { GetCapture() } != self.window.handle {
                        self.cancel_move();
                        self.redraw()?;
                    } else {
                        self.move_pointer(msg.pt, false, msg.message == WM_LBUTTONUP)?;
                    }
                }
                WM_MOUSEMOVE => {}
                _ => return Ok(false),
            }
            return Ok(true);
        }
        match msg.message {
            WM_LBUTTONDOWN => self.drag.armed = self.movable(id).then_some((id, msg.pt)),
            WM_LBUTTONUP | WM_KEYDOWN | WM_RBUTTONDOWN | WM_MOUSEWHEEL => self.drag.armed = None,
            WM_MOUSEMOVE => {
                let Some((source, initial)) = self.drag.armed else {
                    return Ok(false);
                };
                if id != source
                    || !self.movable(source)
                    || msg.wParam.0 & 1 == 0
                    || unsafe { GetCapture() } != self.window.child(source)
                {
                    self.drag.armed = None;
                    return Ok(false);
                }
                let dpi = self.window.dpi;
                let system = unsafe {
                    (
                        GetSystemMetricsForDpi(SM_CXDRAG, dpi),
                        GetSystemMetricsForDpi(SM_CYDRAG, dpi),
                    )
                };
                if !past_threshold(initial, msg.pt, system, dpi) {
                    return Ok(false);
                }
                self.drag.armed = None;
                self.pressed = None;
                unsafe {
                    SetCapture(self.window.handle);
                }
                if unsafe { GetCapture() } != self.window.handle {
                    return Ok(true);
                }
                self.begin_move(source);
                self.drag.pointer = Some(msg.pt);
                self.window.start_ghost(source);
                self.move_pointer(msg.pt, true, false)?;
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_keyboard_move_is_atomic_cancelable_and_detects_other_writers()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        use new_win::start::groups::Pin;
        use std::{
            fs,
            time::{Duration, SystemTime, UNIX_EPOCH},
        };
        let dir = std::env::temp_dir().join(format!(
            "new_win-order-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        fs::create_dir(&dir)?;
        let store = Store(dir.clone());
        let mut ui = Ui::new()?;
        let original = Settings {
            pins: (0..24)
                .map(|i| {
                    Pin::App(App {
                        id: format!("test-{i}"),
                        name: format!("Test {i}"),
                    })
                })
                .collect(),
            ..Default::default()
        };
        ui.snapshot = store.save(&Snapshot::default(), &original)?;
        ui.store = Some(store.clone());
        ui.menu.change_settings(original.clone());
        ui.redraw()?;
        ui.begin_move(FIRST);
        ui.lost_capture();
        assert!(ui.drag.active());
        ui.move_key(VK_END, false)?;
        assert_eq!(ui.menu.page() + 1, ui.menu.pages());
        ui.move_key(VK_ESCAPE, false)?;
        assert_eq!(ui.menu.page(), 0);
        assert!(!ui.saving && !ui.launching);
        assert_eq!(store.load()?.settings, original);
        ui.begin_move(FIRST);
        ui.move_key(VK_END, false)?;
        ui.move_key(VK_RETURN, false)?;
        let receive = |ui: &mut Ui| {
            while ui.saving {
                let reply = ui.rx.recv_timeout(Duration::from_secs(3)).unwrap();
                ui.receive(reply);
            }
        };
        receive(&mut ui);
        let saved = store.load()?;
        assert_eq!(saved.settings, original.move_pin(0, 23).unwrap());
        assert_eq!(ui.menu.page() + 1, ui.menu.pages());
        ui.begin_move(FIRST);
        ui.move_key(VK_HOME, false)?;
        store.save(&saved, &original)?;
        ui.move_key(VK_RETURN, false)?;
        receive(&mut ui);
        assert_eq!(ui.notice, Notice::Conflict);
        assert_eq!(store.load()?.settings, original);
        assert_eq!(ui.menu.settings, saved.settings);
        assert!(!unsafe { IsWindowVisible(ui.window.handle) }.as_bool());
        drop(ui);
        for file in ["preferences.v4", "preferences.v4.bak", "start.lock"] {
            fs::remove_file(dir.join(file))?;
        }
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn thresholds_are_per_axis_and_dpi_aware() {
        let p = |x, y| POINT { x, y };
        assert!(!past_threshold(p(3, 4), p(12, 13), (4, 4), 192));
        assert!(past_threshold(p(3, 4), p(-7, 4), (4, 4), 192));
        assert!(!past_threshold(p(0, 0), p(10, 0), (12, 4), 96));
        assert!(past_threshold(p(0, 0), p(10, 5), (12, 4), 96));
    }
}
