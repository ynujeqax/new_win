//! Pointer and keyboard navigation for the column-major All apps view.
use super::*;

#[derive(Default)]
pub(super) struct CatalogInput {
    pub(super) anchor: usize,
    grab: Option<i32>,
    pub(super) released: bool,
}

impl Ui {
    pub(super) fn choose_page(&mut self) {
        let uk = self.menu.settings.language == Language::Ukrainian;
        let tr = |en, ua| if uk { ua } else { en };
        let mut actions = Vec::new();
        if self.menu.page() > 0 {
            actions.push((1, tr("First page", "Перша сторінка")));
            actions.push((2, tr("Previous page", "Попередня сторінка")));
        }
        if self.menu.page() + 1 < self.menu.pages() {
            actions.push((3, tr("Next page", "Наступна сторінка")));
            actions.push((4, tr("Last page", "Остання сторінка")));
        }
        let delta = match self.window.popup(PAGE, &actions) {
            Ok(1) => isize::MIN,
            Ok(2) => -1,
            Ok(3) => 1,
            Ok(4) => isize::MAX,
            _ => return,
        };
        if self.page(delta) {
            self.next_focus = Some(PAGE)
        }
    }

    pub(super) fn sort_catalog(&mut self) {
        if let Some(slot) = self.menu.reverse_catalog(self.catalog_input.anchor) {
            self.catalog_input.anchor = slot;
            self.next_focus = Some(FIRST + slot as u16);
            self.reset_notice();
        }
    }

    pub(super) fn catalog_message(&mut self, id: u16, msg: &MSG) -> Result<()> {
        self.catalog_input.released = false;
        if self.menu.view() != View::Catalog
            || self.editor.is_some()
            || self.power.open()
            || self.log.open
        {
            self.catalog_input.grab = None;
            return Ok(());
        }
        if matches!(msg.message, WM_KEYDOWN | WM_LBUTTONDOWN) {
            let focused = self.window.focus_id();
            if (FIRST..SORT).contains(&focused) {
                self.catalog_input.anchor = usize::from(focused - FIRST);
            }
        }
        if msg.message == WM_LBUTTONUP {
            self.catalog_input.released = self.catalog_input.grab.take().is_some() && id == TRACK;
        }
        if id != TRACK || !matches!(msg.message, WM_LBUTTONDOWN | WM_MOUSEMOVE) {
            return Ok(());
        }
        let Some(scroll) = self.menu.scroll() else {
            return Ok(());
        };
        let y = ((msg.lParam.0 >> 16) as i16 as i32) * 96 / self.window.dpi as i32;
        if msg.message == WM_LBUTTONDOWN {
            self.catalog_input.grab = Some(
                if (scroll.offset..scroll.offset + scroll.length).contains(&y) {
                    y - scroll.offset
                } else {
                    scroll.length / 2
                },
            );
        } else if msg.wParam.0 & 1 == 0 {
            self.catalog_input.grab = None;
        }
        if let Some(anchor) = self.catalog_input.grab
            && self.menu.scroll_to(y - anchor)
        {
            self.page_changed();
            self.redraw()?;
        }
        Ok(())
    }

