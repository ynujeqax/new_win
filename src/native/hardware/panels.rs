//! What a display is and how it is connected. The block of data that a display
//! describes itself with also holds its serial number, which is skipped.
use super::Screen;
use windows::{
    Win32::{
        Devices::Display::*,
        Foundation::{ERROR_SUCCESS, LUID, POINT},
        Graphics::Gdi::*,
        System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_BINARY, RegGetValueW},
        UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
    },
    core::{HSTRING, PCWSTR, w},
};

#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    pub screen: Screen,
    /// Of the picture, from corner to corner.
    pub inches: Option<f64>,
    pub plug: Option<Plug>,
    /// Percent.
    pub scale: Option<u32>,
    pub bits: Option<u32>,
    /// Whether HDR is on. None without it.
    pub hdr: Option<bool>,
    /// The highest rate at this size, when the present one is lower.
    pub fastest: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plug {
    BuiltIn,
    DisplayPort,
    Hdmi,
    Dvi,
    Vga,
    Wireless,
    Usb,
}

fn plug(kind: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY) -> Option<Plug> {
    Some(match kind {
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
        | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS
        | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
        | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED => Plug::BuiltIn,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL
        | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_USB_TUNNEL => Plug::DisplayPort,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI => Plug::Hdmi,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DVI => Plug::Dvi,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HD15 => Plug::Vga,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_MIRACAST => Plug::Wireless,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_WIRED => Plug::Usb,
        _ => return None,
    })
}

/// The width and the height of the picture in millimetres, from the first
/// detailed timing. The ones at the start are only whole centimetres.
fn diagonal(edid: &[u8]) -> Option<f64> {
    const HEAD: [u8; 8] = [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0];
    let block = edid.get(..128).filter(|block| block[..8] == HEAD)?;
    let timing = &block[54..72];
    let high = u32::from(timing[14]);
    let wide = [
        u32::from(timing[12]) | (high & 0xf0) << 4,
        u32::from(timing[13]) | (high & 0x0f) << 8,
    ];
    let coarse = [block[21], block[22]].map(|n| u32::from(n) * 10);
    // A projector has none. Some displays give their shape there, such as 16 by 9.
    let shape = |size: &[u32; 2]| [[160, 90], [160, 100]].contains(size);
    let real = |size: &[u32; 2]| size.iter().all(|&n| n >= 60) && !shape(size);
    let detailed = (timing[0], timing[1]) != (0, 0);
    let [w, h] = [wide]
        .into_iter()
        .filter(|_| detailed)
        .chain([coarse])
        .find(real)?
        .map(f64::from);
    Some(w.hypot(h) / 25.4)
}

fn description(path: &str) -> Option<Vec<u8>> {
    let device = super::devices::instance(path)?;
    let key = format!(r"SYSTEM\CurrentControlSet\Enum\{device}\Device Parameters");
    let key = HSTRING::from(key);
    let mut data = vec![0u8; 1024];
    let mut size = data.len() as u32;
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            w!("EDID"),
            RRF_RT_REG_BINARY,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    data.truncate(size as usize);
    (code == ERROR_SUCCESS).then_some(data)
}

fn wide(text: &[u16]) -> String {
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}

/// The highest rate at the present size.
fn fastest(name: &[u16], screen: &Screen) -> Option<u32> {
    let mut best = 0;
    for n in 0.. {
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let name = PCWSTR(name.as_ptr());
        let more = unsafe { EnumDisplaySettingsW(name, ENUM_DISPLAY_SETTINGS_MODE(n), &mut mode) };
        if !more.as_bool() {
            break;
        }
        if (mode.dmPelsWidth, mode.dmPelsHeight) == (screen.width, screen.height) {
            best = best.max(mode.dmDisplayFrequency);
        }
    }
    // 59.94 is called both 59 and 60.
    (f64::from(best) > screen.hertz + 1.5).then_some(best)
}

fn header<T>(
    kind: DISPLAYCONFIG_DEVICE_INFO_TYPE,
    path: Target,
) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: kind,
        size: size_of::<T>() as u32,
        adapterId: path.0,
        id: path.1,
    }
}

type Target = (LUID, u32);

