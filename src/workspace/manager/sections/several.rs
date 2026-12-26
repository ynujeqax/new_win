//! Several processes at once, chosen with Ctrl or Shift as files are. They can
//! only be ended together, after one question about all of them.
use super::*;
use crate::{
    message::process::{Kind, Member, Question},
    popup::Picture,
    workspace::{
        controls::Selection,
        manager::ending::{self, processes_noun},
        window::Menu,
    },
};

const END: u16 = 1;
pub(in super::super) const DETAILS: u16 = LIST + Details as u16;

/// What is chosen in a table, by the processes themselves: every reading can
/// give the rows other places.
#[derive(Default)]
pub(in super::super) struct Several {
    table: u16,
    keys: Vec<Key>,
    focus: Option<Key>,
    /// Where Shift begins.
    mark: Option<Key>,
}

impl Manager {
    /// The shown table, when it lets somebody choose more than one process.
    fn open_table(&self) -> Option<u16> {
        match self.sections.shown {
            _ if self.properties.is_some() => None,
            None => (!self.scoped()).then_some(TABLE),
            Some(section) => (section == Details).then_some(DETAILS),
        }
    }

    fn processes_of(&self, table: u16) -> Vec<Option<&Row>> {
        if table == TABLE {
            return self.model.rows.iter().map(Some).collect();
        }
        fn row(line: &Line) -> Option<&Row> {
            match &line.subject {
                Subject::Process(row) => Some(row),
                _ => None,
            }
        }
        let lines = &self.sections.pages[Details as usize].lines;
        lines.iter().map(row).collect()
    }

    /// The rows to select, where `one` is the only chosen one. A choice that
    /// was made in another way since then counts alone.
    pub(in super::super) fn chosen(&self, table: u16, one: Option<usize>) -> Selection {
        let own = &self.several;
        let alone = Selection::single(one);
        if own.table != table || self.open_table() != Some(table) {
            return alone;
        }
        let rows = self.processes_of(table);
        let key = |n: &usize| rows[*n].and_then(|row| row.key.as_ref());
        let known = |n: &usize| key(n).is_some_and(|key| own.keys.contains(key));
        let place = |of: &Option<Key>| {
            let of = of.as_ref()?;
            (0..rows.len()).find(|n| key(n) == Some(of))
        };
        let all: Vec<usize> = (0..rows.len()).filter(known).collect();
        match (all.len(), one) {
            (0 | 2.., None) | (1, Some(_)) if one.is_none_or(|n| all == [n]) => Selection {
                rows: all,
                focus: place(&own.focus),
                mark: place(&own.mark),
            },
            _ => alone,
        }
    }

    /// The chosen processes, when that is more than one row. A group brings all
    /// of its processes.
    pub(in super::super) fn several(&self) -> Vec<Member> {
        let Some(table) = self.open_table().filter(|_| self.several.keys.len() > 1) else {
            return Vec::new();
        };
        let one = match table {
            TABLE => self.model.index(self.selected.as_ref()),
            _ => self.sections.pages[Details as usize].index(),
        };
        let chosen = self.chosen(table, one).rows;
        if chosen.len() < 2 {
            return Vec::new();
        }
        let rows = self.processes_of(table);
        let mut all: Vec<Member> = Vec::new();
        for row in chosen.into_iter().filter_map(|n| rows[n]) {
            // An open group stands above its own processes.
            for member in self.members_of(row) {
                if !all.contains(&member) {
                    all.push(member);
                }
            }
        }
        all
    }

    /// After a choice of the mouse or the keyboard. False when Windows does not
    /// tell enough about one of the rows to end it.
    pub(in super::super) fn choose_several(&mut self, win: &Window, table: u16) -> bool {
        let now = Selection::read(win.child(table));
        let rows = self.processes_of(table);
        let key = |n: &usize| rows.get(*n).copied().flatten()?.key.clone();
        let keys: Vec<Key> = now.rows.iter().filter_map(key).collect();
        let whole = now.rows.len() < 2 || keys.len() == now.rows.len();
        let (focus, mark) = (now.focus.as_ref(), now.mark.as_ref());
        self.several = Several {
            table,
            keys,
            focus: focus.and_then(key),
            mark: mark.and_then(key),
        };
        whole
    }

