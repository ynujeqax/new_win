use super::{sections::ACTION, *};
use crate::workspace::{
    chrome::{Face, Parts, Text},
    controls::{self, Button},
};
use windows::Win32::UI::Controls::EM_SETCUEBANNER;

pub(super) const COLUMNS: [(&str, &str); 10] = [
    ("Name", "Назва"),
    ("PID", "PID"),
    ("CPU", "CPU"),
    ("Memory", "Пам’ять"),
    ("GPU", "GPU"),
    ("All I/O", "Ввід-вивід"),
    ("Threads", "Потоки"),
    ("Status", "Стан"),
    ("GPU engine", "Блок GPU"),
    // Only beside a checked file, and the table is never sorted by it.
    ("Access", "Доступ"),
];
pub(super) const ACCESS: usize = 9;
/// From left to right.
pub(super) const ORDER: [i32; 10] = [0, 1, 9, 7, 2, 3, 4, 5, 6, 8];

pub(super) fn create(win: &mut Window) -> Result<()> {
    // The native Tab order follows child creation order.
    win.button(PROCS, "")?;
    for id in sections::NAV..ACTION {
        match id - sections::NAV {
            n if n == Section::Startup as u16 => win.button(GROUP, "")?,
            n if n == Section::Network as u16 => win.button(GROUPS_END, "")?,
            _ => {}
        }
        win.button(id, "")?;
    }
    win.edit(SEARCH, sections::PROCESSES_CUE, false)?;
    for id in [
        CLEAR_SEARCH,
        NEW_TASK,
        FIND,
        FILE,
        EFFICIENT,
        RESUME,
        CHOOSE,
        MORE,
        REFRESH,
        ALL_PROCESSES,
    ] {
        win.button(id, "")?;
    }
    for (id, style) in [
        (TITLE, Text::Title),
        (FILE_TITLE, Text::SideName),
        (USERS_TITLE, Text::SideTitle),
        (FILE_NAME, Text::SideFolder),
        (FILE_NOTE, Text::SideAdvice("\u{e946}")),
    ] {
        win.label(id)?;
        win.lettering(id, style);
    }
    foot::create(win)?;
    win.list(TABLE, &COLUMNS, &[1, 2, 3, 4, 5, 6, ACCESS])?;
    win.name_table(TABLE, ("Processes", "Процеси"));
    controls::column_order(win.child(TABLE), &ORDER);
    scope::dress(win, false, false);
    glance::create(win)?;
    for id in [BROWSE, DISMISS, SHOW_FILE, COPY_FILE, RECHECK] {
        win.button(id, "")?;
    }
    win.later(USERS, |win| {
        win.list(USERS, &[("App", "Програма"), ("PID", "PID")], &[])?;
        let users = (
            "Apps that may be using the file",
            "Програми, які, можливо, використовують файл",
        );
        win.name_table(USERS, users);
        win.card_rows(USERS);
        Ok(())
    });
    for id in [
        OWNER_PROPERTIES,
        REVIEW,
        GO_TO_WINDOW,
        CHECK_AGAIN,
        END_USER,
        PROPERTY_BACK,
        OPEN_LOCATION,
    ] {
        win.button(id, "")?;
    }
    sections::create(win)?;
    win.enable(GO_TO_WINDOW, false);
    win.enable(SHOW_FILE, false);
    win.enable(OWNER_PROPERTIES, false);
    win.enable(END_USER, false);
    // Only drawings. A button lies over the first one.
    for id in [FILE_CARD, USER_FACTS, CHOSEN] {
        win.canvas(id)?;
        win.enable(id, false);
    }
    win.edit(
        PROPERTY_TEXT,
        ("Process properties", "Властивості процесу"),
        true,
    )?;
    properties::create(win)?;
    // The foot is the end of every page.
    for id in [settings::RETRY, settings::LINK, STATUS_FILE] {
        win.button(id, "")?;
    }
    Ok(())
}

/// From here the process table has the columns of the whole page.
const WHOLE: i32 = 1330;
/// And from here they can be wide without a cut in a name.
const ROOMY: i32 = 1600;

/// The widths of the process table beside the name. The whole page has all of
/// them, one below `ROOMY` has closer numbers and only the mark of the state.
/// The name keeps about 200 pixels before another column appears.
fn columns(width: i32) -> [(usize, i32); 9] {
    let from = |room, wide| if width >= room { wide } else { 0 };
    let (pid, number, threads) = if width >= ROOMY {
        (82, 142, 151)
    } else {
        (72, 128, 140)
    };
    let state = match width {
        ROOMY.. => 129,
        1006.. if !controls::high_contrast() => 71,
        // High contrast has the words in place of the mark.
        1134.. => 129,
        _ => 0,
    };
    [
        (1, pid),
        (2, number),
        (3, number),
        (4, from(679, number)),
        (5, from(807, number)),
        (6, from(935, threads)),
        (7, state),
        (8, from(WHOLE, 157)),
        (ACCESS, 0),
    ]
}

