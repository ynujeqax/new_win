//! The question before something happens to a process: which one is meant, what
//! may go wrong and, when more than one ends, all of them.
use super::{panel::*, *};
use new_win::native::shell::{Icon, file_icons};
use std::{
    cell::OnceCell,
    path::Path,
    sync::mpsc::{Receiver, TryRecvError, channel},
    time::Duration,
};
use windows::Win32::UI::Accessibility::NotifyWinEvent;

const WIDTH: i32 = 510;
const ABOUT: i32 = 101;
const CARD: i32 = 102;
const MORE: i32 = 103;
const LIST: i32 = 104;
const WARNING: i32 = 105;
const ABOUT_AT: [i32; 4] = [23, 66, 464, 22];
const SECOND_AT: [i32; 4] = [23, 95, 464, 22];
const CARD_AT: [i32; 4] = [23, 102, 464, 58];
const MORE_AT: [i32; 4] = [23, 167, 464, 28];
const LIST_TOP: i32 = 199;
const ROW: i32 = 28;
/// Rows of the open list. More of them scroll.
const ROWS: usize = 6;
const POLL: usize = 1;
/// The question waits this long for the icon, so that it mostly comes whole.
const SOON: Duration = Duration::from_millis(60);

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// Work can be lost.
    Danger,
    Care,
    Calm,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub name: String,
    pub pid: u32,
    pub started: u64,
}

pub struct Question<'a> {
    pub title: String,
    pub about: String,
    pub image: Option<&'a Path>,
    /// Without a name there is no card, only `side` as one more sentence.
    pub name: &'a str,
    /// Its window, so that two copies of a program can be told apart.
    pub window: String,
    /// Its number, or how many there are.
    pub side: String,
    /// Everything that ends, when that is more than one process.
    pub members: &'a [Member],
    pub open: bool,
    /// What may go wrong and what to do about it.
    pub warning: [&'a str; 2],
    pub kind: Kind,
    pub action: &'a str,
    /// What no means, when that is more than to cancel.
    pub refuse: Option<&'a str>,
}

impl<'a> Question<'a> {
    fn refusal(&self, uk: bool) -> &'a str {
        self.refuse
            .unwrap_or(if uk { "Скасувати" } else { "Cancel" })
    }

    /// All of it in one text, for high contrast and the clipboard.
    fn text(&self, uk: bool, limit: usize) -> String {
        let mut lines = vec![self.about.clone()];
        if !self.name.is_empty() {
            lines.extend([String::new(), self.name.to_owned()]);
        }
        if !self.window.is_empty() {
            lines.push(self.window.clone());
        }
        lines.push(self.side.clone());
        if !self.members.is_empty() {
            lines.push(String::new());
            let shown = self.members.iter().take(limit);
            lines.extend(shown.map(|m| format!("{}   ·   PID {}", m.name, m.pid)));
            let rest = self.members.len().saturating_sub(limit);
            if rest > 0 {
                let more = if uk { "і ще:" } else { "and more:" };
                lines.push(format!("{more} {rest}"));
            }
        }
        lines.push(String::new());
        lines.extend(self.warning.map(str::to_owned));
        lines.join("\n")
    }
}

struct Asking<'a> {
    look: Dialog,
    uk: bool,
    question: &'a Question<'a>,
    open: Cell<bool>,
    icon: OnceCell<Option<Surface>>,
    icons: Option<Receiver<Option<Icon>>>,
}

/// True only for an explicit choice of the action.
pub fn show(owner: HWND, uk: bool, question: &Question) -> bool {
    #[cfg(test)]
    if super::tests::agreed(owner, &question.title) {
        return true;
    }
    if cfg!(test) || !unsafe { IsWindowVisible(owner) }.as_bool() {
        return false;
    }
    if !theme::Theme::high_contrast()
        && let Ok(answer) = unsafe { styled(owner, uk, question) }
    {
        return answer;
    }
    super::show(
        Some(owner),
        &Message {
            title: &question.title,
            // shortcut: the box of Windows does not scroll, so a long list is
            // cut there. Draw the panel in system colours if that is too little.
            body: &question.text(uk, 20),
            note: "",
            mark: match question.kind {
                Kind::Danger => Mark::Warning,
                _ => Mark::Question,
            },
            action: Some(Action {
                label: question.action,
                danger: question.kind == Kind::Danger,
            }),
            dismiss: question.refusal(uk),
        },
    )
}

