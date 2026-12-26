//! Commands for a single, revalidated process instance.
use super::{rows::PROGRAM, *};
use crate::{
    message,
    popup::Picture,
    surface::Surface as Pixels,
    workspace::{launch, process_model::Row, window::Menu},
};
use new_win::native::{process_control, shell};
use std::sync::mpsc::channel;

const TOGGLE_GROUP: u16 = 2;
const END: u16 = 3;
const END_TREE: u16 = 40;
const PRIORITY: u16 = 41;
const EFFICIENCY: u16 = 42;
const PROCESSORS: u16 = 43;
const SUSPEND: u16 = 44;
const RESUME: u16 = 45;
const RESTART: u16 = 46;
const HANDLES: u16 = 47;
/// The priorities follow this number.
const LEVELS: u16 = 100;

fn pick_window(count: usize, choose: impl FnOnce() -> Result<u16>) -> Result<Option<usize>> {
    match count {
        0 => Ok(None),
        1 => Ok(Some(0)),
        _ => Ok(usize::from(choose()?).checked_sub(1).filter(|&i| i < count)),
    }
}

pub(super) fn switch_window(
    win: &Window,
    windows: &[tasks::Task],
    show: impl FnOnce(Menu) -> Result<u16>,
) {
    let chosen = pick_window(windows.len(), || {
        let mut menu = Menu::default();
        for (i, window) in windows.iter().take(u16::MAX as usize).enumerate() {
            menu.action((i + 1) as u16, &format!("{}. {}", i + 1, window.title));
        }
        show(menu)
    });
    match chosen {
        Ok(None) if !windows.is_empty() => return, // Esc.
        Ok(Some(i)) if windows[i].target.activate(false) => return,
        _ => {}
    }
    win.error(win.tr(
        "Could not switch to this window. Refresh and try again.",
        "Не вдалося перейти до вікна. Оновіть список і повторіть спробу.",
    ));
}

fn confirmed_image(
    row: &Row,
    identity: impl FnOnce(u32) -> Option<(u64, Option<PathBuf>)>,
) -> Option<&Path> {
    if properties::verify(row, identity) == properties::Status::Confirmed {
        row.image.as_deref()
    } else {
        None
    }
}

pub(super) fn show_location(win: &Window, row: &Row) {
    if let Some(path) = confirmed_image(row, processes::identity) {
        launch(win, "--select", Some(path));
    } else {
        win.error(win.tr(
            "The process or its file location could not be confirmed. Refresh and try again.",
            "Не вдалося підтвердити процес або розташування файла. Оновіть список і повторіть спробу.",
        ));
    }
}

impl Manager {
    pub(super) fn selected_row(&self, win: &Window) -> Option<&Row> {
        if let Some(page) = &self.properties {
            return Some(&page.row);
        }
        if self.sections.shown.is_some() {
            return self.chosen_process();
        }
        let row = self.model.rows.get(win.selection(TABLE)?)?;
        (row.key == self.selected).then_some(row)
    }

    pub(super) fn process_menu(
        &mut self,
        win: &Window,
        table: u16,
        point: Option<POINT>,
    ) -> Result<()> {
        if !self.several().is_empty() {
            let chosen = self.chosen(table, None);
            let own = |row: Option<usize>| row.filter(|n| chosen.rows.contains(n));
            let at = match point {
                Some(at) => own(win.row_at(table, at)).map(|_| at),
                None => win.row_anchor(table, own(chosen.focus).or(chosen.rows.first().copied())),
            };
            return at.map_or(Ok(()), |at| self.several_menu(win, table, Some(at)));
        }
        let Some(index) = win.selection(table) else {
            return Ok(());
        };
        if point.is_some_and(|p| win.row_at(table, p) != Some(index)) {
            return Ok(());
        }
        match point.or_else(|| win.row_anchor(table, Some(index))) {
            Some(at) => self.process_menu_at(win, table, Some(at)),
            None => Ok(()),
        }
    }

    /// The same commands for the button above the table.
    pub(super) fn more_menu(&mut self, win: &Window) -> Result<()> {
        if !self.several().is_empty() {
            return self.several_menu(win, TABLE, None);
        }
        if self.selected_row(win).is_some() {
            return self.process_menu_at(win, TABLE, None);
        }
        let mut menu = Menu::default();
        menu.action(REFRESH, win.tr("Refresh\tF5", "Оновити\tF5"))
            .mark("\u{e72c}");
        if menu.show(win, MORE)? == REFRESH {
            self.refresh(win);
        }
        Ok(())
    }

