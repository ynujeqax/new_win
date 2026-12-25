//! A folder pinned to Start from the menus of Files. The list belongs to
//! Start and is separate from the folders pinned here.
use super::*;
use crate::workspace::window::Menu;
use new_win::start::{App, settings::Store};

/// Only in menus.
pub(super) const PIN: u16 = 19_980;
pub(super) const UNPIN: u16 = PIN + 1;

/// Read again just before the change, because Start changes the list too.
fn change(store: &Store, app: &App, add: bool) -> io::Result<()> {
    let old = store.load()?;
    if old.damaged {
        // Start itself says so and offers a way out.
        return Err(io::ErrorKind::InvalidData.into());
    }
    if old.settings.pin_index(app).is_some() == add {
        return Ok(());
    }
    store.save_start(&old, &old.settings.toggled(app))?;
    Ok(())
}

impl Files {
    fn start_store(&self) -> Option<Store> {
        self.size_store().map(|store| Store(store.0))
    }

    /// Nothing is offered for a network folder or while the list cannot be read.
    pub(super) fn start_command(&self, win: &Window, menu: &mut Menu, folder: &Path) {
        let Some(app) = App::for_folder(folder) else {
            return;
        };
        let Some(Ok(saved)) = self.start_store().map(|store| store.load()) else {
            return;
        };
        if saved.damaged {
            return;
        }
        let (id, name, mark) = if saved.settings.pin_index(&app).is_some() {
            (
                UNPIN,
                win.tr("Unpin from Start", "Відкріпити від меню «Пуск»"),
                "\u{e77a}",
            )
        } else {
            (
                PIN,
                win.tr("Pin to Start", "Закріпити в меню «Пуск»"),
                "\u{e718}",
            )
        };
        menu.action(id, name).mark(mark);
    }

    pub(super) fn change_start(&mut self, win: &Window, folder: &Path, add: bool) {
        let started =
            App::for_folder(folder)
                .zip(self.start_store())
                .is_some_and(|(app, store)| {
                    self.jobs
                        .submit(move || Reply::Start(add, change(&store, &app, add)))
                });
        if !started {
            self.start_changed(win, add, Err(io::ErrorKind::Other.into()));
        }
    }

    pub(super) fn start_changed(&mut self, win: &Window, add: bool, result: io::Result<()>) {
        self.pane_mut().message = match (result, add) {
            (Ok(()), true) => win.tr("Pinned to Start", "Закріплено в меню «Пуск»"),
            (Ok(()), false) => win.tr("Unpinned from Start", "Відкріплено від меню «Пуск»"),
            (Err(_), _) => win.tr(
                "Start could not be changed. Try again.",
                "Не вдалося змінити меню «Пуск». Спробуйте ще раз.",
            ),
        }
        .into();
        self.detail(win);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Duration};

    struct Sample(PathBuf);
    impl Drop for Sample {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_folder_goes_to_start_and_comes_back() -> Result<()> {
        let root = std::env::temp_dir().join(format!("nw-start-pin-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let folder = root.join("Мої файли");
        fs::create_dir_all(&folder)?;
        let sample = Sample(root);
        let mut win = Window::isolated(Surface::Files)?;
        let mut f = Files::new(&mut win, folder.clone(), Vec::new())?;
        let labels = |f: &Files, path: &Path| {
            let mut menu = Menu::default();
            f.start_command(&win, &mut menu, path);
            menu.labels().concat()
        };
        assert_eq!(labels(&f, &folder), "", "no profile");
        let store = Store(sample.0.join("profile"));
        f.sizes.store = Some(new_win::files::sizes::Store(store.0.clone()));
        assert_eq!(labels(&f, Path::new(r"\\server\share")), "");

        let app = App::for_folder(&folder).unwrap();
        for (add, label, message) in [
            (true, "Pin to Start", "Pinned to Start"),
            (false, "Unpin from Start", "Unpinned from Start"),
        ] {
            assert_eq!(labels(&f, &folder), label);
            f.change_start(&win, &folder, add);
            for _ in 0..500 {
                f.ready(&win);
                if f.pane().message == message {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(f.pane().message, message);
            let settings = store.load()?.settings;
            assert_eq!(settings.pin_index(&app).is_some(), add);
            // The same wish again, as after a change in Start, is no error.
            change(&store, &app, add)?;
            assert_eq!(store.load()?.settings, settings);
        }

        // Files never replaces settings that cannot be read.
        for file in fs::read_dir(&store.0)? {
            let path = file?.path();
            if path.extension().is_none_or(|e| e != "lock") {
                fs::write(path, "damaged")?;
            }
        }
        assert!(store.load()?.damaged);
        assert_eq!(labels(&f, &folder), "");
        assert!(change(&store, &app, true).is_err() && store.load()?.damaged);
        Ok(())
    }
}
