//! Commands that need the file of a program: a start with administrator rights
//! and its folder.
use super::*;
use shell::Source;

pub(super) const ELEVATED: u16 = 9;
pub(super) const LOCATION: u16 = 10;

impl Ui {
    /// Items for the menu of a program, only those that can work for it.
    pub(super) fn source_items(&self, source: Option<&Source>) -> Vec<(usize, &'static str)> {
        let uk = self.menu.settings.language == Language::Ukrainian;
        let tr = |en, local| if uk { local } else { en };
        let mut items = Vec::new();
        if let Some(source) = source {
            if source.can_elevate() {
                let label = tr("Run as administrator", "Запустити від імені адміністратора");
                items.push((usize::from(ELEVATED), label));
            }
            let label = tr("Open file location", "Відкрити розташування файла");
            items.push((usize::from(LOCATION), label));
        }
        items
    }

    /// Asks about the programs among the results without holding the picture.
    /// Their icons come first.
    pub(super) fn request_sources(&mut self) {
        if self.menu.view() != View::Results || self.icon_request || self.closing {
            return;
        }
        let shown = (0..self.menu.visible()).filter_map(|i| self.menu.slot(i));
        let unknown: Vec<_> = shown
            .chain(self.menu.selected())
            .filter_map(Slot::app)
            .filter(|app| self.asked.insert(app.id.clone()))
            .cloned()
            .collect();
        if !unknown.is_empty() {
            self.worker(move || {
                let found = unknown.into_iter().map(|app| (shell::source(&app), app.id));
                Reply::Sources(found.map(|(source, id)| (id, source)).collect())
            });
        }
    }

    /// Whether this reply can change the picture. What it says about programs
    /// that are not selected is only kept.
    pub(super) fn shows(&self, reply: &Reply) -> bool {
        let Reply::Sources(found) = reply else {
            return true;
        };
        let Some(Slot::App { app, .. }) = self.menu.selected() else {
            return false;
        };
        found.iter().any(|(id, _)| *id == app.id)
    }

    /// The commands of the selected program beside the list. Until Windows has
    /// answered there are none, so that they do not change places.
    pub(super) fn place_source(&self, frame: &mut Frame) {
        let Some(Slot::App { app, .. }) = self.menu.selected() else {
            return;
        };
        let place = |id| frame.controls.iter().position(|c| c.id == id);
        let Some(first) = place(SECONDARY) else {
            return;
        };
        let last = place(MORE_ACTIONS).unwrap_or(first);
        let mut rows: Vec<_> = frame.controls.drain(first..=last).collect();
        let Some(source) = self.sources.get(&app.id) else {
            return;
        };
        let (x, top, w, h) = rows[0].bounds;
        for (n, (command, label)) in self.source_items(source.as_ref()).into_iter().enumerate() {
            let elevated = command == usize::from(ELEVATED);
            let (id, mark) = if elevated {
                (RELATED, "\u{e83d}")
            } else {
                (PATH_ALT, "\u{e838}")
            };
            let mut row = view::Control::new(id, (x, top, w, h), label);
            row.kind = view::Kind::Action(mark);
            row.name = format!("{label} · {}", app.name);
            rows.insert(n, row);
        }
        // The menu of the program has everything, so its row gives way.
        let end = self.menu.height() - self.menu.settings.appearance.footer() - 24;
        rows.truncate(((end - top) / h).max(1) as usize);
        for (n, row) in rows.iter_mut().enumerate() {
            row.bounds.1 = top + h * n as i32;
        }
        frame.controls.splice(first..first, rows);
    }

    pub(super) fn source_rows(&self, source: Option<&Source>) -> impl Iterator<Item = Row> {
        self.source_items(source).into_iter().map(|(id, label)| {
            let elevated = id == usize::from(ELEVATED);
            let mark = if elevated { "\u{e83d}" } else { "\u{e838}" };
            Row::command(id, label, mark)
        })
    }

    /// True when the choice was one of these commands.
    pub(super) fn source_command(
        &mut self,
        choice: u16,
        app: &App,
        source: Option<Source>,
    ) -> bool {
        match (choice, source) {
            (ELEVATED, Some(_)) => self.launch_elevated(app.clone()),
            (LOCATION, Some(Source { file, .. })) => {
                self.perform(move || file.exists() && crate::workspace::select(&file).is_ok())
            }
            _ => return false,
        }
        true
    }

