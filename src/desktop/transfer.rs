//! File picking stays on the STA. Validation, loading and writing happen in a worker.
//! The exact data shown in the import summary is committed under the normal store lock.
use super::*;
use new_win::{
    native::dialog,
    start::settings::transfer::{self, Config},
};
use std::path::PathBuf;

pub(super) fn options(uk: bool) -> [(usize, &'static str); 3] {
    let tr = |en, ua| if uk { ua } else { en };
    [
        (
            5,
            tr(
                "Export saved preferences…",
                "Експортувати збережені налаштування…",
            ),
        ),
        (6, tr("Import preferences…", "Імпортувати налаштування…")),
        (
            7,
            tr(
                "Restore previous preferences…",
                "Повернути попередні налаштування…",
            ),
        ),
    ]
}

enum Operation {
    Export,
    Import,
    Restore,
}

fn duplicate_group_message(export: bool, uk: bool) -> &'static str {
    match (export, uk) {
        (true, true) => {
            "У «Пуску» повторюються назви груп. Дайте групам різні назви, збережіть зміни й повторіть експорт. Регістр літер не враховується. Файл не змінено."
        }
        (true, false) => {
            "Start group names must be unique, ignoring case. Rename the groups, save your changes and export again. The file is unchanged."
        }
        (false, true) => {
            "У файлі повторюються назви груп без урахування регістру. Виправте назви в копії файла або заново експортуйте виправлений профіль і повторіть імпорт. Ваші налаштування не змінено."
        }
        (false, false) => {
            "The file contains duplicate group names, ignoring case. Fix the names in a copy or export the corrected profile again, then retry the import. Your settings are unchanged."
        }
    }
}

/// What comes from a file or from the time before the last change.
fn summary(config: &Config, missing: usize, uk: bool) -> String {
    let pins = &config.settings.pins;
    let groups = pins.iter().filter(|p| p.group().is_some()).count();
    let bar = config.taskbar.as_ref().map(|pins| pins.0.len());
    let tr = |en, ua| if uk { ua } else { en };
    let mut lines = vec![
        tr(
            "These settings, groups and pins replace the present ones.\n",
            "Ці параметри, групи й закріплення замінять теперішні.\n",
        )
        .to_owned(),
        format!("{}: {}", tr("Pins", "Закріплень"), pins.len()),
        format!("{}: {groups}", tr("Groups", "Груп")),
    ];
    if missing > 0 {
        let name = tr("Apps not on this PC", "Програм, яких немає на цьому ПК");
        lines.push(format!("{name}: {missing}"));
    }
    lines.push(match bar {
        Some(count) => format!(
            "{}: {count}",
            tr("Apps on the taskbar", "Програм на панелі")
        ),
        None => tr(
            "The apps on the taskbar stay as they are.",
            "Програми на панелі не зміняться.",
        )
        .to_owned(),
    });
    lines.push(
        tr(
            "\nYou can go back to the present settings until the next change.",
            "\nПовернути теперішні налаштування можна до наступної зміни.",
        )
        .to_owned(),
    );
    lines.join("\n")
}

impl Ui {
    pub(super) fn transfer(&mut self, action: i32) {
        let op = match action {
            5 => Operation::Export,
            6 => Operation::Import,
            7 => Operation::Restore,
            _ => return,
        };
        if self.busy() {
            return;
        }
        let uk = self.editor_language() == Language::Ukrainian;
        let Some(store) = self.store.clone() else {
            self.notice = Notice::NoAccess;
            return;
        };
        let save = matches!(op, Operation::Export);
        if matches!(op, Operation::Restore) {
            self.saving = self.worker(move || Reply::Import(store.replaced()));
        } else {
            let path = self
                .window
                .modal(|owner| dialog::preferences(owner, save, uk));
            match path {
                Some(Ok(Some(path))) => self.transfer_file(path, save),
                Some(Err(_)) => return self.transfer_error(None, save),
                _ => return,
            }
        }
        if self.saving {
            self.notice = Notice::Saving;
        } else {
            self.notice = Notice::SaveFailed;
        }
    }

    fn transfer_file(&mut self, path: PathBuf, export: bool) {
        self.saving = if export {
            let Some(store) = self.store.clone() else {
                return;
            };
            self.worker(move || {
                let config = store.config();
                Reply::Export(config.and_then(|config| transfer::export(&path, &config)))
            })
        } else {
            self.worker(move || Reply::Import(transfer::import(&path)))
        }
    }

    fn transfer_error(&self, error: Option<&io::Error>, export: bool) {
        if !self.closing {
            let uk = self.editor_language() == Language::Ukrainian;
            let title = match (export, uk) {
                (true, true) => "Не вдалося експортувати налаштування",
                (true, false) => "Preferences were not exported",
                (false, true) => "Не вдалося імпортувати налаштування",
                (false, false) => "Preferences were not imported",
            };
            self.window
                .inform(title, self.transfer_error_text(error, export), true);
        }
    }

