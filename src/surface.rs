//! Top-down DIBs for window painting and decoded local images. All pixels
//! come from the application's own buffers, never from a display DC.
pub mod clock;
pub mod field;
pub mod glass;
pub mod halo;
pub mod live;
pub mod popup;
pub mod whole;

use windows::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    UI::{
        Controls::MARGINS,
        WindowsAndMessaging::{
            CreateIconIndirect, DI_MASK, DI_NORMAL, DrawIconEx, GetIconInfo, HICON, ICONINFO,
        },
    },
};

/// Each UI thread must enter its own STA before requesting accessibility or
/// UISettings interfaces. Drop this last, after all interfaces and HWNDs.
pub struct Runtime(std::marker::PhantomData<*mut ()>);

impl Runtime {
    pub fn enter() -> windows::core::Result<Self> {
        use windows::Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize};
        unsafe {
            RoInitialize(RO_INIT_SINGLETHREADED)?;
        }
        Ok(Self(std::marker::PhantomData))
    }

    fn settings(&self) -> windows::core::Result<windows::UI::ViewManagement::UISettings> {
        use windows::{
            UI::ViewManagement::UISettings,
            Win32::System::WinRT::RoActivateInstance,
            core::{HSTRING, Interface, RuntimeName},
        };
        unsafe {
            RoActivateInstance(&HSTRING::from(UISettings::NAME))
                .and_then(|instance| instance.cast::<UISettings>())
        }
    }

    pub fn effects_allowed(&self) -> bool {
        self.settings()
            .and_then(|s| s.AdvancedEffectsEnabled())
            .unwrap_or(false)
    }

    /// The text size from the settings of Windows, in percent.
    pub fn text_size(&self) -> u32 {
        // A look at larger text without changing the settings of Windows.
        if cfg!(feature = "test-profile")
            && let Ok(text) = std::env::var("NEW_WIN_TEST_TEXT")
        {
            // The name of a file with the number lets a check change it later.
            let text = std::fs::read_to_string(&text).unwrap_or(text);
            return text.trim().parse().unwrap_or(100);
        }
        self.settings()
            .and_then(|s| s.TextScaleFactor())
            .map_or(100, |factor| (factor * 100.0).round() as u32)
    }

    /// Tells the window when the text size changes, while the result lives.
    pub fn watch_text_size(
        &self,
        hwnd: HWND,
    ) -> windows::core::Result<windows::UI::ViewManagement::UISettings> {
        let settings = self.settings()?;
        let window = hwnd.0 as usize;
        settings.TextScaleFactorChanged(&windows::Foundation::TypedEventHandler::new(
            move |_, _| restyle(HWND(window as *mut _)),
        ))?;
        Ok(settings)
    }

    pub fn animations_allowed(&self) -> bool {
        self.settings()
            .and_then(|s| s.AnimationsEnabled())
            .unwrap_or(false)
    }
}

/// Has the window read the settings again. WM_SETTINGCHANGE cannot be posted.
pub fn restyle(hwnd: HWND) -> windows::core::Result<()> {
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_THEMECHANGED};
    unsafe { PostMessageW(Some(hwnd), WM_THEMECHANGED, WPARAM(0), LPARAM(0)) }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            windows::Win32::System::WinRT::RoUninitialize();
        }
    }
}

/// The answer to WM_CTLCOLORBTN. Windows fills a button with the brush that it
/// gets here, nearly white by default, some time before the button is drawn.
pub fn unfilled() -> LRESULT {
    LRESULT(unsafe { GetStockObject(NULL_BRUSH) }.0 as isize)
}

pub fn backdrop(hwnd: HWND, enable: bool) -> bool {
    unsafe {
        if enable {
            let dark = 1i32;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark as *const i32).cast(),
                size_of::<i32>() as u32,
            );
        }
        let kind = if enable {
            DWMSBT_TRANSIENTWINDOW
        } else {
            DWMSBT_NONE
        };
        let ok = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&kind as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
            size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        )
        .is_ok();
        let m = if ok && enable { -1 } else { 0 };
        let margins = MARGINS {
            cxLeftWidth: m,
            cxRightWidth: m,
            cyTopHeight: m,
            cyBottomHeight: m,
        };
        if DwmExtendFrameIntoClientArea(hwnd, &margins).is_err() {
            if enable {
                backdrop(hwnd, false);
            }
            return false;
        }
        enable && ok
    }
}

