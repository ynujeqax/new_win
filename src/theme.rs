//! Shared native colors and font handles. Preserve Windows high contrast.
use new_win::start::menu::pixels;
use std::cell::Cell;
use windows::{
    Win32::{
        Foundation::{COLORREF, HANDLE, HWND, RECT},
        Graphics::Gdi::*,
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            WindowsAndMessaging::{
                SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
            },
        },
    },
    core::w,
};
pub(crate) const fn rgb(value: u32) -> COLORREF {
    COLORREF(((value & 255) << 16) | (value & 0xff00) | ((value >> 16) & 255))
}

/// A colour of the design with its opacity, 0xRRGGBBAA. Only the functions of
/// `ink` mix it with what is below. An opaque one is a usual COLORREF.
pub(crate) fn rgba(value: u32) -> COLORREF {
    COLORREF(rgb(value >> 8).0 | (255 - (value & 255)) << 24)
}

/// The accent that the design is drawn in.
pub(crate) const LAVENDER: u32 = 0xbdb0ff;
thread_local! {
    static ACCENT: Cell<u32> = const { Cell::new(LAVENDER) };
}

/// A lavender of the design, 0xRRGGBB, in the accent that the user chose. It
/// goes as far from the accent to white or to black as the design has it, so
/// the hue stays.
pub(crate) fn accented(usual: u32) -> u32 {
    let accent = ACCENT.get();
    let parts = [16, 8, 0]
        .map(|shift| [usual, LAVENDER, accent].map(|color| (color >> shift & 255) as f32));
    let white = |[new, old, _]: [f32; 3]| ((new - old) / (255.0 - old)).max(0.0);
    let (red, green) = (white(parts[0]), white(parts[1]));
    // Lavender has all of the blue, so that part tells nothing.
    let white = [red, green, (red + green) / 2.0];
    parts
        .iter()
        .zip(white)
        .fold(0, |all, ([new, old, accent], white)| {
            let part = accent * (new / old).min(1.0);
            all << 8 | (part + (255.0 - part) * white).round() as u32
        })
}

/// The same for a colour with its opacity, 0xRRGGBBAA.
pub(crate) fn accented_part(usual: u32) -> u32 {
    accented(usual >> 8) << 8 | usual & 255
}

/// Corners of the design as diameters, the way `ink` takes them.
pub mod corner {
    pub const WINDOW: i32 = 38;
    /// Questions, and the panels above the taskbar.
    pub const DIALOG: i32 = 32;
    /// The quick look, and a window that is being dragged out.
    pub const SHEET: i32 = 30;
    /// The work area of a window.
    pub const WORK: i32 = 26;
    /// Menus of files and folders, cards and notices.
    pub const CARD: i32 = 24;
    /// Panes, large pictures and notes inside a page.
    pub const PANE: i32 = 20;
    /// Fields and tabs.
    pub const FIELD: i32 = 18;
    /// Buttons with words, places in the side bar, the view switch.
    pub const BUTTON: i32 = 16;
    /// Rows, and buttons with only a mark.
    pub const ROW: i32 = 14;
    /// A cell of the view switch.
    pub const CELL: i32 = 12;
}

/// Heights and distances of the design, in logical pixels.
pub mod size {
    /// From the work area to the edges of the window.
    pub const EDGE: i32 = 10;
    pub const FIELD: i32 = 32;
    /// A button with words, and one with only a mark.
    pub const BUTTON: i32 = 31;
    pub const TOOL: i32 = 30;
    /// In a row of buttons with frames: between two of them, and from one to
    /// the line between two groups.
    pub const FRAMES: i32 = 9;
    /// In a row of marks without frames: from one to the next. 18 pixels or
    /// so of it can be seen, and 4 are between the grounds under the pointer.
    pub const MARKS: i32 = 34;
    /// Between two grounds under the pointer, so that one never touches the
    /// other or what is chosen beside it.
    pub const APART: i32 = 4;
    /// From the edge of a track to the values that stand on it.
    pub const WELL: i32 = 3;
    /// A place in the side bar.
    pub const NAV: i32 = 34;
    /// A row of a list, and the distance between the tops of two rows.
    pub const ROW: i32 = 33;
    pub const ROW_STEP: i32 = 35;
    /// From the edge of the work area to rows, and to the text of a page.
    pub const ROWS: i32 = 8;
    pub const PAGE: i32 = 26;
    /// Inside the details at the side.
    pub const DETAILS: i32 = 18;
    /// Between two cards, and from a heading to what it names.
    pub const GAP: i32 = 14;
    /// From the end of one part of a page to the heading of the next.
    pub const SECTION: i32 = 32;
    /// Inside a card.
    pub const INNER: i32 = 18;
    /// A strip of tools along the bottom of a card.
    pub const TOOLS: i32 = 46;
    /// A bar that shows a share.
    pub const SHARE: i32 = 4;
    /// The least length of the bar that scrolls, and its width.
    pub const THUMB: i32 = 28;
    pub const SCROLL: i32 = 3;
}

