//! A press in a gap belongs to the gallery, not to the nearest native icon.
//! Keep the real selection unchanged until release, so interruption only
//! removes the preview. Capture is owned by the parent, as for tab drags.
use super::*;
use controls::gallery::{Band, Grid, preview};
use std::rc::Weak;
use windows::Win32::{
    Foundation::{POINT, RECT},
    System::SystemServices::MK_LBUTTON,
    UI::{Controls::LVM_SCROLL, WindowsAndMessaging::*},
};

pub(in crate::workspace::files) struct Marquee {
    id: u16,
    order: Weak<Vec<usize>>,
    grid: Grid,
    mode: Mode,
    start: POINT,
    origin: POINT,
    right: i32,
    threshold: (u32, u32),
    last: POINT,
    scrolling: i32,
    moved: bool,
}

impl Marquee {
    pub(super) fn start(
        files: &Files,
        win: &Window,
        pt: POINT,
        grid: Grid,
        slots: Slots,
        mode: Mode,
    ) -> Option<Self> {
        // The compact sidebar is above the list, but capture routes moves
        // across it to the parent. Keep the band on the exposed side.
        let mut right = slots.client.right;
        if files.side_panel(win).is_some_and(|side| side.overlay) {
            let mut panel = RECT::default();
            unsafe { GetWindowRect(win.child(DETAIL_BACKING), &mut panel).ok()? };
            let mut edge = POINT {
                x: panel.left,
                y: panel.top,
            };
            if !unsafe { ScreenToClient(win.child(files.list()), &mut edge) }.as_bool() {
                return None;
            }
            right = right.min(edge.x);
            if pt.x >= right {
                return None;
            }
        }
        unsafe {
            SetCapture(win.handle);
            if GetCapture() != win.handle {
                return None;
            }
        }
        Some(Self {
            id: files.list(),
            order: files.pane().view.row_order(),
            grid,
            mode,
            start: pt,
            origin: slots.origin(),
            right,
            threshold: drag::threshold(win),
            last: pt,
            scrolling: 0,
            moved: false,
        })
    }

    fn current(&self, files: &Files, win: &Window) -> bool {
        let p = files.pane();
        files.list() == self.id
            && files.preview.is_none()
            && p.ready()
            && self.order.ptr_eq(&p.view.row_order())
            && !files.filter_pending
            && files.handoff.is_none()
            && files.arrival.is_none()
            && win.tab_stop(self.id)
            && grid(win.child(self.id)) == Some(self.grid)
            && unsafe { GetCapture() } == win.handle
    }

    fn start_point(&self, slots: Slots) -> POINT {
        let origin = slots.origin();
        POINT {
            x: self.start.x + (origin.x - self.origin.x),
            y: self.start.y + (origin.y - self.origin.y),
        }
    }

    fn end_point(&self, slots: Slots) -> POINT {
        POINT {
            x: self.last.x.clamp(0, self.right.min(slots.client.right) - 1),
            y: self.last.y.clamp(0, slots.client.bottom - 1),
        }
    }

    fn band(&self, slots: Slots) -> Band {
        Band::between(self.start_point(slots), self.end_point(slots), self.mode)
    }

    fn selection(&self, old: &Selection, slots: Slots) -> Option<Selection> {
        if !self.moved {
            return (self.mode == Mode::Replace).then(Selection::default);
        }
        let band = self.band(slots);
        let end = self.end_point(slots);
        let mut hits = slots.items(band).peekable();
        if hits.peek().is_none() && self.mode != Mode::Replace {
            return None;
        }
        // Sorted indices run in a fixed direction even on an upward drag.
        let target = slots.hit(end).or_else(|| {
            if end.y < self.start_point(slots).y {
                hits.peek().copied()
            } else {
                None
            }
        });
        let mut selection = combine(old, hits, self.mode);
        if let Some(row) = target {
            selection.focus = Some(row);
            if self.mode != Mode::Add || old.mark.is_none() {
                selection.mark = Some(row);
            }
        }
        Some(selection)
    }

    fn follow(&mut self, win: &Window, slots: Slots) {
        if !self.moved {
            return;
        }
        let step = if self.last.y < 0 {
            -1
        } else if self.last.y >= slots.client.bottom {
            1
        } else {
            0
        };
        if self.scrolling != step {
            self.scrolling = step;
            if step == 0 {
                win.stop_timer(MARQUEE_TIMER);
            } else {
                win.timer(MARQUEE_TIMER, 40);
            }
        }
        if preview(self.id, Some(self.band(slots))) {
            win.repaint(self.id);
        }
    }
}