/// The part of a page that a control belongs to, named after one of its
/// controls. A table and a field are parts of their own.
fn part(id: u16) -> u16 {
    use sections::{LIST, NAV};
    match id {
        PROCS | GROUP..=GROUPS_END | NAV..ACTION => PROCS,
        CLEAR_SEARCH | NEW_TASK => SEARCH,
        FIND | FILE | EFFICIENT | RESUME | CHOOSE | MORE | ALL_PROCESSES => ACTION,
        PROPERTY_BACK | OPEN_LOCATION | ACTION..LIST => ACTION,
        properties::TAB..=properties::END | properties::RETURN => ACTION,
        _ if performance::PERIODS.contains(&id) => ACTION,
        // Beside the charts, and below the figures of a process.
        performance::SIDE..=performance::END => performance::SIDE,
        properties::SHEET | settings::CLEAR => id,
        GLANCE_ALL => GLANCE,
        OWNER_PROPERTIES | REVIEW | GO_TO_WINDOW | CHECK_AGAIN | END_USER => USERS,
        handles::CHECK => handles::LIST,
        settings::LINK | settings::RETRY | STATUS_FILE => STATUS_FILE,
        // Charts, cards, lines and folders between the tables.
        _ if controls::is_button(id) => 0,
        _ => id,
    }
}

/// Where F6 goes from a control: to the first control of the next part, or of
/// the one before. The parts follow each other as they do for Tab.
pub(super) fn section_target(win: &Window, id: u16, reverse: bool) -> u16 {
    let own = |id: &u16| (1..crate::workspace::chrome::APP).contains(id);
    let stops: Vec<_> = win.stops().into_iter().filter(own).collect();
    let parts: Vec<_> = stops.chunk_by(|a, b| part(*a) == part(*b)).collect();
    let here = parts.iter().position(|part| part.contains(&id));
    // The control may have just become grey.
    let near = || parts.iter().position(|stops| part(stops[0]) == part(id));
    let here = here.or_else(|| Some(id).filter(own).and_then(|_| near()));
    let next = match (here, reverse) {
        // From the caption, or from nowhere.
        (None, false) => 0,
        (None, true) => parts.len().saturating_sub(1),
        (Some(n), false) => (n + 1) % parts.len(),
        (Some(n), true) => (n + parts.len() - 1) % parts.len(),
    };
    parts.get(next).map_or(id, |part| part[0])
}

impl Manager {
    pub(super) fn layout(&self, win: &Window) {
        if win.minimized() {
            return;
        }
        // It hides many controls and shows them again. Without this they
        // would be empty on the display until each has drawn itself.
        win.turn_page();
        let focused = win.focused();
        if self.properties.is_none() {
            for id in properties::FIRST..=properties::LAST {
                win.hide(id);
            }
        }
        if self.sections.shown.is_some() || self.properties.is_some() {
            for id in [FIND, RESUME, MORE, EFFICIENT] {
                win.hide(id);
            }
        }
        if let Some(section) = self.sections.shown {
            self.layout_section(win, section);
        } else {
            self.hide_sections(win);
            if let Some(page) = &self.properties {
                page.layout(win);
                self.layout_foot(win, win.area(640).w - 10);
            } else {
                self.layout_lists(win);
            }
        }
        self.layout_navigation(win);
        // The search field leaves room for the short form.
        let (w, _) = win.size();
        let name = win.tr("Run new task", "Нове завдання");
        // The mark alone keeps the step of the window buttons.
        let (face, width, end) = if w >= 1000 {
            (Face::Tool, foot::command_width(win, name, true), 157)
        } else {
            (Face::Icon, 30, 147)
        };
        win.tool(NEW_TASK, face, "\u{e710}", name, false);
        win.place(NEW_TASK, w - end - width, 12, width, 30);
        if matches!(focused, PROCS..=GROUPS_END | GLANCE | GLANCE_ALL) && !win.tab_stop(focused) {
            win.focus(if let Some(section) = self.sections.shown {
                self.section_content(win, section)
            } else if let Some(page) = &self.properties {
                page.content(win)
            } else if self.processes_visible(win) {
                TABLE
            } else {
                self.file_content(win)
            });
        }
    }

    pub(super) fn layout_search(&self, win: &Window) {
        let (w, _) = win.size();
        let left = if w >= 820 { 216 } else { 98 };
        let search = (w - 787).clamp(266, 506);
        let x = ((w - search) / 2 - 27).max(left).min(w - search - 195);
        let bounds = [x, 11, search, 32];
        let (en, uk) = match self.sections.shown {
            // The longer words have no room there.
            None | Some(Section::Details) if search < 390 => sections::PROGRAMS_CUE,
            Some(section) => section.cue(),
            None => sections::PROCESSES_CUE,
        };
        let cue = windows::core::HSTRING::from(win.tr(en, uk));
        controls::send(win.child(SEARCH), EM_SETCUEBANNER, 1, cue.as_ptr() as isize);
        if self.query().is_empty() {
            win.hide(CLEAR_SEARCH);
            win.field(SEARCH, bounds, "\u{e721}");
        } else {
            win.field_with_inset(SEARCH, bounds, "\u{e721}", 31);
            win.tool(
                CLEAR_SEARCH,
                Face::FieldIcon,
                "\u{e8bb}",
                win.tr("Clear search", "Очистити пошук"),
                false,
            );
            win.place(CLEAR_SEARCH, x + search - 30, 14, 26, 26);
        }
    }

