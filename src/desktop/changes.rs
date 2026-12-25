//! The single undo step lives only for this opening. It is published after a
//! confirmed write, and never restores appearance or language from an old snapshot.
use super::*;
use new_win::start::groups::Pin;
use std::time::{Duration, Instant};

pub(super) const TIMER: usize = 21;
pub(super) type WriteResult = std::result::Result<Snapshot, (io::Error, Settings)>;

#[derive(Default)]
pub(super) struct Changes {
    undo: Option<Vec<Pin>>,
    retry: Option<(Settings, Notice, Option<u64>)>,
    toast: Option<Toast>,
}

struct Toast {
    text: Notice,
    left: Duration,
    since: Option<Instant>,
}

impl Toast {
    fn tick(&mut self, now: Instant, paused: bool) -> Option<Duration> {
        if let Some(last) = self.since.take() {
            self.left = self
                .left
                .saturating_sub(now.saturating_duration_since(last));
        }
        if paused || self.left.is_zero() {
            return None;
        }
        self.since = Some(now);
        Some(self.left)
    }
}

impl Changes {
    pub fn loaded(&mut self, old: &Settings, new: &Settings) {
        self.retry = None;
        if old.pins != new.pins {
            self.undo = None;
            self.toast = None
        }
    }
    fn accepted(&mut self, old: &Settings, new: &Settings, action: Notice) {
        self.retry = None;
        if old.pins == new.pins {
            return;
        }
        self.undo = None;
        self.toast = None;
        if matches!(action, Notice::Unpinned | Notice::Ungrouped) {
            self.undo = Some(old.pins.clone());
            self.toast = Some(Toast {
                text: action,
                left: Duration::from_secs(6),
                since: None,
            });
        }
    }
    fn restored(&self, current: &Settings) -> Option<Settings> {
        Some(Settings {
            pins: self.undo.clone()?,
            ..current.clone()
        })
    }
}

impl Ui {
    pub(super) fn saved(&mut self, result: WriteResult, notice: Notice) {
        self.saving = false;
        let reopen = self.reopen_group.take();
        self.notice = match result {
            Ok(snapshot) => {
                self.changes
                    .accepted(&self.menu.settings, &snapshot.settings, notice);
                if matches!(notice, Notice::AppearanceSaved | Notice::Imported) {
                    self.editor = None;
                    self.next_focus = Some(APPEARANCE);
                    self.renew_icons();
                }
                self.update_targets(|ui| ui.menu.change_settings(snapshot.settings.clone()));
                if notice == Notice::Imported {
                    self.paused_editor = None;
                    self.menu.reveal_pin(0);
                    self.next_focus = Some(EDIT);
                }
                self.snapshot = snapshot;
                self.finish_move_write(true);
                if let Some(group) = reopen
                    && let Some(i) = self.menu.settings.group_index(group)
                {
                    self.menu.reveal_pin(i);
                    self.open_group(FIRST + (i % self.menu.layout.capacity(View::Home)) as u16);
                }
                notice
            }
            Err((e, data)) => {
                self.finish_move_write(false);
                if e.kind() == io::ErrorKind::WouldBlock {
                    self.changes.retry = None;
                    Notice::Conflict
                } else {
                    if notice != Notice::Imported && data.pins != self.menu.settings.pins {
                        self.changes.retry = Some((data, notice, reopen));
                    }
                    Notice::SaveFailed
                }
            }
        };
    }

    pub(super) fn undo_pins(&mut self) {
        if !self.busy()
            && let Some(next) = self.changes.restored(&self.menu.settings)
        {
            self.save(next, Notice::Restored);
        }
    }

