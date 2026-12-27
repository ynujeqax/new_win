//! All commands of a window in one list. A word or a key finds one, Enter or a
//! click runs it.
use super::{panel::*, *};
use crate::popup::Row;
use new_win::start::search::{Reason, alias_match};
use windows::Win32::UI::{
    Accessibility::NotifyWinEvent,
    Shell::{DefSubclassProc, SetWindowSubclass},
};

const WIDTH: i32 = 568;
const FIELD: i32 = 66;
const TABLE_TOP: i32 = 114;
const ROW: i32 = 35;
const SHOWN: usize = 10;
const HEIGHT: i32 = TABLE_TOP + ROW * SHOWN as i32 + LEFT;
/// The rows go over the margin on both sides, and what is in them stands on it.
const LEFT: i32 = 14;
const WIDE: i32 = WIDTH - 2 * LEFT;
const NAME: i32 = 101;
const TEXT: i32 = 102;
const TABLE: i32 = 103;

pub struct Item {
    pub row: Row,
    /// The menu or the object that it belongs to, if that has to be told.
    pub from: String,
}

struct Find<'a> {
    look: Dialog,
    uk: bool,
    items: &'a [Item],
    /// What the list shows, the best one first.
    found: RefCell<Vec<usize>>,
    /// A list that moves under a pointer at rest keeps its row.
    pointer: Cell<POINT>,
    /// The list has the wheel already, and what it does not use comes back.
    wheel: Cell<bool>,
    given: Cell<Option<usize>>,
}

/// The number of the chosen command.
pub fn show(owner: HWND, uk: bool, items: &[Item]) -> Result<Option<usize>> {
    if cfg!(test) {
        return Ok(None);
    }
    unsafe { styled(owner, uk, items) }
}

/// The items that the text finds, the best one first.
fn matching(items: &[Item], text: &str) -> Vec<usize> {
    if text.trim().is_empty() {
        return (0..items.len()).collect();
    }
    let mut found: Vec<_> = items
        .iter()
        .enumerate()
        .filter_map(|(n, Item { row, from })| {
            // The own name counts most, then the one of the menu, then the keys.
            let name = |rank: u8, name: &str| {
                let (reason, score) = alias_match(text, std::iter::once(name))?;
                Some((reason, rank, score))
            };
            let keys = has_keys(&row.hint, text).then_some((Reason::Literal, 2, 0));
            let best = [
                name(0, &row.label),
                name(1, &format!("{from} {}", row.label)),
                keys,
            ];
            Some((best.into_iter().flatten().min()?, n))
        })
        .collect();
    found.sort_unstable();
    // Similar words are of use only when nothing has the word itself.
    let sure = |found: &((Reason, u8, u8), usize)| found.0.0 < Reason::Typo;
    if found.first().is_some_and(sure) {
        found.retain(sure);
    }
    found.into_iter().map(|(_, n)| n).collect()
}

/// "ctrl c" and "Shift+Ctrl" are both a part of "Ctrl+Shift+C".
fn has_keys(keys: &str, text: &str) -> bool {
    let parts = |text: &str| -> Vec<String> {
        let parts = text.split([' ', '+']).filter(|part| !part.is_empty());
        parts.map(str::to_lowercase).collect()
    };
    let (keys, asked) = (parts(keys), parts(text));
    !asked.is_empty() && asked.iter().all(|key| keys.contains(key))
}

