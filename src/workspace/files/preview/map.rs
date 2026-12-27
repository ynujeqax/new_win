//! A folder on the card of the quick look: a map of what takes its room.
use super::*;
use crate::workspace::controls::picture::{Canvas, Known, Map, Step, contains};
use local::space::Space;
use new_win::files::Entry;
use std::sync::atomic::AtomicU64;
use windows::Win32::Foundation::POINT;

const COUNTING: Caption = ("Looking what takes the room…", "Дивлюся, що займає місце…");
/// How often the number of the counted files changes.
const TICK: u32 = 100;

impl Files {
    /// Whether this row is a folder or a drive that a map can be made of.
    pub(super) fn is_place(&self, row: usize) -> bool {
        let view = &self.pane().view;
        view.entry(row).is_some_and(|e| e.folder && !e.link)
            || view.links.get(row).is_some_and(|row| row.place().is_some())
    }

    pub(super) fn chosen_folder(&self) -> Option<PathBuf> {
        let pane = self.pane();
        let row = pane.selected().filter(|&row| self.is_place(row))?;
        match pane.view.links.get(row) {
            Some(link) => link.place().map(Path::to_owned),
            None => pane.path(),
        }
    }

    /// What is known of a folder before its files are counted.
    pub(super) fn known_folder(&self, win: &Window, path: PathBuf) -> (Known, String) {
        let drive = path.parent().is_none();
        let name = match path.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => self.drives.title(win, &path),
        };
        let entry = Entry::named(name.clone().into(), true, 0, None);
        let (glyph, tint) = entry_icon(&entry);
        let kind = if drive {
            ["Drive", "Диск"]
        } else {
            ["Folder", "Папка"]
        };
        let known = Known {
            folder: true,
            icon: (if drive { "\u{eda2}" } else { glyph }, tint),
            kind: kind.map(String::from),
            size: Default::default(),
            label: None,
            created: None,
            place: Default::default(),
            path,
        };
        (known, name)
    }

    /// Counts on a thread of its own, however long it takes. The card says how
    /// many files there are so far.
    pub(super) fn request_map(&mut self, win: &Window, token: Token, folder: PathBuf) {
        let seen = Arc::new(AtomicU64::new(0));
        if let Some(Preview::Picture(state)) = &self.preview {
            state.canvas.notice.set(Some(COUNTING));
            state.canvas.seen.replace(Some(seen.clone()));
        }
        self.preview_job = Some(token.clone());
        win.timer(MAP_TIMER, TICK);
        if !self.jobs.submit(move || {
            let space = local::space::space(&folder, &seen, || cancelled(&token));
            Reply::Map(token, space)
        }) {
            self.preview_job = None;
            self.refuse_map(win);
        }
    }

    pub(in crate::workspace::files) fn count_map(&self, win: &Window) {
        match &self.preview {
            Some(Preview::Picture(state)) if state.loading.is_some() => win.repaint(PICTURE),
            _ => win.stop_timer(MAP_TIMER),
        }
    }

    fn refuse_map(&mut self, win: &Window) {
        const WHY: Caption = (
            "Files cannot look into this folder.",
            "Провідник не може заглянути в цю папку.",
        );
        if let Some(Preview::Picture(state)) = &self.preview {
            state.canvas.seen.take();
        }
        win.stop_timer(MAP_TIMER);
        self.refuse(win, WHY);
    }

    pub(in crate::workspace::files) fn show_map(
        &mut self,
        win: &Window,
        token: Token,
        data: io::Result<Space>,
    ) {
        if !self.finish_preview_job(win, &token) {
            return;
        }
        let Some(folder) = self.chosen_folder() else {
            return self.refuse_map(win);
        };
        let Ok(space) = data else {
            return self.refuse_map(win);
        };
        win.stop_timer(MAP_TIMER);
        let (known, name) = self.known_folder(win, folder.clone());
        let map = Map::new(space, folder, name, bytes);
        let layout = Layout::new(win.size(), win.dpi(), false);
        let canvas = Canvas::new(None, None, (0, None), known, layout, win.uk());
        if map.empty() {
            let nothing = ("Nothing takes room here.", "Тут ніщо не займає місця.");
            canvas.notice.set(Some(nothing));
        }
        let _ = canvas.map.set(map);
        win.turn_page();
        let mut state = picture::State::new(canvas, None);
        if let Some(Preview::Picture(old)) = &self.preview {
            state.details = old.details;
        }
        self.preview = Some(Preview::Picture(Box::new(state)));
        self.layout(win);
    }

    /// Goes to the folder on show, or to the file of a piece, in the list.
    pub(super) fn leave_map(&mut self, win: &Window, file: Option<PathBuf>) {
        let Some(Preview::Picture(state)) = &self.preview else {
            return;
        };
        let folder = match state.canvas.map.get() {
            Some(map) => map.path(),
            None => state.canvas.path().to_owned(),
        };
        let Some(file) = file else {
            self.read(win, folder, Move::Open);
            return win.focus(self.content_focus());
        };
        self.show_place(win, &file);
    }

    /// Opens the folder of a file or a folder, where it is chosen.
    pub(super) fn show_place(&mut self, win: &Window, place: &Path) {
        let (Some(folder), Some(name)) = (place.parent(), place.file_name()) else {
            return;
        };
        self.start_read(win, folder.to_owned(), Move::Open, None);
        if let Some(read) = &mut self.pane_mut().pending {
            read.reveal = Some(name.to_owned());
        }
        win.focus(self.content_focus());
    }

    fn follow_piece(&mut self, win: &Window, piece: usize) {
        let Some(Preview::Picture(state)) = &self.preview else {
            return;
        };
        let Some(map) = state.canvas.map.get() else {
            return;
        };
        match map.follow(piece) {
            Step::Folder => self.map_changed(win),
            Step::File(path) => self.leave_map(win, Some(path)),
            Step::Nothing => {}
        }
    }

    pub(super) fn map_up(&mut self, win: &Window) {
        if let Some(Preview::Picture(state)) = &self.preview
            && state.canvas.map.get().is_some_and(Map::up)
        {
            self.map_changed(win);
        }
    }

    fn map_changed(&mut self, win: &Window) {
        // The map itself goes from one folder to the other.
        win.turn_page();
        self.layout(win);
        win.repaint(PICTURE);
    }

    /// Down and Up go from the largest piece to the smaller ones, Enter goes
    /// into a piece and Backspace back out of it.
    pub(super) fn map_key(&mut self, win: &Window, key: VIRTUAL_KEY, id: u16) -> bool {
        let Some(Preview::Picture(state)) = &self.preview else {
            return false;
        };
        let Some(map) = state.canvas.map.get().filter(|_| state.canvas.mapped()) else {
            return false;
        };
        match key {
            VK_BACK => self.map_up(win),
            VK_RETURN if id == PICTURE => match map.chosen() {
                Some(piece) => self.follow_piece(win, piece),
                None => self.leave_map(win, None),
            },
            VK_DOWN | VK_UP => {
                map.next(key == VK_DOWN);
                state.name(win);
                win.repaint(PICTURE);
            }
            _ => return false,
        }
        true
    }

    /// The pointer is over the canvas.
    pub(super) fn point_at_map(&self, win: &Window, point: Option<POINT>) {
        if let Some(Preview::Picture(state)) = &self.preview
            && let Some(map) = state.canvas.map.get()
        {
            let piece = point.and_then(|point| state.canvas.piece_at(point));
            // What the keys chose stays until the pointer is on another piece.
            if (piece.is_some() || !map.by_keys()) && map.choose(piece, false) {
                win.repaint(PICTURE);
            }
        }
    }

    /// A press on a piece. False beside the map.
    pub(super) fn press_map(&mut self, win: &Window, point: POINT) -> bool {
        let Some(Preview::Picture(state)) = &self.preview else {
            return false;
        };
        let layout = state.canvas.layout.get();
        if !state.canvas.mapped() || !contains(layout.body(), point) {
            return false;
        }
        if let Some(piece) = state.canvas.piece_at(point) {
            self.follow_piece(win, piece);
        }
        true
    }
}
