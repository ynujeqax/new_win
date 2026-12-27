//! The folders and files of a phone or a camera over the folder of a pane.
//! They have no path and no drive letter, so nothing here is used as
//! one. What the device does not tell is not shown.
use super::{
    archive::with_space,
    model::{entry_icon, file_kind},
    queue::items,
    *,
};
use crate::{
    message::extract,
    surface::Surface,
    theme::size,
    workspace::{
        chrome::{Area, Face, PARTS, Text},
        controls::{self, Button, gallery},
        window::Menu,
    },
};
use new_win::{
    files::{Entry, bookmarks::Standard},
    native::{
        local::image::Bitmap,
        shell::phone::{self, Id, Node, Phone, Watch},
    },
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{atomic::Ordering, mpsc},
};
use windows::Win32::Foundation::POINT;

pub(super) const CARDS: usize = 20;
const CARD_HEIGHT: i32 = 82;
const GAP: i32 = size::GAP;
/// Tiles of 200 pixels, in thousandths of the slider.
const TILE: i32 = 385;

#[derive(Debug)]
pub(super) enum Done {
    /// With the free and the whole space of the storage.
    Level(windows::core::Result<Option<Vec<Node>>>, Option<(u64, u64)>),
    Picture(usize, Option<Bitmap>),
    Count(usize, Option<usize>),
}

type Work = Box<dyn FnOnce(&Token) -> Done + Send>;

/// A phone answers one question at a time, and a new connection to it takes a
/// while. So one thread asks everything for as long as the page is open.
fn worker(send: impl Fn(Reply) + Send + 'static) -> Option<mpsc::Sender<(Token, Work)>> {
    let (ask, asked) = mpsc::channel::<(Token, Work)>();
    let run = move || {
        let _session = phone::session();
        for (token, work) in asked {
            if !cancelled(&token) {
                let done = work(&token);
                send(Reply::Phone(token, done));
            }
        }
    };
    let thread = std::thread::Builder::new().name("new_win.phone".into());
    thread.spawn(run).ok().map(|_| ask)
}

/// One folder of the phone.
#[derive(Default)]
struct Level {
    nodes: Vec<Node>,
    /// The same items for sorting, searching and icons.
    listing: Listing,
}

impl Level {
    fn new(nodes: Vec<Node>) -> Self {
        let entry = |n: &Node| {
            let size = n.size.unwrap_or(0);
            Entry::named(n.name.clone().into(), n.folder, size, n.modified)
        };
        let listing = Listing {
            entries: nodes.iter().map(entry).collect(),
            ..Default::default()
        };
        Self { nodes, listing }
    }
}

type Pictures = Rc<RefCell<HashMap<usize, Option<Rc<Surface>>>>>;

#[derive(Default)]
struct Table {
    all: Rc<Level>,
    view: Vec<usize>,
    pictures: Pictures,
    uk: bool,
}

impl Table {
    fn node(&self, row: usize) -> Option<(&Node, &Entry)> {
        let n = *self.view.get(row)?;
        Some((self.all.nodes.get(n)?, self.all.listing.entries.get(n)?))
    }
}

impl Rows for Table {
    fn len(&self) -> usize {
        self.view.len()
    }
    fn multiple(&self) -> bool {
        true
    }
    fn is_folder(&self, row: usize) -> bool {
        self.node(row).is_some_and(|(node, _)| node.folder)
    }
    fn icon(&self, row: usize) -> Option<(&'static str, u32)> {
        self.node(row).map(|(_, entry)| entry_icon(entry))
    }
    fn thumbnail(&self, row: usize) -> Option<Rc<Surface>> {
        self.pictures.borrow().get(self.view.get(row)?)?.clone()
    }
    fn value(&self, row: usize, column: usize) -> String {
        let Some((node, entry)) = self.node(row) else {
            return String::new();
        };
        match column {
            0 => node.name.clone(),
            1 if node.folder => if self.uk { "Папка" } else { "Folder" }.into(),
            1 => file_kind(entry, self.uk),
            _ => node.size.map_or("—".into(), |size| bytes(size, self.uk)),
        }
    }
}

/// Where the parts of the page stand in a window of this size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Plan {
    /// A low window has no room for the lines about the phone.
    head: i32,
    top: i32,
    columns: usize,
    /// Whether the folders are cards. Otherwise they stand before the files.
    cards: bool,
    files: i32,
}

fn plan(a: Area, folders: usize, files: usize) -> Plan {
    let head = if a.h < 640 { 0 } else { 125 };
    let top = 184 + head;
    let room = a.width - 2 * size::PAGE;
    let columns = ((room + GAP) / 276).max(1);
    let lines = folders.div_ceil(columns as usize) as i32;
    let end = top + lines * (CARD_HEIGHT + GAP) - GAP;
    // The caption of the files and one line of tiles.
    let below = if files == 0 { 0 } else { 64 + 230 };
    let cards = (1..=CARDS).contains(&folders) && end + below <= a.h - 46;
    Plan {
        head,
        top,
        columns: columns as usize,
        cards,
        files: if cards { end + 64 } else { top },
    }
}