// Both inputs are sorted and unique. Merge only the prior selection and
// actual hits, never enumerate an entire directory just for a small box.
pub(super) fn combine(
    old: &Selection,
    hits: impl IntoIterator<Item = usize>,
    mode: Mode,
) -> Selection {
    let mut keep = if mode == Mode::Replace {
        &[][..]
    } else {
        old.rows.as_slice()
    };
    let mut rows = Vec::new();
    let mut focus = None;
    for hit in hits {
        focus = Some(hit);
        while let Some((&first, tail)) = keep.split_first()
            && first < hit
        {
            rows.push(first);
            keep = tail;
        }
        if keep.first() == Some(&hit) {
            keep = &keep[1..];
            if mode == Mode::Toggle {
                continue;
            }
        }
        rows.push(hit);
    }
    if focus.is_none() && mode != Mode::Replace {
        return old.clone();
    }
    rows.extend_from_slice(keep);
    let mark = if mode == Mode::Add {
        old.mark.or(focus)
    } else {
        focus
    };
    Selection { rows, focus, mark }
}

impl Files {
    pub(in crate::workspace::files) fn cancel_marquee(&mut self, win: &Window) {
        let Some(d) = self.marquee.take() else { return };
        win.stop_timer(MARQUEE_TIMER);
        if preview(d.id, None) {
            win.repaint(d.id);
        }
        unsafe {
            if GetCapture() == win.handle {
                let _ = ReleaseCapture();
            }
        }
    }

    pub(in crate::workspace::files) fn scroll_marquee(&mut self, win: &Window) {
        let Some(d) = self.marquee.as_ref() else {
            return;
        };
        if !d.current(self, win) {
            self.cancel_marquee(win);
            return;
        }
        if d.scrolling == 0 || !d.moved {
            return;
        }
        let list = win.child(d.id);
        controls::send(list, LVM_SCROLL, 0, (d.scrolling * win.px(24)) as isize);
        if let Some(slots) = Slots::read(list, d.grid) {
            if preview(d.id, Some(d.band(slots))) {
                win.repaint(d.id);
            }
        } else {
            self.cancel_marquee(win);
        }
    }

    pub(in crate::workspace::files) fn marquee_pointer(&mut self, win: &Window, msg: &MSG) {
        let Some(d) = self.marquee.as_ref() else {
            return;
        };
        if !d.current(self, win)
            || (msg.message == WM_MOUSEMOVE && msg.wParam.0 & MK_LBUTTON.0 as usize == 0)
            || matches!(
                msg.message,
                WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK
            )
        {
            self.cancel_marquee(win);
            return;
        }
        if !matches!(msg.message, WM_MOUSEMOVE | WM_LBUTTONUP) {
            return;
        }
        let list = win.child(d.id);
        let Some(slots) = Slots::read(list, d.grid) else {
            self.cancel_marquee(win);
            return;
        };
        let mut pt = msg.pt;
        if !unsafe { ScreenToClient(list, &mut pt) }.as_bool() {
            self.cancel_marquee(win);
            return;
        }
        let d = self.marquee.as_mut().unwrap();
        d.last = pt;
        d.moved |=
            d.start.x.abs_diff(pt.x) >= d.threshold.0 || d.start.y.abs_diff(pt.y) >= d.threshold.1;
        if msg.message == WM_MOUSEMOVE {
            d.follow(win, slots);
            return;
        }
        let grid = d.grid;
        let old = &self.tabs[self.active].pane().selection;
        let selection = d.selection(old, slots);
        self.cancel_marquee(win);
        let Some(selection) = selection else {
            return;
        };
        self.set_gallery_selection(win, selection, false);
        // Dense selection restoration can temporarily shrink a virtual list.
        if let Some(now) = Slots::read(list, grid) {
            let dy = now.origin().y - slots.origin().y;
            if dy != 0 {
                controls::send(list, LVM_SCROLL, 0, dy as isize);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_combinations_of_existing_and_new_items_keep_sorted_unique_rows() {
        let members = |mask: u32| {
            (0..7)
                .filter(|n| (1_u32 << n) & mask != 0)
                .collect::<Vec<usize>>()
        };
        for a in 0..128 {
            let old = Selection {
                rows: members(a),
                focus: Some(2),
                mark: Some(4),
            };
            for b in 0..128 {
                for (mode, bits) in [
                    (Mode::Replace, b),
                    (Mode::Add, a | b),
                    (Mode::Toggle, a ^ b),
                ] {
                    let next = combine(&old, members(b), mode);
                    assert_eq!(next.rows, members(bits));
                    if b == 0 && mode != Mode::Replace {
                        assert_eq!(next, old);
                    }
                    if mode == Mode::Add {
                        assert_eq!(next.mark, old.mark);
                    }
                }
            }
        }
    }
}
