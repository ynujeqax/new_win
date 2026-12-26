//! One tree scan at a time per window. Refinements filter the in-memory
//! result, while each pane keeps its own scope, selection and cancellation.
use super::*;
use new_win::{
    files::{
        FolderOrigin,
        tree::{Position, Tree},
    },
    start::scope::Scope,
};
use std::sync::atomic::Ordering;

// A rule change during enumeration invalidates the entire catalogue.
// A missing profile or unreadable rule set never authorizes a scan.
fn scan(
    path: &Path,
    origin: FolderOrigin,
    hidden: bool,
    token: &Token,
    load: impl Fn() -> io::Result<Scope>,
) -> io::Result<Tree> {
    let rules = || {
        if cancelled(token) {
            return Err(io::ErrorKind::Interrupted);
        }
        load().map_err(|_| io::ErrorKind::PermissionDenied)
    };
    let scope = rules()?;
    let tree = Tree::scan(path, origin, hidden, &scope, || cancelled(token))?;
    if rules()? != scope {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(tree)
}

pub(super) enum Depth {
    Here,
    Waiting(Token, Option<Box<Position>>),
    Results(Arc<Tree>),
}

impl Drop for Depth {
    fn drop(&mut self) {
        if let Self::Waiting(token, _) = self {
            token.store(true, Ordering::Relaxed);
        }
    }
}

impl Depth {
    pub(super) fn active(&self) -> bool {
        !matches!(self, Self::Here)
    }

    pub(super) fn waiting(&self) -> bool {
        matches!(self, Self::Waiting(..))
    }

    pub(super) fn selection_changed(&mut self) {
        if let Self::Waiting(_, restore) = self {
            *restore = None;
        }
    }

    pub(super) fn request(restore: Option<Box<Position>>) -> Self {
        Self::Waiting(Token::default(), restore)
    }

    pub(super) fn duplicate(&self) -> Self {
        match self {
            Self::Results(tree) => Self::Results(tree.clone()),
            Self::Here | Self::Waiting(..) => Self::Here,
        }
    }
}

impl Pane {
    pub(super) fn search_status(&self, win: &Window, count: usize) -> String {
        let mut label = win
            .tr("Include subfolders", "Разом із підпапками")
            .to_owned();
        match &self.depth {
            Depth::Waiting(..) => {
                return win.tr("Searching subfolders…", "Шукаю в підпапках…").into();
            }
            Depth::Results(tree) => {
                if tree.limited {
                    label.push_str(win.tr(" · Partial results", " · Неповні результати"));
                }
                let skipped = tree.listing().skipped;
                if skipped > 0 {
                    label.push_str(&format!(" · {} {skipped}", win.tr("Skipped", "Пропущено")));
                }
                let noun = match self.filtered() {
                    true => win.tr("Matches", "Збігів"),
                    false => win.tr("Items", "Об’єктів"),
                };
                label.push_str(&format!(" · {noun} {count}"));
            }
            Depth::Here => {}
        }
        format!("{label} · {}", self.location.path.display())
    }

    /// What a search in subfolders left out, after the status of a search in
    /// the contents of the files.
    pub(super) fn unsearched(&self, win: &Window) -> String {
        let mut text = String::new();
        if let Depth::Results(tree) = &self.depth {
            if tree.limited {
                text += "   ·   ";
                text += win.tr("Partial results", "Неповні результати");
            }
            let skipped = tree.listing().skipped;
            if skipped > 0 {
                let name = win.tr("Skipped", "Пропущено");
                text += &format!("   ·   {name} {skipped}");
            }
        }
        text
    }

    pub(super) fn current_listing(&self) -> &Arc<Listing> {
        match &self.depth {
            Depth::Results(tree) => tree.listing(),
            _ => &self.location.listing,
        }
    }

    pub(super) fn search_item(&self) -> Option<&Item> {
        self.found(self.view.index(self.selected()?)?)
    }

    /// An item of the results by its place in their listing.
    pub(super) fn found(&self, source: usize) -> Option<&Item> {
        let Depth::Results(tree) = &self.depth else {
            return None;
        };
        tree.item(source)
    }

    pub(super) fn search_position(&self) -> Option<Box<Position>> {
        match &self.depth {
            Depth::Here => None,
            Depth::Results(tree) => {
                let anchor = |row| tree.anchor(self.view.index(row)?);
                Some(Box::new(Position {
                    selected: self.selected().and_then(anchor),
                    first: anchor(self.top),
                    offset: self.top,
                }))
            }
            Depth::Waiting(_, Some(pos)) => Some(pos.clone()),
            _ => Some(Box::default()),
        }
    }

    fn accept_search(&mut self, win: &Window, result: io::Result<Tree>) {
        let Depth::Waiting(_, restore) = &mut self.depth else {
            return;
        };
        let restore = restore.take();
        match result {
            Ok(tree) if !self.unavailable => {
                let (selected, first, offset) = if let Some(pos) = restore {
                    (
                        pos.selected.and_then(|a| tree.restore(a)),
                        pos.first.and_then(|a| tree.restore(a)),
                        pos.offset,
                    )
                } else {
                    // The top of a list stays its top, whatever is there now.
                    let first = (self.top > 0).then(|| self.view.entry(self.top)).flatten();
                    (
                        self.entry().map(|e| e.name.clone()),
                        first.map(|e| e.name.clone()),
                        self.top,
                    )
                };
                if let Some(same) = &mut self.same {
                    same.follow(self.view.listing(), tree.listing(), &self.location.path);
                }
                self.depth = Depth::Results(Arc::new(tree));
                self.rebuild_at(selected, first, offset);
            }
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                self.depth = Depth::Here;
                self.unavailable = true;
                self.message = win
                    .tr(
                        "Folder changed or unavailable. Press F5 to refresh.",
                        "Папка змінилася або недоступна. Натисніть F5, щоб оновити.",
                    )
                    .into();
            }
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                self.depth = Depth::Here;
                if !self.unavailable && self.pending.is_none() {
                    self.message = win
                        .tr(
                            "Showing this folder only. Check search locations in Start.",
                            "Показано лише цю папку. Перевірте папки пошуку в «Пуску».",
                        )
                        .into();
                }
            }
            _ => {
                self.depth = Depth::Here;
                if !self.unavailable && self.pending.is_none() {
                    self.message = win
                        .tr(
                            "Subfolder search unavailable. Showing this folder only.",
                            "Пошук у підпапках недоступний. Показано лише поточну папку.",
                        )
                        .into();
                }
            }
        }
    }
}

