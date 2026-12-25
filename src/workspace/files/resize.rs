//! Resize only the visible grid. Mouse capture and keyboard adjustments
//! share a snapshot so Escape can undo the whole gesture.
use super::*;
use crate::workspace::chrome::{Area, Face};
use new_win::files::split::{Divider, Splits};
use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::*};

#[derive(Clone, Copy)]
pub(super) struct Sizing {
    divider: Divider,
    before: Splits,
    press: Option<i32>,
}

fn axis(d: Divider, pt: POINT) -> i32 {
    if d == Divider::Columns { pt.x } else { pt.y }
}

fn offset(delta: i32, dpi: u32) -> i32 {
    let scale = i64::from(dpi.max(96));
    let magnitude = (i64::from(delta).abs() * 96 + scale / 2) / scale;
    (magnitude * i64::from(delta.signum())) as i32
}

#[cfg(test)]
mod tests;

impl Files {
    pub(super) fn layout_dividers(&self, win: &Window, a: Area, height: i32, visible: bool) {
        let tab = self.tab();
        let width = a.width - 16;
        let left = a.x + 8;
        let middle = tab.splits.position(Divider::Columns, width);
        let right = middle + Divider::Columns.gap();
        for d in Divider::ALL {
            let id = DIVIDER + d as u16;
            if !visible || !tab.has_divider(d) {
                if win.focused() == id {
                    win.focus(self.list());
                }
                win.hide(id);
                continue;
            }
            let label = match d {
                Divider::Columns => win.tr("Pane widths · ← →", "Ширина областей · ← →"),
                Divider::Left => win.tr("Left pane heights · ↑ ↓", "Висота лівих областей · ↑ ↓"),
                Divider::Right => {
                    win.tr("Right pane heights · ↑ ↓", "Висота правих областей · ↑ ↓")
                }
            };
            win.tool(
                id,
                Face::Divider {
                    vertical: d == Divider::Columns,
                },
                "",
                label,
                self.sizing.is_some_and(|s| s.divider == d),
            );
            if d == Divider::Columns {
                win.place(id, left + middle, 110, d.gap(), height);
            } else {
                let y = 110 + tab.splits.position(d, height);
                let (x, w) = if d == Divider::Left {
                    (0, middle)
                } else {
                    (right, width - right)
                };
                win.place(id, left + x, y, w, d.gap());
            }
        }
    }

    fn divider(&self, win: &Window, id: u16) -> Option<Divider> {
        let d = *Divider::ALL.get(usize::from(id.checked_sub(DIVIDER)?))?;
        (self.tab().has_divider(d)
            && !self.tab().zoomed
            && self.preview.is_none()
            && self.handoff.is_none()
            && self.arrival.is_none()
            && self.tab_drag.is_none()
            && !win.minimized()
            && win.tab_stop(id)
            && self.grid_fits(win))
        .then_some(d)
    }

    fn span(&self, win: &Window, d: Divider) -> i32 {
        let a = self.area(win);
        if d == Divider::Columns {
            a.width - 16
        } else {
            Self::grid_height(a.h, if self.metadata_visible(win) { 78 } else { 0 })
        }
    }

    pub(super) fn redraw_grid(&mut self, win: &Window) {
        if !win.minimized() {
            let multiple = self.tab().panes.len() > 1;
            let bottom = if multiple && self.metadata_visible(win) {
                78
            } else {
                0
            };
            let side = self.side_panel(win).filter(|side| !side.overlay);
            self.layout_grid(win, self.area(win), side.map_or(0, |side| side.w), bottom);
        }
    }

    pub(super) fn equalize(&mut self, win: &Window, id: u16) {
        if let Some(d) = self.divider(win, id) {
            self.tab_mut().splits.reset(d);
            self.redraw_grid(win);
        }
    }

    fn end_resize(&mut self, win: &Window, revert: bool) {
        let Some(s) = self.sizing.take() else {
            return;
        };
        if s.press.is_some() && unsafe { GetCapture() } == win.handle {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        if revert {
            self.tab_mut().splits = s.before;
        }
        self.redraw_grid(win);
    }

    pub(super) fn interrupt_resize(&mut self, win: &Window) {
        self.end_resize(win, self.sizing.is_some_and(|s| s.press.is_some()));
    }

    pub(super) fn resize_pointer(&mut self, win: &Window, id: u16, msg: &MSG) -> bool {
        if let Some(s) = self.sizing
            && let Some(start) = s.press
        {
            let d = s.divider;
            if unsafe { GetCapture() } != win.handle
                || self.divider(win, DIVIDER + d as u16).is_none()
                || (msg.message == WM_MOUSEMOVE && msg.wParam.0 & 1 == 0)
                || matches!(
                    msg.message,
                    WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDOWN
                )
            {
                self.end_resize(win, true);
            } else if matches!(msg.message, WM_MOUSEMOVE | WM_LBUTTONUP) {
                let span = self.span(win, d);
                let delta = offset(axis(d, msg.pt) - start, win.dpi());
                let mut next = s.before;
                next.resize(d, span, s.before.position(d, span) + delta);
                let changed = next != self.tab().splits;
                self.tab_mut().splits = next;
                if msg.message == WM_LBUTTONUP {
                    self.end_resize(win, false);
                } else if changed {
                    self.redraw_grid(win);
                }
            }
            return true;
        }
        if matches!(
            msg.message,
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_MBUTTONDOWN
        ) {
            self.end_resize(win, false);
        }
        if !matches!(msg.message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK)
            || !(DIVIDER..DIVIDER_END).contains(&id)
            || msg.hwnd != win.child(id)
        {
            return false;
        }
        let Some(d) = self.divider(win, id) else {
            return true;
        };
        win.focus(id);
        if msg.message == WM_LBUTTONDBLCLK {
            self.equalize(win, id);
            return true;
        }
        unsafe {
            SetCapture(win.handle);
            if GetCapture() != win.handle {
                return true;
            }
        }
        self.sizing = Some(Sizing {
            divider: d,
            before: self.tab().splits,
            press: Some(axis(d, msg.pt)),
        });
        self.redraw_grid(win);
        true
    }

    pub(super) fn resize_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> bool {
        if let Some(s) = self.sizing {
            if s.press.is_some() || key == VK_ESCAPE {
                self.end_resize(win, true);
                return !matches!(key, VK_MENU | VK_TAB);
            }
            if id != DIVIDER + s.divider as u16 {
                self.end_resize(win, false);
            }
        }
        let Some(d) = self.divider(win, id) else {
            return false;
        };
        if !mods.plain() {
            self.end_resize(win, false);
            return false;
        }
        let step = match (d, key) {
            (Divider::Columns, VK_LEFT) | (Divider::Left | Divider::Right, VK_UP) => -8,
            (Divider::Columns, VK_RIGHT) | (Divider::Left | Divider::Right, VK_DOWN) => 8,
            (_, VK_HOME) => 0,
            (_, VK_ESCAPE | VK_RETURN | VK_SPACE) => {
                self.end_resize(win, false);
                win.focus(self.list());
                return true;
            }
            _ => {
                self.end_resize(win, false);
                return false;
            }
        };
        let before = self.tab().splits;
        self.sizing.get_or_insert(Sizing {
            divider: d,
            before,
            press: None,
        });
        if key == VK_HOME {
            self.tab_mut().splits.reset(d);
        } else {
            let span = self.span(win, d);
            self.tab_mut()
                .splits
                .resize(d, span, before.position(d, span) + step);
        }
        self.redraw_grid(win);
        true
    }
}
