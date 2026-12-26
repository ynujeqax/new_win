//! Selecting a search result (arrow / keyboard) never invokes its primary action.
use super::*;
use new_win::start::search::{Reason, retyped};
use windows::Win32::UI::Controls::EM_REPLACESEL;

#[cfg(test)]
mod paging;

impl Ui {
    /// A visible row may be reused after a refresh or a layout change.
    /// An action can still own a result that has scrolled off the page.
    pub(super) fn update_targets(&mut self, update: impl FnOnce(&mut Self)) {
        let id = self.next_focus.unwrap_or_else(|| self.window.focus_id());
        if self.editor.is_some() || self.group.is_some() || self.power.open() || self.log.open {
            return update(self);
        }
        let Some(target) = self.activation(id) else {
            return update(self);
        };
        // Shift+Tab can focus the arrow of a different row. Only move a
        // control with the selection when it already belongs to that result.
        let base = match id {
            FIRST..SORT => Some(FIRST),
            PIN..POWER => Some(PIN),
            _ => None,
        }
        .filter(|&base| self.menu.selected_slot() == Some(usize::from(id - base)));
        if self.menu.searches_names() {
            self.menu.remember_selection();
        }
        // A catalog reload can also reset file results. Until the outer update
        // resolves its target, the old row is unsafe for a nested update.
        self.next_focus = Some(EDIT);
        update(self);
        let next = match base {
            Some(base) => self.menu.selected_slot().map_or(EDIT, |i| base + i as u16),
            None => id,
        };
        self.next_focus = Some(
            if !self.menu.lost_selection() && self.activation(next).as_ref() == Some(&target) {
                next
            } else {
                EDIT
            },
        );
    }

    pub(super) fn choose_result(&mut self, index: usize, actions: bool) {
        if let Some(i) = self.menu.choose(index, actions) {
            if matches!(self.notice, Notice::Choose | Notice::NameChanged) {
                self.reset_notice();
            }
            self.next_focus = Some(if actions { PRIMARY } else { FIRST + i as u16 });
        }
    }

    pub(super) fn leave_actions(&mut self) {
        if let Some(i) = self.menu.leave_actions() {
            self.next_focus = Some(FIRST + i as u16);
        }
    }

    pub(super) fn result_action(&mut self, id: u16) -> bool {
        if self.menu.view() != View::Results || self.menu.calculation().is_some() {
            return false;
        }
        if (PIN..POWER).contains(&id) {
            self.choose_result((id - PIN) as usize, true);
            return true;
        }
        if id == ALL && self.menu.details() {
            self.leave_actions();
            return true;
        }
        if !(ALTERNATIVE..=MORE_ACTIONS).contains(&id) {
            return false;
        }
        let Some(target) = self.slot_for(id) else {
            return true;
        };
        if id == ALTERNATIVE {
            let retyped = match target {
                Slot::App { reason, .. } | Slot::Command(_, reason) | Slot::Window(_, reason)
                    if reason == Reason::Layout =>
                {
                    retyped(self.menu.query())
                }
                _ => None,
            };
            let suggestion = match target {
                _ if retyped.is_some() => retyped.as_ref().map_or("", |(text, _)| text),
                Slot::App { app, .. } => &app.name,
                Slot::Command(c, _) => c.name(self.menu.settings.language),
                Slot::Window(task, _) => task.label(),
                Slot::Name(_) | Slot::Group(_) | Slot::Site(_) | Slot::Timer(_) => return true,
            };
            let suggestion = suggestion.to_owned();
            self.replace_query(&suggestion);
            return true;
        }
        match target {
            Slot::App { app, .. } => {
                let app = app.clone();
                match id {
                    PRIMARY => self.launch(app),
                    SECONDARY => self.pin(&app),
                    RELATED | PATH_ALT => {
                        let command = if id == RELATED {
                            source::ELEVATED
                        } else {
                            source::LOCATION
                        };
                        let source = self.sources.get(&app.id).cloned().flatten();
                        self.source_command(command, &app, source);
                    }
                    MORE_ACTIONS => {
                        if let Some(i) = self.menu.leave_actions() {
                            self.next_focus = Some(FIRST + i as u16);
                            if self.redraw().is_ok() {
                                let _ = self.context(FIRST + i as u16);
                            }
                        }
                    }
                    _ => {}
                }
            }
            Slot::Command(command, _) => {
                if id == PRIMARY {
                    self.run(command);
                } else if id == SECONDARY
                    && let Some(app) = App::for_command(command)
                {
                    self.pin(&app);
                }
            }
            Slot::Window(..) | Slot::Site(_) | Slot::Timer(_) => {
                if id == PRIMARY {
                    self.go(id);
                }
            }
            Slot::Name(_) | Slot::Group(_) => {}
        }
        true
    }

