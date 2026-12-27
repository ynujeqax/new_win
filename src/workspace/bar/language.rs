//! Keyboard layouts of the program that receives the text. The panel takes the
//! foreground for a moment, so the recipient is remembered before it opens.
use super::{
    flyout::{self, Item, Panel, Style},
    *,
};
use crate::workspace::window;
use new_win::{
    native::input::{Focus, Layout},
    start::commands::Command,
};

const ROW: u16 = flyout::FIRST_ID;
const SETTINGS: u16 = 999;
const WIDTH: i32 = 322;
const STEP: i32 = 53;
/// Where the words opposite the heading may begin.
const HINT: i32 = 146;
/// How long a program may take to accept another layout.
const PATIENCE: Duration = Duration::from_millis(1500);

pub(super) struct View {
    pub panel: Panel,
    layouts: Vec<Layout>,
    /// Names are read once, they come from the registry and a library.
    names: Vec<(String, String)>,
    typing: Option<Focus>,
    current: Option<Layout>,
    /// The one on the bar, which stays while nothing receives text.
    shown: Option<Layout>,
}

/// A request that the program has not confirmed yet.
pub(super) type Switching = (Focus, Layout, Instant);

/// The language without its region, or the keyboard where a language has two.
fn short(layout: Layout, all: &[Layout]) -> String {
    let same = |one: &&Layout| one.label() == layout.label();
    if all.iter().filter(same).count() > 1 {
        return layout.method();
    }
    let mut name = layout.language();
    name.truncate(name.find(" (").unwrap_or(name.len()));
    name
}

impl View {
    fn new(
        win: &Window,
        from: u16,
        layouts: Vec<Layout>,
        typing: Option<Focus>,
        shown: Option<Layout>,
    ) -> Result<Self> {
        let panel = Panel::new(win, from, win.tr("Keyboard layout", "Розкладка"))?;
        let names = layouts.iter().map(|l| (l.language(), l.method())).collect();
        let current = typing.and_then(Focus::now);
        let mut view = Self {
            panel,
            layouts,
            names,
            typing,
            current,
            shown,
        };
        let focus = view.layouts.iter().position(|l| Some(*l) == current);
        view.render(win, ROW + focus.unwrap_or(0) as u16, false)?;
        Ok(view)
    }

    fn order(&self) -> Vec<u16> {
        let rows = if self.current.is_some() {
            self.layouts.len() as u16
        } else {
            0
        };
        (ROW..ROW + rows).chain([SETTINGS]).collect()
    }

    fn heading(win: &Window) -> &'static str {
        win.tr("Keyboard layout", "Розкладка")
    }

    fn hint(win: &Window, dead: bool) -> &'static str {
        match dead {
            true => win.tr("Click a text field", "Клацніть у полі вводу"),
            false => win.tr("Win+Space", "Win+Пробіл"),
        }
    }

    fn marked(&self, layout: Layout) -> bool {
        self.current.or(self.shown) == Some(layout)
    }

    fn render(&mut self, win: &Window, focus: u16, keyboard: bool) -> Result<()> {
        // Without a recipient there is nobody to give another layout to.
        let dead = self.current.is_none();
        let mut v = vec![
            Item::label([20, 17, HINT - 24, 22], Style::Heading, Self::heading(win)),
            Item::label(
                [HINT, 19, WIDTH - 20 - HINT, 18],
                Style::Hint(true),
                Self::hint(win, dead),
            ),
        ];
        let mut y = 52;
        for (n, (layout, (language, method))) in self.layouts.iter().zip(&self.names).enumerate() {
            let current = self.marked(*layout);
            let mut code = [' '; 3];
            code.iter_mut()
                .zip(layout.label().chars())
                .for_each(|(to, from)| *to = from);
            let style = Style::Layout {
                code,
                current,
                dead,
            };
            let mut row = Item::label([10, y, 302, 49], style, language);
            row.detail = method.clone();
            if !dead {
                let state = if current {
                    win.tr(", current", ", поточна")
                } else {
                    ""
                };
                row = row.button(ROW + n as u16, format!("{language}, {method}{state}"));
            }
            v.push(row);
            y += STEP;
        }
        v.push(Item::label([18, y + 4, WIDTH - 36, 1], Style::Rule, ""));
        let text = win.tr("Language settings", "Параметри мови");
        v.push(
            Item::label([10, y + 10, 302, 32], Style::Brief("\u{f2b7}"), text)
                .button(SETTINGS, text),
        );
        let order = self.order();
        let focus = if order.contains(&focus) {
            focus
        } else {
            order[0]
        };
        self.panel.update(win, (WIDTH, y + 53), v, focus, keyboard)
    }

    /// The program may change its layout or close while the panel is open.
    fn poll(&mut self, win: &Window) -> Result<()> {
        let current = self.typing.and_then(Focus::now);
        if self.current != current {
            self.current = current;
            // A later choice starts from what is shown now.
            if let (Some(typing), Some(layout)) = (&mut self.typing, current) {
                typing.layout = layout;
            }
            self.render(win, self.panel.focused(), self.panel.keyboard())?;
        }
        Ok(())
    }
}

