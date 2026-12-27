mod archive;
mod bin;
mod browse;
mod carried;
mod columns;
mod commands;
mod context;
mod copies;
mod details;
mod drag;
mod drives;
mod empty;
mod filter;
mod gallery;
mod group;
mod handoff;
mod hint;
mod home;
#[cfg(test)]
#[path = "../../../tests/fixtures/images.rs"]
mod images;
mod inside;
mod labels;
mod middle;
mod model;
mod navigation;
mod offer;
mod open;
mod operations;
mod overlay;
mod phone;
mod preview;
mod queue;
mod reads;
mod resize;
mod same;
mod saved;
mod search;
mod share;
mod sidebar;
mod sizes;
mod start_pins;
mod tabs;
mod transfer;
mod view;
mod watch;

pub(super) use self::handoff::receive_tab;
use self::model::*;
use self::preview::Preview;
pub(super) use self::sidebar::indent;
pub(super) use self::transfer::{Dropped, Over};
use super::{
    Mailbox,
    controls::{Rows, Selection},
    launch,
    window::{Event, Modifiers, Screen, Window, held},
};
use new_win::{
    files::{Column, KindFilter, Listing, Move, Page as CollectionPage, Sort, looks},
    native::{local, shell, tasks::Surface},
    start::paths::Item,
};
use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use windows::{
    Win32::UI::Input::KeyboardAndMouse::*,
    core::{Error, Result},
};

