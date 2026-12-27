//! The choice of processors for one process. Nothing changes here: the caller
//! gets the new set and applies it.
use super::{panel::*, *};

const WIDTH: i32 = 475;
const COLUMNS: usize = 4;
const GRID: i32 = 169;

const PROCESS: i32 = 101;
const EVERY: i32 = 102;
const COUNT: i32 = 103;
const NOTE: i32 = 104;
const FIRST: i32 = 200;

/// One bit for each processor.
#[derive(Clone, Copy)]
pub struct Question<'a> {
    pub process: &'a str,
    pub own: usize,
    pub all: usize,
    /// The set was changed by someone else since the last question.
    pub changed: bool,
}

struct Affinity {
    look: Dialog,
    uk: bool,
    own: usize,
    all: usize,
    changed: bool,
    pitch: i32,
}

fn processors(all: usize) -> impl Iterator<Item = u32> {
    (0..usize::BITS).filter(move |n| all >> n & 1 == 1)
}

/// The state of the common check box: none, all or a part.
fn overall(chosen: usize, all: usize) -> usize {
    match chosen {
        0 => 0,
        _ if chosen == all => 1,
        _ => 2,
    }
}

/// Where an arrow leads from a check box. None is the common one above.
fn step(from: Option<usize>, count: usize, key: VIRTUAL_KEY) -> Option<usize> {
    let last = count.saturating_sub(1);
    let Some(at) = from else {
        return matches!(key, VK_DOWN | VK_RIGHT).then_some(0);
    };
    match key {
        VK_LEFT => at.checked_sub(1),
        VK_UP => at.checked_sub(COLUMNS),
        VK_RIGHT => Some((at + 1).min(last)),
        _ if at + COLUMNS <= last => Some(at + COLUMNS),
        _ => Some(at),
    }
}

/// None when the person cancels.
pub fn show(owner: HWND, uk: bool, question: &Question) -> Result<Option<usize>> {
    if cfg!(test) {
        return Ok(None);
    }
    unsafe { styled(owner, uk, question) }
}

unsafe fn styled(owner: HWND, uk: bool, question: &Question) -> Result<Option<usize>> {
    unsafe {
        let tr = |en, local| if uk { local } else { en };
        let count = processors(question.all).count();
        let rows = count.div_ceil(COLUMNS) as i32;
        // shortcut: 64 processors need a window 725 px high, add scrolling
        // when a computer with more or a smaller display has to be supported.
        let pitch = if rows > 4 { 28 } else { 40 };
        let note = GRID + rows * pitch + 6;
        let height = note + 102;
        let title = tr("Processor affinity", "Вибір процесорів");
        let state = Affinity {
            look: Dialog::titled(owner, title, Mark::Processor, height, 0),
            uk,
            own: question.own,
            all: question.all,
            changed: question.changed,
            pitch,
        };
        let size = (WIDTH, height);
        let class = w!("new_win.Affinity");
        let panel = Panel::new(owner, class, procedure, size, &state.look, &state)?;
        let text = w!("STATIC");
        let kind = w!("BUTTON");
        let drawn = panel.drawn(SS_OWNERDRAW as i32);
        // SS_NOPREFIX keeps an ampersand in the name of a program.
        let plain = if drawn == 0 { 0x80 } else { drawn };
        panel.child(text, question.process, plain, PROCESS, [23, 64, 429, 20])?;
        let every = tr("All logical processors", "Усі логічні процесори");
        let check = BS_3STATE as u32 | WS_TABSTOP.0;
        // The boxes are drawn two pixels inside, so they begin at 23.
        let every = panel.child(kind, every, check, EVERY, [21, 106, 290, 24])?;
        panel.child(text, "", drawn, COUNT, [316, 109, 136, 18])?;
        for (n, processor) in processors(question.all).enumerate() {
            // Arrows move inside the grid, so Tab stops there only once.
            let stop = if n == 0 { WS_TABSTOP.0 } else { 0 };
            let x = 21 + 110 * (n % COLUMNS) as i32;
            let made = panel.child(
                kind,
                &format!("CPU {processor}"),
                BS_AUTOCHECKBOX as u32 | stop,
                FIRST + n as i32,
                [x, state.top(n), 104, 26],
            )?;
            let on = question.own >> processor & 1;
            SendMessageW(made, BM_SETCHECK, Some(WPARAM(on)), None);
        }
        let about = if question.changed {
            tr(
                "The set has changed meanwhile. Check your choice.",
                "Набір тим часом змінився. Перевірте вибір.",
            )
        } else {
            tr(
                "Changes apply only to this running process",
                "Зміни діють лише для цього запущеного процесу",
            )
        };
        panel.child(text, about, drawn, NOTE, [23, note, 428, 18])?;
        let names = [
            tr("Cancel", "Скасувати"),
            tr("Apply", "Застосувати"),
            tr("Close", "Закрити"),
        ];
        let buttons = panel.footer(&state.look, names)?;
        let mut chosen = None;
        state.update(panel.handle());
        panel.run(every, |hwnd| {
            state
                .look
                .listen(hwnd, &buttons, |msg| state.key(hwnd, &buttons, msg));
            if state.look.answer.get() == Some(true) {
                chosen = Some(state.chosen(hwnd));
            }
        });
        Ok(chosen)
    }
}