    fn launch_elevated(&mut self, app: App) {
        let owner = self.window.handle.0 as usize;
        let store = self.store.clone();
        self.submit_launch(move || match shell::launch_elevated(owner, &app) {
            Err(error) if new_win::native::run::refused(&error) => Reply::Declined,
            result => {
                if let (Ok(()), Some(store)) = (&result, store) {
                    let _ = often::record(&store.0, &app);
                }
                Reply::Launched {
                    accepted: result.is_ok(),
                    history_failed: false,
                }
            }
        });
        self.window.hold(self.launching);
    }

    /// The user said no to Windows. Start stays as it was, unless the user has
    /// gone to another window in the meantime.
    pub(super) fn declined(&mut self, in_front: bool) {
        self.launching = false;
        self.closing |= !in_front;
        self.reset_notice();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_declined_question_of_windows_leaves_start_open() -> Result<()> {
        for (in_front, closing) in [(true, false), (false, true)] {
            let mut ui = Ui::new()?;
            ui.launching = true;
            ui.notice = Notice::Launching;
            ui.declined(in_front);
            assert_eq!((ui.launching, ui.closing), (false, closing));
            assert_ne!(ui.notice, Notice::LaunchFailed);
        }
        Ok(())
    }

    #[test]
    fn a_found_program_offers_its_file_beside_the_list() -> Result<()> {
        let mut ui = Ui::new()?;
        let id = "warp-id".to_owned();
        ui.menu.resize(new_win::start::menu::Layout::fit(664, 448));
        ui.menu.replace_catalog(Index::new(vec![App {
            id: id.clone(),
            name: "Warp".into(),
        }]));
        ui.icon_request = true;
        ui.window.set_query("warp")?;
        ui.drain()?;
        let actions = |ui: &Ui| -> Vec<u16> {
            let order = ui.window.order.iter().copied();
            order
                .filter(|id| (PRIMARY..=MORE_ACTIONS).contains(id))
                .collect()
        };
        assert_eq!(actions(&ui), [PRIMARY]);
        for (file, expected) in [
            (None, vec![PRIMARY, SECONDARY, MORE_ACTIONS]),
            (
                Some(r"C:\Tools\warp.exe"),
                vec![PRIMARY, RELATED, PATH_ALT, SECONDARY],
            ),
            (
                Some(r"C:\Tools\warp.txt"),
                vec![PRIMARY, PATH_ALT, SECONDARY, MORE_ACTIONS],
            ),
        ] {
            let source = file.map(|file| {
                let mut source = Source::default();
                source.file = file.into();
                source
            });
            ui.sources.insert(id.clone(), source);
            ui.redraw()?;
            assert_eq!(actions(&ui), expected, "{file:?}");
        }
        assert!(!ui.launching);
        Ok(())
    }

    #[test]
    fn only_the_file_of_the_selected_program_changes_the_picture() -> Result<()> {
        let mut ui = Ui::new()?;
        let apps = ["warp", "warp two"].map(|id| App {
            id: id.into(),
            name: id.into(),
        });
        ui.menu.replace_catalog(Index::new(apps.into()));
        let reply =
            |ids: &[&str]| Reply::Sources(ids.iter().map(|&id| (id.into(), None)).collect());
        assert!(!ui.shows(&reply(&["warp"])));
        ui.icon_request = true;
        ui.window.set_query("warp")?;
        ui.drain()?;
        assert!(ui.shows(&reply(&["warp two", "warp"])));
        assert!(!ui.shows(&reply(&["warp two"])));
        assert!(ui.shows(&Reply::Icons(0, Vec::new())));
        Ok(())
    }

    #[test]
    fn only_a_program_with_a_file_gets_these_commands() -> Result<()> {
        let app = App {
            id: "Test.Package!App".into(),
            name: "Test".into(),
        };
        let mut ui = Ui::new()?;
        assert!(shell::source(&app).is_none());
        assert!(ui.source_items(None).is_empty());
        for choice in [ELEVATED, LOCATION, 1] {
            assert!(!ui.source_command(choice, &app, None));
        }
        assert!(!ui.launching);
        Ok(())
    }
}
