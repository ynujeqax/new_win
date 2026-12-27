//! The name of a button that has only a sign. It takes no part in anything:
//! no focus, no clicks.
use super::*;
use crate::{
    surface::popup,
    workspace::chrome::{self, FileOverlay},
};
use new_win::{native::clock, start::menu::pixels};
use windows::{Win32::Graphics::Gdi::*, core::w};

pub(super) const DELAY: u32 = 500;
/// From one button to the next while a name is shown.
pub(super) const NEXT: u32 = 100;
/// The way over the gap between two buttons takes less.
pub(super) const GAP: Duration = Duration::from_millis(300);

pub(super) struct Hint {
    window: HWND,
    pub from: u16,
}

impl Drop for Hint {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.window);
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut r = RECT::default();
                let mut raw = vec![0; GetWindowTextLengthW(hwnd).max(0) as usize + 1];
                let len = GetWindowTextW(hwnd, &mut raw) as usize;
                let text = String::from_utf16_lossy(&raw[..len]);
                if GetClientRect(hwnd, &mut r).is_ok() {
                    let dpi = crate::theme::dpi(hwnd);
                    crate::message::buffered(dc, (r.right, r.bottom), |dc| {
                        chrome::file_overlay(dc, r, dpi, FileOverlay::Name(&text))
                    });
                }
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

/// Centred over the button, above the bar and inside its screen.
fn place(button: RECT, bar: RECT, (w, h): (i32, i32), gap: i32, edge: i32) -> POINT {
    let x = (button.left + button.right - w) / 2;
    POINT {
        x: x.min(bar.right - edge - w).max(bar.left + edge),
        y: bar.top - gap - h,
    }
}

impl Hint {
    fn hidden(win: &Window, from: u16, text: &str) -> Result<Self> {
        let class = w!("new_win.BarHint.v1");
        let window = popup::create(win.handle, class, Some(proc), text)?;
        Ok(Self { window, from })
    }
    pub fn new(win: &Window, from: u16, text: &str) -> Result<Self> {
        let hint = Self::hidden(win, from, text)?;
        hint.show(win, text)?;
        Ok(hint)
    }
    /// Above a button of an open panel.
    pub fn over(win: &Window, button: RECT, text: &str) -> Result<Self> {
        let hint = Self::hidden(win, 0, text)?;
        let mut bar = RECT::default();
        unsafe { GetWindowRect(win.handle, &mut bar)? }
        bar.top = button.top;
        hint.put(win, button, bar, text)?;
        Ok(hint)
    }

    /// Also for another text while it is shown.
    pub fn show(&self, win: &Window, text: &str) -> Result<()> {
        let (mut button, mut bar) = (RECT::default(), RECT::default());
        unsafe {
            GetWindowRect(win.child(self.from), &mut button)?;
            GetWindowRect(win.handle, &mut bar)?;
        }
        self.put(win, button, bar, text)
    }
    fn put(&self, win: &Window, button: RECT, bar: RECT, text: &str) -> Result<()> {
        let mut now = RECT::default();
        unsafe { GetWindowRect(self.window, &mut now)? };
        let dpi = win.dpi();
        let size = chrome::name_size(text, dpi);
        let at = place(button, bar, size, pixels(8, dpi), pixels(12, dpi));
        let next = RECT {
            left: at.x,
            top: at.y,
            right: at.x + size.0,
            bottom: at.y + size.1,
        };
        // The clock and the level ask often, mostly for what is shown already.
        if now == next && Window::content(self.window) == text {
            return Ok(());
        }
        unsafe { SetWindowTextW(self.window, &HSTRING::from(text))? };
        popup::show(self.window, at.x, at.y, size, pixels(16, dpi))
    }
}

impl Bar {
    /// What the pointer rests on. A program with windows has its preview.
    pub(super) fn hint_text(&self, win: &Window, id: u16) -> Option<String> {
        let busy = self.busy() || self.popup.is_some() || self.held.is_some();
        if id == 0 || busy || self.below_card(win.child(id)) {
            return None;
        }
        if id == START && keys::start().is_some() {
            return None;
        }
        let text = match self.buttons.get(usize::from(id.wrapping_sub(FIRST))) {
            Some(group) if self.visible_app(id) => self.caption(win, group).to_owned(),
            _ if id == CLOCK => clock::local(win.uk())
                .map(|now| clock::long_date(now.today, win.uk()))
                .unwrap_or_default(),
            _ => win.value(id),
        };
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        (!text.is_empty()).then_some(text)
    }

    /// A name would lie on the card of a screenshot.
    fn below_card(&self, button: HWND) -> bool {
        let (mut button_at, mut card) = (RECT::default(), RECT::default());
        self.panel().is_some_and(|panel| unsafe {
            GetWindowRect(button, &mut button_at).is_ok()
                && GetWindowRect(panel.hwnd, &mut card).is_ok()
                && button_at.right > card.left
                && button_at.left < card.right
        })
    }

    pub(super) fn show_hint(&mut self, win: &Window, id: u16) {
        self.hint = self
            .hint_text(win, id)
            .and_then(|text| Hint::new(win, id, &text).ok());
    }

    /// The level changes under the pointer, and a hint must not stay alone.
    pub(super) fn renew_hint(&mut self, win: &Window) {
        let Some(hint) = &self.hint else { return };
        let text = self
            .hint_text(win, hint.from)
            .filter(|_| preview::over(win.child(hint.from)));
        if text.is_none_or(|text| hint.show(win, &text).is_err()) {
            self.hint = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_stands_over_its_button_and_inside_the_screen() {
        let bar = RECT {
            left: 0,
            top: 1392,
            right: 2560,
            bottom: 1440,
        };
        let button = |left| RECT {
            left,
            right: left + 40,
            ..bar
        };
        let at = |left| {
            let at = place(button(left), bar, (120, 28), 8, 12);
            (at.x, at.y)
        };
        assert_eq!(at(1000), (960, 1356));
        assert_eq!(at(2520), (2428, 1356));
        assert_eq!(at(0), (12, 1356));
    }

    #[test]
    fn signs_and_closed_programs_have_a_name_but_open_panels_have_none() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        win.resize_hidden(1440, 48)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        bar.layout(&win);
        let text = |bar: &Bar, id| bar.hint_text(&win, id);
        assert!(text(&bar, AUDIO).unwrap().contains(win.tr("Sound", "Звук")));
        let files = win.tr("Files", "Провідник");
        assert_eq!(text(&bar, FILES).as_deref(), Some(files));
        assert_eq!(text(&bar, 0), None);
        // The card of a screenshot stands only over the end of the bar.
        bar.shot_panel(&win, shot::tests::taken((1920, 1080)), None);
        assert!(bar.panel().is_some());
        assert_eq!(text(&bar, FILES).as_deref(), Some(files));
        assert_eq!(text(&bar, CLOCK), None);
        bar.click(&win, CLOCK)?;
        assert_eq!(text(&bar, AUDIO), None);
        Ok(())
    }
}