    /// One change of the field, which Ctrl+Z takes back.
    fn replace_query(&mut self, text: &str) {
        if text.encode_utf16().count() > 512 {
            self.notice = Notice::PasteLimit;
            return;
        }
        let value = windows::core::HSTRING::from(text);
        let edit = self.window.child(EDIT);
        self.log.typed = false;
        self.log.input = None;
        unsafe {
            SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            SendMessageW(
                edit,
                EM_REPLACESEL,
                Some(WPARAM(1)),
                Some(LPARAM(value.as_ptr() as isize)),
            );
        }
        self.next_focus = Some(EDIT);
    }

    /// The rows under the answer to a sum.
    pub(super) fn answer_tool(&mut self, id: u16) -> bool {
        if self.menu.calculation().is_none() {
            return false;
        }
        match id {
            SECONDARY => self.perform(|| shell::run_command(Command::Calculator)),
            RELATED => {
                let uk = self.menu.settings.language == Language::Ukrainian;
                self.replace_query(if uk {
                    "1 ГіБ у МіБ"
                } else {
                    "1 GiB in MiB"
                });
                // The number is the part to type over.
                let edit = self.window.child(EDIT);
                unsafe {
                    SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(1)));
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn result_key(&mut self, key: VIRTUAL_KEY, id: u16) {
        if matches!(self.notice, Notice::Choose | Notice::NameChanged) {
            self.reset_notice();
        }
        let actions = (PRIMARY..=MORE_ACTIONS).contains(&id);
        let arrow = (PIN..POWER).contains(&id);
        if actions || (id == EDIT && self.menu.details()) {
            match key {
                VK_LEFT => self.leave_actions(),
                VK_DOWN | VK_UP => {
                    let list: Vec<_> = self
                        .window
                        .order
                        .iter()
                        .copied()
                        .filter(|v| (PRIMARY..=MORE_ACTIONS).contains(v))
                        .collect();
                    let pos = list.iter().position(|v| *v == id).unwrap_or(0);
                    let i = if key == VK_UP {
                        pos.checked_sub(1)
                    } else {
                        Some(pos + 1)
                    };
                    self.next_focus = Some(
                        i.and_then(|i| list.get(i).copied())
                            .unwrap_or(if key == VK_UP { EDIT } else { ALL }),
                    );
                }
                _ => {}
            }
            return;
        }
        if self.menu.visible() == 0 {
            let offer = self.window.order.contains(&MY_FILES);
            self.next_focus = Some(match id {
                EDIT if offer => MY_FILES,
                MY_FILES if key == VK_DOWN => ALL,
                EDIT => ALL,
                _ => EDIT,
            });
            return;
        }
        let row = if arrow {
            id - PIN
        } else if (FIRST..SORT).contains(&id) {
            id - FIRST
        } else {
            self.choose_result(
                if key == VK_UP {
                    self.menu.visible() - 1
                } else {
                    0
                },
                false,
            );
            return;
        } as usize;
        if key == VK_RIGHT || key == VK_LEFT {
            self.choose_result(row, key == VK_RIGHT);
            return;
        }
        let last = row + 1 == self.menu.visible() && self.menu.page() + 1 == self.menu.pages();
        if key == VK_UP && row == 0 && self.menu.page() == 0 {
            self.next_focus = Some(EDIT);
        } else if key == VK_DOWN && last {
            self.next_focus = Some(ALL);
        } else {
            self.menu.choose(row, false);
            let delta = match key {
                VK_UP => -1,
                VK_DOWN => 1,
                VK_HOME => isize::MIN,
                VK_END => isize::MAX,
                _ => 0,
            };
            self.next_focus = self.menu.step_result(delta).map(|i| FIRST + i as u16);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::start::menu::Layout;
    fn sample(w: i32, h: i32, q: &str) -> Result<Ui> {
        let mut ui = Ui::new()?;

        ui.menu.resize(Layout::fit(w + 24, h + 24));
        ui.menu.replace_catalog(Index::new(vec![App {
            id: "warp-id".into(),
            name: "Warp".into(),
        }]));

        ui.icon_request = true;

        ui.window.set_query(q)?;

        ui.drain()?;
        Ok(ui)
    }
    #[test]
    fn composition_waits_for_commit_and_clear_restores_origin() -> Result<()> {
        use new_win::start::groups::{Group, Pin};
        let mut ui = Ui::new()?;
        ui.menu.settings.pins = vec![Pin::Group(Group {
            id: 1,
            name: "Work".into(),
            members: vec![App {
                id: "test".into(),
                name: "Test".into(),
            }],
        })];
        ui.redraw()?;
        ui.search_origin = ui.activation(FIRST);
        let edit = ui.window.child(EDIT);
        unsafe {
            SendMessageW(edit, WM_IME_STARTCOMPOSITION, None, None);
        }
        ui.window.set_query("пров")?;
        ui.drain()?;
        assert!(ui.composing);
        assert_eq!(ui.menu.query(), "");
        unsafe {
            SendMessageW(edit, WM_IME_ENDCOMPOSITION, None, None);
        }
        ui.drain()?;
        assert!(!ui.composing);
        assert_eq!(ui.menu.query(), "пров");
        assert!(!ui.log.typed && !ui.launching);
        ui.window.clear();
        ui.sync_query();
        assert_eq!(ui.next_focus, Some(FIRST));
        assert_eq!(ui.menu.view(), View::Home);
        Ok(())
    }

    #[test]
    fn choosing_the_arrow_and_related_destinations_never_auto_launches() -> Result<()> {
        let mut ui = sample(640, 424, "display")?;
        assert!(ui.window.order.contains(&PRIMARY));
        assert!(ui.window.order.contains(&(FIRST + 3)));
        ui.act(PIN + 1);
        assert!(matches!(
            ui.menu.selected(),
            Some(Slot::Command(Command::AdvancedDisplay, _))
        ));
        assert!(!ui.launching && !ui.saving);
        ui.result_key(VK_LEFT, PRIMARY);
        assert_eq!(ui.next_focus, Some(FIRST + 1));
        ui.result_key(VK_HOME, FIRST + 1);
        assert_eq!(ui.menu.selected_slot(), Some(0));
        Ok(())
    }
    #[test]
    fn the_rows_under_a_sum_lead_to_units_and_keys_walk_over_them() -> Result<()> {
        let mut ui = sample(640, 424, "2+2")?;
        for (id, next) in [(EDIT, COPY), (COPY, SECONDARY), (SECONDARY, RELATED)] {
            assert_eq!(ui.answer_step(VK_DOWN, id), next);
            assert_eq!(ui.answer_step(VK_UP, next), id);
        }
        assert_eq!(ui.answer_step(VK_DOWN, RELATED), EDIT);
        ui.act(RELATED);
        ui.drain()?;
        assert_eq!(ui.menu.query(), "1 GiB in MiB");
        assert_eq!(
            ui.menu.calculation().unwrap().as_ref().unwrap().number,
            "1024"
        );
        assert!(ui.window.order.contains(&COPY_NUMBER) && ui.window.order.contains(&SECONDARY));
        assert!(!ui.window.order.contains(&RELATED) && !ui.launching);
        Ok(())
    }
    #[test]
    fn compact_arrow_back_and_undoing_suggestion_leave_no_side_effect() -> Result<()> {
        let mut ui = sample(410, 410, "winver")?;
        assert!(!ui.window.order.contains(&PRIMARY));

        ui.act(PIN);
        ui.redraw()?;
        assert!(ui.window.order.contains(&PRIMARY));
        assert!(!ui.window.order.contains(&FIRST));

        ui.act(ALL);
        assert_eq!(ui.menu.query(), "winver");
        assert!(!ui.menu.details() && !ui.launching);

        drop(ui);

        let mut ui = sample(640, 424, "цфкз")?;
        assert!(ui.window.order.contains(&ALTERNATIVE));

        ui.act(ALTERNATIVE);
        ui.drain()?;

        assert_eq!(ui.menu.query(), "warp");
        unsafe {
            SendMessageW(ui.window.child(EDIT), WM_UNDO, None, None);
        }
        ui.drain()?;

        assert_eq!(ui.menu.query(), "цфкз");
        assert!(!ui.launching && !ui.log.typed);
        Ok(())
    }
}
