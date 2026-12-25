//! Questions of a file transfer: a name that is taken, a full or missing disk.
//! Closing the window leaves the transfer waiting and chooses nothing.
use super::{panel::*, *};
use crate::clipboard;
use new_win::{
    native::local::image::{self, Picture},
    start::paths::Query,
};
use std::{
    cell::RefCell,
    path::PathBuf,
    sync::mpsc::{Receiver, channel},
};
use windows::Win32::{
    System::Ole::DROPEFFECT_LINK,
    UI::{HiDpi::GetSystemMetricsForDpi, Shell::SHDoDragDrop},
};

/// The first of the numbers that the buttons have.
const FIRST: i32 = 120;
const CHECK: i32 = 108;
const PICTURES: u32 = WM_APP + 1;
const AMBER: u32 = 0xffca89;
/// The top and the height of the card of one file.
const CARD: (i32, i32) = (126, 71);
/// The first line of the text and the step to the next one.
const LINES: (i32, i32) = (67, 22);

/// One of two files that want the same name.
pub struct Side {
    pub title: String,
    pub path: PathBuf,
    /// Drawn when the file is not a picture.
    pub icon: (&'static str, u32),
    pub lines: Vec<String>,
}

pub enum Detail {
    Files([Side; 2]),
    /// The title is its name, the lines are its folder and size. The main
    /// button looks for the programs that use it.
    File(Side),
    Progress {
        done: String,
        state: String,
        /// Of ten thousand.
        share: u32,
    },
}

#[derive(Clone, Copy, PartialEq)]
pub enum Style {
    Main,
    Plain,
    /// Overwrites something.
    Danger,
}

pub struct Choice<'a> {
    pub title: &'a str,
    pub glyph: &'static str,
    pub lines: Vec<String>,
    pub detail: Detail,
    pub check: Option<String>,
    /// Leaves everything as it is.
    pub leave: &'a str,
    pub close: &'a str,
    /// From left to right. Exactly one is the main one and gets the focus.
    pub buttons: &'a [(&'a str, Style)],
    /// The icon of the main one, if it has any.
    pub sign: &'static str,
}

impl Choice<'_> {
    /// How far the two files go down below more than one line of text.
    fn lower(&self) -> i32 {
        (self.lines.len() as i32 - 1).max(0) * LINES.1
    }

    fn sign(&self, style: Style) -> &'static str {
        if style == Style::Main { self.sign } else { "" }
    }
}

struct State<'a> {
    look: Dialog,
    choice: &'a Choice<'a>,
    main: HWND,
    picked: Cell<Option<usize>>,
    checked: Cell<bool>,
    pictures: RefCell<[Option<(Surface, String)>; 2]>,
    inbox: Receiver<(usize, Picture)>,
    /// Where the button went down on the card of the file.
    grabbed: Cell<Option<POINT>>,
}

fn pulled(from: POINT, to: POINT, (x, y): (i32, i32)) -> bool {
    (to.x - from.x).abs() > x || (to.y - from.y).abs() > y
}

/// The number of the button and whether the box was checked.
pub fn show(owner: HWND, choice: &Choice) -> Option<(usize, bool)> {
    #[cfg(test)]
    tests::ASKED.with_borrow_mut(|asked| {
        *asked = vec![choice.title.to_owned()];
        asked.extend(choice.lines.iter().cloned());
        if let Detail::Progress { done, state, .. } = &choice.detail {
            asked.extend([done.clone(), state.clone()]);
        }
    });
    if cfg!(test) {
        return None;
    }
    unsafe { styled(owner, choice) }.ok().flatten()
}