impl Bar {
    pub(super) fn language_panel(&mut self, win: &Window) -> Result<()> {
        let from = [LANGUAGE, STATUS, REST]
            .into_iter()
            .find(|&id| self.layout.slots.iter().any(|s| status::id(s.role) == id))
            .unwrap_or(LANGUAGE);
        self.status.refresh(win);
        self.hide_panel(win);
        let mut typing = self.status.typing;
        if let Some(typing) = &mut typing
            && let Some(layout) = typing.now()
        {
            typing.layout = layout;
        }
        let shown = self.status.locale;
        let view = View::new(win, from, Layout::available(), typing, shown)?;
        self.overlay = Some(Overlay::Language(Box::new(view)));
        self.mark_panel(win, from);
        Ok(())
    }

    pub(super) fn language_click(&mut self, win: &Window, id: u16) {
        let Some(Overlay::Language(view)) = &self.overlay else {
            return;
        };
        if id == SETTINGS {
            self.hide_panel(win);
            return self.start_job(win, || shell::run_command(Command::Languages));
        }
        let chosen = id.checked_sub(ROW).map(usize::from);
        let chosen = chosen.and_then(|n| view.layouts.get(n).copied());
        let (Some(next), Some(typing)) = (chosen, view.typing) else {
            return;
        };
        self.hide_panel(win);
        typing.give_back();
        if typing.request(next) {
            self.status.switching = Some((typing, next, Instant::now()));
        } else {
            self.language_refused(win);
        }
    }

    fn language_refused(&self, win: &Window) {
        win.error(win.tr(
            "The layout did not change\nThe program has closed or does not accept another \
             layout from the taskbar. Try Win+Space.",
            "Розкладка не змінилася\nПрограму закрито або вона не приймає розкладку від \
             панелі. Скористайтеся Win+Пробіл.",
        ));
    }

    /// While the bar is hidden, another layout names itself for a moment. With
    /// the Windows key held, Windows shows its own list.
    pub(super) fn note_layout(&mut self, win: &Window, now: Option<Focus>) {
        let Some(now) = now else {
            return;
        };
        let before = self.status.typing.replace(now);
        let named = before.is_some_and(|before| now.switched(before))
            && !self.visibility.covered()
            && ![VK_LWIN, VK_RWIN].into_iter().any(window::held);
        if named {
            let name = short(now.layout, &Layout::available());
            self.say(win, "\u{e765}", &name);
        }
    }

    /// The label on the bar always shows the layout that is really in use.
    pub(super) fn watch_language(&mut self, win: &Window) {
        if let Some((typing, next, since)) = self.status.switching {
            let done = typing.now() == Some(next);
            if done || since.elapsed() > PATIENCE {
                self.status.switching = None;
                if !done {
                    self.language_refused(win);
                }
            }
        }
        if let Some(Overlay::Language(view)) = &mut self.overlay
            && view.poll(win).is_err()
        {
            self.hide_panel(win);
        }
    }

