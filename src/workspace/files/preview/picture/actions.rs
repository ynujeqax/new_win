//! Actions operate on the file shown in the preview. A later selection
//! must neither redirect an operation nor receive its error message.
use super::*;
use crate::clipboard;
use new_win::start::paths::Issue;
use shell::FileOpen;

fn checked_action(
    item: &Item,
    version: Version,
    token: &Token,
    run: impl FnOnce(&Item) -> FileOpen,
) -> FileOpen {
    if cancelled(token) {
        return FileOpen::Cancelled;
    }
    let meta = match item.metadata() {
        Ok(meta) => meta,
        Err(issue) => return FileOpen::Unavailable(issue),
    };
    if !meta.is_file() || (meta.len(), meta.modified().ok()) != version {
        return FileOpen::Unavailable(Issue::Changed);
    }
    if cancelled(token) {
        return FileOpen::Cancelled;
    }
    run(item)
}

impl Files {
    pub(in crate::workspace::files) fn enable_picture_actions(&self, win: &Window) {
        if let Some(Preview::Picture(state)) = &self.preview {
            for id in [PIC_OPEN, PIC_WITH, PIC_USAGE] {
                let known = state.item.is_some() || state.canvas.folder();
                win.enable(id, !self.launching && known);
            }
            // Only the folder of the list goes there, not one inside it.
            let inner = state.canvas.map.get().is_some_and(Map::inner);
            win.enable(PIC_BIN, self.can_recycle_shown() && !inner);
        }
    }

    pub(super) fn layout_picture_actions(&self, win: &Window, l: Layout) {
        let Some(Preview::Picture(state)) = &self.preview else {
            return;
        };
        if state.pair.is_some() {
            return state.layout_side(win, l);
        }
        let open = win.tr("Open", "Відкрити");
        let right = l.x + l.width;
        if l.width < 800 {
            let name = format!("{open}    Enter");
            // It has a frame, as Details beside it has.
            win.draw_button(
                PIC_OPEN,
                &name,
                Button {
                    glyph: "\u{e8a7}".into(),
                    active: true,
                    frame: Some(Face::Tool),
                    ..Default::default()
                },
            );
            win.place(PIC_OPEN, right - 199, l.y + 12, size::BUTTON, size::BUTTON);
        } else {
            let width = controls::button_width(open).unwrap_or(60) + 48;
            win.tool(PIC_OPEN, Face::Tool, "\u{e8a7}", open, true);
            win.place(PIC_OPEN, right - 55 - width, l.y + 12, width, size::BUTTON);
        }
        state.layout_side(win, l);
        self.enable_picture_actions(win);
    }

    /// The number of the shown file among those that can be shown.
    pub(super) fn among(&self) -> (usize, usize) {
        let pane = self.pane();
        let chosen = pane.selected();
        let mut number = 0;
        let mut count = 0;
        // Folders are counted without files, as the arrows go.
        let folder = chosen.is_some_and(|row| self.is_place(row));
        let same = |row: &usize| self.previewable(*row) && self.is_place(*row) == folder;
        for row in (0..pane.view.len()).filter(same) {
            count += 1;
            if Some(row) == chosen {
                number = count;
            }
        }
        (number, count)
    }

