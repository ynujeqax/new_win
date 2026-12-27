//! One pattern for the names of several items, with every old and new name
//! side by side. The files change only after the main button.
use super::{panel::*, *};
use new_win::native::shell::rename::{Ending, Fault, Pattern, Planned, numbered, plan, suggestion};
use std::{cell::RefCell, collections::HashSet};
use windows::Win32::UI::Accessibility::NotifyWinEvent;

const WIDTH: i32 = 674;
/// One row of the table, and how many are seen without scrolling.
const ROW: i32 = 37;
const SHOWN: usize = 6;
const TABLE_TOP: i32 = 218;
/// The line that tells what is wrong.
const EXTRA: i32 = 55;
const TEXT_LABEL: i32 = 101;
const TEXT: i32 = 102;
const START_LABEL: i32 = 103;
const START: i32 = 104;
const ENDING_LABEL: i32 = 105;
const ENDING: i32 = 106;
const HINT: i32 = 108;
const OLD_LABEL: i32 = 109;
const NEW_LABEL: i32 = 110;
const TABLE: i32 = 111;
const FAILURE: i32 = 112;
const EDIT: i32 = 113;
const ENDINGS: [(Ending, &str, &str); 3] = [
    (Ending::Keep, "Keep original", "Без змін"),
    (Ending::Lower, "Lowercase", "Малі літери"),
    (Ending::Upper, "Uppercase", "Великі літери"),
];

pub struct Question<'a> {
    pub title: &'a str,
    /// The names in their order and whether each one is a folder.
    pub items: &'a [(String, bool)],
    pub icons: &'a [(&'static str, u32)],
    /// The keys of all other names in the folder.
    pub taken: &'a HashSet<String>,
}

struct Rename<'a> {
    look: Dialog,
    uk: bool,
    question: &'a Question<'a>,
    plan: RefCell<Vec<Planned>>,
    /// Fields tell about changes even before the others are there.
    ready: Cell<bool>,
    /// A failure is on screen and the window is higher.
    failed: Cell<bool>,
    /// The left button adds a number, otherwise it leads to the pattern.
    adds: Cell<bool>,
    given: Cell<Option<Vec<String>>>,
}

/// The new names, one for each item.
pub fn show(owner: HWND, uk: bool, question: &Question) -> Result<Option<Vec<String>>> {
    if cfg!(test) {
        return Ok(None);
    }
    unsafe { styled(owner, uk, question) }
}

