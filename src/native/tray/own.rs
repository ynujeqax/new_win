//! The icon of new_win itself among the notification icons. A click on it
//! brings its window back.
use super::*;

const CLASS: PCWSTR = w!("new_win.TrayIcon");
const CALLBACK: u32 = WM_APP + 50;
/// The same as a click, from the keyboard.
const KEY_SELECT: u32 = NIN_SELECT | 1;

pub struct Own {
    window: HWND,
    state: Box<State>,
}

struct State {
    target: HWND,
    /// Explorer sends this after a start, it knows no icons then.
    created: u32,
    data: RefCell<NOTIFYICONDATAW>,
}

impl Own {
    /// Takes over the icon.
    pub fn new(target: HWND, icon: HICON, tip: &str) -> Result<Self> {
        let window = window(CLASS, Some(proc), None).inspect_err(|_| unsafe {
            let _ = DestroyIcon(icon);
        })?;
        let state = Box::new(State {
            target,
            created: hear_explorer(window),
            data: RefCell::new(NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: window,
                uID: 1,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
                uCallbackMessage: CALLBACK,
                hIcon: icon,
                Anonymous: NOTIFYICONDATAW_0 {
                    uVersion: NOTIFYICON_VERSION_4,
                },
                ..Default::default()
            }),
        });
        state.name(tip);
        let own = Self { window, state };
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, &raw const *own.state as isize) };
        // Without Explorer the icon comes together with it.
        own.state.show();
        Ok(own)
    }

    pub fn rename(&self, tip: &str) {
        self.state.name(tip);
        self.state.tell(NIM_MODIFY);
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        self.state.tell(NIM_DELETE);
        unsafe {
            SetWindowLongPtrW(self.window, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.window);
            let _ = DestroyIcon(self.state.data.borrow().hIcon);
        }
    }
}

impl State {
    fn name(&self, tip: &str) {
        let mut data = self.data.borrow_mut();
        data.szTip = [0; 128];
        for (to, from) in data.szTip[..127].iter_mut().zip(tip.encode_utf16()) {
            *to = from;
        }
    }

    fn show(&self) {
        if self.tell(NIM_ADD) {
            self.tell(NIM_SETVERSION);
        }
    }

    fn tell(&self, command: NOTIFY_ICON_MESSAGE) -> bool {
        // Explorer may answer with a message to this window before it returns.
        let data = *self.data.borrow();
        unsafe { Shell_NotifyIconW(command, &data) }.as_bool()
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let state = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State).as_ref() };
    let Some(state) = state else {
        return unsafe { DefWindowProcW(hwnd, msg, w, l) };
    };
    if msg == CALLBACK && matches!(l.0 as u32 & 0xffff, NIN_SELECT | KEY_SELECT) {
        tasks::foreground(state.target);
    } else if msg == state.created && msg != 0 {
        state.show();
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}
