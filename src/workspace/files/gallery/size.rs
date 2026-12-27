//! The size of the gallery tiles: the slider at the end of the status bar,
//! and its value is in thousandths of the track.
use super::*;
use crate::workspace::{chrome::Face, controls::Button};
use windows::Win32::{
    Foundation::RECT,
    System::SystemServices::MK_LBUTTON,
    UI::{
        Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture},
        WindowsAndMessaging::{
            GetWindowRect, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL,
        },
    },
};

const FULL: i32 = 1000;
/// One press of a key. The buttons go on until the tiles really change.
const STEP: i32 = 20;
/// From the edge of the control to its track.
pub(in crate::workspace) const INSET: i32 = 7;
/// The slider with its two buttons and the gap before them.
const WIDTH: i32 = 215;

#[derive(Clone, Copy)]
pub(crate) struct Size {
    pub(crate) value: i32,
    /// How far from the middle of the thumb it was taken.
    grip: Option<i32>,
    /// The place of the active pane, to tell whether a step changes anything.
    pub(crate) room: (i32, i32),
}

impl Default for Size {
    fn default() -> Self {
        Self {
            value: USUAL,
            grip: None,
            room: (0, 0),
        }
    }
}

impl Size {
    pub(crate) fn dragged(self) -> bool {
        self.grip.is_some()
    }
}

impl Files {
    /// Shows the slider at the right end of the strip and returns its width.
    pub(crate) fn show_slider(&self, win: &Window, [x, y, w, _]: [i32; 4]) -> i32 {
        let id = self.list();
        let shown = self.preview.is_none()
            && self.pane().gallery
            && win.tab_stop(id)
            && grid(win.child(id)).is_some()
            && w >= 210 + WIDTH;
        if !shown {
            for id in SMALLER..=LARGER {
                win.hide(id);
            }
            return 0;
        }
        let right = x + w;
        for (id, left, mark, name) in [
            (
                SMALLER,
                right - 203,
                "\u{e738}",
                win.tr("Smaller pictures", "Менші мініатюри"),
            ),
            (
                LARGER,
                right - 18,
                "\u{e710}",
                win.tr("Larger pictures", "Більші мініатюри"),
            ),
        ] {
            win.tool(id, Face::Step, mark, name, false);
            win.place(id, left, y + 1, 26, 26);
        }
        self.draw_size(win);
        win.place(TILE_SIZE, right - 176, y + 1, 157, 26);
        WIDTH
    }

    fn draw_size(&self, win: &Window) {
        let value = self.tiles.value;
        for (id, more) in [(SMALLER, value > 0), (LARGER, value < FULL)] {
            if !more && win.focused() == id {
                win.focus(TILE_SIZE);
            }
            win.enable(id, more);
        }
        win.draw_button(
            TILE_SIZE,
            &format!(
                "{}: {}",
                win.tr("Size of the pictures", "Розмір мініатюр"),
                win.percent(value / 10)
            ),
            Button {
                count: value as usize,
                active: self.tiles.dragged(),
                frame: Some(Face::Slider),
                ..Default::default()
            },
        );
    }

    fn set_size(&mut self, win: &Window, value: i32) {
        let value = value.clamp(0, FULL);
        if value == self.tiles.value {
            return;
        }
        self.tiles.value = value;
        win.turn_page();
        self.draw_size(win);
        self.redraw_grid(win);
        crate::workspace::window::emit(Event::GalleryViewport);
    }

    pub(crate) fn step_size(&mut self, win: &Window, larger: bool) {
        let (width, height) = self.tiles.room;
        let grid = |value| Grid::fit(width, height, value, win.dpi());
        let now = grid(self.tiles.value);
        let mut value = self.tiles.value;
        while value != if larger { FULL } else { 0 } {
            value = (value + if larger { STEP } else { -STEP }).clamp(0, FULL);
            if grid(value) != now {
                break;
            }
        }
        self.set_size(win, value);
        // Files that were below the edge need their pictures again.
        self.settle(win, TURNING, Self::draws);
    }

    pub(crate) fn size_key(&mut self, win: &Window, id: u16, key: VIRTUAL_KEY) -> bool {
        if id != TILE_SIZE {
            return false;
        }
        match key {
            VK_LEFT | VK_DOWN => self.set_size(win, self.tiles.value - STEP),
            VK_RIGHT | VK_UP => self.set_size(win, self.tiles.value + STEP),
            VK_NEXT => self.step_size(win, false),
            VK_PRIOR => self.step_size(win, true),
            VK_HOME => self.set_size(win, 0),
            VK_END => self.set_size(win, FULL),
            _ => return false,
        }
        true
    }

    pub(crate) fn size_pointer(&mut self, win: &Window, id: u16, msg: &MSG) -> bool {
        let mut track = RECT::default();
        if unsafe { GetWindowRect(win.child(TILE_SIZE), &mut track) }.is_err() {
            return false;
        }
        let left = track.left + win.px(INSET);
        let length = (track.right - win.px(INSET) - left).max(1);
        if let Some(grip) = self.tiles.grip {
            let lost = unsafe { GetCapture() } != win.handle || !win.tab_stop(TILE_SIZE);
            let up = msg.message == WM_LBUTTONUP;
            if lost
                || msg.message == WM_MOUSEMOVE && msg.wParam.0 & MK_LBUTTON.0 as usize == 0
                || matches!(
                    msg.message,
                    WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN
                )
            {
                self.end_size(win);
            } else if up || msg.message == WM_MOUSEMOVE {
                self.set_size(win, (msg.pt.x - grip - left) * FULL / length);
                if up {
                    self.end_size(win);
                }
            }
            return msg.message != WM_MOUSEWHEEL;
        }
        if id != TILE_SIZE
            || !matches!(msg.message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK)
            || msg.hwnd != win.child(id)
        {
            return false;
        }
        win.focus(id);
        unsafe {
            SetCapture(win.handle);
            if GetCapture() != win.handle {
                return true;
            }
        }
        let off = msg.pt.x - left - self.tiles.value * length / FULL;
        let grip = if off.abs() <= win.px(INSET) { off } else { 0 };
        self.tiles.grip = Some(grip);
        self.set_size(win, (msg.pt.x - grip - left) * FULL / length);
        self.draw_size(win);
        true
    }

    /// The tiles keep the pictures they have while the thumb moves. Only the
    /// final size reads them again.
    pub(crate) fn end_size(&mut self, win: &Window) {
        if self.tiles.grip.take().is_none() {
            return;
        }
        if unsafe { GetCapture() } == win.handle {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        self.draw_size(win);
        crate::workspace::window::emit(Event::GalleryViewport);
    }
}
