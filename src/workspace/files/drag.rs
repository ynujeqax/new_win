//! The tab strip is a snapshot in physical screen coordinates. A drag never
//! changes the order until a valid release with capture still owned.
mod ghost;

pub(super) use ghost::work_area;

use super::*;
use crate::workspace::controls;
use new_win::native::tasks::tab_pipe::Peer;
use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    UI::{HiDpi::GetSystemMetricsForDpi, WindowsAndMessaging::*},
};

pub(super) struct TabDrag {
    id: u16,
    start: POINT,
    threshold: (u32, u32),
    offset: usize,
    slots: Vec<RECT>,
    moved: bool,
    ghost: Option<ghost::Ghost>,
    peer: Option<(HWND, Peer)>,
}

pub(super) fn contains(r: &RECT, pt: POINT) -> bool {
    (r.left..r.right).contains(&pt.x) && (r.top..r.bottom).contains(&pt.y)
}

pub(super) fn threshold(win: &Window) -> (u32, u32) {
    let metric = |key| unsafe { GetSystemMetricsForDpi(key, win.dpi()).max(1) as u32 };
    (metric(SM_CXDRAG), metric(SM_CYDRAG))
}

pub(super) struct Gap {
    pub slot: Option<usize>,
    edge: RECT,
}

fn boundary(slot: Option<u16>, mut edge: RECT, x: i32) -> Gap {
    let after = slot.is_some() && x >= edge.left + (edge.right - edge.left) / 2;
    if after {
        edge.left = edge.right;
    }
    edge.right = edge.left;
    Gap {
        slot: slot.map(|n| usize::from(n) + usize::from(after)),
        edge,
    }
}

// The source preview and receiving window use the same screen geometry.
// None for the slot means append to the full list, including hidden tabs.
pub(super) fn gap(owner: HWND, here: HWND, pt: POINT) -> Option<Gap> {
    unsafe {
        if here.is_invalid()
            || GetAncestor(here, GA_ROOT) != owner
            || !IsWindowEnabled(owner).as_bool()
            || !IsWindowVisible(here).as_bool()
        {
            return None;
        }
        let id = u16::try_from(GetDlgCtrlID(here)).ok()?;
        let slot = match id {
            ADD_TAB => None,
            TAB..TAB_END => Some(id - TAB),
            TAB_X..TAB_X_END => Some(id - TAB_X),
            _ => return None,
        };
        let child = |id: u16| GetDlgItem(Some(owner), i32::from(id)).ok();
        if child(id)? != here {
            return None;
        }
        let mut edge = RECT::default();
        if let Some(n) = slot {
            let mut close = RECT::default();
            GetWindowRect(child(TAB + n)?, &mut edge).ok()?;
            GetWindowRect(child(TAB_X + n)?, &mut close).ok()?;
            edge.right = close.right;
        } else {
            GetWindowRect(here, &mut edge).ok()?;
        }
        contains(&edge, pt).then(|| boundary(slot, edge, pt.x))
    }
}

impl TabDrag {
    fn start(win: &Window, id: u16, start: POINT, offset: usize) -> Option<Self> {
        let mut slots: Vec<RECT> = Vec::new();
        for slot in 0..TAB_SLOTS as u16 {
            if !win.tab_stop(TAB + slot) {
                break;
            }
            let mut body = RECT::default();
            let mut close = RECT::default();
            unsafe {
                GetWindowRect(win.child(TAB + slot), &mut body).ok()?;
                GetWindowRect(win.child(TAB_X + slot), &mut close).ok()?;
            }
            if let Some(last) = slots.last_mut() {
                last.right = body.left;
            }
            body.right = close.right;
            slots.push(body);
        }
        if !contains(slots.get(usize::from(id - TAB))?, start) {
            return None;
        }
        let threshold = threshold(win);
        unsafe {
            SetCapture(win.handle);
            if GetCapture() != win.handle {
                return None;
            }
        }
        Some(Self {
            id,
            start,
            threshold,
            offset,
            slots,
            moved: false,
            ghost: None,
            peer: None,
        })
    }

    fn source(&self) -> usize {
        self.offset + usize::from(self.id - TAB)
    }

