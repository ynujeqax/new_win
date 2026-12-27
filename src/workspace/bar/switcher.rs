//! Alt + Tab: large live pictures of all windows, the last used first. The
//! keyboard stays in the window in front until Alt is let go, the hook of the
//! bar brings the keys here.
use super::{
    flyout::{self, Art, Item, Panel, Style},
    preview::Live,
    *,
};
use windows::Win32::UI::{
    Accessibility::NotifyWinEvent, Controls::WM_MOUSELEAVE, WindowsAndMessaging::OBJID_CLIENT,
};

pub(super) const SHOW: usize = 21;
/// A quick press only changes the window.
const DELAY: u32 = 90;
const CARD: u16 = flyout::FIRST_ID;
const PAD: i32 = 14;
const GAP: i32 = 10;
/// The title above a picture and the frame around both.
const HEAD: i32 = 34;
const EDGE: i32 = 8;
const NARROW: i32 = 110;
/// More windows get smaller pictures.
const HIGH: [i32; 7] = [190, 160, 135, 112, 92, 76, 60];
const SEARCH: i32 = 40;

/// Alt + Tab was pressed and nothing is shown yet.
pub(super) struct Turn {
    windows: Vec<Task>,
    selected: usize,
}

struct Shown {
    task: Task,
    live: Option<Live>,
    size: (i32, i32),
    art: Option<Art>,
}

pub(super) struct View {
    pub panel: Panel,
    all: Vec<Shown>,
    /// What the search has left, with the places on the panel.
    shown: Vec<(usize, [i32; 4])>,
    selected: usize,
    words: String,
    /// The card with the pointer on its cross, and the one pressed to close.
    cross: Option<usize>,
    pressed: Option<usize>,
}

/// Rows of cards in the middle of each other, and the size of all. Windows of
/// one height keep their shape. What has no room is left out.
fn arrange(sizes: &[(i32, i32)], room: (i32, i32)) -> (Vec<[i32; 4]>, (i32, i32)) {
    let wide = room.0 - 2 * PAD;
    let rows = |high: i32| {
        let mut rows: Vec<Vec<i32>> = vec![Vec::new()];
        for &(w, h) in sizes {
            let width = i64::from(w.max(1)) * i64::from(high) / i64::from(h.max(1));
            let width = (width as i32).clamp(NARROW, 2 * high) + 2 * EDGE;
            let row = rows.last_mut().unwrap();
            let used: i32 = row.iter().map(|w| w + GAP).sum();
            match used + width <= wide || row.is_empty() {
                true => row.push(width.min(wide)),
                false => rows.push(vec![width.min(wide)]),
            }
        }
        rows
    };
    let card = |high: i32| high + HEAD + EDGE;
    let fits = |high: i32, rows: &[Vec<i32>]| {
        rows.len() as i32 * (card(high) + GAP) - GAP + 2 * PAD <= room.1
    };
    let mut high = HIGH[0];
    let mut all = rows(high);
    for next in &HIGH[1..] {
        if fits(high, &all) {
            break;
        }
        high = *next;
        all = rows(high);
    }
    while all.len() > 1 && !fits(high, &all) {
        all.pop();
    }
    let width = |row: &[i32]| row.iter().map(|w| w + GAP).sum::<i32>() - GAP;
    let widest = all.iter().map(|row| width(row)).max().unwrap_or(0);
    let mut places = Vec::new();
    for (n, row) in (0..).zip(&all) {
        let mut x = PAD + (widest - width(row)) / 2;
        for &w in row {
            places.push([x, PAD + n * (card(high) + GAP), w, card(high)]);
            x += w + GAP;
        }
    }
    let height = all.len() as i32 * (card(high) + GAP) - GAP;
    (places, (widest + 2 * PAD, height + 2 * PAD))
}

