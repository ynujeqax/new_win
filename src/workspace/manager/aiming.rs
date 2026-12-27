//! Finding a process by its window. The button is dragged over the window, or a
//! click on it offers all that are open, which also works with the keyboard.
use super::{sections::Section, *};
use crate::workspace::{chrome::Face, controls::Button, window::Menu};
use new_win::native::pointed;
use windows::Win32::{Graphics::Gdi::PtInRect, System::SystemServices::MK_LBUTTON};

pub(super) const SIDE: i32 = 32;

/// The button is only a mark. It ends at `right`, and the answer is its start.
pub(super) fn place(win: &Window, right: i32) -> i32 {
    let button = Button {
        glyph: "\u{e81d}".into(),
        frame: Some(Face::Tool),
        ..Default::default()
    };
    let name = win.tr(
        "Find a process by its window: drag this to the window or click for a list",
        "Знайти процес за вікном: перетягніть на вікно або натисніть для списку",
    );
    win.draw_button(FIND, name, button);
    win.place(FIND, right - SIDE, 72, SIDE, 32);
    right - SIDE
}

#[derive(Default)]
pub(super) struct Aim {
    /// The window under the mouse, and the words beside the mouse.
    over: Option<(HWND, Option<hint::Shown>)>,
    /// It was not in the list yet. The second reading is the last one.
    wanted: Option<(u32, u64, bool)>,
}

impl Manager {
    /// The mouse belongs to the button until it is released, so it also says
    /// what happens far away from it.
    pub(super) fn aim_pointer(&mut self, win: &Window, id: u16, msg: &MSG) {
        if id != FIND {
            return;
        }
        let mut own = RECT::default();
        let away = unsafe {
            GetWindowRect(win.child(FIND), &mut own).is_ok()
                && !PtInRect(&own, msg.pt).as_bool()
                && GetCapture() == win.child(FIND)
        };
        match msg.message {
            WM_MOUSEMOVE if away && msg.wParam.0 & MK_LBUTTON.0 as usize != 0 => {
                self.aim_at(win, msg.pt);
            }
            WM_LBUTTONUP if away && self.aim.over.take().is_some() => {
                let window = pointed::window_at(msg.pt);
                if window != win.handle && !window.is_invalid() {
                    self.choose_process(win, pointed::process_of(window));
                }
            }
            _ => self.aim.over = None,
        }
    }

    fn aim_at(&mut self, win: &Window, pt: POINT) {
        let window = pointed::window_at(pt);
        if self.aim.over.as_ref().is_none_or(|over| over.0 != window) {
            let words = if window == win.handle || window.is_invalid() {
                win.tr("Drag it to a window", "Перетягніть на вікно").into()
            } else {
                self.process_words(pointed::process_of(window))
            };
            self.aim.over = Some((window, hint::Shown::new(win, &words).ok()));
        }
        if let Some((_, Some(words))) = &mut self.aim.over {
            // As far from the point as the cross of the mouse reaches.
            let reach = win.px(12);
            let cross = RECT {
                left: pt.x + reach,
                top: pt.y - reach,
                right: pt.x + reach,
                bottom: pt.y + reach,
            };
            let _ = words.place(cross);
        }
        unsafe { SetCursor(LoadCursorW(None, IDC_CROSS).ok()) };
    }

    /// The name of a process as in the list, and its number.
    fn process_words(&self, pid: u32) -> String {
        let image = processes::identity(pid).and_then(|(_, image)| image);
        let names = [
            self.model.parts.get(&pid),
            image.as_ref().and_then(|image| self.model.names.get(image)),
        ];
        let file = || Some(image.as_ref()?.file_name()?.to_string_lossy().into_owned());
        match names.into_iter().flatten().next().cloned().or_else(file) {
            Some(name) => format!("{name}\nPID {pid}"),
            None => format!("PID {pid}"),
        }
    }

    /// The mouse went to another program without a word to the button.
    pub(super) fn check_aim(&mut self, win: &Window) {
        if unsafe { GetCapture() } != win.child(FIND) {
            self.aim.over = None;
        }
    }

    pub(super) fn cancel_aim(&mut self) -> bool {
        let aimed = self.aim.over.take().is_some();
        if aimed {
            let _ = unsafe { ReleaseCapture() };
        }
        aimed
    }

