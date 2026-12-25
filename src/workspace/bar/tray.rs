//! Icons of other programs: those that the user put on the bar and the panel
//! with the rest behind the arrow. Their list belongs to `native::tray`.
use super::{
    flyout::{Art, Item, Panel, Style},
    *,
};
use crate::{
    surface,
    workspace::window::{Menu, held},
};
use new_win::{
    native::tray::{self, Press, Refusal},
    start::commands::Command,
    taskbar::layout::ICON,
};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};

pub(super) const GRID: u16 = 2000;
pub(super) const WATCH: usize = 12;
const SETTINGS: u16 = 300;
const COLUMNS: usize = 5;
/// The first icon and the steps to the next one.
const FIRST_CELL: (i32, i32) = (21, 57);
const STEP: (i32, i32) = (51, 50);
const CELL: i32 = 42;

#[derive(Clone)]
struct Program {
    serial: u64,
    /// One line for the hint and the accessible name.
    name: String,
    icon: Option<Rc<Icon>>,
    art: Option<Art>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spot {
    /// Before the icon with this number, or last.
    Bar(usize),
    Hidden(usize),
}

struct Drag {
    serial: u64,
    from: POINT,
    moved: bool,
    to: Option<Spot>,
}

/// The menu of a program is open above the panel.
struct Shown {
    serial: u64,
    since: Instant,
    seen: bool,
}

#[derive(Default)]
pub(super) struct Icons {
    source: Vec<tray::Icon>,
    all: Vec<Program>,
    /// How many of them, from the first, belong on the bar.
    pub pinned: usize,
    pressed: Option<u64>,
    /// The button is released after a drag, so it does not press the icon.
    dragged: bool,
    last: Option<(u64, Instant)>,
    drag: Option<Drag>,
    menu: Option<Shown>,
    /// Why the last press did nothing.
    notice: Option<&'static str>,
}

pub(super) fn on_bar(id: u16) -> Option<usize> {
    let n = usize::from(id.checked_sub(ICONS)?);
    (n < MAX_ICONS).then_some(n)
}

/// A tip can have several lines or none.
fn name(tip: &str, key: &str) -> String {
    let lines: Vec<_> = tip
        .split(char::is_control)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if !lines.is_empty() {
        return lines.join(" · ");
    }
    let path = key.rsplit_once('|').map_or(key, |(path, _)| path);
    let stem = std::path::Path::new(path).file_stem();
    stem.map_or(key.into(), |s| s.to_string_lossy().into_owned())
}

impl Program {
    fn of(icon: &tray::Icon) -> Self {
        let handle = icon.image.as_ref().map(|image| image.handle());
        let copy = handle.and_then(|h| unsafe { CopyIcon(h) }.ok());
        Self {
            serial: icon.serial,
            name: name(&icon.tip, &icon.key),
            icon: copy.map(|h| Rc::new(Icon(h))),
            art: handle
                .and_then(surface::Surface::from_handle)
                .map(|s| Art(Rc::new(s))),
        }
    }
}

/// Nothing that has a place or a name is different.
fn only_pictures(old: &[tray::Icon], new: &[tray::Icon]) -> bool {
    old.iter()
        .map(|i| (i.serial, &i.key, &i.tip))
        .eq(new.iter().map(|i| (i.serial, &i.key, &i.tip)))
}

/// Windows gives the foreground only to the program with the last input, and that
/// was the Escape in the menu. Share the input with it for this moment.
fn come_back(panel: &Panel) {
    unsafe {
        let front = GetForegroundWindow();
        if IsHungAppWindow(front).as_bool() {
            return;
        }
        let (own, other) = (GetCurrentThreadId(), GetWindowThreadProcessId(front, None));
        let shared = AttachThreadInput(own, other, true).as_bool();
        panel.activate();
        if shared {
            let _ = AttachThreadInput(own, other, false);
        }
    }
}

/// The free place nearest to a point of the panel.
fn cell((x, y): (i32, i32), count: usize) -> usize {
    let column = ((x - FIRST_CELL.0 + (STEP.0 - CELL) / 2 + STEP.0 / 2) / STEP.0).clamp(0, 5);
    let row = ((y - FIRST_CELL.1).max(0) / STEP.1) as usize;
    (row * COLUMNS + column as usize).min(count)
}

impl Bar {
    /// Begin to show icons. The list is one for all displays, so only the main
    /// bar receives them.
    pub(super) fn follow_icons(&self, win: &Window) {
        let tray = tray::shared();
        tray.listen(win.handle, crate::workspace::window::WAKE);
        if win.primary() {
            self.jobs.submit(|| {
                // Without its file the tray still works, but keeps no new order.
                let _ = shell::data_dir().map(|folder| tray.open(folder));
                tray.start();
                Reply::Command(true)
            });
        }
    }