unsafe fn styled(owner: HWND, choice: &Choice) -> Result<Option<(usize, bool)>> {
    let files = matches!(choice.detail, Detail::Files(_));
    let (width, height) = match choice.detail {
        Detail::Files(_) => {
            // The place of the check box stays empty without one.
            let spare = if choice.check.is_some() { 0 } else { 58 };
            (560, 403 + choice.lower() - spare)
        }
        Detail::File(_) => (516, 289),
        Detail::Progress { .. } => (525, 299),
    };
    let look = Dialog::titled(owner, choice.title, Mark::Warning, height, 0);
    let buttons = choice.buttons.iter();
    let widths: Vec<_> = buttons
        .map(|&(label, style)| look.answer_width(label, choice.sign(style)))
        .collect();
    let leave = look.wide(look.theme.strong, choice.leave) + 32;
    // Longer words of another language must not cover each other.
    let needed = QUIET + SIDE + leave + widths.iter().map(|w| w + 9).sum::<i32>();
    let width = width.max(needed);
    let (send, inbox) = channel();
    let mut state = State {
        look,
        choice,
        main: HWND::default(),
        picked: Cell::new(None),
        checked: Cell::new(false),
        pictures: RefCell::default(),
        inbox,
        grabbed: Cell::new(None),
    };
    unsafe {
        let class = w!("new_win.Choice");
        let mut panel = None;
        // The window finds the state by its address, so this one stays put.
        let place = &raw mut state;
        let made = panel.insert(Panel::new(
            owner,
            class,
            procedure,
            (width, height),
            &(*place).look,
            &*place,
        )?);
        let button = made.drawn(BS_OWNERDRAW) | WS_TABSTOP.0;
        let kind = w!("BUTTON");
        // Screen readers get the text that people see.
        let mut text = choice.lines.join("\r\n");
        match &choice.detail {
            Detail::Files(sides) => {
                for side in sides {
                    text += &format!("\r\n{}: {}", side.title, side.lines.join(", "));
                }
            }
            Detail::File(side) => text += &format!("\r\n{}, {}", side.title, side.lines.join(", ")),
            Detail::Progress { done, state, .. } => text += &format!("\r\n{state}: {done}"),
        }
        // High contrast shows this text alone, with nothing drawn around it.
        let (top, shown) = match ((*place).look.theme.contrast, files) {
            (true, _) => {
                text = format!("{}\r\n\r\n{text}", choice.title);
                (20, height - 88 - if files { 48 } else { 0 })
            }
            _ => (LINES.0 - 2, 2 * LINES.1),
        };
        let style = made.drawn(SS_OWNERDRAW as i32);
        made.child(
            w!("STATIC"),
            &text,
            style,
            BODY,
            [23, top, width - 46, shown],
        )?;
        let mut buttons = Vec::new();
        if let Some(label) = &choice.check {
            let check = BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0;
            let y = 282 + choice.lower();
            made.child(kind, label, check, CHECK, [21, y, width - 60, 24])?;
        }
        let y = height - ANSWERS;
        let at = [QUIET, y, leave, 34];
        buttons.push(made.child(kind, choice.leave, button, IDCANCEL.0, at)?);
        let mut x = width - SIDE - widths.iter().map(|w| w + 9).sum::<i32>() + 9;
        for (n, (label, style)) in choice.buttons.iter().enumerate() {
            let area = [x, y, widths[n], 34];
            let hwnd = made.child(kind, label, button, FIRST + n as i32, area)?;
            if *style == Style::Main {
                (*place).main = hwnd;
            }
            buttons.push(hwnd);
            x += widths[n] + 9;
        }
        if !(*place).look.theme.contrast {
            let at = [width - 43, 18, 30, 30];
            buttons.push(made.child(kind, choice.close, button, CLOSE, at)?);
        }
        let window = GetParent(buttons[0])?;
        let paths: Vec<_> = match &choice.detail {
            Detail::Files(sides) => sides.iter().map(|side| side.path.clone()).collect(),
            Detail::File(side) => vec![side.path.clone()],
            Detail::Progress { .. } => Vec::new(),
        };
        if !paths.is_empty() {
            let target = window.0 as isize;
            std::thread::spawn(move || {
                for (n, path) in paths.into_iter().enumerate() {
                    let request = path.to_str().and_then(|p| Query::parse(p).ok().flatten());
                    let item = request.and_then(|r| r.resolve().ok());
                    let picture = item.and_then(|i| image::picture_item(&i, || false).ok());
                    if let Some(picture) = picture
                        && send.send((n, picture)).is_ok()
                    {
                        let hwnd = Some(HWND(target as *mut _));
                        let _ = PostMessageW(hwnd, PICTURES, WPARAM(0), LPARAM(0));
                    }
                }
            });
        }
        let state = &*place;
        let Some(panel) = panel else { return Ok(None) };
        panel.run(state.main, |hwnd| {
            state
                .look
                .listen(hwnd, &buttons, |msg| state.key(hwnd, &buttons, msg));
        });
        Ok(state.picked.get().map(|n| (n, state.checked.get())))
    }
}