    pub(super) fn language_key(&mut self, win: &Window, key: VIRTUAL_KEY, shift: bool) {
        let Some(Overlay::Language(view)) = &mut self.overlay else {
            return;
        };
        let order = view.order();
        match key {
            VK_ESCAPE => {
                let typing = view.typing;
                self.hide_panel(win);
                if let Some(typing) = typing {
                    typing.give_back();
                }
            }
            VK_TAB => view.panel.tab(win, &order, shift),
            VK_DOWN => view.panel.tab(win, &order, false),
            VK_UP => view.panel.tab(win, &order, true),
            VK_RETURN | VK_SPACE => {
                let id = view.panel.focused();
                self.language_click(win, id);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_layout_names_itself_while_the_bar_is_hidden() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        let [us, uk] = [0x0409_0409, 0x0422_0422].map(Layout::sample);
        assert_eq!(short(us, &[us, uk]), "English");
        assert_eq!(short(uk, &[us, uk]), "Українська");
        let with = |layout| {
            let mut typing = Focus::sample(win.handle).unwrap();
            typing.layout = layout;
            Some(typing)
        };
        // Not for the first look, the same layout or a moment without a field.
        for now in [with(us), with(us), None] {
            bar.note_layout(&win, now);
            assert!(bar.loud.is_none());
        }
        bar.note_layout(&win, with(uk));
        assert!(bar.loud_over(flyout::LOW));
        bar.volume_leaves(&win);
        bar.note_layout(&win, with(uk));
        assert!(bar.loud.is_none());
        Ok(())
    }

    fn opened(layouts: Vec<Layout>, typing: bool) -> Result<(Window, Bar)> {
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
        let typing = typing.then(|| Focus::sample(win.handle).unwrap());
        let shown = layouts.first().copied();
        let view = View::new(&win, LANGUAGE, layouts, typing, shown)?;
        bar.overlay = Some(Overlay::Language(Box::new(view)));
        Ok((win, bar))
    }

    fn view(bar: &Bar) -> &View {
        match &bar.overlay {
            Some(Overlay::Language(view)) => view,
            _ => panic!("the panel is closed"),
        }
    }

    #[test]
    fn has_the_drawn_place_and_marks_the_layout_in_use() -> Result<()> {
        let own = Focus::sample(Window::isolated(Surface::Bar)?.handle).unwrap();
        let other = Layout::sample(0x1234_0422);
        let (win, mut bar) = opened(vec![other, own.layout], true)?;
        let panel = &view(&bar).panel;
        let mut r = RECT::default();
        unsafe { GetWindowRect(panel.hwnd, &mut r)? };
        let place = [r.left, r.top, r.right - r.left, r.bottom - r.top];
        assert_eq!(place, [2226, 1169, 322, 211].map(|v| win.px(v)));
        assert_eq!(panel.focused(), ROW + 1);
        assert!(view(&bar).marked(own.layout) && !view(&bar).marked(other));
        for (key, focus) in [
            (VK_DOWN, SETTINGS),
            (VK_DOWN, ROW),
            (VK_UP, SETTINGS),
            (VK_TAB, ROW),
        ] {
            bar.language_key(&win, key, false);
            assert_eq!(view(&bar).panel.focused(), focus);
        }
        // Not a layout of this computer, so nothing is sent to the program.
        bar.language_key(&win, VK_RETURN, false);
        assert!(bar.overlay.is_none() && bar.status.switching.is_none());
        Ok(())
    }

    #[test]
    fn the_words_opposite_the_heading_fit() -> Result<()> {
        use new_win::start::settings::Language;
        let win = Window::isolated(Surface::Bar)?;
        let theme = crate::theme::Theme::new(96);
        let width = |font, text| crate::ink::measure(font, text).unwrap().0;
        for language in [Language::English, Language::Ukrainian] {
            win.test_language(language);
            assert!(width(theme.heading, View::heading(&win)) <= HINT - 24);
            for dead in [false, true] {
                let hint = View::hint(&win, dead);
                assert!(width(theme.small, hint) <= WIDTH - 20 - HINT, "{hint}");
            }
        }
        Ok(())
    }

    #[test]
    fn a_choice_waits_for_the_program_and_needs_a_text_field() -> Result<()> {
        let own = Focus::sample(Window::isolated(Surface::Bar)?.handle).unwrap();
        let (win, mut bar) = opened(vec![own.layout], true)?;
        bar.language_click(&win, ROW);
        assert!(bar.overlay.is_none() && bar.status.switching.is_some());
        bar.watch_language(&win);
        assert!(bar.status.switching.is_none());
        // A program that does not follow is not waited for forever.
        let since = Instant::now() - PATIENCE * 2;
        bar.status.switching = Some((own, Layout::sample(0x1234_0422), since));
        bar.watch_language(&win);
        assert!(bar.status.switching.is_none());

        let (win, mut bar) = opened(vec![own.layout], false)?;
        assert_eq!(view(&bar).order(), [SETTINGS]);
        assert!(view(&bar).marked(own.layout), "as on the bar");
        bar.language_click(&win, ROW);
        assert!(bar.overlay.is_some() && bar.status.switching.is_none());
        bar.language_key(&win, VK_ESCAPE, false);
        assert!(bar.overlay.is_none());
        Ok(())
    }
}