unsafe fn styled(owner: HWND, uk: bool, items: &[Item]) -> Result<Option<usize>> {
    unsafe {
        let tr = |en, local| if uk { local } else { en };
        let state = Find {
            look: Dialog::titled(
                owner,
                tr("All commands", "Усі команди"),
                Mark::Menu,
                HEIGHT,
                0,
            ),
            uk,
            items,
            found: RefCell::default(),
            pointer: Cell::default(),
            wheel: Cell::default(),
            given: Cell::default(),
        };
        let _ = GetCursorPos(state.pointer.as_ptr());
        let class = w!("new_win.Find");
        let size = (WIDTH, HEIGHT);
        let panel = Panel::new(owner, class, procedure, size, &state.look, &state)?;
        // Screen readers take the name of the field from the text before it.
        let name = tr("Name or keys of a command", "Назва або клавіші команди");
        let name = panel.child(w!("STATIC"), name, 0, NAME, [SIDE, FIELD, 100, 18])?;
        let _ = ShowWindow(name, SW_HIDE);
        let style = ES_AUTOHSCROLL as u32 | WS_TABSTOP.0;
        let at = [52, FIELD + 9, WIDTH - SIDE - 9 - 52, 20];
        let edit = panel.child(w!("EDIT"), "", style, TEXT, at)?;
        SendMessageW(edit, EM_LIMITTEXT, Some(WPARAM(128)), None);
        let me = &state as *const Find as usize;
        let _ = SetWindowSubclass(edit, Some(typed), 2, me);
        let at = [LEFT, TABLE_TOP, WIDE, ROW * SHOWN as i32];
        let list = panel.rows(&state.look, TABLE, at, (ROW, true))?;
        let _ = SetWindowSubclass(list, Some(pressed), 2, me);
        let mut buttons = Vec::new();
        if !state.look.theme.contrast {
            let style = BS_OWNERDRAW as u32 | WS_TABSTOP.0;
            let (kind, name) = (w!("BUTTON"), tr("Close", "Закрити"));
            buttons.push(panel.child(kind, name, style, CLOSE, [WIDTH - 43, 18, 30, 30])?);
        }
        state.update(panel.handle());
        panel.run(edit, |hwnd| {
            state
                .look
                .listen(hwnd, &buttons, |msg| state.key(hwnd, &buttons, msg));
        });
        Ok(state.given.get())
    }
}