/// The card above or below: in the next row, the nearest to the middle.
fn beside(places: &[[i32; 4]], from: usize, down: bool) -> usize {
    let Some(&[x, y, w, _]) = places.get(from) else {
        return from;
    };
    let middle = |r: &[i32; 4]| r[0] + r[2] / 2;
    let next = |r: &&[i32; 4]| if down { r[1] > y } else { r[1] < y };
    let row = places.iter().filter(next).map(|r| r[1]);
    let Some(row) = (if down { row.min() } else { row.max() }) else {
        return from;
    };
    let near = (0..places.len()).filter(|&n| places[n][1] == row);
    near.min_by_key(|&n| (middle(&places[n]) - (x + w / 2)).abs())
        .unwrap_or(from)
}

/// The windows used last come first, the others as they lie on the screen.
fn by_use(mut windows: Vec<Task>, recent: &[HWND]) -> Vec<Task> {
    windows.sort_by_key(|task| {
        let window = task.target.existing();
        let place = recent.iter().position(|&w| Some(w) == window);
        (!task.active, place.unwrap_or(usize::MAX))
    });
    windows
}

/// The letter of a key in the language of the window in front.
fn letter(key: VIRTUAL_KEY, shift: bool) -> Option<char> {
    let mut state = [0u8; 256];
    if shift {
        state[usize::from(VK_SHIFT.0)] = 0x80;
    }
    let mut text = [0u16; 8];
    let count = unsafe {
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let layout = GetKeyboardLayout(thread);
        let scan = MapVirtualKeyExW(key.0.into(), MAPVK_VK_TO_VSC, Some(layout));
        // The fourth flag leaves the state of the keyboard as it is.
        ToUnicodeEx(key.0.into(), scan, &state, &mut text, 4, Some(layout))
    };
    let text = String::from_utf16(text.get(..usize::try_from(count).ok()?)?).ok()?;
    let mut letters = text.chars();
    let first = letters.next().filter(|c| !c.is_control())?;
    letters.next().is_none().then_some(first)
}

impl Shown {
    fn found(&self, words: &str) -> bool {
        let program = match &self.task.app {
            AppKey::Image(path) => path.file_stem().map(|name| name.to_string_lossy()),
            _ => None,
        };
        let has = |text: &str| text.to_lowercase().contains(words);
        has(&self.task.title) || program.is_some_and(|name| has(&name))
    }
}

impl View {
    /// Where the pictures may be, in the measure of the items.
    fn room(win: &Window) -> (i32, i32) {
        let r = win.bounds.get();
        let scale = |v: i32| v * 96 / win.dpi() as i32;
        (
            scale(r.right - r.left) * 9 / 10,
            scale(r.bottom - r.top) * 4 / 5,
        )
    }

    fn render(&mut self, win: &Window) -> Result<()> {
        self.cards(win)?;
        // The keyboard is elsewhere, but a screen reader reads the window.
        if let Some(card) = self.panel.child(CARD + self.selected as u16) {
            unsafe { NotifyWinEvent(EVENT_OBJECT_FOCUS, card, OBJID_CLIENT.0, 0) };
        }
        Ok(())
    }