#[derive(Default)]
struct Page {
    phone: Option<Phone>,
    /// The folders from the storage to the one on screen.
    trail: Vec<Node>,
    /// It has one storage, whose folders are then the first page.
    single: bool,
    ask: Option<mpsc::Sender<(Token, Work)>>,
    /// Belongs to what the folder on screen is asked for.
    token: Token,
    reading: bool,
    /// A picture or a number is on its way.
    busy: bool,
    failed: bool,
    away: bool,
    all: Rc<Level>,
    folders: Vec<usize>,
    files: Vec<usize>,
    cards: bool,
    columns: usize,
    card: usize,
    table: Rc<Table>,
    pictures: Pictures,
    counts: HashMap<usize, Option<usize>>,
    space: Option<(u64, u64)>,
    /// The folder that was left, to find it in the one above.
    kept: Option<Id>,
    message: String,
}

impl Page {
    fn name(&self) -> &str {
        let device = self.phone.as_ref().map_or("", |phone| &phone.name);
        self.trail.last().map_or(device, |node| &node.name)
    }

    fn cards(&self) -> &[usize] {
        if self.cards { &self.folders } else { &[] }
    }

    /// Phones that are locked show no storage or an empty one.
    fn locked(&self) -> bool {
        self.failed || self.trail.len() < 2 && self.all.nodes.is_empty()
    }
}

/// Work without a page has no use.
impl Drop for Page {
    fn drop(&mut self) {
        self.token.store(true, Ordering::Relaxed);
    }
}

fn room(win: &Window, (free, whole): (u64, u64)) -> String {
    let (free, whole) = (bytes(free, win.uk()), bytes(whole, win.uk()));
    if win.uk() {
        format!("Вільно {free} з {whole}")
    } else {
        format!("{free} free of {whole}")
    }
}

#[derive(Default)]
pub(super) struct State {
    phones: Vec<Phone>,
    page: Page,
    watch: Option<Watch>,
}

pub(super) fn create(win: &mut Window) -> Result<()> {
    for id in PHONE_NAV..PHONE_NAV_END {
        win.button(id, "")?;
    }
    win.button(PHONE_UP, "")?;
    win.button(PHONE_REFRESH, "")?;
    win.edit(PHONE_FIND, ("Search", "Пошук"), false)?;
    win.button(PHONE_COPY, "")?;
    for (id, kind) in [
        (PHONE_MARK, Text::Device),
        (PHONE_NAME, Text::Inner),
        (PHONE_ABOUT, Text::Lead),
        (PHONE_SPACE, Text::Capacity(0)),
        (PHONE_TITLE, Text::Folder),
        (PHONE_FILES, Text::Folder),
    ] {
        win.label(id)?;
        win.lettering(id, kind);
    }
    for id in PHONE_CARD..PHONE_END {
        win.button(id, "")?;
    }
    win.list(PHONE, &[("Name", "Ім’я")], &[])?;
    win.name_table(PHONE, ("Files on the phone", "Файли на телефоні"));
    Ok(())
}

impl Files {
    pub(super) fn watch_phones(&mut self) {
        let send = self.jobs.sender();
        self.phone.watch = Watch::new(phone::PORTABLE, move || send(Reply::PhoneMoved)).ok();
        self.read_phones();
    }

    fn read_phones(&self) {
        // Tests have devices of their own.
        if !cfg!(test) {
            let read = || Reply::Phones(phone::phones().unwrap_or_default());
            self.jobs.submit(read);
        }
    }

    pub(super) fn phone_moved(&self) {
        self.read_phones();
        // Windows can show the folders of a new device a little later.
        self.jobs.submit(|| {
            std::thread::sleep(Duration::from_secs(2));
            Reply::Phones(phone::phones().unwrap_or_default())
        });
    }

    pub(super) fn phones_ready(&mut self, win: &Window, found: Vec<Phone>) {
        if self.phone.phones == found {
            return;
        }
        self.phone.phones = found;
        let open = self.phone.page.phone.as_ref();
        let now = open.map(|open| {
            self.phone
                .phones
                .iter()
                .find(|p| p.key == open.key)
                .cloned()
        });
        match now {
            Some(None) if !self.phone.page.away => {
                let page = &mut self.phone.page;
                page.token.store(true, Ordering::Relaxed);
                (page.away, page.reading) = (true, false);
                page.all = Rc::default();
                self.phone_rows(win);
            }
            Some(Some(phone)) if self.phone.page.away => {
                self.phone.page.phone = Some(phone);
                self.phone_read(win);
            }
            _ => {}
        }
        self.layout(win);
    }