impl Find<'_> {
    fn child(&self, hwnd: HWND, id: i32) -> HWND {
        unsafe { GetDlgItem(Some(hwnd), id) }.unwrap_or_default()
    }

    fn tr(&self, en: &'static str, uk: &'static str) -> &'static str {
        if self.uk { uk } else { en }
    }

    /// The focus stays in the field, and the keys of a list move its row.
    unsafe fn key(&self, hwnd: HWND, buttons: &[HWND], msg: &MSG) -> bool {
        let held = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.0.into()) } < 0;
        let (edit, list) = (self.child(hwnd, TEXT), self.child(hwnd, TABLE));
        let focus = self.look.focus.get();
        let last = self.found.borrow().len().saturating_sub(1);
        let row = unsafe { SendMessageW(list, LB_GETCURSEL, None, None) }.0;
        let chosen = usize::try_from(row).ok();
        let row = chosen.unwrap_or(0);
        unsafe {
            match VIRTUAL_KEY(msg.wParam.0 as u16) {
                VK_ESCAPE => self.look.answer.set(Some(false)),
                // The key that opened the window may still be held down.
                VK_RETURN | VK_F1 if msg.lParam.0 & (1 << 30) != 0 => {}
                VK_F1 => self.look.answer.set(Some(false)),
                VK_RETURN if buttons.contains(&focus) => {
                    SendMessageW(focus, BM_CLICK, None, None);
                }
                VK_RETURN => self.submit(list),
                VK_UP => self.go(list, row.checked_sub(1).unwrap_or(last)),
                VK_DOWN => {
                    let next = chosen.filter(|&row| row < last).map_or(0, |row| row + 1);
                    self.go(list, next);
                }
                VK_PRIOR => self.go(list, row.saturating_sub(SHOWN - 1)),
                VK_NEXT => self.go(list, (row + SHOWN - 1).min(last)),
                VK_TAB => {
                    let close = buttons.first().filter(|&&close| close != focus);
                    let _ = SetFocus(Some(*close.unwrap_or(&edit)));
                }
                VK_A if focus == edit && held(VK_CONTROL) && !held(VK_MENU) => {
                    SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                }
                _ => return false,
            }
        }
        true
    }

    unsafe fn go(&self, list: HWND, row: usize) {
        unsafe {
            steady(list, || {
                SendMessageW(list, LB_SETCURSEL, Some(WPARAM(row)), None)
            });
            self.tell(list, row);
        }
    }

    /// Screen readers follow the row, though the focus is in the field.
    unsafe fn tell(&self, list: HWND, row: usize) {
        if !self.found.borrow().is_empty() {
            let (object, row) = (OBJID_CLIENT.0, row as i32 + 1);
            unsafe { NotifyWinEvent(EVENT_OBJECT_FOCUS, list, object, row) };
        }
    }

    unsafe fn submit(&self, list: HWND) {
        let row = unsafe { SendMessageW(list, LB_GETCURSEL, None, None) }.0;
        let found = self.found.borrow();
        if let Some(&n) = usize::try_from(row).ok().and_then(|row| found.get(row)) {
            self.given.set(Some(n));
            self.look.answer.set(Some(true));
        }
    }

    /// Shows what the text finds. Enter takes the best one, but no row stands
    /// out before anything was asked for.
    unsafe fn update(&self, hwnd: HWND) {
        let list = self.child(hwnd, TABLE);
        let text = unsafe { text_of(self.child(hwnd, TEXT)) };
        let asked = !text.trim().is_empty();
        let found = matching(self.items, &text);
        let send = |msg, w: usize, l: isize| unsafe {
            SendMessageW(list, msg, Some(WPARAM(w)), Some(LPARAM(l)));
        };
        send(WM_SETREDRAW, 0, 0);
        send(LB_RESETCONTENT, 0, 0);
        for &n in &found {
            let Item { row, from } = &self.items[n];
            let comma = if from.is_empty() { "" } else { ", " };
            let text = HSTRING::from(format!("{}{comma}{from}", row.name));
            send(LB_ADDSTRING, 0, text.as_ptr() as isize);
        }
        send(LB_SETCURSEL, if asked { 0 } else { usize::MAX }, 0);
        send(WM_SETREDRAW, 1, 0);
        let rows = found.len().min(SHOWN) as i32;
        *self.found.borrow_mut() = found;
        unsafe {
            if !self.look.theme.contrast {
                // The window draws what is below the last row.
                let mut r = RECT::default();
                let _ = GetWindowRect(list, &mut r);
                let size = (r.right - r.left, self.look.px(ROW) * rows);
                let seen = if rows > 0 {
                    SWP_SHOWWINDOW
                } else {
                    SWP_HIDEWINDOW
                };
                let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW | seen;
                let _ = SetWindowPos(list, None, 0, 0, size.0, size.1, flags);
            }
            if IsWindowVisible(hwnd).as_bool() {
                if asked {
                    self.tell(list, 0);
                }
                if self.look.theme.contrast {
                    let _ = InvalidateRect(Some(list), None, true);
                } else {
                    crate::surface::whole::refresh(hwnd);
                }
            }
        }
    }

    fn paint(&self, dc: HDC, hwnd: HWND, w: i32) {
        let (look, t) = (&self.look, &self.look.theme);
        let px = |v| look.px(v);
        look.heading(dc, w, Some(("\u{e8fd}", accent())));
        let focused = unsafe { GetFocus() } == self.child(hwnd, TEXT);
        let at = [SIDE, FIELD, WIDTH - 2 * SIDE];
        look.field(dc, at, focused.then_some(accent()));
        let mark = RECT {
            left: px(SIDE),
            top: px(FIELD),
            right: px(52),
            bottom: px(FIELD + 36),
        };
        let font = (t.symbol, px(16));
        ink::mark(dc, mark, "\u{e721}", font, theme::rgb(MUTED), DT_CENTER);
        if self.found.borrow().is_empty() {
            let line = RECT {
                left: px(55),
                top: px(TABLE_TOP),
                right: w - px(SIDE),
                bottom: px(TABLE_TOP + ROW),
            };
            let none = self.tr("No such command now", "Зараз такої команди немає");
            let left = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
            ink::text(dc, line, none, t.body, theme::rgb(MUTED), left);
        }
        look.list_bar(dc, w);
        look.outline(dc, w);
    }

    unsafe fn row(&self, item: &DRAWITEMSTRUCT) {
        let found = self.found.borrow();
        let Some(Item { row, from }) = found
            .get(item.itemID as usize)
            .and_then(|&n| self.items.get(n))
        else {
            return;
        };
        if item.itemAction == ODA_FOCUS {
            return;
        }
        let px = |v| self.look.px(v);
        let r = item.rcItem;
        let (w, h) = (px(WIDE), r.bottom - r.top);
        let mut at = POINT::default();
        let _ = unsafe { OffsetWindowOrgEx(item.hDC, -r.left, -r.top, Some(&mut at)) };
        buffered(item.hDC, (w, h), |dc| {
            self.look.background(dc, px(TABLE_TOP) + r.top, (w, h));
            let t = &self.look.theme;
            let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
            let part = |left: i32, right: i32| RECT {
                left,
                top: 0,
                right,
                bottom: h,
            };
            let current = item.itemState.0 & ODS_SELECTED.0 != 0;
            if current {
                let area = RECT {
                    top: px(1),
                    bottom: h - px(1),
                    ..part(0, w)
                };
                ink::rounded(dc, area, px(theme::corner::ROW), theme::rgba(0xffffff1a));
            }
            let color = match (row.danger, row.care) {
                (true, _) => theme::rgb(FAULT),
                (_, true) => theme::rgb(0xffca89),
                _ if current => t.text,
                _ => t.soft,
            };
            // Right under the icon of the title.
            let icon = part(px(SIDE - LEFT), px(SIDE - LEFT + 20));
            if let Some(dot) = row.dot {
                ink::dot(dc, icon, px(7) as f32, theme::rgb(dot));
            } else if let Some(art) = &row.art {
                art.centred(dc, icon);
            } else {
                let plain = !row.danger && !row.care;
                let tint = if current && plain { t.accent } else { color };
                ink::mark(dc, icon, row.mark, (t.symbol, px(16)), tint, DT_CENTER);
            }
            let mut right = w - px(SIDE - LEFT);
            if row.checked {
                let on = part(right - px(15), right);
                ink::mark(dc, on, "\u{e73e}", (t.symbol, px(15)), t.accent, DT_CENTER);
                right = on.left - px(12);
            }
            if !row.hint.is_empty() {
                // "Ctrl C" to read, as in the menus.
                let keys = row.hint.replace('+', " ");
                let wide = ink::measure(t.note, &keys).map_or(0, |(w, _)| w);
                ink::text(dc, part(right - wide, right), &keys, t.note, t.faint, line);
                right -= wide + px(12);
            }
            let left = px(55 - LEFT);
            let wide = ink::measure(t.body, &row.label).map_or(0, |(w, _)| w);
            ink::text(dc, part(left, right), &row.label, t.body, color, line);
            let left = left + wide + px(10);
            if right - left > px(40) {
                ink::text(dc, part(left, right), from, t.note, t.faint, line);
            }
        });
        let _ = unsafe { SetWindowOrgEx(item.hDC, at.x, at.y, None) };
    }
}