    fn transfer_error_text(&self, error: Option<&io::Error>, export: bool) -> &'static str {
        let uk = self.editor_language() == Language::Ukrainian;
        match (error.map(io::Error::kind), uk) {
            _ if error.is_some_and(transfer::is_duplicate_group_name) => {
                duplicate_group_message(export, uk)
            }
            (Some(io::ErrorKind::Unsupported), true) => {
                "Цей файл створила новіша new_win. Оновіть програму, щоб його відкрити. Збережені параметри не змінено."
            }
            (Some(io::ErrorKind::Unsupported), false) => {
                "A newer new_win made this file. Update the program to open it. Saved preferences were not changed."
            }
            (Some(io::ErrorKind::NotFound), true) => "Файл або попередню копію не знайдено.",
            (Some(io::ErrorKind::NotFound), false) => {
                "The file or the previous copy was not found."
            }
            (_, true) => {
                "Перевірте доступ до файла і формат .newwin. Збережені параметри не змінено."
            }
            (_, false) => {
                "Check file access and the .newwin format. Saved preferences were not changed."
            }
        }
    }

    fn import(&mut self, next: Config) {
        self.save_with(
            next.settings.clone(),
            Notice::Imported,
            move |store, initial| store.apply(initial, &next),
        );
    }

    pub(super) fn exported(&mut self, result: io::Result<()>) {
        self.saving = false;
        self.reset_notice();
        if self.closing {
            return;
        }
        match result {
            Ok(()) => {
                let (title, body) = if self.editor_language() == Language::Ukrainian {
                    (
                        "Налаштування експортовано",
                        "У файлі є параметри, групи й закріплення. Вони можуть містити шляхи з цього ПК. Історії у файлі немає.",
                    )
                } else {
                    (
                        "Preferences exported",
                        "The file has the settings, groups and pins, which may contain paths of this PC. The history is not in it.",
                    )
                };
                self.window.inform(title, body, false);
            }
            Err(e) => self.transfer_error(Some(&e), true),
        }
    }

    pub(super) fn imported(&mut self, result: io::Result<Config>) {
        self.saving = false;
        self.reset_notice();
        if self.closing {
            return;
        }
        let next = match result {
            Ok(data) => data,
            Err(e) => {
                self.transfer_error(Some(&e), false);
                return;
            }
        };
        let missing = next
            .settings
            .pins
            .iter()
            .flat_map(|p| p.members())
            .filter(|a| !self.menu.catalog().available(a))
            .count();
        let uk = self.editor_language() == Language::Ukrainian;
        let title = if uk {
            "Замінити налаштування?"
        } else {
            "Replace your preferences?"
        };
        let action = if uk { "Замінити" } else { "Replace" };
        if self
            .window
            .confirm(uk, title, &summary(&next, missing, uk), action)
        {
            self.import(next);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_group_notice_uses_the_editor_language_without_saving_the_draft() -> Result<()> {
        use std::fs;

        let dir = std::env::temp_dir().join(format!("nw-transfer-ui-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("copy.newwin");
        let app = |id: &str| App {
            id: id.into(),
            name: id.into(),
        };
        let (one, _) = Settings::default()
            .create_group(&app("first"), "Work")
            .unwrap();
        assert!(one.create_group(&app("second"), "work").is_none());
        let (two, _) = one.create_group(&app("second"), "Play").unwrap();
        let two = Config {
            settings: two,
            taskbar: None,
        };
        transfer::export(&path, &two)?;
        let data = fs::read_to_string(&path)?;
        fs::write(&path, data.replace("Play", "work"))?;
        let error = transfer::import(&path).unwrap_err();
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;

        let mut ui = Ui::new()?;
        ui.menu.settings.language = Language::English;
        let old = ui.menu.settings.clone();
        ui.open_editor();
        assert!(
            ui.transfer_error_text(Some(&error), false)
                .contains("retry the import")
        );
        assert!(
            ui.transfer_error_text(Some(&error), true)
                .contains("export again")
        );
        ui.editor_action(LANGUAGE);
        assert!(
            ui.transfer_error_text(Some(&error), false)
                .contains("повторіть імпорт")
        );
        assert!(
            ui.transfer_error_text(Some(&error), true)
                .contains("повторіть експорт")
        );
        ui.saving = true;
        ui.imported(Err(error));
        assert!(!ui.saving && ui.menu.settings == old && ui.editor.is_some());
        ui.editor_action(ALL);
        assert!(
            ui.transfer_error_text(None, false)
                .contains("Check file access")
        );
        Ok(())
    }

    #[test]
    fn dismissing_before_import_confirmation_never_changes_data() -> Result<()> {
        let mut ui = Ui::new()?;
        let old = ui.menu.settings.clone();
        for id in [5, 6, 7] {
            ui.transfer(id);
            assert!(matches!(ui.notice, Notice::NoAccess) && !ui.saving);
        }
        let mut candidate = Config::default();
        candidate.settings.language = Language::Ukrainian;
        ui.saving = true;
        ui.imported(Ok(candidate.clone()));
        assert!(!ui.saving && ui.menu.settings == old);
        ui.closing = true;
        ui.imported(Ok(candidate));
        assert!(!ui.saving && ui.menu.settings == old);
        Ok(())
    }
}
