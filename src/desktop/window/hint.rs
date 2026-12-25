//! A passive hint is shown only after focus or stable hover on a control whose
//! label is hidden, clipped, ambiguous, or icon-only. No idle polling.
use super::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
pub(crate) const TIMER: usize = 18;

#[derive(Default)]
pub(super) struct Hint {
    target: u16,
    keyboard: bool,
    text: String,
    popup: Option<HWND>,
    visible: bool,
    ghost: bool,
}

fn rect(hwnd: HWND) -> Result<RECT> {
    let mut r = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &mut r)?;
    }
    Ok(r)
}

fn intersects(a: RECT, b: RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

fn place(
    target: RECT,
    menu: RECT,
    work: RECT,
    obstacles: &[RECT],
    size: (i32, i32),
    gap: i32,
) -> Option<RECT> {
    let (w, h) = size;
    if work.right - work.left < w + 2 * gap {
        return None;
    }
    let x = ((target.left + target.right - w) / 2).clamp(work.left + gap, work.right - gap - w);
    let y = (target.top + target.bottom - h) / 2;
    [
        (x, target.top - gap - h),
        (x, target.bottom + gap),
        (target.left - gap - w, y),
        (target.right + gap, y),
        (x, menu.top - gap - h),
        (menu.left - gap - w, y),
        (menu.right + gap, y),
    ]
    .into_iter()
    .map(|(x, y)| RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    })
    .find(|&area| {
        area.left >= work.left
            && area.top >= work.top
            && area.bottom <= work.bottom
            && area.right <= work.right
            && !intersects(area, target)
            && !obstacles.iter().any(|&b| intersects(area, b))
    })
}

unsafe extern "system" fn hint_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                paint::paint_hint(hwnd);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}
impl Window {
    pub fn delay_hint(&mut self, id: u16, keyboard: bool) {
        if self.hint.target == id && self.hint.keyboard == keyboard {
            return;
        }
        self.hide_hint();
        let Some(text) = paint::hint_text(id) else {
            return;
        };
        self.hint.target = id;
        self.hint.text = text;
        self.hint.keyboard = keyboard;
        unsafe {
            SetTimer(
                Some(self.handle),
                TIMER,
                if keyboard { 350 } else { 500 },
                None,
            );
        }
    }
    pub fn hide_hint(&mut self) -> bool {
        if self.hint.target == 0 {
            return false;
        }
        let shown = self.hint.visible;
        unsafe {
            let _ = KillTimer(Some(self.handle), TIMER);
            if shown && let Some(tip) = self.hint.popup {
                let _ = ShowWindow(tip, SW_HIDE);
            }
        }
        self.hint.target = 0;
        self.hint.text.clear();
        self.hint.visible = false;
        shown
    }
    pub(super) fn validate_hint(&mut self) {
        if self.hint.target != 0
            && paint::hint_text(self.hint.target).as_ref() != Some(&self.hint.text)
        {
            self.hide_hint();
        }
    }

    pub fn show_hint(&mut self) -> Result<()> {
        unsafe {
            let _ = KillTimer(Some(self.handle), TIMER);
        }
        self.validate_hint();
        let id = self.hint.target;
        if id == 0
            || !unsafe { IsWindowVisible(self.handle) }.as_bool()
            || self.hint.keyboard && self.focus_id() != id
        {
            return Ok(());
        }
        let source = rect(self.child(id))?;
        let menu = rect(self.handle)?;
        let blockers: Vec<_> = self
            .order
            .iter()
            .filter(|&&other| other != id)
            .filter_map(|&other| rect(self.child(other)).ok())
            .collect();
        let Some(size) = paint::prepare_hint(&self.hint.text, self.area.right - self.area.left)
        else {
            return Ok(());
        };
        let Some(area) = place(
            source,
            menu,
            self.area,
            &blockers,
            size,
            pixels(6, self.dpi),
        ) else {
            return Ok(());
        };
        self.display_floating(area, size, 8)?;
        self.hint.visible = true;
        Ok(())
    }

    fn display_floating(&mut self, area: RECT, size: (i32, i32), radius: i32) -> Result<()> {
        let hwnd = if let Some(hwnd) = self.hint.popup {
            hwnd
        } else {
            let hwnd = crate::surface::popup::create(
                self.handle,
                w!("new_win.Hint.v1"),
                Some(hint_proc),
                "",
            )?;
            self.hint.popup = Some(hwnd);
            hwnd
        };
        crate::surface::popup::show(
            hwnd,
            area.left,
            area.top,
            size,
            pixels(radius * 2, self.dpi),
        )
    }

    pub fn menu_point(&self, pt: POINT, height: i32) -> Option<(i32, i32)> {
        let r = rect(self.handle).ok()?;
        let d = self.dpi as i32;
        let x = (pt.x - r.left) * 96;
        let y = (pt.y - r.bottom + pixels(height, self.dpi)) * 96;
        Some((x.div_euclid(d), y.div_euclid(d)))
    }

    pub fn start_ghost(&mut self, id: u16) {
        self.hide_hint();
        paint::hover(0);
        if !unsafe { IsWindowVisible(self.handle) }.as_bool() {
            return;
        }
        self.hint.ghost = paint::ghost(Some(id));
    }

    pub fn move_ghost(&mut self, pt: POINT) {
        if !self.hint.ghost {
            return;
        }
        let side = pixels(48, self.dpi);
        let area = RECT {
            left: pt.x - side / 2,
            top: pt.y - side / 2,
            ..Default::default()
        };
        if self.hint.visible
            && let Some(hwnd) = self.hint.popup
        {
            let _ = crate::surface::popup::move_to(hwnd, area.left, area.top);
        } else {
            self.hint.visible = self.display_floating(area, (side, side), 12).is_ok();
        }
    }

    pub fn end_ghost(&mut self) {
        if !self.hint.ghost {
            return;
        }
        if let Some(hwnd) = self.hint.popup {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        paint::ghost(None);
        self.hint.ghost = false;
        self.hint.visible = false;
    }

    pub(super) fn track(&mut self, hwnd: HWND, id: u16) {
        self.delay_hint(id, false);
        if id == 0 {
            return;
        }
        let mut track = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        unsafe {
            let _ = TrackMouseEvent(&mut track);
        }
    }
    pub fn leave(&mut self, hwnd: HWND) {
        // Between the text and the rest of the field nothing was left.
        let mut cursor = POINT::default();
        let inside = |at| self.under(self.handle, at) == EDIT;
        let still = unsafe { GetCursorPos(&mut cursor) }.is_ok() && inside(cursor);
        let id = if hwnd == self.handle {
            EDIT
        } else {
            self.id(hwnd)
        };
        if id == 0 || id == EDIT && still || !paint::clear_hover(id) {
            return;
        }
        if id == EDIT {
            self.repaint_field();
        }
        if !self.hint.keyboard {
            self.hide_hint();
        }
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
            if let Some(half) = paint::half(id) {
                let _ = InvalidateRect(Some(self.child(half)), None, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hint_never_covers_nearby_icons() {
        let r = |x, y, w, h| RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        let tile = r(200, 480, 96, 88);
        let adjacent = [
            r(200, 392, 96, 88),
            r(200, 568, 96, 88),
            r(104, 480, 96, 88),
            r(296, 480, 96, 88),
        ];
        let popup = place(
            tile,
            r(24, 310, 640, 424),
            r(0, 0, 1024, 768),
            &adjacent,
            (148, 30),
            6,
        )
        .unwrap();
        assert_eq!(popup.bottom, 304);
        assert!(adjacent.iter().all(|&r| !intersects(r, popup)));
    }
}
