//! Coalesce edits in the active header. Resolve pending text before
//! dispatching a row action so a rebuilt list cannot redirect the command.
use super::*;
use crate::workspace::{controls, window::Menu};

const NESTED: u16 = KindFilter::OPTIONS.len() as u16 + 1;
const INSIDE: u16 = NESTED + 1;
const SAME: u16 = INSIDE + 1;

impl Files {
    pub(super) fn kind_label(win: &Window, kind: KindFilter) -> &'static str {
        match kind {
            KindFilter::All => win.tr("All types", "Усі типи"),
            KindFilter::Folders => win.tr("Folders", "Папки"),
            KindFilter::Files => win.tr("Files", "Файли"),
            KindFilter::Images => win.tr("Images", "Зображення"),
            KindFilter::Documents => win.tr("Documents", "Документи"),
            KindFilter::Audio => win.tr("Audio", "Аудіо"),
            KindFilter::Video => win.tr("Video", "Відео"),
            KindFilter::Archives => win.tr("Archives", "Архіви"),
        }
    }

    pub(super) fn type_menu(&mut self, win: &Window) -> Result<()> {
        if self.pane().is_page() || self.preview.is_some() {
            return Ok(());
        }
        let chosen = self.type_rows(win).show(win, TYPE_FILTER)?;
        self.type_chosen(win, chosen);
        Ok(())
    }

    pub(super) fn type_rows(&self, win: &Window) -> Menu {
        let mut menu = Menu::default();
        for (id, kind) in (1..).zip(KindFilter::OPTIONS) {
            menu.option(
                id,
                Self::kind_label(win, kind),
                self.pane().kind == kind,
                true,
            );
        }
        menu.separator();
        menu.option(
            NESTED,
            win.tr("Include subfolders", "Разом із підпапками"),
            self.pane().depth.active(),
            self.pane().ready() || self.pane().depth.waiting(),
        );
        menu.option(
            INSIDE,
            win.tr("Search inside files", "Шукати всередині файлів"),
            self.pane().inside.is_some(),
            self.pane().ready(),
        );
        menu.option(
            SAME,
            win.tr("Only files with copies", "Лише однакові файли"),
            self.pane().same.is_some(),
            self.pane().ready(),
        );
        menu
    }

    /// `choice` is a number from the menu of `type_rows`.
    pub(super) fn type_chosen(&mut self, win: &Window, choice: u16) {
        if choice == NESTED {
            self.toggle_search(win);
        } else if choice == INSIDE {
            self.toggle_inside(win);
        } else if choice == SAME {
            self.toggle_same(win);
        } else if let Some(id) = choice.checked_sub(1)
            && let Some(&kind) = KindFilter::OPTIONS.get(usize::from(id))
        {
            self.apply_filter(win, kind);
        }
    }

    pub(super) fn edit_field(&mut self, win: &Window, id: u16) {
        self.end_preview(win);
        if id == ADDRESS {
            self.finish_filter(win);
        }
        let searching = id == FIND;
        if self.pane().searching != searching {
            self.pane_mut().searching = searching;
            if self.tab().panes.len() > 1 {
                self.layout(win);
            }
        }
        win.select_all(id);
    }

    pub(super) fn clear_filter(&mut self, win: &Window) {
        let nested = self.pane().depth.active();
        self.pane_mut().depth = search::Depth::Here;
        self.pane_mut().inside = None;
        let same = self.pane_mut().same.take().is_some();
        win.text(FIND, "");
        self.filter_pending = true;
        self.narrow(win, KindFilter::All, None);
        let id = self.list();
        let pane = self.pane_mut();
        pane.searching = false;
        // Without a filter there was nothing to narrow.
        if same || nested && !Arc::ptr_eq(pane.view.listing(), pane.current_listing()) {
            pane.rebuild();
            pane.render_table(win, id);
        }
        if same || nested || self.tab().panes.len() > 1 {
            self.layout(win);
        }
        win.focus(self.content_focus());
    }

    pub(super) fn capture_filter(
        &mut self,
        win: &Window,
        kind: KindFilter,
        label: Option<labels::Label>,
    ) -> bool {
        if controls::composing(FIND) {
            win.stop_timer(FILTER_TIMER);
            return false;
        }
        let same = kind == self.pane().kind && label == self.pane().label;
        if !std::mem::take(&mut self.filter_pending) && same {
            return false;
        }
        win.stop_timer(FILTER_TIMER);
        let filter = win.value(FIND);
        let single = self.tab().panes.len() == 1;
        let top = if self.cards_visible() {
            self.pane().top
        } else {
            win.first_row(self.list())
        };
        let pane = self.pane_mut();
        if single {
            pane.searching = !filter.is_empty();
        }
        if let Some(read) = &mut pane.pending {
            read.filter_edited = true;
        }
        pane.edit_filter(filter, kind, label, top)
    }

    pub(super) fn finish_filter(&mut self, win: &Window) {
        self.apply_filter(win, self.pane().kind);
    }

    // A command belongs to the row visible at the time of input. Clearing a
    // filter can select a different item at exactly the same numeric index.
    pub(super) fn settle_selection(&mut self, win: &Window) -> bool {
        let pane = self.pane();
        if controls::composing(FIND)
            || (!self.cards_visible() && pane.selected() != win.selection(self.list()))
        {
            return false;
        }
        if !self.filter_pending {
            return pane.selected().is_some();
        }
        let previous = pane.view.clone();
        let row = pane.selected();
        self.finish_filter(win);
        let pane = self.pane();
        let (Some(old), Some(new)) = (row, pane.selected()) else {
            return false;
        };
        if pane.is_page() {
            previous
                .links
                .get(old)
                .zip(pane.view.links.get(new))
                .is_some_and(|(a, b)| a.target == b.target)
        } else {
            previous
                .entry(old)
                .zip(pane.entry())
                .is_some_and(|(a, b)| std::ptr::eq(a, b))
        }
    }

    pub(super) fn apply_filter(&mut self, win: &Window, kind: KindFilter) {
        self.narrow(win, kind, self.pane().label);
    }

    pub(super) fn narrow(&mut self, win: &Window, kind: KindFilter, label: Option<labels::Label>) {
        let kind_changed = self.pane().kind != kind || self.pane().label != label;
        let nested = self.pane().depth.active();
        if (self.pane().is_page() && kind_changed) || !self.capture_filter(win, kind, label) {
            return;
        }
        self.stop_size(win);
        // The status would be seen before the rows.
        win.turn_page();
        if self.pane().is_page() {
            if self.pane().pending.is_none() {
                self.pane_mut().message.clear();
            }
            self.filter_page(win);
            return;
        }
        let id = self.list();
        let p = self.pane_mut();
        if p.ready() {
            p.message.clear();
        }
        let was_empty = p.view.len() == 0;
        p.rebuild();
        if p.filtered() {
            p.render_selection(win, id, true);
        } else {
            p.render_table(win, id);
        }
        if nested || kind_changed || was_empty || p.view.len() == 0 {
            self.layout(win);
        } else {
            self.detail(win);
        }
        self.dispatch_search(win);
        self.dispatch_inside(win);
        self.read_restored(win, READING);
    }
}
