#![windows_subsystem = "windows"]
// The shared modules have their tests in the program itself.
#![cfg(not(test))]
//! The window of the installer, see `new_win::native::setup` for what it does.
//! `tools/setup.ps1` puts the program behind the code of this one. Without
//! such a load it is the program that stays beside new_win and removes it.
#[allow(dead_code)]
mod ink;
#[allow(dead_code)]
mod surface;
#[allow(dead_code)]
mod theme;

use new_win::{
    native::{
        dialog,
        setup::{self, Left, Load, Wishes},
        shell::transfer::Task,
        tasks::Surface,
    },
    start::menu::pixels,
};
use std::{
    cell::{Cell, RefCell},
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc::{Receiver, Sender, channel},
};
use theme::{Theme, corner, rgb, rgba, shade, sign, size};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::*,
        UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{BOOL, HSTRING, PCWSTR, Result, w},
};

const WIDTH: i32 = 560;
const INNER: i32 = WIDTH - 2 * size::PAGE;
/// For the choice at the installation, and for the question before a removal.
const HEIGHT: i32 = 500;
const SHORT: i32 = 300;

const NEWS: u32 = WM_APP + 1;

/// The version behind this code.
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The one that `App::novelties` tells about. A later one says nothing until
/// its own list is written.
const TOLD: [u16; 2] = [2, 4];

const FOLDER: u16 = 100;
const BROWSE: u16 = 101;
const STARTUP: u16 = 102;
const FOLDERS: u16 = 103;
const MENU: u16 = 104;
const DESKTOP: u16 = 105;
const ALL: u16 = 106;
const STATUS: u16 = 107;
const LANGUAGE: u16 = 108;
const MAIN: u16 = IDOK.0 as u16;
const CLOSE: u16 = IDCANCEL.0 as u16;

const SS_OWNERDRAW: u32 = 13;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Install,
    Renew,
    Remove,
}

#[derive(Clone, PartialEq)]
enum Page {
    Choose,
    /// The step that runs now.
    Work(usize),
    /// Whether the taskbar runs already.
    Done(bool),
    Failed(String),
}

