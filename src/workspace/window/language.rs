//! Persistent controls keep their bilingual captions. Refreshing a cue or
//! header never replaces the user's current edit buffer, rows or selection.
use super::*;
use new_win::start::settings::Settings;

pub(super) type Caption = (&'static str, &'static str);
/// A table with the names of its columns, and which of them hold numbers.
type Columns = (u16, &'static [Caption], &'static [usize]);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Preferences {
    pub language: Language,
    pub accent: u32,
    pub glass: bool,
    pub taskbar: new_win::taskbar::Options,
}
impl From<&Settings> for Preferences {
    fn from(s: &Settings) -> Self {
        Self {
            language: s.language,
            accent: s.appearance.color(),
            glass: s.appearance.glass,
            taskbar: s.taskbar,
        }
    }
}
impl Preferences {
    pub fn read() -> Option<Self> {
        let snapshot = Store(shell::data_dir().ok()?).load().ok()?;
        Some(Self::from(&snapshot.settings))
    }
}

#[derive(Default)]
pub(super) struct Captions {
    pub buttons: Vec<(u16, Caption)>,
    pub edits: Vec<(u16, Caption, bool)>,
    pub lists: RefCell<Vec<Columns>>,
    /// What screen readers call a control that shows no name.
    pub names: RefCell<Vec<(u16, Caption)>>,
}

impl Window {
    #[cfg(test)]
    pub(crate) fn test_language(&self, language: Language) {
        self.apply_preferences(Preferences {
            language,
            ..self.preferences.get()
        });
    }

    /// The name and the description that a screen reader gets.
    #[cfg(test)]
    pub(crate) fn test_spoken(&self, id: u16) -> Result<[String; 2]> {
        Self::test_spoken_by(self.child(id))
    }

    #[cfg(test)]
    pub(crate) fn test_spoken_by(control: HWND) -> Result<[String; 2]> {
        use windows::{
            Win32::UI::Accessibility::{AccessibleObjectFromWindow, IAccessible},
            core::Interface,
        };
        let mut object: Option<IAccessible> = None;
        unsafe {
            AccessibleObjectFromWindow(
                control,
                OBJID_CLIENT.0 as u32,
                &IAccessible::IID,
                (&raw mut object).cast(),
            )?;
            let (object, own) = (object.unwrap(), 0i32.into());
            let texts = [object.get_accName(&own), object.get_accDescription(&own)];
            Ok(texts.map(|text| text.map(|t| t.to_string()).unwrap_or_default()))
        }
    }

    /// What Narrator reads after the name of a control.
    #[cfg(test)]
    pub(crate) fn test_help(&self, id: u16) -> Result<String> {
        use windows::Win32::{
            System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
            UI::Accessibility::{CUIAutomation, IUIAutomation},
        };
        unsafe {
            let reader: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let control = reader.ElementFromHandle(self.child(id))?;
            Ok(control.CurrentHelpText()?.to_string())
        }
    }

    pub fn localized_button(&mut self, id: u16, title: Caption) -> Result<()> {
        self.button(id, self.tr(title.0, title.1))?;
        self.captions.buttons.push((id, title));
        Ok(())
    }

    pub(super) fn edit_caption(&self, id: u16, text: Caption, preview: bool) {
        let handle = self.child(id);
        let cue = HSTRING::from(self.tr(text.0, text.1));
        if !preview {
            send(handle, EM_SETCUEBANNER, 1, cue.as_ptr() as isize);
        }
        self.call(id, Some(cue.to_string()));
    }

    /// A name for screen readers in place of the text of the control.
    pub(super) fn call(&self, id: u16, name: Option<String>) {
        // This could make the control, which gives it a name as well.
        let child = self.child(id);
        let mut called = self.called.borrow_mut();
        let Some(annotations) = &self.annotations else {
            return;
        };
        if called.get(&id) == name.as_ref() {
            return;
        }
        let object = OBJID_CLIENT.0 as u32;
        unsafe {
            let _ = match &name {
                Some(name) => {
                    let name = HSTRING::from(name);
                    annotations.SetHwndPropStr(child, object, 0, PROPID_ACC_NAME, &name)
                }
                None => annotations.ClearHwndProps(child, object, 0, &[PROPID_ACC_NAME]),
            };
        }
        match name {
            Some(name) => called.insert(id, name),
            None => called.remove(&id),
        };
    }

