//! Preserve the unfiltered view without keeping a second process snapshot.
use super::{sections::Section, *};
use crate::workspace::process_model::{query_pid, query_port};
use new_win::native::{
    connections::{self, Ports},
    details,
};
use std::collections::HashSet;

pub(super) struct Position {
    top: usize,
    anchor: Option<Key>,
    selected: Option<Key>,
    expanded: HashSet<PathBuf>,
    sort: usize,
    descending: bool,
}

impl Manager {
    pub(super) fn filter_changed(&mut self, win: &Window) {
        if let Some(section) = self.sections.shown {
            return self.section_query(win, section);
        }
        let filter = win.value(SEARCH);
        if filter == self.model.filter {
            return;
        }
        self.first_click = None;
        self.picking = None;
        let toggle_clear = filter.is_empty() != self.model.filter.is_empty();
        let mut restore = None;
        if filter.trim().is_empty() {
            if let Some(saved) = self.before_search.take() {
                self.model.expanded = saved.expanded;
                self.model.sort = saved.sort;
                self.model.descending = saved.descending;
                self.selected = saved.selected;
                restore = Some((saved.anchor, saved.top));
            }
        } else if self.before_search.is_none() {
            let top = win.first_row(TABLE);
            self.before_search = Some(Position {
                top,
                anchor: self.model.rows.get(top).and_then(|r| r.key.clone()),
                selected: self.selected.clone(),
                expanded: self.model.expanded.clone(),
                sort: self.model.sort,
                descending: self.model.descending,
            });
        }
        if let Some(exact) = self.model.set_filter(filter) {
            self.selected = Some(exact);
        }
        self.keep_several(TABLE);
        if self.model.index(self.selected.as_ref()).is_none() {
            self.selected = None;
        }
        if toggle_clear {
            self.layout(win);
        }
        self.render(win, restore.is_none());
        if let Some((anchor, top)) = restore
            && !self.model.rows.is_empty()
        {
            let index = self.model.index(anchor.as_ref()).unwrap_or(top);
            win.restore_first_row(TABLE, index.min(self.model.rows.len() - 1));
        }
        self.ask_clues(false);
    }

    /// What somebody searches for on a page that also looks at commands and ports.
    fn asked(&self) -> Option<&str> {
        let page = matches!(self.sections.shown, None | Some(Section::Details));
        Some(self.query().trim()).filter(|query| page && !query.is_empty())
    }

    /// Reads the commands and ports that the search needs. Ports come and go, so
    /// they are read again with every new list of processes.
    pub(super) fn ask_clues(&mut self, again: bool) {
        let Some(query) = self.asked() else {
            self.model.clues = Default::default();
            return;
        };
        let ports = query.split_whitespace().any(|w| query_port(w).is_some())
            && (again || self.model.clues.ports.is_none());
        let commands = match query_pid(query) {
            Some(_) => Vec::new(),
            None => self.model.unread_commands(),
        };
        if self.asking || scene::on() || !ports && commands.is_empty() {
            return;
        }
        self.asking = self.jobs.submit(move || {
            let mut commands = details::commands(commands);
            for (_, text) in &mut commands {
                *text = text.to_lowercase();
            }
            // Without an answer of Windows no port is found until the next list.
            let ports = ports.then(|| connections::ports().unwrap_or_default());
            Reply::Clues(commands, ports)
        });
    }

    pub(super) fn clues_read(
        &mut self,
        win: &Window,
        commands: Vec<((u32, u64), String)>,
        ports: Option<Ports>,
    ) {
        self.asking = false;
        if self.asked().is_none() {
            return;
        }
        let clues = &mut self.model.clues;
        let other = !commands.is_empty() || ports.is_some() && clues.ports != ports;
        clues.commands.extend(commands);
        clues.ports = ports.or_else(|| clues.ports.take());
        if other && self.sections.shown.is_some() {
            self.narrow_details(win);
        } else if other && !self.holding {
            self.model.steady = self.pointing(TABLE);
            self.model.rebuild();
            self.render(win, false);
        }
        // Meanwhile the search can need more.
        self.ask_clues(false);
    }