/// The field with its hint, which is there while nothing was typed.
unsafe extern "system" fn typed(
    edit: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    state: usize,
) -> LRESULT {
    unsafe {
        // The window is destroyed before the state it was made with.
        let d = &*(state as *const Find);
        let empty = || DefSubclassProc(edit, WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0)).0 == 0;
        let before = msg != WM_NCDESTROY && empty();
        let mut r = RECT::default();
        let _ = GetClientRect(edit, &mut r);
        let draw = matches!(msg, WM_PAINT | WM_PRINTCLIENT) && before;
        let types = matches!(msg, WM_CHAR | WM_PASTE | WM_SETTEXT | EM_REPLACESEL);
        if draw && msg == WM_PAINT {
            // Or the hint would lie over itself.
            let _ = InvalidateRect(Some(edit), None, true);
        } else if types && before && !d.look.theme.contrast {
            // The first letter never lies on the hint.
            let _ = HideCaret(Some(edit));
            let dc = GetDC(Some(edit));
            let fill = SetDCBrushColor(dc, theme::rgb(FIELD_COLOR));
            FillRect(dc, &r, HBRUSH(GetStockObject(DC_BRUSH).0));
            SetDCBrushColor(dc, fill);
            ReleaseDC(Some(edit), dc);
            let _ = ShowCaret(Some(edit));
        }
        let result = DefSubclassProc(edit, msg, w, l);
        if draw {
            let printed = msg == WM_PRINTCLIENT;
            let hidden = !printed && HideCaret(Some(edit)).is_ok();
            let dc = if printed {
                HDC(w.0 as *mut _)
            } else {
                GetDC(Some(edit))
            };
            let hint = d.tr(
                "Type a word or the keys of a command",
                "Напишіть слово або клавіші команди",
            );
            let t = &d.look.theme;
            let ink = if t.contrast {
                t.muted
            } else {
                theme::rgb(0xb8b8b8)
            };
            let margins = DefSubclassProc(edit, EM_GETMARGINS, WPARAM(0), LPARAM(0)).0;
            r.left += (margins & 0xffff) as i32;
            let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
            ink::text(dc, r, hint, t.body, ink, line);
            if !printed {
                ReleaseDC(Some(edit), dc);
            }
            if hidden {
                let _ = ShowCaret(Some(edit));
            }
        } else if msg != WM_NCDESTROY && (types && before || before != empty()) {
            let _ = InvalidateRect(Some(edit), None, true);
        }
        // The caret stands before the hint, not on its first letter.
        let mut at = POINT::default();
        if msg != WM_NCDESTROY
            && empty()
            && GetFocus() == edit
            && GetCaretPos(&mut at).is_ok()
            && at.x
                == (DefSubclassProc(edit, EM_GETMARGINS, WPARAM(0), LPARAM(0)).0 & 0xffff) as i32
        {
            let _ = SetCaretPos(at.x - pixels(4, d.look.dpi), at.y);
        }
        result
    }
}

