//! Countdowns: their button on the bar, the panel with all of them, and the card
//! that comes when one is over.
use super::{
    flyout::{self, Item, Panel, Style},
    options::cell_width,
    *,
};
use crate::theme::size;
use new_win::{
    native::clock,
    start::{
        reminders::{Again, Moment, Reminder},
        timer,
    },
};
use std::time::SystemTime;

/// Comes with every second of a timer.
pub(super) const COUNT: usize = 17;
/// So many at once. Each has its own numbers of buttons.
const MOST: usize = 6;
/// Minutes that one click starts.
const USUAL: [u32; 5] = [1, 5, 10, 25, 60];
const NEW: u16 = flyout::FIRST_ID;
const ROW: u16 = NEW + 10;
const LONGER: u16 = 0;
const HOLD: u16 = 1;
const REMOVE: u16 = 2;
const KINDS: u16 = 3;
const WIDTH: i32 = 344;
const HIGH: i32 = 74;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Runs(Instant),
    Paused(Duration),
    Over,
}

/// After its end it stays until somebody answers.
pub(super) struct Timer {
    number: u16,
    pub name: String,
    whole: Duration,
    state: State,
    /// Its end was answered or at least seen.
    seen: bool,
    /// It is no countdown but a reminder whose time has come.
    pub due: Option<Reminder>,
}

/// What a line of a timer shows: how much is left, of ten thousand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    Runs(u16),
    Paused(u16),
    Over,
}

/// A number that no other one has.
fn free(all: &[Timer]) -> u16 {
    let free = |n: &u16| all.iter().all(|t| t.number != *n);
    (0..).find(free).unwrap_or(0)
}

impl Timer {
    pub fn due(others: &[Timer], one: &Reminder) -> Self {
        Self {
            number: free(others),
            name: one.text.clone(),
            whole: Duration::ZERO,
            state: State::Over,
            seen: false,
            due: Some(one.clone()),
        }
    }

    fn left(&self) -> Duration {
        match self.state {
            State::Runs(end) => end.saturating_duration_since(Instant::now()),
            State::Paused(left) => left,
            State::Over => Duration::ZERO,
        }
    }

    pub fn over(&self) -> bool {
        self.state == State::Over
    }

    /// The last second is over only at its end.
    pub fn text(&self) -> String {
        match &self.due {
            Some(one) => one.at.clock(),
            None => timer::left(self.left().as_millis().div_ceil(1000) as u64),
        }
    }

    fn line(&self) -> Left {
        let share = self.left().as_secs_f64() / self.whole.as_secs_f64().max(1.0);
        let share = (share * 10_000.0).round().min(10_000.0) as u16;
        match self.state {
            State::Runs(_) => Left::Runs(share),
            State::Paused(_) => Left::Paused(share),
            State::Over => Left::Over,
        }
    }

    fn id(&self, kind: u16) -> u16 {
        ROW + self.number * KINDS + kind
    }

    /// What tells it from the others: its name, or how long it is.
    fn title(&self, uk: bool) -> String {
        match (self.name.is_empty(), &self.due) {
            (false, _) => self.name.clone(),
            (true, Some(one)) => one.at.clock(),
            (true, None) => timer::written(self.whole.as_secs() as u32, uk),
        }
    }

    fn about(&self, win: &Window) -> String {
        let whole = || timer::written(self.whole.as_secs() as u32, win.uk());
        let now = match self.state {
            State::Runs(_) => {
                let end = SystemTime::now() + self.left();
                let end = end
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap_or_default();
                let end = clock::mark(end.as_secs(), win.uk(), false).unwrap_or_default();
                format!("{} {end}", win.tr("until", "до"))
            }
            State::Paused(_) => win.tr("paused", "на паузі").into(),
            State::Over => whole(),
        };
        match self.name.is_empty() {
            true => {
                let mut text = now.chars();
                let first = text.next().into_iter().flat_map(char::to_uppercase);
                first.chain(text).collect()
            }
            false => format!("{} · {now}", self.name),
        }
    }

