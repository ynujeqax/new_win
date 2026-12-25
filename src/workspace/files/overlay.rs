//! Files overlays use passive windows. Each layer owns exactly one HWND.
use crate::{
    surface::{halo, popup},
    workspace::chrome,
};
use std::cell::RefCell;
use windows::{
    Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*},
    core::{HSTRING, Result, w},
};

use chrome::{Beside, FileOverlay};

const TAB: u8 = 1;
const HINT: u8 = 2;
const MARKER: u8 = 3;

const ROW: u8 = 4;
const NAME: u8 = 5;
const FILES: u8 = 6;

thread_local! {
    /// The picture of the one row hint, or of the dragged files, which never
    /// come together. The text is the caption.
    static BESIDE: RefCell<Beside> = const { RefCell::new(Beside::Sign(0)) };
}

pub(super) struct Layer {
    pub(super) hwnd: HWND,
    bounds: Option<RECT>,
    edge: COLORREF,
}

unsafe extern "system" fn proc<const PART: u8>(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut r = RECT::default();
                let mut name = [0; 2048];
                let n = GetWindowTextW(hwnd, &mut name) as usize;
                let text = String::from_utf16_lossy(&name[..n]);
                let beside = BESIDE.with_borrow(Clone::clone);
                let part = match PART {
                    TAB => FileOverlay::Tab(&text),
                    HINT => FileOverlay::Tip(&text),
                    ROW => FileOverlay::Row(&text, &beside),
                    NAME => FileOverlay::Name(&text),
                    FILES => FileOverlay::Files(&text, &beside),
                    _ => FileOverlay::Marker,
                };
                if GetClientRect(hwnd, &mut r).is_ok() {
                    chrome::file_overlay(dc, r, crate::theme::dpi(hwnd), part);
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

impl Layer {
    pub(super) fn new(owner: HWND, part: FileOverlay<'_>) -> Result<Self> {
        let edge = match part {
            FileOverlay::Tab(_) => chrome::tab_line(),
            FileOverlay::Files(..) => chrome::CARD_LINE,
            _ => halo::EDGE,
        };
        let hwnd = match part {
            FileOverlay::Tab(title) => {
                popup::create(owner, w!("new_win.TabDrag.v1"), Some(proc::<TAB>), title)
            }
            FileOverlay::Tip(text) => {
                popup::create(owner, w!("new_win.TabHint.v1"), Some(proc::<HINT>), text)
            }
            FileOverlay::Marker => {
                popup::create(owner, w!("new_win.TabGap.v1"), Some(proc::<MARKER>), "")
            }
            FileOverlay::Row(text, beside) => {
                BESIDE.set(beside.clone());
                popup::create(owner, w!("new_win.RowHint.v1"), Some(proc::<ROW>), text)
            }
            FileOverlay::Files(text, beside) => {
                BESIDE.set(beside.clone());
                popup::create(owner, w!("new_win.Carried.v1"), Some(proc::<FILES>), text)
            }
            FileOverlay::Name(text) => {
                popup::create(owner, w!("new_win.NameHint.v1"), Some(proc::<NAME>), text)
            }
        }?;
        Ok(Self {
            hwnd,
            bounds: None,
            edge,
        })
    }

    /// The pointer hits what lies below, also for Windows itself, which looks
    /// for the target of a drag. Only layered windows are left out there.
    pub(super) fn untouchable(self) -> Self {
        unsafe {
            let style = GetWindowLongW(self.hwnd, GWL_EXSTYLE) | WS_EX_LAYERED.0 as i32;
            SetWindowLongW(self.hwnd, GWL_EXSTYLE, style);
            let _ = SetLayeredWindowAttributes(self.hwnd, COLORREF(0), 255, LWA_ALPHA);
        }
        self
    }

    /// Another text for the next `place`.
    pub(super) fn say(&mut self, text: &str) {
        unsafe {
            let _ = SetWindowTextW(self.hwnd, &HSTRING::from(text));
        }
        self.bounds = None;
    }

    pub(super) fn uncover(&mut self, pt: POINT) {
        if self.bounds.is_some_and(|r| super::drag::contains(&r, pt)) {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.bounds = None;
        }
    }

    pub(super) fn place(&mut self, r: RECT, diameter: i32) -> Result<()> {
        let size = |r: RECT| (r.right - r.left, r.bottom - r.top);
        if self.bounds == Some(r) {
            return Ok(());
        }
        if self.bounds.map(size) == Some(size(r)) {
            popup::move_to(self.hwnd, r.left, r.top)?;
        } else {
            popup::show_edged(self.hwnd, r.left, r.top, size(r), diameter, self.edge)?;
        }
        self.bounds = Some(r);
        Ok(())
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