    fn other_window(&mut self, win: &Window, here: HWND, pt: POINT) -> Option<(Peer, Gap)> {
        if !self.moved || here.is_invalid() {
            return None;
        }
        let owner = unsafe { GetAncestor(here, GA_ROOT) };
        if owner == win.handle || owner.is_invalid() {
            return None;
        }
        let gap = gap(owner, here, pt)?;
        if !self.peer.is_some_and(|(saved, _)| saved == owner) {
            self.peer = Some((owner, Peer::capture(owner)?));
        }
        Some((self.peer?.1, gap))
    }

    // The insertion gap refers to the original strip. When moving right,
    // the removal of the source shifts that gap one position to the left.
    fn aim(&mut self, pt: POINT) -> Option<(usize, u16)> {
        self.moved |= self.start.x.abs_diff(pt.x) >= self.threshold.0
            || self.start.y.abs_diff(pt.y) >= self.threshold.1;
        if !self.moved {
            return None;
        }
        let (slot, bounds) = self
            .slots
            .iter()
            .enumerate()
            .find(|(_, r)| contains(r, pt))?;
        let after = pt.x >= bounds.left + (bounds.right - bounds.left) / 2;
        let gap = self.offset + slot + usize::from(after);
        let to = gap - usize::from(gap > self.source());
        let marker = if after { TAB_X } else { TAB } + slot as u16;
        (to != self.source()).then_some((to, marker))
    }
}

fn mark(win: &Window, id: Option<u16>) {
    let old = controls::tab_insertion(id);
    if old != id {
        for button in old.into_iter().chain(id) {
            win.repaint(button);
        }
    }
}

impl Files {
    pub(super) fn cancel_tab_drag(&mut self, win: &Window) {
        if self.tab_drag.take().is_some() {
            mark(win, None);
            unsafe {
                if GetCapture() == win.handle {
                    let _ = ReleaseCapture();
                }
            }
        }
    }

