//! Keep a bounded working set for current on-screen views. A few reads run
//! at the same time, so that the pictures of a folder come together. Recompute
//! the next requests after every completion rather than growing a queue when
//! the user scrolls rapidly.
use super::*;
use crate::surface::Surface;
use new_win::{
    files::FolderOrigin,
    native::local::{Listed, image, media, pdf},
    start::paths::Item,
};
use std::{
    collections::{HashMap, HashSet},
    rc::{Rc, Weak},
    sync::atomic::Ordering,
};

// One extra slot can remain visible in Details after scrolling the gallery.
const MAX_TILES: usize = 256 - 1;
const CACHE_BYTES: usize = 48 * 1024 * 1024 - 6 * (DETAIL_EDGE as usize).pow(2);

/// Decoded size for the pictures of the list view and its hint.
const ROW_EDGE: u32 = 96;
/// The same for the picture beside the list.
const DETAIL_EDGE: u32 = 448;

fn image_budget(capacities: &[usize]) -> (usize, u32) {
    let quota = MAX_TILES / capacities.len().max(1);
    // Account for every visible pane. Use the full viewport capacity so
    // scrolling to a short final line does not change resolution.
    let slots = capacities
        .iter()
        .map(|n| (*n).min(quota))
        .sum::<usize>()
        .max(1);
    // A picture that covers its square is at most half as large again.
    let edge = ((CACHE_BYTES / 6 / slots).isqrt() as u32).min(image::THUMBNAIL_EDGE);
    (quota, edge)
}

#[derive(Clone)]
pub(crate) struct Tile {
    pub(crate) surface: Rc<Surface>,
    pub(crate) dimensions: (u32, u32),
    pub(crate) encoding: image::Encoding,
    edge: u32,
}

type Cached = std::result::Result<Tile, io::ErrorKind>;

#[derive(Clone, Default)]
pub(crate) struct Cache {
    edge: u32,
    // A negative result prevents a corrupt file from being retried on paint.
    images: HashMap<usize, Cached>,
    /// Read for tiles of another size. They stay until the new ones come.
    stale: HashSet<usize>,
}

impl Cache {
    /// Keep the images whose source still exists in a new listing, and those of
    /// `old` sources until they are read again.
    pub(crate) fn carried(
        &self,
        kept: impl Fn(usize) -> Option<usize>,
        old: impl Fn(usize) -> Option<usize>,
    ) -> Self {
        let mut stale: HashSet<_> = self.stale.iter().filter_map(|&i| kept(i)).collect();
        let images = self.images.iter().filter_map(|(&i, image)| {
            let place = kept(i).or_else(|| old(i).inspect(|&place| _ = stale.insert(place)))?;
            Some((place, image.clone()))
        });
        Self {
            edge: self.edge,
            images: images.collect(),
            stale,
        }
    }

    pub(crate) fn get(&self, source: usize) -> Option<Rc<Surface>> {
        Some(self.images.get(&source)?.as_ref().ok()?.surface.clone())
    }
}

/// A gallery tile and the one selected item can share the same surface.
/// Use the immutable listing and source index, never a display row alone.
/// A filter makes a new view of the same listing, and the picture stays.
struct Selected {
    owner: std::sync::Weak<Listing>,
    source: usize,
    result: Cached,
}

pub(crate) enum DetailImage {
    None,
    Reading,
    Done(Cached),
}

struct Job {
    owner: Weak<Directory>,
    source: usize,
    edge: u32,
    token: Token,
}

impl Job {
    fn reads(&self, view: &Rc<Directory>, source: usize, edge: u32) -> bool {
        self.edge == edge && self.source == source && self.owner.as_ptr() == Rc::as_ptr(view)
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.token.store(true, Ordering::Relaxed);
    }
}

pub(crate) struct Queue {
    /// A cancelled read keeps its place until it returns.
    jobs: Vec<Job>,
    pub(in crate::workspace::files) limit: usize,
    shown: Vec<Weak<Directory>>,
    selected: Option<Selected>,
}

impl Default for Queue {
    fn default() -> Self {
        Self {
            jobs: Vec::new(),
            // Most tests follow the reads one by one.
            limit: if cfg!(test) { 1 } else { 4 },
            shown: Vec::new(),
            selected: None,
        }
    }
}

impl Queue {
    pub(crate) fn busy(&self) -> bool {
        self.running() || !self.shown.is_empty()
    }

    pub(crate) fn running(&self) -> bool {
        !self.jobs.is_empty()
    }
}

