//! Where the contents of an archive go, and its password when it has one. The
//! password goes only to the caller and is in no other place. Files of a phone
//! are asked about in the same way.
use super::{panel::*, *};
use new_win::native::dialog;
use std::path::{Path, PathBuf};
use windows::Win32::UI::Accessibility::NotifyWinEvent;

const WIDTH: i32 = 461;
/// The rows of the password.
const EXTRA: i32 = 85;
/// The rows of the folder.
const TARGET: i32 = 85;
const SECRET_NAME: i32 = 101;
const SECRET: i32 = 102;
const REVEAL: i32 = 103;
const PLACE_NAME: i32 = 104;
const PLACE: i32 = 105;
const BROWSE: i32 = 106;
const ABOUT: i32 = 109;
const NOTE: i32 = 110;
const BULLET: usize = 0x2022;

pub struct Question<'a> {
    pub title: &'a str,
    /// Nothing when only the password is asked for.
    pub folder: Option<&'a Path>,
    /// The files are copied from a phone, not taken out of an archive.
    pub phone: bool,
    pub locked: bool,
    /// Why the last answer did not work.
    pub failure: &'a str,
    /// What goes into this folder and how much space is there.
    pub about: &'a dyn Fn(&Path) -> String,
}

pub struct Answer {
    pub folder: PathBuf,
    pub secret: Option<String>,
}

struct Extract<'a> {
    look: Dialog,
    question: &'a Question<'a>,
    uk: bool,
    shown: Cell<bool>,
    failed: Cell<bool>,
    given: Cell<Option<Answer>>,
}

pub fn show(owner: HWND, uk: bool, question: &Question) -> Result<Option<Answer>> {
    if cfg!(test) {
        return Ok(None);
    }
    unsafe { styled(owner, uk, question) }
}

unsafe fn styled(owner: HWND, uk: bool, question: &Question) -> Result<Option<Answer>> {
    unsafe {
        let tr = |en, local| if uk { local } else { en };
        let extra = if question.locked { EXTRA } else { 0 };
        let shift = if question.folder.is_some() {
            extra
        } else {
            extra - TARGET
        };
        let size = (WIDTH, 262 + shift);
        let last = size.1 - FOOTER;
        let mark = match question.locked {
            true => Mark::Password,
            false if question.phone => Mark::Device,
            false => Mark::Archive,
        };
        let state = Extract {
            look: Dialog::titled(owner, question.title, mark, size.1, 0),
            question,
            uk,
            shown: Cell::new(false),
            failed: Cell::new(false),
            given: Cell::default(),
        };
        let class = w!("new_win.Extract");
        let panel = Panel::new(owner, class, procedure, size, &state.look, &state)?;
        let (label, kind) = (w!("STATIC"), w!("BUTTON"));
        let drawn = panel.drawn(SS_OWNERDRAW as i32);
        let icon = panel.drawn(BS_OWNERDRAW) | WS_TABSTOP.0;
        let edit = ES_AUTOHSCROLL as u32 | WS_TABSTOP.0;
        let mut icons = Vec::new();
        let mut first = HWND::default();
        // Screen readers take the name of a field from the text before it.
        if question.locked {
            let name = tr("Password", "Пароль");
            panel.child(label, name, drawn, SECRET_NAME, [23, 71, 415, 18])?;
            let style = edit | ES_PASSWORD as u32;
            let field = panel.child(w!("EDIT"), "", style, SECRET, [32, 102, 366, 20])?;
            SendMessageW(field, EM_LIMITTEXT, Some(WPARAM(1024)), None);
            SendMessageW(field, EM_SETPASSWORDCHAR, Some(WPARAM(BULLET)), None);
            let name = tr("Show the password", "Показати пароль");
            icons.push(panel.child(kind, name, icon, REVEAL, [404, 96, 30, 30])?);
            first = field;
        }
        let mut place = HWND::default();
        if let Some(folder) = question.folder {
            let name = match question.phone {
                true => tr("Copy to", "Копіювати до"),
                false => tr("Extract to", "Розпакувати в"),
            };
            let at = [23, 71 + extra, 415, 18];
            panel.child(label, name, drawn, PLACE_NAME, at)?;
            let folder = folder.to_string_lossy();
            let at = [32, 102 + extra, 366, 20];
            place = panel.child(w!("EDIT"), &folder, edit, PLACE, at)?;
            SendMessageW(place, EM_LIMITTEXT, Some(WPARAM(32_000)), None);
            show_end(place);
            let name = tr("Choose a folder", "Вибрати папку");
            let at = [404, 96 + extra, 30, 30];
            icons.push(panel.child(kind, name, icon, BROWSE, at)?);
        }
        panel.child(label, "", drawn, ABOUT, [23, last - 54, 415, 18])?;
        panel.child(label, "", drawn, NOTE, [23, last - 32, 415, 18])?;
        let names = [
            tr("Cancel", "Скасувати"),
            match question.folder {
                Some(_) if question.phone => tr("Copy", "Копіювати"),
                Some(_) => tr("Extract", "Розпакувати"),
                None => tr("Open", "Відкрити"),
            },
            tr("Close", "Закрити"),
        ];
        let mut buttons = panel.footer(&state.look, names)?;
        buttons.extend(icons);
        if first.is_invalid() {
            first = place;
        }
        state.update(panel.handle());
        state.say(panel.handle(), question.failure);
        panel.run(first, |hwnd| {
            // Screen readers hear of it only from a window that is there.
            state.say(hwnd, question.failure);
            state
                .look
                .listen(hwnd, &buttons, |msg| state.key(hwnd, &buttons, msg));
        });
        Ok(state.given.take())
    }
}

