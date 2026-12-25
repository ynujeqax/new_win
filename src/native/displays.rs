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
}