impl Files {
    pub(super) fn locations_changed(&mut self, win: &Window) {
        // The notification has no paths. Discard stale names and previews
        // without starting a new traversal on another window's command.
        if self.pane().depth.active()
            && matches!(self.preview, Some(Preview::Picture(_) | Preview::Link(_)))
        {
            self.end_preview(win);
        }
        let mut redraw = false;
        for (t, tab) in self.tabs.iter_mut().enumerate() {
            for (i, pane) in tab.panes.iter_mut().enumerate() {
                if !matches!(pane.depth, Depth::Results(_) | Depth::Waiting(..)) {
                    continue;
                }
                pane.depth = Depth::Here;
                pane.rebuild_at(None, None, 0);
                if pane.ready() {
                    pane.message = win
                        .tr(
                            "Search locations changed. Showing this folder only.",
                            "Папки пошуку змінилися. Показано лише цю папку.",
                        )
                        .into();
                }
                if t == self.active {
                    pane.render_table(win, LIST + i as u16);
                    redraw = true;
                }
            }
        }
        if redraw {
            self.layout(win);
        }
    }

    pub(super) fn search_move_hint(&self, win: &Window, index: usize) -> Option<&'static str> {
        self.tabs
            .get(index)?
            .panes
            .iter()
            .any(|p| p.depth.active())
            .then(|| {
                win.tr(
                    "Turn off subfolder search to move this tab",
                    "Для перенесення вимкніть пошук у підпапках",
                )
            })
    }

    pub(super) fn toggle_search(&mut self, win: &Window) {
        self.finish_filter(win);
        let p = self.pane();
        if p.is_page()
            || self.preview.is_some()
            || p.pending.is_some()
            || !p.loaded
            || p.unavailable
        {
            return;
        }
        self.stop_size(win);
        let pane = self.pane_mut();
        pane.message.clear();
        if pane.depth.active() {
            pane.depth = Depth::Here;
            pane.rebuild();
        } else {
            pane.depth = Depth::request(None);
        }
        self.pane().render_table(win, self.list());
        self.layout(win);
        self.dispatch_search(win);
        self.dispatch_inside(win);
    }

    pub(super) fn dispatch_search(&mut self, win: &Window) {
        while self.search_job.is_none() {
            let Some(pane) = self
                .tabs
                .iter()
                .flat_map(|tab| &tab.panes)
                .find(|p| p.depth.waiting())
            else {
                return;
            };
            let Depth::Waiting(token, _) = &pane.depth else {
                return;
            };
            let token = token.clone();
            let task = token.clone();
            let path = pane.location.path.clone();
            let origin = pane.location.listing.origin;
            let hidden = pane.hidden;
            #[cfg(test)]
            let store = self.search_store.clone();
            if self.jobs.submit(move || {
                #[cfg(not(test))]
                let store = shell::data_dir().ok().map(new_win::start::scope::Store);
                let result = scan(&path, origin, hidden, &task, || {
                    store
                        .as_ref()
                        .ok_or(io::ErrorKind::PermissionDenied)?
                        .load()
                });
                Reply::Search(task, result)
            }) {
                self.search_job = Some(token);
            } else {
                self.apply_search(win, &token, Err(io::ErrorKind::WouldBlock.into()));
            }
        }
    }

    pub(super) fn search_ready(&mut self, win: &Window, token: Token, result: io::Result<Tree>) {
        if !self
            .search_job
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, &token))
        {
            return;
        }
        // A response can beat the text debounce timer. Keep the worker slot
        // occupied until the current edit is applied, including a full clear.
        if self.filter_pending
            && matches!(&self.pane().depth, Depth::Waiting(current, _) if Arc::ptr_eq(current, &token))
        {
            self.finish_filter(win);
        }
        self.search_job = None;
        if !cancelled(&token) {
            self.apply_search(win, &token, result);
        }
        self.dispatch_search(win);
        self.dispatch_inside(win);
    }

    fn apply_search(&mut self, win: &Window, token: &Token, result: io::Result<Tree>) {
        for (t, tab) in self.tabs.iter_mut().enumerate() {
            for (i, pane) in tab.panes.iter_mut().enumerate() {
                if matches!(&pane.depth, Depth::Waiting(current, _) if Arc::ptr_eq(current, token))
                {
                    pane.accept_search(win, result);
                    if t == self.active {
                        pane.render_table(win, LIST + i as u16);
                        self.layout(win);
                    }
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
#[test]
fn changed_rules_discard_a_finished_tree_before_delivery() -> io::Result<()> {
    use new_win::start::{paths::Query, scope::Mode};
    use std::{cell::Cell, fs};
    let path = std::env::temp_dir().join(format!(
        "nw-scan-rules-{}-{}",
        std::process::id(),
        std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
    ));
    fs::create_dir(&path)?;
    let root = Query::parse(path.to_str().unwrap())
        .unwrap()
        .unwrap()
        .resolve()
        .unwrap();
    let mut excluded = Scope::default();
    excluded.add(Mode::Exclude, root).unwrap();
    let loaded = Cell::new(false);
    let listing = Listing::read(&path, || false)?;
    let result = scan(&path, listing.origin, false, &Token::default(), || {
        Ok(if loaded.replace(true) {
            excluded.clone()
        } else {
            Scope::default()
        })
    });
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    fs::remove_dir(path)
}