enum News {
    Step(usize),
    Done(bool),
    Failed(io::Error),
    /// The new version did not start. Whether the one before it is back.
    Returned(bool),
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Page,
    Heading,
    Body,
    Note,
    Centre(bool),
    Step(bool),
    /// A name, a note below it and keys at the end.
    Fact,
    Path,
    Switch,
    Field,
    Main(&'static str),
    Danger(&'static str),
    Plain,
}

struct Part {
    window: HWND,
    id: u16,
    look: Look,
}

/// A name in English and in Ukrainian, the same for a note, and keys.
type Fact = ([&'static str; 2], [&'static str; 2], &'static str);

/// A mark that only repeats what words say.
type Mark = ([i32; 3], &'static str, u32);

struct App<'a> {
    runtime: &'a surface::Runtime,
    window: Cell<HWND>,
    icon: Cell<HICON>,
    /// Where the keyboard was when another window came to the front.
    focus: Cell<HWND>,
    theme: RefCell<Rc<Theme>>,
    dpi: Cell<u32>,
    mode: Mode,
    /// The version that is replaced.
    before: Option<[u16; 3]>,
    megabytes: usize,
    page: RefCell<Page>,
    parts: RefCell<Vec<Part>>,
    cards: RefCell<Vec<[i32; 4]>>,
    marks: RefCell<Vec<Mark>>,
    folder: RefCell<PathBuf>,
    wishes: Cell<Wishes>,
    /// The settings go too.
    all: Cell<bool>,
    news: (Sender<News>, Receiver<News>),
}

fn main() -> Result<()> {
    unsafe {
        // Nothing beside a downloaded file may become a part of the installer.
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
    // No process that works in a folder lets it go.
    if let Some(system) = std::env::var_os("SystemRoot") {
        let _ = std::env::set_current_dir(system);
    }
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let Some(answer) = setup::obey(&args) {
        std::process::exit(answer.0 as i32);
    }
    let runtime = surface::Runtime::enter()?;
    let own = std::env::current_exe().unwrap_or_default();
    let installed = setup::installed();
    let (mode, size) = match (Load::read(&own), &installed) {
        (Ok(Some(load)), Some(_)) => (Mode::Renew, load.size()),
        (Ok(Some(load)), None) => (Mode::Install, load.size()),
        (Ok(None), Some(folder)) if setup::same(&own, &folder.join(setup::REMOVER)) => {
            (Mode::Remove, 0)
        }
        _ => {
            let folder = setup::usual().unwrap_or_default();
            let text = tr(
                Wishes::now(&folder).ukrainian,
                "This file is damaged or incomplete. Download the installer again.",
                "Файл пошкоджено або завантажено не повністю. Завантажте інсталятор ще раз.",
            );
            let text = HSTRING::from(text);
            unsafe { MessageBoxW(None, &text, w!("new_win"), MB_ICONERROR) };
            std::process::exit(ERROR_INVALID_DATA.0 as i32);
        }
    };
    let folder = match installed {
        Some(folder) => folder,
        None => setup::usual()?,
    };
    let result = App::run(&runtime, mode, folder, size);
    ink::close();
    result
}

fn tr(uk: bool, english: &'static str, ukrainian: &'static str) -> &'static str {
    if uk { ukrainian } else { english }
}

fn rect([left, top, width, height]: [i32; 4]) -> RECT {
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

fn text_of(window: HWND) -> String {
    unsafe {
        let mut text = vec![0; GetWindowTextLengthW(window) as usize + 1];
        let length = GetWindowTextW(window, &mut text) as usize;
        String::from_utf16_lossy(&text[..length])
    }
}

/// The keyboard was used, so the focus is worth showing.
fn marked(window: HWND) -> bool {
    let state = unsafe { SendMessageW(window, WM_QUERYUISTATE, None, None) };
    state.0 as u32 & UISF_HIDEFOCUS == 0 && unsafe { GetFocus() } == window
}

/// Draws a child aside, so that no half of it is ever seen.
fn buffered(dc: HDC, size: (i32, i32), paint: impl Fn(HDC, RECT)) {
    let whole = rect([0, 0, size.0, size.1]);
    let paint = |dc| ink::together(dc, whole, || paint(dc, whole));
    surface::unseen(dc, size, paint);
}

impl App<'_> {
    fn run(runtime: &surface::Runtime, mode: Mode, folder: PathBuf, bytes: usize) -> Result<()> {
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            let app = App {
                runtime,
                window: Cell::default(),
                icon: Cell::default(),
                focus: Cell::default(),
                theme: RefCell::new(Rc::new(Theme::new(96))),
                dpi: Cell::new(96),
                mode,
                before: setup::version(),
                megabytes: bytes.div_ceil(1 << 20),
                page: RefCell::new(Page::Choose),
                parts: RefCell::default(),
                cards: RefCell::default(),
                marks: RefCell::default(),
                wishes: Cell::new(Wishes::now(&folder)),
                folder: RefCell::new(folder),
                all: Cell::new(false),
                news: channel(),
            };
            let class = w!("new_win.Setup");
            let spec = WNDCLASSW {
                hInstance: instance,
                lpszClassName: class,
                lpfnWndProc: Some(procedure),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hIcon: LoadIconW(Some(instance), PCWSTR(1 as _))?,
                ..Default::default()
            };
            RegisterClassW(&spec);
            let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
            let window = CreateWindowExW(
                // Its parts change together, no half of a page is ever seen.
                WS_EX_CONTROLPARENT | WS_EX_COMPOSITED,
                class,
                &HSTRING::from(app.title()),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                100,
                100,
                None,
                None,
                Some(instance),
                Some((&raw const app).cast()),
            )?;
            app.window.set(window);
            surface::halo::soften(window);
            let _watch = runtime.watch_text_size(window);
            app.fit(true);
            app.restyle();
            // The first frame that is seen is a finished one.
            app.cloak(true);
            let _ = ShowWindow(window, SW_SHOWNORMAL);
            let all = RDW_INVALIDATE | RDW_UPDATENOW | RDW_ALLCHILDREN;
            let _ = RedrawWindow(Some(window), None, None, all);
            let _ = DwmFlush();
            app.cloak(false);
            let _ = SetForegroundWindow(window);

            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                if !IsDialogMessageW(window, &message).as_bool() {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
        Ok(())
    }

    fn cloak(&self, on: bool) {
        let on = BOOL::from(on);
        let _ = unsafe {
            DwmSetWindowAttribute(self.window.get(), DWMWA_CLOAK, (&raw const on).cast(), 4)
        };
    }

    fn tr(&self, english: &'static str, ukrainian: &'static str) -> &'static str {
        tr(self.wishes.get().ukrainian, english, ukrainian)
    }

    fn px(&self, value: i32) -> i32 {
        pixels(value, self.dpi.get())
    }

    fn height(&self) -> i32 {
        if self.mode == Mode::Remove {
            SHORT
        } else {
            HEIGHT
        }
    }

    /// The size for this display and this size of text, but never larger than
    /// the display.
    fn fit(&self, centre: bool) {
        let window = self.window.get();
        unsafe {
            let display = GetDpiForWindow(window).max(96);
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let nearest = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
            let _ = GetMonitorInfoW(nearest, &mut monitor);
            let work = monitor.rcWork;
            let style = WINDOW_STYLE(GetWindowLongW(window, GWL_STYLE) as u32);
            let outer = || {
                let dpi = theme::dpi(window);
                let mut r = rect([0, 0, pixels(WIDTH, dpi), pixels(self.height(), dpi)]);
                let _ =
                    AdjustWindowRectExForDpi(&mut r, style, false, WS_EX_CONTROLPARENT, display);
                (r.right - r.left, r.bottom - r.top)
            };
            let mut text = self.runtime.text_size().clamp(100, 225);
            theme::set_text_size(text);
            while text > 100
                && (outer().0 > work.right - work.left || outer().1 > work.bottom - work.top)
            {
                text -= 5;
                theme::set_text_size(text);
            }
            let (width, height) = outer();
            let (x, y) = (
                (work.left + work.right - width) / 2,
                (work.top + work.bottom - height) / 2,
            );
            let how = SWP_NOZORDER | SWP_NOACTIVATE;
            let how = if centre { how } else { how | SWP_NOMOVE };
            let _ = SetWindowPos(window, None, x, y, width, height, how);
            self.dpi.set(theme::dpi(window));
        }
    }

    /// The colours and fonts as Windows has them now.
    fn restyle(&self) {
        *self.theme.borrow_mut() = Rc::new(Theme::new(self.dpi.get()));
        let theme = self.theme.borrow().clone();
        let dark = BOOL::from(!theme.contrast);
        // The caption goes over into the page. High contrast has its own.
        let colour = if theme.contrast {
            COLORREF(DWMWA_COLOR_DEFAULT)
        } else {
            theme.bg
        };
        unsafe {
            let window = self.window.get();
            for (what, value) in [
                (DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const dark).cast()),
                (DWMWA_CAPTION_COLOR, (&raw const colour).cast()),
            ] {
                let _ = DwmSetWindowAttribute(window, what, value, 4);
            }
            let (module, side) = (GetModuleHandleW(None).unwrap_or_default(), self.px(44));
            let icon = LoadIconWithScaleDown(Some(module.into()), PCWSTR(1 as _), side, side);
            let old = self.icon.replace(icon.unwrap_or_default());
            if !old.is_invalid() {
                let _ = DestroyIcon(old);
            }
        }
        self.build();
    }

    fn title(&self) -> &'static str {
        match (&*self.page.borrow(), self.mode) {
            (Page::Done(_), Mode::Install) => {
                self.tr("new_win is installed", "new_win встановлено")
            }
            (Page::Done(_), Mode::Renew) => self.tr("new_win is updated", "new_win оновлено"),
            (Page::Done(_), Mode::Remove) => self.tr("new_win is removed", "new_win видалено"),
            (Page::Failed(_), Mode::Install) => {
                self.tr("new_win was not installed", "Не вдалося встановити new_win")
            }
            (Page::Failed(_), Mode::Renew) => {
                self.tr("new_win was not updated", "Не вдалося оновити new_win")
            }
            (Page::Failed(_), Mode::Remove) => {
                self.tr("new_win was not removed", "Не вдалося видалити new_win")
            }
            (_, Mode::Install) => self.tr("Install new_win", "Встановлення new_win"),
            (_, Mode::Renew) => self.tr("Update new_win", "Оновлення new_win"),
            (_, Mode::Remove) => self.tr("Remove new_win", "Видалення new_win"),
        }
    }

    fn steps(&self) -> [&'static str; 3] {
        let close = self.tr(
            "Close new_win if it is running",
            "Закрити new_win, якщо він працює",
        );
        if self.mode == Mode::Remove {
            [
                close,
                self.tr(
                    "Remove the files, Windows asks for permission",
                    "Прибрати файли, Windows попросить дозвіл",
                ),
                self.tr(
                    "Remove the start with Windows and the shortcuts",
                    "Прибрати автозапуск і ярлики",
                ),
            ]
        } else {
            [
                close,
                self.tr(
                    "Copy the files, Windows asks for permission",
                    "Скопіювати файли, Windows попросить дозвіл",
                ),
                self.tr("Apply your choice", "Застосувати ваш вибір"),
            ]
        }
    }

    /// Makes the controls of the present page.
    fn build(&self) {
        let window = self.window.get();
        let title = self.title();
        let _ = unsafe { SetWindowTextW(window, &HSTRING::from(title)) };
        let before = unsafe { GetDlgCtrlID(GetFocus()) } as u16;
        let old = self.parts.take();
        self.cards.take();
        self.marks.take();
        for part in old {
            let _ = unsafe { DestroyWindow(part.window) };
        }
        let page = self.page.borrow().clone();
        let first = match (&page, self.mode) {
            (Page::Choose, Mode::Remove) => self.question(title),
            (Page::Choose, _) => self.choice(title),
            (Page::Work(step), _) => self.work(title, *step),
            (Page::Done(running), _) => self.done(title, *running),
            (Page::Failed(text), _) => self.failed(title, text),
        };
        unsafe {
            let parts = self.parts.borrow();
            let find = |id| parts.iter().find(|part| part.id == id && id != 0);
            let focus = find(before).or(find(first));
            let _ = SetFocus(Some(focus.map_or(window, |part| part.window)));
            let all = RDW_INVALIDATE | RDW_ALLCHILDREN;
            let _ = RedrawWindow(Some(window), None, None, all);
        }
    }

    fn add(&self, id: u16, look: Look, text: &str, area: [i32; 4]) -> HWND {
        let button = |kind: i32| (w!("BUTTON"), kind as u32 | WS_TABSTOP.0);
        let (class, style) = match look {
            Look::Switch => button(BS_AUTOCHECKBOX),
            Look::Main(_) => button(BS_DEFPUSHBUTTON),
            Look::Danger(_) | Look::Plain => button(BS_PUSHBUTTON),
            Look::Field => (w!("EDIT"), ES_AUTOHSCROLL as u32 | WS_TABSTOP.0),
            _ => (w!("STATIC"), SS_OWNERDRAW),
        };
        let [x, y, w, h] = area.map(|v| self.px(v));
        let made = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                &HSTRING::from(text),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
                x,
                y,
                w,
                h,
                Some(self.window.get()),
                Some(HMENU(usize::from(id) as *mut _)),
                None,
                None,
            )
        };
        let window = made.unwrap_or_default();
        if look == Look::Field {
            surface::field::take_whole(window);
        }
        self.parts.borrow_mut().push(Part { window, id, look });
        window
    }

    fn switch(&self, id: u16, on: bool, text: &str, area: [i32; 4]) {
        let window = self.add(id, Look::Switch, text, area);
        unsafe { SendMessageW(window, BM_SETCHECK, Some(WPARAM(on.into())), None) };
    }

    /// The answers from the right side, the safe one before the other.
    fn answers(&self, main: Option<(&str, Look)>, other: &str) {
        let theme = self.theme.borrow().clone();
        let top = self.height() - 24 - 34;
        let wide = |text: &str, mark: bool| {
            let text = ink::measure(theme.strong, text).map_or(0, |(w, _)| w);
            let text = (text * 96 + self.dpi.get() as i32 - 1) / self.dpi.get() as i32;
            (text + 32 + if mark { 23 } else { 0 }).max(96)
        };
        let mut right = WIDTH - size::PAGE;
        let mut places = Vec::new();
        if let Some((text, look)) = main {
            let mark = matches!(look, Look::Main(m) | Look::Danger(m) if !m.is_empty());
            let width = wide(text, mark);
            places.push((MAIN, look, text, [right - width, top, width, 34]));
            right -= width + size::FRAMES;
        }
        let look = if places.is_empty() {
            Look::Main("")
        } else {
            Look::Plain
        };
        let width = wide(other, false);
        places.push((CLOSE, look, other, [right - width, top, width, 34]));
        // The keyboard goes from left to right.
        for (id, look, text, area) in places.into_iter().rev() {
            self.add(id, look, text, area);
        }
    }

    /// `end` stays free for a mark at the right side.
    fn head(&self, title: &str, below: &str, end: i32) {
        let (x, w) = (size::PAGE + 44 + 16, INNER - 44 - 16 - end);
        self.add(0, Look::Page, title, [x, 22, w, 27]);
        self.add(0, Look::Note, below, [x, 51, w, 18]);
    }

    fn choice(&self, title: &str) -> u16 {
        let (x, wishes) = (size::PAGE, self.wishes.get());
        let folder = self.folder.borrow().display().to_string();
        let renew = self.mode == Mode::Renew;
        let below = if renew {
            let stay = self.tr(
                "Your settings, pinned programs and history stay",
                "Налаштування, закріплене й історія лишаться",
            );
            format!("{}. {stay}", self.change())
        } else if wishes.ukrainian {
            format!(
                "Версія {VERSION}, {}\u{a0}МБ. Панель, «Пуск», Провідник і Диспетчер",
                self.megabytes
            )
        } else {
            format!(
                "Version {VERSION}, {}\u{a0}MB. Taskbar, Start, Files and Task Manager",
                self.megabytes
            )
        };
        self.head(title, &below, 0);
        self.add(
            0,
            Look::Heading,
            self.tr("Folder", "Папка"),
            [x, 94, INNER, 20],
        );
        if renew {
            self.add(0, Look::Path, &folder, [x, 124, INNER, 32]);
        } else {
            let browse = self.tr("Choose…", "Вибрати…");
            let field = [x + 12, 124 + 8, INNER - 12 - 8 - size::FRAMES - 104, 17];
            let edit = self.add(FOLDER, Look::Field, &folder, field);
            let font = self.theme.borrow().body;
            unsafe {
                let font = WPARAM(font.0 as usize);
                SendMessageW(edit, WM_SETFONT, Some(font), None);
                SendMessageW(edit, EM_LIMITTEXT, Some(WPARAM(260)), None);
                // Its text begins where the one of an update does.
                let both = WPARAM((EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize);
                SendMessageW(edit, EM_SETMARGINS, Some(both), Some(LPARAM(0)));
            }
            self.add(BROWSE, Look::Plain, browse, [x + INNER - 104, 124, 104, 32]);
        }
        self.add(STATUS, Look::Note, "", [x + 23, 164, INNER - 23, 18]);
        self.add(
            0,
            Look::Heading,
            self.tr("How to use it", "Як користуватися"),
            [x, 206, INNER, 20],
        );
        self.cards.borrow_mut().push([x, 236, INNER, 180]);
        let area = |top, height| [x + 8, top, INNER - 16, height];
        self.switch(
            STARTUP,
            wishes.startup,
            self.tr(
                "Start together with Windows\nOtherwise the usual taskbar comes after you sign in",
                "Запускати разом з Windows\nІнакше після входу буде звичайна панель",
            ),
            area(242, 48),
        );
        self.switch(
            FOLDERS,
            wishes.folders,
            self.tr(
                "Open folders from other programs in Files\nWhile new_win runs. Otherwise Explorer opens them",
                "Відкривати папки з інших програм у Провіднику new_win\nПоки працює new_win. Інакше їх відкриватиме Провідник Windows",
            ),
            area(290, 48),
        );
        self.switch(
            MENU,
            wishes.menu,
            self.tr("Shortcut in the Start menu", "Ярлик у меню «Пуск»"),
            area(340, 34),
        );
        self.switch(
            DESKTOP,
            wishes.desktop,
            self.tr("Shortcut on the desktop", "Ярлик на робочому столі"),
            area(376, 34),
        );
        let main = if renew {
            self.tr("Update", "Оновити")
        } else {
            self.tr("Install", "Встановити")
        };
        // By its own name, for those who do not read this one.
        self.add(
            LANGUAGE,
            Look::Plain,
            self.tr("Українська", "English"),
            [x, self.height() - 24 - 34, 104, 34],
        );
        self.answers(
            Some((main, Look::Main("\u{ea18}"))),
            self.tr("Cancel", "Скасувати"),
        );
        if self.judge() { MAIN } else { FOLDER }
    }

    /// Which version takes the place of which.
    fn change(&self) -> String {
        let uk = self.wishes.get().ukrainian;
        let Some(before) = self.before else {
            return format!("{} {VERSION}", tr(uk, "Version", "Версія"));
        };
        let [a, b, c] = before;
        match setup::numbers(VERSION).cmp(&self.before) {
            std::cmp::Ordering::Equal => format!(
                "{VERSION} {}",
                tr(uk, "is installed again", "встановиться ще раз")
            ),
            std::cmp::Ordering::Greater => {
                format!("{VERSION} {} {a}.{b}.{c}", tr(uk, "replaces", "замінить"))
            }
            std::cmp::Ordering::Less => format!(
                "{VERSION} {} {a}.{b}.{c}",
                tr(uk, "replaces the newer", "замінить новішу")
            ),
        }
    }

    /// What the last page tells about: the first steps, or what is new since
    /// the version before.
    fn novelties(&self) -> Option<(&'static str, [Fact; 5])> {
        if self.mode == Mode::Install {
            let first = [
                (
                    ["Start", "«Пуск»"],
                    [
                        "Type to find programs, files, settings, or to count",
                        "Пишіть: він знайде програми, файли, параметри й порахує",
                    ],
                    "Win",
                ),
                (
                    ["Files", "Провідник"],
                    [
                        "Tabs, two folders side by side, Space for a quick look",
                        "Вкладки, дві папки поруч, пробіл для швидкого перегляду",
                    ],
                    "Win+E",
                ),
                (
                    ["Task Manager", "Диспетчер завдань"],
                    [
                        "Processes, performance and what starts with Windows",
                        "Процеси, продуктивність і автозапуск",
                    ],
                    "Ctrl+Shift+Esc",
                ),
                (
                    ["Everything you copied", "Усе скопійоване"],
                    [
                        "Texts, links, pictures and files",
                        "Тексти, посилання, зображення й файли",
                    ],
                    "Win+V",
                ),
                (
                    ["Taskbar settings", "Параметри панелі"],
                    [
                        "Right-click the taskbar, also to go back to the one of Windows",
                        "Правий клік на панелі, там само й повернення панелі Windows",
                    ],
                    "",
                ),
            ];
            return Some((self.tr("First steps", "З чого почати"), first));
        }
        let [a, b, _] = self.before?;
        let [major, minor, _] = setup::numbers(VERSION)?;
        if [major, minor] != TOLD || [a, b] >= TOLD {
            return None;
        }
        let new = [
            (
                ["Crop a screenshot", "Обріжте знімок екрана"],
                [
                    "What is drawn on it can be moved and changed",
                    "Намальоване на ньому можна пересунути й змінити",
                ],
                "Print Screen",
            ),
            (
                ["Compare two files", "Порівняйте два файли"],
                [
                    "Choose two pictures or texts in Files",
                    "Виберіть два зображення чи тексти у Провіднику",
                ],
                self.tr("Space", "Пробіл"),
            ),
            (
                [
                    "Memory and network on the taskbar",
                    "Пам’ять і мережа на панелі",
                ],
                [
                    "Rest the mouse on one to see its last minute",
                    "Затримайте мишу, щоб побачити останню хвилину",
                ],
                "",
            ),
            (
                ["What plays now", "Що зараз грає"],
                [
                    "Its cover and a line with the time in Sound",
                    "Обкладинка й лінія часу в панелі звуку",
                ],
                "",
            ),
            (
                ["The time in other cities", "Час в інших містах"],
                [
                    "The globe in the calendar, up to three",
                    "Глобус у календарі, до трьох міст",
                ],
                "",
            ),
        ];

        Some((self.tr("New in this version", "Нове в цій версії"), new))
    }

    fn question(&self, title: &str) -> u16 {
        self.head(
            title,
            self.tr(
                "Open windows of new_win will close",
                "Відкриті вікна new_win закриються",
            ),
            0,
        );
        self.add(
            0,
            Look::Body,
            self.tr(
                "The taskbar of Windows comes back at once,\nand Explorer opens folders again.",
                "Панель Windows повернеться одразу,\nа папки знову відкриватиме Провідник Windows.",
            ),
            [size::PAGE, 94, INNER, 44],
        );
        self.cards.borrow_mut().push([size::PAGE, 154, INNER, 60]);
        self.switch(
            ALL,
            self.all.get(),
            self.tr(
                "Delete my settings too\nAlso pinned programs, history and records of Task Manager",
                "Видалити й мої налаштування\nТакож закріплені програми, історію та записи Диспетчера",
            ),
            [size::PAGE + 8, 160, INNER - 16, 48],
        );
        self.answers(
            Some((self.tr("Remove", "Видалити"), Look::Danger("\u{ea18}"))),
            self.tr("Cancel", "Скасувати"),
        );
        CLOSE
    }

    fn work(&self, title: &str, now: usize) -> u16 {
        self.head(title, self.tr("This takes a moment", "Це займе мить"), 0);
        let steps = self.steps();
        let height = 36 * steps.len() as i32 + 12;
        self.cards
            .borrow_mut()
            .push([size::PAGE, 94, INNER, height]);
        for (n, text) in steps.into_iter().enumerate() {
            let top = 100 + 36 * n as i32;
            let place = [size::PAGE + 18, top + 10, 16];
            let mark = match n.cmp(&now) {
                std::cmp::Ordering::Less => Some(("\u{e73e}", sign::GOOD)),
                std::cmp::Ordering::Equal => Some(("\u{e72a}", theme::LAVENDER)),
                std::cmp::Ordering::Greater => None,
            };
            if let Some((mark, color)) = mark {
                self.marks.borrow_mut().push((place, mark, color));
            }
            let area = [size::PAGE + 44, top, INNER - 60, 36];
            self.add(0, Look::Step(n <= now), text, area);
        }
        0
    }

    /// A page with nothing to do on it but to read and to go on.
    fn result(&self, (mark, color): (&'static str, u32), title: &str, lines: &str) {
        let count = lines.lines().count() as i32;
        let top = (self.height() - 82 - 26 - 48 - 20 * count) / 2;
        let place = [(WIDTH - 26) / 2, top, 26];
        self.marks.borrow_mut().push((place, mark, color));
        let area = |top, height| [size::PAGE, top, INNER, height];
        self.add(0, Look::Centre(true), title, area(top + 40, 22));
        for (n, line) in lines.lines().enumerate() {
            let top = top + 70 + 20 * n as i32;
            self.add(0, Look::Centre(false), line, area(top, 20));
        }
    }

    fn done(&self, title: &str, running: bool) -> u16 {
        let good = ("\u{e930}", sign::GOOD);
        let close = self.tr("Close", "Закрити");
        if self.mode == Mode::Remove {
            let kept = if self.all.get() {
                self.tr(
                    "The taskbar of Windows and Explorer are back.",
                    "Панель Windows і Провідник знову на місці.",
                )
            } else {
                self.tr(
                    "The taskbar of Windows and Explorer are back.\nYour settings wait for the next installation.",
                    "Панель Windows і Провідник знову на місці.\nНалаштування збережено на випадок нового встановлення.",
                )
            };
            self.result(good, title, kept);
            self.answers(None, close);
            return CLOSE;
        }
        let text = if running {
            self.tr("The new version runs already.", "Нова версія вже працює.")
        } else {
            self.tr(
                "Its taskbar replaces the one of Windows once you start it.",
                "Після запуску його панель замінить звичайну.",
            )
        };
        match self.novelties() {
            Some((name, all)) => self.facts(good, title, text, name, &all),
            None => self.result(good, title, text),
        }
        if running {
            self.answers(None, close);
            return CLOSE;
        }
        let start = self.tr("Start new_win", "Запустити new_win");
        self.answers(Some((start, Look::Main(""))), close);
        MAIN
    }

    /// The same page with something to read on a card.
    fn facts(
        &self,
        (mark, color): (&'static str, u32),
        title: &str,
        text: &str,
        name: &str,
        all: &[Fact],
    ) {
        self.head(title, text.trim_end_matches('.'), 26 + size::GAP);
        let end = [WIDTH - size::PAGE - 26, 33, 26];
        self.marks.borrow_mut().push((end, mark, color));
        let x = size::PAGE;
        self.add(0, Look::Heading, name, [x, 94, INNER, 20]);
        let height = 48 * all.len() as i32 + 12;
        self.cards.borrow_mut().push([x, 124, INNER, height]);
        let uk = self.wishes.get().ukrainian;
        for (n, (name, note, keys)) in all.iter().enumerate() {
            let text = format!(
                "{}\n{}\n{keys}",
                tr(uk, name[0], name[1]),
                tr(uk, note[0], note[1])
            );
            let area = [x + 18, 130 + 48 * n as i32, INNER - 36, 48];
            self.add(0, Look::Fact, text.trim_end(), area);
        }
    }

    fn failed(&self, title: &str, text: &str) -> u16 {
        self.result(("\u{e783}", sign::WARNING), title, text);
        let again = self.tr("Try again", "Спробувати ще раз");
        self.answers(Some((again, Look::Main(""))), self.tr("Close", "Закрити"));
        MAIN
    }

    /// Tells below the field whether new_win can go there.
    fn judge(&self) -> bool {
        let checked = setup::check(&self.folder.borrow());
        let (good, text) = match &checked {
            Ok(true) => (
                true,
                self.tr(
                    "Only an administrator can replace the program here",
                    "Замінити програму тут може лише адміністратор",
                ),
            ),
            Ok(false) => (
                true,
                self.tr(
                    "Less protected than Program Files. new_win gets a closed folder of its own",
                    "Захист слабший, ніж у Program Files. new_win матиме власну закриту папку",
                ),
            ),
            Err(error) => (false, self.refusal(error)),
        };
        let (mark, color) = match checked {
            Ok(true) => ("\u{ea18}", sign::GOOD),
            Ok(false) => ("\u{e946}", sign::NOTE),
            Err(_) => ("\u{e783}", sign::WARNING),
        };
        self.marks
            .replace(vec![([size::PAGE, 165, 16], mark, color)]);
        let parts = self.parts.borrow();
        let window = |id| {
            let part = parts.iter().find(|part| part.id == id);
            part.map(|part| part.window)
        };
        unsafe {
            if let Some(status) = window(STATUS) {
                let _ = SetWindowTextW(status, &HSTRING::from(text));
                let _ = InvalidateRect(Some(status), None, false);
            }
            if let Some(main) = window(MAIN) {
                let _ = EnableWindow(main, good);
            }
            let area = rect([size::PAGE, 160, 23, 26].map(|v| self.px(v)));
            let _ = InvalidateRect(Some(self.window.get()), Some(&area), false);
        }
        good
    }

    fn refusal(&self, error: &io::Error) -> &'static str {
        match setup::code(error) {
            ERROR_DIR_NOT_EMPTY => self.tr(
                "This folder has other files. Choose an empty or a new one",
                "У цій папці є інші файли. Виберіть порожню або нову",
            ),
            ERROR_NOT_SUPPORTED => self.tr(
                "Choose a folder on a built-in disk with NTFS",
                "Виберіть папку на внутрішньому диску з NTFS",
            ),
            ERROR_ACCESS_DENIED => self.tr(
                "Windows does not let you look into this folder",
                "Windows не дає зазирнути в цю папку",
            ),
            _ => self.tr(
                r"Write the whole path to a folder, such as D:\Programs\new_win",
                r"Вкажіть повний шлях до папки, наприклад D:\Програми\new_win",
            ),
        }
    }

    /// Why it did not work and what to do about it.
    fn reason(&self, error: &io::Error) -> String {
        if let Some(left) = Left::of(error) {
            return self.left(left);
        }
        let known = match setup::code(error) {
            ERROR_CANCELLED => self.tr(
                "Windows did not get your permission.\nNothing has changed.",
                "Windows не отримала вашого дозволу.\nНічого не змінено.",
            ),
            ERROR_BUSY => self.tr(
                "Windows says that a file of new_win is busy.\nTry again in a moment.",
                "Windows каже, що файл new_win зайнятий.\nСпробуйте ще раз за мить.",
            ),
            ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_USER_MAPPED_FILE => self.tr(
                "Windows did not let the files of new_win change.\nPerhaps another user runs it, or an antivirus holds it.",
                "Windows не дала змінити файли new_win.\nМожливо, його запустив інший користувач або тримає антивірус.",
            ),
            ERROR_DISK_FULL => self.tr(
                "There is not enough space on the disk.",
                "На диску бракує місця.",
            ),
            ERROR_DIR_NOT_EMPTY | ERROR_NOT_SUPPORTED | ERROR_BAD_PATHNAME => self.refusal(error),
            _ => "",
        };
        if !known.is_empty() {
            return known.into();
        }
        let mut text = error.to_string();
        if let Some(at) = text.rfind(" (os error ") {
            text.truncate(at);
        }
        format!(
            "{}\n{}",
            self.tr("Windows says:", "Відповідь Windows:"),
            text.trim()
        )
    }

    /// What exactly is still there.
    fn left(&self, left: &Left) -> String {
        let uk = self.wishes.get().ukrainian;
        let name = |part: &Surface| match part {
            Surface::Files => self.tr("Files", "Провідник new_win"),
            Surface::Manager => self.tr("Task Manager of new_win", "Диспетчер завдань new_win"),
            Surface::Start => self.tr("Start of new_win", "Пуск new_win"),
            Surface::Bar => self.tr("The taskbar of new_win", "Панель new_win"),
        };
        let (what, advice) = match left {
            Left::Transfers(told, one) => {
                let task = match one.as_ref().map(|one| (one.task, one.moving)) {
                    Some((Task::Extract, _)) => self.tr("extracting", "розпакування"),
                    Some((Task::Pack, _)) => self.tr("archiving", "архівація"),
                    Some((Task::Check, _)) => self.tr("comparing", "порівняння"),
                    Some((_, true)) => self.tr("moving", "переміщення"),
                    _ => self.tr("copying", "копіювання"),
                };
                let to = match one {
                    Some(one) if uk => format!(" до «{}»", one.to),
                    Some(one) => format!(" to “{}”", one.to),
                    None => String::new(),
                };
                let more = match told.active {
                    0 | 1 => String::new(),
                    n if uk => format!(" і ще {}", n - 1),
                    n => format!(" and {} more", n - 1),
                };
                let state = match told {
                    told if told.asking => self.tr("waits for your choice", "чекає на ваш вибір"),
                    told if told.paused => self.tr("is paused", "на паузі"),
                    _ => self.tr("is still working", "ще працює"),
                };
                let advice = match told {
                    told if told.asking || told.paused => self.tr(
                        "Finish or cancel it in Files, then try again.",
                        "Завершіть або скасуйте це у Провіднику new_win і спробуйте ще раз.",
                    ),
                    _ => self.tr(
                        "Try again when it is done, or cancel it in Files.",
                        "Спробуйте ще раз, коли завершиться, або скасуйте це у Провіднику new_win.",
                    ),
                };
                let share = told.share / 100;
                (
                    format!(
                        "{} {state}: {task}{to}{more}, {share}{}.",
                        name(&Surface::Files),
                        self.tr("%", "\u{a0}%")
                    ),
                    advice,
                )
            }
            Left::Window(part, true) => (
                format!(
                    "{} {}.",
                    name(part),
                    self.tr("waits for an answer", "чекає на відповідь")
                ),
                self.tr(
                    "Answer the question in its window and try again.",
                    "Дайте відповідь у його вікні та спробуйте ще раз.",
                ),
            ),
            Left::Window(part, false) => (
                format!(
                    "{} {}.",
                    name(part),
                    self.tr("did not close", "не закривається")
                ),
                self.tr(
                    "Close it yourself and try again.",
                    "Закрийте самостійно та спробуйте ще раз.",
                ),
            ),
            Left::Process(pid) => (
                format!(
                    "{} {pid}.",
                    self.tr(
                        "new_win.exe still runs, its PID is",
                        "new_win.exe ще працює, його PID",
                    )
                ),
                self.tr(
                    "End this process in Task Manager and try again.",
                    "Завершіть цей процес у Диспетчері завдань і спробуйте ще раз.",
                ),
            ),
        };
        format!("{what}\n{advice}")
    }

    fn returned(&self, back: bool) -> &'static str {
        if back {
            self.tr(
                "The new version did not start.\nThe one before it is back.",
                "Нова версія не запустилася.\nПопередня знову на місці.",
            )
        } else {
            self.tr(
                "The new version did not start, and the one before it\ndid not return. The taskbar of Windows is back.",
                "Нова версія не запустилася, а попередня не повернулася.\nПанель Windows знову на місці.",
            )
        }
    }

    fn begin(&self) {
        let (folder, wishes) = (self.folder.borrow().clone(), self.wishes.get());
        let (mode, all) = (self.mode, self.all.get());
        let (send, window) = (self.news.0.clone(), self.window.get().0 as usize);
        self.turn(Page::Work(0));
        std::thread::spawn(move || {
            let window = HWND(window as *mut _);
            let tell = |news| {
                let _ = send.send(news);
                let _ = unsafe { PostMessageW(Some(window), NEWS, WPARAM(0), LPARAM(0)) };
            };
            let step = |n| tell(News::Step(n));
            let work = || match mode {
                Mode::Remove => remove(window, &folder, all, &step).map(|()| News::Done(false)),
                _ => install(window, &folder, wishes, &step),
            };
            // A window that waits for a thread that is gone would never close.
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            tell(match done {
                Ok(Ok(news)) => news,
                Ok(Err(error)) => News::Failed(error),
                Err(_) => News::Failed(io::Error::other("new_win")),
            });
        });
    }

    fn turn(&self, page: Page) {
        let window = self.window.get();
        let step = matches!(
            (&*self.page.borrow(), &page),
            (Page::Work(_), Page::Work(_))
        );
        if !step {
            surface::halo::dissolve(window);
        }
        self.page.replace(page);
        self.build();
        if !step {
            let all = RDW_UPDATENOW | RDW_ALLCHILDREN;
            let _ = unsafe { RedrawWindow(Some(window), None, None, all) };
            surface::halo::dissolved(window);
        }
    }

    fn busy(&self) -> bool {
        matches!(*self.page.borrow(), Page::Work(_))
    }

    fn command(&self, id: u16, notice: u32) {
        let window = self.window.get();
        let page = self.page.borrow().clone();
        match id {
            FOLDER if notice == EN_CHANGE => {
                let parts = self.parts.borrow();
                let Some(edit) = parts.iter().find(|part| part.id == FOLDER) else {
                    return;
                };
                let text = text_of(edit.window);
                let text = text.trim().trim_matches('"');
                // Windows writes the same folder with and without the last one.
                let whole = text.trim_end_matches('\\');
                let folder = if whole.ends_with(':') { text } else { whole };
                self.folder.replace(folder.into());
                drop(parts);
                self.judge();
            }
            FOLDER => {}
            _ if notice != BN_CLICKED => {}
            BROWSE => {
                if let Ok(Some(folder)) = dialog::search_folder(window, self.wishes.get().ukrainian)
                {
                    let folder = setup::inside(&folder);
                    let parts = self.parts.borrow();
                    let edit = parts.iter().find(|part| part.id == FOLDER);
                    let edit = edit.map(|part| part.window);
                    drop(parts);
                    if let Some(edit) = edit {
                        let text = HSTRING::from(folder.as_path());
                        let _ = unsafe { SetWindowTextW(edit, &text) };
                    }
                }
            }
            STARTUP | FOLDERS | MENU | DESKTOP | ALL => {
                let on = unsafe { IsDlgButtonChecked(window, id.into()) } == BST_CHECKED.0;
                let mut wishes = self.wishes.get();
                match id {
                    STARTUP => wishes.startup = on,
                    FOLDERS => wishes.folders = on,
                    MENU => wishes.menu = on,
                    DESKTOP => wishes.desktop = on,
                    _ => self.all.set(on),
                }
                self.wishes.set(wishes);
            }
            LANGUAGE => {
                let mut wishes = self.wishes.get();
                wishes.ukrainian = !wishes.ukrainian;
                self.wishes.set(wishes);
                self.build();
            }
            MAIN => match page {
                Page::Choose if self.mode != Mode::Remove && !self.judge() => {}
                Page::Choose | Page::Failed(_) => self.begin(),
                Page::Done(false) => match setup::start_in(&self.folder.borrow()) {
                    Ok(()) => self.close(),
                    Err(error) => {
                        let text = HSTRING::from(self.reason(&error));
                        unsafe { MessageBoxW(Some(window), &text, w!("new_win"), MB_ICONWARNING) };
                    }
                },
                _ => {}
            },
            CLOSE => self.close(),
            _ => {}
        }
    }

    fn close(&self) {
        if !self.busy() {
            let _ = unsafe { DestroyWindow(self.window.get()) };
        }
    }

    /// What lies below a point of the page.
    fn ground(&self, theme: &Theme, window: HWND) -> COLORREF {
        let mut at = [POINT::default()];
        unsafe { MapWindowPoints(Some(window), Some(self.window.get()), &mut at) };
        let within = |card: &[i32; 4]| {
            let r = rect(card.map(|v| self.px(v)));
            unsafe { PtInRect(&r, at[0]) }.as_bool()
        };
        if !theme.contrast && self.cards.borrow().iter().any(within) {
            return ink::blend(theme.bg, rgb(shade::CARD >> 8), shade::CARD & 255);
        }
        theme.bg
    }

    fn paint(&self, dc: HDC, area: RECT) {
        let theme = self.theme.borrow().clone();
        ink::rounded(dc, area, 0, theme.bg);
        for card in &*self.cards.borrow() {
            let (fill, edge) = (theme.fill(shade::CARD), theme.edge(shade::CARD_EDGE));
            let card = rect(card.map(|v| self.px(v)));
            ink::framed(dc, card, self.px(corner::CARD), fill, edge);
        }
        let page = self.page.borrow();
        let choice = *page == Page::Choose && self.mode != Mode::Remove;
        if choice {
            let width = match self.mode {
                Mode::Renew => INNER,
                _ => INNER - size::FRAMES - 104,
            };
            let field = rect([size::PAGE, 124, width, size::FIELD].map(|v| self.px(v)));
            let (fill, mut edge) = (theme.field, theme.edge(shade::FIELD_EDGE));
            let parts = self.parts.borrow();
            let edit = parts.iter().find(|part| part.look == Look::Field);
            if edit.is_some_and(|part| unsafe { GetFocus() } == part.window) {
                edge = theme.accent;
            }
            ink::framed(dc, field, self.px(corner::FIELD), fill, edge);
        }
        for (place, mark, color) in &*self.marks.borrow() {
            let [x, y, side] = place.map(|v| self.px(v));
            let color = if theme.contrast {
                theme.text
            } else {
                rgb(*color)
            };
            let font = (theme.symbol, side);
            ink::mark(dc, rect([x, y, side, side]), mark, font, color, DT_CENTER);
        }
        let facts = self.parts.borrow().iter().any(|p| p.look == Look::Fact);
        if facts || matches!(*page, Page::Choose | Page::Work(_)) {
            ink::settle(dc);
            let [x, y, side] = [size::PAGE, 24, 44].map(|v| self.px(v));
            let _ =
                unsafe { DrawIconEx(dc, x, y, self.icon.get(), side, side, 0, None, DI_NORMAL) };
        }
    }

    fn look(&self, id: u16, window: HWND) -> Option<Look> {
        let parts = self.parts.borrow();
        let part = parts.iter().find(|p| p.window == window && p.id == id)?;
        Some(part.look)
    }

    fn words(&self, item: &DRAWITEMSTRUCT) {
        let window = item.hwndItem;
        let Some(look) = self.look(item.CtlID as u16, window) else {
            return;
        };
        let (text, t) = (text_of(window), self.theme.borrow().clone());
        let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        if look == Look::Fact {
            let size = (item.rcItem.right, item.rcItem.bottom);
            return buffered(item.hDC, size, |dc, area| {
                ink::rounded(dc, area, 0, self.ground(&t, window));
                let mut lines = text.lines();
                let mut next = || lines.next().unwrap_or_default();
                let (name, note, keys) = (next(), next(), next());
                self.pair(dc, area, (name, note), &t);
                if !keys.is_empty() {
                    t.caps(dc, area, keys, self.dpi.get());
                }
            });
        }
        let mut align = line;
        let (font, color) = match look {
            Look::Page => (t.page, t.text),
            Look::Heading => (t.heading, t.text),
            Look::Body => (t.body, t.soft),
            Look::Centre(strong) => {
                align |= DT_CENTER;
                if strong {
                    (t.name, t.text)
                } else {
                    (t.body, t.muted)
                }
            }
            Look::Step(true) => (t.strong, t.text),
            Look::Step(false) => (t.body, t.muted),
            Look::Path => (t.body, t.text),
            _ => (t.note, t.muted),
        };
        let size = (item.rcItem.right, item.rcItem.bottom);
        buffered(item.hDC, size, |dc, mut area| {
            let ground = match look {
                Look::Path => t.field,
                _ => self.ground(&t, window),
            };
            ink::rounded(dc, area, 0, ground);
            if look == Look::Path {
                // The frame below it belongs to the page.
                ink::rounded(dc, area, 0, t.bg);
                let edge = t.edge(shade::FIELD_EDGE);
                ink::framed(dc, area, self.px(corner::FIELD), t.field, edge);
                area.left += self.px(12);
                area.right -= self.px(12);
            }
            let count = text.lines().count().max(1) as i32;
            let height = (area.bottom - area.top) / count;
            for (n, words) in text.lines().enumerate() {
                let top = n as i32 * height;
                let row = RECT {
                    top,
                    bottom: top + height,
                    ..area
                };
                ink::text(dc, row, words, font, color, align);
            }
        });
    }

    fn button(&self, draw: &NMCUSTOMDRAW) {
        let window = draw.hdr.hwndFrom;
        let Some(look) = self.look(draw.hdr.idFrom as u16, window) else {
            return;
        };
        let (label, t) = (text_of(window), self.theme.borrow().clone());
        let state = |flag: NMCUSTOMDRAW_DRAW_STATE_FLAGS| draw.uItemState.0 & flag.0 != 0;
        let more = match (state(CDIS_SELECTED), state(CDIS_HOT)) {
            (true, _) => 2,
            (_, true) => 1,
            _ => 0,
        };
        let off = state(CDIS_DISABLED);
        buffered(draw.hdc, (draw.rc.right, draw.rc.bottom), |dc, area| {
            ink::rounded(dc, area, 0, self.ground(&t, window));
            if look == Look::Switch {
                self.row(dc, area, &label, &t, window, more);
            } else {
                self.plate(dc, area, (look, &label), &t, (off, more, marked(window)));
            }
        });
    }

    /// A name, and below it a note if there is one.
    fn pair(&self, dc: HDC, mut words: RECT, (name, note): (&str, &str), t: &Theme) {
        let px = |v| self.px(v);
        let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        if !note.is_empty() {
            let middle = words.bottom / 2;
            words.top = middle - px(19);
            words.bottom = middle + px(1);
            let below = RECT {
                top: middle + px(1),
                bottom: middle + px(19),
                ..words
            };
            ink::text(dc, below, note, t.note, t.muted, line);
        }
        ink::text(dc, words, name, t.strong, t.text, line);
    }

    fn row(&self, dc: HDC, area: RECT, label: &str, t: &Theme, window: HWND, more: usize) {
        let px = |v| self.px(v);
        let round = px(corner::ROW);
        if more > 0 {
            let ground = [0, shade::HOVER, shade::PRESSED][more];
            ink::rounded(dc, area, round, t.fill(ground));
        }
        let on = unsafe { SendMessageW(window, BM_GETCHECK, None, None) }.0 == 1;
        let both = label.split_once('\n').unwrap_or((label, ""));
        let words = RECT {
            left: px(10),
            right: area.right - px(56),
            ..area
        };
        self.pair(dc, words, both, t);
        // As in the questions of new_win.
        let (right, middle) = (area.right - px(10), area.bottom / 2);
        let track = RECT {
            left: right - px(32),
            top: middle - px(9),
            right,
            bottom: middle + px(9),
        };
        let (fill, edge, knob) = match (t.contrast, on) {
            (true, true) => (t.selected, t.selected, t.selected_text),
            (true, false) => (t.bg, t.text, t.text),
            (_, true) => (t.accent, t.accent, rgb(0x222222)),
            _ => (rgba(0xffffff15), rgba(0xffffff45), rgb(0xaeaeae)),
        };
        ink::framed(dc, track, px(18), fill, edge);
        let left = if on {
            track.right - px(15)
        } else {
            track.left + px(3)
        };
        let dot = RECT {
            left,
            top: track.top + px(3),
            right: left + px(12),
            bottom: track.bottom - px(3),
        };
        ink::rounded(dc, dot, px(12), knob);
        if marked(window) {
            ink::ring(dc, area, round, px(2), t.accent);
        }
    }

    fn plate(
        &self,
        dc: HDC,
        area: RECT,
        (look, label): (Look, &str),
        t: &Theme,
        (off, more, focus): (bool, usize, bool),
    ) {
        let px = |v| self.px(v);
        let main = matches!(look, Look::Main(_));
        let (fill, edge, text) = if t.contrast {
            match (off, main || more > 0) {
                (true, _) => (t.bg, t.disabled(t.text), t.disabled(t.text)),
                (_, true) => (t.selected, t.selected, t.selected_text),
                _ => (t.bg, t.text, t.text),
            }
        } else {
            let over = [0, 0x0c, 0x19][more];
            let (fill, edge, text) = match look {
                _ if off => (0xffffff07, 0xffffff0c, 0x898989),
                Look::Main(_) => {
                    let fill = [0xbdb0ffff, 0xcbc0ffff, 0xa698ecff][more];
                    (fill, fill, 0x1c1c1c)
                }
                Look::Danger(_) => (0xff65750d + over, 0xff929d44, 0xff96a0),
                _ => (shade::BUTTON + over, shade::BUTTON_EDGE, 0xf2f2f2),
            };
            (rgba(fill), rgba(edge), rgb(text))
        };
        let round = px(corner::BUTTON);
        ink::framed(dc, area, round, fill, edge);
        if focus {
            // A light ring disappears on the light main button.
            let inset = if main { px(2) } else { 0 };
            let ring = RECT {
                left: area.left + inset,
                top: area.top + inset,
                right: area.right - inset,
                bottom: area.bottom - inset,
            };
            let color = if main { text } else { t.accent };
            ink::ring(dc, ring, round - inset, px(2), color);
        }
        let mut inner = area;
        if let Look::Main(mark) | Look::Danger(mark) = look
            && !mark.is_empty()
        {
            let wide = ink::measure(t.strong, label).map_or(0, |(w, _)| w);
            inner.left = ((area.right - wide - px(23)) / 2).max(px(8));
            inner.right = inner.left + px(16);
            ink::mark(dc, inner, mark, (t.symbol, px(16)), text, DT_CENTER);
            inner.left += px(23);
            inner.right = (inner.left + wide + px(2)).min(area.right);
        }
        let line = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        ink::text(dc, inner, label, t.strong, text, line);
    }
}