    pub(super) fn change_context(&mut self, id: u16) -> Result<()> {
        let uk = self.menu.settings.language == Language::Ukrainian;
        let tr = |en, ua| if uk { ua } else { en };
        let mut items = vec![];
        if self.changes.retry.is_some() {
            items.push((1, tr("Retry saving", "Повторити збереження")));
        }
        if self.changes.undo.is_some() {
            items.push((2, tr("Undo change\tCtrl+Z", "Скасувати зміну\tCtrl+Z")));
        }
        items.push((9, tr("Pin a folder…", "Закріпити папку…")));
        items.push((3, tr("Refresh\tF5", "Оновити\tF5")));
        items.push((4, tr("Start settings…", "Параметри «Пуску»…")));
        items.push((8, tr("Українська", "English")));
        items.extend(transfer::options(uk));
        let anchor = if id == ALL || !self.window.order.contains(&id) {
            ALL
        } else {
            id
        };
        match self.window.popup(anchor, &items)? {
            1 => {
                if let Some((data, action, reopen)) = self.changes.retry.take() {
                    self.reopen_group = reopen;
                    self.save(data, action);
                    if !self.saving {
                        self.reopen_group = None;
                    }
                }
            }
            2 => self.undo_pins(),
            3 => self.refresh(),
            4 => self.open_editor(),
            9 => self.pick_folder(uk),
            8 => {
                let mut next = self.menu.settings.clone();
                next.language = if uk {
                    Language::English
                } else {
                    Language::Ukrainian
                };
                self.save(next, Notice::Idle);
            }
            action => self.transfer(action),
        }
        Ok(())
    }

    fn pick_folder(&mut self, uk: bool) {
        use new_win::native::dialog;
        match self.window.modal(|owner| dialog::search_folder(owner, uk)) {
            Some(Ok(Some(path))) => self.pin_folder(&path),
            Some(Err(_)) => self.notice = Notice::LocationsFailed,
            _ => {}
        }
    }

    fn pin_folder(&mut self, path: &std::path::Path) {
        match App::for_folder(path) {
            // The user asked for a pin, so an existing one stays.
            Some(app) if self.menu.settings.pin_index(&app).is_some() => {
                self.notice = Notice::Pinned;
            }
            Some(app) => self.pin(&app),
            None => self.notice = Notice::FolderDenied,
        }
    }

    pub(super) fn render_toast(&self, frame: &mut Frame) {
        let Some(toast) = &self.changes.toast else {
            return;
        };
        if frame.overlay.is_some()
            || self.editor.is_some()
            || self.busy()
            || frame.height + 76 > self.window.work_height()
            || frame.width < 280
        {
            return;
        }
        let uk = self.menu.settings.language == Language::Ukrainian;
        let w = 360.min(frame.width);
        let title = toast.text.message(uk).to_owned();
        // The line of the page need not say the same.
        if frame.status == title {
            frame.status.clear();
        }
        frame.overlay = Some(Overlay {
            toast: true,
            rect: ((frame.width - w) / 2, -52, w, 44),
            title,
            ..Default::default()
        });
        frame.controls.push(Control::new(
            UNDO,
            (w - 112, 6, 106, 32),
            if uk { "Скасувати" } else { "Undo" },
        ));
    }

    /// As if the six seconds were over.
    #[cfg(test)]
    pub(super) fn end_toast(&mut self) -> Result<()> {
        self.changes.toast.as_mut().unwrap().left = Duration::ZERO;
        self.tick_toast(true)
    }

