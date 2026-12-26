//! Colour labels in the window: one snapshot for all lists, the menu that
//! sets a label, the filter in the sidebar and undo.
use super::operations::Done;
use super::*;
use crate::workspace::window::Menu;
pub(super) use new_win::files::labels::Label;
use new_win::files::{
    Entry, FolderOrigin,
    labels::{self, Change, Found, Key, Labels, Shift, Store},
};
use std::{cell::RefCell, time::SystemTime};
use windows::Win32::Foundation::POINT;

#[cfg(test)]
mod tests;

thread_local! {static CURRENT: RefCell<Arc<Labels>> = RefCell::default();}

const SHOW: u16 = 10;
const REMOVE: u16 = 11;
const EVERYWHERE: u16 = 12;

#[derive(Default)]
pub(super) struct State {
    /// The file on disk that was read last.
    seen: Option<(SystemTime, u64)>,
    pub(super) reading: bool,
    /// Results for the pages of labels, in the order of `Label::ALL`.
    found: [Option<Found>; 4],
    /// Labels to look for again.
    wanted: [bool; 4],
    finding: Option<Token>,
    #[cfg(test)]
    store: Option<Store>,
}

impl State {
    pub(super) fn links(&self, label: Label) -> &[Item] {
        self.found[label as usize]
            .as_ref()
            .map_or(&[], |f| &f.items)
    }

    pub(super) fn known(&self, label: Label) -> bool {
        self.found[label as usize].is_some()
    }

    pub(super) fn missing(&self, label: Label) -> usize {
        self.found[label as usize].as_ref().map_or(0, |f| f.missing)
    }
}

impl Drop for State {
    fn drop(&mut self) {
        cancel(&mut self.finding);
    }
}

/// What a worker did with the labels.
pub(super) struct Update {
    labels: io::Result<Labels>,
    /// Replaced files that had a label.
    lost: usize,
    /// Labels that were changed again and stay.
    kept: usize,
    changes: Vec<Change>,
    task: Task,
}

#[derive(Clone, Copy, PartialEq)]
enum Task {
    Load,
    Set,
    Undo,
    Follow,
}

impl Update {
    fn run(store: &Store, task: Task, edit: impl FnOnce(&mut Self) -> io::Result<()>) -> Self {
        let mut update = Self {
            labels: Ok(Labels::default()),
            lost: 0,
            kept: 0,
            changes: Vec::new(),
            task,
        };
        update.labels = edit(&mut update).and_then(|()| store.load());
        update
    }

    pub(super) fn follow(store: Option<&Store>, shifts: &[Shift]) -> Option<Self> {
        let store = store.filter(|_| !shifts.is_empty())?;
        Some(Self::run(store, Task::Follow, |update| {
            update.lost = store.follow(shifts)?;
            Ok(())
        }))
    }
}

pub(super) fn of(entry: &Entry, origin: FolderOrigin) -> Option<Label> {
    let key = labels::key_of(entry, origin)?;
    CURRENT.with_borrow(|labels| labels.get(&key))
}

/// The labels that some file has. The others would only lead to empty pages.
pub(super) fn used() -> Vec<Label> {
    let used = CURRENT.with_borrow(|labels| labels.used());
    let all = Label::ALL.into_iter();
    all.filter(|&label| used[label as usize]).collect()
}

pub(super) fn name(label: Label, uk: bool) -> &'static str {
    let (en, name) = match label {
        Label::Approved => ("Approved", "Схвалено"),
        Label::Review => ("Review", "На перевірці"),
        Label::Draft => ("Draft", "Чернетка"),
        Label::Source => ("Source", "Джерело"),
    };
    if uk { name } else { en }
}

/// The label that the selected items share.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Common {
    None,
    One(Label),
    Mixed,
}

impl Files {
    pub(super) fn label_store(&self) -> Option<Store> {
        #[cfg(test)]
        return self.labels.store.clone();
        #[cfg(not(test))]
        shell::data_dir().ok().map(Store)
    }