    /// Its height is the answer.
    fn items(&self, win: &Window, y: i32, v: &mut Vec<Item>) -> i32 {
        let title = self.title(win.uk());
        let named = |text: &str| format!("{text} · {title}");
        let lines = match &self.due {
            Some(_) => lines(&self.name, WIDTH - 52),
            None => Vec::new(),
        };
        // The day of an older one has a line of its own. Both in one would not
        // fit beside the buttons.
        let now = Moment::now();
        let older = (self.due.as_ref().zip(now)).filter(|(one, now)| one.at.day != now.day);
        let lower = if older.is_some() { 4 } else { 0 };
        let high = lower
            + match lines.len() {
                2 => HIGH + 18,
                _ => HIGH,
            };
        v.push(Item::label([12, y, WIDTH - 24, high], Style::Plate, ""));
        // From the end of the row to its beginning.
        let mut x = WIDTH - 12 - 6;
        let mut sign = |mark, id, name| {
            x -= 32;
            v.push(Item::label([x, y + 8, 32, 32], Style::Tool(16), mark).button(id, name));
            x -= size::MARKS - 32;
        };
        sign(
            "\u{e711}",
            self.id(REMOVE),
            named(match &self.due {
                Some(one) if one.again != Again::Never => {
                    win.tr("Until the next time", "До наступного разу")
                }
                _ => win.tr("Remove", "Прибрати"),
            }),
        );
        let (longer, again) = match self.state {
            State::Over if self.due.is_some() => (win.tr("+1 h", "+1 год"), true),
            State::Over => (win.tr("+5 min", "+5 хв"), true),
            _ => (win.tr("+1 min", "+1 хв"), false),
        };
        match self.state {
            State::Runs(_) => sign("\u{e769}", self.id(HOLD), named(win.tr("Pause", "Пауза"))),
            State::Paused(_) => sign(
                "\u{e768}",
                self.id(HOLD),
                named(win.tr("Resume", "Продовжити")),
            ),
            State::Over => {}
        }
        x -= 6;
        let mut push = |id, text: &str| {
            let wide = cell_width(text) + 8;
            x -= wide;
            let place = [x, y + 9, wide, 30];
            v.push(Item::label(place, Style::Push(false), text).button(id, named(text)));
            x -= size::FRAMES;
        };
        push(self.id(LONGER), longer);
        if again {
            push(
                self.id(HOLD),
                match self.due {
                    Some(_) => win.tr("+10 min", "+10 хв"),
                    None => win.tr("Again", "Ще раз"),
                },
            );
        }
        let place = [26, y + 10, x - 26, 28];
        if let Some(one) = &self.due {
            let [left, _, wide, _] = place;
            if let Some((_, now)) = older {
                let day = one.at.day_name(now, win.uk());
                v.push(Item::label([left, y + 6, wide, 20], Style::Heading, day));
                let time = [left, y + 26, wide, 16];
                v.push(Item::label(time, Style::Hint(false), one.at.clock()));
            } else {
                v.push(Item::label(place, Style::Heading, one.at.clock()));
            }
            let mut below = [26, y + 43 + lower, WIDTH - 52, 18];
            for line in lines {
                v.push(Item::label(below, Style::Text, line));
                below[1] += 18;
            }
            return high;
        }
        v.push(match self.state {
            State::Over => Item::label(place, Style::Heading, win.tr("Time is up", "Час вийшов")),
            state => {
                let quiet = matches!(state, State::Paused(_));
                Item::label(place, Style::Digits(quiet), self.text())
            }
        });
        let below = [26, y + 41, WIDTH - 52, 17];
        v.push(Item::label(below, Style::Hint(false), self.about(win)));
        let line = [26, y + 63, WIDTH - 52, 3];
        v.push(Item::label(line, Style::Left(self.line()), ""));
        high
    }
}

/// The words of a reminder in one or two lines. The second one is cut at its end.
fn lines(text: &str, width: i32) -> Vec<String> {
    let fits = |text: &str| {
        crate::workspace::controls::themed(|t, dpi, _| {
            crate::ink::measure(t.strong, text)
                .is_none_or(|(wide, _)| wide * 96 <= width * dpi as i32)
        })
    };
    let text = match text.is_empty() {
        true => return Vec::new(),
        false => text.trim_end(),
    };
    if fits(text) {
        return vec![text.into()];
    }
    let ends = text.match_indices(' ').map(|(at, _)| at);
    match ends.take_while(|&at| fits(&text[..at])).last() {
        Some(at) => vec![text[..at].into(), text[at + 1..].into()],
        None => vec![text.into()],
    }
}

/// The timer that the button on the bar shows: one that is over, or else the one
/// that ends first.
pub(super) fn first(timers: &[Timer]) -> Option<&Timer> {
    timers.iter().min_by_key(|t| match t.state {
        State::Over => (0, Duration::ZERO),
        State::Runs(_) => (1, t.left()),
        State::Paused(left) => (2, left),
    })
}

pub(super) struct View {
    pub panel: Panel,
    /// Only what is over, without the keyboard.
    pub card: bool,
    order: Vec<u16>,
}