    fn cards(&mut self, win: &Window) -> Result<()> {
        let words = self.words.trim().to_lowercase();
        let all = self.all.iter().enumerate();
        let found: Vec<_> = all
            .filter(|(_, one)| words.is_empty() || one.found(&words))
            .map(|(n, _)| n)
            .collect();
        let sizes: Vec<_> = found.iter().map(|&n| self.all[n].size).collect();
        let head = if self.words.is_empty() { 0 } else { SEARCH };
        let room = Self::room(win);
        let (places, (width, height)) = arrange(&sizes, (room.0, room.1 - head));
        let width = width.max(320);
        let shift = (width - places.iter().map(|r| r[0] + r[2]).max().unwrap_or(0) - PAD) / 2;
        let places = places
            .into_iter()
            .map(|[x, y, w, h]| [x + shift, y + head, w, h]);
        self.shown = found.into_iter().zip(places).collect();
        self.selected = self.selected.min(self.shown.len().saturating_sub(1));
        let mut v = Vec::new();
        if head != 0 {
            let field = [PAD, PAD, width - 2 * PAD, 32];
            let mut field = Item::label(field, Style::Search(true), "\u{e721}");
            field.detail = self.words.clone();
            v.push(field);
        }
        let mut height = height + head;
        if self.shown.is_empty() {
            let text = win.tr("No such window", "Такого вікна немає");
            v.push(Item::label(
                [PAD + 8, head + PAD, width - 40, 24],
                Style::Notice,
                text,
            ));
            height = head + 2 * PAD + 24;
        }
        for (place, &(n, rect)) in self.shown.iter().enumerate() {
            let one = &self.all[n];
            let current = place == self.selected;
            let mark = match one.task.app {
                AppKey::Files => paint::Mark::Files,
                AppKey::Manager => paint::Mark::Manager,
                _ => paint::Mark::App,
            };
            let style = Style::Window {
                mark,
                current,
                cross: self.cross == Some(place),
            };
            let mut item = Item::label(rect, style, one.task.label())
                .button(CARD + place as u16, &one.task.title);
            item.art = one.art.clone();
            // This number chooses the window.
            if place < 9 {
                item.value = (place + 1).to_string();
            }
            v.push(item);
        }
        let focus = CARD + self.selected as u16;
        self.panel.update(win, (width, height), v, focus, false)?;
        // Windows draws the pictures over the panel.
        for (n, one) in self.all.iter().enumerate() {
            let Some(live) = &one.live else { continue };
            let rect = self.shown.iter().find(|(shown, _)| *shown == n);
            live.show(rect.map(|&(_, [x, y, w, h])| RECT {
                left: win.px(x + EDGE),
                top: win.px(y + HEAD),
                right: win.px(x + w - EDGE),
                bottom: win.px(y + h - EDGE),
            }));
        }
        Ok(())
    }

    fn step(&mut self, forward: bool) {
        let count = self.shown.len().max(1);
        let step = if forward { 1 } else { count - 1 };
        self.selected = (self.selected + step) % count;
    }

    fn target(&self, place: usize) -> Option<Target> {
        let (n, _) = self.shown.get(place)?;
        Some(self.all[*n].task.target)
    }
}

impl Bar {
    /// Remembers which window was in front, also while the bar is hidden.
    pub(super) fn note_front(&mut self) {
        let front = unsafe { GetForegroundWindow() };
        let front = unsafe { GetAncestor(front, GA_ROOTOWNER) };
        if !front.is_invalid() && self.recent.first() != Some(&front) {
            self.recent.retain(|&window| window != front);
            self.recent.insert(0, front);
            self.recent.truncate(100);
        }
    }

    fn windows_view(&mut self) -> Option<&mut View> {
        match &mut self.overlay {
            Some(Overlay::Windows(view)) => Some(view),
            _ => None,
        }
    }

    /// The first press, or one more while Alt is down.
    pub(super) fn switch(&mut self, win: &Window, forward: bool) {
        if let Some(view) = self.windows_view() {
            view.step(forward);
            return self.show_windows(win);
        }
        if let Some(turn) = &mut self.turn {
            let count = turn.windows.len();
            turn.selected = (turn.selected + if forward { 1 } else { count - 1 }) % count;
            return;
        }
        self.note_front();
        let windows = by_use(tasks::snapshot().unwrap_or_default(), &self.recent);
        self.take_turn(win, windows, forward);
    }

    fn take_turn(&mut self, win: &Window, windows: Vec<Task>, forward: bool) {
        let count = windows.len();
        if count == 0 {
            return;
        }
        // From the desktop the first window is the last one that was used.
        let selected = match (forward, windows[0].active) {
            (true, true) => 1 % count,
            (true, false) => 0,
            (false, _) => count - 1,
        };
        self.turn = Some(Turn { windows, selected });
        win.timer(SHOW, DELAY);
    }

    pub(super) fn open_windows(&mut self, win: &Window) {
        win.stop_timer(SHOW);
        let Some(turn) = self.turn.take() else {
            return;
        };
        self.hide_panel(win);
        self.dismiss(win);
        let title = win.tr("Windows", "Вікна");
        let Ok(mut panel) = Panel::new(win, flyout::MIDDLE, title) else {
            return;
        };
        panel.passive = true;
        panel.live = true;
        let all = turn.windows.into_iter().map(|task| {
            let live = task
                .target
                .window()
                .and_then(|w| Live::shown(panel.hwnd, w));
            let size = live.as_ref().and_then(Live::size).unwrap_or((16, 10));
            let art = self.picture_of(&task);
            Shown {
                task,
                live,
                size,
                art,
            }
        });
        let view = View {
            all: all.collect(),
            panel,
            shown: Vec::new(),
            selected: turn.selected,
            words: String::new(),
            cross: None,
            pressed: None,
        };
        self.overlay = Some(Overlay::Windows(Box::new(view)));
        self.show_windows(win);
    }