    /// Another window may have changed the labels. False when they have to be
    /// looked at once more.
    pub(super) fn check_labels(&mut self) -> bool {
        if self.labels.reading {
            return false;
        }
        let Some(store) = self.label_store() else {
            return false;
        };
        let stamp = store.stamp();
        if stamp == self.labels.seen {
            return true;
        }
        self.labels.reading = self
            .jobs
            .submit(move || Reply::Labels(Box::new(Update::run(&store, Task::Load, |_| Ok(())))));
        if self.labels.reading {
            self.labels.seen = stamp;
        }
        self.labels.reading
    }

    pub(super) fn labels_ready(&mut self, win: &Window, update: Update) {
        self.labels.reading &= update.task != Task::Load;
        let labels = match update.labels {
            Ok(labels) => labels,
            Err(error) => {
                let text = if update.task != Task::Load {
                    win.tr(
                        "Could not save color labels",
                        "Не вдалося зберегти кольорові мітки",
                    )
                } else if Store::waits(&error) {
                    self.labels.seen = None;
                    self.watch.settings.labels = true;
                    return;
                } else {
                    win.tr(
                        "Could not read color labels",
                        "Не вдалося прочитати кольорові мітки",
                    )
                };
                return win.error(&format!("{text}\n\n{}", win.why(&error)));
            }
        };
        let before = used();
        let changed = CURRENT.with_borrow_mut(|current| {
            let changed = **current != labels;
            if changed {
                *current = Arc::new(labels);
            }
            changed
        });
        if changed {
            self.relabel_lists(win);
            self.find_labelled(true);
        }
        if before != used() {
            // Home and the sidebar list only labels that lead somewhere.
            self.refresh_page_rows(win);
            self.layout(win);
        }
        let many = update.changes.len();
        let message = match update.task {
            Task::Undo if update.kept > 0 => Some(format!(
                "{} {}",
                win.tr(
                    "Labels restored. Changed again later and kept:",
                    "Мітки повернуто. Змінено пізніше й залишено:"
                ),
                update.kept
            )),
            Task::Undo => Some(win.tr("Labels restored", "Мітки повернуто").to_owned()),
            Task::Follow if update.lost > 0 => Some(
                win.tr(
                    "The new copy has no color label",
                    "Нова копія не має кольорової мітки",
                )
                .to_owned(),
            ),
            _ => None,
        };
        if many > 0 {
            self.operations.remember(Done::Labels(update.changes));
            let text = if many == 1 {
                win.tr("Label changed", "Мітку змінено").to_owned()
            } else {
                format!("{} {many}", win.tr("Labels changed:", "Змінено міток:"))
            };
            self.offer(win, crate::workspace::chrome::Offer::Label, "", text);
        }
        if let Some(message) = message {
            self.pane_mut().message = message;
            self.detail(win);
        }
    }

    /// Looks for the files of the label pages on screen. The previous result
    /// stays there meanwhile.
    pub(super) fn find_labelled(&mut self, again: bool) {
        let shown: Vec<_> = self
            .tab()
            .panes
            .iter()
            .filter_map(Pane::label_page)
            .collect();
        for n in shown.into_iter().map(|label| label as usize) {
            self.labels.wanted[n] |= again || self.labels.found[n].is_none();
        }
        if self.labels.finding.is_some() {
            return;
        }
        let next = Label::ALL
            .into_iter()
            .find(|&l| self.labels.wanted[l as usize]);
        let Some(label) = next else { return };
        let labels = CURRENT.with_borrow(Arc::clone);
        let token = Token::default();
        let task = token.clone();
        if self.jobs.submit(move || {
            let found = labels.find(label, || cancelled(&task));
            Reply::Labelled(label, found)
        }) {
            self.labels.wanted[label as usize] = false;
            self.labels.finding = Some(token);
        }
    }

