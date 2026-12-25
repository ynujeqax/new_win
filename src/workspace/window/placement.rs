//! Files and Task Manager reopen where they were closed. A missing or damaged
//! note only means the default position, so it needs no backup.
use super::*;
use std::path::PathBuf;

fn note(surface: Surface) -> Option<PathBuf> {
    let name = match surface {
        Surface::Files => "files-window.txt",
        Surface::Manager => "manager-window.txt",
        _ => return None,
    };
    Some(new_win::native::shell::data_dir().ok()?.join(name))
}

fn parse(text: &str) -> Option<(RECT, bool)> {
    let values: Vec<i32> = text
        .split_whitespace()
        .map(|v| v.parse().ok().filter(|v| (-100_000..=100_000).contains(v)))
        .collect::<Option<_>>()?;
    let [left, top, right, bottom, maximized @ (0 | 1)] = values[..] else {
        return None;
    };
    let rect = RECT {
        left,
        top,
        right,
        bottom,
    };
    (right > left && bottom > top).then_some((rect, maximized == 1))
}

/// Displays may have changed since. Keep the whole window reachable.
fn inside(rect: RECT, area: RECT) -> RECT {
    let width = (rect.right - rect.left).min(area.right - area.left);
    let height = (rect.bottom - rect.top).min(area.bottom - area.top);
    let left = rect.left.min(area.right - width).max(area.left);
    let top = rect.top.min(area.bottom - height).max(area.top);
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// Step down and to the right until no other window begins at the same corner.
fn beside(mut rect: RECT, taken: &[RECT], area: RECT, step: i32) -> RECT {
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    for _ in 0..taken.len() {
        if !taken
            .iter()
            .any(|t| (t.left - rect.left).abs() < step && (t.top - rect.top).abs() < step)
        {
            break;
        }
        // Start again from the edge that the window has reached.
        let next = |at: i32, size: i32, from: i32, to: i32| {
            if at + step + size <= to {
                at + step
            } else {
                from
            }
        };
        rect.left = next(rect.left, width, area.left, area.right);
        rect.top = next(rect.top, height, area.top, area.bottom);
        rect.right = rect.left + width;
        rect.bottom = rect.top + height;
    }
    rect
}

impl Window {
    /// Normal positions of the other open windows of this kind.
    fn neighbours(&self) -> Vec<RECT> {
        let mut found = Vec::new();
        unsafe {
            let mut class = [0; 64];
            if GetClassNameW(self.handle, &mut class) == 0 {
                return found;
            }
            let class = PCWSTR(class.as_ptr());
            let mut last = None;
            while let Ok(next) = FindWindowExW(None, last, class, None) {
                last = Some(next);
                let mut place = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                if next != self.handle
                    && IsWindowVisible(next).as_bool()
                    && GetWindowPlacement(next, &mut place).is_ok()
                {
                    found.push(place.rcNormalPosition);
                }
            }
        }
        found
    }

    pub(super) fn restore_placement(&self) {
        let saved = note(self.surface)
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| parse(&text));
        let taken = self.neighbours();
        let (rect, maximized) = match saved {
            Some(saved) => saved,
            None if taken.is_empty() => return,
            None => {
                let mut rect = RECT::default();
                if unsafe { GetWindowRect(self.handle, &mut rect) }.is_err() {
                    return;
                }
                (rect, false)
            }
        };
        unsafe {
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let nearest = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
            if !GetMonitorInfoW(nearest, &mut monitor).as_bool() {
                return;
            }
            let place = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                showCmd: SW_HIDE.0 as u32,
                rcNormalPosition: beside(
                    inside(rect, monitor.rcWork),
                    &taken,
                    monitor.rcWork,
                    self.px(32),
                ),
                ..Default::default()
            };
            // Entering a display with another scale resizes the window once.
            for _ in 0..2 {
                let _ = SetWindowPlacement(self.handle, &place);
            }
        }
        self.maximized.set(maximized);
    }

    pub(super) fn save_placement(&self) {
        let Some(path) = note(self.surface) else {
            return;
        };
        let mut place = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if let Some(before) = self.before.get() {
            place = before.place;
        } else if unsafe { GetWindowPlacement(self.handle, &mut place) }.is_err() {
            return;
        }
        let maximized = place.showCmd == SW_SHOWMAXIMIZED.0 as u32
            || (place.showCmd == SW_SHOWMINIMIZED.0 as u32
                && place.flags.contains(WPF_RESTORETOMAXIMIZED));
        let r = place.rcNormalPosition;
        let text = format!(
            "{} {} {} {} {}\n",
            r.left,
            r.top,
            r.right,
            r.bottom,
            u8::from(maximized)
        );
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let _ = std::fs::write(path, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_window_opens_beside_the_open_ones() {
        let at = |left, top| RECT {
            left,
            top,
            right: left + 800,
            bottom: top + 600,
        };
        let area = RECT {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 700,
        };
        let corner = |taken: &[RECT]| {
            let r = beside(at(100, 50), taken, area, 32);
            assert_eq!((r.right - r.left, r.bottom - r.top), (800, 600));
            (r.left, r.top)
        };
        assert_eq!(corner(&[]), (100, 50));
        assert_eq!(corner(&[at(500, 50)]), (100, 50));
        assert_eq!(corner(&[at(100, 50)]), (132, 82));
        assert_eq!(corner(&[at(132, 82), at(100, 50)]), (164, 0));
        // A window as large as the display has nowhere else to go.
        let r = beside(area, &[area], area, 32);
        assert_eq!((r.left, r.top, r.right, r.bottom), (0, 0, 1000, 700));
    }

    #[test]
    fn a_new_window_has_its_usual_size_or_fits_the_display() {
        for (surface, size) in [
            (Surface::Files, (1184, 896)),
            (Surface::Manager, (1584, 960)),
        ] {
            let work = || {
                let win = Window::isolated(surface).unwrap();
                let area = tasks::work_area(false).unwrap();
                let mut r = RECT::default();
                unsafe { GetWindowRect(win.handle, &mut r) }.unwrap();
                let wide = win.px(size.0).min(area.right - area.left);
                let high = win.px(size.1).min(area.bottom - area.top);
                assert_eq!((r.right - r.left, r.bottom - r.top), (wide, high));
                assert_eq!(inside(r, area), r);
            };
            std::thread::scope(|s| s.spawn(work).join().unwrap());
        }
    }

    #[test]
    fn a_saved_position_stays_on_the_current_display() {
        let area = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        let (rect, maximized) = parse("2600 -40 4200 1300 1\n").unwrap();
        assert!(maximized);
        let fit = inside(rect, area);
        assert_eq!(
            (fit.left, fit.top, fit.right, fit.bottom),
            (320, 0, 1920, 1032)
        );
        for damaged in ["", "1 2 3", "10 10 5 20 0", "0 0 9 9 7", "0 0 x 9 0"] {
            assert!(parse(damaged).is_none());
        }
    }
}