unsafe fn styled(owner: HWND, uk: bool, question: &Question) -> Result<bool> {
    let tr = |en, local| if uk { local } else { en };
    let many = !question.members.is_empty();
    let list = question.members.len().min(ROWS) as i32 * ROW;
    let warning = match (many, question.open) {
        (false, _) if question.name.is_empty() => 143,
        (false, _) => 179,
        (_, false) => 213,
        _ => 219 + list,
    };
    let (width, height) = match question.name.is_empty() {
        true => (495, warning + 164),
        false => (WIDTH, warning + 154),
    };
    let mut look = Dialog::titled(
        owner,
        &question.title,
        Mark::Warning,
        height,
        ROWS as i32 * ROW + 6,
    );
    look.main = match question.kind {
        Kind::Danger => Face::Danger,
        Kind::Care => Face::Care,
        Kind::Calm => Face::Action,
    };
    if question.name.is_empty() {
        look.sign = "\u{ea18}";
    }
    // A program on a drive that does not answer must not hold the question.
    let icons = question.image.map(|path| {
        let (sender, icons) = channel();
        let (path, side) = (path.to_owned(), look.px(24));
        std::thread::spawn(move || {
            let icon = file_icons(&[path], side).pop().and_then(|(_, icon)| icon);
            let _ = sender.send(icon);
        });
        icons
    });
    let state = Asking {
        look,
        uk,
        question,
        open: Cell::new(question.open),
        icon: OnceCell::new(),
        icons,
    };
    let look = &state.look;
    unsafe {
        let class = w!("new_win.Process");
        let size = (width, height);
        let panel = Panel::new(owner, class, procedure, size, look, &state)?;
        let (text, kind) = (w!("STATIC"), w!("BUTTON"));
        let drawn = SS_OWNERDRAW;
        panel.child(text, &question.about, drawn, ABOUT, ABOUT_AT)?;
        let card = [question.name, &question.window, &question.side];
        let card: Vec<_> = card.into_iter().filter(|part| !part.is_empty()).collect();
        let at = if question.name.is_empty() {
            SECOND_AT
        } else {
            CARD_AT
        };
        panel.child(text, &card.join(", "), drawn, CARD, at)?;
        let button = BS_OWNERDRAW as u32 | WS_TABSTOP.0;
        let mut more = None;
        if many {
            more = Some(panel.child(kind, &state.more(), button, MORE, MORE_AT)?);
            let at = [CARD_AT[0], LIST_TOP, CARD_AT[2], list];
            let more = question.members.len() > ROWS;
            let rows = panel.rows(look, LIST, at, (ROW, more))?;
            for member in question.members {
                let line = HSTRING::from(format!("{}, PID {}", member.name, member.pid));
                let line = LPARAM(line.as_ptr() as isize);
                SendMessageW(rows, LB_ADDSTRING, None, Some(line));
            }
            SendMessageW(rows, LB_SETCURSEL, Some(WPARAM(0)), None);
            if !question.open {
                let _ = ShowWindow(rows, SW_HIDE);
            }
        }
        let note = question.warning.join("\n");
        let at = [CARD_AT[0], warning, width - 2 * CARD_AT[0], NOTE];
        panel.child(text, &note, drawn, WARNING, at)?;
        let names = [
            question.refusal(uk),
            question.action,
            tr("Close", "Закрити"),
        ];
        let mut buttons = panel.footer(look, names)?;
        let _ = EnableWindow(buttons[1], true);
        let cancel = buttons[0];
        buttons.extend(more);
        if let Some(icons) = &state.icons {
            if let Ok(icon) = icons.recv_timeout(SOON) {
                let _ = state.icon.set(icon.as_ref().and_then(Surface::from_icon));
            } else {
                SetTimer(Some(panel.handle()), POLL, 20, None);
            }
        }
        if question.kind == Kind::Danger {
            let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONWARNING);
        }
        panel.run(cancel, |hwnd| {
            look.listen(hwnd, &buttons, |msg| state.key(hwnd, &buttons, msg));
        });
    }
    Ok(state.look.answer.get() == Some(true))
}