const BACK: u16 = 1;
const NEXT: u16 = 2;
const UP: u16 = 3;
const ADDRESS: u16 = 4;
const FIND: u16 = 5;
const SPLIT: u16 = 6;
const MERGE: u16 = 7;
const DETAILS: u16 = 8;
const CHECK: u16 = 9;
const ADD_TAB: u16 = 10;
const CLOSE_TAB: u16 = 11;
const REFRESH: u16 = 12;
const PREVIEW: u16 = 13;
const STATUS: u16 = 14;
const PREVIEW_BUTTON: u16 = 15;
/// The mark of the map of a folder.
const MAP_MARK: &str = "\u{f246}";
use super::controls::picture::COMPARE_MARK;
const PREV_TAB: u16 = 16;
const NEXT_TAB: u16 = 17;
const MEASURE: u16 = 18;
const STOP_MEASURE: u16 = 19;
const LIST: u16 = 20;
const LABEL: u16 = 24;
const INFO: u16 = 28;
const TAB: u16 = 34;
const TAB_SLOTS: usize = 6;
const TAB_END: u16 = TAB + TAB_SLOTS as u16;
const TAB_X: u16 = TAB_END;
const TAB_X_END: u16 = TAB_X + TAB_SLOTS as u16;
const MORE: u16 = 47;
const PANE: u16 = 48;
const SORT: u16 = 49;
const PLACE: u16 = 50;
const HOME: u16 = PLACE;
const LOCATION: u16 = HOME + 1;
const PLACE_END: u16 = LOCATION + 33;
const PLACE_MENU: u16 = PLACE_END;
const PATH_MENU: u16 = PLACE_MENU + 1;
const ZOOM: u16 = PATH_MENU + 1;
const PROPERTIES: u16 = ZOOM + 1;
const OPEN_PANE: u16 = PROPERTIES + 1;
const OPEN_TAB: u16 = OPEN_PANE + 1;
const OPEN_WINDOW: u16 = OPEN_TAB + 1;
const OPEN_ITEM: u16 = OPEN_WINDOW + 1;
const HIDDEN: u16 = OPEN_ITEM + 1;
/// Only in menus.
const SIZES: u16 = 19_999;
const WIDTHS: u16 = 19_998;
const FIT_WIDTHS: u16 = 19_997;
const COMPARE: u16 = 19_996;
const SYSTEM: u16 = 19_989;
const ELEVATED: u16 = 19_988;
/// The number of a column is added.
const SHOW_COLUMN: u16 = 19_964;
const SHOW_COLUMN_END: u16 = SHOW_COLUMN + COLUMNS.len() as u16;
const PREVIEW_PREV: u16 = HIDDEN + 1;
const PREVIEW_NEXT: u16 = PREVIEW_PREV + 1;
const PREVIEW_NAME: u16 = PREVIEW_NEXT + 1;
const PINNED: u16 = PREVIEW_NAME + 1;
const FAVORITES: u16 = PINNED + 1;
const SAVED: u16 = FAVORITES + 1;
const SAVED_FIND: u16 = SAVED + 1;
const SAVED_REFRESH: u16 = SAVED_FIND + 1;
const SAVED_UP: u16 = SAVED_REFRESH + 1;
const SAVED_DOWN: u16 = SAVED_UP + 1;
const SAVED_REMOVE: u16 = SAVED_DOWN + 1;
const SAVED_OPEN: u16 = SAVED_REMOVE + 1;
const SAVED_CHECK: u16 = SAVED_OPEN + 1;
const SAVE_FOLDER: u16 = SAVED_CHECK + 1;
const SAVE_ITEM: u16 = SAVE_FOLDER + 1;
const SAVE_CURRENT: u16 = SAVE_ITEM + 1;
/// The same places of a menu when the item is in the list already.
const DROP_FOLDER: u16 = 19_970;
const DROP_ITEM: u16 = DROP_FOLDER + 1;
const DROP_CURRENT: u16 = DROP_ITEM + 1;
const DIVIDER: u16 = SAVE_CURRENT + 1;
const DIVIDER_END: u16 = DIVIDER + 3;
const HOME_ADD: u16 = DIVIDER_END;
const PAGE_EDIT: u16 = HOME_ADD + 1;
const PAGE_TITLE: u16 = PAGE_EDIT + 1;
const PAGE_FOLDERS: u16 = PAGE_TITLE + 1;
const PAGE_SECONDARY: u16 = PAGE_FOLDERS + 1;
const PAGE_RECENT: u16 = PAGE_SECONDARY + 1;
const PAGE_NUMBER: u16 = PAGE_RECENT + 1;
/// The last of the words on a page. The buttons follow.
const PAGE_LABELS: u16 = PAGE_NUMBER;
const PAGE_PREV: u16 = PAGE_LABELS + 1;
const PAGE_NEXT: u16 = PAGE_PREV + 1;
const PAGE_QUEUE: u16 = PAGE_NEXT + 1;
const CARD: u16 = PAGE_QUEUE + 1;
const CARD_COUNT: usize = 36;
const CARD_END: u16 = CARD + CARD_COUNT as u16;
const EMPTY_TITLE: u16 = CARD_END;
const EMPTY_NOTE: u16 = EMPTY_TITLE + 1;
/// In the order of the Tab key: this one stands before the next.
const EMPTY_SEARCH: u16 = EMPTY_NOTE + 1;
const EMPTY_CLEAR: u16 = EMPTY_SEARCH + 1;
const EMPTY_HIDDEN: u16 = EMPTY_CLEAR + 1;
const EMPTY_ADDRESS: u16 = EMPTY_HIDDEN + 1;
const EMPTY_PICK: u16 = EMPTY_ADDRESS + 1;
const EMPTY_RETRY: u16 = EMPTY_PICK + 1;
const TYPE_FILTER: u16 = EMPTY_RETRY + 1;
const GALLERY: u16 = TYPE_FILTER + 1;
const DETAIL_BACKING: u16 = GALLERY + 1;
const DETAIL_CLOSE: u16 = DETAIL_BACKING + 1;
const DETAIL_THUMB: u16 = DETAIL_CLOSE + 1;
const DETAIL_UP: u16 = DETAIL_THUMB + 1;
const DETAIL_DOWN: u16 = DETAIL_UP + 1;
const DETAIL_RETRY: u16 = DETAIL_DOWN + 1;
const DETAIL_VIEW: u16 = DETAIL_RETRY + 1;
const DETAIL_ALL: u16 = DETAIL_VIEW + 1;
/// The kinds of files in the open folder, and its largest files.
const DETAIL_PART: u16 = DETAIL_ALL + 1;
const DETAIL_LARGE: u16 = DETAIL_PART + details::PARTS as u16;
const DETAIL_LABEL: u16 = DETAIL_LARGE + details::LARGEST as u16;
const DETAIL_STATE: u16 = DETAIL_LABEL + 1;
const DETAIL_TITLE: u16 = DETAIL_STATE + 1;
const DETAIL_RULE: u16 = DETAIL_TITLE + 1;
const DETAIL_LINE: u16 = DETAIL_RULE + 1;
/// The headings of the kinds, of the largest files and of a chosen folder.
const DETAIL_PARTS: u16 = DETAIL_LINE + 1;
const DETAIL_LARGEST: u16 = DETAIL_PARTS + 1;
const DETAIL_INSIDE: u16 = DETAIL_LARGEST + 1;
const DETAIL_COUNTS: u16 = DETAIL_INSIDE + 1;
/// The first rows of a chosen folder, and how many are left.
const DETAIL_ROW: u16 = DETAIL_COUNTS + 1;
const DETAIL_MORE: u16 = DETAIL_ROW + preview::FIRST as u16;
/// The first lines of a text.
const DETAIL_TEXT: u16 = DETAIL_MORE + 1;
const DETAIL_PATH: u16 = DETAIL_TEXT + 1;
const DETAIL_CREATED: u16 = DETAIL_PATH + 1;
const DETAIL_PIXELS: u16 = DETAIL_CREATED + 1;
const DETAIL_PROFILE: u16 = DETAIL_PIXELS + 1;
const DETAIL_DEPTH: u16 = DETAIL_PROFILE + 1;
const DETAIL_DENSITY: u16 = DETAIL_DEPTH + 1;
const DETAIL_TAGS: u16 = DETAIL_DENSITY + 1;
const DETAIL_APP: u16 = DETAIL_TAGS + 3;
const DETAIL_KEY: u16 = DETAIL_APP + 1;
const PICTURE: u16 = DETAIL_KEY + 14;
const PIC_MINUS: u16 = PICTURE + 1;
const PIC_FIT: u16 = PIC_MINUS + 1;
const PIC_PLUS: u16 = PIC_FIT + 1;
const PIC_DETAILS: u16 = PIC_PLUS + 1;
const PIC_OPEN: u16 = PIC_DETAILS + 1;
/// The commands at the side, in their order there.
const PIC_WITH: u16 = PIC_OPEN + 1;
const PIC_USAGE: u16 = PIC_WITH + 1;
const PIC_COPY: u16 = PIC_USAGE + 1;
const PIC_ROUTE: u16 = PIC_COPY + 1;
const PIC_BIN: u16 = PIC_ROUTE + 1;
/// The look at one of two files that are compared.
const PIC_ONE: u16 = PIC_BIN + 1;
const PIC_OTHER: u16 = PIC_ONE + 1;
/// The strongest colours of an image.
const PIC_COLOR: u16 = PIC_OTHER + 1;
const PIC_COLOR_END: u16 = PIC_COLOR + 5;
/// The tools under an image, and the only one under a page.
const PIC_LEFT: u16 = PIC_COLOR_END;
const PIC_RIGHT: u16 = PIC_LEFT + 1;
const PIC_GRAB: u16 = PIC_RIGHT + 1;
/// The tools under a text: the choice of its encoding is one of them.
const PIC_SOURCE: u16 = PIC_GRAB + 1;
const PIC_BEFORE: u16 = PIC_SOURCE + 1;
const PIC_AFTER: u16 = PIC_BEFORE + 1;
const PIC_CODE: u16 = PIC_AFTER + 1;
/// The field that looks for words, and the one with the number of the page.
const PIC_FIND: u16 = PIC_CODE + 1;
const PIC_PAGE: u16 = PIC_FIND + 1;
/// The buttons of a sound or a video, in the order of the Tab key.
const PIC_TRACK: u16 = PIC_PAGE + 1;
const PIC_BACK: u16 = PIC_TRACK + 1;
const PIC_PLAY: u16 = PIC_BACK + 1;
const PIC_AHEAD: u16 = PIC_PLAY + 1;
const PIC_SPEED: u16 = PIC_AHEAD + 1;
const PIC_SHOT: u16 = PIC_SPEED + 1;
const PIC_SOUND: u16 = PIC_SHOT + 1;
const PIC_FULL: u16 = PIC_SOUND + 1;
const PIC_END: u16 = PIC_FULL + 1;
const VIEW_LIST: u16 = PIC_END;
const FREE: u16 = VIEW_LIST + 1;
/// Visible folders of the sidebar tree.
const NODE: u16 = FREE + 1;
const NODE_END: u16 = NODE + 64;
const BIN: u16 = NODE_END;
const BIN_FIND: u16 = BIN + 1;
const BIN_NAV: u16 = BIN_FIND + 1;
const BIN_REFRESH: u16 = BIN_NAV + 1;
const BIN_RESTORE: u16 = BIN_REFRESH + 1;
const BIN_ERASE: u16 = BIN_RESTORE + 1;
const BIN_ALL: u16 = BIN_ERASE + 1;
const BIN_EMPTY: u16 = BIN_ALL + 1;
const BIN_SHOW: u16 = BIN_EMPTY + 1;
/// Rows of the sidebar that show one label.
const LABELED: u16 = BIN_SHOW + 1;
const LABELED_END: u16 = LABELED + 4;
const COLOR: u16 = LABELED_END;
const SHARE: u16 = COLOR + 1;
const GROUP: u16 = SHARE + 1;
const GROUP_END: u16 = GROUP + 3;
const QUEUE_NAV: u16 = GROUP_END;
const QUEUE_CLEAR: u16 = QUEUE_NAV + 1;
/// Captions of the parts of the list.
const QUEUE_PART: u16 = QUEUE_CLEAR + 1;
/// Every visible transfer has a card or a row and up to three buttons over it.
const QUEUE_CHECK: u16 = QUEUE_PART + 3;
const QUEUE_MAIN: u16 = QUEUE_CHECK + QUEUE_SLOTS as u16;
const QUEUE_STOP: u16 = QUEUE_MAIN + QUEUE_SLOTS as u16;
const QUEUE_ITEM: u16 = QUEUE_STOP + QUEUE_SLOTS as u16;
const QUEUE_END: u16 = QUEUE_ITEM + QUEUE_SLOTS as u16;
const SETTINGS: u16 = QUEUE_END;
/// The page with the contents of an archive.
const ARC: u16 = SETTINGS + 1;
const ARC_FIND: u16 = ARC + 1;
const ARC_UP: u16 = ARC_FIND + 1;
const ARC_REFRESH: u16 = ARC_UP + 1;
const ARC_ALL: u16 = ARC_REFRESH + 1;
const ARC_SOME: u16 = ARC_ALL + 1;
const ARC_CHECK: u16 = ARC_SOME + 1;
const ARC_ENTER: u16 = ARC_CHECK + 1;
const ARC_LOCK: u16 = ARC_ENTER + 1;
const ARC_NOTE: u16 = ARC_LOCK + 1;
const OFFER: u16 = ARC_NOTE + 1;
const OFFER_UNDO: u16 = OFFER + 1;
/// Several folders are measured one after another.
const TASK: u16 = OFFER_UNDO + 1;
const TASK_NOTE: u16 = TASK + 1;
const TASK_STOP: u16 = TASK_NOTE + 1;
/// The search and the menu inside the address of every pane.
const PANE_FIND: u16 = TASK_STOP + 1;
const PANE_MORE: u16 = PANE_FIND + 4;
const PANE_TOOLS_END: u16 = PANE_MORE + 4;
const FIND_CLEAR: u16 = PANE_TOOLS_END;
const EMPTY_CREATE: u16 = FIND_CLEAR + 1;
const SMALLER: u16 = EMPTY_CREATE + 1;
const TILE_SIZE: u16 = SMALLER + 1;
const LARGER: u16 = TILE_SIZE + 1;
/// The page with the files of a phone.
const PHONE: u16 = LARGER + 1;
const PHONE_FIND: u16 = PHONE + 1;
const PHONE_UP: u16 = PHONE_FIND + 1;
const PHONE_REFRESH: u16 = PHONE_UP + 1;
const PHONE_COPY: u16 = PHONE_REFRESH + 1;
const PHONE_MARK: u16 = PHONE_COPY + 1;
const PHONE_NAME: u16 = PHONE_MARK + 1;
const PHONE_ABOUT: u16 = PHONE_NAME + 1;
const PHONE_SPACE: u16 = PHONE_ABOUT + 1;
const PHONE_TITLE: u16 = PHONE_SPACE + 1;
const PHONE_FILES: u16 = PHONE_TITLE + 1;
const PHONE_CARD: u16 = PHONE_FILES + 1;
const PHONE_END: u16 = PHONE_CARD + phone::CARDS as u16;
/// The phones in the sidebar.
const PHONE_NAV: u16 = PHONE_END;
const PHONE_NAV_END: u16 = PHONE_NAV + 4;
/// It stands beside EMPTY_SEARCH.
const EMPTY_INSIDE: u16 = PHONE_NAV_END;
/// Commands of the card with the facts of a file.
const CARD_SUM: u16 = EMPTY_INSIDE + 1;
const CARD_TRUST: u16 = CARD_SUM + 1;
const QUEUE_SLOTS: usize = 16;
const NEEDS_REFRESH: (&str, &str) = (
    "Item changed or unavailable. Refresh with F5.",
    "Об’єкт змінився або недоступний. Оновіть список клавішею F5.",
);
const SIZE_TIMER: usize = 1;
const FILTER_TIMER: usize = 2;
const HANDOFF_TIMER: usize = 3;
const ARRIVAL_TIMER: usize = 4;
const HINT_TIMER: usize = 5;
const SAVED_SCROLL_TIMER: usize = 6;
const MARQUEE_TIMER: usize = 7;
const WATCH_TIMER: usize = 8;
const QUEUE_TIMER: usize = 9;
const ARCHIVE_TIMER: usize = 10;
const PLAY_TIMER: usize = 11;
const ABOUT_TIMER: usize = 12;
const OFFER_TIMER: usize = 13;
const READ_TIMER: usize = 14;
const CHOICE_TIMER: usize = 15;
const COPIED_TIMER: usize = 16;
const FILM_TIMER: usize = 17;
const WAIT_TIMER: usize = 18;
const MAP_TIMER: usize = 19;
const COLUMNS: [Column; 6] = [
    Column::Name,
    Column::Kind,
    Column::Size,
    Column::Modified,
    Column::Label,
    Column::Created,
];
const COLUMN_LABELS: [(&str, &str); COLUMNS.len()] = [
    ("Name", "Ім’я"),
    ("Type", "Тип"),
    ("Size", "Розмір"),
    ("Modified", "Змінено"),
    ("Label", "Мітка"),
    ("Created", "Створено"),
];

