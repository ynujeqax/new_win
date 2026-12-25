//! Files dragged from another program over a button of the bar. Letting go
//! opens them in that program, holding brings its window to the front so that
//! the same drag can go on inside. Nothing is ever reported as moved, because
//! the source would then delete its files.
use super::{
    flyout::{self, Item, Panel, Style},
    *,
};
use crate::clipboard::dragged_files;
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};
use windows::{
    Win32::System::{Com::IDataObject, Ole::*, SystemServices::MODIFIERKEYS_FLAGS},
    core::{Ref, implement},
};

pub(super) const WATCH: usize = 4;
const TICK: u32 = 50;
const SHOW: Duration = Duration::from_millis(350);
const ENTER: Duration = Duration::from_millis(1000);
/// Enough to cross the gap between the button and its card.
const LEAVE: Duration = Duration::from_millis(400);
const ROW: u16 = flyout::FIRST_ID;
const ROWS: usize = 5;
const WIDTH: i32 = 280;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Spot {
    Button(u16),
    Card,
    Row(u16),
}

/// The callback runs inside the loop of the source, so it only leaves notes
/// here. The bar reads them on its timer.
#[derive(Default)]
struct Notes {
    /// Buttons whose program opens files.
    accepts: Vec<u16>,
    /// The card, its button and whether its program opens files.
    card: Option<(HWND, u16, bool)>,
    over: Option<Spot>,
    files: Vec<PathBuf>,
    dropped: Option<(u16, Vec<PathBuf>)>,
}

type Shared = Rc<RefCell<Notes>>;

#[implement(IDropTarget)]
struct Landing {
    owner: HWND,
    notes: Shared,
}

impl Notes {
    /// The button whose program would get the files.
    fn receiver(&self) -> Option<u16> {
        if self.files.is_empty() {
            return None;
        }
        match self.over? {
            Spot::Button(id) => self.accepts.contains(&id).then_some(id),
            Spot::Card => self.card.filter(|card| card.2).map(|card| card.1),
            Spot::Row(_) => None,
        }
    }

    fn effect(&self, allowed: DROPEFFECT) -> DROPEFFECT {
        [DROPEFFECT_COPY, DROPEFFECT_LINK]
            .into_iter()
            .find(|&effect| self.receiver().is_some() && allowed.contains(effect))
            .unwrap_or(DROPEFFECT_NONE)
    }
}

impl Landing {
    fn spot(&self, at: &POINTL) -> Option<Spot> {
        let card = self.notes.borrow().card;
        unsafe {
            let hwnd = WindowFromPoint(POINT { x: at.x, y: at.y });
            if card.is_some_and(|card| card.0 == hwnd) {
                return Some(Spot::Card);
            }
            let (parent, id) = (GetParent(hwnd).ok()?, GetDlgCtrlID(hwnd) as u16);
            if card.is_some_and(|card| card.0 == parent) {
                return Some(Spot::Row(id));
            }
            (parent == self.owner && (FIRST..LAST).contains(&id)).then_some(Spot::Button(id))
        }
    }

    unsafe fn follow(&self, at: &POINTL, effect: *mut DROPEFFECT) {
        let over = self.spot(at);
        let mut notes = self.notes.borrow_mut();
        notes.over = over;
        unsafe { *effect = notes.effect(*effect) };
    }
}

impl IDropTarget_Impl for Landing_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let files = data.as_ref().map(|data| unsafe { dragged_files(data) });
        self.notes.borrow_mut().files = files.unwrap_or_default();
        unsafe {
            self.follow(at, effect);
            SetTimer(Some(self.owner), WATCH, TICK, None);
        }
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, at: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe { self.follow(at, effect) };
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.notes.borrow_mut().over = None;
        Ok(())
    }

    fn Drop(
        &self,
        _: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        unsafe { self.follow(at, effect) };
        let mut notes = self.notes.borrow_mut();
        let files = std::mem::take(&mut notes.files);
        if unsafe { *effect } != DROPEFFECT_NONE {
            let id = match notes.over {
                Some(Spot::Button(id)) => Some(id),
                _ => notes.card.map(|card| card.1),
            };
            notes.dropped = id.map(|id| (id, files));
        }
        notes.over = None;
        Ok(())
    }
}

/// The program that opens files for a button, and its name.
pub(super) type Opener = Option<(PathBuf, String)>;