    /// A table has no caption of its own, so screen readers get this name.
    pub fn name_table(&self, id: u16, name: Caption) {
        self.call(id, Some(self.tr(name.0, name.1).into()));
        self.captions.names.borrow_mut().push((id, name));
    }

    pub(super) fn list_captions(
        &self,
        id: u16,
        names: &[Caption],
        numeric: &[usize],
        create: bool,
    ) {
        let names: Vec<_> = names.iter().map(|&(en, uk)| self.tr(en, uk)).collect();
        controls::columns(self.child(id), &names, numeric, create);
    }

    pub(super) fn title(&self) {
        let title = match self.surface {
            Surface::Bar => self.tr("Taskbar", "Панель завдань"),
            Surface::Files => self.tr("Files", "Провідник"),
            Surface::Manager => self.tr("Task Manager", "Диспетчер завдань"),
            Surface::Start => self.tr("Start", "Пуск"),
        };
        self.text(0, &format!("new_win · {title}"));
        controls::speak(self.uk());
    }

    pub(super) fn apply_preferences(&self, next: Preferences) -> bool {
        let old = self.preferences.replace(next);
        if old == next {
            return false;
        }
        if (old.accent, old.glass) != (next.accent, next.glass) {
            self.reset_theme();
        }
        if old.language != next.language {
            self.title();
            for &(id, (en, uk)) in &self.captions.buttons {
                let text = self.tr(en, uk);
                self.draw_button(
                    id,
                    text,
                    Button {
                        label: text.to_string(),
                        ..Default::default()
                    },
                );
            }
            for &(id, cue, preview) in &self.captions.edits {
                self.edit_caption(id, cue, preview);
            }
            for &(id, name) in self.captions.names.borrow().iter() {
                self.call(id, Some(self.tr(name.0, name.1).into()));
            }
            for &(id, names, numeric) in self.captions.lists.borrow().iter() {
                self.list_captions(id, names, numeric, false);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrator_forgets_the_reason_when_a_button_works_again() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.button(1, "Paste")?;
        for text in [Some("Select a file first"), None, Some("Not now"), None] {
            win.describe(1, text);
            let text = text.unwrap_or_default();
            assert_eq!(win.test_spoken(1)?, ["Paste", text]);
            assert_eq!(win.test_help(1)?, text);
        }
        Ok(())
    }
    #[test]
    fn a_language_change_keeps_draft_text_and_selection_in_hidden_controls() -> Result<()> {
        let mut window =
            Window::with_preferences(Surface::Files, Preferences::from(&Settings::default()))?;
        window.localized_button(1, ("Split", "Поділити"))?;
        window.edit(2, ("File name", "Назва файла"), false)?;
        window.list(3, &[("Name", "Назва")], &[])?;
        window.text(2, "draft name");
        send(window.child(2), EM_SETSEL, 2, 6);
        let selected = || send(window.child(2), EM_GETSEL, 0, 0);
        let before = selected();
        let next = Preferences {
            language: Language::Ukrainian,
            accent: 0x83ccff,
            glass: true,
            taskbar: Default::default(),
        };
        assert!(window.apply_preferences(next));
        assert!(!window.apply_preferences(next));
        assert_eq!(window.value(1), "Поділити");
        assert_eq!(window.value(2), "draft name");
        assert_eq!(selected(), before);
        assert_eq!(
            window.noun(22, ["file", "files"], ["файл", "файли", "файлів"]),
            "файли"
        );
        assert!(!unsafe { IsWindowVisible(window.handle) }.as_bool());
        Ok(())
    }
}
