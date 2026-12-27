//! Questions and notices in the style of the application. The dialog of Windows
//! remains for high contrast and when Direct2D is not available.
use crate::{
    ink,
    surface::{
        self, Surface,
        clock::{self, Clock},
        halo::Depth,
    },
    theme,
};
use new_win::start::menu::pixels;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Controls::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{Error, HSTRING, PCWSTR, Result, w},
};

pub mod affinity;
pub mod choice;
pub mod commands;
pub mod extract;
pub mod file;
pub mod find;
pub mod pack;
mod panel;
pub mod process;
pub mod rename;
pub mod run;
mod tip;

// A static control style from winuser.h.
const SS_OWNERDRAW: u32 = 13;

const BODY: i32 = 100;
const WIDTH: i32 = 510;
const SIDE: i32 = 23;
/// Where a button without a frame begins, so that its words stand on the
/// margin.
const QUIET: i32 = SIDE - 16;
const TOP: i32 = 66;
/// From the lower edge to the line above the buttons, and to the buttons.
const FOOTER: i32 = 67;
const ANSWERS: i32 = 51;
const LINE: i32 = 22;
/// Height of the amber part.
const NOTE: i32 = 60;
/// Between what is erased and the lines about it.
const LEAD: i32 = 10;

#[derive(Clone, Copy, PartialEq)]
pub enum Mark {
    Question,
    Task,
    Processor,
    Archive,
    Device,
    Names,
    Password,
    Menu,
    Warning,
    /// Files go away for good. The safe answer looks like the main one.
    Erase,
    Information,
}

#[derive(Clone, Copy)]
pub struct Action<'a> {
    pub label: &'a str,
    /// Ends or removes something that cannot be brought back.
    pub danger: bool,
}

pub struct Message<'a> {
    pub title: &'a str,
    pub body: &'a str,
    /// What is wrong and a line about it, on amber. Usually empty.
    pub note: &'a str,
    pub mark: Mark,
    pub action: Option<Action<'a>>,
    /// The safe answer. It has the first focus.
    pub dismiss: &'a str,
}

/// The first line becomes the title when it is short and something follows.
pub fn split(text: &str) -> Option<(&str, &str)> {
    let (first, rest) = text.split_once('\n')?;
    let rest = rest.trim();
    (first.chars().count() <= 60 && !rest.is_empty()).then_some((first.trim(), rest))
}

/// Why Windows refused. The usual reasons are in the language of the program,
/// others in the words of Windows, without the number that Rust adds to them.
pub fn reason(error: &io::Error, uk: bool) -> String {
    use io::ErrorKind::*;
    let code = error.raw_os_error().unwrap_or_default();
    // A Win32 error inside an HRESULT.
    let inner = (code as u32 >> 16 == 0x8007).then(|| io::Error::from_raw_os_error(code & 0xffff));
    let error = inner.as_ref().unwrap_or(error);
    let code = WIN32_ERROR(error.raw_os_error().unwrap_or_default() as u32);
    let (en, ua) = match (code, error.kind()) {
        (ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION, _) => {
            ("Open in another program.", "Відкрито в іншій програмі.")
        }
        (ERROR_ELEVATION_REQUIRED | ERROR_PRIVILEGE_NOT_HELD, _) => (
            "Administrator rights are required.",
            "Потрібні права адміністратора.",
        ),
        (
            ERROR_BAD_NETPATH
            | ERROR_BAD_NET_NAME
            | ERROR_NETNAME_DELETED
            | ERROR_NETWORK_UNREACHABLE
            | ERROR_HOST_UNREACHABLE,
            _,
        ) => (
            "The other computer does not answer.",
            "Інший комп’ютер не відповідає.",
        ),
        (ERROR_NOT_READY | ERROR_NO_SUCH_DEVICE | ERROR_DEVICE_NOT_CONNECTED, _) => {
            ("The drive is not connected.", "Диск не під’єднано.")
        }
        (ERROR_CRC | ERROR_IO_DEVICE | ERROR_FILE_CORRUPT | ERROR_DISK_CORRUPT, _) => (
            "The disk could not read or write it.",
            "Диск не зміг це прочитати або записати.",
        ),
        (ERROR_VIRUS_INFECTED | ERROR_VIRUS_DELETED, _) => {
            ("Windows found a virus in it.", "Windows виявила тут вірус.")
        }
        (ERROR_NO_ASSOCIATION, _) => (
            "No program is chosen for files of this kind.",
            "Для таких файлів не вибрано програму.",
        ),
        (ERROR_FILENAME_EXCED_RANGE, _) => ("The path is too long.", "Шлях задовгий."),
        (ERROR_CANCELLED, _) => ("Cancelled.", "Скасовано."),
        // Somebody has said it already.
        _ if error.get_ref().is_some() => return error.to_string(),
        (_, PermissionDenied) => ("Access is denied.", "Немає доступу."),
        (_, NotFound) => ("Windows cannot find it.", "Windows цього не знаходить."),
        (_, AlreadyExists) => ("This name is already taken.", "Це ім’я вже зайняте."),
        (_, StorageFull | QuotaExceeded) => ("The disk is full.", "На диску немає місця."),
        (_, ReadOnlyFilesystem) => ("The disk is write-protected.", "Диск захищено від запису."),
        (_, InvalidFilename) => (
            "Windows does not allow this name.",
            "Windows не дозволяє таке ім’я.",
        ),
        (_, OutOfMemory) => ("There is not enough memory.", "Бракує пам’яті."),
        (_, TimedOut) => (
            "There was no answer in time.",
            "Відповідь не надійшла вчасно.",
        ),
        (_, InvalidData | UnexpectedEof) => (
            "The data is damaged or has changed.",
            "Дані пошкоджені або змінилися.",
        ),
        (_, Unsupported) => ("This is not supported here.", "Тут це не підтримується."),
        _ => {
            let mut text = error.to_string();
            if let Some(at) = text.rfind(" (os error ") {
                text.truncate(at);
            }
            return text;
        }
    };
    if uk { ua } else { en }.into()
}

