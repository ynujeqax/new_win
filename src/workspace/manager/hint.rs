//! The whole text of a cell, of the line beside the title or of the bottom
//! line, when it is cut short, and what a short name of a column leaves out. A
//! button that has only a mark shows its name in the same way, and a grey one
//! the reason.
use super::{settings::BELOW, *};
use crate::{
    surface::popup,
    workspace::{
        chrome::{self, FileOverlay},
        controls,
    },
};
use new_win::start::menu::pixels;
use windows::{
    Win32::{Graphics::Gdi::*, UI::Controls::WM_MOUSELEAVE},
    core::w,
};

pub(super) const TIMER: usize = 0x4e57_0101;
const DELAY: u32 = 500;
const LIFETIME: u32 = 8000;
/// Letters on one line of a hint.
const LINE: usize = 80;

#[derive(Default)]
pub(super) struct Hint {
    /// Where the mouse was seen last.
    last: Option<(u16, POINT)>,
    /// What the timer is for.
    waiting: Option<Waiting>,
    shown: Option<Shown>,
}

#[derive(Clone, Copy, PartialEq)]
enum Waiting {
    /// The mouse stays at this place.
    Mouse(u16, POINT),
    /// A key moves the focus to a button.
    Focus,
}

/// The words and the size they have now.
pub(super) struct Shown {
    window: HWND,
    text: String,
    size: (i32, i32),
}

impl Drop for Shown {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.window);
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut r = RECT::default();
                let mut raw = vec![0; GetWindowTextLengthW(hwnd).max(0) as usize + 1];
                let len = GetWindowTextW(hwnd, &mut raw) as usize;
                let text = String::from_utf16_lossy(&raw[..len]);
                if GetClientRect(hwnd, &mut r).is_ok() {
                    let part = FileOverlay::Name(&text);
                    chrome::file_overlay(dc, r, crate::theme::dpi(hwnd), part);
                }
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

/// Breaks at spaces, a long path stays on its own line.
fn wrap(text: &str) -> String {
    let lines: Vec<_> = text.lines().map(wrap_line).collect();
    lines.join("\n")
}

fn wrap_line(text: &str) -> String {
    let (mut out, mut used) = (String::new(), 0);
    for word in text.split_whitespace() {
        let size = word.chars().count();
        if used > 0 && used + 1 + size > LINE {
            out.push('\n');
            used = 0;
        } else if used > 0 {
            out.push(' ');
            used += 1;
        }
        out.push_str(word);
        used += size;
    }
    out
}

fn below(part: RECT, work: RECT, (w, h): (i32, i32), gap: i32) -> POINT {
    let fits = part.bottom + gap + h <= work.bottom;
    POINT {
        x: part.left.min(work.right - w).max(work.left),
        y: if fits {
            part.bottom + gap
        } else {
            part.top - gap - h
        },
    }
}

/// The remark about the column whose name is under a point of the screen.
fn heading(win: &Window, id: u16, pt: POINT) -> Option<(RECT, String)> {
    win.placed(id)?;
    let (place, name) = controls::caption_at(win.child(id), id, pt)?;
    let data = [
        win.tr("Data read", "Прочитано даних"),
        win.tr("Data written", "Записано даних"),
    ];
    let whole = win.tr(
        "Files, network and devices together",
        "Файли, мережа та пристрої разом",
    );
    data.contains(&&*name).then(|| (place, whole.into()))
}

/// The cut text under a point of the screen and its place there.
fn target(win: &Window, id: u16, pt: POINT) -> Option<(RECT, String)> {
    if id != 0 {
        return controls::cut_at(win.child(id), id, pt);
    }
    // The header of a table is not a control of the window either.
    let tables = &win.tables;
    let headings = tables.borrow().iter().find_map(|&id| heading(win, id, pt));
    if headings.is_some() {
        return headings;
    }
    // The window itself gets the messages above a label.
    let label = [SUMMARY, DETAIL, BELOW].into_iter().find_map(|id| {
        let mut r = RECT::default();
        win.placed(id)?;
        unsafe { GetWindowRect(win.child(id), &mut r) }.ok()?;
        unsafe { PtInRect(&r, pt) }.as_bool().then_some((id, r))
    });
    let (id, r) = label?;
    if let Some(cut) = controls::cut_facts(id, (r.right - r.left, r.bottom - r.top)) {
        return Some((r, cut?));
    }
    let text = win.value(id);
    // The line below a table begins with a mark.
    let mark = if id == BELOW {
        pixels(25, win.dpi())
    } else {
        0
    };
    let width = controls::small_width(&text)? + mark;
    (width > r.right - r.left).then_some((r, text))
}