/// The button under the files and what already happened there.
struct Aim {
    id: u16,
    group: Group,
    spot: Spot,
    since: Instant,
    /// Its window was brought to the front, which is done once.
    entered: bool,
}

#[derive(Default)]
pub(super) struct Incoming {
    notes: Shared,
    target: Option<(HWND, IDropTarget)>,
    openers: HashMap<AppKey, Opener>,
    aim: Option<Aim>,
    card: Option<Panel>,
    left: Option<Instant>,
}

impl Incoming {
    /// Without a registration the bar only refuses files, as before.
    pub fn listen(&mut self, win: &Window) {
        let target: IDropTarget = Landing {
            owner: win.handle,
            notes: self.notes.clone(),
        }
        .into();
        unsafe {
            if OleInitialize(None).is_ok() && RegisterDragDrop(win.handle, &target).is_ok() {
                self.target = Some((win.handle, target));
            }
        }
    }

    /// The button with an open card.
    pub fn from(&self) -> Option<u16> {
        self.card.as_ref().map(|card| card.from)
    }

    fn close(&mut self) {
        self.notes.borrow_mut().card = None;
        if let Some(card) = self.card.take() {
            unsafe {
                let _ = RevokeDragDrop(card.hwnd);
            }
        }
    }
}

impl Drop for Incoming {
    fn drop(&mut self) {
        self.close();
        if let Some((owner, _)) = &self.target {
            unsafe {
                let _ = RevokeDragDrop(*owner);
            }
        }
    }
}

pub(super) fn open_with(image: &Path, files: &[PathBuf]) -> bool {
    // Whole paths, each as one argument, so a name is never read as an option.
    // shortcut: a program that always asks for administrator rights does not
    // start this way. Use ShellExecuteEx if such a program has to open files.
    let mut command = std::process::Command::new(image);
    if let Some(folder) = image.parent() {
        command.current_dir(folder);
    }
    command.args(files).spawn().is_ok()
}

impl Bar {
    /// Called whenever the buttons are laid out.
    pub(super) fn mark_openers(&self) {
        let opens = |group: &Group| matches!(self.incoming.openers.get(&group.app), Some(Some(_)));
        let shown = self.buttons.iter().take(self.layout.visible);
        let ids = shown.zip(FIRST..).filter(|(group, _)| opens(group));
        self.incoming.notes.borrow_mut().accepts = ids.map(|(_, id)| id).collect();
    }

    pub(super) fn opener_ready(&mut self, app: AppKey, opener: Opener) {
        self.incoming.openers.insert(app, opener);
        self.mark_openers();
    }

    fn stop_incoming(&mut self, win: &Window) {
        win.stop_timer(WATCH);
        self.incoming.aim = None;
        self.incoming.left = None;
        self.close_card(win);
    }

    fn close_card(&mut self, win: &Window) {
        if self.incoming.card.is_some() {
            self.incoming.close();
            self.layout(win);
        }
    }

    pub(super) fn watch_incoming(&mut self, win: &Window, now: Instant) {
        let (over, dropped) = {
            let mut notes = self.incoming.notes.borrow_mut();
            (notes.over, notes.dropped.take())
        };
        if let Some((id, files)) = dropped {
            self.hand_over(win, id, files);
            return self.stop_incoming(win);
        }
        let Some(spot) = over else {
            let left = *self.incoming.left.get_or_insert(now);
            if now.duration_since(left) >= LEAVE {
                self.stop_incoming(win);
            }
            return;
        };
        self.incoming.left = None;
        if let Spot::Button(id) = spot {
            let group = self.buttons.get(usize::from(id - FIRST));
            let Some(group) = group.filter(|_| self.visible_app(id)).cloned() else {
                return self.stop_incoming(win);
            };
            let aim = self.incoming.aim.as_ref();
            if aim.is_none_or(|aim| aim.id != id || aim.group.app != group.app) {
                self.close_card(win);
                self.hide_panel(win);
                self.dismiss(win);
                self.ask_opener(&group.app);
                self.incoming.aim = Some(Aim {
                    id,
                    group,
                    spot,
                    since: now,
                    entered: false,
                });
            }
        }
        let Some(aim) = &mut self.incoming.aim else {
            return;
        };
        if aim.spot != spot {
            (aim.spot, aim.since) = (spot, now);
        }
        let held = now.duration_since(aim.since);
        let windows = &aim.group.windows;
        let window = match spot {
            _ if aim.entered => None,
            Spot::Button(_) if windows.len() == 1 && held >= ENTER => windows.first(),
            Spot::Row(id) if held >= SHOW => windows.get(usize::from(id - ROW)),
            _ => None,
        };
        if let Some(window) = window {
            aim.entered = true;
            window.target.activate(false);
            return self.close_card(win);
        }
        if (self.incoming.card.is_some() || (held >= SHOW && !aim.entered))
            && self.show_card(win).is_err()
        {
            self.stop_incoming(win);
        }
    }