/// Wait for an answer. True only for an explicit choice of the action.
pub fn show(owner: Option<HWND>, message: &Message) -> bool {
    if cfg!(test) {
        return false;
    }
    if !theme::Theme::high_contrast()
        && let Ok(answer) = styled(owner, message)
    {
        return answer;
    }
    let icon = match message.mark {
        Mark::Question
        | Mark::Task
        | Mark::Processor
        | Mark::Archive
        | Mark::Device
        | Mark::Names
        | Mark::Password
        | Mark::Menu => MB_ICONQUESTION,
        Mark::Warning | Mark::Erase => MB_ICONWARNING,
        Mark::Information => MB_ICONINFORMATION,
    };
    let buttons = if message.action.is_some() {
        MB_OKCANCEL | MB_DEFBUTTON2
    } else {
        MB_OK
    };
    // The dialog is silent with an icon of this kind.
    let _ = unsafe { windows::Win32::System::Diagnostics::Debug::MessageBeep(icon) };
    let answer = named(owner, message, icon).unwrap_or_else(|_| unsafe {
        MessageBoxW(
            owner,
            &HSTRING::from(text_with_note(message)),
            &HSTRING::from(message.title),
            buttons | icon,
        )
    });
    message.action.is_some() && answer == IDOK
}

/// The dialog of Windows whose buttons say what they do. A message box has only
/// "OK" for them.
fn named(
    owner: Option<HWND>,
    message: &Message,
    icon: MESSAGEBOX_STYLE,
) -> Result<MESSAGEBOX_RESULT> {
    // One ampersand would underline the next letter.
    let label = |text: &str| HSTRING::from(text.replace('&', "&&"));
    let (title, body) = (message.title.into(), text_with_note(message).into());
    let (title, body): (HSTRING, HSTRING) = (title, body);
    let dismiss = label(message.dismiss);
    let action = message.action.map(|action| label(action.label));
    let button = |id: MESSAGEBOX_RESULT, text: &HSTRING| TASKDIALOG_BUTTON {
        nButtonID: id.0,
        pszButtonText: PCWSTR(text.as_ptr()),
    };
    let mut buttons: Vec<_> = action.iter().map(|text| button(IDOK, text)).collect();
    buttons.push(button(IDCANCEL, &dismiss));
    let picture = match icon {
        MB_ICONWARNING => IDI_WARNING,
        MB_ICONINFORMATION => IDI_INFORMATION,
        _ => IDI_QUESTION,
    };
    let mut answer = 0;
    unsafe {
        let config = TASKDIALOGCONFIG {
            cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
            hwndParent: owner.unwrap_or_default(),
            dwFlags: TDF_ALLOW_DIALOG_CANCELLATION
                | TDF_POSITION_RELATIVE_TO_WINDOW
                | TDF_USE_HICON_MAIN,
            pszWindowTitle: PCWSTR(title.as_ptr()),
            Anonymous1: TASKDIALOGCONFIG_0 {
                hMainIcon: LoadIconW(None, picture)?,
            },
            pszContent: PCWSTR(body.as_ptr()),
            cButtons: buttons.len() as u32,
            pButtons: buttons.as_ptr(),
            nDefaultButton: IDCANCEL.0,
            ..Default::default()
        };
        TaskDialogIndirect(&config, Some(&mut answer), None, None)?;
    }
    Ok(MESSAGEBOX_RESULT(answer))
}

fn text_with_note(message: &Message) -> String {
    format!("{}\n\n{}", message.body, message.note)
        .trim_end()
        .into()
}

/// The gradient of a panel from its top to its bottom, and its outline, which
/// lets the gradient through.
#[derive(Clone, Copy)]
pub struct Tone {
    pub top: u32,
    pub bottom: u32,
    pub edge: u32,
}

impl Tone {
    /// The outline for the halo, which has one colour for all four corners.
    pub fn rim(&self) -> COLORREF {
        let middle = ink::blend(theme::rgb(self.top), theme::rgb(self.bottom), 128);
        ink::blend(middle, theme::rgb(self.edge >> 8), self.edge & 255)
    }
}

const CALM: Tone = Tone {
    top: 0x272727,
    bottom: 0x1b1b1b,
    edge: theme::shade::DIALOG_EDGE,
};

/// What a button of a dialog is for.
#[derive(Clone, Copy, PartialEq)]
enum Face {
    /// The one that people most often want.
    Main,
    /// The same without a filling.
    Action,
    Plain,
    /// At the left side, without a frame.
    Quiet,
    /// Ends, removes or overwrites something.
    Danger,
    Care,
}

/// Buttons show the focus only to those who use the keyboard.
fn focused(item: &DRAWITEMSTRUCT) -> bool {
    item.itemState.0 & ODS_FOCUS.0 != 0 && panel::marked(item.hwndItem)
}

/// Begins without the focus on screen if the last thing used was the pointer.
unsafe fn hide_focus(hwnd: HWND) {
    let begin = WPARAM(UIS_INITIALIZE as usize);
    unsafe { SendMessageW(hwnd, WM_CHANGEUISTATE, Some(begin), None) };
}

