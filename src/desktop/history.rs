//! Explicit search history. No suggestion is inserted or launched on open.
use super::*;
use crate::theme::size;
use new_win::start::history::{Edit, History, Journal};
use windows::Win32::{
    System::{DataExchange::IsClipboardFormatAvailable, Ole::CF_UNICODETEXT},
    UI::Controls::{EM_CANUNDO, EM_REPLACESEL},
};

const ROWS: usize = 6;

#[derive(Default)]
pub(super) struct SearchLog {
    pub data: Option<History>,
    pub open: bool,
    pub typed: bool,
    pub input: Option<char>,
    pub multiline: bool,
    page: usize,
    per_page: usize,
    confirm: bool,
}

impl SearchLog {
    pub fn changed(&mut self, old: &str, new: &str) {
        if new.is_empty() {
            self.multiline = false;
        }
        // Reject paste, undo, replacements, IME and other changes of uncertain origin.
        let typed = self.input.take().is_some_and(|ch| {
            if ch == '\u{8}' {
                old.strip_prefix(new)
                    .is_some_and(|s| s.chars().count() == 1)
            } else {
                new.strip_prefix(old).is_some_and(|s| s.chars().eq([ch]))
            }
        });
        self.typed = new.is_empty()
            || ((old.is_empty() || self.typed)
                && typed
                && self.data.as_ref().is_some_and(History::enabled));
    }

    fn total(&self) -> usize {
        self.data.as_ref().map_or(0, |s| s.entries().len())
    }
    fn fit(&mut self, layout: new_win::start::menu::Layout) {
        // Reserve the explanation even if saving is currently on. Disabling
        // history must not move the item under the pointer to a different page.
        let footer = if layout.width - 24 < 316 { 100 } else { 56 };
        self.per_page =
            ((layout.max_height - 48 - 44 - footer) / 36).clamp(1, ROWS as i32) as usize;
    }
    fn last_page(&self) -> usize {
        self.total().saturating_sub(1) / self.per_page.max(1)
    }
    fn offset(&self) -> usize {
        self.page * self.per_page
    }
    fn rows(&self) -> usize {
        self.total()
            .saturating_sub(self.offset())
            .min(self.per_page)
    }

    // A page change reuses the native buttons. A click belongs to the
    // query or confirmation step that was visible when it began.
    pub(super) fn target(&self, id: u16) -> Option<PressedTarget> {
        let log = self.data.as_ref()?;
        let row = match id {
            ERASE => return Some(PressedTarget::ClearHistory(self.confirm)),
            APPLY => return Some(PressedTarget::EnableHistory(!log.enabled())),
            ITEM..LIMIT => id - ITEM,
            REMOVE..PANEL_END => id - REMOVE,
            _ => return None,
        };
        if self.confirm || usize::from(row) >= self.rows() {
            return None;
        }
        let query = log.entries().nth(self.offset() + usize::from(row))?;
        Some(PressedTarget::HistoryEntry(query.to_owned()))
    }