    pub(super) fn phones(&self) -> impl Iterator<Item = (u16, &str)> {
        let slots = usize::from(PHONE_NAV_END - PHONE_NAV);
        let phones = self.phone.phones.iter().take(slots);
        (PHONE_NAV..).zip(phones.map(|phone| phone.name.as_str()))
    }

    pub(super) fn phone_shown(&self) -> bool {
        matches!(self.preview, Some(Preview::Phone))
    }

    /// Whether this row of the sidebar is the phone on screen.
    pub(super) fn phone_active(&self, id: u16) -> bool {
        let phone = self.phone.phones.get(usize::from(id - PHONE_NAV));
        self.phone_shown()
            && phone.map(|p| &p.key) == self.phone.page.phone.as_ref().map(|p| &p.key)
    }

    pub(super) fn phone_name(&self) -> String {
        self.phone.page.name().to_owned()
    }

    /// Only for the eyes: the names are not parts of a path.
    pub(super) fn phone_address(&self) -> String {
        let page = &self.phone.page;
        let first = page.phone.iter().map(|phone| &phone.name);
        let names = first.chain(page.trail.iter().map(|node| &node.name));
        let clean = names.map(|name| name.replace(['\\', '/'], "_"));
        clean.collect::<Vec<_>>().join("\\")
    }

    pub(super) fn show_phone(&mut self, win: &Window, id: u16) {
        let Some(phone) = self.phone.phones.get(usize::from(id - PHONE_NAV)).cloned() else {
            return;
        };
        self.finish_filter(win);
        self.stop_size(win);
        win.turn_page();
        self.end_preview(win);
        self.preview = Some(Preview::Phone);
        self.phone.page = Page::default();
        self.phone.page.phone = Some(phone);
        self.phone.page.ask = worker(self.jobs.sender());
        self.phone_read(win);
    }

    pub(super) fn close_phone(&mut self, win: &Window) {
        self.phone.page = Page::default();
        self.phone_rows(win);
        win.text(PHONE_FIND, "");
        self.sync(win);
    }

    fn phone_ask(&self, work: impl FnOnce(&Token) -> Done + Send + 'static) -> bool {
        let page = &self.phone.page;
        let ask = page.ask.as_ref();
        ask.is_some_and(|ask| ask.send((page.token.clone(), Box::new(work))).is_ok())
    }

    /// Reads the folder at the end of the trail.
    fn phone_read(&mut self, win: &Window) {
        let page = &mut self.phone.page;
        page.token.store(true, Ordering::Relaxed);
        page.token = Token::default();
        (page.away, page.busy) = (false, false);
        page.message.clear();
        let device = page.phone.as_ref().map(|phone| &phone.id);
        let Some(folder) = page.trail.last().map(|node| &node.id).or(device).cloned() else {
            return;
        };
        let storage = page.trail.first().map(|node| node.id.clone());
        let asked = self.phone_ask(move |token| {
            let found = phone::read(&folder, || !cancelled(token));
            Done::Level(found, storage.and_then(|storage| phone::space(&storage)))
        });
        (self.phone.page.reading, self.phone.page.failed) = (asked, !asked);
        if new_win::native::tasks::held(win.handle) {
            self.settle(win, READING, |f, _| f.phone.page.reading);
        }
        self.sync(win);
        self.layout(win);
    }

    pub(super) fn phone_ready(&mut self, win: &Window, token: &Token, done: Done) {
        // An answer about a folder that was left.
        if !Arc::ptr_eq(&self.phone.page.token, token) || cancelled(token) {
            return;
        }
        match done {
            Done::Level(found, space) => return self.phone_level(win, found, space),
            Done::Picture(n, picture) => {
                let page = &mut self.phone.page;
                let picture = picture.and_then(|p| Surface::from_image(&p)).map(Rc::new);
                let come = picture.is_some();
                page.pictures.borrow_mut().insert(n, picture);
                if come && let Some(row) = page.table.view.iter().position(|&at| at == n) {
                    gallery::repaint(win.child(PHONE), row);
                }
            }
            Done::Count(n, count) => {
                self.phone.page.counts.insert(n, count);
                if let Some(at) = self.phone.page.cards().iter().position(|&at| at == n) {
                    self.draw_phone_card(win, at);
                }
            }
        }
        self.phone.page.busy = false;
        self.phone_next(win);
    }

