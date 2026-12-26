//! Programs pinned to the bar: starting a closed one, the order of all program
//! buttons and closing every window of a program.
use super::*;
use crate::workspace::closing::{Closing, Step};
use new_win::native::tasks::pins::{Pin, Pins, Store};

pub(super) const CLOSING: usize = 13;
pub(super) const STARTING: usize = 23;
/// A program that shows no window for so long probably has none.
const PATIENCE: Duration = Duration::from_secs(10);

/// Pins together with the order of all buttons at that moment.
pub(super) type Order = (Pins, Vec<AppKey>);

struct Move {
    app: AppKey,
    from: POINT,
    /// Between which programs it would land, counted from the left.
    to: Option<usize>,
    started: bool,
    keyboard: bool,
}

#[derive(Default)]
pub(super) struct Programs {
    store: Option<Store>,
    /// The profile, also when its pins cannot be read.
    pub folder: Option<std::path::PathBuf>,
    /// What the file holds.
    saved: Order,
    saving: bool,
    /// Start changed the file while the bar was writing it.
    changed: bool,
    pub icons: HashMap<AppKey, Option<Rc<Icon>>>,
    waiting: Option<(AppKey, Instant)>,
    moving: Option<Move>,
    /// The button is released after a move, so it does not press the program.
    moved: bool,
    closing: Option<Closing>,
}

/// One program on the bar. Separate windows make several buttons.
struct Run {
    first: usize,
    left: i32,
    right: i32,
}

impl Bar {
    /// Without a readable file the usual pins stay and cannot be changed.
    pub(super) fn open_pins(&mut self, folder: std::path::PathBuf) {
        let store = Store::new(folder.clone());
        self.pins.folder = Some(folder);
        if let Ok(pins) = store.load() {
            self.inventory.restore(pins.clone(), &[]);
            self.pins.saved = (pins, self.inventory.order());
            self.pins.store = Some(store);
        }
    }

