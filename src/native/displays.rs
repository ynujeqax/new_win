//! Re-read monitor work areas on topology changes. Keep a device name rather
//! than an HMONITOR across notifications, since Windows may invalidate handles.
use windows::{
    Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*},
    core::{BOOL, Error, Result},
};

#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    pub name: String,
    pub primary: bool,
    pub bounds: RECT,
    pub work: RECT,
}

pub fn list() -> Result<Vec<Display>> {
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) }.as_bool() {
            let n = info
                .szDevice
                .iter()
                .position(|&v| v == 0)
                .unwrap_or(info.szDevice.len());
            let name = String::from_utf16_lossy(&info.szDevice[..n]);
            let info = info.monitorInfo;
            // EnumDisplayMonitors completes synchronous callbacks before returning.
            let list = unsafe { &mut *(data.0 as *mut Vec<Display>) };
            if !name.is_empty()
                && !list.iter().any(|d| d.name == name)
                && info.rcWork.left < info.rcWork.right
                && info.rcWork.top < info.rcWork.bottom
            {
                list.push(Display {
                    name,
                    primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
                    bounds: info.rcMonitor,
                    work: info.rcWork,
                });
            }
        }
        true.into()
    }
    let mut list = Vec::new();
    let ok = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(std::ptr::from_mut(&mut list) as isize),
        )
    };
    if !ok.as_bool() || list.is_empty() {
        return Err(Error::from_hresult(E_FAIL));
    }
    Ok(list)
}

pub fn find(device: Option<&str>) -> Option<Display> {
    list().ok()?.into_iter().find(|d| match device {
        None => d.primary,
        Some(name) => !d.primary && d.name == name,
    })
}

/// Another display than the one with this place, if the point is on it.
pub fn other(than: RECT, at: POINT) -> bool {
    unsafe {
        let on = MonitorFromPoint(at, MONITOR_DEFAULTTONULL);
        !on.is_invalid() && on != MonitorFromRect(&than, MONITOR_DEFAULTTONEAREST)
    }
}

/// The same place on another display: as far from its corner, all of it visible.
fn moved(place: RECT, from: RECT, to: RECT) -> RECT {
    let fit = |start: i32, end: i32, from: i32, low: i32, high: i32| {
        let size = (end - start).min(high - low);
        let start = (low + start - from).clamp(low, high - size);
        (start, start + size)
    };
    let (left, right) = fit(place.left, place.right, from.left, to.left, to.right);
    let (top, bottom) = fit(place.top, place.bottom, from.top, to.top, to.bottom);
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

fn area(monitor: HMONITOR) -> Result<RECT> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let known = unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool();
    known
        .then_some(info.rcWork)
        .ok_or(Error::from_hresult(E_FAIL))
}

/// The part of the display with this window that programs can use.
pub fn work_of(window: HWND) -> Result<RECT> {
    area(unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) })
}

/// Puts a window on the display with this point. A maximized one stays so.
pub fn send(window: HWND, at: POINT) -> Result<()> {
    unsafe {
        let from = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        let to = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
        if from == to {
            return Ok(());
        }
        put(window, area(from)?, area(to)?)
    }
}

fn put(window: HWND, from: RECT, to: RECT) -> Result<()> {
    let mut place = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    unsafe {
        GetWindowPlacement(window, &mut place)?;
        let large = match SHOW_WINDOW_CMD(place.showCmd as i32) {
            SW_SHOWMAXIMIZED => true,
            SW_SHOWMINIMIZED => place.flags.contains(WPF_RESTORETOMAXIMIZED),
            _ => false,
        };
        place.rcNormalPosition = moved(place.rcNormalPosition, from, to);
        // Windows maximizes it on the display where its normal place is.
        place.showCmd = SW_SHOWNORMAL.0 as u32;
        // A program that does not answer must not stop the taskbar.
        place.flags = WPF_ASYNCWINDOWPLACEMENT;
        SetWindowPlacement(window, &place)?;
        if large {
            let _ = ShowWindowAsync(window, SW_SHOWMAXIMIZED);
        }
    }
    Ok(())
}

/// A maximized work-area window must not suppress the bar. Test the actual
/// foreground client rectangle, not the larger invisible DWM resize borders.
pub fn covered(bounds: RECT) -> bool {
    unsafe {
        let active = GetForegroundWindow();
        if active.is_invalid()
            || active == GetShellWindow()
            || active == GetDesktopWindow()
            || IsIconic(active).as_bool()
            || !super::tasks::shown(active)
        {
            return false;
        }
        // Without a reserved place a maximized window reaches every edge too.
        // It keeps its title, a full screen one does not.
        let titled = GetWindowLongPtrW(active, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
        if titled && IsZoomed(active).as_bool() {
            return false;
        }
        let mut class = [0u16; 64];
        let n = GetClassNameW(active, &mut class);
        if matches!(
            String::from_utf16_lossy(&class[..n as usize]).as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return false;
        }
        let mut process = 0;
        GetWindowThreadProcessId(active, Some(&mut process));
        if process == std::process::id() {
            return false;
        }
        let mut area = RECT::default();
        if GetClientRect(active, &mut area).is_err() {
            return false;
        }
        let mut top = POINT::default();
        if !ClientToScreen(active, &mut top).as_bool() {
            return false;
        }
        covers(bounds, top, area)
    }
}

/// A full screen program is active on any display.
pub fn filled() -> bool {
    list().is_ok_and(|all| all.iter().any(|d| covered(d.bounds)))
}

fn covers(bounds: RECT, top: POINT, area: RECT) -> bool {
    top.x <= bounds.left
        && top.y <= bounds.top
        && top.x.saturating_add(area.right) >= bounds.right
        && top.y.saturating_add(area.bottom) >= bounds.bottom
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fullscreen_is_per_display_and_distinguishes_maximized_work_area() {
        let left = RECT {
            left: -1920,
            top: -144,
            right: 0,
            bottom: 936,
        };
        let primary = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        let p = POINT { x: -1920, y: -144 };
        let client = RECT {
            right: 1920,
            bottom: 1080,
            ..Default::default()
        };
        assert!(covers(left, p, client));
        assert!(!covers(primary, p, client));
        assert!(!covers(
            left,
            p,
            RECT {
                bottom: 1032,
                ..client
            }
        ));
        assert!(!covers(left, POINT { x: -1919, ..p }, client));
    }

    #[test]
    fn a_window_keeps_its_place_on_another_display_and_fits_it() -> Result<()> {
        let area = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let (large, small) = (area(0, 0, 2560, 1392), area(-1920, 100, 0, 1132));
        let there = moved(area(100, 50, 900, 650), large, small);
        assert_eq!(there, area(-1820, 150, -1020, 750));
        assert_eq!(moved(there, small, large), area(100, 50, 900, 650));
        let corner = moved(area(2000, 1000, 2500, 1300), large, small);
        assert_eq!(corner, area(-500, 832, 0, 1132));
        assert_eq!(moved(large, large, small), small);

        // Two halves of the screen stand for two displays.
        let (left, right) = (area(0, 0, 640, 480), area(640, 0, 1280, 480));
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                windows::core::w!("STATIC"),
                None,
                WS_POPUP,
                40,
                30,
                200,
                100,
                None,
                None,
                None,
                None,
            )?
        };
        let result = put(window, left, right);
        let mut now = RECT::default();
        unsafe {
            GetWindowRect(window, &mut now)?;
            DestroyWindow(window)?;
        }
        result?;
        assert_eq!((now.right - now.left, now.bottom - now.top), (200, 100));
        assert_eq!(now.left, 680);
        Ok(())
    }
}