    fn phone_level(
        &mut self,
        win: &Window,
        found: windows::core::Result<Option<Vec<Node>>>,
        space: Option<(u64, u64)>,
    ) {
        let typing = matches!(win.focused(), PHONE_FIND | ADDRESS);
        win.turn_page();
        let page = &mut self.phone.page;
        page.reading = false;
        page.failed = found.is_err();
        page.space = space;
        page.all = Rc::new(Level::new(found.ok().flatten().unwrap_or_default()));
        page.pictures = Pictures::default();
        page.counts.clear();
        page.card = 0;
        if page.trail.is_empty() {
            let only = match &page.all.nodes[..] {
                [one] if one.folder => Some(one.clone()),
                _ => None,
            };
            page.single = only.is_some();
            if let Some(storage) = only {
                page.trail.push(storage);
                page.all = Rc::default();
                self.phone_rows(win);
                return self.phone_read(win);
            }
        }
        self.phone_rows(win);
        if let Some(id) = self.phone.page.kept.take() {
            let page = &mut self.phone.page;
            let at = |all: &[usize]| all.iter().position(|&n| page.all.nodes[n].id == id);
            let card = at(page.cards());
            if let Some(row) = at(&page.table.view) {
                win.rows(PHONE, page.table.clone(), Some(row), true);
            }
            page.card = card.unwrap_or(0);
        }
        self.sync(win);
        self.layout(win);
        if !typing {
            win.focus(self.phone_focus());
        }
    }

    /// Finds what the filter lets through and shows it.
    fn phone_rows(&mut self, win: &Window) {
        let a = self.area(win);
        let page = &mut self.phone.page;
        let query = win.value(PHONE_FIND);
        let sorted = |column, descending| {
            let sort = Sort { column, descending };
            page.all
                .listing
                .view_with_sizes(&query, true, sort, |_| None)
        };
        let folder = |n: &usize| page.all.nodes[*n].folder;
        let folders = sorted(Column::Name, false).into_iter().filter(folder);
        // The last photos are the ones that people look for.
        let files = sorted(Column::Modified, true)
            .into_iter()
            .filter(|n| !folder(n));
        let (folders, files): (Vec<_>, Vec<_>) = (folders.collect(), files.collect());
        page.cards = plan(a, folders.len(), files.len()).cards;
        let before = if page.cards { &[][..] } else { &folders };
        let table = Rc::new(Table {
            all: page.all.clone(),
            view: before.iter().chain(&files).copied().collect(),
            pictures: page.pictures.clone(),
            uk: win.uk(),
        });
        (page.folders, page.files) = (folders, files);
        page.card = page.card.min(page.cards().len().saturating_sub(1));
        page.table = table.clone();
        let first = (table.len() > 0).then_some(0);
        let selection = Selection {
            rows: Vec::new(),
            focus: first,
            mark: first,
        };
        controls::table(win.child(PHONE), PHONE, table, &selection, false);
    }

    pub(super) fn phone_filter(&mut self, win: &Window) {
        self.phone_rows(win);
        self.layout(win);
    }

    /// Asks for the next picture or number that can be seen.
    pub(super) fn phone_next(&mut self, win: &Window) {
        let list = win.child(PHONE);
        let page = &self.phone.page;
        if !self.phone_shown() || page.busy || page.reading || page.away || win.minimized() {
            return;
        }
        let mut wanted = None;
        if let Some(grid) = gallery::grid(list).filter(|_| win.placed(PHONE).is_some()) {
            let view = &page.table.view;
            let shown = grid.viewport(list, view.len());
            // Thousands of photos are not kept, only the ones close by.
            let near = grid.capacity(list);
            let from = shown.start.saturating_sub(near);
            let to = (shown.end + near).min(view.len());
            let near: HashSet<_> = view[from..to].iter().collect();
            let mut pictures = page.pictures.borrow_mut();
            pictures.retain(|n, _| near.contains(n));
            let next = view[shown]
                .iter()
                .find(|n| !page.all.nodes[**n].folder && !pictures.contains_key(n));
            wanted = next.map(|&n| (n, Some(grid.edge())));
        }
        let uncounted = |n: &&usize| !page.counts.contains_key(n);
        let counted = page.cards().iter().find(uncounted);
        let Some((n, edge)) = wanted.or(counted.map(|&n| (n, None))) else {
            return;
        };
        let id = page.all.nodes[n].id.clone();
        self.phone.page.busy = self.phone_ask(move |token| match edge {
            Some(edge) => Done::Picture(n, phone::picture(&id, edge)),
            None => {
                let count = phone::count(&id, || !cancelled(token));
                Done::Count(n, count.ok().flatten())
            }
        });
    }

    pub(super) fn phone_focus(&self) -> u16 {
        let page = &self.phone.page;
        if !page.cards().is_empty() {
            PHONE_CARD + page.card as u16
        } else if page.table.len() > 0 {
            PHONE
        } else {
            PHONE_UP
        }
    }

    fn phone_enter(&mut self, win: &Window, n: usize) {
        let Some(node) = self.phone.page.all.nodes.get(n).cloned() else {
            return;
        };
        if !node.folder {
            let text = win.tr(
                "Copy the file to open it",
                "Щоб відкрити файл, спершу скопіюйте його",
            );
            self.phone.page.message = text.into();
            return self.phone_detail(win);
        }
        self.phone.page.trail.push(node);
        self.phone_go(win);
    }