    pub(super) fn labelled_ready(&mut self, win: &Window, label: Label, found: Found) {
        self.labels.finding = None;
        let n = label as usize;
        let first = self.labels.found[n].is_none();
        let changed = self.labels.found[n].as_ref() != Some(&found);
        if changed {
            self.labels.found[n] = Some(found);
        }
        let shown = |pane: &Pane| pane.label_page() == Some(label);
        if changed && self.tab().panes.iter().any(shown) {
            let selected = self.page_link().map(Item::stamp);
            self.refresh_page_rows(win);
            if shown(self.pane()) && self.preview.is_none() {
                self.restore_card(win, selected);
                self.layout(win);
                self.detail(win);
                // The filter only kept the focus until there were cards.
                if first && win.focused() == FIND && self.pane().filter.is_empty() {
                    win.focus(self.content_focus());
                }
            }
        }
        self.find_labelled(false);
    }

    fn relabel_lists(&mut self, win: &Window) {
        let active = self.active;
        for (at, tab) in self.tabs.iter_mut().enumerate() {
            for (n, pane) in tab.panes.iter_mut().enumerate() {
                let id = LIST + n as u16;
                if at == active && win.tab_stop(id) {
                    pane.top = win.first_row(id);
                }
                if pane.relabel() && at == active {
                    pane.render_table(win, id);
                }
            }
        }
        for id in LIST..LABEL {
            win.repaint(id);
        }
        self.detail(win);
        self.layout(win);
    }

    /// Every selected item must have an identity that a label can follow.
    pub(super) fn label_keys(&self) -> Option<Vec<Key>> {
        let pane = self.pane();
        if self.preview.is_some() || pane.is_page() || !pane.ready() {
            return None;
        }
        let keys: Option<Vec<_>> = pane
            .selection
            .rows
            .iter()
            .map(|&row| pane.view.key(row))
            .collect();
        keys.filter(|keys| !keys.is_empty())
    }

    pub(super) fn common_label(&self) -> Option<Common> {
        let keys = self.label_keys()?;
        CURRENT.with_borrow(|labels| {
            let first = labels.get(&keys[0]);
            Some(if keys.iter().any(|key| labels.get(key) != first) {
                Common::Mixed
            } else {
                first.map_or(Common::None, Common::One)
            })
        })
    }

    /// The labels as a submenu whose numbers follow base.
    pub(super) fn label_command(&self, win: &Window, menu: &mut Menu, base: u16) {
        if let Some(common) = self.common_label() {
            let rows = self.label_rows(win, common);
            menu.sub(win.tr("Color label", "Кольорова мітка"), base, rows)
                .mark("\u{e8ec}");
        }
    }

    pub(super) fn label_menu(&mut self, win: &Window, id: u16, point: Option<POINT>) -> Result<()> {
        let (Some(keys), Some(common)) = (self.label_keys(), self.common_label()) else {
            return Ok(());
        };
        let mut menu = self.label_rows(win, common);
        menu.name(win.tr("Color label", "Кольорова мітка"));
        menu.look(&crate::popup::LABELS);
        let choice = match point {
            Some(point) => menu.at(win, point)?,
            None => menu.over(win, id)?,
        };
        self.label_chosen(win, choice, keys, common);
        Ok(())
    }

    fn label_rows(&self, win: &Window, common: Common) -> Menu {
        let mut menu = Menu::default();
        for (id, label) in (1..).zip(Label::ALL) {
            let current = common == Common::One(label);
            menu.option(id, name(label, win.uk()), current, true)
                .dot(label.color());
        }
        menu.separator();
        if let Common::One(label) = common
            && self.pane().label != Some(label)
        {
            let text = win.tr("Show in this folder", "Показати в цій папці");
            menu.action(SHOW, text).mark("\u{e71c}");
        }
        if let Common::One(_) = common {
            let text = win.tr("Show in all folders", "Показати в усіх папках");
            menu.action(EVERYWHERE, text).mark("\u{e8ec}");
        }
        if common != Common::None {
            menu.action(REMOVE, win.tr("Remove label", "Зняти мітку"))
                .mark("\u{e711}");
        }
        menu
    }

    /// What the menu of labels is about, before it opens.
    pub(super) fn label_subject(&self) -> Option<(Vec<Key>, Common)> {
        Some((self.label_keys()?, self.common_label()?))
    }