fn panel(path: &DISPLAYCONFIG_PATH_INFO, modes: &[DISPLAYCONFIG_MODE_INFO]) -> Option<Panel> {
    let mode = modes.get(unsafe { path.sourceInfo.Anonymous.modeInfoIdx } as usize)?;
    if mode.infoType != DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
        return None;
    }
    let source = unsafe { mode.Anonymous.sourceMode };
    let target = (path.targetInfo.adapterId, path.targetInfo.id);
    let mut about = DISPLAYCONFIG_TARGET_DEVICE_NAME {
        header: header::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(
            DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            target,
        ),
        ..Default::default()
    };
    let named = unsafe { DisplayConfigGetDeviceInfo(&mut about.header) } == 0;
    let mut color = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
        header: header::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(
            DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            target,
        ),
        ..Default::default()
    };
    let colored = unsafe { DisplayConfigGetDeviceInfo(&mut color.header) } == 0;
    let mut view = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
        header: header::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(
            DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            (path.sourceInfo.adapterId, path.sourceInfo.id),
        ),
        ..Default::default()
    };
    let viewed = unsafe { DisplayConfigGetDeviceInfo(&mut view.header) } == 0;
    let rate = path.targetInfo.refreshRate;
    let name = wide(&about.monitorFriendlyDeviceName).trim().to_owned();
    let screen = Screen {
        name: (named && !name.is_empty()).then_some(name),
        width: source.width,
        height: source.height,
        hertz: f64::from(rate.Numerator) / f64::from(rate.Denominator.max(1)),
    };
    let at = POINT {
        x: source.position.x,
        y: source.position.y,
    };
    let scale = || {
        let monitor = unsafe { MonitorFromPoint(at, MONITOR_DEFAULTTONULL) };
        let (mut x, mut y) = (0, 0);
        unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) }.ok()?;
        Some((x * 100 + 48) / 96)
    };
    let edid = named.then(|| description(&wide(&about.monitorDevicePath)));
    let flags = unsafe { color.Anonymous.value };
    Some(Panel {
        inches: edid.flatten().as_deref().and_then(diagonal),
        plug: plug(path.targetInfo.outputTechnology),
        scale: scale(),
        bits: Some(color.bitsPerColorChannel).filter(|&n| colored && n > 0),
        // The first bit says that it can, the second one that it does.
        hdr: (colored && flags & 1 != 0).then_some(flags & 2 != 0),
        fastest: viewed
            .then(|| fastest(&view.viewGdiDeviceName, &screen))
            .flatten(),
        screen,
    })
}

pub fn panels() -> Vec<Panel> {
    let (mut path_count, mut mode_count) = (0, 0);
    let flags = QDC_ONLY_ACTIVE_PATHS;
    unsafe {
        if GetDisplayConfigBufferSizes(flags, &mut path_count, &mut mode_count).is_err() {
            return Vec::new();
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        if QueryDisplayConfig(
            flags,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
        .is_err()
        {
            return Vec::new();
        }
        paths[..path_count as usize]
            .iter()
            .filter_map(|path| panel(path, &modes))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_of_a_display_comes_from_its_timing_and_then_from_its_start() {
        let mut edid = vec![0u8; 256];
        edid[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
        assert_eq!(diagonal(&edid), None);
        // 16 by 9 is a shape and no size.
        (edid[21], edid[22]) = (16, 9);
        assert_eq!(diagonal(&edid), None);
        (edid[21], edid[22]) = (5, 3);
        assert_eq!(diagonal(&edid), None);
        (edid[21], edid[22]) = (60, 34);
        assert!((diagonal(&edid).unwrap() - 27.15).abs() < 0.01);
        // 590 by 334 mm, the high bits stand together.
        edid[54] = 1;
        (edid[66], edid[67], edid[68]) = (0x4e, 0x4e, 0x21);
        assert!((diagonal(&edid).unwrap() - 26.69).abs() < 0.01);
        // A text in place of a timing.
        edid[54] = 0;
        assert!((diagonal(&edid).unwrap() - 27.15).abs() < 0.01);
        assert_eq!(diagonal(&edid[..127]), None);
        edid[0] = 1;
        assert_eq!(diagonal(&edid), None);
    }
}