/// Draws on a picture in memory, or on a new one before the display gets it: it
/// never shows a drawing that is not complete.
pub fn unseen(dc: HDC, (w, h): (i32, i32), draw: impl Fn(HDC)) {
    let hidden = unsafe { WindowFromDC(dc) }.is_invalid();
    if hidden || !Surface::new(w, h).is_some_and(|mut s| s.draw(dc, (w, h), &draw, |_, _| {})) {
        draw(dc);
    }
}

pub struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    prior: HGDIOBJ,
    bits: *mut u32,
    width: i32,
    height: i32,
}

impl Surface {
    /// Materialize a worker's premultiplied BGRA pixels only on the UI thread.
    pub fn from_image(image: &new_win::native::local::image::Bitmap) -> Option<Self> {
        let w = i32::try_from(image.width).ok()?;
        let h = i32::try_from(image.height).ok()?;
        let size = usize::try_from(i64::from(w) * i64::from(h))
            .ok()?
            .checked_mul(4)?;
        if image.pixels.len() != size {
            return None;
        }
        let result = Self::new(w, h)?;
        // Both buffers contain exactly w*h 32-bit pixels, row zero first.
        unsafe {
            std::ptr::copy_nonoverlapping(image.pixels.as_ptr(), result.bits.cast(), size);
        }
        Some(result)
    }

    /// Copy a shell icon.
    pub fn from_icon(icon: &new_win::native::shell::Icon) -> Option<Self> {
        let (w, h) = icon.size();
        let mut result = Self::new(w, h)?;
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let pixels = result.pixels_mut();
        let bits = pixels.as_mut_ptr().cast();
        let lines = unsafe {
            let dc = GetDC(None);
            let lines = GetDIBits(
                dc,
                icon.bitmap(),
                0,
                h as u32,
                Some(bits),
                &mut info,
                DIB_RGB_COLORS,
            );
            ReleaseDC(None, dc);
            lines
        };
        if lines != h {
            return None;
        }
        Some(result)
    }

    /// Copy an icon handle. An old icon has a mask in place of alpha.
    pub fn from_handle(icon: HICON) -> Option<Self> {
        unsafe {
            let mut info = ICONINFO::default();
            GetIconInfo(icon, &mut info).ok()?;
            let mut bitmap = BITMAP::default();
            GetObjectW(
                info.hbmColor.into(),
                size_of::<BITMAP>() as i32,
                Some((&mut bitmap as *mut BITMAP).cast()),
            );
            let _ = DeleteObject(info.hbmColor.into());
            let _ = DeleteObject(info.hbmMask.into());
            let (w, h) = (bitmap.bmWidth, bitmap.bmHeight);
            let mut result = Self::new(w, h)?;
            DrawIconEx(result.dc, 0, 0, icon, w, h, 0, None, DI_NORMAL).ok()?;
            if result.pixels_mut().iter().all(|p| p >> 24 == 0) {
                let mut mask = Self::new(w, h)?;
                DrawIconEx(mask.dc, 0, 0, icon, w, h, 0, None, DI_MASK).ok()?;
                for (pixel, mask) in result.pixels_mut().iter_mut().zip(mask.pixels_mut()) {
                    // Black in the mask is a part of the picture.
                    *pixel = if *mask & 0xffffff == 0 {
                        *pixel | 0xff000000
                    } else {
                        0
                    };
                }
            }
            Some(result)
        }
    }

    /// Draw an icon in the middle of the area. A small one keeps its own pixels,
    /// because a larger copy of them is blurred.
    pub fn centred(&self, dc: HDC, area: RECT) {
        let side = self.width.min(area.right - area.left);
        let left = (area.left + area.right - side) / 2;
        let top = (area.top + area.bottom - side) / 2;
        let area = RECT {
            left,
            top,
            right: left + side,
            bottom: top + side,
        };
        self.icon(dc, area);
    }

