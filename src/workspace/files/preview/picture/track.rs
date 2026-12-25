//! The track of a player under the pointer. The file moves on release, so one
//! gesture is one jump.
use super::*;

impl State {
    fn track_share(&self, win: &Window, mut at: POINT) -> Option<f64> {
        let child = win.child(PIC_TRACK);
        let mut area = Default::default();
        unsafe {
            if !ScreenToClient(child, &mut at).as_bool() {
                return None;
            }
            GetClientRect(child, &mut area).ok()?;
        }
        // The line leaves room for its handle, the bars take the whole width.
        let bars = !self.canvas.player.get()?.bars.borrow().is_empty();
        let edge = if bars { 0 } else { win.px(6) };
        let width = f64::from((area.right - edge * 2).max(1));
        Some((f64::from(at.x - edge) / width).clamp(0., 1.))
    }
}

impl Files {
    pub(super) fn hold_track(&mut self, win: &Window, at: POINT) -> bool {
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return false;
        };
        let (Some(share), Some(player)) = (s.track_share(win, at), s.canvas.player.get()) else {
            return false;
        };
        if player.media.details.duration.is_none() {
            return true;
        }
        win.focus(PIC_TRACK);
        unsafe {
            SetCapture(win.handle);
            if GetCapture() == win.handle {
                player.held.set(Some(share));
                s.drag = Some(Drag::Seek);
                s.show_position(win, &[s.canvas.times_area()]);
            }
        }
        true
    }

    pub(super) fn drag_track(&mut self, win: &Window, at: POINT, release: bool) {
        let Some(Preview::Picture(s)) = &self.preview else {
            return;
        };
        let (Some(share), Some(player)) = (s.track_share(win, at), s.canvas.player.get()) else {
            return;
        };
        if release {
            player.held.set(None);
            if let Some(end) = player.media.details.duration {
                let _ = player.media.seek(end.mul_f64(share));
            }
        } else {
            player.held.set(Some(share));
        }
        s.show_position(win, &[s.canvas.times_area()]);
    }
}
