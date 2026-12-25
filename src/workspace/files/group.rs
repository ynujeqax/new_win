//! Multiple selection is local to one visible directory, including its
//! shallow filter. No command here opens entries or starts a folder read.
use super::*;

impl Files {
    pub(super) fn select_all_rows(&mut self, win: &Window, id: u16) {
        if id != self.list()
            || self.preview.is_some()
            || !self.pane().ready()
            || !self.pane().view.multiple()
            || self.filter_pending
        {
            return;
        }
        Selection::select_all(win.child(id));
        self.select(win, id);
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
        lines[0] = format!("{} · {total}", win.tr("Selected", "Вибрано"));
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
