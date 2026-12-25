//! Beside another window the process table shows only the users of the checked
//! file, until the user asks for all of them again.
use super::*;
use crate::workspace::{
    chrome::Face,
    controls::{self, Grid},
};

/// Where a window counts as one that stands beside another.
pub(super) const BESIDE: i32 = 1400;
/// The heights of the header and of one row of the short table.
pub(super) const HEAD: i32 = 44;
pub(super) const ROW: i32 = 46;

pub(super) const PARTS: [u16; 5] = [
    ALL_PROCESSES,
    GLANCE,
    GLANCE_TITLE,
    GLANCE_COUNT,
    GLANCE_ALL,
];

/// The process table with the totals of the computer, or with larger rows for
/// the few users of one file. The whole one has two sets of columns.
pub(super) fn dress(win: &Window, short: bool, narrow: bool) {
    let list = win.child(TABLE);
    let usual = Grid {
        row: 35,
        icon: 37,
        name: 64,
        head: 21,
        lead: 3,
        inset: 7,
        trail: 12,
        second: Some(if narrow { 21 } else { 29 }),
        end: if narrow { 23 } else { 27 },
        path: None,
        strong: false,
        large: false,
        cards: false,
    };
    let (height, grid) = if short {
        let grid = Grid {
            row: ROW,
            icon: 20,
            name: 55,
            head: 21,
            lead: 5,
            trail: 16,
            second: None,
            end: 25,
            strong: true,
            cards: true,
            ..usual
        };
        (HEAD, grid)
    } else {
        (53, usual)
    };
    controls::header_height(list, height as usize);
    controls::grid(list, TABLE, grid);
}

/// The name takes what the other columns of the short table leave.
pub(super) fn fit(win: &Window, width: i32) {
    let fixed = [(1, 62), (view::ACCESS, 129), (2, 87), (3, 112)];
    let gpu = 78;
    let name = width - gpu - fixed.iter().map(|c| c.1).sum::<i32>();
    let hidden = [5, 6, 7, 8].map(|n| (n, 0));
    let all = [(0, name)].into_iter().chain(fixed).chain(hidden);
    let all: Vec<_> = all.map(|(n, w)| (n, win.px(w))).collect();
    controls::fit_columns(win.child(TABLE), &all, 4);
}

/// What the user waited for, and how to make sure of it.
pub(super) fn gone(win: &Window) -> [&'static str; 3] {
    [
        "\u{e930}",
        win.tr(
            "The programs found have closed",
            "Знайдені програми закрито",
        ),
        win.tr("F5 checks the file again", "F5 перевірить файл ще раз"),
    ]
}

impl Manager {
    pub(super) fn scoped(&self) -> bool {
        self.model.scope.is_some()
    }

    /// The short table lost its last process. Before the first reading it is
    /// empty as well.
    pub(super) fn users_gone(&self) -> bool {
        let m = &self.model;
        self.scoped() && m.count > 0 && m.rows.is_empty() && m.filter.trim().is_empty()
    }

    /// After every answer: the instances may be others than before.
    pub(super) fn scope_to_users(&mut self, win: &Window) {
        let users: Vec<_> = match &self.report {
            Some(Ok(data)) => (0..data.report.users.len())
                .filter_map(|n| data.instance(n))
                .collect(),
            _ => Vec::new(),
        };
        let wanted = !users.is_empty()
            && !self.whole
            && (self.scoped() || win.size().0 < BESIDE && self.model.filter.trim().is_empty());
        self.set_scope(wanted.then(|| users.into_iter().collect()));
    }

    /// A window that was made narrow after the check shows the same as one that
    /// was narrow before it.
    pub(super) fn narrow_scope(&mut self, win: &Window) {
        if self.file_page && !self.scoped() && !win.minimized() && self.properties.is_none() {
            self.scope_to_users(win);
            if self.scoped() {
                self.layout(win);
                self.render(win, false);
                self.choose_same(win, USERS);
                self.ask_others(win);
            }
        }
    }

    pub(super) fn set_scope(&mut self, scope: Option<std::collections::HashSet<(u32, u64)>>) {
        if self.model.scope != scope {
            self.model.scope = scope;
            self.model.rebuild();
        }
    }

    pub(super) fn show_all(&mut self, win: &Window) {
        self.whole = true;
        self.set_scope(None);
        self.layout(win);
        self.render(win, true);
        win.focus(TABLE);
    }

