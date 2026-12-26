//! The processes of the page Details as a tree: each one stands below the process
//! that started it. One whose parent has ended stands at the edge.
use super::*;
use windows::Win32::UI::Controls::LVM_GETITEMRECT;

impl Line {
    pub(super) fn place(&self) -> Option<&Place> {
        match &self.subject {
            Subject::Process(row) => Some(&row.place),
            _ => None,
        }
    }

    /// Whether a search shows this line only for one below it.
    pub(super) fn is_way(&self) -> bool {
        self.place().is_some_and(|place| place.way)
    }
}

impl Page {
    /// Puts the lines, which are in order, below their parents. A search shows
    /// what it finds and the way to it, also where a branch is closed.
    pub(super) fn grow(&mut self, query: &str, model: &Model) {
        let lines = std::mem::take(&mut self.lines);
        let place = |(n, line): (usize, &Line)| match &line.subject {
            Subject::Process(row) => match row.key {
                Some(Key::Process(pid, started)) => Some(((pid, started), n)),
                _ => None,
            },
            _ => None,
        };
        let places: HashMap<_, _> = lines.iter().enumerate().filter_map(place).collect();
        let above: Vec<_> = lines
            .iter()
            .map(|line| places.get(&line.place()?.parent?).copied())
            .collect();
        let searching = !query.is_empty();
        let found: Vec<_> = lines
            .iter()
            .map(|line| !searching || line.found(Details, query, model))
            .collect();
        let mut shown = found.clone();
        for n in (0..lines.len()).filter(|&n| found[n]) {
            let mut next = above[n];
            while let Some(n) = next.filter(|&n| !shown[n]) {
                shown[n] = true;
                next = above[n];
            }
        }
        let mut below = vec![Vec::new(); lines.len()];
        // The last one is the next one.
        let mut next = Vec::new();
        for n in (0..lines.len()).rev().filter(|&n| shown[n]) {
            match above[n] {
                Some(parent) => below[parent].push((n, 0)),
                None => next.push((n, 0)),
            }
        }
        let mut lines: Vec<_> = lines.into_iter().map(Some).collect();
        while let Some((n, depth)) = next.pop() {
            let Some(mut line) = lines[n].take() else {
                continue;
            };
            let open = searching || !self.folded.contains(&line.key);
            if let Subject::Process(row) = &mut line.subject {
                row.place.depth = depth;
                row.place.below = (!below[n].is_empty()).then_some(open);
                row.place.way = !found[n];
            }
            if open {
                next.extend(below[n].iter().map(|&(n, _)| (n, depth + 1)));
            }
            self.lines.push(line);
        }
        self.hidden = lines.into_iter().flatten().collect();
    }
}

impl Manager {
    pub(in super::super) fn as_tree(&self) -> bool {
        self.sections.pages[Details as usize].tree
    }

    pub(in super::super) fn set_tree(&mut self, win: &Window, on: bool) {
        let page = &mut self.sections.pages[Details as usize];
        page.tree = on;
        page.folded.clear();
        page.narrow(Details, &self.model);
        let row = page.index();
        self.layout(win);
        self.render_details(win);
        if let Some(row) = row {
            win.reveal_row(Details.list(), row);
        }
    }

    /// Chooses a process on this page, also one in a closed branch. False when
    /// the last reading does not have it.
    pub(in super::super) fn show_detail(&mut self, win: &Window, process: (u32, u64)) -> bool {
        let page = &mut self.sections.pages[Details as usize];
        let known = |line: &Line| match &line.subject {
            Subject::Process(row) => match row.key {
                Some(Key::Process(pid, started)) => {
                    Some(((pid, started), (line.key.clone(), row.place.parent)))
                }
                _ => None,
            },
            _ => None,
        };
        let all = page.lines.iter().chain(&page.hidden);
        let all: HashMap<_, _> = all.filter_map(known).collect();
        let Some((key, parent)) = all.get(&process) else {
            return false;
        };
        let mut next = parent.as_ref();
        while let Some((above, parent)) = next.and_then(|process| all.get(process)) {
            page.folded.remove(above);
            next = parent.as_ref();
        }
        page.narrow(Details, &self.model);
        self.choose_line(win, Details, key.clone());
        win.focus(Details.list());
        true
    }

    /// Right opens a process and then goes to the first one below it, left
    /// closes it and then goes to its parent.
    pub(super) fn tree_key(&mut self, win: &Window, right: bool) -> bool {
        let page = &self.sections.pages[Details as usize];
        let depth = |n: usize| Some(page.lines.get(n)?.place()?.depth);
        let Some(row) = win.selection(Details.list()).filter(|_| page.tree) else {
            return false;
        };
        let Some(place) = page.lines.get(row).and_then(Line::place) else {
            return false;
        };
        let to = match (right, place.below) {
            (true, Some(false)) | (false, Some(true)) if page.query.trim().is_empty() => {
                return self.fold(win, Details, row, Some(right));
            }
            (true, Some(true)) => Some(row + 1),
            (true, _) => None,
            (false, _) => (0..row).rev().find(|&n| depth(n) < Some(place.depth)),
        };
        if let Some(line) = to.and_then(|n| page.lines.get(n)) {
            let key = line.key.clone();
            self.choose_line(win, Details, key);
        }
        true
    }