pub fn open(path: Option<PathBuf>, select: Option<OsString>) -> Result<()> {
    let path = match path {
        Some(input) => usual(&input).map_err(Error::from)?,
        None if select.is_none() => {
            let mut win = Window::new(Surface::Files)?;
            let tab = Tab::new(Pane::home(&win));
            let mut state = Files::with_tab(&mut win, tab, shell::places())?;
            state.show_tab(&win);
            state.settle(&win, OPENING, Files::expects);
            let initial = state.content_focus();
            return win.pump(&mut state, initial);
        }
        None => shell::profile()?,
    };
    open_window(path, select, None)
}

pub fn reveal(item: Item) -> Result<()> {
    if !item.is_directory() {
        return reveal_parent(item);
    }
    open_window(item.path().to_owned(), None, Some(item))
}

pub(super) fn reveal_parent(item: Item) -> Result<()> {
    let (Some(folder), Some(name)) = (item.path().parent(), item.path().file_name()) else {
        return Err(Error::from_hresult(
            windows::Win32::Foundation::E_INVALIDARG,
        ));
    };
    open_window(folder.to_owned(), Some(name.to_owned()), Some(item))
}

fn open_window(path: PathBuf, select: Option<OsString>, expected: Option<Item>) -> Result<()> {
    let mut win = Window::new(Surface::Files)?;
    let mut state = Files::new(&mut win, path, shell::places())?;
    state.sync(&win);
    state.initial_read(&win, select, expected.map(reads::Expected::Item));
    state.settle(&win, OPENING, Files::expects);
    win.pump(&mut state, LIST)
}

/// How long the first picture of a window waits for what it shows.
const OPENING: Duration = Duration::from_millis(120);
/// How long the old page stays for the next folder.
const READING: Duration = Duration::from_millis(100);
/// Less than one picture of the display lasts.
const FRAME: Duration = Duration::from_millis(12);
/// How long the old page stays for the thumbnails of the next one.
const TURNING: Duration = Duration::from_millis(60);
/// A file chosen sooner than this after the last one was shown is passed by
/// with a key held down.
const PASSING: Duration = Duration::from_millis(70);
/// How long the choice rests before a file reached that way is read.
const RESTING: u32 = 100;

