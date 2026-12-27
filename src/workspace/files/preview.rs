//! Text, images and link attributes share one worker slot. Ordinary folder
//! properties use the listing, without invoking a file handler.
use super::*;
use crate::{
    surface::Surface,
    workspace::{
        chrome::{Area, MENU, Parts, cast, still},
        controls::{
            Button, high_contrast,
            picture::{Layout, TOP},
        },
    },
};
use new_win::native::tasks;
use std::{cell::RefCell, rc::Rc};
use windows::Win32::{
    Foundation::RECT,
    Graphics::Gdi::InvalidateRect,
    UI::WindowsAndMessaging::{MSG, PM_NOREMOVE, PeekMessageW, WM_KEYDOWN},
};
mod about;
mod film;
mod links;
mod map;
mod pages;
mod pair;
mod picture;
mod player;
mod properties;
mod sum;
mod text;
pub(super) use about::{About, Beside, FIRST, Found, Kind, Read, usual};
pub(super) use links::Attributes;
use links::LinkProperties;
pub(super) use pages::Document;
pub(super) use pair::Both;
use pair::One;
pub(super) use player::Opened;
pub(super) use properties::{View, grouped};
pub(super) use sum::News;
pub(super) use text::Sheet;

pub(super) enum Preview {
    /// The card of a file, from the moment it is asked for.
    Picture(Box<picture::State>),
    Properties,
    Link(Box<LinkProperties>),
    Saved(new_win::files::bookmarks::Collection),
    Bin,
    Transfers,
    Archive,
    Phone,
}

