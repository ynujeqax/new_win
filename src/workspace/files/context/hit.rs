//! Pair a secondary press with the same visible row or the same background.
//! The native control can be reused while a folder read is in flight.
use super::*;
use std::rc::Weak;
use windows::Win32::UI::WindowsAndMessaging::{MSG, WM_RBUTTONDBLCLK, WM_RBUTTONDOWN};

pub(in crate::workspace::files) struct Hit {
    pub(super) control: u16,
    pub(super) row: Option<usize>,
    view: Weak<Directory>,
    order: Weak<Vec<usize>>,
}

impl Hit {
    pub(super) fn new(control: u16, pane: &Pane, row: Option<usize>) -> Self {
        Self {
            control,
            row,
            view: Rc::downgrade(&pane.view),
            order: pane.view.row_order(),
        }
    }

    pub(super) fn current(&self, pane: &Pane) -> bool {
        self.view.ptr_eq(&Rc::downgrade(&pane.view)) && self.order.ptr_eq(&pane.view.row_order())
    }

    fn same(&self, other: &Self) -> bool {
        self.control == other.control
            && self.row == other.row
            && self.view.ptr_eq(&other.view)
            && self.order.ptr_eq(&other.order)
    }
}

impl Files {
    fn context_hit(&self, win: &Window, id: u16, point: Option<POINT>) -> Option<Hit> {
        if (TAB..TAB_END).contains(&id) {
            let index = self.tab_offset + usize::from(id - TAB);
            let tab = self.tabs.get(index)?;
            return win
                .tab_stop(id)
                .then(|| Hit::new(id, tab.pane(), Some(index)));
        }
        if self.preview.is_some()
            || self.handoff.is_some()
            || self.arrival.is_some()
            || self.filter_pending
        {
            return None;
        }
        let (pane, row) = if self.cards_visible() {
            (self.pane(), Some(self.cards.index(id)?))
        } else if (LIST..LABEL).contains(&id) {
            let pane = self.tab().panes.get(usize::from(id - LIST))?;
            let row = match point {
                Some(pt) => win.row_at(id, pt),
                None if pane.is_page() => win.selection(id),
                None => Selection::context_row(win.child(id)),
            };
            (pane, row)
        } else {
            return None;
        };
        if !pane.ready() {
            return None;
        }
        if pane.is_page() {
            pane.view.links.get(row?)?;
        } else if let Some(n) = row {
            pane.view.entry(n)?;
        }
        Some(Hit::new(id, pane, row))
    }

    pub(in crate::workspace::files) fn over_empty_area(&self, win: &Window, mut pt: POINT) -> bool {
        let Some(area) = self.empty_area else {
            return false;
        };
        self.preview.is_none()
            && !self.pane().is_page()
            && self.pane().ready()
            && self.pane().view.len() == 0
            && unsafe { windows::Win32::Graphics::Gdi::ScreenToClient(win.handle, &mut pt) }
                .as_bool()
            && drag::contains(&area, pt)
    }

    pub(in crate::workspace::files) fn track_context(
        &mut self,
        win: &Window,
        id: u16,
        msg: &MSG,
    ) -> bool {
        if matches!(msg.message, WM_RBUTTONDOWN | WM_RBUTTONDBLCLK) {
            if id == SAVED {
                self.context_press = self.saved_hit(win, Some(msg.pt)).map(Press::Saved);
                return self.context_press.is_none();
            }
            if matches!(id, 0 | EMPTY_TITLE | EMPTY_NOTE) && self.over_empty_area(win, msg.pt) {
                self.context_press = self
                    .context_hit(win, self.list(), Some(msg.pt))
                    .map(Press::View);
                return true;
            }
            let hit = self.context_hit(win, id, Some(msg.pt));
            // Keep the press for WM_CONTEXTMENU. Sending a background
            // press to the native control would clear the selection.
            let background =
                (LIST..LABEL).contains(&id) && hit.as_ref().is_none_or(|h| h.row.is_none());
            self.context_press = hit.map(Press::View);
            return background;
        }
        false
    }

    pub(in crate::workspace::files) fn tab_context(
        &mut self,
        win: &Window,
        id: u16,
        point: Option<POINT>,
    ) -> Option<usize> {
        self.take_context(win, id, point)?.row
    }

    pub(super) fn take_context(
        &mut self,
        win: &Window,
        id: u16,
        point: Option<POINT>,
    ) -> Option<Hit> {
        let pressed = self.context_press.take();
        let hit = self.context_hit(win, id, point)?;
        if point.is_some() && !matches!(pressed, Some(Press::View(p)) if p.same(&hit)) {
            return None;
        }
        Some(hit)
    }
}
