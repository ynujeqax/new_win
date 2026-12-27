//! The name, the place and the kind of a new archive, and a password for it.
//! The window is lower while there is no password.
use super::{panel::*, *};
use new_win::native::{
    archive::{Format, Level, stem},
    dialog,
    shell::operations::file_name,
};
use std::path::{Path, PathBuf};
use windows::Win32::UI::Accessibility::NotifyWinEvent;

const WIDTH: i32 = 522;
const LOW: i32 = 434;
/// The rows of the password.
const EXTRA: i32 = 85;
/// Where the line about passwords is while there is none.
const NOTE_TOP: i32 = 335;
const NAME_LABEL: i32 = 101;
const NAME: i32 = 102;
const PLACE_LABEL: i32 = 103;
const PLACE: i32 = 104;
const BROWSE: i32 = 105;
const FORMAT_LABEL: i32 = 106;
const FORMAT: i32 = 108;
const LEVEL_LABEL: i32 = 109;
const LEVEL: i32 = 110;
const PROTECT: i32 = 111;
const SECRET_LABEL: i32 = 112;
const SECRET: i32 = 113;
const REVEAL: i32 = 114;
const AGAIN_LABEL: i32 = 115;
const AGAIN: i32 = 116;
const REVEAL_AGAIN: i32 = 117;
const NOTE: i32 = 118;
const ABOUT: i32 = 119;
const ROWS: [i32; 6] = [
    SECRET_LABEL,
    SECRET,
    REVEAL,
    AGAIN_LABEL,
    AGAIN,
    REVEAL_AGAIN,
];
const BULLET: usize = 0x2022;

const FORMATS: [(Format, &str); 3] = [
    (Format::Zip, "ZIP"),
    (Format::SevenZip, "7Z"),
    (Format::Tar, "TAR"),
];
const LEVELS: [(Level, &str, &str); 3] = [
    (Level::Standard, "Standard", "Звичайне"),
    (Level::Smallest, "Smallest size", "Найменший розмір"),
    (Level::None, "No compression", "Без стиснення"),
];

pub struct Question<'a> {
    /// Without an ending.
    pub name: &'a str,
    pub folder: &'a Path,
    /// What goes into the archive.
    pub about: &'a str,
}

pub struct Answer {
    pub name: String,
    pub folder: PathBuf,
    pub format: Format,
    pub level: Level,
    pub secret: Option<String>,
}

