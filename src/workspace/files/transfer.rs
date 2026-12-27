//! Drag files out to any program, and accept files dropped on a folder.
//! The drop callback runs inside a foreign modal loop, so it only reads a
//! snapshot of the visible folders and leaves the work to the event queue.
use super::*;
use crate::{
    clipboard::{data_object, dragged_files},
    workspace::{
        chrome, controls,
        window::{emit, while_dragging},
    },
};
use carried::{Carried, Own};
use shell::operations::Source;
use sidebar::{Mark, Rack};
use std::{
    cell::{Cell, RefCell},
    path::Component,
    rc::Rc,
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{HWND, POINT, POINTL, RECT},
        Graphics::Gdi::{MapWindowPoints, ScreenToClient},
        System::{
            Com::IDataObject,
            Ole::*,
            SystemServices::{MK_CONTROL, MK_SHIFT, MODIFIERKEYS_FLAGS},
        },
        UI::{
            Controls::{LVM_GETHEADER, LVM_SCROLL},
            WindowsAndMessaging::{
                GetClientRect, GetDlgCtrlID, GetDlgItem, GetParent, GetWindowRect, WindowFromPoint,
            },
        },
    },
    core::{Ref, implement},
};

/// How long files stay over a folder before it opens.
const DWELL: Duration = Duration::from_millis(550);
/// One row for each of these near the edge of a list.
const SCROLL: Duration = Duration::from_millis(80);

/// What opens under dragged files.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::workspace) enum Over {
    Folder {
        pane: usize,
        folder: PathBuf,
        row: usize,
        name: String,
    },
    Tab(u16),
    /// One of the folders in the address.
    Above(PathBuf),
}

#[derive(Default)]
struct Dwell {
    over: Option<Over>,
    since: Option<Instant>,
    /// Where the cursor was when something opened.
    opened: Option<(i32, i32)>,
}

impl Dwell {
    /// Something to open now, once for each stay.
    fn step(&mut self, over: Option<Over>, at: (i32, i32), now: Instant) -> Option<Over> {
        // The next folder can appear under a cursor that rests.
        if self.opened == Some(at) {
            return None;
        }
        if self.over != over {
            *self = Self {
                since: over.is_some().then_some(now),
                over,
                opened: None,
            };
        }
        if now.duration_since(self.since?) < DWELL {
            return None;
        }
        self.since = None;
        self.opened = Some(at);
        self.over.clone()
    }
}

/// The folder of each visible pane, or nothing where files cannot land.
type Folders = Rc<RefCell<Vec<Option<PathBuf>>>>;

pub(in crate::workspace) struct Dropped {
    paths: Vec<PathBuf>,
    onto: Onto,
}

enum Onto {
    /// Into the folder on screen when the user let go, or into its subfolder
    /// in the list by row and name. Whether the files move there.
    Folder(Spot, bool),
    /// Before the pin with this number in the sidebar.
    Pins(usize),
}

pub(super) struct Landing {
    owner: HWND,
    folders: Folders,
    /// Where folders can be pinned.
    pub(super) rack: Rack,
    own: Rc<RefCell<Option<Own>>>,
}

impl Landing {
    /// Without a registration everything except dropping files still works.
    pub(super) fn new(win: &Window) -> Self {
        let folders = Folders::default();
        let rack = Rack::default();
        let own = Rc::default();
        let target: IDropTarget = Target {
            owner: win.handle,
            folders: folders.clone(),
            rack: rack.clone(),
            mark: RefCell::default(),
            carried: RefCell::default(),
            own: Rc::clone(&own),
            pinnable: Cell::default(),
            paths: RefCell::default(),
            shown: Cell::default(),
            dwell: RefCell::default(),
            scrolled: Cell::default(),
        }
        .into();
        unsafe {
            if OleInitialize(None).is_ok() {
                let _ = RegisterDragDrop(win.handle, &target);
            }
        }
        Self {
            owner: win.handle,
            folders,
            rack,
            own,
        }
    }
}

impl Drop for Landing {
    fn drop(&mut self) {
        unsafe {
            let _ = RevokeDragDrop(self.owner);
        }
    }
}

struct Spot {
    pane: usize,
    list: Option<u16>,
    row: Option<(usize, String)>,
    folder: PathBuf,
    /// The field of the address and the place in it, if the folder stands there.
    above: Option<(HWND, i32)>,
}