    pub(super) fn focus_matches(&mut self, win: &Window) {
        if self.before_search.is_some()
            && self.selected.is_none()
            && win.selection(TABLE).is_none()
            && let Some(first) = self.model.rows.first()
        {
            // Select an unverified result only in this sample. A refresh
            // restores by key, never by PID or the previous row number.
            self.selected = first.key.clone();
            self.render_at(win, Some(0), true);
        }
        win.focus(TABLE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(start: u64) -> Sample {
        let rows = (1..=60)
            .map(|pid| processes::Process {
                pid,
                started: Some(if pid == 43 { start } else { 1 }),
                name: format!("item-{pid:02}.exe"),
                image: Some(format!("C:/item-{pid:02}.exe").into()),
                cpu_ticks: None,
                working_set: None,
                handles: None,
                bytes: None,
                efficient: false,
                threads: 1,
            })
            .collect();
        Sample {
            rows,
            system: Default::default(),
            at: Instant::now(),
            graphics: Default::default(),
        }
    }

    #[test]
    fn clear_search_is_a_separate_tab_stop_only_with_a_visible_query() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(640, 420)?;
        m.layout(&win);
        let empty = win.placed(SEARCH).unwrap();
        assert!(!win.tab_stop(CLEAR_SEARCH));
        win.text(SEARCH, "nothing");
        m.event(&win, Event::Change(SEARCH))?;
        assert!(win.tab_stop(CLEAR_SEARCH));
        for width in [640, 819, 820, 1000, 1054, 1293, 1584] {
            win.resize_hidden(width, 520)?;
            m.layout(&win);
            let [left, top, w, h] = win.placed(SEARCH).unwrap();
            let [x, y, button_w, button_h] = win.placed(CLEAR_SEARCH).unwrap();
            assert!(button_w >= 26 && button_h >= 26);
            assert_eq!(left + w + 1, x);
            assert_eq!(2 * y + button_h, 2 * top + h);
            assert!(x + button_w < width - 132);
            if width == 1584 {
                // Keep the original center inside the search field.
                assert_eq!(2 * x + button_w, 2 * (512 + 506 - 17));
            }
            assert!(win.tab_stop(CLEAR_SEARCH));
            assert_eq!(view::section_target(&win, CLEAR_SEARCH, false), FIND);
            assert_eq!(view::section_target(&win, FIND, true), SEARCH);
        }
        win.resize_hidden(640, 420)?;
        m.file_page = true;
        m.layout(&win);
        assert!(!win.tab_stop(CLEAR_SEARCH));
        m.file_page = false;
        m.layout(&win);
        m.event(&win, Event::Button(CLEAR_SEARCH))?;
        m.event(&win, Event::Change(SEARCH))?;
        assert!(m.before_search.is_none() && win.value(SEARCH).is_empty());
        assert_eq!(win.placed(SEARCH), Some(empty));
        assert!(!win.tab_stop(CLEAR_SEARCH));
        Ok(())
    }

    #[test]
    fn a_port_finds_its_process_on_both_pages_and_is_forgotten_afterwards() -> Result<()> {
        use new_win::native::details;
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        let own = std::process::id();
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 800)?;
        let answered = |m: &mut Manager| {
            while m.asking {
                let reply = m.jobs.inbox.recv_timeout(Duration::from_secs(10));
                m.receive(&win, reply.unwrap());
            }
        };
        let (rows, system) = processes::read(|pid| pid == own)?;
        m.model.update(Sample {
            rows,
            system,
            at: Instant::now(),
            graphics: Default::default(),
        });
        let search = |m: &mut Manager, text: &str| {
            win.text(SEARCH, text);
            m.event(&win, Event::Change(SEARCH))
        };
        search(&mut m, &format!(":{port} new_win"))?;
        assert!(m.asking);
        answered(&mut m);
        assert_eq!(m.model.rows.len(), 1);
        assert_eq!(m.model.rows[0].pid, Some(own));
        assert_eq!(m.model.clues.commands.len(), 1);
        search(&mut m, "")?;
        assert!(m.model.clues.commands.is_empty() && m.model.clues.ports.is_none());

        m.open_section(&win, Section::Details);
        let (rows, system) = details::list()?;
        let other = rows
            .iter()
            .find(|d| d.process.pid != own && d.process.started.is_some());
        let own_row = rows.iter().find(|d| d.process.pid == own).unwrap();
        let keys = [&own_row.process, &other.unwrap().process]
            .map(|p| format!("{}\n{:?}", p.pid, p.started));
        let data = sections::Data::Details(rows, system, Instant::now());
        m.section_read(&win, Section::Details, Ok(data));
        search(&mut m, &format!(":{port}"))?;
        answered(&mut m);
        let shown = keys.map(|key| {
            m.choose_line(&win, Section::Details, key);
            m.chosen_process().is_some()
        });
        assert_eq!(shown, [true, false]);
        Ok(())
    }