type Place = (&'static str, &'static str, &'static str, PathBuf);

impl Files {
    fn new(win: &mut Window, path: PathBuf, places: Vec<Place>) -> Result<Self> {
        let pane = Pane::new(path, win.tr("Folder", "Папка"));
        Self::with_tab(win, Tab::new(pane), places)
    }

    fn with_tab(win: &mut Window, tab: Tab, places: Vec<Place>) -> Result<Self> {
        view::create(win)?;
        model::know(&places);
        win.timer(WATCH_TIMER, watch::PERIOD.as_millis() as u32);
        let mut state = Self {
            places,
            fitting: false,
            labels: labels::State::default(),
            commands: commands::State::default(),
            looks: None,
            sharing: None,
            compact_details: false,
            panel: details::Panel::default(),
            about: None,
            jobs: Mailbox::new(win.handle),
            reads: reads::Queue::default(),
            watch: watch::Watch::default(),
            operations: operations::Operations::default(),
            landing: transfer::Landing::new(win),
            beside: None,
            search_job: None,
            thumbnails: gallery::Queue::default(),
            signs: gallery::Signs::default(),
            tiles: gallery::Size::default(),
            #[cfg(test)]
            search_store: None,
            tabs: vec![tab],
            closed: Vec::new(),
            active: 0,
            newer: 0,
            tab_offset: 0,
            tab_drag: None,
            hot_tab: None,
            marquee: None,
            sizing: None,
            hint: hint::Hint::default(),
            saved: saved::State::default(),
            sidebar: sidebar::Sidebar::default(),
            bin: bin::Bin::default(),
            browse: browse::Page::default(),
            phone: phone::State::default(),
            queue: queue::Queue::default(),
            cards: home::Cards::default(),
            context_press: None,
            middle: None,
            empty_area: None,
            capacities: home::Capacities::default(),
            folders: home::Folders::default(),
            pictures: home::Pictures::default(),
            drives: drives::Drives::default(),
            handoff: None,
            arrival: None,
            details: true,
            preview: None,
            source: false,
            behind: None,
            facts: preview::View::default(),
            loudness: (1., false),
            speed: 1.,
            preview_job: None,
            scan: None,
            size_due: None,
            sizes: sizes::Auto::default(),
            pending_size: false,
            filter_pending: false,
            launching: false,
            chosen: None,
            passing: false,
        };
        state.read_names();
        state.first_links(win);
        state.check_labels();
        state.read_commands();
        state.read_sizes();
        state.find_interrupted();
        state.read_widths();
        if !cfg!(test) {
            state.looks = shell::data_dir().ok().map(looks::Store::new);
            state.watch_phones();
            state.watch_drives();
        }
        Ok(state)
    }
}

enum Reply {
    Thumbnail(Token, io::Result<local::image::Thumbnail>),
    Signs(i32, gallery::Answer),
    Search(Token, io::Result<new_win::files::tree::Tree>),
    Inside(Token, inside::News),
    Same(Token, same::News),
    Space(Token, home::Readings),
    /// What is inside a pinned folder.
    Folder(Token, home::Answer),
    CardPicture(Token, io::Result<local::image::Bitmap>),
    Free(u8, Option<u64>),
    Branch(PathBuf, io::Result<Vec<sidebar::Child>>),
    /// The folders beside this one, for the menu of the address.
    Beside(PathBuf, io::Result<Vec<String>>),
    DriveNames(std::collections::HashMap<u8, String>),
    Saved(saved::Outcome),
    /// Another window has changed the saved lists.
    Links(saved::Outcome),
    Bin(Box<bin::Answer>),
    Labels(Box<labels::Update>),
    Commands(Box<commands::Update>),
    Labelled(labels::Label, new_win::files::labels::Found),
    Share(io::Result<shell::share::Files>),
    Availability(Token, std::result::Result<(), new_win::start::paths::Issue>),
    Arrival(Token, io::Result<handoff::Delivery>),
    Prepared(Token, io::Result<handoff::Offer>),
    Directory(Token, Move, PathBuf, io::Result<Listing>),
    /// The requested path is a file, so its folder has to be read.
    TypedFile(Token, PathBuf),
    Refreshed(PathBuf, io::Result<Listing>),
    Changed(Box<operations::Finished>),
    /// Whether the file that could not be removed is still in use.
    Kept(PathBuf, io::Result<bool>),
    Archive(Box<archive::Step>),
    Phone(Token, phone::Done),
    /// Those that are connected.
    Phones(Vec<shell::phone::Phone>),
    /// One came or went.
    PhoneMoved,
    /// A disk came or went.
    DriveMoved,
    Places(Vec<Place>),
    /// Nothing when Windows has to ask for permission first.
    Transferred(u64, Option<Box<operations::Finished>>),
    Interrupted(Vec<shell::transfer::Transfer>),
    /// An interrupted transfer to this folder was removed from the list.
    Discarded(PathBuf, io::Result<()>),
    Preview(Token, io::Result<preview::Sheet>),
    Picture(Token, io::Result<(Item, local::image::Picture)>),
    Document(Token, io::Result<preview::Document>),
    Map(Token, io::Result<local::space::Space>),
    Pair(Token, io::Result<preview::Both>),
    Media(Token, io::Result<preview::Opened>),
    About(Token, preview::Beside, io::Result<preview::Read>),
    Sum(Token, preview::News),
    /// The program that opens a file.
    Program(PathBuf, Option<String>),
    /// The player has something new to show.
    Playing,
    Wave(Token, io::Result<Vec<f32>>),
    /// A picture of a video lies beside it now.
    Shot(Token, Box<operations::Finished>),
    Turned(Token, io::Result<local::pdf::Page>),
    PictureAction(Token, shell::FileOpen),
    LinkProperties(Token, preview::Attributes),
    Size(Token, io::Result<local::Size>),
    /// Loaded, or saved after a choice.
    SizeMode(bool, io::Result<new_win::files::sizes::Mode>),
    Look,
    Widths(bool, io::Result<new_win::files::columns::Widths>),
    /// Whether a folder was to be added to Start.
    Start(bool, io::Result<()>),
    Open(std::sync::Weak<Listing>, io::Result<()>),
}

struct Files {
    places: Vec<Place>,
    /// The saved widths of the columns are still being read.
    fitting: bool,
    labels: labels::State,
    commands: commands::State,
    /// None in tests that do not ask for it.
    looks: Option<looks::Store>,
    sharing: Option<shell::share::Session>,
    compact_details: bool,
    panel: details::Panel,
    about: Option<preview::About>,
    jobs: Mailbox<Reply>,
    reads: reads::Queue,
    watch: watch::Watch,
    operations: operations::Operations,
    landing: transfer::Landing,
    beside: Option<navigation::Beside>,
    search_job: Option<Token>,
    thumbnails: gallery::Queue,
    signs: gallery::Signs,
    tiles: gallery::Size,
    #[cfg(test)]
    search_store: Option<new_win::start::scope::Store>,
    tabs: Vec<Tab>,
    /// Closed ones with their places in the row, the last one at the end.
    closed: Vec<(usize, Tab)>,
    active: usize,
    /// How many tabs were opened behind the one on screen.
    newer: usize,
    tab_offset: usize,
    tab_drag: Option<drag::TabDrag>,
    /// The place of the tab under the mouse.
    hot_tab: Option<u16>,
    marquee: Option<gallery::Marquee>,
    sizing: Option<resize::Sizing>,
    hint: hint::Hint,
    saved: saved::State,
    sidebar: sidebar::Sidebar,
    bin: bin::Bin,
    browse: browse::Page,
    phone: phone::State,
    queue: queue::Queue,
    cards: home::Cards,
    context_press: Option<context::Press>,
    /// What the middle button was pressed on.
    middle: Option<middle::Aim>,
    empty_area: Option<windows::Win32::Foundation::RECT>,
    capacities: home::Capacities,
    folders: home::Folders,
    pictures: home::Pictures,
    drives: drives::Drives,
    handoff: Option<handoff::Pending>,
    arrival: Option<handoff::Arrival>,
    details: bool,
    preview: Option<Preview>,
    /// A Markdown file is shown as it is written and not as a page.
    source: bool,
    /// The folder as it looks under the card of a preview.
    behind: Option<preview::Behind>,
    facts: preview::View,
    /// How loud the last sound or video was, and whether it was silent.
    loudness: (f64, bool),
    /// How fast it played.
    speed: f64,
    preview_job: Option<Token>,
    scan: Option<Token>,
    size_due: Option<Instant>,
    sizes: sizes::Auto,
    pending_size: bool,
    filter_pending: bool,
    launching: bool,
    /// When the last chosen file was shown, and whether a key held down goes
    /// past it.
    chosen: Option<Instant>,
    passing: bool,
}

impl Files {
    fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }
    fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }
    fn pane(&self) -> &Pane {
        self.tab().pane()
    }
    fn pane_mut(&mut self) -> &mut Pane {
        self.tab_mut().pane_mut()
    }
    fn list(&self) -> u16 {
        LIST + self.tab().active as u16
    }

    /// The next answer that a test waits for. The name of a program comes on
    /// its own, before or after the others.
    #[cfg(test)]
    fn next_reply(&self) -> Reply {
        loop {
            match self.jobs.inbox.recv_timeout(Duration::from_secs(5)) {
                Ok(Reply::Program(..)) => {}
                reply => return reply.expect("a reply"),
            }
        }
    }

    fn select(&mut self, win: &Window, id: u16) {
        if !(LIST..LABEL).contains(&id) || self.preview.is_some() {
            return;
        }
        let index = (id - LIST) as usize;
        if index >= self.tab().panes.len() {
            return;
        }
        if index != self.tab().active {
            self.stop_size(win);
            self.finish_filter(win);
            self.tab_mut().active = index;
            self.sync(win);
            self.layout(win);
        }
        // A tab's native list can receive focus while its saved group is
        // still being applied. Its complete selection already lives here.
        if Selection::pending(win.child(id)) {
            return;
        }
        self.update_selection(win, Selection::read(win.child(id)));
    }

    fn update_selection(&mut self, win: &Window, selection: Selection) {
        if self.pane().selection.rows == selection.rows {
            self.pane_mut().selection = selection;
            return;
        }
        // The row, the details and the line below belong to one picture.
        let whole = self.marquee.is_none() && self.reads_details(win);
        if whole {
            win.turn_page();
        }
        self.stop_size(win);
        self.panel.reset();
        self.pane_mut().set_selection(selection);
        self.pane_mut().depth.selection_changed();
        if self.pane().pending.is_none() {
            self.pane_mut().message.clear();
            self.schedule_size(win);
        }
        if whole && new_win::native::tasks::held(win.handle) {
            self.passing = self.chosen.is_some_and(|at| at.elapsed() < PASSING);
            self.chosen = Some(Instant::now());
            if self.passing {
                win.timer(CHOICE_TIMER, RESTING);
            } else {
                // The native list has its final selection only then.
                crate::workspace::window::emit(Event::Timer(CHOICE_TIMER));
            }
            self.panel.keep_places(self.passing);
        }
        self.detail(win);
    }

    fn ready(&mut self, win: &Window) {
        let mut turned = false;
        while let Ok(reply) = self.jobs.inbox.try_recv() {
            turned |= matches!(reply, Reply::Directory(..));
            self.answered(win, reply);
        }
        if turned {
            self.await_folder(win);
        }
    }

    /// The rest of a folder that has just been read.
    fn await_folder(&mut self, win: &Window) {
        self.measure_restored(win);
        self.read_restored(win, FRAME);
        self.settle(win, TURNING, Self::draws);
    }

    /// Answers that come within a moment belong to the picture that is about
    /// to be shown. Without them the names, the rows and the thumbnails would
    /// change one after another before the eyes.
    fn settle(&mut self, win: &Window, patience: Duration, waits: fn(&mut Self, &Window) -> bool) {
        let end = Instant::now() + patience;
        while waits(self, win) {
            let left = end.saturating_duration_since(Instant::now());
            let Ok(reply) = self.jobs.inbox.recv_timeout(left) else {
                break;
            };
            self.answered(win, reply);
        }
    }

    /// Whether something on this page is still being read.
    fn expects(&mut self, win: &Window) -> bool {
        if self.pane().pending.is_some()
            || self.saved.busy()
            || self.capacities.busy()
            || self.folders.busy()
            || self.drives.busy()
            || self.labels.reading
            || self.fitting
        {
            return true;
        }
        self.draws(win)
    }

    /// Whether thumbnails of this page are still being read.
    fn draws(&mut self, win: &Window) -> bool {
        self.refresh_thumbnails(win);
        self.thumbnails.running() || self.pictures.busy()
    }

    fn answered(&mut self, win: &Window, reply: Reply) {
        // A folder measurement can finish inside the hover delay.
        // Only a change of context invalidates the pending target.
        if !matches!(
            reply,
            Reply::Size(..)
                | Reply::SizeMode(..)
                | Reply::Look
                | Reply::Widths(..)
                | Reply::Saved(_)
                | Reply::Links(_)
                | Reply::Labels(_)
                | Reply::Availability(..)
                | Reply::Space(..)
                | Reply::Folder(..)
                | Reply::CardPicture(..)
                | Reply::Free(..)
                | Reply::DriveNames(_)
                | Reply::Branch(..)
                | Reply::Thumbnail(..)
                | Reply::Signs(..)
                | Reply::Interrupted(_)
                | Reply::Discarded(..)
                | Reply::Phone(..)
                | Reply::Phones(_)
                | Reply::PhoneMoved
                | Reply::DriveMoved
                | Reply::Places(_)
        ) {
            self.hint.dismiss(win);
        }
        match reply {
            Reply::Thumbnail(token, image) => self.thumbnail_ready(win, &token, image),
            Reply::Signs(side, answer) => self.signs_ready(win, side, answer),
            Reply::Search(token, result) => self.search_ready(win, token, result),
            Reply::Inside(token, news) => self.inside_ready(win, &token, news),
            Reply::Same(token, news) => self.same_ready(win, &token, news),
            Reply::Space(token, result) => self.space_ready(win, &token, result),
            Reply::Folder(token, answer) => self.folder_ready(win, &token, answer),
            Reply::CardPicture(token, picture) => self.picture_ready(win, &token, picture),
            Reply::Free(drive, free) => self.free_ready(win, drive, free),
            Reply::DriveNames(names) => self.names_ready(win, names),
            Reply::Branch(path, children) => self.branch_ready(win, path, children),
            Reply::Beside(folder, names) => self.beside_ready(win, folder, names),
            Reply::Phone(token, done) => self.phone_ready(win, &token, done),
            Reply::Phones(found) => self.phones_ready(win, found),
            Reply::PhoneMoved => self.phone_moved(),
            Reply::DriveMoved => self.drive_moved(),
            Reply::Places(places) => self.places_ready(win, places),
            Reply::Saved(result) => self.saved_ready(win, result),
            Reply::Links(result) => self.links_ready(win, result),
            Reply::Share(files) => self.share_ready(win, files),
            Reply::Bin(answer) => self.bin_ready(win, *answer),
            Reply::Labels(update) => self.labels_ready(win, *update),
            Reply::Commands(update) => self.commands_ready(win, *update),
            Reply::Labelled(label, found) => self.labelled_ready(win, label, found),
            Reply::Availability(token, result) => self.availability_ready(win, &token, result),
            Reply::Prepared(token, result) => self.prepared(win, token, result),
            Reply::Arrival(token, result) => self.receive_offer(win, token, result),
            Reply::Directory(token, movement, path, result) => {
                self.directory(win, token, movement, path, result);
                self.name_created(win);
            }
            Reply::TypedFile(token, path) => self.typed_file(win, token, path),
            Reply::Archive(step) => self.archive_ready(win, *step),
            Reply::Changed(done) => self.changed(win, *done),
            Reply::Kept(path, kept) => self.show_kept(win, &path, kept),
            Reply::Transferred(id, done) => self.transferred(win, id, done),
            Reply::Interrupted(found) => self.interrupted_ready(win, found),
            Reply::Discarded(folder, result) => self.discarded(win, &folder, result),
            Reply::Refreshed(path, result) => self.refreshed(win, path, result),
            Reply::Size(token, size) => self.show_size(win, token, size),
            Reply::Look => {}
            Reply::SizeMode(saving, mode) => self.sizes_ready(win, saving, mode),
            Reply::Widths(saving, widths) => self.widths_ready(win, saving, widths),
            Reply::Start(add, result) => self.start_changed(win, add, result),
            Reply::Preview(token, data) => self.show_text(win, token, data),
            Reply::Picture(token, data) => self.show_picture(win, token, data),
            Reply::Document(token, data) => self.show_document(win, token, data),
            Reply::Map(token, data) => self.show_map(win, token, data),
            Reply::Pair(token, data) => self.show_pair(win, token, data),
            Reply::Media(token, data) => self.show_media(win, token, data),
            Reply::Playing => self.refresh_player(win),
            Reply::About(token, beside, data) => self.show_about(win, &token, beside, data),
            Reply::Sum(token, news) => self.sum_ready(win, &token, news),
            Reply::Wave(token, bars) => self.wave_ready(win, token, bars),
            Reply::Shot(token, done) => self.shot_ready(win, &token, *done),
            Reply::Turned(token, page) => self.page_ready(win, token, page),
            Reply::Program(path, name) => self.show_program(win, &path, name),
            Reply::PictureAction(token, result) => self.picture_action_ready(win, token, result),
            Reply::LinkProperties(token, data) => self.show_properties(win, token, data),
            Reply::Open(origin, result) => self.open_ready(win, origin, result),
        }
    }

    fn remember_tab(&mut self, win: &Window) {
        self.stop_size(win);
        self.end_preview(win);
        for index in 0..self.tab().panes.len() {
            self.apply_size_order(win, LIST + index as u16);
        }
        // Native list controls are reused when panes move or a tab changes.
        for (index, pane) in self.tab_mut().panes.iter_mut().enumerate() {
            let id = LIST + index as u16;
            if win.tab_stop(id) {
                pane.top = win.first_row(id);
            }
        }
    }

    fn change(&mut self, win: &Window, id: u16) {
        self.cancel_handoff(win);
        let destination = match id {
            OPEN_PANE if !self.tab().can_split() => return,
            OPEN_PANE | OPEN_TAB | OPEN_WINDOW => {
                if !self.settle_selection(win) {
                    return;
                }
                let Some(target) = self.selected_folder(win) else {
                    return;
                };
                if id == OPEN_WINDOW {
                    self.launch_listed(win, target);
                    return;
                }
                Some(target)
            }
            _ => {
                self.finish_filter(win);
                None
            }
        };
        let chosen = self.pane().selection.focus;
        let chosen = chosen.filter(|&row| win.row_visible(self.list(), row));
        self.remember_tab(win);
        if let Some(target) = destination {
            let pane = Pane::new(target.path().to_owned(), win.tr("Folder", "Папка"));
            if id == OPEN_PANE {
                self.tab_mut().open_pane(pane);
            } else {
                self.tabs.insert(self.active + 1, Tab::new(pane));
                self.active += 1;
            }
            self.show_tab(win);
            self.initial_read(win, None, Some(reads::Expected::Row(target)));
            return;
        }
        match id {
            ADD_TAB => {
                self.tabs.insert(self.active + 1, Tab::new(Pane::home(win)));
                self.active += 1;
            }
            SPLIT => self.tab_mut().split(),
            MERGE => self.tab_mut().close_pane(),
            CLOSE_TAB => return self.close_tab(win, self.active),
            NEXT_TAB => self.active = (self.active + 1) % self.tabs.len(),
            PREV_TAB => self.active = (self.active + self.tabs.len() - 1) % self.tabs.len(),
            TAB_X..TAB_X_END => {
                let i = self.tab_offset + usize::from(id - TAB_X);
                return self.close_tab(win, i);
            }
            TAB..TAB_END => {
                let i = self.tab_offset + (id - TAB) as usize;
                if i < self.tabs.len() {
                    self.active = i;
                }
            }
            _ => return,
        }
        self.show_tab(win);
        // The pane can be half as high now.
        if let Some(row) = chosen.filter(|_| id == SPLIT && win.tab_stop(self.list())) {
            win.reveal_row(self.list(), row);
        }
    }

    fn show_tab(&mut self, win: &Window) {
        self.newer = 0;
        win.turn_page();
        self.prepare_pages(win);
        self.sync(win);
        self.layout(win);
        self.render_tables(win);
        // Its files can have come while another tab was open.
        self.dispatch_inside(win);
        win.focus(self.content_focus());
        self.await_page(win);
    }

    fn enter(&mut self, win: &Window, id: u16, alt: bool) -> bool {
        // Consume Alt+Enter even without a selection. It must never
        // fall through to opening a file or a button's default action.
        if alt {
            if self.cards_visible() && (CARD..CARD_END).contains(&id) {
                self.card_properties(win, id);
            } else if id == self.list() && self.preview.is_none() {
                self.properties(win);
            }
            return true;
        }
        match id {
            ADDRESS => {
                let value = win.value(ADDRESS);
                if self.pane().is_page() && self.pane().draft.is_none() {
                    win.focus(self.content_focus());
                    return true;
                }
                let path = typed_path(&value);
                if !path.as_os_str().is_empty() && !self.typed_name(win, &value, &path) {
                    self.read(win, path, Move::Open);
                }
                win.focus(self.content_focus());
            }
            FIND => {
                self.finish_filter(win);
                win.focus(self.content_focus());
            }
            LIST..LABEL if id == self.list() => self.activate(win),
            _ => return false,
        }
        true
    }

    fn pane_shortcut(&mut self, win: &Window, key: VIRTUAL_KEY, id: u16) -> bool {
        if self.preview.is_some()
            || matches!(id, ADDRESS | FIND | PREVIEW | PROPERTIES)
            || !(VK_1.0..=VK_4.0).contains(&key.0)
        {
            return false;
        }
        let rank = usize::from(key.0 - VK_1.0);
        if let Some(&index) = self.tab().visual_order().get(rank) {
            self.activate_pane(win, index);
        }
        true
    }

    fn action(&mut self, win: &Window, id: u16) {
        if matches!(id, SAVE_FOLDER | SAVE_ITEM | SAVE_CURRENT) {
            self.add_saved(win, id);
            return;
        }
        if matches!(id, DROP_FOLDER | DROP_ITEM | DROP_CURRENT) {
            self.drop_saved(win, id);
            return;
        }
        if self.preview.is_some() && id != PREVIEW_BUTTON {
            self.end_preview(win);
        }
        self.cancel_name(win);
        if id == REFRESH {
            self.refresh_branches();
            self.outdate_about();
        }
        let current = &self.pane().location;
        match id {
            REFRESH if self.pane().is_page() => self.reload_page(win),
            BACK | NEXT => {
                let movement = if id == BACK {
                    Move::Back
                } else {
                    Move::Forward
                };
                if let Some(page) = current.next_page(movement) {
                    self.visit_page(win, movement, page);
                } else if let Some(path) = if id == BACK {
                    current.back()
                } else {
                    current.forward()
                } {
                    self.read(win, path.to_owned(), movement);
                    win.focus(self.content_focus());
                }
            }
            UP => {
                if let Some(parent) = current.path.parent() {
                    self.read(win, parent.to_owned(), Move::Open);
                    win.focus(self.content_focus());
                }
            }
            REFRESH => self.read(win, current.path.clone(), Move::Refresh),
            MEASURE | STOP_MEASURE => self.size_command(win, id),
            TASK_STOP => self.stop_sizes(win),
            GALLERY => self.switch_view(win, !self.pane().gallery),
            ZOOM if self.tab().panes.len() > 1 => {
                self.finish_filter(win);
                let tab = self.tab_mut();
                tab.zoomed = !tab.zoomed;
                self.layout(win);
                win.focus(self.content_focus());
            }
            DETAILS => self.toggle_details(win),
            CHECK => {
                if self.settle_selection(win)
                    && self.pane().ready()
                    && self.pane().entry().is_some_and(|e| !e.folder && !e.link)
                {
                    if let Some(item) = self.pane().search_item() {
                        if let Err(error) = super::diagnose(item) {
                            win.error(&win.why(&error));
                        }
                    } else if let Some(target) = self.pane().listed() {
                        self.launch_listed(win, target);
                    }
                }
            }
            PREVIEW_BUTTON => self.preview(win),
            COMPARE => self.compare_across(win),
            PROPERTIES => self.properties(win),
            SHARE => self.share(win),
            operations::CREATE => {
                if let Err(error) = self.create_menu(win) {
                    win.error(&error.message());
                }
            }
            operations::DIFFERENT => self.select_different(win),
            operations::EXTRA => self.select_extra(win),
            operations::CUT..=operations::UNDO
            | operations::COPY_ACROSS..=operations::GATHER
            | operations::REDO => self.change_files(win, id),
            _ => self.change(win, id),
        }
    }
}