    pub(super) fn label_chosen(
        &mut self,
        win: &Window,
        choice: u16,
        keys: Vec<Key>,
        common: Common,
    ) {
        // The list may have changed while the menu was open.
        if choice == 0 || self.label_keys().as_ref() != Some(&keys) {
            return;
        }
        match choice {
            SHOW => {
                if let Common::One(label) = common {
                    self.show_label(win, Some(label));
                }
            }
            EVERYWHERE => {
                if let Common::One(label) = common {
                    self.visit_page(win, Move::Open, CollectionPage::Label(label));
                }
            }
            REMOVE => self.set_label(win, keys, None),
            n => {
                let label = Label::ALL[usize::from(n) - 1];
                if common != Common::One(label) {
                    self.set_label(win, keys, Some(label));
                }
            }
        }
    }

    fn set_label(&mut self, win: &Window, keys: Vec<Key>, to: Option<Label>) {
        self.edit_labels(win, Task::Set, move |store, update| {
            update.changes = store.set(&keys, to)?;
            Ok(())
        });
    }

    pub(super) fn undo_labels(&mut self, win: &Window, changes: Vec<Change>) {
        self.edit_labels(win, Task::Undo, move |store, update| {
            update.kept = store.revert(&changes)?;
            Ok(())
        });
    }

    fn edit_labels(
        &mut self,
        win: &Window,
        task: Task,
        edit: impl FnOnce(&Store, &mut Update) -> io::Result<()> + Send + 'static,
    ) {
        if let Some(store) = self.label_store() {
            self.submit(win, move || {
                let update = Update::run(&store, task, |update| edit(&store, update));
                Reply::Labels(Box::new(update))
            });
        }
    }

    /// Takes the label off the item chosen on the page of a label.
    pub(super) fn unlabel_page_link(&mut self, win: &Window) {
        if let Some(item) = self.page_link() {
            let keys = vec![labels::key(item.id())];
            self.set_label(win, keys, None);
        }
    }

    /// In a folder the label narrows the list, and the same label again shows
    /// everything. Outside a folder it opens the page with all folders.
    pub(super) fn show_label(&mut self, win: &Window, label: Option<Label>) {
        if !self.can_show_labels() {
            if let Some(label) = label {
                self.visit_page(win, Move::Open, CollectionPage::Label(label));
            }
            return;
        }
        self.end_preview(win);
        let pane = self.pane();
        let label = label.filter(|_| pane.label != label);
        self.narrow(win, pane.kind, label);
        win.focus(self.content_focus());
    }

    pub(super) fn can_show_labels(&self) -> bool {
        self.saved_group().is_none() && !self.own_page() && !self.pane().is_page()
    }

    /// Labels stay on this computer, on volumes with stable identities.
    pub(super) fn accepts_loss(&self, win: &Window, paths: &[PathBuf], to: &Path) -> bool {
        let labels = CURRENT.with_borrow(Arc::clone);
        let marked =
            |path: &PathBuf| labels::key_at(path).is_some_and(|k| labels.get(&k).is_some());
        labels.is_empty()
            || !paths.iter().any(marked)
            || matches!(FolderOrigin::read(to), FolderOrigin::Local(_))
            || win.confirm_action(
                win.tr(
                    "Move without color labels?\nThis location cannot keep them.",
                    "Перемістити без кольорових міток?\nЦе розташування не може їх зберегти.",
                ),
                win.tr("Move", "Перемістити"),
                false,
            )
    }

    /// Name of the type and label that narrow the list.
    pub(super) fn narrowed_by(win: &Window, pane: &Pane) -> String {
        let label = pane.label.map(|label| name(label, win.uk()));
        let name = match (pane.kind, label) {
            (KindFilter::All, Some(label)) => label.to_owned(),
            (kind, None) => Self::kind_label(win, kind).to_owned(),
            (kind, Some(label)) => format!("{}  ·  {label}", Self::kind_label(win, kind)),
        };
        let name = match pane.inside {
            Some(_) => format!("{name}  ·  {}", win.tr("contents", "вміст")),
            None => name,
        };
        match pane.same {
            Some(_) => format!("{name}  ·  {}", win.tr("copies", "однакові")),
            None => name,
        }
    }
}