impl State<'_> {
    unsafe fn key(&self, hwnd: HWND, buttons: &[HWND], msg: &MSG) -> bool {
        let focus = self.look.focus.get();
        unsafe {
            match VIRTUAL_KEY(msg.wParam.0 as u16) {
                VK_ESCAPE => self.look.answer.set(Some(false)),
                // The key that opened the question may still be held down.
                VK_RETURN if msg.lParam.0 & (1 << 30) != 0 => {}
                VK_RETURN => {
                    // From the check box Enter takes the safe main button.
                    let button = if buttons.contains(&focus) {
                        focus
                    } else {
                        self.main
                    };
                    SendMessageW(button, BM_CLICK, None, None);
                }
                key @ (VK_TAB | VK_LEFT | VK_RIGHT) => {
                    let back =
                        key == VK_LEFT || key == VK_TAB && GetKeyState(VK_SHIFT.0.into()) < 0;
                    if let Ok(next) = GetNextDlgTabItem(hwnd, Some(focus), back) {
                        let _ = SetFocus(Some(next));
                    }
                }
                _ => return false,
            }
        }
        true
    }

    fn card(&self, w: i32) -> RECT {
        let px = |v| self.look.px(v);
        RECT {
            left: px(23),
            top: px(CARD.0),
            right: w - px(23),
            bottom: px(CARD.0 + CARD.1),
        }
    }

    /// The card of the file can be dragged to Task Manager. The question stays.
    unsafe fn grab(&self, hwnd: HWND, msg: u32, at: POINT) {
        let Detail::File(side) = &self.choice.detail else {
            return;
        };
        unsafe {
            match msg {
                WM_LBUTTONDOWN => {
                    let mut area = RECT::default();
                    let _ = GetClientRect(hwnd, &mut area);
                    if PtInRect(&self.card(area.right), at).as_bool() {
                        self.grabbed.set(Some(at));
                        SetCapture(hwnd);
                    }
                }
                WM_MOUSEMOVE => {
                    let metric = |id| GetSystemMetricsForDpi(id, self.look.dpi);
                    let far = (metric(SM_CXDRAG), metric(SM_CYDRAG));
                    if self.grabbed.get().is_some_and(|from| pulled(from, at, far)) {
                        self.grabbed.set(None);
                        let _ = ReleaseCapture();
                        if let Ok(data) = clipboard::data_object(&[&side.path]) {
                            // Only a link: no program may move or copy the file.
                            let _ = SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_LINK);
                        }
                    }
                }
                _ => {
                    if self.grabbed.take().is_some() && msg == WM_LBUTTONUP {
                        let _ = ReleaseCapture();
                    }
                }
            }
        }
    }

    fn receive(&self) {
        while let Ok((n, picture)) = self.inbox.try_recv() {
            let edge = self.look.px(72) as u32;
            let (w, h) = picture.bitmap.source;
            let small = picture.raster(edge * 2, edge * 2);
            if let Some(surface) = Surface::from_image(small) {
                self.pictures.borrow_mut()[n] = Some((surface, format!("{w} × {h}")));
            }
        }
    }

    fn paint(&self, dc: HDC, w: i32) {
        let look = &self.look;
        look.frame(dc, w, Some((self.choice.glyph, AMBER)));
        let t = &look.theme;
        let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        let area = |[x, y, w, h]: [i32; 4]| RECT {
            left: look.px(x),
            top: look.px(y),
            right: look.px(x + w),
            bottom: look.px(y + h),
        };
        let amber = theme::rgb(AMBER);
        let muted = theme::rgb(MUTED);
        let plate = |card, edge| {
            let fill = theme::rgba(theme::shade::CARD);
            ink::framed(dc, card, look.px(20), fill, theme::rgba(edge));
        };
        // The content of the file, or the icon of its kind.
        let cover = |tile, picture: &Option<(Surface, String)>, side: &Side| match picture {
            Some((surface, _)) => {
                surface.blend_rounded(dc, tile, look.px(12));
            }
            None => {
                ink::rounded(dc, tile, look.px(12), theme::rgb(0x1d1d1d));
                let (glyph, tint) = side.icon;
                let tint = theme::rgb(tint);
                ink::text(dc, tile, glyph, t.large_symbol, tint, line | DT_CENTER);
            }
        };
        match &self.choice.detail {
            Detail::Progress { done, state, share } => {
                let mut card = area([23, 128, 100, 76]);
                card.right = w - look.px(23);
                plate(card, 0xffffff14);
                let inner = RECT {
                    left: card.left + look.px(17),
                    right: card.right - look.px(17),
                    top: card.top + look.px(13),
                    bottom: card.top + look.px(33),
                };
                ink::text(dc, inner, done, t.small, t.text, line);
                ink::text(dc, inner, state, t.small, amber, line | DT_RIGHT);
                let mut bar = inner;
                bar.top = card.top + look.px(47);
                bar.bottom = bar.top + look.px(6);
                ink::rounded(dc, bar, look.px(6), theme::rgba(0xffffff1a));
                bar.right = bar.left + ((bar.right - bar.left) * *share as i32) / 10_000;
                if bar.right > bar.left {
                    ink::rounded(dc, bar, look.px(6), amber);
                }
            }
            Detail::File(side) => {
                let card = self.card(w);
                plate(card, theme::shade::CARD_EDGE);
                cover(area([35, 138, 47, 47]), &self.pictures.borrow()[0], side);
                let size = side.lines.get(1).map_or("", String::as_str);
                let taken = ink::measure(t.small, size).map_or(0, |(w, _)| w);
                let mut row = area([95, 151, 100, 22]);
                let at = |[y, h]: [i32; 2], row: RECT| RECT {
                    top: look.px(y),
                    bottom: look.px(y + h),
                    ..row
                };
                row.right = card.right - look.px(15);
                ink::text(dc, row, size, t.small, t.text, line | DT_RIGHT);
                row.right -= taken + look.px(14);
                ink::text(dc, at([141, 20], row), &side.title, t.value, t.text, line);
                let folder = side.lines.first().map_or("", String::as_str);
                ink::text(dc, at([163, 18], row), folder, t.note, muted, line);
            }
            Detail::Files(sides) => {
                let whole = w * 96 / look.dpi as i32;
                let width = (whole - 46 - 13) / 2;
                let pictures = self.pictures.borrow();
                let lower = self.choice.lower();
                let area = |[x, y, w, h]: [i32; 4]| area([x, y + lower, w, h]);
                // The same places in both cards, also when only one of the
                // files has a picture with a size.
                let count = sides.iter().zip(pictures.iter());
                let count = count.map(|(s, p)| s.lines.len() + usize::from(p.is_some()));
                let first = 201 - 11 * count.max().unwrap_or(1) as i32;
                for (n, side) in sides.iter().enumerate() {
                    let x = if n == 0 { 23 } else { whole - 23 - width };
                    let card = area([x, 110, width, 145]);
                    plate(card, 0xffffff16);
                    let caption = area([x + 14, 123, width - 28, 20]);
                    ink::text(dc, caption, &side.title, t.value, t.text, line);
                    cover(area([x + 15, 164, 72, 72]), &pictures[n], side);
                    let size = pictures[n].as_ref().map(|(_, size)| size);
                    for (m, text) in side.lines.iter().chain(size).enumerate() {
                        let row = area([x + 100, first + 22 * m as i32, width - 108, 20]);
                        let (font, color) = match m {
                            0 => (t.strong, t.text),
                            _ => (t.note, muted),
                        };
                        ink::text(dc, row, text, font, color, line);
                    }
                }
            }
        }
    }

    fn lines(&self, dc: HDC, item: &DRAWITEMSTRUCT) {
        let look = &self.look;
        let area = item.rcItem;
        look.background(dc, top_of(item.hwndItem), (area.right, area.bottom));
        let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        for (n, text) in self.choice.lines.iter().enumerate() {
            let top = look.px(1 + n as i32 * LINES.1);
            let row = RECT {
                top,
                bottom: top + look.px(22),
                ..area
            };
            ink::text(dc, row, text, look.theme.body, theme::rgb(SOFT), line);
        }
    }

    fn button(&self, dc: HDC, item: &DRAWITEMSTRUCT) {
        let index = (item.CtlID as i32 - FIRST) as usize;
        let style = self.choice.buttons.get(index).map(|b| b.1);
        let face = match style {
            Some(Style::Main) => Face::Main,
            Some(Style::Plain) => Face::Plain,
            Some(Style::Danger) => Face::Danger,
            None => Face::Quiet,
        };
        let sign = style.map_or("", |style| self.choice.sign(style));
        self.look.answer(dc, item, face, sign);
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
        let Some(d) = state.as_ref() else {
            return DefWindowProcW(hwnd, msg, w, l);
        };
        let drawn = !d.look.theme.contrast;
        match msg {
            WM_ERASEBKGND if drawn => return LRESULT(1),
            WM_PAINT if drawn => return crate::surface::whole::paint(hwnd),
            WM_PRINTCLIENT if drawn => {
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                d.paint(HDC(w.0 as *mut _), r.right);
            }
            WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP | WM_CAPTURECHANGED if drawn => {
                let at = POINT {
                    x: l.0 as i16 as i32,
                    y: (l.0 >> 16) as i16 as i32,
                };
                d.grab(hwnd, msg, at);
            }
            PICTURES => {
                d.receive();
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            WM_DRAWITEM => {
                let item = &*(l.0 as *const DRAWITEMSTRUCT);
                let size = (item.rcItem.right, item.rcItem.bottom);
                buffered(item.hDC, size, |dc| match item.CtlID as i32 {
                    BODY => d.lines(dc, item),
                    CLOSE => d.look.close(dc, item),
                    _ => d.button(dc, item),
                });
                return LRESULT(1);
            }
            WM_NOTIFY if drawn => {
                let header = &*(l.0 as *const NMHDR);
                if header.code == NM_CUSTOMDRAW && header.idFrom == CHECK as usize {
                    let draw = &*(l.0 as *const NMCUSTOMDRAW);
                    if draw.dwDrawStage == CDDS_PREPAINT {
                        d.look.check(draw, false);
                        return LRESULT(CDRF_SKIPDEFAULT as isize);
                    }
                }
            }
            WM_COMMAND if (w.0 >> 16) as u32 == BN_CLICKED => match (w.0 & 0xffff) as i32 {
                CHECK => {
                    let check = GetDlgItem(Some(hwnd), CHECK).unwrap_or_default();
                    let on = SendMessageW(check, BM_GETCHECK, None, None).0 == 1;
                    d.checked.set(on);
                }
                id if id == IDCANCEL.0 || id == CLOSE => d.look.answer.set(Some(false)),
                id => {
                    let n = (id - FIRST) as usize;
                    if n < d.choice.buttons.len() {
                        d.picked.set(Some(n));
                        d.look.answer.set(Some(true));
                    }
                }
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
pub(crate) mod tests {
    use super::*;

    thread_local! {
        /// The words of the last question. Nobody answers in tests.
        pub static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    #[test]
    fn a_click_on_the_card_is_not_a_drag() {
        let at = |x, y| POINT { x, y };
        let far = (4, 4);
        assert!(!pulled(at(50, 150), at(54, 146), far));
        assert!(pulled(at(50, 150), at(45, 150), far));
        assert!(pulled(at(50, 150), at(50, 155), far));
    }
}
