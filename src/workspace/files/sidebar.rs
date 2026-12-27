//! The left column: fixed entries, places and the folder tree under a drive.
//! A branch is read by a worker when the user opens it, never in advance.
use super::{middle::Aim, *};
use crate::workspace::{
    chrome::{Area, Face},
    controls::{self, Button},
};
use new_win::files::bookmarks::{Collection, Link};
use std::{
    collections::{HashMap, HashSet},
    sync::Weak,
    time::Duration,
};
use windows::Win32::{
    Foundation::POINT,
    Graphics::Gdi::ScreenToClient,
    UI::WindowsAndMessaging::{MSG, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN},
};

mod pins;
pub(super) use pins::{Mark, Rack};

const TOP: i32 = 57;
const LEFT: i32 = 9;
const WIDTH: i32 = 198;
/// Height of a caption with the space above it.
const CAPTION: i32 = 49;
/// The same when the rows do not fit otherwise.
const TIGHT: i32 = 42;
/// The settings at the bottom with the line and the space above them.
const FOOT: i32 = 73;
/// The least height of the scroll thumb.
const THUMB: i32 = 24;
/// The space after the last folder of a drive.
const BRANCH_END: i32 = 10;
/// Deeper folders keep this indent, so that a name always has room.
const DEEPEST: u8 = 7;
/// Folders that take longer to look into keep their arrow.
const LOOK: Duration = Duration::from_millis(200);

/// Left edge of the arrow of a folder inside its row.
pub(in crate::workspace) fn indent(level: u8) -> i32 {
    15 + 13 * i32::from(level.saturating_sub(1))
}

#[derive(Debug)]
pub(super) struct Child {
    path: PathBuf,
    /// Has no folders inside, so there is nothing to open.
    leaf: bool,
}

#[derive(Default)]
struct Branch {
    /// None until the first answer.
    children: Option<Vec<Child>>,
    failed: bool,
    busy: bool,
    open: bool,
    /// The listing on screen that was already compared with the children.
    seen: Weak<Listing>,
}

/// A part of the column that closes under its caption.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Pinned,
    Locations,
    Labels,
}

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Fixed(u16),
    Caption(Group),
    /// A folder that the user can move and unpin.
    Pin(Link),
    /// Stand where the pins would be when there are none.
    PinFolder,
    PinStandard,
    /// A drive.
    Place(usize),
    /// Shows one label in the folder on screen or, without one, everywhere.
    Label(usize, bool),
    Folder {
        path: PathBuf,
        level: u8,
        open: Option<bool>,
    },
    Note(u8, &'static str),
}

#[derive(Debug)]
struct Row {
    kind: Kind,
    height: i32,
    /// The control that shows the row now, or zero.
    id: u16,
}

impl Row {
    fn new(kind: Kind, height: i32) -> Self {
        Self {
            kind,
            height,
            id: 0,
        }
    }

    fn selectable(&self) -> bool {
        !matches!(self.kind, Kind::Note(..))
    }
}

#[derive(Default)]
pub(super) struct Sidebar {
    /// Groups the user has closed.
    closed: [bool; 3],
    branches: HashMap<PathBuf, Branch>,
    rows: Vec<Row>,
    first: usize,
    wheel: i32,
    /// Where the mouse went down inside a row, in logical pixels.
    press: Option<i32>,
    pull: Option<pins::Pull>,
}