    /// Draw an icon at its final size. Larger ones are averaged once, because a
    /// second scaling would blur them.
    pub fn icon(&self, dc: HDC, area: RECT) {
        let side = area.right - area.left;
        let small = (self.width > side && self.width == self.height)
            .then(|| self.shrunk(side))
            .flatten();
        let image = small.as_ref().unwrap_or(self);
        if !crate::ink::picture(dc, area, 0, image, false) {
            image.blend_fit(dc, area);
        }
    }

    /// A drawing without its ground, in premultiplied colours. It knows no
    /// transparency itself: what differs on black and on white shines through.
    pub fn lifted((w, h): (i32, i32), paint: impl Fn(HDC)) -> Option<Self> {
        let [black, white] = [0, 0xffffff].map(|ground| {
            let mut result = Self::new(w, h)?;
            result.pixels_mut().fill(ground);
            paint(result.dc);
            Some(result)
        });
        let (mut result, white) = (black?, white?);
        for (pixel, light) in result.pixels_mut().iter_mut().zip(white.pixels().0) {
            let alpha = 255 - ((light >> 8) & 255).saturating_sub((*pixel >> 8) & 255);
            *pixel = alpha << 24 | *pixel & 0xffffff;
        }
        Some(result)
    }

    /// An icon with smooth edges. The caller destroys it.
    pub fn handle(side: i32, paint: impl Fn(HDC)) -> Option<HICON> {
        let mut result = Self::lifted((side, side), paint)?;
        for pixel in result.pixels_mut() {
            let alpha = *pixel >> 24;
            let part = |shift: u32| match alpha {
                0 => 0,
                _ => (((*pixel >> shift) & 255) * 255 / alpha).min(255) << shift,
            };
            *pixel = alpha << 24 | part(16) | part(8) | part(0);
        }
        unsafe {
            let _ = GdiFlush();
            // The alpha decides, but an icon without a mask is refused.
            let mask = CreateBitmap(side, side, 1, 1, None);
            SelectObject(result.dc, result.prior);
            let icon = CreateIconIndirect(&ICONINFO {
                fIcon: true.into(),
                hbmMask: mask,
                hbmColor: result.bitmap,
                ..Default::default()
            });
            let _ = DeleteObject(mask.into());
            icon.ok()
        }
    }

    /// The pixels alone. The caller owns them.
    pub fn into_bitmap(self) -> HBITMAP {
        unsafe {
            let _ = GdiFlush();
            SelectObject(self.dc, self.prior);
            let _ = DeleteDC(self.dc);
        }
        let bitmap = self.bitmap;
        std::mem::forget(self);
        bitmap
    }

    pub fn shrunk(&self, side: i32) -> Option<Self> {
        let mut result = Self::new(side, side)?;
        let (from, all) = (self.pixels().0, (0, 0, self.width));
        new_win::native::shell::shrink(from, self.width, all, result.pixels_mut(), side);
        Some(result)
    }