    fn ask_opener(&self, app: &AppKey) {
        if self.incoming.openers.contains_key(app) {
            return;
        }
        let app = app.clone();
        self.jobs.submit(move || {
            let opener = shell::opener(&app);
            Reply::Opener(app, opener)
        });
    }

    fn show_card(&mut self, win: &Window) -> Result<()> {
        let Some(aim) = &self.incoming.aim else {
            return Ok(());
        };
        let files = !self.incoming.notes.borrow().files.is_empty();
        let opener = self.incoming.openers.get(&aim.group.app);
        let opener = opener.and_then(Option::as_ref).filter(|_| files);
        let windows = &aim.group.windows;
        if opener.is_none() && windows.len() < 2 {
            return Ok(());
        }
        let title = match (&windows[..], opener) {
            ([_, _, ..], Some((_, name))) => name,
            _ => self.caption(win, &aim.group),
        };
        let mark = match aim.group.app {
            AppKey::Files => paint::Mark::Files,
            AppKey::Manager => paint::Mark::Manager,
            _ => paint::Mark::App,
        };
        let mut head = Item::label([16, 14, WIDTH - 32, 18], Style::Program(mark, 12), title);
        head.art = self.art(&aim.group);
        let mut v = vec![head];
        let mut y = 44;
        if let Some((_, name)) = opener {
            let text = match win.uk() {
                false => format!("Drop to open in {name}"),
                true => format!("Відпустіть, щоб відкрити в {name}"),
            };
            v.push(Item::label([11, y, WIDTH - 22, 143], Style::Land, text));
            y += 143;
        }
        if windows.len() > 1 {
            y += if opener.is_some() { 10 } else { 0 };
            v.push(Item::label(
                [16, y, WIDTH - 32, 18],
                Style::Hint(false),
                win.tr(
                    "Hold over a window to show it",
                    "Затримайте над вікном, щоб показати",
                ),
            ));
            y += 23;
            for (n, task) in windows.iter().take(ROWS).enumerate() {
                v.push(
                    Item::label(
                        [8, y, WIDTH - 16, 34],
                        Style::Listed("\u{ecaa}"),
                        &task.title,
                    )
                    .button(ROW + n as u16, &task.title),
                );
                y += 35;
            }
        }
        let row = match aim.spot {
            Spot::Row(id) => id,
            _ => 0,
        };
        let (id, accepts, new) = (aim.id, opener.is_some(), self.incoming.card.is_none());
        if new {
            let mut card = Panel::new(win, id, title)?;
            card.passive = true;
            if let Some((_, target)) = &self.incoming.target {
                unsafe { RegisterDragDrop(card.hwnd, target)? };
            }
            self.incoming.card = Some(card);
        }
        let Some(card) = &mut self.incoming.card else {
            return Ok(());
        };
        self.incoming.notes.borrow_mut().card = Some((card.hwnd, id, accepts));
        card.update(win, (WIDTH, y + 12), v, row, row != 0)?;
        if new {
            self.layout(win);
        }
        Ok(())
    }

    fn hand_over(&mut self, win: &Window, id: u16, files: Vec<PathBuf>) {
        let aim = self.incoming.aim.as_ref().filter(|aim| aim.id == id);
        let group = aim.map(|aim| &aim.group);
        let app = group.or_else(|| self.buttons.get(usize::from(id - FIRST)));
        let opener = app.and_then(|group| self.incoming.openers.get(&group.app)?.clone());
        let sent = opener.is_some_and(|(image, _)| {
            self.jobs
                .submit(move || Reply::Opened(open_with(&image, &files)))
        });
        if !sent {
            self.not_opened(win);
        }
    }

