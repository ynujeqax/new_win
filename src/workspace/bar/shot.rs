//! A new picture of the screen, for some seconds above the end of the bar. A
//! click opens it, a drag takes it into another program as a file.
use super::{
    flyout::{self, Art, Item, Panel, Style},
    *,
};
use crate::{
    clipboard::{self, list::Picture},
    theme::size,
    workspace::window::emit,
};
use new_win::native::{
    local::image::{self, Bitmap},
    shots,
};
use std::sync::Arc;
use windows::Win32::System::SystemInformation::GetLocalTime;

pub(super) const LEAVE: usize = 20;
pub(super) const COME: usize = 24;
const OPEN: u16 = flyout::FIRST_ID;
const SAVE: u16 = OPEN + 1;
const REMOVE: u16 = OPEN + 2;
const ABOVE: u16 = OPEN + 3;
const DRAW: u16 = OPEN + 4;
const WIDTH: i32 = 300;
/// How long it stays, and again after the pointer was on it.
const STAY: u32 = 6000;
const AGAIN: u32 = 1500;
/// Windows covers the whole screen while somebody chooses a part of it, and for
/// a moment after the picture is copied.
const COVERED: Duration = Duration::from_secs(2);

/// Read on a worker thread.
pub(super) struct Taken {
    picture: Picture,
    large: Bitmap,
}

/// A picture that is not on the screen yet.
pub(super) struct Waiting {
    taken: Taken,
    listed: Option<u32>,
    since: Instant,
}

impl Taken {
    pub fn new(picture: &Picture) -> Option<Self> {
        Some(Self {
            picture: picture.clone(),
            large: image::of_png(&picture.png, 2 * WIDTH as u32).ok()?,
        })
    }
}

pub(super) struct View {
    pub panel: Panel,
    picture: Picture,
    art: Art,
    name: String,
    saved: bool,
    /// Where the picture was pressed.
    press: Option<POINT>,
    dragged: bool,
    /// The state of the clipboard that has it.
    sequence: u32,
    /// Its place in the list of copied things.
    listed: Option<u32>,
}

impl View {
    fn render(&mut self, win: &Window, focus: u16) -> Result<()> {
        let wide = WIDTH - 24;
        let (w, h) = self.picture.size;
        let high = (i64::from(wide) * i64::from(h) / i64::from(w)).clamp(56, 172) as i32;
        let open = win.tr("Open the screenshot", "Відкрити знімок екрана");
        let mut picture = Item::label([12, 12, wide, high], Style::Shot, "").button(OPEN, open);
        picture.art = Some(self.art.clone());
        let y = high + 20;
        let remove = win.tr("Remove the screenshot", "Прибрати знімок екрана");
        let save = win.tr("Save", "Зберегти");
        let first = match self.saved {
            true => Item::label(
                [16, y, 168, 32],
                Style::Label,
                win.tr("Saved in Screenshots", "Збережено у «Знімки екрана»"),
            ),
            false => Item::label([12, y, 118, 32], Style::Plain("\u{e896}"), save).button(
                SAVE,
                win.tr("Save the screenshot", "Зберегти знімок екрана"),
            ),
        };
        let tool = |n, mark| {
            let place = [WIDTH - 44 - size::MARKS * n, y, 32, 32];
            Item::label(place, Style::Tool(16), mark)
        };
        let above = win.tr("Keep above all windows", "Тримати поверх усіх вікон");
        let draw = win.tr("Draw on it", "Малювати на ньому");
        let items = vec![
            picture,
            first,
            tool(2, marks::SIGN).button(DRAW, draw),
            tool(1, above::SIGN).button(ABOVE, above),
            tool(0, "\u{e74d}").button(REMOVE, remove),
        ];
        self.panel.update(win, (WIDTH, y + 44), items, focus, false)
    }
}

pub(super) fn name(win: &Window) -> String {
    let now = unsafe { GetLocalTime() };
    format!(
        "{} {}-{:02}-{:02} {:02}-{:02}-{:02}.png",
        win.tr("Screenshot", "Знімок екрана"),
        now.wYear,
        now.wMonth,
        now.wDay,
        now.wHour,
        now.wMinute,
        now.wSecond
    )
}