impl Extract<'_> {
    fn child(&self, hwnd: HWND, id: i32) -> HWND {
        unsafe { GetDlgItem(Some(hwnd), id) }.unwrap_or_default()
    }

    fn tr(&self, en: &'static str, uk: &'static str) -> &'static str {
        if self.uk { uk } else { en }
    }

    fn extra(&self) -> i32 {
        if self.question.locked { EXTRA } else { 0 }
    }

    fn folder(&self, hwnd: HWND) -> PathBuf {
        let text = unsafe { text_of(self.child(hwnd, PLACE)) };
        PathBuf::from(text.trim().trim_matches('"'))
    }

    unsafe fn key(&self, hwnd: HWND, buttons: &[HWND], msg: &MSG) -> bool {
        let held = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.0.into()) } < 0;
        let focus = self.look.focus.get();
        let fields = [SECRET, PLACE].map(|id| self.child(hwnd, id));
        let all = |field| unsafe {
            SendMessageW(field, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        };
        unsafe {
            match VIRTUAL_KEY(msg.wParam.0 as u16) {
                VK_ESCAPE => self.look.answer.set(Some(false)),
                // The key that opened the window may still be held down.
                VK_RETURN if msg.lParam.0 & (1 << 30) != 0 => {}
                VK_RETURN if buttons.contains(&focus) => {
                    SendMessageW(focus, BM_CLICK, None, None);
                }
                VK_RETURN => self.submit(hwnd),
                VK_TAB => {
                    if let Ok(next) = GetNextDlgTabItem(hwnd, Some(focus), held(VK_SHIFT)) {
                        let _ = SetFocus(Some(next));
                        if fields.contains(&next) {
                            all(next);
                        }
                    }
                }
                VK_A if fields.contains(&focus) && held(VK_CONTROL) && !held(VK_MENU) => all(focus),
                _ => return false,
            }
        }
        true
    }

    /// The space belongs to the folder that is in the field.
    fn update(&self, hwnd: HWND) {
        let folder = self.folder(hwnd);
        let about = (self.question.about)(&folder);
        let empty = self.question.locked && unsafe { text_of(self.child(hwnd, SECRET)) }.is_empty();
        unsafe {
            let line = self.child(hwnd, ABOUT);
            let _ = SetWindowTextW(line, &HSTRING::from(about));
            let _ = InvalidateRect(Some(line), None, false);
            let ready =
                !empty && (self.question.folder.is_none() || !folder.as_os_str().is_empty());
            let _ = EnableWindow(self.child(hwnd, IDOK.0), ready);
        }
    }

    /// Without a failure the line tells what happens to the password.
    fn say(&self, hwnd: HWND, failure: &str) {
        let note = if self.question.folder.is_none() {
            self.tr(
                "The password is forgotten when you leave the archive",
                "Пароль буде забуто, щойно ви вийдете з архіву",
            )
        } else if self.question.locked {
            self.tr(
                "The password is used only for this operation",
                "Пароль використовується лише для цієї дії",
            )
        } else {
            ""
        };
        let failed = !failure.is_empty();
        self.failed.set(failed);
        let line = self.child(hwnd, NOTE);
        unsafe {
            let text = HSTRING::from(if failed { failure } else { note });
            let _ = SetWindowTextW(line, &text);
            let _ = InvalidateRect(Some(line), None, false);
            if failed {
                NotifyWinEvent(EVENT_SYSTEM_ALERT, line, OBJID_CLIENT.0, 0);
            }
        }
    }

    fn submit(&self, hwnd: HWND) {
        if !unsafe { IsWindowEnabled(self.child(hwnd, IDOK.0)) }.as_bool() {
            return;
        }
        let folder = self.folder(hwnd);
        if self.question.folder.is_some() && !folder.is_absolute() {
            self.say(
                hwnd,
                self.tr(
                    "Enter the whole path, such as D:\\Files",
                    "Введіть повний шлях, наприклад D:\\Файли",
                ),
            );
            let _ = unsafe { SetFocus(Some(self.child(hwnd, PLACE))) };
            return;
        }
        let secret = self.child(hwnd, SECRET);
        self.given.set(Some(Answer {
            folder: std::path::absolute(&folder).unwrap_or(folder),
            secret: self.question.locked.then(|| unsafe { text_of(secret) }),
        }));
        self.look.answer.set(Some(true));
    }

    unsafe fn reveal(&self, hwnd: HWND) {
        let shown = !self.shown.get();
        self.shown.set(shown);
        unsafe {
            let field = self.child(hwnd, SECRET);
            let sign = if shown { 0 } else { BULLET };
            SendMessageW(field, EM_SETPASSWORDCHAR, Some(WPARAM(sign)), None);
            let _ = InvalidateRect(Some(field), None, true);
            let name = if shown {
                self.tr("Hide the password", "Сховати пароль")
            } else {
                self.tr("Show the password", "Показати пароль")
            };
            let button = self.child(hwnd, REVEAL);
            let _ = SetWindowTextW(button, &HSTRING::from(name));
            let _ = InvalidateRect(Some(button), None, false);
        }
    }

    unsafe fn browse(&self, hwnd: HWND) {
        match dialog::search_folder(hwnd, self.uk) {
            Ok(Some(path)) => unsafe {
                let field = self.child(hwnd, PLACE);
                let _ = SetWindowTextW(field, &HSTRING::from(path.as_path()));
                let _ = SetFocus(Some(field));
                show_end(field);
            },
            Ok(None) => {}
            Err(error) => self.say(hwnd, &error.message()),
        }
    }

    fn paint(&self, dc: HDC, hwnd: HWND, w: i32) {
        self.look.paint(dc, w);
        for (id, y) in [(SECRET, 93), (PLACE, 93 + self.extra())] {
            if id == SECRET && !self.question.locked
                || id == PLACE && self.question.folder.is_none()
            {
                continue;
            }
            let focused = unsafe { GetFocus() } == self.child(hwnd, id);
            self.look
                .field(dc, [23, y, 415], focused.then_some(accent()));
        }
    }

    unsafe fn label(&self, dc: HDC, item: &DRAWITEMSTRUCT) {
        let t = &self.look.theme;
        let (font, color) = match item.CtlID as i32 {
            SECRET_NAME | PLACE_NAME => (t.small, MUTED),
            NOTE if self.failed.get() => (t.note, FAULT),
            _ => (t.note, MUTED),
        };
        let left = DRAW_TEXT_FORMAT(0);
        unsafe { self.look.line(dc, item, font, color, left) };
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Extract;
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
                buffered(item.hDC, size, |dc| match item.CtlID as i32 {
                    SECRET_NAME | PLACE_NAME | ABOUT | NOTE => d.label(dc, item),
                    BROWSE => d.look.inset(dc, item, "\u{e838}"),
                    REVEAL if d.shown.get() => d.look.inset(dc, item, "\u{e890}"),
                    REVEAL => d.look.inset(dc, item, "\u{ed1a}"),
                    CLOSE => d.look.close(dc, item),
                    _ => d.look.button(dc, item),
                });
                return LRESULT(1);
            }
            WM_CTLCOLOREDIT if !contrast => {
                let dc = HDC(w.0 as *mut _);
                SetTextColor(dc, d.look.theme.text);
                SetBkColor(dc, theme::rgb(FIELD_COLOR));
                SetDCBrushColor(dc, theme::rgb(FIELD_COLOR));
                return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
            }
            WM_COMMAND => {
                let code = (w.0 >> 16) as u32;
                match (w.0 & 0xffff) as i32 {
                    SECRET | PLACE if code == EN_CHANGE => {
                        d.update(hwnd);
                        if d.failed.get() {
                            d.say(hwnd, "");
                        }
                    }
                    SECRET | PLACE if code == EN_SETFOCUS || code == EN_KILLFOCUS => {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    id if code == BN_CLICKED && id == IDOK.0 => d.submit(hwnd),
                    id if code == BN_CLICKED && (id == IDCANCEL.0 || id == CLOSE) => {
                        d.look.answer.set(Some(false))
                    }
                    REVEAL if code == BN_CLICKED => d.reveal(hwnd),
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