impl Spot {
    fn target(&self) -> PathBuf {
        match &self.row {
            Some((_, name)) => self.folder.join(name),
            None => self.folder.clone(),
        }
    }

    /// What a release does here, with a drive as "C:".
    fn words(&self, moving: bool, uk: bool) -> String {
        let into = self.target();
        let name = into.file_name().unwrap_or(into.as_os_str());
        let name = name.to_string_lossy();
        let name = name.trim_end_matches('\\');
        match (moving, uk) {
            (true, true) => format!("Перемістити до «{name}»"),
            (false, true) => format!("Копіювати до «{name}»"),
            (true, false) => format!("Move to {name}"),
            (false, false) => format!("Copy to {name}"),
        }
    }
}

#[implement(IDropTarget)]
struct Target {
    owner: HWND,
    folders: Folders,
    rack: Rack,
    mark: RefCell<Mark>,
    carried: RefCell<Carried>,
    /// Compared by the paths, because nothing tells when a drag has ended
    /// somewhere else.
    own: Rc<RefCell<Option<Own>>>,
    /// Whether only folders are dragged. Asked when they come to the pins.
    pinnable: Cell<Option<bool>>,
    paths: RefCell<Vec<PathBuf>>,
    shown: Cell<Option<(u16, usize)>>,
    dwell: RefCell<Dwell>,
    scrolled: Cell<Option<Instant>>,
}

/// Within one drive files move, between drives they are copied.
fn moves(paths: &[PathBuf], folder: &Path, keys: MODIFIERKEYS_FLAGS) -> bool {
    if keys.contains(MK_CONTROL) {
        return false;
    }
    let drive = |path: &Path| match path.components().next() {
        Some(Component::Prefix(p)) => Some(p.as_os_str().to_ascii_lowercase()),
        _ => None,
    };
    keys.contains(MK_SHIFT) || paths.iter().all(|p| drive(p) == drive(folder))
}

impl Target {
    fn spot(&self, at: &POINTL) -> Option<Spot> {
        let point = POINT { x: at.x, y: at.y };
        let folders = self.folders.borrow();
        let hwnd = unsafe { WindowFromPoint(point) };
        let id = unsafe { GetDlgCtrlID(hwnd) } as u16;
        let child = unsafe { GetParent(hwnd) }.is_ok_and(|parent| parent == self.owner);
        if child && (LIST..LABEL).contains(&id) {
            let pane = usize::from(id - LIST);
            let folder = folders.get(pane)?.clone()?;
            let row = controls::row_at(hwnd, point)
                .and_then(|row| Some((row, controls::folder_name(id, row)?)));
            return Some(Spot {
                pane,
                list: Some(id),
                row,
                folder,
                above: None,
            });
        }
        if let Some((field, x)) = self.address(hwnd, point) {
            // Only the pane in use shows its path as a field.
            return Some(Spot {
                pane: 0,
                list: None,
                row: None,
                folder: controls::address::folder_at(field, x)?,
                above: Some((field, x)),
            });
        }
        // An empty folder has no list, only a note in the middle.
        let place = |id: u16| unsafe {
            let mut area = RECT::default();
            let child = GetDlgItem(Some(self.owner), i32::from(id)).ok()?;
            GetWindowRect(child, &mut area).ok()?;
            Some(area)
        };
        let (address, first) = (place(ADDRESS)?, place(BACK)?);
        let empty = hwnd == self.owner || (child && matches!(id, EMPTY_TITLE | EMPTY_NOTE));
        match &folders[..] {
            [Some(folder)] if empty && point.y > address.bottom && point.x > first.left => {
                Some(Spot {
                    pane: 0,
                    list: None,
                    row: None,
                    folder: folder.clone(),
                    above: None,
                })
            }
            _ => None,
        }
    }

    /// The field of the address below a point of the screen. Its frame is a
    /// part of it.
    fn address(&self, hwnd: HWND, mut at: POINT) -> Option<(HWND, i32)> {
        let field = unsafe { GetDlgItem(Some(self.owner), i32::from(ADDRESS)) }.ok()?;
        unsafe { ScreenToClient(self.owner, &mut at) }.ok().ok()?;
        let frame = hwnd == self.owner && chrome::field_at(self.owner, at) == Some(field);
        unsafe { MapWindowPoints(Some(self.owner), Some(field), std::slice::from_mut(&mut at)) };
        (hwnd == field || frame).then_some((field, at.x))
    }