    pub fn render(&self, frame: &mut Frame, uk: bool) {
        if !self.open {
            return;
        }
        let Some(log) = &self.data else { return };
        let tr = |en, ua| if uk { ua } else { en };
        let w = 376.min(frame.width - 24);
        let count = self.total();
        let enabled = log.enabled();
        let toggle = if enabled {
            tr("Turn off history", "Вимкнути історію")
        } else {
            tr("Turn on history", "Увімкнути історію")
        };
        let mut layer = Overlay {
            title: tr("Search history", "Історія пошуку").into(),
            ..Default::default()
        };
        let buttons = &mut frame.controls;
        let mut close = Control::new(DISMISS, (w - 42, 13, 30, 30), "×");
        close.name = tr("Close history", "Закрити історію").into();
        buttons.push(close);
        let h = if self.confirm {
            layer.title = tr("Clear all saved searches?", "Очистити всі запити?").into();
            layer.detail = vec![
                format!("{} {count}", tr("Saved searches", "Збережено запитів")),
                tr("This cannot be undone.", "Цю дію не можна скасувати.").into(),
            ];
            layer.divider = 100;
            let half = (w - 24 - size::FRAMES) / 2;
            let left = (12, 105, w - 24 - size::FRAMES - half, 36);
            let right = (w - 12 - half, 105, half, 36);
            let mut cancel = Control::new(ADD, left, tr("Cancel", "Скасувати"));
            cancel.kind = Kind::Calm;
            let mut clear = Control::new(ERASE, right, tr("Clear", "Очистити"));
            clear.kind = Kind::Danger;
            buttons.extend([cancel, clear]);
            156
        } else if count == 0 {
            layer.detail = if enabled {
                vec![
                    tr(
                        "No saved searches yet.",
                        "Поки що немає збережених запитів.",
                    )
                    .into(),
                ]
            } else {
                vec![
                    tr(
                        "Search history is off. Turn it on to save",
                        "Історію пошуку вимкнено. Увімкніть, щоб",
                    )
                    .into(),
                    tr(
                        "up to 50 searches on this PC for 30 days.",
                        "зберігати до 50 запитів тут за 30 днів.",
                    )
                    .into(),
                ]
            };
            layer.divider = 100;
            let mut turn = Control::new(APPLY, (w - 164, 105, 152, 34), toggle);
            turn.kind = Kind::Toggle;
            turn.accent = true;
            buttons.push(turn);
            156
        } else {
            let extra = if enabled { 0 } else { 44 };
            if !enabled {
                layer.detail = vec![
                    tr(
                        "Saving is off. Existing entries stay here",
                        "Запис вимкнено. Запити залишаються",
                    )
                    .into(),
                    tr(
                        "until cleared or 30 days old.",
                        "до очищення або завершення 30 днів.",
                    )
                    .into(),
                ];
            }
            if self.last_page() > 0 {
                layer.title = format!(
                    "{}   {}/{}",
                    layer.title,
                    self.page + 1,
                    self.last_page() + 1
                );
                if self.page > 0 {
                    buttons.push(Control::new(BACKWARD, (w - 110, 13, 30, 30), "‹"));
                }
                if self.page < self.last_page() {
                    buttons.push(Control::new(FORWARD, (w - 76, 13, 30, 30), "›"));
                }
            }
            for (i, text) in log
                .entries()
                .skip(self.offset())
                .take(self.per_page)
                .enumerate()
            {
                let y = 48 + extra + i as i32 * 36;
                let mut entry = Control::new(ITEM + i as u16, (12, y, w - 60, 36), text);
                entry.kind = Kind::Action("\u{e81c}");
                buttons.push(entry);
                let mut remove = Control::new(REMOVE + i as u16, (w - 42, y + 3, 30, 30), "×");
                remove.name = format!("{} {text}", tr("Delete search", "Вилучити запит"));
                buttons.push(remove);
            }
            let edge = 48 + extra + self.rows() as i32 * 36;
            layer.divider = edge;
            let small = w < 316;
            let half = if small { w - 24 } else { w / 2 - 16 };
            let mut turn = Control::new(APPLY, (12, edge + 8, half, 36), toggle);
            turn.kind = Kind::Side { right: false };
            let mut clear = Control::new(
                ERASE,
                (
                    if small { 12 } else { w / 2 + 4 },
                    edge + if small { 52 } else { 8 },
                    half,
                    36,
                ),
                tr("Clear history", "Очистити історію"),
            );
            clear.kind = Kind::Side { right: !small };
            buttons.extend([turn, clear]);
            edge + if small { 100 } else { 56 }
        };
        let y = if frame.height >= h + 62 { 58 } else { 12 - h };
        layer.rect = (22.min(frame.width - w - 12), y, w, h);
        frame.overlay = Some(layer);
    }
}

fn one_line(input: &str) -> (String, bool) {
    let is_break = |ch| matches!(ch, '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}');
    let multiline = input.contains(is_break);
    let mut normalized = String::with_capacity(input.len());
    let mut last_cr = false;
    for ch in input.chars() {
        if !(last_cr && ch == '\n') {
            normalized.push(if is_break(ch) || ch.is_control() {
                ' '
            } else {
                ch
            });
        }
        last_cr = ch == '\r';
    }
    (normalized, multiline)
}

