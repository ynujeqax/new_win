//! Desktops as cards with a live picture of their windows. Windows keeps the
//! list, this panel only shows the last confirmed answer.
use super::{
    flyout::{self, Item, Style},
    preview::Live,
    *,
};
use crate::theme::size::FRAMES;
use crate::{surface::Surface as Raster, workspace::window::Menu};
use new_win::{
    native::{
        desktops::{self, Change, Desktop, Id, LIMIT, Reading},
        local::image,
    },
    start::commands::Command,
};
use std::{path::PathBuf, time::SystemTime};

/// The windows come softly when the panel stands. Until then Windows shows
/// nothing of them.
pub(super) const COME: usize = 26;

const CARD: u16 = flyout::FIRST_ID;
const ADD: u16 = CARD + LIMIT as u16;
const BACK: u16 = ADD + 1;
const FORWARD: u16 = ADD + 2;
const NAME: u16 = ADD + 3;
const STEP: i32 = PICTURE.0 + FRAMES;
const PICTURE: (i32, i32) = (190, 119);
/// A card with the name below its picture.
const HEIGHT: i32 = 148;
/// The last card makes a new desktop and has nothing to show.
const PLUS: i32 = 64;
/// The place at the end of a name that closes the desktop.
const CROSS: i32 = 28;
/// Room for the outline and the focus ring around the windows.
const FRAME: i32 = 4;
/// The panel does not wait longer for the pictures of the desktops.
const READ: Duration = Duration::from_millis(250);

pub type Wallpaper = (PathBuf, SystemTime);
pub type Pictures = HashMap<Wallpaper, Option<Rc<Raster>>>;

struct Mini {
    desktop: usize,
    window: usize,
    live: Live,
}

struct Drag {
    desktop: usize,
    window: usize,
    from: POINT,
    moved: bool,
    over: Option<usize>,
}

pub struct View {
    pub panel: flyout::Panel,
    reading: Reading,
    first: usize,
    minis: Vec<Mini>,
    /// The background another program draws, one picture for each card.
    ground: Vec<(usize, Live)>,
    /// The opacity of the live pictures.
    light: u8,
    rename: Option<(Id, HWND)>,
    drag: Option<Drag>,
    /// The press ended as a move of a window, not as a choice of a desktop.
    dragged: bool,
    /// The desktop with the pointer on its cross, and the one pressed there.
    cross: Option<usize>,
    pressed: Option<usize>,
    wheel: i32,
    fresh: Instant,
}

/// The visible cards and the first X when `total` of them get `width`.
fn fit(total: usize, width: i32) -> (usize, i32) {
    if whole(total) <= width {
        (total, 14)
    } else {
        (((width - 92 + FRAMES) / STEP).max(1) as usize, 46)
    }
}

/// The width of a panel with every card.
fn whole(total: usize) -> i32 {
    28 + STEP * (total as i32 - 1) + PLUS
}

/// The part of `window` on `screen` and its place inside `area`.
fn project(window: RECT, screen: RECT, area: RECT) -> Option<(RECT, RECT)> {
    let part = RECT {
        left: window.left.max(screen.left),
        top: window.top.max(screen.top),
        right: window.right.min(screen.right),
        bottom: window.bottom.min(screen.bottom),
    };
    if part.left >= part.right || part.top >= part.bottom {
        return None;
    }
    let x = |v: i32| {
        area.left
            + (i64::from(v - screen.left) * i64::from(area.right - area.left)
                / i64::from(screen.right - screen.left)) as i32
    };
    let y = |v: i32| {
        area.top
            + (i64::from(v - screen.top) * i64::from(area.bottom - area.top)
                / i64::from(screen.bottom - screen.top)) as i32
    };
    let place = RECT {
        left: x(part.left),
        top: y(part.top),
        right: x(part.right).max(x(part.left) + 1),
        bottom: y(part.bottom).max(y(part.top) + 1),
    };
    let source = RECT {
        left: part.left - window.left,
        top: part.top - window.top,
        right: part.right - window.left,
        bottom: part.bottom - window.top,
    };
    Some((place, source))
}

fn inside(r: &RECT, p: POINT) -> bool {
    (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y)
}

fn title(win: &Window, desktop: &Desktop, index: usize) -> String {
    if desktop.name.trim().is_empty() {
        format!("{} {}", win.tr("Desktop", "Робочий стіл"), index + 1)
    } else {
        desktop.name.clone()
    }
}

/// The taskbar button has room for one short word.
pub(super) fn short(win: &Window, current: Option<&(usize, String)>) -> String {
    match current {
        None => win.tr("Desktops", "Столи").into(),
        Some((index, name)) if name.trim().is_empty() => {
            format!("{} {}", win.tr("Desktop", "Стіл"), index + 1)
        }
        Some((_, name)) => name.clone(),
    }
}

impl View {
    fn total(&self) -> usize {
        self.reading.desktops.len() + 1
    }

    fn shown(&self, win: &Window) -> (usize, i32) {
        fit(self.total(), win.size().0 - 24)
    }

    fn id(&self, index: usize) -> u16 {
        if index < self.reading.desktops.len() {
            CARD + index as u16
        } else {
            ADD
        }
    }

    fn index(&self, id: u16) -> Option<usize> {
        match id {
            ADD => Some(self.reading.desktops.len()),
            CARD..ADD => {
                let index = usize::from(id - CARD);
                (index < self.reading.desktops.len()).then_some(index)
            }
            _ => None,
        }
    }