fn same(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

fn has_folders(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN.0;
    std::fs::read_dir(path).is_ok_and(|rows| {
        rows.flatten().any(|row| {
            row.metadata()
                .is_ok_and(|m| m.is_dir() && !m.is_symlink() && m.file_attributes() & HIDDEN == 0)
        })
    })
}

fn names(listing: &Listing) -> impl Iterator<Item = &std::ffi::OsStr> {
    let sort = Sort {
        column: Column::Name,
        descending: false,
    };
    listing
        .filtered_view("", KindFilter::Folders, false, sort, |_| None)
        .into_iter()
        .map(|i| &listing.entries[i])
        .filter(|entry| !entry.link)
        .map(|entry| entry.name.as_os_str())
}

fn read_branch(path: &Path) -> io::Result<Vec<Child>> {
    let listing = Listing::read(path, || false)?;
    let started = Instant::now();
    Ok(names(&listing)
        .map(|name| {
            let path = path.join(name);
            Child {
                leaf: started.elapsed() < LOOK && !has_folders(&path),
                path,
            }
        })
        .collect())
}

impl Sidebar {
    fn is_open(&self, path: &Path) -> bool {
        self.branches.get(path).is_some_and(|b| b.open)
    }

    fn push_branch(&self, win: &Window, rows: &mut Vec<Row>, path: &Path, level: u8) {
        let Some(branch) = self.branches.get(path).filter(|b| b.open) else {
            return;
        };
        let mut note = |text| rows.push(Row::new(Kind::Note(level, text), 32));
        match &branch.children {
            _ if branch.failed => note(win.tr("Unavailable", "Недоступно")),
            None => note(win.tr("Reading…", "Читаю…")),
            Some(children) if children.is_empty() => note(win.tr("No folders", "Папок немає")),
            Some(children) => {
                for child in children {
                    rows.push(Row::new(
                        Kind::Folder {
                            path: child.path.clone(),
                            level,
                            open: (!child.leaf).then(|| self.is_open(&child.path)),
                        },
                        32,
                    ));
                    if !child.leaf {
                        self.push_branch(win, rows, &child.path, level.saturating_add(1));
                    }
                }
            }
        }
    }

    /// The row after the last one that fits when `first` is at the top. The
    /// caption of an open group does not stand there without its first row.
    fn end(&self, first: usize, space: i32) -> usize {
        let mut used = 0;
        let fits = |row: &&Row| {
            used += row.height;
            used <= space
        };
        let end = first + self.rows[first..].iter().take_while(fits).count();
        let caption = |row: &Row| matches!(row.kind, Kind::Caption(_));
        // Something must be on screen, however low the window is.
        let alone = end > first + 1
            && caption(&self.rows[end - 1])
            && self.rows.get(end).is_some_and(|next| !caption(next));
        end - usize::from(alone)
    }

    /// The first row when the list stands at its end.
    fn last(&self, space: i32) -> usize {
        let mut used = 0;
        let fits = |row: &&Row| {
            used += row.height;
            used <= space
        };
        self.rows.len() - self.rows.iter().rev().take_while(fits).count()
    }

    /// Top and height of the thumb inside its track. It follows every pixel of
    /// the space, so it does not jump by rows while the window changes.
    fn thumb(&self, space: i32, track: i32) -> Option<(i32, i32)> {
        let height = |rows: &[Row]| rows.iter().map(|row| row.height).sum::<i32>();
        let above = height(&self.rows[..self.last(space)]);
        if above == 0 {
            return None;
        }
        let high = (track * space / height(&self.rows)).clamp(THUMB, track);
        let top = (track - high) * height(&self.rows[..self.first]) / above;
        Some((top, high))
    }

    /// Scroll down to a row, but not past the one that must stay visible.
    fn reveal(&mut self, n: usize, keep: usize, space: i32) {
        while self.first < keep && self.end(self.first, space) <= n {
            self.first += 1;
        }
    }

    fn at(&self, id: u16) -> Option<usize> {
        self.rows.iter().position(|row| id != 0 && row.id == id)
    }
}

impl Files {
    fn expandable(&self, row: &Row) -> Option<(PathBuf, bool)> {
        match &row.kind {
            Kind::Place(n) => {
                let place = &self.places[*n];
                (place.0.is_empty()).then(|| (place.3.clone(), self.sidebar.is_open(&place.3)))
            }
            Kind::Folder {
                path,
                open: Some(open),
                ..
            } => Some((path.clone(), *open)),
            _ => None,
        }
    }

    /// The folder on screen may show changes made after its branch was read.
    fn learn_folders(&mut self) {
        for pane in &self.tabs[self.active].panes {
            let (true, Some(path)) = (pane.ready() && !pane.unavailable, pane.location.folder())
            else {
                continue;
            };
            let listing = &pane.location.listing;
            let Some(branch) = self.sidebar.branches.get_mut(path).filter(|b| b.open) else {
                continue;
            };
            let Some(old) = &mut branch.children else {
                continue;
            };
            if std::ptr::eq(branch.seen.as_ptr(), Arc::as_ptr(listing)) {
                continue;
            }
            branch.seen = Arc::downgrade(listing);
            let leaves: HashSet<_> = old
                .iter()
                .filter(|child| child.leaf)
                .filter_map(|child| child.path.file_name())
                .collect();
            let children = names(listing)
                .map(|name| Child {
                    path: path.join(name),
                    leaf: leaves.contains(name),
                })
                .collect();
            *old = children;
        }
    }

    fn start_branch(&mut self, path: PathBuf) {
        let branch = self.sidebar.branches.entry(path.clone()).or_default();
        if !branch.busy {
            branch.busy = self.jobs.submit(move || {
                let children = read_branch(&path);
                Reply::Branch(path, children)
            });
            branch.failed = !branch.busy;
        }
    }

    pub(super) fn branch_ready(
        &mut self,
        win: &Window,
        path: PathBuf,
        children: io::Result<Vec<Child>>,
    ) {
        let Some(branch) = self.sidebar.branches.get_mut(&path) else {
            return;
        };
        branch.busy = false;
        let new = branch.children.is_none();
        branch.failed = children.is_err();
        if let Ok(children) = children {
            branch.children = Some(children);
        }
        // The answer is newer than the lists already on screen.
        let shown = self.tabs[self.active].panes.iter();
        if let Some(pane) = shown.into_iter().find(|p| p.location.path == path) {
            branch.seen = Arc::downgrade(&pane.location.listing);
        }
        if !branch.open {
            return;
        }
        self.layout(win);
        // A branch opened at the bottom edge shows its first folders.
        let row = self
            .sidebar
            .rows
            .iter()
            .position(|row| self.expandable(row).is_some_and(|(shown, _)| shown == path));
        if let Some(n) = row.filter(|_| new) {
            let old = self.sidebar.first;
            let last = (n + 4).min(self.sidebar.rows.len() - 1);
            let space = self.side_space(win);
            self.sidebar.reveal(last, n, space);
            if self.sidebar.first != old {
                self.layout(win);
            }
        }
    }

    /// Read the open branches again after a refresh or a change of files.
    pub(super) fn refresh_branches(&mut self) {
        let shown: Vec<_> = self
            .sidebar
            .rows
            .iter()
            .filter_map(|row| self.expandable(row))
            .filter_map(|(path, open)| open.then_some(path))
            .collect();
        for path in shown {
            self.start_branch(path);
        }
    }

    fn toggle_branch(&mut self, win: &Window, path: PathBuf) {
        let branch = self.sidebar.branches.entry(path.clone()).or_default();
        branch.open = !branch.open;
        if branch.open {
            self.start_branch(path);
        }
        win.turn_page();
        self.layout(win);
        // The rows below move once, and not first for a line about reading.
        self.settle(win, READING, |f, _| {
            let mut branches = f.sidebar.branches.values();
            branches.any(|b| b.open && b.busy && b.children.is_none())
        });
    }

    fn toggle_group(&mut self, win: &Window, group: Group) {
        let closed = &mut self.sidebar.closed[group as usize];
        *closed = !*closed;
        win.turn_page();
        self.layout(win);
    }

    pub(super) fn side_press(&mut self, win: &Window, id: u16, msg: &MSG) {
        if !matches!(msg.message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
            return;
        }
        self.sidebar.press = self.sidebar.at(id).and_then(|_| {
            let mut point: POINT = msg.pt;
            unsafe { ScreenToClient(win.child(id), &mut point) }
                .as_bool()
                .then(|| point.x * 96 / win.dpi().max(96) as i32)
        });
    }

    /// A click on the arrow opens or closes the branch, on the name goes there.
    pub(super) fn side_click(&mut self, win: &Window, id: u16) {
        let press = self.sidebar.press.take();
        let Some(row) = self.sidebar.at(id).map(|n| &self.sidebar.rows[n]) else {
            return self.open_place(win, id);
        };
        match &row.kind {
            Kind::Caption(group) => return self.toggle_group(win, *group),
            Kind::Pin(link) => return self.open_pin(win, link.clone()),
            Kind::PinFolder => return self.pin_from_home(win),
            Kind::PinStandard => return self.restore_pins(win),
            _ => {}
        }
        let arrow = press.is_some_and(|x| match &row.kind {
            Kind::Place(_) => x >= WIDTH - 34,
            Kind::Folder { level, .. } => x < indent((*level).min(DEEPEST)) + 16,
            _ => false,
        });
        if arrow && let Some((path, _)) = self.expandable(row) {
            self.toggle_branch(win, path);
        } else if let Kind::Folder { path, .. } = &row.kind {
            self.read(win, path.clone(), Move::Open);
            win.focus(self.content_focus());
        } else {
            self.open_place(win, id);
        }
    }

    /// Where a row leads, for a tab of its own.
    pub(super) fn side_aim(&self, id: u16) -> Option<Aim> {
        self.aim_of(&self.sidebar.rows[self.sidebar.at(id)?].kind)
    }

    fn aim_of(&self, kind: &Kind) -> Option<Aim> {
        Some(match kind {
            Kind::Fixed(HOME) => Aim::Page(CollectionPage::Home),
            Kind::Fixed(FAVORITES) => Aim::Page(CollectionPage::Favorites),
            Kind::Pin(link) => return Aim::link(link),
            Kind::Place(n) => Aim::Folder(self.places[*n].3.clone(), None),
            Kind::Folder { path, .. } => Aim::Folder(path.clone(), None),
            _ => return None,
        })
    }

    fn side_space(&self, win: &Window) -> i32 {
        let a = self.area(win);
        let total: i32 = self.sidebar.rows.iter().map(|row| row.height).sum();
        let whole = a.h - TOP - FOOT;
        if total <= whole { whole } else { whole - 44 }
    }

    pub(super) fn side_wheel(&mut self, win: &Window, msg: &MSG) -> bool {
        let mut point = msg.pt;
        let a = self.area(win);
        if !a.rail
            || !unsafe { ScreenToClient(win.handle, &mut point) }.as_bool()
            || !(0..win.px(a.x)).contains(&point.x)
            || !(win.px(TOP)..win.px(a.h)).contains(&point.y)
        {
            return false;
        }
        let delta = self.sidebar.wheel + i32::from((msg.wParam.0 >> 16) as i16);
        self.sidebar.wheel = delta % 120;
        self.scroll_side(win, -(delta / 120) * 3);
        true
    }

    fn scroll_side(&mut self, win: &Window, rows: i32) {
        let old = self.sidebar.first;
        self.sidebar.first = old.saturating_add_signed(rows as isize);
        self.clamp_side(self.side_space(win));
        if self.sidebar.first != old {
            self.layout(win);
        }
    }

    /// Never leave free space under the last row while others are hidden.
    fn clamp_side(&mut self, space: i32) {
        let side = &mut self.sidebar;
        side.first = side.first.min(side.last(space));
    }

    fn focus_side(&mut self, win: &Window, n: usize) {
        let space = self.side_space(win);
        let side = &mut self.sidebar;
        if n < side.first {
            // Show the caption of the group together with its first row.
            side.first =
                n - usize::from(n > 0 && matches!(side.rows[n - 1].kind, Kind::Caption(_)));
        }
        side.reveal(n, n, space);
        self.layout(win);
        win.focus(self.sidebar.rows[n].id);
    }

    pub(super) fn side_key(&mut self, win: &Window, key: VIRTUAL_KEY, id: u16) -> bool {
        self.sidebar.press = None;
        let Some(n) = self.sidebar.at(id) else {
            return false;
        };
        let rows = &self.sidebar.rows;
        let above = |from: usize| rows[..from].iter().rposition(Row::selectable);
        let below = |from: usize| {
            let next = rows[from..].iter().position(Row::selectable);
            next.map(|step| from + step)
        };
        let level = |row: &Row| match row.kind {
            Kind::Folder { level, .. } => level,
            _ => 0,
        };
        let target = match key {
            VK_UP => above(n),
            VK_DOWN => below(n + 1),
            VK_HOME => below(0),
            VK_END => above(rows.len()),
            VK_LEFT | VK_RIGHT if let Kind::Caption(group) = rows[n].kind => {
                if self.sidebar.closed[group as usize] == (key == VK_RIGHT) {
                    self.toggle_group(win, group);
                }
                return true;
            }
            VK_LEFT | VK_RIGHT => match self.expandable(&rows[n]) {
                Some((path, open)) if open != (key == VK_RIGHT) => {
                    self.toggle_branch(win, path);
                    return true;
                }
                Some(_) if key == VK_RIGHT => {
                    below(n + 1).filter(|&to| level(&rows[to]) > level(&rows[n]))
                }
                _ if key == VK_LEFT && level(&rows[n]) > 0 => rows[..n]
                    .iter()
                    .rposition(|row| row.selectable() && level(row) < level(&rows[n])),
                _ => None,
            },
            _ => return false,
        };
        if let Some(to) = target {
            self.focus_side(win, to);
        }
        true
    }

    fn side_rows(&self, win: &Window) -> Vec<Row> {
        let fixed = [HOME, FAVORITES, QUEUE_NAV];
        let mut rows: Vec<_> = fixed.map(|id| Row::new(Kind::Fixed(id), 36)).into();
        let shown = |group| !self.sidebar.closed[group as usize];
        let caption = |rows: &mut Vec<Row>, group| {
            rows.push(Row::new(Kind::Caption(group), CAPTION));
        };
        caption(&mut rows, Group::Pinned);
        if shown(Group::Pinned) {
            rows.extend(self.pin_rows().map(|kind| Row::new(kind, 36)));
        }
        caption(&mut rows, Group::Locations);
        if shown(Group::Locations) {
            for (n, place) in self.drives() {
                rows.push(Row::new(Kind::Place(n), 36));
                let before = rows.len();
                self.sidebar.push_branch(win, &mut rows, &place.3, 1);
                if rows.len() > before
                    && let Some(last) = rows.last_mut()
                {
                    last.height += BRANCH_END;
                }
            }
            rows.extend(self.phones().map(|(id, _)| Row::new(Kind::Fixed(id), 36)));
            rows.push(Row::new(Kind::Fixed(BIN_NAV), 36));
        }
        let labels = self.side_labels();
        if !labels.is_empty() {
            caption(&mut rows, Group::Labels);
            if shown(Group::Labels) {
                let folder = self.can_show_labels();
                let labels = labels.into_iter();
                rows.extend(labels.map(|n| Row::new(Kind::Label(n, folder), 34)));
            }
        }
        rows
    }

    fn drives(&self) -> impl Iterator<Item = (usize, &Place)> {
        let slots = usize::from(PLACE_END - LOCATION);
        let places = self.places.iter().enumerate().take(slots);
        places.filter(|(_, place)| place.0.is_empty())
    }

    /// The labels in use, and the one that narrows the list on screen.
    fn side_labels(&self) -> Vec<usize> {
        let chosen = self.pane().label.or(self.pane().label_page());
        let used = labels::used();
        let shown = |label: &labels::Label| used.contains(label) || chosen == Some(*label);
        let all = labels::Label::ALL.into_iter().filter(shown);
        all.map(|label| label as usize).collect()
    }

    pub(super) fn places(&mut self, win: &Window, a: Area) {
        // The focus follows its row when the rows above it change.
        let old = win.focused();
        let focused = self
            .sidebar
            .at(old)
            .map(|n| self.sidebar.rows[n].kind.clone());
        self.learn_folders();
        let mut rows = Vec::new();
        if a.rail {
            rows = self.side_rows(win);
            // The space above the captions goes first, pixel by pixel. Nothing
            // appears or goes away at some height of the window.
            let over = rows.iter().map(|row| row.height).sum::<i32>() - (a.h - TOP - FOOT);
            let captions = rows.iter_mut().filter(|row| row.height == CAPTION);
            let captions: Vec<_> = captions.collect();
            let count = captions.len() as i32;
            let less = ((over + count - 1) / count.max(1)).clamp(0, CAPTION - TIGHT);
            captions.into_iter().for_each(|row| row.height -= less);
        }
        self.sidebar.rows = rows;
        let space = self.side_space(win);
        self.clamp_side(space);
        let first = self.sidebar.first;
        let end = self.sidebar.end(first, space);
        let mut y = TOP;
        let mut node = NODE;
        for n in first..end {
            let row = &self.sidebar.rows[n];
            let height = row.height;
            let id = match &row.kind {
                Kind::Caption(group) => GROUP + *group as u16,
                Kind::Fixed(id) => *id,
                Kind::Place(at) => LOCATION + *at as u16,
                Kind::Label(at, _) => LABELED + *at as u16,
                Kind::Pin(_)
                | Kind::PinFolder
                | Kind::PinStandard
                | Kind::Folder { .. }
                | Kind::Note(..)
                    if node < NODE_END =>
                {
                    node += 1;
                    node - 1
                }
                _ => 0,
            };
            if id != 0 {
                self.draw_row(win, id, &row.kind);
                let folder = matches!(row.kind, Kind::Folder { .. } | Kind::Note(..));
                let (top, high) = match row.kind {
                    Kind::Caption(_) => (height - 29, 26),
                    Kind::Label(..) => (0, 32),
                    _ if folder => (0, 30),
                    _ => (0, 34),
                };
                win.place(id, LEFT, y + top, WIDTH, high);
            }
            y += height;
            self.sidebar.rows[n].id = id;
        }
        self.show_rack();
        for id in [HOME, FAVORITES, BIN_NAV, QUEUE_NAV]
            .into_iter()
            .chain(LOCATION..PLACE_END)
            .chain(PHONE_NAV..PHONE_NAV_END)
            .chain(node..NODE_END)
            .chain(LABELED..LABELED_END)
            .chain(GROUP..GROUP_END)
        {
            if self.sidebar.at(id).is_none() {
                win.hide(id);
            }
        }
        if let Some((top, high)) = self.sidebar.thumb(space, space) {
            win.rule([210, TOP + top, 3, high]);
            let name = win.tr("All locations", "Усі розташування");
            win.tool(PLACE_MENU, Face::Nav, "\u{e712}", name, false);
            // As far from the line below it as Settings.
            win.place(PLACE_MENU, LEFT, a.h - 111, controls::nav_width(name), 34);
        } else {
            win.hide(PLACE_MENU);
        }
        if a.rail {
            win.rule([18, a.h - 65, 180, 1]);
            let name = win.tr("Settings", "Параметри");
            win.tool(SETTINGS, Face::Nav, "\u{e713}", name, false);
            // It opens a window of its own, so it is a button and no place.
            win.place(SETTINGS, LEFT, a.h - 52, controls::nav_width(name), 34);
        } else {
            win.hide(SETTINGS);
        }
        if let Some(kind) = focused {
            let rows = &self.sidebar.rows;
            let same = |row: &&Row| match (&row.kind, &kind) {
                (Kind::Folder { path: a, .. }, Kind::Folder { path: b, .. }) => a == b,
                (Kind::Label(a, _), Kind::Label(b, _)) => a == b,
                (a, b) => a == b,
            };
            // After a pin that is gone the next one is in its place.
            let near = |row: &&Row| {
                matches!(kind, Kind::Pin(_))
                    && matches!(row.kind, Kind::Pin(_) | Kind::PinFolder | Kind::PinStandard)
                    && (1..=old).contains(&row.id)
            };
            let row = rows.iter().find(same).or(rows.iter().rfind(near));
            if let Some(row) = row
                && row.id != 0
                && win.focused() != row.id
            {
                win.focus(row.id);
            }
        }
    }

    fn draw_row(&self, win: &Window, id: u16, kind: &Kind) {
        let free = self.saved_group().is_none() && !self.own_page();
        let path = self.pane().location.folder().filter(|_| free);
        let named = |name: &str, open| match open {
            Some(true) => format!("{name}, {}", win.tr("expanded", "розгорнуто")),
            Some(false) => format!("{name}, {}", win.tr("collapsed", "згорнуто")),
            None => name.to_owned(),
        };
        win.enable(id, !matches!(kind, Kind::Note(..)));
        match kind {
            Kind::Caption(group) => {
                let title = match group {
                    Group::Pinned => win.tr("Pinned", "Закріплені"),
                    Group::Locations => win.tr("Locations", "Розташування"),
                    Group::Labels => win.tr("Color labels", "Кольорові мітки"),
                };
                let open = !self.sidebar.closed[*group as usize];
                win.draw_button(
                    id,
                    &named(title, Some(open)),
                    Button {
                        label: title.into(),
                        frame: Some(Face::Group { open }),
                        ..Default::default()
                    },
                );
            }
            Kind::Label(n, folder) => {
                let label = labels::Label::ALL[*n];
                let name = labels::name(label, win.uk());
                let show = if *folder {
                    win.tr("Show label", "Показати мітку")
                } else {
                    win.tr("Show in all folders", "Показати в усіх папках")
                };
                let page = free && self.pane().label_page() == Some(label);
                win.draw_button(
                    id,
                    &format!("{show}: {name}"),
                    Button {
                        label: name.into(),
                        dot: Some(label.color()),
                        active: page || *folder && self.pane().label == Some(label),
                        frame: Some(Face::Nav),
                        ..Default::default()
                    },
                );
            }
            Kind::Fixed(HOME) => win.tool(
                id,
                Face::Nav,
                "\u{e80f}",
                win.tr("Home", "Головна"),
                free && self.pane().is_home(),
            ),
            Kind::Fixed(BIN_NAV) => {
                let active = self.bin_shown();
                win.tool(id, Face::Nav, "\u{e74d}", bin::title(win), active)
            }
            Kind::Fixed(QUEUE_NAV) => self.draw_queue_nav(win),
            Kind::Fixed(PHONE_NAV..PHONE_NAV_END) => {
                let name = self.phones().find(|(at, _)| *at == id);
                let name = name.map_or("", |(_, name)| name);
                win.tool(id, Face::Nav, "\u{e8ea}", name, self.phone_active(id));
            }
            Kind::Fixed(_) => {
                let active = self.saved_control() == Some(id) || free && self.pane().is_favorites();
                win.tool(
                    id,
                    Face::Nav,
                    "\u{e734}",
                    win.tr("Favorites", "Обране"),
                    active,
                );
            }
            Kind::Pin(link) => {
                let glyph = link.standard().map_or("\u{e8b7}", |folder| folder.glyph());
                let active = path.is_some_and(|p| same(p, link.path()));
                win.tool(
                    id,
                    Face::Nav,
                    glyph,
                    &saved::view::link_name(win, link),
                    active,
                );
            }
            Kind::PinFolder => {
                let name = win.tr("Pin a folder…", "Закріпити папку…");
                win.tool(id, Face::Nav, "\u{e8f4}", name, false);
            }
            Kind::PinStandard => {
                let name = win.tr("Restore default folders", "Повернути типові папки");
                win.tool(id, Face::Nav, "\u{e777}", name, false);
            }
            Kind::Place(n) => {
                let place = &self.places[*n];
                let label = self.place_name(win, place);
                let open = Some(self.sidebar.is_open(&place.3));
                win.draw_button(
                    id,
                    &named(&label, open),
                    Button {
                        label,
                        glyph: place.2.into(),
                        active: path.is_some_and(|p| same(p, &place.3)),
                        frame: Some(Face::Branch { level: 0, open }),
                        ..Default::default()
                    },
                );
            }
            Kind::Folder {
                path: folder,
                level,
                open,
            } => {
                let label = folder.file_name().unwrap_or_default().to_string_lossy();
                win.draw_button(
                    id,
                    &named(&label, *open),
                    Button {
                        label: label.to_string(),
                        glyph: "\u{e8b7}".into(),
                        active: path.is_some_and(|p| same(p, folder)),
                        frame: Some(Face::Branch {
                            level: (*level).min(DEEPEST),
                            open: *open,
                        }),
                        ..Default::default()
                    },
                );
            }
            Kind::Note(level, text) => win.tool(
                id,
                Face::Branch {
                    level: (*level).min(DEEPEST),
                    open: None,
                },
                "",
                text,
                false,
            ),
        }
    }
}

#[cfg(test)]
mod tests;