    /// Puts something about the shown file on the clipboard.
    pub(super) fn copy_shown(&mut self, win: &Window, id: u16) {
        let Some(Preview::Picture(state)) = &mut self.preview else {
            return;
        };
        let canvas = state.canvas.clone();
        let color = id.checked_sub(PIC_COLOR).filter(|_| id < PIC_COLOR_END);
        let copied = match id {
            PIC_COPY => clipboard::copy_files(win.handle, &[canvas.path()], false).is_ok(),
            PIC_ROUTE => {
                let path = canvas.map.get().map(Map::path);
                let path = path.as_deref().unwrap_or(canvas.path()).to_str();
                path.is_some_and(|path| clipboard::copy(win.handle, path).is_ok())
            }
            PIC_GRAB if canvas.text() => state
                .text
                .as_ref()
                .is_some_and(|text| clipboard::copy(win.handle, &text.text).is_ok()),
            PIC_GRAB => canvas
                .dib()
                .is_some_and(|image| clipboard::copy_image(win.handle, &image).is_ok()),
            _ => color
                .and_then(|n| canvas.colors().get(usize::from(n)).copied())
                .is_some_and(|hex| {
                    canvas.taken.set(Some(hex));
                    clipboard::copy(win.handle, &format!("#{hex:06X}")).is_ok()
                }),
        };
        if copied {
            state.copied = Some(id);
            win.timer(COPIED_TIMER, COPIED);
        } else {
            state.copied = None;
            canvas.taken.set(None);
        }
        let layout = canvas.layout.get();
        state.layout_tools(win, layout);
        state.layout_side(win, layout);
        state.tell(win, (!copied).then_some(BUSY));
        if copied && id == PIC_COPY {
            self.show_cut(win, None);
        }
    }

    /// The button has its usual name again.
    pub(in crate::workspace::files) fn forget_copied(&mut self, win: &Window) {
        win.stop_timer(COPIED_TIMER);
        self.forget_copied_path(win);
        if let Some(Preview::Picture(state)) = &mut self.preview
            && state.copied.take().is_some()
        {
            state.canvas.taken.set(None);
            let layout = state.canvas.layout.get();
            state.layout_tools(win, layout);
            state.layout_side(win, layout);
            state.player_buttons(win);
            win.repaint(PICTURE);
        }
    }

    pub(in crate::workspace::files) fn picture_action(
        &mut self,
        win: &Window,
        id: u16,
        run: impl FnOnce(&Item) -> FileOpen + Send + 'static,
    ) {
        if self.launching
            || !matches!(id, PIC_OPEN | PIC_WITH | PIC_USAGE)
            || !win.tab_stop(id) && id != PIC_OPEN
        {
            return;
        }
        let Some(Preview::Picture(state)) = &mut self.preview else {
            return;
        };
        let Some(item) = state.item.clone() else {
            return;
        };
        let version = state.canvas.file_version();
        let token = Token::default();
        state.pending = Some(token.clone());
        // The reason why there is no content stays on show.
        if state.canvas.alive() {
            state.tell(win, None);
        }
        self.launching = self.jobs.submit(move || {
            let result = checked_action(&item, version, &token, run);
            Reply::PictureAction(token, result)
        });
        if !self.launching {
            state.pending = None;
            state.tell(win, Some(FAILED));
        }
        if matches!(win.focused(), PIC_OPEN | PIC_WITH | PIC_USAGE) {
            win.focus(PICTURE);
        }
        self.enable_picture_actions(win);
    }

    pub(in crate::workspace::files) fn picture_action_ready(
        &mut self,
        win: &Window,
        token: Token,
        result: FileOpen,
    ) {
        self.launching = false;
        self.enable_picture_actions(win);
        let Some(Preview::Picture(state)) = &mut self.preview else {
            return;
        };
        if !state
            .pending
            .as_ref()
            .is_some_and(|t| Arc::ptr_eq(t, &token))
        {
            return;
        }
        state.pending = None;
        let notice = match result {
            FileOpen::Accepted | FileOpen::Cancelled if !state.canvas.alive() => return,
            FileOpen::Accepted | FileOpen::Cancelled => None,
            FileOpen::Unavailable(_) => Some((
                "File unavailable. Refresh with F5.",
                "Файл недоступний. Оновіть список клавішею F5.",
            )),
            FileOpen::Failed => Some(FAILED),
        };
        state.tell(win, notice);
    }
}