    pub(super) fn catalog_navigation(&mut self, key: VIRTUAL_KEY, id: u16) -> Result<()> {
        if id == TRACK {
            let delta = match key {
                VK_HOME => isize::MIN,
                VK_END => isize::MAX,
                VK_LEFT | VK_UP => -1,
                _ => 1,
            };
            if self.page(delta) {
                self.redraw()?
            }
            return Ok(());
        }
        let len = self.menu.visible();
        let rows = self.menu.layout.catalog().rows;
        let next = if len == 0 {
            if id == EDIT { ALL } else { EDIT }
        } else if (FIRST..SORT).contains(&id) {
            let i = usize::from(id - FIRST);
            match key {
                VK_HOME => FIRST,
                VK_END => FIRST + len as u16 - 1,
                VK_UP if i.is_multiple_of(rows) => EDIT,
                VK_UP => id - 1,
                VK_DOWN if (i + 1).is_multiple_of(rows) || i + 1 == len => ALL,
                VK_DOWN => id + 1,
                VK_LEFT if i >= rows => id - rows as u16,
                VK_RIGHT if (i / rows + 1) * rows < len => FIRST + (i + rows).min(len - 1) as u16,
                _ => id,
            }
        } else if key == VK_UP || key == VK_END {
            FIRST + len as u16 - 1
        } else {
            FIRST
        };
        self.window.focus(next);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::start::{App, menu::Layout};
    fn data() -> Index {
        Index::new(
            (0..55)
                .map(|i| App {
                    id: i.to_string(),
                    name: format!("App {i}"),
                })
                .collect(),
        )
    }
    fn assert_layout(f: &Frame) {
        let (w, h) = (f.width, f.height);
        for (i, c) in f.controls.iter().enumerate() {
            let (x, y, cw, ch) = c.bounds;
            assert!(
                c.id <= APPEARANCE
                    && cw > 0
                    && ch > 0
                    && x >= 0
                    && y >= 0
                    && x + cw <= w
                    && y + ch <= h,
                "{w}×{h} {} {:?}",
                c.id,
                c.bounds
            );
            if let Some(view) = &f.result
                && !f.status.is_empty()
            {
                let (sx, sy, sw, sh) = view.status;
                assert!(
                    x + cw <= sx || sx + sw <= x || y + ch <= sy || sy + sh <= y,
                    "status at {w}×{h} overlaps {} {:?}",
                    c.id,
                    c.bounds
                );
            }
            for prev in &f.controls[..i] {
                let (px, py, pw, ph) = prev.bounds;
                assert_ne!(c.id, prev.id);
                assert!(
                    x + cw <= px || px + pw <= x || y + ch <= py || py + ph <= y,
                    "{w}×{h} {} {:?} overlaps {} {:?}",
                    c.id,
                    c.bounds,
                    prev.id,
                    prev.bounds
                );
            }
        }
    }

    #[test]
    fn all_modes_use_only_allocated_non_overlapping_controls() {
        for w in [
            280, 320, 360, 375, 376, 420, 479, 480, 490, 510, 590, 640, 736,
        ] {
            for h in [248, 288, 296, 350, 424, 512] {
                for large in [false, true] {
                    let mut menu = Menu::new(Layout::fit(w + 24, h + 24), Settings::default());
                    menu.settings.appearance.large = large;
                    menu.resize(menu.layout);
                    menu.replace_catalog(data());
                    menu.toggle_catalog();
                    let f = Frame::build(&menu, 96, Notice::Idle, &HashMap::new());
                    assert_eq!(
                        f.controls
                            .iter()
                            .filter(|c| c.kind == Kind::Catalog)
                            .count(),
                        menu.visible()
                    );
                    assert_layout(&f);
                    let has = |id| f.controls.iter().any(|c| c.id == id);
                    assert!(!has(PREV) && !has(NEXT) && f.page.is_empty());
                    assert_eq!(has(PAGE), has(TRACK) && menu.layout.width < 376);
                    menu.toggle_catalog();
                    menu.settings.pins = menu
                        .catalog()
                        .search("")
                        .into_iter()
                        .take(45)
                        .map(|v| {
                            new_win::start::groups::Pin::App(
                                menu.catalog().get(v.index).unwrap().clone(),
                            )
                        })
                        .collect();
                    for q in ["", "App"] {
                        menu.set_query(q.to_owned());
                        menu.turn(1);
                        let f = Frame::build(&menu, 96, Notice::Idle, &HashMap::new());
                        assert_layout(&f);
                        if menu.view() == View::Results {
                            menu.choose(0, true).unwrap();
                            let f = Frame::build(&menu, 96, Notice::Pinned, &HashMap::new());
                            assert_layout(&f);
                            assert!(
                                f.controls.iter().any(|c| c.id == SECONDARY),
                                "{w}×{h} large={large}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn scrollbar_release_does_not_advance_an_extra_page() -> Result<()> {
        let mut ui = Ui::new()?;
        ui.menu.resize(Layout::fit(1920, 1080));
        ui.menu.replace_catalog(data());
        ui.menu.toggle_catalog();
        ui.icon_request = true;
        ui.redraw()?;
        let mut msg = MSG {
            hwnd: ui.window.child(TRACK),
            message: WM_LBUTTONDOWN,
            ..Default::default()
        };
        ui.catalog_message(TRACK, &msg)?;
        msg.message = WM_LBUTTONUP;
        ui.catalog_message(TRACK, &msg)?;
        // An owner-drawn BUTTON sends BN_CLICKED synchronously on release.
        unsafe {
            SendMessageW(
                ui.window.handle,
                WM_COMMAND,
                Some(WPARAM(TRACK as usize)),
                Some(LPARAM(msg.hwnd.0 as isize)),
            );
        }
        ui.drain()?;
        assert_eq!(ui.menu.page(), 0);
        ui.act(TRACK);
        assert_eq!(ui.menu.page(), 1);
        Ok(())
    }

    #[test]
    fn secondary_press_expires_when_a_catalog_button_changes_owner() -> Result<()> {
        let mut ui = Ui::new()?;
        ui.menu.resize(Layout::fit(1920, 1080));
        ui.menu.replace_catalog(data());
        ui.menu.toggle_catalog();
        ui.icon_request = true;
        ui.redraw()?;
        let down = MSG {
            hwnd: ui.window.child(FIRST),
            message: WM_RBUTTONDOWN,
            wParam: WPARAM(2),
            ..Default::default()
        };
        ui.dispatch(&down)?;
        assert!(ui.context_matches(FIRST));
        assert!(!ui.context_matches(FIRST));
        ui.dispatch(&down)?;
        assert!(!ui.context_matches(FIRST + 1));
        ui.dispatch(&down)?;
        assert!(ui.page(1));
        assert!(!ui.context_matches(FIRST));
        ui.dispatch(&down)?;
        ui.sort_catalog();
        assert!(!ui.context_matches(FIRST));
        // A keyboard context request never needs a pointer press.
        let _ = window::events();
        unsafe {
            SendMessageW(
                ui.window.handle,
                WM_CONTEXTMENU,
                Some(WPARAM(down.hwnd.0 as usize)),
                Some(LPARAM(-1)),
            );
        }
        assert!(matches!(
            window::events().as_slice(),
            [Event::Context(FIRST)]
        ));
        Ok(())
    }

    #[test]
    fn all_twenty_four_slots_address_the_right_app_including_after_sort() -> Result<()> {
        let mut ui = Ui::new()?;
        ui.menu.resize(Layout::fit(1920, 1080));
        ui.menu.replace_catalog(data());
        ui.menu.toggle_catalog();
        ui.icon_request = true;
        ui.redraw()?;
        for i in 0..24 {
            assert_eq!(ui.target(FIRST + i).unwrap().id, i.to_string());
            assert!(ui.window.order.contains(&(FIRST + i)));
        }
        assert!(ui.target(TRACK).is_none());
        ui.catalog_input.anchor = 23;
        ui.sort_catalog();
        assert_eq!(ui.target(ui.next_focus.unwrap()).unwrap().id, "23");
        assert_eq!(ui.menu.page(), 1);
        assert!(!unsafe { IsWindowVisible(ui.window.handle) }.as_bool());
        let sort = |menu: &Menu| {
            let f = Frame::build(menu, 96, Notice::Idle, &HashMap::new());
            let c = f.controls.into_iter().find(|c| c.id == SORT).unwrap();
            (c.text, c.name)
        };
        let words = |text: &str| (text.to_owned(), format!("Sort · {text}"));
        assert_eq!(sort(&ui.menu), words("Name Z–A"));
        ui.sort_catalog();
        assert_eq!(sort(&ui.menu), words("Name A–Z"));
        Ok(())
    }
}