    pub fn pixels_mut(&mut self) -> &mut [u32] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.width * self.height) as usize)
        }
    }

    pub fn blend_rounded(&self, dest: HDC, r: RECT, diameter: i32) -> bool {
        if crate::ink::picture(dest, r, diameter, self, false) {
            return true;
        }
        unsafe {
            let saved = SaveDC(dest);
            if saved == 0 {
                return false;
            }
            let region =
                CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, diameter, diameter);
            let mut drawn = false;
            if !region.is_invalid() {
                if ExtSelectClipRgn(dest, Some(region), RGN_AND) != RGN_ERROR {
                    drawn = self.blend_fit(dest, r);
                }
                let _ = DeleteObject(region.into());
            }
            let _ = RestoreDC(dest, saved);
            drawn
        }
    }

    /// Where all of the picture is seen, as large as the area lets it be.
    pub fn fitted(&self, area: RECT) -> RECT {
        let (w, h) = (
            (area.right - area.left).max(1),
            (area.bottom - area.top).max(1),
        );
        let ratio =
            (f64::from(w) / f64::from(self.width)).min(f64::from(h) / f64::from(self.height));
        let width = ((f64::from(self.width) * ratio).round() as i32).clamp(1, w);
        let height = ((f64::from(self.height) * ratio).round() as i32).clamp(1, h);
        let (left, top) = (area.left + (w - width) / 2, area.top + (h - height) / 2);
        RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    pub fn blend_fit(&self, dest: HDC, area: RECT) -> bool {
        if area.right <= area.left || area.bottom <= area.top {
            return false;
        }
        let area = self.fitted(area);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        crate::ink::settle(dest);
        unsafe {
            AlphaBlend(
                dest,
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                self.dc,
                0,
                0,
                self.width,
                self.height,
                blend,
            )
            .as_bool()
        }
    }

    pub fn pixels(&self) -> (&[u32], u32, u32) {
        unsafe {
            // Finish batched GDI drawing before the bits are read directly.
            let _ = GdiFlush();
            let size = (self.width * self.height) as usize;
            let bits = std::slice::from_raw_parts(self.bits, size);
            (bits, self.width as u32, self.height as u32)
        }
    }

    pub fn destination(&self) -> HDC {
        self.dc
    }

    pub fn size(&self) -> (i32, i32) {
        (self.width, self.height)
    }

    /// Puts it into an area of the same size.
    pub fn copy(&self, dc: HDC, area: RECT) {
        let (w, h) = (area.right - area.left, area.bottom - area.top);
        let from = Some(self.dc);
        let _ = unsafe { BitBlt(dc, area.left, area.top, w, h, from, 0, 0, SRCCOPY) };
    }

    pub fn fits(&self, w: i32, h: i32) -> bool {
        0 < w && 0 < h && w <= self.width && h <= self.height
    }
    pub fn new(w: i32, h: i32) -> Option<Self> {
        Self::over(w, h, None)
    }

    /// The pixels are in `section` if there is one, so that others can use them.
    /// Windows gives only cleared memory for both.
    pub fn over(w: i32, h: i32, section: Option<HANDLE>) -> Option<Self> {
        if w <= 0 || h <= 0 || i64::from(w) * i64::from(h) > 16_777_216 {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return None;
            }
            let mut raw = std::ptr::null_mut();
            let Ok(bitmap) =
                CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut raw, section, 0)
            else {
                let _ = DeleteDC(dc);
                return None;
            };
            let prior = SelectObject(dc, bitmap.into());
            if prior.is_invalid() || raw.is_null() {
                let _ = DeleteDC(dc);
                let _ = DeleteObject(bitmap.into());
                return None;
            }
            Some(Self {
                dc,
                bitmap,
                prior,
                bits: raw.cast(),
                width: w,
                height: h,
            })
        }
    }

    pub fn draw(
        &mut self,
        dest: HDC,
        area: (i32, i32),
        paint: impl FnOnce(HDC),
        mut process: impl FnMut(&mut [u32], i32),
    ) -> bool {
        let (w, h) = area;
        if !self.fits(w, h) {
            return false;
        }
        paint(self.dc);
        self.rows(area, &mut process);
        crate::ink::settle(dest);
        unsafe { BitBlt(dest, 0, 0, w, h, Some(self.dc), 0, 0, SRCCOPY).is_ok() }
    }

    /// The pixels of every row of an area that fits.
    pub fn rows(&mut self, (w, h): (i32, i32), mut process: impl FnMut(&mut [u32], i32)) {
        let width = self.width as usize;
        let rows = self.pixels_mut().chunks_exact_mut(width);
        for (y, row) in (0..h).zip(rows) {
            process(&mut row[..w as usize], y);
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.prior);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

#[cfg(test)]
impl Surface {
    pub fn sample(&self, x: i32, y: i32) -> u32 {
        assert!((0..self.width).contains(&x) && (0..self.height).contains(&y));
        unsafe {
            assert!(GdiFlush().as_bool());
            *self.bits.add((self.width * y + x) as usize)
        }
    }
}
