//! The keyboard focus, Shift origin and selected rows are independent.
use super::*;
use std::time::{Duration, Instant};

// Large, scattered selections can require thousands of single-item Windows
// messages. Paint the final result immediately and finish the native state
// between messages, before the next interaction with that same list.
pub(super) struct Batch {
    pub(super) hwnd: HWND,
    rows: Vec<usize>,
    prefix: usize,
    changes: Vec<usize>,
}

pub(super) fn paint_selected(hwnd: HWND, row: usize, state: u32) -> bool {
    STATE.with_borrow(|s| {
        s.batches
            .iter()
            .find(|b| b.hwnd == hwnd)
            .map_or(state & LVIS_SELECTED.0 != 0, |b| {
                b.rows.binary_search(&row).is_ok()
            })
    })
}

pub(crate) fn selection_busy() -> bool {
    STATE.with_borrow(|s| !s.batches.is_empty())
}

pub(crate) fn advance_selection() {
    if let Some(hwnd) = STATE.with_borrow(|s| s.batches.front().map(|b| b.hwnd)) {
        advance(hwnd, Some(Instant::now() + Duration::from_millis(4)));
    }
}

pub(crate) fn finish_selection(hwnd: HWND) {
    if Selection::pending(hwnd) {
        advance(hwnd, None);
    }
}

fn advance(hwnd: HWND, deadline: Option<Instant>) {
    // Native messages can re-enter the parent synchronously.
    let Some(mut batch) = STATE.with_borrow_mut(|s| {
        let i = s.batches.iter().position(|b| b.hwnd == hwnd)?;
        let batch = s.batches.remove(i)?;
        s.syncing = true;
        Some(batch)
    }) else {
        return;
    };
    while let Some(row) = batch.changes.pop() {
        state(hwnd, row, LVIS_SELECTED, row >= batch.prefix);
        if batch.changes.len().is_multiple_of(16)
            && deadline.is_some_and(|end| Instant::now() >= end)
        {
            break;
        }
    }
    STATE.with_borrow_mut(|s| {
        s.syncing = false;
        if !batch.changes.is_empty() {
            s.batches.push_back(batch);
        }
    });
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// Sorted, unique native row indices.
    pub rows: Vec<usize>,
    pub focus: Option<usize>,
    pub mark: Option<usize>,
}

pub(super) fn next(hwnd: HWND, after: usize, flags: u32) -> Option<usize> {
    usize::try_from(send(hwnd, LVM_GETNEXTITEM, after, flags as isize)).ok()
}

/// An operation on one object must never fall back to the first of many.
pub fn selected(hwnd: HWND) -> Option<usize> {
    if Selection::pending(hwnd) || send(hwnd, LVM_GETSELECTEDCOUNT, 0, 0) != 1 {
        return None;
    }
    next(hwnd, usize::MAX, LVNI_SELECTED)
}

fn state(hwnd: HWND, index: usize, mask: LIST_VIEW_ITEM_STATE_FLAGS, on: bool) {
    let item = LVITEMW {
        stateMask: mask,
        state: if on { mask } else { Default::default() },
        ..Default::default()
    };
    send(
        hwnd,
        LVM_SETITEMSTATE,
        index,
        std::ptr::from_ref(&item) as isize,
    );
}

impl Selection {
    pub fn pending(hwnd: HWND) -> bool {
        STATE.with_borrow(|s| s.batches.iter().any(|b| b.hwnd == hwnd))
    }

    pub fn single(row: Option<usize>) -> Self {
        Self {
            rows: row.into_iter().collect(),
            focus: row,
            mark: row,
        }
    }

    pub fn one(&self) -> Option<usize> {
        match self.rows.as_slice() {
            [row] => Some(*row),
            _ => None,
        }
    }

    /// A keyboard context menu follows focus even after Ctrl+Arrow has
    /// moved it outside the selection. Neither query needs all selected rows.
    pub fn context_row(hwnd: HWND) -> Option<usize> {
        finish_selection(hwnd);
        next(hwnd, usize::MAX, LVNI_FOCUSED).or_else(|| next(hwnd, usize::MAX, LVNI_SELECTED))
    }

    pub fn contains(hwnd: HWND, row: usize) -> bool {
        finish_selection(hwnd);
        send(hwnd, LVM_GETITEMSTATE, row, LVIS_SELECTED.0 as isize) != 0
    }