impl State {
    /// The commands along the bottom of the details and the colours over them.
    pub(in crate::workspace::files) fn layout_side(&self, win: &Window, l: Layout) {
        let hide = |id| {
            if win.focused() == id {
                win.focus(PICTURE);
            }
            win.hide(id);
        };
        let folder = self.canvas.folder();
        let pair = self.canvas.pair.get();
        let fits = |id| match id {
            PIC_ONE | PIC_OTHER => pair.is_some(),
            PIC_ROUTE | PIC_BIN => pair.is_none(),
            _ => pair.is_none() && !folder,
        };
        let all = COMMANDS.iter().filter(|command| fits(command.id)).count() as i32;
        let mut n = 0;
        for command in &COMMANDS {
            let place = fits(command.id).then(|| l.command(n, all)).flatten();
            let Some([x, y, w, h]) = place else {
                hide(command.id);
                continue;
            };
            n += 1;
            let (en, uk) = command.name;
            let one = (command.id == PIC_OTHER).into();
            if let Some(side) = pair.and_then(|pair| pair.sides.get::<usize>(one)) {
                let name = format!("{} {}", win.tr(en, uk), side.name);
                win.tool(command.id, Face::Nav, command.glyph, &name, false);
                win.place(command.id, l.x + x, l.y + y, w, h);
                continue;
            }
            let (glyph, name) = match (self.copied == Some(command.id), command.id) {
                (true, PIC_COPY) => ("\u{e73e}", win.tr("File copied", "Файл скопійовано")),
                (true, _) => ("\u{e73e}", win.tr("Path copied", "Шлях скопійовано")),
                _ => (command.glyph, win.tr(en, uk)),
            };
            win.tool(command.id, Face::Nav, glyph, name, false);
            win.place(command.id, l.x + x, l.y + y, w, h);
        }
        let swatches = self.canvas.swatches();
        for id in PIC_COLOR..PIC_COLOR_END {
            let Some(([x, y, w, h], hex)) = swatches.get(usize::from(id - PIC_COLOR)) else {
                hide(id);
                continue;
            };
            let name = win.tr("Copy the color", "Копіювати колір");
            win.draw_button(
                id,
                &format!("{name} #{hex:06X}"),
                Button {
                    frame: Some(Face::Swatch),
                    dot: Some(*hex),
                    ..Default::default()
                },
            );
            win.place(id, l.x + x, l.y + y, *w, *h);
        }
    }
}

/// How long a button says that it has copied something.
pub(in crate::workspace::files::preview) const COPIED: u32 = 1600;
const FAILED: (&str, &str) = ("Could not start this action.", "Не вдалося виконати дію.");
const BUSY: (&str, &str) = (
    "Could not copy to the clipboard. Try again.",
    "Не вдалося записати в буфер обміну. Спробуйте ще раз.",
);

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::start::paths::Query;
    use std::fs;

    #[test]
    fn commands_only_reach_the_verified_version_of_the_previewed_item() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-picture-action-{}", std::process::id()));
        fs::create_dir(&root)?;
        let path = root.join("photo.png");
        fs::write(&path, b"123")?;
        let item = Query::parse(path.to_str().unwrap())
            .unwrap()
            .unwrap()
            .resolve()
            .unwrap();
        let stamp = || {
            let meta = fs::metadata(&path).unwrap();
            (meta.len(), meta.modified().ok())
        };
        let v = stamp();
        let token = Token::default();
        let unexpected = |_: &Item| panic!("unverified action");
        assert_eq!(
            checked_action(&item, v, &token, |target| {
                assert_eq!(target, &item);
                FileOpen::Accepted
            }),
            FileOpen::Accepted
        );
        let old = Token::new(true.into());
        assert_eq!(
            checked_action(&item, v, &old, unexpected),
            FileOpen::Cancelled
        );
        fs::write(&path, b"edited")?;
        assert_eq!(
            checked_action(&item, v, &token, unexpected),
            FileOpen::Unavailable(Issue::Changed)
        );
        let backup = root.join("previous.png");
        fs::rename(&path, &backup)?;
        fs::write(&path, b"edited")?;
        assert_eq!(
            checked_action(&item, stamp(), &token, unexpected),
            FileOpen::Unavailable(Issue::Changed)
        );
        fs::remove_file(path)?;
        assert_eq!(
            checked_action(&item, v, &token, unexpected),
            FileOpen::Unavailable(Issue::Missing)
        );
        fs::remove_file(backup)?;
        fs::remove_dir(root)
    }
}
