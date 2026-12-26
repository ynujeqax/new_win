//! The columns of a list. The name takes what the others leave.
use super::*;
use crate::workspace::{
    controls::{self, gallery},
    window::Menu,
};
use new_win::files::columns::{HIDDEN as GONE, Store, Widths};
use std::cell::Cell;
use windows::Win32::{
    Foundation::{POINT, RECT},
    UI::WindowsAndMessaging::GetWindowRect,
};

/// Name, Modified, Created, Type, Label, Size. The data keeps its own column
/// numbers.
pub(super) const ORDER: [i32; 6] = [0, 3, 5, 1, 4, 2];
const NAME_LEAST: i32 = 160;
/// The date of creation, which is there only when somebody asks for it.
const CREATED: i32 = 160;
const LEAST: i32 = 48;

thread_local! {
    /// The choice of the user, the same for every pane of the window.
    static CHOSEN: Cell<Widths> = const { Cell::new([0; 6]) };
}

/// The columns of the design share a wider list between them. The name takes
/// what is left.
fn typical(width: i32, page: bool) -> Widths {
    let wide = |least: i32, share: f32| least + ((width - 1040) as f32 * share).round() as i32;
    let (date, kind, label, size) = match width {
        _ if page => (0, if width >= 380 { 148 } else { 120 }, 0, 0),
        900.. => (
            wide(203, 0.195),
            wide(187, 0.1805),
            wide(120, 0.11),
            wide(118, 0.109),
        ),
        780.. => (164, 150, 120, 110),
        640.. => (160, 0, 120, 101),
        500.. => (158, 0, 0, 100),
        // The longest date, as "28 черв. 2026, 20:48", and its margins.
        440.. => (140, 0, 0, 96),
        340.. => (0, 0, 0, 100),
        _ => (0, 0, 0, 0),
    };
    let rest = (width - date - kind - label - size).max(1);
    [rest, kind, size, date, label, 0]
}

/// Without a labelled file in the folder the column of labels would be empty.
/// The type, which a narrower list hides first, takes its place, or the name
/// does.
fn shown(width: i32, page: bool, chosen: Widths, labels: bool) -> Widths {
    let mut typical = typical(width, page);
    if page {
        return typical;
    }
    if !labels && typical[4] > 0 {
        let kind = if typical[1] == 0 { 150 } else { typical[1] };
        typical[0] += typical[1] + typical[4] - kind;
        (typical[1], typical[4]) = (kind, 0);
    }
    for n in 1..5 {
        if chosen[n] == GONE {
            typical[0] += typical[n];
            typical[n] = 0;
        }
    }
    if chosen[5] > 0 {
        // In a narrow list it takes the place of the type, or there is none.
        let room = |rest: i32| typical[0] + rest - CREATED >= NAME_LEAST;
        if room(0) || room(typical[1]) {
            let rest = if room(0) {
                0
            } else {
                std::mem::take(&mut typical[1])
            };
            typical[0] += rest - CREATED;
            typical[5] = CREATED;
        }
    }
    let mut widths = typical;
    for n in 1..6 {
        if typical[n] > 0 && chosen[n] > 0 {
            widths[n] = chosen[n];
        }
    }
    widths[0] = width - widths[1..].iter().sum::<i32>();
    // Widths from a wide window would leave no room for the names here.
    if widths[0] < NAME_LEAST.min(typical[0]) {
        return typical;
    }
    widths
}

/// The columns of a list that never has labels.
pub(super) fn unlabelled(width: i32) -> Widths {
    shown(width, false, Widths::default(), false)
}

/// The same columns without the widths that the user gave them.
fn usual(chosen: Widths) -> Widths {
    let mut widths = chosen.map(|w| w.min(0));
    if chosen[5] > 0 {
        widths[5] = CREATED;
    }
    widths
}