    /// Another Windows has no list. The arrow then opens the menu.
    pub(super) fn icons_ready(&self) -> bool {
        tray::shared().running()
    }

    fn icons_shown(&self) -> usize {
        let icon = |s: &&Slot| matches!(s.role, Role::Icon(_));
        self.layout.slots.iter().filter(icon).count()
    }

    fn landing(&self) -> Option<Spot> {
        self.programs.drag.as_ref().and_then(|d| d.to)
    }
    pub(super) fn lands_last(&self) -> bool {
        self.landing() == Some(Spot::Bar(self.icons_shown()))
    }
    pub(super) fn lands_hidden(&self) -> bool {
        matches!(self.landing(), Some(Spot::Hidden(_)))
    }

    pub(super) fn icon_button(&self, win: &Window, id: u16, n: usize) {
        let Some(program) = self.programs.all.get(n) else {
            return;
        };
        let mut item = paint::Item::new(Role::Icon(n));
        item.insert = self.landing() == Some(Spot::Bar(n));
        let button = Button {
            label: symbol(&program.name),
            icon: program.icon.clone(),
            bar: Some(item),
            ..Default::default()
        };
        win.draw_button(id, &program.name, button);
    }

    pub(super) fn poll_icons(&mut self, win: &Window) {
        if self.programs.drag.is_some() {
            if held(VK_LBUTTON) {
                return;
            }
            let moved = self.programs.drag.as_ref().is_some_and(|d| d.moved);
            let _ = self.cancel_icon(win);
            self.settle_panel(win, moved);
        }
        let (source, pinned) = tray::shared().icons();
        if (&source, pinned) == (&self.programs.source, self.programs.pinned) {
            return;
        }
        let all = source
            .iter()
            .map(|icon| {
                let same = self.programs.source.iter().position(|old| old == icon);
                same.map_or_else(|| Program::of(icon), |n| self.programs.all[n].clone())
            })
            .collect();
        let old = std::mem::replace(&mut self.programs.source, source);
        let done = if pinned == self.programs.pinned && only_pictures(&old, &self.programs.source) {
            self.accept_pictures(win, &old, all)
        } else {
            self.accept_icons(win, all, pinned)
        };
        if done.is_err() {
            self.hide_panel(win);
        }
    }

    /// A program can change its picture many times a second, so nothing else is
    /// drawn again.
    fn accept_pictures(
        &mut self,
        win: &Window,
        old: &[tray::Icon],
        all: Vec<Program>,
    ) -> Result<()> {
        self.programs.all = all;
        let shown = self.icons_shown();
        let new = self.programs.source.iter();
        let changed: Vec<_> = (0..)
            .zip(new.zip(old))
            .filter(|(_, (a, b))| a != b)
            .collect();
        for &(n, _) in changed.iter().filter(|(n, _)| *n < shown) {
            self.icon_button(win, status::id(Role::Icon(n)), n);
        }
        if changed.iter().any(|(n, _)| *n >= shown) {
            let focus = self.panel().map_or(0, |p| p.focused());
            self.render_icons(win, focus)?;
        }
        Ok(())
    }

    /// The focus follows the icon, not its position.
    fn accept_icons(&mut self, win: &Window, all: Vec<Program>, pinned: usize) -> Result<()> {
        let focus = self.panel().map_or(0, |p| p.focused());
        let index = self.icon_at(focus);
        let serial = index.map(|n| self.programs.all[n].serial);
        self.programs.all = all;
        self.programs.pinned = pinned;
        self.layout(win);
        let shown = self.icons_shown();
        let count = self.programs.all.len() - shown;
        let found = serial.and_then(|s| self.programs.all.iter().position(|p| p.serial == s));
        let focus = match (found, index) {
            (Some(n), _) if n >= shown => GRID + (n - shown) as u16,
            // It has gone. The nearest one takes its place.
            (_, Some(_)) if count > 0 => focus.min(GRID + count as u16 - 1),
            _ => focus,
        };
        self.render_icons(win, focus)
    }

    /// Position in the whole list of an icon in the panel or on the bar.
    fn icon_at(&self, id: u16) -> Option<usize> {
        let n = match on_bar(id) {
            Some(n) => n,
            None => usize::from(id.checked_sub(GRID)?) + self.icons_shown(),
        };
        (n < self.programs.all.len()).then_some(n)
    }