struct Dialog {
    tone: Tone,
    theme: theme::Theme,
    dpi: u32,
    height: Cell<i32>,
    title: String,
    body: String,
    note: String,
    mark: Mark,
    /// Radii of the corners taken twice, and how dark the shadow is.
    corner: i32,
    depth: Depth,
    /// The button that does it, its icon if it has one, and the one that
    /// leaves everything as it is.
    main: Face,
    sign: &'static str,
    other: Face,
    content: i32,
    visible: i32,
    offset: Cell<i32>,
    /// It has more rows than it shows.
    list: Cell<HWND>,
    hot: Cell<HWND>,
    tip: tip::Tip,
    focus: Cell<HWND>,
    answer: Cell<Option<bool>>,
}

struct Owned(HWND);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

/// A window over a darkened owner.
struct Shade {
    window: HWND,
    owner: HWND,
    before: Cell<Option<crate::surface::halo::Shade>>,
}
impl Shade {
    /// Also the soft half of the outline, which is not under the window.
    fn outline(&self) {
        use crate::surface::halo;
        let shade = halo::Shade {
            over: theme::rgb(SHADE),
            share: SHADED.into(),
            to: i32::MAX,
        };
        let before = halo::shade(self.owner, halo::Under::Question, Some(shade));
        self.before.set(before);
    }
}
impl Drop for Shade {
    fn drop(&mut self) {
        use crate::surface::halo;
        halo::shade(self.owner, halo::Under::Question, self.before.get());
        // It becomes lighter and then destroys itself.
        if !change(self.window, 0.0) {
            let _ = unsafe { DestroyWindow(self.window) };
        }
    }
}
const SHADE: u32 = 0x060606;
/// Out of 255.
const SHADED: u8 = 0x8c;
/// How long it takes, and the message for each part of it.
const DARKENS: Duration = Duration::from_millis(110);
const DARKER: u32 = WM_APP + 58;

/// A shade on its way to another opacity.
struct Change {
    clock: Clock,
    start: Instant,
    from: f32,
    to: f32,
}

thread_local! {
    /// By the window of the shade.
    static CHANGES: RefCell<HashMap<isize, Change>> = RefCell::default();
}

/// Starts the way of a shade to such a part of its opacity. False when nothing
/// may move.
fn change(shade: HWND, to: f32) -> bool {
    let clock = clock::moves().then(|| Clock::new(shade, DARKER, 1));
    let Some(clock) = clock.flatten() else {
        return false;
    };
    let start = Instant::now();
    CHANGES.with_borrow_mut(|all| {
        let from = all.get(&(shade.0 as isize)).map_or(1.0 - to, Change::now);
        let next = Change {
            clock,
            start,
            from,
            to,
        };
        all.insert(shade.0 as isize, next);
    });
    darken(shade, false);
    true
}

impl Change {
    fn now(&self) -> f32 {
        let part = self.start.elapsed().as_secs_f32() / DARKENS.as_secs_f32();
        if part >= 1.0 {
            return self.to;
        }
        self.from + (self.to - self.from) * part
    }
}

/// As dark as it should be by now, or as at the end when no steps come.
fn darken(shade: HWND, late: bool) {
    let next = CHANGES.with_borrow(|all| {
        let change = all.get(&(shade.0 as isize))?;
        change.clock.answer();
        let now = if late { change.to } else { change.now() };
        Some((now, change.to))
    });
    let Some((now, to)) = next else { return };
    unsafe {
        let share = (f32::from(SHADED) * now) as u8;
        let _ = SetLayeredWindowAttributes(shade, COLORREF(0), share, LWA_ALPHA);
        if now == to {
            CHANGES.with_borrow_mut(|all| all.remove(&(shade.0 as isize)));
            let _ = KillTimer(Some(shade), 1);
            if to == 0.0 {
                let _ = DestroyWindow(shade);
            }
        }
    }
}

