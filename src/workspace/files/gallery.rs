//! A Shift range follows the current sort, including when it wraps to the
//! next line. Native large-icon mode otherwise selects a rectangle.
use super::*;
mod marquee;
mod signs;
mod size;
mod thumbnails;
use crate::workspace::controls::{
    self,
    gallery::{Grid, Mode, Slots, USUAL, grid},
};
pub(super) use marquee::Marquee;
pub(super) use signs::{Answer, Signs, sign};
pub(super) use size::Size;
pub(super) use thumbnails::{Cache, DetailImage, Queue};
use windows::Win32::{
    Graphics::Gdi::ScreenToClient,
    System::SystemServices::{MK_CONTROL, MK_SHIFT},
    UI::WindowsAndMessaging::{
        MSG, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_RBUTTONDBLCLK, WM_RBUTTONDOWN,
    },
};

impl Files {
    pub(super) fn gallery_pointer(&mut self, win: &Window, id: u16, msg: &MSG) -> bool {
        if !matches!(
            msg.message,
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONDBLCLK
        ) || !(LIST..LABEL).contains(&id)
            || msg.hwnd != win.child(id)
        {
            return false;
        }
        let Some(grid) = grid(msg.hwnd) else {
            return false;
        };
        let mut pt = msg.pt;
        if self.preview.is_some()
            || !win.tab_stop(id)
            || !unsafe { ScreenToClient(msg.hwnd, &mut pt) }.as_bool()
        {
            return true;
        }
        let Some(slots) = Slots::read(msg.hwnd, grid) else {
            return true;
        };
        if !drag::contains(&slots.client, pt) {
            return false;
        }
        let target = slots.hit(pt);
        let ctrl = msg.wParam.0 & MK_CONTROL.0 as usize != 0;
        let shift = msg.wParam.0 & MK_SHIFT.0 as usize != 0;
        // Keep native presses on the card. Custom handling is needed for
        // gutters, the painted caption and linear Shift ranges.
        if target.is_some()
            && !(shift && msg.message == WM_LBUTTONDOWN)
            && target == controls::native_hit(msg.hwnd, pt)
        {
            return false;
        }
        if self.handoff.is_some() || self.arrival.is_some() || self.filter_pending {
            return true;
        }
        win.focus(id);
        if self.list() != id {
            self.select(win, id);
        }
        if self.list() != id || !self.pane().ready() || !self.pane().view.multiple() {
            return true;
        }
        match (msg.message, target) {
            (WM_LBUTTONDOWN, None) => {
                let mode = if ctrl {
                    Mode::Toggle
                } else if shift {
                    Mode::Add
                } else {
                    Mode::Replace
                };
                self.marquee = Marquee::start(self, win, pt, grid, slots, mode);
            }
            (WM_LBUTTONDOWN, Some(row)) if shift => self.select_range(win, row, ctrl),
            (WM_LBUTTONDOWN, Some(row)) if ctrl => {
                let next = marquee::combine(&self.pane().selection, [row], Mode::Toggle);
                self.set_gallery_selection(win, next, false);
            }
            (WM_RBUTTONDOWN | WM_RBUTTONDBLCLK, Some(row))
                if self.pane().selection.rows.binary_search(&row).is_ok() => {}
            (WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_RBUTTONDBLCLK, Some(row)) => {
                self.set_gallery_selection(win, Selection::single(Some(row)), false);
            }
            (WM_LBUTTONDBLCLK, Some(row)) if win.selection(id) == Some(row) => {
                crate::workspace::window::emit(Event::Open(id, row));
            }
            _ => {}
        }
        true
    }

    pub(super) fn gallery_range_key(
        &mut self,
        win: &Window,
        id: u16,
        key: VIRTUAL_KEY,
        ctrl: bool,
    ) -> bool {
        if id != self.list() || self.preview.is_some() {
            return false;
        }
        let hwnd = win.child(id);
        let Some(grid) = grid(hwnd) else { return false };
        let Some(last) = self.pane().view.len().checked_sub(1) else {
            return false;
        };
        let focus = self.pane().selection.focus.unwrap_or(0);
        let target = match key {
            VK_LEFT => focus.saturating_sub(1),
            VK_RIGHT => (focus + 1).min(last),
            VK_UP => focus.saturating_sub(grid.columns(hwnd)),
            VK_DOWN => (focus + grid.columns(hwnd)).min(last),
            VK_HOME => 0,
            VK_END => last,
            VK_PRIOR if !ctrl => focus.saturating_sub(grid.page(hwnd)),
            VK_NEXT if !ctrl => (focus + grid.page(hwnd)).min(last),
            VK_SPACE => focus,
            _ => return false,
        };
        self.select_range(win, target, ctrl);
        true
    }

    fn select_range(&mut self, win: &Window, target: usize, additive: bool) {
        let pane = self.pane();
        if !pane.gallery || !pane.view.multiple() || target >= pane.view.len() {
            return;
        }
        let sel = &pane.selection;
        let anchor = sel.mark.or(sel.focus).unwrap_or(0);
        let start = anchor.min(target);
        let end = anchor.max(target);
        let keep = if additive { sel.rows.as_slice() } else { &[] };
        let mut rows = keep[..keep.partition_point(|&n| n < start)].to_vec();
        rows.extend(start..=end);
        rows.extend_from_slice(&keep[keep.partition_point(|&n| n <= end)..]);
        let next = Selection {
            rows,
            focus: Some(target),
            mark: Some(anchor),
        };
        self.set_gallery_selection(win, next, true);
        self.hint.focus(win, self.list());
    }

    fn set_gallery_selection(&mut self, win: &Window, next: Selection, reveal: bool) {
        controls::table(
            win.child(self.list()),
            self.list(),
            self.pane().view.clone(),
            &next,
            reveal,
        );
        self.update_selection(win, next);
    }
}