    pub fn read(hwnd: HWND) -> Self {
        finish_selection(hwnd);
        let count = send(hwnd, LVM_GETSELECTEDCOUNT, 0, 0).max(0) as usize;
        let total = send(hwnd, LVM_GETITEMCOUNT, 0, 0).max(0) as usize;
        let focus = next(hwnd, usize::MAX, LVNI_FOCUSED).filter(|&i| i < total);
        if count > total {
            return Self::default();
        }
        let rows = if count == total {
            (0..total).collect()
        } else if count == 0 {
            Vec::new()
        } else if count + 1 == total
            && let Some(gap) = focus
            && send(hwnd, LVM_GETITEMSTATE, gap, LVIS_SELECTED.0 as isize) == 0
        {
            // Ctrl+A followed by one Ctrl+click leaves focus on the gap.
            (0..gap).chain(gap + 1..total).collect()
        } else {
            let Some(first) = next(hwnd, usize::MAX, LVNI_SELECTED) else {
                return Self::default();
            };
            // If no selected row lies beyond this interval, the native
            // count proves there is no hole in it. Common for Shift+click.
            let end = first + count;
            if end > total {
                return Self::default();
            }
            if count == 1 || end == total || next(hwnd, end - 1, LVNI_SELECTED).is_none() {
                (first..end).collect()
            } else {
                let mut rows = Vec::with_capacity(count);
                rows.push(first);
                let mut after = first;
                for _ in 1..count {
                    let Some(n) = next(hwnd, after, LVNI_SELECTED) else {
                        return Self::default();
                    };
                    rows.push(n);
                    after = n;
                }
                rows
            }
        };
        Self {
            rows,
            focus,
            mark: usize::try_from(send(hwnd, LVM_GETSELECTIONMARK, 0, 0))
                .ok()
                .filter(|&i| i < total),
        }
    }

    pub fn select_all(hwnd: HWND) {
        STATE.with_borrow_mut(|s| {
            s.batches.retain(|b| b.hwnd != hwnd);
        });
        if send(hwnd, LVM_GETITEMCOUNT, 0, 0) > 0 {
            if next(hwnd, usize::MAX, LVNI_FOCUSED).is_none() {
                state(hwnd, 0, LVIS_FOCUSED, true);
                send(hwnd, LVM_SETSELECTIONMARK, 0, 0);
            }
            state(hwnd, usize::MAX, LVIS_SELECTED, true);
        }
    }

    /// The same rows in a list that is read again every second. Only what is
    /// different changes, so a screen reader stays silent about the rest.
    pub(super) fn follow(&self, hwnd: HWND, count: usize) {
        allow_several(hwnd, true);
        let old = Self::read(hwnd).rows;
        let wanted = |row: &usize| self.rows.binary_search(row).is_ok();
        for &row in old.iter().filter(|row| **row >= count || !wanted(row)) {
            state(hwnd, row, LVIS_SELECTED, false);
        }
        // With the same count Windows would still draw the last row again.
        if send(hwnd, LVM_GETITEMCOUNT, 0, 0) as usize != count {
            send(hwnd, LVM_SETITEMCOUNT, count, LVSICF_NOSCROLL as isize);
        }
        for &row in self.rows.iter().filter(|row| **row < count) {
            if old.binary_search(&row).is_err() {
                state(hwnd, row, LVIS_SELECTED, true);
            }
        }
    }

    pub(super) fn restore(&self, hwnd: HWND, count: usize, multiple: bool) {
        // Pane controls are reused for folders, collection pages and search.
        // Drop old selections before changing style or shrinking the list.
        let old_count = send(hwnd, LVM_GETSELECTEDCOUNT, 0, 0);
        let same = match old_count {
            0 => self.rows.is_empty(),
            1 => self
                .one()
                .is_some_and(|i| i < count && Some(i) == next(hwnd, usize::MAX, LVNI_SELECTED)),
            _ => false,
        };
        if !same && old_count > 0 {
            state(hwnd, usize::MAX, LVIS_SELECTED, false);
        }
        allow_several(hwnd, multiple);
        if same || self.rows.is_empty() || (!multiple && self.rows.len() > 1) {
            // With the same count Windows would still draw the last row again.
            let same = send(hwnd, LVM_GETITEMCOUNT, 0, 0) as usize == count;
            if !same || super::gallery::grid(hwnd).is_some() {
                send(hwnd, LVM_SETITEMCOUNT, count, LVSICF_NOSCROLL as isize);
            }
        } else {
            self.restore_rows(hwnd, count, multiple);
        }
    }

    /// The row with the focus and the one where Shift begins.
    pub(super) fn lead(&self, hwnd: HWND, count: usize, reveal: bool) {
        let focus = self.focus.filter(|&n| n < count);
        let old_focus = next(hwnd, usize::MAX, LVNI_FOCUSED);
        if focus != old_focus {
            if let Some(n) = focus {
                state(hwnd, n, LVIS_FOCUSED, true);
            } else if let Some(n) = old_focus {
                state(hwnd, n, LVIS_FOCUSED, false);
            }
        }
        let mark = self.mark.filter(|&n| n < count);
        send(
            hwnd,
            LVM_SETSELECTIONMARK,
            0,
            mark.map_or(-1, |n| n as isize),
        );
        if reveal && count > 0 {
            send(hwnd, LVM_ENSUREVISIBLE, focus.unwrap_or(0), 0);
        }
    }