/// The visible columns on both sides of the right edge of a column. Edges of
/// hidden columns lie in the same place.
fn sides(widths: Widths, column: usize) -> Option<(usize, usize)> {
    let order = ORDER.map(|n| n as usize);
    let at = order.iter().position(|&n| n == column)?;
    let visible = |n: &&usize| widths[**n] > 0;
    let left = order[..=at].iter().rev().find(visible)?;
    let right = order[at + 1..].iter().find(visible)?;
    Some((*left, *right))
}

/// The edge follows the pointer, so one neighbour gives what the other gets.
fn dragged(mut widths: Widths, column: usize, edge: i32) -> Option<Widths> {
    let (a, b) = sides(widths, column)?;
    let before = ORDER.iter().map(|&n| n as usize).take_while(|&n| n != a);
    let start: i32 = before.map(|n| widths[n]).sum();
    let least = if a == 0 { NAME_LEAST } else { LEAST };
    let both = widths[a] + widths[b];
    if both < least + LEAST {
        return None;
    }
    widths[a] = (edge - start).clamp(least, both - LEAST);
    widths[b] = both - widths[a];
    Some(widths)
}

pub(super) fn width_of(win: &Window, list: u16) -> Option<i32> {
    let handle = win.child(list);
    if gallery::grid(handle).is_some() {
        return None;
    }
    Some(controls::list_width(handle) * 96 / win.dpi().max(96) as i32)
}

pub(super) fn fit(win: &Window, id: u16, pane: &Pane) {
    let Some(width) = width_of(win, id) else {
        return;
    };
    let labels = pane.view.labelled.get();
    let widths = shown(width, pane.is_page(), CHOSEN.get(), labels);
    let fixed = [1, 2, 3, 4, 5].map(|n| (n, win.px(widths[n])));
    controls::fit_columns(win.child(id), &fixed, 0);
}

impl Files {
    fn widths_store(&self) -> Option<Store> {
        self.size_store().map(|store| Store(store.0))
    }

    pub(super) fn read_widths(&mut self) {
        if let Some(store) = self.widths_store() {
            self.fitting = self.jobs.submit(move || Reply::Widths(false, store.load()));
        }
    }

    pub(super) fn widths_ready(&mut self, win: &Window, saving: bool, widths: io::Result<Widths>) {
        self.fitting &= saving;
        match widths {
            // A newer width may already be on screen.
            Ok(_) if saving => {}
            Ok(widths) => {
                CHOSEN.set(widths);
                self.fit_lists(win);
            }
            Err(error) if saving => win.error(&format!(
                "{}\n\n{}",
                win.tr(
                    "Could not save the column widths.",
                    "Не вдалося зберегти ширину колонок."
                ),
                win.why(&error)
            )),
            // Unreadable widths leave the typical ones.
            Err(_) => {}
        }
    }

    fn fit_lists(&self, win: &Window) {
        for (id, pane) in (LIST..LABEL).zip(&self.tab().panes) {
            fit(win, id, pane);
        }
    }

    /// What a list shows now, when its columns can change.
    fn widths_now(&self, win: &Window, id: u16) -> Option<Widths> {
        let pane = self.tab().panes.get(usize::from(id.checked_sub(LIST)?))?;
        if pane.is_page() {
            return None;
        }
        let labels = pane.view.labelled.get();
        Some(shown(width_of(win, id)?, false, CHOSEN.get(), labels))
    }

    fn choose_widths(&mut self, win: &Window, widths: Widths) {
        let mut chosen = CHOSEN.get();
        for n in 1..6 {
            // A hidden column keeps the width for a wider window.
            if widths[n] > 0 {
                chosen[n] = widths[n];
            }
        }
        CHOSEN.set(chosen);
        self.fit_lists(win);
    }

    pub(super) fn drag_width(&mut self, win: &Window, id: u16, column: usize, edge: i32) {
        let edge = edge * 96 / win.dpi().max(96) as i32;
        if let Some(widths) = self
            .widths_now(win, id)
            .and_then(|widths| dragged(widths, column, edge))
        {
            self.choose_widths(win, widths);
        }
    }