    fn show_windows(&mut self, win: &Window) {
        if let Some(view) = self.windows_view()
            && view.render(win).is_err()
        {
            self.hide_panel(win);
        }
    }

    /// The icon of this window or of another one of the same program.
    fn picture_of(&self, task: &Task) -> Option<Art> {
        let own = Group {
            app: task.app.clone(),
            windows: vec![task.clone()],
        };
        let same = |group: &&Group| group.app == task.app;
        self.art(&own)
            .or_else(|| self.buttons.iter().filter(same).find_map(|g| self.art(g)))
    }

    /// Alt was let go.
    pub(super) fn choose_window(&mut self, win: &Window) {
        win.stop_timer(SHOW);
        let turn = self.turn.take();
        let target = match (&turn, self.windows_view()) {
            (Some(turn), _) => turn.windows.get(turn.selected).map(|task| task.target),
            (_, Some(view)) => view.target(view.selected),
            _ => return,
        };
        self.go_to_window(win, target);
    }

    fn go_to_window(&mut self, win: &Window, target: Option<Target>) {
        if self.windows_view().is_some() {
            self.hide_panel(win);
        }
        if let Some(target) = target
            && !cfg!(test)
        {
            target.activate(false);
        }
    }

    pub(super) fn windows_click(&mut self, win: &Window, id: u16) {
        let place = usize::from(id - CARD);
        if let Some(target) = self.windows_view().and_then(|view| view.target(place)) {
            self.go_to_window(win, Some(target));
        }
    }

    /// The cross of a card, or the middle button on all of it, closes a window.
    /// True for what is not a click on the card.
    pub(super) fn windows_pointer(&mut self, win: &Window, id: u16, msg: &MSG) -> bool {
        let Some(view) = self.windows_view() else {
            return false;
        };
        let place = usize::from(id.wrapping_sub(CARD));
        let Some(&(_, [x, y, w, _])) = view.shown.get(place) else {
            return false;
        };
        let away = msg.message == WM_MOUSELEAVE;
        let at = |by: u32| i32::from((msg.lParam.0 >> by) as i16);
        let on = !away && at(0) >= win.px(w - HEAD) && at(16) < win.px(HEAD);
        // A card can hear that the pointer left it after the next one has it.
        if !away || view.cross == Some(place) {
            let cross = on.then_some(place);
            let name = win.tr("Close window · Delete", "Закрити вікно · Delete");
            let corner = [x + w - 28, y + 6, 22, 22];
            view.panel.part(on.then(|| (name.to_owned(), corner)));
            if std::mem::replace(&mut view.cross, cross) != cross && view.cards(win).is_err() {
                self.hide_panel(win);
                return true;
            }
        }
        match msg.message {
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => view.pressed = on.then_some(place),
            WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => view.pressed = Some(place),
            WM_LBUTTONUP | WM_MBUTTONUP => {
                let ours = view.pressed.take() == Some(place);
                if ours && (on || msg.message == WM_MBUTTONUP) {
                    self.close_shown(win, place);
                }
                return ours;
            }
            _ => return false,
        }
        view.pressed.is_some()
    }

    fn close_shown(&mut self, win: &Window, place: usize) {
        let target = self.windows_view().and_then(|view| view.target(place));
        if let Some(target) = target.filter(|_| !cfg!(test)) {
            self.close_windows(win, vec![target]);
        }
    }

    /// The release of Alt can go to a program that shows no keys.
    pub(super) fn watch_windows(&mut self, win: &Window) {
        let open = self.turn.is_some() || self.windows_view().is_some();
        if open
            && !cfg!(any(test, feature = "test-profile"))
            && !super::super::window::held(VK_MENU)
        {
            self.turn = None;
            win.stop_timer(SHOW);
            self.go_to_window(win, None);
        }
    }