    fn area(&self, win: &Window, index: usize) -> Option<RECT> {
        let (shown, left) = self.shown(win);
        let place = index.checked_sub(self.first).filter(|n| *n < shown)?;
        let x = left + STEP * place as i32;
        Some(RECT {
            left: win.px(x + FRAME),
            top: win.px(16 + FRAME),
            right: win.px(x + PICTURE.0 - FRAME),
            bottom: win.px(16 + PICTURE.1 - FRAME),
        })
    }

    /// The last desktop cannot be closed, and none while a name is edited.
    fn closable(&self) -> bool {
        self.reading.desktops.len() > 1 && self.rename.is_none()
    }

    /// The desktop whose cross is at a point of the panel.
    fn crossed(&self, win: &Window, p: POINT) -> Option<usize> {
        (0..self.reading.desktops.len()).find(|&n| {
            self.closable()
                && self.area(win, n).is_some_and(|r| {
                    let right = r.right + win.px(FRAME);
                    let place = RECT {
                        left: right - win.px(CROSS),
                        top: r.bottom + win.px(FRAME),
                        right,
                        bottom: win.px(16 + HEIGHT),
                    };
                    inside(&place, p)
                })
        })
    }

    fn items(&self, win: &Window, pictures: &Pictures) -> (i32, Vec<Item>) {
        let (shown, left) = self.shown(win);
        let total = self.total();
        let mut v = Vec::with_capacity(shown + 3);
        for place in 0..shown {
            let index = self.first + place;
            let x = left + STEP * place as i32;
            let rect = [x, 16, PICTURE.0, HEIGHT];
            let target = self.drag.as_ref().is_some_and(|d| d.over == Some(index));
            let Some(desktop) = self.reading.desktops.get(index) else {
                let style = Style::Desktop {
                    current: false,
                    target,
                    add: true,
                    cross: None,
                };
                let card = Item::label([x, 16, PLUS, HEIGHT], style, win.tr("New", "Новий"));
                v.push(card.button(ADD, win.tr("New desktop", "Новий робочий стіл")));
                continue;
            };
            let current = index == self.reading.current;
            let editing = self.rename.as_ref().is_some_and(|r| r.0 == desktop.id);
            let style = Style::Desktop {
                current,
                target,
                add: false,
                cross: self.closable().then(|| self.cross == Some(index)),
            };
            let text = title(win, desktop, index);
            let mut name = text.clone();
            if current {
                name.push_str(win.tr(", current", ", поточний"));
            }
            name.push_str(&format!(
                ", {} {}",
                win.tr("windows:", "вікон:"),
                desktop.windows.len()
            ));
            let art = desktop.wallpaper.as_ref();
            let art = art.and_then(|key| pictures.get(key)?.clone());
            let art = art.filter(|_| self.reading.drawn.is_none());
            let mut item = if editing {
                v.push(Item::label([x, 137, PICTURE.0, 32], Style::Field, ""));
                Item::label([x, 16, PICTURE.0, PICTURE.1], style, "")
            } else {
                Item::label(rect, style, text)
            };
            item.art = art.map(flyout::Art);
            v.push(item.button(CARD + index as u16, name));
        }
        // Pages keep one width, so that the arrows stay under the pointer.
        let width = match shown == total {
            true => whole(total),
            false => 2 * left + STEP * shown as i32 - FRAMES,
        };
        if self.first > 0 {
            let name = win.tr("Previous desktops", "Попередні столи");
            v.push(Item::label([10, 60, 28, 32], Style::Glyph(15), "\u{e76b}").button(BACK, name));
        }
        if self.first + shown < total {
            let name = win.tr("Next desktops", "Наступні столи");
            let rect = [width - 38, 60, 28, 32];
            v.push(Item::label(rect, Style::Glyph(15), "\u{e76c}").button(FORWARD, name));
        }
        (width, v)
    }

    fn render(
        &mut self,
        win: &Window,
        pictures: &Pictures,
        focus: u16,
        keyboard: bool,
    ) -> Result<()> {
        let (shown, _) = self.shown(win);
        let last = self.total() - shown;
        self.first = self.first.min(last);
        let (width, items) = self.items(win, pictures);
        self.panel
            .update(win, (width, 16 + HEIGHT + 14), items, focus, keyboard)?;
        self.miniatures(win);
        Ok(())
    }

    /// Bring a card into view and give it the focus.
    fn reveal(
        &mut self,
        win: &Window,
        pictures: &Pictures,
        index: usize,
        keyboard: bool,
    ) -> Result<()> {
        let index = index.min(self.total() - 1);
        let (shown, _) = self.shown(win);
        self.first = self.first.clamp((index + 1).saturating_sub(shown), index);
        self.render(win, pictures, self.id(index), keyboard)
    }