impl Files {
    /// The file of a local folder is on show together with its details.
    pub(in crate::workspace::files) fn reads_details(&self, win: &Window) -> bool {
        let p = self.pane();
        !win.minimized()
            && p.ready()
            && p.view.multiple()
            && (self.metadata_visible(win) || self.facts_wanted())
            && self.handoff.is_none()
            && matches!(p.location.listing.origin, FolderOrigin::Local(_))
    }

    fn detail_source(&self, win: &Window) -> Option<usize> {
        let p = self.pane();
        let row = p.selected()?;
        if !self.reads_details(win) || !image::supported(p.entry()?) {
            return None;
        }
        if p.search_item().is_none() {
            p.listed()?.item()?;
        }
        p.view.index(row)
    }

    fn selected_tile(&self, source: usize) -> Option<&Cached> {
        let saved = self.thumbnails.selected.as_ref()?;
        let listing = Arc::as_ptr(self.pane().view.listing());
        (saved.source == source && saved.owner.as_ptr() == listing).then_some(&saved.result)
    }

    // A selected file may re-enter the viewport. Reuse its exact raster
    // only if it fits this gallery slot and doesn't need a larger decode.
    fn reusable(&self, source: usize, edge: u32) -> Option<Cached> {
        let result = self.selected_tile(source)?;
        if let Ok(tile) = result {
            let (w, h) = tile.dimensions;
            if tile.edge != w.max(h).min(image::Room::Cover(edge).longest((w, h))) {
                return None;
            }
        }
        Some(result.clone())
    }

    pub(in crate::workspace::files) fn detail_image(&self, win: &Window) -> DetailImage {
        let source = self.detail_source(win);
        if let Some(result) = source.and_then(|i| self.selected_tile(i)) {
            return DetailImage::Done(result.clone());
        }
        if source.is_some() || self.thumbnails.selected.is_some() || self.thumbnails.running() {
            // Selection and layout can change together. Defer work until
            // the native list has its final owner and selection.
            crate::workspace::window::emit(Event::GalleryViewport);
        }
        if let Some(i) = source {
            let view = &self.pane().view;
            if self.pane().gallery
                && let Some(tile) = view.thumbnails.borrow().images.get(&i)
            {
                return DetailImage::Done(tile.clone());
            }
            return DetailImage::Reading;
        }
        DetailImage::None
    }

    pub(in crate::workspace::files) fn refresh_cached_views(&mut self, win: &Window) {
        if self.thumbnails.busy() || self.thumbnails.selected.is_some() {
            self.refresh_thumbnails(win);
        }
    }

    pub(super) fn visible_gallery(
        &self,
        win: &Window,
        n: usize,
    ) -> Option<(std::ops::Range<usize>, u32, usize)> {
        let id = LIST + n as u16;
        let p = self.tab().panes.get(n)?;
        if !p.ready()
            || !p.view.multiple()
            || !matches!(p.location.listing.origin, FolderOrigin::Local(_))
            || self.preview.is_some()
            || win.minimized()
            || !win.tab_stop(id)
        {
            return None;
        }
        let hwnd = win.child(id);
        let count = p.view.len();
        if !p.gallery {
            let capacity = win.full_rows(id) + 1;
            let start = win.first_row(id).min(count);
            let range = start..(start + capacity).min(count);
            return Some((range, ROW_EDGE, capacity.min(count)));
        }
        let grid = grid(hwnd)?;
        Some((
            grid.viewport(hwnd, p.view.len()),
            grid.edge(),
            grid.capacity(hwnd).min(p.view.len()),
        ))
    }