    /// Another folder: the old one goes away with its filter.
    fn phone_go(&mut self, win: &Window) {
        win.turn_page();
        win.text(PHONE_FIND, "");
        self.phone.page.all = Rc::default();
        self.phone_rows(win);
        self.phone_read(win);
        if self.phone.page.reading {
            win.focus(self.phone_focus());
        }
    }

    /// One folder up, and from the phone back to the folder of the pane.
    pub(super) fn phone_up(&mut self, win: &Window) {
        let page = &mut self.phone.page;
        let first = page.single && page.trail.len() == 1;
        match page.trail.pop().filter(|_| !first) {
            Some(node) => {
                self.phone.page.kept = Some(node.id);
                self.phone_go(win);
            }
            None => self.leave_page(win),
        }
    }

    /// A folder of the address, or a path that was typed there.
    pub(super) fn phone_crumb(&mut self, win: &Window, path: PathBuf) {
        if path.is_absolute() {
            self.end_preview(win);
            if self.pane().location.folder() != Some(&*path) {
                self.read(win, path, Move::Open);
            }
            return win.focus(self.content_focus());
        }
        let deep = path.components().count().saturating_sub(1);
        // The name of the phone leads to its only storage.
        let deep = deep.max(usize::from(self.phone.page.single));
        if deep < self.phone.page.trail.len() {
            self.phone.page.kept = Some(self.phone.page.trail[deep].id.clone());
            self.phone.page.trail.truncate(deep);
            self.phone_go(win);
        }
    }

    pub(super) fn phone_action(&mut self, win: &Window, id: u16) {
        if !self.phone_shown() {
            return;
        }
        match id {
            PHONE_UP => self.phone_up(win),
            PHONE_REFRESH => {
                let page = &mut self.phone.page;
                if page.single && page.trail.len() == 1 {
                    // The only storage was opened by itself. Another one can
                    // have come, so the phone is read again from its start.
                    page.trail.clear();
                    page.all = Rc::default();
                    win.turn_page();
                    self.phone_rows(win);
                }
                self.phone_read(win);
                self.read_phones();
                if win.focused() == 0 {
                    win.focus(self.phone_focus());
                }
            }
            PHONE_COPY => self.phone_copy(win, self.phone_chosen(win)),
            PHONE_CARD..PHONE_END => {
                let at = usize::from(id - PHONE_CARD);
                if let Some(&n) = self.phone.page.cards().get(at) {
                    self.phone_enter(win, n);
                }
            }
            _ => {}
        }
    }

    pub(super) fn phone_open(&mut self, win: &Window, row: usize) {
        if let Some(&n) = self.phone.page.table.view.get(row) {
            self.phone_enter(win, n);
        }
    }

    pub(super) fn phone_selection(&mut self, win: &Window) {
        controls::finish_selection(win.child(PHONE));
        self.phone.page.message.clear();
        self.phone_detail(win);
    }

    /// What is selected, or everything that is shown.
    fn phone_chosen(&self, win: &Window) -> Vec<Node> {
        let page = &self.phone.page;
        let rows = Selection::read(win.child(PHONE)).rows;
        let chosen: Vec<_> = rows
            .iter()
            .filter_map(|&row| page.table.view.get(row))
            .collect();
        let node = |&n: &usize| page.all.nodes[n].clone();
        if chosen.is_empty() {
            page.folders.iter().chain(&page.files).map(node).collect()
        } else {
            chosen.into_iter().map(node).collect()
        }
    }

    fn phone_copy(&mut self, win: &Window, nodes: Vec<Node>) {
        let Some(folder) = shell::standard(Standard::Pictures) else {
            return;
        };
        if nodes.is_empty() || self.phone.page.reading || self.phone.page.trail.is_empty() {
            return;
        }
        let mut about = items(win, nodes.len());
        // The device does not tell how much is in a folder.
        if let Some(size) = nodes.iter().map(|node| node.size).sum::<Option<u64>>() {
            about += &format!("   ·   {}", bytes(size, win.uk()));
        }
        let question = extract::Question {
            title: win.tr("Copy from the phone", "Копіювати з телефона"),
            folder: Some(&folder),
            phone: true,
            locked: false,
            failure: "",
            about: &|folder| with_space(win, about.clone(), folder),
        };
        win.finish_page();
        match extract::show(win.handle, win.uk(), &question) {
            Ok(Some(answer)) => self.phone_fetch(win, nodes, answer.folder),
            Ok(None) => {}
            Err(error) => win.error(&error.message()),
        }
    }