impl View {
    fn render(&mut self, win: &Window, timers: &[Timer], focus: u16, keyboard: bool) -> Result<()> {
        let mut v = Vec::new();
        let mut y = 12;
        if !self.card {
            let title = win.tr("Timers", "Таймери");
            v.push(Item::label([20, 17, WIDTH - 40, 22], Style::Heading, title));
            y = 52;
        }
        let place = self.order.iter().position(|id| *id == focus);
        self.order.clear();
        for one in timers.iter().filter(|t| !self.card || t.over()) {
            y += one.items(win, y, &mut v) + 8;
            self.order.extend((0..KINDS).map(|kind| one.id(kind)));
        }
        if self.card {
            y += 4;
        } else {
            if timers.is_empty() {
                let none = win.tr("Nothing counts down now", "Зараз нічого не відлічується");
                let hint = win.tr(
                    "Start knows them too: timer 10 tea",
                    "«Пуск» теж їх знає: таймер 10 чай",
                );
                v.push(Item::label([20, y, WIDTH - 40, 20], Style::Text, none));
                v.push(Item::label(
                    [20, y + 22, WIDTH - 40, 18],
                    Style::Muted,
                    hint,
                ));
                y += 54;
            }
            let new = win.tr("New timer", "Новий таймер");
            v.push(Item::label(
                [20, y + 2, WIDTH - 40, 18],
                Style::Hint(false),
                new,
            ));
            y += 28;
            let texts = USUAL.map(|minutes| timer::written(minutes * 60, win.uk()));
            let words: i32 = texts.iter().map(|text| cell_width(text)).sum();
            // They fill the row together.
            let count = texts.len() as i32;
            let free = WIDTH - 24 - words - (count - 1) * size::FRAMES;
            let mut x = 12;
            for (n, text) in (0..).zip(texts) {
                let id = NEW + n;
                let more = free * (i32::from(n) + 1) / count - free * i32::from(n) / count;
                let wide = cell_width(&text) + more;
                let start = format!("{} {text}", win.tr("Timer for", "Таймер на"));
                v.push(Item::label([x, y, wide, 30], Style::Push(false), text).button(id, start));
                self.order.push(id);
                x += wide + size::FRAMES;
            }
            y += 30 + 14;
        }
        self.order.retain(|id| v.iter().any(|item| item.id == *id));
        // The same button, or the one that took its place.
        let near = place.unwrap_or(0).min(self.order.len().saturating_sub(1));
        let focus = match self.order.contains(&focus) {
            true => focus,
            false => self.order.get(near).copied().unwrap_or(NEW),
        };
        self.panel.update(win, (WIDTH, y), v, focus, keyboard)
    }
}

impl Bar {
    fn timers_view(&mut self) -> Option<&mut View> {
        match &mut self.overlay {
            Some(Overlay::Timers(view)) => Some(view),
            _ => None,
        }
    }

    pub(super) fn count_down(&mut self, win: &Window, seconds: u32, name: String) {
        if !(1..=timer::LONGEST).contains(&seconds) {
            return;
        }
        if self.timers.iter().filter(|t| t.due.is_none()).count() >= MOST {
            // One that is over makes room.
            let over = |t: &Timer| t.over() && t.due.is_none();
            let Some(old) = self.timers.iter().position(over) else {
                return win.error(win.tr(
                    "Six timers count down already\nRemove one of them first.",
                    "Уже йде шість таймерів\nСпочатку приберіть один із них.",
                ));
            };
            self.timers.remove(old);
        }
        let whole = Duration::from_secs(seconds.into());
        self.timers.push(Timer {
            number: free(&self.timers),
            name,
            whole,
            state: State::Runs(Instant::now() + whole),
            seen: false,
            due: None,
        });
        self.renew_timers(win);
    }

    /// Shows the next second, and rings after the last one.
    pub(super) fn renew_timers(&mut self, win: &Window) {
        let mut rings = false;
        let mut next = None;
        for one in &mut self.timers {
            let State::Runs(_) = one.state else {
                continue;
            };
            let left = one.left();
            if left.is_zero() {
                one.state = State::Over;
                rings = true;
            } else {
                let soon = left.subsec_millis() + 1;
                next = Some(next.map_or(soon, |ms: u32| ms.min(soon)));
            }
        }
        match next {
            Some(ms) => win.timer(COUNT, ms),
            None => win.stop_timer(COUNT),
        }
        self.timers_changed(win, rings);
    }

