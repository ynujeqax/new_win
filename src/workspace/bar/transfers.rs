//! Copying and moving on the button of Files, and the card that a click opens
//! while every Files window is closed. Files owns the transfers. The bar only
//! reads what its windows tell and asks them to pause.
use super::{
    flyout::{self, Item, Panel, Style},
    *,
};
use new_win::native::shell::transfer::{
    Task as Work,
    signal::{self, Detail, Signal},
};

const VIEW: u16 = flyout::FIRST_ID;
const PAUSE: u16 = flyout::FIRST_ID + 1;
const SIZE: (i32, i32) = (344, 158);

pub(super) type Found = Vec<(HWND, Signal)>;

/// The transfers of one button together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workspace) struct Progress {
    pub active: u32,
    /// Of ten thousand.
    pub share: u16,
    /// Nothing moves until the user resumes it.
    pub paused: bool,
    pub asking: bool,
}

impl Progress {
    fn of(signals: impl Iterator<Item = Signal>) -> Option<Self> {
        let mut whole = 0;
        let mut all = Self {
            active: 0,
            share: 0,
            paused: true,
            asking: false,
        };
        for signal in signals {
            all.active += u32::from(signal.active);
            whole += u32::from(signal.active) * u32::from(signal.share);
            all.paused &= signal.paused;
            all.asking |= signal.asking;
        }
        // shortcut: every transfer counts the same, whatever its size. The
        // signal has no bytes, weigh by them once it does.
        all.share = whole.checked_div(all.active)? as u16;
        Some(all)
    }

    /// Rounded down: all of it is only a finished transfer.
    fn percent(self) -> u16 {
        self.share / 100
    }

    pub fn filled(self, width: i32) -> i32 {
        (width * i32::from(self.share) + 5_000) / 10_000
    }

    fn state(self, win: &Window) -> &'static str {
        if self.asking {
            win.tr("Needs your choice", "Потрібен ваш вибір")
        } else if self.paused {
            win.tr("Paused", "Призупинено")
        } else {
            win.tr("In progress", "Триває")
        }
    }

    /// For the accessible name of the button.
    pub fn spoken(self, win: &Window) -> String {
        let title = match self.active {
            1 => win.tr("File operation", "Операція з файлами").into(),
            n => format!("{} {n}", win.tr("Transfers:", "Операцій:")),
        };
        let done = win.percent(self.percent());
        format!("{title}, {done}, {}", self.state(win))
    }

    /// The two lines of the card. Several transfers have no common folders.
    fn lines(self, win: &Window, details: &[Detail]) -> (String, String) {
        let state = self.state(win);
        let [one] = details else {
            let title = win.tr("Transfers:", "Операцій:");
            return (format!("{title} {}", self.active), state.into());
        };
        let verb = match (one.task, one.moving) {
            (Work::Extract, _) => win.tr("Extracting", "Розпакування"),
            (Work::Pack, _) => win.tr("Archiving", "Архівація"),
            (Work::Check, _) => win.tr("Comparing", "Порівняння"),
            (Work::Files | Work::Phone, false) => win.tr("Copying", "Копіювання"),
            (Work::Files | Work::Phone, true) => win.tr("Moving", "Переміщення"),
        };
        let title = match one.items {
            _ if self.asking => format!("{verb} · {}", win.tr("needs a choice", "потрібен вибір")),
            _ if self.paused => format!("{verb} · {}", state.to_lowercase()),
            0 => format!("{verb}…"),
            1 if !win.uk() => format!("{verb} 1 item"),
            n if !win.uk() => format!("{verb} {n} items"),
            n => format!("{verb}, об’єктів: {n}"),
        };
        (title, format!("{}   →   {}", one.from, one.to))
    }
}

pub(super) struct View {
    pub panel: Panel,
    paused: bool,
    order: Vec<u16>,
}