impl Bar {
    fn shot(&mut self) -> Option<&mut View> {
        match &mut self.overlay {
            Some(Overlay::Shot(view)) => Some(view),
            _ => None,
        }
    }

    pub(super) fn shot_panel(&mut self, win: &Window, taken: Taken, listed: Option<u32>) {
        self.shot_waits = Some(Waiting {
            taken,
            listed,
            since: Instant::now(),
        });
        self.shot_comes(win);
    }

    /// Also while the bar hides itself, but not over a panel that somebody uses
    /// or a program that fills the screen.
    pub(super) fn shot_comes(&mut self, win: &Window) {
        win.stop_timer(COME);
        let Some(waiting) = self.shot_waits.take().filter(|_| !self.busy()) else {
            return;
        };
        if self.covered_now(win) {
            if waiting.since.elapsed() < COVERED {
                self.shot_waits = Some(waiting);
                win.timer(COME, 100);
            }
            return;
        }
        let Waiting { taken, listed, .. } = waiting;
        let Some(art) = crate::surface::Surface::from_image(&taken.large) else {
            return;
        };
        self.remember_front(win);
        self.hide_panel(win);
        let title = win.tr("Screenshot", "Знімок екрана");
        let view = Panel::new(win, flyout::CORNER, title).and_then(|panel| {
            let mut view = View {
                panel,
                picture: taken.picture,
                art: Art(Rc::new(art)),
                name: name(win),
                saved: false,
                press: None,
                dragged: false,
                sequence: clipboard::sequence(),
                listed,
            };
            view.panel.passive = true;
            view.render(win, OPEN)?;
            Ok(view)
        });
        if let Ok(view) = view {
            self.overlay = Some(Overlay::Shot(Box::new(view)));
            win.timer(LEAVE, STAY);
        }
    }

    pub(super) fn shot_leaves(&mut self, win: &Window) {
        win.stop_timer(LEAVE);
        let Some(view) = self.shot() else {
            return;
        };
        let used = crate::workspace::window::held(VK_LBUTTON) || preview::over(view.panel.hwnd);
        match used {
            true => win.timer(LEAVE, AGAIN),
            false => self.hide_panel(win),
        }
    }

    pub(super) fn shot_click(&mut self, win: &Window, id: u16) {
        let Some(view) = self.shot() else {
            return;
        };
        if std::mem::take(&mut view.dragged) {
            return;
        }
        let (name, png) = (view.name.clone(), view.picture.png.clone());
        let (sequence, listed) = (view.sequence, view.listed);
        match id {
            OPEN => {
                self.hide_panel(win);
                // No test opens a program.
                self.start_job(win, move || {
                    cfg!(test) || {
                        let file = shots::aside(&name, &png);
                        file.is_ok_and(|file| shell::open_file(&file).is_ok())
                    }
                });
            }
            SAVE => self.save_shot(win, name, png),
            ABOVE => {
                let picture = view.picture.clone();
                self.keep_above(win, picture, name);
            }
            DRAW => {
                let picture = view.picture.clone();
                self.draw_on(win, picture, name, None);
            }
            REMOVE => {
                if let Some(id) = listed {
                    self.copies.list.remove(id);
                }
                // Something else can be there by now.
                if !cfg!(any(test, feature = "test-profile")) && clipboard::sequence() == sequence {
                    clipboard::clear(win.handle);
                }
                self.hide_panel(win);
            }
            _ => {}
        }
    }

    pub(super) fn save_shot(&mut self, win: &Window, name: String, png: Arc<[u8]>) {
        // No test and no trial writes into the folder of the user.
        let save =
            move || cfg!(any(test, feature = "test-profile")) || shots::save(&name, &png).is_ok();
        if !self.jobs.submit(move || Reply::ShotSaved(save())) {
            self.marks_kept(win, marks::Way::Save, false);
            self.command_error(win);
        }
    }

    pub(super) fn shot_saved(&mut self, win: &Window, done: bool) {
        self.marks_kept(win, marks::Way::Save, done);
        if !done {
            return win.error(win.tr(
                "Could not save the screenshot.",
                "Не вдалося зберегти знімок екрана.",
            ));
        }
        if let Some(view) = self.shot() {
            view.saved = true;
            let _ = view.render(win, OPEN);
            win.timer(LEAVE, STAY / 2);
        } else {
            let text = win.tr("Saved in Screenshots", "Збережено у «Знімки екрана»");
            self.say(win, "\u{e73e}", text);
        }
    }

