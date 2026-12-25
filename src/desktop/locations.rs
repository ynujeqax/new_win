//! Only an explicit choice and confirmation can change the search scope.
use super::*;
use new_win::{
    files::bookmarks::Standard,
    native::dialog,
    start::{
        paths::{Item, Query},
        scope::{self, Conflict, Mode, Rule},
    },
};
use std::path::{Path, PathBuf};

pub(super) fn load(store: &Store) -> Option<Arc<Scope>> {
    scope::Store(store.0.clone()).load().ok().map(Arc::new)
}

/// Where most files of a person are.
const MINE: [Standard; 4] = [
    Standard::Desktop,
    Standard::Documents,
    Standard::Downloads,
    Standard::Pictures,
];

enum Edit {
    Add(Mode, Item),
    /// Several folders at once, which the question has called by name.
    Allow(Vec<PathBuf>),
    Remove(Rule),
}

pub(super) struct Picked {
    pub(super) mode: Mode,
    pub(super) item: std::result::Result<Item, Notice>,
}

fn resolve(scope: &Scope, mode: Mode, path: &Path) -> std::result::Result<Item, Notice> {
    let query = path
        .to_str()
        .and_then(|p| Query::parse(p).ok().flatten())
        .ok_or(Notice::LocationDenied)?;
    // A picker may explicitly name an exclusion, even within an
    // excluded tree. Never grant access through such a tree.
    let item = match mode {
        Mode::Include => scope.resolve(query),
        Mode::Exclude => query.resolve(),
    }
    .map_err(|_| Notice::LocationDenied)?;
    item.is_directory()
        .then_some(item)
        .ok_or(Notice::LocationDenied)
}

fn apply(scope: &Scope, edit: Edit) -> std::result::Result<Scope, Notice> {
    let mut next = scope.clone();
    match edit {
        Edit::Remove(rule) => {
            if !next.remove(&rule) {
                return Err(Notice::Conflict);
            }
        }
        Edit::Add(mode, expected) => {
            let item = resolve(scope, mode, expected.path())?;
            if expected != item {
                return Err(Notice::LocationDenied);
            }
            next.add(mode, item).map_err(|conflict| match conflict {
                Conflict::Full => Notice::LocationsFull,
                Conflict::AlreadyListed => Notice::LocationDuplicate,
                Conflict::Excluded | Conflict::NotDirectory => Notice::LocationDenied,
            })?;
        }
        Edit::Allow(folders) => {
            // Those that are missing, excluded or listed already are left out.
            for folder in &folders {
                if let Ok(item) = resolve(scope, Mode::Include, folder) {
                    let _ = next.add(Mode::Include, item);
                }
            }
            if next.roots().next().is_none() {
                return Err(Notice::LocationDenied);
            }
        }
    }
    Ok(next)
}

fn save(store: Store, previous: Arc<Scope>, edit: Edit) -> Reply {
    let next = match apply(&previous, edit) {
        Ok(next) => next,
        Err(notice) => return Reply::Locations(Some(previous), notice),
    };
    match scope::Store(store.0.clone()).save(&previous, &next) {
        Ok(()) => {
            new_win::native::tasks::notify_locations();
            Reply::Locations(Some(Arc::new(next)), Notice::LocationsSaved)
        }
        Err(error) => {
            let notice = if error.kind() == io::ErrorKind::WouldBlock {
                Notice::Conflict
            } else {
                Notice::SaveFailed
            };
            Reply::Locations(load(&store), notice)
        }
    }
}

fn label(rule: &Rule, uk: bool) -> String {
    let mode = match (rule.mode, uk) {
        (Mode::Include, true) => "Пошук",
        (Mode::Include, false) => "Search",
        (Mode::Exclude, true) => "Виключено",
        (Mode::Exclude, false) => "Excluded",
    };
    let path = rule.folder.path().to_string_lossy();
    let len = path.chars().count();
    let name = if len > 72 {
        format!(
            "{}…{}",
            path.chars().take(18).collect::<String>(),
            path.chars().skip(len - 50).collect::<String>()
        )
    } else {
        path.into_owned()
    };
    format!("{mode} · {}", name.replace('&', "&&"))
}

impl Ui {
    pub(super) fn replace_scope(&mut self, scope: Option<Arc<Scope>>) {
        self.reset_names();
        self.scope = scope;
        if self.menu.view() == View::Results && !self.closing {
            let notice = self.notice;
            self.search_path();
            if self.scope.is_some() {
                self.notice = notice;
            }
        }
    }