/// What a colour says. Everywhere the same, always beside words or a mark.
pub mod sign {
    pub const GOOD: u32 = 0x6be1bd;
    pub const WARNING: u32 = 0xffca89;
    pub const DANGER: u32 = 0xffa8b0;
    pub const NOTE: u32 = 0x83ccff;
}

/// Colours of the design that let the ones below through, for `Theme::fill`
/// and `Theme::edge`.
pub mod shade {
    /// Below the pointer, and pressed.
    pub const HOVER: u32 = 0xffffff0c;
    pub const PRESSED: u32 = 0xffffff19;
    /// The outline of a picture of a window or of a desktop below the pointer.
    pub const HOVER_EDGE: u32 = 0xffffff60;
    /// The outlines of a window, menu or hint, and of a question.
    pub const WINDOW_EDGE: u32 = 0xffffff30;
    pub const DIALOG_EDGE: u32 = 0xffffff2b;
    /// The outline of the work area, and the lines inside it.
    pub const WORK_EDGE: u32 = 0xffffff13;
    pub const LINE: u32 = 0xffffff15;
    pub const STRONG_LINE: u32 = 0xffffff19;
    /// Above the status, and the outline of the view switch.
    pub const STATUS_LINE: u32 = 0xffffff18;
    pub const BUTTON: u32 = 0xffffff0d;
    pub const BUTTON_EDGE: u32 = 0xffffff1c;
    /// The button of the main action on a page.
    pub const ACTION: u32 = 0xbdafff1c;
    pub const ACTION_EDGE: u32 = 0xbdb1ff13;
    /// The view switch and its chosen cell.
    pub const VIEW: u32 = 0x0d0d0dff;
    pub const CELL: u32 = 0x383838ff;
    pub const CELL_EDGE: u32 = 0xffffff16;
    /// The bar that scrolls.
    pub const THUMB: u32 = 0xffffff34;
    /// The outlines of the field of a path and of the field of a search.
    pub const FIELD_EDGE: u32 = 0xffffff19;
    pub const SEARCH_EDGE: u32 = 0xffffff28;
    /// The open tab.
    pub const TAB: u32 = 0xffffff16;
    pub const TAB_EDGE: u32 = 0xffffff19;
    /// The other tabs, and what the pointer adds to them. Both together stay
    /// darker than the open one.
    pub const TAB_REST: u32 = HOVER;
    pub const TAB_HOVER: u32 = 0xffffff07;
    /// The open place in the side bar.
    pub const PLACE: u32 = 0xb9adff26;
    pub const CARD: u32 = 0xffffff07;
    pub const CARD_EDGE: u32 = 0xffffff12;
}

/// How wide a track is under values of these widths.
pub fn track_width(cells: &[i32]) -> i32 {
    2 * size::WELL + cells.iter().sum::<i32>() + size::APART * (cells.len() as i32 - 1)
}

/// The values of one setting side by side on a track that begins at this
/// corner: left, top, width and height of each.
pub fn track([mut x, y]: [i32; 2], cells: &[i32]) -> impl Iterator<Item = [i32; 4]> {
    x += size::WELL;
    cells.iter().map(move |&wide| {
        let left = x;
        x += wide + size::APART;
        let high = size::FIELD - 2 * size::WELL;
        [left, y + size::WELL, wide, high]
    })
}

/// The ground of a row in a list whose rows follow each other without a gap,
/// so that all of it answers to the pointer. The grounds of two rows never
/// meet.
pub fn row(r: RECT, dpi: u32) -> RECT {
    RECT {
        top: r.top + pixels(1, dpi),
        bottom: r.bottom - pixels(1, dpi),
        ..r
    }
}

// GDI owns a copy and exposes it only inside this process. Keep one reference
// per UI thread until that thread has finished using all of its font handles.
// A static: the file kept one copy of a const for each place that uses it.
pub static INTER: &[u8] = include_bytes!("../assets/fonts/Inter.ttf");