    pub(super) fn icons_panel(&mut self, win: &Window, keyboard: bool) -> Result<()> {
        self.open_icons(win, keyboard, false)
    }

    /// `passive` leaves the foreground, and with it the held button, alone.
    fn open_icons(&mut self, win: &Window, keyboard: bool, passive: bool) -> Result<()> {
        let from = [TRAY, STATUS, REST]
            .into_iter()
            .find(|&id| self.layout.slots.iter().any(|s| status::id(s.role) == id))
            .unwrap_or(TRAY);
        self.hide_panel(win);
        self.programs.notice = None;
        self.programs.menu = None;
        let mut panel = Panel::new(win, from, win.tr("System tray", "Системний трей"))?;
        panel.passive = passive;
        self.overlay = Some(Overlay::Icons(panel));
        self.mark_panel(win, from);
        self.render_icons_as(win, GRID, keyboard)
    }

    fn render_icons(&mut self, win: &Window, focus: u16) -> Result<()> {
        let keyboard = self.panel().is_some_and(|p| p.keyboard());
        self.render_icons_as(win, focus, keyboard)
    }

    fn render_icons_as(&mut self, win: &Window, focus: u16, keyboard: bool) -> Result<()> {
        let hint = self.hint(win, focus, keyboard);
        let shown = self.icons_shown();
        let landing = self.landing();
        let Some(Overlay::Icons(panel)) = &mut self.overlay else {
            return Ok(());
        };
        let hidden = &self.programs.all[shown..];
        let rows = hidden.len().div_ceil(COLUMNS).max(1) as i32;
        let settings = win.tr("Icons on the taskbar", "Значки на панелі");
        let mut v = vec![
            Item::label(
                [20, 17, 200, 22],
                Style::Heading,
                win.tr("System tray", "Системний трей"),
            ),
            Item::label([245, 12, 32, 32], Style::Tool(16), "\u{e9e9}").button(SETTINGS, settings),
        ];
        let place = |n: usize| {
            let (column, row) = ((n % COLUMNS) as i32, (n / COLUMNS) as i32);
            (FIRST_CELL.0 + STEP.0 * column, FIRST_CELL.1 + STEP.1 * row)
        };
        // shortcut: the whole panel grows and scrolls at the edge of the screen.
        // Give the rows their own area if anyone has more than thirty icons.
        for (n, program) in hidden.iter().enumerate() {
            let (x, y) = place(n);
            let mut item = Item::label([x, y, CELL, CELL], Style::Icon, symbol(&program.name))
                .button(GRID + n as u16, &program.name);
            item.art = program.art.clone();
            v.push(item);
        }
        if hidden.is_empty() {
            let text = if shown == 0 {
                win.tr("No program shows an icon", "Жодна програма не має значка")
            } else {
                win.tr("No hidden icons", "Прихованих значків немає")
            };
            v.push(Item::label([20, 66, 248, 24], Style::Notice, text));
        }
        if let Some(Spot::Hidden(n)) = landing {
            // After the last icon of a full row the mark stays in that row.
            let (x, y) = if n > 0 && n == hidden.len() {
                let (x, y) = place(n - 1);
                (x + STEP.0, y)
            } else {
                place(n)
            };
            v.push(Item::label([x - 6, y + 6, 3, 30], Style::Insert, ""));
        }
        let y = 63 + STEP.1 * rows;
        v.push(Item::label([18, y, 252, 1], Style::Rule, ""));
        v.push(Item::label(
            [16, y + 15, 20, 18],
            Style::Tool(14),
            "\u{e76f}",
        ));
        v.push(Item::label([42, y + 15, 230, 18], Style::Muted, hint));
        let focus = if (GRID..GRID + hidden.len() as u16).contains(&focus) {
            focus
        } else {
            SETTINGS
        };
        panel.update(win, (288, y + 52), v, focus, keyboard)
    }

