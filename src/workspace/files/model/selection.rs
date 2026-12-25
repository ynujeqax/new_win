//! Selections use display indices while a listing is alive and exact
//! native names across refreshes, history and tab transfers.
use super::*;
use std::collections::HashSet;

impl Pane {
    pub(in super::super) fn selected(&self) -> Option<usize> {
        self.selection.one()
    }

    pub(in super::super) fn select_one(&mut self, row: Option<usize>) {
        self.set_selection(Selection::single(row));
    }

    pub(in super::super) fn set_selection(&mut self, selection: Selection) {
        self.summary.take();
        self.selection = selection;
    }

    pub(in super::super) fn grouped(&self) -> bool {
        self.selection.rows.len() > 1
    }

    /// The listing and already measured exact folder sizes are the sole
    /// inputs. Changing layout or language must not rescan the selection.
    pub(in super::super) fn group_summary(&self) -> Option<GroupSummary> {
        if !self.grouped() {
            return None;
        }
        Some(*self.summary.get_or_init(|| {
            let mut sum = GroupSummary::default();
            let mut first = None;
            let indices = self.view.indices.borrow();
            let sizes = self.view.sizes.borrow();
            for &row in &self.selection.rows {
                let Some(&index) = indices.get(row) else {
                    continue;
                };
                let e = &self.view.entries.entries[index];
                let kind = (e.folder, e.link, e.extension());
                sum.mixed |= *first.get_or_insert(kind) != kind;
                sum.folders += usize::from(e.folder);
                if let Some(n) = e
                    .size
                    .or_else(|| sizes.get(&index).and_then(Measurement::exact))
                {
                    sum.known += 1;
                    sum.bytes += u128::from(n);
                }
            }
            sum
        }))
    }

    pub(super) fn row_position(&self) -> RowPosition {
        let name = |n| self.view.entry(n).and_then(Entry::known_as).cloned();
        let group = (self.grouped() && self.view.multiple()).then(|| {
            Arc::new(RowGroup {
                names: self
                    .selection
                    .rows
                    .iter()
                    .copied()
                    .filter_map(name)
                    .collect(),
                focus: self.selection.focus.and_then(name),
                mark: self.selection.mark.and_then(name),
            })
        });
        RowPosition {
            selected: self.entry().and_then(Entry::known_as).cloned(),
            group,
            first: name(self.top),
            offset: self.top,
            home_focus: self
                .selected()
                .and_then(|n| self.view.links.get(n))
                .map(|row| row.target.focus_key()),
        }
    }

    /// Sorting and filtering keep the same immutable source. Avoid cloning
    /// and hashing names and keep a detached Ctrl+arrow focus independent.
    pub(super) fn remap_selection(&self, indices: &[usize]) -> Selection {
        let old = self.view.indices.borrow();
        let locate = |n| {
            old.get(n)
                .and_then(|source| indices.iter().position(|i| i == source))
        };
        let single = self.selected();
        if !self.grouped() && self.selection.focus == single && self.selection.mark == single {
            return Selection::single(single.and_then(locate));
        }
        let focus = self.selection.focus.and_then(locate);
        let mark = self.selection.mark.and_then(locate);
        if !self.grouped() {
            let row = single.and_then(locate);
            return anchored(row.into_iter().collect(), focus, mark);
        }
        let mut included = vec![false; self.view.entries.entries.len()];
        for &n in &self.selection.rows {
            if let Some(&i) = old.get(n) {
                included[i] = true;
            }
        }
        let rows = indices
            .iter()
            .enumerate()
            .filter_map(|(n, &i)| included[i].then_some(n))
            .collect();
        anchored(rows, focus, mark)
    }
}

pub(super) fn restore_group(
    indices: &[usize],
    entries: &Listing,
    group: &RowGroup,
    find: impl Fn(&OsString) -> Option<usize>,
) -> Selection {
    let names: HashSet<_> = group.names.iter().collect();
    let chosen = |e: &Entry| e.known_as().is_some_and(|name| names.contains(name));
    let rows = indices
        .iter()
        .enumerate()
        .filter_map(|(n, &i)| chosen(&entries.entries[i]).then_some(n))
        .collect();
    anchored(
        rows,
        group.focus.as_ref().and_then(&find),
        group.mark.as_ref().and_then(find),
    )
}

fn anchored(rows: Vec<usize>, focus: Option<usize>, mark: Option<usize>) -> Selection {
    let focus = focus.or_else(|| rows.first().copied());
    Selection {
        rows,
        focus,
        mark: mark.or(focus),
    }
}