    /// The button without a drag.
    pub(super) fn offer_windows(&mut self, win: &Window) -> Result<()> {
        let windows = match tasks::snapshot() {
            Ok(windows) => windows,
            Err(error) => {
                let note = win.tr(
                    "Could not list the open windows.",
                    "Не вдалося отримати список відкритих вікон.",
                );
                win.error(&format!("{note}\n{}", win.why(&error.into())));
                return Ok(());
            }
        };
        let windows: Vec<_> = (windows.iter())
            .map(|window| (window.label(), pointed::process_behind(window)))
            .collect();
        let chosen = self.window_menu(win, &windows).show(win, FIND)?;
        if let Some((_, pid)) = usize::from(chosen)
            .checked_sub(1)
            .and_then(|n| windows.get(n))
        {
            self.choose_process(win, *pid);
        }
        Ok(())
    }

    fn window_menu(&self, win: &Window, windows: &[(&str, u32)]) -> Menu {
        let mut menu = Menu::default();
        menu.title(win.tr("Find the process of a window", "Знайти процес вікна"));
        if windows.is_empty() {
            let none = win.tr("No open windows", "Немає відкритих вікон");
            menu.option(0, none, false, false).mark("\u{ecaa}");
        }
        for (n, (title, pid)) in (1..).zip(windows) {
            let image = processes::identity(*pid).and_then(|(_, image)| image);
            let sign = self.model.signs.get(pid).or(image.as_ref());
            let icons = self.icons.shared();
            let icon = sign.and_then(|sign| icons.borrow().get(sign).cloned().flatten());
            menu.action(n, &format!("{title}\tPID {pid}"))
                .mark("\u{ecaa}")
                .art(icon);
        }
        menu
    }

    /// Chooses a process in the list of the page.
    fn choose_process(&mut self, win: &Window, pid: u32) {
        let started = processes::identity(pid).map(|(started, _)| started);
        // An old query would hide it. Windows does not say when some of its own
        // ones started, and then the number is searched for.
        let query = started.map_or(pid.to_string(), |_| String::new());
        win.text(SEARCH, &query);
        self.filter_changed(win);
        self.aim.wanted = started.map(|started| (pid, started, false));
        self.show_wanted(win);
    }