    /// For new rows. What has ended or is out of sight is no longer chosen, and
    /// the last one that is left is chosen as usual.
    pub(in super::super) fn keep_several(&mut self, table: u16) {
        let page = &self.sections.pages[Details as usize];
        let one = match table {
            TABLE => self.selected.is_some(),
            _ => page.selected.is_some(),
        };
        if self.several.table != table || self.several.keys.len() < 2 {
            return;
        }
        if one {
            // Something else was chosen since then.
            return self.several = Several::default();
        }
        let rows = self.processes_of(table);
        let known = |key: &Key| {
            (0..rows.len()).find(|n| rows[*n].is_some_and(|r| r.key.as_ref() == Some(key)))
        };
        let mut keys = self.several.keys.clone();
        keys.retain(|key| known(key).is_some());
        if let [last] = keys.as_slice() {
            if table == TABLE {
                self.selected = Some(last.clone());
            } else {
                let line = known(last).map(|n| page.lines[n].key.clone());
                self.page(Details).selected = line;
            }
        }
        self.several.keys = keys;
    }

    /// Only a number, so that the button does not grow with the choice.
    pub(in super::super) fn end_all_name(win: &Window, n: usize) -> String {
        format!("{} {n}…", win.tr("End all", "Завершити всі"))
    }

    /// Without a point the menu belongs to the button above the table.
    pub(in super::super) fn several_menu(
        &mut self,
        win: &Window,
        table: u16,
        at: Option<POINT>,
    ) -> Result<()> {
        let members = self.several();
        let (n, names) = (members.len(), names(&members));
        let mut menu = Menu::default();
        let all = format!("{n} {}", processes_noun(win, n));
        let picture = Picture::Glyph(rows::PROGRAM.0, rows::PROGRAM.1);
        menu.head(&all, names, picture);
        let label = format!("{} {all}…", win.tr("End", "Завершити"));
        menu.action(END, &label).mark("\u{e71a}").danger();
        win.focus(table);
        let choice = match at {
            Some(at) => menu.at(win, at)?,
            None => menu.show(win, MORE)?,
        };
        if choice == END {
            self.end_several(win);
        }
        Ok(())
    }

    pub(in super::super) fn end_several(&mut self, win: &Window) {
        let members = self.several();
        let n = members.len();
        let count = format!("{n} {}", processes_noun(win, n));
        let own = members.iter().any(|m| m.pid == std::process::id());
        let about = if own {
            win.tr(
                "Windows will force all of them and this window to close.",
                "Windows примусово закриє їх усі та це вікно.",
            )
        } else {
            win.tr(
                "Windows will force all of them to close.",
                "Windows примусово закриє їх усі.",
            )
        };
        let question = Question {
            title: format!("{} {count}?", win.tr("End", "Завершити")),
            about: about.into(),
            image: None,
            name: &names(&members),
            window: String::new(),
            side: count,
            members: &members,
            // They have little in common, so all of them are named at once.
            open: true,
            warning: ending::loss(win),
            kind: Kind::Danger,
            action: win.tr("End task", "Завершити"),
            refuse: None,
        };
        if ending::asked(win, &question) {
            self.end_members(win, &members);
        }
    }
}

/// For the line at the foot.
pub(in super::super) fn count(win: &Window, n: usize) -> String {
    match win.uk() {
        true => format!("Вибрано {n}"),
        false => format!("{n} selected"),
    }
}