unsafe extern "system" fn darkening(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER | DARKER => darken(hwnd, msg == WM_TIMER),
        // With its owner.
        WM_NCDESTROY => {
            CHANGES.with_borrow_mut(|all| all.remove(&(hwnd.0 as isize)));
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// The owner accepts input again before the dialog disappears, so Windows
/// returns the activation to it.
struct Disabled(HWND);
impl Drop for Disabled {
    fn drop(&mut self) {
        unsafe {
            let _ = EnableWindow(self.0, true);
        }
    }
}

/// The first line of what is erased stands out from the others.
fn lead(mark: Mark, body: &str) -> Option<(&str, &str)> {
    body.split_once('\n').filter(|_| mark == Mark::Erase)
}

fn styled(owner: Option<HWND>, message: &Message) -> Result<bool> {
    unsafe {
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let anchor = owner.unwrap_or_else(|| GetDesktopWindow());
        GetMonitorInfoW(
            MonitorFromWindow(anchor, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        )
        .ok()?;
        let work = new_win::native::tasks::above_bars(monitor.rcWork);
        let dpi = theme::dpi(anchor);
        let px = |v| pixels(v, dpi);
        let theme = theme::Theme::new(dpi);
        let width = px(WIDTH).min(work.right - work.left - px(24));
        let inner = width - 2 * px(SIDE);
        let tall = |font, text| {
            ink::paragraph_height(font, text, inner, px(LINE)).ok_or_else(|| Error::from(E_FAIL))
        };
        let content = match lead(message.mark, message.body) {
            Some((first, rest)) => tall(theme.value, first)? + px(LEAD) + tall(theme.body, rest)?,
            None => tall(theme.body, message.body)?,
        };
        let note = if message.note.is_empty() {
            0
        } else {
            NOTE + 19
        };
        let frame = px(TOP + 26 + note + FOOTER);
        let visible = content.min((work.bottom - work.top - px(48) - frame).max(px(LINE)));
        let height = frame + visible;

        let mut around = RECT::default();
        let covers = owner.is_some_and(|hwnd| {
            GetWindowRect(hwnd, &mut around).is_ok()
                && around.bottom - around.top >= height
                && around.right - around.left >= width
        });
        let place = if covers { around } else { work };
        let x = (place.left + place.right - width) / 2;
        let y = (place.top + place.bottom - height) / 2;
        let x = x.min(work.right - width).max(work.left);
        let y = y.min(work.bottom - height).max(work.top);

        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = w!("new_win.Message");
        let spec = WNDCLASSW {
            hInstance: instance,
            lpszClassName: class,
            lpfnWndProc: Some(procedure),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        if RegisterClassW(&spec) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(Error::from_thread());
        }
        let above = owner.map_or(WINDOW_EX_STYLE(0), |hwnd| {
            WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32) & WS_EX_TOPMOST
        });
        let state = Dialog {
            tone: CALM,
            dpi,
            height: Cell::new(height),
            title: message.title.to_owned(),
            body: message.body.to_owned(),
            note: message.note.to_owned(),
            mark: message.mark,
            corner: theme::corner::DIALOG,
            depth: Depth::Dialog,
            main: match message.action {
                Some(Action { danger: true, .. }) => Face::Danger,
                _ => Face::Main,
            },
            sign: "",
            // The only button is the main one.
            other: match message.action {
                Some(_) if message.mark != Mark::Erase => Face::Plain,
                _ => Face::Main,
            },
            content,
            visible,
            offset: Cell::new(0),
            list: Cell::default(),
            hot: Cell::default(),
            tip: tip::Tip::default(),
            focus: Cell::default(),
            answer: Cell::new(None),
            theme,
        };
        let shade = match owner {
            Some(hwnd) if covers => shade(hwnd, around, above).ok(),
            _ => None,
        };
        let window = Owned(CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_CONTROLPARENT | above,
            class,
            &HSTRING::from(message.title),
            WS_POPUP | WS_CLIPCHILDREN,
            x,
            y,
            width,
            height,
            owner,
            None,
            Some(instance),
            None,
        )?);
        let hwnd = window.0;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &raw const state as isize);
        let child = |class: PCWSTR, text: &str, style: u32, id: i32, r: [i32; 4]| {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                &HSTRING::from(text),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
                r[0],
                r[1],
                r[2],
                r[3],
                Some(hwnd),
                Some(HMENU(id as isize as *mut _)),
                Some(instance),
                None,
            )
        };
        child(
            w!("STATIC"),
            &text_with_note(message),
            SS_OWNERDRAW,
            BODY,
            [px(SIDE), px(TOP), inner, visible],
        )?;
        let y = height - px(ANSWERS);
        let wide = |label| px(state.answer_width(label, "")).min(inner / 2 - px(5));
        let button = BS_OWNERDRAW as u32 | WS_TABSTOP.0;
        let mut left = width - px(SIDE - 9);
        let mut add = |label, id| {
            let w = wide(label);
            left -= w + px(9);
            child(w!("BUTTON"), label, button, id, [left, y, w, px(34)])
        };
        // The answers stand at the right side, the safe one before the other.
        let action = message.action.map(|action| add(action.label, IDOK.0));
        let dismiss = add(message.dismiss, IDCANCEL.0)?;
        let mut buttons = vec![dismiss];
        buttons.extend(action.transpose()?);
        let at = [width - px(43), px(18), px(30), px(30)];
        buttons.push(child(
            w!("BUTTON"),
            message.dismiss,
            button,
            panel::CLOSE,
            at,
        )?);
        let halo = (state.depth, state.tone.rim());
        crate::surface::halo::edged(hwnd, (width, height), px(state.corner), halo);
        hide_focus(hwnd);
        let focused = GetFocus();
        let _disabled = owner.map(|hwnd| {
            let _ = EnableWindow(hwnd, false);
            Disabled(hwnd)
        });
        state.focus.set(dismiss);
        reveal(shade.as_ref(), hwnd, dismiss);
        if matches!(message.mark, Mark::Warning | Mark::Erase) {
            let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONWARNING);
        }
        let answer = state.wait(hwnd, &buttons);
        drop(_disabled);
        // A repaint must not find the state after this function returns.
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(window);
        drop(shade);
        if !focused.is_invalid() && IsWindow(Some(focused)).as_bool() {
            let _ = SetFocus(Some(focused));
        }
        Ok(answer)
    }
}

/// Shows a question and its shade at the same time.
fn reveal(shade: Option<&Shade>, hwnd: HWND, first: HWND) {
    use crate::surface::halo;
    halo::rise(hwnd, 12);
    halo::reveal(hwnd, || unsafe {
        if let Some(shade) = shade {
            halo::cover(shade.window, true);
            let _ = ShowWindow(shade.window, SW_SHOWNA);
        }
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(first));
    });
    if let Some(shade) = shade {
        change(shade.window, 1.0);
        halo::cover(shade.window, false);
        shade.outline();
    }
}

/// Darken the owner behind the question.
unsafe fn shade(owner: HWND, r: RECT, above: WINDOW_EX_STYLE) -> Result<Shade> {
    unsafe {
        let class = w!("new_win.Shade");
        let spec = WNDCLASSW {
            hInstance: HINSTANCE(GetModuleHandleW(None)?.0),
            lpszClassName: class,
            lpfnWndProc: Some(darkening),
            hbrBackground: CreateSolidBrush(theme::rgb(SHADE)),
            ..Default::default()
        };
        if RegisterClassW(&spec) == 0 {
            let error = Error::from_thread();
            let _ = DeleteObject(spec.hbrBackground.into());
            if error.code() != ERROR_CLASS_ALREADY_EXISTS.to_hresult() {
                return Err(error);
            }
        }
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | above,
            class,
            None,
            WS_POPUP | WS_DISABLED,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            Some(owner),
            None,
            Some(spec.hInstance),
            None,
        )?;
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), SHADED, LWA_ALPHA);
        let region = CreateRectRgn(0, 0, 0, 0);
        if GetWindowRgn(owner, region) == RGN_ERROR || SetWindowRgn(hwnd, Some(region), false) == 0
        {
            let _ = DeleteObject(region.into());
        }
        Ok(Shade {
            window: hwnd,
            owner,
            before: Cell::default(),
        })
    }
}