    fn layout_lists(&self, win: &Window) {
        for id in [PROPERTY_BACK, PROPERTY_TEXT, OPEN_LOCATION] {
            win.hide(id);
        }
        let a = win.area(if self.file_page { 1008 } else { 640 });
        let (w, h) = (a.w, a.h);
        let only = self.file_page && a.width < 1008;
        let right = if only {
            a.width
        } else if self.file_page {
            350
        } else {
            0
        };
        let end = w - 10 - right;
        let width = a.width - right;
        // Beside the panel of a file the numbers stand next to the title, in
        // line with that panel.
        let line = if self.file_page { 122 } else { 139 };
        win.frame(
            a,
            Parts {
                right,
                side_y: 55,
                separator: if self.file_page { 0 } else { line },
                bottom: 0,
                status: !only,
            },
        );
        if self.file_page && !only {
            // The panel has its own lines.
            win.rule([a.x + 1, line, width - 1, 1]);
        }
        let title = win.tr("Processes", "Процеси");
        let name = win.tr("Who uses a file", "Хто використовує файл");
        if a.rail {
            win.tool(PROCS, Face::Nav, "\u{e81e}", title, true);
            win.place(PROCS, 9, 59, 198, Self::navigation_step(win) - 3);
        } else {
            win.hide(PROCS)
        }
        // Its commands are in the menu of this page.
        win.hide(REFRESH);
        if only {
            for id in [
                TITLE,
                SEARCH,
                CLEAR_SEARCH,
                FIND,
                FILE,
                EFFICIENT,
                RESUME,
                CHOOSE,
                MORE,
                SUMMARY,
                TABLE,
                DETAIL,
                STATUS_FILE,
            ] {
                win.hide(id)
            }
        } else {
            self.layout_search(win);
            win.lettering(TITLE, Text::Inner);
            win.text(TITLE, title);
            // Every command has a frame, so the gaps between them are the same in
            // every state.
            let gap = foot::APART;
            let mut x = end - 53;
            let more = Button {
                glyph: "\u{e712}".into(),
                frame: Some(Face::Tool),
                ..Default::default()
            };
            win.draw_button(MORE, win.tr("More actions", "Додаткові дії"), more);
            win.place(MORE, x, 72, 32, 32);
            // The command changes with the selection, its place does not.
            let actions = self.command_width(win);
            x -= gap + actions;
            win.place(CHOOSE, x, 72, actions, 32);
            let ready = self.command(win);
            win.enable(CHOOSE, ready);
            x -= gap + 1;
            // The short table has one command, there is nothing to divide.
            if !self.scoped() {
                win.rule([x, 78, 1, 20]);
            }
            let left = a.x + 22 + if win.uk() { 98 } else { 111 };
            win.place(TITLE, a.x + 22, 74, left - a.x - 22, 28);
            let button_w = foot::command_width(win, name, true);
            // A held process gets its way back in place of the saving mode.
            let resume = win.tr("Resume process", "Відновити процес");
            let saving = win.tr("Efficiency mode", "Ефективність");
            let held = self.can_resume(win);
            let mode = foot::command_width(win, if held { resume } else { saving }, true);
            let find = gap + aiming::SIDE;
            let words = if self.file_page { 180 } else { 0 };
            if held || x - 2 * gap - mode - button_w - find - 14 - left >= words {
                x -= gap + mode;
                win.place(if held { RESUME } else { EFFICIENT }, x, 72, mode, 32);
            } else {
                win.hide(EFFICIENT);
            }
            if held {
                win.tool(RESUME, Face::Tool, "\u{e768}", resume, true);
                win.hide(EFFICIENT);
            } else {
                if win.focused() == RESUME {
                    win.focus(TABLE);
                }
                win.hide(RESUME);
            }
            self.efficiency_button(win);
            let file_x = x - gap - button_w;
            win.tool(FILE, Face::Tool, "\u{e9f9}", name, self.file_page);
            win.place(FILE, file_x, 72, button_w, 32);
            aiming::place(win, file_x - gap);
            let room = file_x - find - 14 - left;
            if !self.file_page {
                win.place(SUMMARY, a.x + 22, 104, end - 18 - a.x - 22, 20);
            } else if room >= 60 {
                win.place(SUMMARY, left, 79, room, 20);
            } else {
                win.hide(SUMMARY);
            }
            let top = line + 1;
            let look = (self.scoped(), width < ROOMY);
            if self.dressed.replace(look) != look {
                scope::dress(win, look.0, look.1);
            }
            if self.scoped() {
                for id in [FIND, FILE, EFFICIENT, RESUME, CHOOSE, MORE] {
                    win.hide(id);
                }
                win.place(SUMMARY, left, 79, end - 210 - left, 20);
                self.layout_scope(win, end);
            }
            win.place(TABLE, a.x + 1, top, width - 2, h - 46 - top);
            self.layout_glance(win);
            self.fit_table(win);
            let (mark, link) = if self.model.windowed {
                ("\u{e81e}", win.tr("All processes", "Усі процеси"))
            } else {
                let few = win.tr("Only apps with windows", "Лише програми з вікнами");
                ("\u{ecaa}", few)
            };
            let (face, room) = match foot::name_width(win, link) + foot::ROUND {
                room if width - room >= 420 => (Face::Link, room),
                _ => (Face::Icon, 46),
            };
            // The few users of one file have nothing to leave out.
            let right = if self.scoped() {
                win.hide(STATUS_FILE);
                end - foot::CORNER
            } else {
                let right = end - foot::CORNER - room;
                win.tool(STATUS_FILE, face, mark, link, false);
                win.place(STATUS_FILE, right, h - foot::ABOVE, room, foot::HIGH);
                right
            };
            win.place(
                DETAIL,
                a.x + 22,
                h - foot::ABOVE,
                right - 12 - a.x - 22,
                foot::HIGH,
            );
        }
        if only || !self.scoped() {
            for id in scope::PARTS {
                win.hide(id);
            }
        }
        if self.file_page {
            self.layout_file(win, end, right, h);
            win.tab_by_place(panel::STOPS);
        } else {
            for id in panel::PARTS {
                win.hide(id)
            }
        }
    }

