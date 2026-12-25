//! The real icons of programs and of the files that belong to one. A row shows
//! the line icon at once, the real one takes its place when it is ready.
use super::*;
use crate::surface::Surface;
use new_win::files::{Entry, FolderOrigin, KindFilter, labels};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::SystemTime,
};

/// Each has two pictures, and Windows gives a process 10 000 of them.
const LIMIT: usize = 256;
/// A shortcut to a lost place can take seconds, so a few reads run at once.
const JOBS: usize = 3;
const TOGETHER: usize = 8;
/// The largest icon of a tile. The hints and the details make it smaller.
const TILE: i32 = 96;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    /// Every program and every shortcut has an icon of its own.
    File(labels::Key, Option<SystemTime>),
    Kind(String),
}

impl Key {
    fn of(entry: &Entry, origin: FolderOrigin) -> Option<Self> {
        if entry.folder || entry.link {
            return None;
        }
        match entry.extension() {
            "exe" | "scr" | "lnk" | "url" => {
                Some(Self::File(labels::key_of(entry, origin)?, entry.modified))
            }
            // The design has signs of its own for these.
            "" | "pdf" | "csv" | "ini" | "toml" | "yaml" | "yml" => None,
            kind => match KindFilter::of(entry) {
                KindFilter::Images | KindFilter::Audio => None,
                _ => Some(Self::Kind(kind.into())),
            },
        }
    }
}

/// For a row and for a tile.
type Sign = [Rc<Surface>; 2];

#[derive(Default)]
struct Found {
    dpi: u32,
    // Nothing for a file that keeps its line icon.
    signs: HashMap<Key, Option<Sign>>,
}

thread_local! {
    static FOUND: RefCell<Found> = RefCell::default();
}

/// Only what is here already. Painting never reads a file.
pub(crate) fn sign(entry: &Entry, origin: FolderOrigin, tile: bool) -> Option<Rc<Surface>> {
    let key = Key::of(entry, origin)?;
    FOUND.with_borrow(|f| Some(f.signs.get(&key)?.as_ref()?[usize::from(tile)].clone()))
}

pub(crate) struct Signs {
    /// Most tests follow the other reads one by one.
    pub(in crate::workspace::files) on: bool,
    jobs: usize,
    reading: HashSet<Key>,
}

impl Default for Signs {
    fn default() -> Self {
        Self {
            on: !cfg!(test),
            jobs: 0,
            reading: HashSet::new(),
        }
    }
}

pub(crate) type Answer = Vec<(Key, Option<shell::Icon>)>;

impl Files {
    /// Read the icons of the rows in view that are not here yet.
    pub(in crate::workspace::files) fn refresh_signs(&mut self, win: &Window) {
        if !self.signs.on {
            return;
        }
        let tab = self.tab();
        let mut shown = HashSet::new();
        let mut wanted = Vec::new();
        for i in 0..tab.panes.len() {
            let n = (i + tab.active) % tab.panes.len();
            let p = &tab.panes[n];
            let Some((range, ..)) = self.visible_gallery(win, n) else {
                continue;
            };
            // The details keep the icon of a file that was scrolled away.
            let chosen = p.selected().and_then(|row| p.view.entry(row));
            shown.extend(chosen.and_then(|entry| Key::of(entry, p.view.origin())));
            for entry in range.filter_map(|row| p.view.entry(row)) {
                let Some(key) = Key::of(entry, p.view.origin()) else {
                    continue;
                };
                let asked = wanted.iter().any(|(other, _)| *other == key);
                if !asked && !self.signs.reading.contains(&key) {
                    wanted.push((key.clone(), entry.path(&p.location.path)));
                }
                shown.insert(key);
            }
        }
        FOUND.with_borrow_mut(|f| {
            if f.dpi != win.dpi() {
                f.dpi = win.dpi();
                f.signs.clear();
            }
            if f.signs.len() > LIMIT {
                f.signs.retain(|key, _| shown.contains(key));
            }
            wanted.retain(|(key, _)| !f.signs.contains_key(key));
        });
        let side = win.px(TILE);
        for some in wanted.chunks(TOGETHER) {
            if self.signs.jobs == JOBS {
                break;
            }
            let (keys, paths): (Vec<_>, Vec<_>) = some.iter().cloned().unzip();
            let asked = keys.clone();
            if self.jobs.submit(move || {
                let icons = shell::program_icons(&paths, side);
                Reply::Signs(side, keys.into_iter().zip(icons).collect())
            }) {
                self.signs.jobs += 1;
                self.signs.reading.extend(asked);
            }
        }
    }

    pub(in crate::workspace::files) fn signs_ready(
        &mut self,
        win: &Window,
        side: i32,
        answer: Answer,
    ) {
        self.signs.jobs -= 1;
        let current = side == win.px(TILE);
        let mut new = HashSet::new();
        FOUND.with_borrow_mut(|f| {
            for (key, icon) in answer {
                self.signs.reading.remove(&key);
                if current {
                    let sign = icon.and_then(|icon| {
                        let tile = Surface::from_icon(&icon)?;
                        Some([tile.shrunk(win.px(22))?, tile].map(Rc::new))
                    });
                    new.extend(sign.is_some().then(|| key.clone()));
                    f.signs.insert(key, sign);
                }
            }
        });
        if !new.is_empty() {
            for n in 0..self.tab().panes.len() {
                win.repaint(LIST + n as u16);
            }
            let p = self.pane();
            let chosen = p.entry().and_then(|e| Key::of(e, p.view.origin()));
            if chosen.is_some_and(|key| new.contains(&key)) {
                self.detail(win);
            }
        }
        self.refresh_signs(win);
    }
}
