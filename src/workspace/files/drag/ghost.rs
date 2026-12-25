//! The dragged tab follows the pointer without taking capture or keyboard focus.
//! Clear any overlapping preview before hit-testing the next position.
use crate::workspace::{chrome::FileOverlay, files::overlay::Layer, window::Window};
use new_win::start::menu::pixels;
use windows::{
    Win32::{Foundation::*, Graphics::Gdi::*},
    core::Result,
};

pub(super) struct Ghost {
    tab: Layer,
    destination: Option<(Layer, Layer)>,
    dpi: u32,
}

pub(in crate::workspace::files) fn work_area(pt: POINT) -> Option<RECT> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut info) }
        .as_bool()
        .then_some(info.rcWork)
}

fn placement(pt: POINT, work: RECT, dpi: u32, hint: bool) -> (RECT, RECT) {
    let p = |n| pixels(n, dpi);
    let (w, h) = (p(201), p(40));
    let x = (pt.x - w / 2).clamp(work.left, (work.right - w).max(work.left));
    let above = pt.y - h - p(3);
    let room = if hint { p(42) } else { 0 };
    let (y, tip) = if above - room >= work.top {
        (above, above - p(42))
    } else {
        let y = pt.y + p(20);
        (y, y + h + p(12))
    };
    let left = (x + p(23)).min(work.right - p(186)).max(work.left);
    (
        RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        },
        RECT {
            left,
            top: tip,
            right: left + p(186),
            bottom: tip + p(30),
        },
    )
}

impl Ghost {
    pub(super) fn new(owner: HWND, title: &str) -> Result<Self> {
        Ok(Self {
            tab: Layer::new(owner, FileOverlay::Tab(title))?,
            destination: None,
            dpi: 0,
        })
    }

    /// Moves away from the pointer, so that it hits what lies below. A hidden
    /// tab would flash whenever the pointer goes up into it.
    pub(super) fn uncover(&mut self, pt: POINT) {
        let Some(work) = work_area(pt).filter(|_| self.dpi != 0) else {
            return;
        };
        let (tab, tip) = placement(pt, work, self.dpi, self.destination.is_some());
        let _ = self.tab.place(tab, pixels(18, self.dpi));
        if let Some((hint, marker)) = &mut self.destination {
            let _ = hint.place(tip, pixels(16, self.dpi));
            marker.uncover(pt);
        }
    }

    fn target(&mut self, win: &Window, tip: RECT, edge: RECT, cursor: i32) -> Result<()> {
        if self.destination.is_none() {
            let text = win.tr("Move tab to this window", "Перенести вкладку сюди");
            let hint = Layer::new(win.handle, FileOverlay::Tip(text))?;
            let mark = Layer::new(win.handle, FileOverlay::Marker)?;
            self.destination = Some((hint, mark));
        }
        let (hint, mark) = self.destination.as_mut().unwrap();
        let p = |v| pixels(v, self.dpi);
        hint.place(tip, p(16))?;
        let left = if cursor < edge.left {
            (edge.left - p(1)).max(cursor + 1)
        } else {
            (edge.left - p(1)).min(cursor - p(3))
        };
        mark.place(
            RECT {
                left,
                top: edge.top + p(2),
                right: left + p(3),
                bottom: edge.bottom - p(2),
            },
            p(3),
        )
    }