    /// The name takes what the numbers leave. The last column gives way to the
    /// scroll bar, so the others stay where they are when it appears.
    pub(super) fn fit_table(&self, win: &Window) {
        let Some([_, _, width, _]) = win.placed(TABLE) else {
            return;
        };
        if self.scoped() {
            self.status.set(false);
            return scope::fit(win, width);
        }
        // The lines of the page are on both sides of the table.
        let width = width + 2;
        let fixed = columns(width);
        self.status.set(fixed[6].1 > 0);
        let last = fixed.iter().rfind(|c| c.1 > 0 && c.0 != 7).unwrap().0;
        let name = width - 1 - fixed.iter().map(|c| c.1).sum::<i32>();
        let mut fixed: Vec<_> = [(0, name)].into_iter().chain(fixed).collect();
        fixed.retain(|c| c.0 != last);
        let fixed: Vec<_> = fixed.into_iter().map(|(n, w)| (n, win.px(w))).collect();
        controls::fit_columns(win.child(TABLE), &fixed, last);
    }

    /// One held process is selected and its button has room.
    pub(super) fn can_resume(&self, win: &Window) -> bool {
        win.area(640).width >= 900
            && !self.file_page
            && self
                .model
                .index(self.selected.as_ref())
                .and_then(|n| self.model.rows.get(n))
                .is_some_and(|row| row.paused > 0 && row.pid.is_some())
    }