    pub(super) fn timers_changed(&mut self, win: &Window, rings: bool) {
        if rings {
            // A bar that hides itself shows what rings.
            self.visibility.request(Instant::now());
            if !cfg!(any(test, feature = "test-profile")) {
                new_win::native::audio::ring();
            }
        }
        self.reword(win, &[Role::Timer]);
        // A panel that gets another height would hold up what has moved.
        let now = RDW_UPDATENOW | RDW_ALLCHILDREN;
        let _ = unsafe { RedrawWindow(Some(win.handle), None, None, now) };
        self.show_timers(win);
        self.timers_ring(win);
    }

    /// The open panel or card with the newest state.
    fn show_timers(&mut self, win: &Window) {
        let Some(Overlay::Timers(view)) = &mut self.overlay else {
            return;
        };
        let (focus, keyboard) = (view.panel.focused(), view.panel.keyboard());
        let none = match view.card {
            true => !self.timers.iter().any(Timer::over),
            // Its button has gone with the last timer.
            false => view.panel.from == TIMER && self.timers.is_empty(),
        };
        if none || view.render(win, &self.timers, focus, keyboard).is_err() {
            self.hide_panel(win);
        }
    }

    /// The card for what is over, as soon as nothing else is open and no program
    /// fills the screen. It stays until somebody answers.
    pub(super) fn timers_ring(&mut self, win: &Window) {
        if self.overlay.is_none()
            && self.timers.iter().any(|t| t.over() && !t.seen)
            && !self.covered_now(win)
        {
            self.remember_front(win);
            let _ = self.open_timers(win, flyout::CORNER);
        }
    }

    pub(super) fn timers_panel(&mut self, win: &Window, from: u16) {
        self.timers_seen();
        if self.open_timers(win, from).is_err() {
            self.command_error(win);
        }
    }

    fn open_timers(&mut self, win: &Window, from: u16) -> Result<()> {
        self.hide_panel(win);
        let card = from == flyout::CORNER;
        let name = match card {
            true => win.tr("Time is up", "Час вийшов"),
            false => win.tr("Timers", "Таймери"),
        };
        let mut view = View {
            panel: Panel::new(win, from, name)?,
            card,
            order: Vec::new(),
        };
        view.panel.passive = card;
        view.render(win, &self.timers, 0, false)?;
        self.overlay = Some(Overlay::Timers(view));
        self.mark_panel(win, from);
        Ok(())
    }

    /// Nothing asks again for an answer to these.
    pub(super) fn timers_seen(&mut self) {
        for one in self.timers.iter_mut().filter(|t| t.over()) {
            one.seen = true;
        }
    }

    pub(super) fn timers_click(&mut self, win: &Window, id: u16) {
        if let Some(minutes) = id.checked_sub(NEW).and_then(|n| USUAL.get(usize::from(n))) {
            return self.count_down(win, minutes * 60, String::new());
        }
        let Some(place) = id.checked_sub(ROW) else {
            return;
        };
        let (number, kind) = (place / KINDS, place % KINDS);
        let Some(at) = self.timers.iter().position(|t| t.number == number) else {
            return;
        };
        let now = Instant::now();
        let one = &mut self.timers[at];
        if let Some(due) = one.due.clone() {
            return match kind {
                HOLD => self.put_off(win, due, 10),
                LONGER => self.put_off(win, due, 60),
                _ => self.answer_reminder(win, due),
            };
        }
        match (kind, one.state) {
            (REMOVE, _) => {
                self.timers.remove(at);
            }
            (HOLD, State::Runs(_)) => one.state = State::Paused(one.left()),
            (HOLD, State::Paused(left)) => one.state = State::Runs(now + left),
            (HOLD, State::Over) => {
                one.state = State::Runs(now + one.whole);
                one.seen = false;
            }
            (LONGER, State::Over) => {
                one.whole = Duration::from_secs(5 * 60);
                one.state = State::Runs(now + one.whole);
                one.seen = false;
            }
            (LONGER, state) => {
                let more = Duration::from_secs(60);
                let most = Duration::from_secs(timer::LONGEST.into());
                let left = (one.left() + more).min(most);
                one.whole = (one.whole + more).min(most);
                one.state = match state {
                    State::Paused(_) => State::Paused(left),
                    _ => State::Runs(now + left),
                };
            }
            _ => {}
        }
        self.renew_timers(win);
    }