    pub(super) fn tab_pointer(&mut self, win: &Window, id: u16, msg: &MSG) -> bool {
        // The capture takes the pointer from the pressed tab, so its highlight
        // has to go. Otherwise half of a tab keeps it after the drop.
        if msg.message == windows::Win32::UI::Controls::WM_MOUSELEAVE {
            return false;
        }
        if self.tab_drag.is_none()
            && msg.message == WM_LBUTTONDOWN
            && (TAB..TAB_END).contains(&id)
            && self.handoff.is_none()
            && self.arrival.is_none()
        {
            self.tab_drag = TabDrag::start(win, id, msg.pt, self.tab_offset);
            return self.tab_drag.is_some();
        }
        let Some(drag) = &mut self.tab_drag else {
            return false;
        };
        if unsafe { GetCapture() } != win.handle
            || drag.offset != self.tab_offset
            || (msg.message == WM_MOUSEMOVE && msg.wParam.0 & 1 == 0)
            || matches!(msg.message, WM_RBUTTONDOWN | WM_MBUTTONDOWN)
        {
            self.cancel_tab_drag(win);
            return true;
        }
        if !matches!(msg.message, WM_MOUSEMOVE | WM_LBUTTONUP) {
            return true;
        }
        let starting = !drag.moved;
        let target = drag.aim(msg.pt);
        if msg.message == WM_LBUTTONUP {
            drag.ghost = None;
        } else if let Some(ghost) = &mut drag.ghost {
            ghost.uncover(msg.pt);
        }
        // A captured message can arrive over an overlapping window or menu.
        // Never drop into a covered or no longer visible tab.
        let here = unsafe { WindowFromPoint(msg.pt) };
        let in_window = here == win.handle || (TAB..TAB_X_END).any(|i| win.child(i) == here);
        let target = target.filter(|_| in_window);
        let other = if in_window {
            None
        } else {
            drag.other_window(win, here, msg.pt)
        };
        if msg.message == WM_MOUSEMOVE {
            if starting && drag.moved && unsafe { IsWindowVisible(win.handle) }.as_bool() {
                let pane = self.tabs[drag.source()].pane();
                let label = pane.shown_name(win, &self.places, &self.drives);
                drag.ghost = ghost::Ghost::new(win.handle, &label).ok();
            }
            if let Some(ghost) = drag.ghost.as_mut() {
                ghost.follow(msg.pt, win, other.as_ref().map(|(_, gap)| gap.edge));
            }
            mark(win, target.map(|(_, marker)| marker));
            return true;
        }
        let from = drag.source();
        let button = drag.id;
        let click = !drag.moved && here == win.child(button);
        self.cancel_tab_drag(win);
        if let Some((to, _)) = target {
            self.move_tab(win, from, to);
        } else if let Some((peer, _)) = other {
            if self.can_detach(from) {
                self.transfer(win, from, Some((peer, msg.pt)));
            } else if let Some(hint) = self.search_move_hint(win, from) {
                win.text(STATUS, hint);
            } else {
                win.text(
                    STATUS,
                    win.tr(
                        "Tab unavailable. Finish loading and close any preview.",
                        "Вкладка недоступна. Дочекайтеся завершення читання й закрийте перегляд.",
                    ),
                );
            }
        } else if click && from != self.active {
            self.change(win, button);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::WPARAM;

    #[test]
    fn escape_lost_capture_and_resize_cancel_without_switching_or_clearing_edits() -> Result<()> {
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1200, 800)?;
        let mut f = Files::new(&mut win, "first".into(), vec![])?;
        f.tabs.push(Tab::new(Pane::new("next".into(), "Folder")));
        f.show_tab(&win);
        f.pane_mut().draft = Some("draft".into());
        let mut rect = RECT::default();
        unsafe {
            GetWindowRect(win.child(TAB + 1), &mut rect)?;
        }
        let press = MSG {
            message: WM_LBUTTONDOWN,
            wParam: WPARAM(1),
            pt: pt(rect.left + 5, rect.top + 5),
            ..Default::default()
        };
        assert!(!f.tab_pointer(&win, TAB_X, &press));
        for i in 0..3 {
            assert!(f.tab_pointer(&win, TAB + 1, &press));
            let motion = MSG {
                message: WM_MOUSEMOVE,
                pt: pt(rect.left - 100, rect.top + 5),
                ..press
            };
            assert!(f.tab_pointer(&win, 0, &motion));
            assert!(f.tab_drag.as_ref().unwrap().moved);
            match i {
                0 => assert!(f.key(&win, VK_ESCAPE, TAB + 1)),
                1 => f.event(&win, Event::CaptureLost)?,
                _ => f.event(&win, Event::Layout)?,
            }
            assert!(f.tab_drag.is_none());
            assert_ne!(unsafe { GetCapture() }, win.handle);
            assert_eq!(f.active, 0);
            assert_eq!(f.pane().location.path, Path::new("first"));
            assert_eq!(f.pane().draft.as_deref(), Some("draft"));
        }
        Ok(())
    }
    fn pt(x: i32, y: i32) -> POINT {
        POINT { x, y }
    }
    #[test]
    fn remote_gap_covers_both_sides_and_append_keeps_the_end_of_the_full_list() {
        let rect = RECT {
            left: -567,
            top: 2,
            right: -380,
            bottom: 37,
        };
        let before = boundary(Some(3), rect, -475);
        let after = boundary(Some(3), rect, -474);
        assert_eq!((before.slot, before.edge.left), (Some(3), rect.left));
        assert_eq!((after.slot, after.edge.left), (Some(4), rect.right));
        assert_eq!(after.edge.top, rect.top);
        assert_eq!(after.edge.bottom, rect.bottom);
        let end = boundary(None, rect, -381);
        assert_eq!((end.slot, end.edge.left), (None, rect.left));
    }

    #[test]
    fn threshold_insertion_and_cancellation_use_the_original_strip() {
        let mut drag = TabDrag {
            id: TAB + 1,
            start: pt(-200, -50),
            offset: 6,
            threshold: (6, 7),
            slots: (0..3)
                .map(|i| RECT {
                    left: -350 + i * 100,
                    top: -70,
                    right: -250 + i * 100,
                    bottom: -30,
                })
                .collect(),
            moved: false,
            ghost: None,
            peer: None,
        };
        assert_eq!(drag.aim(pt(-195, -44)), None);
        assert!(!drag.moved);
        assert_eq!(drag.aim(pt(-194, -50)), None);
        assert!(drag.moved);
        assert_eq!(drag.source(), 7);
        assert_eq!(drag.aim(pt(-300, -50)), None);
        assert_eq!(drag.aim(pt(-301, -50)), Some((6, TAB)));
        assert_eq!(drag.aim(pt(-100, -50)), Some((8, TAB_X + 2)));
        assert_eq!(drag.aim(pt(-100, -30)), None);
        assert_eq!(drag.aim(pt(-50, -50)), None);
        assert_eq!(drag.aim(pt(-200, -50)), None);
        assert!(drag.moved);
    }
}