    fn restore_rows(&self, hwnd: HWND, count: usize, multiple: bool) {
        let in_range = self.rows.partition_point(|&row| row < count);
        let rows = &self.rows[..in_range];
        let mut prefix = if multiple { dense_prefix(rows) } else { 0 };
        // Grow the virtual list in two batches. Windows can select the
        // entire first batch in one message. Appended rows start unselected.
        if prefix != 0 {
            send(hwnd, LVM_SETITEMCOUNT, prefix, LVSICF_NOSCROLL as isize);
            state(hwnd, usize::MAX, LVIS_SELECTED, true);
        }
        if prefix == 0 || prefix < count {
            send(hwnd, LVM_SETITEMCOUNT, count, LVSICF_NOSCROLL as isize);
        }
        if prefix != 0 && send(hwnd, LVM_GETSELECTEDCOUNT, 0, 0) != prefix as isize {
            state(hwnd, usize::MAX, LVIS_SELECTED, false);
            prefix = 0;
        }
        let inside = rows.partition_point(|&i| i < prefix);
        let edits = (prefix - inside) + (rows.len() - inside);
        let mut changes = Vec::with_capacity(edits);
        if inside != prefix {
            let mut start = 0;
            for &end in &rows[..inside] {
                changes.extend(start..end);
                start = end + 1;
            }
        }
        changes.extend_from_slice(&rows[inside..]);
        if edits > 256 {
            let batch = Batch {
                hwnd,
                rows: rows.to_vec(),
                prefix,
                changes,
            };
            STATE.with_borrow_mut(|s| {
                s.batches.push_back(batch);
            });
        } else {
            for row in changes {
                state(hwnd, row, LVIS_SELECTED, row >= prefix);
            }
        }
    }
}

fn allow_several(hwnd: HWND, several: bool) {
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
    if (style & LVS_SINGLESEL == 0) != several {
        unsafe {
            SetWindowLongW(hwnd, GWL_STYLE, (style ^ LVS_SINGLESEL) as i32);
        }
    }
}