    fn phone_fetch(&mut self, win: &Window, nodes: Vec<Node>, folder: PathBuf) {
        let from = PathBuf::from(self.phone_address());
        if let Some(phone) = &self.phone.page.phone {
            self.start_fetching(win, phone.id.clone(), from, nodes, folder);
            self.phone_detail(win);
        }
    }

    /// The free space, when the page has no room for a line about it.
    pub(super) fn phone_status(&self, win: &Window) -> Option<(Text, String, i32)> {
        let page = &self.phone.page;
        let space = page.space.filter(|_| self.phone_shown() && !page.away)?;
        let told = win.placed(PHONE_SPACE).is_some();
        (!told).then(|| (Text::StatusDevice, room(win, space), 230))
    }

    pub(super) fn phone_detail(&self, win: &Window) {
        if !self.phone_shown() {
            return;
        }
        let page = &self.phone.page;
        let selected = Selection::read(win.child(PHONE)).rows.len();
        let total = page.folders.len() + page.files.len();
        win.enable(PHONE_REFRESH, !page.reading);
        win.enable(PHONE_COPY, !page.reading && total > 0);
        let count = |n: usize, en, uk| {
            let noun = win.noun(n as u64, en, uk);
            (n > 0).then(|| format!("{n} {noun}"))
        };
        let status = if page.reading {
            win.tr("Reading the phone…", "Читаю телефон…").into()
        } else if page.away {
            win.tr("The phone is disconnected", "Телефон від’єднано")
                .into()
        } else if !page.message.is_empty() {
            page.message.clone()
        } else {
            let folders = count(
                page.folders.len(),
                ["folder", "folders"],
                ["папка", "папки", "папок"],
            );
            let files = count(
                page.files.len(),
                ["file", "files"],
                ["файл", "файли", "файлів"],
            );
            let chosen =
                (selected > 0).then(|| format!("{selected} {}", win.tr("selected", "вибрано")));
            let all: Vec<_> = [folders, files, chosen].into_iter().flatten().collect();
            all.join(PARTS)
        };
        if win.value(STATUS) != status {
            win.text(STATUS, &status);
        }
    }

    fn draw_phone_card(&self, win: &Window, at: usize) {
        let page = &self.phone.page;
        let Some(&n) = page.cards().get(at) else {
            return;
        };
        let id = PHONE_CARD + at as u16;
        let name = &page.all.nodes[n].name;
        let count = page.counts.get(&n).copied().flatten();
        let count = count.map_or(String::new(), |count| items(win, count));
        let button = Button {
            label: name.clone(),
            glyph: count.clone(),
            frame: Some(Face::StoreCard),
            ..Default::default()
        };
        let spoken = if count.is_empty() {
            name.clone()
        } else {
            format!("{name}, {count}")
        };
        win.draw_button(id, &spoken, button);
    }

