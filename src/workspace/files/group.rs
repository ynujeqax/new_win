//! Multiple selection is local to one visible directory, including its
//! shallow filter. No command here opens entries or starts a folder read.
use super::*;
use new_win::files::Entry;

impl Files {
    fn can_select_rows(&self, id: u16) -> bool {
        id == self.list()
            && self.preview.is_none()
            && self.pane().ready()
            && self.pane().view.multiple()
            && !self.filter_pending
    }

    pub(super) fn select_all_rows(&mut self, win: &Window, id: u16) {
        if self.can_select_rows(id) {
            Selection::select_all(win.child(id));
            self.select(win, id);
        }
    }

    /// Everything that is not selected now, for "all but these".
    pub(super) fn invert_rows(&mut self, win: &Window, id: u16) {
        if !self.can_select_rows(id) {
            return;
        }
        let now = Selection::read(win.child(id));
        let mut chosen = now.rows.into_iter().peekable();
        let all = 0..self.pane().view.len();
        let rows = all.filter(|row| chosen.next_if_eq(row).is_none()).collect();
        self.choose_rows(win, Selection { rows, ..now }, String::new());
    }

    fn choose_rows(&mut self, win: &Window, chosen: Selection, message: String) {
        let id = self.list();
        let pane = self.pane_mut();
        let moved = chosen.focus != pane.selection.focus;
        pane.set_selection(chosen);
        pane.message = message;
        pane.render_selection(win, id, moved);
        self.stop_size(win);
        self.panel.reset();
        self.schedule_size(win);
        self.detail(win);
    }

    /// Selects what the next pane does not have in the same state. Then one key
    /// copies it there, and both folders are the same.
    pub(super) fn select_different(&mut self, win: &Window) {
        self.finish_filter(win);
        // Files of subfolders have their names only there.
        let across = self.across().filter(|_| !self.pane().depth.active());
        let Some((number, folder)) = across else {
            return;
        };
        let same = |pane: &&Pane| pane.location.folder() == Some(folder.as_path());
        let there = self.tab().panes.iter().find(same);
        let there = there.map(|pane| pane.location.listing.clone());
        let (Some(there), true) = (there, self.pane().view.multiple()) else {
            return;
        };
        let pane = self.pane();
        let known: std::collections::HashMap<_, _> =
            there.entries.iter().map(|e| (e.key(), e)).collect();
        let different = |row: &usize| {
            let own = pane.view.entry(*row);
            own.is_some_and(|own| known.get(own.key()).is_none_or(|e| own.differs(e)))
        };
        let rows: Vec<_> = (0..pane.view.len()).filter(different).collect();
        let twice = |own: &Entry| own.folder && known.get(own.key()).is_some_and(|e| e.folder);
        let folders = (0..pane.view.len()).any(|row| pane.view.entry(row).is_some_and(twice));
        let focus = rows.first().copied();
        let nothing = win.tr(
            "Nothing here differs from pane",
            "Тут немає нічого відмінного від панелі",
        );
        let mut said = Vec::new();
        if rows.is_empty() {
            said.push(format!("{nothing} {number}."));
        }
        if folders {
            let unknown = win.tr(
                "Folders with the same name were not compared inside.",
                "Вміст однойменних папок не порівнювався.",
            );
            said.push(unknown.into());
        }
        let chosen = Selection {
            rows,
            focus,
            mark: focus,
        };
        self.choose_rows(win, chosen, said.join(" "));
    }

    pub(super) fn group_matches(&self, win: &Window) -> bool {
        let p = self.pane();
        p.ready()
            && p.grouped()
            && !self.filter_pending
            && Selection::read(win.child(self.list())).rows == p.selection.rows
    }
}

impl Pane {
    pub(super) fn group_lines(&self, win: &Window, sum: GroupSummary) -> [String; 6] {
        let total = self.selection.rows.len();
        let folders = sum.folders;
        let files = total - folders;
        let mut lines: [String; 6] = Default::default();
        lines[0] = win.tr("Selected", "Вибрано").into();
        if files > 0 && folders > 0 {
            lines[0] = format!("{} · {total}", lines[0]);
        }
        let count =
            |n: usize, en, uk| (n > 0).then(|| format!("{n} {}", win.noun(n as u64, en, uk)));
        let counts = [
            count(files, ["file", "files"], ["файл", "файли", "файлів"]),
            count(folders, ["folder", "folders"], ["папка", "папки", "папок"]),
        ];
        lines[1] = counts.into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let amount = u64::try_from(sum.bytes)
            .map(|n| bytes(n, win.uk()))
            .unwrap_or_else(|_| format!("{} B", sum.bytes));
        lines[2] = if sum.known == 0 {
            win.tr("Size unknown", "Розмір невідомий").into()
        } else if sum.known == total {
            format!("{} · {amount}", win.tr("Total", "Разом"))
        } else {
            format!("{} · {amount}", win.tr("Known size", "Відомий розмір"))
        };
        if sum.known < total {
            lines[3] = format!(
                "{} {} {} {total}",
                win.tr("Known for", "Відомо для"),
                sum.known,
                win.tr("of", "із")
            );
        }
        let kind = if sum.mixed {
            win.tr("Mixed", "Різні").to_owned()
        } else {
            self.view
                .entry(self.selection.rows[0])
                .map(|e| view::entry_type(win, e))
                .unwrap_or_default()
        };
        let type_line = format!("{} · {kind}", win.tr("Type", "Тип"));
        lines[if sum.known == total { 3 } else { 4 }] = type_line;
        if sum.known > 0 && sum.bytes >= 1024 {
            let n = u64::try_from(sum.bytes).unwrap_or(u64::MAX);
            let unit = win.noun(n, ["byte", "bytes"], ["байт", "байти", "байтів"]);
            lines[5] = format!("{} {unit}", sum.bytes);
        }
        lines
    }
}