    fn miniatures(&mut self, win: &Window) {
        let (shown, _) = self.shown(win);
        // The compositor stacks pictures in the order of registration.
        let wanted: Vec<_> = (self.first..self.first + shown)
            .filter_map(|n| Some((n, self.reading.desktops.get(n)?)))
            .flat_map(|(n, d)| (0..d.windows.len()).rev().map(move |w| (n, w)))
            .filter(|&(n, w)| {
                let window = &self.reading.desktops[n].windows[w];
                !window.minimized && !window.private
            })
            .collect();
        let same = self
            .minis
            .iter()
            .map(|m| (m.desktop, m.window))
            .eq(wanted.iter().copied());
        let shell = self.reading.drawn.map(|h| HWND(h as *mut _));
        let cards = self.first..(self.first + shown).min(self.reading.desktops.len());
        let grounds = if shell.is_some() { cards.clone() } else { 0..0 };
        if !same || !self.ground.iter().map(|g| g.0).eq(grounds) {
            self.minis.clear();
            self.ground.clear();
            if let Some(shell) = shell {
                let live = |n| Some((n, Live::of(self.panel.hwnd, shell)?));
                self.ground = cards.filter_map(live).collect();
            }
            for (desktop, window) in wanted {
                let target = self.reading.desktops[desktop].windows[window].target;
                if let Some(hwnd) = target.existing()
                    && let Some(live) = Live::of(self.panel.hwnd, hwnd)
                {
                    self.minis.push(Mini {
                        desktop,
                        window,
                        live,
                    });
                }
            }
        }
        for (desktop, live) in &self.ground {
            let mut rect = RECT::default();
            if let Some(shell) = shell {
                let _ = unsafe { GetWindowRect(shell, &mut rect) };
            }
            let area = self.area(win, *desktop);
            live.place(area.and_then(|a| project(rect, win.bounds.get(), a)), rect);
        }
        for mini in &self.minis {
            let rect = self.reading.desktops[mini.desktop].windows[mini.window].rect;
            let place = self
                .area(win, mini.desktop)
                .and_then(|area| project(rect, win.bounds.get(), area));
            mini.live.place(place, rect);
        }
        self.shine();
    }

    fn shine(&self) {
        let ground = self.ground.iter().map(|(_, live)| live);
        for live in ground.chain(self.minis.iter().map(|m| &m.live)) {
            live.light(self.light);
        }
    }

    fn point(&self) -> POINT {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.panel.hwnd, &mut r) };
        let p = flyout::Panel::point();
        POINT {
            x: p.x - r.left,
            y: p.y - r.top,
        }
    }

    /// The topmost miniature under a point of the panel.
    fn hit(&self, win: &Window, p: POINT) -> Option<(usize, usize)> {
        self.minis.iter().rev().find_map(|m| {
            let rect = self.reading.desktops[m.desktop].windows[m.window].rect;
            let area = self.area(win, m.desktop)?;
            let (place, _) = project(rect, win.bounds.get(), area)?;
            inside(&place, p).then_some((m.desktop, m.window))
        })
    }

    fn drag_to(&mut self, win: &Window, pictures: &Pictures, p: POINT) -> Result<()> {
        let Some(drag) = &self.drag else {
            return Ok(());
        };
        let (dx, dy) = (p.x - drag.from.x, p.y - drag.from.y);
        if !drag.moved && dx.abs().max(dy.abs()) < win.px(5) {
            return Ok(());
        }
        let (desktop, window, begun) = (drag.desktop, drag.window, drag.moved);
        let over = (0..self.reading.desktops.len()).find(|&n| {
            n != desktop
                && self.area(win, n).is_some_and(|mut r| {
                    // The name below the picture belongs to the target too.
                    r.bottom = win.px(16 + HEIGHT);
                    inside(&r, p)
                })
        });
        if let Some(drag) = &mut self.drag {
            drag.moved = true;
            if drag.over != over {
                drag.over = over;
                self.render(win, pictures, self.panel.focused(), false)?;
            }
        }
        let item = &self.reading.desktops[desktop].windows[window];
        let of = |m: &Mini| (m.desktop, m.window) == (desktop, window);
        if !begun
            && let Some(n) = self.minis.iter().position(of)
            && let Some(hwnd) = item.target.existing()
            && let Some(live) = Live::of(self.panel.hwnd, hwnd)
        {
            // The newest picture is above all others.
            self.minis.remove(n);
            self.minis.push(Mini {
                desktop,
                window,
                live,
            });
        }
        if let Some(mini) = self.minis.iter().find(|m| of(m))
            && let Some(area) = self.area(win, desktop)
            && let Some((mut place, source)) = project(item.rect, win.bounds.get(), area)
        {
            place.left += dx;
            place.right += dx;
            place.top += dy;
            place.bottom += dy;
            mini.live.place(Some((place, source)), item.rect);
        }
        Ok(())
    }

    fn cancel_drag(&mut self, win: &Window, pictures: &Pictures) -> Result<()> {
        if self.drag.take().is_some_and(|d| d.moved) {
            self.minis.clear();
            self.render(win, pictures, self.panel.focused(), false)?;
        }
        Ok(())
    }

    /// A released miniature asks for one confirmed move.
    fn pointer(
        &mut self,
        win: &Window,
        pictures: &Pictures,
        id: u16,
        msg: u32,
    ) -> Result<Option<Change>> {
        self.panel.pointer(id, msg);
        if self.drag.is_none() && !self.panel.captured(id) {
            let cross = match self.panel.hovered() {
                0 => None,
                _ => self.crossed(win, self.point()),
            };
            if self.cross != cross {
                self.cross = cross;
                self.render(win, pictures, self.panel.focused(), self.panel.keyboard())?;
            }
        }
        match msg {
            WM_LBUTTONDOWN => {
                self.dragged = false;
                self.drag = None;
                let from = self.point();
                self.pressed = self.crossed(win, from);
                if self.rename.is_none()
                    && let Some((desktop, window)) = self.hit(win, from)
                    && self.index(id) == Some(desktop)
                {
                    self.drag = Some(Drag {
                        desktop,
                        window,
                        from,
                        moved: false,
                        over: None,
                    });
                }
            }
            WM_MOUSEMOVE if self.drag.is_some() => {
                if self.panel.captured(id) {
                    self.drag_to(win, pictures, self.point())?;
                } else {
                    self.cancel_drag(win, pictures)?;
                }
            }
            // The press ended outside of its card.
            WM_MOUSEMOVE if !self.panel.captured(id) => self.pressed = None,
            WM_LBUTTONUP => {
                let Some(drag) = self.drag.as_ref().filter(|d| d.moved) else {
                    self.drag = None;
                    return Ok(None);
                };
                self.dragged = true;
                let target = self.reading.desktops[drag.desktop].windows[drag.window].target;
                let change = drag
                    .over
                    .and_then(|n| self.reading.desktops.get(n))
                    .map(|d| Change::Bring(target, d.id));
                self.cancel_drag(win, pictures)?;
                return Ok(change);
            }
            _ => {}
        }
        Ok(None)
    }

    /// Focus follows the desktop, not its position.
    fn accept(&mut self, win: &Window, pictures: &Pictures, reading: Reading) -> Result<()> {
        self.fresh = Instant::now();
        if self.reading == reading || self.drag.is_some() || self.rename.is_some() {
            return Ok(());
        }
        let known: Vec<_> = self.reading.desktops.iter().map(|d| d.id).collect();
        let focused = self.index(self.panel.focused());
        let keep = focused
            .and_then(|n| self.reading.desktops.get(n))
            .map(|d| d.id);
        let created = reading.desktops.iter().position(|d| !known.contains(&d.id));
        let index = created
            .filter(|_| keep.is_none())
            .or_else(|| reading.desktops.iter().position(|d| Some(d.id) == keep))
            .unwrap_or(reading.current);
        self.reading = reading;
        self.minis.clear();
        self.reveal(win, pictures, index, self.panel.keyboard())
    }

    fn begin_rename(&mut self, win: &Window, pictures: &Pictures, index: usize) -> Result<()> {
        let Some(desktop) = self.reading.desktops.get(index) else {
            return Ok(());
        };
        let (id, text) = (desktop.id, title(win, desktop, index));
        self.reveal(win, pictures, index, true)?;
        let (_, left) = self.shown(win);
        let x = left + STEP * (index - self.first) as i32;
        let edit = self.panel.edit(
            win,
            NAME,
            [x + 8, 143, PICTURE.0 - 16, 20],
            &text,
            ES_CENTER,
        )?;
        self.rename = Some((id, edit));
        self.render(win, pictures, self.id(index), true)?;
        self.panel.focus_edit(edit);
        Ok(())
    }

    /// `None` when nothing was edited or the name stays the same.
    fn end_rename(
        &mut self,
        win: &Window,
        pictures: &Pictures,
        keep: bool,
    ) -> Result<Option<Change>> {
        let Some((id, edit)) = self.rename.take() else {
            return Ok(None);
        };
        let text = flyout::Panel::take_edit(edit);
        let Some(index) = self.reading.desktops.iter().position(|d| d.id == id) else {
            return Ok(None);
        };
        let desktop = &mut self.reading.desktops[index];
        let name = text.trim().to_owned();
        let changed = keep && name != title(win, desktop, index) && name != desktop.name;
        if changed {
            desktop.name = name.clone();
        }
        self.render(win, pictures, self.id(index), true)?;
        Ok(changed.then_some(Change::Rename(id, name)))
    }
}

