use super::*;

impl Files {
    pub(in crate::workspace::files) fn picture_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> Option<bool> {
        if !matches!(self.preview, Some(Preview::Picture(_))) {
            return None;
        }
        if mods.alt
            || !matches!(
                id,
                PREVIEW | PICTURE..PIC_END | PREVIEW_PREV | PREVIEW_NEXT | PREVIEW_BUTTON
            )
        {
            return None;
        }
        if let Some(handled) = self.search_key(win, key, id, mods) {
            return Some(handled);
        }
        if let Some(handled) = self.pair_key(win, key, id, mods) {
            return handled;
        }
        let edit = matches!(id, PIC_FIND | PIC_PAGE);
        let copy = match (key, mods.ctrl, mods.shift) {
            (VK_C, true, true) => Some(PIC_ROUTE),
            (VK_C, true, false) if !edit => {
                if !self.text_chosen(win) {
                    Some(PIC_COPY)
                } else if id == PREVIEW {
                    // The field copies its selection itself.
                    None
                } else {
                    // The selection shows also after a click on a button.
                    controls::reader::copy(win.child(PREVIEW));
                    return Some(true);
                }
            }
            _ => None,
        };
        if let Some(copy) = copy {
            self.copy_shown(win, copy);
            return Some(true);
        }
        if key == VK_DELETE && mods.plain() && !edit {
            self.recycle_shown(win);
            return Some(true);
        }
        if key == VK_Z && mods.ctrl && !mods.shift && !edit {
            self.bring_back(win);
            return Some(true);
        }
        if mods.plain() && self.map_key(win, key, id) {
            return Some(true);
        }
        if key == VK_RETURN && mods.plain() && matches!(id, PICTURE | PREVIEW) {
            self.picture_button(win, PIC_OPEN);
            return Some(true);
        }
        if let Some(handled) = self.player_key(win, key, id, mods) {
            return handled;
        }
        if key == VK_SPACE && !matches!(id, PICTURE | PREVIEW) {
            return Some(false);
        }
        if let Some(handled) = self.page_key(win, key, id, mods) {
            return handled;
        }
        let Some(Preview::Picture(s)) = &self.preview else {
            return None;
        };
        if matches!(key, VK_LEFT | VK_RIGHT) && mods.plain() {
            self.step_preview(win, key == VK_RIGHT);
            return Some(true);
        }
        if s.canvas.text() && !edit {
            let size = match key {
                VK_0 | VK_NUMPAD0 if mods.ctrl => PIC_FIT,
                VK_ADD | VK_OEM_PLUS => PIC_PLUS,
                VK_SUBTRACT | VK_OEM_MINUS => PIC_MINUS,
                _ => return None,
            };
            self.picture_button(win, size);
            return Some(true);
        }
        if !s.canvas.layout.get().image_visible() || !s.canvas.shown() {
            return None;
        }
        if key == VK_R && !mods.ctrl && !edit && s.canvas.page.get().is_none() {
            self.picture_button(win, if mods.shift { PIC_LEFT } else { PIC_RIGHT });
            return Some(true);
        }
        let view = s.canvas.view();
        let old = s.canvas.zoom.get();
        let step = win.px(48);
        let next = match key {
            VK_0 | VK_NUMPAD0 if mods.ctrl => Zoom::Fit,
            VK_1 | VK_NUMPAD1 if mods.ctrl => Zoom::ACTUAL,
            VK_ADD | VK_OEM_PLUS => view.adjust(old, 1.25, None),
            VK_SUBTRACT | VK_OEM_MINUS => view.adjust(old, 0.8, None),
            VK_LEFT if mods.ctrl => view.pan(old, step, 0),
            VK_RIGHT if mods.ctrl => view.pan(old, -step, 0),
            VK_UP if mods.ctrl => view.pan(old, 0, step),
            VK_DOWN if mods.ctrl => view.pan(old, 0, -step),
            _ => return None,
        };
        s.set_zoom(win, next);
        Some(true)
    }