    #[test]
    fn enter_selects_an_unconfirmed_match_for_one_sample_only() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.layout(&win);
        let partial = |threads| {
            let mut sample = data(1);
            let row = sample.rows.iter_mut().find(|p| p.pid == 43).unwrap();
            row.started = None;
            row.image = None;
            row.threads = threads;
            sample
        };
        m.model.update(partial(1));
        win.text(SEARCH, "43");
        m.event(&win, Event::Change(SEARCH))?;
        assert_eq!(m.model.rows.len(), 1);
        assert!(m.key(&win, VK_RETURN, SEARCH));
        assert_eq!(win.selection(TABLE), Some(0));
        assert!(m.properties.is_none());
        assert!(m.key(&win, VK_RETURN, TABLE));
        let page = m.properties.as_ref().unwrap();
        assert_eq!(page.row.pid, Some(43));
        assert!(page.row.key.is_none() && !page.can_reveal());
        // The way back asks for the real processes, unless a reading is under way.
        m.reading = true;
        assert!(m.key(&win, VK_ESCAPE, PROPERTY_TEXT));
        assert_eq!(win.selection(TABLE), Some(0));

        m.jobs.out.send(Reply::Processes(Ok(partial(2)))).unwrap();
        m.event(&win, Event::Ready)?;
        assert_eq!(m.model.rows[0].threads, 2);
        assert!(m.selected.is_none() && win.selection(TABLE).is_none());
        assert!(m.key(&win, VK_RETURN, TABLE));
        assert!(m.properties.is_none());
        Ok(())
    }

    #[test]
    fn an_unfinished_composition_never_filters_or_ends_the_search() -> Result<()> {
        use crate::workspace::controls::{composing, send};
        use windows::Win32::UI::WindowsAndMessaging::{
            WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION,
        };
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1000, 520)?;
        let mut m = Manager::new(&mut win)?;
        m.layout(&win);
        m.model.update(data(1));
        m.render(&win, true);
        let given = |win: &Window, m: &mut Manager| -> Result<()> {
            for event in win.take_events() {
                win.deliver(m, event)?;
            }
            Ok(())
        };
        win.take_events();
        let edit = win.child(SEARCH);
        send(edit, WM_IME_STARTCOMPOSITION, 0, 0);
        win.text(SEARCH, "item-1");
        given(&win, &mut m)?;
        assert!(composing(SEARCH) && m.model.filter.is_empty());
        win.text(SEARCH, "item-17");
        send(edit, WM_IME_ENDCOMPOSITION, 0, 0);
        given(&win, &mut m)?;
        assert_eq!(m.model.filter, "item-17");
        assert_eq!(m.selected, None);
        assert!(m.key(&win, VK_DOWN, SEARCH));
        assert_eq!(m.selected, Some(Key::Process(17, 1)));
        Ok(())
    }

    #[test]
    fn clear_restores_view_and_rejects_reused_pid() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1000, 520)?;
        let mut m = Manager::new(&mut win)?;
        m.layout(&win);
        m.model.update(data(1));
        m.selected = Some(Key::Process(43, 1));
        m.render(&win, true);
        let top = win.first_row(TABLE);
        assert!(top > 0);
        win.text(SEARCH, " 13 ");
        m.event(&win, Event::Change(SEARCH))?;
        assert_eq!(m.selected, Some(Key::Process(13, 1)));
        assert_eq!(win.selection(TABLE), Some(0));
        assert!(
            win.value(SUMMARY)
                .starts_with("1 app  /  1 of 60 processes")
        );
        m.event(&win, Event::Column(TABLE, 1))?;
        win.text(SEARCH, "no match");
        m.event(&win, Event::Change(SEARCH))?;
        assert!(m.selected.is_none() && win.selection(TABLE).is_none());
        assert!(m.key(&win, VK_ESCAPE, SEARCH));
        m.event(&win, Event::Change(SEARCH))?;
        assert_eq!(m.model.sort, 2);
        assert_eq!(m.selected, Some(Key::Process(43, 1)));
        assert_eq!(win.first_row(TABLE), top);
        assert!(m.model.expanded.is_empty() && m.before_search.is_none());
        win.text(SEARCH, "ITEM-17");
        m.event(&win, Event::Change(SEARCH))?;
        assert!(m.key(&win, VK_DOWN, SEARCH));
        assert_eq!(m.selected, Some(Key::Process(17, 1)));
        m.model.update(data(2));
        win.text(SEARCH, "");
        m.event(&win, Event::Change(SEARCH))?;
        assert!(m.selected.is_none() && win.selection(TABLE).is_none());
        assert!(m.key(&win, VK_ESCAPE, SEARCH));
        Ok(())
    }
}
