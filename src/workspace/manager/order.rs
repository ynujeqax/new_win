//! Another order of a table without a mouse. The same menu opens by the right
//! button over the names of the columns.
use super::{sections::launch, *};
use crate::workspace::{controls, window::Menu};
use windows::Win32::UI::Controls::LVM_GETCOLUMNWIDTH;

/// The names of the columns on the screen.
fn header(win: &Window, list: u16) -> Option<RECT> {
    let mut r = RECT::default();
    let header = controls::header(win.child(list));
    unsafe { GetWindowRect(header, &mut r) }.ok().map(|_| r)
}

fn within(win: &Window, list: u16, p: POINT) -> bool {
    header(win, list)
        .is_some_and(|r| (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y))
}

impl Manager {
    /// The table of the open page, when its order can be changed. A page with two
    /// has the one under the point or, without a point, the one with the focus.
    fn sortable(&self, win: &Window, point: Option<POINT>) -> Option<u16> {
        let list = match self.sections.shown {
            // The volumes beside it stand by their letters.
            Some(Section::Storage) => activity::LIST,
            Some(section) if section.fixed() || section.columns().0.is_empty() => return None,
            Some(section) => section.list(),
            None => TABLE,
        };
        let other = (self.sections.shown == Some(Section::Startup)).then_some(launch::LIST);
        let other = other.filter(|&id| match point {
            Some(p) => within(win, id, p),
            None => win.focused() == id,
        });
        let list = other.unwrap_or(list);
        win.tab_stop(list).then_some(list)
    }

    pub(super) fn over_header(&self, win: &Window, p: POINT) -> bool {
        self.sortable(win, Some(p))
            .is_some_and(|list| within(win, list, p))
    }

    /// Every visible column from left to right as the table numbers it, and
    /// whether it has the order now.
    fn orders(&self, win: &Window, list: u16) -> Vec<(usize, String, bool)> {
        let (columns, sort, descending) = match self.sections.shown {
            Some(_) if list == activity::LIST => {
                let (sort, descending) = self.activity_order();
                let columns = activity::COLUMNS.into_iter().enumerate();
                (columns.collect::<Vec<_>>(), Some(sort), descending)
            }
            Some(_) if list == launch::LIST => {
                let (sort, descending) = self.launch_order();
                let columns = launch::COLUMNS.into_iter().enumerate();
                (columns.collect(), Some(sort), descending)
            }
            Some(section) => {
                let names = section.columns().0;
                let (sort, descending) = self.sorted(section);
                let shown = self.shown_columns(section);
                let sort = shown.iter().position(|&n| n == sort);
                let columns = shown.into_iter().map(|n| names[n]).enumerate();
                (columns.collect(), sort, descending)
            }
            None => {
                let columns = view::ORDER.map(|n| (n as usize, view::COLUMNS[n as usize]));
                let mut columns = columns.to_vec();
                columns.retain(|c| c.0 != view::ACCESS);
                (columns, Some(self.model.sort), self.model.descending)
            }
        };
        // A narrow window leaves some columns without room.
        let shown = |n| controls::send(win.child(list), LVM_GETCOLUMNWIDTH, n, 0) > 0;
        let columns = columns.into_iter().filter(|&(n, _)| shown(n));
        let named = columns.map(|(n, (en, uk))| {
            let chosen = sort == Some(n);
            let mut name = win.tr(en, uk).to_owned();
            if chosen {
                name += match descending {
                    true => win.tr("\tdescending", "\tза спаданням"),
                    false => win.tr("\tascending", "\tза зростанням"),
                };
            }
            (n, name, chosen)
        });
        named.collect()
    }

    /// The chosen column again turns its order, like a click on its name.
    pub(super) fn sort_menu(&mut self, win: &Window, point: Option<POINT>) -> Result<()> {
        let Some(list) = self.sortable(win, point) else {
            return Ok(());
        };
        let Some(r) = header(win, list) else {
            return Ok(());
        };
        let at = point.unwrap_or(POINT {
            x: r.left + win.px(12),
            y: r.bottom,
        });
        let mut menu = Menu::default();
        menu.title(win.tr("Sort by", "Сортувати за"));
        for (n, name, chosen) in self.orders(win, list) {
            menu.option(n as u16 + 1, &name, chosen, true);
        }
        match menu.at(win, at)? {
            0 => Ok(()),
            n => self.event(win, Event::Column(list, usize::from(n) - 1)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Gdi::ClientToScreen;

    #[test]
    fn the_menu_has_the_visible_columns_and_marks_the_order() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1584, 960)?;
        let mut m = Manager::new(&mut win)?;
        m.reading = true;
        m.layout(&win);
        assert_eq!(m.sortable(&win, None), Some(TABLE));
        let all = m.orders(&win, TABLE);
        assert_eq!(all.len(), 9);
        assert_eq!((all[1].0, all[2].0), (1, 7), "as on the screen");
        assert_eq!(all[3], (2, "CPU\tdescending".into(), true));
        assert_eq!(all.iter().filter(|row| row.2).count(), 1);
        m.event(&win, Event::Column(TABLE, 2))?;
        assert_eq!(m.orders(&win, TABLE)[3].1, "CPU\tascending");

        // Only what the narrow table shows.
        win.resize_hidden(640, 420)?;
        m.layout(&win);
        let few = m.orders(&win, TABLE);
        assert!(few.len() < 9 && few.iter().all(|row| row.0 != 8));

        // The table numbers the chosen columns, not all of them.
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Section::Details);
        let list = m.sortable(&win, None).unwrap();
        m.event(&win, Event::Column(list, 4))?;
        let all = m.orders(&win, list);
        assert!(all[4].2 && all[4].1.starts_with("CPU\t"));

        let mut p = POINT { x: 40, y: 10 };
        unsafe { ClientToScreen(controls::header(win.child(list)), &mut p) }.ok()?;
        assert!(m.over_header(&win, p));
        p.y += win.px(200);
        assert!(!m.over_header(&win, p));
        for section in [Section::Hardware, Section::Settings, Section::Performance] {
            m.open_section(&win, section);
            assert_eq!(m.sortable(&win, None), None, "{section:?}");
        }
        Ok(())
    }
}
