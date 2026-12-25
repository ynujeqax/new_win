//! The pictures on the file cards of Favorites. Only the visible page reads
//! them, a few at a time, and they go together with the cards.
use super::*;
use crate::surface::Surface;
use new_win::native::local::image;
use std::{collections::HashMap, rc::Rc, sync::atomic::Ordering};

/// How many files are read at the same time.
const READS: usize = 4;

#[derive(Default)]
pub(crate) struct Pictures {
    /// Nothing is kept for a file that could not be read, and it is not tried
    /// again until F5.
    done: HashMap<String, Option<Rc<Surface>>>,
    jobs: Vec<(String, Token)>,
}

impl Pictures {
    pub(crate) fn busy(&self) -> bool {
        !self.jobs.is_empty()
    }

    pub(super) fn clear(&mut self) {
        for (_, token) in &self.jobs {
            token.store(true, Ordering::Relaxed);
        }
        self.done.clear();
    }

    pub(super) fn get(&self, target: &Target) -> Option<&Rc<Surface>> {
        self.done.get(&target.focus_key())?.as_ref()
    }
}

impl Drop for Pictures {
    fn drop(&mut self) {
        self.clear();
    }
}

impl Files {
    pub(crate) fn read_pictures(&mut self) {
        if self.saved.busy() {
            return;
        }
        let files: Vec<_> = self
            .visible_cards()
            .filter_map(|(_, row)| match &row.target {
                Target::Link(link) if image::can_preview(link.path()) && !link.is_directory() => {
                    Some((row.target.focus_key(), link.item()?.clone()))
                }
                _ => None,
            })
            .collect();
        let shown = |key: &String| files.iter().any(|(k, _)| k == key);
        self.pictures.done.retain(|key, _| shown(key));
        for (key, token) in &self.pictures.jobs {
            if !shown(key) {
                token.store(true, Ordering::Relaxed);
            }
        }
        for (key, item) in files {
            let reads = |(k, token): &(String, Token)| *k == key && !cancelled(token);
            if self.pictures.jobs.len() >= READS {
                break;
            }
            if self.pictures.done.contains_key(&key) || self.pictures.jobs.iter().any(reads) {
                continue;
            }
            let token = Token::default();
            let worker = token.clone();
            if self.jobs.submit(move || {
                let picture =
                    image::thumbnail_item(&item, image::THUMBNAIL_EDGE, || cancelled(&worker));
                Reply::CardPicture(worker, picture.map(|picture| picture.bitmap))
            }) {
                self.pictures.jobs.push((key, token));
            }
        }
    }

    pub(crate) fn picture_ready(
        &mut self,
        win: &Window,
        token: &Token,
        picture: io::Result<image::Bitmap>,
    ) {
        let jobs = &mut self.pictures.jobs;
        let Some(i) = jobs.iter().position(|(_, job)| Arc::ptr_eq(job, token)) else {
            return;
        };
        let (key, _) = jobs.remove(i);
        if !cancelled(token) {
            let surface = picture.ok().and_then(|p| Surface::from_image(&p));
            self.pictures.done.insert(key.clone(), surface.map(Rc::new));
        }
        if self.cards_visible() && !win.minimized() {
            for (n, row) in self.visible_cards() {
                if row.target.focus_key() == key {
                    self.draw_card(win, n, row);
                }
            }
            // The user may have paged while this file was being read.
            self.read_pictures();
        }
    }
}