impl Asking<'_> {
    fn child(&self, hwnd: HWND, id: i32) -> HWND {
        unsafe { GetDlgItem(Some(hwnd), id) }.unwrap_or_default()
    }

    fn more(&self) -> String {
        let text = match (self.open.get(), self.uk) {
            (true, false) => "Hide the list",
            (true, true) => "Сховати перелік",
            (false, false) => "Show all processes",
            (false, true) => "Показати всі процеси",
        };
        format!("{text} ({})", self.question.members.len())
    }

    unsafe fn unfold(&self, hwnd: HWND) {
        let open = !self.open.get();
        self.open.set(open);
        let list = self.child(hwnd, LIST);
        let by = self.question.members.len().min(ROWS) as i32 * ROW + 6;
        let by = self.look.px(if open { by } else { -by });
        unsafe {
            let more = self.child(hwnd, MORE);
            let text = HSTRING::from(self.more());
            let _ = crate::surface::whole::hold(|| SetWindowTextW(more, &text));
            // It comes on screen together with the room for it.
            let show = if open { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
            let still = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW;
            let _ = SetWindowPos(list, None, 0, 0, 0, 0, still | show);
            self.look.grow(hwnd, by, &[WARNING, IDCANCEL.0, IDOK.0]);
            NotifyWinEvent(EVENT_OBJECT_NAMECHANGE, more, OBJID_CLIENT.0, 0);
        }
    }

    /// The icon comes from another thread.
    unsafe fn receive(&self, hwnd: HWND) {
        let icon = match self.icons.as_ref().map(Receiver::try_recv) {
            Some(Err(TryRecvError::Empty)) => return,
            Some(Ok(icon)) => icon.as_ref().and_then(Surface::from_icon),
            _ => None,
        };
        let _ = self.icon.set(icon);
        unsafe {
            let _ = KillTimer(Some(hwnd), POLL);
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }

    unsafe fn key(&self, hwnd: HWND, buttons: &[HWND], msg: &MSG) -> bool {
        let focus = self.look.focus.get();
        let on_button = buttons.contains(&focus);
        unsafe {
            let held = |key: VIRTUAL_KEY| GetKeyState(key.0.into()) < 0;
            match VIRTUAL_KEY(msg.wParam.0 as u16) {
                VK_ESCAPE => self.look.answer.set(Some(false)),
                // The key that opened the question may still be held down.
                VK_RETURN if msg.lParam.0 & (1 << 30) != 0 => {}
                VK_RETURN if on_button => {
                    SendMessageW(focus, BM_CLICK, None, None);
                }
                key @ (VK_TAB | VK_LEFT | VK_RIGHT) if key == VK_TAB || on_button => {
                    let back = key == VK_LEFT || key == VK_TAB && held(VK_SHIFT);
                    if let Ok(next) = GetNextDlgTabItem(hwnd, Some(focus), back) {
                        let _ = SetFocus(Some(next));
                    }
                }
                VK_C if held(VK_CONTROL) => {
                    let text = self.question.text(self.uk, usize::MAX);
                    let text = format!("{}\n\n{text}", self.question.title);
                    let _ = crate::clipboard::copy(hwnd, &text);
                }
                _ => return false,
            }
        }
        true
    }

    fn paint(&self, dc: HDC, w: i32) {
        let px = |v| self.look.px(v);
        let icon = match self.icon.get() {
            _ if self.question.name.is_empty() => Some(("\u{e83d}", accent())),
            Some(Some(_)) => None,
            None if self.icons.is_some() => None,
            _ => Some(("\u{ecaa}", MUTED)),
        };
        self.look.frame(dc, w, icon);
        if let Some(Some(icon)) = self.icon.get() {
            let area = RECT {
                left: px(21),
                top: px(21),
                right: px(45),
                bottom: px(45),
            };
            icon.centred(dc, area);
        }
        self.look.list_bar(dc, w);
    }

    fn card(&self, dc: HDC, (w, h): (i32, i32)) {
        let look = &self.look;
        let px = |v| look.px(v);
        let t = &look.theme;
        look.background(dc, px(CARD_AT[1]), (w, h));
        let all = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        let edge = theme::rgba(theme::shade::LINE);
        ink::framed(dc, all, px(18), theme::rgba(theme::shade::CARD), edge);
        let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        let muted = theme::rgb(MUTED);
        let number = &self.question.side;
        let wide = ink::measure(t.strong, number).map_or(0, |(w, _)| w);
        let side = RECT {
            right: w - px(18),
            ..all
        };
        ink::text(dc, side, number, t.strong, muted, line | DT_RIGHT);
        let row = |top, height| RECT {
            left: px(15),
            top: px(top),
            right: w - wide - px(34),
            bottom: px(top + height),
        };
        let window = &self.question.window;
        let name = row(if window.is_empty() { 19 } else { 9 }, 20);
        ink::text(dc, name, self.question.name, t.value, t.text, line);
        ink::text(dc, row(30, 18), window, t.note, muted, line);
    }

    /// Opens and closes the list.
    fn toggle(&self, dc: HDC, item: &DRAWITEMSTRUCT, (w, h): (i32, i32)) {
        let look = &self.look;
        let px = |v| look.px(v);
        let t = &look.theme;
        look.background(dc, px(MORE_AT[1]), (w, h));
        let label = unsafe { text_of(item.hwndItem) };
        let wide = ink::measure(t.small, &label).map_or(0, |(w, _)| w);
        let area = RECT {
            left: 0,
            top: 0,
            right: (wide + px(46)).min(w),
            bottom: h,
        };
        if look.hot.get() == item.hwndItem {
            ink::rounded(dc, area, px(14), theme::rgba(theme::shade::HOVER));
        }
        if focused(item) {
            ink::ring(dc, area, px(14), px(2), theme::rgb(accent()));
        }
        let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
        let accent = theme::rgb(accent());
        let mark = if self.open.get() {
            "\u{e70e}"
        } else {
            "\u{e70d}"
        };
        let icon = RECT {
            left: px(8),
            right: px(28),
            ..area
        };
        ink::text(dc, icon, mark, t.small_symbol, accent, line | DT_CENTER);
        let text = RECT {
            left: px(34),
            ..area
        };
        ink::text(dc, text, &label, t.small, accent, line);
    }

    unsafe fn row(&self, item: &DRAWITEMSTRUCT) {
        let Some(member) = self.question.members.get(item.itemID as usize) else {
            return;
        };
        if item.itemAction == ODA_FOCUS {
            return;
        }
        let r = item.rcItem;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let look = &self.look;
        let px = |v| look.px(v);
        let mut at = POINT::default();
        let _ = unsafe { OffsetWindowOrgEx(item.hDC, -r.left, -r.top, Some(&mut at)) };
        buffered(item.hDC, (w, h), |dc| {
            look.background(dc, px(LIST_TOP) + r.top, (w, h));
            let t = &look.theme;
            let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
            let all = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            let pid = format!("PID {}", member.pid);
            let wide = ink::measure(t.small, &pid).map_or(0, |(w, _)| w);
            let side = RECT {
                right: w - px(18),
                ..all
            };
            ink::text(dc, side, &pid, t.small, theme::rgb(MUTED), line | DT_RIGHT);
            let name = RECT {
                left: px(15),
                right: side.right - wide - px(16),
                ..all
            };
            ink::text(dc, name, &member.name, t.body, t.text, line);
            if current(item) {
                ink::ring(dc, all, px(12), px(2), theme::rgb(accent()));
            }
        });
        let _ = unsafe { SetWindowOrgEx(item.hDC, at.x, at.y, None) };
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Asking;
        let Some(d) = state.as_ref() else {
            return DefWindowProcW(hwnd, msg, w, l);
        };
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => return crate::surface::whole::paint(hwnd),
            WM_PRINTCLIENT => {
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                d.paint(HDC(w.0 as *mut _), r.right);
            }
            WM_DRAWITEM => {
                let item = &*(l.0 as *const DRAWITEMSTRUCT);
                let size = (item.rcItem.right, item.rcItem.bottom);
                if item.CtlID as i32 == LIST {
                    d.row(item);
                    return LRESULT(1);
                }
                buffered(item.hDC, size, |dc| match item.CtlID as i32 {
                    ABOUT => {
                        let t = &d.look.theme;
                        let (font, color) = if d.question.name.is_empty() {
                            (t.medium, 0xf2f2f2)
                        } else {
                            (t.body, 0xdfdfdf)
                        };
                        let left = DRAW_TEXT_FORMAT(0);
                        d.look.line(dc, item, font, color, left)
                    }
                    CARD if d.question.name.is_empty() => {
                        let (font, left) = (d.look.theme.body, DRAW_TEXT_FORMAT(0));
                        d.look.line(dc, item, font, MUTED, left)
                    }
                    CARD => d.card(dc, size),
                    WARNING => {
                        let color = match d.question.kind {
                            Kind::Calm => accent(),
                            _ => 0xffca89,
                        };
                        d.look.background(dc, top_of(item.hwndItem), size);
                        d.look.caution(dc, item.rcItem, d.question.warning, color)
                    }
                    MORE => d.toggle(dc, item, size),
                    CLOSE => d.look.close(dc, item),
                    _ => d.look.button(dc, item),
                });
                return LRESULT(1);
            }
            WM_TIMER => d.receive(hwnd),
            WM_COMMAND if (w.0 >> 16) as u32 == BN_CLICKED => match (w.0 & 0xffff) as i32 {
                id if id == IDOK.0 => d.look.answer.set(Some(true)),
                id if id == IDCANCEL.0 || id == CLOSE => d.look.answer.set(Some(false)),
                MORE => d.unfold(hwnd),
                _ => {}
            },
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