    fn tab(&self, at: &POINTL) -> Option<Over> {
        let hwnd = unsafe { WindowFromPoint(POINT { x: at.x, y: at.y }) };
        let id = unsafe { GetDlgCtrlID(hwnd) } as u16;
        let child = unsafe { GetParent(hwnd) }.is_ok_and(|parent| parent == self.owner);
        (child && (TAB..TAB_END).contains(&id)).then_some(Over::Tab(id))
    }

    /// Moves a list while the cursor is near its first or last visible row.
    fn scroll(&self, at: &POINTL) {
        let mut point = POINT { x: at.x, y: at.y };
        let now = Instant::now();
        let recent = |last: Instant| now.duration_since(last) < SCROLL;
        unsafe {
            let hwnd = WindowFromPoint(point);
            let child = GetParent(hwnd).is_ok_and(|parent| parent == self.owner);
            if !child
                || !(LIST..LABEL).contains(&(GetDlgCtrlID(hwnd) as u16))
                || self.scrolled.get().is_some_and(recent)
            {
                return;
            }
            let (mut area, mut header) = (RECT::default(), RECT::default());
            let names = HWND(controls::send(hwnd, LVM_GETHEADER, 0, 0) as *mut _);
            let _ = GetWindowRect(names, &mut header);
            if GetClientRect(hwnd, &mut area).is_err()
                || !ScreenToClient(hwnd, &mut point).as_bool()
            {
                return;
            }
            let px = |v| new_win::start::menu::pixels(v, crate::theme::dpi(hwnd));
            let way = edge(point.y, (header.bottom - header.top, area.bottom), px(24));
            let row = controls::row_bounds(hwnd, controls::first_row(hwnd));
            if let Some(row) = row
                && way != 0
            {
                self.scrolled.set(Some(now));
                let step = (row.bottom - row.top).min(px(48));
                controls::send(hwnd, LVM_SCROLL, 0, (way * step) as isize);
            }
        }
    }

    fn mark(&self, row: Option<(u16, usize)>) {
        if self.shown.replace(row) != row {
            controls::show_drop(self.owner, row);
        }
    }

    fn aim(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        allowed: DROPEFFECT,
    ) -> Option<(Spot, bool)> {
        let paths = self.paths.borrow();
        let spot = self.spot(at)?;
        let into = spot.target();
        // Two folders make the desktop. They are one place on screen.
        let common = shell::shown_with(&spot.folder);
        let shown = |p: &PathBuf| match common.as_ref().map(|common| p.strip_prefix(common)) {
            Some(Ok(inside)) => spot.folder.join(inside),
            _ => p.clone(),
        };
        let places: Vec<_> = paths.iter().map(shown).collect();
        // A folder cannot go into itself.
        if places.is_empty() || places.iter().any(|p| into.starts_with(p)) {
            return None;
        }
        let moving = moves(&paths, &into, keys);
        // Dragging inside one folder without a target changes nothing.
        if moving && places.iter().all(|p| p.parent() == Some(&into)) {
            return None;
        }
        let wanted = if moving {
            DROPEFFECT_MOVE
        } else {
            DROPEFFECT_COPY
        };
        if allowed.contains(wanted) {
            Some((spot, moving))
        } else {
            (moving && allowed.contains(DROPEFFECT_COPY)).then_some((spot, false))
        }
    }

    /// The gap between the pins under dragged folders.
    fn pin(&self, at: &POINTL, allowed: DROPEFFECT) -> Option<(usize, RECT, DROPEFFECT)> {
        let gap = self.rack.gap(self.owner, POINT { x: at.x, y: at.y });
        let (gap, line) = gap?;
        let folders = self.pinnable.get().unwrap_or_else(|| {
            let paths = self.paths.borrow();
            let folders = !paths.is_empty() && paths.iter().all(|path| path.is_dir());
            self.pinnable.set(Some(folders));
            folders
        });
        // A program that offers no link still sees that the drop is welcome.
        let effect = [DROPEFFECT_LINK, DROPEFFECT_COPY];
        let effect = effect.into_iter().find(|&e| allowed.contains(e))?;
        folders.then_some((gap, line, effect))
    }

    fn tell(&self, at: &POINTL, words: Option<String>) {
        self.carried.borrow_mut().over(self.owner, *at, words);
    }

