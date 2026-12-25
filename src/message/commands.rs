//! Which commands of other programs the menus of Files show. The switches are
//! a draft until it is saved, and the preview of the menu starts nothing.
use super::{panel::*, *};
use crate::popup::{self, Place, Row};
use std::cell::RefCell;

const WIDTH: i32 = 568;
const TOP: i32 = 151;
const ROW: i32 = 64;
/// The heights over and under the rows.
const REST: i32 = 268;
/// A row goes over the margin on both sides, and what is in it stands on it.
const ROW_LEFT: i32 = 16;
const SHOWN: usize = 6;
const PREVIEW: i32 = 120;
const FIRST: i32 = 200;

pub struct Item {
    pub name: String,
    /// Its program and where it is shown.
    pub about: String,
    pub icon: Option<Surface>,
    /// Stands in place of a missing icon.
    pub mark: &'static str,
    pub visible: bool,
}

pub struct Question<'a> {
    pub items: &'a [Item],
    /// The rows of a menu with the given switches.
    pub menu: &'a dyn Fn(&[bool]) -> Vec<Row>,
}

struct Commands<'a> {
    look: Dialog,
    uk: bool,
    question: &'a Question<'a>,
    draft: RefCell<Vec<bool>>,
    /// The first row on screen.
    top: Cell<usize>,
    wheel: Cell<i32>,
}

/// The new switches, one for each command.
pub fn show(owner: HWND, uk: bool, question: &Question) -> Result<Option<Vec<bool>>> {
    if cfg!(test) {
        return Ok(None);
    }
    unsafe { styled(owner, uk, question) }
}

unsafe fn styled(owner: HWND, uk: bool, question: &Question) -> Result<Option<Vec<bool>>> {
    unsafe {
        let tr = |en, local| if uk { local } else { en };
        let shown = question.items.len().clamp(1, SHOWN) as i32;
        let height = REST + ROW * shown;
        let title = tr("Commands in the menu", "Команди в меню");
        let state = Commands {
            look: Dialog::titled(owner, title, Mark::Menu, height, 0),
            uk,
            question,
            draft: RefCell::new(question.items.iter().map(|i| i.visible).collect()),
            top: Cell::new(0),
            wheel: Cell::new(0),
        };
        let class = w!("new_win.Commands");
        let size = (WIDTH, height);
        let panel = Panel::new(owner, class, procedure, size, &state.look, &state)?;
        let kind = w!("BUTTON");
        let check = BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0;
        for (n, item) in question.items.iter().enumerate() {
            let name = format!("{}, {}", item.name, item.about);
            let at = [ROW_LEFT, TOP, WIDTH - 2 * ROW_LEFT, ROW];
            let row = panel.child(kind, &name, check, FIRST + n as i32, at)?;
            let on = WPARAM(usize::from(item.visible));
            SendMessageW(row, BM_SETCHECK, Some(on), None);
        }
        let button = panel.drawn(BS_OWNERDRAW) | WS_TABSTOP.0;
        let name = tr("Preview menu", "Переглянути меню");
        let wide = state.look.wide(state.look.theme.strong, name) + 32;
        let at = [QUIET, height - ANSWERS, wide, 34];
        let preview = panel.child(kind, name, button, PREVIEW, at)?;
        let names = [
            tr("Cancel", "Скасувати"),
            tr("Save", "Зберегти"),
            tr("Close", "Закрити"),
        ];
        let mut buttons = panel.footer(&state.look, names)?;
        buttons.push(preview);
        let _ = EnableWindow(state.child(panel.handle(), IDOK.0), true);
        state.scroll(panel.handle(), 0);
        let first = if question.items.is_empty() {
            buttons[0]
        } else {
            state.child(panel.handle(), FIRST)
        };
        panel.run(first, |hwnd| {
            state
                .look
                .listen(hwnd, &buttons, |msg| state.key(hwnd, &buttons, msg));
        });
        let saved = state.look.answer.get() == Some(true);
        Ok(saved.then(|| state.draft.take()))
    }
}

