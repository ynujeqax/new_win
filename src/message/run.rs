//! The "Run new task" window. Only the Run button or Enter opens something, and
//! the window stays with the typed text when that fails.
use super::{panel::*, *};
use new_win::native::{dialog, run};
use windows::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, WIN32_ERROR},
    System::Com::{CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CoCreateInstance},
    UI::{
        Accessibility::NotifyWinEvent,
        Shell::{IShellDispatch, Shell},
    },
};

const WIDTH: i32 = 516;
const HEIGHT: i32 = 303;
const NOTE: i32 = 101;
const NAME: i32 = 102;
const TEXT: i32 = 103;
const BROWSE: i32 = 104;
const FAILURE: i32 = 105;
const ELEVATED: i32 = 106;

struct Run {
    look: Dialog,
    uk: bool,
    /// It leaves room for the button after it.
    field: [i32; 4],
}

pub fn show(owner: HWND, uk: bool) {
    if cfg!(test) {
        return;
    }
    if theme::Theme::high_contrast() || unsafe { styled(owner, uk) }.is_err() {
        // The window of Windows itself follows the contrast theme.
        let shell: Result<IShellDispatch> =
            unsafe { CoCreateInstance(&Shell, None, CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER) };
        let _ = shell.and_then(|shell| unsafe { shell.FileRun() });
    }
}

unsafe fn styled(owner: HWND, uk: bool) -> Result<()> {
    unsafe {
        let tr = |en, local| if uk { local } else { en };
        let title = tr("Run new task", "Нове завдання");
        let look = Dialog::titled(owner, title, Mark::Task, HEIGHT, 0);
        let browse = tr("Browse…", "Огляд…");
        let wide = look.answer_width(browse, "");
        let room = WIDTH - 2 * SIDE - wide - theme::size::FRAMES;
        let field = [SIDE, 116, room, 36];
        let state = Run { look, uk, field };
        let (class, size) = (w!("new_win.Run"), (WIDTH, HEIGHT));
        let panel = Panel::new(owner, class, procedure, size, &state.look, &state)?;
        let note = tr(
            "Enter an application, folder, document or web address",
            "Введіть програму, папку, документ або адресу сайту",
        );
        let label = w!("STATIC");
        panel.child(label, note, SS_OWNERDRAW, NOTE, [23, 65, 470, 20])?;
        // Screen readers take the name of the field from the text before it.
        let name = tr("Open", "Відкрити");
        panel.child(label, name, SS_OWNERDRAW, NAME, [23, 94, 470, 18])?;
        let [x, y, w, h] = field;
        let style = ES_AUTOHSCROLL as u32 | WS_TABSTOP.0;
        let inner = [x + 9, y + 9, w - 22, h - 16];
        let edit = panel.child(w!("EDIT"), "", style, TEXT, inner)?;
        SendMessageW(edit, EM_LIMITTEXT, Some(WPARAM(8192)), None);
        let button = BS_OWNERDRAW as u32 | WS_TABSTOP.0;
        let kind = w!("BUTTON");
        let at = [WIDTH - SIDE - wide, y, wide, h];
        let browse = panel.child(kind, browse, button, BROWSE, at)?;
        panel.child(label, "", SS_OWNERDRAW, FAILURE, [23, 158, 470, 18])?;
        let elevated = tr(
            "Run with administrator privileges",
            "Запустити з правами адміністратора",
        );
        let check = BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0;
        panel.child(kind, elevated, check, ELEVATED, [21, 181, 470, 24])?;
        let names = [
            tr("Cancel", "Скасувати"),
            tr("Run", "Запустити"),
            tr("Close", "Закрити"),
        ];
        let mut buttons = panel.footer(&state.look, names)?;
        buttons.push(browse);
        panel.run(edit, |hwnd| {
            state
                .look
                .listen(hwnd, &buttons, |msg| state.key(hwnd, &buttons, msg));
        });
        Ok(())
    }
}

impl Run {
    fn child(&self, hwnd: HWND, id: i32) -> HWND {
        unsafe { GetDlgItem(Some(hwnd), id) }.unwrap_or_default()
    }