    unsafe fn feedback(&self, keys: MODIFIERKEYS_FLAGS, at: &POINTL, effect: *mut DROPEFFECT) {
        let pin = self.pin(at, unsafe { *effect });
        let line = pin.map(|(_, line, _)| line);
        self.mark.borrow_mut().show(self.owner, line);
        if let Some((_, _, wanted)) = pin {
            self.mark(None);
            controls::address::mark(None);
            let here = ["Pin here", "Закріпити тут"][usize::from(controls::speaks_uk())];
            self.tell(at, Some(here.into()));
            unsafe { *effect = wanted };
            return;
        }
        let aim = self.aim(keys, at, unsafe { *effect });
        let uk = controls::speaks_uk();
        self.tell(
            at,
            aim.as_ref().map(|(spot, moving)| spot.words(*moving, uk)),
        );
        self.mark(
            aim.as_ref()
                .and_then(|(s, _)| Some((s.list?, s.row.as_ref()?.0))),
        );
        controls::address::mark(aim.as_ref().and_then(|(s, _)| s.above));
        unsafe {
            *effect = match aim {
                None => DROPEFFECT_NONE,
                Some((_, true)) => DROPEFFECT_MOVE,
                Some((_, false)) => DROPEFFECT_COPY,
            };
        }
    }
}

/// Which way a list moves with the cursor at `y`.
fn edge(y: i32, (top, bottom): (i32, i32), margin: i32) -> i32 {
    // A low list keeps a part that does not move.
    let margin = margin.min((bottom - top) / 4);
    i32::from(y >= bottom - margin) - i32::from(y < top + margin)
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let paths = data.as_ref().map(|data| unsafe { dragged_files(data) });
        self.paths.replace(paths.unwrap_or_default());
        self.pinnable.set(None);
        if let Some(data) = data.as_ref() {
            let own = self.own.borrow();
            let own = own.as_ref().filter(|own| own.paths == *self.paths.borrow());
            let mut carried = self.carried.borrow_mut();
            carried.enter(self.owner, data, own, *at);
        }
        unsafe { self.feedback(keys, at, effect) };
        self.carried.borrow().allow(*at, unsafe { *effect });
        Ok(())
    }

    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        while_dragging();
        self.scroll(at);
        let allowed = unsafe { *effect };
        let folder = self.aim(keys, at, allowed).and_then(|(spot, _)| {
            if spot.above.is_some() {
                return Some(Over::Above(spot.folder));
            }
            let (row, name) = spot.row?;
            Some(Over::Folder {
                pane: spot.pane,
                folder: spot.folder,
                row,
                name,
            })
        });
        let over = folder.or_else(|| self.tab(at));
        let due = self
            .dwell
            .borrow_mut()
            .step(over, (at.x, at.y), Instant::now());
        if let Some(over) = due {
            emit(Event::Dwell(Box::new(over)));
        }
        unsafe { self.feedback(keys, at, effect) };
        self.carried.borrow().allow(*at, unsafe { *effect });
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.carried.borrow_mut().end(None);
        self.dwell.take();
        self.paths.take();
        self.mark(None);
        controls::address::mark(None);
        self.mark.take();
        Ok(())
    }

    fn Drop(
        &self,
        _: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let shown = Some((*at, unsafe { *effect }));
        self.carried.borrow_mut().end(shown);
        let pin = self.pin(at, unsafe { *effect });
        let aim = self.aim(keys, at, unsafe { *effect });
        self.mark(None);
        controls::address::mark(None);
        self.mark.take();
        self.dwell.take();
        let paths = self.paths.take();
        if let Some((gap, _, _)) = pin {
            // Nothing was taken from the program that the folders come from.
            unsafe { *effect = DROPEFFECT_NONE };
            emit(Event::Dropped(Box::new(Dropped {
                paths,
                onto: Onto::Pins(gap),
            })));
            return Ok(());
        }
        // A reported move would make the source delete its files as well.
        unsafe {
            *effect = match aim {
                Some((_, false)) => DROPEFFECT_COPY,
                _ => DROPEFFECT_NONE,
            };
        }
        // shortcut: the copy starts after this returns, so a program that
        // removes its temporary files at once needs IDataObjectAsyncCapability.
        if let Some((spot, moving)) = aim {
            emit(Event::Dropped(Box::new(Dropped {
                paths,
                onto: Onto::Folder(spot, moving),
            })));
        }
        Ok(())
    }
}