struct Pack {
    look: Dialog,
    uk: bool,
    /// Which of the two passwords can be read.
    shown: [Cell<bool>; 2],
    protected: Cell<bool>,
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
        let title = tr("Create archive", "Створити архів");
        let state = Pack {
            look: Dialog::titled(owner, title, Mark::Archive, LOW, EXTRA),
            uk,
            shown: Default::default(),
            protected: Cell::new(false),
            failed: Cell::new(false),
            given: Cell::default(),
        };
        let class = w!("new_win.Pack");
        let size = (WIDTH, LOW);
        let panel = Panel::new(owner, class, procedure, size, &state.look, &state)?;
        let (label, kind) = (w!("STATIC"), w!("BUTTON"));
        let drawn = panel.drawn(SS_OWNERDRAW as i32);
        let icon = panel.drawn(BS_OWNERDRAW) | WS_TABSTOP.0;
        let edit = ES_AUTOHSCROLL as u32 | WS_TABSTOP.0;
        let mut icons = Vec::new();
        // Screen readers take the name of a field from the text before it.
        let text = |id, text, at| panel.child(label, text, drawn, id, at);
        text(
            NAME_LABEL,
            tr("Archive name", "Ім’я архіву"),
            [23, 65, 476, 18],
        )?;
        let name = format!("{}{}", question.name, Format::Zip.ending(Level::Standard));
        let field = panel.child(w!("EDIT"), &name, edit, NAME, [32, 96, 454, 20])?;
        SendMessageW(field, EM_LIMITTEXT, Some(WPARAM(255)), None);
        let end = question.name.encode_utf16().count() as isize;
        SendMessageW(field, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(end)));

        text(
            PLACE_LABEL,
            tr("Create in", "Створити в"),
            [23, 150, 476, 18],
        )?;
        let folder = question.folder.to_string_lossy();
        let place = panel.child(w!("EDIT"), &folder, edit, PLACE, [32, 181, 427, 20])?;
        SendMessageW(place, EM_LIMITTEXT, Some(WPARAM(32_000)), None);
        show_end(place);
        let browse = tr("Choose a folder", "Вибрати папку");
        icons.push(panel.child(kind, browse, icon, BROWSE, [465, 175, 30, 30])?);

        let lists = [
            (
                FORMAT_LABEL,
                FORMAT,
                tr("Format", "Формат"),
                [23, 159],
                FORMATS.iter().map(|f| f.1).collect::<Vec<_>>(),
            ),
            (
                LEVEL_LABEL,
                LEVEL,
                tr("Compression", "Стиснення"),
                [200, 299],
                LEVELS.iter().map(|l| tr(l.1, l.2)).collect(),
            ),
        ];
        for (name_id, id, name, [x, w], items) in lists {
            text(name_id, name, [x, 235, w, 18])?;
            panel.list(&state.look, id, [x, 257, w], &items)?;
        }
        let protect = tr("Protect with password", "Захистити паролем");
        let check = BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0;
        panel.child(kind, protect, check, PROTECT, [21, 312, 482, 26])?;
        let hidden = tr("Show the password", "Показати пароль");
        for (n, name) in [
            tr("Password", "Пароль"),
            tr("Confirm password", "Повторіть пароль"),
        ]
        .into_iter()
        .enumerate()
        {
            let ids = &ROWS[n * 3..];
            let x = [23, 270][n];
            text(ids[0], name, [x, 350, 229, 18])?;
            let style = edit | ES_PASSWORD as u32;
            let at = [x + 9, 381, 181, 20];
            let field = panel.child(w!("EDIT"), "", style, ids[1], at)?;
            SendMessageW(field, EM_LIMITTEXT, Some(WPARAM(1024)), None);
            SendMessageW(field, EM_SETPASSWORDCHAR, Some(WPARAM(BULLET)), None);
            icons.push(panel.child(kind, hidden, icon, ids[2], [x + 195, 375, 30, 30])?);
        }
        text(NOTE, "", [23, NOTE_TOP, 476, 18])?;
        text(ABOUT, question.about, [SIDE, LOW - ANSWERS, 200, 34])?;
        let create = format!("{} ZIP", tr("Create", "Створити"));
        let names = [
            tr("Cancel", "Скасувати"),
            create.as_str(),
            tr("Close", "Закрити"),
        ];
        let mut buttons = panel.footer(&state.look, names)?;
        buttons.extend(icons);
        for id in ROWS {
            let _ = ShowWindow(GetDlgItem(Some(panel.handle()), id)?, SW_HIDE);
        }
        state.update(panel.handle());
        panel.run(field, |hwnd| {
            state
                .look
                .listen(hwnd, &buttons, |msg| state.key(hwnd, &buttons, msg));
        });
        Ok(state.given.take())
    }
}

impl Pack {
    fn child(&self, hwnd: HWND, id: i32) -> HWND {
        unsafe { GetDlgItem(Some(hwnd), id) }.unwrap_or_default()
    }

