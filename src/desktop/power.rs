//! Power requests can only leave the controller once. Cancel, reflow, and a
//! rejection invalidate the action that was being confirmed.
use super::*;

#[cfg(not(any(test, feature = "test-profile")))]
mod system;

#[cfg(any(test, feature = "test-profile"))]
mod system {
    use super::*;
    pub(super) fn available() -> Vec<Action> {
        vec![
            Action::Lock,
            Action::Sleep,
            Action::SignOut,
            Action::ShutDown,
            Action::Restart,
        ]
    }
    pub(super) fn send(Request(action): Request) -> bool {
        debug_assert!(action != Action::Hibernate);
        false
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Action {
    Lock,
    Sleep,
    Hibernate,
    SignOut,
    ShutDown,
    Restart,
}
impl Action {
    fn confirm(self) -> bool {
        matches!(self, Self::SignOut | Self::ShutDown | Self::Restart)
    }
    fn label(self, uk: bool) -> &'static str {
        let (en, ua) = match self {
            Self::Lock => ("Lock", "Заблокувати"),
            Self::Sleep => ("Sleep", "Сон"),
            Self::Hibernate => ("Hibernate", "Гібернація"),
            Self::SignOut => ("Sign out", "Вийти з облікового запису"),
            Self::ShutDown => ("Shut down", "Завершити роботу"),
            Self::Restart => ("Restart", "Перезавантажити"),
        };
        if uk { ua } else { en }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    #[default]
    Closed,
    List,
    Confirm(Action),
    Pending(Action),
}

struct Request(Action);

#[derive(Default)]
pub(super) struct Power {
    state: State,
    items: Vec<Action>,
    opened_at: Option<u32>,
    pressed: Option<u16>,
    /// Where the mouse was pressed on the list.
    from: Option<POINT>,
    failed: bool,
    /// The search result that asked. Without it the question began in the list.
    source: Option<u16>,
}

impl Power {
    pub fn open(&self) -> bool {
        self.state != State::Closed
    }
    pub fn pending(&self) -> bool {
        matches!(self.state, State::Pending(_))
    }
    fn row(&self, action: Action) -> u16 {
        self.items
            .iter()
            .position(|&item| item == action)
            .map_or(PANEL, |i| ITEM + i as u16)
    }
    fn select(&mut self, id: u16, time: u32) -> Option<Request> {
        let action = match self.state {
            State::List => {
                let index = id.checked_sub(ITEM)?;
                let action = *self.items.get(usize::from(index))?;
                if action.confirm() {
                    self.state = State::Confirm(action);
                    self.opened_at = Some(time);
                    return None;
                }
                action
            }
            State::Confirm(action) if id == APPLY => action,
            _ => return None,
        };
        self.state = State::Pending(action);
        Some(Request(action))
    }

    /// The action of the question lies over the list that asked. So neither a
    /// double click nor a slow second one in the same place confirms it.
    pub fn press(&mut self, id: u16, time: u32, interval: u32, at: POINT) {
        let near = |p: POINT| (p.x - at.x).abs().max((p.y - at.y).abs()) <= 8;
        let still = self.from.take().is_some_and(near);
        let fast = |t| time.wrapping_sub(t) <= interval;
        let repeated = id == APPLY && (still || self.opened_at.is_some_and(fast));
        self.from = (id != APPLY).then_some(at);
        self.pressed = (!repeated && self.open() && !self.pending()).then_some(id);
    }

    pub fn release(&mut self, id: u16) -> bool {
        self.pressed.take() == Some(id)
    }

    fn back(&mut self) -> u16 {
        self.pressed = None;
        self.opened_at = None;
        match self.state {
            State::Confirm(_) if let Some(source) = self.source => {
                *self = Self::default();
                source
            }
            State::Confirm(action) => {
                self.state = State::List;
                self.row(action)
            }
            State::List => {
                *self = Self::default();
                POWER
            }
            _ => PANEL,
        }
    }
}

impl Power {
    pub fn render(&self, frame: &mut Frame, uk: bool) {
        let (w, h) = (frame.width, frame.height);
        let tr = |en, ua| if uk { ua } else { en };
        if let Some(source) = frame.controls.iter_mut().find(|c| c.id == POWER) {
            source.accent = true;
        }
        match self.state {
            State::Closed => {}
            State::List => {
                let count = self.items.len() as i32;
                let split = self.items.iter().filter(|a| !a.confirm()).count() as i32;
                let separator = split > 0 && split < count;
                let frames = if separator { 30 } else { 19 };
                // In a low window the rows get lower, so that the list does not
                // cover its own button.
                let room = h - frame.appearance.footer() - 25 - frames;
                let step = (room / count.max(1)).clamp(27, 37);
                let height = frames + step * count;
                let width = if uk { 240 } else { 220 }.min(w - 24);
                frame.overlay = Some(Overlay {
                    rect: (
                        w - width - 16,
                        (h - height - frame.appearance.footer() - 17).max(8),
                        width,
                        height,
                    ),
                    divider: if separator { 14 + step * split } else { 0 },
                    compact: true,
                    ..Default::default()
                });
                for (i, action) in self.items.iter().enumerate() {
                    let gap = if separator && action.confirm() { 15 } else { 0 };
                    let bounds = (6, 8 + i as i32 * step + gap, width - 12, step - 3);
                    let mut row = Control::new(ITEM + i as u16, bounds, action.label(uk));
                    row.kind = Kind::PowerRow;
                    row.subtitle = match action {
                        Action::Lock => "\u{e1f6}",
                        Action::Sleep => "\u{e708}",
                        Action::Hibernate => "\u{e70d}",
                        Action::SignOut => "\u{f3b1}",
                        Action::Restart => "\u{e72c}",
                        Action::ShutDown => "\u{e7e8}",
                    }
                    .into();
                    frame.controls.push(row);
                }
                if self.failed {
                    frame.status = Notice::PowerFailed.message(uk).into();
                }
            }
            State::Confirm(action) | State::Pending(action) => {
                let pending = self.pending();
                let title = if pending {
                    tr("Sending request…", "Передавання запиту…").into()
                } else {
                    format!("{}?", action.label(uk))
                };
                let detail = if pending {
                    Vec::new()
                } else {
                    vec![
                        tr(
                            "Save your work before continuing.",
                            "Збережіть зміни у відкритих документах.",
                        )
                        .to_string(),
                        match action {
                            Action::Restart => {
                                tr("Your PC will restart.", "Комп’ютер перезавантажиться.")
                            }
                            Action::SignOut => {
                                tr("All your apps will close.", "Усі програми закриються.")
                            }
                            _ => tr("Your PC will shut down.", "Комп’ютер вимкнеться."),
                        }
                        .into(),
                    ]
                };
                let width = 376.min(w - 24);
                let narrow = width < 376;
                let height = if narrow { 220 } else { 176 };
                frame.overlay = Some(Overlay {
                    rect: ((w - width) / 2, (h - height) / 2, width, height),
                    title,
                    detail,
                    mark: match action {
                        Action::Restart => "\u{f006}",
                        Action::SignOut => "\u{f3b1}",
                        _ => "\u{e7e8}",
                    },
                    modal: true,
                    ..Default::default()
                });
                if !pending {
                    let mut submit = Control::new(
                        APPLY,
                        if narrow {
                            (16, 120, width - 32, 36)
                        } else {
                            (192, 120, 164, 36)
                        },
                        action.label(uk),
                    );
                    submit.kind = Kind::Danger;
                    // The whole Ukrainian name is wider than the button.
                    if action == Action::SignOut {
                        submit.text = tr("Sign out", "Вийти").into();
                    }
                    let mut cancel = Control::new(
                        DISMISS,
                        if narrow {
                            (16, 165, width - 32, 36)
                        } else {
                            (20, 120, 163, 36)
                        },
                        tr("Cancel", "Скасувати"),
                    );
                    cancel.kind = Kind::Calm;
                    cancel.name = format!(
                        "{}? {} {}",
                        action.label(uk),
                        tr("Save your work.", "Збережіть зміни."),
                        cancel.text
                    );
                    let both = if narrow {
                        [submit, cancel]
                    } else {
                        [cancel, submit]
                    };
                    frame.controls.extend(both);
                }
            }
        }
    }
}

impl Ui {
    pub(super) fn open_power(&mut self) {
        if self.busy() {
            return;
        }
        self.reset_notice();
        self.power = Power {
            state: State::List,
            items: system::available(),
            ..Default::default()
        };
        self.next_focus = Some(PANEL);
        paint::hover(0);
    }

    /// Opens the question for a command of the search, or does it at once
    /// when nothing can be lost.
    pub(super) fn ask_power(&mut self, cmd: Command) {
        let action = match cmd {
            Command::Lock => Action::Lock,
            Command::Sleep => Action::Sleep,
            Command::SignOut => Action::SignOut,
            Command::ShutDown => Action::ShutDown,
            Command::Restart => Action::Restart,
            _ => return,
        };
        if self.busy() {
            return;
        }
        self.open_power();
        if !self.power.items.contains(&action) {
            self.power = Power::default();
            self.next_focus = None;
            self.notice = Notice::PowerFailed;
            return;
        }
        self.power.source = Some(self.window.focus_id());
        let time = unsafe { GetMessageTime() } as u32;
        self.next_focus = Some(DISMISS);
        if let Some(request) = self.power.select(self.power.row(action), time) {
            self.send_power(request);
        }
    }

    fn send_power(&mut self, request: Request) {
        self.next_focus = Some(PANEL);
        if !self.worker(move || Reply::Power(system::send(request))) {
            self.power_done(false);
        }
    }

    pub(super) fn power_back(&mut self) {
        if self.power.pending() {
            return;
        }
        self.next_focus = Some(self.power.back());
        self.reset_notice();
    }

    pub(super) fn power_action(&mut self, id: u16) {
        if self.power.pending() {
            return;
        }
        if id == DISMISS || id < PANEL {
            self.power_back();
            return;
        }
        if !self.window.order.contains(&id) {
            return;
        }
        let Some(request) = self.power.select(id, unsafe { GetMessageTime() } as u32) else {
            if matches!(self.power.state, State::Confirm(_)) {
                self.next_focus = Some(DISMISS);
                paint::hover(0);
            }
            return;
        };
        self.send_power(request);
    }

    pub(super) fn power_done(&mut self, accepted: bool) {
        let State::Pending(action) = self.power.state else {
            return;
        };
        if accepted {
            self.power = Power::default();
            self.closing = true;
        } else {
            self.power = Power {
                state: State::List,
                items: system::available(),
                failed: true,
                ..Default::default()
            };
            self.next_focus = Some(self.power.row(action));
        }
    }

    pub(super) fn power_key(&mut self, key: VIRTUAL_KEY, id: u16, shift: bool) -> Result<bool> {
        if self.power.pending() {
            return Ok(true);
        }
        match key {
            VK_ESCAPE => self.power_back(),
            VK_RETURN | VK_SPACE if id != PANEL => self.power_action(id),
            VK_TAB | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END => {
                let reverse = matches!(key, VK_UP | VK_LEFT | VK_END) || (key == VK_TAB && shift);
                let keys: Vec<_> = self
                    .window
                    .order
                    .iter()
                    .copied()
                    .filter(|&i| i > PANEL)
                    .collect();
                let len = keys.len();
                if len == 0 {
                    return Ok(true);
                }
                let index = match (key, keys.iter().position(|&n| n == id)) {
                    (VK_HOME, _) => 0,
                    (VK_END, _) => len - 1,
                    (_, None) => {
                        if reverse {
                            len - 1
                        } else {
                            0
                        }
                    }
                    (_, Some(n)) => {
                        if reverse {
                            (n + len - 1) % len
                        } else {
                            (n + 1) % len
                        }
                    }
                };
                self.window.focus(keys[index]);
            }
            _ => {}
        }
        self.redraw()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::start::menu::Layout;
    const AWAY: POINT = POINT { x: 900, y: 900 };
    fn list() -> Power {
        Power {
            items: system::available(),
            state: State::List,
            ..Default::default()
        }
    }
    fn frame(height: i32, width: i32) -> Frame {
        let menu = Menu::new(Layout::fit(width + 24, height + 24), Settings::default());
        let mut f = Frame::build(&menu, 96, Notice::Idle, &HashMap::new());
        f.height = height;
        f
    }
    #[test]
    fn list_and_confirmation_geometry_at_all_three_heights() {
        for h in [248, 336, 424] {
            let mut power = list();
            let mut f = frame(h, 640);
            power.render(&mut f, true);
            let overlay = f.overlay.unwrap();
            let low = h == 248;
            let (y, height) = if low { (10, 165) } else { (h - 288, 215) };
            assert_eq!(overlay.rect, (384, y, 240, height));
            assert_eq!(overlay.divider, if low { 68 } else { 88 });
            assert!(y >= 8 && y + height < h - 56, "above the footer");
            assert_eq!(
                f.controls
                    .iter()
                    .filter(|c| c.id >= ITEM)
                    .map(|c| c.bounds.1)
                    .collect::<Vec<_>>(),
                if low {
                    [8, 35, 77, 104, 131]
                } else {
                    [8, 45, 97, 134, 171]
                }
            );
            // Six rows also leave the power button free, which is 45 above the edge.
            let mut six = list();
            six.items.insert(2, Action::Hibernate);
            let mut f = frame(h, 640);
            six.render(&mut f, true);
            let rect = f.overlay.unwrap().rect;
            assert!(rect.1 >= 8 && rect.1 + rect.3 <= h - 45, "{rect:?}");
            let last = f.controls.last().unwrap().bounds;
            assert!(last.1 + last.3 < rect.3, "{last:?}");
            assert!(power.select(ITEM + 3, 400).is_none());
            for width in [320, 640] {
                let mut f = frame(h, width);
                power.render(&mut f, true);
                let r = f.overlay.unwrap().rect;
                let submit = f.controls.iter().find(|c| c.id == APPLY).unwrap();
                let cancel = f.controls.iter().find(|c| c.id == DISMISS).unwrap();
                assert_eq!(submit.text, "Завершити роботу");
                assert_eq!(cancel.text, "Скасувати");
                if width == 640 {
                    assert_eq!(r, (132, (h - 176) / 2, 376, 176));
                    assert_eq!(cancel.bounds, (20, 120, 163, 36));
                    assert_eq!(submit.bounds, (192, 120, 164, 36));
                } else {
                    assert!(submit.bounds.1 + submit.bounds.3 < cancel.bounds.1);
                    assert!(cancel.bounds.1 + cancel.bounds.3 <= r.3);
                }
            }
        }
    }

    #[test]
    fn blank_selection_repeat_cancel_and_second_click_never_submit() {
        for action in [Action::SignOut, Action::ShutDown, Action::Restart] {
            let mut power = list();
            let row = power.row(action);
            assert!(power.select(PANEL, 10).is_none());
            assert!(power.select(APPLY, 20).is_none());
            assert!(power.select(row, 100).is_none());
            assert!(power.select(row, 101).is_none());
            power.press(APPLY, 200, 500, AWAY);
            assert!(!power.release(APPLY));
            power.press(DISMISS, 800, 500, AWAY);
            assert!(!power.release(APPLY));
            assert_eq!(power.back(), row);
            assert!(power.select(APPLY, 930).is_none());
            assert_eq!(power.back(), POWER);
            assert!(power.select(row, 940).is_none());
        }
    }
    #[test]
    fn one_explicit_confirmation_gives_one_request_for_the_named_action() {
        for action in [Action::SignOut, Action::ShutDown, Action::Restart] {
            let mut power = list();
            assert!(power.select(power.row(action), u32::MAX - 50).is_none());
            power.press(APPLY, 5, 500, AWAY);
            assert!(!power.release(APPLY));
            power.press(APPLY, 1000, 500, AWAY);
            assert!(power.release(APPLY));
            assert!(!power.release(APPLY));
            let request = power.select(APPLY, 1100).unwrap();
            assert_eq!(request.0, action);
            assert!(power.pending());
            assert!(power.select(APPLY, 1500).is_none());
            power.back();
            assert!(power.pending());
            assert!(!system::send(request));
            let mut retry = list();
            assert!(retry.select(APPLY, 2000).is_none());
        }
    }
    #[test]
    fn a_slow_second_click_in_the_same_place_does_not_confirm() {
        let row = POINT { x: 400, y: 250 };
        for (at, confirms) in [(POINT { x: 403, y: 246 }, false), (AWAY, true)] {
            let mut power = list();
            let id = power.row(Action::ShutDown);
            power.press(id, 0, 500, row);
            assert!(power.release(id) && power.select(id, 10).is_none());
            power.press(APPLY, 5000, 500, at);
            assert_eq!(power.release(APPLY), confirms);
            // The next click there is meant.
            power.press(APPLY, 9000, 500, at);
            assert!(power.release(APPLY));
        }
    }
    #[test]
    fn unavailable_hibernate_is_not_mapped_to_another_command() {
        let mut power = list();
        assert_eq!(power.row(Action::Hibernate), PANEL);
        assert!(power.select(PANEL, 0).is_none());
        assert_eq!(
            power.select(power.row(Action::Lock), 50).unwrap().0,
            Action::Lock
        );
        assert!(power.select(ITEM, 70).is_none());
    }
}