// Preselecting p rows with k hits saves k individual selections but costs
// p-k deselections. The best boundary always follows a selected row.
fn dense_prefix(rows: &[usize]) -> usize {
    let mut best = 0;
    let mut saving = 2;
    for (i, &row) in rows.iter().enumerate() {
        let hit = i + 1;
        let gaps = row + 1 - hit;
        if hit > saving + gaps {
            saving = hit - gaps;
            best = row + 1;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::window::Window;
    use new_win::native::tasks::Surface;

    struct Virtual(usize);
    impl Rows for Virtual {
        fn len(&self) -> usize {
            self.0
        }
        fn multiple(&self) -> bool {
            true
        }
        fn value(&self, n: usize, _: usize) -> String {
            n.to_string()
        }
    }

    #[test]
    #[ignore = "native window message loop on a separate test desktop"]
    fn live_selection_batches_keep_the_window_dispatching() -> windows::core::Result<()> {
        use crate::workspace::window::Screen;
        const LIST: u16 = 123;
        const PROBE: usize = 91;
        const POLL: usize = 92;
        const LIMIT: usize = 93;
        struct Monitor(bool);
        impl Screen for Monitor {
            fn event(&mut self, win: &Window, event: Event) -> windows::core::Result<()> {
                match event {
                    Event::Timer(PROBE) => {
                        self.0 = true;
                        assert!(Selection::pending(win.child(LIST)));
                        assert_eq!(selected(win.child(LIST)), None);
                    }
                    Event::Timer(POLL) if !selection_busy() => {
                        assert!(self.0);
                        win.close();
                    }
                    Event::Timer(LIMIT) => panic!("selection restoration timed out"),
                    _ => {}
                }
                Ok(())
            }
        }
        let win = Window::isolated(Surface::Files)?;
        win.resize_hidden(900, 640)?;
        win.list(LIST, &[("Name", "Назва")], &[])?;
        win.place(LIST, 12, 110, 650, 405);
        let hwnd = win.child(LIST);
        let sel = Selection {
            rows: (0..12_000).step_by(2).collect(),
            focus: Some(6),
            mark: Some(0),
        };
        table(hwnd, LIST, Rc::new(Virtual(12_000)), &sel, true);
        unsafe { PostMessageW(Some(win.handle), WM_TIMER, WPARAM(PROBE), LPARAM(0))? };
        assert!(win.try_timer(POLL, 25) && win.try_timer(LIMIT, 10_000));
        win.pump(&mut Monitor(false), LIST)?;
        win.stop_timer(POLL);
        win.stop_timer(LIMIT);
        assert!(!selection_busy());
        assert_eq!(Selection::read(hwnd), sel);
        Ok(())
    }

    #[test]
    fn virtual_ranges_and_gaps_round_trip_without_changing_the_next_list()
    -> windows::core::Result<()> {
        let win = Window::isolated(Surface::Files)?;
        win.list(123, &[("Name", "Назва")], &[])?;
        let hwnd = win.child(123);
        let data: Rc<dyn Rows> = Rc::new(Virtual(9));
        for mask in 0usize..512 {
            let sel = Selection {
                rows: (0..9).filter(|&i| (1 << i) & mask != 0).collect(),
                focus: Some(mask % 9),
                mark: Some((mask * 3 + 1) % 9),
            };
            table(hwnd, 123, data.clone(), &sel, false);
            assert_eq!(selected(hwnd), sel.one());
            assert_eq!(Selection::read(hwnd), sel);
            for i in 0..9 {
                assert_eq!(
                    send(hwnd, LVM_GETITEMSTATE, i, LVIS_SELECTED.0 as isize) != 0,
                    mask & (1 << i) != 0
                );
            }
        }
        let one = Rc::new(vec![vec!["a".into()], vec!["b".into()]]);
        win.rows(123, one, Some(0), false);
        assert_eq!(selected(hwnd), Some(0));
        state(hwnd, 1, LVIS_SELECTED, true);
        assert_eq!(selected(hwnd), Some(1));
        table(hwnd, 123, data, &Selection::default(), false);
        assert_eq!(Selection::read(hwnd), Selection::default());
        assert!(win.placed(123).is_none());
        Ok(())
    }

    #[test]
    fn scattered_batches_yield_to_other_panes_and_never_transfer_to_a_new_list()
    -> windows::core::Result<()> {
        let win = Window::isolated(Surface::Files)?;
        let data: Rc<dyn Rows> = Rc::new(Virtual(20_000));
        let sel = Selection {
            rows: (0..20_000).step_by(2).collect(),
            focus: Some(12),
            mark: Some(6),
        };
        for id in [120, 121] {
            win.list(id, &[("Name", "Назва")], &[])?;
            table(win.child(id), id, data.clone(), &sel, false);
            assert!(Selection::pending(win.child(id)));
            assert_eq!(win.selection(id), None);
            assert!(paint_selected(win.child(id), 12, 0));
            assert!(!paint_selected(win.child(id), 11, LVIS_SELECTED.0));
        }
        advance(win.child(120), Some(Instant::now()));
        assert_eq!(
            STATE.with_borrow(|s| s.batches.front().unwrap().hwnd),
            win.child(121)
        );
        win.rows(120, Rc::new(vec![vec!["page".into()]]), Some(0), false);
        assert_eq!(win.selection(120), Some(0));
        assert!(!Selection::pending(win.child(120)));
        Selection::select_all(win.child(121));
        assert_eq!(send(win.child(121), LVM_GETSELECTEDCOUNT, 0, 0), 20_000);
        assert!(!selection_busy());
        table(win.child(121), 121, data, &sel, false);
        let _ = win.take_events();
        while selection_busy() {
            advance_selection();
        }
        assert!(
            win.take_events()
                .into_iter()
                .all(|e| !matches!(e, Event::Selection(_)))
        );
        assert_eq!(send(win.child(121), LVM_GETSELECTEDCOUNT, 0, 0), 10_000);
        assert_eq!(Selection::read(win.child(121)), sel);
        assert_eq!(win.selection(120), Some(0));
        Ok(())
    }

    #[test]
    fn large_select_all_can_keep_a_gap_and_both_anchors() -> windows::core::Result<()> {
        let win = Window::isolated(Surface::Files)?;
        win.list(123, &[("Name", "Назва")], &[])?;
        let hwnd = win.child(123);
        let data: Rc<dyn Rows> = Rc::new(Virtual(100_000));
        table(hwnd, 123, data.clone(), &Selection::default(), false);
        Selection::select_all(hwnd);
        assert_eq!(Selection::read(hwnd).rows.len(), 100_000);
        let mut sel = Selection {
            rows: (0..75_000).collect(),
            focus: Some(86_104),
            mark: Some(14),
        };
        sel.rows.remove(15);
        table(hwnd, 123, data.clone(), &sel, false);
        assert_eq!(Selection::read(hwnd), sel);
        sel.rows.truncate(15);
        table(hwnd, 123, data, &sel, false);
        assert_eq!(Selection::read(hwnd), sel);
        Ok(())
    }
}