impl View {
    fn render(
        &mut self,
        win: &Window,
        now: Progress,
        details: &[Detail],
        focus: u16,
        keyboard: bool,
    ) -> Result<()> {
        let (title, line) = now.lines(win, details);
        let done = win.percent(now.percent());
        let spoken = format!("{title}, {line}, {done}");
        let view = win.tr("View transfers", "Переглянути операції");
        let mut items = vec![
            Item::label(
                [16, 16, 273, 24],
                Style::Program(paint::Mark::Files, 14),
                title,
            ),
            Item::label([18, 54, 240, 20], Style::Route, line),
            Item::label([263, 55, 60, 18], Style::Share, done),
            Item::label([18, 84, 306, 4], Style::Progress(now), ""),
        ];
        self.paused = now.paused;
        self.order = vec![VIEW];
        // A pause changes nothing for the only transfer that waits anyway.
        if !now.asking || now.active > 1 {
            let (mark, name) = match now.paused {
                false => ("\u{e769}", win.tr("Pause", "Призупинити")),
                true => ("\u{e768}", win.tr("Resume", "Продовжити")),
            };
            items.push(
                Item::label([295, 12, 32, 32], Style::Tool(16), mark)
                    .button(PAUSE, format!("{name}, {spoken}")),
            );
            self.order.insert(0, PAUSE);
        }
        items.push(
            Item::label([12, 107, 320, 32], Style::Entry("\u{e8ad}"), view)
                .button(VIEW, format!("{view}, {spoken}")),
        );
        let focus = if self.order.contains(&focus) {
            focus
        } else {
            VIEW
        };
        self.panel.update(win, SIZE, items, focus, keyboard)
    }
}
fn signals() -> Found {
    // Tests must not see the windows of the user.
    if cfg!(test) {
        Vec::new()
    } else {
        signal::windows()
    }
}

impl Bar {
    /// Transfers of closed windows belong to the first button of Files.
    fn transfers_of(&self, n: usize) -> impl Iterator<Item = (HWND, Signal)> {
        let files = |group: &Group| group.app == AppKey::Files;
        let own = self.buttons.get(n).filter(|g| files(g));
        let first = self.buttons.iter().position(files) == Some(n);
        let has = |group: &Group, window: HWND| {
            let mut windows = group.windows.iter();
            windows.any(|t| t.target.existing() == Some(window))
        };
        self.transfers.iter().copied().filter(move |&(window, _)| {
            let shown = |g: &Group| files(g) && has(g, window);
            own.is_some_and(|own| has(own, window)) || first && !self.buttons.iter().any(shown)
        })
    }

    pub(super) fn progress(&self, n: usize) -> Option<Progress> {
        Progress::of(self.transfers_of(n).map(|(_, signal)| signal))
    }

    pub(super) fn poll_transfers(&mut self, win: &Window) {
        if win.primary() && self.held.is_none() && self.middle.is_none() {
            self.transfers_found(win, signals());
        }
    }

    fn transfers_found(&mut self, win: &Window, mut found: Found) {
        // Less than a percent is not worth drawing.
        for (_, signal) in &mut found {
            signal.share -= signal.share % 100;
        }
        if self.transfers != found {
            self.transfers = found;
            self.inventory.keep_files(!self.transfers.is_empty());
            self.layout(win);
        }
        let Some(Overlay::Transfers(view)) = &self.overlay else {
            return;
        };
        let (from, focus) = (view.panel.from, view.panel.focused());
        let keyboard = view.panel.keyboard();
        let now = self.closed_transfers(from);
        let Some(Overlay::Transfers(view)) = &mut self.overlay else {
            return;
        };
        let shown = now
            .is_some_and(|(now, details)| view.render(win, now, &details, focus, keyboard).is_ok());
        // Finished, or a window of Files is open again.
        if !shown {
            self.hide_panel(win);
        }
    }

    /// What the card of this button shows. An open window shows it itself.
    fn closed_transfers(&self, id: u16) -> Option<(Progress, Vec<Detail>)> {
        let n = usize::from(id.checked_sub(FIRST)?);
        if !self.visible_app(id) || self.group(id).is_some() {
            return None;
        }
        let now = self.progress(n)?;
        let details = self.transfers_of(n).flat_map(|(w, _)| signal::details(w));
        Some((now, details.collect()))
    }

