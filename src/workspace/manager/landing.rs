//! A file dragged over Task Manager or asked for by its button. The callback
//! runs inside the loop of the source, so it only leaves notes here, and a
//! timer reads them. The file is only checked: the source never hears that it
//! was moved, because it would then delete it.
use super::{look::Found, *};
use crate::{
    clipboard::dragged_files,
    message::file::{Card, Shown, Step, Taker},
};
use std::{cell::RefCell, sync::mpsc};
use windows::{
    Win32::{
        System::{Com::IDataObject, Ole::*, SystemServices::MODIFIERKEYS_FLAGS},
        UI::Shell::DragAcceptFiles,
    },
    core::{Ref, implement},
};

pub(super) const WATCH: usize = 3;
const PERIOD: u32 = 50;
/// The window under the mouse changes when the panel appears.
const LEAVE: Duration = Duration::from_millis(120);

enum Dragged {
    File(Option<Box<Found>>),
    Folder,
    Missing,
}

#[derive(Default)]
struct Notes {
    uk: bool,
    /// Another window of the program waits for an answer.
    asking: bool,
    over: bool,
    files: Vec<PathBuf>,
    /// The panel has not been told about these files.
    fresh: bool,
    /// The only file turned out to be something else.
    refused: bool,
    dropped: Option<PathBuf>,
    reading: Option<mpsc::Receiver<Dragged>>,
}

type Shared = Rc<RefCell<Notes>>;

#[implement(IDropTarget)]
struct Target {
    owner: HWND,
    notes: Shared,
}

fn dragged(path: &Path, side: i32) -> Dragged {
    match std::fs::metadata(path) {
        Err(_) => Dragged::Missing,
        Ok(about) if about.is_dir() => Dragged::Folder,
        Ok(_) => Dragged::File(Found::read(path, &[], (side, side)).map(Box::new)),
    }
}

impl Notes {
    fn tr(&self, en: &'static str, uk: &'static str) -> &'static str {
        if self.uk { uk } else { en }
    }

    fn effect(&self, allowed: DROPEFFECT) -> DROPEFFECT {
        [DROPEFFECT_COPY, DROPEFFECT_LINK]
            .into_iter()
            .find(|&effect| self.files.len() == 1 && !self.refused && allowed.contains(effect))
            .unwrap_or(DROPEFFECT_NONE)
    }

    fn enter(&mut self, files: Vec<PathBuf>) {
        self.over = true;
        // The same drag comes back when it crosses the edge of the panel.
        if self.files != files {
            (self.files, self.fresh, self.refused) = (files, true, false);
            self.reading = None;
        }
    }

    fn drop(&mut self, effect: DROPEFFECT) {
        self.over = false;
        if effect != DROPEFFECT_NONE {
            self.dropped = self.files.first().cloned();
        }
    }

    fn card(&self, found: Option<Box<Found>>) -> Shown {
        let name = self.files.first().and_then(|path| path.file_name());
        let mut card = Card {
            name: name.unwrap_or_default().to_string_lossy().into_owned(),
            about: String::new(),
            picture: None,
            cover: false,
        };
        if let Some(found) = found {
            card.about = performance::size_in(self.uk, found.size as f64);
            (card.picture, card.cover) = found.pictures();
        }
        Shown::File(card)
    }

    /// What the panel has to show now, when that has changed.
    fn news(&mut self, side: i32) -> Option<Shown> {
        if std::mem::take(&mut self.fresh) {
            return Some(match &self.files[..] {
                [] => Shown::Problem(self.tr(
                    "This is not a file on a disk. Choose a file.",
                    "Це не файл на диску. Виберіть файл.",
                )),
                [path] => {
                    let (path, (send, answer)) = (path.clone(), mpsc::channel());
                    let work = move || {
                        let _ = send.send(dragged(&path, side));
                    };
                    let started = std::thread::Builder::new().spawn(work).is_ok();
                    self.reading = started.then_some(answer);
                    self.card(None)
                }
                _ => Shown::Problem(self.tr(
                    "Choose one file to check.",
                    "Виберіть один файл для перевірки.",
                )),
            });
        }
        let found = self.reading.as_ref()?.try_recv();
        if matches!(found, Err(mpsc::TryRecvError::Empty)) {
            return None;
        }
        self.reading = None;
        self.refused = matches!(found, Ok(Dragged::Folder | Dragged::Missing));
        Some(match found.ok()? {
            Dragged::File(found) => self.card(found),
            Dragged::Folder => Shown::Problem(self.tr(
                "A folder cannot be checked. Choose one file.",
                "Папку перевірити не можна. Виберіть один файл.",
            )),
            Dragged::Missing => Shown::Problem(self.tr(
                "This file is not available. Choose another one.",
                "Цей файл недоступний. Виберіть інший.",
            )),
        })
    }

    /// The same for the window that waits for a file.
    fn step(&mut self, side: i32) -> Option<Step> {
        if let Some(path) = self.dropped.take() {
            return Some(Step::Take(path));
        }
        if let Some(shown) = self.news(side) {
            return Some(Step::Show(shown));
        }
        // An explanation stays after the files have left.
        let left = !self.over && !self.files.is_empty();
        if left && self.files.len() == 1 && !self.refused {
            self.files.clear();
            return Some(Step::Show(Shown::Waiting));
        }
        if left {
            self.files.clear();
        }
        None
    }
}