    pub(super) fn not_opened(&self, win: &Window) {
        win.error(win.tr(
            "The program did not take the files\nIt did not start. The files stay where they were.",
            "Програма не прийняла файли\nВона не запустилася. Файли лишилися на своєму місці.",
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn over(bar: &Bar, spot: Option<Spot>) {
        bar.incoming.notes.borrow_mut().over = spot;
    }

    fn card(bar: &Bar) -> Option<(u16, bool)> {
        let notes = bar.incoming.notes.borrow();
        assert_eq!(notes.card.is_some(), bar.incoming.card.is_some());
        notes.card.map(|card| (card.1, card.2))
    }

    #[test]
    fn shows_a_card_after_a_pause_and_never_offers_to_move() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        let p = |v| win.px(v);
        win.bounds.set(RECT {
            left: 0,
            top: -p(1000),
            right: p(1440),
            bottom: p(48),
        });
        let task = |hwnd| Task {
            target: Target::capture(hwnd).unwrap(),
            app: AppKey::Image(r"C:\new_win-test\one.exe".into()),
            title: "Document".into(),
            active: false,
        };
        let (first, second) = (task(win.handle), task(win.child(FIRST)));
        bar.inventory.update(vec![first.clone()]);
        bar.layout(&win);
        let n = bar.buttons.iter().position(|g| g.app == first.app).unwrap();
        let id = FIRST + n as u16;
        bar.incoming.notes.borrow_mut().files = vec![r"C:\a.txt".into()];
        over(&bar, Some(Spot::Button(id)));
        let effect = |bar: &Bar, allowed| bar.incoming.notes.borrow().effect(allowed);
        let all = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        // Not known yet, or a program that opens no files.
        assert_eq!(effect(&bar, all), DROPEFFECT_NONE);
        let opener = (r"C:\new_win-test\one.exe".into(), "One".into());
        bar.opener_ready(first.app.clone(), Some(opener));
        assert_eq!(effect(&bar, all), DROPEFFECT_COPY);
        assert_eq!(effect(&bar, DROPEFFECT_LINK), DROPEFFECT_LINK);
        assert_eq!(effect(&bar, DROPEFFECT_MOVE), DROPEFFECT_NONE);

        let start = Instant::now();
        bar.watch_incoming(&win, start);
        assert_eq!(card(&bar), None);
        bar.watch_incoming(&win, start + SHOW);
        assert_eq!(card(&bar), Some((id, true)));
        let mut r = RECT::default();
        let hwnd = bar.incoming.card.as_ref().unwrap().hwnd;
        unsafe { GetWindowRect(hwnd, &mut r)? };
        let size = [r.right - r.left, r.bottom - r.top];
        assert_eq!(size, [280, 199].map(p));
        // Crossing the gap keeps the card, leaving removes it.
        over(&bar, None);
        bar.watch_incoming(&win, start + SHOW * 2);
        over(&bar, Some(Spot::Card));
        bar.watch_incoming(&win, start + SHOW * 3);
        assert_eq!(effect(&bar, all), DROPEFFECT_COPY);
        assert!(card(&bar).is_some());
        over(&bar, None);
        bar.watch_incoming(&win, start + SHOW * 4);
        bar.watch_incoming(&win, start + SHOW * 4 + LEAVE);
        assert!(card(&bar).is_none() && bar.incoming.aim.is_none());

        // Several windows are listed, and a row takes no files itself.
        bar.inventory.update(vec![first, second]);
        bar.layout(&win);
        over(&bar, Some(Spot::Button(id)));
        bar.watch_incoming(&win, start);
        bar.watch_incoming(&win, start + ENTER);
        assert_eq!(card(&bar), Some((id, true)));
        over(&bar, Some(Spot::Row(ROW + 1)));
        bar.watch_incoming(&win, start + ENTER);
        assert_eq!(effect(&bar, all), DROPEFFECT_NONE);
        assert_eq!(bar.incoming.card.as_ref().unwrap().focused(), ROW + 1);

        // The files of a drop are given to the program once.
        bar.incoming.notes.borrow_mut().dropped = Some((id, vec![r"C:\a.txt".into()]));
        bar.watch_incoming(&win, start + ENTER);
        assert!(card(&bar).is_none() && bar.incoming.notes.borrow().dropped.is_none());
        let next = || bar.jobs.inbox.recv_timeout(Duration::from_secs(10)).ok();
        let sent = std::iter::from_fn(next).find_map(|reply| match reply {
            Reply::Opened(started) => Some(started),
            _ => None,
        });
        assert_eq!(sent, Some(false));
        Ok(())
    }
}