impl Preview {
    fn token(&self) -> Option<&Token> {
        match self {
            Self::Picture(state) => state.loading.as_ref(),
            Self::Link(view) => Some(&view.token),
            _ => None,
        }
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        if let Some(token) = self.token() {
            token.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// The folder under a card, for one size and look of the window.
pub(super) struct Behind {
    look: (Area, u32, bool),
    /// Without a shadow, for a card that changes its height.
    bare: Option<Surface>,
    /// With the shadow of the card in this place.
    image: RefCell<Option<(RECT, Rc<Surface>)>>,
}

impl Behind {
    fn card(&self) -> Option<RECT> {
        self.image.borrow().as_ref().map(|(card, _)| *card)
    }

    fn under(&self, card: RECT, dpi: u32) -> Option<Rc<Surface>> {
        let mut image = self.image.borrow_mut();
        if let Some(bare) = &self.bare
            && image.as_ref().is_none_or(|(area, _)| *area != card)
        {
            let (pixels, w, h) = bare.pixels();
            let mut next = Surface::new(w as i32, h as i32)?;
            next.pixels_mut().copy_from_slice(pixels);
            cast(&mut next, card, dpi)?;
            *image = Some((card, Rc::new(next)));
        }
        image.as_ref().map(|(_, image)| image.clone())
    }
}

/// Leaves only the tabs, the button that closes the card and what `keeps`
/// names, over a darker window.
fn veil(win: &Window, keeps: impl Fn(u16) -> bool) {
    win.hide_matching(|id| {
        // The window frame has the highest identifiers.
        id < MENU - 1
            && !keeps(id)
            && !matches!(
                id,
                PREVIEW_BUTTON | ADD_TAB | PREV_TAB | NEXT_TAB | TAB..TAB_X_END
            )
    });
    let (w, h) = win.size();
    let area = Area {
        w,
        h,
        x: 10,
        width: w - 20,
        rail: false,
    };
    let parts = Parts {
        separator: TOP,
        ..Default::default()
    };
    win.frame(area, parts);
    win.veil();
}

type Caption = (&'static str, &'static str);

/// A part of the card.
fn repaint(win: &Window, area: RECT) {
    let _ = unsafe { InvalidateRect(Some(win.child(PICTURE)), Some(&area), false) };
}

/// An arrow is held, so what is asked for now is only on the way.
fn key_waits() -> bool {
    let mut msg = MSG::default();
    unsafe { PeekMessageW(&mut msg, None, WM_KEYDOWN, WM_KEYDOWN, PM_NOREMOVE) }.as_bool()
}

fn archived(path: &Path) -> bool {
    matches!(about::Kind::of(path), Some(about::Kind::Archive))
}

impl Files {
    /// Draws what is under the card again when the window has changed.
    /// `shown` when the folder is still on the display. A card without a place
    /// casts its shadow later.
    fn look_behind(&mut self, win: &Window, shown: bool, card: Option<RECT>) {
        if win.filled() || !tasks::shown(win.handle) || high_contrast() {
            return;
        }
        let look = (self.area(win), win.dpi(), win.uk());
        if self.behind.as_ref().is_some_and(|b| b.look == look) {
            return;
        }
        let image = if shown {
            still(win, true)
        } else {
            // The folder takes the window for a moment, but not the display.
            win.turn_page();
            self.facts.aside = self.facts_shown();
            let (preview, focus) = (self.preview.take(), win.focused());
            self.layout(win);
            let image = still(win, false);
            self.preview = preview;
            self.facts.aside = false;
            if focus != 0 && focus != win.focused() {
                win.focus(focus);
            }
            image
        };
        self.behind = image.and_then(|mut image| {
            let (bare, image) = match card {
                None => (Some(image), None),
                Some(card) => {
                    cast(&mut image, card, win.dpi())?;
                    (None, Some((card, Rc::new(image))))
                }
            };
            let image = RefCell::new(image);
            Some(Behind { look, bare, image })
        });
    }

    fn previewable(&self, row: usize) -> bool {
        let view = &self.pane().view;
        view.entry(row).is_some_and(|e| !e.link)
            || view
                .links
                .get(row)
                .is_some_and(|row| row.file().is_some() || row.place().is_some())
    }

    /// Whether the look at the chosen row is one at a folder.
    pub(super) fn maps_selection(&self) -> bool {
        let row = self.pane().selected();
        self.can_preview_selection() && row.is_some_and(|row| self.is_place(row))
    }

    pub(super) fn can_show_properties(&self) -> bool {
        self.pane().ready()
            && (self.pane().grouped()
                || self.pane().entry().is_some()
                || !self.saved.busy() && self.page_pin().is_some())
    }

    pub(super) fn properties(&mut self, win: &Window) {
        let settled = if self.pane().grouped() {
            self.group_matches(win)
        } else {
            self.settle_selection(win)
        };
        if !settled || !self.can_show_properties() {
            return;
        }
        let link = match self.page_pin() {
            Some(pin) => match pin.resolve() {
                None => return,
                item => item,
            },
            None => self.pane().search_item().cloned(),
        };
        self.look_behind(win, true, None);
        win.turn_page();
        self.facts = View::default();
        self.preview = Some(match link {
            Some(item) => Preview::Link(Box::new(LinkProperties::new(item))),
            None => Preview::Properties,
        });
        self.layout(win);
        win.focus(PROPERTIES);
        self.request_preview(win);
        self.measure_facts(win);
        // Most facts are read before anyone could notice their empty places.
        if tasks::held(win.handle) {
            self.await_choice(win);
            self.settle(win, READING, |f, _| {
                matches!(f.preview, Some(Preview::Link(_))) && f.preview_job.is_some()
            });
            if let Some(card) = self.behind.as_ref().and_then(Behind::card) {
                win.card_comes(card);
            }
        }
    }

    pub(super) fn can_preview_selection(&self) -> bool {
        let pane = self.pane();
        pane.ready()
            && (!pane.is_page() || !self.saved.busy())
            && pane.selected().is_some_and(|n| self.previewable(n))
    }

    pub(super) fn preview(&mut self, win: &Window) {
        if self.preview.is_some() {
            return self.leave_page(win);
        }
        if self.group_matches(win)
            && let Some(pair) = self.chosen_pair()
        {
            return self.begin_preview(win, None, Some(pair));
        }
        if !self.settle_selection(win) || !self.can_preview_selection() {
            return;
        }
        let pane = self.pane();
        if self.cards_visible() {
            // Keep the native selection in sync for stepping while the
            // grid is hidden, without updating a list on every arrow key.
            pane.render_table(win, self.list());
        }
        self.begin_preview(win, None, None);
    }

    fn adjacent_file(&self, forward: bool) -> Option<usize> {
        let pane = self.pane();
        let row = pane.selected()?;
        // Folders have each other for neighbours, and files too.
        let folder = self.is_place(row);
        let available = |n: &usize| self.previewable(*n) && self.is_place(*n) == folder;
        if forward {
            (row + 1..pane.view.len()).find(available)
        } else {
            (0..row).rev().find(available)
        }
    }

    pub(super) fn step_preview(&mut self, win: &Window, forward: bool) {
        if !matches!(self.preview, Some(Preview::Picture(_)))
            || self.pane().pending.is_some()
            || self.pane().selected() != win.selection(self.list())
        {
            return;
        }
        if let Some(row) = self.adjacent_file(forward) {
            self.show_row(win, row, None);
        }
    }

    fn show_row(&mut self, win: &Window, row: usize, remark: Option<Caption>) {
        self.pane_mut().select_one(Some(row));
        win.rows(self.list(), self.pane().view.clone(), Some(row), true);
        self.begin_preview(win, remark, None);
    }

    /// Moves the file on show to the Recycle Bin. The next one comes at once,
    /// so nothing holds the first one any more.
    pub(super) fn recycle_shown(&mut self, win: &Window) {
        const GONE: Caption = (
            "The deleted file is in the Recycle Bin, Ctrl+Z brings it back",
            "Видалений файл у Кошику, Ctrl+Z поверне його",
        );
        let pane = self.pane();
        let Some(row) = pane.selected().filter(|_| self.can_recycle_shown()) else {
            return;
        };
        let Some(source) = pane.source(row) else {
            return;
        };
        // Such a list is made anew after every change, as without the look.
        let whole = pane.depth.active() || pane.same.is_some();
        let next = self
            .adjacent_file(true)
            .or_else(|| self.adjacent_file(false))
            .filter(|_| !whole);
        if let Some(next) = next {
            self.watch.follow = true;
            self.show_row(win, next, Some(GONE));
        } else {
            self.pane_mut().select_one(Some(row));
            win.rows(self.list(), self.pane().view.clone(), Some(row), true);
            self.end_preview(win);
        }
        self.submit_change(
            win,
            vec![source],
            shell::operations::Change::Recycle,
            None,
            None,
        );
        if self.operations.idle() {
            self.forget_remark(win);
        }
    }

    pub(super) fn can_recycle_shown(&self) -> bool {
        let pane = self.pane();
        !pane.is_page() && pane.ready() && pane.selected().is_some() && self.shown_pair().is_none()
    }

    fn shown_pair(&self) -> Option<&[Item; 2]> {
        match &self.preview {
            Some(Preview::Picture(state)) => state.pair.as_ref(),
            _ => None,
        }
    }

    /// The last file that went from this folder to the Recycle Bin is back and
    /// on show again.
    pub(super) fn bring_back(&mut self, win: &Window) {
        if self.can_recycle_shown()
            && !self.pane().depth.active()
            && self.operations.recycled_last(&self.pane().location.path)
        {
            self.watch.follow = true;
            self.change_files(win, operations::UNDO);
        }
    }

    /// The folder was read again under the look.
    pub(super) fn follow_look(&mut self, win: &Window) {
        if let Some(items) = self.shown_pair() {
            if !self.keeps_pair(items) {
                self.end_preview(win);
            }
            return;
        }
        let back = self.watch.back.take();
        let view = &self.pane().view;
        let back = back.and_then(|name| {
            let named = |row: &usize| view.entry(*row).is_some_and(|e| e.name == *name);
            (0..view.len()).find(named)
        });
        if let Some(row) = back.filter(|&row| self.previewable(row)) {
            self.show_row(win, row, None);
        } else if self.can_preview_selection() {
            self.enable_steps(win);
            win.repaint(PICTURE);
        } else {
            self.end_preview(win);
        }
    }

    fn enable_steps(&self, win: &Window) {
        win.enable(PREVIEW_PREV, self.adjacent_file(false).is_some());
        win.enable(PREVIEW_NEXT, self.adjacent_file(true).is_some());
    }

    /// `remark` is about the file that was on show before. With a `pair` both
    /// files are compared, whatever is chosen in the list.
    fn begin_preview(&mut self, win: &Window, remark: Option<Caption>, pair: Option<[One; 2]>) {
        self.cancel_picture_drag(win);
        self.set_full(win, false);
        let first = self.preview.is_none();
        if first {
            let card = Layout::new(win.size(), win.dpi(), false).outline();
            self.look_behind(win, true, Some(card));
        }
        match self.behind.as_ref().and_then(Behind::card) {
            Some(card) if first => win.card_comes(card),
            _ => win.turn_page(),
        }
        win.text(PREVIEW, "");
        // Whoever looked for a file by its contents looks for the place in it.
        let words = self
            .pane()
            .inside
            .as_ref()
            .map(|_| new_win::files::Wanted::inside(&self.pane().filter).1);
        let words = words.filter(|_| pair.is_none());
        win.text(PIC_FIND, &words.unwrap_or_default());
        let mut preview = match pair {
            Some(pair) => self.loading_pair(win, Token::default(), pair),
            None => self.loading(win, Token::default()),
        };
        if let Preview::Picture(state) = &mut preview {
            state.remark = remark;
        }
        self.preview = Some(preview);
        self.layout(win);
        win.focus(PICTURE);
        self.enable_steps(win);
        self.describe_off(win);
        self.request_preview(win);
        self.ask_program(win);
        // Most files are ready before anyone could notice an empty card.
        if tasks::held(win.handle) && !key_waits() {
            self.settle(win, OPENING, |f, _| f.preview_job.is_some());
        }
    }

    // Keep at most one local read in flight. Repeated arrows replace the
    // desired token, so a slow read is followed only by the latest request.
    fn request_preview(&mut self, win: &Window) {
        if self.preview_job.is_some() {
            return;
        }
        let token = match &self.preview {
            Some(Preview::Picture(state)) => state.loading.clone(),
            _ => return self.request_properties(win),
        };
        let Some(token) = token else {
            return;
        };
        if let Some(items) = self.shown_pair() {
            return self.request_pair(win, token, items.clone());
        }
        if let Some(folder) = self.chosen_folder() {
            return self.request_map(win, token, folder);
        }
        let link = self
            .page_link()
            .or_else(|| self.pane().search_item())
            .cloned();
        let target = self.pane().listed();
        self.preview_job = Some(token.clone());
        let document = link
            .clone()
            .or_else(|| target.as_ref()?.item())
            .filter(|item| {
                local::pdf::supported(item.path()) || local::media::kind(item.path()).is_some()
            });
        let (layout, uk) = (Layout::new(win.size(), win.dpi(), false), win.uk());
        let notify = self.jobs.sender();
        if !self.jobs.submit(move || {
            let data = if cancelled(&token) {
                Err(io::ErrorKind::Interrupted.into())
            } else if let Some(item) = document
                .clone()
                .filter(|item| local::media::kind(item.path()).is_some())
            {
                let data = Opened::read(
                    item,
                    layout,
                    || cancelled(&token),
                    move || notify(Reply::Playing),
                );
                return Reply::Media(token, data);
            } else if let Some(item) = document {
                let data = Document::read(item, || cancelled(&token));
                return Reply::Document(token, data);
            } else if let Some(item) = link {
                if local::image::can_preview(item.path()) {
                    let data = local::image::picture_item(&item, || cancelled(&token));
                    return Reply::Picture(token, data.map(|picture| (item, picture)));
                }
                if archived(item.path()) {
                    Sheet::names(Some(item), uk, || cancelled(&token))
                } else {
                    Sheet::read(Some(item.clone()), || local::preview_item(&item))
                }
            } else if let Some(target) = target {
                if local::image::can_preview(target.path()) {
                    let data = target
                        .item()
                        .ok_or_else(|| io::Error::from(io::ErrorKind::Unsupported))
                        .and_then(|item| {
                            target
                                .picture(|| cancelled(&token))
                                .map(|picture| (item, picture))
                        });
                    return Reply::Picture(token, data);
                }
                if archived(target.path()) {
                    Sheet::names(target.item(), uk, || cancelled(&token))
                } else {
                    Sheet::read(target.item(), || target.preview())
                }
            } else {
                Err(io::ErrorKind::NotFound.into())
            };
            Reply::Preview(token, data)
        }) {
            self.preview_job = None;
            self.refuse(win, ("Preview unavailable.", "Перегляд недоступний."));
        }
    }

    /// Asks Windows for the program of the file, unless the details have it.
    fn ask_program(&mut self, win: &Window) {
        let Some(Preview::Picture(state)) = &self.preview else {
            return;
        };
        if state.pair.is_some() {
            return;
        }
        let (canvas, item) = (state.canvas.clone(), self.preview_item());
        let known = self
            .about
            .as_ref()
            .filter(|a| Some(&a.item) == item.as_ref());
        if let Some(name) = known.and_then(|about| about.app.clone()) {
            canvas.program.replace(Some(Some(name)));
            win.repaint(PICTURE);
            return;
        }
        let path = canvas.path().to_owned();
        // An archive opens here, whatever program Windows has for it.
        if archived(&path) || self.chosen_folder().is_some() {
            canvas.program.replace(Some(None));
            return;
        }
        self.jobs.submit(move || {
            let name = shell::associated_app(&path);
            Reply::Program(path, name)
        });
    }

    pub(super) fn show_program(&mut self, win: &Window, path: &Path, name: Option<String>) {
        if let Some(Preview::Picture(state)) = &self.preview
            && state.canvas.path() == path
        {
            state.canvas.program.replace(Some(name));
            // The other lines can move.
            state.layout_side(win, state.canvas.layout.get());
            win.repaint(PICTURE);
        }
    }

    fn finish_preview_job(&mut self, win: &Window, token: &Token) -> bool {
        if !self
            .preview_job
            .as_ref()
            .is_some_and(|job| Arc::ptr_eq(job, token))
        {
            return false;
        }
        self.preview_job = None;
        if !self
            .preview
            .as_ref()
            .and_then(Preview::token)
            .is_some_and(|current| Arc::ptr_eq(current, token))
        {
            self.request_preview(win);
            return false;
        }
        !cancelled(token)
    }

    pub(super) fn end_preview(&mut self, win: &Window) {
        self.cancel_picture_drag(win);
        self.set_full(win, false);
        let Some(preview) = self.preview.take() else {
            return;
        };
        // A sum that nobody waits for is not read to the end.
        self.facts.sum = None;
        (self.watch.follow, self.watch.back) = (false, None);
        if self.behind.take().is_some() {
            win.card_goes();
        } else {
            win.turn_page();
        }
        let saved = matches!(preview, Preview::Saved(_));
        if saved {
            self.cancel_saved_drag(win);
            self.cancel_probe();
            self.saved.clear_reports();
            win.text(SAVED_FIND, "");
        } else if matches!(preview, Preview::Bin) {
            win.text(BIN_FIND, "");
            self.title(win);
        } else if matches!(preview, Preview::Archive) {
            self.close_archive(win);
        } else if matches!(preview, Preview::Phone) {
            self.close_phone(win);
        } else if matches!(preview, Preview::Transfers) {
            self.title(win);
        } else {
            if matches!(preview, Preview::Picture(_)) {
                win.text(PICTURE, "");
                win.text(PREVIEW, "");
                win.text(PIC_FIND, "");
            } else {
                // The picture of the folder goes together with the card.
                win.draw_button(PROPERTIES, "", Button::default());
            }
            win.stop_timer(COPIED_TIMER);
        }
        drop(preview);
        self.layout(win);
        // Hidden lists retain their old dimensions until layout. Scrolling
        // them before this point can leave the selected row below the fold.
        let focus = self.content_focus();
        if !saved
            && focus == self.list()
            && win.tab_stop(focus)
            && let Some(row) = self.pane().selection.focus
            && row < self.pane().view.len()
        {
            win.reveal_row(focus, row);
        }
        win.focus(focus);
    }

    /// Back to the folder, which has let its thumbnails go behind a page.
    pub(super) fn leave_page(&mut self, win: &Window) {
        self.end_preview(win);
        if tasks::held(win.handle) {
            self.settle(win, TURNING, Self::draws);
            self.read_restored(win, READING);
        }
    }
}