    /// A double click fits the column before the edge to what is on screen.
    /// The name takes the rest, so its edge fits all the others.
    pub(super) fn fit_width(&mut self, win: &Window, id: u16, column: usize) {
        let Some(mut widths) = self.widths_now(win, id) else {
            return;
        };
        // The last column has no neighbour after it, but it can still fit.
        let column = sides(widths, column).map_or(ORDER[5] as usize, |(a, _)| a);
        let scale = win.dpi().max(96) as i32;
        for n in (1..6).filter(|&n| column == 0 || n == column) {
            if widths[n] == 0 {
                continue;
            }
            let wanted = controls::content_width(win.child(id), id, n) * 96 / scale + 1;
            let spare = (widths[0] - NAME_LEAST).max(0);
            let next = wanted.max(LEAST).min(widths[n] + spare);
            widths[0] += widths[n] - next;
            widths[n] = next;
        }
        self.choose_widths(win, widths);
        self.save_widths(win);
    }

    pub(super) fn save_widths(&self, win: &Window) {
        let widths = CHOSEN.get();
        let started = self.widths_store().is_some_and(|store| {
            self.jobs
                .submit(move || Reply::Widths(true, store.save(widths)))
        });
        if !started {
            win.error(win.tr(
                "Could not save the column widths.",
                "Не вдалося зберегти ширину колонок.",
            ));
        }
    }

    pub(super) fn own_widths(&self) -> bool {
        CHOSEN.get() != usual(CHOSEN.get())
    }

    /// Hidden columns stay hidden.
    pub(super) fn reset_widths(&mut self, win: &Window) {
        CHOSEN.set(usual(CHOSEN.get()));
        self.fit_lists(win);
        self.save_widths(win);
    }

    /// The order and the selection do not depend on what is hidden.
    pub(super) fn switch_column(&mut self, win: &Window, column: u16) {
        let mut chosen = CHOSEN.get();
        // The name always stays.
        let Some(width) = chosen[1..].get_mut(usize::from(column).wrapping_sub(1)) else {
            return;
        };
        *width = match (column, *width) {
            (5, 0) => CREATED,
            (5, _) | (_, GONE) => 0,
            _ => GONE,
        };
        CHOSEN.set(chosen);
        self.fit_lists(win);
        self.save_widths(win);
    }

    pub(super) fn columns_menu(&self, win: &Window, list: u16) -> Option<Menu> {
        let now = self.widths_now(win, list)?;
        let pane = self.tab().panes.get(usize::from(list - LIST))?;
        let mut menu = Menu::default();
        for n in ORDER.into_iter().skip(1) {
            let (en, uk) = COLUMN_LABELS[n as usize];
            let able = n != 4 || pane.view.labelled.get();
            let chosen = CHOSEN.get()[n as usize];
            let shown = able && if n == 5 { chosen > 0 } else { chosen != GONE };
            menu.option(SHOW_COLUMN + n as u16, win.tr(en, uk), shown, able);
        }
        menu.separator();
        let name = win.tr("Fit columns to content", "Підібрати ширину колонок");
        let any = now[1..].iter().any(|&w| w > 0);
        menu.option(FIT_WIDTHS, name, false, any);
        let name = win.tr("Reset column widths", "Повернути типову ширину колонок");
        menu.option(WIDTHS, name, false, self.own_widths());
        Some(menu)
    }

    pub(super) fn over_header(&self, win: &Window, pt: POINT) -> bool {
        (LIST..LABEL).any(|id| self.header_at(win, id, pt))
    }

    fn header_at(&self, win: &Window, id: u16, pt: POINT) -> bool {
        let pane = self.tab().panes.get(usize::from(id - LIST));
        if pane.is_none_or(Pane::is_page) || win.placed(id).is_none() {
            return false;
        }
        let list = win.child(id);
        let mut r = RECT::default();
        gallery::grid(list).is_none()
            && unsafe { GetWindowRect(controls::header(list), &mut r) }.is_ok()
            && (r.left..r.right).contains(&pt.x)
            && (r.top..r.bottom).contains(&pt.y)
    }

