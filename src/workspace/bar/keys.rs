//! What the keys of the Windows shell do while the bar runs.
use super::*;
use new_win::native::{
    folders,
    keys::{self as native, Command, Hook, allow_front},
};

/// True when a menu of this process was in front.
fn close_menu() -> bool {
    unsafe {
        let front = GetForegroundWindow();
        let mut process = 0;
        GetWindowThreadProcessId(front, Some(&mut process));
        let mut class = [0u16; 32];
        let length = GetClassNameW(front, &mut class) as usize;
        let menu = process == std::process::id()
            && String::from_utf16_lossy(&class[..length]) == "new_win.Menu";
        let key = WPARAM(VK_ESCAPE.0.into());
        menu && PostMessageW(Some(front), WM_KEYDOWN, key, LPARAM(0)).is_ok()
    }
}

/// The Start menu while it is open.
pub(super) fn start() -> Option<HWND> {
    tasks::own_window(Surface::Start).filter(|&h| unsafe { IsWindowVisible(h) }.as_bool())
}

pub(super) fn toggle_start(win: &Window) {
    if let Some(start) = start() {
        let _ = unsafe { PostMessageW(Some(start), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    } else {
        open_start(win);
    }
}

/// An open Start only comes to the front.
fn open_start(win: &Window) {
    if !tasks::own_window(Surface::Start).is_some_and(tasks::open_start) {
        launch(win, "--start", None);
    }
}

impl Bar {
    /// Take the keys or give them back, as the settings say.
    pub(super) fn follow_keys(&mut self, win: &Window) {
        if !win.primary() || cfg!(test) {
            return;
        }
        native::take_search(win.bar_options().search);
        native::take_switcher(win.bar_options().switcher);
        native::take_print(win.bar_options().shots);
        if !win.bar_options().keys {
            self.keys = None;
        } else if self.keys.is_none() {
            let send = self.jobs.sender();
            self.keys = Hook::start(win.handle, move |command| {
                // An open menu stays, so that it can be on the picture.
                if command == Command::Area {
                    return native::choose_area();
                }
                // An open menu holds the bar. It closes first, and the keys of
                // the Start menu only close it.
                let volume = matches!(command, Command::Volume(_) | Command::Mute);
                if volume || !close_menu() || command != Command::System {
                    send(Reply::Key(command));
                }
            });
        }
    }

    /// The same for folders that other programs open.
    pub(super) fn follow_folders(&mut self, win: &Window) {
        if !win.primary() || cfg!(test) {
            return;
        }
        if !win.bar_options().folders {
            self.folders = None;
            let _ = folders::release();
        } else if self.folders.is_none() {
            // Without it folders open in Explorer, and the settings show why.
            self.folders = folders::Claim::new().ok().flatten();
        }
    }

    /// The button of a program. Its separate windows share one number, and the
    /// last active of them comes to front. Programs behind "More" have none.
    fn numbered(&self, number: usize) -> Option<u16> {
        let shown = &self.buttons[..self.layout.visible.min(self.buttons.len())];
        let mut apps: Vec<&AppKey> = Vec::new();
        for group in shown {
            if !apps.contains(&&group.app) {
                apps.push(&group.app);
            }
        }
        let app = *apps.get(number)?;
        let latest = self.inventory.latest(app);
        let of_app = || shown.iter().enumerate().filter(|(_, g)| g.app == *app);
        let holds = |g: &Group| g.windows.iter().any(|t| Some(t.target) == latest);
        of_app()
            .find(|(_, g)| holds(g))
            .or_else(|| of_app().next())
            .map(|(n, _)| FIRST + n as u16)
    }

    fn keyboard_to(&mut self, win: &Window, id: u16) {
        self.remember_front(win);
        // From now on only Esc on the bar gives the keyboard back.
        let front = std::mem::take(&mut self.front);
        if !front.is_invalid() {
            self.origin = front;
        }
        self.hide_panel(win);
        self.dismiss(win);
        self.visibility.request(Instant::now());
        self.visibility(win, true);
        // A full screen program keeps the keyboard.
        if self.hidden() {
            return;
        }
        unsafe {
            let _ = SetForegroundWindow(win.handle);
        }
        crate::workspace::window::use_mouse(false);
        win.focus(id);
    }

    fn grant_numbered(&mut self, win: &Window, number: u8, wish: Wish) {
        if let Some(id) = self.numbered(number.into()) {
            self.hide_panel(win);
            self.dismiss(win);
            self.grant(win, id, wish);
        }
    }

    pub(super) fn key_command(&mut self, win: &Window, command: Command) -> Result<()> {
        match command {
            Command::Volume(steps) => {
                self.turn_volume(win, 120 * steps);
                return Ok(());
            }
            Command::Mute => {
                self.press_mute(win);
                return Ok(());
            }
            _ => allow_front(),
        }
        match command {
            Command::Volume(_) | Command::Mute | Command::Area => {}
            Command::Start => {
                self.remember_front(win);
                self.hide_panel(win);
                self.dismiss(win);
                toggle_start(win);
            }
            Command::Search => {
                self.remember_front(win);
                self.hide_panel(win);
                self.dismiss(win);
                open_start(win);
            }
            Command::System => {
                self.keyboard_to(win, START);
                if !self.hidden() {
                    self.start_menu(win)?;
                }
            }
            Command::Files => launch(win, "--files", None),
            Command::Processes => launch(win, "--processes", None),
            Command::Program(n) => {
                if let Some(id) = self.numbered(n.into()) {
                    self.held = None;
                    self.together(win, |bar| bar.click(win, id))?;
                }
            }
            Command::Another(n) => self.grant_numbered(win, n, Wish::Another),
            Command::Elevated(n) => self.grant_numbered(win, n, Wish::Elevated),
            Command::Next(n) => self.grant_numbered(win, n, Wish::Next),
            Command::Menu(n) => {
                if let Some(id) = self.numbered(n.into()) {
                    self.keyboard_to(win, id);
                    if !self.hidden() {
                        self.jump_panel(win, id, true)?;
                    }
                }
            }
            Command::Programs => {
                let first = if self.visible_app(FIRST) {
                    FIRST
                } else {
                    START
                };
                self.keyboard_to(win, first);
            }
            Command::Status => {
                let shown = |id: &u16| self.layout.slots.iter().any(|s| status::id(s.role) == *id);
                let first = [TRAY, LANGUAGE, NETWORK, AUDIO, STATUS, REST, CLOCK];
                let first = first.into_iter().find(shown).unwrap_or(CLOCK);
                self.keyboard_to(win, first);
            }
            Command::Switch(forward) => self.switch(win, forward),
            Command::Switching(key, shift) => self.windows_key(win, key, shift),
            Command::Switched => self.choose_window(win),
            Command::Copies => {
                if matches!(self.overlay, Some(Overlay::Copies(_))) {
                    self.hide_panel(win);
                } else if self.together(win, |bar| bar.copies_panel(win)).is_err() {
                    self.command_error(win);
                }
            }
            Command::Color => self.pick_color(win),
            Command::Above => {
                if let Some(front) = Target::front() {
                    self.window_above(win, front);
                }
            }
            Command::Quick => {
                if matches!(self.overlay, Some(Overlay::Quick(_))) {
                    self.hide_panel(win);
                } else if self
                    .together(win, |bar| bar.quick_panel(win, 0, true))
                    .is_err()
                {
                    self.command_error(win);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_on_the_bar_gives_the_keyboard_back_to_the_window_before_it() -> Result<()> {
        crate::message::tests::unseen(|| {
            let mut win = Window::isolated(Surface::Bar)?;
            let mut bar = Bar::build(&mut win, None, Writers::new())?;
            let class = windows::core::w!("STATIC");
            let style = WS_POPUP | WS_VISIBLE;
            let ex = WINDOW_EX_STYLE(0);
            unsafe {
                let other =
                    CreateWindowExW(ex, class, None, style, 0, 0, 9, 9, None, None, None, None)?;
                crate::message::tests::activate(other);
                // At times Windows lets no program bring a window to the front,
                // also on this desktop. The bar could not do it either.
                let allowed = (0..30).any(|_| {
                    let front = SetForegroundWindow(other).as_bool();
                    if !front {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    front
                });
                if !allowed {
                    eprintln!("not checked: Windows brings no window to the front now");
                    return DestroyWindow(other);
                }
                bar.front = other;
                // Twice: the bar itself is never the window to go back to.
                for _ in 0..2 {
                    bar.key_command(&win, Command::Programs)?;
                    assert_eq!(GetActiveWindow(), win.handle);
                }
                assert!(bar.key(&win, VK_ESCAPE, START));
                assert_eq!(GetActiveWindow(), other);
                DestroyWindow(other)?;
            }
            Ok(())
        })
    }

    #[test]
    fn a_number_with_alt_opens_the_menu_of_its_program() -> Result<()> {
        crate::message::tests::unseen(|| {
            let mut win = Window::isolated(Surface::Bar)?;
            let mut bar = Bar::build(&mut win, None, Writers::new())?;
            win.resize_hidden(1440, 48)?;
            bar.layout(&win);
            let open = |bar: &Bar| match &bar.overlay {
                Some(Overlay::Jump(view)) => Some((view.panel.from, view.panel.keyboard())),
                _ => None,
            };
            assert!(bar.visible_app(FIRST + 1) && !bar.visible_app(FIRST + 8));
            bar.key_command(&win, Command::Menu(1))?;
            assert_eq!(open(&bar), Some((FIRST + 1, true)));
            // There is no such program, so nothing changes.
            bar.key_command(&win, Command::Menu(8))?;
            assert_eq!(open(&bar), Some((FIRST + 1, true)));
            Ok(())
        })
    }

    #[test]
    fn separate_windows_share_one_number_and_the_last_active_one_answers() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        let task = |id: u16, app: AppKey| Task {
            target: Target::capture(win.child(id)).unwrap(),
            app,
            title: "Window".into(),
            active: false,
        };
        let program = || AppKey::Image(r"C:\no such folder\one.exe".into());
        let (one, two) = (task(START, program()), task(CLOCK, program()));
        bar.inventory.update(vec![one.clone(), two.clone()]);
        // The second window was used after the first.
        let used = Task {
            active: true,
            ..two.clone()
        };
        bar.inventory.update(vec![used, one.clone()]);
        let never = new_win::taskbar::Options {
            grouping: new_win::taskbar::Grouping::Never,
            ..Default::default()
        };
        (bar.layout, bar.buttons) = bar
            .inventory
            .arrange(1440, never, 0, false, Words::default());
        let place = bar
            .buttons
            .iter()
            .position(|g| g.app == program() && g.windows[0].target == two.target)
            .unwrap();
        let number = bar
            .inventory
            .order()
            .iter()
            .position(|a| *a == program())
            .unwrap();
        assert_eq!(bar.numbered(number), Some(FIRST + place as u16));
        assert_eq!(bar.numbered(number + 1), None);
        Ok(())
    }
}