impl Bar {
    fn desktops_view(&mut self) -> Option<(&mut View, &Pictures)> {
        match &mut self.overlay {
            Some(Overlay::Desktops(view)) => Some((view, &self.pictures)),
            _ => None,
        }
    }

    /// Ask Windows first. A second press while it does not answer, or an
    /// unsupported Windows, leads to the menu of system commands.
    pub(super) fn desktops_panel(&mut self, win: &Window, id: u16) -> Result<()> {
        if self.opening || !self.read_desktops(None) {
            self.opening = false;
            return self.desktop_menu(win, id);
        }
        self.opening = true;
        Ok(())
    }

    fn read_desktops(&self, change: Option<Change>) -> bool {
        self.jobs.submit(move || {
            let done = change.is_none_or(|c| desktops::change(&c).is_ok());
            Reply::Desktops(done, desktops::read())
        })
    }

    pub(super) fn desktops_ready(
        &mut self,
        win: &Window,
        done: bool,
        reading: Result<Reading>,
    ) -> Result<()> {
        let opening = std::mem::take(&mut self.opening);
        let Ok(reading) = reading else {
            if opening {
                let from = self.desktops_source();
                return self.desktop_menu(win, from);
            }
            self.hide_panel(win);
            if !done {
                self.command_error(win);
            }
            return Ok(());
        };
        let current = reading.desktops.get(reading.current);
        let current = current.map(|d| (reading.current, d.name.clone()));
        self.desktop_named(win, current);
        self.load_pictures(&reading);
        if opening {
            // The panel comes with the pictures. They are read only once.
            let began = Instant::now();
            while self.unread > 0 && began.elapsed() < READ {
                std::thread::sleep(Duration::from_millis(1));
                self.ready(win);
            }
            self.dismiss(win);
            self.hide_panel(win);
            let from = self.desktops_source();
            let mut panel = flyout::Panel::new(win, from, win.tr("Desktops", "Робочі столи"))?;
            panel.live = true;
            let mut view = View {
                panel,
                first: 0,
                minis: Vec::new(),
                ground: Vec::new(),
                light: if crate::surface::clock::moves() {
                    0
                } else {
                    255
                },
                rename: None,
                drag: None,
                dragged: false,
                cross: None,
                pressed: None,
                wheel: 0,
                fresh: Instant::now(),
                reading,
            };
            view.reveal(win, &self.pictures, view.reading.current, false)?;
            self.overlay = Some(Overlay::Desktops(Box::new(view)));
            win.timer(COME, 15);
            self.mark_panel(win, from);
        } else if let Some((view, pictures)) = self.desktops_view() {
            view.accept(win, pictures, reading)?;
        }
        if !done {
            self.command_error(win);
            self.return_to_panel();
        }
        Ok(())
    }