    /// Windows that are gone leave the panel.
    pub(super) fn windows_left(&mut self, win: &Window, tasks: &[Task]) {
        let Some(view) = self.windows_view() else {
            return;
        };
        let count = view.all.len();
        view.all
            .retain(|one| tasks.iter().any(|task| task.target == one.task.target));
        if view.all.is_empty() {
            self.hide_panel(win);
        } else if view.all.len() != count {
            // The next move of the pointer finds what is under it now.
            (view.cross, view.pressed) = (None, None);
            view.panel.part(None);
            self.show_windows(win);
        }
    }

    /// Every other key while Alt is down.
    pub(super) fn windows_key(&mut self, win: &Window, key: VIRTUAL_KEY, shift: bool) {
        if self.turn.is_some() && key != VK_ESCAPE {
            self.open_windows(win);
        }
        if key == VK_ESCAPE {
            self.turn = None;
            win.stop_timer(SHOW);
            return self.go_to_window(win, None);
        }
        let Some(view) = self.windows_view() else {
            return;
        };
        let places: Vec<_> = view.shown.iter().map(|(_, rect)| *rect).collect();
        match key {
            VK_RIGHT => view.step(true),
            VK_LEFT => view.step(false),
            VK_DOWN => view.selected = beside(&places, view.selected, true),
            VK_UP => view.selected = beside(&places, view.selected, false),
            VK_HOME => view.selected = 0,
            VK_END => view.selected = places.len().saturating_sub(1),
            VK_RETURN => {
                let target = view.target(view.selected);
                return self.go_to_window(win, target);
            }
            // A digit in a search is a part of the name.
            VIRTUAL_KEY(n @ 0x31..=0x39) if view.words.is_empty() => {
                if let Some(target) = view.target(usize::from(n - 0x31)) {
                    self.go_to_window(win, Some(target));
                }
                return;
            }
            VK_DELETE => {
                let place = view.selected;
                return self.close_shown(win, place);
            }
            VK_BACK => {
                view.words.pop();
                view.selected = 0;
            }
            key => {
                let letter = match letter(key, shift) {
                    Some(' ') if view.words.is_empty() => None,
                    letter => letter,
                };
                let Some(letter) = letter.filter(|_| view.words.len() < 100) else {
                    return;
                };
                view.words.push(letter);
                view.selected = 0;
            }
        }
        self.show_windows(win);
    }
}

