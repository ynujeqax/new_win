//! A selection belongs to the displayed listing until a worker verifies it.
//! Only a matching view receives a delayed "refresh" hint.
use super::*;
use crate::workspace;
use new_win::{files::bookmarks::Standard, native::run};

impl Files {
    pub(super) fn activate(&mut self, win: &Window) {
        if self.preview.is_some()
            || self.launching
            || !self.settle_selection(win)
            || !self.pane().ready()
        {
            return;
        }
        if self.pane().is_page() {
            self.open_page_item(win);
            return;
        }
        if let Some(item) = self.pane().search_item().cloned() {
            self.open_link(win, item);
            return;
        }
        let Some(target) = self.pane().listed() else {
            return;
        };
        if target.is_directory() {
            self.start_read(
                win,
                target.path().to_owned(),
                Move::Open,
                Some(reads::Expected::Row(target)),
            );
        } else if self.is_archive() {
            self.show_archive(win, target.path().to_owned());
        } else {
            self.submit_open(win, move || {
                // Tests check the row but never start a program.
                if cfg!(test) {
                    return target.verify();
                }
                shell::open_listed(&target)
            });
        }
    }

    /// The chosen file of a page or among the results of a search.
    fn loose_file(&self) -> Option<&Item> {
        let item = self.page_link().or_else(|| self.pane().search_item());
        item.filter(|item| !item.is_directory())
    }

    /// Whether the chosen file can start with administrator rights.
    fn can_elevate(&self) -> bool {
        if let Some(item) = self.loose_file() {
            return shell::can_elevate(item.path());
        }
        let pane = self.pane();
        let Some(target) = pane.listed().filter(|target| !target.is_directory()) else {
            return false;
        };
        // shortcut: a shortcut in a network folder has no such command, because
        // reading it here could hold the window. Ask a worker if it is missed.
        let origin = pane.location.listing.origin;
        let local = matches!(origin, new_win::files::FolderOrigin::Local(_));
        let extension = target.path().extension().unwrap_or_default();
        (local || !extension.eq_ignore_ascii_case("lnk")) && shell::can_elevate(target.path())
    }

    /// Right under "Open", unless the user has hidden it.
    pub(super) fn elevated_command(&self, win: &Window, menu: &mut workspace::window::Menu) {
        if self.commands.shows_elevated() && self.can_elevate() {
            let name = format!("{}\tCtrl+Shift+Enter", commands::elevated(win));
            menu.option(ELEVATED, &name, false, !self.launching)
                .mark(commands::SHIELD);
        }
    }

    /// False when there is no such start for the chosen file.
    pub(super) fn open_elevated(&mut self, win: &Window) -> bool {
        if self.preview.is_some() || !self.pane().ready() || !self.can_elevate() {
            return false;
        }
        // Windows asks its question over this window.
        let owner = win.handle.0 as usize;
        if let Some(item) = self.loose_file().cloned() {
            self.submit_item(win, item, move |item| shell::elevate_item(owner, item));
        } else if let Some(target) = self.pane().listed() {
            self.submit_open(win, move || {
                if cfg!(test) {
                    return target.verify();
                }
                shell::elevate_listed(owner, &target)
            });
        }
        true
    }

    /// An archive that should not be shown here.
    pub(super) fn open_outside(&mut self, win: &Window) {
        if let Some(target) = self.pane().listed() {
            self.submit_open(win, move || shell::open_listed(&target));
        }
    }

    /// A folder and an archive open here. A file goes to its program.
    pub(super) fn open_link(&mut self, win: &Window, item: Item) {
        if item.is_directory() {
            self.read_link(win, item);
            return;
        }
        let name = item.path().file_name().unwrap_or_default();
        if new_win::native::archive::stem(&name.to_string_lossy()).is_some() {
            return self.show_archive(win, item.path().to_owned());
        }
        self.submit_item(win, item, shell::open_associated);
    }

    fn submit_item(
        &mut self,
        win: &Window,
        item: Item,
        open: impl FnOnce(&Item) -> shell::FileOpen + Send + 'static,
    ) {
        self.submit_open(win, move || {
            use new_win::start::paths::Issue;
            // Tests check the item but never start a program.
            if cfg!(test) {
                return item.verify().map_err(|_| io::ErrorKind::NotFound.into());
            }
            match open(&item) {
                shell::FileOpen::Accepted | shell::FileOpen::Cancelled => Ok(()),
                shell::FileOpen::Unavailable(Issue::Missing | Issue::Changed) => {
                    Err(io::ErrorKind::NotFound.into())
                }
                shell::FileOpen::Unavailable(Issue::Denied) => {
                    Err(io::ErrorKind::PermissionDenied.into())
                }
                _ => Err(io::Error::other("Windows did not open the file.")),
            }
        });
    }