    pub(super) fn desktops_come(&mut self, win: &Window) {
        if let Some(Overlay::Desktops(view)) = &mut self.overlay
            && view.light < 255
        {
            if !crate::surface::halo::rising(view.panel.hwnd) {
                view.light = view.light.saturating_add(40);
                view.shine();
            }
        } else {
            win.stop_timer(COME);
        }
    }

    fn desktops_source(&self) -> u16 {
        [DESKTOPS, STATUS, REST]
            .into_iter()
            .find(|&id| self.layout.slots.iter().any(|s| status::id(s.role) == id))
            .unwrap_or(DESKTOPS)
    }

    fn load_pictures(&mut self, reading: &Reading) {
        let used: Vec<_> = reading
            .desktops
            .iter()
            .filter_map(|d| d.wallpaper.clone())
            .collect();
        self.pictures.retain(|key, _| used.contains(key));
        for key in used {
            if self.pictures.contains_key(&key) {
                continue;
            }
            self.pictures.insert(key.clone(), None);
            let asked = self.jobs.submit(move || {
                let picture = image::wallpaper(&key.0);
                Reply::Wallpaper(key, picture.ok())
            });
            self.unread += usize::from(asked);
        }
    }

    pub(super) fn picture_ready(
        &mut self,
        win: &Window,
        key: Wallpaper,
        bitmap: Option<image::Bitmap>,
    ) -> Result<()> {
        self.unread = self.unread.saturating_sub(1);
        let picture = bitmap.and_then(|b| Raster::from_image(&b)).map(Rc::new);
        if let Some(slot) = self.pictures.get_mut(&key) {
            *slot = picture;
        }
        if let Some((view, pictures)) = self.desktops_view() {
            let (focus, keyboard) = (view.panel.focused(), view.panel.keyboard());
            // The field keeps the focus and what was typed.
            if view.rename.is_none() {
                view.render(win, pictures, focus, keyboard)?;
            }
        }
        Ok(())
    }

    /// Other programs and Win+Ctrl+D change desktops too.
    pub(super) fn poll_desktops(&mut self, win: &Window) {
        let Some((view, pictures)) = self.desktops_view() else {
            return;
        };
        if view.drag.is_some() && !super::super::window::held(VK_LBUTTON) {
            let _ = view.cancel_drag(win, pictures);
        }
        if view.fresh.elapsed() >= Duration::from_secs(2) {
            view.fresh = Instant::now();
            self.read_desktops(None);
        }
    }

    fn apply(&mut self, win: &Window, change: Change) {
        if !self.read_desktops(Some(change)) {
            self.command_error(win);
        }
    }

    fn return_to_panel(&self) {
        if let Some(Overlay::Desktops(view)) = &self.overlay {
            view.panel.activate();
        }
    }

    pub(super) fn desktops_click(&mut self, win: &Window, id: u16, keyboard: bool) -> Result<()> {
        let Some((view, pictures)) = self.desktops_view() else {
            return Ok(());
        };
        if std::mem::take(&mut view.dragged) {
            return Ok(());
        }
        if let Some(index) = view.pressed.take().filter(|_| !keyboard) {
            // Released beside the cross, the press means nothing.
            return match view.crossed(win, view.point()) == Some(index) {
                true => self.close_desktop(win, index),
                false => Ok(()),
            };
        }
        if let Some(change) = view.end_rename(win, pictures, true)? {
            self.apply(win, change);
        }
        let Some((view, pictures)) = self.desktops_view() else {
            return Ok(());
        };
        let (shown, _) = view.shown(win);
        match id {
            BACK => {
                let index = view.first.saturating_sub(shown);
                view.reveal(win, pictures, index, keyboard)?;
            }
            FORWARD => {
                let index = view.first + 2 * shown - 1;
                view.reveal(win, pictures, index, keyboard)?;
            }
            ADD => self.apply(win, Change::Create),
            _ => {
                let Some(index) = view.index(id) else {
                    return Ok(());
                };
                let current = index == view.reading.current;
                let target = view.reading.desktops[index].id;
                self.hide_panel(win);
                if !current {
                    self.apply(win, Change::Switch(target));
                }
            }
        }
        Ok(())
    }

    pub(super) fn desktops_pointer(&mut self, win: &Window, id: u16, msg: u32) -> Result<()> {
        if let Some((view, pictures)) = self.desktops_view()
            && let Some(change) = view.pointer(win, pictures, id, msg)?
        {
            self.apply(win, change);
        }
        Ok(())
    }