impl Target {
    /// A question of Task Manager comes first.
    fn open(&self) -> bool {
        self.notes.borrow().asking || unsafe { IsWindowEnabled(self.owner) }.as_bool()
    }

    unsafe fn answer(&self, effect: *mut DROPEFFECT) {
        let open = self.open();
        unsafe {
            *effect = match open {
                true => self.notes.borrow().effect(*effect),
                false => DROPEFFECT_NONE,
            }
        };
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        if self.open() {
            let files = data.as_ref().map(|data| unsafe { dragged_files(data) });
            self.notes.borrow_mut().enter(files.unwrap_or_default());
            if !self.notes.borrow().asking {
                unsafe { SetTimer(Some(self.owner), WATCH, PERIOD, None) };
            }
        }
        unsafe { self.answer(effect) };
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe { self.answer(effect) };
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.notes.borrow_mut().over = false;
        Ok(())
    }

    fn Drop(
        &self,
        _: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        unsafe {
            self.answer(effect);
            self.notes.borrow_mut().drop(*effect);
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Landing {
    notes: Shared,
    target: Option<(HWND, IDropTarget)>,
    /// The panel over the window, only during a drag.
    panel: Option<Taker>,
    left: Option<Instant>,
}

impl Landing {
    /// Without a registration the window still takes a file, but shows nothing
    /// while it is dragged.
    pub(super) fn listen(&mut self, win: &Window) {
        let target: IDropTarget = Target {
            owner: win.handle,
            notes: self.notes.clone(),
        }
        .into();
        unsafe {
            if OleInitialize(None).is_ok() && RegisterDragDrop(win.handle, &target).is_ok() {
                // Otherwise Windows sends what was refused here the old way.
                DragAcceptFiles(win.handle, false);
                self.target = Some((win.handle, target));
            }
        }
    }

    /// The dragged file is open for a moment. A check would name this program.
    pub(super) fn busy(&self) -> bool {
        self.notes.borrow().reading.is_some()
    }

    fn cover(&self, panel: &Taker) {
        if let Some((_, target)) = &self.target {
            let _ = unsafe { RegisterDragDrop(panel.handle(), target) };
        }
    }

    fn close(&mut self) {
        if let Some(panel) = self.panel.take() {
            let _ = unsafe { RevokeDragDrop(panel.handle()) };
        }
        self.left = None;
    }
}

impl Drop for Landing {
    fn drop(&mut self) {
        self.close();
        if let Some((owner, _)) = &self.target {
            let _ = unsafe { RevokeDragDrop(*owner) };
        }
    }
}

impl Manager {
    /// A file is over the window, has left it or has been dropped.
    pub(super) fn watch_landing(&mut self, win: &Window, now: Instant) {
        let (over, dropped, news) = {
            let mut notes = self.landing.notes.borrow_mut();
            notes.uk = win.uk();
            (notes.over, notes.dropped.take(), notes.news(win.px(40)))
        };
        if let Some(path) = dropped {
            self.landing.close();
            return self.inspect(win, Some(Request::Path(path)));
        }
        if over {
            self.landing.left = None;
            if self.landing.panel.is_none()
                && let Some(panel) = Taker::new(win.handle, win.uk())
            {
                self.landing.cover(&panel);
                // Tests do not cover the screen of the user.
                if !cfg!(test) {
                    panel.float();
                }
                self.landing.panel = Some(panel);
            }
        } else if now.duration_since(*self.landing.left.get_or_insert(now)) >= LEAVE {
            self.landing.close();
        }
        if let (Some(panel), Some(news)) = (&self.landing.panel, news) {
            panel.show(news);
        }
        if !over && self.landing.panel.is_none() && !self.landing.busy() {
            win.stop_timer(WATCH);
            self.landing.notes.borrow_mut().files.clear();
            self.run_inspection(win);
        }
    }

    /// The button opens the same panel, which then waits for a file.
    pub(super) fn browse(&mut self, win: &Window) {
        if cfg!(test) {
            return;
        }
        self.landing.close();
        let Some(panel) = Taker::new(win.handle, win.uk()) else {
            return self.pick(win);
        };
        self.landing.cover(&panel);
        let (handle, side) = (panel.handle(), win.px(40));
        let notes = self.landing.notes.clone();
        *notes.borrow_mut() = Notes {
            uk: win.uk(),
            asking: true,
            ..Notes::default()
        };
        let seen = notes.clone();
        let file = panel.ask(move || seen.borrow_mut().step(side));
        let _ = unsafe { RevokeDragDrop(handle) };
        notes.borrow_mut().asking = false;
        if let Some(file) = file {
            win.timer(WATCH, PERIOD);
            self.inspect(win, Some(Request::Path(file)));
        }
    }

    /// High contrast goes straight to the window of Windows.
    fn pick(&mut self, win: &Window) {
        match new_win::native::dialog::local_file(win.handle, win.uk()) {
            Ok(Some(file)) => self.inspect(win, Some(Request::Path(file))),
            Ok(None) => {}
            Err(_) => win.error(win.tr(
                "Could not open the file picker.",
                "Не вдалося відкрити вибір файла.",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settled(notes: &mut Notes) -> Shown {
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            if let Some(shown) = notes.news(40) {
                return shown;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no answer about the dragged file")
    }

    #[test]
    fn takes_one_file_and_explains_everything_else() -> io::Result<()> {
        let folder = std::env::temp_dir().join(format!("new_win-landing-{}", std::process::id()));
        std::fs::create_dir_all(&folder)?;
        let file = folder.join("note.txt");
        std::fs::write(&file, "12345")?;
        let all = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        let mut n = Notes::default();
        n.enter(vec![file.clone()]);
        // The name is there at once, the rest follows.
        assert!(matches!(n.news(40), Some(Shown::File(c)) if c.name == "note.txt"));
        assert!(matches!(settled(&mut n), Shown::File(c) if c.about.starts_with('5')));
        assert_eq!(n.effect(all), DROPEFFECT_COPY);
        assert_eq!(n.effect(DROPEFFECT_MOVE), DROPEFFECT_NONE);
        // The way over the edge of the panel is the same drag.
        n.over = false;
        n.enter(vec![file.clone()]);
        assert!(!n.fresh && n.news(40).is_none());

        n.enter(vec![folder.clone()]);
        n.news(40);
        assert!(matches!(settled(&mut n), Shown::Problem(_)));
        assert_eq!(n.effect(all), DROPEFFECT_NONE);
        for files in [vec![], vec![file.clone(), folder.clone()]] {
            n.enter(files);
            assert!(matches!(n.news(40), Some(Shown::Problem(_))));
            assert_eq!(n.effect(all), DROPEFFECT_NONE);
            n.drop(DROPEFFECT_NONE);
            assert!(n.dropped.is_none());
        }
        n.enter(vec![file.clone()]);
        n.drop(DROPEFFECT_COPY);
        assert_eq!(n.dropped.as_ref(), Some(&file));
        assert_eq!(std::fs::read(&file)?, b"12345");
        std::fs::remove_file(&file)?;
        std::fs::remove_dir(&folder)
    }

    #[test]
    fn hovering_checks_nothing_and_dropping_checks_once() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        // Windows must not deliver a refused folder in the old way.
        m.landing.listen(&win);
        let style = unsafe { GetWindowLongPtrW(win.handle, GWL_EXSTYLE) };
        assert!(m.landing.target.is_some() && style as u32 & WS_EX_ACCEPTFILES.0 == 0);

        let file = PathBuf::from(r"C:\new_win-test\missing.txt");
        let start = Instant::now();
        m.landing.notes.borrow_mut().enter(vec![file.clone()]);
        m.watch_landing(&win, start);
        assert!(m.landing.panel.is_some() && !m.file_page && m.file.is_none());
        // Away and back within a moment, then away for good.
        m.landing.notes.borrow_mut().over = false;
        m.watch_landing(&win, start);
        assert!(m.landing.panel.is_some());
        m.watch_landing(&win, start + LEAVE);
        assert!(m.landing.panel.is_none() && !m.file_page);

        m.landing.notes.borrow_mut().enter(vec![file.clone()]);
        m.watch_landing(&win, start + LEAVE);
        m.landing.notes.borrow_mut().drop(DROPEFFECT_COPY);
        m.watch_landing(&win, start + LEAVE);
        assert!(m.landing.panel.is_none() && m.file_page);
        assert!(m.file == Some(Request::Path(file)));
        assert!(m.landing.notes.borrow().dropped.is_none());
        Ok(())
    }
}