impl Affinity {
    fn top(&self, n: usize) -> i32 {
        GRID + (n / COLUMNS) as i32 * self.pitch
    }

    fn child(&self, hwnd: HWND, id: i32) -> HWND {
        unsafe { GetDlgItem(Some(hwnd), id) }.unwrap_or_default()
    }

    unsafe fn chosen(&self, hwnd: HWND) -> usize {
        let on = |n: usize| unsafe {
            let check = self.child(hwnd, FIRST + n as i32);
            SendMessageW(check, BM_GETCHECK, None, None).0 == 1
        };
        processors(self.all)
            .enumerate()
            .filter(|&(n, _)| on(n))
            .fold(0, |set, (_, processor)| set | 1 << processor)
    }

    unsafe fn update(&self, hwnd: HWND) {
        unsafe {
            let chosen = self.chosen(hwnd);
            let every = self.child(hwnd, EVERY);
            let state = WPARAM(overall(chosen, self.all));
            SendMessageW(every, BM_SETCHECK, Some(state), None);
            let n = chosen.count_ones();
            let text = if self.uk {
                format!("Вибрано: {n}")
            } else {
                format!("{n} selected")
            };
            let count = self.child(hwnd, COUNT);
            let _ = SetWindowTextW(count, &HSTRING::from(text));
            let _ = InvalidateRect(Some(count), None, true);
            let ready = chosen != 0 && chosen != self.own;
            let _ = EnableWindow(self.child(hwnd, IDOK.0), ready);
        }
    }

    unsafe fn set_all(&self, hwnd: HWND) {
        unsafe {
            let on = self.chosen(hwnd) != self.all;
            for n in 0..self.all.count_ones() as i32 {
                let check = self.child(hwnd, FIRST + n);
                SendMessageW(check, BM_SETCHECK, Some(WPARAM(on.into())), None);
            }
            self.update(hwnd);
        }
    }

    unsafe fn key(&self, hwnd: HWND, buttons: &[HWND], msg: &MSG) -> bool {
        let focus = self.look.focus.get();
        unsafe {
            match VIRTUAL_KEY(msg.wParam.0 as u16) {
                VK_ESCAPE => self.look.answer.set(Some(false)),
                // Enter works only for a button, and not while the key that
                // opened the window is still held down.
                VK_RETURN => {
                    if msg.lParam.0 & (1 << 30) == 0 && buttons.contains(&focus) {
                        SendMessageW(focus, BM_CLICK, None, None);
                    }
                }
                VK_TAB => {
                    let back = GetKeyState(VK_SHIFT.0.into()) < 0;
                    if let Ok(next) = GetNextDlgTabItem(hwnd, Some(focus), back) {
                        let _ = SetFocus(Some(next));
                    }
                }
                key @ (VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) if !buttons.contains(&focus) => {
                    let id = GetDlgCtrlID(focus);
                    let from = usize::try_from(id - FIRST).ok();
                    let count = self.all.count_ones() as usize;
                    let next = step(from, count, key).map_or(EVERY, |n| FIRST + n as i32);
                    let _ = SetFocus(Some(self.child(hwnd, next)));
                }
                _ => return false,
            }
        }
        true
    }