    /// The icon of a program at the size of the menu, or the small one of the
    /// table while its drive does not answer.
    fn head_icon(&self, win: &Window, program: &Path) -> Option<Rc<Pixels>> {
        let (sender, found) = channel();
        let (file, side) = (program.to_owned(), win.px(24));
        std::thread::spawn(move || {
            let icon = shell::file_icons(&[file], side).pop();
            let _ = sender.send(icon.and_then(|(_, icon)| icon));
        });
        let icon = found
            .recv_timeout(Duration::from_millis(100))
            .ok()
            .flatten();
        let large = icon.and_then(|icon| Pixels::from_icon(&icon)).map(Rc::new);
        large.or_else(|| self.icons.shared().borrow().get(program)?.clone())
    }

    /// Without a point the menu belongs to the button above the table.
    fn process_menu_at(&mut self, win: &Window, table: u16, at: Option<POINT>) -> Result<()> {
        let show = |menu: Menu| match at {
            Some(at) => menu.at(win, at),
            None => menu.show(win, MORE),
        };
        let Some(row) = self.selected_row(win) else {
            return Ok(());
        };
        let key = row.key.clone();
        let pid = row.pid;
        let windows = match key {
            Some(Key::Process(id, started)) if pid == Some(id) => {
                tasks::for_process(id, started).unwrap_or_default()
            }
            _ => Vec::new(),
        };
        let mut menu = Menu::default();
        let note = match (row.group, pid) {
            (Some((count, _)), _) => format!("{count} {}", ending::processes_noun(win, count)),
            (_, Some(pid)) if row.label.trim() == ending::named(row) => format!("PID {pid}"),
            (_, Some(pid)) => format!("{}   ·   PID {pid}", row.label.trim()),
            _ => String::new(),
        };
        let icon = match pid.and_then(|pid| self.model.signs.get(&pid)) {
            Some(own) => rows::brand(own, win.px(24)),
            None => row.image.as_deref().and_then(|p| self.head_icon(win, p)),
        };
        let picture = icon.map_or(Picture::Glyph(PROGRAM.0, PROGRAM.1), Picture::Image);
        menu.head(ending::named(row), note, picture);
        if let Some(Key::Group(path)) = &key {
            let label = if self.model.expanded.contains(path) {
                win.tr("Collapse group", "Згорнути групу")
            } else {
                win.tr("Choose process…", "Вибрати процес…")
            };
            menu.action(TOGGLE_GROUP, label).mark("\u{f168}");
            menu.separator();
            let label = win.tr("End all processes…", "Завершити всі процеси…");
            menu.action(END, label).mark("\u{e71a}").danger();
        } else {
            let known = key.is_some();
            let label = if windows.is_empty() {
                win.tr("No available window", "Немає доступного вікна")
            } else {
                win.tr("Switch to", "Перейти до вікна")
            };
            menu.option(GO_TO_WINDOW, label, false, !windows.is_empty())
                .mark("\u{ecaa}");
            let enabled = known && row.image.as_ref().is_some_and(|p| p.is_absolute());
            let label = if enabled {
                win.tr("Open file location", "Відкрити розташування файла")
            } else {
                win.tr("File location unavailable", "Розташування файла недоступне")
            };
            menu.option(OPEN_LOCATION, label, false, enabled)
                .mark("\u{e838}");
            let label = win.tr("Properties", "Властивості");
            menu.action(PROPERTY_TEXT, label).mark("\u{e946}");
            let label = win.tr("Show open handles", "Відкриті дескриптори");
            menu.option(HANDLES, label, false, known).mark("\u{f168}");
            menu.separator();
            let label = win.tr("Efficiency mode…", "Режим ефективності…");
            let (saves, priority) = match key {
                Some(Key::Process(pid, started)) => (
                    process_control::efficiency(pid, started).ok(),
                    process_control::priority(pid, started).ok(),
                ),
                _ => (None, None),
            };
            let on = saves.unwrap_or(false);
            menu.option(EFFICIENCY, label, on, saves.is_some())
                .mark("\u{ec0a}");
            let label = win.tr("Set priority", "Пріоритет");
            match priority {
                Some(now) => menu.sub(label, LEVELS, control::priorities(win, now)),
                // The choice then says why it is refused.
                None => menu.option(PRIORITY, label, false, known),
            }
            .mark("\u{ec4a}");
            let label = win.tr("Set affinity…", "Вибрати процесори…");
            menu.option(PROCESSORS, label, false, known)
                .mark("\u{eea1}");
            menu.separator();
            if row.paused > 0 {
                let label = win.tr("Resume process", "Відновити процес");
                menu.action(RESUME, label).mark("\u{e768}");
            } else {
                let label = win.tr("Suspend process…", "Призупинити процес…");
                menu.option(SUSPEND, label, false, known).mark("\u{e769}");
            }
            let label = if windows.is_empty() {
                win.tr(
                    "Cannot restart without a window",
                    "Без вікна не перезапустити",
                )
            } else {
                win.tr("Restart app…", "Перезапустити програму…")
            };
            let ready = !windows.is_empty() && row.paused == 0 && self.restart.is_none();
            menu.option(RESTART, label, false, ready).mark("\u{e777}");
            menu.separator();
            let label = win.tr("End task…", "Завершити процес…");
            menu.option(END, label, false, known)
                .mark("\u{e71a}")
                .danger();
            if known {
                let label = win.tr("End process tree…", "Завершити дерево процесів…");
                menu.action(END_TREE, label).mark("\u{f168}").danger();
            }
        }
        win.focus(table);
        let choice = show(menu)?;
        let Some(row) = self
            .selected_row(win)
            .filter(|row| row.key == key && row.pid == pid)
        else {
            return Ok(());
        };
        match choice {
            TOGGLE_GROUP => self.expand(win, None),
            END => self.end_processes(win),
            END_TREE => self.end_tree(win),
            PRIORITY => self.choose_priority(win, show)?,
            LEVELS.. => self.change_priority(win, choice - LEVELS)?,
            EFFICIENCY => self.toggle_efficiency(win),
            SUSPEND => self.suspend(win),
            RESUME => self.resume(win),
            RESTART => self.restart(win),
            PROCESSORS => self.choose_processors(win, |question| {
                message::affinity::show(win.handle, win.uk(), question)
            })?,
            OPEN_LOCATION => show_location(win, row),
            PROPERTY_TEXT => self.open_properties(win),
            HANDLES => {
                self.open_properties(win);
                self.open_tab(win, properties::Tab::Handles);
            }
            GO_TO_WINDOW => switch_window(win, &windows, show),
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_choice_requires_explicit_selection_for_multiple_windows() -> Result<()> {
        assert_eq!(pick_window(0, || unreachable!())?, None);
        assert_eq!(pick_window(1, || unreachable!())?, Some(0));
        assert_eq!(pick_window(2, || Ok(0))?, None);
        assert_eq!(pick_window(2, || Ok(2))?, Some(1));
        assert_eq!(pick_window(2, || Ok(3))?, None);
        Ok(())
    }

    #[test]
    fn file_location_requires_the_original_process_and_the_same_path() {
        let path = PathBuf::from(r"C:\test\app.exe");
        let mut row = Row {
            key: Some(Key::Process(42, 99)),
            label: "app.exe".into(),
            title: String::new(),
            pid: Some(42),
            cpu: None,
            memory: None,
            graphics: None,
            engine: None,
            traffic: None,
            partial: false,
            paused: 0,
            hung: false,
            efficient: false,
            threads: 2,
            image: Some(path.clone()),
            single_of: None,
            group: None,
            child: false,
            place: Default::default(),
        };
        let current = |pid| {
            assert_eq!(pid, 42);
            Some((99, Some(path.clone())))
        };
        assert_eq!(confirmed_image(&row, current), Some(path.as_path()));
        for result in [
            None,
            Some((99, None)),
            Some((98, Some(path.clone()))),
            Some((99, Some(r"C:\other\app.exe".into()))),
        ] {
            assert_eq!(confirmed_image(&row, |_| result), None);
        }
        row.pid = Some(41);
        assert!(confirmed_image(&row, |_| unreachable!()).is_none());
        row.pid = None;
        for key in [Some(Key::Group(path.clone())), None] {
            row.key = key;
            assert!(confirmed_image(&row, |_| unreachable!()).is_none());
        }
    }

    fn grouped_process_table() -> Result<(Window, Manager)> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(800, 520)?;
        let mut m = Manager::new(&mut win)?;
        m.layout(&win);
        let rows = [3_000_000_001, 3_000_000_002].map(|pid| processes::Process {
            pid,
            name: "example.exe".into(),
            started: Some(10),
            threads: 1,
            cpu_ticks: None,
            working_set: None,
            handles: None,
            bytes: None,
            efficient: false,
            image: Some(r"C:\example.exe".into()),
        });
        m.model.update(Sample {
            rows: rows.into(),
            system: Default::default(),
            at: Instant::now(),
            graphics: Default::default(),
        });
        m.selected = m.model.rows[0].key.clone();
        m.render(&win, true);
        assert!(matches!(
            m.selected_row(&win).unwrap().key,
            Some(Key::Group(_))
        ));
        Ok((win, m))
    }

    fn native_selection(win: &Window, m: &Manager, index: usize) {
        let rows = Rc::new(vec![vec![String::new()]; m.model.rows.len()]);
        win.rows(TABLE, rows, Some(index), true);
        assert_eq!(win.selection(TABLE), Some(index));
    }

    #[test]
    fn context_rejects_a_selection_changed_before_its_notification() -> Result<()> {
        let (win, mut m) = grouped_process_table()?;
        m.expand(&win, Some(true));
        native_selection(&win, &m, 1);
        assert!(m.selected_row(&win).is_none());
        m.event(&win, Event::Selection(TABLE))?;
        assert!(matches!(
            m.selected_row(&win).unwrap().key,
            Some(Key::Process(_, 10))
        ));
        m.pointer(&win, TABLE, WM_RBUTTONDOWN);
        assert!(m.holding);
        m.pointer(&win, TABLE, WM_RBUTTONUP);
        assert!(!m.holding);
        Ok(())
    }

    #[test]
    fn process_activation_opens_the_same_instance_with_and_without_search() -> Result<()> {
        let (win, mut m) = grouped_process_table()?;
        m.expand(&win, Some(true));
        m.remember_press(Some(2));
        native_selection(&win, &m, 2);
        m.event(&win, Event::Selection(TABLE))?;
        let check = |m: &mut Manager, pid| -> Result<()> {
            let row = &m.properties.as_ref().expect("process properties").row;
            assert_eq!(row.key, Some(Key::Process(pid, 10)));
            assert_eq!(row.pid, Some(pid));
            m.event(&win, Event::Button(PROPERTY_BACK))?;
            assert_eq!(
                m.selected_row(&win).unwrap().key,
                Some(Key::Process(pid, 10))
            );
            Ok(())
        };
        m.event(&win, Event::Open(TABLE, 2))?;
        check(&mut m, 3_000_000_002)?;
        // Returning from properties must not rearm the consumed first click.
        m.event(&win, Event::Open(TABLE, 2))?;
        assert!(m.properties.is_none());
        for alt in [false, true] {
            m.remember_press(Some(2));
            let mods = Modifiers {
                alt,
                ..Modifiers::default()
            };
            assert!(m.key_with_modifiers(&win, VK_RETURN, TABLE, mods));
            m.event(&win, Event::Open(TABLE, 2))?;
            check(&mut m, 3_000_000_002)?;
            m.event(&win, Event::Open(TABLE, 2))?;
            assert!(m.properties.is_none());
        }
        win.text(SEARCH, "3000000001");
        m.event(&win, Event::Change(SEARCH))?;
        assert!(m.key_with_modifiers(&win, VK_RETURN, SEARCH, Modifiers::default()));
        assert!(m.properties.is_none());
        assert!(m.key_with_modifiers(&win, VK_RETURN, TABLE, Modifiers::default()));
        check(&mut m, 3_000_000_001)
    }

    #[test]
    fn group_activation_toggles_only_the_visible_current_group() -> Result<()> {
        let (win, mut m) = grouped_process_table()?;
        let group = m.selected.clone();
        for _ in 0..2 {
            m.remember_press(Some(0));
            m.event(&win, Event::Open(TABLE, 0))?;
            assert_eq!(m.model.rows.len(), 3);
            assert_eq!(m.selected_row(&win).unwrap().key, group);
            assert!(m.properties.is_none());
        }
        m.remember_press(Some(1));
        native_selection(&win, &m, 1);
        m.event(&win, Event::Open(TABLE, 1))?;
        assert!(m.properties.is_none());
        assert_eq!(m.model.rows.len(), 3);
        m.render(&win, true);
        assert!(m.key_with_modifiers(&win, VK_RETURN, TABLE, Modifiers::default()));
        assert_eq!(m.model.rows.len(), 1);
        assert_eq!(m.selected_row(&win).unwrap().key, group);
        m.remember_press(Some(0));
        m.file_page = true;
        m.layout(&win);
        assert!(win.placed(TABLE).is_none());
        m.event(&win, Event::Open(TABLE, 0))?;
        assert_eq!(m.model.rows.len(), 1);
        m.key_with_modifiers(&win, VK_RETURN, TABLE, Modifiers::default());
        assert_eq!(m.model.rows.len(), 1);
        assert!(m.properties.is_none());
        Ok(())
    }

    #[test]
    fn process_activation_rejects_stale_or_hidden_rows() -> Result<()> {
        let (win, mut m) = grouped_process_table()?;
        m.expand(&win, Some(true));
        native_selection(&win, &m, 1);
        m.event(&win, Event::Selection(TABLE))?;
        let original = Some(Key::Process(3_000_000_001, 10));
        assert_eq!(m.selected, original);
        for index in [2, usize::MAX] {
            m.remember_press(Some(index));
            m.event(&win, Event::Open(TABLE, index))?;
            assert!(m.properties.is_none());
        }
        m.remember_press(Some(2));
        native_selection(&win, &m, 2);
        m.event(&win, Event::Open(TABLE, 2))?;
        m.key_with_modifiers(&win, VK_RETURN, TABLE, Modifiers::default());
        assert!(m.properties.is_none());
        assert_eq!(m.selected, original);
        m.render(&win, true);
        m.remember_press(Some(1));
        m.file_page = true;
        m.layout(&win);
        assert!(win.placed(TABLE).is_none());
        assert_eq!(win.selection(TABLE), Some(1));
        m.event(&win, Event::Open(TABLE, 1))?;
        m.key_with_modifiers(&win, VK_RETURN, TABLE, Modifiers::default());
        assert!(m.properties.is_none());
        assert_eq!(m.selected, original);
        Ok(())
    }

    #[test]
    fn partial_process_needs_a_fresh_click_after_a_new_sample() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.layout(&win);
        let update = |m: &mut Manager, threads| -> Result<()> {
            let data = Sample {
                rows: vec![processes::Process {
                    pid: 3_000_000_003,
                    name: "restricted.exe".into(),
                    started: None,
                    threads,
                    cpu_ticks: None,
                    working_set: None,
                    handles: None,
                    bytes: None,
                    efficient: false,
                    image: None,
                }],
                system: Default::default(),
                at: Instant::now(),
                graphics: Default::default(),
            };
            m.reading = true;
            m.jobs.out.send(Reply::Processes(Ok(data))).unwrap();
            m.event(&win, Event::Ready)?;
            assert_eq!(m.model.rows[0].threads, u64::from(threads));
            native_selection(&win, m, 0);
            m.event(&win, Event::Selection(TABLE))?;
            assert!(m.selected.is_none());
            Ok(())
        };
        update(&mut m, 1)?;
        m.remember_press(Some(0));
        // Neither the PID nor the row index proves identity without a start time.
        update(&mut m, 2)?;
        m.event(&win, Event::Open(TABLE, 0))?;
        assert!(m.properties.is_none());
        m.remember_press(Some(0));
        m.remember_press(None);
        m.event(&win, Event::Open(TABLE, 0))?;
        assert!(m.properties.is_none());
        for keyboard in [false, true] {
            if keyboard {
                assert!(m.key_with_modifiers(&win, VK_RETURN, TABLE, Modifiers::default()));
            } else {
                m.remember_press(Some(0));
                m.event(&win, Event::Open(TABLE, 0))?;
            }
            let page = m.properties.as_ref().unwrap();
            assert_eq!(page.row.pid, Some(3_000_000_003));
            assert_eq!(page.row.threads, 2);
            assert!(page.row.key.is_none() && !page.can_reveal());
            assert!(!unsafe { IsWindowEnabled(win.child(OPEN_LOCATION)) }.as_bool());
            m.event(&win, Event::Button(PROPERTY_BACK))?;
        }
        Ok(())
    }
}
