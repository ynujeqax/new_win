//! Presentation state for a single local image or a page of a document.
use super::*;
use new_win::native::local::image::{Frame, Picture};
use std::{
    cell::{Cell, OnceCell},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
mod geometry;
mod map;
mod paint;
mod pair;
mod panel;
mod player;
pub(in crate::workspace) use geometry::{Layout, TOP, View, Zoom, contains};
pub(in crate::workspace) use map::{Map, Step};
pub(in crate::workspace) use paint::OPENING;
pub(in crate::workspace::controls) use paint::{CARD, around, outline};
pub(in crate::workspace) use pair::{MARK as COMPARE_MARK, Pair, Side};
pub(in crate::workspace) use player::{Player, art, fit, seconds, speed};

type Caption = (&'static str, &'static str);

/// A line of the details in both languages, so that a change of language does
/// not read the file again.
pub(in crate::workspace) struct Fact(pub Caption, pub [String; 2]);

impl Fact {
    pub fn plain(name: Caption, value: String) -> Self {
        Self(name, [value.clone(), value])
    }
}

/// What the kind of the file adds to the common details.
pub(in crate::workspace) struct Facts {
    /// The one line that a low window has room for.
    pub brief: Fact,
    pub rows: Vec<Fact>,
    /// A native field with the text lies over the card.
    pub text: bool,
}

/// "12 345", as both languages write long numbers here.
pub(in crate::workspace) fn counted(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (n, digit) in digits.chars().enumerate() {
        if n > 0 && (digits.len() - n).is_multiple_of(3) {
            out.push('\u{a0}');
        }
        out.push(digit);
    }
    out
}

/// The file as it was when it was read.
pub(in crate::workspace) type Version = (u64, Option<std::time::SystemTime>);

/// What does not depend on the content, all texts in both languages.
pub(in crate::workspace) struct Known {
    pub path: std::path::PathBuf,
    /// A folder, which has a map.
    pub folder: bool,
    pub icon: (&'static str, u32),
    pub kind: [String; 2],
    pub size: [String; 2],
    pub label: Option<([&'static str; 2], u32)>,
    pub created: Option<std::time::SystemTime>,
    /// The folder by its name.
    pub place: [String; 2],
}

pub(in crate::workspace) struct Canvas {
    /// Nothing when the content cannot be shown. `notice` tells why.
    picture: RefCell<Option<Picture>>,
    /// Nothing until the file has been read.
    facts: RefCell<Option<Facts>>,
    version: Version,
    /// The page on show, counted from zero, and their number.
    pub page: Cell<Option<(u32, u32)>>,
    pub name: String,
    known: Known,
    pub uk: Cell<bool>,
    pub layout: Cell<Layout>,
    pub zoom: Cell<Zoom>,
    pub notice: Cell<Option<(&'static str, &'static str)>>,
    /// The number of the file among those that can be shown, and of them all.
    pub among: Cell<(usize, usize)>,
    /// The focus is in the field that looks for words in the text.
    pub looking: Cell<bool>,
    /// The match on show and their number, when there is something to look for.
    pub matches: Cell<Option<(usize, usize)>>,
    /// The colour that was copied last.
    pub taken: Cell<Option<u32>>,
    /// How fast a sound will play that is still opened.
    pub speed: Cell<f64>,
    /// The program that opens the file. Nothing until Windows was asked, then
    /// nothing inside when there is none.
    pub program: RefCell<Option<Option<String>>>,
    /// The darker window around the card.
    pub behind: RefCell<Option<Rc<crate::surface::Surface>>>,
    /// The focus has been on another control. It starts here, where it needs
    /// no mark.
    left: Cell<bool>,
    /// What the last whole drawing left. A film changes only its own place.
    scratch: RefCell<Option<crate::surface::Surface>>,
    film: Cell<bool>,
    track_scratch: RefCell<Option<crate::surface::Surface>>,
    /// The file is closed together with the canvas.
    pub player: OnceCell<Player>,
    /// What takes the room in a folder.
    pub map: OnceCell<Map>,
    /// Two files that are compared, instead of one.
    pub pair: OnceCell<Pair>,
    /// The files of a folder that were counted so far.
    pub seen: RefCell<Option<Arc<AtomicU64>>>,
}

/// The control reaches the edges of the window, which still change its size.
pub(in crate::workspace) fn attach(hwnd: HWND) {
    unsafe {
        let _ = SetWindowSubclass(hwnd, Some(canvas_proc), 1, 0);
    }
}

unsafe extern "system" fn canvas_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        match msg {
            WM_NCHITTEST => {
                let window = GetParent(hwnd).unwrap_or_default();
                let code = crate::workspace::chrome::hit(window, l).0 as u32;
                if (HTLEFT..=HTBOTTOMRIGHT).contains(&code) {
                    return LRESULT(HTTRANSPARENT as isize);
                }
            }
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(hwnd, Some(canvas_proc), id);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

impl Canvas {
    pub fn new(
        picture: Option<Picture>,
        facts: Option<Facts>,
        version: Version,
        known: Known,
        layout: Layout,
        uk: bool,
    ) -> Self {
        Self {
            picture: RefCell::new(picture),
            facts: RefCell::new(facts),
            version,
            page: Cell::new(None),
            name: known
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            known,
            uk: Cell::new(uk),
            layout: Cell::new(layout),
            zoom: Cell::new(Zoom::Fit),
            notice: Cell::new(None),
            among: Cell::new((0, 0)),
            looking: Cell::new(false),
            matches: Cell::new(None),
            taken: Cell::new(None),
            speed: Cell::new(1.),
            program: RefCell::default(),
            behind: RefCell::default(),
            left: Cell::new(false),
            scratch: RefCell::default(),
            film: Cell::new(false),
            track_scratch: RefCell::default(),
            player: OnceCell::new(),
            map: OnceCell::new(),
            pair: OnceCell::new(),
            seen: RefCell::default(),
        }
    }
    pub fn path(&self) -> &std::path::Path {
        &self.known.path
    }

    /// What the card is about.
    pub fn title(&self) -> String {
        match (self.map.get(), self.pair.get()) {
            (Some(map), _) => map.title(),
            (_, Some(pair)) => pair.title(),
            _ => self.name.clone(),
        }
    }

    pub fn folder(&self) -> bool {
        self.known.folder
    }

    pub fn file_version(&self) -> Version {
        self.version
    }

    /// Whether there is any content, so that a notice is only a remark.
    pub fn alive(&self) -> bool {
        self.shown() || self.text() || self.player.get().is_some() || self.mapped()
    }

    /// Whether a map is on show. An empty folder has none.
    pub fn mapped(&self) -> bool {
        self.map.get().is_some_and(|map| !map.empty())
    }

    /// Whether a native field with text lies over the canvas.
    pub fn text(&self) -> bool {
        let facts = self.facts.borrow();
        facts.as_ref().is_some_and(|facts| facts.text)
    }

    pub fn describe(&self, facts: Facts) {
        self.facts.replace(Some(facts));
    }

    pub fn shown(&self) -> bool {
        self.picture.borrow().is_some()
    }

    /// "3 / 20", nothing for the only file.
    pub fn place(&self) -> String {
        match self.among.get() {
            (_, 0 | 1) => String::new(),
            (number, count) => format!("{number} / {count}"),
        }
    }

    /// The room between the arrows, in units of the card. It is the same for
    /// every file of the folder, so the arrows stay under the mouse.
    pub fn place_width(&self) -> i32 {
        match self.among.get().1 {
            0 | 1 => 0,
            count => (2 * count.to_string().len() as i32 + 3) * 7 + 12,
        }
    }

    /// Changes the image itself. The view starts again from the whole.
    pub fn rotate(&self, right: bool) -> bool {
        let mut picture = self.picture.borrow_mut();
        let turned = picture.as_mut().is_some_and(|p| p.rotate(right).is_ok());
        if turned {
            self.zoom.set(Zoom::Fit);
        }
        turned
    }

    /// The pictures that follow the first one, when there are any.
    pub fn play(&self) -> Option<std::sync::mpsc::Receiver<Frame>> {
        let film = self.picture.borrow_mut().as_mut()?.film.take()?;
        let frames = film.play();
        self.film.set(frames.is_some());
        frames
    }

    /// The next picture of the film. False when nothing can show it.
    pub fn advance(&self, frame: Frame) -> bool {
        let mut picture = self.picture.borrow_mut();
        picture.as_mut().is_some_and(|p| p.show(frame).is_ok())
    }

    /// The part of the picture that is on show.
    pub fn image_area(&self) -> RECT {
        let view = self.view();
        let mut shown = RECT::default();
        let _ = unsafe { IntersectRect(&mut shown, &view.image(self.zoom.get()), &view.area) };
        shown
    }

    /// The image for other programs, see `Picture::dib`.
    pub fn dib(&self) -> Option<Vec<u8>> {
        self.picture.borrow().as_ref()?.dib().ok()
    }

    pub fn turn(&self, picture: Picture, facts: Facts, page: (u32, u32)) {
        self.picture.replace(Some(picture));
        self.facts.replace(Some(facts));
        self.page.set(Some(page));
    }

    pub fn brief(&self) -> String {
        let facts = self.facts.borrow();
        let own = usize::from(self.uk.get());
        facts
            .as_ref()
            .map_or(String::new(), |facts| facts.brief.1[own].clone())
    }

    pub fn view(&self) -> View {
        let picture = self.picture.borrow();
        let (w, h) = picture.as_ref().map_or((1, 1), |p| p.bitmap.source);
        let (w, h) = self.common((w, h));
        View {
            area: self.layout.get().viewport(),
            width: w as i32,
            height: h as i32,
        }
    }

    pub fn percent(&self) -> String {
        let percent = self.view().scale(self.zoom.get()) * 100.;
        if percent < 10. {
            format!("{percent:.1}%")
        } else {
            format!("{percent:.0}%")
        }
    }
}

#[cfg(test)]
mod tests;