    /// Whether the click was for the card.
    pub(super) fn transfers_panel(&mut self, win: &Window, id: u16) -> bool {
        let Some((now, details)) = self.closed_transfers(id) else {
            return false;
        };
        let name = win.tr("Transfers", "Операції");
        let view = Panel::new(win, id, name).and_then(|panel| {
            let mut view = View {
                panel,
                paused: false,
                order: Vec::new(),
            };
            view.render(win, now, &details, VIEW, false)?;
            Ok(view)
        });
        match view {
            Ok(view) => {
                self.overlay = Some(Overlay::Transfers(view));
                self.layout(win);
            }
            Err(_) => self.command_error(win),
        }
        true
    }

    pub(super) fn transfers_click(&mut self, win: &Window, id: u16) {
        let Some(Overlay::Transfers(view)) = &self.overlay else {
            return;
        };
        let n = usize::from(view.panel.from - FIRST);
        // The newest state: a transfer may have ended under the pointer.
        let now = |(window, _)| Some((window, signal::read(window)?));
        let mut found: Found = self.transfers_of(n).filter_map(now).collect();
        if id == PAUSE {
            // The card changes when Files tells that nothing moves any more.
            for (window, _) in found {
                signal::pause(window, !view.paused);
            }
        } else if id == VIEW {
            found.sort_by_key(|(_, signal)| !signal.asking);
            // First, while the card still has the foreground to give.
            if let Some(&(window, _)) = found.first() {
                signal::bring_back(window);
            }
            self.hide_panel(win);
        }
    }