/// The place of a button on the screen, its name if it has only a mark, and
/// why it is grey.
pub(super) fn words(m: &Manager, win: &Window, id: u16) -> Option<(RECT, String)> {
    let why = m.why_off(win, id);
    // The one at the foot is a little wider than the others.
    let mark = win.wordless(id) || id == STATUS_FILE && win.placed(id)?[2] <= 46;
    let named = mark && (why.is_some() || win.tab_stop(id));
    let lines = [named.then(|| win.value(id)), why.map(str::to_owned)];
    let lines: Vec<_> = lines.into_iter().flatten().collect();
    let mut r = RECT::default();
    unsafe { GetWindowRect(win.child(id), &mut r) }.ok()?;
    (!lines.is_empty()).then(|| (r, lines.join("\n")))
}

fn show(win: &Window, part: RECT, text: &str) -> Result<Shown> {
    let mut shown = Shown::new(win, text)?;
    shown.place(part)?;
    Ok(shown)
}

impl Shown {
    pub(super) fn new(win: &Window, text: &str) -> Result<Self> {
        let text = wrap(text);
        let class = w!("new_win.CutHint.v1");
        Ok(Self {
            window: popup::create(win.handle, class, Some(proc), &text)?,
            text,
            size: (0, 0),
        })
    }

    #[cfg(test)]
    pub(super) fn says(&self, words: &str) -> bool {
        self.text == words && unsafe { IsWindowVisible(self.window) }.as_bool()
    }

    /// Stands below this part of the screen, or above it without room there.
    pub(super) fn place(&mut self, part: RECT) -> Result<()> {
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            let nearest = MonitorFromRect(&part, MONITOR_DEFAULTTONEAREST);
            GetMonitorInfoW(nearest, &mut monitor).ok()?;
        }
        if self.size == (0, 0) {
            // It takes the scale of the screen before anybody sees it.
            popup::move_to(self.window, part.left, part.top)?;
        }
        // On the way to another screen it gets another scale.
        for _ in 0..2 {
            let dpi = crate::theme::dpi(self.window);
            let size = chrome::name_size(&self.text, dpi);
            let at = below(part, monitor.rcWork, size, pixels(6, dpi));
            if size == self.size {
                popup::move_to(self.window, at.x, at.y)?;
            } else {
                popup::show(self.window, at.x, at.y, size, pixels(16, dpi))?;
                self.size = size;
            }
            if crate::theme::dpi(self.window) == dpi {
                break;
            }
        }
        Ok(())
    }
}

impl Hint {
    pub(super) fn dismiss(&mut self, win: &Window) {
        if self.waiting.take().is_some() {
            win.stop_timer(TIMER);
        }
        self.shown = None;
    }

    /// The keys that go from control to control name the next one, like the
    /// mouse over it.
    pub(super) fn key(&mut self, win: &Window, key: VIRTUAL_KEY) {
        self.dismiss(win);
        if matches!(key, VK_TAB | VK_F6) && win.try_timer(TIMER, DELAY) {
            self.waiting = Some(Waiting::Focus);
        }
    }

    pub(super) fn pointer(&mut self, win: &Window, id: u16, msg: &MSG) {
        // Windows repeats a movement to the same point when a window changes.
        if msg.message == WM_MOUSEMOVE && self.last == Some((id, msg.pt)) {
            return;
        }
        if msg.message == WM_MOUSELEAVE {
            // The mouse is at another control already, and that came first.
            if self.last.is_some_and(|(at, _)| at != id) {
                return;
            }
            self.last = None;
            if self.waiting != Some(Waiting::Focus) {
                self.dismiss(win);
            }
            return;
        }
        self.dismiss(win);
        self.last = Some((id, msg.pt));
        // The header of a table has a parent of its own.
        let own = id == 0 || msg.hwnd == win.child(id);
        if msg.message == WM_MOUSEMOVE && msg.wParam.0 == 0 && own && win.try_timer(TIMER, DELAY) {
            self.waiting = Some(Waiting::Mouse(id, msg.pt));
        }
    }
}

impl Manager {
    fn hint_for(&self, win: &Window, waiting: Waiting) -> Option<(RECT, String)> {
        match waiting {
            Waiting::Focus => words(self, win, win.focused()),
            Waiting::Mouse(0, pt) => win
                .off_at(pt)
                .and_then(|id| words(self, win, id))
                .or_else(|| target(win, 0, pt)),
            Waiting::Mouse(id, _) if controls::is_button(id) => words(self, win, id),
            Waiting::Mouse(id, pt) => target(win, id, pt),
        }
    }