impl Files {
    /// Called whenever the panes are laid out.
    pub(super) fn show_landing(&self) {
        let folders = self.tab().panes.iter().map(|pane| {
            (self.preview.is_none() && pane.ready())
                .then(|| pane.location.folder())
                .flatten()
                .map(Path::to_owned)
        });
        self.landing.folders.replace(folders.collect());
    }

    pub(super) fn drag_files(&mut self, win: &Window, id: u16) {
        self.select(win, id);
        if id != self.list() {
            return;
        }
        let Some(sources) = self.sources(win) else {
            return;
        };
        let paths: Vec<_> = sources.iter().map(Source::path).collect();
        let Ok(data) = data_object(&paths) else {
            return;
        };
        let own = self.carry(win, &paths);
        if let Some(own) = &own {
            let _ = carried::attach(&data, own, win.dpi());
        }
        self.landing.own.replace(own);
        emit(Event::Drag(data));
    }

    /// The first of the files, or how many there are.
    fn carry(&self, win: &Window, paths: &[&Path]) -> Option<Own> {
        let pane = self.pane();
        let rows = &pane.selection.rows;
        let row = rows.iter().next().copied().or_else(|| pane.selected())?;
        let entry = pane.view.entry(row)?;
        let names: Vec<_> = paths
            .iter()
            .filter_map(|path| Some(path.file_name()?.to_string_lossy()))
            .collect();
        let (title, note) = match &names[..] {
            [] => return None,
            [name] => (name.to_string(), pane.view.value(row, 2)),
            _ => (queue::items(win, names.len()), names.join(", ")),
        };
        let note = match note.as_str() {
            "—" | "" => view::entry_type(win, entry),
            _ => note,
        };
        let (glyph, _) = pane.view.icon(row)?;
        let text = [glyph, &title, &note].map(|part| part.replace(char::is_control, " "));
        Some(Own {
            paths: paths.iter().map(|path| path.to_path_buf()).collect(),
            text: text.join("\n"),
            beside: pane.beside(row)?,
        })
    }

    /// The list may have changed since the files stopped over the row.
    pub(super) fn open_over(&mut self, win: &Window, over: Over) {
        match over {
            Over::Tab(id) => {
                if self.tab_offset + usize::from(id - TAB) != self.active {
                    self.action(win, id);
                }
            }
            Over::Above(folder) => {
                if self.leads(&folder) {
                    self.read(win, folder, Move::Open);
                }
            }
            Over::Folder {
                pane,
                folder,
                row,
                name,
            } => {
                let Some(shown) = self.tab().panes.get(pane) else {
                    return;
                };
                let entry = shown.view.entry(row);
                if self.preview.is_some()
                    || !shown.ready()
                    || shown.location.folder() != Some(folder.as_path())
                    || !entry.is_some_and(|e| e.folder && e.name.to_str() == Some(&name))
                {
                    return;
                }
                if let Some(target) = shown.listed_row(row) {
                    self.activate_pane(win, pane);
                    let path = target.path().to_owned();
                    self.start_read(win, path, Move::Open, Some(reads::Expected::Row(target)));
                }
            }
        }
    }

    /// The folder is still in the address, on the way to the open one.
    fn leads(&self, folder: &Path) -> bool {
        let open = self.pane().location.folder();
        self.preview.is_none() && open.is_some_and(|open| open.starts_with(folder))
    }