    pub(super) fn header_menu(&mut self, win: &Window, pt: POINT) -> Result<()> {
        // Another pane may be the active one.
        let Some(list) = (LIST..LABEL).find(|&id| self.header_at(win, id, pt)) else {
            return Ok(());
        };
        let Some(menu) = self.columns_menu(win, list) else {
            return Ok(());
        };
        match menu.at(win, pt)? {
            FIT_WIDTHS => self.fit_width(win, list, 0),
            WIDTHS => self.reset_widths(win),
            id @ SHOW_COLUMN..SHOW_COLUMN_END => self.switch_column(win, id - SHOW_COLUMN),
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::controls::send;
    use windows::Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::{Controls::*, WindowsAndMessaging::*},
    };

    #[test]
    fn columns_begin_where_the_design_puts_them() {
        // Modified, Type, Label and the right edge of Size in the design.
        for (width, frame) in [
            (1040, [637, 840, 1027, 1228]),
            (1358, [766, 1031, 1275, 1546]),
            (1902, [986, 1357, 1700, 2090]),
            (1008, [624, 821, 1002, 1196]),
        ] {
            let [name, kind, size, date, label, _] = typical(width, false);
            // The list begins at 216, its letters 9 further than their column.
            let first = 216 + name + 9;
            let last = 216 + name + date + kind + label + size - 28;
            let found = [first, first + date, first + date + kind, last];
            assert_eq!(found, frame, "{width}");
        }
    }

    #[test]
    fn half_of_a_usual_window_has_room_for_the_date() -> Result<()> {
        assert_eq!(typical(464, false), [228, 0, 96, 140, 0, 0]);
        assert_eq!(typical(439, false), [339, 0, 100, 0, 0, 0]);
        let _win = Window::isolated(Surface::Files)?;
        // The letters begin and end 9 px from the edges of the column.
        for date in [
            "28 черв. 2026, 20:48",
            "Сьогодні, 20:48",
            "Yesterday, 20:48",
            "28 Mar 2026, 20:48",
        ] {
            let wide = controls::themed(|t, dpi, _| {
                crate::ink::measure(t.note, date).map(|(w, _)| w * 96 / dpi.max(96) as i32)
            });
            assert!(wide.is_some_and(|w| w <= 140 - 18), "{date} {wide:?}");
        }
        Ok(())
    }

    #[test]
    fn an_edge_moves_only_its_neighbours() {
        let wide = shown(1040, false, [0; 6], true);
        assert_eq!(wide, [412, 187, 118, 203, 120, 0]);
        // The edge between Name and Modified.
        let next = dragged(wide, 0, 452).unwrap();
        assert_eq!(next, [452, 187, 118, 163, 120, 0]);
        // Type and Label, after Name and Modified.
        let next = dragged(wide, 1, 412 + 203 + 150).unwrap();
        assert_eq!(next, [412, 150, 118, 203, 157, 0]);
        assert_eq!(dragged(wide, 0, -500).unwrap()[0], NAME_LEAST);
        assert_eq!(dragged(wide, 0, 5000).unwrap()[3], LEAST);
        // Nothing follows the last column.
        assert_eq!(dragged(wide, 2, 900), None);
        // Here Type is hidden and its edge lies on that of Modified.
        let narrow = shown(664, false, [0; 6], true);
        assert_eq!(sides(narrow, 1), Some((3, 4)));
        for widths in [wide, next, narrow] {
            assert!([664, 1040].contains(&widths.iter().sum::<i32>()));
        }
        // Nothing has a label yet.
        assert_eq!(shown(664, false, [0; 6], false), [253, 150, 101, 160, 0, 0]);
        assert_eq!(
            shown(1040, false, [0; 6], false),
            [532, 187, 118, 203, 0, 0]
        );
        let hidden = shown(664, false, [0, GONE, 0, 0, 0, 0], false);
        assert_eq!(hidden, [403, 0, 101, 160, 0, 0]);
    }

    #[test]
    fn chosen_widths_never_take_the_place_of_the_name() {
        let chosen = [0, 300, 90, 300, 0, 0];
        assert_eq!(
            shown(1040, false, chosen, true),
            [230, 300, 90, 300, 120, 0]
        );
        assert_eq!(shown(910, false, chosen, true), typical(910, false));
        // Hidden columns stay hidden.
        assert_eq!(shown(520, false, [0, 90, 90, 150, 90, 0], true)[1], 0);
        assert_eq!(shown(1040, true, chosen, true), typical(1040, true));
        // So do those that the user hid, also where the other widths do not fit.
        assert_eq!(
            shown(1040, false, [0, GONE, 90, 0, 0, 0], true),
            [627, 0, 90, 203, 120, 0]
        );
        assert_eq!(
            shown(910, false, [0, GONE, 300, 400, 0, 0], true),
            [522, 0, 104, 178, 106, 0]
        );
    }

    #[test]
    fn the_date_of_creation_comes_when_it_is_asked_for() {
        let asked = [0, 0, 0, 0, 0, CREATED];
        // Beside the others, in the place of the type, or not at all.
        assert_eq!(
            shown(1040, false, asked, false),
            [372, 187, 118, 203, 0, 160]
        );
        assert_eq!(shown(664, false, asked, false), [243, 0, 101, 160, 0, 160]);
        assert_eq!(shown(400, false, asked, false), typical(400, false));
        assert_eq!(shown(1040, true, asked, false), typical(1040, true));
        // Its edge moves as the others do.
        let wide = shown(1040, false, asked, false);
        let next = dragged(wide, 3, 372 + 203 + 20).unwrap();
        assert_eq!(next, [372, 187, 118, 223, 0, 140]);
        assert_eq!(usual([0, 90, GONE, 0, 0, 210]), [0, 0, GONE, 0, 0, CREATED]);
        assert_eq!(usual([0; 6]), [0; 6]);
    }

    fn widths(win: &Window, id: u16) -> Widths {
        std::array::from_fn(|n| send(win.child(id), LVM_GETCOLUMNWIDTH, n, 0) as i32)
    }

    /// The header gets the messages of a mouse, but the real one never moves.
    fn mouse(head: windows::Win32::Foundation::HWND, msg: u32, x: i32) {
        let at = LPARAM(((10 << 16) | (x & 0xffff)) as isize);
        let keys = WPARAM(usize::from(msg == WM_MOUSEMOVE || msg == WM_LBUTTONDOWN));
        unsafe { SendMessageW(head, msg, Some(keys), Some(at)) };
    }

    #[test]
    fn the_header_drags_fits_and_returns_the_widths() -> Result<()> {
        let root = std::env::temp_dir().join(format!("nw-widths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("files"))?;
        std::fs::write(root.join("files").join("Orbit.txt"), "1")?;
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1584, 960)?;
        let mut f = Files::new(&mut win, root.join("files"), Vec::new())?;
        f.sizes.store = Some(new_win::files::sizes::Store(root.join("store")));
        f.layout(&win);
        f.initial_read(&win, None, None);
        while !f.pane().ready() {
            f.ready(&win);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // Later work would see the messages of the setup.
        win.take_events();
        let before = widths(&win, LIST);
        // No file has a label.
        assert!(before[..4].iter().all(|&w| w > 0), "{before:?}");
        assert_eq!(before[4], 0);
        let head = controls::header(win.child(LIST));
        let style = unsafe { GetWindowLongW(head, GWL_STYLE) } as u32;
        assert_ne!(style & HDS_FULLDRAG, 0);

        let edge = before[0];
        mouse(head, WM_LBUTTONDOWN, edge - 1);
        mouse(head, WM_MOUSEMOVE, edge + 39);
        for event in win.take_events() {
            f.event(&win, event)?;
        }
        let after = widths(&win, LIST);
        assert_eq!(after[0] - before[0], 40, "{before:?} {after:?}");
        assert_eq!(before[3] - after[3], 40);
        mouse(head, WM_LBUTTONUP, edge + 39);
        for event in win.take_events() {
            f.event(&win, event)?;
        }
        assert_eq!(widths(&win, LIST), after);
        assert!(f.own_widths());
        // A right click tells the number of the list and asks for the columns.
        let mut r = RECT::default();
        unsafe { GetWindowRect(head, &mut r) }?;
        let at = LPARAM((((r.top + 5) << 16) | ((r.left + 5) & 0xffff)) as isize);
        let from = Some(WPARAM(head.0 as usize));
        unsafe { SendMessageW(head, WM_CONTEXTMENU, from, Some(at)) };
        let asked = win.take_events().into_iter();
        let mut asked = asked.filter_map(|e| match e {
            Event::Context(id, Some(pt)) => Some((id, f.over_header(&win, pt))),
            _ => None,
        });
        assert_eq!(asked.next(), Some((LIST, true)));
        assert!(f.columns_menu(&win, LIST).is_some());

        f.event(&win, Event::ColumnFit(LIST, 0))?;
        let fitted = widths(&win, LIST);
        assert!(fitted[0] > after[0] && fitted[1..4].iter().all(|&w| w >= LEAST));
        f.reset_widths(&win);
        assert_eq!(widths(&win, LIST), before);
        for n in 0..5 {
            f.switch_column(&win, n);
        }
        let all: i32 = before.iter().sum();
        assert_eq!(widths(&win, LIST), [all, 0, 0, 0, 0, 0]);
        assert!(!f.own_widths());
        for shown in [CREATED, 0] {
            f.switch_column(&win, 5);
            let now = widths(&win, LIST);
            assert!(now[5] == shown && now[0] == all - shown && !f.own_widths());
        }
        f.reset_widths(&win);
        assert_eq!(widths(&win, LIST)[0], all);
        // With all of them hidden the way back is still there.
        let offered = |f: &Files| {
            let mut menu = Menu::default();
            f.hidden_command(&win, &mut menu);
            menu.labels().contains(&"Columns")
        };
        assert!(offered(&f));
        for n in 1..5 {
            f.switch_column(&win, n);
        }
        assert_eq!(widths(&win, LIST), before);
        f.switch_view(&win, true);
        assert!(!offered(&f));
        drop(f);
        // The last save may still be closing its files.
        for _ in 0..100 {
            if std::fs::remove_dir_all(&root).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        Ok(())
    }

    #[test]
    fn the_second_of_two_quick_presses_counts_where_it_does_no_harm() -> Result<()> {
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1584, 960)?;
        let mut f = Files::new(&mut win, std::env::temp_dir(), Vec::new())?;
        f.layout(&win);
        let again = |hwnd| {
            let message = WM_LBUTTONDBLCLK;
            let msg = MSG {
                hwnd,
                message,
                ..Default::default()
            };
            win.pressed_again(&f, &msg)
        };
        for id in [BACK, NEXT, UP, PAGE_NEXT, LARGER] {
            assert!(again(win.child(id)), "{id}");
        }
        // The next tab or file would take the place of the first.
        for id in [TAB_X, MORE, SETTINGS, LIST] {
            assert!(!again(win.child(id)), "{id}");
        }
        assert!(!again(win.handle));

        let head = controls::header(win.child(LIST));
        for press in [WM_LBUTTONDOWN, WM_LBUTTONDBLCLK] {
            win.take_events();
            mouse(head, press, 60);
            mouse(head, WM_LBUTTONUP, 60);
            let columns = win.take_events().into_iter();
            let columns: Vec<_> = columns
                .filter_map(|e| match e {
                    Event::Column(id, column) => Some((id, column)),
                    _ => None,
                })
                .collect();
            assert_eq!(columns, [(LIST, 0)]);
        }
        Ok(())
    }
}
