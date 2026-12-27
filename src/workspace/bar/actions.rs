use super::*;
use crate::workspace::window::Menu;
use new_win::start::commands::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice<'a> {
    Window(&'a Task),
    Closed(&'a Group),
}

/// What the keys held together with a program ask for, as in Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Wish {
    Another,
    Elevated,
    /// The window that was used longest ago, so more presses go through all.
    Next,
}

impl Wish {
    pub fn of(ctrl: bool, shift: bool) -> Option<Self> {
        match (ctrl, shift) {
            (true, true) => Some(Self::Elevated),
            (false, true) => Some(Self::Another),
            (true, false) => Some(Self::Next),
            (false, false) => None,
        }
    }
}

/// Windows asks first, and the answer "No" is not a fault.
pub(super) fn elevated(owner: usize, file: &std::path::Path) -> bool {
    match shell::run_elevated(owner, file) {
        Err(error) => new_win::native::run::refused(&error),
        Ok(()) => true,
    }
}

fn overflow(groups: &[Group]) -> Vec<Choice<'_>> {
    let mut rows = Vec::new();
    for group in groups {
        if group.windows.is_empty() {
            rows.push(Choice::Closed(group));
        } else {
            rows.extend(group.windows.iter().map(Choice::Window));
        }
    }
    rows
}

fn pick<'a>(
    bar: &Bar,
    win: &Window,
    id: u16,
    caption: &str,
    targets: impl Iterator<Item = Choice<'a>>,
) -> Result<Option<Choice<'a>>> {
    let mut menu = Menu::default();
    menu.option(0, caption, false, false);
    let mut choices = Vec::new();
    for (index, item) in targets.take(u16::MAX as usize).enumerate() {
        let (label, active) = match item {
            Choice::Window(task) => (task.title.as_str(), task.active),
            Choice::Closed(group) => (bar.caption(win, group), false),
        };
        menu.option(index as u16 + 1, label, active, true);
        choices.push(item)
    }
    let n = menu.show(win, id)?;
    Ok(n.checked_sub(1)
        .and_then(|n| choices.get(n as usize).copied()))
}

impl Bar {
    pub(super) fn command_error(&self, win: &Window) {
        win.error(win.tr(
            "This action is unavailable. Windows controls remain available.",
            "Зараз дія недоступна. Можна скористатися системними елементами Windows.",
        ));
    }
    /// The window stays above all others, or no longer does.
    pub(super) fn window_above(&mut self, win: &Window, target: Target) {
        let on = !target.above();
        let text = match (target.keep_above(on), on) {
            (true, true) => win.tr("Stays on top", "Лишається поверх інших"),
            (true, false) => win.tr("No longer on top", "Більше не поверх інших"),
            (false, _) => win.tr(
                "This window does not allow it",
                "Це вікно не дозволяє такого",
            ),
        };
        self.say(win, above::SIGN, text);
    }

    pub(super) fn start_job(&self, win: &Window, action: impl FnOnce() -> bool + Send + 'static) {
        if !self.jobs.submit(move || Reply::Command(action())) {
            self.command_error(win)
        }
    }