    pub(super) fn follow(&mut self, pt: POINT, win: &Window, edge: Option<RECT>) {
        let Some(work) = work_area(pt) else {
            self.destination = None;
            return;
        };
        let mut dpi = if self.dpi == 0 { win.dpi() } else { self.dpi };
        // Position once, then correct for crossing a monitor boundary.
        for pass in 0..2 {
            let (tab, tip) = placement(pt, work, dpi, edge.is_some());
            if self.tab.place(tab, pixels(18, dpi)).is_err() {
                break;
            }
            self.dpi = dpi;
            let actual = crate::theme::dpi(self.tab.hwnd);
            if pass == 0 && actual != 0 && actual != dpi {
                dpi = actual;
                continue;
            }
            if let Some(edge) = edge
                && self.target(win, tip, edge, pt.x).is_ok()
            {
                return;
            }
            break;
        }
        self.destination = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::native::tasks::Surface;
    use windows::Win32::UI::WindowsAndMessaging::*;

    #[test]
    fn scales_and_leaves_the_pointer_clear_on_secondary_screens() {
        let work = RECT {
            left: -1920,
            top: -1080,
            right: 0,
            bottom: 0,
        };
        for dpi in [96, 120, 144, 168, 192] {
            for x in [-1920, -1000, -1] {
                for y in [-1080, -1040, -430, -1] {
                    let pt = POINT { x, y };
                    let (r, tip) = placement(pt, work, dpi, true);
                    assert!(tip.left >= work.left && tip.right <= work.right);
                    assert!(tip.top >= work.top && tip.bottom <= work.bottom);
                    assert!(tip.bottom < r.top || tip.top > r.bottom);
                    assert!(tip.bottom < y || tip.top > y);
                    assert_eq!(r.right - r.left, pixels(201, dpi));
                    assert_eq!(r.bottom - r.top, pixels(40, dpi));
                    assert!(
                        work.left <= r.left
                            && work.right >= r.right
                            && r.top >= work.top
                            && r.bottom <= work.bottom
                    );
                    assert!(r.bottom <= y || r.top > y);
                }
            }
        }
    }

    #[test]
    fn passive_preview_has_no_focus_and_dies_with_the_drag() -> Result<()> {
        let win = Window::isolated(Surface::Files)?;
        for _ in 0..3 {
            let ghost = Ghost::new(win.handle, "Документи")?;
            let handle = ghost.tab.hwnd;
            unsafe {
                assert_eq!(GetWindow(handle, GW_OWNER)?, win.handle);
                assert!(
                    WINDOW_STYLE(GetWindowLongW(handle, GWL_STYLE) as u32).contains(WS_DISABLED)
                );
                let ex = WINDOW_EX_STYLE(GetWindowLongW(handle, GWL_EXSTYLE) as u32);
                assert!(ex.contains(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT));
                drop(ghost);
                assert!(!IsWindow(Some(handle)).as_bool());
            }
        }
        Ok(())
    }

    /// Windows finds the preview below the pointer and not the tab.
    #[test]
    fn the_preview_gives_way_to_the_pointer_and_stays_in_view() {
        let work = || {
            let win = Window::isolated(Surface::Files).unwrap();
            win.unhide();
            let mut rect = RECT::default();
            unsafe { GetWindowRect(win.handle, &mut rect) }.unwrap();
            let pt = POINT {
                x: (rect.left + rect.right) / 2,
                y: (rect.top + rect.bottom) / 2,
            };
            let below = unsafe { WindowFromPoint(pt) };
            assert!(!below.is_invalid());
            let mut ghost = Ghost::new(win.handle, "Документи").unwrap();
            ghost.follow(POINT { y: pt.y + 20, ..pt }, &win, None);
            let mut shown = RECT::default();
            unsafe {
                GetWindowRect(ghost.tab.hwnd, &mut shown).unwrap();
                assert!(IsWindowVisible(ghost.tab.hwnd).as_bool());
                assert!(super::super::contains(&shown, pt));
                ghost.uncover(pt);
                assert!(IsWindowVisible(ghost.tab.hwnd).as_bool());
                assert_eq!(WindowFromPoint(pt), below);
            }
        };
        std::thread::spawn(move || crate::message::tests::unseen(work))
            .join()
            .unwrap();
    }

    #[test]
    #[ignore = "shows a passive tab over a disposable Files window"]
    fn live_tab_ghost() -> Result<()> {
        let win = Window::isolated(Surface::Files)?;
        let mut rect = RECT::default();
        unsafe {
            let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(win.handle);
            GetWindowRect(win.handle, &mut rect)?;
        }
        let mut ghost = Ghost::new(win.handle, "Архів зображень")?;
        let hwnd = ghost.tab.hwnd;
        for offset in [0, 38, 90] {
            let pt = POINT {
                x: (rect.left + rect.right) / 2 + offset,
                y: (rect.top + rect.bottom) / 2,
            };
            let mut bounds = RECT::default();
            ghost.uncover(pt);
            let target = unsafe { WindowFromPoint(pt) };
            ghost.follow(
                pt,
                &win,
                Some(RECT {
                    left: pt.x - offset,
                    right: pt.x - offset,
                    top: pt.y - 15,
                    bottom: pt.y + 15,
                }),
            );
            let (tip, marker) = ghost.destination.as_ref().unwrap();
            assert!(unsafe { IsWindowVisible(tip.hwnd) }.as_bool());
            assert!(unsafe { IsWindowVisible(marker.hwnd) }.as_bool());
            unsafe {
                assert!(IsWindowVisible(hwnd).as_bool());
                GetWindowRect(hwnd, &mut bounds)?;
                assert_ne!(GetForegroundWindow(), hwnd);
                assert_eq!(WindowFromPoint(pt), target);
                assert!(bounds.bottom < pt.y && bounds.left < pt.x && bounds.right > pt.x);
                assert_eq!(bounds.right - bounds.left, pixels(201, ghost.dpi));
            }
            let old = POINT {
                x: bounds.left + 30,
                y: bounds.top + 10,
            };
            ghost.uncover(old);
            unsafe { GetWindowRect(hwnd, &mut bounds)? };
            assert!(unsafe { IsWindowVisible(hwnd) }.as_bool());
            assert!(!super::super::contains(&bounds, old));
        }
        let (tip, marker) = ghost.destination.as_ref().unwrap();
        let (a, b) = (tip.hwnd, marker.hwnd);
        ghost.follow(
            POINT {
                x: rect.left + 80,
                y: rect.top + 110,
            },
            &win,
            None,
        );
        assert!(!unsafe { IsWindow(Some(a)) }.as_bool());
        assert!(!unsafe { IsWindow(Some(b)) }.as_bool());
        drop(ghost);
        assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
        Ok(())
    }
}
