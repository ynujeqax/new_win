//! The native list owns drag detection. Capture begins only after
//! LVN_BEGINDRAG and no changes reach storage until a validated release.
use super::*;
use crate::workspace::{chrome::FileOverlay, controls, files::overlay::Layer};
use windows::Win32::{
    Foundation::RECT,
    Graphics::Gdi::{ClientToScreen, ScreenToClient},
    UI::WindowsAndMessaging::*,
};

pub(super) struct Drag {
    data: Arc<Bookmarks>,
    group: Collection,
    from: usize,
    marker: Option<Layer>,
}

fn destination(from: usize, row: usize, after: bool, count: usize) -> Option<usize> {
    if row >= count || from >= count {
        return None;
    }
    let gap = row + usize::from(after);
    let to = gap - usize::from(gap > from);
    (to != from).then_some(to)
}

struct Target {
    to: usize,
    line: RECT,
}

impl Drag {
    fn current(&self, files: &Files, win: &Window) -> bool {
        files.saved_group() == Some(self.group)
            && files
                .saved
                .data
                .as_ref()
                .is_some_and(|v| Arc::ptr_eq(v, &self.data))
            && files.saved.task.is_none()
            && files.saved.probe.is_none()
            && files.saved.filter.trim().is_empty()
            && win.value(SAVED_FIND) == files.saved.filter
            && win.selection(SAVED) == Some(self.from)
            && unsafe { GetCapture() == win.handle }
    }

    fn aim(&mut self, win: &Window, pt: POINT, scroll: bool) -> Option<Target> {
        if let Some(marker) = self.marker.as_mut() {
            marker.uncover(pt);
        }
        let hwnd = win.child(SAVED);
        let count = self.data.items(self.group).len();
        let mut client = RECT::default();
        let mut local = pt;
        unsafe {
            if WindowFromPoint(pt) != hwnd || !ScreenToClient(hwnd, &mut local).as_bool() {
                return None;
            }
            GetClientRect(hwnd, &mut client).ok()?;
        }
        let first = win.first_row(SAVED);
        let top = controls::row_bounds(hwnd, first)?.top;
        if !(0..client.right).contains(&local.x) || !(top..client.bottom).contains(&local.y) {
            return None;
        }
        if scroll {
            let edge = win.px(16);
            if local.y < top + edge && first > 0 {
                win.restore_first_row(SAVED, first - 1);
            } else if local.y >= client.bottom - edge && first + win.full_rows(SAVED) < count {
                win.restore_first_row(SAVED, first + 1);
            }
        }
        let row = match win.row_at(SAVED, pt) {
            Some(row) => row,
            None if local.y >= controls::row_bounds(hwnd, count - 1)?.bottom => count - 1,
            None => return None,
        };
        let bounds = controls::row_bounds(hwnd, row)?;
        let after = local.y >= bounds.top + (bounds.bottom - bounds.top) / 2;
        let to = destination(self.from, row, after, count)?;
        let y = if after { bounds.bottom } else { bounds.top };
        let height = win.px(3);
        let left = win.px(8);
        let mut origin = POINT {
            x: left,
            y: (y - height / 2).clamp(top, (client.bottom - height).max(top)),
        };
        let width = client.right - 2 * left;
        if width <= 0 || !unsafe { ClientToScreen(hwnd, &mut origin) }.as_bool() {
            return None;
        }
        Some(Target {
            to,
            line: RECT {
                left: origin.x,
                top: origin.y,
                right: origin.x + width,
                bottom: origin.y + height,
            },
        })
    }

    pub(super) fn follow(&mut self, win: &Window, pt: POINT, scroll: bool) {
        let Some(target) = self.aim(win, pt, scroll) else {
            self.marker = None;
            return;
        };
        if self.marker.is_none() {
            self.marker = Layer::new(win.handle, FileOverlay::Marker).ok();
        }
        if let Some(marker) = self.marker.as_mut()
            && marker.place(target.line, win.px(3)).is_err()
        {
            self.marker = None;
        }
    }
}

