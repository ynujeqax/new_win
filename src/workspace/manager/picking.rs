//! Choosing one process of a group. The group stays selected, only the focus
//! goes over its processes until one of them is taken.
use super::*;
use crate::workspace::controls::Selection;

pub(super) struct Picking {
    group: PathBuf,
    /// The process with the focus.
    at: Key,
    /// The group was open before.
    open: bool,
}

impl Manager {
    /// The button of a group: shows its processes and goes to the first one.
    pub(super) fn offer_members(&mut self, win: &Window) {
        let Some(Key::Group(group)) = self.selected.clone() else {
            return;
        };
        let open = match &self.picking {
            Some(p) if p.group == group => p.open,
            _ => self.model.expanded.contains(&group),
        };
        self.expand(win, Some(true));
        let first = self.members(&group).find_map(|(_, row)| row.key.clone());
        self.picking = first.map(|at| Picking { group, at, open });
        // The frame has to be seen after a click as well.
        crate::workspace::window::use_mouse(false);
        self.render(win, false);
        if let Some(at) = self.picked() {
            win.reveal_row(TABLE, at);
        }
    }

    fn members(&self, group: &Path) -> impl Iterator<Item = (usize, &Row)> {
        let head = self.model.index(Some(&Key::Group(group.to_owned())));
        let after = head.map_or(self.model.rows.len(), |n| n + 1);
        let below = self.model.rows.iter().enumerate().skip(after);
        below.take_while(|(_, row)| row.child)
    }

    /// The line with the focus. None once the group is no longer selected and
    /// open, or that process has ended: another one never takes its place.
    pub(super) fn picked(&self) -> Option<usize> {
        let p = self.picking.as_ref()?;
        let chosen = self.selected == Some(Key::Group(p.group.clone()));
        let mut members = self.members(&p.group).filter(|_| chosen);
        members.find_map(|(n, row)| (row.key.as_ref() == Some(&p.at)).then_some(n))
    }

    pub(super) fn choice(&self, selected: Option<usize>) -> Selection {
        let mut choice = self.chosen(TABLE, selected);
        if let Some(at) = self.picked() {
            (choice.focus, choice.mark) = (Some(at), Some(at));
        }
        choice
    }

    pub(super) fn picking_key(&mut self, win: &Window, key: VIRTUAL_KEY) -> bool {
        let Some(at) = self.picked() else {
            return false;
        };
        let Some(p) = &self.picking else {
            return false;
        };
        let all: Vec<usize> = self.members(&p.group).map(|(n, _)| n).collect();
        let n = all.iter().position(|n| *n == at).unwrap_or(0);
        let to = match key {
            VK_UP => all[n.saturating_sub(1)],
            VK_DOWN => *all.get(n + 1).unwrap_or(&at),
            VK_HOME | VK_PRIOR => all[0],
            VK_END | VK_NEXT => all[all.len() - 1],
            VK_RETURN | VK_SPACE => {
                self.selected = self.model.rows[at].key.clone();
                self.picking = None;
                self.render(win, true);
                return true;
            }
            VK_ESCAPE => {
                let open = p.open;
                self.expand(win, Some(open));
                return true;
            }
            _ => return false,
        };
        if let (Some(p), Some(key)) = (&mut self.picking, self.model.rows[to].key.clone()) {
            p.at = key;
        }
        self.render(win, false);
        win.reveal_row(TABLE, to);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::controls::{self, send};
    use new_win::start::settings::Language;
    use windows::Win32::UI::Controls::{LVM_GETNEXTITEM, LVNI_FOCUSED};

    /// Three processes of one program and one of another.
    fn sample(pids: &[u32]) -> Sample {
        let one = |pid: u32| processes::Process {
            pid,
            started: Some(1),
            name: "app.exe".into(),
            image: Some(if pid < 100 { "C:/app.exe" } else { "C:/b.exe" }.into()),
            cpu_ticks: None,
            working_set: Some(1_000_000 - pid as usize),
            handles: None,
            bytes: None,
            efficient: false,
            threads: 1,
        };
        Sample {
            rows: pids.iter().map(|pid| one(*pid)).collect(),
            system: Default::default(),
            at: Instant::now(),
            graphics: Default::default(),
        }
    }

    #[test]
    fn a_group_offers_its_processes_and_only_enter_takes_one() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1584, 960)?;
        let mut m = Manager::new(&mut win)?;
        m.model.sort = 3;
        m.model.update(sample(&[10, 20, 30, 100]));
        m.layout(&win);
        let group = Some(Key::Group("C:/app.exe".into()));
        let focus = || {
            let found = send(
                win.child(TABLE),
                LVM_GETNEXTITEM,
                usize::MAX,
                LVNI_FOCUSED as isize,
            );
            usize::try_from(found).ok()
        };
        let label = || win.value(CHOOSE);
        m.selected = group.clone();
        m.render(&win, true);
        let head = m.model.index(group.as_ref()).unwrap();
        assert_eq!(label(), "Choose process…");