    /// The bottom line names the icon under the pointer or the focus.
    fn hint(&self, win: &Window, focus: u16, keyboard: bool) -> String {
        let of = |id| self.icon_at(id).map(|n| self.programs.all[n].name.clone());
        if let Some(to) = self.landing() {
            let pinned = |drag: &Drag| {
                let shown = &self.programs.all[..self.icons_shown()];
                shown.iter().any(|p| p.serial == drag.serial)
            };
            return match (to, self.programs.drag.as_ref().is_some_and(pinned)) {
                (Spot::Bar(_), false) => {
                    win.tr("Release to show on the taskbar", "Відпустіть, щоб показати")
                }
                (Spot::Hidden(_), true) => win.tr("Release to hide", "Відпустіть, щоб приховати"),
                _ => win.tr("Release to move here", "Відпустіть, щоб перемістити"),
            }
            .into();
        }
        if let Some(text) = self.programs.notice {
            return text.into();
        }
        let hovered = self.panel().and_then(|p| of(p.hovered()));
        hovered
            .or_else(|| keyboard.then(|| of(focus)).flatten())
            .unwrap_or_else(|| {
                let (all, shown) = (self.programs.all.len(), self.icons_shown());
                if all == 0 {
                    win.tr(
                        "Icons of running programs appear here",
                        "Тут будуть значки запущених програм",
                    )
                } else if all == shown {
                    win.tr(
                        "Drag an icon here to hide it",
                        "Перетягніть сюди, щоб приховати",
                    )
                } else {
                    win.tr(
                        "Drag an icon to pin it to the taskbar",
                        "Перетягніть значок на панель",
                    )
                }
                .into()
            })
    }

    /// `at` is where the pointer pressed. The keyboard means the whole icon.
    fn press_icon(&mut self, win: &Window, id: u16, press: Press, at: Option<POINT>) {
        let Some(serial) = self.icon_at(id).map(|n| self.programs.all[n].serial) else {
            return;
        };
        let button = if id >= GRID {
            self.panel().and_then(|p| p.child(id))
        } else {
            Some(win.child(id))
        };
        let mut place = RECT::default();
        if button.is_none_or(|b| unsafe { GetWindowRect(b, &mut place) }.is_err()) {
            return;
        }
        let at = at.unwrap_or(POINT {
            x: (place.left + place.right) / 2,
            y: (place.top + place.bottom) / 2,
        });
        self.programs.notice = None;
        match tray::shared().press(serial, press, at, place) {
            Ok(()) => {
                if id >= GRID && matches!(press, Press::Right | Press::Menu) {
                    self.programs.menu = Some(Shown {
                        serial,
                        since: Instant::now(),
                        seen: false,
                    });
                    // Forget an Escape from before the menu.
                    unsafe { GetAsyncKeyState(VK_ESCAPE.0.into()) };
                    win.timer(WATCH, 50);
                }
            }
            Err(refusal) => {
                let text = match refusal {
                    Refusal::Gone => win.tr("The program has closed", "Програму вже закрито"),
                    Refusal::Hung => {
                        win.tr("The program does not respond", "Програма не відповідає")
                    }
                    Refusal::Silent => win.tr(
                        "The program does not accept clicks yet",
                        "Програма ще не приймає натискань",
                    ),
                };
                if id >= GRID {
                    self.programs.notice = Some(text);
                } else {
                    win.error(text);
                }
            }
        }
        if id >= GRID && self.render_icons(win, id).is_err() {
            self.hide_panel(win);
        }
    }