impl Ui {
    pub(super) fn paste_search(&mut self) {
        if self.power.open() || self.log.open || self.editor.is_some() || self.group.is_some() {
            return;
        }
        match crate::clipboard::read_for_paste(self.window.handle) {
            Ok(s) => self.insert_search(&s),
            Err(_) => self.notice = Notice::PasteFailed,
        }
    }
    fn insert_search(&mut self, text: &str) {
        let (text, multiline) = one_line(text);
        if text.is_empty() {
            return;
        }
        let edit = self.window.child(EDIT);
        let sel = unsafe { SendMessageW(edit, EM_GETSEL, None, None) }.0 as u32;
        let replaced = ((sel >> 16).saturating_sub(sel & 0xffff)) as usize;
        let current = self.window.text(EDIT).encode_utf16().count();
        if current.saturating_sub(replaced) + text.encode_utf16().count() > 512 {
            self.notice = Notice::PasteLimit;
            return;
        }
        self.log.typed = false;
        self.log.input = None;
        self.log.multiline |= multiline;
        let value = windows::core::HSTRING::from(text);
        unsafe {
            SendMessageW(
                edit,
                EM_REPLACESEL,
                Some(WPARAM(1)),
                Some(LPARAM(value.as_ptr() as isize)),
            );
        }
    }
    pub(super) fn editor_context(&mut self) -> Result<()> {
        let uk = self.menu.settings.language == Language::Ukrainian;
        let tr = |en, ua| if uk { ua } else { en };
        let edit = self.window.child(EDIT);
        let mut items = Vec::new();
        unsafe {
            if SendMessageW(edit, EM_CANUNDO, None, None).0 != 0 {
                items.push((1, tr("Undo", "Скасувати")))
            }
            let selection = SendMessageW(edit, EM_GETSEL, None, None).0 as u32;
            if selection & 0xffff != selection >> 16 {
                items.push((2, tr("Cut", "Вирізати")));
                items.push((3, tr("Copy", "Копіювати")));
            }
            if IsClipboardFormatAvailable(u32::from(CF_UNICODETEXT.0)).is_ok() {
                items.push((4, tr("Paste", "Вставити")));
            }
            if !self.menu.query().is_empty() {
                items.push((5, tr("Select all", "Виділити все")))
            }
            items.push((6, tr("Search history…", "Історія пошуку…")));
            items.push((7, tr("Search folders…", "Папки пошуку…")));
            let choice = self.window.popup(EDIT, &items)?;
            match choice {
                1..=4 => {
                    SendMessageW(
                        edit,
                        [WM_UNDO, WM_CUT, WM_COPY, WM_PASTE][choice as usize - 1],
                        None,
                        None,
                    );
                }
                5 => {
                    SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                }
                6 => self.open_history(),
                7 => self.locations_menu(None),
                _ => {}
            }
        }
        Ok(())
    }

    pub(super) fn open_history(&mut self) {
        if self.busy() {
            return;
        }
        if self.log.data.is_none() {
            self.notice = Notice::HistoryError;
            return;
        }
        self.close_group();
        let layout = self
            .menu
            .layout
            .for_size(self.editor.is_some() || self.menu.settings.appearance.large);
        self.log.fit(layout);
        self.log.open = true;
        self.log.page = 0;
        self.log.confirm = false;
        self.next_focus = Some(DISMISS);
    }

    pub(super) fn close_history(&mut self) {
        if self.log.open {
            self.log.open = false;
            self.log.confirm = false;
            self.next_focus = Some(if self.editor.is_some() {
                appearance::SEARCH
            } else {
                EDIT
            });
        }
    }

    fn edit_log(&mut self, change: Edit, focus: u16) {
        let (Some(store), Some(data)) = (self.store.as_ref(), self.log.data.clone()) else {
            return;
        };
        let journal = Journal(store.0.clone());
        self.saving = self.worker(move || Reply::History(journal.edit(&data, change), focus));
        self.notice = if self.saving {
            Notice::Saving
        } else {
            Notice::HistoryError
        };
    }

    pub(super) fn log_saved(&mut self, result: io::Result<History>, focus: u16) {
        self.saving = false;
        self.log.confirm = false;
        self.log.typed = false;
        match result {
            Ok(data) => {
                self.log.data = Some(data);
                let previous_page = self.log.page;
                self.log.page = previous_page.min(self.log.last_page());
                self.reset_notice();
                if self.log.open {
                    let rows = self.log.rows() as u16;
                    self.next_focus = Some(match focus {
                        REMOVE..PANEL_END if rows == 0 => DISMISS,
                        REMOVE..PANEL_END if self.log.page < previous_page => REMOVE + rows - 1,
                        REMOVE..PANEL_END => focus.min(REMOVE + rows - 1),
                        _ => focus,
                    });
                }
            }
            Err(e) => {
                self.close_history();
                self.log.data = None;
                self.notice = if e.kind() == io::ErrorKind::WouldBlock {
                    Notice::Conflict
                } else {
                    Notice::HistoryError
                };
            }
        }
    }

