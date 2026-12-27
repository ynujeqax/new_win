//! The pins of the sidebar: one list for this column, for Home and for every
//! window of Files. They move by dragging, by keys and from their menu, and
//! folders dropped between them are pinned. No change of the list touches a
//! folder, and only Home looks into them.
use super::*;
use crate::workspace::{
    chrome::FileOverlay,
    files::{context, drag, overlay::Layer},
    window::Menu,
};
use new_win::{files::bookmarks::Bookmarks, start::menu::pixels};
use std::{cell::RefCell, rc::Rc};
use windows::Win32::{
    Foundation::{HWND, RECT},
    UI::WindowsAndMessaging::*,
};

const PIN_ADD: u16 = 1;
const PIN_HERE: u16 = 2;
const PIN_STANDARD: u16 = 3;
const PIN_EDIT: u16 = 4;
const PIN_OPEN: u16 = 5;
const PIN_COPY: u16 = 6;
const PIN_UP: u16 = 7;
const PIN_DOWN: u16 = 8;
const PIN_REMOVE: u16 = 9;

/// A row of the group: its control and the number of the pin that stands in
/// it. The caption and the rows of an empty group have no pin.
type Slot = (u16, Option<usize>);

/// Where pins are on screen, also for files that are dragged from elsewhere.
#[derive(Clone, Default)]
pub(in crate::workspace::files) struct Rack(Rc<RefCell<Vec<Slot>>>);

impl Rack {
    /// The number of the pin below the gap that is nearest to the pointer, and
    /// the line in it.
    pub(in crate::workspace::files) fn gap(&self, owner: HWND, pt: POINT) -> Option<(usize, RECT)> {
        let p = |v| pixels(v, crate::theme::dpi(owner));
        unsafe {
            let here = WindowFromPoint(pt);
            if GetAncestor(here, GA_ROOT) != owner || !IsWindowEnabled(owner).as_bool() {
                return None;
            }
        }
        self.0.borrow().iter().find_map(|&(id, pin)| {
            let mut row = RECT::default();
            unsafe {
                let control = GetDlgItem(Some(owner), i32::from(id)).ok()?;
                GetWindowRect(control, &mut row).ok()?;
            }
            // The rows stand two pixels apart, and the pointer passes there too.
            let area = RECT {
                bottom: row.bottom + p(2),
                ..row
            };
            if !drag::contains(&area, pt) {
                return None;
            }
            let after = pin.is_none() || pt.y >= row.top + (row.bottom - row.top) / 2;
            let edge = if after { row.bottom } else { row.top - p(2) };
            // Never under the pointer, where it would take the drop.
            let top = if pt.y < edge {
                edge.max(pt.y + 1)
            } else {
                edge.min(pt.y - p(3))
            };
            let line = RECT {
                left: row.left + p(8),
                top,
                right: row.right - p(8),
                bottom: top + p(3),
            };
            Some((pin.map_or(0, |n| n + usize::from(after)), line))
        })
    }
}

/// The line that shows where a pin would go.
#[derive(Default)]
pub(in crate::workspace::files) struct Mark(Option<Layer>);

impl Mark {
    pub(in crate::workspace::files) fn show(&mut self, owner: HWND, line: Option<RECT>) {
        let Some(line) = line else {
            self.0 = None;
            return;
        };
        if self.0.is_none() {
            self.0 = Layer::new(owner, FileOverlay::Marker).ok();
        }
        let round = line.bottom - line.top;
        if self
            .0
            .as_mut()
            .is_some_and(|mark| mark.place(line, round).is_err())
        {
            self.0 = None;
        }
    }
}

/// A pin under the pressed button of the mouse.
pub(super) struct Pull {
    link: Link,
    list: Arc<Bookmarks>,
    start: POINT,
    /// Went far enough to be more than a click.
    moved: bool,
    mark: Mark,
}

impl Pull {
    /// Where the pin would go, unless it is there already.
    fn aim(&mut self, win: &Window, rack: &Rack, pt: POINT) -> Option<usize> {
        let from = place(&self.list, &self.link)?;
        let aim = rack
            .gap(win.handle, pt)
            .map(|(gap, line)| (gap - usize::from(gap > from), line))
            .filter(|&(to, _)| to != from);
        self.mark.show(win.handle, aim.map(|(_, line)| line));
        aim.map(|(to, _)| to)
    }
}