    pub(in crate::workspace::files) fn refresh_thumbnails(&mut self, win: &Window) {
        if matches!(self.preview, Some(Preview::Picture(_))) && !win.minimized() && !win.filled() {
            // The folder is drawn again behind the card in another size.
            for job in &self.thumbnails.jobs {
                job.token.store(true, Ordering::Relaxed);
            }
            return;
        }
        let selected = self.detail_source(win).filter(|_| {
            (win.tab_stop(self.list()) || self.facts_wanted())
                && win.selection(self.list()) == self.pane().selected()
        });
        if selected.is_none_or(|i| self.selected_tile(i).is_none()) {
            self.thumbnails.selected = selected.and_then(|source| {
                let view = &self.pane().view;
                if !self.pane().gallery {
                    return None;
                }
                Some(Selected {
                    owner: Arc::downgrade(view.listing()),
                    source,
                    result: view.thumbnails.borrow().images.get(&source)?.clone(),
                })
            });
        }
        let mut shown = Vec::new();
        let mut wanted = Vec::new();
        let mut capacities = [0usize; 4];
        let tab = self.tab();
        // Prefer the active pane. A very large desktop must still have a
        // bounded number of simultaneously resident device contexts.
        for i in 0..tab.panes.len() {
            let n = (i + tab.active) % tab.panes.len();
            if let Some((range, side, capacity)) = self.visible_gallery(win, n) {
                capacities[wanted.len()] = capacity;
                shown.push(Rc::downgrade(&tab.panes[n].view));
                wanted.push((n, range, side));
            }
        }
        let (quota, max_edge) = image_budget(&capacities[..wanted.len()]);
        let active_view = &tab.panes[tab.active].view;
        // The picture of the details comes first.
        let mut next: Vec<_> = selected
            .filter(|_| self.thumbnails.selected.is_none() && !self.passing)
            .map(|source| (tab.active, source, DETAIL_EDGE))
            .into_iter()
            .collect();
        let detail = |j: &Job| {
            selected == Some(j.source)
                && (tab.pane().gallery || j.edge > ROW_EDGE)
                && j.owner.as_ptr() == Rc::as_ptr(active_view)
                && !cancelled(&j.token)
        };
        let mut current: Vec<_> = self.thumbnails.jobs.iter().map(detail).collect();
        if current.contains(&true) {
            next.clear();
        }
        let details = next.len();
        for (n, range, side) in wanted {
            let p = &tab.panes[n];
            let edge = side.next_multiple_of(64).min(max_edge);
            if n == tab.active
                && p.gallery
                && let Some((_, _, requested)) = next[..details].first_mut()
            {
                *requested = edge;
            }
            let mut cache = p.view.thumbnails.borrow_mut();
            // While the thumb of the slider moves, sizes only pass by.
            let edge = if self.tiles.dragged() && cache.edge > ROW_EDGE {
                cache.edge
            } else {
                edge
            };
            if cache.edge != edge {
                if cache.edge > ROW_EDGE && edge > ROW_EDGE {
                    cache.stale = cache.images.keys().copied().collect();
                } else {
                    cache.images.clear();
                    cache.stale.clear();
                }
                cache.edge = edge;
            }
            let mut visible = HashSet::new();
            let mut restored = false;
            // The covers of everything else come after the pictures themselves.
            let picture = |row: &usize| p.view.entry(*row).is_some_and(image::supported);
            let covered = |row: &usize| p.gallery && p.view.takes_cover(*row);
            for row in range.clone().filter(picture).chain(range.filter(covered)) {
                if visible.len() >= quota {
                    break;
                }
                let Some(source) = p.view.index(row) else {
                    continue;
                };
                visible.insert(source);
                if cache.images.contains_key(&source) && !cache.stale.contains(&source) {
                    continue;
                }
                if n == tab.active
                    && let Some(value) = self.reusable(source, edge)
                {
                    restored = value.is_ok();
                    cache.stale.remove(&source);
                    cache.images.insert(source, value);
                    continue;
                }
                let reads = |j: &Job| j.reads(&p.view, source, edge) && !cancelled(&j.token);
                if let Some(i) = self.thumbnails.jobs.iter().position(reads) {
                    current[i] = true;
                } else if next.len() < self.thumbnails.limit + details
                    && !next[..details].contains(&(n, source, edge))
                {
                    next.push((n, source, edge));
                }
            }
            cache.images.retain(|k, _| visible.contains(k));
            cache.stale.retain(|k| visible.contains(k));
            drop(cache);
            if restored {
                win.repaint(LIST + n as u16);
            }
        }
        for old in std::mem::replace(&mut self.thumbnails.shown, shown) {
            if !self.thumbnails.shown.iter().any(|v| v.ptr_eq(&old))
                && let Some(view) = old.upgrade()
            {
                view.thumbnails.borrow_mut().images.clear();
            }
        }
        for (job, current) in self.thumbnails.jobs.iter().zip(current) {
            if !current {
                job.token.store(true, Ordering::Relaxed)
            }
        }
        for (n, source, edge) in next {
            if self.thumbnails.jobs.len() >= self.thumbnails.limit {
                break;
            }
            self.read_thumbnail(win, n, source, edge);
        }
    }