        // The first process gets the focus, the group stays selected.
        m.event(&win, Event::Button(CHOOSE))?;
        assert!(!controls::use_mouse(false), "the frame is seen");
        assert_eq!(
            (win.selection(TABLE), focus()),
            (Some(head), Some(head + 1))
        );
        for (key, at) in [
            (VK_DOWN, 2),
            (VK_DOWN, 3),
            (VK_DOWN, 3),
            (VK_HOME, 1),
            (VK_UP, 1),
            (VK_END, 3),
            (VK_UP, 2),
        ] {
            assert!(m.key(&win, key, TABLE));
            assert_eq!(
                (win.selection(TABLE), focus()),
                (Some(head), Some(head + at))
            );
            assert_eq!(label(), "Choose process…");
        }
        // New numbers keep the focus, and the button starts again.
        m.model.update(sample(&[10, 20, 30, 100]));
        m.render(&win, false);
        assert_eq!(focus(), Some(head + 2));
        m.event(&win, Event::Button(CHOOSE))?;
        assert_eq!(focus(), Some(head + 1));

        // Escape gives the list back as it was.
        assert!(m.key(&win, VK_ESCAPE, TABLE));
        assert!(m.model.expanded.is_empty() && m.selected == group);
        assert_eq!((win.selection(TABLE), focus()), (Some(head), Some(head)));

        // Another process never takes the place of one that has ended.
        m.event(&win, Event::Button(CHOOSE))?;
        m.model.update(sample(&[20, 30, 100]));
        m.render(&win, false);
        assert_eq!(focus(), Some(head));
        assert!(m.selected == group && m.picked().is_none());

        m.event(&win, Event::Button(CHOOSE))?;
        assert!(m.key(&win, VK_DOWN, TABLE) && m.key(&win, VK_SPACE, TABLE));
        assert_eq!(m.selected, Some(Key::Process(30, 1)));
        assert_eq!(
            (win.selection(TABLE), focus()),
            (Some(head + 2), Some(head + 2))
        );
        assert_eq!(label(), "End PID 30…");
        // Closing the group over it leaves the group.
        assert!(m.toggle_group(&win, head));
        assert_eq!(m.selected, group);
        assert_eq!(label(), "Choose process…");
        // A program of one process has no namesakes to tell it from.
        m.selected = Some(Key::Process(100, 1));
        m.render(&win, false);
        assert_eq!(label(), "End task…");
        Ok(())
    }

    #[test]
    fn the_number_of_the_process_always_fits_its_button() -> Result<()> {
        for language in [Language::English, Language::Ukrainian] {
            let mut win = Window::isolated(Surface::Manager)?;
            win.test_language(language);
            let mut m = Manager::new(&mut win)?;
            m.model.update(sample(&[108, 8240, 18160, 104_728]));
            m.model.expanded.insert("C:/b.exe".into());
            m.model.rebuild();
            for width in [1584, 1234, 1000, 800, 640] {
                win.resize_hidden(width, 700)?;
                let mut left = None;
                for pid in [108, 8240, 18160, 104_728] {
                    m.selected = Some(Key::Process(pid, 1));
                    m.layout(&win);
                    m.render(&win, true);
                    let [x, _, w, _] = win.placed(CHOOSE).unwrap();
                    let name = win.value(CHOOSE);
                    assert!(name.contains(&pid.to_string()));
                    assert!(w >= foot::name_width(&win, &name) + 16, "{name} {w}");
                    assert_eq!(*left.get_or_insert(x + w), x + w);
                    for id in [EFFICIENT, FILE] {
                        let end = win.placed(id).map_or(0, |r| r[0] + r[2]);
                        assert!(end + 6 <= x, "{name} at {width}");
                    }
                }
            }
        }
        Ok(())
    }
}