impl Files {
    pub(crate) fn dragging_saved(&self) -> bool {
        self.saved.drag.is_some()
    }

    pub(crate) fn start_saved_drag(&mut self, win: &Window, row: usize) {
        let Some(group) = self.saved_group() else {
            return;
        };
        let Some(data) = self.saved.data.clone() else {
            return;
        };
        if self.dragging_saved()
            || self.tab_drag.is_some()
            || self.handoff.is_some()
            || self.arrival.is_some()
            || self.saved.task.is_some()
            || self.saved.probe.is_some()
            || !self.saved.filter.trim().is_empty()
            || win.value(SAVED_FIND) != self.saved.filter
            || data.items(group).len() < 2
            || win.selection(SAVED) != Some(row)
            || self.saved.visible.get(row) != Some(&row)
            || !win.tab_stop(SAVED)
        {
            return;
        }
        unsafe {
            SetCapture(win.handle);
            if GetCapture() != win.handle {
                return;
            }
        }
        self.saved.drag = Some(Drag {
            data,
            group,
            from: row,
            marker: None,
        });
        win.timer(SAVED_SCROLL_TIMER, 100);
        self.saved_detail(win);
    }

    pub(crate) fn cancel_saved_drag(&mut self, win: &Window) {
        if self.saved.drag.take().is_none() {
            return;
        }
        win.stop_timer(SAVED_SCROLL_TIMER);
        unsafe {
            if GetCapture() == win.handle {
                let _ = ReleaseCapture();
            }
        }
        self.saved_detail(win);
    }

    pub(crate) fn scroll_saved_drag(&mut self, win: &Window) {
        let Some(drag) = self.saved.drag.as_ref() else {
            return;
        };
        let mut pt = POINT::default();
        if !drag.current(self, win)
            || !held(VK_LBUTTON)
            || unsafe { GetCursorPos(&mut pt) }.is_err()
        {
            self.cancel_saved_drag(win);
        } else if let Some(drag) = self.saved.drag.as_mut() {
            drag.follow(win, pt, true);
        }
    }

    pub(crate) fn saved_pointer(&mut self, win: &Window, msg: &MSG) -> bool {
        let Some(drag) = self.saved.drag.as_ref() else {
            return false;
        };
        if !drag.current(self, win)
            || (msg.message == WM_MOUSEMOVE && msg.wParam.0 & 1 == 0)
            || matches!(
                msg.message,
                WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDOWN
            )
        {
            self.cancel_saved_drag(win);
            return true;
        }
        let drag = self.saved.drag.as_mut().unwrap();
        match msg.message {
            WM_MOUSEMOVE => drag.follow(win, msg.pt, false),
            WM_LBUTTONUP => {
                // The marker itself can cover the release point.
                drag.marker = None;
                let edit = drag.aim(win, msg.pt, false).map(|target| {
                    Request::Edit(
                        drag.data.clone(),
                        drag.group,
                        drag.data.items(drag.group)[drag.from].clone(),
                        Some(target.to),
                    )
                });
                self.cancel_saved_drag(win);
                if let Some(edit) = edit {
                    self.submit_saved(win, edit);
                }
            }
            _ => {}
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::destination;

    #[test]
    fn both_halves_agree_on_every_gap_except_the_unchanged_position() {
        for count in 1..=32 {
            let values: Vec<_> = (0..count).collect();
            for from in 0..count {
                for row in 0..count {
                    for after in [false, true] {
                        let mut expected = values.clone();
                        expected[from] = usize::MAX;
                        expected.insert(row + usize::from(after), from);
                        expected.retain(|&n| n != usize::MAX);
                        let actual = destination(from, row, after, count);
                        if expected == values {
                            assert!(actual.is_none());
                        } else {
                            assert_eq!(actual, expected.iter().position(|&n| n == from));
                        }
                    }
                }
            }
            assert!(destination(0, count, true, count).is_none());
            assert!(destination(count, 0, false, count).is_none());
        }
    }
}