    // One timer while visible, paused across keyboard focus and hover.
    pub(super) fn tick_toast(&mut self, expired: bool) -> Result<()> {
        let Some(toast) = &mut self.changes.toast else {
            return Ok(());
        };
        let paused = self.window.order.contains(&UNDO)
            && (self.window.focus_id() == UNDO || paint::hovering_toast());
        if !expired && paused == toast.since.is_none() {
            return Ok(());
        }
        let time = toast.tick(Instant::now(), paused);
        let owner = Some(self.window.handle);
        unsafe {
            let _ = KillTimer(owner, TIMER);
            if let Some(left) = time {
                SetTimer(owner, TIMER, left.as_millis().max(1) as u32, None);
            }
        }
        if toast.left.is_zero() {
            let said = toast.text;
            self.changes.toast = None;
            if self.window.order.contains(&UNDO) {
                if self.notice == said {
                    self.reset_notice();
                }
                self.redraw()?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_unpin_does_not_transfer_focus_to_a_different_app() -> Result<()> {
        let apps = ["Alpha", "Beta", "Gamma"].map(|name| App {
            id: name.into(),
            name: name.into(),
        });
        let settings = Settings {
            pins: apps.iter().cloned().map(Pin::App).collect(),
            ..Settings::default()
        };
        for slot in [0, 1] {
            let mut ui = Ui::new()?;
            ui.menu.resize(new_win::start::menu::Layout::fit(664, 448));
            ui.menu.replace_catalog(Index::new(apps.to_vec()));
            ui.menu.change_settings(settings.clone());
            ui.snapshot.settings = settings.clone();
            ui.saving = true;
            let saved = Snapshot {
                settings: settings.toggled(&apps[0]),
                ..Snapshot::default()
            };

            // While the write is pending, focus either the removed pin or its neighbour.
            let id = FIRST + slot as u16;
            ui.next_focus = Some(id);
            assert_eq!(ui.target(id).as_ref(), Some(&apps[slot]));
            ui.receive(Reply::Saved(Ok(saved), Notice::Unpinned));
            assert!(!ui.saving);
            assert_eq!(ui.target(id).as_ref(), Some(&apps[slot + 1]));
            let focus = ui.next_focus.unwrap();
            assert!(focus == EDIT || ui.target(focus).as_ref() == Some(&apps[slot]));
        }
        Ok(())
    }

    #[test]
    fn undo_survives_language_edit_but_never_a_new_order() {
        let app = App {
            id: "a".into(),
            name: "A".into(),
        };
        let pinned = Settings::default().toggled(&app);
        let empty = pinned.toggled(&app);
        let mut changes = Changes::default();
        changes.accepted(&pinned, &empty, Notice::Unpinned);
        let uk = Settings {
            language: Language::Ukrainian,
            ..empty.clone()
        };
        changes.accepted(&empty, &uk, Notice::Idle);
        let restored = changes.restored(&uk).unwrap();
        assert_eq!(restored.language, Language::Ukrainian);
        assert_eq!(restored.pins, pinned.pins);
        changes.accepted(&uk, &restored, Notice::Restored);
        assert!(changes.restored(&restored).is_none());
        changes.accepted(&pinned, &empty, Notice::Unpinned);
        changes.loaded(&empty, &pinned);
        assert!(changes.restored(&pinned).is_none());
    }
    #[test]
    fn time_on_undo_button_does_not_use_up_the_six_seconds() {
        let t = Instant::now();
        let at = |n| t + Duration::from_secs(n);
        let mut toast = Toast {
            text: Notice::Unpinned,
            left: Duration::from_secs(6),
            since: None,
        };
        assert_eq!(toast.tick(t, false), Some(Duration::from_secs(6)));
        assert_eq!(toast.tick(at(2), true), None);
        assert_eq!(toast.tick(at(32), false), Some(Duration::from_secs(4)));
        assert_eq!(toast.tick(at(36), false), None);
        assert!(toast.left.is_zero());
    }

    #[test]
    fn a_folder_is_pinned_once_and_a_missing_one_says_so() -> Result<()> {
        let folder = std::env::temp_dir().join(format!("new_win-pin-{}", std::process::id()));
        let missing = folder.join("gone");
        std::fs::create_dir(&folder).unwrap();
        let mut ui = Ui::new()?;
        ui.store = Some(Store(folder.clone()));
        ui.snapshot = ui.store.as_ref().unwrap().load().unwrap();
        ui.pin_folder(std::path::Path::new(r"\\server\share"));
        assert_eq!(ui.notice, Notice::FolderDenied);
        ui.pin_folder(&missing);
        let reply = ui.rx.recv().unwrap();
        ui.receive(reply);
        for _ in 0..2 {
            assert_eq!(
                (ui.notice, ui.menu.settings.pins.len()),
                (Notice::Pinned, 1)
            );
            ui.pin_folder(&missing);
            assert!(!ui.busy());
        }
        // Nothing starts for a folder that is not there.
        let app = ui.menu.settings.pins[0].members()[0].clone();
        assert!(ui.menu.slot(0).unwrap().available());
        ui.launch(app);
        let reply = ui.rx.recv().unwrap();
        ui.receive(reply);
        assert!(!ui.busy() && !ui.closing && ui.notice == Notice::FolderMissing);
        std::fs::remove_dir_all(folder).unwrap();
        Ok(())
    }
}