    pub(super) fn grant(&mut self, win: &Window, id: u16, wish: Wish) {
        if wish == Wish::Next
            && let Some(group) = self.group(id)
        {
            let front = group.windows.iter().any(|t| t.active);
            let next = if front {
                group.windows.last()
            } else {
                group.windows.first()
            };
            if !next.is_some_and(|t| t.target.activate(false)) {
                self.tick(win, true);
            }
            return;
        }
        // The second half of a double click would start one more.
        let interval = Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }));
        if !self.first_launch(id, Instant::now(), interval) {
            return new_win::native::keys::allow_front();
        }
        if wish != Wish::Elevated {
            return self.new_window(win, id);
        }
        let Some(group) = self.buttons.get(usize::from(id - FIRST)) else {
            return;
        };
        let (app, owner) = (group.app.clone(), win.handle.0 as usize);
        self.start_job(win, move || {
            shell::opener(&app).is_some_and(|(file, _)| elevated(owner, &file))
        });
    }

    pub(super) fn new_window(&mut self, win: &Window, id: u16) {
        let Some(index) = id.checked_sub(FIRST) else {
            return;
        };
        let Some(group) = self.buttons.get(index as usize) else {
            return;
        };
        self.another(win, &group.clone());
    }

    /// Start a closed program, or another window of an open one.
    pub(super) fn another(&mut self, win: &Window, group: &Group) {
        if group.windows.is_empty() {
            return self.open_closed(win, group.app.clone());
        }
        match &group.app {
            AppKey::Files => launch(win, "--files", None),
            AppKey::Manager => launch(win, "--processes", None),
            app => {
                // Never reconstruct a command line from a window's title or
                // from the arguments of its process.
                let image = match app {
                    AppKey::Image(path) => Some(path.clone()),
                    _ => None,
                };
                let target = group.windows.first().map(|t| t.target);
                self.start_job(win, move || {
                    target
                        .and_then(|t| t.window())
                        .is_some_and(|w| shell::launch_again(w, image.as_deref()).is_ok())
                });
            }
        }
    }

    fn close_one(&mut self, win: &Window, id: u16) -> Result<()> {
        let Some(group) = self.group(id) else {
            return Ok(());
        };
        let target = if group.windows.len() == 1 {
            Some(group.windows[0].target)
        } else {
            pick(
                self,
                win,
                id,
                win.tr("Close one window", "Закрити одне вікно"),
                group.windows.iter().map(Choice::Window),
            )?
            .and_then(|item| match item {
                Choice::Window(task) => Some(task.target),
                _ => None,
            })
        };
        if let Some(target) = target {
            self.close_windows(win, vec![target]);
        }
        Ok(())
    }

    pub(super) fn middle_action(&mut self, win: &Window, id: u16) {
        match win.bar_options().middle {
            Middle::None => {}
            Middle::NewWindow => self.new_window(win, id),
            Middle::Close => {
                if self.close_one(win, id).is_err() {
                    self.command_error(win)
                }
            }
        }
    }

    pub(super) fn perform(&mut self, win: &Window, id: u16) -> Result<()> {
        match id {
            START => keys::toggle_start(win),
            CPU => launch(win, "--performance", Some("cpu".as_ref())),
            GPU => launch(win, "--performance", Some("gpu".as_ref())),
            MEMORY => launch(win, "--performance", Some("memory".as_ref())),
            TRAFFIC => launch(win, "--performance", Some("network".as_ref())),
            MORE => self.more(win, id)?,
            EDGE => self.start_job(win, || shell::toggle_desktop().is_ok()),
            LANGUAGE => {
                if self.language_panel(win).is_err() {
                    self.command_error(win)
                }
            }
            DESKTOPS => self.desktops_panel(win, id)?,
            TRAY if self.icons_ready() => {
                if self.icons_panel(win, false).is_err() {
                    self.command_error(win)
                }
            }
            TRAY | STATUS | REST => self.system_menu(win, id)?,
            CLOCK => {
                if self.clock_panel(win).is_err() {
                    self.command_error(win)
                }
            }
            AUDIO => self.sound_panel(win, false),
            MICROPHONE => {
                self.sound_panel(win, false);
                if let Some(Overlay::Sound(view)) = &mut self.overlay {
                    view.click(win, sound::MICROPHONE, false)?;
                }
            }
            CAMERA => self.start_job(win, || {
                shell::open_uri("ms-settings:privacy-webcam").is_ok()
            }),
            TIMER => self.timers_panel(win, TIMER),
            NETWORK => {
                if self.quick_panel(win, 0, false).is_err() {
                    self.command_error(win)
                }
            }
            NOTIFICATIONS => self.start_job(win, || shell::run_command(Command::Notifications)),
            _ => {}
        }
        Ok(())
    }

    pub(super) fn sound_panel(&mut self, win: &Window, nested: bool) {
        let from = [if nested { NETWORK } else { AUDIO }, STATUS, REST]
            .into_iter()
            .find(|&id| self.layout.slots.iter().any(|s| status::id(s.role) == id))
            .unwrap_or(AUDIO);
        match sound::View::open(win, from, nested) {
            Ok(view) => {
                let panel = view.panel.hwnd;
                self.overlay = Some(Overlay::Sound(Box::new(view)));
                if nested {
                    crate::surface::halo::instead(panel);
                }
                self.mark_panel(win, from);
            }
            Err(_) => self.command_error(win),
        }
    }

    fn more(&mut self, win: &Window, id: u16) -> Result<()> {
        let rows = overflow(&self.buttons[self.layout.visible..]);
        match pick(
            self,
            win,
            id,
            win.tr("More apps and windows", "Інші програми й вікна"),
            rows.into_iter(),
        )? {
            Some(Choice::Window(t)) => {
                t.target.activate(false);
            }
            Some(Choice::Closed(group)) => {
                let app = group.app.clone();
                self.open_closed(win, app);
            }
            None => {}
        }
        Ok(())
    }

    /// For a Windows whose desktops cannot be listed.
    pub(super) fn desktop_menu(&mut self, win: &Window, id: u16) -> Result<()> {
        let mut menu = Menu::default();
        menu.option(
            0,
            win.tr("Task view\tWin+Tab", "Подання завдань\tWin+Tab"),
            false,
            false,
        );
        menu.action(1, win.tr("Show desktop", "Показати робочий стіл"));
        menu.action(
            2,
            win.tr("Multitasking settings…", "Параметри багатозадачності…"),
        );
        match menu.show(win, id)? {
            1 => self.perform(win, EDGE)?,
            2 => self.start_job(win, || shell::run_command(Command::Multitasking)),
            _ => {}
        }
        Ok(())
    }

    fn system_menu(&mut self, win: &Window, id: u16) -> Result<()> {
        let mut menu = Menu::default();
        if id == REST && self.has_programs(win) {
            menu.action(MORE, win.tr("Apps and windows", "Програми й вікна"));
            menu.separator();
        }
        if id != TRAY && self.icons_ready() {
            menu.action(TRAY, win.tr("Hidden icons", "Приховані значки"))
                .mark("\u{e70e}");
        }
        for (item, mark, en, uk) in [
            (LANGUAGE, "\u{e774}", "Input language", "Мова введення"),
            (
                NETWORK,
                self.status.network().0,
                "Quick settings",
                "Швидкі налаштування",
            ),
            (AUDIO, self.status.speaker(), "Sound", "Звук"),
            (CLOCK, "\u{e787}", "Date and time", "Дата й час"),
            (
                NOTIFICATIONS,
                "\u{ea8f}",
                "Notification settings",
                "Параметри сповіщень",
            ),
            (DESKTOPS, "\u{e8a9}", "Desktops", "Робочі столи"),
        ] {
            if item != NOTIFICATIONS || self.known.notifies() {
                menu.action(item, win.tr(en, uk)).mark(mark);
            }
        }
        menu.separator();
        menu.action(
            33,
            win.tr("Windows tray settings", "Параметри трея Windows"),
        )
        .mark("\u{e713}");
        menu.option(
            34,
            win.tr("Taskbar settings", "Параметри панелі"),
            false,
            !self.saving,
        )
        .mark("\u{e9e9}");
        match menu.show(win, id)? {
            0 => {}
            33 => self.start_job(win, || shell::run_command(Command::Taskbar)),
            34 => self.settings_panel(win)?,
            DESKTOPS => self.desktops_panel(win, id)?,
            MORE => self.more(win, id)?,
            action => self.perform(win, action)?,
        }
        Ok(())
    }

    pub(super) fn exit_bar(&self, win: &Window) {
        if win.primary() {
            win.close();
        } else if let Some(handle) = tasks::own_window(Surface::Bar) {
            unsafe {
                let _ = PostMessageW(Some(handle), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub(super) fn context(&mut self, win: &Window, id: u16, keyboard: bool) -> Result<()> {
        if matches!(id, CLOCK | AUDIO | NETWORK | LANGUAGE) {
            self.status_menu(win, id)?;
        } else if (FIRST..LAST).contains(&id) {
            self.jump_panel(win, id, keyboard)?;
        } else if id == TRAY && self.icons_ready() {
            self.icons_settings(win)?;
        } else if id == START {
            self.start_menu(win)?;
        } else {
            self.panel_menu(win, id)?;
        }
        Ok(())
    }

    /// What belongs to one sign at the right side, then the settings of the bar.
    fn status_menu(&mut self, win: &Window, id: u16) -> Result<()> {
        const COPY: u16 = 1;
        const MUTE: u16 = 10;
        const MIXER: u16 = 11;
        const OPTIONS: u16 = 12;
        const BAR: u16 = 13;
        let mut menu = Menu::default();
        let mut copies = Vec::new();
        let (command, name) = match id {
            CLOCK => {
                copies = new_win::native::clock::written(win.uk());
                for (n, text) in (COPY..).zip(&copies) {
                    let title = format!("{} «{text}»", win.tr("Copy", "Копіювати"));
                    menu.action(n, &title).mark("\u{e8c8}");
                }
                (
                    Command::DateTime,
                    win.tr("Date and time settings", "Параметри дати й часу"),
                )
            }
            AUDIO => {
                let level = self.status.sound.flatten();
                let name = win.tr("Muted", "Без звуку");
                let muted = level.is_some_and(|l| l.muted);
                menu.option(MUTE, name, muted, level.is_some())
                    .mark("\u{e74f}")
                    .switch();
                menu.action(MIXER, win.tr("Volume mixer", "Мікшер гучності"))
                    .mark("\u{e995}");
                (
                    Command::Sound,
                    win.tr("Sound settings of Windows", "Параметри звуку Windows"),
                )
            }
            NETWORK => (
                Command::Network,
                win.tr(
                    "Network and internet settings",
                    "Параметри мережі й інтернету",
                ),
            ),
            _ => (
                Command::Languages,
                win.tr("Language settings", "Параметри мови"),
            ),
        };
        menu.action(OPTIONS, name).mark("\u{e713}");
        menu.separator();
        let title = win.tr("Taskbar settings", "Параметри панелі");
        menu.option(BAR, title, false, !self.saving)
            .mark("\u{e9e9}");
        match menu.show(win, id)? {
            0 => {}
            MUTE => self.press_mute(win),
            MIXER => {
                self.sound_panel(win, false);
                if let Some(Overlay::Sound(view)) = &mut self.overlay {
                    view.click(win, sound::MIXER, false)?;
                }
            }
            OPTIONS => self.start_job(win, move || shell::run_command(command)),
            BAR => self.settings_panel(win)?,
            n => {
                if let Some(text) = copies.get(usize::from(n - COPY)) {
                    crate::clipboard::copy(win.handle, text)?;
                }
            }
        }
        Ok(())
    }

    /// What Windows itself offers on its Start button, with the programs of
    /// new_win where they exist. Power stays in Start, which asks first.
    pub(super) fn start_menu(&mut self, win: &Window) -> Result<()> {
        use shell::Tool;
        const TOOLS: u16 = 20;
        let uk = win.uk();
        let language = if uk {
            new_win::start::settings::Language::Ukrainian
        } else {
            new_win::start::settings::Language::English
        };
        let mut menu = Menu::default();
        let page = |menu: &mut Menu, id, command: Command, mark| {
            menu.action(id, command.name(language)).mark(mark);
        };
        let tool = |menu: &mut Menu, tool: Tool, mark, en, local| {
            menu.action(TOOLS + tool as u16, win.tr(en, local))
                .mark(mark);
        };
        let m = &mut menu;
        page(m, 1, Command::InstalledApps, "\u{ecaa}");
        page(m, 2, Command::PowerOptions, "\u{e7e8}");
        page(m, 3, Command::About, "\u{e946}");
        page(m, 4, Command::Network, "\u{e968}");
        m.separator();
        tool(
            m,
            Tool::Events,
            "\u{e81c}",
            "Event Viewer",
            "Перегляд подій",
        );
        tool(
            m,
            Tool::Devices,
            "\u{eea1}",
            "Device Manager",
            "Диспетчер пристроїв",
        );
        tool(
            m,
            Tool::Disks,
            "\u{eda2}",
            "Disk Management",
            "Керування дисками",
        );
        tool(
            m,
            Tool::Computer,
            "\u{e8fd}",
            "Computer Management",
            "Керування комп’ютером",
        );
        m.separator();
        let (en, local) = if shell::has_terminal() {
            ("Terminal", "Термінал")
        } else {
            ("Windows PowerShell", "Windows PowerShell")
        };
        tool(m, Tool::Terminal, "\u{e756}", en, local);
        let elevated = format!(
            "{} ({})…",
            win.tr(en, local),
            win.tr("administrator", "адміністратор")
        );
        m.action(TOOLS + Tool::ElevatedTerminal as u16, &elevated)
            .mark("\u{ea18}");
        m.separator();
        m.action(
            5,
            win.tr(
                "Task Manager\tCtrl+Shift+Esc",
                "Диспетчер завдань\tCtrl+Shift+Esc",
            ),
        )
        .mark("\u{e9d9}");
        m.action(6, win.tr("Files\tWin+E", "Провідник\tWin+E"))
            .mark("\u{e8b7}");
        m.action(7, win.tr("Run new task…", "Нове завдання…"))
            .mark("\u{e710}");
        page(m, 8, Command::Settings, "\u{e713}");
        m.action(9, win.tr("Start settings", "Параметри «Пуску»"))
            .mark("\u{e9e9}");
        m.separator();
        m.action(
            10,
            win.tr("Show desktop\tWin+D", "Показати робочий стіл\tWin+D"),
        )
        .mark("\u{e7f4}");
        let command = match menu.show(win, START)? {
            1 => Command::InstalledApps,
            2 => Command::PowerOptions,
            3 => Command::About,
            4 => Command::Network,
            8 => Command::Settings,
            id => {
                match id {
                    5 => launch(win, "--processes", None),
                    6 => launch(win, "--files", None),
                    7 => crate::message::run::show(win.handle, uk),
                    9 => launch(win, "--start-settings", None),
                    10 => self.perform(win, EDGE)?,
                    _ => {
                        let chosen = |t: &Tool| TOOLS + *t as u16 == id;
                        if let Some(tool) = Tool::ALL.into_iter().find(chosen) {
                            self.start_job(win, move || shell::run_tool(tool));
                        }
                    }
                }
                return Ok(());
            }
        };
        self.start_job(win, move || shell::run_command(command));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_bar_keeps_closed_pins_and_open_windows_reachable() -> Result<()> {
        let mut buttons = Buttons::default();
        let (layout, groups) = buttons.arrange(240, Options::default(), 0, false, Words::default());
        assert!(layout.find(Role::More).is_some());
        assert_eq!(layout.visible, 0);
        assert_eq!(
            overflow(&groups),
            [Choice::Closed(&groups[0]), Choice::Closed(&groups[1])]
        );

        let win = Window::isolated(Surface::Bar)?;
        let task = Task {
            target: Target::capture(win.handle).unwrap(),
            app: AppKey::Files,
            title: "Files".into(),
            active: false,
        };
        buttons.update(vec![task.clone()]);
        for width in [180, 240] {
            let (layout, groups) =
                buttons.arrange(width, Options::default(), 0, false, Words::default());
            assert_eq!(
                overflow(&groups[layout.visible..]),
                [Choice::Window(&task), Choice::Closed(&groups[1])]
            );
        }
        let (layout, groups) =
            buttons.arrange(1440, Options::default(), 0, false, Words::default());
        assert!(overflow(&groups[layout.visible..]).is_empty());
        Ok(())
    }
}