    pub(super) fn shot_pointer(&mut self, win: &Window, id: u16, msg: u32) {
        let Some(view) = self.shot() else {
            return;
        };
        view.panel.pointer(id, msg);
        match msg {
            WM_LBUTTONDOWN => {
                view.press = (id == OPEN).then(Panel::point);
                view.dragged = false;
            }
            WM_LBUTTONUP => view.press = None,
            WM_MOUSEMOVE => {
                let (now, far) = (Panel::point(), win.px(5));
                let away =
                    |from: &mut POINT| (now.x - from.x).abs().max((now.y - from.y).abs()) >= far;
                if view.press.take_if(away).is_none() {
                    return;
                }
                view.dragged = true;
                let _ = unsafe { ReleaseCapture() };
                let file = shots::aside(&view.name, &view.picture.png);
                match file.map(|file| clipboard::data_object(&[&file])) {
                    Ok(Ok(data)) => {
                        emit(Event::Drag(data));
                        win.timer(LEAVE, AGAIN);
                    }
                    _ => self.command_error(win),
                }
            }
            _ => {}
        }
    }

    /// Only after a click on the card, which has no keyboard by itself.
    pub(super) fn shot_key(&mut self, win: &Window, key: VIRTUAL_KEY, shift: bool) {
        let Some(view) = self.shot() else {
            return;
        };
        let mut order = vec![OPEN, SAVE, DRAW, ABOVE, REMOVE];
        order.retain(|&id| view.panel.contains(id));
        match key {
            VK_ESCAPE => self.hide_panel(win),
            VK_TAB => view.panel.tab(win, &order, shift),
            VK_RETURN | VK_SPACE => {
                let id = view.panel.focused();
                self.shot_click(win, id);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(in crate::workspace::bar) fn taken(size: (u32, u32)) -> Taken {
        Taken {
            picture: Picture {
                png: vec![1].into(),
                size,
                small: None,
            },
            large: Bitmap {
                source: size,
                width: 1,
                height: 1,
                pixels: vec![255; 4],
            },
        }
    }

    #[test]
    fn the_card_waits_for_its_turn_and_leaves_with_its_picture() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        bar.layout(&win);
        // Somebody works in a panel.
        bar.settings_panel(&win)?;
        bar.shot_panel(&win, taken((1920, 1080)), None);
        assert!(matches!(bar.overlay, Some(Overlay::Settings(_))));
        bar.hide_panel(&win);
        let content = clipboard::list::Content::Picture(taken((9, 9)).picture);
        let id = bar.copies.list.add(content);
        bar.shot_panel(&win, taken((1920, 1080)), Some(id));
        let shown = |bar: &mut Bar| bar.shot().map(|view| view.panel.contains(SAVE));
        assert_eq!(shown(&mut bar), Some(true));
        bar.shot_saved(&win, true);
        assert_eq!(shown(&mut bar), Some(false));
        // The volume comes beside it, and nothing stays over an open panel.
        bar.show_volume(&win, &loud::tests::speakers(40, false));
        assert!(shown(&mut bar).is_some() && bar.loud.is_some());
        bar.settings_panel(&win)?;
        bar.event(&win, Event::Timer(LEAVE))?;
        assert!(shown(&mut bar).is_none() && bar.loud.is_none());
        bar.hide_panel(&win);
        // The next one takes its place, however long or wide it is.
        for size in [(1, 9000), (9000, 1)] {
            bar.shot_panel(&win, taken(size), Some(id));
            assert_eq!(shown(&mut bar), Some(true));
        }
        bar.event(&win, Event::Button(REMOVE))?;
        assert!(bar.overlay.is_none() && bar.copies.list.is_empty());
        Ok(())
    }

    #[test]
    fn the_name_of_a_file_is_allowed() -> Result<()> {
        let win = Window::isolated(Surface::Bar)?;
        let name = name(&win);
        assert!(name.starts_with("Screenshot 20") && name.ends_with(".png"));
        assert!(!name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']));
        Ok(())
    }
}