    pub(in crate::workspace::files) fn picture_button(&mut self, win: &Window, id: u16) {
        if let Some(Preview::Picture(s)) = &self.preview
            && s.canvas.folder()
        {
            match id {
                PIC_OPEN => return self.leave_map(win, None),
                PIC_LEFT => return self.map_up(win),
                _ => {}
            }
        }
        if id == PIC_OPEN {
            self.picture_action(win, id, |item| {
                // Tests check the item but never start a program.
                if cfg!(test) {
                    return shell::FileOpen::Accepted;
                }
                shell::open_associated(item)
            });
            return;
        }
        if id == PIC_WITH {
            self.picture_action(win, id, shell::choose_application);
            return;
        }
        if matches!(
            id,
            PIC_COPY | PIC_ROUTE | PIC_GRAB | PIC_COLOR..PIC_COLOR_END
        ) {
            self.copy_shown(win, id);
            return;
        }
        if id == PIC_BIN {
            self.recycle_shown(win);
            return;
        }
        if matches!(id, PIC_ONE | PIC_OTHER) {
            self.leave_pair(win, usize::from(id - PIC_ONE));
            return;
        }
        if matches!(id, PIC_BEFORE | PIC_AFTER) {
            self.next_match(win, id == PIC_AFTER);
            return;
        }
        if id == PIC_USAGE {
            self.picture_action(win, id, |item| match crate::workspace::diagnose(item) {
                Ok(()) => shell::FileOpen::Accepted,
                Err(_) => shell::FileOpen::Failed,
            });
            return;
        }
        if id == PIC_CODE {
            self.encoding_menu(win);
            return;
        }
        if id == PIC_SOURCE {
            self.toggle_source(win);
            return;
        }
        if matches!(id, PIC_TRACK..PIC_END) {
            self.player_button(win, id);
            return;
        }
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return;
        };
        if id == PIC_DETAILS && s.canvas.layout.get().width < 800 {
            s.details = !s.details;
            self.layout(win);
            return;
        }
        if s.canvas.text() {
            s.letters = match id {
                PIC_MINUS => s.letters - 10,
                PIC_PLUS => s.letters + 10,
                PIC_FIT => 100,
                _ => return,
            }
            .clamp(70, 200);
            controls::reader::enlarge(win.child(PREVIEW), s.letters);
            s.zoom_buttons(win);
            return;
        }
        if !s.canvas.layout.get().image_visible() || !s.canvas.shown() {
            return;
        }
        if matches!(id, PIC_LEFT | PIC_RIGHT) {
            if s.canvas.rotate(id == PIC_RIGHT) {
                s.zoom_buttons(win);
                win.repaint(PICTURE);
            }
            return;
        }
        let view = s.canvas.view();
        let old = s.canvas.zoom.get();
        let next = match id {
            PICTURE | PIC_FIT if old != Zoom::Fit => Zoom::Fit,
            PICTURE | PIC_FIT => Zoom::ACTUAL,
            PIC_MINUS => view.adjust(old, 0.8, None),
            PIC_PLUS => view.adjust(old, 1.25, None),
            _ => return,
        };
        s.set_zoom(win, next);
    }

    pub(in crate::workspace::files) fn cancel_picture_drag(&mut self, win: &Window) {
        if let Some(Preview::Picture(s)) = &mut self.preview
            && s.drag.take().is_some()
            && {
                if let Some(player) = s.canvas.player.get() {
                    player.held.set(None);
                }
                unsafe { GetCapture() == win.handle }
            }
        {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
    }

    pub(in crate::workspace::files) fn picture_pointer(
        &mut self,
        win: &Window,
        id: u16,
        msg: &MSG,
    ) -> bool {
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return false;
        };
        // The text scrolls and selects by itself.
        if id == PREVIEW && s.drag.is_none() {
            return false;
        }
        let message = msg.message;
        if message == WM_MOUSEMOVE && win.filled() {
            let at = (msg.pt.x, msg.pt.y);
            if s.pointer.replace(at).is_some_and(|old| old != at) {
                self.show_controls(win, true);
            }
            let Some(Preview::Picture(s)) = &self.preview else {
                return false;
            };
            if s.drag.is_none() {
                return false;
            }
        }
        if id == PIC_TRACK && matches!(message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
            return self.hold_track(win, msg.pt);
        }
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return false;
        };
        if s.drag.is_none() && id != PICTURE && message != WM_MOUSEWHEEL {
            return false;
        }
        let mut p = msg.pt;
        let hwnd = win.child(PICTURE);
        if !unsafe { ScreenToClient(hwnd, &mut p) }.as_bool() {
            self.cancel_picture_drag(win);
            return false;
        }
        let l = s.canvas.layout.get();
        let outside = !contains(l.body(), p);
        if s.canvas.mapped() && s.drag.is_none() && id == PICTURE {
            match message {
                WM_MOUSEMOVE => {
                    self.point_at_map(win, Some(p));
                    return false;
                }
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if self.press_map(win, p) => {
                    win.focus(PICTURE);
                    return true;
                }
                _ => {}
            }
        }
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return false;
        };
        let view = s.canvas.view();
        let old = s.canvas.zoom.get();
        let on_image = l.image_visible() && s.canvas.shown() && contains(view.area, p);
        if let Some(drag) = s.drag {
            if unsafe { GetCapture() } != win.handle
                || message == WM_MOUSEMOVE && msg.wParam.0 & 1 == 0
                || matches!(message, WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDOWN)
            {
                self.cancel_picture_drag(win);
            } else if matches!(message, WM_MOUSEMOVE | WM_LBUTTONUP) {
                if let Drag::Pan(origin) = drag {
                    s.set_zoom(win, view.pan(old, p.x - origin.x, p.y - origin.y));
                    s.drag = Some(Drag::Pan(p));
                }
                if let Drag::Line(beside) = drag
                    && s.canvas.move_line(p.x - beside)
                {
                    win.repaint(PICTURE);
                }
                if matches!(drag, Drag::Seek) {
                    self.drag_track(win, msg.pt, message == WM_LBUTTONUP);
                }
                if message == WM_LBUTTONUP {
                    self.cancel_picture_drag(win);
                    if matches!(drag, Drag::Press) && !outside {
                        self.toggle_playing(win);
                    }
                    if matches!(drag, Drag::Backdrop) && outside {
                        self.end_preview(win);
                    }
                }
            }
            return true;
        }
        let video = s.canvas.video_area().is_some_and(|area| contains(area, p));
        if message == WM_MOUSEWHEEL {
            if s.canvas.player.get().is_some() {
                s.wheel += i32::from((msg.wParam.0 >> 16) as i16);
                let ticks = s.wheel / 120;
                s.wheel %= 120;
                if !outside && ticks != 0 {
                    self.wheel_volume(win, ticks);
                }
                return true;
            }
            if on_image {
                s.wheel += i32::from((msg.wParam.0 >> 16) as i16);
                let ticks = s.wheel / 120;
                s.wheel %= 120;
                // The low word of the message has the state of the keys.
                let zooming = msg.wParam.0 & 8 != 0 || s.canvas.page.get().is_none();
                if ticks != 0 && !zooming {
                    self.wheel_page(win, ticks);
                } else if ticks != 0 {
                    s.set_zoom(win, view.adjust(old, 1.25f64.powi(ticks), Some(p)));
                }
            }
            return true;
        }
        if id != PICTURE || msg.hwnd != hwnd {
            return false;
        }
        match message {
            // The first click has played or paused it, and that is taken back.
            WM_LBUTTONDBLCLK if video => {
                self.toggle_playing(win);
                self.player_button(win, PIC_FULL);
            }
            WM_LBUTTONDBLCLK if on_image => self.picture_button(win, PICTURE),
            WM_LBUTTONDOWN => {
                win.focus(PICTURE);
                let taken = s.canvas.on_line(p);
                let drag = if outside {
                    Drag::Backdrop
                } else if let Some(beside) = taken {
                    Drag::Line(beside)
                } else if on_image && s.canvas.compares() && old == Zoom::Fit {
                    // The whole picture has nothing to move but the line.
                    if s.canvas.move_line(p.x) {
                        win.repaint(PICTURE);
                    }
                    Drag::Line(0)
                } else if on_image {
                    Drag::Pan(p)
                } else if video {
                    Drag::Press
                } else {
                    return true;
                };
                unsafe {
                    SetCapture(win.handle);
                    if GetCapture() == win.handle {
                        s.drag = Some(drag);
                    }
                }
            }
            WM_LBUTTONUP | WM_LBUTTONDBLCLK => {}
            _ => return false,
        }
        true
    }
}