    pub(super) fn phone_layout(&mut self, win: &Window, a: Area) {
        Self::hide_browsing(win);
        let page = &self.phone.page;
        let shape = plan(a, page.folders.len(), page.files.len());
        if shape.cards != page.cards {
            self.phone_rows(win);
        }
        self.phone.page.columns = shape.columns;
        let page = &self.phone.page;
        let bar = [PHONE_UP, PHONE_REFRESH, PHONE_FIND];
        self.page_bar(win, a, bar, "\u{e8ea}");
        let cue = format!(
            "{} {}{PARTS}Ctrl F",
            win.tr("Search", "Пошук:"),
            page.name()
        );
        controls::cue(win.child(PHONE_FIND), &cue);

        let (x, right) = (a.x + size::PAGE, a.x + a.width - size::PAGE);
        // Letters stand a little to the right of a frame.
        let words = x + 1;
        let phone = page.phone.as_ref();
        if shape.head > 0 {
            win.place(PHONE_MARK, a.x + 20, 155, 39, 39);
            win.text(PHONE_NAME, phone.map_or("", |phone| &phone.name));
            let usb = phone.is_some_and(|phone| phone.usb).then_some("USB");
            let storage = page.trail.first().map(|node| node.name.as_str());
            let about: Vec<_> = usb.into_iter().chain(storage).collect();
            win.text(PHONE_ABOUT, &about.join("     /     "));
            let space = page.space.filter(|_| a.width >= 700 && !page.away);
            let bar = space.map_or(0, |_| 426.min(a.width / 3));
            let left = a.x + 72;
            let width = right - left - bar - 24;
            win.place(PHONE_NAME, left, 143, width, 28);
            win.place(PHONE_ABOUT, left, 177, width, 20);
            if let Some((free, whole)) = space {
                let share = (whole - free) as u128 * 1000 / u128::from(whole.max(1));
                win.lettering(PHONE_SPACE, Text::Capacity(share as u16));
                win.text(PHONE_SPACE, &room(win, (free, whole)));
                win.place(PHONE_SPACE, right - bar, 168, bar, 38);
            } else {
                win.hide(PHONE_SPACE);
            }
            win.rule([x, 235, right - x, 1]);
        } else {
            for id in PHONE_MARK..=PHONE_SPACE {
                win.hide(id);
            }
        }

        // The button ends as far above the cards as they are from each other.
        let y = shape.top - GAP - size::BUTTON;
        let some = !page.folders.is_empty() || !page.files.is_empty();
        let mut end = right;
        // Nobody wants a whole storage by accident.
        if some && page.trail.len() > usize::from(page.single) {
            let name = win.tr("Copy to Pictures", "Копіювати до зображень");
            let width = controls::command_width(name, true);
            win.tool(PHONE_COPY, Face::Tool, "\u{e8c8}", name, true);
            win.place(PHONE_COPY, right - width, y, width, size::BUTTON);
            end -= width + 16;
        } else {
            win.hide(PHONE_COPY);
        }
        if some || page.trail.len() > 1 {
            let title = match page.trail.len() {
                0 => win.tr("Storage", "Сховища"),
                // The name of the storage stands right above.
                1 if shape.head > 0 && shape.cards => win.tr("Folders", "Папки"),
                _ => page.name(),
            };
            win.text(PHONE_TITLE, title);
            win.place(PHONE_TITLE, words, y + 2, end - words, 26);
        } else {
            win.hide(PHONE_TITLE);
        }

        // The last card in a line ends where the button above it does.
        let left_of = |n: i32| x + n * (right - x + GAP) / shape.columns as i32;
        for at in 0..CARDS {
            let id = PHONE_CARD + at as u16;
            if at >= page.cards().len() {
                win.hide(id);
                continue;
            }
            self.draw_phone_card(win, at);
            win.set_tab_stop(id, at == page.card);
            let (line, column) = ((at / shape.columns) as i32, (at % shape.columns) as i32);
            win.place(
                id,
                left_of(column),
                shape.top + line * (CARD_HEIGHT + GAP),
                left_of(column + 1) - GAP - left_of(column),
                CARD_HEIGHT,
            );
        }
        if page.table.len() == 0 {
            win.hide(PHONE);
            win.hide(PHONE_FILES);
        } else {
            if shape.cards {
                win.text(PHONE_FILES, win.tr("Files", "Файли"));
                win.place(PHONE_FILES, words, shape.files - 35, right - words, 24);
            } else {
                win.hide(PHONE_FILES);
            }
            // The grid keeps free space around its tiles.
            let above = 8;
            let (top, width) = (shape.files - above, a.width + 4);
            let height = a.h - 46 - top;
            let list = win.child(PHONE);
            let first = win.first_row(PHONE);
            let room = [width + 3, height, above];
            gallery::configure(list, PHONE, Some(TILE), room, win.dpi());
            let left = gallery::BESIDE;
            // The line around the work area stays free.
            win.place(PHONE, a.x - 4 + left, top, width - left - 1, height);
            win.restore_first_row(PHONE, first.min(page.table.len() - 1));
        }
        self.phone_next(win);
    }

    pub(super) fn phone_empty(&self, win: &Window, a: Area) {
        let page = &self.phone.page;
        if !page.folders.is_empty() || !page.files.is_empty() {
            return;
        }
        let refresh = win.tr("Then press F5.", "Потім натисніть F5.");
        let unlock = win.tr(
            "Unlock the phone and allow access to its files.",
            "Розблокуйте телефон і дозвольте доступ до файлів.",
        );
        let unlock = format!("{unlock} {refresh}");
        let (mark, title, note) = if page.reading {
            let title = win.tr("Reading the phone…", "Читаю телефон…");
            ("\u{e8ea}", title, "")
        } else if page.away {
            let title = win.tr("The phone is disconnected", "Телефон від’єднано");
            let note = win.tr(
                "Connect it again to see its files",
                "Підключіть його знову, щоб побачити файли",
            );
            ("\u{e8cd}", title, note)
        } else if !page.all.nodes.is_empty() {
            let title = win.tr("No matches", "Збігів немає");
            let note = win.tr(
                "Press Esc to clear the search",
                "Натисніть Esc, щоб очистити пошук",
            );
            ("\u{f002}", title, note)
        } else if page.locked() {
            let title = win.tr("The phone shows no files", "Телефон не показує файлів");
            ("\u{e1f6}", title, &*unlock)
        } else {
            let title = win.tr("This folder is empty", "Папка порожня");
            ("\u{e838}", title, "")
        };
        let start = plan(a, 0, 0).top;
        let area = [a.x, start, a.width, a.h - 46 - start];
        empty::notice(win, area, mark, [title, note], false);
    }