/// The row under the pointer is the current one, as in a menu, and a click
/// leaves the focus in the field.
unsafe extern "system" fn pressed(
    list: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    state: usize,
) -> LRESULT {
    unsafe {
        // The window is destroyed before the state it was made with.
        let d = &*(state as *const Find);
        match msg {
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP => {
                let mut now = POINT::default();
                let _ = GetCursorPos(&mut now);
                let still = d.pointer.replace(now) == now;
                let at = SendMessageW(list, LB_ITEMFROMPOINT, None, Some(l)).0 as usize;
                let (row, outside) = (at & 0xffff, at >> 16 != 0);
                if outside || msg == WM_MOUSEMOVE && still {
                    return LRESULT(0);
                }
                let current = SendMessageW(list, LB_GETCURSEL, None, None).0;
                if row as isize != current {
                    d.go(list, row);
                }
                if msg == WM_LBUTTONUP {
                    d.submit(list);
                }
                LRESULT(0)
            }
            _ => DefSubclassProc(list, msg, w, l),
        }
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Find;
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
                if item.CtlID as i32 == TABLE {
                    d.row(item);
                } else {
                    let size = (item.rcItem.right, item.rcItem.bottom);
                    buffered(item.hDC, size, |dc| d.look.close(dc, item));
                }
                return LRESULT(1);
            }
            WM_CTLCOLOREDIT if !contrast => {
                let dc = HDC(w.0 as *mut _);
                SetTextColor(dc, d.look.theme.text);
                SetBkColor(dc, theme::rgb(FIELD_COLOR));
                SetDCBrushColor(dc, theme::rgb(FIELD_COLOR));
                return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
            }
            // Over the field and beside the rows it moves the list too.
            WM_MOUSEWHEEL if !d.wheel.replace(true) => {
                SendMessageW(d.child(hwnd, TABLE), msg, Some(w), Some(l));
                d.wheel.set(false);
            }
            WM_MOUSEWHEEL => {}
            WM_COMMAND => match ((w.0 & 0xffff) as i32, (w.0 >> 16) as u32) {
                (TEXT, EN_CHANGE) => d.update(hwnd),
                (TEXT, EN_SETFOCUS | EN_KILLFOCUS) => {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                (CLOSE, BN_CLICKED) => d.look.answer.set(Some(false)),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<&'static str> {
        let names = [
            ("Копіювати\tCtrl+C", "звіт.txt"),
            ("Копіювати шлях\tCtrl+Shift+C", "звіт.txt"),
            ("Видалити\tDel", "звіт.txt"),
            ("Оновити\tF5", "Документи"),
            ("За розміром", "Сортування"),
            ("Сортувати інакше", "Документи"),
        ];
        let items = names.map(|(name, from)| Item {
            row: Row::command(1, name, ""),
            from: from.into(),
        });
        let found = matching(&items, text).into_iter();
        found
            .map(|n| names[n].0.split('\t').next().unwrap())
            .collect()
    }

    #[test]
    fn a_word_or_a_key_finds_a_command() {
        assert_eq!(found(" ").len(), 6);
        assert_eq!(found("копі"), ["Копіювати", "Копіювати шлях"]);
        assert_eq!(found("шлях"), ["Копіювати шлях"]);
        assert_eq!(found("f5"), ["Оновити"]);
        assert_eq!(found("ctrl c"), ["Копіювати", "Копіювати шлях"]);
        assert_eq!(found("Ctrl+Shift+C"), ["Копіювати шлях"]);
        // The name of the menu counts, but less than the own one.
        assert_eq!(found("сорт"), ["Сортувати інакше", "За розміром"]);
        assert_eq!(found("розмір сорт"), ["За розміром"]);
        // The other keyboard layout, and a slip only when nothing is better.
        assert_eq!(found("jyjdbnb"), ["Оновити"]);
        assert_eq!(found("виадлити"), ["Видалити"]);
        assert!(found("перемкнути").is_empty());
    }
}