    /// The chosen process, when the table has all the others and the panel does
    /// not need its own list.
    pub(super) fn single(&self, win: &Window) -> Option<usize> {
        let Some(Ok(data)) = self.report.as_ref().filter(|_| self.scoped()) else {
            return None;
        };
        let known = self.processes_visible(win) && data.verified.iter().all(|&v| v);
        win.selection(USERS).filter(|_| known)
    }

    /// The processes that have the mark of the checked file in the whole table.
    pub(super) fn holders(&self) -> Vec<look::Instance> {
        match &self.report {
            Some(Ok(data)) if self.file_page && !self.scoped() => (0..data.report.users.len())
                .filter_map(|n| data.instance(n))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// That mark chooses its process in the panel.
    pub(super) fn owner_pointer(&mut self, win: &Window, point: POINT) -> bool {
        let Some((row, 7)) = controls::cell_at(win.child(TABLE), point) else {
            return false;
        };
        let key = self.model.rows.get(row).and_then(|r| r.key.as_ref());
        let users = self.holders();
        let Some(user) = key
            .map(|key| self.model.members(key))
            .and_then(|members| users.into_iter().find(|user| members.contains(user)))
        else {
            return false;
        };
        let Some(Ok(data)) = &self.report else {
            return false;
        };
        let owner = (0..data.report.users.len()).find(|&n| data.instance(n) == Some(user));
        self.show_report(win, owner);
        self.user_detail(win);
        win.focus(USERS);
        true
    }

    /// Where the processes of the file are chosen.
    pub(super) fn owners(&self, win: &Window) -> u16 {
        if self.single(win).is_some() {
            TABLE
        } else {
            USERS
        }
    }

    /// The same process is chosen on both sides.
    pub(super) fn choose_same(&mut self, win: &Window, from: u16) {
        let Some(Ok(data)) = self.report.as_ref().filter(|_| self.scoped()) else {
            return;
        };
        if from == USERS {
            let chosen = win.selection(USERS).and_then(|n| data.instance(n));
            self.selected = chosen.map(|(pid, started)| Key::Process(pid, started));
            self.render(win, true);
        } else if let Some(Key::Process(pid, started)) = self.selected {
            let own = |&n: &usize| data.instance(n) == Some((pid, started));
            let row = (0..data.report.users.len()).find(own);
            if row.is_some() && row != win.selection(USERS) {
                self.show_report(win, row);
                self.user_detail(win);
            }
        }
    }

    /// The commands for one process stay in its menu.
    pub(super) fn layout_scope(&self, win: &Window, end: i32) {
        let all = win.tr("Show all processes", "Показати всі процеси");
        win.tool(ALL_PROCESSES, Face::Tool, "\u{e8fd}", all, false);
        let width = foot::command_width(win, all, true);
        win.place(ALL_PROCESSES, end - 21 - width, 72, width, 32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::controls::{Rows, send};
    use windows::Win32::{Graphics::Gdi::ClientToScreen, UI::Controls::LVM_GETSUBITEMRECT};

    #[test]
    fn a_narrow_window_lists_only_the_users_until_all_are_asked_for() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1234, 960)?;
        let mut m = Manager::new(&mut win)?;
        m.reading = true;
        m.inspecting = true;
        let own = std::process::id();
        let started = processes::identity(own).unwrap().0;
        let row = |pid, started| processes::Process {
            pid,
            started: Some(started),
            name: "app.exe".into(),
            image: Some(r"C:\app.exe".into()),
            cpu_ticks: None,
            working_set: None,
            handles: None,
            bytes: None,
            efficient: false,
            threads: 1,
        };
        m.model.update(Sample {
            rows: vec![row(own, started), row(7, 1), row(8, 1)],
            system: Default::default(),
            at: Instant::now(),
            graphics: Default::default(),
        });
        let ask = |m: &mut Manager, name: &str| {
            m.inspect(&win, Some(Request::Path(name.into())));
            m.receive_report(&win, Ok(inspection::tests::two_users(false)));
        };
        ask(&mut m, "file");
        // One line of its own, not a group of one program.
        assert!(m.scoped() && m.model.rows.len() == 1);
        assert_eq!(m.model.rows[0].pid, Some(own));
        assert!(win.value(SUMMARY).starts_with("1 of 3"));
        assert!(win.tab_stop(ALL_PROCESSES) && !win.tab_stop(FILE) && !win.tab_stop(CHOOSE));
        // The panel says the name of the file and has the way to Files.
        assert!(win.placed(STATUS_FILE).is_none());

        m.selected = m.model.rows[0].key.clone();
        m.choose_same(&win, TABLE);
        assert_eq!(win.selection(USERS), Some(1));
        m.selected = None;
        m.choose_same(&win, USERS);
        assert_eq!(win.selection(TABLE), Some(0));

        // One could not be confirmed and is only in the list of the panel.
        assert!(win.placed(USERS).is_some() && win.placed(CHOSEN).is_none());
        m.inspect(&win, Some(Request::Path("file".into())));
        let mut known = inspection::tests::two_users(false);
        known.report.users.remove(0);
        known.verified.remove(0);
        m.receive_report(&win, Ok(known));
        assert_eq!(win.selection(USERS), Some(0));
        let [_, top, _, height] = win.placed(CHOSEN).unwrap();
        assert_eq!((top, height, win.placed(USERS)), (306, 40, None));
        // Its number is in the table, the heading does not count.
        assert_eq!(win.value(CHOSEN), "Current");
        assert_eq!(win.value(USERS_TITLE), "Selected process");
        m.event(&win, Event::Button(GO_TO_WINDOW))?;
        // The button for all its handles stands under them.
        assert!(m.has_button(&win) && !win.tab_stop(OWNER_PROPERTIES));
        ask(&mut m, "again");
        assert!(m.scoped());

        // The user waits for this: nobody holds the file any more.
        let all = [row(own, started), row(7, 1), row(8, 1)];
        let now = |m: &mut Manager, rows: &[processes::Process]| {
            m.model.update(Sample {
                rows: rows.to_vec(),
                system: Default::default(),
                at: Instant::now(),
                graphics: Default::default(),
            });
            m.render(&win, false);
        };
        now(&mut m, &all[1..]);
        assert!(
            win.value(DETAIL)
                .starts_with("The programs found have closed. F5")
        );
        assert!(win.placed(GLANCE).is_none() && !win.tab_stop(END_USER));
        // The search is the reason now, not the closed programs.
        m.model.set_filter("nothing".into());
        m.render(&win, false);
        assert!(win.value(DETAIL).contains("Search for “nothing”"));
        m.model.set_filter(String::new());
        now(&mut m, &all);
        assert!(!win.value(DETAIL).contains("closed"));

        m.event(&win, Event::Button(ALL_PROCESSES))?;
        assert!(!m.scoped() && win.placed(CHOSEN).is_none() && win.tab_stop(FILE));
        assert!(win.tab_stop(STATUS_FILE) && win.tab_stop(OWNER_PROPERTIES));
        win.resize_hidden(1240, 960)?;
        m.event(&win, Event::Layout)?;
        assert!(!m.scoped(), "the user asked for all of them");
        assert_eq!(m.model.count, 3);
        // The answer holds for this file.
        ask(&mut m, "again");
        assert!(!m.scoped());
        ask(&mut m, "other");
        assert!(m.scoped());
        m.open_section(&win, Section::Services);
        for id in PARTS.into_iter().chain(panel::PARTS) {
            assert!(win.placed(id).is_none(), "{id}");
        }
        m.switch(&win, false);
        assert!(!m.scoped() && win.placed(ALL_PROCESSES).is_none());
        win.resize_hidden(1584, 960)?;
        ask(&mut m, "file");
        assert!(!m.scoped() && win.value(DETAIL).starts_with("Live"));

        // The group of its user has the mark, and the mark chooses that user.
        assert_eq!(m.holders(), [(own, started)]);
        m.render(&win, false);
        let users = m.holders();
        let icons = m.icons.shared();
        let table = |users| {
            rows::Processes::new(
                (&m.model, None, users),
                icons.clone(),
                m.status.clone(),
                1.0,
                &win,
            )
        };
        assert_eq!(table(&users).value(0, 7), "In use");
        assert_eq!(table(&[(own, 1)]).value(0, 7), "");
        m.show_report(&win, None);
        let list = win.child(TABLE);
        let spot = |column: i32| {
            let mut r = RECT {
                top: column,
                ..Default::default()
            };
            let place = std::ptr::from_mut(&mut r) as isize;
            assert_ne!(send(list, LVM_GETSUBITEMRECT, 0, place), 0);
            let mut point = POINT {
                x: r.left + 9,
                y: r.top + 9,
            };
            assert!(unsafe { ClientToScreen(list, &mut point) }.as_bool());
            point
        };
        assert!(!m.owner_pointer(&win, spot(2)) && win.selection(USERS).is_none());
        assert!(m.owner_pointer(&win, spot(7)) && win.selection(USERS) == Some(1));

        // The same window made narrow later.
        win.resize_hidden(1234, 960)?;
        m.event(&win, Event::Layout)?;
        assert!(m.scoped() && win.tab_stop(ALL_PROCESSES));
        Ok(())
    }
}