    pub(super) fn locations_menu(&mut self, folder: Option<Item>) {
        if self.busy() || self.closing || self.composing {
            return;
        }
        let Some(scope) = self.scope.clone() else {
            self.notice = Notice::LocationsFailed;
            return;
        };
        let uk = self.editor_language() == Language::Ukrainian;
        let tr = |en, ua| if uk { ua } else { en };
        let id = match &self.editor {
            _ if folder.is_some() => MORE_ACTIONS,
            Some(_) => appearance::SEARCH,
            None => EDIT,
        };
        let mut options = if folder.is_some() {
            vec![
                (1, tr("Include this folder…", "Шукати в цій папці…")),
                (2, tr("Exclude this folder…", "Виключити цю папку…")),
            ]
        } else {
            vec![
                (1, tr("Add a local folder…", "Додати локальну папку…")),
                (
                    2,
                    tr("Exclude a local folder…", "Виключити локальну папку…"),
                ),
            ]
        };
        let pin = folder
            .as_ref()
            .and_then(|item| App::for_folder(item.path()));
        if let Some(app) = &pin {
            let label = match self.menu.settings.pin_index(app) {
                Some(_) => tr("Unpin from Start", "Відкріпити від меню «Пуск»"),
                None => tr("Pin to Start", "Закріпити в меню «Пуск»"),
            };
            options.insert(0, (4, label));
        }
        if !scope.rules().is_empty() {
            options.push((3, tr("Remove a rule…", "Прибрати правило…")));
        }
        let edit = match self.window.popup(id, &options) {
            Ok(choice @ (1 | 2)) => {
                let mode = if choice == 1 {
                    Mode::Include
                } else {
                    Mode::Exclude
                };
                if let Some(item) = folder {
                    return self.save_location(scope, Edit::Add(mode, item));
                }
                let path = match self.window.modal(|owner| dialog::search_folder(owner, uk)) {
                    Some(Ok(Some(path))) => path,
                    Some(Err(_)) => {
                        self.notice = Notice::LocationsFailed;
                        return;
                    }
                    _ => return,
                };
                self.saving = self.worker(move || {
                    Reply::Picked(Picked {
                        mode,
                        item: resolve(&scope, mode, &path),
                    })
                });
                self.notice = if self.saving {
                    Notice::CheckingLocation
                } else {
                    Notice::LocationsFailed
                };
                return;
            }
            Ok(4) => return pin.iter().for_each(|app| self.pin(app)),
            Ok(3) => {
                let labels: Vec<_> = scope.rules().iter().map(|r| label(r, uk)).collect();
                let entries: Vec<_> = labels
                    .iter()
                    .enumerate()
                    .map(|(i, s)| (i + 1, s.as_str()))
                    .collect();
                let Ok(i) = self.window.popup(id, &entries) else {
                    return;
                };
                let Some(rule) = (i as usize)
                    .checked_sub(1)
                    .and_then(|n| scope.rules().get(n))
                else {
                    return;
                };
                Edit::Remove(rule.clone())
            }
            _ => return,
        };
        self.save_location(scope, edit);
    }

    pub(super) fn picked(&mut self, picked: Picked) {
        self.saving = false;
        self.reset_notice();
        if self.closing || self.composing || self.log.open {
            return;
        }
        match (picked.item, self.scope.clone()) {
            (Ok(item), Some(scope)) => self.save_location(scope, Edit::Add(picked.mode, item)),
            (Err(notice), _) => self.notice = notice,
            _ => {}
        }
    }

    /// Adds the folders where most files are. The button names them.
    pub(super) fn search_my_files(&mut self) {
        if self.busy() || self.closing || self.composing {
            return;
        }
        let Some(scope) = self.scope.clone() else {
            self.notice = Notice::LocationsFailed;
            return;
        };
        let folders = MINE.into_iter().filter_map(shell::standard).collect();
        self.next_focus = Some(EDIT);
        self.save_location(scope, Edit::Allow(folders));
    }