    /// Also after every reading, for a process that is newer than the list.
    pub(super) fn show_wanted(&mut self, win: &Window) {
        let Some((pid, started, again)) = self.aim.wanted.take() else {
            return;
        };
        let details = self.sections.shown == Some(Section::Details);
        if !details && !self.processes_visible(win) {
            return;
        }
        let found = match details {
            true => self.show_detail(win, (pid, started)),
            false => self.model.reveal(pid, started),
        };
        if found && !details {
            self.selected = Some(Key::Process(pid, started));
            self.picking = None;
            self.layout(win);
            self.render(win, true);
            win.focus(TABLE);
        } else if !found && again {
            win.error(win.tr(
                "The process of this window is not in the list. It may have ended.",
                "Процесу цього вікна немає у списку. Можливо, він уже завершився.",
            ));
        } else if !found {
            self.aim.wanted = Some((pid, started, true));
            self.refresh(win);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The process of the test itself, which shares its file with another one.
    fn sample(pid: u32, started: u64) -> Sample {
        let one = |pid, started| processes::Process {
            pid,
            started: Some(started),
            name: "app.exe".into(),
            image: Some("C:/app.exe".into()),
            cpu_ticks: None,
            working_set: None,
            handles: None,
            bytes: None,
            efficient: false,
            threads: 1,
        };
        Sample {
            rows: vec![one(pid, started), one(4_000_000_000, 1)],
            system: Default::default(),
            at: Instant::now(),
            graphics: Default::default(),
        }
    }

    fn drag_to_a_window_chooses_its_process() -> Result<()> {
        let pid = std::process::id();
        let (started, image) = processes::identity(pid).unwrap();
        let own = Some(Key::Process(pid, started));
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1234, 700)?;
        let mut m = Manager::new(&mut win)?;
        (m.reading, m.model.windowed) = (true, true);
        m.model.update(sample(pid, started));
        m.layout(&win);
        m.render(&win, true);
        win.unhide();
        let other = Window::isolated(Surface::Files)?;
        other.unhide();
        let mut r = RECT::default();
        let (inside, button) = unsafe {
            let stay = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            SetWindowPos(win.handle, None, 0, 0, 0, 0, stay | SWP_NOSIZE)?;
            // Beside the list: the words at the mouse bring it to the front.
            SetWindowPos(other.handle, Some(HWND_TOP), 1260, 400, 500, 300, stay)?;
            GetWindowRect(win.child(FIND), &mut r)?;
            (
                POINT { x: 1500, y: 550 },
                POINT {
                    x: r.left + 5,
                    y: r.top + 5,
                },
            )
        };
        let send = |m: &mut Manager, message, pt| {
            // The message loop does this after every event. Until then Windows
            // looks through the window.
            win.finish_page();
            let msg = MSG {
                hwnd: win.child(FIND),
                message,
                wParam: WPARAM(MK_LBUTTON.0 as usize),
                pt,
                ..Default::default()
            };
            if message == WM_LBUTTONDOWN {
                unsafe { SetCapture(win.child(FIND)) };
            }
            m.filter_pointer(&win, FIND, &msg);
        };
        // The words beside the mouse name the program that would be chosen.
        send(&mut m, WM_LBUTTONDOWN, button);
        send(&mut m, WM_MOUSEMOVE, button);
        assert!(m.aim.over.is_none(), "the mouse has not left the button");
        send(&mut m, WM_MOUSEMOVE, inside);
        let file = image.as_ref().unwrap().file_name().unwrap();
        let words = format!("{}\nPID {pid}", file.to_string_lossy());
        let (over, shown) = m.aim.over.as_ref().unwrap();
        assert_eq!(*over, other.handle);
        assert!(shown.as_ref().unwrap().says(&words));
        // Escape takes it back.
        let plain = Modifiers::default();
        assert!(m.key_with_modifiers(&win, VK_ESCAPE, FIND, plain));
        send(&mut m, WM_LBUTTONUP, inside);
        assert!(m.selected.is_none() && m.model.windowed);

        // A closed group opens, and what hides the process goes away.
        send(&mut m, WM_LBUTTONDOWN, button);
        send(&mut m, WM_MOUSEMOVE, inside);
        send(&mut m, WM_LBUTTONUP, inside);
        assert_eq!(m.selected, own);
        assert!(m.selected_row(&win).is_some() && !m.model.windowed);
        // One that waits for an answer to its own question is found as well.
        unsafe {
            let _ = EnableWindow(other.handle, false);
        }
        assert_eq!(pointed::window_at(inside), other.handle);
        // This window itself is no target.
        m.selected = None;
        send(&mut m, WM_LBUTTONDOWN, button);
        send(
            &mut m,
            WM_MOUSEMOVE,
            POINT {
                x: r.left - 40,
                ..button
            },
        );
        assert_eq!(m.aim.over.as_ref().unwrap().0, win.handle);
        send(
            &mut m,
            WM_LBUTTONUP,
            POINT {
                x: r.left - 40,
                ..button
            },
        );
        assert!(m.selected.is_none() && m.aim.over.is_none());

        // A process that is newer than the list waits for the next reading.
        m.model.update(sample(4_000_000_100, 1));
        m.choose_process(&win, pid);
        assert!(m.selected.is_none());
        m.receive(&win, Reply::Processes(Ok(sample(pid, started))));
        assert_eq!(m.selected, own);
        Ok(())
    }

    #[test]
    fn a_drag_to_a_window_chooses_its_process() {
        let work = || drag_to_a_window_chooses_its_process().unwrap();
        std::thread::spawn(move || crate::message::tests::unseen(work))
            .join()
            .unwrap();
    }

    #[test]
    fn the_button_alone_offers_the_open_windows() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1234, 700)?;
        let mut m = Manager::new(&mut win)?;
        m.switch(&win, false);
        assert!(win.tab_stop(FIND));
        let pid = 4_000_000_000;
        let menu = m.window_menu(&win, &[("Notes", pid), ("Letter", pid)]);
        let title = "Find the process of a window";
        assert_eq!(menu.labels(), [title, "Notes", "Letter"]);
        let none = m.window_menu(&win, &[]);
        assert_eq!(none.labels(), [title, "No open windows"]);
        m.open_section(&win, Section::Details);
        assert!(win.tab_stop(FIND));
        m.open_section(&win, Section::Services);
        assert!(!win.tab_stop(FIND));
        Ok(())
    }
}