    pub(super) fn transfers_key(&mut self, win: &Window, key: VIRTUAL_KEY, shift: bool) {
        let Some(Overlay::Transfers(view)) = &mut self.overlay else {
            return;
        };
        match key {
            VK_ESCAPE => {
                let from = view.panel.from;
                self.hide_panel(win);
                win.focus(from);
            }
            VK_TAB => view.panel.tab(win, &view.order, shift),
            VK_DOWN => view.panel.tab(win, &view.order, false),
            VK_UP => view.panel.tab(win, &view.order, true),
            VK_RETURN | VK_SPACE => {
                let id = view.panel.focused();
                self.transfers_click(win, id);
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn signal(active: u8, share: u16) -> Signal {
        Signal {
            active,
            share,
            paused: false,
            asking: false,
        }
    }

    #[test]
    fn the_line_of_64_percent_and_an_almost_complete_copy() {
        let of = |list: &[Signal]| Progress::of(list.iter().copied());
        assert_eq!(of(&[]), None);
        let now = of(&[signal(1, 6_400)]).unwrap();
        assert_eq!((now.filled(28), now.filled(306)), (18, 196));
        assert_eq!(of(&[signal(1, 9_999)]).unwrap().percent(), 99);
        let paused = Signal {
            paused: true,
            ..signal(3, 1_000)
        };
        let both = of(&[signal(1, 5_000), paused]).unwrap();
        assert_eq!((both.active, both.share, both.paused), (4, 2_000, false));
        assert!(of(&[paused]).unwrap().paused);
    }

    #[test]
    fn the_card_names_one_transfer_and_counts_several() -> Result<()> {
        let win = Window::isolated(Surface::Bar)?;
        let one = Detail {
            task: Default::default(),
            moving: false,
            items: 6,
            from: "Renders".into(),
            to: "Delivery".into(),
        };
        let now = Progress::of([signal(1, 6_400)].into_iter()).unwrap();
        let (title, line) = now.lines(&win, std::slice::from_ref(&one));
        assert_eq!(title, "Copying 6 items");
        assert_eq!(line, "Renders   →   Delivery");
        let paused = Progress {
            paused: true,
            ..now
        };
        let (title, _) = paused.lines(&win, std::slice::from_ref(&one));
        assert_eq!(title, "Copying · paused");
        for (task, title) in [
            (Work::Extract, "Extracting 6 items"),
            (Work::Pack, "Archiving 6 items"),
            (Work::Check, "Comparing 6 items"),
        ] {
            let archive = Detail {
                task,
                ..one.clone()
            };
            assert_eq!(now.lines(&win, &[archive]).0, title);
        }
        let three = Progress { active: 3, ..now };
        let (title, line) = three.lines(&win, &[one.clone(), one.clone(), one]);
        assert_eq!(
            (title.as_str(), line.as_str()),
            ("Transfers: 3", "In progress")
        );
        Ok(())
    }

    #[test]
    fn every_title_of_the_card_fits() -> Result<()> {
        let win = Window::isolated(Surface::Bar)?;
        win.test_language(new_win::start::settings::Language::Ukrainian);
        let theme = crate::theme::Theme::new(96);
        let base = Progress::of([signal(1, 6_400)].into_iter()).unwrap();
        for task in [Work::Files, Work::Extract, Work::Pack, Work::Check] {
            for (moving, asking) in [(false, true), (true, true), (true, false)] {
                let one = Detail {
                    task,
                    moving,
                    items: 123_456,
                    from: "A".into(),
                    to: "B".into(),
                };
                let (title, _) = Progress { asking, ..base }.lines(&win, &[one]);
                let (width, _) = crate::ink::measure(theme.heading, &title).unwrap();
                assert!(width <= 274 - 35, "{title}: {width}");
            }
        }
        Ok(())
    }

    #[test]
    fn a_closed_files_shows_a_card_that_ends_with_the_transfer() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        bar.inventory.unpin(&AppKey::Files);
        bar.layout(&win);
        let at = |bar: &Bar| bar.buttons.iter().position(|g| g.app == AppKey::Files);
        assert_eq!(at(&bar), None);

        // Not pinned and closed: a button for the time of the transfer.
        let window = win.handle;
        bar.transfers_found(&win, vec![(window, signal(1, 6_449))]);
        let id = FIRST + at(&bar).unwrap() as u16;
        assert_eq!(bar.progress(usize::from(id - FIRST)).unwrap().percent(), 64);
        assert!(win.value(id).contains("64%") && !win.value(id).contains("pinned"));
        bar.click(&win, id)?;
        assert!(matches!(&bar.overlay, Some(Overlay::Transfers(v)) if v.panel.from == id));
        // The way to the window is a row of the card, with the edges of one.
        let panel = bar.panel().unwrap();
        let place = |hwnd| {
            let mut r = RECT::default();
            unsafe { GetWindowRect(hwnd, &mut r) }.unwrap();
            r
        };
        let (card, row) = (place(panel.hwnd), place(panel.child(VIEW).unwrap()));
        assert_eq!(row.left - card.left, win.px(12));
        assert_eq!(card.right - row.right, win.px(12));
        assert!(bar.last_launch.is_none());
        bar.click(&win, id)?;
        assert!(bar.overlay.is_none());

        // With a window open its button works as before.
        bar.click(&win, id)?;
        let task = Task {
            target: Target::capture(window).unwrap(),
            app: AppKey::Files,
            title: "Files".into(),
            active: false,
        };
        bar.inventory.update(vec![task]);
        bar.layout(&win);
        assert!(bar.progress(usize::from(id - FIRST)).is_some());
        assert!(bar.closed_transfers(id).is_none());
        bar.transfers_found(&win, vec![(window, signal(1, 7_000))]);
        assert!(bar.overlay.is_none());

        bar.inventory.update(vec![]);
        bar.layout(&win);
        assert!(at(&bar).is_some());
        bar.transfers_found(&win, vec![(window, signal(1, 7_100))]);
        assert!(bar.transfers_panel(&win, id));
        bar.transfers_found(&win, vec![]);
        assert!(bar.overlay.is_none() && at(&bar).is_none());
        Ok(())
    }
}