/// A path that was typed or pasted. "Copy as path" puts it in quotes.
fn typed_path(text: &str) -> PathBuf {
    let text = text.trim_matches(|c: char| c == '"' || c.is_whitespace());
    let path = PathBuf::from(with_variables(text));
    let usual = path.is_absolute().then(|| usual(&path).ok());
    usual.flatten().unwrap_or(path)
}

/// The one address of a folder, however it was written. "C:/a/../b/" is
/// "C:\b", or its order, its view and its place in the tree would be others.
fn usual(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    Ok(match path.file_name() {
        Some(_) => path.components().collect(),
        None => path,
    })
}

/// Ctrl+L, Alt+D and F4, as in Explorer.
fn asks_address(key: VIRTUAL_KEY, mods: Modifiers) -> bool {
    match key {
        VK_L => mods.ctrl,
        VK_D => mods.alt && !mods.ctrl,
        VK_F4 => mods.plain(),
        _ => false,
    }
}

/// "%TEMP%\logs" as Windows shows it. An unknown name stays as typed.
fn with_variables(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some((before, tail)) = rest.split_once('%') {
        out.push_str(before);
        let value = tail
            .split_once('%')
            .and_then(|(name, after)| Some((std::env::var(name).ok()?, after)));
        if let Some((value, after)) = value {
            out.push_str(&value);
            rest = after;
        } else {
            out.push('%');
            rest = tail;
        }
    }
    out + rest
}