    pub(super) fn tick_hint(&mut self, win: &Window) {
        let Some(waiting) = self.hint.waiting.filter(|_| self.hint.shown.is_none()) else {
            return self.hint.dismiss(win);
        };
        let mut pt = POINT::default();
        let still = unsafe {
            GetCursorPos(&mut pt).is_ok()
                && !matches!(waiting, Waiting::Mouse(_, at) if at != pt)
                && GetForegroundWindow() == win.handle
                && GetCapture().is_invalid()
        };
        self.hint.shown = still
            .then(|| self.hint_for(win, waiting))
            .flatten()
            .and_then(|(part, text)| show(win, part, &text).ok());
        // The same timer takes the hint away again.
        if self.hint.shown.is_none() {
            win.stop_timer(TIMER);
        } else {
            win.timer(TIMER, LIFETIME);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Controls::{HDM_GETITEMRECT, LVM_GETSUBITEMRECT};

    #[test]
    fn a_long_note_becomes_lines_and_a_path_stays_whole() {
        let words = vec!["слово"; 40].join(" ");
        let lines = wrap(&words);
        assert!(lines.lines().count() > 2);
        assert!(lines.lines().all(|l| l.chars().count() <= LINE));
        assert_eq!(lines.replace('\n', " "), words);
        let path = format!(r"C:\{}", "a".repeat(200));
        assert_eq!(wrap(&path), path);
    }

    #[test]
    fn a_hint_stays_on_the_screen_and_off_its_text() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 700,
        };
        let part = |left, top| RECT {
            left,
            top,
            right: left + 80,
            bottom: top + 26,
        };
        let at = below(part(960, 100), work, (300, 28), 6);
        assert_eq!((at.x, at.y), (700, 132));
        let at = below(part(20, 660), work, (300, 28), 6);
        assert_eq!((at.x, at.y), (20, 626));
    }