impl Dialog {
    fn px(&self, v: i32) -> i32 {
        pixels(v, self.dpi)
    }

    unsafe fn wait(&self, hwnd: HWND, buttons: &[HWND]) -> bool {
        let mut msg = MSG::default();
        while self.answer.get().is_none() {
            unsafe {
                match GetMessageW(&mut msg, None, 0, 0).0 {
                    0 => {
                        PostQuitMessage(msg.wParam.0 as i32);
                        break;
                    }
                    -1 => break,
                    _ => {}
                }
                let ours = msg.hwnd == hwnd || IsChild(hwnd, msg.hwnd).as_bool();
                self.show_focus(hwnd, &msg);
                if ours && self.tipped(hwnd, &msg) {
                    continue;
                }
                if ours && msg.message == WM_KEYDOWN && self.key(hwnd, buttons, &msg) {
                    continue;
                }
                if ours && matches!(msg.message, WM_MOUSEMOVE | WM_MOUSELEAVE) {
                    self.hover(hwnd, buttons, &msg);
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        unsafe { self.untip(hwnd) };
        self.answer.get() == Some(true)
    }

    unsafe fn hover(&self, dialog: HWND, buttons: &[HWND], msg: &MSG) {
        let over = msg.message == WM_MOUSEMOVE && buttons.contains(&msg.hwnd);
        let next = if over { msg.hwnd } else { HWND::default() };
        let last = self.hot.replace(next);
        if last == next {
            return;
        }
        unsafe {
            self.rest(dialog, next);
            if over {
                let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: next,
                    dwHoverTime: 0,
                });
            }
            for hwnd in [last, next] {
                if !hwnd.is_invalid() {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
        }
    }

    unsafe fn key(&self, hwnd: HWND, buttons: &[HWND], msg: &MSG) -> bool {
        let repeated = msg.lParam.0 & (1 << 30) != 0;
        let page = self.visible - self.px(LINE);
        match VIRTUAL_KEY(msg.wParam.0 as u16) {
            VK_ESCAPE => self.answer.set(Some(false)),
            // The key that opened the question may still be held down.
            VK_RETURN if repeated => {}
            VK_RETURN => {
                let focus = unsafe { GetDlgCtrlID(self.focus.get()) };
                self.answer.set(Some(focus == IDOK.0));
            }
            key @ (VK_TAB | VK_LEFT | VK_RIGHT) => {
                let shift = unsafe { GetKeyState(VK_SHIFT.0.into()) } < 0;
                let back = key == VK_LEFT || key == VK_TAB && shift;
                let now = buttons.iter().position(|&b| b == self.focus.get());
                let step = if back { buttons.len() - 1 } else { 1 };
                let next = buttons[(now.unwrap_or(0) + step) % buttons.len()];
                self.focus.set(next);
                unsafe {
                    let _ = SetFocus(Some(next));
                }
            }
            VK_UP => self.scroll(hwnd, -self.px(LINE)),
            VK_DOWN => self.scroll(hwnd, self.px(LINE)),
            VK_PRIOR => self.scroll(hwnd, -page),
            VK_NEXT => self.scroll(hwnd, page),
            VK_C if unsafe { GetKeyState(VK_CONTROL.0.into()) } < 0 => {
                let _ = crate::clipboard::copy(
                    hwnd,
                    &format!("{}\n\n{}\n{}", self.title, self.body, self.note),
                );
            }
            _ => return false,
        }
        true
    }

    fn scroll(&self, hwnd: HWND, by: i32) {
        let next = (self.offset.get() + by).clamp(0, self.content - self.visible);
        if self.offset.replace(next) != next {
            unsafe {
                if let Ok(body) = GetDlgItem(Some(hwnd), BODY) {
                    let _ = InvalidateRect(Some(body), None, false);
                }
            }
        }
    }

    /// The keyboard was used, so people want to see where it is.
    unsafe fn show_focus(&self, hwnd: HWND, msg: &MSG) {
        let moves = [VK_TAB, VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN];
        if msg.message == WM_KEYDOWN && moves.iter().any(|key| msg.wParam.0 == key.0 as usize) {
            let show = WPARAM((UIS_CLEAR | UISF_HIDEFOCUS << 16) as usize);
            unsafe { SendMessageW(hwnd, WM_CHANGEUISTATE, Some(show), None) };
        }
    }

    fn background(&self, dc: HDC, top: i32, size: (i32, i32)) {
        toned(dc, &self.tone, self.height.get(), top, size);
    }

    /// The panel with its title and the line above the buttons.
    fn frame(&self, dc: HDC, w: i32, icon: Option<(&str, u32)>) {
        self.heading(dc, w, icon);
        let (px, h) = (|v| self.px(v), self.height.get());
        let rule = RECT {
            left: 0,
            top: h - px(FOOTER),
            right: w,
            bottom: h - px(FOOTER) + px(1),
        };
        ink::rounded(dc, rule, 0, theme::rgba(theme::shade::LINE));
        self.outline(dc, w);
    }

    fn outline(&self, dc: HDC, w: i32) {
        let size = (w, self.height.get());
        outline(dc, &self.tone, size, self.px(self.corner), self.px(1));
    }

    /// The panel with its title. `icon` is a glyph and its colour.
    fn heading(&self, dc: HDC, w: i32, icon: Option<(&str, u32)>) {
        let (px, t) = (|v| self.px(v), &self.theme);
        self.background(dc, 0, (w, self.height.get()));
        if let Some((glyph, color)) = icon {
            let area = RECT {
                left: px(23),
                top: px(23),
                right: px(43),
                bottom: px(43),
            };
            let font = (t.symbol, px(20));
            ink::mark(dc, area, glyph, font, theme::rgb(color), DT_CENTER);
        }
        let title = RECT {
            left: px(55),
            top: px(20),
            right: w - px(52),
            bottom: px(46),
        };
        let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        ink::text(dc, title, &self.title, t.question, t.text, line);
    }

    fn paint(&self, dc: HDC, w: i32) {
        let accent = panel::accent();
        self.frame(
            dc,
            w,
            Some(match self.mark {
                Mark::Question => ("\u{e9ce}", accent),
                Mark::Task => ("\u{e756}", accent),
                Mark::Processor => ("\u{eea1}", accent),
                Mark::Archive => ("\u{f012}", accent),
                Mark::Device => ("\u{e8ea}", accent),
                Mark::Names => ("\u{e70f}", accent),
                Mark::Password => ("\u{e1f6}", accent),
                Mark::Menu => ("\u{e9e9}", accent),
                Mark::Warning => ("\u{e7ba}", 0xffca89),
                Mark::Erase => ("\u{e74d}", 0xff96a0),
                Mark::Information => ("\u{e946}", 0x83ccff),
            }),
        );
        if let Some((first, second)) = self.note.split_once('\n') {
            let bottom = self.height.get() - self.px(FOOTER + 28);
            let area = RECT {
                left: self.px(SIDE),
                top: bottom - self.px(NOTE),
                right: w - self.px(SIDE),
                bottom,
            };
            self.caution(dc, area, [first, second], 0xffca89);
        }
    }

    /// What may go wrong and a line about it.
    fn caution(&self, dc: HDC, area: RECT, [first, second]: [&str; 2], color: u32) {
        let (px, t) = (|v| self.px(v), &self.theme);
        let (fill, edge) = (
            theme::rgba(color << 8 | 0x0a),
            theme::rgba(color << 8 | 0x30),
        );
        ink::framed(dc, area, px(18), fill, edge);
        let part = |x: i32, y: i32, h: i32| RECT {
            left: area.left + px(x),
            top: area.top + px(y),
            right: area.right - px(14),
            bottom: area.top + px(y + h),
        };
        let tint = theme::rgb(color);
        let icon = RECT {
            right: area.left + px(29),
            ..part(13, 12, 16)
        };
        ink::mark(
            dc,
            icon,
            "\u{e946}",
            (t.small_symbol, px(15)),
            tint,
            DT_CENTER,
        );
        let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        ink::text(dc, part(38, 10, 20), first, t.strong, tint, line);
        ink::text(dc, part(38, 31, 18), second, t.note, t.soft, line);
    }

    fn body(&self, dc: HDC, (w, h): (i32, i32)) {
        self.background(dc, self.px(TOP), (w, h));
        let area = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        let (t, line) = (&self.theme, self.px(LINE));
        let (mut rest, mut offset) = (self.body.as_str(), self.offset.get());
        if let Some((first, more)) = lead(self.mark, &self.body) {
            ink::paragraph(dc, area, first, t.value, t.text, line, offset);
            rest = more;
            offset -=
                self.px(LEAD) + ink::paragraph_height(t.value, first, w, line).unwrap_or(line);
        }
        ink::paragraph(dc, area, rest, t.body, t.soft, line, offset);
        let hidden = self.content - self.visible;
        if hidden > 0 {
            let size = (h * h / self.content).max(self.px(24)).min(h);
            let top = (h - size) * self.offset.get() / hidden;
            let thumb = RECT {
                left: w - self.px(3),
                top,
                right: w,
                bottom: top + size,
            };
            ink::rounded(dc, thumb, self.px(3), theme::rgba(theme::shade::THUMB));
        }
    }

    /// How wide a button is with this label, without the scale of the display.
    /// There is no longest width as elsewhere: people must read the whole answer.
    fn answer_width(&self, label: &str, mark: &str) -> i32 {
        let icon = if mark.is_empty() { 0 } else { 23 };
        (self.wide(self.theme.strong, label) + 32 + icon).max(96)
    }

    /// The width of a text without the scale of the display.
    fn wide(&self, font: HFONT, text: &str) -> i32 {
        let text = ink::measure(font, text).map_or(0, |(w, _)| w);
        (text * 96 + self.dpi as i32 - 1) / self.dpi as i32
    }

    /// The button that does it, or the one that leaves everything as it is.
    fn button(&self, dc: HDC, item: &DRAWITEMSTRUCT) {
        if item.CtlID == IDOK.0 as u32 {
            self.answer(dc, item, self.main, self.sign);
        } else {
            self.answer(dc, item, self.other, "");
        }
    }

    /// Any button with a label, and an icon before it if there is one.
    fn answer(&self, dc: HDC, item: &DRAWITEMSTRUCT, face: Face, mark: &str) {
        let area = item.rcItem;
        let (w, h) = (area.right, area.bottom);
        self.background(dc, panel::top_of(item.hwndItem), (w, h));
        let text = self.plate(dc, item, area, face);
        let (px, t) = (|v| self.px(v), &self.theme);
        let label = unsafe { panel::text_of(item.hwndItem) };
        let mut inner = area;
        if !mark.is_empty() {
            let wide = ink::measure(t.strong, &label).map_or(0, |(w, _)| w);
            inner.left = ((w - wide - px(23)) / 2).max(px(8));
            inner.right = inner.left + px(16);
            ink::mark(dc, inner, mark, (t.symbol, px(16)), text, DT_CENTER);
            inner.left += px(23);
            inner.right = (inner.left + wide + px(2)).min(w);
        }
        let line = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        ink::text(dc, inner, &label, t.strong, text, line);
    }

    /// The button itself. Returns the colour for what stands on it.
    fn plate(&self, dc: HDC, item: &DRAWITEMSTRUCT, area: RECT, face: Face) -> COLORREF {
        let state = item.itemState.0;
        let pressed = state & ODS_SELECTED.0 != 0;
        let hot = self.hot.get() == item.hwndItem;
        let more = match (pressed, hot) {
            (true, _) => 0x19,
            (_, true) => 0x0c,
            _ => 0,
        };
        let (fill, edge, text) = match face {
            _ if state & ODS_DISABLED.0 != 0 => (0xffffff07, 0xffffff0c, 0x898989),
            Face::Main => {
                let fill = match more {
                    0x19 => 0xa698ecff,
                    0x0c => 0xcbc0ffff,
                    _ => 0xbdb0ffff,
                };
                let fill = theme::accented_part(fill);
                (fill, fill, 0x1c1c1c)
            }
            Face::Action => (
                theme::accented_part(0xbdafff1c) + more,
                theme::accented_part(0xbdb1ff13),
                theme::accented(0xd3caff),
            ),
            Face::Plain => (0xffffff0d + more, 0xffffff1c, 0xf2f2f2),
            Face::Quiet => (0xffffff00 + more, 0xffffff00, 0xdfdfdf),
            Face::Danger => (0xff65750d + more, 0xff929d44, 0xff96a0),
            Face::Care => (0xffc8860d + more, 0xffcb7e30, 0xffca89),
        };
        let corner = self.px(theme::corner::BUTTON);
        ink::framed(dc, area, corner, theme::rgba(fill), theme::rgba(edge));
        if focused(item) {
            // A light ring disappears on the light main button.
            let main = face == Face::Main;
            let inset = if main { self.px(2) } else { 0 };
            let ring = RECT {
                left: area.left + inset,
                top: area.top + inset,
                right: area.right - inset,
                bottom: area.bottom - inset,
            };
            let color = theme::rgb(if main { 0x1c1c1c } else { panel::accent() });
            ink::ring(dc, ring, corner - inset, self.px(2), color);
        }
        theme::rgb(text)
    }
}
/// The part of the gradient of a panel below a child at `top`.
pub fn toned(dc: HDC, tone: &Tone, height: i32, top: i32, (w, h): (i32, i32)) {
    let last = (height - 1).max(1);
    let from = theme::rgb(tone.top);
    let to = theme::rgb(tone.bottom);
    ink::settle(dc);
    for y in 0..h {
        let share = ((top + y).clamp(0, last) * 255 / last) as u32;
        let row = RECT {
            left: 0,
            top: y,
            right: w,
            bottom: y + 1,
        };
        unsafe {
            SetDCBrushColor(dc, ink::blend(from, to, share));
            FillRect(dc, &row, HBRUSH(GetStockObject(DC_BRUSH).0));
        }
    }
}

/// The thin outline of a panel. The halo continues it at the corners.
pub fn outline(dc: HDC, tone: &Tone, (right, bottom): (i32, i32), corner: i32, width: i32) {
    let area = RECT {
        left: 0,
        top: 0,
        right,
        bottom,
    };
    ink::ring(dc, area, corner, width, theme::rgba(tone.edge));
}
/// Draws one control, on a display only when it is complete.
pub fn buffered(dc: HDC, area: (i32, i32), paint: impl Fn(HDC)) {
    let whole = RECT {
        left: 0,
        top: 0,
        right: area.0,
        bottom: area.1,
    };
    surface::unseen(dc, area, |dc| ink::together(dc, whole, || paint(dc)));
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Dialog;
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
                buffered(item.hDC, size, |dc| match item.CtlID as i32 {
                    BODY => d.body(dc, size),
                    panel::CLOSE => d.close(dc, item),
                    _ => d.button(dc, item),
                });
                return LRESULT(1);
            }
            WM_COMMAND if (w.0 >> 16) as u32 == BN_CLICKED => match (w.0 & 0xffff) as i32 {
                id if id == IDOK.0 => d.answer.set(Some(true)),
                id if id == IDCANCEL.0 || id == panel::CLOSE => d.answer.set(Some(false)),
                _ => {}
            },
            WM_MOUSEWHEEL => {
                let ticks = i32::from((w.0 >> 16) as i16);
                d.scroll(hwnd, -ticks * 3 * d.px(LINE) / 120);
            }
            WM_SETFOCUS => {
                let _ = SetFocus(Some(d.focus.get()));
            }
            WM_CLOSE | WM_DESTROY => {
                if d.answer.get().is_none() {
                    d.answer.set(Some(false));
                }
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_short_first_line_becomes_the_title() {
        assert_eq!(
            split("End this program?\n\napp.exe\nPID 7"),
            Some(("End this program?", "app.exe\nPID 7"))
        );
        assert_eq!(split("Only one line"), None);
        assert_eq!(split("Title without text\n\n"), None);
        assert_eq!(split(&format!("{}\nrest", "long ".repeat(20))), None);
    }

    #[test]
    fn a_reason_is_in_the_language_of_the_program_and_has_no_number() {
        use std::io::{Error, ErrorKind};
        for code in [5, 0x8007_0005_u32 as i32] {
            let denied = Error::from_raw_os_error(code);
            assert_eq!(reason(&denied, true), "Немає доступу.");
            assert_eq!(reason(&denied, false), "Access is denied.");
        }
        assert_eq!(
            reason(&ErrorKind::NotFound.into(), true),
            "Windows цього не знаходить."
        );
        assert_eq!(reason(&Error::other("own words"), true), "own words");
        // A service cannot be started: only Windows has words for this.
        let rare = reason(&Error::from_raw_os_error(1058), true);
        assert!(!rare.is_empty() && !rare.contains("error 1058"), "{rare}");
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateDesktopW(
            name: PCWSTR,
            device: PCWSTR,
            mode: *const std::ffi::c_void,
            flags: u32,
            access: u32,
            security: *const std::ffi::c_void,
        ) -> *mut std::ffi::c_void;
        fn SetThreadDesktop(desktop: *mut std::ffi::c_void) -> windows::core::BOOL;
        fn CloseDesktop(desktop: *mut std::ffi::c_void) -> windows::core::BOOL;
    }

    /// Windows of this thread open on a desktop that is never shown.
    pub(crate) fn unseen<T>(work: impl FnOnce() -> T) -> T {
        use windows::Win32::System::Threading::GetCurrentThreadId;
        unsafe {
            let name = HSTRING::from(format!("new_win-unseen-{}", GetCurrentThreadId()));
            let none = std::ptr::null();
            let name = PCWSTR(name.as_ptr());
            let desktop = CreateDesktopW(name, PCWSTR::null(), none, 0, 0x1ff, none);
            assert!(!desktop.is_null() && SetThreadDesktop(desktop).as_bool());
            let result = work();
            let _ = CloseDesktop(desktop);
            result
        }
    }

    /// Makes a window of this thread the active one. Windows can refuse that
    /// for a while, also on a desktop that is not shown.
    pub(crate) fn activate(window: HWND) {
        for _ in 0..200 {
            unsafe {
                let _ = SetForegroundWindow(window);
                if GetActiveWindow() == window {
                    return;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        panic!("Windows brings no window to the front now");
    }

    /// At times Windows lets no program bring a window to the front, also on
    /// this desktop. What needs that cannot be checked then.
    pub(crate) fn may_come_forward(window: HWND) -> bool {
        let allowed = (0..30).any(|_| {
            let front = unsafe { SetForegroundWindow(window) }.as_bool();
            if !front {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            front
        });
        if !allowed {
            eprintln!("not checked: Windows brings no window to the front now");
        }
        allowed
    }

    thread_local! {
        static ASKED: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
    }

    /// The first lines of the questions that `work` asks. All get a yes.
    pub(crate) fn agree(work: impl FnOnce()) -> Vec<String> {
        ASKED.set(Some(Vec::new()));
        work();
        ASKED.take().unwrap()
    }

    /// Like the real question, only over a window that can be seen.
    pub(crate) fn agreed(owner: HWND, text: &str) -> bool {
        ASKED.with_borrow_mut(|asked| {
            let seen = unsafe { IsWindowVisible(owner) }.as_bool();
            let Some(asked) = asked.as_mut().filter(|_| seen) else {
                return false;
            };
            asked.push(text.lines().next().unwrap_or_default().into());
            true
        })
    }

    /// On a desktop that is never shown.
    #[test]
    fn the_dialog_of_windows_names_the_action_and_starts_on_the_safe_answer() {
        use std::{sync::mpsc::channel, thread, time::Duration};
        use windows::Win32::System::Threading::GetCurrentThreadId;
        unsafe extern "system" fn add(hwnd: HWND, all: LPARAM) -> windows::core::BOOL {
            unsafe { (*(all.0 as *mut Vec<HWND>)).push(hwnd) };
            true.into()
        }
        fn text(hwnd: HWND) -> String {
            let mut text = [0; 200];
            let n = unsafe { GetWindowTextW(hwnd, &mut text) } as usize;
            String::from_utf16_lossy(&text[..n])
        }
        let press = (TDM_CLICK_BUTTON.0 as u32, IDOK.0 as usize);
        for (message, expected) in [(press, IDOK), ((WM_CLOSE, 0), IDCANCEL)] {
            let (send, started) = channel();
            let asked = thread::spawn(move || {
                unseen(|| {
                    send.send(unsafe { GetCurrentThreadId() }).unwrap();
                    let message = Message {
                        title: "Завершити дерево?",
                        body: "notes.exe",
                        note: "Незбережене зникне.",
                        mark: Mark::Warning,
                        action: Some(Action {
                            label: "Завершити R&D",
                            danger: true,
                        }),
                        dismiss: "Скасувати",
                    };
                    named(None, &message, MB_ICONWARNING)
                })
            });
            let id = started.recv().unwrap();
            // The buttons and whether Enter presses them. Nothing has the
            // focus on such a desktop.
            let mut buttons = Vec::new();
            while buttons.len() < 2 && !asked.is_finished() {
                thread::sleep(Duration::from_millis(20));
                let (mut tops, mut inside) = (Vec::<HWND>::new(), Vec::<HWND>::new());
                unsafe {
                    let _ = EnumThreadWindows(id, Some(add), LPARAM(&raw mut tops as isize));
                    let Some(&dialog) = tops.iter().find(|h| text(**h) == "Завершити дерево?")
                    else {
                        continue;
                    };
                    let all = LPARAM(&raw mut inside as isize);
                    let _ = EnumChildWindows(Some(dialog), Some(add), all);
                    inside.retain(|h| text(*h).chars().count() > 1);
                    buttons = inside
                        .iter()
                        .map(|h| {
                            let style = GetWindowLongPtrW(*h, GWL_STYLE) as i32;
                            (text(*h), style & 0xf == BS_DEFPUSHBUTTON)
                        })
                        .collect();
                    if buttons.len() == 2 {
                        let (message, id) = message;
                        let _ = PostMessageW(Some(dialog), message, WPARAM(id), LPARAM(0));
                    }
                }
            }
            assert_eq!(asked.join().unwrap().unwrap(), expected);
            let expected = [("Завершити R&&D".into(), false), ("Скасувати".into(), true)];
            assert_eq!(buttons, expected);
        }
    }
}