impl Screen for Files {
    fn repeats(&self, id: u16) -> bool {
        matches!(
            id,
            BACK | NEXT
                | UP
                | PREV_TAB
                | NEXT_TAB
                | PREVIEW_PREV
                | PREVIEW_NEXT
                | SAVED_UP
                | SAVED_DOWN
                | PAGE_PREV
                | PAGE_NEXT
                | DETAIL_UP
                | DETAIL_DOWN
                | PIC_MINUS
                | PIC_PLUS
                | PIC_LEFT
                | PIC_RIGHT
                | PIC_BEFORE
                | PIC_AFTER
                | PIC_BACK
                | PIC_AHEAD
                | ARC_UP
                | SMALLER
                | LARGER
                | PHONE_UP
        )
    }

    fn filter_pointer(
        &mut self,
        win: &Window,
        id: u16,
        msg: &windows::Win32::UI::WindowsAndMessaging::MSG,
    ) -> bool {
        use windows::Win32::UI::WindowsAndMessaging::{
            WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEWHEEL, WM_RBUTTONDBLCLK,
            WM_RBUTTONDOWN,
        };
        // A competing gesture can consume the new press before track_context.
        if matches!(
            msg.message,
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MBUTTONDOWN | WM_RBUTTONDOWN | WM_RBUTTONDBLCLK
        ) {
            self.context_press = None;
        }
        if matches!(self.preview, Some(Preview::Picture(_))) {
            return self.picture_pointer(win, id, msg);
        }
        if self.facts_pointer(win, id, msg) {
            return true;
        }
        if self.marquee.is_some() {
            self.marquee_pointer(win, msg);
            return true;
        }
        if msg.message == WM_MOUSEWHEEL {
            return self.details_wheel(win, msg) || self.side_wheel(win, msg);
        }
        self.hint.pointer(win, id, msg);
        self.track_card(id, msg);
        self.side_press(win, id, msg);
        self.committing()
            || self.saved_pointer(win, msg)
            || self.pin_pointer(win, id, msg)
            || self.resize_pointer(win, id, msg)
            || self.size_pointer(win, id, msg)
            || self.tab_pointer(win, id, msg)
            || self.track_context(win, id, msg)
            || self.gallery_pointer(win, id, msg)
            || self.middle_pointer(win, id, msg)
    }

    fn pointer(&mut self, win: &Window, id: u16, msg: u32) {
        use windows::Win32::UI::{Controls::WM_MOUSELEAVE, WindowsAndMessaging::WM_MOUSEMOVE};
        if (LIST..LABEL).contains(&id)
            && self
                .tab()
                .panes
                .get(usize::from(id - LIST))
                .is_some_and(Pane::order_pending)
            && (msg == WM_MOUSELEAVE || (msg == WM_MOUSEMOVE && !win.over_rows(id)))
        {
            self.apply_size_order(win, id);
        }
        // Both halves of a tab light up together. The control before it can
        // report the leave when the pointer is already over the tab.
        let tab = (TAB..TAB_X_END).find(|&id| crate::workspace::controls::hovering(id));
        let tab = tab.map(|id| (id - TAB) % TAB_SLOTS as u16);
        if tab != self.hot_tab {
            for n in [std::mem::replace(&mut self.hot_tab, tab), tab]
                .into_iter()
                .flatten()
            {
                win.repaint(TAB + n);
                win.repaint(TAB_X + n);
            }
        }
    }

    fn close(&mut self, win: &Window) -> bool {
        // The second time comes after the last transfer.
        if !self.queue.closing {
            self.keep_tabs();
        }
        self.close_queue(win)
    }