    pub(super) fn timers_key(&mut self, win: &Window, key: VIRTUAL_KEY, shift: bool) {
        let Some(view) = self.timers_view() else {
            return;
        };
        let focused = view.panel.focused();
        match key {
            VK_ESCAPE => {
                let from = view.panel.from;
                self.timers_seen();
                self.hide_panel(win);
                win.focus(from);
            }
            VK_TAB => view.panel.tab(win, &view.order, shift),
            VK_DOWN | VK_RIGHT => view.panel.tab(win, &view.order, false),
            VK_UP | VK_LEFT => view.panel.tab(win, &view.order, true),
            VK_RETURN | VK_SPACE => self.timers_click(win, focused),
            VK_DELETE if focused >= ROW => {
                let row = (focused - ROW) / KINDS;
                self.timers_click(win, ROW + row * KINDS + REMOVE);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar() -> Result<(Window, Bar)> {
        let mut win = Window::isolated(Surface::Bar)?;
        let bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        Ok((win, bar))
    }

    fn end(bar: &mut Bar, n: usize) {
        bar.timers[n].state = State::Runs(Instant::now());
    }

    fn id(bar: &Bar, n: usize, kind: u16) -> u16 {
        bar.timers[n].id(kind)
    }

    #[test]
    fn several_timers_count_beside_each_other() -> Result<()> {
        let (win, mut bar) = bar()?;
        bar.layout(&win);
        bar.event(&win, Event::CountDown(600, "Tea".into()))?;
        bar.event(&win, Event::CountDown(90, String::new()))?;
        // The one that ends first is on the bar.
        assert_eq!(first(&bar.timers).unwrap().text(), "1:30");
        bar.click(&win, TIMER)?;
        let button = id(&bar, 1, HOLD);
        bar.click(&win, button)?;
        assert_eq!(bar.timers[1].text(), "1:30");
        assert!(matches!(bar.timers[1].line(), Left::Paused(9_000..)));
        assert_eq!(first(&bar.timers).unwrap().name, "Tea");
        bar.click(&win, id(&bar, 1, LONGER))?;
        assert_eq!(bar.timers[1].text(), "2:30");
        bar.click(&win, button)?;
        assert!(matches!(bar.timers[1].state, State::Runs(_)));
        // Another one with a click, until there are six.
        for n in 0..4 {
            bar.click(&win, NEW + n)?;
        }
        assert_eq!(bar.timers.len(), MOST);
        assert!(bar.key(&win, VK_DELETE, id(&bar, 0, HOLD)));
        bar.click(&win, id(&bar, 0, REMOVE))?;
        while let Some(one) = bar.timers.first() {
            let remove = one.id(REMOVE);
            bar.click(&win, remove)?;
        }
        assert!(bar.panel().is_none(), "the panel went with its button");
        Ok(())
    }

    #[test]
    fn a_card_waits_for_an_answer() -> Result<()> {
        let (win, mut bar) = bar()?;
        bar.layout(&win);
        let card = |bar: &Bar| matches!(&bar.overlay, Some(Overlay::Timers(v)) if v.card);
        for name in ["Tea", "Eggs"] {
            bar.event(&win, Event::CountDown(60, name.into()))?;
        }
        // Somebody works in a panel, then a program fills the screen.
        bar.settings_panel(&win)?;
        end(&mut bar, 0);
        bar.event(&win, Event::Timer(COUNT))?;
        assert!(!card(&bar) && first(&bar.timers).unwrap().over());
        bar.visibility.fullscreen = true;
        bar.hide_panel(&win);
        bar.timers_ring(&win);
        assert!(!card(&bar));
        bar.visibility.fullscreen = false;
        bar.timers_ring(&win);
        assert!(card(&bar) && !bar.busy());
        let shows = |bar: &Bar, n| bar.panel().is_some_and(|p| p.contains(id(bar, n, HOLD)));
        assert!(shows(&bar, 0) && !shows(&bar, 1));
        // The next one joins it.
        end(&mut bar, 1);
        bar.event(&win, Event::Timer(COUNT))?;
        assert!(shows(&bar, 0) && shows(&bar, 1));
        bar.click(&win, id(&bar, 0, LONGER))?;
        assert_eq!(bar.timers[0].text(), "5:00");
        assert!(!shows(&bar, 0) && shows(&bar, 1));
        // It does not come back after Escape, but its button still tells it.
        assert!(bar.key(&win, VK_ESCAPE, id(&bar, 1, HOLD)));
        bar.timers_ring(&win);
        assert!(bar.panel().is_none() && first(&bar.timers).unwrap().over());
        bar.click(&win, TIMER)?;
        bar.click(&win, id(&bar, 1, HOLD))?;
        assert_eq!(bar.timers[1].text(), "1:00");
        Ok(())
    }
}
