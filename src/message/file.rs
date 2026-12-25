//! The window that takes one file to check. It floats over Task Manager while a
//! file is dragged there, and waits for a file after its button was pressed.
use super::{panel::*, *};
use crate::workspace::file_caption;
use new_win::native::dialog;
use std::{
    cell::{OnceCell, RefCell},
    path::PathBuf,
    rc::Rc,
};
use windows::Win32::UI::Accessibility::NotifyWinEvent;

const SIZE: (i32, i32) = (558, 306);
fn lit() -> Tone {
    Tone {
        top: 0x333333,
        bottom: 0x1d1d1d,
        edge: accent() << 8 | 0xaa,
    }
}
const NOTE: i32 = 101;
const SLOT: i32 = 102;
const CHOOSE: i32 = 103;
const NOTE_AT: [i32; 4] = [23, 124, 512, 20];
const SLOT_AT: [i32; 4] = [23, 164, 512, 57];
const CARD: i32 = 242;
const CHOOSE_TOP: i32 = 243;
const FOLDER: &str = "\u{e838}";
const POLL: usize = 1;

pub struct Card {
    pub name: String,
    pub about: String,
    pub picture: Option<Rc<Surface>>,
    /// The picture is the content of the file, not an icon.
    pub cover: bool,
}

pub enum Shown {
    Waiting,
    File(Card),
    /// Why this cannot be checked.
    Problem(&'static str),
}

pub enum Step {
    Show(Shown),
    Take(PathBuf),
}

struct State {
    look: Dialog,
    uk: bool,
    shown: RefCell<Shown>,
    taken: RefCell<Option<PathBuf>>,
    poll: OnceCell<Box<dyn Fn() -> Option<Step>>>,
}

/// The panel goes before the state it draws.
pub struct Taker {
    panel: Panel,
    state: Box<State>,
    choose: HWND,
    close: HWND,
}

impl Taker {
    /// None in high contrast, where only the window of Windows is used.
    pub fn new(owner: HWND, uk: bool) -> Option<Self> {
        if theme::Theme::high_contrast() {
            return None;
        }
        unsafe { Self::create(owner, uk) }.ok()
    }

    unsafe fn create(owner: HWND, uk: bool) -> Result<Self> {
        let tr = |en, local| if uk { local } else { en };
        let title = tr(
            "Drop a file to find the apps using it",
            "Перетягніть файл, щоб знайти програми",
        );
        let mut look = Dialog::titled(owner, title, Mark::Question, SIZE.1, 0);
        look.tone = lit();
        (look.corner, look.depth) = (34, Depth::Window);
        let state = Box::new(State {
            look,
            uk,
            shown: RefCell::new(Shown::Waiting),
            taken: RefCell::default(),
            poll: OnceCell::new(),
        });
        let class = w!("new_win.TakeFile");
        unsafe {
            let panel = Panel::new(owner, class, procedure, SIZE, &state.look, &*state)?;
            let note = tr("The file itself is not moved", "Сам файл лишиться на місці");
            panel.child(w!("STATIC"), note, SS_OWNERDRAW, NOTE, NOTE_AT)?;
            panel.child(w!("STATIC"), "", SS_OWNERDRAW, SLOT, SLOT_AT)?;
            let button = BS_OWNERDRAW as u32 | WS_TABSTOP.0;
            let text = tr("Choose file…", "Вибрати файл…");
            let wide = state.look.answer_width(text, FOLDER);
            let at = [(SIZE.0 - wide) / 2, CHOOSE_TOP, wide, 34];
            let choose = panel.child(w!("BUTTON"), text, button, CHOOSE, at)?;
            let at = [SIZE.0 - 43, 18, 30, 30];
            let text = tr("Close", "Закрити");
            let close = panel.child(w!("BUTTON"), text, button, CLOSE, at)?;
            let taker = Self {
                panel,
                state,
                choose,
                close,
            };
            taker.state.show(taker.panel.handle(), Shown::Waiting);
            Ok(taker)
        }
    }

    pub fn handle(&self) -> HWND {
        self.panel.handle()
    }

    /// Without the focus, for as long as this value lives.
    pub fn float(&self) {
        unsafe { self.panel.float() };
    }

    pub fn show(&self, shown: Shown) {
        self.state.show(self.panel.handle(), shown);
    }

    /// Wait for a file. `poll` tells what is dragged over the window.
    pub fn ask(self, poll: impl Fn() -> Option<Step> + 'static) -> Option<PathBuf> {
        let Self {
            panel,
            state,
            choose,
            close,
        } = self;
        let _ = state.poll.set(Box::new(poll));
        let buttons = [choose, close];
        unsafe {
            SetTimer(Some(panel.handle()), POLL, 50, None);
            panel.run(choose, |hwnd| {
                let key = |msg: &MSG| state.key(hwnd, &buttons, msg);
                state.look.listen(hwnd, &buttons, key);
            });
        }
        state.taken.take()
    }
}

impl State {
    fn tr(&self, en: &'static str, uk: &'static str) -> &'static str {
        if self.uk { uk } else { en }
    }

    fn show(&self, hwnd: HWND, shown: Shown) {
        let text = match &shown {
            Shown::Waiting => self.tr("One file from Files", "Один файл із Провідника"),
            Shown::File(card) => &card.name,
            Shown::Problem(text) => text,
        };
        unsafe {
            let slot = GetDlgItem(Some(hwnd), SLOT).unwrap_or_default();
            let _ = SetWindowTextW(slot, &HSTRING::from(text));
            let problem = matches!(shown, Shown::Problem(_));
            self.shown.replace(shown);
            let _ = InvalidateRect(Some(slot), None, false);
            if problem {
                NotifyWinEvent(EVENT_SYSTEM_ALERT, slot, OBJID_CLIENT.0, 0);
            }
        }
    }