    fn save_location(&mut self, scope: Arc<Scope>, edit: Edit) {
        let Some(store) = self.store.clone() else {
            self.notice = Notice::NoAccess;
            return;
        };
        self.saving = self.worker(move || save(store, scope, edit));
        if self.saving {
            self.notice = Notice::Saving;
            self.replace_scope(None);
        } else {
            self.notice = Notice::SaveFailed;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn edit_checks_the_selected_identity_and_removes_only_the_selected_rule() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("scope-ui-{} & me", std::process::id()));
        fs::create_dir(&root)?;
        let original = Query::parse(root.to_str().unwrap())
            .unwrap()
            .unwrap()
            .resolve()
            .unwrap();
        let scope = Scope::default();
        let include = apply(&scope, Edit::Add(Mode::Include, original.clone())).unwrap();
        assert!(label(&include.rules()[0], true).contains("&&"));
        let picked = resolve(&include, Mode::Exclude, &root).unwrap();
        let exclude = apply(&include, Edit::Add(Mode::Exclude, picked)).unwrap();
        assert_eq!(exclude.roots().count(), 0);
        assert_eq!(
            apply(&exclude, Edit::Remove(include.rules()[0].clone())),
            Err(Notice::Conflict)
        );
        assert_eq!(
            apply(&exclude, Edit::Remove(exclude.rules()[0].clone())),
            Ok(scope.clone())
        );
        let old = root.with_extension("old");
        fs::rename(&root, &old)?;
        fs::create_dir(&root)?;
        assert_eq!(
            apply(&scope, Edit::Add(Mode::Include, original)),
            Err(Notice::LocationDenied)
        );
        fs::remove_dir(root)?;
        fs::remove_dir(old)
    }

    #[test]
    fn one_answer_allows_every_folder_that_is_there() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("scope-mine-{}", std::process::id()));
        let folders = ["first", "second", "third", "gone"].map(|name| root.join(name));
        for folder in &folders[..3] {
            fs::create_dir_all(folder)?;
        }
        let excluded = resolve(&Scope::default(), Mode::Exclude, &folders[2]).unwrap();
        let scope = apply(&Scope::default(), Edit::Add(Mode::Exclude, excluded)).unwrap();
        let next = apply(&scope, Edit::Allow(folders.to_vec())).unwrap();
        assert!(next.roots().map(|r| r.path()).eq(&folders[..2]));
        // The second time everything is listed already, which is no mistake.
        assert_eq!(apply(&next, Edit::Allow(folders.to_vec())), Ok(next));
        assert_eq!(
            apply(&scope, Edit::Allow(folders[2..].to_vec())),
            Err(Notice::LocationDenied)
        );
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn a_search_without_folders_offers_them_and_runs_again_once_they_are_there() -> Result<()> {
        let root = std::env::temp_dir().join(format!("scope-offer-{}", std::process::id()));
        fs::create_dir(&root)?;
        fs::write(root.join("orbit_export_v9.txt"), [])?;
        let mut ui = Ui::new()?;
        ui.menu.resize(new_win::start::menu::Layout::fit(664, 448));
        ui.icon_request = true;
        ui.replace_scope(Some(Arc::default()));
        ui.window.set_query("orbit_export")?;
        ui.drain()?;
        ui.redraw()?;
        let page = |ui: &Ui| Frame::build(&ui.menu, 96, ui.notice, &ui.icons);
        let shown = page(&ui);
        assert_eq!(shown.empty, "Nothing found");
        assert!(shown.hint.starts_with("Files were not searched"));
        let button = shown.controls.iter().find(|c| c.id == MY_FILES).unwrap();
        assert_eq!(button.text, "Search my files");
        // Its hint names every folder that it adds.
        for folder in MINE {
            assert!(button.hint && button.name.contains(folder.names().0));
        }
        for (from, key, to) in [
            (EDIT, VK_DOWN, MY_FILES),
            (MY_FILES, VK_UP, EDIT),
            (MY_FILES, VK_DOWN, ALL),
        ] {
            ui.result_key(key, from);
            assert_eq!(ui.next_focus, Some(to));
        }

        // What the worker answers after the button.
        let allow = Edit::Allow(vec![root.clone()]);
        let next = apply(ui.scope.as_ref().unwrap(), allow).unwrap();
        let saved = Reply::Locations(Some(Arc::new(next)), Notice::LocationsSaved);
        ui.receive(saved);
        let names = ui.rx.recv_timeout(std::time::Duration::from_secs(5));
        ui.receive(names.unwrap());
        assert!(matches!(ui.menu.slot(0), Some(Slot::Name(_))));
        assert!(page(&ui).controls.iter().all(|c| c.id != MY_FILES));
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