    /// Draws a list, which finds out what is cut.
    fn paint(list: HWND, width: i32) {
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bitmap = CreateBitmap(width, 600, 1, 32, None);
            let old = SelectObject(dc, bitmap.into());
            controls::send(list, WM_PRINTCLIENT, dc.0 as usize, PRF_CLIENT as isize);
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
        }
    }

    /// The hint of a cell with the mouse over it.
    fn over(win: &Window, id: u16, row: usize, column: i32) -> Option<(RECT, String)> {
        let list = win.child(id);
        let mut r = RECT {
            top: column,
            ..Default::default()
        };
        controls::send(list, LVM_GETSUBITEMRECT, row, &raw mut r as isize);
        let mut pt = POINT {
            x: r.left + 30,
            y: (r.top + r.bottom) / 2,
        };
        let _ = unsafe { ClientToScreen(list, &mut pt) };
        target(win, id, pt)
    }

    #[test]
    fn a_narrow_page_names_the_facts_without_a_place_beside_the_device() -> Result<()> {
        use sections::Section::Hardware;
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        let id = Hardware.list();
        for (width, rest) in [(700, true), (1840, false)] {
            win.resize_hidden(width, 700)?;
            m.open_section(&win, Hardware);
            let data = scene::section(Hardware).unwrap();
            m.section_read(&win, Hardware, Ok(data));
            controls::hot_row(win.handle, Some((id, 0)));
            paint(win.child(id), 900);
            let text = over(&win, id, 0, 0).map(|(_, text)| text);
            let whole = "CPU: AMD Ryzen 7 9700X  ·  Base speed: 3.8 GHz  ·  \
                         L2 cache: 8 MB  ·  L3 cache: 32 MB  ·  Socket: AM5";
            assert_eq!(text.as_deref(), rest.then_some(whole), "{width}");
            // What has a place is there to read.
            assert_eq!(over(&win, id, 0, 1), None);
        }
        Ok(())
    }

    #[test]
    fn a_card_says_what_it_cuts() -> Result<()> {
        use controls::sheet::{Sheet, entry};
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1240, 760)?;
        Manager::new(&mut win)?;
        // The last fact has two lines here.
        win.place(BELOW, 20, 400, 600, entry::high(false) + entry::LINE);
        let mut line = RECT::default();
        unsafe { GetWindowRect(win.child(BELOW), &mut line)? };
        let middle = POINT {
            x: (line.left + line.right) / 2,
            y: (line.top + line.bottom) / 2,
        };
        for (letters, cut) in [(20, false), (110, false), (400, true)] {
            let words = "abcd ".repeat(letters / 5);
            let sheet = entry::Entry {
                facts: vec![("First", "short".into()), ("Last", words.clone())],
                second: None,
                title: None,
            };
            foot::draw(&win, BELOW, "all".into(), Sheet::Entry(sheet));
            let shown = target(&win, 0, middle).map(|(_, text)| text);
            assert_eq!(shown, cut.then(|| format!("Last: {words}")), "{letters}");
        }
        Ok(())
    }

    #[test]
    fn the_lowest_and_the_highest_value_say_when_they_were() -> Result<()> {
        use sections::Section::Sensors;
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        let id = Sensors.list();
        win.resize_hidden(1840, 900)?;
        m.open_section(&win, Sensors);
        m.sensors.recall();
        m.show_sensors(&win);
        controls::hot_row(win.handle, Some((id, 1)));
        paint(win.child(id), 1700);
        let said = |column| over(&win, id, 1, column).map(|(_, text)| text);
        // The first line is the device. The value now needs no time.
        assert_eq!((said(1), said(3)), (None, None));
        let row = m.sensors.shown(&win).remove(0);
        for (column, n) in [(2, 1), (4, 3)] {
            let text = said(column).unwrap();
            let value = row.values[n].as_deref().unwrap();
            assert!(text.starts_with(&format!("{value} at ")), "{text}");
        }
        // The keyboard reads the same at the foot.
        let rows = Rc::new(vec![vec![String::new(); 6]; 2]);
        win.rows(id, rows, Some(1), false);
        m.event(&win, Event::Selection(id))?;
        let [low, high] = row.moments;
        let whole = format!("{}: from {low} to {high}", row.sensor);
        assert!(win.value(DETAIL).ends_with(&whole), "{whole}");
        Ok(())
    }

    #[test]
    fn only_a_cut_cell_of_the_row_under_the_mouse_has_a_hint() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(900, 600)?;
        let mut m = Manager::new(&mut win)?;
        m.switch(&win, false);
        let long = "a long name ".repeat(40);
        let line = vec![long.clone(), "7".into()];
        let rows = Rc::new(vec![line.clone(), line]);
        win.rows(TABLE, rows, None, false);
        controls::hot_row(win.handle, Some((TABLE, 0)));
        paint(win.child(TABLE), 900);
        let at = |row, column| over(&win, TABLE, row, column);
        let (part, text) = at(0, 0).unwrap();
        assert_eq!(text, long);
        assert!(part.right > part.left && part.bottom > part.top);
        assert!(at(0, 1).is_none(), "the number is whole");
        assert!(at(1, 0).is_none(), "the mouse is elsewhere");
        Ok(())
    }

    #[test]
    fn a_shortened_path_has_a_hint_too() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1840, 990)?;
        let mut m = Manager::new(&mut win)?;
        m.open_section(&win, sections::Section::History);
        let id = sections::Section::History.list();
        let long = format!(r"C:\{}\program.exe", r"a long folder\".repeat(9));
        let rows = [&*long, r"C:\short.exe"].map(|path| {
            let mut line = vec![String::new(); 6];
            line[5] = path.into();
            line
        });
        win.rows(id, Rc::new(rows.to_vec()), None, false);
        for (row, hint) in [(0, Some(long)), (1, None)] {
            controls::hot_row(win.handle, Some((id, row)));
            paint(win.child(id), 1700);
            assert_eq!(over(&win, id, row, 5).map(|(_, text)| text), hint);
        }
        Ok(())
    }

    #[test]
    fn a_mark_has_its_name_and_a_grey_command_the_reason() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(win.px(1584), win.px(960))?;
        let mut m = Manager::new(&mut win)?;
        m.switch(&win, false);
        let text = |m: &Manager, win: &Window, id| words(m, win, id).map(|(_, text)| text);
        assert_eq!(text(&m, &win, MORE).unwrap(), "More actions");
        // Its words are there to read.
        assert_eq!(text(&m, &win, FILE), None);
        let why = "Choose a process first";
        assert_eq!(text(&m, &win, CHOOSE).as_deref(), Some(why));
        // The window gets the messages above a grey button.
        let mut r = RECT::default();
        unsafe { GetWindowRect(win.child(CHOOSE), &mut r)? };
        let pt = POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        };
        let over = m.hint_for(&win, Waiting::Mouse(0, pt));
        assert_eq!(over, Some((r, why.into())));
        // A screen reader gets the same reason until the command works.
        m.event(&win, Event::Timer(TIMER))?;
        assert_eq!(win.described(CHOOSE), Some(why));
        assert_eq!(win.described(FILE), None);
        win.enable(CHOOSE, true);
        m.event(&win, Event::Timer(TIMER))?;
        assert_eq!(
            (win.described(CHOOSE), text(&m, &win, CHOOSE)),
            (None, None)
        );
        // The mark and the reason stand on their own lines.
        m.open_section(&win, sections::Section::Services);
        let start = sections::ACTION + 1;
        let why = "Choose a service first";
        assert_eq!(text(&m, &win, start).as_deref(), Some(why));
        assert_eq!(
            wrap("Check again\nThe check is still running")
                .lines()
                .count(),
            2
        );
        Ok(())
    }

    #[test]
    fn a_key_that_moves_the_focus_asks_for_a_hint_and_a_resting_mouse_keeps_it() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        let mouse = |x| MSG {
            hwnd: win.child(TABLE),
            message: WM_MOUSEMOVE,
            pt: POINT { x, y: 5 },
            ..Default::default()
        };
        m.filter_pointer(&win, TABLE, &mouse(5));
        assert!(m.hint.waiting == Some(Waiting::Mouse(TABLE, POINT { x: 5, y: 5 })));
        // The control that the mouse has left says so late.
        let leave = MSG {
            message: WM_MOUSELEAVE,
            ..mouse(5)
        };
        m.filter_pointer(&win, SEARCH, &leave);
        assert!(m.hint.waiting.is_some());
        m.filter_pointer(&win, TABLE, &leave);
        assert!(m.hint.waiting.is_none());
        m.filter_pointer(&win, TABLE, &mouse(5));
        m.key_with_modifiers(&win, VK_TAB, TABLE, Modifiers::default());
        assert!(m.hint.waiting == Some(Waiting::Focus));
        // Windows repeats the last movement when a control comes or goes.
        m.filter_pointer(&win, TABLE, &mouse(5));
        assert!(m.hint.waiting == Some(Waiting::Focus));
        m.filter_pointer(&win, TABLE, &mouse(6));
        assert!(m.hint.waiting != Some(Waiting::Focus));
        m.key_with_modifiers(&win, VK_DOWN, TABLE, Modifiers::default());
        assert!(m.hint.waiting.is_none());
        Ok(())
    }

    #[test]
    fn the_columns_of_all_traffic_say_what_they_count() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1584, 960)?;
        let mut m = Manager::new(&mut win)?;
        m.open_section(&win, sections::Section::History);
        let head = controls::header(win.child(sections::Section::History.list()));
        let over = |column: usize| {
            let mut r = RECT::default();
            controls::send(head, HDM_GETITEMRECT, column, &raw mut r as isize);
            let mut pt = POINT {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2,
            };
            let _ = unsafe { ClientToScreen(head, &mut pt) };
            target(&win, 0, pt).map(|(_, text)| text)
        };
        let all = Some("Files, network and devices together".to_owned());
        assert_eq!([2, 3, 4].map(over), [None, all.clone(), all]);
        Ok(())
    }

    #[test]
    fn only_a_cut_line_has_a_hint() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(900, 600)?;
        let mut m = Manager::new(&mut win)?;
        m.switch(&win, false);
        let mut r = RECT::default();
        let middle = |r: RECT| POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        };
        win.text(DETAIL, "short");
        unsafe { GetWindowRect(win.child(DETAIL), &mut r)? };
        assert!(target(&win, 0, middle(r)).is_none());
        let long = "a long note ".repeat(40);
        win.text(DETAIL, &long);
        assert_eq!(target(&win, 0, middle(r)).unwrap().1, long);
        assert!(target(&win, 0, POINT { x: -9000, y: 0 }).is_none());
        // The words below a table.
        win.place(BELOW, 20, 500, 300, 18);
        foot::remark(&win, "\u{e946}", &long);
        let mut line = RECT::default();
        unsafe { GetWindowRect(win.child(BELOW), &mut line)? };
        assert_eq!(target(&win, 0, middle(line)).unwrap().1, long);
        foot::remark(&win, "\u{e946}", "short");
        assert!(target(&win, 0, middle(line)).is_none());
        // The window that shows it is made and goes with its owner.
        let shown = show(&win, r, &long)?;
        let hwnd = shown.window;
        assert!(unsafe { IsWindow(Some(hwnd)) }.as_bool());
        drop(shown);
        assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
        Ok(())
    }
}