fn place(list: &Bookmarks, link: &Link) -> Option<usize> {
    let pins = list.items(Collection::Pinned).iter();
    pins.into_iter().position(|pin| pin == link)
}

impl Files {
    pub(super) fn pin_rows(&self) -> impl Iterator<Item = Kind> {
        let pins = self.saved.pins().items(Collection::Pinned).iter();
        // Windows may have no place for one of its folders.
        let known = pins.filter(|link| !link.path().as_os_str().is_empty());
        let mut rows: Vec<_> = known.cloned().map(Kind::Pin).collect();
        if rows.is_empty() {
            rows = vec![Kind::PinFolder, Kind::PinStandard];
        }
        rows.into_iter()
    }

    /// Tells where the pins are now.
    pub(super) fn show_rack(&self) {
        let list = self.saved.pins();
        let rows = self.sidebar.rows.iter().filter(|row| row.id != 0);
        let slots = rows.filter_map(|row| match &row.kind {
            Kind::Pin(link) => Some((row.id, place(list, link))),
            Kind::Caption(Group::Pinned) | Kind::PinFolder | Kind::PinStandard => {
                Some((row.id, None))
            }
            _ => None,
        });
        self.landing.rack.0.replace(slots.collect());
    }

    pub(in crate::workspace::files) fn open_pin(&mut self, win: &Window, link: Link) {
        self.end_preview(win);
        match link {
            Link::Standard(_, path) => self.read(win, path, Move::Open),
            Link::Item(item) => {
                self.read_link(win, item);
            }
        }
        win.focus(self.content_focus());
    }

    pub(super) fn restore_pins(&mut self, win: &Window) {
        self.edit_pins(win, saved::Edit::Restore);
    }

    fn move_pin(&mut self, win: &Window, link: Link, down: bool) {
        let list = self.saved.pins().clone();
        let count = list.items(Collection::Pinned).len();
        let to = place(&list, &link).and_then(|n| n.checked_add_signed(if down { 1 } else { -1 }));
        if let Some(to) = to.filter(|&n| n < count) {
            self.edit_pins(win, saved::Edit::Move(list, link, to));
        }
    }

    fn unpin(&mut self, win: &Window, link: Link) {
        let list = self.saved.pins().clone();
        self.edit_pins(win, saved::Edit::Remove(list, Collection::Pinned, link));
    }

    /// Ctrl with an arrow moves the pin that has the focus, Delete unpins it.
    pub(in crate::workspace::files) fn pin_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> bool {
        let Some(Kind::Pin(link)) = self.kind_at(id) else {
            return false;
        };
        let ctrl = mods.ctrl && !mods.alt && !mods.shift;
        match key {
            VK_UP | VK_DOWN if ctrl => self.move_pin(win, link, key == VK_DOWN),
            VK_DELETE if mods.plain() => self.unpin(win, link),
            _ => return false,
        }
        true
    }

    fn kind_at(&self, id: u16) -> Option<Kind> {
        let row = self.sidebar.at(id)?;
        Some(self.sidebar.rows[row].kind.clone())
    }