#[cfg(test)]
impl Bar {
    pub(super) fn look_at_windows(&mut self, win: &Window, windows: Vec<Task>) {
        self.take_turn(win, windows, true);
        self.open_windows(win);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_keep_the_shape_of_their_window_and_always_fit() {
        let (places, size) = arrange(&[(1600, 900), (900, 1600), (400, 4000)], (1700, 860));
        let picture = |r: &[i32; 4]| (r[2] - 2 * EDGE, r[3] - HEAD - EDGE);
        assert_eq!(picture(&places[0]), (337, 190));
        assert_eq!(picture(&places[1]), (NARROW, 190));
        assert_eq!(size.1, 190 + HEAD + EDGE + 2 * PAD);
        for count in [1, 7, 30, 90] {
            for shape in [(16, 9), (9, 16), (5000, 100)] {
                let (places, (w, h)) = arrange(&vec![shape; count], (1150, 610));
                assert!(w <= 1150 && h <= 610, "{count} {shape:?}: {w} {h}");
                assert!(count > 30 || places.len() == count);
                for (n, a) in places.iter().enumerate() {
                    assert!(a[0] >= PAD && a[0] + a[2] <= w - PAD && a[1] + a[3] <= h - PAD);
                    let apart =
                        |b: &[i32; 4]| a[0] + a[2] <= b[0] || b[0] + b[2] <= a[0] || a[1] != b[1];
                    assert!(places[..n].iter().all(apart));
                }
            }
        }
    }

    #[test]
    fn up_and_down_go_to_the_nearest_card() {
        let places = [
            [0, 0, 100, 50],
            [110, 0, 100, 50],
            [220, 0, 100, 50],
            [50, 60, 200, 50],
        ];
        assert_eq!(beside(&places, 0, true), 3);
        assert_eq!(beside(&places, 3, false), 1);
        assert_eq!(beside(&places, 3, true), 3);
        assert_eq!(beside(&places, 1, false), 1);
    }

    #[test]
    fn a_quick_press_goes_back_and_a_long_one_shows_the_windows() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        bar.layout(&win);
        let task = |id: u16, title: &str, active| Task {
            target: Target::capture(win.child(id)).unwrap(),
            app: AppKey::Image(r"C:\new_win-test\one.exe".into()),
            title: title.into(),
            active,
        };
        let all = [
            task(CLOCK, "Letters", false),
            task(AUDIO, "Notes", false),
            task(START, "Report", true),
        ];
        // The window in front, then the one before it.
        let recent = [win.child(START), win.child(AUDIO)];
        let windows = by_use(all.to_vec(), &recent);
        let titles: Vec<_> = windows.iter().map(|task| &*task.title).collect();
        assert_eq!(titles, ["Report", "Notes", "Letters"]);

        bar.take_turn(&win, windows.clone(), true);
        assert_eq!(bar.turn.as_ref().unwrap().selected, 1);
        bar.switch(&win, true);
        bar.switch(&win, true);
        assert_eq!(bar.turn.as_ref().unwrap().selected, 0);
        bar.choose_window(&win);
        assert!(bar.turn.is_none() && bar.overlay.is_none());

        bar.take_turn(&win, windows, false);
        bar.event(&win, Event::Timer(SHOW))?;
        let shown = |bar: &mut Bar| {
            let view = bar.windows_view().unwrap();
            let titles = view
                .shown
                .iter()
                .map(|(n, _)| view.all[*n].task.title.clone());
            (titles.collect::<Vec<_>>().join(" "), view.selected)
        };
        assert_eq!(shown(&mut bar), ("Report Notes Letters".into(), 2));
        bar.switch(&win, true);
        assert_eq!(shown(&mut bar).1, 0);
        bar.windows_view().unwrap().words = "te".into();
        bar.show_windows(&win);
        assert_eq!(shown(&mut bar).0, "Notes Letters");
        bar.windows_key(&win, VK_BACK, false);
        bar.windows_key(&win, VK_BACK, false);
        assert_eq!(shown(&mut bar).0, "Report Notes Letters");
        bar.windows_left(&win, &all[..2]);
        assert_eq!(shown(&mut bar).0, "Notes Letters");

        // The corner of a card is its cross, the rest of it chooses the window.
        let [_, _, w, h] = bar.windows_view().unwrap().shown[1].1;
        let send = |bar: &mut Bar, message, x: i32, y: i32| {
            let at = LPARAM((win.px(y) << 16 | win.px(x)) as isize);
            let msg = MSG {
                message,
                lParam: at,
                ..Default::default()
            };
            let ours = bar.windows_pointer(&win, CARD + 1, &msg);
            let view = bar.windows_view().unwrap();
            (ours, view.cross, view.pressed)
        };
        let (middle, corner) = ((w / 2, h / 2), (w - 10, 10));
        for (message, (x, y), expected) in [
            (WM_MOUSEMOVE, middle, (false, None, None)),
            (WM_LBUTTONDOWN, middle, (false, None, None)),
            (WM_LBUTTONUP, middle, (false, None, None)),
            (WM_MOUSEMOVE, corner, (false, Some(1), None)),
            (WM_LBUTTONDOWN, corner, (true, Some(1), Some(1))),
            // Released beside the cross, the press means nothing.
            (WM_LBUTTONUP, middle, (true, None, None)),
            (WM_MBUTTONDOWN, middle, (true, None, Some(1))),
            (WM_MBUTTONUP, middle, (true, None, None)),
            (WM_MOUSEMOVE, corner, (false, Some(1), None)),
            (WM_MOUSELEAVE, middle, (false, None, None)),
        ] {
            assert_eq!(send(&mut bar, message, x, y), expected, "{message:x}");
        }
        bar.windows_key(&win, VK_ESCAPE, false);
        assert!(bar.overlay.is_none());
        Ok(())
    }
}