impl Commands<'_> {
    fn child(&self, hwnd: HWND, id: i32) -> HWND {
        unsafe { GetDlgItem(Some(hwnd), id) }.unwrap_or_default()
    }

    fn tr(&self, en: &'static str, uk: &'static str) -> &'static str {
        if self.uk { uk } else { en }
    }

    fn count(&self) -> usize {
        self.question.items.len()
    }

    /// The rows from `top` on are on screen, the others are hidden.
    unsafe fn scroll(&self, hwnd: HWND, top: usize) {
        let top = top.min(self.count().saturating_sub(SHOWN));
        self.top.set(top);
        unsafe {
            for n in 0..self.count() {
                let row = self.child(hwnd, FIRST + n as i32);
                let y = self.look.px(TOP + ROW * n.saturating_sub(top) as i32);
                let shown = if (top..top + SHOWN).contains(&n) {
                    SWP_SHOWWINDOW
                } else {
                    SWP_HIDEWINDOW
                };
                let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW | shown;
                let _ = SetWindowPos(row, None, self.look.px(ROW_LEFT), y, 0, 0, flags);
            }
            if !self.look.theme.contrast && IsWindowVisible(hwnd).as_bool() {
                crate::surface::whole::refresh(hwnd);
            } else {
                let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN);
            }
        }
    }

    /// Moves the focus to a row and brings the row on screen.
    unsafe fn go(&self, hwnd: HWND, row: usize) {
        let top = self.top.get();
        unsafe {
            if row < top {
                self.scroll(hwnd, row);
            } else if row >= top + SHOWN {
                self.scroll(hwnd, row + 1 - SHOWN);
            }
            let _ = SetFocus(Some(self.child(hwnd, FIRST + row as i32)));
        }
    }

    unsafe fn key(&self, hwnd: HWND, buttons: &[HWND], msg: &MSG) -> bool {
        let focus = self.look.focus.get();
        let id = unsafe { GetDlgCtrlID(focus) } - FIRST;
        let row = usize::try_from(id).ok().filter(|&n| n < self.count());
        let back = unsafe { GetKeyState(VK_SHIFT.0.into()) } < 0;
        unsafe {
            match (VIRTUAL_KEY(msg.wParam.0 as u16), row) {
                (VK_ESCAPE, _) => self.look.answer.set(Some(false)),
                // The key that opened the window may still be held down.
                (VK_RETURN, _) if msg.lParam.0 & (1 << 30) != 0 => {}
                (VK_RETURN, _) if buttons.contains(&focus) => {
                    SendMessageW(focus, BM_CLICK, None, None);
                }
                (VK_RETURN, _) => self.look.answer.set(Some(true)),
                (VK_UP, Some(row)) => self.go(hwnd, row.saturating_sub(1)),
                (VK_DOWN, Some(row)) => self.go(hwnd, (row + 1).min(self.count() - 1)),
                (VK_HOME, Some(_)) => self.go(hwnd, 0),
                (VK_END, Some(_)) => self.go(hwnd, self.count() - 1),
                (VK_TAB, Some(row)) if back && row > 0 => self.go(hwnd, row - 1),
                (VK_TAB, Some(row)) if !back && row + 1 < self.count() => {
                    self.go(hwnd, row + 1);
                }
                (VK_TAB, _) => {
                    if let Ok(next) = GetNextDlgTabItem(hwnd, Some(focus), back) {
                        let _ = SetFocus(Some(next));
                    }
                }
                _ => return false,
            }
        }
        true
    }

    unsafe fn toggled(&self, hwnd: HWND, row: usize) {
        unsafe {
            let check = self.child(hwnd, FIRST + row as i32);
            let on = SendMessageW(check, BM_GETCHECK, None, None).0 == 1;
            if let Some(draft) = self.draft.borrow_mut().get_mut(row) {
                *draft = on;
            }
            let _ = InvalidateRect(Some(check), None, false);
        }
    }

    unsafe fn preview(&self, hwnd: HWND) {
        let rows = (self.question.menu)(&self.draft.borrow());
        let mut at = RECT::default();
        unsafe {
            let button = self.child(hwnd, PREVIEW);
            let _ = GetWindowRect(button, &mut at);
            // The choice is only looked at. Nothing is started.
            let _ = popup::show(hwnd, rows, Place::Below(at), &popup::FILES);
            let _ = SetFocus(Some(button));
        }
    }

    fn paint(&self, dc: HDC, w: i32) {
        self.look.paint(dc, w);
        let t = &self.look.theme;
        let px = |v| self.look.px(v);
        let shown = self.count().clamp(1, SHOWN) as i32;
        let line = |y, h| RECT {
            left: px(SIDE),
            top: px(y),
            right: w - px(SIDE),
            bottom: px(y + h),
        };
        let left = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        let about = self.tr(
            "Turn on the commands of apps that the menu should have",
            "Увімкніть команди програм, які мають бути в меню",
        );
        let (muted, rule) = (theme::rgb(MUTED), theme::rgba(theme::shade::LINE));
        ink::text(dc, line(68, 20), about, t.body, muted, left);
        let name = self.tr("Command", "Команда");
        ink::text(dc, line(119, 18), name, t.small, muted, left);
        let name = self.tr("In the menu", "У меню");
        ink::text(dc, line(119, 18), name, t.small, muted, left | DT_RIGHT);
        ink::rounded(dc, line(145, 1), 0, rule);
        if self.count() == 0 {
            let none = self.tr(
                "No commands of other programs were found",
                "Команд інших програм не знайдено",
            );
            ink::text(dc, line(TOP, ROW), none, t.body, muted, left);
        }
        let below = TOP + ROW * shown;
        let note = self.tr(
            "Turning a command off only takes it out of the menu, the app stays",
            "Вимкнена команда зникає лише з меню, програма лишається",
        );
        let faint = theme::rgb(0xaeaeae);
        ink::text(dc, line(below + 12, 18), note, t.note, faint, left);
        let place = (px(TOP), px(ROW * SHOWN as i32));
        let rows = [self.top.get(), SHOWN, self.count()].map(|n| n as i32);
        self.look.bar(dc, w, place, rows);
    }

    unsafe fn row(&self, draw: &NMCUSTOMDRAW) {
        let hwnd = draw.hdr.hwndFrom;
        let n = (draw.hdr.idFrom as i32 - FIRST) as usize;
        let Some(item) = self.question.items.get(n) else {
            return;
        };
        let on = self.draft.borrow().get(n) == Some(&true);
        let (w, h) = (draw.rc.right, draw.rc.bottom);
        let px = |v| self.look.px(v);
        let top = px(TOP + ROW * n.saturating_sub(self.top.get()) as i32);
        buffered(draw.hdc, (w, h), |dc| {
            self.look.background(dc, top, (w, h));
            let t = &self.look.theme;
            let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
            let edge = SIDE - ROW_LEFT;
            let icon = RECT {
                left: px(edge),
                top: (h - px(24)) / 2,
                right: px(edge + 24),
                bottom: (h + px(24)) / 2,
            };
            match &item.icon {
                Some(image) => image.centred(dc, icon),
                None => ink::text(
                    dc,
                    icon,
                    item.mark,
                    t.symbol,
                    theme::rgb(accent()),
                    line | DT_CENTER,
                ),
            }
            let text = |y, height| RECT {
                left: px(edge + 41),
                top: h / 2 + px(y),
                right: w - px(56),
                bottom: h / 2 + px(y + height),
            };
            ink::text(dc, text(-19, 20), &item.name, t.value, t.text, line);
            let muted = theme::rgb(MUTED);
            ink::text(dc, text(2, 18), &item.about, t.note, muted, line);
            self.look.toggle(dc, (w - px(edge), h / 2), on, false);
            if marked(hwnd) {
                let all = RECT {
                    left: 0,
                    top: px(2),
                    right: w,
                    bottom: h - px(2),
                };
                ink::ring(dc, all, px(16), px(2), theme::rgb(accent()));
            }
        });
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Commands;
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
                d.paint(HDC(w.0 as *mut _), r.right);
            }
            WM_DRAWITEM => {
                let item = &*(l.0 as *const DRAWITEMSTRUCT);
                let size = (item.rcItem.right, item.rcItem.bottom);
                buffered(item.hDC, size, |dc| match item.CtlID as i32 {
                    CLOSE => d.look.close(dc, item),
                    PREVIEW => d.look.answer(dc, item, Face::Quiet, ""),
                    _ => d.look.button(dc, item),
                });
                return LRESULT(1);
            }
            WM_NOTIFY if !contrast => {
                let header = &*(l.0 as *const NMHDR);
                if header.code == NM_CUSTOMDRAW && header.idFrom >= FIRST as usize {
                    let draw = &*(l.0 as *const NMCUSTOMDRAW);
                    if draw.dwDrawStage == CDDS_PREPAINT {
                        d.row(draw);
                        return LRESULT(CDRF_SKIPDEFAULT as isize);
                    }
                }
            }
            WM_MOUSEWHEEL => {
                let all = d.wheel.get() + i32::from((w.0 >> 16) as i16);
                d.wheel.set(all % 120);
                let top = d.top.get() as i32 - all / 120;
                d.scroll(hwnd, top.max(0) as usize);
            }
            WM_COMMAND if (w.0 >> 16) as u32 == BN_CLICKED => match (w.0 & 0xffff) as i32 {
                PREVIEW => d.preview(hwnd),
                id if id == IDOK.0 => d.look.answer.set(Some(true)),
                id if id == IDCANCEL.0 || id == CLOSE => d.look.answer.set(Some(false)),
                id if id >= FIRST => d.toggled(hwnd, (id - FIRST) as usize),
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