    /// The address takes more than whole paths, as in Explorer. A name from the
    /// open folder goes there, then come the folders of Windows, such as
    /// "Downloads". Any other name starts a program in the open folder, such as
    /// "cmd" or "code .". False leaves the path to the usual reading.
    pub(super) fn typed_name(&mut self, win: &Window, text: &str, path: &Path) -> bool {
        use std::path::Component;
        let folder = self.pane().location.folder().map(Path::to_owned);
        let first = path.components().next();
        let here = match first {
            Some(Component::CurDir | Component::ParentDir) => true,
            Some(Component::Normal(name)) => {
                let entries = &self.pane().location.listing.entries;
                entries.iter().any(|e| e.name.eq_ignore_ascii_case(name))
            }
            _ => return false,
        };
        if let Some(folder) = folder.as_ref().filter(|_| here) {
            let Ok(path) = std::path::absolute(folder.join(path)) else {
                return false;
            };
            self.read(win, path, Move::Open);
            return true;
        }
        if let Some(path) = Standard::called(text).and_then(shell::standard) {
            self.read(win, path, Move::Open);
            return true;
        }
        let Some((program, arguments)) = run::known(text) else {
            return false;
        };
        let folder = folder.or_else(std::env::home_dir).unwrap_or_default();
        self.submit_open(win, move || {
            // Tests never start a program.
            if cfg!(test) {
                return Ok(());
            }
            run::start(&program, &arguments, &folder).map_err(io::Error::other)
        });
        self.pane_mut().draft = None;
        self.sync(win);
        true
    }

    pub(super) fn submit_open(
        &mut self,
        win: &Window,
        run: impl FnOnce() -> io::Result<()> + Send + 'static,
    ) {
        if self.launching {
            return;
        }
        let origin = Arc::downgrade(&self.pane().location.listing);
        self.launching = self.jobs.submit(move || Reply::Open(origin, run()));
        if !self.launching {
            win.error(win.tr("Could not start the operation", "Не вдалося розпочати дію"));
        }
    }

    pub(super) fn launch_listed(&mut self, win: &Window, target: local::Listed) {
        self.submit_open(win, move || {
            target.verify()?;
            if let Some(item) = target.item() {
                return if target.is_directory() {
                    workspace::reveal(&item)
                } else {
                    workspace::diagnose(&item)
                };
            }
            // Links and unverified sources have no regular local item stamp.
            let route = if target.is_directory() {
                "--files"
            } else {
                "--inspect"
            };
            workspace::spawn_component(route, Some(target.path()))
        });
    }

    pub(super) fn duplicate_window(&mut self, win: &Window) {
        let location = &self.pane().location;
        let origin = location.listing.origin;
        if let Some(path) = location.folder()
            && matches!(origin, new_win::files::FolderOrigin::Local(_))
        {
            let path = path.to_owned();
            self.submit_open(win, move || {
                workspace::reveal(&origin.checked_folder(path)?)
            });
        } else {
            launch(win, "--files", location.folder());
        }
    }

    pub(super) fn open_ready(
        &mut self,
        win: &Window,
        origin: std::sync::Weak<Listing>,
        result: io::Result<()>,
    ) {
        self.launching = false;
        self.enable_picture_actions(win);
        let Err(e) = result else { return };
        if matches!(
            e.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::InvalidData
        ) {
            if origin.ptr_eq(&Arc::downgrade(&self.pane().location.listing)) && self.pane().ready()
            {
                self.pane_mut().message = win.tr(NEEDS_REFRESH.0, NEEDS_REFRESH.1).into();
                self.detail(win);
            }
            // A recent file can have been replaced by its newer version.
            self.renew_folders();
            return;
        }
        win.error(&format!(
            "{} {}",
            win.tr("Could not open the item.", "Не вдалося відкрити об’єкт."),
            win.why(&e)
        ));
    }

    pub(super) fn selected_folder(&self, win: &Window) -> Option<local::Listed> {
        let pane = self.pane();
        if !pane.ready() || pane.selected() != win.selection(self.list()) {
            return None;
        }
        pane.listed().filter(local::Listed::is_directory)
    }
}