    /// The arrow before a process. It stands where its row begins, also when the
    /// table is scrolled to the side.
    pub(in super::super) fn tree_pointer(&mut self, win: &Window, msg: &MSG) -> bool {
        let list = win.child(Details.list());
        if !self.as_tree() || msg.hwnd != list {
            return false;
        }
        let Some(row) = win.row_at(Details.list(), msg.pt) else {
            return false;
        };
        let lines = &self.sections.pages[Details as usize].lines;
        let place = lines.get(row).and_then(Line::place);
        let Some(depth) = place.filter(|p| p.below.is_some()).map(|p| p.depth) else {
            return false;
        };
        let mut r = RECT::default();
        controls::send(list, LVM_GETITEMRECT, row, &raw mut r as isize);
        let x = i32::from(msg.lParam.0 as i16) - r.left - win.px(controls::indent(Some(depth)));
        (win.px(10)..win.px(36)).contains(&x) && self.fold(win, Details, row, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Controls::{LVITEMW, LVM_GETITEMTEXTW};

    #[test]
    fn processes_stand_below_their_parents_and_a_search_shows_the_way() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 800)?;
        m.open_section(&win, Details);
        // Far away from the numbers of real processes.
        const FIRST: u32 = 4_000_000_000;
        let detail = |n: u32, name: &str, parent: Option<u32>| Detail {
            services: Vec::new(),
            process: processes::Process {
                pid: FIRST + n,
                started: Some(u64::from(n)),
                name: name.into(),
                cpu_ticks: Some(0),
                working_set: Some(1),
                handles: None,
                bytes: None,
                efficient: false,
                threads: 1,
                image: None,
            },
            parent: parent.map(|n| (FIRST + n, u64::from(n))),
            user: None,
            priority: None,
            architecture: None,
        };
        let read = |m: &mut Manager| {
            let rows = vec![
                detail(5, "delta.exe", Some(3)),
                detail(4, "beta.exe", Some(1)),
                detail(3, "gamma.exe", Some(1)),
                detail(2, "alpha.exe", Some(9)),
                detail(1, "shell.exe", None),
            ];
            let data = Data::Details(rows, Default::default(), Instant::now());
            m.section_read(&win, Details, Ok(data));
        };
        let shown = |m: &Manager| -> Vec<(String, usize)> {
            let lines = m.sections.pages[Details as usize].lines.iter();
            let line = |l: &Line| {
                (
                    l.cells[0].shown().replace(".exe", ""),
                    l.place().unwrap().depth,
                )
            };
            lines.map(line).collect()
        };
        let is = |m: &Manager, expected: &[(&str, usize)]| {
            let expected: Vec<_> = expected.iter().map(|l| (l.0.to_owned(), l.1)).collect();
            assert_eq!(shown(m), expected);
        };
        read(&mut m);
        m.section_column(&win, Details, 0);
        assert_eq!(shown(&m).len(), 5);
        m.set_tree(&win, true);
        // The one with an unknown parent stands at the edge.
        let whole = [
            ("alpha", 0),
            ("shell", 0),
            ("beta", 1),
            ("gamma", 1),
            ("delta", 2),
        ];
        is(&m, &whole);
        // A reader is told what the drawing shows.
        let list = win.child(Details.list());
        let told = |row: usize| {
            let mut text = [0u16; 64];
            let mut item = LVITEMW {
                pszText: windows::core::PWSTR(text.as_mut_ptr()),
                cchTextMax: text.len() as i32,
                ..Default::default()
            };
            controls::send(list, LVM_GETITEMTEXTW, row, &raw mut item as isize);
            String::from_utf16_lossy(&text)
                .trim_end_matches('\0')
                .to_owned()
        };
        assert_eq!(told(1), "shell.exe, level 1, expanded");
        assert_eq!(told(4), "delta.exe, level 3");

        // The arrows of the keyboard fold it and go up and down.
        let plain = Modifiers::default();
        let id = Details.list();
        m.choose_line(&win, Details, format!("{}\nSome(3)", FIRST + 3));
        let chosen = |m: &Manager| m.chosen_process().and_then(|row| row.pid).unwrap() - FIRST;
        let press = |m: &mut Manager, key| assert!(m.section_key(&win, Details, key, id, plain));
        press(&mut m, VK_LEFT);
        is(&m, &whole[..4]);
        assert_eq!(told(3), "gamma.exe, level 2, collapsed");
        // A reading leaves it closed, and all processes are counted.
        read(&mut m);
        is(&m, &whole[..4]);
        assert_eq!(m.sections.pages[Details as usize].count, "5 processes");
        press(&mut m, VK_LEFT);
        assert_eq!(chosen(&m), 1);
        press(&mut m, VK_RIGHT);
        assert_eq!(chosen(&m), 4);
        // One that is asked for opens the branches above it.
        assert!(!m.show_detail(&win, (FIRST + 5, 4)), "another process");
        assert!(m.show_detail(&win, (FIRST + 5, 5)));
        is(&m, &whole);
        assert_eq!(chosen(&m), 5);
        press(&mut m, VK_LEFT);
        press(&mut m, VK_LEFT);
        is(&m, &whole[..4]);

        // A search looks into a closed branch, and only its hits are counted.
        win.text(SEARCH, "delta");
        m.section_query(&win, Details);
        is(&m, &[("shell", 0), ("gamma", 1), ("delta", 2)]);
        let page = &m.sections.pages[Details as usize];
        assert_eq!(page.count, "1 of 5 processes");
        let ways: Vec<_> = page.lines.iter().map(Line::is_way).collect();
        assert_eq!(ways, [true, true, false]);
        m.page(Details).selected = None;
        m.render_details(&win);
        assert!(m.section_key(&win, Details, VK_RETURN, SEARCH, plain));
        assert_eq!(chosen(&m), 5);
        win.text(SEARCH, "");
        m.section_query(&win, Details);
        is(&m, &whole[..4]);
        m.set_tree(&win, false);
        assert_eq!(shown(&m)[0].0, "alpha");
        assert_eq!(told(0), "alpha.exe");
        Ok(())
    }
}