    pub(super) fn desktops_scroll(&mut self, win: &Window, delta: i16) -> Result<()> {
        if let Some((view, pictures)) = self.desktops_view()
            && view.rename.is_none()
            && view.drag.is_none()
        {
            view.wheel += i32::from(delta);
            let step = view.wheel / 120;
            view.wheel %= 120;
            let before = view.first;
            let last = view.total() - view.shown(win).0;
            view.first = (before as i32 - step).clamp(0, last as i32) as usize;
            if view.first != before {
                view.render(win, pictures, view.panel.focused(), false)?;
            }
        }
        Ok(())
    }

    /// `false` leaves the key to the control that has the focus.
    pub(super) fn desktops_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        shift: bool,
    ) -> Result<bool> {
        let Some((view, pictures)) = self.desktops_view() else {
            return Ok(false);
        };
        if view.rename.is_some() {
            let keep = match key {
                VK_RETURN | VK_TAB => true,
                VK_ESCAPE => false,
                _ => return Ok(false),
            };
            if let Some(change) = view.end_rename(win, pictures, keep)? {
                self.apply(win, change);
            }
            return Ok(true);
        }
        if view.drag.as_ref().is_some_and(|d| d.moved) {
            if key == VK_ESCAPE {
                view.cancel_drag(win, pictures)?;
                view.dragged = true;
            }
            return Ok(true);
        }
        let focused = view.panel.focused();
        let index = view.index(focused).unwrap_or(view.first);
        let last = view.total() - 1;
        let next = match key {
            VK_LEFT => index.saturating_sub(1),
            VK_RIGHT => index + 1,
            VK_HOME => 0,
            VK_END => last,
            VK_TAB if shift => index.checked_sub(1).unwrap_or(last),
            VK_TAB => (index + 1) % (last + 1),
            VK_RETURN | VK_SPACE => {
                self.desktops_click(win, focused, true)?;
                return Ok(true);
            }
            VK_F2 => {
                view.begin_rename(win, pictures, index)?;
                return Ok(true);
            }
            VK_DELETE => {
                self.close_desktop(win, index)?;
                return Ok(true);
            }
            VK_ESCAPE => {
                self.hide_panel(win);
                return Ok(true);
            }
            _ => return Ok(false),
        };
        view.reveal(win, pictures, next, true)?;
        Ok(true)
    }

    fn close_desktop(&mut self, win: &Window, index: usize) -> Result<()> {
        let Some((view, _)) = self.desktops_view() else {
            return Ok(());
        };
        let all = &view.reading.desktops;
        let Some(desktop) = all.get(index).filter(|_| all.len() > 1) else {
            return Ok(());
        };
        // Windows itself gives the windows to the desktop on the left.
        let other = if index == 0 { 1 } else { index - 1 };
        let change = Change::Close(desktop.id, all[other].id);
        self.return_to_panel();
        self.apply(win, change);
        Ok(())
    }

    pub(super) fn desktops_context(
        &mut self,
        win: &Window,
        id: u16,
        point: Option<POINT>,
    ) -> Result<()> {
        let Some((view, pictures)) = self.desktops_view() else {
            return Ok(());
        };
        if view.rename.is_some() || view.drag.is_some() {
            return Ok(());
        }
        let Some(index) = view.index(id) else {
            return Ok(());
        };
        if point.is_some() {
            view.reveal(win, pictures, index, false)?;
        }
        let at = point.or_else(|| view.panel.below(id)).unwrap_or_default();
        let count = view.reading.desktops.len();
        let own = index < count;
        let bring = |view: &View| {
            view.reading
                .desktops
                .iter()
                .enumerate()
                .filter(|(n, _)| *n != index)
                .flat_map(|(_, d)| d.windows.iter())
                .filter(|w| !w.title.is_empty())
                .map(|w| (w.title.clone(), w.target))
                .collect::<Vec<_>>()
        };
        let windows = bring(view);
        let mut menu = Menu::default();
        if own {
            menu.option(
                1,
                win.tr("Switch to this desktop", "Перейти на цей стіл"),
                false,
                index != view.reading.current,
            );
            menu.action(2, win.tr("Rename\tF2", "Перейменувати\tF2"))
                .mark("\u{e8ac}");
            menu.option(
                3,
                win.tr("Move left", "Пересунути ліворуч"),
                false,
                index > 0,
            )
            .mark("\u{e76b}");
            menu.option(
                4,
                win.tr("Move right", "Пересунути праворуч"),
                false,
                index + 1 < count,
            )
            .mark("\u{e76c}");
            menu.option(
                5,
                win.tr("Bring a window here…", "Перенести сюди вікно…"),
                false,
                !windows.is_empty(),
            );
            menu.separator();
        }
        menu.option(
            6,
            win.tr("New desktop", "Новий робочий стіл"),
            false,
            count < LIMIT,
        )
        .mark("\u{e710}");
        if own {
            menu.option(
                7,
                win.tr("Close desktop\tDel", "Закрити стіл\tDel"),
                false,
                count > 1,
            )
            .mark("\u{e711}");
        }
        menu.separator();
        menu.action(
            8,
            win.tr("Multitasking settings…", "Параметри багатозадачності…"),
        )
        .mark("\u{e713}");
        let choice = menu.at(win, at)?;
        self.return_to_panel();
        let Some((view, pictures)) = self.desktops_view() else {
            return Ok(());
        };
        let desktop = view.reading.desktops.get(index).map(|d| d.id);
        match (choice, desktop) {
            (1, Some(_)) => self.desktops_click(win, id, false)?,
            (2, Some(_)) => view.begin_rename(win, pictures, index)?,
            (3, Some(id)) => self.apply(win, Change::Move(id, index - 1)),
            (4, Some(id)) => self.apply(win, Change::Move(id, index + 1)),
            (5, Some(id)) => {
                let mut menu = Menu::default();
                for (n, (title, _)) in windows.iter().enumerate() {
                    menu.option(n as u16 + 1, title, false, true);
                }
                let choice = usize::from(menu.at(win, at)?);
                self.return_to_panel();
                if let Some((_, target)) = choice.checked_sub(1).and_then(|n| windows.get(n)) {
                    self.apply(win, Change::Bring(*target, id));
                }
            }
            (6, _) => self.apply(win, Change::Create),
            (7, Some(_)) => self.close_desktop(win, index)?,
            (8, _) => {
                self.hide_panel(win);
                self.start_job(win, || shell::run_command(Command::Multitasking));
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(handle: HWND) -> RECT {
        let mut r = RECT::default();
        unsafe { GetWindowRect(handle, &mut r) }.unwrap();
        r
    }

    fn reading(ids: &[u128], current: usize) -> Reading {
        Reading {
            desktops: ids
                .iter()
                .map(|&id| Desktop {
                    id: Id::from_u128(id),
                    name: String::new(),
                    wallpaper: None,
                    windows: Vec::new(),
                })
                .collect(),
            current,
            drawn: None,
        }
    }

    #[test]
    fn the_panel_comes_with_the_pictures_of_the_desktops() -> Result<()> {
        let file = std::env::temp_dir().join(format!("new_win-wall-{}.png", std::process::id()));
        let picture = image::Bitmap {
            source: (30, 20),
            width: 30,
            height: 20,
            pixels: vec![200; 30 * 20 * 4],
        };
        std::fs::write(&file, image::png_of(&picture).unwrap()).unwrap();
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        bar.layout(&win);
        let mut reading = reading(&[1, 2], 0);
        let key = (file.clone(), SystemTime::UNIX_EPOCH);
        reading.desktops[0].wallpaper = Some(key.clone());
        // One that is gone holds up nobody.
        let gone = (file.with_extension("gone"), key.1);
        reading.desktops[1].wallpaper = Some(gone.clone());
        bar.opening = true;
        let done = bar.desktops_ready(&win, true, Ok(reading));
        std::fs::remove_file(&file).unwrap();
        done?;
        assert!(bar.desktops_view().is_some());
        assert!(bar.pictures[&key].is_some() && bar.pictures[&gone].is_none());
        assert_eq!(bar.unread, 0);
        Ok(())
    }

    #[test]
    fn cards_scroll_only_when_they_do_not_fit() {
        assert_eq!(fit(3, 2536), (3, 14));
        assert_eq!(fit(3, 490), (3, 14));
        assert_eq!(fit(3, 489), (2, 46));
        assert_eq!(fit(2, 291), (2, 14));
        assert_eq!(fit(4, 60), (1, 46));
    }

    #[test]
    fn a_window_keeps_its_place_and_loses_what_is_off_the_screen() {
        let r = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let screen = r(-1920, 0, 0, 1080);
        let area = r(100, 10, 292, 118);
        let (place, source) = project(screen, screen, area).unwrap();
        assert_eq!((place, source), (area, r(0, 0, 1920, 1080)));
        let (place, source) = project(r(-2020, 540, -960, 1180), screen, area).unwrap();
        assert_eq!(place, r(100, 64, 196, 118));
        assert_eq!(source, r(100, 0, 1060, 540));
        assert!(project(r(0, 0, 800, 600), screen, area).is_none());
    }

    #[test]
    fn panel_has_the_drawn_geometry_and_works_from_the_keyboard() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        let p = |v| win.px(v);
        unsafe {
            SetWindowPos(
                win.handle,
                None,
                0,
                p(1392),
                p(2560),
                p(48),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
        }
        win.bounds.set(RECT {
            left: 0,
            top: 0,
            right: p(2560),
            bottom: p(1440),
        });
        bar.layout(&win);
        bar.opening = true;
        bar.desktops_ready(&win, true, Ok(reading(&[1, 2], 0)))?;
        assert_eq!(bar.status.desktop, Some((0, String::new())));
        let (view, _) = bar.desktops_view().unwrap();
        let hwnd = view.panel.hwnd;
        let r = rect(hwnd);
        assert_eq!(
            (r.left, r.top, r.right, r.bottom),
            (p(12), p(1202), p(12) + p(490), p(1380))
        );
        let card = |id: u16| rect(unsafe { GetDlgItem(Some(hwnd), i32::from(id)) }.unwrap());
        assert_eq!(card(CARD + 1).left - r.left, p(213));
        assert_eq!(card(ADD).left - r.left, p(412));
        assert_eq!(card(ADD).right - r.left, p(476));
        assert_eq!(card(ADD).bottom - r.top, p(164));
        assert_eq!(view.panel.focused(), CARD);

        // The first desktop has nothing on its left.
        for (key, focus) in [
            (VK_LEFT, CARD),
            (VK_RIGHT, CARD + 1),
            (VK_END, ADD),
            (VK_TAB, CARD),
            (VK_RIGHT, CARD + 1),
        ] {
            assert!(bar.key(&win, key, 0));
            assert_eq!(bar.desktops_view().unwrap().0.panel.focused(), focus);
        }

        // Typing goes to the field, Esc drops it, Enter keeps it.
        let field = || unsafe { GetDlgItem(Some(hwnd), i32::from(NAME)) }.ok();
        assert!(bar.key(&win, VK_F2, 0));
        let edit = field().unwrap();
        assert!(!bar.key(&win, VK_LEFT, 0));
        unsafe { SetWindowTextW(edit, &HSTRING::from("Work"))? };
        assert!(bar.key(&win, VK_ESCAPE, 0));
        assert!(field().is_none());
        let (view, pictures) = bar.desktops_view().unwrap();
        assert!(view.reading.desktops[1].name.is_empty());
        view.begin_rename(&win, pictures, 1)?;
        unsafe { SetWindowTextW(field().unwrap(), &HSTRING::from("  Work "))? };
        assert_eq!(
            view.end_rename(&win, pictures, true)?,
            Some(Change::Rename(Id::from_u128(2), "Work".into()))
        );
        // The shown number is not a name.
        view.begin_rename(&win, pictures, 0)?;
        assert_eq!(view.end_rename(&win, pictures, true)?, None);
        assert_eq!(view.panel.focused(), CARD);

        // Focus stays with its desktop, a created one takes it from "New".
        view.reveal(&win, pictures, 1, true)?;
        view.accept(&win, pictures, reading(&[2, 1, 3], 1))?;
        assert_eq!(view.panel.focused(), CARD);
        view.reveal(&win, pictures, 3, true)?;
        assert_eq!(view.panel.focused(), ADD);
        view.accept(&win, pictures, reading(&[2, 1, 3, 4], 1))?;
        assert_eq!(view.panel.focused(), CARD + 3);

        assert!(bar.key(&win, VK_ESCAPE, 0));
        assert!(bar.panel().is_none());
        assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
        Ok(())
    }

    #[test]
    fn a_cross_closes_a_desktop_only_while_there_is_another_one() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        bar.layout(&win);
        let open = |bar: &mut Bar, ids: &[u128]| {
            bar.opening = true;
            bar.desktops_ready(&win, true, Ok(reading(ids, 0)))
        };
        let crossed = |bar: &mut Bar, x, y| {
            let at = POINT {
                x: win.px(x),
                y: win.px(y),
            };
            bar.desktops_view().unwrap().0.crossed(&win, at)
        };
        open(&mut bar, &[1])?;
        assert_eq!(crossed(&mut bar, 190, 150), None);
        open(&mut bar, &[1, 2])?;
        assert_eq!(crossed(&mut bar, 190, 150), Some(0));
        assert_eq!(crossed(&mut bar, 390, 150), Some(1));
        // The name, the picture and the card for a new desktop.
        for (x, y) in [(150, 150), (190, 120), (450, 150)] {
            assert_eq!(crossed(&mut bar, x, y), None);
        }
        // No cross moves the focus out of a name that is edited.
        let (view, pictures) = bar.desktops_view().unwrap();
        view.begin_rename(&win, pictures, 0)?;
        let before = view.items(&win, pictures);
        view.cross = Some(1);
        assert!(before == view.items(&win, pictures));
        // A press on the cross asks, and questions are declined in tests.
        for (pressed, keyboard, kept) in [
            (Some(0), false, true),
            (Some(0), true, false),
            (None, false, false),
        ] {
            open(&mut bar, &[1, 2])?;
            bar.desktops_view().unwrap().0.pressed = pressed;
            bar.desktops_click(&win, CARD, keyboard)?;
            assert_eq!(bar.panel().is_some(), kept);
        }
        Ok(())
    }

    #[test]
    fn larger_text_shows_as_many_desktops_as_fit() -> Result<()> {
        crate::theme::set_text_size(150);
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(904, 48)?;
        bar.layout(&win);
        bar.opening = true;
        bar.desktops_ready(&win, true, Ok(reading(&[1, 2, 3, 4, 5, 6], 5)))?;
        assert_eq!(bar.desktops_view().unwrap().0.shown(&win).0, 4);
        crate::theme::set_text_size(100);
        Ok(())
    }

    #[test]
    fn narrow_bar_pages_through_all_desktops() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(904, 48)?;
        bar.layout(&win);
        bar.opening = true;
        bar.desktops_ready(&win, true, Ok(reading(&[1, 2, 3, 4, 5, 6], 5)))?;
        let (view, _) = bar.desktops_view().unwrap();
        assert_eq!(view.shown(&win).0, 4);
        assert_eq!(view.first, 2);
        assert!(view.panel.contains(BACK) && view.panel.contains(FORWARD));
        bar.click(&win, FORWARD)?;
        let (view, _) = bar.desktops_view().unwrap();
        assert_eq!(view.first, 3);
        assert!(view.panel.contains(ADD) && !view.panel.contains(FORWARD));
        bar.click(&win, BACK)?;
        assert_eq!(bar.desktops_view().unwrap().0.first, 0);
        bar.desktops_scroll(&win, -120)?;
        assert_eq!(bar.desktops_view().unwrap().0.first, 1);
        // Deleting asks first, and a hidden test window answers no.
        assert!(bar.key(&win, VK_DELETE, 0));
        assert_eq!(bar.desktops_view().unwrap().0.reading.desktops.len(), 6);
        Ok(())
    }
}