    fn paint(&self, dc: HDC, area: RECT) {
        if self.look.theme.contrast {
            unsafe {
                FillRect(dc, &area, GetSysColorBrush(COLOR_BTNFACE));
            }
            let title = RECT {
                left: self.look.px(23),
                top: self.look.px(16),
                right: area.right,
                bottom: self.look.px(46),
            };
            let color = COLORREF(unsafe { GetSysColor(COLOR_BTNTEXT) });
            let t = &self.look.theme;
            let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
            return ink::text(dc, title, &self.look.title, t.heading, color, line);
        }
        self.look.paint(dc, area.right);
        let px = |v| self.look.px(v);
        let rule = RECT {
            left: px(23),
            top: px(146),
            right: area.right - px(23),
            bottom: px(147),
        };
        ink::rounded(dc, rule, 0, theme::rgba(theme::shade::LINE));
    }

    unsafe fn draw(&self, dc: HDC, item: &DRAWITEMSTRUCT) {
        let look = &self.look;
        let t = &look.theme;
        let left = DRAW_TEXT_FORMAT(0);
        unsafe {
            match item.CtlID as i32 {
                PROCESS => look.line(dc, item, t.body, MUTED, left),
                COUNT => look.line(dc, item, t.small, accent(), DT_RIGHT),
                NOTE => {
                    let color = if self.changed { 0xffca89 } else { MUTED };
                    look.line(dc, item, t.note, color, left);
                }
                CLOSE => look.close(dc, item),
                _ => look.button(dc, item),
            }
        }
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Affinity;
        let Some(d) = state.as_ref() else {
            return DefWindowProcW(hwnd, msg, w, l);
        };
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => return crate::surface::whole::paint(hwnd),
            WM_PRINTCLIENT => {
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                d.paint(HDC(w.0 as *mut _), r);
            }
            WM_DRAWITEM => {
                let item = &*(l.0 as *const DRAWITEMSTRUCT);
                let size = (item.rcItem.right, item.rcItem.bottom);
                buffered(item.hDC, size, |dc| d.draw(dc, item));
                return LRESULT(1);
            }
            WM_NOTIFY if !d.look.theme.contrast => {
                let header = &*(l.0 as *const NMHDR);
                let id = header.idFrom as i32;
                if header.code == NM_CUSTOMDRAW && (id == EVERY || id >= FIRST) {
                    let draw = &*(l.0 as *const NMCUSTOMDRAW);
                    if draw.dwDrawStage == CDDS_PREPAINT {
                        d.look.check(draw, id == EVERY);
                        return LRESULT(CDRF_SKIPDEFAULT as isize);
                    }
                }
            }
            WM_COMMAND if (w.0 >> 16) as u32 == BN_CLICKED => match (w.0 & 0xffff) as i32 {
                id if id == IDOK.0 => d.look.answer.set(Some(true)),
                id if id == IDCANCEL.0 || id == CLOSE => d.look.answer.set(Some(false)),
                EVERY => d.set_all(hwnd),
                id if id >= FIRST => d.update(hwnd),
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

    #[test]
    fn the_common_box_shows_none_all_or_a_part() {
        assert_eq!(overall(0, 0b1011), 0);
        assert_eq!(overall(0b1011, 0b1011), 1);
        assert_eq!(overall(0b1000, 0b1011), 2);
        // Processors can have gaps in their numbers.
        assert_eq!(processors(0b1011).collect::<Vec<_>>(), [0, 1, 3]);
    }

    #[test]
    fn arrows_stay_inside_the_grid_and_reach_the_common_box() {
        assert_eq!(step(None, 6, VK_DOWN), Some(0));
        assert_eq!(step(None, 6, VK_UP), None);
        assert_eq!(step(Some(1), 6, VK_DOWN), Some(5));
        assert_eq!(step(Some(2), 6, VK_DOWN), Some(2));
        assert_eq!(step(Some(5), 6, VK_RIGHT), Some(5));
        assert_eq!(step(Some(5), 6, VK_UP), Some(1));
        assert_eq!(step(Some(1), 6, VK_UP), None);
    }
}