unsafe fn styled(owner: HWND, uk: bool, question: &Question) -> Result<Option<Vec<String>>> {
    unsafe {
        let tr = |en, local| if uk { local } else { en };
        let table = ROW * question.items.len().min(SHOWN) as i32;
        let height = TABLE_TOP + table + 86;
        let state = Rename {
            look: Dialog::titled(owner, question.title, Mark::Names, height, EXTRA),
            uk,
            question,
            plan: RefCell::default(),
            ready: Cell::new(false),
            failed: Cell::new(false),
            adds: Cell::new(false),
            given: Cell::default(),
        };
        let class = w!("new_win.Rename");
        let size = (WIDTH, height);
        let panel = Panel::new(owner, class, procedure, size, &state.look, &state)?;
        let (label, kind) = (w!("STATIC"), w!("BUTTON"));
        let drawn = panel.drawn(SS_OWNERDRAW as i32);
        let edit = ES_AUTOHSCROLL as u32 | WS_TABSTOP.0;
        // Screen readers take the name of a field from the text before it.
        let text = |id, text, at| panel.child(label, text, drawn, id, at);
        text(
            TEXT_LABEL,
            tr("Name pattern", "Шаблон імені"),
            [SIDE, 70, 327, 18],
        )?;
        let first = suggestion(question.items);
        let field = panel.child(w!("EDIT"), &first, edit, TEXT, [32, 101, 306, 20])?;
        SendMessageW(field, EM_LIMITTEXT, Some(WPARAM(255)), None);
        SendMessageW(field, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        text(START_LABEL, tr("Start at", "Почати з"), [367, 70, 118, 18])?;
        let number = edit | ES_NUMBER as u32;
        let start = panel.child(w!("EDIT"), "01", number, START, [376, 101, 97, 20])?;
        SendMessageW(start, EM_LIMITTEXT, Some(WPARAM(9)), None);
        let name = tr("Extension", "Розширення");
        text(ENDING_LABEL, name, [502, 70, 149, 18])?;
        let endings: Vec<_> = ENDINGS.iter().map(|e| tr(e.1, e.2)).collect();
        panel.list(&state.look, ENDING, [502, 92, 149], &endings)?;
        let hint = tr(
            "[NN] adds a two-digit sequence number",
            "[NN] додає порядковий номер із двох цифр",
        );
        text(HINT, hint, [SIDE, 144, 628, 18])?;
        let name = tr("Original name", "Поточне ім’я");
        text(OLD_LABEL, name, [SIDE, 188, 281, 18])?;
        text(NEW_LABEL, tr("Preview", "Нове ім’я"), [339, 188, 280, 18])?;
        let at = [16, TABLE_TOP, 642, table];
        let more = question.items.len() > SHOWN;
        panel.rows(&state.look, TABLE, at, (ROW, more))?;
        let below = TABLE_TOP + table + 24;
        let failure = text(FAILURE, "", [SIDE, below, 628, 20])?;
        let _ = ShowWindow(failure, SW_HIDE);
        let icon = panel.drawn(BS_OWNERDRAW) | WS_TABSTOP.0;
        // Its mark stands under the fields.
        let at = [QUIET, height - ANSWERS, 190, 34];
        let add = panel.child(kind, "", icon, EDIT, at)?;
        let main = format!("{} {}", tr("Rename", "Перейменувати"), question.items.len());
        let names = [tr("Cancel", "Скасувати"), &main, tr("Close", "Закрити")];
        let mut buttons = panel.footer(&state.look, names)?;
        buttons.push(add);
        state.ready.set(true);
        state.update(panel.handle());
        panel.run(field, |hwnd| {
            state
                .look
                .listen(hwnd, &buttons, |msg| state.key(hwnd, &buttons, msg));
        });
        Ok(state.given.take())
    }
}

impl Rename<'_> {
    fn child(&self, hwnd: HWND, id: i32) -> HWND {
        unsafe { GetDlgItem(Some(hwnd), id) }.unwrap_or_default()
    }

    fn tr(&self, en: &'static str, uk: &'static str) -> &'static str {
        if self.uk { uk } else { en }
    }

    unsafe fn key(&self, hwnd: HWND, buttons: &[HWND], msg: &MSG) -> bool {
        let held = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.0.into()) } < 0;
        let focus = self.look.focus.get();
        let fields = [TEXT, START].map(|id| self.child(hwnd, id));
        let open = focus == self.child(hwnd, ENDING)
            && unsafe { SendMessageW(focus, CB_GETDROPPEDSTATE, None, None) }.0 != 0;
        unsafe {
            match VIRTUAL_KEY(msg.wParam.0 as u16) {
                // An open list takes them to close.
                VK_ESCAPE | VK_RETURN if open => return false,
                VK_ESCAPE => self.look.answer.set(Some(false)),
                // The key that opened the window may still be held down.
                VK_RETURN if msg.lParam.0 & (1 << 30) != 0 => {}
                VK_RETURN if buttons.contains(&focus) => {
                    SendMessageW(focus, BM_CLICK, None, None);
                }
                VK_RETURN => self.submit(hwnd),
                VK_TAB => {
                    if let Ok(next) = GetNextDlgTabItem(hwnd, Some(focus), held(VK_SHIFT)) {
                        self.enter(next, fields.contains(&next));
                    }
                }
                VK_A if fields.contains(&focus) && held(VK_CONTROL) && !held(VK_MENU) => {
                    self.enter(focus, true);
                }
                _ => return false,
            }
        }
        true
    }

    fn enter(&self, field: HWND, all: bool) {
        unsafe {
            let _ = SetFocus(Some(field));
            if all {
                SendMessageW(field, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            }
        }
    }

    /// Shows what the fields would do.
    fn update(&self, hwnd: HWND) {
        if !self.ready.get() {
            return;
        }
        let text = unsafe { text_of(self.child(hwnd, TEXT)) };
        let start = unsafe { text_of(self.child(hwnd, START)) };
        let number = start.trim().parse();
        let ending = ENDINGS[picked(self.child(hwnd, ENDING)).min(2)].0;
        let items = self.question.items;
        let pattern = Pattern {
            text: &text,
            start: *number.as_ref().unwrap_or(&1),
            ending,
        };
        let new = plan(items, pattern, self.question.taken);
        let mut faults = new.iter().filter_map(|row| row.fault);
        let first = faults.next();
        let many = 1 + faults.filter(|fault| Some(*fault) == first).count();
        let failure = match first {
            Some(fault) => self.explain(fault, many),
            None if number.is_err() => self
                .tr(
                    "Enter the number of the first item",
                    "Введіть номер для першого об’єкта",
                )
                .into(),
            None => String::new(),
        };
        let same = new.iter().zip(items).all(|(row, old)| row.name == old.0);
        self.adds.set(first == Some(Fault::Same));
        *self.plan.borrow_mut() = new;
        self.fill(hwnd);
        self.say(hwnd, &failure);
        let left = if self.adds.get() {
            self.tr("Add sequence", "Додати номер")
        } else {
            self.tr("Edit pattern", "Змінити шаблон")
        };
        unsafe {
            let _ = EnableWindow(self.child(hwnd, IDOK.0), failure.is_empty() && !same);
            let button = self.child(hwnd, EDIT);
            let _ = SetWindowTextW(button, &HSTRING::from(left));
            let wide = self.look.wide(self.look.theme.strong, left) + 55;
            let size = [wide, 34].map(|v| self.look.px(v));
            let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW;
            let _ = SetWindowPos(button, None, 0, 0, size[0], size[1], flags);
            let _ = InvalidateRect(Some(button), None, false);
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }

    /// The rows are drawn from the plan. Their texts are for screen readers.
    fn fill(&self, hwnd: HWND) {
        let list = self.child(hwnd, TABLE);
        let send = |msg, w: usize, l: isize| unsafe {
            SendMessageW(list, msg, Some(WPARAM(w)), Some(LPARAM(l))).0
        };
        let plan = self.plan.borrow();
        let (top, row) = (send(LB_GETTOPINDEX, 0, 0), send(LB_GETCURSEL, 0, 0));
        send(WM_SETREDRAW, 0, 0);
        send(LB_RESETCONTENT, 0, 0);
        for (new, (old, _)) in plan.iter().zip(self.question.items) {
            let mut text = format!("{old} → {}", new.name);
            if let Some(fault) = new.fault {
                text += &format!(": {}", self.reason(fault));
            }
            let text = HSTRING::from(text);
            send(LB_ADDSTRING, 0, text.as_ptr() as isize);
        }
        // The first row that is wrong should be seen.
        let wrong = plan.iter().position(|row| row.fault.is_some());
        let top = wrong.map_or(top.max(0), |n| n as isize);
        send(LB_SETTOPINDEX, top as usize, 0);
        send(LB_SETCURSEL, row.max(0) as usize, 0);
        if wrong.is_none() {
            send(LB_SETTOPINDEX, top as usize, 0);
        }
        send(WM_SETREDRAW, 1, 0);
        let _ = unsafe { InvalidateRect(Some(list), None, false) };
    }

    /// In a row, after the name.
    fn reason(&self, fault: Fault) -> &'static str {
        match fault {
            Fault::Empty => self.tr("no name", "немає імені"),
            Fault::Invalid => self.tr("not allowed", "недопустиме"),
            Fault::Reserved => self.tr("reserved", "зарезервоване"),
            Fault::Same => self.tr("repeats", "повторюється"),
            Fault::Taken => self.tr("already exists", "уже є в папці"),
            Fault::Circle => self.tr("still in use", "ще зайняте"),
        }
    }

    fn explain(&self, fault: Fault, many: usize) -> String {
        match (fault, self.uk) {
            (Fault::Empty, _) => self
                .tr("Enter a pattern for the names", "Введіть шаблон імені")
                .into(),
            (Fault::Invalid, false) => {
                "A name can have up to 255 characters, without \\ / : * ? \" < > |".into()
            }
            (Fault::Invalid, true) => {
                "Ім’я може мати до 255 символів, без \\ / : * ? \" < > |".into()
            }
            (Fault::Reserved, _) => self
                .tr(
                    "Windows reserves this name for a device. Choose another one.",
                    "Windows зберігає це ім’я для пристрою. Виберіть інше.",
                )
                .into(),
            (Fault::Same, false) => {
                format!("{many} items would have the same name. Add a number to continue.")
            }
            (Fault::Same, true) => {
                format!("Об’єктів з однаковим ім’ям: {many}. Додайте номер, щоб продовжити.")
            }
            (Fault::Taken, false) => {
                format!("Names already taken in this folder: {many}. Change the pattern or start.")
            }
            (Fault::Taken, true) => {
                format!("Імена, які вже є в папці: {many}. Змініть шаблон або перший номер.")
            }
            (Fault::Circle, _) => self
                .tr(
                    "The items would have to swap names. Change the pattern or start.",
                    "Об’єктам довелося б помінятися іменами. Змініть шаблон або перший номер.",
                )
                .into(),
        }
    }

    fn say(&self, hwnd: HWND, failure: &str) {
        let failed = !failure.is_empty();
        let line = self.child(hwnd, FAILURE);
        unsafe {
            if text_of(line) == failure {
                return;
            }
            let _ = SetWindowTextW(line, &HSTRING::from(failure));
            let _ = InvalidateRect(Some(line), None, false);
            if self.failed.replace(failed) != failed {
                let _ = ShowWindow(line, if failed { SW_SHOWNA } else { SW_HIDE });
                let by = self.look.px(EXTRA) * if failed { 1 } else { -1 };
                self.look.grow(hwnd, by, &[EDIT, IDCANCEL.0, IDOK.0]);
            }
            if failed {
                NotifyWinEvent(EVENT_SYSTEM_ALERT, line, OBJID_CLIENT.0, 0);
            }
        }
    }

    fn submit(&self, hwnd: HWND) {
        if !unsafe { IsWindowEnabled(self.child(hwnd, IDOK.0)) }.as_bool() {
            // Back to what has to be corrected.
            let wrong = self.plan.borrow().iter().any(|row| row.fault.is_some());
            let field = if wrong || !self.failed.get() {
                TEXT
            } else {
                START
            };
            return self.enter(self.child(hwnd, field), true);
        }
        let names = self.plan.borrow().iter().map(|r| r.name.clone()).collect();
        self.given.set(Some(names));
        self.look.answer.set(Some(true));
    }

    fn correct(&self, hwnd: HWND) {
        let field = self.child(hwnd, TEXT);
        if self.adds.get() {
            let text = numbered(unsafe { text_of(field) }.trim());
            let _ = unsafe { SetWindowTextW(field, &HSTRING::from(text)) };
        }
        self.enter(field, true);
    }

    fn paint(&self, dc: HDC, hwnd: HWND, w: i32) {
        self.look.paint(dc, w);
        let px = |v| self.look.px(v);
        let focus = unsafe { GetFocus() };
        let ring = |id| (focus == self.child(hwnd, id)).then_some(accent());
        let wrong = self.plan.borrow().iter().any(|row| row.fault.is_some());
        let pattern = if wrong { Some(FAULT) } else { ring(TEXT) };
        self.look.field(dc, [SIDE, 92, 327], pattern);
        self.look.field(dc, [367, 92, 118], ring(START));
        let rule = RECT {
            left: px(SIDE),
            top: px(TABLE_TOP - 3),
            right: px(WIDTH - SIDE),
            bottom: px(TABLE_TOP - 3) + px(1),
        };
        ink::rounded(dc, rule, 0, theme::rgba(theme::shade::LINE));
        self.look.list_bar(dc, w);
    }

    unsafe fn row(&self, item: &DRAWITEMSTRUCT) {
        let plan = self.plan.borrow();
        let n = item.itemID as usize;
        let (Some(new), Some((old, _))) = (plan.get(n), self.question.items.get(n)) else {
            return;
        };
        if item.itemAction == ODA_FOCUS {
            return;
        }
        let r = item.rcItem;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let px = |v| self.look.px(v);
        let mut at = POINT::default();
        let _ = unsafe { OffsetWindowOrgEx(item.hDC, -r.left, -r.top, Some(&mut at)) };
        buffered(item.hDC, (w, h), |dc| {
            self.look.background(dc, px(TABLE_TOP) + r.top, (w, h));
            let t = &self.look.theme;
            let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
            let part = |left: i32, right: i32| RECT {
                left: px(left),
                top: 0,
                right: px(right),
                bottom: h,
            };
            if let Some((glyph, tint)) = self.question.icons.get(n) {
                let tint = theme::rgb(*tint);
                // Right under the first letter of the caption.
                ink::text(dc, part(3, 27), glyph, t.symbol, tint, line | DT_CENTER);
            }
            ink::text(dc, part(42, 262), old, t.body, t.text, line);
            let soft = theme::rgb(MUTED);
            let (arrow, faint) = ((t.small_symbol, px(15)), theme::rgb(0xaeaeae));
            ink::mark(dc, part(272, 288), "\u{e72a}", arrow, faint, DT_CENTER);
            let (color, mark) = match new.fault {
                Some(_) => (theme::rgb(FAULT), "\u{e783}"),
                None if new.name == *old => (soft, ""),
                None => (theme::rgb(GOOD), "\u{e73e}"),
            };
            // The same name for all is told below the table.
            let reason = new.fault.filter(|fault| *fault != Fault::Same);
            let reason = reason.map_or("", |fault| self.reason(fault));
            let wide = ink::measure(t.small, reason).map_or(0, |(w, _)| w);
            let mut name = part(323, 600);
            if wide > 0 {
                name.right -= wide + px(10);
                let side = part(480, 600);
                ink::text(dc, side, reason, t.small, soft, line | DT_RIGHT);
            }
            ink::text(dc, name, &new.name, t.strong, color, line);
            let font = (t.symbol, px(16));
            ink::mark(dc, part(619, 635), mark, font, color, DT_CENTER);
            if current(item) {
                let ring = RECT {
                    left: 0,
                    top: px(1),
                    right: w,
                    bottom: h - px(1),
                };
                ink::ring(dc, ring, px(12), px(2), theme::rgb(accent()));
            }
        });
        let _ = unsafe { SetWindowOrgEx(item.hDC, at.x, at.y, None) };
    }

    unsafe fn label(&self, dc: HDC, item: &DRAWITEMSTRUCT) {
        let t = &self.look.theme;
        let (font, color) = match item.CtlID as i32 {
            FAILURE => (t.strong, FAULT),
            HINT => (t.note, MUTED),
            _ => (t.small, MUTED),
        };
        let left = DRAW_TEXT_FORMAT(0);
        unsafe { self.look.line(dc, item, font, color, left) };
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Rename;
        let Some(d) = state.as_ref() else {
            return DefWindowProcW(hwnd, msg, w, l);
        };
        // High contrast leaves all of the drawing to Windows.
        let contrast = d.look.theme.contrast;
        match msg {
            WM_ERASEBKGND if !contrast => return LRESULT(1),
            WM_PAINT if !contrast => return crate::surface::whole::paint(hwnd),
            WM_PRINTCLIENT if !contrast => {
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                d.paint(HDC(w.0 as *mut _), hwnd, r.right);
            }
            WM_DRAWITEM => {
                let item = &*(l.0 as *const DRAWITEMSTRUCT);
                let size = (item.rcItem.right, item.rcItem.bottom);
                match item.CtlID as i32 {
                    ENDING => d.look.list_row(item),
                    TABLE => d.row(item),
                    id => buffered(item.hDC, size, |dc| match id {
                        CLOSE => d.look.close(dc, item),
                        EDIT => {
                            let mark = if d.adds.get() { "\u{f146}" } else { "\u{e70f}" };
                            d.look.answer(dc, item, Face::Quiet, mark)
                        }
                        id if id == IDOK.0 || id == IDCANCEL.0 => d.look.button(dc, item),
                        _ => d.label(dc, item),
                    }),
                }
                return LRESULT(1);
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX if !contrast => {
                let dc = HDC(w.0 as *mut _);
                SetTextColor(dc, d.look.theme.text);
                SetBkColor(dc, theme::rgb(FIELD_COLOR));
                SetDCBrushColor(dc, theme::rgb(FIELD_COLOR));
                return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
            }
            WM_COMMAND => {
                let code = (w.0 >> 16) as u32;
                match (w.0 & 0xffff) as i32 {
                    TEXT | START if code == EN_CHANGE => d.update(hwnd),
                    TEXT | START if code == EN_SETFOCUS || code == EN_KILLFOCUS => {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    ENDING if code == CBN_SELCHANGE => d.update(hwnd),
                    EDIT if code == BN_CLICKED => d.correct(hwnd),
                    id if code == BN_CLICKED && id == IDOK.0 => d.submit(hwnd),
                    id if code == BN_CLICKED && (id == IDCANCEL.0 || id == CLOSE) => {
                        d.look.answer.set(Some(false))
                    }
                    _ => {}
                }
            }
            WM_SETFOCUS => {
                let _ = SetFocus(Some(d.look.focus.get()));
            }
            WM_CLOSE | WM_DESTROY => {
                if d.look.answer.get().is_none() {
                    d.look.answer.set(Some(false));
                }
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}