    pub(super) fn dropped(&mut self, win: &Window, drop: Dropped) {
        let (spot, moving) = match drop.onto {
            Onto::Pins(gap) => {
                return self.edit_pins(win, saved::Edit::Pin(drop.paths, gap));
            }
            Onto::Folder(spot, moving) => (spot, moving),
        };
        if spot.above.is_some() {
            if self.leads(&spot.folder) {
                self.receive_files(win, drop.paths, spot.folder, moving, None);
            }
            return;
        }
        let Some(pane) = self.tab().panes.get(spot.pane) else {
            return;
        };
        if self.preview.is_some()
            || !pane.ready()
            || pane.location.folder() != Some(spot.folder.as_path())
        {
            return;
        }
        let into = match spot.row {
            None => spot.folder,
            // The list may have changed since the button was released.
            Some((row, name)) => match pane.view.entry(row) {
                Some(e) if e.folder && e.name.to_str() == Some(&name) => e.path(&spot.folder),
                _ => return,
            },
        };
        self.receive_files(win, drop.paths, into, moving, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_moves_within_a_drive_and_copies_between_drives() {
        let none = MODIFIERKEYS_FLAGS(0);
        let from = [PathBuf::from(r"c:\a\x.txt")];
        assert!(moves(&from, Path::new(r"C:\b"), none));
        assert!(!moves(&from, Path::new(r"D:\b"), none));
        assert!(moves(&from, Path::new(r"D:\b"), MK_SHIFT));
        assert!(!moves(&from, Path::new(r"C:\b"), MK_CONTROL));
        assert!(!moves(&from, Path::new(r"\\server\b"), none));
    }

    #[test]
    fn the_words_name_what_a_release_does_and_where() {
        let mut spot = Spot {
            pane: 0,
            list: None,
            row: None,
            folder: r"D:\".into(),
            above: None,
        };
        assert_eq!(spot.words(false, false), "Copy to D:");
        spot.row = Some((3, "Фото 2026".into()));
        assert_eq!(spot.words(true, true), "Перемістити до «Фото 2026»");
    }

    #[test]
    fn a_folder_opens_once_after_a_stay_and_not_under_a_resting_cursor() {
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        let folder = |row| Over::Folder {
            pane: 0,
            folder: r"C:\a".into(),
            row,
            name: "b".into(),
        };
        let mut dwell = Dwell::default();
        assert_eq!(dwell.step(Some(folder(1)), (5, 5), ms(0)), None);
        // Another row starts the time again, a move over the same one does not.
        assert_eq!(dwell.step(Some(folder(2)), (5, 9), ms(500)), None);
        assert_eq!(dwell.step(Some(folder(2)), (6, 9), ms(1000)), None);
        assert_eq!(
            dwell.step(Some(folder(2)), (6, 9), ms(1050)),
            Some(folder(2))
        );
        assert_eq!(dwell.step(Some(folder(3)), (6, 9), ms(5000)), None);
        assert_eq!(dwell.step(Some(folder(3)), (7, 9), ms(5100)), None);
        assert_eq!(
            dwell.step(Some(folder(3)), (7, 9), ms(5650)),
            Some(folder(3))
        );
        // Nothing under the cursor forgets the stay.
        assert_eq!(dwell.step(None, (8, 9), ms(5700)), None);
        assert_eq!(dwell.step(Some(folder(3)), (9, 9), ms(9000)), None);
    }

    #[test]
    fn a_list_moves_only_near_its_edges() {
        let way = |y| edge(y, (30, 330), 24);
        assert_eq!(
            [30, 53, 54, 180, 305, 306, 329].map(way),
            [-1, -1, 0, 0, 0, 1, 1]
        );
        assert_eq!(edge(30, (0, 60), 24), 0);
    }

    #[test]
    fn dragged_files_open_a_folder_and_move_the_list() {
        let work = || open_and_move().unwrap();
        std::thread::spawn(move || crate::message::tests::unseen(work))
            .join()
            .unwrap();
    }

    fn open_and_move() -> Result<()> {
        use windows::Win32::UI::WindowsAndMessaging::*;
        let root = std::env::temp_dir().join(format!("nw-dwell-{}", std::process::id()));
        std::fs::create_dir_all(root.join("a folder")).unwrap();
        for n in 0..60 {
            std::fs::write(root.join(format!("file {n:02}.txt")), "x").unwrap();
        }
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1200, 700)?;
        let mut f = Files::new(&mut win, root.clone(), vec![])?;
        let settle = |f: &mut Files| {
            let end = Instant::now() + Duration::from_secs(5);
            while !f.pane().ready() {
                assert!(Instant::now() < end);
                f.ready(&win);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        f.layout(&win);
        f.initial_read(&win, None, None);
        settle(&mut f);
        win.unhide();
        f.layout(&win);
        // A new page is drawn aside, and nothing lies under the cursor meanwhile.
        win.finish_page();
        let folders = f.landing.folders.clone();
        let carrying = |path: PathBuf| -> IDropTarget {
            Target {
                owner: win.handle,
                folders: folders.clone(),
                rack: Rack::default(),
                mark: RefCell::default(),
                carried: RefCell::default(),
                own: Rc::default(),
                pinnable: Cell::default(),
                paths: RefCell::new(vec![path]),
                shown: Cell::default(),
                dwell: RefCell::default(),
                scrolled: Cell::default(),
            }
            .into()
        };
        let target = carrying(root.join("file 00.txt"));
        let list = win.child(LIST);
        let mut area = RECT::default();
        unsafe { GetWindowRect(list, &mut area)? };
        let onto = |target: &IDropTarget, x: i32, y: i32| -> DROPEFFECT {
            let mut effect = DROPEFFECT_COPY | DROPEFFECT_MOVE;
            let at = POINTL { x, y };
            unsafe { target.DragOver(MODIFIERKEYS_FLAGS(0), at, &mut effect) }.unwrap();
            effect
        };
        let over = |x: i32, y: i32| onto(&target, x, y);
        let _ = win.take_events();
        let bottom = area.bottom - 4;
        assert_eq!(controls::first_row(list), 0);
        for _ in 0..10 {
            over(area.left + 90, bottom);
            std::thread::sleep(SCROLL);
        }
        assert!(controls::first_row(list) >= 5);
        controls::restore_first_row(list, 0);
        let row = controls::row_bounds(list, 0).unwrap();
        let y = area.top + (row.top + row.bottom) / 2;
        let start = Instant::now();
        let mut found = false;
        // Other tests can hold up the first drawing of the words by seconds.
        while !found && start.elapsed() < Duration::from_secs(20) {
            assert_eq!(over(area.left + 90, y), DROPEFFECT_MOVE);
            for event in win.take_events() {
                if matches!(event, Event::Dwell(_)) {
                    found = true;
                    f.event(&win, event)?;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(found && start.elapsed() >= DWELL);
        settle(&mut f);
        win.finish_page();
        assert_eq!(f.pane().location.path, root.join("a folder"));
        // The empty folder takes files over its whole width.
        let mut back = RECT::default();
        unsafe { GetWindowRect(win.child(BACK), &mut back)? };
        assert_eq!(over(back.left + 9, bottom), DROPEFFECT_MOVE);
        assert_eq!(over(back.left - 40, bottom), DROPEFFECT_NONE);

        // A file from inside goes up to a folder in the address, also when it
        // is above the line of the text. Its own folder takes nothing.
        let field = win.child(ADDRESS);
        unsafe { GetWindowRect(field, &mut area)? };
        let place = |folder: &Path| {
            let found =
                |x: &i32| controls::address::folder_at(field, *x).as_deref() == Some(folder);
            (0..area.right - area.left).find(found)
        };
        let up = area.left + place(&root).unwrap() + 6;
        assert_eq!(place(&root.join("a folder")), None);
        let inside = carrying(root.join(r"a folder\inner.txt"));
        assert_eq!(over(up, area.top + 4), DROPEFFECT_NONE);
        assert!(controls::address::lit(field).is_none());
        assert_eq!(onto(&inside, up, area.top - 4), DROPEFFECT_MOVE);
        assert!(controls::address::lit(field).is_some());
        std::thread::sleep(DWELL);
        onto(&inside, up + 1, area.top - 4);
        let _ = win.take_events();
        onto(&inside, up + 1, area.top - 4);
        let (mut effect, at) = (DROPEFFECT_MOVE, POINTL { x: up, y: area.top });
        unsafe { inside.Drop(None, MODIFIERKEYS_FLAGS(0), at, &mut effect) }?;
        assert!(controls::address::lit(field).is_none());
        let events = win.take_events();
        let Some(Event::Dropped(dropped)) = events.into_iter().next_back() else {
            panic!("nothing was dropped");
        };
        assert!(matches!(dropped.onto, Onto::Folder(spot, true) if spot.folder == root));
        assert!(f.leads(&root) && !f.leads(&root.join("other")));
        f.open_over(&win, Over::Above(root.clone()));
        settle(&mut f);
        assert_eq!(f.pane().location.path, root);
        drop(f);
        std::fs::remove_dir_all(root).unwrap();
        Ok(())
    }

    #[test]
    fn dragged_files_carry_the_same_list_they_started_with() -> Result<()> {
        let _runtime = crate::surface::Runtime::enter()?;
        let root = std::env::temp_dir().join(format!("nw-drag-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let paths = ["a b.txt", "ї.txt"].map(|n| root.join(n));
        for path in &paths {
            std::fs::write(path, "x").unwrap();
        }
        let data = data_object(&[&paths[0], &paths[1]])?;
        assert_eq!(unsafe { dragged_files(&data) }, paths);
        drop(data);
        std::fs::remove_dir_all(root).unwrap();
        Ok(())
    }
}