    pub(super) fn caption<'a>(&'a self, win: &'a Window, group: &'a Group) -> &'a str {
        match &group.app {
            AppKey::Files => win.tr("Files", "Провідник"),
            AppKey::Manager => win.tr("Task Manager", "Диспетчер завдань"),
            app => match (group.windows.first(), self.inventory.pin(app)) {
                (Some(task), _) => &task.title,
                (None, Some(pin)) => &pin.name,
                (None, None) => "",
            },
        }
    }

    /// The state of a button without windows, for its accessible name.
    pub(super) fn closed_state(&self, win: &Window, app: &AppKey) -> &'static str {
        match (self.starting(app).is_some(), win.uk()) {
            (true, false) => ", starting",
            (true, true) => ", запускається",
            (false, false) => ", pinned",
            (false, true) => ", закріплено",
        }
    }

    /// Since when.
    pub(super) fn starting(&self, app: &AppKey) -> Option<Instant> {
        let (waiting, since) = self.pins.waiting.as_ref()?;
        (waiting == app).then_some(*since)
    }

    /// The light below a program that starts goes on.
    pub(super) fn show_starting(&self, win: &Window) {
        let button = self.pins.waiting.as_ref().and_then(|(app, _)| {
            let place = self.buttons.iter().position(|g| g.app == *app)?;
            Some(FIRST + place as u16)
        });
        match button {
            Some(id) => win.repaint(id),
            None => win.stop_timer(STARTING),
        }
    }

    /// Start a closed program once. Its button waits for the first window.
    pub(super) fn open_closed(&mut self, win: &Window, app: AppKey) {
        if self.starting(&app).is_some() {
            return;
        }
        match &app {
            AppKey::Files => launch(win, "--files", None),
            AppKey::Manager => launch(win, "--processes", None),
            _ => {
                let Some(pin) = self.inventory.pin(&app).cloned() else {
                    return;
                };
                let started = app.clone();
                let job = move || Reply::Started(started, shell::launch_pin(&pin));
                if !self.jobs.submit(job) {
                    return self.command_error(win);
                }
            }
        }
        self.pins.waiting = Some((app, Instant::now()));
        self.layout(win);
        if win.animations() {
            win.timer(STARTING, 30);
        }
    }

    pub(super) fn started(&mut self, win: &Window, app: AppKey, result: Result<()>) {
        let Err(error) = result else {
            return;
        };
        if self.starting(&app).is_some() {
            self.pins.waiting = None;
            self.layout(win);
        }
        let is = |code: WIN32_ERROR| error.code() == code.to_hresult();
        // The user has declined a question of Windows.
        if is(ERROR_CANCELLED) {
            return;
        }
        let name = self.inventory.pin(&app).map_or("", |p| &p.name);
        if is(ERROR_FILE_NOT_FOUND) || is(ERROR_PATH_NOT_FOUND) {
            let text = match win.uk() {
                false => format!(
                    "Remove “{name}” from the taskbar?\nWindows can no longer find this \
                     program. It may have been moved or uninstalled."
                ),
                true => format!(
                    "Прибрати «{name}» з панелі?\nWindows більше не знаходить цю програму. \
                     Можливо, її перенесли або видалили."
                ),
            };
            if win.confirm_action(&text, win.tr("Unpin", "Відкріпити"), false) {
                self.unpin(win, &app);
            }
        } else {
            let title = match win.uk() {
                false => format!("Could not start “{name}”"),
                true => format!("Не вдалося запустити «{name}»"),
            };
            win.error(&format!("{title}\n{}", win.why(&error.into())));
        }
    }

    /// Called after every inventory and by the timer of the bar.
    pub(super) fn settle_start(&mut self, win: &Window) {
        let Some((app, since)) = &self.pins.waiting else {
            return;
        };
        let open = |g: &Group| g.app == *app && !g.windows.is_empty();
        if since.elapsed() > PATIENCE || self.buttons.iter().any(open) {
            self.pins.waiting = None;
            self.layout(win);
        }
    }

    /// The name and the entry of the program are read by a worker.
    pub(super) fn pin(&mut self, win: &Window, group: &Group) {
        let app = group.app.clone();
        if matches!(app, AppKey::Files | AppKey::Manager) {
            return self.pinned(win, Some(Pin::own(app)));
        }
        let Some(target) = group.windows.first().map(|t| t.target) else {
            return;
        };
        let job = move || Reply::Pinned(target.window().and_then(|w| shell::pin(w, app)));
        if !self.jobs.submit(job) {
            self.command_error(win);
        }
    }

    pub(super) fn pinned(&mut self, win: &Window, pin: Option<Pin>) {
        let Some(pin) = pin.filter(|_| self.inventory.pins().0.len() < MAX_BUTTONS) else {
            return win.error(win.tr(
                "Could not pin this program.",
                "Не вдалося закріпити цю програму.",
            ));
        };
        self.inventory.add_pin(pin);
        self.layout(win);
        self.save_pins(win);
    }

    pub(super) fn unpin(&mut self, win: &Window, app: &AppKey) {
        self.inventory.unpin(app);
        self.layout(win);
        self.save_pins(win);
    }

    /// One write at a time. A change made meanwhile is written after it.
    pub(super) fn save_pins(&mut self, win: &Window) {
        // Only the main display has pins.
        if self.pins.saving || !win.primary() {
            return;
        }
        let next = (self.inventory.pins(), self.inventory.order());
        if self.pins.saved.0 == next.0 {
            self.pins.saved.1 = next.1;
            return;
        }
        let ticket = self.writers.upgrade();
        self.pins.saving = self.pins.store.clone().is_some_and(|store| {
            self.jobs.submit(move || {
                let _ticket = ticket;
                Reply::PinsSaved(store.save(&next.0).is_ok().then_some(next))
            })
        });
        if !self.pins.saving {
            self.pins_saved(win, None);
        }
    }

    /// Start has changed the file. Only its change is taken over, so programs
    /// moved or pinned here in the meantime stay.
    pub(super) fn reload_pins(&mut self, win: &Window) {
        self.pins.changed = self.pins.saving;
        if self.pins.saving {
            return;
        }
        let Some(Ok(next)) = self.pins.store.as_ref().map(Store::load) else {
            return;
        };
        let known = |pins: &Pins, app: &AppKey| pins.0.iter().any(|p| p.app == *app);
        let old = std::mem::replace(&mut self.pins.saved.0, next.clone());
        for pin in old.0.iter().filter(|p| !known(&next, &p.app)) {
            self.inventory.unpin(&pin.app);
        }
        for pin in next.0.into_iter().filter(|p| !known(&old, &p.app)) {
            self.inventory.add_pin(pin);
        }
        self.pins.saved.1 = self.inventory.order();
        self.layout(win);
        self.save_pins(win);
    }

    /// After a failure the bar shows what the file still holds.
    pub(super) fn pins_saved(&mut self, win: &Window, saved: Option<Order>) {
        self.pins.saving = false;
        if let Some(saved) = saved {
            self.pins.saved = saved;
            return match self.pins.changed {
                true => self.reload_pins(win),
                false => self.save_pins(win),
            };
        }
        let (pins, order) = self.pins.saved.clone();
        self.inventory.restore(pins, &order);
        self.layout(win);
        if self.pins.changed {
            self.reload_pins(win);
        }
        win.error(win.tr(
            "Could not save the pinned programs. The previous list is back.",
            "Не вдалося зберегти закріплені програми. Повернуто попередній список.",
        ));
    }

    fn runs(&self) -> Vec<Run> {
        let mut runs: Vec<Run> = Vec::new();
        for slot in &self.layout.slots {
            let Role::App(n) = slot.role else {
                continue;
            };
            let right = slot.left + slot.width;
            match runs.last_mut() {
                Some(run) if self.buttons[run.first].app == self.buttons[n].app => {
                    run.right = right;
                }
                _ => runs.push(Run {
                    first: n,
                    left: slot.left,
                    right,
                }),
            }
        }
        runs
    }

    fn run_of(&self, app: &AppKey) -> Option<usize> {
        let runs = self.runs();
        runs.iter().position(|r| self.buttons[r.first].app == *app)
    }

    /// The button that shows the landing place, and whether it is on its right.
    pub(super) fn landing_mark(&self) -> Option<(usize, bool)> {
        let to = self.pins.moving.as_ref().filter(|m| m.started)?.to?;
        match self.runs().get(to) {
            Some(run) => Some((run.first, false)),
            None => Some((self.layout.visible.checked_sub(1)?, true)),
        }
    }

    fn landing_at(&self, win: &Window, p: POINT) -> Option<usize> {
        let mut bar = RECT::default();
        unsafe { GetWindowRect(win.handle, &mut bar) }.ok()?;
        let runs = self.runs();
        let (first, last) = (runs.first()?, runs.last()?);
        let x = p.x - bar.left;
        // One free button on both sides also belongs to the programs.
        let room = 44;
        if !(bar.top..bar.bottom).contains(&p.y)
            || !(win.px(first.left - room)..win.px(last.right + room)).contains(&x)
        {
            return None;
        }
        let middle = |r: &&Run| win.px(r.left + r.right) / 2 < x;
        Some(runs.iter().filter(middle).count())
    }

    pub(super) fn cancel_move(&mut self, win: &Window) {
        if let Some(moving) = self.pins.moving.take()
            && moving.started
        {
            self.pins.moved = !moving.keyboard;
            self.layout(win);
        }
    }

    fn finish_move(&mut self, win: &Window) {
        let Some(moving) = self.pins.moving.take().filter(|m| m.started) else {
            return;
        };
        self.pins.moved = !moving.keyboard;
        self.held = None;
        if let Some(to) = moving.to {
            let runs = self.runs();
            // Behind the last visible program come those in the menu.
            let next = runs.get(to).map_or(self.layout.visible, |r| r.first);
            let before = self.buttons.get(next).map(|g| g.app.clone());
            self.inventory.place(&moving.app, before.as_ref());
        }
        self.layout(win);
        self.save_pins(win);
        if moving.keyboard
            && let Some(n) = self.run_of(&moving.app)
        {
            win.focus(FIRST + self.runs()[n].first as u16);
        }
    }

    /// The timer notices a release or a lost focus outside of the bar.
    pub(super) fn watch_move(&mut self, win: &Window) {
        use crate::workspace::window::held;
        let Some(moving) = &self.pins.moving else {
            self.pins.moved &= held(VK_LBUTTON);
            return;
        };
        let front = unsafe { GetForegroundWindow() };
        if moving.keyboard && front != win.handle || !moving.keyboard && !held(VK_LBUTTON) {
            self.cancel_move(win);
        }
    }

    pub(super) fn take_moved(&mut self) -> bool {
        std::mem::take(&mut self.pins.moved)
    }

    pub(super) fn move_pointer(&mut self, win: &Window, id: u16, msg: u32) {
        match msg {
            WM_LBUTTONDOWN => {
                self.cancel_move(win);
                self.pins.moved = false;
                if self.visible_app(id) {
                    self.pins.moving = Some(Move {
                        app: self.buttons[usize::from(id - FIRST)].app.clone(),
                        from: flyout::Panel::point(),
                        to: None,
                        started: false,
                        keyboard: false,
                    });
                }
            }
            WM_MOUSEMOVE if self.pins.moving.as_ref().is_some_and(|m| !m.keyboard) => {
                let escape = crate::workspace::window::held(VK_ESCAPE);
                if escape || unsafe { GetCapture() } != win.child(id) {
                    self.cancel_move(win);
                } else {
                    self.drag_to(win, flyout::Panel::point());
                }
            }
            WM_LBUTTONUP => self.finish_move(win),
            _ => {}
        }
    }

    fn drag_to(&mut self, win: &Window, p: POINT) {
        let to = self.landing_at(win, p);
        let Some(moving) = &mut self.pins.moving else {
            return;
        };
        let far = (p.x - moving.from.x).abs().max((p.y - moving.from.y).abs());
        if !moving.started && far < win.px(5) {
            return;
        }
        if !moving.started || moving.to != to {
            moving.started = true;
            moving.to = to;
            self.layout(win);
        }
    }

    /// The same without a pointer: arrows choose the place, Enter confirms it.
    pub(super) fn begin_move(&mut self, win: &Window, app: &AppKey) {
        let Some(at) = self.run_of(app) else {
            return;
        };
        self.pins.moving = Some(Move {
            app: app.clone(),
            from: POINT::default(),
            to: Some(at),
            started: true,
            keyboard: true,
        });
        win.focus(FIRST + self.runs()[at].first as u16);
        self.layout(win);
    }

    /// Where the program would stand, for its accessible name.
    pub(super) fn move_state(&self, win: &Window, app: &AppKey) -> Option<String> {
        let moving = self.pins.moving.as_ref();
        let to = moving.filter(|m| m.keyboard && m.app == *app)?.to?;
        let own = self.run_of(app)?;
        let place = if to > own { to } else { to + 1 };
        let count = self.runs().len();
        Some(match win.uk() {
            false => format!(", moving, place {place} of {count}"),
            true => format!(", переміщення, місце {place} з {count}"),
        })
    }

    pub(super) fn move_key(&mut self, win: &Window, key: VIRTUAL_KEY) -> bool {
        let Some(moving) = self.pins.moving.as_ref().filter(|m| m.keyboard) else {
            return false;
        };
        let (own, last) = (self.run_of(&moving.app), self.runs().len() - 1);
        let (Some(own), Some(to)) = (own, moving.to) else {
            self.cancel_move(win);
            return true;
        };
        // Both sides of its own button are the same place.
        let place = if to > own { to - 1 } else { to };
        let place = match key {
            VK_LEFT => place.saturating_sub(1),
            VK_RIGHT => (place + 1).min(last),
            VK_HOME => 0,
            VK_END => last,
            VK_RETURN | VK_SPACE => {
                self.finish_move(win);
                return true;
            }
            _ => {
                self.cancel_move(win);
                return key == VK_ESCAPE;
            }
        };
        if let Some(moving) = &mut self.pins.moving {
            moving.to = Some(if place > own { place + 1 } else { place });
        }
        self.layout(win);
        true
    }

    /// An ordinary request to one window after another. A window that stays, or
    /// a declined question about unsaved work, ends the sequence.
    pub(super) fn close_windows(&mut self, win: &Window, targets: Vec<Target>) {
        self.pins.closing = Closing::start(targets);
        if self.pins.closing.is_some() {
            return win.timer(CLOSING, 60);
        }
        self.tick(win, true);
        self.command_error(win);
    }

    pub(super) fn watch_closing(&mut self, win: &Window) {
        let step = self.pins.closing.as_mut().map(Closing::step);
        if step != Some(Step::Waiting) {
            self.pins.closing = None;
            win.stop_timer(CLOSING);
            if step == Some(Step::Stayed) {
                self.renew(win);
            }
            self.tick(win, true);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn image(name: &str) -> AppKey {
        AppKey::Image(format!(r"C:\no such folder\{name}.exe").into())
    }
    fn pin(name: &str) -> Pin {
        Pin {
            app: image(name),
            id: String::new(),
            name: name.into(),
        }
    }
    fn folder(name: &str) -> std::path::PathBuf {
        let folder = format!("new_win-pins-{name}-{}", std::process::id());
        std::env::temp_dir().join(folder)
    }

    /// Files, Task Manager and two closed programs on a wide bar.
    fn opened(folder: &std::path::Path) -> Result<(Window, Bar)> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        bar.open_pins(folder.into());
        for name in ["one", "two"] {
            bar.inventory.add_pin(pin(name));
        }
        bar.layout(&win);
        bar.save_pins(&win);
        settle(&mut bar, &win);
        Ok((win, bar))
    }

    fn settle(bar: &mut Bar, win: &Window) {
        let start = Instant::now();
        while bar.pins.saving {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
            bar.ready(win);
        }
    }

    /// The middle of a button, moved by some pixels of the layout.
    fn on(bar: &Bar, win: &Window, n: usize, dx: i32) -> POINT {
        let mut at = RECT::default();
        unsafe { GetWindowRect(win.handle, &mut at) }.unwrap();
        let slot = bar.layout.find(Role::App(n)).unwrap();
        POINT {
            x: at.left + win.px(slot.left + slot.width / 2 + dx),
            y: at.top + win.px(20),
        }
    }

    fn drag(bar: &mut Bar, win: &Window, from: usize, to: POINT) {
        bar.pins.moving = Some(Move {
            app: bar.buttons[from].app.clone(),
            from: on(bar, win, from, 0),
            to: None,
            started: false,
            keyboard: false,
        });
        bar.drag_to(win, to);
    }

    #[test]
    fn a_dragged_program_keeps_its_new_place_after_a_restart() -> Result<()> {
        let folder = folder("drag");
        let (win, mut bar) = opened(&folder)?;
        let [files, manager] = [AppKey::Files, AppKey::Manager];
        let near = on(&bar, &win, 3, 2);
        drag(&mut bar, &win, 3, near);
        assert!(bar.landing_mark().is_none());
        bar.finish_move(&win);
        assert!(!bar.take_moved());

        let left = on(&bar, &win, 1, -5);
        drag(&mut bar, &win, 3, left);
        assert_eq!(bar.landing_mark(), Some((1, false)));
        bar.finish_move(&win);
        assert!(bar.take_moved() && !bar.take_moved());
        let order = [files.clone(), image("two"), manager.clone(), image("one")];
        assert_eq!(bar.inventory.order(), order);

        let right = on(&bar, &win, 3, 30);
        drag(&mut bar, &win, 0, right);
        assert_eq!(bar.landing_mark(), Some((3, true)));
        bar.finish_move(&win);
        settle(&mut bar, &win);
        let order = [image("two"), manager, image("one"), files];
        assert_eq!(bar.inventory.order(), order);

        // Outside of the bar the program returns.
        let mut away = on(&bar, &win, 3, 0);
        away.y -= win.px(200);
        drag(&mut bar, &win, 0, away);
        assert_eq!(bar.landing_mark(), None);
        bar.finish_move(&win);
        assert_eq!(bar.inventory.order(), order);

        let mut other = Bar::build(&mut Window::isolated(Surface::Bar)?, None, Writers::new())?;
        other.open_pins(folder.clone());
        assert_eq!(other.inventory.order(), order);
        std::fs::remove_dir_all(folder).unwrap();
        Ok(())
    }

    #[test]
    fn arrows_move_a_program_and_escape_leaves_it() -> Result<()> {
        let folder = folder("keys");
        let (win, mut bar) = opened(&folder)?;
        let before = bar.inventory.order();
        bar.begin_move(&win, &before[1]);
        assert!(bar.move_key(&win, VK_RIGHT));
        assert_eq!(bar.landing_mark(), Some((3, false)));
        assert!(
            bar.move_state(&win, &before[1])
                .is_some_and(|s| s.contains('3') && s.contains('4'))
        );
        assert!(bar.move_key(&win, VK_ESCAPE));
        assert!(!bar.move_key(&win, VK_ESCAPE));
        assert_eq!(bar.inventory.order(), before);
        bar.begin_move(&win, &before[1]);
        assert!(bar.move_key(&win, VK_END) && bar.move_key(&win, VK_LEFT));
        assert!(bar.move_key(&win, VK_RETURN));
        let [a, b, c, d] = [0, 2, 1, 3].map(|n| before[n].clone());
        assert_eq!(bar.inventory.order(), [a, b, c, d]);
        assert!(!bar.take_moved());
        settle(&mut bar, &win);
        std::fs::remove_dir_all(folder).unwrap();
        Ok(())
    }

    #[test]
    fn a_failed_write_brings_the_previous_pins_back() -> Result<()> {
        let folder = folder("failed");
        let (win, mut bar) = opened(&folder)?;
        let before = bar.inventory.order();
        // Another program has changed the file.
        let other = Store::new(folder.clone());
        other.load().unwrap();
        other.save(&Pins(Vec::new())).unwrap();
        bar.unpin(&win, &before[2]);
        assert_eq!(bar.buttons.len(), 3);
        settle(&mut bar, &win);
        assert_eq!(bar.inventory.order(), before);
        assert_eq!(bar.buttons.len(), 4);
        std::fs::remove_dir_all(&folder).unwrap();

        // Without a file nothing can be pinned, and nothing is reported before.
        let mut bar = Bar::build(&mut Window::isolated(Surface::Bar)?, None, Writers::new())?;
        bar.save_pins(&win);
        bar.pinned(&win, Some(pin("one")));
        assert_eq!(bar.inventory.pins(), Pins::default());
        Ok(())
    }

    #[test]
    fn a_pin_from_start_joins_the_bar_and_keeps_its_order() -> Result<()> {
        let folder = folder("start-pin");
        let (win, mut bar) = opened(&folder)?;
        let [files, manager] = [AppKey::Files, AppKey::Manager];
        bar.inventory.place(&image("two"), Some(&files));
        bar.save_pins(&win);
        // Told while the bar is still writing its own change.
        bar.reload_pins(&win);
        assert!(bar.pins.changed);
        settle(&mut bar, &win);
        assert!(!bar.pins.changed);

        let start = Store::new(folder.clone());
        let mut pins = start.load().unwrap();
        pins.0.push(pin("three"));
        start.save(&pins).unwrap();
        bar.reload_pins(&win);
        let order = [image("two"), files, manager, image("one"), image("three")];
        assert_eq!(bar.inventory.order(), order);
        assert_eq!(bar.buttons.len(), 5);

        pins.0.retain(|p| p.app != image("one"));
        start.save(&pins).unwrap();
        bar.reload_pins(&win);
        assert!(!bar.pins.saving, "nothing of its own to write");
        assert_eq!(bar.inventory.pins(), start.load().unwrap());
        assert_eq!(bar.buttons.len(), 4);
        std::fs::remove_dir_all(folder).unwrap();
        Ok(())
    }

    #[test]
    fn a_closed_program_waits_for_its_window_or_its_failure() -> Result<()> {
        let folder = folder("start");
        let (win, mut bar) = opened(&folder)?;
        std::fs::remove_dir_all(folder).unwrap();
        let app = image("one");
        let wait = |bar: &mut Bar| bar.pins.waiting = Some((image("one"), Instant::now()));
        wait(&mut bar);
        bar.started(&win, app.clone(), Ok(()));
        bar.settle_start(&win);
        assert!(bar.starting(&app).is_some());
        // Already on its way, so a second click starts nothing.
        bar.open_closed(&win, app.clone());
        for code in [ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, ERROR_ACCESS_DENIED] {
            wait(&mut bar);
            bar.started(&win, app.clone(), Err(code.to_hresult().into()));
            assert!(bar.starting(&app).is_none());
        }
        assert!(bar.inventory.pin(&app).is_some());
        wait(&mut bar);
        let task = Task {
            target: Target::capture(win.handle).unwrap(),
            app: app.clone(),
            title: "One".into(),
            active: false,
        };
        bar.inventory.update(vec![task]);
        bar.layout(&win);
        bar.settle_start(&win);
        assert!(bar.starting(&app).is_none());
        Ok(())
    }
}