/// Every program once.
fn names(members: &[Member]) -> String {
    let mut names: Vec<&str> = Vec::new();
    for member in members {
        if !names.contains(&member.name.as_str()) {
            names.push(&member.name);
        }
    }
    names.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        message::tests::{agree, unseen},
        test_input::Keys,
        workspace::controls::send,
    };

    /// Every process has its own file, and the first one needs the most memory.
    fn sample(all: &[&Member]) -> Sample {
        let one = |(n, member): (usize, &&Member)| processes::Process {
            pid: member.pid,
            started: Some(member.started),
            name: format!("{}.exe", member.pid),
            image: Some(format!("C:/{}.exe", member.pid).into()),
            cpu_ticks: None,
            working_set: Some((100 - n) << 20),
            handles: None,
            bytes: None,
            efficient: false,
            threads: 1,
        };
        Sample {
            rows: all.iter().enumerate().map(one).collect(),
            system: Default::default(),
            at: Instant::now(),
            graphics: Default::default(),
        }
    }

    fn details(all: &[&Member]) -> Data {
        let rows = sample(all).rows.into_iter().map(|process| Detail {
            process,
            services: Vec::new(),
            parent: None,
            user: None,
            priority: None,
            architecture: None,
        });
        Data::Details(rows.collect(), Default::default(), Instant::now())
    }

    fn several_processes_end_together() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        (m.reading, m.model.sort, m.model.descending) = (true, 3, true);
        m.layout(&win);
        win.unhide();
        let mut started: Vec<_> = (0..5).map(|_| ending::tests::child()).collect();
        let all: Vec<Member> = started.iter().map(|child| child.1.clone()).collect();
        let [a, b, c, d, e] = &all[..] else {
            unreachable!()
        };
        // As the message loop does it: the list first, then what it reports.
        let press = |m: &mut Manager, table: u16, held: Option<VIRTUAL_KEY>, key: VIRTUAL_KEY| {
            let _keys = Keys::with(held).unwrap();
            send(win.child(table), WM_KEYDOWN, key.0.into(), 1);
            for event in win.take_events() {
                if matches!(event, Event::Selection(id) if id == table) {
                    m.event(&win, event).unwrap();
                }
            }
        };
        let state = |table: u16| {
            let now = Selection::read(win.child(table));
            (now.rows, now.focus)
        };
        let (shift, ctrl) = (Some(VK_SHIFT), Some(VK_CONTROL));

        m.model.update(sample(&[a, b, c]));
        m.selected = m.model.rows[0].key.clone();
        m.render(&win, true);
        win.take_events();
        press(&mut m, TABLE, shift, VK_DOWN);
        assert_eq!(state(TABLE), (vec![0, 1], Some(1)));
        assert_eq!(win.value(CHOOSE), "End all 2…");
        assert!(win.switched_off(EFFICIENT) && !win.switched_off(CHOOSE));
        // The focus goes on alone, and a new order moves the rows, not the
        // choice. The program reports nothing of that to itself.
        press(&mut m, TABLE, ctrl, VK_DOWN);
        m.model.update(sample(&[c, b, a]));
        m.keep_several(TABLE);
        m.render(&win, false);
        assert_eq!(state(TABLE), (vec![1, 2], Some(0)));
        let told = |e: &Event| matches!(e, Event::Selection(TABLE));
        assert!(!win.take_events().iter().any(told));
        // Nobody can choose all of them by accident.
        let held = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        assert!(m.key_with_modifiers(&win, VK_A, TABLE, held));
        // The last one that is left is chosen as usual.
        m.model.update(sample(&[c, b]));
        m.keep_several(TABLE);
        m.render(&win, false);
        assert!(m.selected == Some(Key::Process(b.pid, b.started)));
        assert_eq!((state(TABLE).0, m.several().len()), (vec![1], 0));
        press(&mut m, TABLE, ctrl, VK_SPACE);
        assert_eq!(
            m.several(),
            [
                m.members_of(&m.model.rows[0]),
                m.members_of(&m.model.rows[1])
            ]
            .concat()
        );
        let asked = agree(|| assert!(m.key(&win, VK_DELETE, TABLE)));
        assert_eq!(asked, ["End 2 processes?"]);

        // The same in Details. Without a yes nothing ends.
        m.open_section(&win, Details);
        m.section_read(&win, Details, Ok(details(&[a, d, e])));
        win.take_events();
        press(&mut m, DETAILS, None, VK_END);
        press(&mut m, DETAILS, shift, VK_HOME);
        press(&mut m, DETAILS, ctrl, VK_SPACE);
        let chosen = m.several();
        assert_eq!(chosen.len(), 2);
        m.section_read(&win, Details, Ok(details(&[e, d, a])));
        assert_eq!(m.several().len(), 2);
        assert!(m.key(&win, VK_DELETE, DETAILS));
        let ended = |n: usize, started: &mut Vec<(std::process::Child, Member)>| {
            started[n].0.try_wait().unwrap().is_some()
        };
        assert!((0..5).all(|n| ended(n, &mut started) == [1, 2].contains(&n)));
        let asked = agree(|| assert!(m.key(&win, VK_DELETE, DETAILS)));
        assert_eq!(asked, ["End 2 processes?"]);
        for (n, member) in all.iter().enumerate() {
            let gone = [1, 2].contains(&n) || chosen.iter().any(|m| m.pid == member.pid);
            if gone {
                started[n].0.wait()?;
            }
            assert_eq!(ended(n, &mut started), gone);
        }
        Ok(())
    }

    #[test]
    fn several_processes_end_after_one_question() {
        let work = || several_processes_end_together().unwrap();
        std::thread::spawn(move || unseen(work)).join().unwrap();
    }
}