/// The font without its contextual forms. GDI cannot switch them off, and a
/// field would show the name "2x2" with the sign of a product for its letter.
fn literal(font: &[u8]) -> Vec<u8> {
    let mut font = font.to_vec();
    let short = |font: &[u8], at: usize| {
        let bytes = font.get(at..at + 2)?;
        Some(usize::from(u16::from_be_bytes([bytes[0], bytes[1]])))
    };
    // The tables of a font, the features of its substitutions, their lookups.
    let counts = |font: &[u8]| -> Option<Vec<usize>> {
        let tables = font
            .get(12..)?
            .as_chunks::<16>()
            .0
            .iter()
            .take(short(font, 4)?);
        let table = tables
            .into_iter()
            .find(|table| table.starts_with(b"GSUB"))?;
        let start = u32::from_be_bytes(table[8..12].try_into().ok()?) as usize;
        let list = start + short(font, start + 6)?;
        let features = font.get(list + 2..)?.as_chunks::<6>().0.iter();
        let features = features.take(short(font, list)?);
        let contextual = features.filter(|feature| feature.starts_with(b"calt"));
        let places = contextual.map(|feature| Some(list + short(feature, 4)? + 2));
        places.collect()
    };
    for count in counts(&font).unwrap_or_default() {
        if let Some(count) = font.get_mut(count..count + 2) {
            count.fill(0);
        }
    }
    font
}

struct Typeface(HANDLE);
impl Typeface {
    fn load() -> Self {
        let mut count = 0u32;
        let font = literal(INTER);
        Self(unsafe {
            AddFontMemResourceEx(
                font.as_ptr().cast(),
                font.len() as u32,
                None,
                &raw mut count,
            )
        })
    }
}
impl Drop for Typeface {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = RemoveFontMemResourceEx(self.0);
            }
        }
    }
}
thread_local! {static TYPEFACE:Typeface=Typeface::load();}

thread_local! {
    static TEXT: std::cell::Cell<u32> = const { std::cell::Cell::new(100) };
}

/// How much larger than usual this thread draws, in percent. A window that
/// follows the text size of Windows sets it, its menus and questions use it too.
pub fn set_text_size(percent: u32) {
    TEXT.set(percent.clamp(100, 225));
}

pub fn text_size() -> u32 {
    TEXT.get()
}

/// The smallest window, in logical pixels.
pub const LEAST: (i32, i32) = (640, 420);

/// The wanted text size, or less when the smallest window would not fit in the
/// area with it.
pub fn text_within(hwnd: HWND, wanted: u32, area: RECT) -> u32 {
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) }.max(96) as i32;
    let most = |room: i32, least: i32| (room * 100 / (least * dpi / 96)).max(100) as u32;
    wanted
        .min(most(area.right - area.left, LEAST.0))
        .min(most(area.bottom - area.top, LEAST.1))
}

/// The scale of the display together with the size of the text. Rows, buttons
/// and the least sizes grow with the letters, so nothing is cut.
pub fn dpi(hwnd: HWND) -> u32 {
    let display = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) }.max(96);
    (display * TEXT.get() + 50) / 100
}

pub struct Theme {
    pub contrast: bool,
    pub bg: COLORREF,
    pub footer: COLORREF,
    pub field: COLORREF,
    pub separator: COLORREF,
    pub text: COLORREF,
    /// Between text and muted, for the side bar and the marks of buttons.
    pub soft: COLORREF,
    pub muted: COLORREF,
    /// Captions and secondary values, quieter than muted.
    pub faint: COLORREF,
    /// The work area of a window, and the details in it.
    pub panel: COLORREF,
    pub side: COLORREF,
    pub accent: COLORREF,
    pub hover: COLORREF,
    pub selected: COLORREF,
    pub selected_text: COLORREF,
    pub brush: HBRUSH,
    pub normal: HFONT,
    pub body: HFONT,
    pub heading: HFONT,
    /// Text that a page has most of, and small.
    pub note: HFONT,
    /// The captions of the details along the bottom.
    pub hint: HFONT,
    pub small: HFONT,
    pub caption: HFONT,
    pub tiny: HFONT,
    /// The short code of a keyboard layout.
    pub badge: HFONT,
    /// A chosen row, a file in the details, a question and a page.
    pub strong: HFONT,
    pub name: HFONT,
    pub question: HFONT,
    pub page: HFONT,
    /// A number on a card and on a tile of Task Manager.
    pub value: HFONT,
    pub figure: HFONT,
    /// The list of processes and one resource are pages inside a page.
    pub inner: HFONT,
    pub medium: HFONT,
    pub bold: HFONT,
    pub large: HFONT,
    /// The name of the system and the large numbers under it.
    pub edition: HFONT,
    /// A resource of one process.
    pub reading: HFONT,
    /// The command line of a process.
    pub mono: HFONT,
    pub number: HFONT,
    pub result: HFONT,
    pub symbol: HFONT,
    pub small_symbol: HFONT,
    pub large_symbol: HFONT,
    pub huge_symbol: HFONT,
    pub title: HFONT,
}