    pub(super) fn phone_menu(&mut self, win: &Window, id: u16, pt: Option<POINT>) -> Result<()> {
        let page = &self.phone.page;
        let row = match pt {
            _ if id != PHONE => None,
            Some(pt) => win.row_at(PHONE, pt),
            None => Selection::context_row(win.child(PHONE)),
        };
        let one = if id == PHONE {
            row.and_then(|row| page.table.view.get(row))
        } else {
            page.cards().get(usize::from(id - PHONE_CARD))
        };
        let Some(&n) = one else {
            return Ok(());
        };
        let node = page.all.nodes[n].clone();
        let chosen = Selection::read(win.child(PHONE)).rows;
        let nodes = match row {
            Some(row) if chosen.contains(&row) => self.phone_chosen(win),
            _ => vec![node.clone()],
        };
        let mut menu = Menu::default();
        if node.folder && nodes.len() == 1 {
            menu.action(OPEN_ITEM, win.tr("Open\tEnter", "Відкрити\tEnter"))
                .mark("\u{e8b7}");
        }
        if !page.trail.is_empty() {
            let name = win.tr("Copy to Pictures…", "Копіювати до зображень…");
            menu.action(PHONE_COPY, name).mark("\u{e8c8}");
        }
        let token = page.token.clone();
        let choice = match pt.or_else(|| win.row_anchor(PHONE, row).filter(|_| id == PHONE)) {
            Some(at) => menu.at(win, at)?,
            None => menu.show(win, id)?,
        };
        // Another folder can be on screen by now.
        if !Arc::ptr_eq(&token, &self.phone.page.token) {
            return Ok(());
        }
        match choice {
            OPEN_ITEM => self.phone_enter(win, n),
            PHONE_COPY => self.phone_copy(win, nodes),
            _ => {}
        }
        Ok(())
    }

    fn focus_phone_card(&mut self, win: &Window, card: usize) {
        for (at, on) in [(self.phone.page.card, false), (card, true)] {
            win.set_tab_stop(PHONE_CARD + at as u16, on);
        }
        self.phone.page.card = card;
        win.focus(PHONE_CARD + card as u16);
    }

    fn phone_card_key(&mut self, win: &Window, key: VIRTUAL_KEY, at: usize) -> bool {
        let (count, columns) = (self.phone.page.cards().len(), self.phone.page.columns);
        let next = match key {
            VK_HOME => 0,
            VK_END => count - 1,
            VK_LEFT => at.saturating_sub(1),
            VK_RIGHT => at + 1,
            VK_UP if at >= columns => at - columns,
            VK_UP => at,
            VK_DOWN if at / columns == (count - 1) / columns => {
                if self.phone.page.table.len() > 0 {
                    win.focus(PHONE);
                }
                return true;
            }
            VK_DOWN => at + columns,
            _ => return false,
        };
        self.focus_phone_card(win, next.min(count - 1));
        true
    }

    pub(super) fn phone_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> Option<bool> {
        let Modifiers { ctrl, alt, .. } = mods;
        let card = (PHONE_CARD..PHONE_END).contains(&id);
        if card
            && mods.plain()
            && !self.phone.page.cards().is_empty()
            && self.phone_card_key(win, key, usize::from(id - PHONE_CARD))
        {
            return Some(true);
        }
        match key {
            VK_ESCAPE if id == ADDRESS => {
                self.sync(win);
                win.focus(self.phone_focus());
            }
            VK_ESCAPE if !win.value(PHONE_FIND).is_empty() => {
                win.text(PHONE_FIND, "");
                self.phone_filter(win);
                win.focus(self.phone_focus());
            }
            VK_ESCAPE => self.leave_page(win),
            VK_UP if alt => self.phone_up(win),
            VK_BACK if id == PHONE || card => self.phone_up(win),
            VK_F if ctrl => win.select_all(PHONE_FIND),
            _ if asks_address(key, mods) => win.select_all(ADDRESS),
            VK_F5 => self.phone_action(win, PHONE_REFRESH),
            VK_A if ctrl && id == PHONE => {
                Selection::select_all(win.child(PHONE));
                self.phone_selection(win);
            }
            VK_C if ctrl && !alt && id == PHONE => self.phone_action(win, PHONE_COPY),
            VK_RETURN if id == PHONE_FIND => win.focus(self.phone_focus()),
            VK_RETURN if id == ADDRESS => {
                let path = typed_path(&win.value(ADDRESS));
                if path.is_absolute() {
                    self.phone_crumb(win, path);
                } else {
                    self.sync(win);
                    win.focus(self.phone_focus());
                }
            }
            VK_RETURN if id == PHONE => {
                if let [row] = Selection::read(win.child(PHONE)).rows[..] {
                    self.phone_open(win, row);
                }
            }
            VK_SPACE | VK_BACK | VK_RETURN => return Some(false),
            VK_H if ctrl => return Some(true),
            _ => return None,
        }
        Some(true)
    }
}

// They need a folder in place of a phone, which the library has only then.
#[cfg(all(test, feature = "test-profile"))]
mod tests;