    pub(in crate::workspace::files) fn side_menu(
        &mut self,
        win: &Window,
        id: u16,
        point: Option<POINT>,
    ) -> Result<()> {
        let kind = self.kind_at(id);
        if let Some(Kind::Place(n)) = kind {
            return self.drive_menu(win, id, n, point);
        }
        let (pin, path) = match &kind {
            Some(Kind::Pin(link)) => (Some(link), Some(link.path())),
            Some(Kind::Folder { path, .. }) => (None, Some(path.as_path())),
            Some(Kind::Caption(Group::Pinned) | Kind::PinFolder | Kind::PinStandard) => {
                (None, None)
            }
            _ => return Ok(()),
        };
        let free = !self.saved.busy();
        let list = self.saved.pins().clone();
        let count = list.items(Collection::Pinned).len();
        let mut menu = Menu::default();
        if let Some(path) = path {
            let name = match pin {
                Some(link) => saved::view::link_name(win, link),
                None => path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into(),
            };
            let drive = || win.tr("Drive", "Диск").to_owned();
            let note = context::trail(path).unwrap_or_else(drive);
            let mark = model::folder_mark(path).0;
            menu.head(&name, note, crate::popup::Picture::Folder(mark));
            menu.action(
                PIN_OPEN,
                win.tr("Open folder\tEnter", "Відкрити папку\tEnter"),
            )
            .mark("\u{e8b7}");
            Self::aside_command(win, &mut menu);
            menu.action(PIN_COPY, win.tr("Copy path", "Копіювати шлях"))
                .mark("\u{e71b}");
            menu.separator();
        }
        if let Some(n) = pin.and_then(|link| place(&list, link)) {
            menu.option(
                PIN_UP,
                win.tr("Move up\tCtrl+↑", "Вище\tCtrl+↑"),
                false,
                free && n > 0,
            )
            .mark("\u{e74a}");
            menu.option(
                PIN_DOWN,
                win.tr("Move down\tCtrl+↓", "Нижче\tCtrl+↓"),
                false,
                free && n + 1 < count,
            )
            .mark("\u{e74b}");
            menu.option(
                PIN_REMOVE,
                win.tr("Unpin folder\tDel", "Відкріпити від бічної панелі\tDel"),
                false,
                free,
            )
            .mark("\u{e77a}");
            menu.separator();
        }
        // A folder of the tree, or the one on screen.
        let here = match pin {
            None => path.or_else(|| self.pane().location.folder()),
            Some(_) => self.pane().location.folder(),
        };
        let here = here.map(Path::to_owned);
        if let Some(here) = here
            .as_deref()
            .filter(|here| list.link_of(Collection::Pinned, here).is_none())
        {
            let tree = path.is_some_and(|path| path == here);
            let text = if tree {
                win.tr("Pin folder", "Закріпити в бічній панелі")
            } else {
                win.tr(
                    "Pin current folder",
                    "Закріпити поточну папку в бічній панелі",
                )
            };
            menu.option(PIN_HERE, text, false, free).mark("\u{e718}");
        }
        menu.option(
            PIN_ADD,
            win.tr("Pin a folder…", "Закріпити папку…"),
            false,
            free,
        )
        .mark("\u{e8f4}");
        menu.option(
            PIN_STANDARD,
            win.tr("Restore default folders", "Повернути типові папки"),
            false,
            free && list.lacks(&self.standard()),
        )
        .mark("\u{e777}");
        menu.action(PIN_EDIT, win.tr("Edit pins", "Змінити список"))
            .mark("\u{e70f}");
        let chosen = match point {
            Some(at) => menu.at(win, at)?,
            None => menu.show(win, id)?,
        };
        let pin = pin.cloned();
        match (chosen, pin) {
            (OPEN_TAB, _) => {
                if let Some(aim) = kind.as_ref().and_then(|kind| self.aim_of(kind)) {
                    self.open_aside(win, aim, true);
                }
            }
            (PIN_ADD, _) => self.pin_from_home(win),
            (PIN_STANDARD, _) => self.restore_pins(win),
            (PIN_EDIT, _) => self.show_saved(win, PINNED),
            (PIN_HERE, _) => {
                if let Some(here) = here {
                    self.edit_pins(win, saved::Edit::Pin(vec![here], count));
                }
            }
            (PIN_COPY, _) => {
                if let Some(path) = path {
                    context::copy_path(win, path);
                }
            }
            (PIN_OPEN, Some(link)) => self.open_pin(win, link),
            (PIN_OPEN, None) => {
                if let Some(path) = path {
                    self.read(win, path.to_owned(), Move::Open);
                    win.focus(self.content_focus());
                }
            }
            (PIN_UP | PIN_DOWN, Some(link)) => self.move_pin(win, link, chosen == PIN_DOWN),
            (PIN_REMOVE, Some(link)) => self.unpin(win, link),
            _ => {}
        }
        Ok(())
    }

    fn drive_menu(
        &mut self,
        win: &Window,
        id: u16,
        place: usize,
        point: Option<POINT>,
    ) -> Result<()> {
        let place = &self.places[place];
        let path = place.3.clone();
        let mut menu = Menu::default();
        let picture = crate::popup::Picture::Glyph(place.2, 0xdfdfdf);
        let note = win.tr("Drive", "Диск").to_owned();
        menu.head(&self.place_name(win, place), note, picture);
        menu.action(
            PIN_OPEN,
            win.tr("Open drive\tEnter", "Відкрити диск\tEnter"),
        )
        .mark("\u{e8b7}");
        Self::aside_command(win, &mut menu);
        menu.action(PIN_COPY, win.tr("Copy path", "Копіювати шлях"))
            .mark("\u{e71b}");
        let chosen = match point {
            Some(at) => menu.at(win, at)?,
            None => menu.show(win, id)?,
        };
        match chosen {
            PIN_OPEN => {
                self.read(win, path, Move::Open);
                win.focus(self.content_focus());
            }
            OPEN_TAB => self.open_aside(win, Aim::Folder(path, None), true),
            PIN_COPY => {
                context::copy_path(win, &path);
            }
            _ => {}
        }
        Ok(())
    }