impl Theme {
    pub fn high_contrast() -> bool {
        // A look at the colours without changing the settings of Windows.
        if cfg!(feature = "test-profile") && std::env::var_os("NEW_WIN_TEST_CONTRAST").is_some() {
            return true;
        }
        let mut hc = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        (unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                hc.cbSize,
                Some((&mut hc as *mut HIGHCONTRASTW).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
            .is_ok()
        }) && hc.dwFlags.contains(HCF_HIGHCONTRASTON)
    }
    pub fn set_accent(&mut self, color: u32) {
        if self.contrast {
            return;
        }
        ACCENT.set(color);
        self.accent = rgb(color);
        let tint = |shift: u32| ((((color >> shift) & 255) * 18 + 0x1d * 82 + 50) / 100) << shift;
        self.selected = rgb(tint(16) | tint(8) | tint(0));
    }

    /// A filled part in a colour of the design, 0xRRGGBBAA. High contrast has
    /// one background for all of them.
    pub fn fill(&self, usual: u32) -> COLORREF {
        if self.contrast { self.bg } else { rgba(usual) }
    }

    /// The same for an outline or a line, which high contrast makes visible.
    pub fn edge(&self, usual: u32) -> COLORREF {
        if self.contrast {
            self.text
        } else {
            rgba(usual)
        }
    }

    /// The colour of a control that is off. High contrast has one of its own.
    /// Keys to press together, such as `Win+E`, each on a cap of its own. They
    /// end at the right edge of the place.
    pub fn caps(&self, dc: HDC, r: RECT, keys: &str, dpi: u32) {
        let p = |n| pixels(n, dpi);
        let (mut right, high) = (r.right, p(22));
        let top = (r.top + r.bottom - high) / 2;
        let ink = if self.contrast {
            self.text
        } else {
            rgb(0xd6d6d6)
        };
        let (fill, edge) = (self.fill(0xffffff0f), self.edge(0xffffff24));
        for key in keys.rsplit('+') {
            let wide = crate::ink::measure(self.small, key).map_or(0, |(w, _)| w);
            let cap = RECT {
                left: right - (wide + p(14)).max(high),
                top,
                right,
                bottom: top + high,
            };
            crate::ink::framed(dc, cap, p(corner::CELL), fill, edge);
            let middle = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
            crate::ink::text(dc, cap, key, self.small, ink, middle);
            right = cap.left - p(size::APART);
        }
    }

    pub fn disabled(&self, usual: COLORREF) -> COLORREF {
        if self.contrast {
            COLORREF(unsafe { GetSysColor(COLOR_GRAYTEXT) })
        } else {
            usual
        }
    }