    fn event(&mut self, win: &Window, e: Event) -> Result<()> {
        if matches!(e, Event::SessionEnds) {
            if !self.queue.closing {
                self.keep_tabs();
            }
            return Ok(());
        }
        if matches!(e, Event::Change(FIND)) {
            self.find_changed(win);
        }
        if matches!(e, Event::CaptureLost | Event::Layout)
            || matches!(e, Event::Dismiss(hwnd) if hwnd == win.handle)
        {
            self.context_press = None;
        }
        if !matches!(
            e,
            Event::Ready
                | Event::GalleryViewport
                | Event::Timer(
                    HINT_TIMER
                        | SIZE_TIMER
                        | ARRIVAL_TIMER
                        | HANDOFF_TIMER
                        | WATCH_TIMER
                        | QUEUE_TIMER
                        | ARCHIVE_TIMER
                        | PLAY_TIMER
                        | FILM_TIMER
                        | ABOUT_TIMER
                        | OFFER_TIMER
                        | READ_TIMER
                        | CHOICE_TIMER
                        | WAIT_TIMER
                        | MAP_TIMER
                )
        ) {
            self.hint.dismiss(win);
        }
        if self.committing()
            && !matches!(
                e,
                Event::Ready
                    | Event::Timer(_)
                    | Event::Layout
                    | Event::Preferences
                    | Event::LocationsChanged
            )
        {
            return Ok(());
        }
        if matches!(
            e,
            Event::CaptureLost
                | Event::Layout
                | Event::Button(_)
                | Event::Travel(..)
                | Event::Context(..)
                | Event::Preferences
                | Event::LocationsChanged
                | Event::Navigation
        ) {
            self.cancel_tab_drag(win);
            self.cancel_saved_drag(win);
            self.cancel_pin_drag(win);
            self.interrupt_resize(win);
            self.end_size(win);
            self.cancel_picture_drag(win);
            self.cancel_marquee(win);
        }
        // The field covers one row. It cannot follow a list that moves.
        if matches!(e, Event::Layout)
            || matches!(e, Event::GalleryViewport) && self.name_moved(win)
            || matches!(e, Event::Dismiss(hwnd) if hwnd == win.child(self.list()))
        {
            self.cancel_name(win);
        }
        match e {
            Event::BeginDrag(id @ LIST..LABEL, _) => self.drag_files(win, id),
            Event::Dwell(over) => self.open_over(win, *over),
            Event::Dropped(files) => self.dropped(win, *files),
            // After a message the field is open again and has the focus.
            Event::Blur(operations::NAME) if win.focused() == operations::NAME => {}
            Event::Blur(operations::NAME) => self.finish_name(win, false),
            Event::Ready => self.ready(win),
            Event::GalleryViewport => {
                self.refresh_thumbnails(win);
                self.refresh_signs(win);
                self.refresh_about(win);
                self.phone_next(win);
            }
            Event::Timer(READ_TIMER) => self.await_read(win),
            Event::Timer(CHOICE_TIMER) => self.await_choice(win),
            Event::Timer(ABOUT_TIMER) => self.read_about(win),
            Event::Timer(OFFER_TIMER) => self.offer_timer(win),
            Event::Timer(WAIT_TIMER) => self.wait_timer(win),
            Event::Timer(MAP_TIMER) => self.count_map(win),
            Event::BeginDrag(SAVED, row) => self.start_saved_drag(win, row),
            Event::Timer(SAVED_SCROLL_TIMER) if self.dragging_pin() => self.scroll_pin_drag(win),
            Event::Timer(SAVED_SCROLL_TIMER) => self.scroll_saved_drag(win),
            Event::Timer(MARQUEE_TIMER) => self.scroll_marquee(win),
            Event::Dismiss(hwnd) if hwnd == win.handle => {
                self.cancel_marquee(win);
                self.cancel_saved_drag(win);
                self.cancel_pin_drag(win);
                self.interrupt_resize(win);
            }
            Event::TabInvite(source, serial) => self.invited(win, source, serial),
            Event::Preferences => self.relabel(win),
            Event::LocationsChanged => self.locations_changed(win),
            Event::Layout => {
                if win.minimized() {
                    self.watch.away = true;
                    self.stop_size(win);
                    self.refresh_thumbnails(win);
                } else {
                    let away = !self.thumbnails.busy();
                    win.turn_page();
                    self.layout(win);
                    // Minimized, the window has stopped to measure the folder
                    // of the card and has let its thumbnails go.
                    if self.facts_shown() && self.pane().measurement().is_none() {
                        self.measure_facts(win);
                    }
                    if std::mem::take(&mut self.watch.away) {
                        self.catch_up(win);
                    }
                    if away {
                        self.settle(win, TURNING, Self::draws);
                    }
                }
            }
            Event::Navigation => self.toggle_navigation(win)?,
            Event::Travel(back, at) => self.travel_at(win, back, at),
            Event::Button(PLACE_MENU) => self.place_menu(win, PLACE_MENU)?,
            Event::Button(SETTINGS) => crate::workspace::launch(win, "--start-settings", None),
            Event::Button(id @ CARD..CARD_END) => self.card_click(win, id),
            Event::Button(id @ (PAGE_PREV | PAGE_NEXT)) if self.cards_visible() => {
                self.page_cards(win, id == PAGE_NEXT)
            }
            Event::Scroll(hwnd, delta) if hwnd == win.handle && self.cards_visible() => {
                self.wheel_cards(win, delta)
            }
            Event::Button(HOME_ADD) if self.pane().is_home() => self.pin_from_home(win),
            Event::Button(PAGE_EDIT) if self.pane().is_page() => self.edit_page(win),
            Event::Button(PAGE_QUEUE) if self.cards_visible() => self.show_queue(win),
            Event::Button(id @ DIVIDER..DIVIDER_END) => self.equalize(win, id),
            Event::Button(PINNED) => self.show_saved(win, PINNED),
            Event::Button(FAVORITES) => self.open_place(win, FAVORITES),
            Event::Button(id @ SAVED_REFRESH..=SAVED_CHECK) => self.saved_action(win, id),
            Event::Open(SAVED, n) if win.selection(SAVED) == Some(n) => {
                self.saved_action(win, SAVED_OPEN)
            }
            Event::Selection(SAVED) if self.saved_group().is_some() => self.saved_selection(win),
            Event::Change(SAVED_FIND) if self.saved_group().is_some() => self.saved_filter(win),
            Event::Context(SAVED, point) if self.saved_group().is_some() => {
                self.saved_menu(win, point)?
            }
            Event::Button(id @ (EMPTY_SEARCH..=EMPTY_RETRY | EMPTY_CREATE | EMPTY_INSIDE)) => {
                self.empty_action(win, id);
            }
            Event::Button(PATH_MENU) => self.path_menu(win, None)?,
            Event::Beside(None, at) => self.path_menu(win, Some(at))?,
            Event::Beside(Some(folder), at) => self.ask_beside(win, folder, at),
            Event::Button(id @ (VIEW_LIST | GALLERY)) => self.switch_view(win, id == GALLERY),
            Event::Crumb(path) if self.archive_shown() => self.browse_address(win, path),
            Event::Crumb(path) if self.phone_shown() => self.phone_crumb(win, path),
            Event::Crumb(path) => {
                self.read(win, path, Move::Open);
                win.focus(self.content_focus());
            }
            Event::Button(TYPE_FILTER) if win.tab_stop(TYPE_FILTER) => self.type_menu(win)?,
            Event::Button(id @ (SMALLER | LARGER)) => self.step_size(win, id == LARGER),
            Event::Button(TILE_SIZE) => {}
            Event::Button(FIND_CLEAR) => self.clear_filter(win),
            Event::Button(id @ PANE_FIND..PANE_TOOLS_END) => {
                let n = usize::from(id - PANE_FIND) % 4;
                if n != self.tab().active {
                    self.activate_pane(win, n);
                }
                if id >= PANE_MORE {
                    self.more_menu(win, id)?;
                } else if self.pane().searching {
                    self.clear_filter(win);
                } else {
                    self.edit_field(win, FIND);
                }
            }
            Event::Button(
                id @ (PLACE..PLACE_END
                | NODE..NODE_END
                | GROUP..GROUP_END
                | BIN_NAV
                | QUEUE_NAV
                | PHONE_NAV..PHONE_NAV_END),
            ) => self.side_click(win, id),
            Event::Button(id @ LABELED..LABELED_END) => {
                self.show_label(win, Some(labels::Label::ALL[usize::from(id - LABELED)]));
            }
            Event::Button(DETAIL_LABEL) if self.metadata_visible(win) => {
                self.label_menu(win, DETAIL_LABEL, None)?
            }
            Event::Button(id @ BIN_REFRESH..=BIN_SHOW) => self.bin_action(win, id),
            Event::Selection(BIN) if self.bin_shown() => self.bin_selection(win),
            Event::Change(BIN_FIND) if self.bin_shown() => self.bin_filter(win),
            Event::Column(BIN, column) if self.bin_shown() => self.bin_column(win, column),
            Event::Context(BIN, point) if self.bin_shown() => self.bin_menu(win, point)?,
            Event::Button(id @ ARC_UP..=ARC_ENTER) => self.browse_action(win, id),
            Event::Selection(ARC) if self.archive_shown() => self.browse_selection(win),
            Event::Open(ARC, n) if self.archive_shown() => self.browse_open(win, n),
            Event::Change(ARC_FIND) if self.archive_shown() => self.browse_filter(win),
            Event::Column(ARC, column) if self.archive_shown() => self.browse_column(win, column),
            Event::Context(ARC, point) if self.archive_shown() => self.browse_menu(win, point)?,
            Event::Button(id @ (PHONE_UP..=PHONE_COPY | PHONE_CARD..PHONE_END)) => {
                self.phone_action(win, id)
            }
            Event::Selection(PHONE) if self.phone_shown() => self.phone_selection(win),
            Event::Open(PHONE, n) if self.phone_shown() => self.phone_open(win, n),
            Event::Change(PHONE_FIND) if self.phone_shown() => self.phone_filter(win),
            Event::Context(id @ (PHONE | PHONE_CARD..PHONE_END), point) if self.phone_shown() => {
                self.phone_menu(win, id, point)?
            }
            Event::Context(PREVIEW, point) => self.text_menu(win, point)?,
            Event::Link(PREVIEW, link) => self.follow_link(win, &link),
            Event::Timer(PLAY_TIMER) => self.refresh_player(win),
            Event::Timer(FILM_TIMER) => self.advance_film(win),
            Event::Timer(ARCHIVE_TIMER) => self.browse_timer(win),
            Event::Button(id @ (QUEUE_CLEAR | QUEUE_CHECK..QUEUE_END)) => {
                self.queue_button(win, id)
            }
            Event::Scroll(hwnd, delta) if hwnd == win.handle && self.queue_shown() => {
                self.queue_wheel(win, delta)
            }
            Event::Timer(QUEUE_TIMER) => self.queue_timer(win),
            Event::PauseTransfers(pause) => self.pause_queue(win, pause),
            Event::ShowTransfers => self.show_queue(win),
            Event::Returned(key) => self.returned(win, key),
            Event::Button(PANE) => self.pane_menu(win)?,
            Event::Button(SPLIT) if self.tab().panes.len() > 1 => self.layout_menu(win)?,
            Event::Button(SORT) => self.sort_menu(win)?,
            Event::Button(MORE) => self.more_menu(win, MORE)?,
            Event::Button(id @ (PREVIEW_PREV | PREVIEW_NEXT)) => {
                self.step_preview(win, id == PREVIEW_NEXT);
            }
            Event::Button(PROPERTIES) => {}
            Event::Button(operations::SHOW_ITEM) => self.show_facts_folder(win),
            Event::Button(CARD_SUM) => self.sum_pressed(win),
            Event::Button(CARD_TRUST) => self.trust_file(win),
            Event::Button(PIC_ROUTE) if self.facts_shown() => self.copy_facts_path(win),
            Event::Button(id @ PICTURE..PIC_END) => self.picture_button(win, id),
            Event::Blur(PIC_PAGE) => self.number_page(win),
            Event::Typing(PIC_FIND) => self.look_at_field(win, true),
            Event::Blur(PIC_FIND) => self.look_at_field(win, false),
            Event::Change(PIC_FIND) => self.find_text(win),
            Event::Timer(COPIED_TIMER) => self.forget_copied(win),
            Event::Button(DETAIL_BACKING | DETAIL_STATE | OFFER) => {}
            Event::Button(OFFER_UNDO) => self.change_files(win, operations::UNDO),
            Event::Button(id @ DETAIL_CLOSE..DETAIL_LABEL) => self.details_button(win, id),
            Event::Button(id @ LABEL..INFO) => self.activate_pane(win, usize::from(id - LABEL)),
            Event::Button(id) => self.action(win, id),
            Event::ColumnEdge(id, column, edge) => self.drag_width(win, id, column, edge),
            Event::ColumnsSet => self.save_widths(win),
            Event::ColumnFit(id, column) => self.fit_width(win, id, column),
            // Windows names the list, not the header.
            Event::Context(_, Some(pt)) if self.over_header(win, pt) => {
                self.header_menu(win, pt)?
            }
            Event::Context(0 | EMPTY_TITLE | EMPTY_NOTE, Some(pt))
                if self.over_empty_area(win, pt) =>
            {
                self.context_menu(win, self.list(), Some(pt))?
            }
            Event::Context(
                id @ (NODE..NODE_END | GROUP..GROUP_END | LOCATION..PLACE_END),
                point,
            ) => self.side_menu(win, id, point)?,
            Event::Context(id @ LIST..LABEL, point) => self.context_menu(win, id, point)?,
            Event::Context(id @ CARD..CARD_END, point) if self.is_recent_card(id) => {
                self.recent_menu(win, id, point)?
            }
            Event::Context(id @ CARD..CARD_END, point) => self.page_menu(win, id, point)?,
            Event::Context(id @ TAB..TAB_END, point) => self.tab_menu(win, id, point)?,
            Event::Focus(id) | Event::Selection(id) => {
                if id != self.list() || matches!(e, Event::Selection(_)) {
                    self.cancel_marquee(win);
                }
                if matches!(e, Event::Selection(_)) && (LIST..LABEL).contains(&id) {
                    // Changes requested by accessibility clients do not
                    // have to arrive via a key or mouse message.
                    crate::workspace::controls::finish_selection(win.child(id));
                }
                self.select(win, id);
                self.hint.focus(win, id);
                self.check_kept(win);
            }
            Event::Open(id, n) if id == self.list() && win.selection(id) == Some(n) => {
                self.select(win, id);
                self.activate(win);
            }
            Event::Change(ADDRESS) if !self.archive_shown() && !self.phone_shown() => {
                let text = win.value(ADDRESS);
                let pane = self.pane_mut();
                // SetWindowText also sends EN_CHANGE when switching panes.
                if text != pane.display_address(win) {
                    pane.draft = Some(text);
                    if let Some(read) = &mut pane.pending {
                        read.address_edited = true;
                    }
                }
            }
            Event::Change(FIND) if win.value(FIND) != self.pane().filter || self.filter_pending => {
                self.end_preview(win);
                self.filter_pending = true;
                win.timer(FILTER_TIMER, 120);
            }
            Event::Timer(FILTER_TIMER) => self.finish_filter(win),
            Event::Timer(SIZE_TIMER) => self.size_timer(win),
            Event::Timer(HANDOFF_TIMER) => self.handoff_timer(win),
            Event::Timer(ARRIVAL_TIMER) => self.arrival_timer(win),
            Event::Timer(HINT_TIMER) => self.hint_timer(win),
            Event::Timer(WATCH_TIMER) => {
                self.watch_timer(win);
                self.watch_transfers(win);
                self.tell_interrupted(win);
            }
            Event::Column(id, index) if (LIST..LABEL).contains(&id) => {
                let Some(&column) = COLUMNS.get(index) else {
                    return Ok(());
                };
                self.select(win, id);
                if id == self.list() && !self.pane().is_page() {
                    self.sort_column(win, column, true);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn key_with_modifiers(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> bool {
        let step = mods.alt && !mods.ctrl && !mods.shift && matches!(key, VK_LEFT | VK_RIGHT);
        if id == operations::NAME {
            if step {
                self.travel_at(win, key == VK_LEFT, None);
                return true;
            }
            return self.name_key(win, key);
        }
        if self.marquee.is_some() {
            if !matches!(key, VK_CONTROL | VK_SHIFT) {
                self.cancel_marquee(win);
            }
            return !matches!(key, VK_MENU | VK_TAB);
        }
        if self.hint.key(win, key) || self.committing() {
            return true;
        }
        if self.resize_key(win, key, id, mods) {
            return true;
        }
        if key == VK_F1 && mods.plain() || key == VK_P && mods.ctrl && mods.shift && !mods.alt {
            if let Err(error) = self.all_commands(win) {
                win.error(&win.why(&error.into()));
            }
            return true;
        }
        if self.cards_visible() && self.card_key(win, key, id, mods) {
            return true;
        }
        if self.dragging_saved() {
            self.cancel_saved_drag(win);
            return !matches!(key, VK_MENU | VK_TAB);
        }
        if self.dragging_pin() {
            self.cancel_pin_drag(win);
            return !matches!(key, VK_MENU | VK_TAB);
        }
        if key == VK_ESCAPE && self.handoff.is_some() {
            self.cancel_handoff(win);
            return true;
        }
        if key == VK_ESCAPE && self.arrival.is_some() {
            self.cancel_arrival(win);
            return true;
        }
        if self.tab_drag.is_some() {
            if matches!(key, VK_ESCAPE | VK_MENU | VK_TAB) {
                self.cancel_tab_drag(win);
            }
            return key != VK_MENU && key != VK_TAB;
        }
        if self.pin_key(win, key, id, mods)
            || mods.plain() && (self.side_key(win, key, id) || self.size_key(win, id, key))
        {
            return true;
        }
        if mods.plain() && id == OFFER_UNDO && self.offer_key(win, key) {
            return true;
        }
        if step {
            self.travel(win, key == VK_LEFT);
            return true;
        }
        let Modifiers { ctrl, alt, shift } = mods;
        if let Some(handled) = self.picture_key(win, key, id, mods) {
            return handled;
        }
        if let Some(handled) = self.facts_key(win, key, id, mods) {
            return handled;
        }
        if mods.plain()
            && (DETAIL_CLOSE..=DETAIL_LABEL).contains(&id)
            && self.details_key(win, id, key)
        {
            return true;
        }
        if self.saved_group().is_some()
            && let Some(handled) = self.saved_key(win, key, id, mods)
        {
            return handled;
        }
        if self.bin_shown()
            && let Some(handled) = self.bin_key(win, key, id, mods)
        {
            return handled;
        }
        if self.archive_shown()
            && let Some(handled) = self.browse_key(win, key, id, mods)
        {
            return handled;
        }
        if self.phone_shown()
            && let Some(handled) = self.phone_key(win, key, id, mods)
        {
            return handled;
        }
        if self.queue_shown()
            && let Some(handled) = self.queue_key(win, key, id, mods)
        {
            return handled;
        }
        let list = (LIST..LABEL).contains(&id);
        if list && shift && !alt && self.gallery_range_key(win, id, key, ctrl) {
            return true;
        }
        if alt && !ctrl && !shift && self.pane_shortcut(win, key, id) {
            return true;
        }
        if self.change_key(win, key, id, mods) {
            return true;
        }
        match key {
            VK_A if list && ctrl && !alt && !shift => self.select_all_rows(win, id),
            VK_A if list && ctrl && !alt => self.invert_rows(win, id),
            VK_2 | VK_6 if list && ctrl && shift && !alt && self.preview.is_none() => {
                self.switch_view(win, key == VK_2)
            }
            VK_RETURN if (list || self.cards.index(id).is_some()) && ctrl && shift && !alt => {
                if !self.open_elevated(win) {
                    return self.enter(win, id, alt);
                }
            }
            VK_RETURN => return self.enter(win, id, alt),
            VK_SPACE if alt => return false,
            VK_SPACE if matches!(id, FIND | ADDRESS | PREVIEW_PREV | PREVIEW_NEXT) => return false,
            VK_ESCAPE | VK_SPACE if self.preview.is_some() => self.leave_page(win),
            VK_ESCAPE if list && self.side_panel(win).is_some_and(|side| side.overlay) => {
                self.toggle_details(win);
            }
            VK_ESCAPE
                if id == FIND
                    || (self.tab().panes.len() > 1 && self.pane().searching && id != ADDRESS) =>
            {
                self.clear_filter(win);
            }
            VK_ESCAPE
                if id == ADDRESS
                    || (list && self.pane().draft.is_some() && self.pane().pending.is_none()) =>
            {
                self.finish_filter(win);
                let pane = self.pane_mut();
                pane.draft = None;
                if let Some(read) = &mut pane.pending {
                    read.address_edited = false;
                } else {
                    pane.message.clear();
                }
                self.sync(win);
                win.focus(self.content_focus());
            }
            VK_ESCAPE
                if self.pane().kind != KindFilter::All
                    || self.pane().label.is_some()
                    || self.pane().depth.active()
                    || self.pane().inside.is_some()
                    || self.pane().same.is_some()
                    || !self.pane().filter.is_empty()
                    || self.filter_pending =>
            {
                self.clear_filter(win);
            }
            VK_ESCAPE if self.pane().pending.is_some() => {
                self.pane_mut().cancel_read();
                self.pane_mut().message.clear();
                self.sync(win);
                self.layout(win);
            }
            VK_ESCAPE if self.tab().zoomed => self.action(win, ZOOM),
            VK_UP if alt => self.action(win, UP),
            VK_DOWN if alt && matches!(id, ADDRESS | PATH_MENU) => {
                if let Err(error) = self.path_menu(win, None) {
                    win.error(&win.why(&error.into()));
                }
            }
            VK_BACK if list => self.action(win, BACK),
            VK_F5 => self.action(win, REFRESH),
            VK_F6 => self.next_pane(win),
            _ if asks_address(key, mods) => self.edit_field(win, ADDRESS),
            VK_F if ctrl => self.edit_field(win, FIND),
            VK_T if ctrl && shift => self.reopen_tab(win),
            VK_T if ctrl => self.change(win, ADD_TAB),
            VK_PRIOR | VK_NEXT if ctrl && shift && !alt => {
                self.shift_tab(win, self.active, key == VK_NEXT);
            }
            VK_W if ctrl => self.change(win, CLOSE_TAB),
            VK_N if ctrl && self.pane().ready() => self.duplicate_window(win),
            VK_TAB if ctrl => self.change(win, if shift { PREV_TAB } else { NEXT_TAB }),
            VIRTUAL_KEY(0x31..=0x39) if ctrl && !shift && !alt => self.number_key(win, key),
            VK_H if ctrl => self.hidden_items(win),
            VK_SPACE if list && (ctrl || shift) => return false,
            VK_SPACE if list => self.preview(win),
            _ => return false,
        }
        true
    }
}