    pub(super) fn processes_visible(&self, win: &Window) -> bool {
        self.sections.shown.is_none()
            && self.properties.is_none()
            && (!self.file_page || win.area(1008).width >= 1008)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::controls::send;
    use new_win::start::settings::Language;
    use windows::Win32::UI::Controls::{LVIR_BOUNDS, LVM_GETITEMRECT};

    #[test]
    fn a_page_is_the_same_from_wherever_it_was_opened() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1234, 960)?;
        let mut m = Manager::new(&mut win)?;
        // Nothing answers, so only the way to a page can make a difference.
        m.reading = true;
        m.inspecting = true;
        for section in sections::Section::ALL {
            m.switch(&win, false);
            m.open_section(&win, section);
            let expected = win.places();
            m.switch(&win, false);
            m.file = Some(Request::Path("file".into()));
            m.switch(&win, true);
            assert!(win.placed(FILE_CARD).is_some());
            m.open_section(&win, section);
            assert_eq!(win.places(), expected, "{}", section as usize);
            assert!(!m.file_page && m.file.is_none());
        }
        Ok(())
    }

    #[test]
    fn the_foot_leaves_only_apps_with_windows_and_names_the_one_that_hangs() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1584, 960)?;
        let mut m = Manager::new(&mut win)?;
        m.reading = true;
        let one = |n: u32| processes::Process {
            pid: 3_000_000_000 + n,
            name: format!("app {n}"),
            started: Some(n.into()),
            threads: 1,
            cpu_ticks: None,
            working_set: None,
            handles: None,
            bytes: None,
            efficient: false,
            image: None,
        };
        m.model.update(Sample {
            rows: [1, 2, 3].map(one).into(),
            system: processes::System {
                windows: [(3_000_000_002, true), (3_000_000_003, false)].into(),
                ..Default::default()
            },
            at: Instant::now(),
            graphics: Default::default(),
        });
        m.layout(&win);
        m.render(&win, true);
        let shown = |m: &Manager| {
            (
                m.model.rows.len(),
                win.value(SUMMARY),
                win.value(STATUS_FILE),
            )
        };
        let all = (3, "3 processes".into(), "Only apps with windows".into());
        assert_eq!(shown(&m), all);
        assert!(win.value(DETAIL).ends_with("app 2 is not responding"));
        m.selected = m
            .model
            .rows
            .iter()
            .find(|r| r.label == "app 1")
            .unwrap()
            .key
            .clone();
        m.event(&win, Event::Button(STATUS_FILE))?;
        assert_eq!(
            shown(&m),
            (
                2,
                "2 apps  /  2 of 3 processes".into(),
                "All processes".into()
            )
        );
        assert!(m.selected.is_none(), "a line out of sight is not chosen");
        m.event(&win, Event::Button(STATUS_FILE))?;
        assert_eq!(shown(&m), all);
        Ok(())
    }

    #[test]
    fn cycles_only_the_visible_sections_in_both_directions() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        let check = |order: &[u16]| {
            for (&a, &b) in order.iter().zip(order.iter().cycle().skip(1)) {
                assert_eq!(section_target(&win, a, false), b);
                assert_eq!(section_target(&win, b, true), a);
            }
        };
        win.resize_hidden(1584, 960)?;
        m.layout(&win);
        check(&[PROCS, SEARCH, FIND, TABLE, STATUS_FILE]);
        assert_eq!(section_target(&win, MORE, false), TABLE);
        (m.file_page, m.inspecting) = (true, true);
        m.file = Some(Request::Path("file".into()));
        m.layout(&win);
        check(&[PROCS, SEARCH, FIND, TABLE, BROWSE, USERS, STATUS_FILE]);
        assert_eq!(section_target(&win, RECHECK, true), TABLE);
        win.navigation.set(false);
        m.layout(&win);
        check(&[SEARCH, FIND, TABLE, BROWSE, USERS, STATUS_FILE]);
        win.resize_hidden(800, 520)?;
        m.layout(&win);
        check(&[NEW_TASK, BROWSE, USERS]);
        assert_eq!(section_target(&win, DISMISS, true), NEW_TASK);
        assert_eq!(section_target(&win, 0, false), NEW_TASK);
        assert_eq!(section_target(&win, 0, true), USERS);
        m.file_page = false;
        m.layout(&win);
        check(&[SEARCH, FIND, TABLE, STATUS_FILE]);
        Ok(())
    }

    #[test]
    fn the_columns_leave_the_name_its_place() {
        // From the left edge of the name to the edge of every other column.
        let edges = |width: i32| {
            let all = columns(width);
            let of = |n: i32| all.iter().find(|c| c.0 as i32 == n).unwrap().1;
            let mut x = 217 + width - 1 - all.iter().map(|c| c.1).sum::<i32>();
            ORDER.map(|n| {
                let at = x;
                x += if n == 0 { 0 } else { of(n) };
                (n, at)
            })
        };
        let at = |width, n| edges(width).iter().find(|c| c.0 == n).unwrap().1;
        // The state, the numbers and their step, from 216 to 1574 and to 1224.
        assert_eq!(
            [7, 2, 3, 4, 5, 6].map(|n| at(1358, n)),
            [694, 765, 893, 1021, 1149, 1277]
        );
        assert_eq!(
            [7, 2, 3, 4, 5, 6].map(|n| at(1008, n)),
            [501, 572, 700, 828, 956, 1084]
        );
        // Narrower pages lose the last columns first and keep the name.
        for width in 640..1600 {
            let all = columns(width);
            let name = width - 1 - all.iter().map(|c| c.1).sum::<i32>();
            assert!(name >= 200, "{width}: {name}");
        }
    }

    #[test]
    fn the_process_table_and_the_file_panel_stay_separate() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.layout(&win);
        assert_eq!(win.placed(PROCS), Some([9, 59, 198, 34]));
        assert_eq!(win.placed(TITLE), Some([238, 74, 111, 28]));
        assert_eq!(win.placed(TABLE), Some([217, 140, 1356, 774]));
        assert_eq!(win.placed(USERS), None);
        assert!(!win.value(TITLE).is_empty());
        let data = Rc::new(vec![vec!["Test".to_string()]; 3]);
        win.rows(TABLE, data, Some(0), true);
        let mut r = RECT {
            left: LVIR_BOUNDS as i32,
            ..Default::default()
        };
        assert_ne!(
            send(
                win.child(TABLE),
                LVM_GETITEMRECT,
                0,
                std::ptr::from_mut(&mut r) as isize
            ),
            0
        );
        assert_eq!(r.bottom - r.top, win.px(35));
        assert_eq!(r.top, win.px(53));
        m.file_page = true;
        m.layout(&win);
        assert_eq!(win.placed(TABLE), Some([217, 123, 1006, 791]));
        // Without a file there is only the way to choose one.
        assert!(win.placed(USERS).is_none() && win.tab_stop(BROWSE));
        assert!(win.placed(GO_TO_WINDOW).is_none() && win.placed(END_USER).is_none());
        assert_eq!(m.file_content(&win), BROWSE);
        m.file = Some(Request::Path("file".into()));
        m.inspecting = true;
        m.layout(&win);
        assert_eq!(win.placed(FILE_CARD), Some([1242, 123, 314, 76]));
        assert_eq!(win.placed(COPY_FILE), Some([1535, 214, 26, 26]));
        // Everything begins at one edge, and a command is as wide as its words.
        let [x, y, w, h] = win.placed(USERS).unwrap();
        assert_eq!([x, y, w, h % controls::CARD], [1241, 306, 316, 0]);
        for id in [OWNER_PROPERTIES, FILE_NOTE, CHECK_AGAIN] {
            assert_eq!(win.placed(id).unwrap()[0], 1242);
        }
        assert_eq!(win.placed(GO_TO_WINDOW), Some([1242, 841, 240, 34]));
        assert_eq!(win.placed(FILE_NOTE).unwrap()[2], 314);
        let [x, y, w, h] = win.placed(CHECK_AGAIN).unwrap();
        assert_eq!((y, h), (884, 34));
        let next = x + w + foot::APART;
        let [x, y, w, h] = win.placed(END_USER).unwrap();
        assert_eq!((x, y, h), (next, 884, 34));
        assert!(x + w <= 1556 && !win.tab_stop(RECHECK));
        assert!(!win.tab_stop(GO_TO_WINDOW));
        win.resize_hidden(1234, 960)?;
        m.layout(&win);
        assert_eq!(win.placed(TABLE), Some([217, 123, 656, 791]));
        assert_eq!(win.placed(USERS).unwrap()[..3], [891, 306, 316]);
        win.resize_hidden(640, 420)?;
        m.layout(&win);
        assert!(win.placed(TABLE).is_none());
        assert!(win.full_rows(USERS) >= 1);
        assert_eq!(win.placed(GO_TO_WINDOW), Some([28, 301, 240, 34]));
        let [x, _, width, _] = win.placed(FILE_NAME).unwrap();
        assert!(x + width <= win.placed(COPY_FILE).unwrap()[0]);
        win.resize_hidden(1584, 960)?;
        m.layout(&win);
        assert_eq!(win.selection(TABLE), Some(0));
        assert_eq!(win.placed(TABLE), Some([217, 123, 1006, 791]));
        m.file_page = false;
        m.layout(&win);
        assert_eq!(win.placed(SUMMARY).unwrap()[..2], [238, 104]);
        Ok(())
    }

    #[test]
    fn a_new_reading_draws_only_the_rows_that_look_different() {
        use crate::workspace::controls::row_bounds;
        use windows::Win32::{
            Foundation::WPARAM,
            Graphics::Gdi::{GetUpdateRect, InvalidateRect, UpdateWindow},
            UI::WindowsAndMessaging::{SendMessageW, WM_ERASEBKGND},
        };
        let sample = |second: u64, sizes: [usize; 4], held: Option<u32>| Sample {
            rows: (sizes.into_iter().zip(4..))
                .map(|(size, pid)| processes::Process {
                    pid,
                    started: Some(1),
                    name: format!("app{pid}.exe"),
                    image: Some(format!(r"C:\app{pid}.exe").into()),
                    cpu_ticks: Some(0),
                    working_set: Some(size << 20),
                    handles: None,
                    bytes: Some([0; 2]),
                    efficient: false,
                    threads: 1,
                })
                .collect(),
            at: Instant::now(),
            graphics: Default::default(),
            system: processes::System {
                total_ticks: Some(second * 1000),
                idle_ticks: Some(second * 900),
                paused: held.into_iter().collect(),
                ..Default::default()
            },
        };
        let work = move || {
            let mut win = Window::isolated(Surface::Manager).unwrap();
            let mut m = Manager::new(&mut win).unwrap();
            (m.model.sort, m.model.descending) = (0, false);
            win.resize_hidden(1000, 640).unwrap();
            m.layout(&win);
            win.unhide();
            let table = win.child(TABLE);
            let show = |m: &mut Manager, second, sizes, held| -> Vec<usize> {
                m.model.update(sample(second, sizes, held));
                m.render(&win, false);
                let mut part = RECT::default();
                let waits = unsafe { GetUpdateRect(table, Some(&mut part), false) }.as_bool();
                assert_eq!(win.covered(), [], "at {second}");
                let row = |n: &usize| {
                    let r = row_bounds(table, *n).unwrap();
                    waits && part.top < r.bottom && part.bottom > r.top
                };
                (0..4).filter(row).collect()
            };
            show(&mut m, 1, [10, 20, 30, 40], None);
            show(&mut m, 2, [10, 20, 30, 40], None);
            assert_eq!(show(&mut m, 3, [10, 20, 30, 40], None), []);
            assert_eq!(show(&mut m, 4, [10, 25, 30, 40], None), [1]);
            assert_eq!(show(&mut m, 5, [10, 25, 30, 40], Some(6)), [2]);
            assert_eq!(show(&mut m, 6, [10, 25, 30, 40], None), [2]);
            // An icon that arrives later belongs to the old rows, too.
            let mut pixels = crate::surface::Surface::new(18, 18).unwrap();
            pixels.pixels_mut().fill(0xffff_ffff);
            let known = m.icons.shared();
            known
                .borrow_mut()
                .insert(r"C:\app7.exe".into(), Some(Rc::new(pixels)));
            assert_eq!(show(&mut m, 7, [10, 25, 30, 40], None), [3]);
            m.selected = Some(Key::Process(4, 1));
            assert!(show(&mut m, 8, [10, 25, 30, 40], None).contains(&0));
            assert_eq!(show(&mut m, 9, [10, 25, 30, 40], None), []);
            // The rows are drawn over the old ones. A list that is cleared
            // before that would flash.
            let mut under = crate::surface::Surface::new(40, 400).unwrap();
            under.pixels_mut().fill(0xff12_3456);
            let dc = WPARAM(under.destination().0 as usize);
            unsafe { SendMessageW(table, WM_ERASEBKGND, Some(dc), None) };
            assert!(under.pixels_mut().iter().all(|&p| p == 0xff12_3456));
            unsafe {
                let _ = InvalidateRect(Some(table), None, true);
                let _ = UpdateWindow(table);
                assert!(!GetUpdateRect(table, None, false).as_bool());
            }
        };
        std::thread::spawn(move || crate::message::tests::unseen(work))
            .join()
            .unwrap();
    }

    #[test]
    fn a_held_process_offers_to_resume_where_there_is_room() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        let row = |pid| processes::Process {
            pid,
            started: Some(1),
            name: format!("app{pid}.exe"),
            image: Some(format!(r"C:\app{pid}.exe").into()),
            cpu_ticks: None,
            working_set: None,
            handles: None,
            bytes: None,
            efficient: pid == 8,
            threads: 1,
        };
        m.model.update(Sample {
            rows: vec![row(7), row(8)],
            at: Instant::now(),
            graphics: Default::default(),
            system: processes::System {
                paused: [7].into(),
                ..Default::default()
            },
        });
        win.resize_hidden(1584, 960)?;
        m.layout(&win);
        let select = |m: &mut Manager, pid| {
            m.selected = Some(Key::Process(pid, 1));
            m.render(&win, true);
        };
        let at = |id| win.placed(id).unwrap();
        assert!(!win.tab_stop(EFFICIENT) && win.tab_stop(MORE), "no process");
        select(&mut m, 8);
        assert!(!win.tab_stop(RESUME) && win.tab_stop(EFFICIENT));
        let [file, efficient, end] = [FILE, EFFICIENT, CHOOSE].map(at);
        assert!(file[0] + file[2] < efficient[0]);
        assert!(efficient[0] + efficient[2] < end[0]);
        select(&mut m, 7);
        assert!(win.tab_stop(RESUME) && win.placed(EFFICIENT).is_none());
        let [file, resume, end] = [FILE, RESUME, CHOOSE].map(at);
        assert!(file[0] + file[2] < resume[0] && resume[0] + resume[2] < end[0]);
        // The state moves from its column to the name when the room is gone.
        let shown = |m: &Manager| {
            let status = m.status.clone();
            let rows =
                rows::Processes::new((&m.model, None, &[]), m.icons.shared(), status, 1.0, &win);
            let n = m.model.index(m.selected.as_ref()).unwrap();
            [0, 7].map(|column| crate::workspace::controls::Rows::value(&rows, n, column))
        };
        assert_eq!(shown(&m), ["app7.exe", "Suspended"]);
        m.open_section(&win, sections::Section::System);
        assert!(!win.tab_stop(RESUME));
        m.switch(&win, false);
        assert!(win.tab_stop(RESUME));
        // It goes on, and the foot says so for a while.
        let held = win.value(DETAIL);
        assert!(held.contains("app7.exe paused"), "{held}");
        m.model.rows[0].paused = 0;
        m.model.rows[1].paused = 0;
        m.resumed = Some((Key::Process(7, 1), "app7.exe".into(), Instant::now()));
        m.render(&win, false);
        assert!(win.value(DETAIL).ends_with("app7.exe resumed"));
        select(&mut m, 8);
        assert!(!win.value(DETAIL).contains("resumed"));
        select(&mut m, 7);
        m.resumed.as_mut().unwrap().2 -= NEWS;
        m.render(&win, false);
        assert!(!win.value(DETAIL).contains("resumed"));
        m.model
            .rows
            .iter_mut()
            .find(|r| r.pid == Some(7))
            .unwrap()
            .paused = 1;
        m.render(&win, false);
        win.resize_hidden(800, 600)?;
        m.layout(&win);
        assert!(!win.tab_stop(RESUME));
        assert_eq!(shown(&m)[0], "app7.exe · suspended");
        // The longer command for a group covers nothing.
        m.selected = Some(Key::Group("app".into()));
        m.layout(&win);
        let [file, end] = [FILE, CHOOSE].map(|id| win.placed(id).unwrap());
        assert!(file[0] + file[2] < end[0]);
        Ok(())
    }

    /// Larger text of Windows is the same window with less room.
    #[test]
    fn larger_text_keeps_the_place_of_everything_on_every_page() -> Result<()> {
        let look = |percent| -> Result<_> {
            crate::theme::set_text_size(percent);
            let mut win = Window::isolated(Surface::Manager)?;
            assert_eq!(win.px(100), percent as i32);
            win.resize_hidden(1050, 640)?;
            let mut m = Manager::new(&mut win)?;
            m.reading = true;
            m.layout(&win);
            let mut pages = vec![win.places()];
            for section in sections::Section::ALL {
                m.open_section(&win, section);
                pages.push(win.places());
            }
            crate::theme::set_text_size(100);
            Ok(pages)
        };
        let usual = look(100)?;
        for percent in [125, 150, 175, 200] {
            for (a, b) in usual.iter().zip(look(percent)?) {
                same_places(a, &b);
            }
        }
        Ok(())
    }

    type Places = std::collections::BTreeMap<u16, Option<[i32; 4]>>;

    fn same_places(a: &Places, b: &Places) {
        for ((id, a), b) in a.iter().zip(b.values()) {
            // Some places follow the measured widths of up to four titles in a
            // row, each of them two pixels off at most.
            let same = match (a, b) {
                (Some(a), Some(b)) => a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 8),
                (a, b) => a.is_none() && b.is_none(),
            };
            assert!(same, "{id} {a:?} {b:?}");
        }
    }

    #[test]
    fn a_display_with_another_scale_moves_the_window_and_keeps_the_page() -> Result<()> {
        use windows::Win32::{Foundation::*, UI::WindowsAndMessaging::*};
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1050, 640)?;
        let mut m = Manager::new(&mut win)?;
        m.reading = true;
        m.open_section(&win, sections::Section::Services);
        win.text(SEARCH, "wlan");
        let before = win.places();
        win.take_events();
        // Windows sends the new scale with the place that it wants.
        let wanted = RECT {
            left: 40,
            top: 30,
            right: 40 + 1575,
            bottom: 30 + 960,
        };
        crate::theme::set_text_size(150);
        let (scale, place) = (WPARAM(144 | 144 << 16), LPARAM(&raw const wanted as isize));
        let mut now = RECT::default();
        unsafe {
            SendMessageW(win.handle, WM_DPICHANGED, Some(scale), Some(place));
            GetWindowRect(win.handle, &mut now)?;
        }
        for event in win.take_events() {
            win.deliver(&mut m, event)?;
        }
        let after = win.places();
        crate::theme::set_text_size(100);
        assert_eq!(now, wanted);
        assert_eq!(m.sections.shown, Some(sections::Section::Services));
        assert_eq!(win.value(SEARCH), "wlan");
        same_places(&before, &after);
        Ok(())
    }

    #[test]
    fn the_new_task_button_is_on_every_page_and_never_covers_the_search() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        for width in [660, 820, 999, 1000, 1290, 1600] {
            win.resize_hidden(win.px(width), win.px(700))?;
            m.sections.shown = None;
            m.layout(&win);
            let search = win.placed(SEARCH).unwrap();
            let task = win.placed(NEW_TASK).unwrap();
            assert!(
                search[0] + search[2] < task[0],
                "{width}: {search:?} {task:?}"
            );
            m.sections.shown = Some(sections::Section::System);
            m.layout(&win);
            assert!(win.tab_stop(NEW_TASK) && win.tab_stop(SEARCH));
            assert_eq!(win.placed(NEW_TASK), Some(task));
        }
        Ok(())
    }

    #[test]
    fn the_commands_at_the_top_stand_at_equal_gaps() -> Result<()> {
        // From left to right with the free pixels between their frames.
        let row = |win: &Window| {
            let ids = [FILE, EFFICIENT, RESUME, CHOOSE, MORE].into_iter();
            let mut places: Vec<_> = ids
                .chain(ACTION..sections::LIST)
                .filter_map(|id| win.placed(id))
                .filter(|r| r[1] == 72)
                .collect();
            places.sort();
            let gaps = places.windows(2).map(|r| r[1][0] - r[0][0] - r[0][2]);
            (places.clone(), gaps.collect::<Vec<_>>())
        };
        for language in [Language::English, Language::Ukrainian] {
            let mut win = Window::isolated(Surface::Manager)?;
            win.test_language(language);
            let mut m = Manager::new(&mut win)?;
            for width in [1840, 1240, 940, 640] {
                win.resize_hidden(width, 700)?;
                m.switch(&win, false);
                m.layout(&win);
                let (places, gaps) = row(&win);
                // The line stands in the middle before the command that ends.
                let (rest, [line, last]) = gaps.split_at(gaps.len() - 2) else {
                    panic!("{places:?}")
                };
                assert_eq!((*line, *last), (2 * foot::APART + 1, foot::APART));
                assert!(
                    rest.iter().all(|&g| g == foot::APART),
                    "{gaps:?} at {width}"
                );
                assert!(width < 1240 || rest.len() == 1, "{width}: {places:?}");
                for section in sections::Section::ALL {
                    m.open_section(&win, section);
                    let (places, gaps) = row(&win);
                    let equal = gaps.iter().all(|&g| g == foot::APART);
                    assert!(equal, "{section:?} at {width}: {places:?}");
                }
            }
        }
        Ok(())
    }
}