    unsafe fn key(&self, hwnd: HWND, buttons: &[HWND], msg: &MSG) -> bool {
        let held = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.0.into()) } < 0;
        let edit = self.child(hwnd, TEXT);
        let focus = self.look.focus.get();
        unsafe {
            match VIRTUAL_KEY(msg.wParam.0 as u16) {
                VK_ESCAPE => self.look.answer.set(Some(false)),
                // The key that opened the window may still be held down. A key
                // that belongs to text composition does not arrive as Enter.
                VK_RETURN if msg.lParam.0 & (1 << 30) != 0 => {}
                VK_RETURN if buttons.contains(&focus) => {
                    SendMessageW(focus, BM_CLICK, None, None);
                }
                VK_RETURN => self.submit(hwnd),
                VK_TAB => {
                    let back = held(VK_SHIFT);
                    if let Ok(next) = GetNextDlgTabItem(hwnd, Some(focus), back) {
                        let _ = SetFocus(Some(next));
                        if next == edit {
                            SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                        }
                    }
                }
                VK_A if focus == edit && held(VK_CONTROL) && !held(VK_MENU) => {
                    SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                }
                _ => return false,
            }
        }
        true
    }

    unsafe fn submit(&self, hwnd: HWND) {
        unsafe {
            let edit = self.child(hwnd, TEXT);
            let text = text_of(edit);
            if !run::ready(&text) {
                return;
            }
            let check = self.child(hwnd, ELEVATED);
            let elevated = SendMessageW(check, BM_GETCHECK, None, None).0 == 1;
            // shortcut: a slow network path holds this window until it answers,
            // move the call to a worker if that gets noticed.
            let Err(error) = run::open(hwnd, &text, elevated) else {
                self.look.answer.set(Some(true));
                return;
            };
            self.fail(hwnd, &reason(&error, self.uk));
            let _ = SetFocus(Some(edit));
        }
    }

    unsafe fn fail(&self, hwnd: HWND, text: &str) {
        let line = self.child(hwnd, FAILURE);
        unsafe {
            let _ = SetWindowTextW(line, &HSTRING::from(text));
            let _ = InvalidateRect(Some(line), None, false);
            if !text.is_empty() {
                NotifyWinEvent(EVENT_SYSTEM_ALERT, line, OBJID_CLIENT.0, 0);
            }
        }
    }

    unsafe fn browse(&self, hwnd: HWND) {
        match dialog::program(hwnd, self.uk) {
            Ok(Some(path)) => unsafe {
                let edit = self.child(hwnd, TEXT);
                let text = HSTRING::from(format!("\"{}\"", path.display()));
                let _ = SetWindowTextW(edit, &text);
                let _ = SetFocus(Some(edit));
                let end = text.len();
                SendMessageW(
                    edit,
                    EM_SETSEL,
                    Some(WPARAM(end)),
                    Some(LPARAM(end as isize)),
                );
            },
            Ok(None) => {}
            Err(error) => unsafe { self.fail(hwnd, &error.message()) },
        }
    }

    fn paint(&self, dc: HDC, hwnd: HWND, w: i32) {
        self.look.paint(dc, w);
        let focused = unsafe { GetFocus() } == self.child(hwnd, TEXT);
        let [x, y, w, _] = self.field;
        self.look.field(dc, [x, y, w], focused.then_some(accent()));
    }

    unsafe fn label(&self, dc: HDC, item: &DRAWITEMSTRUCT) {
        let t = &self.look.theme;
        let (color, font) = match item.CtlID as i32 {
            NOTE => (MUTED, t.body),
            NAME => (MUTED, t.small),
            _ => (FAULT, t.note),
        };
        let left = DRAW_TEXT_FORMAT(0);
        unsafe { self.look.line(dc, item, font, color, left) };
    }
}

/// The two usual ones in the language of the program, any other as Windows says it.
fn reason(error: &windows::core::Error, uk: bool) -> String {
    let is = |code: WIN32_ERROR| error.code() == code.to_hresult();
    let missing = is(ERROR_FILE_NOT_FOUND) || is(ERROR_PATH_NOT_FOUND);
    match (run::refused(error), missing, uk) {
        (true, _, false) => "Cancelled. Nothing was started.".into(),
        (true, _, true) => "Скасовано. Нічого не запущено.".into(),
        (_, true, false) => "Windows cannot find this. Check the name or the path.".into(),
        (_, true, true) => "Windows цього не знаходить. Перевірте ім’я або шлях.".into(),
        _ => error.message(),
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Run;
        let Some(d) = state.as_ref() else {
            return DefWindowProcW(hwnd, msg, w, l);
        };
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => return crate::surface::whole::paint(hwnd),
            WM_PRINTCLIENT => {
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                d.paint(HDC(w.0 as *mut _), hwnd, r.right);
            }
            WM_DRAWITEM => {
                let item = &*(l.0 as *const DRAWITEMSTRUCT);
                let size = (item.rcItem.right, item.rcItem.bottom);
                buffered(item.hDC, size, |dc| match item.CtlID as i32 {
                    NOTE | NAME | FAILURE => d.label(dc, item),
                    CLOSE => d.look.close(dc, item),
                    _ => d.look.button(dc, item),
                });
                return LRESULT(1);
            }
            WM_NOTIFY => {
                let header = &*(l.0 as *const NMHDR);
                if header.code == NM_CUSTOMDRAW && header.idFrom == ELEVATED as usize {
                    let draw = &*(l.0 as *const NMCUSTOMDRAW);
                    if draw.dwDrawStage == CDDS_PREPAINT {
                        d.look.check(draw, false);
                        return LRESULT(CDRF_SKIPDEFAULT as isize);
                    }
                }
            }
            WM_CTLCOLOREDIT => {
                let dc = HDC(w.0 as *mut _);
                SetTextColor(dc, d.look.theme.text);
                SetBkColor(dc, theme::rgb(FIELD_COLOR));
                SetDCBrushColor(dc, theme::rgb(FIELD_COLOR));
                return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
            }
            WM_COMMAND => {
                let code = (w.0 >> 16) as u32;
                match (w.0 & 0xffff) as i32 {
                    TEXT if code == EN_CHANGE => {
                        let ready = run::ready(&text_of(HWND(l.0 as *mut _)));
                        let _ = EnableWindow(d.child(hwnd, IDOK.0), ready);
                        d.fail(hwnd, "");
                    }
                    TEXT if code == EN_SETFOCUS || code == EN_KILLFOCUS => {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    id if code == BN_CLICKED && id == IDOK.0 => d.submit(hwnd),
                    id if code == BN_CLICKED && (id == IDCANCEL.0 || id == CLOSE) => {
                        d.look.answer.set(Some(false))
                    }
                    BROWSE if code == BN_CLICKED => d.browse(hwnd),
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

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_CANCELLED};

    #[test]
    fn the_usual_failures_are_told_in_the_language_of_the_program() {
        for code in [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_CANCELLED] {
            let error = windows::core::Error::from_hresult(code.to_hresult());
            assert_ne!(reason(&error, true), reason(&error, false));
            assert_ne!(reason(&error, true), error.message());
        }
        let other = windows::core::Error::from_hresult(ERROR_ACCESS_DENIED.to_hresult());
        assert_eq!(reason(&other, true), other.message());
    }
}