fn install(owner: HWND, folder: &Path, wishes: Wishes, step: &impl Fn(usize)) -> io::Result<News> {
    let bar = setup::close(folder)?;
    step(1);
    if let Err(error) = setup::ask_place(owner, folder) {
        return Err(back(bar, error));
    }
    step(2);
    let settled = setup::settle(folder, wishes);
    if bar.is_some() {
        setup::start_in(folder)?;
        if !setup::stays(folder)? {
            let back = setup::close(folder)
                .and_then(|_| setup::ask_back(owner))
                .and_then(|()| setup::start_in(folder));
            return Ok(News::Returned(back.is_ok()));
        }
    }
    settled.map(|()| News::Done(bar.is_some()))
}

fn remove(owner: HWND, folder: &Path, all: bool, step: &impl Fn(usize)) -> io::Result<()> {
    let bar = setup::close(folder)?;
    step(1);
    if let Err(error) = setup::ask_remove(owner) {
        return Err(back(bar, error));
    }
    step(2);
    setup::unsettle(folder, all)
}

/// Nothing came of it, so the taskbar that was closed returns.
fn back(bar: Option<PathBuf>, error: io::Error) -> io::Error {
    if let Some(program) = bar {
        let _ = setup::start(&program);
    }
    error
}

unsafe extern "system" fn procedure(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let made = &*(l.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(window, GWLP_USERDATA, made.lpCreateParams as isize);
        }
        let app = GetWindowLongPtrW(window, GWLP_USERDATA) as *const App;
        let Some(app) = app.as_ref() else {
            return DefWindowProcW(window, msg, w, l);
        };
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(window, &mut paint);
                let mut all = RECT::default();
                let _ = GetClientRect(window, &mut all);
                buffered(dc, (all.right, all.bottom), |dc, area| app.paint(dc, area));
                let _ = EndPaint(window, &paint);
                return LRESULT(0);
            }
            WM_DRAWITEM => {
                app.words(&*(l.0 as *const DRAWITEMSTRUCT));
                return LRESULT(1);
            }
            WM_NOTIFY => {
                let head = &*(l.0 as *const NMHDR);
                if head.code == NM_CUSTOMDRAW {
                    let draw = &*(l.0 as *const NMCUSTOMDRAW);
                    if draw.dwDrawStage == CDDS_PREPAINT {
                        app.button(draw);
                        return LRESULT(CDRF_SKIPDEFAULT as isize);
                    }
                }
            }
            WM_CTLCOLOREDIT => {
                let (dc, t) = (HDC(w.0 as *mut _), app.theme.borrow().clone());
                SetTextColor(dc, t.text);
                SetBkColor(dc, t.field);
                return LRESULT(t.brush.0 as isize);
            }
            WM_CTLCOLORBTN | WM_CTLCOLORSTATIC => return surface::unfilled(),
            WM_COMMAND => {
                let (id, notice) = (w.0 as u16, (w.0 >> 16) as u32);
                if id == FOLDER && matches!(notice, EN_SETFOCUS | EN_KILLFOCUS) {
                    let field = [size::PAGE, 124, INNER, size::FIELD].map(|v| app.px(v));
                    let _ = InvalidateRect(Some(window), Some(&rect(field)), false);
                }
                app.command(id, notice);
                return LRESULT(0);
            }
            // The answer of Enter, wherever the focus is.
            DM_GETDEFID => {
                let id = GetDlgCtrlID(GetFocus()) as u16;
                // To remove the program takes a press of its own button.
                let answers = app.parts.borrow();
                let safe = app.mode == Mode::Remove && *app.page.borrow() == Page::Choose;
                let main = !safe && answers.iter().any(|part| part.id == MAIN);
                let id = match id {
                    BROWSE | CLOSE | MAIN => id,
                    _ if main => MAIN,
                    _ => CLOSE,
                };
                return LRESULT((DC_HASDEFID << 16 | u32::from(id)) as isize);
            }
            NEWS => {
                while let Ok(news) = app.news.1.try_recv() {
                    let page = match news {
                        News::Step(n) => Page::Work(n),
                        News::Done(running) => Page::Done(running),
                        News::Failed(error) => Page::Failed(app.reason(&error)),
                        News::Returned(back) => Page::Failed(app.returned(back).into()),
                    };
                    app.turn(page);
                }
                return LRESULT(0);
            }
            WM_DPICHANGED => {
                let r = &*(l.0 as *const RECT);
                let how = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE;
                let _ = SetWindowPos(window, None, r.left, r.top, 0, 0, how);
                app.fit(false);
                app.restyle();
                return LRESULT(0);
            }
            WM_THEMECHANGED | WM_SYSCOLORCHANGE if !app.window.get().is_invalid() => {
                app.fit(false);
                app.restyle();
            }
            // Windows gives the focus to the frame when it comes back.
            WM_ACTIVATE if w.0 & 0xffff == 0 => app.focus.set(GetFocus()),
            WM_SETFOCUS => {
                let last = app.focus.get();
                if IsChild(window, last).as_bool() {
                    let _ = SetFocus(Some(last));
                }
                return LRESULT(0);
            }
            WM_CLOSE => {
                app.close();
                return LRESULT(0);
            }
            WM_DESTROY => PostQuitMessage(0),
            WM_NCDESTROY => {
                SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            }
            _ => {}
        }
        DefWindowProcW(window, msg, w, l)
    }
}
