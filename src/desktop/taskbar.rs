//! Pinning a program to the taskbar from Start, also one that is closed. The
//! list belongs to the bar and is separate from the pins of Start.
use super::*;
use new_win::{
    native::tasks::{
        self,
        pins::{self, Pins},
    },
    taskbar::layout::MAX_BUTTONS,
};

fn pinned(pins: &Pins, app: &App) -> bool {
    pins.0.iter().any(|pin| pin.id == app.id)
}

/// Read again just before the change, because the bar changes the list too.
fn change(store: &pins::Store, app: &App, add: bool) -> Notice {
    let Ok(old) = store.load() else {
        return Notice::SaveFailed;
    };
    let mut next = old.clone();
    if add {
        let Some(pin) = shell::pin_entry(app) else {
            return Notice::TaskbarUnknown;
        };
        // The bar may know the same program without its entry in Windows.
        if !next.0.iter().any(|p| p.app == pin.app) {
            if next.0.len() >= MAX_BUTTONS {
                return Notice::TaskbarFull;
            }
            next.0.push(pin);
        }
    } else {
        next.0.retain(|pin| pin.id != app.id);
    }
    match store.save(&next) {
        Ok(()) if add => Notice::TaskbarPinned,
        Ok(()) => Notice::TaskbarUnpinned,
        Err(_) => Notice::SaveFailed,
    }
}

impl Ui {
    fn taskbar_store(&self) -> Option<pins::Store> {
        Some(pins::Store::new(self.store.as_ref()?.0.clone()))
    }

    /// The command for the menu of a program and whether it adds the program.
    /// Nothing is offered while the list cannot be read or the program is gone.
    pub(super) fn taskbar_command(&self, app: &App) -> Option<(bool, &'static str)> {
        let add = !pinned(&self.taskbar_store()?.load().ok()?, app);
        if add && self.menu.catalog().position(app).is_none() {
            return None;
        }
        let uk = self.menu.settings.language == Language::Ukrainian;
        let label = match (add, uk) {
            (true, false) => "Pin to taskbar",
            (true, true) => "Закріпити на панелі завдань",
            (false, false) => "Unpin from taskbar",
            (false, true) => "Відкріпити від панелі завдань",
        };
        Some((add, label))
    }

    pub(super) fn change_taskbar(&mut self, app: App, add: bool) {
        if self.busy() {
            return;
        }
        let Some(store) = self.taskbar_store() else {
            return;
        };
        self.saving = self.worker(move || {
            let notice = change(&store, &app, add);
            if !cfg!(test) {
                tasks::notify_pins();
            }
            Reply::Taskbar(notice)
        });
        self.notice = if self.saving {
            Notice::Saving
        } else {
            Notice::SaveFailed
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasks::{AppKey, pins::Pin};

    #[test]
    fn the_command_follows_the_list_and_never_makes_a_second_pin() -> Result<()> {
        let folder = std::env::temp_dir().join(format!("new_win-taskbar-{}", std::process::id()));
        let store = pins::Store::new(folder.clone());
        let app = App {
            id: "Test.Entry".into(),
            name: "Test".into(),
        };
        let mut ui = Ui::new()?;
        assert_eq!(ui.taskbar_command(&app), None, "no profile");
        ui.store = Some(Store(folder.clone()));
        assert_eq!(ui.taskbar_command(&app), None, "not installed");
        ui.menu.replace_catalog(Index::new(vec![app.clone()]));
        assert_eq!(ui.taskbar_command(&app), Some((true, "Pin to taskbar")));

        // An entry that Windows does not know changes nothing.
        assert_eq!(change(&store, &app, true), Notice::TaskbarUnknown);
        assert_eq!(store.load().unwrap(), Pins::default());

        let mut pins = Pins::default();
        pins.0.push(Pin {
            app: AppKey::Image(r"C:\no such folder\test.exe".into()),
            id: app.id.clone(),
            name: app.name.clone(),
        });
        store.save(&pins).unwrap();
        assert_eq!(ui.taskbar_command(&app).map(|c| c.0), Some(false));

        // The answer comes through the same way as from the real worker.
        ui.change_taskbar(app.clone(), false);
        assert!(ui.busy());
        let reply = ui.rx.recv().unwrap();
        ui.receive(reply);
        assert!(!ui.busy() && ui.notice == Notice::TaskbarUnpinned);
        assert_eq!(store.load().unwrap(), Pins::default());
        std::fs::remove_dir_all(folder).unwrap();
        Ok(())
    }

    /// Only a temporary list changes.
    #[test]
    #[ignore = "reads the programs installed in Windows"]
    fn live_a_closed_program_gets_one_pin() {
        let folder = std::env::temp_dir().join(format!("new_win-closed-{}", std::process::id()));
        let store = pins::Store::new(folder.clone());
        let apps = shell::scan().unwrap().apps;
        let app = apps.iter().find(|app| shell::pin_entry(app).is_some());
        let app = app.expect("a program with a file");
        for _ in 0..2 {
            assert_eq!(change(&store, app, true), Notice::TaskbarPinned);
            let pins = store.load().unwrap();
            assert_eq!(pins.0.len(), Pins::default().0.len() + 1);
            assert!(pinned(&pins, app));
        }
        assert_eq!(change(&store, app, false), Notice::TaskbarUnpinned);
        assert_eq!(store.load().unwrap(), Pins::default());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