    fn take(&self, path: PathBuf) {
        self.taken.replace(Some(path));
        self.look.answer.set(Some(true));
    }

    unsafe fn key(&self, hwnd: HWND, buttons: &[HWND], msg: &MSG) -> bool {
        let focus = self.look.focus.get();
        unsafe {
            match VIRTUAL_KEY(msg.wParam.0 as u16) {
                VK_ESCAPE => self.look.answer.set(Some(false)),
                // The key that opened the window may still be held down.
                VK_RETURN if msg.lParam.0 & (1 << 30) != 0 => {}
                VK_RETURN if buttons.contains(&focus) => {
                    SendMessageW(focus, BM_CLICK, None, None);
                }
                VK_TAB => {
                    let back = GetKeyState(VK_SHIFT.0.into()) < 0;
                    if let Ok(next) = GetNextDlgTabItem(hwnd, Some(focus), back) {
                        let _ = SetFocus(Some(next));
                    }
                }
                _ => return false,
            }
        }
        true
    }

    fn choose(&self, hwnd: HWND) {
        match dialog::local_file(hwnd, self.uk) {
            Ok(Some(path)) => self.take(path),
            Ok(None) => {}
            Err(_) => self.show(
                hwnd,
                Shown::Problem(self.tr(
                    "Could not open the file picker",
                    "Не вдалося відкрити вибір файла",
                )),
            ),
        }
    }

    fn paint(&self, dc: HDC, w: i32) {
        let px = |v| self.look.px(v);
        let t = &self.look.theme;
        let h = self.look.height.get();
        self.look.background(dc, 0, (w, h));
        let line = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        let row = |top, bottom| RECT {
            left: px(23),
            top: px(top),
            right: w - px(23),
            bottom: px(bottom),
        };
        let accent = theme::rgb(accent());
        let font = (t.large_symbol, px(34));
        ink::mark(dc, row(38, 72), "\u{e9f9}", font, accent, DT_CENTER);
        ink::text(dc, row(89, 117), &self.look.title, t.inner, t.text, line);
        outline(dc, &lit(), (w, h), px(self.look.corner), px(1));
    }

    fn slot(&self, dc: HDC, (w, h): (i32, i32)) {
        let px = |v| self.look.px(v);
        let t = &self.look.theme;
        self.look.background(dc, px(SLOT_AT[1]), (w, h));
        let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        let all = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        let card = RECT {
            left: (w - px(CARD)) / 2,
            right: (w + px(CARD)) / 2,
            ..all
        };
        let shown = self.shown.borrow();
        let file = match &*shown {
            Shown::Problem(text) => {
                let color = theme::rgb(0xffca89);
                return ink::text(dc, all, text, t.body, color, line | DT_CENTER);
            }
            Shown::Waiting => {
                let text = self.tr("One file from Files", "Один файл із Провідника");
                ink::ring(dc, card, px(20), px(1), theme::rgba(0xffffff24));
                let color = theme::rgb(MUTED);
                return ink::text(dc, card, text, t.small, color, line | DT_CENTER);
            }
            Shown::File(file) => file,
        };
        let edge = theme::accented_part(0xcfc8ff40);
        let (fill, edge) = (theme::rgba(0xffffff0e), theme::rgba(edge));
        ink::framed(dc, card, px(20), fill, edge);
        let frame = RECT {
            left: card.left + px(10),
            top: px(9),
            right: card.left + px(49),
            bottom: px(48),
        };
        match &file.picture {
            Some(picture) if file.cover => {
                ink::picture(dc, frame, px(12), picture, true);
            }
            Some(icon) => icon.centred(dc, frame),
            None => {
                let color = theme::rgb(0xc0c0c0);
                let line = line | DT_CENTER;
                ink::text(dc, frame, "\u{e8a5}", t.large_symbol, color, line);
            }
        }
        let row = |top, bottom| RECT {
            left: card.left + px(62),
            top: px(top),
            right: card.right - px(12),
            bottom: px(bottom),
        };
        let middle = file.about.is_empty();
        let name = if middle { row(18, 38) } else { row(10, 30) };
        let fits = |text: &str| {
            ink::measure(t.value, text).is_none_or(|(w, _)| w <= name.right - name.left)
        };
        let short = file_caption(&file.name, fits);
        let text = short.as_deref().unwrap_or(&file.name);
        ink::text(dc, name, text, t.value, t.text, line);
        let color = theme::rgb(MUTED);
        ink::text(dc, row(30, 48), &file.about, t.note, color, line);
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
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
                    NOTE => {
                        let font = d.look.theme.body;
                        d.look.line(dc, item, font, MUTED, DT_CENTER)
                    }
                    SLOT => d.slot(dc, size),
                    CLOSE => d.look.close(dc, item),
                    _ => d.look.answer(dc, item, Face::Action, FOLDER),
                });
                return LRESULT(1);
            }
            // The file picker disables this window while it is open.
            WM_TIMER if IsWindowEnabled(hwnd).as_bool() => {
                match d.poll.get().and_then(|poll| poll()) {
                    Some(Step::Show(shown)) => d.show(hwnd, shown),
                    Some(Step::Take(path)) => d.take(path),
                    None => {}
                }
            }
            WM_COMMAND if (w.0 >> 16) as u32 == BN_CLICKED => match (w.0 & 0xffff) as i32 {
                CHOOSE => d.choose(hwnd),
                CLOSE => d.look.answer.set(Some(false)),
                id if id == IDCANCEL.0 => d.look.answer.set(Some(false)),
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
