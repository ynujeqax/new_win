//! The name of a button that shows only a mark, once the pointer or the focus
//! has rested on it. It looks and behaves like the hints of Files.
use super::*;
use crate::surface::popup;
use std::cell::RefCell;

/// Dialogs have small numbers for timers of their own.
const TIMER: usize = 0x5449;
const DELAY: u32 = 500;
const LIFETIME: u32 = 5000;
/// Every button with words is wider than this.
const NARROW: i32 = 40;
const ROW: i32 = 20;
const EDGE: i32 = 11;

#[derive(Default)]
pub(super) struct Tip {
    /// The button whose name comes next or is on screen.
    button: Cell<HWND>,
    window: RefCell<Option<Owned>>,
}

/// Below the button, or above it when the dialog ends there.
fn place(button: RECT, room: RECT, (w, h): (i32, i32), gap: i32) -> (i32, i32) {
    let below = button.bottom + gap;
    let y = if below + h <= room.bottom {
        below
    } else {
        button.top - gap - h
    };
    (button.left.min(room.right - w).max(room.left), y)
}

impl Dialog {
    /// The pointer or the focus came to `button`, or to nothing at all.
    pub(super) unsafe fn rest(&self, hwnd: HWND, button: HWND) {
        let mut r = RECT::default();
        unsafe {
            self.untip(hwnd);
            if GetClientRect(button, &mut r).is_ok() && r.right <= self.px(NARROW) {
                self.tip.button.set(button);
                SetTimer(Some(hwnd), TIMER, DELAY, None);
            }
        }
    }

    /// Looks at each message of the dialog. True for one that is only for the
    /// hint.
    pub(super) unsafe fn tipped(&self, hwnd: HWND, msg: &MSG) -> bool {
        match msg.message {
            WM_TIMER if msg.hwnd == hwnd && msg.wParam.0 == TIMER => unsafe {
                if self.tip.window.borrow().is_some() || self.name_button(hwnd).is_err() {
                    self.untip(hwnd);
                }
                return true;
            },
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_MOUSEWHEEL | WM_KEYDOWN
            | WM_SYSKEYDOWN => unsafe { self.untip(hwnd) },
            WM_KEYUP => {
                // By now the key has moved the focus.
                let key = VIRTUAL_KEY(msg.wParam.0 as u16);
                if matches!(key, VK_TAB | VK_LEFT | VK_RIGHT) {
                    unsafe { self.rest(hwnd, GetFocus()) };
                }
            }
            _ => {}
        }
        false
    }

    pub(super) unsafe fn untip(&self, hwnd: HWND) {
        if !self.tip.button.take().is_invalid() {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER) };
            self.tip.window.take();
        }
    }

    unsafe fn name_button(&self, hwnd: HWND) -> Result<()> {
        let button = self.tip.button.get();
        let (mut at, mut room) = (RECT::default(), RECT::default());
        unsafe {
            let mut text = panel::text_of(button);
            if GetDlgCtrlID(button) == panel::CLOSE {
                text += " · Esc";
            }
            GetWindowRect(button, &mut at)?;
            GetWindowRect(hwnd, &mut room)?;
            let edge = self.px(4);
            let _ = InflateRect(&mut room, -edge, -edge);
            let wide = ink::measure(self.theme.small, &text).map_or(0, |(w, _)| w);
            let size = (wide + self.px(2 * EDGE + 1), self.px(ROW + 8));
            let (x, y) = place(at, room, size, self.px(6));
            let class = w!("new_win.MessageHint");
            let window = Owned(popup::create(hwnd, class, Some(procedure), &text)?);
            // The hint is gone before the dialog that draws it.
            SetWindowLongPtrW(window.0, GWLP_USERDATA, self as *const Self as isize);
            popup::show(window.0, x, y, size, self.px(16))?;
            self.tip.window.replace(Some(window));
            SetTimer(Some(hwnd), TIMER, LIFETIME, None);
        }
        Ok(())
    }

    fn draw_tip(&self, dc: HDC, area: RECT, text: &str) {
        let t = &self.theme;
        let (fill, edge) = match t.contrast {
            true => (t.bg, t.text),
            false => (theme::rgb(0x2f2f2f), theme::rgb(0x525252)),
        };
        ink::framed(dc, area, self.px(16), fill, edge);
        let row = RECT {
            left: self.px(EDGE),
            top: self.px(4),
            right: area.right - self.px(EDGE),
            bottom: self.px(4 + ROW),
        };
        let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        ink::text(dc, row, text, t.small, t.text, line);
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let look = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Dialog;
        match msg {
            WM_PAINT if !look.is_null() => {
                let mut ps = PAINTSTRUCT::default();
                let mut r = RECT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let _ = GetClientRect(hwnd, &mut r);
                let text = panel::text_of(hwnd);
                buffered(dc, (r.right, r.bottom), |dc| (*look).draw_tip(dc, r, &text));
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(left: i32, top: i32) -> RECT {
        RECT {
            left,
            top,
            right: left + 30,
            bottom: top + 30,
        }
    }

    #[test]
    fn a_hint_stays_inside_the_dialog_and_off_its_button() {
        let room = RECT {
            left: 104,
            top: 104,
            right: 606,
            bottom: 396,
        };
        let size = (110, 28);
        // The cross stands at the right edge, a folder in the middle.
        assert_eq!(place(button(567, 116), room, size, 6), (496, 152));
        assert_eq!(place(button(300, 200), room, size, 6), (300, 236));
        // No room is left below, or beside a hint wider than the dialog.
        assert_eq!(place(button(300, 350), room, size, 6), (300, 316));
        assert_eq!(place(button(300, 200), room, (900, 28), 6), (104, 236));
    }
}