    pub fn new(dpi: u32) -> Self {
        crate::ink::scale(dpi);
        let contrast = Self::high_contrast();
        let color = |value, system| {
            if contrast {
                COLORREF(unsafe { GetSysColor(system) })
            } else {
                rgb(value)
            }
        };
        let face = |size, weight, name: windows::core::PCWSTR| unsafe {
            CreateFontW(
                -pixels(size, dpi),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                0,
                name,
            )
        };
        // GDI offers only Regular and Bold under the family name and fakes the
        // weights between them. The real ones have names of their own.
        let inter = TYPEFACE.with(|font| !contrast && !font.0.is_invalid());
        let font = |size, weight| match weight {
            _ if !inter => face(size, weight, w!("Segoe UI")),
            500 => face(size, 500, w!("Inter Medium")),
            600 => face(size, 600, w!("Inter SemiBold")),
            _ => face(size, weight, w!("Inter")),
        };
        // `shade::FIELD` on the work area. The native edit draws it too.
        let field = color(0x0f0f0f, COLOR_WINDOW);
        Self {
            contrast,
            bg: color(0x1d1d1e, COLOR_WINDOW),
            footer: color(0x171718, COLOR_WINDOW),
            field,
            separator: color(0x474747, COLOR_WINDOWTEXT),
            text: color(0xf2f2f2, COLOR_WINDOWTEXT),
            soft: color(0xdfdfdf, COLOR_WINDOWTEXT),
            muted: color(0xc0c0c0, COLOR_WINDOWTEXT),
            faint: color(0xaeaeae, COLOR_WINDOWTEXT),
            panel: color(0x151515, COLOR_WINDOW),
            side: color(0x1d1d1d, COLOR_WINDOW),
            accent: color(ACCENT.get(), COLOR_WINDOWTEXT),
            hover: color(0x323232, COLOR_WINDOW),
            selected: color(0x3a3746, COLOR_HIGHLIGHT),
            selected_text: color(0xf8f8f8, COLOR_HIGHLIGHTTEXT),
            brush: unsafe { CreateSolidBrush(field) },
            normal: font(14, 400),
            body: font(13, 400),
            heading: font(15, 600),
            note: font(12, 400),
            hint: font(11, 400),
            small: font(12, 500),
            caption: font(12, 600),
            tiny: font(11, 500),
            badge: font(11, 600),
            strong: font(13, 500),
            name: font(16, 600),
            question: font(17, 600),
            page: font(20, 600),
            value: font(13, 600),
            figure: font(18, 600),
            inner: font(19, 600),
            medium: font(14, 500),
            bold: font(14, 600),
            large: font(19, 500),
            edition: font(21, 600),
            reading: font(22, 600),
            mono: face(14, 400, w!("Consolas")),
            number: font(23, 600),
            result: font(34, 600),
            symbol: face(16, 400, w!("Segoe Fluent Icons")),
            small_symbol: face(13, 400, w!("Segoe Fluent Icons")),
            large_symbol: face(22, 400, w!("Segoe Fluent Icons")),
            huge_symbol: face(41, 400, w!("Segoe Fluent Icons")),
            title: font(24, 600),
        }
    }
}
impl Drop for Theme {
    fn drop(&mut self) {
        unsafe {
            for font in [
                self.normal,
                self.body,
                self.heading,
                self.note,
                self.hint,
                self.small,
                self.caption,
                self.tiny,
                self.badge,
                self.strong,
                self.name,
                self.question,
                self.page,
                self.value,
                self.figure,
                self.inner,
                self.medium,
                self.bold,
                self.large,
                self.edition,
                self.reading,
                self.mono,
                self.number,
                self.result,
                self.symbol,
                self.small_symbol,
                self.large_symbol,
                self.huge_symbol,
                self.title,
            ] {
                let _ = DeleteObject(font.into());
            }
            let _ = DeleteObject(self.brush.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_typeface_has_ukrainian_letters() {
        let theme = Theme::new(96);
        let sample: Vec<u16> = "«Пуск» Провідник ҐґЄєІіЇї ЙО 12,5".encode_utf16().collect();
        let mut found = vec![0u16; sample.len()];
        let mut family = [0u16; 64];
        let mut metric = TEXTMETRICW::default();
        let n = unsafe {
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, theme.normal.into());
            GetTextFaceW(dc, Some(&mut family));
            let _ = GetTextMetricsW(dc, &mut metric);
            let n = GetGlyphIndicesW(
                dc,
                windows::core::PCWSTR(sample.as_ptr()),
                sample.len() as i32,
                found.as_mut_ptr(),
                GGI_MARK_NONEXISTING_GLYPHS,
            );
            SelectObject(dc, old);
            let _ = DeleteDC(dc);
            n
        };
        let name = String::from_utf16_lossy(family.split(|&s| s == 0).next().unwrap());
        assert_eq!(name, if theme.contrast { "Segoe UI" } else { "Inter" });
        assert_eq!(n as usize, found.len());
        assert!(!found.contains(&u16::MAX));
        assert!(metric.tmHeight > 0);
    }
}

#[cfg(test)]
#[test]
fn a_shade_of_the_accent_moves_with_it() {
    let before = ACCENT.replace(LAVENDER);
    for usual in [0xd3caff, 0xa698ec, 0xb19bff, 0xd1beff, 0xaca0f0, 0xdad2ff] {
        assert_eq!(accented(usual), usual);
    }
    ACCENT.set(0x6be1bd);
    assert_eq!(accented(LAVENDER), 0x6be1bd);
    // A third of the way to white, as in the design.
    assert_eq!(accented(0xd3caff), 0x9cebd3);
    assert_eq!(accented_part(0xbdafff1c), 0x6be0bd1c);
    ACCENT.set(before);
}