    pub(super) fn history_action(&mut self, id: u16) {
        if self.busy() {
            return;
        }
        if self.log.confirm {
            match id {
                ADD | DISMISS => {
                    self.log.confirm = false;
                    self.next_focus = Some(ERASE);
                }
                ERASE => self.edit_log(Edit::Clear, DISMISS),
                _ => {}
            }
            return;
        }
        let Some(log) = self.log.data.as_ref() else {
            return;
        };
        match id {
            DISMISS => self.close_history(),
            APPLY => self.edit_log(Edit::Enable(!log.enabled()), APPLY),
            ERASE if self.log.total() > 0 => {
                self.log.confirm = true;
                self.next_focus = Some(ADD);
            }
            BACKWARD | FORWARD => {
                let next = self
                    .log
                    .page
                    .saturating_add_signed(if id == FORWARD { 1 } else { -1 })
                    .min(self.log.last_page());
                if next != self.log.page {
                    self.log.page = next;
                    // Reused buttons now refer to other queries. Wait for a fresh choice.
                    self.next_focus = Some(PANEL);
                }
            }
            ITEM..LIMIT => {
                let selected = log
                    .entries()
                    .nth(self.log.offset() + usize::from(id - ITEM))
                    .map(str::to_owned);
                if let Some(q) = selected {
                    self.restore_query(&q);
                }
            }
            REMOVE..PANEL_END => self.edit_log(
                Edit::Remove(self.log.offset() + usize::from(id - REMOVE)),
                id,
            ),
            _ => {}
        }
    }

    fn restore_query(&mut self, query: &str) {
        self.log.typed = false;
        if self.window.set_query(query).is_err() {
            self.notice = Notice::HistoryError;
            return;
        }
        // A search leaves settings. Preserve in-progress changes until Cancel or Save.
        if let Some(editor) = self.editor.take() {
            self.paused_editor = Some(editor);
        }
        self.close_history();
    }