    fn tr(&self, en: &'static str, uk: &'static str) -> &'static str {
        if self.uk { uk } else { en }
    }

    fn text(&self, hwnd: HWND, id: i32) -> String {
        unsafe { text_of(self.child(hwnd, id)) }
    }

    fn picked(&self, hwnd: HWND, id: i32) -> usize {
        picked(self.child(hwnd, id))
    }

    fn kind(&self, hwnd: HWND) -> (Format, Level) {
        let format = FORMATS[self.picked(hwnd, FORMAT).min(2)].0;
        (format, LEVELS[self.picked(hwnd, LEVEL).min(2)].0)
    }

    fn folder(&self, hwnd: HWND) -> PathBuf {
        PathBuf::from(self.text(hwnd, PLACE).trim().trim_matches('"'))
    }

    unsafe fn key(&self, hwnd: HWND, buttons: &[HWND], msg: &MSG) -> bool {
        let held = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.0.into()) } < 0;
        let focus = self.look.focus.get();
        let fields = [NAME, PLACE, SECRET, AGAIN].map(|id| self.child(hwnd, id));
        let lists = [FORMAT, LEVEL].map(|id| self.child(hwnd, id));
        let open = lists.contains(&focus)
            && unsafe { SendMessageW(focus, CB_GETDROPPEDSTATE, None, None) }.0 != 0;
        let all = |field| unsafe {
            SendMessageW(field, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        };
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

    /// The ending, the main button and the password follow the kind.
    fn chosen(&self, hwnd: HWND) {
        let (format, level) = self.kind(hwnd);
        let name = self.text(hwnd, NAME);
        let name = stem(&name).unwrap_or(&name);
        let name = format!("{name}{}", format.ending(level));
        let word = self.tr("Create", "Створити");
        let main = format!("{word} {}", FORMATS[self.picked(hwnd, FORMAT).min(2)].1);
        unsafe {
            let _ = SetWindowTextW(self.child(hwnd, NAME), &HSTRING::from(name));
            let button = self.child(hwnd, IDOK.0);
            let _ = SetWindowTextW(button, &HSTRING::from(main));
            let _ = InvalidateRect(Some(button), None, false);
            let protect = self.child(hwnd, PROTECT);
            let _ = EnableWindow(protect, format.locks());
            let _ = InvalidateRect(Some(protect), None, false);
            if !format.locks() && self.protected.get() {
                SendMessageW(protect, BM_SETCHECK, Some(WPARAM(0)), None);
                self.protect(hwnd, false);
            }
        }
        self.update(hwnd);
    }

    fn update(&self, hwnd: HWND) {
        let empty = |id| self.text(hwnd, id).trim().is_empty();
        let secret = |id| self.protected.get() && self.text(hwnd, id).is_empty();
        let ready = !empty(NAME) && !empty(PLACE) && !secret(SECRET) && !secret(AGAIN);
        let _ = unsafe { EnableWindow(self.child(hwnd, IDOK.0), ready) };
        self.say(hwnd, "");
    }

    /// Without a failure the line tells what a password can do.
    fn say(&self, hwnd: HWND, failure: &str) {
        let note = if !self.kind(hwnd).0.locks() {
            self.tr(
                "Only a ZIP archive can have a password",
                "Пароль можна дати лише архіву ZIP",
            )
        } else if self.protected.get() {
            self.tr(
                "Names of files can still be seen without the password",
                "Імена файлів видно й без пароля",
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

    /// Shows or takes away the two fields. What was in them goes too.
    unsafe fn protect(&self, hwnd: HWND, on: bool) {
        if self.protected.replace(on) == on {
            return;
        }
        let by = self.look.px(EXTRA) * if on { 1 } else { -1 };
        crate::surface::whole::hold(|| unsafe {
            // A field that is already visible would draw itself at once.
            if on {
                let _ = SetFocus(Some(self.child(hwnd, SECRET)));
            }
            for id in ROWS {
                let row = self.child(hwnd, id);
                let _ = ShowWindow(row, if on { SW_SHOWNA } else { SW_HIDE });
                if !on && matches!(id, SECRET | AGAIN) {
                    let _ = SetWindowTextW(row, w!(""));
                }
            }
            self.update(hwnd);
        });
        unsafe { self.look.grow(hwnd, by, &[NOTE, ABOUT, IDCANCEL.0, IDOK.0]) };
    }

    fn submit(&self, hwnd: HWND) {
        if !unsafe { IsWindowEnabled(self.child(hwnd, IDOK.0)) }.as_bool() {
            return;
        }
        let fail = |text: &str, id| {
            self.say(hwnd, text);
            let _ = unsafe { SetFocus(Some(self.child(hwnd, id))) };
        };
        let (format, level) = self.kind(hwnd);
        let ending = format.ending(level);
        let mut name = self.text(hwnd, NAME).trim().to_owned();
        if !name.to_lowercase().ends_with(ending) {
            name += ending;
        }
        // Only an ending is no name.
        let valid = file_name(&name).filter(|n| *n == name && stem(n).is_some());
        if valid.is_none() {
            return fail(
                self.tr(
                    "The name cannot be empty or contain \\ / : * ? \" < > |",
                    "Ім’я не може бути порожнім чи містити \\ / : * ? \" < > |",
                ),
                NAME,
            );
        }
        let folder = self.folder(hwnd);
        if !folder.is_absolute() || !folder.is_dir() {
            return fail(
                self.tr("There is no such folder", "Такої папки немає"),
                PLACE,
            );
        }
        if folder.join(&name).symlink_metadata().is_ok() {
            return fail(
                self.tr(
                    "This name is taken in the folder. Enter another one.",
                    "Таке ім’я в папці вже є. Введіть інше.",
                ),
                NAME,
            );
        }
        let secret = self.protected.get().then(|| self.text(hwnd, SECRET));
        if secret
            .as_ref()
            .is_some_and(|s| *s != self.text(hwnd, AGAIN))
        {
            return fail(
                self.tr("The passwords do not match", "Паролі не збігаються"),
                AGAIN,
            );
        }
        self.given.set(Some(Answer {
            name,
            folder: std::path::absolute(&folder).unwrap_or(folder),
            format,
            level,
            secret,
        }));
        self.look.answer.set(Some(true));
    }

    unsafe fn reveal(&self, hwnd: HWND, n: usize) {
        let shown = !self.shown[n].get();
        self.shown[n].set(shown);
        let field = self.child(hwnd, ROWS[n * 3 + 1]);
        let button = self.child(hwnd, ROWS[n * 3 + 2]);
        let name = if shown {
            self.tr("Hide the password", "Сховати пароль")
        } else {
            self.tr("Show the password", "Показати пароль")
        };
        unsafe {
            let sign = if shown { 0 } else { BULLET };
            SendMessageW(field, EM_SETPASSWORDCHAR, Some(WPARAM(sign)), None);
            let _ = InvalidateRect(Some(field), None, true);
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
        let focus = unsafe { GetFocus() };
        let fields = [
            (NAME, [23, 87, 476]),
            (PLACE, [23, 172, 476]),
            (SECRET, [23, 372, 229]),
            (AGAIN, [270, 372, 229]),
        ];
        let shown = if self.protected.get() { 4 } else { 2 };
        for (id, at) in &fields[..shown] {
            let ring = (focus == self.child(hwnd, *id)).then_some(accent());
            self.look.field(dc, *at, ring);
        }
    }

    /// The box keeps its role and state and looks like a switch.
    unsafe fn switch(&self, draw: &NMCUSTOMDRAW) {
        let hwnd = draw.hdr.hwndFrom;
        let (w, h) = (draw.rc.right, draw.rc.bottom);
        let on = unsafe { SendMessageW(hwnd, BM_GETCHECK, None, None) }.0 == 1;
        let off = !unsafe { IsWindowEnabled(hwnd) }.as_bool();
        let label = unsafe { text_of(hwnd) };
        let px = |v| self.look.px(v);
        buffered(draw.hdc, (w, h), |dc| {
            self.look.background(dc, top_of(hwnd), (w, h));
            let area = RECT {
                left: px(2),
                top: 0,
                right: w,
                bottom: h,
            };
            let t = &self.look.theme;
            let color = if off { theme::rgb(0x898989) } else { t.text };
            let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
            ink::text(dc, area, &label, t.strong, color, line);
            self.look.toggle(dc, (w - px(4), h / 2), on, off);
            if marked(hwnd) {
                let all = RECT { left: 0, ..area };
                ink::ring(dc, all, px(10), px(2), theme::rgb(accent()));
            }
        });
    }

    unsafe fn label(&self, dc: HDC, item: &DRAWITEMSTRUCT) {
        let t = &self.look.theme;
        let (font, color) = match item.CtlID as i32 {
            ABOUT => (t.strong, SOFT),
            NOTE if self.failed.get() => (t.note, FAULT),
            NOTE => (t.note, MUTED),
            _ => (t.small, MUTED),
        };
        let left = DRAW_TEXT_FORMAT(0);
        unsafe { self.look.line(dc, item, font, color, left) };
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Pack;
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
                if matches!(item.CtlID as i32, FORMAT | LEVEL) {
                    d.look.list_row(item);
                    return LRESULT(1);
                }
                buffered(item.hDC, size, |dc| match item.CtlID as i32 {
                    BROWSE => d.look.inset(dc, item, "\u{e838}"),
                    id @ (REVEAL | REVEAL_AGAIN) => {
                        let shown = d.shown[usize::from(id == REVEAL_AGAIN)].get();
                        let mark = if shown { "\u{e890}" } else { "\u{ed1a}" };
                        d.look.inset(dc, item, mark);
                    }
                    CLOSE => d.look.close(dc, item),
                    id if id == IDOK.0 || id == IDCANCEL.0 => d.look.button(dc, item),
                    _ => d.label(dc, item),
                });
                return LRESULT(1);
            }
            WM_NOTIFY if !contrast => {
                let header = &*(l.0 as *const NMHDR);
                if header.code == NM_CUSTOMDRAW && header.idFrom == PROTECT as usize {
                    let draw = &*(l.0 as *const NMCUSTOMDRAW);
                    if draw.dwDrawStage == CDDS_PREPAINT {
                        d.switch(draw);
                        return LRESULT(CDRF_SKIPDEFAULT as isize);
                    }
                }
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
                    NAME | PLACE | SECRET | AGAIN if code == EN_CHANGE => d.update(hwnd),
                    NAME | PLACE | SECRET | AGAIN
                        if code == EN_SETFOCUS || code == EN_KILLFOCUS =>
                    {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    FORMAT | LEVEL if code == CBN_SELCHANGE => d.chosen(hwnd),
                    PROTECT if code == BN_CLICKED => {
                        let check = d.child(hwnd, PROTECT);
                        let on = SendMessageW(check, BM_GETCHECK, None, None).0 == 1;
                        d.protect(hwnd, on);
                    }
                    id if code == BN_CLICKED && id == IDOK.0 => d.submit(hwnd),
                    id if code == BN_CLICKED && (id == IDCANCEL.0 || id == CLOSE) => {
                        d.look.answer.set(Some(false))
                    }
                    REVEAL if code == BN_CLICKED => d.reveal(hwnd, 0),
                    REVEAL_AGAIN if code == BN_CLICKED => d.reveal(hwnd, 1),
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