    pub(in crate::workspace::files) fn dragging_pin(&self) -> bool {
        self.sidebar.pull.as_ref().is_some_and(|pull| pull.moved)
    }

    pub(in crate::workspace::files) fn cancel_pin_drag(&mut self, win: &Window) {
        if self.sidebar.pull.take().is_some_and(|pull| pull.moved) {
            self.sidebar.press = None;
            win.stop_timer(SAVED_SCROLL_TIMER);
            unsafe {
                if GetCapture() == win.handle {
                    let _ = ReleaseCapture();
                }
            }
            self.detail(win);
        }
    }

    pub(in crate::workspace::files) fn pin_pointer(
        &mut self,
        win: &Window,
        id: u16,
        msg: &MSG,
    ) -> bool {
        if !self.dragging_pin() {
            let pressed = msg.message == WM_MOUSEMOVE && msg.wParam.0 & 1 != 0;
            match &mut self.sidebar.pull {
                Some(pull) if pressed => {
                    let (x, y) = drag::threshold(win);
                    let near = |a: i32, b: i32, far| a.abs_diff(b) < far;
                    if near(pull.start.x, msg.pt.x, x) && near(pull.start.y, msg.pt.y, y) {
                        return false;
                    }
                    // Only now the button lets go, so that a click stays one.
                    unsafe {
                        SetCapture(win.handle);
                        if GetCapture() != win.handle {
                            self.sidebar.pull = None;
                            return false;
                        }
                    }
                    pull.moved = true;
                    win.timer(SAVED_SCROLL_TIMER, 100);
                    let text = win.tr(
                        "Drop between pins   ·   Esc to cancel",
                        "Відпустіть між закріпленими   ·   Esc для скасування",
                    );
                    win.text(STATUS, text);
                }
                pull => {
                    *pull = None;
                    if msg.message == WM_LBUTTONDOWN
                        && !self.saved.busy()
                        && let Some(Kind::Pin(link)) = self.kind_at(id)
                    {
                        self.sidebar.pull = Some(Pull {
                            link,
                            list: self.saved.pins().clone(),
                            start: msg.pt,
                            moved: false,
                            mark: Mark::default(),
                        });
                    }
                    return false;
                }
            }
        }
        let rack = self.landing.rack.clone();
        let current = self.saved.pins().clone();
        let Some(pull) = &mut self.sidebar.pull else {
            return false;
        };
        if unsafe { GetCapture() } != win.handle
            || !Arc::ptr_eq(&pull.list, &current)
            || msg.message == WM_MOUSEMOVE && msg.wParam.0 & 1 == 0
            || matches!(
                msg.message,
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN
            )
        {
            self.cancel_pin_drag(win);
            return true;
        }
        match msg.message {
            WM_MOUSEMOVE => {
                pull.aim(win, &rack, msg.pt);
            }
            WM_LBUTTONUP => {
                let to = pull.aim(win, &rack, msg.pt);
                let link = pull.link.clone();
                self.cancel_pin_drag(win);
                if let Some(to) = to {
                    self.edit_pins(win, saved::Edit::Move(current, link, to));
                }
            }
            _ => {}
        }
        true
    }

    /// A pin held at the first or the last visible row moves the column.
    pub(in crate::workspace::files) fn scroll_pin_drag(&mut self, win: &Window) {
        let mut at = POINT::default();
        if !crate::workspace::window::held(VK_LBUTTON) || unsafe { GetCursorPos(&mut at) }.is_err()
        {
            return self.cancel_pin_drag(win);
        }
        let mut point = at;
        if !unsafe { ScreenToClient(win.handle, &mut point) }.as_bool() {
            return;
        }
        let y = point.y * 96 / win.dpi().max(96) as i32;
        let end = TOP + self.side_space(win);
        let step = i32::from((end - 20..end + 20).contains(&y))
            - i32::from((TOP - 20..TOP + 20).contains(&y));
        if step != 0 && (0..win.px(LEFT + WIDTH)).contains(&point.x) {
            self.scroll_side(win, step);
        }
        let rack = self.landing.rack.clone();
        if let Some(pull) = &mut self.sidebar.pull {
            pull.aim(win, &rack, at);
        }
    }
}