    pub(super) fn history_key(&mut self, key: VIRTUAL_KEY, id: u16, shift: bool) -> Result<bool> {
        match key {
            VK_ESCAPE => self.history_action(DISMISS),
            VK_TAB => self.window.tab(shift),
            VK_RETURN | VK_SPACE => self.history_action(id),
            VK_PRIOR | VK_NEXT => {
                self.history_action(if key == VK_PRIOR { BACKWARD } else { FORWARD })
            }
            VK_UP | VK_DOWN if !self.log.confirm && self.log.rows() > 0 => {
                let slot = if (ITEM..LIMIT).contains(&id) {
                    usize::from(id - ITEM)
                } else {
                    usize::MAX
                };
                let last = self.log.rows() - 1;
                let row = match (slot, key) {
                    (usize::MAX, VK_UP) => last,
                    (usize::MAX, _) => 0,
                    (_, VK_UP) => slot.saturating_sub(1),
                    _ => last.min(slot + 1),
                };
                self.window.focus(ITEM + row as u16);
            }
            _ => return Ok(false),
        }
        self.redraw()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn multiline_insert_is_one_undoable_edit_and_cannot_trigger_an_action()
    -> windows::core::Result<()> {
        let mut ui = Ui::new()?;
        ui.insert_search("1\r\n2\r3\n4\u{2028}5\t6");
        ui.drain()?;
        assert_eq!(ui.menu.query(), "1 2 3 4 5 6");
        assert!(ui.log.multiline && !ui.log.typed && !ui.launching);
        unsafe {
            SendMessageW(ui.window.child(EDIT), WM_UNDO, None, None);
        }
        ui.drain()?;
        assert_eq!(ui.menu.query(), "");
        assert!(!ui.log.multiline);
        ui.insert_search(&"💡".repeat(257));
        assert_eq!(ui.notice, Notice::PasteLimit);
        assert_eq!(ui.window.text(EDIT), "");
        Ok(())
    }

    #[test]
    fn choosing_history_in_settings_returns_to_search_and_keeps_draft() -> windows::core::Result<()>
    {
        let mut ui = Ui::new()?;
        ui.log.data = Some(History::default());
        ui.open_editor();
        ui.open_history();
        ui.close_history();
        assert_eq!(ui.next_focus, Some(appearance::SEARCH));
        ui.open_history();
        ui.restore_query("Моя 🔎");
        assert!(ui.editor.is_none() && ui.paused_editor.is_some());
        assert!(!ui.log.open && !ui.log.typed);
        assert_eq!(ui.next_focus, Some(EDIT));
        assert_eq!(ui.window.text(EDIT), "Моя 🔎");
        let sel = unsafe { SendMessageW(ui.window.child(EDIT), EM_GETSEL, None, None) }.0;
        assert_eq!((sel & 65535, sel >> 16), (6, 6));
        ui.open_editor();
        assert!(ui.editor.is_some() && ui.paused_editor.is_none());
        Ok(())
    }

    use super::*;
    use new_win::start::menu::Layout;

    fn two_queries(tag: &str) -> io::Result<History> {
        let dir = std::env::temp_dir().join(format!("nw-history-{tag}-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let journal = Journal(dir.clone());
        let on = journal.edit(&History::default(), Edit::Enable(true))?;
        for q in ["Demo A", "Demo B"] {
            let app = App {
                id: q.into(),
                name: q.into(),
            };
            journal.record(on.ticket(q, &app, true).unwrap())?;
        }
        let data = journal.load()?;
        for file in ["search.v1", "search.lock"] {
            std::fs::remove_file(dir.join(file))?;
        }
        std::fs::remove_dir(dir)?;
        Ok(data)
    }

    #[test]
    fn history_deletion_and_clear_never_redirect_focus_to_consent()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        use std::time::{Duration, SystemTime, UNIX_EPOCH};

        let mut ui = Ui::new()?;
        ui.menu.resize(Layout::fit(400, 272));
        let dir = std::env::temp_dir().join(format!(
            "nw-history-focus-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        std::fs::create_dir(&dir)?;
        let journal = Journal(dir.clone());
        ui.store = Some(Store(dir.clone()));
        ui.log.data = Some(History::default());
        ui.open_history();
        let mut checks = Vec::new();
        let mut edit = |ui: &mut Ui, id, expected| {
            ui.history_action(id);
            assert!(ui.saving);
            let reply = ui.rx.recv_timeout(Duration::from_secs(5)).unwrap();
            ui.receive(reply);
            assert!(ui.log.open && !ui.saving && !ui.log.confirm);
            checks.push((id, ui.next_focus, expected));
        };
        for clear in [false, true] {
            edit(&mut ui, APPLY, APPLY);
            let on = ui.log.data.as_ref().unwrap();
            for q in ["Demo A", "Demo B", "Demo C"] {
                let app = App {
                    id: q.into(),
                    name: q.into(),
                };
                journal.record(on.ticket(q, &app, true).unwrap())?;
            }
            ui.log.data = Some(journal.load()?);
            edit(&mut ui, APPLY, APPLY);
            ui.history_action(FORWARD);
            assert_eq!((ui.log.page, ui.log.rows()), (1, 1));
            if clear {
                ui.history_action(ERASE);
                assert!(ui.log.confirm && ui.next_focus == Some(ADD));
                edit(&mut ui, ERASE, DISMISS);
            } else {
                edit(&mut ui, REMOVE, REMOVE + 1);
                assert_eq!((ui.log.page, ui.log.rows()), (0, 2));
                edit(&mut ui, REMOVE, REMOVE);
                edit(&mut ui, REMOVE, DISMISS);
            }
            assert_eq!((ui.log.page, ui.log.total()), (0, 0));
            assert!(!ui.log.data.as_ref().unwrap().enabled());
        }
        for file in ["search.v1", "search.lock"] {
            std::fs::remove_file(dir.join(file))?;
        }
        std::fs::remove_dir(dir)?;
        for (action, focus, expected) in checks {
            assert_eq!(focus, Some(expected), "history action {action}");
        }
        Ok(())
    }

    #[test]
    fn unavailable_history_pages_never_move_focus_to_the_consent_button() -> Result<()> {
        let mut ui = Ui::new()?;
        ui.log.data = Some(History::default());
        ui.open_history();
        for direction in [FORWARD, BACKWARD] {
            ui.history_action(direction);
            assert_eq!(ui.log.page, 0);
            assert_eq!(ui.next_focus, Some(DISMISS));
        }
        Ok(())
    }

    #[test]
    #[ignore = "native Start history focus on a separate test desktop"]
    fn live_search_history_paging_waits_for_an_explicit_choice()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let mut ui = Ui::new()?;
        ui.icon_request = true;
        ui.menu.resize(Layout::fit(304, 272));
        ui.log.data = Some(History::default());
        ui.redraw()?;
        ui.window.show();
        // The window has no profile to write, even if focus regresses.
        assert!(ui.store.is_none());
        let send = |ui: &mut Ui, message, value| {
            ui.dispatch(&MSG {
                hwnd: ui.window.child(ui.window.focus_id()),
                message,
                wParam: WPARAM(value),
                ..Default::default()
            })
        };
        let key = |ui: &mut Ui, k: VIRTUAL_KEY| {
            let _keys = crate::test_input::Keys::plain()?;
            send(ui, WM_KEYDOWN, usize::from(k.0))
        };
        let wheel =
            |ui: &mut Ui, delta: i16| send(ui, WM_MOUSEWHEEL, (delta as u16 as usize) << 16);
        for action in [VK_RETURN, VK_SPACE] {
            ui.open_history();
            ui.redraw()?;
            for (delta, page) in [(-120, VK_NEXT), (120, VK_PRIOR)] {
                wheel(&mut ui, delta)?;
                assert_eq!(ui.window.focus_id(), DISMISS);
                key(&mut ui, page)?;
                assert_eq!(ui.window.focus_id(), DISMISS);
            }
            key(&mut ui, action)?;
            assert!(!ui.log.open && !ui.log.data.as_ref().unwrap().enabled());
            assert!(!ui.saving && !ui.launching);
        }

        ui.log.data = Some(two_queries("live-focus")?);
        ui.open_history();
        ui.redraw()?;
        assert_eq!(ui.log.last_page(), 1);
        key(&mut ui, VK_DOWN)?;
        assert_eq!(ui.window.focus_id(), ITEM);
        wheel(&mut ui, -120)?;
        assert_eq!(ui.log.page, 1);
        for action in [VK_RETURN, VK_SPACE] {
            assert_eq!(ui.window.focus_id(), PANEL);
            key(&mut ui, action)?;
            assert!(ui.log.open && !ui.saving && !ui.launching);
            assert_eq!(ui.window.text(EDIT), "");
        }
        wheel(&mut ui, -120)?;
        assert_eq!(ui.window.focus_id(), PANEL);
        key(&mut ui, VK_TAB)?;
        assert_eq!(ui.window.focus_id(), DISMISS);
        key(&mut ui, VK_PRIOR)?;
        assert_eq!((ui.log.page, ui.window.focus_id()), (0, PANEL));
        key(&mut ui, VK_NEXT)?;
        assert_eq!((ui.log.page, ui.window.focus_id()), (1, PANEL));
        key(&mut ui, VK_UP)?;
        assert_eq!(ui.window.focus_id(), ITEM);
        key(&mut ui, VK_RETURN)?;
        assert_eq!(ui.window.text(EDIT), "Demo A");
        assert!(!ui.log.open && !ui.launching);
        Ok(())
    }

    #[test]
    fn paging_during_a_history_click_cannot_restore_or_remove_another_query()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let data = two_queries("click")?;

        let mut ui = Ui::new()?;
        ui.menu.resize(Layout::fit(304, 272));
        ui.log.data = Some(data);
        ui.open_history();
        ui.redraw()?;
        assert_eq!(ui.log.last_page(), 1);
        let click = |ui: &mut Ui, id| -> windows::core::Result<()> {
            unsafe {
                SendMessageW(
                    ui.window.child(PANEL),
                    WM_COMMAND,
                    Some(WPARAM(id as usize)),
                    Some(LPARAM(ui.window.child(id).0 as isize)),
                );
            }
            ui.drain()
        };
        ui.next_focus = Some(REMOVE);
        ui.history_action(BACKWARD);
        assert_eq!(ui.next_focus, Some(REMOVE));
        ui.pressed = ui.activation(ITEM).map(|target| (ITEM, target));
        let remove = ui.activation(REMOVE);
        ui.history_action(FORWARD);
        assert_eq!(ui.next_focus, Some(PANEL));
        ui.redraw()?;
        click(&mut ui, ITEM)?;
        assert_eq!(ui.window.text(EDIT), "");
        assert!(ui.log.open);
        assert!(remove.is_some() && remove != ui.activation(REMOVE));
        ui.pressed = ui.activation(ITEM).map(|target| (ITEM, target));
        click(&mut ui, ITEM)?;
        assert_eq!(ui.window.text(EDIT), "Demo A");
        assert!(!ui.log.open);
        Ok(())
    }

    #[test]
    fn a_blank_or_disabled_history_never_appears_implicitly() {
        let menu = Menu::new(Layout::fit(1080, 1080), Settings::default());
        let mut f = Frame::build(&menu, 96, Notice::Idle, &HashMap::new());
        let mut log = SearchLog {
            data: Some(History::default()),
            ..Default::default()
        };
        log.render(&mut f, true);
        assert!(f.overlay.is_none());
        log.open = true;
        log.render(&mut f, true);
        let panel = f.overlay.unwrap();
        assert_eq!(panel.rect, (22, 58, 376, 156));
        assert_eq!(
            f.controls
                .iter()
                .filter(|c| c.id > PANEL)
                .map(|c| c.id)
                .collect::<Vec<_>>(),
            [DISMISS, APPLY]
        );
        assert!(!log.data.unwrap().enabled());
    }

    #[test]
    fn history_picker_and_provenance_use_disposable_records() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "nw-edit-history-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir)?;
        let journal = Journal(dir.clone());
        let on = journal.edit(&History::default(), Edit::Enable(true))?;
        let mut log = SearchLog {
            data: Some(on.clone()),
            ..Default::default()
        };
        log.input = Some('Л');
        log.changed("", "Л");
        assert!(log.typed);
        log.changed("Л", "Лічильник");
        assert!(!log.typed);
        log.input = Some('а');
        log.changed("Лічильник", "Лічильника");
        assert!(!log.typed);
        log.changed("Лічильника", "");
        assert!(log.typed);
        for i in 0..3 {
            let q = format!("Demo {i}");
            let app = App {
                id: i.to_string(),
                name: q.clone(),
            };
            journal.record(on.ticket(&q, &app, true).unwrap())?;
        }
        let menu = Menu::new(Layout::fit(1080, 1080), Settings::default());
        let mut frame = Frame::build(&menu, 96, Notice::Idle, &HashMap::new());
        log.data = Some(journal.load()?);
        log.fit(menu.layout);
        log.open = true;
        log.render(&mut frame, true);
        assert_eq!(frame.overlay.unwrap().rect.3, 212);
        assert_eq!(
            frame
                .controls
                .iter()
                .filter(|c| (ITEM..LIMIT).contains(&c.id))
                .count(),
            3
        );
        assert_eq!(
            frame
                .controls
                .iter()
                .filter(|c| (REMOVE..PANEL_END).contains(&c.id))
                .count(),
            3
        );
        let previous = log.data.as_ref().unwrap();
        log.data = Some(journal.edit(previous, Edit::Enable(false))?);
        let small = Menu::new(Layout::fit(304, 272), Settings::default());
        log.fit(small.layout);
        assert_eq!(log.last_page(), 2);
        let mut seen = Vec::new();
        for page in 0..=log.last_page() {
            log.page = page;
            let mut f = Frame::build(&small, 96, Notice::Idle, &HashMap::new());
            log.render(&mut f, true);
            let (_, _, w, h) = f.overlay.unwrap().rect;
            assert!(h <= small.layout.max_height);
            for c in f.controls.iter().filter(|c| c.id > PANEL) {
                let (x, y, cw, ch) = c.bounds;
                assert!(x >= 0 && y >= 0 && x + cw <= w && y + ch <= h);
                if (ITEM..LIMIT).contains(&c.id) {
                    seen.push(c.text.clone());
                }
            }
        }
        assert_eq!(seen, ["Demo 2", "Demo 1", "Demo 0"]);
        for file in ["search.v1", "search.lock"] {
            std::fs::remove_file(dir.join(file))?;
        }
        std::fs::remove_dir(dir)
    }
}
