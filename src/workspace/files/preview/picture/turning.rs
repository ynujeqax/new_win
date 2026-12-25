//! Pages of a document. One page is drawn at a time. The page on show stays
//! until the next one is ready, and only the last request counts.
use super::*;

impl Files {
    /// The field shows the page that was asked for last.
    pub(in crate::workspace::files) fn number_page(&self, win: &Window) {
        if let Some(Preview::Picture(s)) = &self.preview
            && s.canvas.page.get().is_some()
        {
            win.text(PIC_PAGE, &(s.wanted + 1).to_string());
        }
    }

    fn turn_to(&mut self, win: &Window, page: u32) {
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return;
        };
        let (Some((shown, count)), Some(item)) = (s.canvas.page.get(), s.item.clone()) else {
            return;
        };
        s.wanted = page.min(count - 1);
        if s.turning.is_none() && s.wanted != shown {
            let wanted = s.wanted;
            let token = Token::default();
            s.turning = Some(token.clone());
            if !self.jobs.submit(move || {
                let page = local::pdf::page(&item, wanted, || cancelled(&token));
                Reply::Turned(token, page)
            }) {
                s.turning = None;
                s.wanted = shown;
            }
        }
        self.number_page(win);
    }

    fn turn_by(&mut self, win: &Window, pages: i32) {
        if let Some(Preview::Picture(s)) = &self.preview {
            self.turn_to(win, s.wanted.saturating_add_signed(pages));
        }
    }

    pub(in crate::workspace::files) fn page_ready(
        &mut self,
        win: &Window,
        token: Token,
        page: io::Result<local::pdf::Page>,
    ) {
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return;
        };
        let ours = |t: &mut Token| Arc::ptr_eq(t, &token);
        if s.turning.take_if(ours).is_none() {
            return;
        }
        let version = s.canvas.file_version();
        let page = page.ok().filter(|page| {
            // Another version of the file may have other pages.
            (page.picture.bytes, page.picture.modified) == version
        });
        let Some(page) = page else {
            s.wanted = s.canvas.page.get().map_or(0, |p| p.0);
            s.canvas.notice.set(Some((
                "Page unavailable. If the file changed, refresh with F5.",
                "Сторінка недоступна. Якщо файл змінився, оновіть список клавішею F5.",
            )));
            self.number_page(win);
            win.repaint(PICTURE);
            return;
        };
        let back = s.canvas.page.get().is_some_and(|p| p.0 > page.index);
        let facts = super::super::pages::facts(Some(&page));
        s.canvas.turn(page.picture, facts, (page.index, page.count));
        s.canvas.notice.set(None);
        // An enlarged page continues from the edge that was read last.
        if let Zoom::Manual { scale, u, .. } = s.canvas.zoom.get() {
            let v = if back { 1. } else { 0. };
            s.canvas.zoom.set(Zoom::Manual { scale, u, v });
        }
        s.name(win);
        s.zoom_buttons(win);
        let wanted = s.wanted;
        self.turn_to(win, wanted);
    }

    /// Moves over an enlarged page first and turns it at its edge.
    pub(super) fn wheel_page(&mut self, win: &Window, ticks: i32) {
        let Some(Preview::Picture(s)) = &self.preview else {
            return;
        };
        let view = s.canvas.view();
        let old = s.canvas.zoom.get();
        let next = view.pan(old, 0, ticks * win.px(96));
        if view.image(old) == view.image(next) {
            self.turn_by(win, -ticks);
        } else {
            s.set_zoom(win, next);
        }
    }

    /// Nothing when the key means the same as for an image.
    pub(super) fn page_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> Option<Option<bool>> {
        let Some(Preview::Picture(s)) = &self.preview else {
            return None;
        };
        s.canvas.page.get()?;
        let edit = id == PIC_PAGE;
        match key {
            VK_PRIOR if mods.plain() => self.turn_by(win, -1),
            VK_NEXT if mods.plain() => self.turn_by(win, 1),
            VK_HOME if mods.plain() && !edit => self.turn_to(win, 0),
            VK_END if mods.plain() && !edit => self.turn_to(win, u32::MAX),
            VK_RETURN if edit => {
                let number = win.value(PIC_PAGE).trim().parse::<u32>();
                match number.ok().and_then(|n| n.checked_sub(1)) {
                    Some(page) => self.turn_to(win, page),
                    None => self.number_page(win),
                }
                win.select_all(PIC_PAGE);
            }
            VK_ESCAPE | VK_TAB => return None,
            VK_0 | VK_1 | VK_NUMPAD0 | VK_NUMPAD1 if mods.ctrl => return None,
            // The field keeps its own keys.
            _ if edit => return Some(Some(false)),
            _ => return None,
        }
        Some(Some(true))
    }
}