    pub(super) fn icon_click(&mut self, win: &Window, id: u16, n: usize) {
        let pressed = self.programs.pressed.take();
        let Some(serial) = self.programs.all.get(n).map(|p| p.serial) else {
            return;
        };
        // The icons may have moved between the press and the release.
        if std::mem::take(&mut self.programs.dragged) || pressed.is_some_and(|p| p != serial) {
            return;
        }
        let interval = Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }));
        let double = self
            .programs
            .last
            .take()
            .is_some_and(|(last, when)| last == serial && when.elapsed() <= interval);
        let press = if double {
            Press::Double
        } else {
            self.programs.last = Some((serial, Instant::now()));
            Press::Left
        };
        self.press_icon(win, id, press, Some(Panel::point()));
    }

    pub(super) fn icons_click(&mut self, win: &Window, id: u16) -> Result<()> {
        if id == SETTINGS {
            return self.icons_settings(win);
        }
        if let Some(n) = self.icon_at(id) {
            self.icon_click(win, id, n);
        }
        Ok(())
    }

    pub(super) fn icon_menu(&mut self, win: &Window, id: u16, point: Option<POINT>) {
        if self.programs.drag.as_ref().is_some_and(|d| d.moved) {
            return;
        }
        if id < GRID {
            self.hide_panel(win);
            self.dismiss(win);
        }
        let press = if point.is_some() {
            Press::Right
        } else {
            Press::Menu
        };
        self.press_icon(win, id, press, point);
    }

    /// The program takes the foreground for its menu. The panel stays under it.
    pub(super) fn icon_menu_open(&self) -> bool {
        self.programs.menu.is_some()
    }

    pub(super) fn menu_keeps(&self) -> bool {
        let front = unsafe { GetForegroundWindow() };
        let shown = self.programs.menu.as_ref();
        matches!(self.overlay, Some(Overlay::Icons(_)))
            && shown.is_some_and(|m| tray::shared().owns(m.serial, front))
    }

    /// A press on an icon of the bar takes the foreground from the panel, but may
    /// begin a drag into it. The release decides.
    pub(super) fn drag_keeps(&self) -> bool {
        matches!(self.overlay, Some(Overlay::Icons(_))) && self.programs.drag.is_some()
    }

    /// After a drag the panel is in front again, so that a press beside it closes
    /// it. A press alone closes it as any other button of the bar does.
    fn settle_panel(&mut self, win: &Window, moved: bool) {
        let keeps = self.menu_keeps();
        let Some(Overlay::Icons(panel)) = &mut self.overlay else {
            return;
        };
        let front = unsafe { GetForegroundWindow() };
        if front == panel.hwnd || keeps {
            return;
        }
        if moved && (std::mem::take(&mut panel.passive) || front == win.handle) {
            panel.activate();
        } else {
            self.hide_panel(win);
        }
    }

    pub(super) fn watch_menu(&mut self, win: &Window) {
        let Some(shown) = &mut self.programs.menu else {
            return win.stop_timer(WATCH);
        };
        if tray::shared().in_menu(shown.serial) {
            shown.seen = true;
            return;
        }
        if !shown.seen && shown.since.elapsed() < Duration::from_millis(600) {
            return;
        }
        win.stop_timer(WATCH);
        // A chosen command may open a window, so only Escape comes back here.
        let escape = unsafe { GetAsyncKeyState(VK_ESCAPE.0.into()) } != 0;
        let back = shown.seen && escape && self.menu_keeps();
        self.programs.menu = None;
        let Some(Overlay::Icons(panel)) = &self.overlay else {
            return;
        };
        if back {
            come_back(panel);
        }
        if unsafe { GetForegroundWindow() } != panel.hwnd {
            self.hide_panel(win);
        }
    }

    fn put_icon(&mut self, win: &Window, serial: u64, pinned: bool, before: Option<u64>) {
        tray::shared().put(serial, pinned, before);
        self.jobs
            .submit(|| Reply::IconSaved(tray::shared().save().is_ok()));
        self.poll_icons(win);
    }

    /// What the pointer does is possible here without it. The menu stands at
    /// the panel with the icons, or over the arrow while the panel is closed.
    pub(super) fn icons_settings(&mut self, win: &Window) -> Result<()> {
        const ROWS: u16 = 1000;
        let mut menu = Menu::default();
        menu.title(win.tr("Show on the taskbar", "Показувати на панелі"));
        let mut rows = Vec::new();
        for (n, program) in self.programs.all.iter().enumerate() {
            let on = n < self.programs.pinned;
            let name = program.name.replace('\t', " ");
            let art = program.art.as_ref().map(|art| art.0.clone());
            let row = menu.option(ROWS + n as u16, &name, on, true).art(art);
            rows.push((program.serial, on, row.flip()));
        }
        menu.separator();
        menu.action(1, win.tr("Windows tray settings", "Параметри трея Windows"))
            .mark("\u{e713}");
        let title = win.tr("Taskbar settings", "Параметри панелі");
        menu.option(2, title, false, !self.saving).mark("\u{e9e9}");
        let picked = if let Some(Overlay::Icons(panel)) = &self.overlay {
            let at = panel.below(SETTINGS).unwrap_or_else(Panel::point);
            let picked = menu.at(win, at)?;
            panel.activate();
            picked
        } else {
            menu.show(win, TRAY)?
        };
        for (serial, was, now) in rows {
            if now.get() != was {
                self.put_icon(win, serial, now.get(), None);
            }
        }
        match picked {
            1 => {
                self.hide_panel(win);
                self.start_job(win, || shell::run_command(Command::Taskbar));
            }
            2 => {
                self.hide_panel(win);
                self.settings_panel(win)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn spot(&self, win: &Window, p: POINT) -> Option<Spot> {
        let shown = self.icons_shown();
        let count = self.programs.all.len() - shown;
        if let Some(Overlay::Icons(panel)) = &self.overlay
            && let Some(at) = panel.local(win, p)
        {
            return Some(Spot::Hidden(cell(at, count)));
        }
        self.layout.find(Role::Tray)?;
        let mut arrow = RECT::default();
        unsafe { GetWindowRect(win.child(TRAY), &mut arrow) }.ok()?;
        if !(arrow.top..arrow.bottom).contains(&p.y) || p.x >= arrow.right {
            return None;
        }
        if p.x >= arrow.left {
            return Some(Spot::Hidden(count));
        }
        // One free width before the first icon also belongs to them.
        let width = win.px(ICON);
        let from_end = (arrow.left - p.x + width / 2) / width;
        (from_end <= shown as i32 + 1).then(|| Spot::Bar(shown.saturating_sub(from_end as usize)))
    }

    /// Show where the icon would land.
    fn mark_landing(&mut self, win: &Window) -> Result<()> {
        for slot in &self.layout.slots {
            if matches!(slot.role, Role::Icon(_) | Role::Tray) {
                self.system_button(win, slot);
            }
        }
        let focus = self.panel().map_or(0, |p| p.focused());
        self.render_icons(win, focus)
    }

    fn cancel_icon(&mut self, win: &Window) -> Result<()> {
        if self.programs.drag.take().is_some_and(|d| d.moved) {
            self.programs.dragged = true;
            self.mark_landing(win)?;
        }
        Ok(())
    }

    fn drag_icon(&mut self, win: &Window, p: POINT) -> Result<()> {
        let to = self.spot(win, p);
        let Some(drag) = &mut self.programs.drag else {
            return Ok(());
        };
        let far = (p.x - drag.from.x).abs().max((p.y - drag.from.y).abs());
        if !drag.moved && far < win.px(5) {
            return Ok(());
        }
        if !drag.moved || drag.to != to {
            drag.moved = true;
            drag.to = to;
            self.programs.notice = None;
            // Over the arrow the panel opens and shows the place.
            if self.overlay.is_none() && matches!(to, Some(Spot::Hidden(_))) {
                self.open_icons(win, false, true)?;
            }
            self.mark_landing(win)?;
        }
        Ok(())
    }

    pub(super) fn icons_pointer(&mut self, win: &Window, id: u16, msg: u32) -> Result<()> {
        let mut hover = false;
        if let Some(Overlay::Icons(panel)) = &mut self.overlay {
            let before = panel.hovered();
            panel.pointer(id, msg);
            hover = before != panel.hovered();
        }
        match msg {
            WM_LBUTTONDOWN => {
                let serial = self.icon_at(id).map(|n| self.programs.all[n].serial);
                self.programs.dragged = false;
                self.programs.pressed = serial;
                self.programs.drag = serial.map(|serial| Drag {
                    serial,
                    from: Panel::point(),
                    moved: false,
                    to: None,
                });
            }
            WM_MOUSEMOVE if self.programs.drag.is_some() => {
                let captured = if id >= GRID {
                    self.panel().is_some_and(|p| p.captured(id))
                } else {
                    unsafe { GetCapture() == win.child(id) }
                };
                if captured {
                    self.drag_icon(win, Panel::point())?;
                } else {
                    self.cancel_icon(win)?;
                }
            }
            WM_LBUTTONUP => {
                if let Some(drag) = self.programs.drag.take() {
                    if drag.moved {
                        self.programs.dragged = true;
                        self.drop_icon(win, drag.serial, drag.to);
                        self.mark_landing(win)?;
                    }
                    self.settle_panel(win, drag.moved);
                }
            }
            _ => {}
        }
        if hover {
            self.programs.notice = None;
            let focus = self.panel().map_or(0, |p| p.focused());
            self.render_icons(win, focus)?;
        }
        Ok(())
    }

    /// The icon before which the dropped one goes.
    fn next_of(&self, to: Spot) -> (bool, Option<u64>) {
        let serial = |n: usize| self.programs.all.get(n).map(|p| p.serial);
        match to {
            Spot::Bar(n) if n < self.programs.pinned => (true, serial(n)),
            Spot::Bar(_) => (true, None),
            Spot::Hidden(n) => (false, serial(self.icons_shown() + n)),
        }
    }

    fn drop_icon(&mut self, win: &Window, serial: u64, to: Option<Spot>) {
        if let Some(to) = to {
            let (pinned, before) = self.next_of(to);
            self.put_icon(win, serial, pinned, before);
        }
    }

    pub(super) fn icons_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        mods: Modifiers,
    ) -> Result<()> {
        let count = self.programs.all.len() - self.icons_shown();
        let Some(Overlay::Icons(panel)) = &mut self.overlay else {
            return Ok(());
        };
        let id = panel.focused();
        let at = id.checked_sub(GRID).map(usize::from);
        if key == VK_ESCAPE {
            if self.programs.drag.as_ref().is_some_and(|d| d.moved) {
                return self.cancel_icon(win);
            }
            let from = panel.from;
            self.hide_panel(win);
            win.focus(from);
            return Ok(());
        }
        self.programs.notice = None;
        let to = match (key, at) {
            (VK_TAB, None) if count > 0 => 0,
            (VK_TAB, _) => return self.render_icons_as(win, SETTINGS, true),
            (VK_RETURN | VK_SPACE, None) => return self.icons_settings(win),
            (VK_RETURN | VK_SPACE, Some(_)) => {
                self.press_icon(win, id, Press::Key, None);
                return Ok(());
            }
            (VK_DOWN, None) if count > 0 => 0,
            (VK_UP, Some(n)) if n < COLUMNS && !mods.ctrl => {
                return self.render_icons_as(win, SETTINGS, true);
            }
            (VK_LEFT, Some(n)) => n.saturating_sub(1),
            (VK_RIGHT, Some(n)) => (n + 1).min(count - 1),
            (VK_UP, Some(n)) => n.saturating_sub(COLUMNS),
            (VK_DOWN, Some(n)) => (n + COLUMNS).min(count - 1),
            (VK_HOME, Some(_)) => 0,
            (VK_END, Some(_)) => count - 1,
            _ => return Ok(()),
        };
        if let Some(n) = at.filter(|&n| mods.ctrl && n != to) {
            let serial = self.programs.all[self.icons_shown() + n].serial;
            let to = Spot::Hidden(if to > n { to + 1 } else { to });
            self.drop_icon(win, serial, Some(to));
            return Ok(());
        }
        self.render_icons_as(win, GRID + to as u16, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(serial: u64) -> Program {
        Program {
            serial,
            name: format!("Program {serial}"),
            icon: None,
            art: None,
        }
    }

    fn opened(count: u64, pinned: usize) -> Result<(Window, Bar)> {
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
        bar.accept_icons(&win, (1..=count).map(program).collect(), pinned)?;
        bar.icons_panel(&win, false)?;
        Ok((win, bar))
    }

    fn rect(bar: &Bar, id: u16) -> RECT {
        let mut r = RECT::default();
        let hwnd = bar.panel().unwrap().child(id).unwrap();
        unsafe { GetWindowRect(hwnd, &mut r) }.unwrap();
        r
    }

    #[test]
    fn has_the_drawn_place_and_grid() -> Result<()> {
        let (win, bar) = opened(10, 0)?;
        let p = |v| win.px(v);
        let mut r = RECT::default();
        unsafe { GetWindowRect(bar.panel().unwrap().hwnd, &mut r)? };
        assert_eq!((r.left, r.top), (p(2240), p(1165)));
        assert_eq!((r.right - r.left, r.bottom - r.top), (p(288), p(215)));
        // Steam in the drawing is the third icon.
        let steam = rect(&bar, GRID + 2);
        let at = |x, y| (r.left + p(x), r.top + p(y));
        assert_eq!((steam.left, steam.top), at(123, 57));
        assert_eq!((steam.right, steam.bottom), at(165, 99));
        let settings = rect(&bar, SETTINGS);
        assert_eq!((settings.left, settings.top), at(245, 12));
        Ok(())
    }

    #[test]
    fn a_drag_shows_its_place_and_never_presses_the_icon() -> Result<()> {
        let (win, mut bar) = opened(7, 2)?;
        assert_eq!(bar.icons_shown(), 2);
        let middle = |r: RECT| POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        };
        let from = middle(rect(&bar, GRID));
        let right = |id| POINT {
            x: rect(&bar, id).right,
            ..middle(rect(&bar, id))
        };
        let mut arrow = RECT::default();
        unsafe { GetWindowRect(win.child(TRAY), &mut arrow)? };
        let on = |dx| POINT {
            x: arrow.left + win.px(dx),
            y: arrow.top + 5,
        };
        for (p, to) in [
            (on(-3), Some(Spot::Bar(2))),
            (on(-30), Some(Spot::Bar(1))),
            (on(-70), Some(Spot::Bar(0))),
            (on(-200), None),
            (on(8), Some(Spot::Hidden(5))),
            (from, Some(Spot::Hidden(0))),
            (right(GRID), Some(Spot::Hidden(1))),
            (right(GRID + 4), Some(Spot::Hidden(5))),
        ] {
            assert_eq!(bar.spot(&win, p), to, "{p:?}");
        }
        bar.programs.drag = Some(Drag {
            serial: 3,
            from,
            moved: false,
            to: None,
        });
        bar.drag_icon(&win, from)?;
        assert!(!bar.programs.drag.as_ref().unwrap().moved);
        bar.drag_icon(&win, on(-30))?;
        assert_eq!(bar.landing(), Some(Spot::Bar(1)));
        assert_eq!(bar.next_of(Spot::Bar(1)), (true, Some(2)));
        assert_eq!(bar.next_of(Spot::Bar(2)), (true, None));
        assert_eq!(bar.next_of(Spot::Hidden(0)), (false, Some(3)));
        assert_eq!(bar.next_of(Spot::Hidden(5)), (false, None));
        let hint = bar.hint(&win, GRID, false);
        assert!(hint.contains(win.tr("show", "показати")), "{hint}");
        bar.cancel_icon(&win)?;
        assert_eq!(bar.landing(), None);
        bar.icon_click(&win, GRID, 2);
        assert!(bar.programs.last.is_none());
        Ok(())
    }

    /// The press on the bar takes the foreground from the panel.
    #[test]
    fn a_drag_from_the_bar_finds_the_panel_open() -> Result<()> {
        let (win, mut bar) = opened(7, 2)?;
        let hwnd = bar.panel().unwrap().hwnd;
        bar.pointer(&win, ICONS, WM_LBUTTONDOWN);
        bar.event(&win, Event::Dismiss(hwnd))?;
        assert_eq!(bar.panel().map(|p| p.hwnd), Some(hwnd));
        let first = rect(&bar, GRID);
        bar.drag_icon(
            &win,
            POINT {
                x: first.left + 5,
                y: first.top + 5,
            },
        )?;
        assert_eq!(bar.landing(), Some(Spot::Hidden(0)));
        let hint = bar.hint(&win, GRID, false);
        assert!(hint.contains(win.tr("hide", "приховати")), "{hint}");
        bar.cancel_icon(&win)?;

        // A press alone closes it, as anywhere else on the bar.
        bar.icons_panel(&win, false)?;
        bar.pointer(&win, ICONS, WM_LBUTTONDOWN);
        bar.pointer(&win, ICONS, WM_LBUTTONUP);
        assert!(bar.panel().is_none());

        // It opens by itself over the arrow.
        let mut arrow = RECT::default();
        unsafe { GetWindowRect(win.child(TRAY), &mut arrow)? };
        bar.pointer(&win, ICONS, WM_LBUTTONDOWN);
        bar.programs.drag.as_mut().unwrap().from = POINT::default();
        let over = |dx| POINT {
            x: arrow.left + win.px(dx),
            y: arrow.top + 5,
        };
        bar.drag_icon(&win, over(-30))?;
        assert!(bar.panel().is_none());
        bar.drag_icon(&win, over(8))?;
        assert!(bar.panel().is_some_and(|p| p.passive));
        Ok(())
    }

    #[test]
    fn focus_follows_an_icon_and_moves_on_when_it_goes() -> Result<()> {
        let (win, mut bar) = opened(8, 0)?;
        let keys = Modifiers::default();
        let press = |bar: &mut Bar, key| bar.icons_key(&win, key, keys);
        let focus = |bar: &Bar| bar.panel().unwrap().focused();
        press(&mut bar, VK_RIGHT)?;
        press(&mut bar, VK_DOWN)?;
        assert_eq!(focus(&bar), GRID + 6);
        assert_eq!(bar.hint(&win, GRID + 6, true), "Program 7");
        // Program 1 closes, then program 7 itself.
        bar.accept_icons(&win, (2..=8).map(program).collect(), 0)?;
        assert_eq!(focus(&bar), GRID + 5);
        bar.accept_icons(&win, (2..=6).map(program).collect(), 0)?;
        assert_eq!(focus(&bar), GRID + 4);
        bar.accept_icons(&win, Vec::new(), 0)?;
        assert_eq!(focus(&bar), SETTINGS);
        bar.accept_icons(&win, vec![program(9)], 0)?;
        press(&mut bar, VK_TAB)?;
        assert_eq!(focus(&bar), GRID);
        press(&mut bar, VK_UP)?;
        assert_eq!(focus(&bar), SETTINGS);
        press(&mut bar, VK_ESCAPE)?;
        assert!(bar.panel().is_none());
        Ok(())
    }

    #[test]
    fn a_name_is_one_line_and_never_empty() {
        assert_eq!(name("GPU\r\n40 °C\n", "x"), "GPU · 40 °C");
        assert_eq!(name(" ", r"c:\apps\steam.exe|1"), "steam");
        assert_eq!(name("", "abc"), "abc");
    }
}