    fn read_thumbnail(&mut self, win: &Window, n: usize, source: usize, edge: u32) {
        let p = &self.tab().panes[n];
        let folder = p.location.path.clone();
        let listing = p.location.listing.clone();
        let found = p.found(source).cloned();
        let entry = p.view.listing().entries.get(source);
        let cover = entry.is_some_and(|e| !image::supported(e));
        let read = move |item: &Item, stop: &dyn Fn() -> bool| {
            // The cover stands in a folder that takes half of the tile.
            if item.is_directory() {
                return image::cover(item, edge / 2, stop);
            }
            match media::kind(item.path()) {
                Some(_) => media::cover(item, edge, stop),
                None => pdf::cover(item, edge, stop).map(|page| image::Thumbnail {
                    bitmap: page.picture.bitmap,
                    encoding: page.picture.encoding,
                }),
            }
        };
        let token = Token::default();
        let job = Job {
            owner: Rc::downgrade(&p.view),
            source,
            edge,
            token: token.clone(),
        };
        if self.jobs.submit(move || {
            let stop = || cancelled(&token);
            let result = match found {
                Some(item) if cover => read(&item, &stop),
                Some(item) => image::thumbnail_item(&item, edge, stop),
                None if cover => Listed::new(&folder, &listing, source)
                    .and_then(|listed| listed.item())
                    .ok_or(io::ErrorKind::Unsupported.into())
                    .and_then(|item| read(&item, &stop)),
                None => image::thumbnail_with_info(&folder, &listing, source, edge, stop),
            };
            Reply::Thumbnail(token, result)
        }) {
            self.thumbnails.jobs.push(job);
        } else {
            self.publish_thumbnail(win, job, Err(io::ErrorKind::ResourceBusy));
        }
    }

    pub(in crate::workspace::files) fn thumbnail_ready(
        &mut self,
        win: &Window,
        token: &Token,
        image: io::Result<image::Thumbnail>,
    ) {
        let jobs = &mut self.thumbnails.jobs;
        let Some(i) = jobs.iter().position(|j| Arc::ptr_eq(&j.token, token)) else {
            return;
        };
        let job = jobs.remove(i);
        self.publish_thumbnail(win, job, image.map_err(|e| e.kind()));
        self.refresh_thumbnails(win);
    }

    fn publish_thumbnail(
        &mut self,
        win: &Window,
        job: Job,
        image: std::result::Result<image::Thumbnail, io::ErrorKind>,
    ) {
        if cancelled(&job.token) {
            return;
        }
        let Some(n) = self
            .tab()
            .panes
            .iter()
            .position(|p| Rc::as_ptr(&p.view) == job.owner.as_ptr())
        else {
            return;
        };
        let owner = &self.tab().panes[n].view;
        let selected = n == self.tab().active
            && (self.pane().gallery || job.edge > ROW_EDGE)
            && self.detail_source(win) == Some(job.source)
            && win.selection(self.list()) == self.pane().selected();
        let shown = self
            .visible_gallery(win, n)
            .filter(|_| owner.thumbnails.borrow().edge == job.edge)
            .and_then(|(mut rows, _, _)| rows.find(|&row| owner.index(row) == Some(job.source)));
        if !selected && shown.is_none() {
            return;
        }
        let result = image.and_then(|image| {
            let surface = Surface::from_image(&image.bitmap).ok_or(io::ErrorKind::OutOfMemory)?;
            Ok(Tile {
                surface: Rc::new(surface),
                dimensions: image.bitmap.source,
                encoding: image.encoding,
                edge: image.bitmap.width.max(image.bitmap.height),
            })
        });
        if let Some(row) = shown {
            let mut cache = owner.thumbnails.borrow_mut();
            cache.stale.remove(&job.source);
            let before = cache.images.insert(job.source, result.clone());
            drop(cache);
            let list = win.child(LIST + n as u16);
            if result.is_ok() && self.tab().panes[n].gallery && !matches!(before, Some(Ok(_))) {
                controls::gallery::arrive(list, row);
            } else if result.is_ok() {
                controls::gallery::repaint(list, row);
            }
        }
        if selected {
            self.thumbnails.selected = Some(Selected {
                owner: Arc::downgrade(owner.listing()),
                source: job.source,
                result,
            });
            win.turn_page();
            self.detail(win);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_pixel_budget_is_shared_across_all_visible_panes() {
        for n in 1..=4 {
            for capacity in [1, 8, 24, 64, 120, 200, 100_000] {
                let panes = [capacity, capacity / 2 + 1, capacity, capacity];
                let (quota, edge) = image_budget(&panes[..n]);
                let slots = panes[..n].iter().map(|&k| k.min(quota)).sum::<usize>();
                assert!(slots <= MAX_TILES);
                assert!(slots * 6 * (edge as usize).pow(2) <= CACHE_BYTES);
                // So many tiles fit on a screen only when they are smaller than this.
                assert!((175..=image::THUMBNAIL_EDGE).contains(&edge));
            }
        }
        assert_eq!(image_budget(&[9]).1, 512);
    }
}
