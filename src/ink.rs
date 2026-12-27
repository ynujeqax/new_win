//! Direct2D shapes and DirectWrite text on the device contexts that the native
//! controls already hand out. The pixels go through a picture in memory, because
//! a Direct2D target of a device context takes ten times as long to start. A
//! shape on its own takes only the pixels it covers. Many shapes of one row or
//! chart share one drawing, see `together`. Without Direct2D each call falls
//! back to GDI and the window stays usable.
pub mod icons;
pub mod marks;

use crate::surface::Surface;
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::Mutex,
    thread::{self, JoinHandle},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::D3D_DRIVER_TYPE_WARP,
            Direct3D11::*,
            DirectWrite::*,
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                IDXGISurface1,
            },
            Gdi::*,
            Imaging::*,
        },
        System::{Com::*, Memory::*},
    },
    core::{Error, Interface, Owned, Result, w},
};
use windows_numerics::{Matrix3x2, Vector2};

/// Letter spacing of the design for a size in logical pixels. The name of a
/// page has the tightest one.
fn tracking(size: f32) -> f32 {
    match size.round() as i32 {
        ..=15 => -0.06,
        20 => -0.54,
        _ => -0.24,
    }
}

thread_local! {
    static SCALE: Cell<f32> = const { Cell::new(1.0) };
    static TRACKING: Cell<Option<f32>> = const { Cell::new(None) };
}

/// Texts that the design sets tighter than others of their size.
pub fn tracked<T>(value: f32, work: impl FnOnce() -> T) -> T {
    let before = TRACKING.replace(Some(value));
    let done = work();
    TRACKING.set(before);
    done
}

/// The scale of the fonts that this thread draws with.
pub fn scale(dpi: u32) {
    SCALE.set(dpi as f32 / 96.0);
}

/// Whether an x stands between two digits, as in "2.11 x64" or "1920x1080.png".
fn crossed(text: &[u16]) -> bool {
    let digit = |c: Option<&u16>| c.is_some_and(|c| (0x30..0x3a).contains(c));
    text.iter().enumerate().any(|(n, c)| {
        let (before, after) = (&text[..n], &text[n + 1..]);
        *c == u16::from(b'x')
            && digit(before.iter().rev().find(|c| **c != 0x20))
            && digit(after.iter().find(|c| **c != 0x20))
    })
}

/// In pixels of the screen.
fn spacing(style: Style) -> f32 {
    let scale = SCALE.get();
    let set = TRACKING.get();
    set.unwrap_or_else(|| tracking(style.height as f32 / scale)) * scale
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Family {
    Inter,
    System,
    Mono,
    Symbol,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Style {
    family: Family,
    height: i32,
    weight: i32,
}

/// All that a layout of one text is made from.
#[derive(PartialEq, Eq, Hash)]
struct Words {
    text: Vec<u16>,
    style: Style,
    /// The bits of numbers.
    size: [u32; 2],
    spacing: u32,
    align: u32,
}

/// More than a full page has.
const LAYOUTS: usize = 300;

/// Read the size and weight back from the handle. Callers keep passing the
/// theme fonts that edit fields and layout measurements already share.
fn style(font: HFONT) -> Option<Style> {
    let mut log = LOGFONTW::default();
    let size = size_of::<LOGFONTW>() as i32;
    if unsafe { GetObjectW(font.into(), size, Some((&raw mut log).cast())) } != size {
        return None;
    }
    let end = log.lfFaceName.iter().position(|&c| c == 0).unwrap_or(32);
    let name = String::from_utf16_lossy(&log.lfFaceName[..end]);
    let (family, weight) = match name.as_str() {
        "Inter" => (Family::Inter, log.lfWeight),
        "Inter Medium" => (Family::Inter, 500),
        "Inter SemiBold" => (Family::Inter, 600),
        "Segoe UI" => (Family::System, log.lfWeight),
        "Consolas" => (Family::Mono, log.lfWeight),
        "Segoe Fluent Icons" => (Family::Symbol, 400),
        _ => return None,
    };
    Some(Style {
        family,
        height: log.lfHeight.abs().max(1),
        weight,
    })
}

/// A picture in memory for GDI and Direct2D.
pub struct Stage {
    /// Made when Direct2D draws there.
    canvas: OnceCell<Canvas>,
    way: Way,
    size: (i32, i32),
}

struct Canvas {
    target: ID2D1RenderTarget,
    brush: ID2D1SolidColorBrush,
}

/// How GDI comes to the pixels of a stage.
enum Way {
    /// The same memory for both, with a device context that stays.
    Kept(RefCell<Surface>, Owned<HANDLE>),
    /// A device context for each copy.
    Lent(IDXGISurface1),
}

const LOOK: D2D1_RENDER_TARGET_PROPERTIES = D2D1_RENDER_TARGET_PROPERTIES {
    r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    pixelFormat: D2D1_PIXEL_FORMAT {
        format: DXGI_FORMAT_B8G8R8A8_UNORM,
        alphaMode: D2D1_ALPHA_MODE_IGNORE,
    },
    dpiX: 96.0,
    dpiY: 96.0,
    usage: D2D1_RENDER_TARGET_USAGE_NONE,
    minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
};

impl Stage {
    /// For a whole page. Direct2D shares the work on it between many threads.
    fn new(size: (i32, i32)) -> Result<Self> {
        let (w, h) = size;
        let bytes = (w * h * 4) as u32;
        let none = INVALID_HANDLE_VALUE;
        unsafe {
            let section = CreateFileMappingW(none, None, PAGE_READWRITE, 0, bytes, None)?;
            let section = Owned::new(section);
            let pixels = Surface::over(w, h, Some(*section));
            let pixels = pixels.ok_or_else(|| Error::from(E_OUTOFMEMORY))?;
            Ok(Self {
                canvas: OnceCell::new(),
                way: Way::Kept(RefCell::new(pixels), section),
                size,
            })
        }
    }

    fn canvas(&self, factory: &ID2D1Factory) -> Result<&Canvas> {
        if let Some(canvas) = self.canvas.get() {
            return Ok(canvas);
        }
        let (w, h) = (self.size.0 as u32, self.size.1 as u32);
        let target = match &self.way {
            Way::Kept(_, section) => unsafe {
                let (format, access) =
                    (&GUID_WICPixelFormat32bppBGR, WICSectionAccessLevelReadWrite);
                let bitmap =
                    WICCreateBitmapFromSectionEx(w, h, format, **section, w * 4, 0, access)?;
                factory.CreateWicBitmapRenderTarget(&bitmap, &LOOK)?
            },
            Way::Lent(surface) => {
                let look = D2D1_RENDER_TARGET_PROPERTIES {
                    r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                    ..LOOK
                };
                unsafe { factory.CreateDxgiSurfaceRenderTarget(surface, &look)? }
            }
        };
        let brush = unsafe {
            target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            target.CreateSolidColorBrush(&color(COLORREF(0)), None)?
        };
        Ok(self.canvas.get_or_init(|| Canvas { target, brush }))
    }

    /// For one button or row. To wake other threads for it takes more than the
    /// drawing, so `device` does without them.
    fn small(device: &ID3D11Device, size: (i32, i32)) -> Result<Self> {
        let texture = D3D11_TEXTURE2D_DESC {
            Width: size.0 as u32,
            Height: size.1 as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: D3D11_RESOURCE_MISC_GDI_COMPATIBLE.0 as u32,
        };
        let mut made = None;
        unsafe { device.CreateTexture2D(&texture, None, Some(&mut made))? };
        let surface = made.ok_or_else(|| Error::from(E_FAIL))?;
        Ok(Self {
            canvas: OnceCell::new(),
            way: Way::Lent(surface.cast()?),
            size,
        })
    }

    /// Only the stage of a page has one that stays.
    pub fn dc(&self) -> HDC {
        match &self.way {
            Way::Kept(pixels, _) => pixels.borrow().destination(),
            Way::Lent(_) => HDC::default(),
        }
    }

    pub fn fits(&self, (w, h): (i32, i32)) -> bool {
        w > 0 && h > 0 && w <= self.size.0 && h <= self.size.1
    }

    /// GDI on the pixels, while Direct2D rests.
    fn copy(&self, work: impl FnOnce(HDC) -> Result<()>) -> Result<()> {
        let surface = match &self.way {
            Way::Kept(..) => return work(self.dc()),
            Way::Lent(surface) => surface,
        };
        unsafe {
            let done = work(surface.GetDC(false)?);
            let _ = GdiFlush();
            surface.ReleaseDC(None)?;
            done
        }
    }

    /// Takes over what the device context already shows there, or nothing.
    fn begin(&self, canvas: &Canvas, dc: HDC, place: Option<(RECT, i32)>) -> Result<()> {
        unsafe {
            if let Some((r, down)) = place {
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                self.copy(|way| BitBlt(way, 0, down, w, h, Some(dc), r.left, r.top, SRCCOPY))?;
            }
            let _ = GdiFlush();
            canvas.target.BeginDraw();
        }
        Ok(())
    }

    /// Puts parts of the picture on the device context. Each one is as wide as
    /// its place there and stands so far down in the picture.
    fn end(&self, dc: HDC, parts: &[(RECT, i32)]) -> Result<()> {
        if let Some(canvas) = self.canvas.get() {
            unsafe { canvas.target.EndDraw(None, None)? };
        }
        if parts.is_empty() {
            return Ok(());
        }
        self.copy(|way| {
            parts.iter().try_for_each(|&(r, down)| unsafe {
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                BitBlt(dc, r.left, r.top, w, h, Some(way), 0, down, SRCCOPY)
            })
        })
    }
}

/// Direct3D in software that works only on the thread that calls it.
fn device() -> Result<ID3D11Device> {
    let mut made = None;
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT
                | D3D11_CREATE_DEVICE_SINGLETHREADED
                | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
            None,
            D3D11_SDK_VERSION,
            Some(&mut made),
            None,
            None,
        )?;
    }
    made.ok_or_else(|| E_FAIL.into())
}

/// A drawing on a device context.
#[derive(Clone, Copy)]
struct Shared {
    dc: HDC,
    area: RECT,
    /// The device context of a stage needs no copies, see `onto`. Where its
    /// pixels begin and what may change.
    own: Option<((i32, i32), RECT)>,
    /// How far down in the picture its pixels begin.
    down: i32,
    /// A row that `gather` holds back.
    row: bool,
}

/// Rows that lie one below the other in the picture until it is full.
struct Strip {
    dc: HDC,
    parts: Vec<(RECT, i32)>,
    /// The current row has no place in it yet.
    fresh: bool,
    /// GDI may have drawn on the current row since.
    seen: bool,
}

/// How high the picture is at least that takes several rows.
const STRIP: i32 = 256;

/// None for a device context with a more complicated shape.
fn reach(dc: HDC) -> Option<((i32, i32), RECT)> {
    let (mut at, mut limit) = ([POINT::default()], RECT::default());
    unsafe {
        let shape = GetClipBox(dc, &mut limit);
        let known = LPtoDP(dc, &mut at).as_bool() && shape != RGN_ERROR && shape != COMPLEXREGION;
        known.then_some(((-at[0].x, -at[0].y), limit))
    }
}

/// A picture for a whole page. None without memory for it.
pub fn stage((w, h): (i32, i32)) -> Option<Rc<Stage>> {
    Stage::new((roomy(w), roomy(h))).ok().map(Rc::new)
}

/// Everything that `draw` puts on the device context of the stage is drawn there
/// at once, without the way over another picture. A part of a page can have a
/// stage of its own.
pub fn onto(stage: &Rc<Stage>, draw: impl FnOnce()) {
    let before = with(|e| {
        let done = e.finish();
        let before = e.page.replace(stage.clone());
        done.map(|()| before)
    });
    draw();
    with(|e| {
        let done = e.finish();
        e.page = before.flatten();
        done
    });
}

/// Hands the rows of a part of such a stage to `work`. False for any other
/// device context.
pub fn rows(dc: HDC, r: RECT, mut work: impl FnMut(&mut [u32], i32)) -> bool {
    with(|e| {
        let Some(page) = e.page.clone().filter(|page| page.dc() == dc) else {
            return Ok(false);
        };
        let Some(((x, y), limit)) = reach(dc) else {
            return Ok(false);
        };
        let (left, top) = (r.left - x, r.top - y);
        let (right, bottom) = (r.right - x, r.bottom - y);
        let whole = r.left >= limit.left
            && r.top >= limit.top
            && r.right <= limit.right
            && r.bottom <= limit.bottom;
        if !whole || !page.fits((right, bottom)) {
            return Ok(false);
        }
        e.pause()?;
        let Way::Kept(pixels, _) = &page.way else {
            return Ok(false);
        };
        pixels.borrow_mut().rows((right, bottom), |row, y| {
            if y >= top {
                work(&mut row[left as usize..], y - top);
            }
        });
        Ok(true)
    }) == Some(true)
}

/// A picture of so many pixels stays between two drawings. To make it again
/// takes longer than to draw a small panel, and it is at most one megabyte.
const STAYS: i32 = 512 * 512;

/// A look now and then at what is worth its memory. False when nothing was drawn
/// since the last one.
pub fn rest() -> bool {
    ENGINE.with_borrow_mut(|slot| {
        let Some(Some(engine)) = slot
            .as_mut()
            .filter(|e| e.as_ref().is_some_and(|e| e.open.is_none()))
        else {
            return false;
        };
        let need = std::mem::take(&mut engine.need);
        let spare = |stage: &Rc<Stage>| {
            stage.size.0 * stage.size.1 > STAYS && crate::surface::whole::spare(stage.size, need)
        };
        engine.stage = engine.stage.take().filter(|stage| !spare(stage));
        if need == (0, 0) {
            engine.older.clear();
        }
        need != (0, 0)
    })
}

/// Lists and pages come in similar sizes. Do not grow at every step.
pub fn roomy(n: i32) -> i32 {
    (n + 127) & !127
}

struct Engine {
    factory: ID2D1Factory,
    /// See `Stage::small`. Without it all drawings are like those of a page.
    device: Option<ID3D11Device>,
    /// As large as the largest drawing so far.
    stage: Option<Rc<Stage>>,
    /// The largest size since the last `rest`.
    need: (i32, i32),
    /// The one that `onto` draws on.
    page: Option<Rc<Stage>>,
    round: ID2D1StrokeStyle,
    write: IDWriteFactory5,
    inter: IDWriteFontCollection1,
    // The loader must outlive every font that reads from it.
    loader: IDWriteInMemoryFontFileLoader,
    /// With the sign that ends a text without room.
    formats: HashMap<Style, (IDWriteTextFormat, IDWriteInlineObject)>,
    icons: HashMap<char, Option<ID2D1PathGeometry>>,
    layouts: HashMap<Words, IDWriteTextLayout>,
    /// Those from before, until `layouts` is full once more.
    older: HashMap<Words, IDWriteTextLayout>,
    /// The drawing that `together` has started and its area.
    shared: Cell<Option<Shared>>,
    /// The part of it that a drawing inside of it has for itself.
    inner: Cell<Option<RECT>>,
    /// Where the coordinates of that part begin.
    shift: Cell<(i32, i32)>,
    /// The rows of a table, see `gather`.
    strip: Option<Strip>,
    /// Shapes of the shared drawing wait for its end.
    open: Option<Rc<Stage>>,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.finish();
        unsafe {
            let _ = self.write.UnregisterFontFileLoader(&self.loader);
        }
    }
}

thread_local! {
    static ENGINE: RefCell<Option<Option<Engine>>> = const { RefCell::new(None) };
}

/// An engine on its way from the thread that has made it.
struct Early(Engine);
// Nothing in it belongs to one thread, and only one thread has it at a time.
// The stage has a device context of its thread, so it stays behind.
unsafe impl Send for Early {}

static EARLY: Mutex<Option<JoinHandle<Option<Early>>>> = Mutex::new(None);

/// Loads the fonts and Direct2D on another thread while a window is being made.
/// The first drawing would otherwise wait for them.
pub fn prepare() {
    let work = || {
        let mut engine = Engine::new().ok()?;
        let _ = engine.rehearse();
        engine.stage = None;
        Some(Early(engine))
    };
    if let Ok(mut early) = EARLY.lock()
        && early.is_none()
    {
        *early = thread::Builder::new().spawn(work).ok();
    }
}

fn early() -> Option<Engine> {
    let work = EARLY.lock().ok()?.take()?;
    work.join().ok().flatten().map(|early| early.0)
}

/// Before the thread ends. Direct2D fails when Windows is already taking the
/// process apart, and the program would end with an error.
pub fn close() {
    early();
    ENGINE.take();
}

fn with<T>(draw: impl FnOnce(&mut Engine) -> Result<T>) -> Option<T> {
    ENGINE.with_borrow_mut(|slot| {
        let engine = slot
            .get_or_insert_with(|| early().or_else(|| Engine::new().ok()))
            .as_mut()?;
        let result = draw(engine);
        if result.is_err() {
            // The caller goes on with GDI, which must not wait for Direct2D.
            let _ = engine.finish();
        }
        if result
            .as_ref()
            .is_err_and(|e| e.code() == D2DERR_RECREATE_TARGET)
        {
            *slot = None;
        }
        result.ok()
    })
}

/// Share one drawing between all shapes of `draw` on this device context.
/// GDI would be overwritten between them, unless `settle` comes before it.
/// Inside of another one it is a part of that one.
pub fn together<T>(dc: HDC, area: RECT, draw: impl FnOnce() -> T) -> T {
    struct End(Option<Option<RECT>>);
    impl Drop for End {
        fn drop(&mut self) {
            with(|e| match self.0 {
                Some(before) => {
                    e.inner.set(before);
                    Ok(())
                }
                None => e.finish(),
            });
        }
    }
    let part = with(|e| {
        let part = e.shared.get().is_some_and(|shared| shared.dc == dc);
        Ok(part.then(|| e.inner.replace(Some(moved(area, e.shift.get())))))
    });
    if part.flatten().is_none() && !empty(&area) {
        with(|e| e.share(dc, area));
    }
    let _end = End(part.flatten());
    draw()
}

/// The rows that `row` draws on this device context from now on reach it a few at
/// a time, at the latest with the next `settle`. To finish a drawing takes as
/// long as to draw a row. Nothing else may read the device context until then.
pub fn gather(dc: HDC) {
    with(|e| {
        if e.shared.get().is_some_and(|shared| shared.dc == dc) {
            return Ok(());
        }
        let done = e.finish();
        e.strip = Some(Strip {
            dc,
            parts: Vec::new(),
            fresh: true,
            seen: false,
        });
        done
    });
}

/// Like `together`, for a drawing that begins with a ground for all of `area`.
pub fn row<T>(dc: HDC, area: RECT, draw: impl FnOnce() -> T) -> T {
    let gathered = with(|e| {
        let ours = e.strip.as_ref().is_some_and(|strip| strip.dc == dc);
        match e.shared.get() {
            _ if !ours => return Ok(false),
            Some(shared) if shared.dc == dc => return Ok(false),
            Some(_) => e.finish()?,
            None => {}
        }
        let Some(strip) = &mut e.strip else {
            return Ok(false);
        };
        (strip.fresh, strip.seen) = (true, false);
        e.shared.set(Some(Shared {
            dc,
            area,
            own: None,
            down: 0,
            row: true,
        }));
        Ok(true)
    });
    if gathered != Some(true) || empty(&area) {
        return together(dc, area, draw);
    }
    struct End;
    impl Drop for End {
        fn drop(&mut self) {
            // The shapes stay in the picture.
            with(|e| {
                e.shared.set(None);
                e.inner.set(None);
                Ok(())
            });
        }
    }
    let _end = End;
    draw()
}

/// Draws a part of a shared drawing with coordinates that begin at the corner of
/// `r`, and nothing leaves `r`. False without a shared drawing: GDI alone does
/// not know where to cut.
pub fn piece(dc: HDC, r: RECT, draw: impl FnOnce()) -> bool {
    let at = (r.left, r.top);
    let started = with(|e| {
        let shared = e.shared.get().is_some_and(|shared| shared.dc == dc);
        let free = e.inner.get().is_none() && e.shift.get() == (0, 0);
        if shared && free {
            e.inner.set(Some(r));
            e.shift.set(at);
        }
        Ok(shared && free)
    });
    if started != Some(true) {
        return false;
    }
    unsafe {
        // For GDI, when something has to go on without Direct2D.
        let _ = OffsetViewportOrgEx(dc, at.0, at.1, None);
        draw();
        let _ = OffsetViewportOrgEx(dc, -at.0, -at.1, None);
    }
    with(|e| {
        e.inner.set(None);
        e.shift.set((0, 0));
        Ok(())
    });
    true
}

fn moved(r: RECT, (x, y): (i32, i32)) -> RECT {
    RECT {
        left: r.left + x,
        top: r.top + y,
        right: r.right + x,
        bottom: r.bottom + y,
    }
}

/// Puts the shapes drawn so far on the device context, before GDI goes on there.
pub fn settle(dc: HDC) {
    with(|e| {
        let shared = e.shared.get().is_some_and(|shared| shared.dc == dc);
        let rows = e.strip.as_ref().is_some_and(|strip| strip.dc == dc);
        let done = if shared || rows { e.pause() } else { Ok(()) };
        if let Some(strip) = e.strip.as_mut().filter(|_| rows) {
            // Also when the row has no shapes yet.
            (strip.fresh, strip.seen) = (true, true);
        }
        done
    });
}

/// The end of what `gather` began.
pub fn scatter(dc: HDC) {
    with(|e| {
        if e.strip.as_ref().is_none_or(|strip| strip.dc != dc) {
            return Ok(());
        }
        let done = e.pause();
        e.strip = None;
        done
    });
}

/// The highest byte is what `theme::rgba` lets through, 0 in a usual colour.
fn color(value: COLORREF) -> D2D1_COLOR_F {
    let part = |shift: u32| ((value.0 >> shift) & 255) as f32 / 255.0;
    D2D1_COLOR_F {
        r: part(0),
        g: part(8),
        b: part(16),
        a: 1.0 - part(24),
    }
}

/// GDI knows no opacity. Without Direct2D the middle of the shape stands for
/// everything below it.
fn opaque(dc: HDC, r: &RECT, value: COLORREF) -> COLORREF {
    if value.0 >> 24 == 0 {
        return value;
    }
    let below = unsafe { GetPixel(dc, (r.left + r.right) / 2, (r.top + r.bottom) / 2) };
    blend(below, value, 255 - (value.0 >> 24))
}

fn area(r: RECT, origin: (i32, i32)) -> D2D_RECT_F {
    D2D_RECT_F {
        left: (r.left - origin.0) as f32,
        top: (r.top - origin.1) as f32,
        right: (r.right - origin.0) as f32,
        bottom: (r.bottom - origin.1) as f32,
    }
}

impl Engine {
    fn new() -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            // Not every thread that draws has entered an apartment.
            let _ = CoIncrementMTAUsage();
            let round = factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    ..Default::default()
                },
                None,
            )?;
            let write: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_ISOLATED)?;
            let loader = write.CreateInMemoryFontFileLoader()?;
            write.RegisterFontFileLoader(&loader)?;
            let bytes = crate::theme::INTER;
            // Without an owner of the bytes DirectWrite would copy them. They stay
            // for as long as the program, so any object will do.
            let file = loader.CreateInMemoryFontFileReference(
                &write,
                bytes.as_ptr().cast(),
                bytes.len() as u32,
                &factory,
            )?;
            let builder: IDWriteFontSetBuilder1 = write.CreateFontSetBuilder()?;
            builder.AddFontFile(&file)?;
            let inter = write.CreateFontCollectionFromFontSet(&builder.CreateFontSet()?)?;
            Ok(Self {
                factory,
                device: device().ok(),
                stage: None,
                need: (0, 0),
                page: None,
                round,
                write,
                inter,
                loader,
                formats: HashMap::new(),
                icons: HashMap::new(),
                layouts: HashMap::new(),
                older: HashMap::new(),
                shared: Cell::new(None),
                inner: Cell::new(None),
                shift: Cell::new((0, 0)),
                strip: None,
                open: None,
            })
        }
    }

    /// Draws a shape and a word of every weight, which loads the rest.
    fn rehearse(&mut self) -> Result<()> {
        let place = Surface::new(64, 32).ok_or_else(|| Error::from(E_OUTOFMEMORY))?;
        let whole = RECT {
            right: 64,
            bottom: 32,
            ..Default::default()
        };
        let text: Vec<u16> = "Aa Яя 0".encode_utf16().collect();
        for weight in [400, 500, 600] {
            let style = Style {
                family: Family::Inter,
                height: 13,
                weight,
            };
            let layout = self.layout(&text, style, (32.0, 32.0), DT_END_ELLIPSIS)?;
            self.paint(place.destination(), whole, |target, brush| unsafe {
                let shape = D2D1_ROUNDED_RECT {
                    rect: area(whole, (0, 0)),
                    radiusX: 8.0,
                    radiusY: 8.0,
                };
                target.FillRoundedRectangle(&shape, brush);
                target.DrawRoundedRectangle(&shape, brush, 1.0, None);
                target.DrawTextLayout(
                    Vector2::default(),
                    &layout,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
                Ok(())
            })?;
        }
        Ok(())
    }

    fn share(&mut self, dc: HDC, area: RECT) -> Result<()> {
        self.finish()?;
        let own = self.page.as_ref().filter(|page| page.dc() == dc);
        let own = own.and_then(|_| reach(dc));
        self.shared.set(Some(Shared {
            dc,
            area,
            own,
            down: 0,
            row: false,
        }));
        Ok(())
    }

    fn finish(&mut self) -> Result<()> {
        let done = self.pause();
        self.shared.set(None);
        self.inner.set(None);
        self.shift.set((0, 0));
        done
    }

    fn pause(&mut self) -> Result<()> {
        let Some(stage) = self.open.take() else {
            return Ok(());
        };
        if let Some(strip) = self.strip.as_mut().filter(|strip| !strip.parts.is_empty()) {
            (strip.fresh, strip.seen) = (true, true);
            return stage.end(strip.dc, &std::mem::take(&mut strip.parts));
        }
        match self.shared.get() {
            Some(shared) if shared.own.is_some() => stage.end(shared.dc, &[]),
            Some(shared) => stage.end(shared.dc, &[(self.placed(shared.area), 0)]),
            None => stage.end(HDC::default(), &[]),
        }
    }

    /// Finds a place for the current row below the others.
    fn line_up(&mut self, shared: Shared) -> Result<Shared> {
        let r = shared.area;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let end = |strip: &Strip| {
            let last = strip.parts.last();
            last.map_or(0, |(r, down)| down + r.bottom - r.top)
        };
        let down = self.strip.as_ref().map_or(0, end);
        let fits = |stage: &Rc<Stage>| stage.fits((w, down + h));
        let down = if self.open.as_ref().is_some_and(fits) {
            down
        } else {
            let seen = self.strip.as_ref().is_some_and(|strip| strip.seen);
            self.pause()?;
            if let Some(strip) = &mut self.strip {
                strip.seen = seen;
            }
            0
        };
        if let Some(strip) = &mut self.strip {
            strip.parts.push((r, down));
            strip.fresh = false;
        }
        let shared = Shared { down, ..shared };
        self.shared.set(Some(shared));
        Ok(shared)
    }

    /// GDI adds the shift itself.
    fn placed(&self, area: RECT) -> RECT {
        let (x, y) = self.shift.get();
        moved(area, (-x, -y))
    }

    fn begin(&mut self, shared: Shared) -> Result<Rc<Stage>> {
        let r = shared.area;
        let high = if shared.row { STRIP } else { 0 };
        let size = (r.right - r.left, high.max(r.bottom - r.top));
        let own = self.page.clone().filter(|_| shared.own.is_some());
        if own.is_none() {
            self.need = (self.need.0.max(size.0), self.need.1.max(size.1));
        }
        let stage = match own.or(self.stage.clone().filter(|stage| stage.fits(size))) {
            Some(stage) => stage,
            None => {
                let (w, h) = self.stage.take().map_or((0, 0), |stage| stage.size);
                let size = (roomy(size.0.max(w)), roomy(size.1.max(h)));
                let small = self.device.as_ref();
                let small = small.and_then(|d| Stage::small(d, size).ok());
                let stage = small.map_or_else(|| Stage::new(size), Ok);
                let stage = Rc::new(stage?);
                self.stage.insert(stage).clone()
            }
        };
        // A new row covers all that was there.
        let seen = || self.strip.as_ref().is_some_and(|strip| strip.seen);
        let known = shared.own.is_none() && (!shared.row || seen());
        let place = known.then(|| (self.placed(r), shared.down));
        stage.begin(stage.canvas(&self.factory)?, shared.dc, place)?;
        Ok(stage)
    }

    /// Draw inside `bounds`. Coordinates given to Direct2D start at its corner.
    fn paint(
        &mut self,
        dc: HDC,
        bounds: RECT,
        draw: impl FnOnce(&ID2D1RenderTarget, &ID2D1SolidColorBrush) -> Result<()>,
    ) -> Result<()> {
        let alone = self.shared.get().is_none_or(|shared| shared.dc != dc);
        if alone {
            self.share(dc, bounds)?;
        }
        let drawn = self.shape(bounds, draw);
        if alone {
            self.finish()?;
        }
        drawn
    }

    fn shape(
        &mut self,
        bounds: RECT,
        draw: impl FnOnce(&ID2D1RenderTarget, &ID2D1SolidColorBrush) -> Result<()>,
    ) -> Result<()> {
        let Some(mut shared) = self.shared.get() else {
            return Err(E_FAIL.into());
        };
        if shared.row && self.strip.as_ref().is_some_and(|strip| strip.fresh) {
            shared = self.line_up(shared)?;
        }
        let stage = match self.open.clone() {
            Some(stage) => stage,
            None => self.begin(shared)?,
        };
        self.open = Some(stage.clone());
        let bounds = moved(bounds, self.shift.get());
        let whole = shared.area;
        let corner = (whole.left, whole.top - shared.down);
        let (origin, reach) = shared.own.unwrap_or((corner, whole));
        // The picture is larger than the part that is taken from it.
        let mut shown = bounds;
        for limit in [Some(whole), Some(reach), self.inner.get()]
            .into_iter()
            .flatten()
        {
            shown = RECT {
                left: shown.left.max(limit.left),
                top: shown.top.max(limit.top),
                right: shown.right.min(limit.right),
                bottom: shown.bottom.min(limit.bottom),
            };
        }
        if empty(&shown) {
            return Ok(());
        }
        unsafe {
            let Canvas { target, brush } = stage.canvas(&self.factory)?;
            target.SetTransform(&Matrix3x2::identity());
            let clip = area(shown, origin);
            target.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
            let (x, y) = (bounds.left - origin.0, bounds.top - origin.1);
            place(target, 1.0, x as f32, y as f32);
            let drawn = draw(target, brush);
            target.PopAxisAlignedClip();
            drawn
        }
    }

    fn format(&mut self, style: Style) -> Result<(IDWriteTextFormat, IDWriteInlineObject)> {
        if let Some(format) = self.formats.get(&style) {
            return Ok(format.clone());
        }
        let (name, collection) = match style.family {
            Family::Inter => (w!("Inter"), Some(self.inter.cast()?)),
            Family::System => (w!("Segoe UI"), None::<IDWriteFontCollection>),
            Family::Mono => (w!("Consolas"), None),
            Family::Symbol => (w!("Segoe Fluent Icons"), None),
        };
        let format = unsafe {
            self.write.CreateTextFormat(
                name,
                collection.as_ref(),
                DWRITE_FONT_WEIGHT(style.weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                style.height as f32,
                w!("en-us"),
            )?
        };
        let sign = unsafe { self.write.CreateEllipsisTrimmingSign(&format)? };
        self.formats.insert(style, (format.clone(), sign.clone()));
        Ok((format, sign))
    }

    fn layout(
        &mut self,
        text: &[u16],
        style: Style,
        size: (f32, f32),
        align: DRAW_TEXT_FORMAT,
    ) -> Result<IDWriteTextLayout> {
        let (format, sign) = self.format(style)?;
        unsafe {
            let layout =
                self.write
                    .CreateTextLayout(text, &format, size.0.max(0.0), size.1.max(0.0))?;
            if style.family == Family::Inter {
                layout.cast::<IDWriteTextLayout1>()?.SetCharacterSpacing(
                    0.0,
                    spacing(style),
                    0.0,
                    DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: text.len() as u32,
                    },
                )?;
            }
            if style.family == Family::Inter && crossed(text) {
                // Inter would turn the letter into the sign of a product.
                let plain = self.write.CreateTypography()?;
                plain.AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_CONTEXTUAL_ALTERNATES,
                    parameter: 0,
                })?;
                let whole = DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: text.len() as u32,
                };
                layout.SetTypography(&plain, whole)?;
            }
            layout.SetTextAlignment(if align.contains(DT_CENTER) {
                DWRITE_TEXT_ALIGNMENT_CENTER
            } else if align.contains(DT_RIGHT) {
                DWRITE_TEXT_ALIGNMENT_TRAILING
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            })?;
            if align.contains(DT_VCENTER) {
                layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            }
            if !align.contains(DT_WORDBREAK) {
                layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            }
            let path = align.contains(DT_PATH_ELLIPSIS);
            if path || align.contains(DT_END_ELLIPSIS) {
                // A shortened path keeps its last component.
                layout.SetTrimming(
                    &DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: if path { u32::from('\\') } else { 0 },
                        delimiterCount: u32::from(path),
                    },
                    &sign,
                )?;
            }
            // Three dots right after the dot of an ending would look like four.
            if !path
                && !align.contains(DT_WORDBREAK)
                && align.contains(DT_END_ELLIPSIS)
                && let Some(shown) = shown(&layout, text.len())?
            {
                let ends = |c: &u16| matches!(char::from_u32((*c).into()), Some('.' | ' '));
                let kept = text[..shown].iter().rposition(|c| !ends(c)).map(|n| n + 1);
                if let Some(kept) = kept.filter(|kept| *kept < shown) {
                    let mut text = text[..kept].to_vec();
                    text.push(0x2026);
                    return self.layout(&text, style, size, align & !DT_END_ELLIPSIS);
                }
            }
            Ok(layout)
        }
    }

    /// Making a layout takes longer than drawing it, and most texts of a page
    /// come back with its next drawing.
    fn known(
        &mut self,
        text: Vec<u16>,
        style: Style,
        size: (f32, f32),
        align: DRAW_TEXT_FORMAT,
    ) -> Result<IDWriteTextLayout> {
        let words = Words {
            text,
            style,
            size: [size.0.to_bits(), size.1.to_bits()],
            spacing: spacing(style).to_bits(),
            align: align.0,
        };
        if let Some(layout) = self.layouts.get(&words) {
            return Ok(layout.clone());
        }
        let layout = match self.older.remove(&words) {
            Some(layout) => layout,
            None => self.layout(&words.text, style, size, align)?,
        };
        if self.layouts.len() >= LAYOUTS {
            self.older = std::mem::take(&mut self.layouts);
        }
        self.layouts.insert(words, layout.clone());
        Ok(layout)
    }

    fn geometry(&mut self, mark: char) -> Option<ID2D1PathGeometry> {
        if let Some(found) = self.icons.get(&mark) {
            return found.clone();
        }
        let built = icons::path(mark).and_then(|data| self.trace(data).ok());
        self.icons.insert(mark, built.clone());
        built
    }

    fn trace(&self, data: &str) -> Result<ID2D1PathGeometry> {
        unsafe {
            let geometry = self.factory.CreatePathGeometry()?;
            let sink = geometry.Open()?;
            icons::trace(data, &sink);
            sink.Close()?;
            Ok(geometry)
        }
    }

    /// Smooth lines through the points, or the areas from them to the floor.
    fn curve(&self, runs: &[Vec<(f32, f32)>], floor: Option<f32>) -> Result<ID2D1PathGeometry> {
        let point = |x, y| Vector2 { X: x, Y: y };
        unsafe {
            let geometry = self.factory.CreatePathGeometry()?;
            let sink = geometry.Open()?;
            for run in runs {
                let slopes = slopes(run);
                sink.BeginFigure(point(run[0].0, run[0].1), D2D1_FIGURE_BEGIN_FILLED);
                for (ends, slopes) in run.windows(2).zip(slopes.windows(2)) {
                    let [(x0, y0), (x1, y1)] = [ends[0], ends[1]];
                    let third = (x1 - x0) / 3.0;
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: point(x0 + third, y0 + third * slopes[0]),
                        point2: point(x1 - third, y1 - third * slopes[1]),
                        point3: point(x1, y1),
                    });
                }
                if let Some(floor) = floor {
                    sink.AddLine(point(run[run.len() - 1].0, floor));
                    sink.AddLine(point(run[0].0, floor));
                }
                sink.EndFigure(match floor {
                    Some(_) => D2D1_FIGURE_END_CLOSED,
                    None => D2D1_FIGURE_END_OPEN,
                });
            }
            sink.Close()?;
            Ok(geometry)
        }
    }
}

/// Move and scale what follows, on top of the place in a shared drawing.
fn place(target: &ID2D1RenderTarget, scale: f32, x: f32, y: f32) {
    let mut whole = Matrix3x2::identity();
    let own = Matrix3x2 {
        M11: scale,
        M12: 0.0,
        M21: 0.0,
        M22: scale,
        M31: x,
        M32: y,
    };
    unsafe {
        target.GetTransform(&mut whole);
        target.SetTransform(&(own * whole));
    }
}

fn empty(r: &RECT) -> bool {
    r.right <= r.left || r.bottom <= r.top
}

/// One filled shape. Diameter zero is a plain rectangle.
pub fn rounded(dc: HDC, r: RECT, diameter: i32, fill: COLORREF) {
    framed(dc, r, diameter, fill, fill);
}

/// A filled shape with a one-pixel border drawn inside its edge.
pub fn framed(dc: HDC, r: RECT, diameter: i32, fill: COLORREF, border: COLORREF) {
    let hidden = |c: COLORREF| c.0 >> 24 == 255;
    if empty(&r) || hidden(fill) && hidden(border) {
        return;
    }
    // GDI fills a plain rectangle faster, but not inside a shared drawing.
    let shared = || with(|e| Ok(e.shared.get().is_some())) == Some(true);
    let clear = (fill.0 | border.0) >> 24 != 0;
    let drawn = (diameter > 0 || clear || fill == border && shared())
        && with(|e| {
            e.paint(dc, r, |target, brush| unsafe {
                let radius = (diameter as f32 / 2.0)
                    .min((r.right - r.left) as f32 / 2.0)
                    .min((r.bottom - r.top) as f32 / 2.0);
                let shape = |inset: f32| {
                    let mut rect = area(r, (r.left, r.top));
                    rect.left += inset;
                    rect.top += inset;
                    rect.right -= inset;
                    rect.bottom -= inset;
                    D2D1_ROUNDED_RECT {
                        rect,
                        radiusX: (radius - inset).max(0.0),
                        radiusY: (radius - inset).max(0.0),
                    }
                };
                if !hidden(fill) {
                    brush.SetColor(&color(fill));
                    target.FillRoundedRectangle(&shape(0.0), brush);
                }
                if border != fill && !hidden(border) {
                    brush.SetColor(&color(border));
                    target.DrawRoundedRectangle(&shape(0.5), brush, 1.0, None);
                }
                Ok(())
            })
        })
        .is_some();
    if !drawn {
        let (fill, border) = (opaque(dc, &r, fill), opaque(dc, &r, border));
        unsafe {
            let saved = SaveDC(dc);
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SelectObject(dc, GetStockObject(DC_PEN));
            SetDCBrushColor(dc, fill);
            SetDCPenColor(dc, border);
            if diameter == 0 && border == fill {
                FillRect(dc, &r, HBRUSH(GetStockObject(DC_BRUSH).0));
            } else {
                let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, diameter, diameter);
            }
            let _ = RestoreDC(dc, saved);
        }
    }
}

thread_local! {
    static PIXEL: RefCell<Option<Surface>> = const { RefCell::new(None) };
}

/// A plain rectangle that what lies below it shines through. Direct2D would copy
/// the ground out and back for every thin line that stands alone.
pub fn veil(dc: HDC, r: RECT, value: COLORREF) {
    if empty(&r) {
        return;
    }
    PIXEL.with_borrow_mut(|pixel| {
        if pixel.is_none() {
            *pixel = Surface::new(1, 1);
        }
        let Some(pixel) = pixel else { return };
        let [_, b, g, red] = value.0.to_be_bytes();
        pixel.pixels_mut()[0] = u32::from_be_bytes([255, red, g, b]);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255 - (value.0 >> 24) as u8,
            ..Default::default()
        };
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        unsafe {
            let from = pixel.destination();
            let _ = AlphaBlend(dc, r.left, r.top, w, h, from, 0, 0, 1, 1, blend);
        }
    });
}

/// An unfilled ring that keeps the artwork below it visible.
pub fn ring(dc: HDC, r: RECT, diameter: i32, width: i32, border: COLORREF) {
    if empty(&r) {
        return;
    }
    with(|e| {
        e.paint(dc, r, |target, brush| unsafe {
            let half = width as f32 / 2.0;
            let mut rect = area(r, (r.left, r.top));
            rect.left += half;
            rect.top += half;
            rect.right -= half;
            rect.bottom -= half;
            let radius = (diameter as f32 / 2.0 - half).max(0.0);
            brush.SetColor(&color(border));
            target.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect,
                    radiusX: radius,
                    radiusY: radius,
                },
                brush,
                width as f32,
                None,
            );
            Ok(())
        })
    });
}

/// The number of units in front of the sign when a line is cut.
fn shown(layout: &IDWriteTextLayout, length: usize) -> Result<Option<usize>> {
    let (mut line, mut count) = ([DWRITE_LINE_METRICS::default()], 0);
    unsafe { layout.GetLineMetrics(Some(&mut line), &mut count)? };
    if !line[0].isTrimmed.as_bool() {
        return Ok(None);
    }
    let mut parts = [DWRITE_HIT_TEST_METRICS::default(); 16];
    // A line that changes its direction many times has more parts. It stays as it is.
    let range = (0, length as u32);
    let told = unsafe {
        layout.HitTestTextRange(range.0, range.1, 0.0, 0.0, Some(&mut parts), &mut count)
    };
    let cut = parts[..if told.is_ok() { count as usize } else { 0 }]
        .iter()
        .find(|p| p.isTrimmed.as_bool());
    Ok(cut.map(|p| p.textPosition as usize))
}

/// Same contract as DrawTextW with DT_NOPREFIX. Symbol fonts draw the outline
/// icon of the design when there is one for the requested glyph.
pub fn text(dc: HDC, r: RECT, text: &str, font: HFONT, ink: COLORREF, align: DRAW_TEXT_FORMAT) {
    if text.is_empty() || empty(&r) {
        return;
    }
    let chars: Vec<_> = text.encode_utf16().collect();
    let drawn = style(font).is_some_and(|style| {
        if style.family == Family::Symbol
            && let Some(mark) = text.chars().next()
            && icon(dc, r, mark, style.height, ink, align)
        {
            return true;
        }
        with(|e| {
            let size = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
            let layout = e.known(chars.clone(), style, size, align)?;
            e.paint(dc, r, |target, brush| unsafe {
                brush.SetColor(&color(ink));
                target.DrawTextLayout(
                    Vector2 { X: 0.0, Y: 0.0 },
                    &layout,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
                Ok(())
            })
        })
        .is_some()
    });
    if !drawn {
        settle(dc);
        unsafe {
            let saved = SaveDC(dc);
            SelectObject(dc, font.into());
            SetTextColor(dc, opaque(dc, &r, ink));
            SetBkMode(dc, TRANSPARENT);
            let (mut chars, mut r) = (chars, r);
            DrawTextW(dc, &mut chars, &mut r, align | DT_NOPREFIX);
            let _ = RestoreDC(dc, saved);
        }
    }
}

/// Draw premultiplied pixels inside a rounded shape. `cover` fills the shape
/// and crops, otherwise the whole image stays visible.
pub fn picture(
    dc: HDC,
    r: RECT,
    diameter: i32,
    image: &crate::surface::Surface,
    cover: bool,
) -> bool {
    if empty(&r) {
        return false;
    }
    let (pixels, w, h) = image.pixels();
    with(|e| {
        e.paint(dc, r, |target, _| unsafe {
            let bitmap = target.CreateBitmap(
                D2D_SIZE_U {
                    width: w,
                    height: h,
                },
                Some(pixels.as_ptr().cast()),
                w * 4,
                &D2D1_BITMAP_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                },
            )?;
            let brush = target.CreateBitmapBrush(&bitmap, None, None)?;
            let (rw, rh) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
            let (sx, sy) = (rw / w as f32, rh / h as f32);
            let scale = if cover { sx.max(sy) } else { sx.min(sy) };
            let (pw, ph) = ((w as f32 * scale).round(), (h as f32 * scale).round());
            let (x, y) = (((rw - pw) / 2.0).floor(), ((rh - ph) / 2.0).floor());
            brush.SetTransform(&Matrix3x2 {
                M11: pw / w as f32,
                M12: 0.0,
                M21: 0.0,
                M22: ph / h as f32,
                M31: x,
                M32: y,
            });
            target.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + pw,
                    bottom: y + ph,
                },
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
            let radius = diameter as f32 / 2.0;
            target.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: area(r, (r.left, r.top)),
                    radiusX: radius,
                    radiusY: radius,
                },
                &brush,
            );
            target.PopAxisAlignedClip();
            Ok(())
        })
    })
    .is_some()
}

impl Engine {
    fn wrapped(
        &mut self,
        text: &str,
        font: HFONT,
        width: i32,
        line: i32,
    ) -> Result<IDWriteTextLayout> {
        let style = style(font).ok_or_else(|| windows::core::Error::from(E_FAIL))?;
        let chars: Vec<_> = text.encode_utf16().collect();
        let layout = self.layout(&chars, style, (width as f32, 0.0), DT_WORDBREAK)?;
        // The usual baseline for a fixed line height.
        let base = line as f32 * 0.72;
        unsafe { layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line as f32, base)? };
        Ok(layout)
    }
}

/// Height of wrapped text, or None when only GDI could draw it.
pub fn paragraph_height(font: HFONT, text: &str, width: i32, line: i32) -> Option<i32> {
    with(|e| unsafe {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        e.wrapped(text, font, width, line)?
            .GetMetrics(&mut metrics)?;
        Ok(metrics.height.ceil() as i32)
    })
}

/// Wrapped text, scrolled up by `offset` inside `r`.
pub fn paragraph(dc: HDC, r: RECT, text: &str, font: HFONT, ink: COLORREF, line: i32, offset: i32) {
    if empty(&r) {
        return;
    }
    with(|e| {
        let layout = e.wrapped(text, font, r.right - r.left, line)?;
        e.paint(dc, r, |target, brush| unsafe {
            brush.SetColor(&color(ink));
            let origin = Vector2 {
                X: 0.0,
                Y: -offset as f32,
            };
            target.DrawTextLayout(origin, &layout, brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            Ok(())
        })
    });
}

/// How many values fill the whole width of `trend`.
pub const TREND: usize = 40;

/// A small line of values from 0 to 1 with a faint area below it. It grows from
/// the right, so every new value moves the others by the same step.
pub fn trend(dc: HDC, r: RECT, values: &[f32], ink: COLORREF, base: COLORREF) {
    let first = TREND.saturating_sub(values.len());
    let place = |n: usize| (first + n) as f32 / (TREND - 1) as f32;
    let run = values.iter().enumerate().map(|(n, v)| (place(n), *v));
    curves(dc, r, &[run.collect()], ink, base);
}

/// How steep a smooth line is at each of its points. It stays between the
/// heights of its neighbours (Steffen, 1990), so it never shows a peak that
/// nobody has measured.
fn slopes(run: &[(f32, f32)]) -> Vec<f32> {
    let steps = run.windows(2).map(|p| (p[1].0 - p[0].0, p[1].1 - p[0].1));
    // Two points of one moment have no slope between them.
    let steps: Vec<_> = steps
        .map(|(x, y)| (x, if x > 1e-6 { y / x } else { 0.0 }))
        .collect();
    let Some((first, last)) = steps.first().zip(steps.last()) else {
        return vec![0.0; run.len()];
    };
    let inner = steps.windows(2).map(|step| {
        let [(h0, s0), (h1, s1)] = [step[0], step[1]];
        if s0 * s1 <= 0.0 {
            return 0.0;
        }
        let mean = (s0 * h1 + s1 * h0) / (h0 + h1);
        s0.signum() * (2.0 * s0.abs().min(s1.abs())).min(mean.abs())
    });
    [first.1].into_iter().chain(inner).chain([last.1]).collect()
}

/// The height of that line at a place of its axis.
pub fn height(run: &[(f32, f32)], at: f32) -> Option<f32> {
    let next = run.partition_point(|p| p.0 < at);
    let next = next.min(run.len().checked_sub(1)?);
    let last = next.saturating_sub(1);
    let ((x0, y0), (x1, y1)) = (run[last], run[next]);
    let wide = x1 - x0;
    if wide <= 1e-6 {
        return Some(y1);
    }
    let slopes = slopes(run);
    let t = ((at - x0) / wide).clamp(0.0, 1.0);
    let rest = 1.0 - t;
    let from = y0 * (1.0 + 2.0 * t) + wide * slopes[last] * t;
    let to = y1 * (3.0 - 2.0 * t) - wide * slopes[next] * rest;
    Some(from * rest * rest + to * t * t)
}

/// Unbroken runs of points from (0, 0) at the lower left to (1, 1).
pub fn curves(dc: HDC, r: RECT, runs: &[Vec<(f32, f32)>], ink: COLORREF, base: COLORREF) {
    let fill = [blend(base, ink, 52), blend(base, ink, 4)];
    let size = [r.right - r.left, r.bottom - r.top];
    trace(dc, r, (0, size), runs, (ink, 1.4), fill);
}

/// The same for a chart. The lines of its scale stay visible under the fill. The
/// time axis begins at so many pixels of `r` and has that length.
pub fn plot(
    dc: HDC,
    r: RECT,
    (start, length): (i32, i32),
    runs: &[Vec<(f32, f32)>],
    ink: COLORREF,
    width: f32,
) {
    let veil = |share: u32| COLORREF(ink.0 & 0xffffff | (255 - share) << 24);
    // The scale ends with the last line and the last column of pixels.
    let size = [length - 1, r.bottom - r.top - 1];
    let fill = [veil(83), veil(4)];
    trace(dc, r, (start, size), runs, (ink, width), fill);
}

/// The fill fades from the highest point down to the lower edge.
fn trace(
    dc: HDC,
    r: RECT,
    (start, size): (i32, [i32; 2]),
    runs: &[Vec<(f32, f32)>],
    (ink, width): (COLORREF, f32),
    fill: [COLORREF; 2],
) {
    if empty(&r) {
        return;
    }
    let [w, h] = size.map(|v| v as f32);
    // What is older than the axis leaves `r` in its own direction.
    let place = |&(x, y): &(f32, f32)| {
        let x = start as f32 + w * x.clamp(-1.0, 1.0);
        (x, h * (1.0 - y.clamp(0.0, 1.0)))
    };
    let runs = runs.iter().filter(|run| run.len() > 1);
    let runs: Vec<Vec<_>> = runs.map(|run| run.iter().map(place).collect()).collect();
    let Some(top) = runs.iter().flatten().map(|p| p.1).reduce(f32::min) else {
        return;
    };
    with(|e| {
        let (line, area) = (e.curve(&runs, None)?, e.curve(&runs, Some(h))?);
        let round = e.round.clone();
        e.paint(dc, r, |target, brush| unsafe {
            let stop = |position, value| D2D1_GRADIENT_STOP {
                position,
                color: color(value),
            };
            let stops = target.CreateGradientStopCollection(
                &[stop(0.0, fill[0]), stop(1.0, fill[1])],
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            let down = |y| Vector2 { X: 0.0, Y: y };
            let ends = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: down(top),
                endPoint: down(h),
            };
            let shade = target.CreateLinearGradientBrush(&ends, None, &stops)?;
            target.FillGeometry(&area, &shade, None);
            brush.SetColor(&color(ink));
            target.DrawGeometry(&line, brush, width, &round);
            Ok(())
        })
    });
}

/// `share` is the part of `top` out of 255.
pub fn blend(base: COLORREF, top: COLORREF, share: u32) -> COLORREF {
    let mix = |shift: u32| {
        let part = |c: COLORREF| (c.0 >> shift) & 255;
        ((part(base) * (255 - share) + part(top) * share + 127) / 255) << shift
    };
    COLORREF(mix(0) | mix(8) | mix(16))
}

/// A path on the grid of an icon, where its gradient starts and ends, and the
/// two colours there with their opacity.
type Layer<'a> = (&'a str, [f32; 4], [u32; 2]);

const FOLDER_BACK: &str = "M3.1 3.6h5.8a2 2 0 0 1 1.4 .6l1.5 1.5h9.1a2 2 0 0 1 2 2v10.7a2 2 0 0 1-2 2H3.1a2 2 0 0 1-2-2V5.6a2 2 0 0 1 2-2z";

/// The colours of the back and of the front.
fn folder_shades(active: bool) -> [[u32; 2]; 2] {
    if active {
        [[0xffb44dff, 0xeb6f1aff], [0xffe997ff, 0xffae38ff]]
    } else {
        [[0x979797ff, 0x696969ff], [0xcacacaff, 0x979797ff]]
    }
}

/// The folder of the design, on the 24-unit icon grid. Inactive tabs use grey.
pub fn folder(dc: HDC, r: RECT, active: bool) {
    const PAPER: &str = "M4 7.6h16a1.2 1.2 0 0 1 1.2 1.2v8.7H2.8V8.8A1.2 1.2 0 0 1 4 7.6z";
    const FRONT: &str = "M2.9 8.4h18.2a1.8 1.8 0 0 1 1.8 1.8v8.4a2 2 0 0 1-2 2H3.1a2 2 0 0 1-2-2v-8.4a1.8 1.8 0 0 1 1.8-1.8z";
    let [back, front] = folder_shades(active);
    layers(
        dc,
        r,
        24.0,
        &[
            (FOLDER_BACK, [0.0, 3.6, 0.0, 20.4], back),
            (PAPER, [0.0, 7.6, 0.0, 17.5], [0xfffaeeff; 2]),
            (FRONT, [0.0, 8.4, 0.0, 20.6], front),
        ],
    );
}

/// The same with a picture in it instead of the paper. The front is lower, so
/// that most of the picture is seen. It comes out of the folder with its share.
pub fn filled_folder(dc: HDC, r: RECT, active: bool, cover: &crate::surface::Surface, share: f32) {
    // Under a picture with clear parts. It must not look out behind the others.
    const SHEET: &str = "M5 2.5h14a1 1 0 0 1 1 1v10H4v-10a1 1 0 0 1 1-1z";
    const FRONT: &str = "M2.9 11.6h18.2a1.8 1.8 0 0 1 1.8 1.8v5.2a2 2 0 0 1-2 2H3.1a2 2 0 0 1-2-2v-5.2a1.8 1.8 0 0 1 1.8-1.8z";
    let [back, front] = folder_shades(active);
    let sheet = (SHEET, [0.0, 2.5, 0.0, 13.5], [0xfffaeeff; 2]);
    layers(dc, r, 24.0, &[(FOLDER_BACK, [0.0, 3.6, 0.0, 20.4], back)]);
    let at = |v: i32| (r.right - r.left) * v / 240;
    let hidden = ((1.0 - share) * at(64) as f32).round() as i32;
    let lower = RECT {
        top: r.top + hidden,
        bottom: r.bottom + hidden,
        ..r
    };
    layers(dc, lower, 24.0, &[sheet]);
    let place = RECT {
        left: r.left + at(37),
        top: r.top + at(22) + hidden,
        right: r.left + at(203),
        bottom: r.top + at(133) + hidden,
    };
    picture(dc, place, at(20), cover, true);
    layers(dc, r, 24.0, &[(FRONT, [0.0, 11.6, 0.0, 20.6], front)]);
}

/// The same with a sign on its front, as the folder for music has one. A usual
/// folder is told by its own mark or by none.
pub fn signed_folder(dc: HDC, r: RECT, active: bool, glyph: &str, font: HFONT) {
    folder(dc, r, active);
    if matches!(glyph, "" | "\u{e8b7}") {
        return;
    }
    let side = r.right - r.left;
    // The front goes from 8.4 to 20.6 on the grid of 24.
    let front = RECT {
        top: r.top + side * 84 / 240,
        bottom: r.top + side * 206 / 240,
        ..r
    };
    let ink = crate::theme::rgb(if active { 0xa35a05 } else { 0x4c4c4c });
    mark(dc, front, glyph, (font, side * 10 / 24 + 1), ink, DT_CENTER);
}

/// The circle behind the first letter of a user, in the accent.
pub fn portrait(dc: HDC, r: RECT) {
    const CIRCLE: &str = "M12 0a12 12 0 0 1 0 24a12 12 0 0 1 0-24z";
    layers(dc, r, 24.0, &[(CIRCLE, [0.0, 0.0, 0.0, 24.0], face())]);
}

/// A light accent is dimmed, or the light letter would be lost on it.
fn face() -> [u32; 2] {
    const USUAL: [u32; 2] = [0xa498ee, 0x53468e];
    let parts = |color: u32| [16, 8, 0].map(|shift| color >> shift & 255);
    let light = |pair: [u32; 2]| -> u32 {
        let one = |[r, g, b]: [u32; 3]| 213 * r + 715 * g + 72 * b;
        pair.map(|color| one(parts(color))).iter().sum()
    };
    let shades = USUAL.map(crate::theme::accented);
    let (limit, now) = (light(USUAL), light(shades).max(light(USUAL)));
    shades.map(|color| {
        let all = parts(color).map(|v| v * limit / now);
        all.iter().fold(0, |all, v| all << 8 | v) << 8 | 255
    })
}

/// The own icon of Files or of Task Manager. Returns whether it is drawn.
pub fn brand(dc: HDC, r: RECT, files: bool) -> bool {
    const TILE: &str = "M19.5 0h39a19.5 19.5 0 0 1 19.5 19.5v39a19.5 19.5 0 0 1-19.5 19.5h-39A19.5 19.5 0 0 1 0 58.5v-39A19.5 19.5 0 0 1 19.5 0z";
    const RIM: &str = "M19.5 0h39a19.5 19.5 0 0 1 19.5 19.5v39a19.5 19.5 0 0 1-19.5 19.5h-39A19.5 19.5 0 0 1 0 58.5v-39A19.5 19.5 0 0 1 19.5 0z M19.5 1.6A17.9 17.9 0 0 0 1.6 19.5v39a17.9 17.9 0 0 0 17.9 17.9h39a17.9 17.9 0 0 0 17.9-17.9v-39A17.9 17.9 0 0 0 58.5 1.6z";
    const BAND: &str =
        "M0 25h28c4 0 5.5-.8 8-3l7-6.2c2-1.6 4-2.1 7-2.1h27.1A19.5 19.5 0 0 1 78 19.5V34H0z";
    const PAPER: &str = "M6 36v-8a5 5 0 0 1 5-5h41v13z";
    const FRONT: &str = "M0 31.5h33c4 0 5.500-.8 8-3l6-4.9c2-1.6 4-2.1 7-2.1h24v37a19.5 19.5 0 0 1-19.5 19.5h-39A19.5 19.5 0 0 1 0 58.5z";
    const HANDLE: &str = "M27 52h24a2.2 2.2 0 0 1 0 4.5H27a2.2 2.2 0 0 1 0-4.5z";
    const LOW: &str = "M11.9 34.8a3.85 3.85 0 0 1 7.7 0v24.6a3.85 3.85 0 0 1-7.7 0zM23.5 21.8a3.85 3.85 0 0 1 7.7 0v37.6a3.85 3.85 0 0 1-7.7 0zM35.1 42.8a3.85 3.85 0 0 1 7.7 0v16.6a3.85 3.85 0 0 1-7.7 0z";
    const HIGH: &str = "M46.7 28.8a3.85 3.85 0 0 1 7.7 0v30.6a3.85 3.85 0 0 1-7.7 0zM58.3 15.8a3.85 3.85 0 0 1 7.7 0v43.6a3.85 3.85 0 0 1-7.7 0z";
    const DOWN: [f32; 4] = [0.0, 0.0, 0.0, 78.0];
    let rim = (RIM, DOWN, [0xffffff33; 2]);
    if files {
        let tile = (TILE, [0.0, 0.0, 62.7, 88.7], [0xffcf5dff, 0xea8210ff]);
        let band = (BAND, [0.0, 0.0, 78.0, 0.0], [0xfdecabff, 0xfad282ff]);
        let paper = (PAPER, [6.0, 23.0, 52.0, 36.0], [0xfffdf5ff, 0xfff2d8ff]);
        let front = (FRONT, [0.0, 31.0, 36.4, 100.0], [0xffe487ff, 0xffaf2aff]);
        let handle = (HANDLE, DOWN, [0xcf7922ff; 2]);
        layers(dc, r, 78.0, &[tile, band, paper, front, handle, rim])
    } else {
        let tile = (TILE, [0.0, 0.0, 32.0, 93.7], [0xa08cffff, 0x5a33caff]);
        let (low, high) = ((LOW, DOWN, [0xd9d0ffff; 2]), (HIGH, DOWN, [0xffffffff; 2]));
        layers(dc, r, 78.0, &[tile, low, high, rim])
    }
}

/// The four panes of Start in the middle of its button, 44 units wide.
pub fn start(dc: HDC, r: RECT) -> bool {
    const PANES: [(f32, f32, [u32; 2]); 4] = [
        (10.5, 10.5, [0xf1edffff, 0xbcadffff]),
        (23.242, 10.5, [0xfefeffff, 0xeee9ffff]),
        (10.5, 23.242, [0xb6dfffff, 0x8f86ffff]),
        (23.242, 23.242, [0xd6c4ffff, 0x9f8bffff]),
    ];
    let paths = PANES.map(|(x, y, _)| {
        format!(
            "M{} {y}h5.819a2.231 2.231 0 0 1 2.231 2.231v5.819a2.231 2.231 0 0 1-2.231 2.231h-5.819a2.231 2.231 0 0 1-2.231-2.231v-5.819a2.231 2.231 0 0 1 2.231-2.231z",
            x + 2.231
        )
    });
    let part = |n: usize| {
        let (x, y, pair) = PANES[n];
        (paths[n].as_str(), [x, y, x + 8.4, y + 11.6], pair)
    };
    layers(dc, r, 44.0, &[part(0), part(1), part(2), part(3)])
}

/// The ground of a group of programs in Start, without its outline.
pub fn shell(dc: HDC, r: RECT) -> bool {
    const TILE: &str = "M8.16 0h15.68a8.16 8.16 0 0 1 8.16 8.16v15.68a8.16 8.16 0 0 1-8.16 8.16h-15.68A8.16 8.16 0 0 1 0 23.84v-15.68A8.16 8.16 0 0 1 8.16 0z";
    let pair = [0x474747ff, 0x242424ff];
    layers(dc, r, 32.0, &[(TILE, [0.0, 0.0, 0.0, 32.0], pair)])
}

/// A round dot in the middle of `r`, also between two pixels.
pub fn dot(dc: HDC, r: RECT, side: f32, ink: COLORREF) {
    if empty(&r) {
        return;
    }
    with(|e| {
        e.paint(dc, r, |target, brush| unsafe {
            brush.SetColor(&color(ink));
            let (x, y) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
            let shape = D2D1_ELLIPSE {
                point: Vector2 {
                    X: x / 2.0,
                    Y: y / 2.0,
                },
                radiusX: side / 2.0,
                radiusY: side / 2.0,
            };
            target.FillEllipse(&shape, brush);
            Ok(())
        })
    });
}

/// Filled paths, one over another, in the middle of `r`.
fn layers(dc: HDC, r: RECT, grid: f32, parts: &[Layer]) -> bool {
    if empty(&r) {
        return false;
    }
    with(|e| {
        let shapes: Result<Vec<_>> = parts.iter().map(|part| e.trace(part.0)).collect();
        let shapes = shapes?;
        e.paint(dc, r, |target, _| unsafe {
            let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
            let side = w.min(h);
            place(target, side / grid, (w - side) / 2.0, (h - side) / 2.0);
            for (shape, (_, [x0, y0, x1, y1], pair)) in shapes.iter().zip(parts) {
                let stop = |n: usize| D2D1_GRADIENT_STOP {
                    position: n as f32,
                    color: color(crate::theme::rgba(pair[n])),
                };
                let stops = target.CreateGradientStopCollection(
                    &[stop(0), stop(1)],
                    D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                )?;
                let brush = target.CreateLinearGradientBrush(
                    &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: Vector2 { X: *x0, Y: *y0 },
                        endPoint: Vector2 { X: *x1, Y: *y1 },
                    },
                    None,
                    &stops,
                )?;
                target.FillGeometry(shape, &brush, None);
            }
            Ok(())
        })
    })
    .is_some()
}

fn icon(dc: HDC, r: RECT, mark: char, height: i32, ink: COLORREF, align: DRAW_TEXT_FORMAT) -> bool {
    // The theme symbol size stands for the regular 16 px icon box.
    let side = icons::side(mark) * height as f32 / 16.0;
    outline(dc, r, mark, side, ink, align)
}

/// An outline icon with an exact side. `font` draws it when the design has none.
pub fn mark(
    dc: HDC,
    r: RECT,
    glyph: &str,
    (font, side): (HFONT, i32),
    ink: COLORREF,
    align: DRAW_TEXT_FORMAT,
) {
    let known = glyph.chars().next();
    if !empty(&r) && !known.is_some_and(|c| outline(dc, r, c, side as f32, ink, align)) {
        text(dc, r, glyph, font, ink, align | DT_SINGLELINE | DT_VCENTER);
    }
}

fn outline(
    dc: HDC,
    r: RECT,
    mark: char,
    side: f32,
    ink: COLORREF,
    align: DRAW_TEXT_FORMAT,
) -> bool {
    with(|e| {
        let Some(shape) = e.geometry(mark) else {
            return Ok(false);
        };
        let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
        let x = if align.contains(DT_CENTER) {
            (w - side) / 2.0
        } else if align.contains(DT_RIGHT) {
            w - side
        } else {
            0.0
        };
        // Half-pixel steps keep the one-pixel strokes equally sharp.
        let snap = |v: f32| (v * 2.0).round() / 2.0;
        let scale = side / 24.0;
        let round = e.round.clone();
        // A weak signal leaves the other waves of the network faint.
        let faint = match mark {
            '\u{e871}'..='\u{e873}' => e.geometry('\u{e701}'),
            _ => None,
        };
        e.paint(dc, r, |target, brush| unsafe {
            let full = color(ink);
            place(target, scale, snap(x), snap((h - side) / 2.0));
            if let Some(waves) = &faint {
                let a = full.a * 0.3;
                brush.SetColor(&D2D1_COLOR_F { a, ..full });
                target.DrawGeometry(waves, brush, icons::STROKE, &round);
            }
            brush.SetColor(&full);
            target.DrawGeometry(&shape, brush, icons::STROKE, &round);
            Ok(())
        })?;
        Ok(true)
    })
    .unwrap_or(false)
}

/// Width and height of a single line, or None when the font is unknown.
pub fn measure(font: HFONT, text: &str) -> Option<(i32, i32)> {
    if text.is_empty() {
        return Some((0, 0));
    }
    let style = style(font)?;
    let chars: Vec<_> = text.encode_utf16().collect();
    with(|e| {
        let layout = e.known(chars, style, (1.0e6, 1.0e4), DT_LEFT)?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe { layout.GetMetrics(&mut metrics)? };
        Ok((
            metrics.widthIncludingTrailingWhitespace.ceil() as i32,
            metrics.height.ceil() as i32,
        ))
    })
}

/// How much of `room` a single line takes when `align` cuts it there.
pub fn cut_width(font: HFONT, text: &str, room: i32, align: DRAW_TEXT_FORMAT) -> Option<i32> {
    let style = style(font)?;
    let chars: Vec<_> = text.encode_utf16().collect();
    with(|e| {
        let layout = e.known(chars, style, (room as f32, 1.0e4), align)?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe { layout.GetMetrics(&mut metrics)? };
        Ok(metrics.width.ceil() as i32)
    })
}

/// Installed family names, used by tests to prove that the weights are real.
#[cfg(test)]
fn inter_weights() -> std::collections::HashSet<i32> {
    with(|e| unsafe {
        let family = e.inter.cast::<IDWriteFontCollection>()?;
        let mut index = 0;
        let mut found = windows::core::BOOL(0);
        family.FindFamilyName(w!("Inter"), &mut index, &mut found)?;
        let family = family.GetFontFamily(index)?;
        let mut weights = std::collections::HashSet::new();
        for n in 0..family.GetFontCount() {
            weights.insert(family.GetFont(n)?.GetWeight().0);
        }
        Ok(weights)
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        surface::Surface,
        theme::{Theme, rgb, rgba},
    };

    #[test]
    fn real_medium_and_semibold_weights_are_available() {
        let weights = inter_weights();
        assert!([400, 500, 600].iter().all(|w| weights.contains(w)));
        let theme = Theme::new(96);
        if !theme.contrast {
            let width = |font| measure(font, "Details Task Manager").unwrap().0;
            assert!(width(theme.bold) > width(theme.normal));
        }
    }

    #[test]
    fn a_smooth_line_meets_every_point_and_shows_no_peak_of_its_own() {
        let steps = [0.1, 0.9, 0.9, 0.85, 0.2, 0.2, 0.0, 1.0, 0.4];
        let run: Vec<_> = (0..).zip(steps).map(|(n, y)| (n as f32 * 0.1, y)).collect();
        for pair in run.windows(2) {
            assert_eq!(height(&run, pair[0].0), Some(pair[0].1));
            let (low, high) = (pair[0].1.min(pair[1].1), pair[0].1.max(pair[1].1));
            let mut last = pair[0].1;
            for n in 1..=20 {
                let at = pair[0].0 + 0.005 * n as f32;
                let now = height(&run, at.min(pair[1].0)).unwrap();
                assert!((low - 1e-5..=high + 1e-5).contains(&now), "{at}: {now}");
                assert!((now - last) * (pair[1].1 - pair[0].1) >= -1e-5);
                last = now;
            }
        }
        // Two answers of one moment, one point and none.
        let same = [(0.5, 0.2), (0.5, 0.8), (0.6, 0.8)];
        assert!(slopes(&same).iter().all(|s| s.is_finite()));
        assert_eq!(height(&[(0.5, 0.3)], 0.5), Some(0.3));
        assert_eq!(height(&[], 0.5), None);
    }

    #[test]
    fn shapes_stay_inside_their_bounds_and_soften_the_corner() {
        let image = Surface::new(64, 48).unwrap();
        let r = RECT {
            left: 8,
            top: 6,
            right: 56,
            bottom: 42,
        };
        rounded(image.destination(), r, 20, rgb(0xffffff));
        assert_eq!(image.sample(30, 20) & 0xffffff, 0xffffff);
        assert_eq!(image.sample(8, 6) & 0xffffff, 0);
        for (x, y) in [(7, 20), (56, 20), (30, 5), (30, 42)] {
            assert_eq!(image.sample(x, y) & 0xffffff, 0);
        }
        let partial = (8..18).any(|x| (1..255).contains(&(image.sample(x, 6) & 255)));
        assert!(partial, "the corner has no antialiased pixels");
    }

    #[test]
    fn only_a_large_picture_goes_while_nothing_is_drawn() {
        let draw = |w, h| {
            let image = Surface::new(w, h).unwrap();
            let whole = RECT {
                right: w,
                bottom: h,
                ..Default::default()
            };
            rounded(image.destination(), whole, 8, rgb(0xffffff));
        };
        let size = || with(|e| Ok(e.stage.as_ref().map(|stage| stage.size))).unwrap();
        draw(300, 200);
        let small = size();
        assert!(small.is_some_and(|(w, h)| w * h <= STAYS));
        assert!(rest() && !rest() && !rest());
        assert_eq!(size(), small);
        draw(2000, 200);
        let large = size();
        assert!(large.is_some_and(|(w, _)| w >= 2000));
        assert!(rest());
        assert_eq!(size(), large, "it was needed a moment ago");
        assert!(!rest());
        assert_eq!(size(), None);
    }

    #[test]
    fn the_letter_of_a_user_stays_readable_on_every_accent() {
        let mut theme = Theme::new(96);
        if theme.contrast {
            return;
        }
        for accent in new_win::start::appearance::ACCENTS {
            theme.set_accent(accent);
            let [top, low] = face().map(|v| (v >> 8).to_be_bytes());
            let middle = std::array::from_fn(|i| (top[i + 1] / 2) + (low[i + 1] / 2));
            let letter = [0xf1, 0xf2, 0xfb];
            let contrast = crate::surface::glass::contrast(letter, middle);
            assert!(contrast > 3.5, "{accent:x}: {contrast}");
        }
        theme.set_accent(crate::theme::LAVENDER);
        assert_eq!(face(), [0xa498eeff, 0x53468eff]);
    }

    #[test]
    fn a_colour_with_opacity_mixes_with_the_one_below() {
        let image = Surface::new(40, 40).unwrap();
        let dc = image.destination();
        fill_all(dc, 40, 40, rgb(0x151515).0);
        let r = |left, right| RECT {
            left,
            top: 4,
            right,
            bottom: 36,
        };
        framed(dc, r(2, 18), 0, rgba(0xffffff0d), rgba(0xffffff1c));
        rounded(dc, r(22, 38), 0, rgba(0xffffff00));
        let near = |x, y, wanted: u32| {
            let found = image.sample(x, y);
            [0, 8, 16]
                .iter()
                .all(|s| ((found >> s) & 255).abs_diff((wanted >> s) & 255) < 2)
        };
        assert!(near(10, 20, 0x212121), "{:x}", image.sample(10, 20));
        assert!(near(2, 20, 0x393939), "{:x}", image.sample(2, 20));
        assert!(near(30, 20, 0x151515));
        // The way without Direct2D.
        assert_eq!(opaque(dc, &r(22, 38), rgb(0x123456)), rgb(0x123456));
        assert_eq!(opaque(dc, &r(22, 38), rgba(0xffffff0d)), rgb(0x212121));
    }

    #[test]
    fn every_icon_draws_inside_its_box() {
        let theme = Theme::new(96);
        for mark in icons::ALL {
            let image = Surface::new(40, 40).unwrap();
            let r = RECT {
                left: 4,
                top: 4,
                right: 36,
                bottom: 36,
            };
            assert!(icon(
                image.destination(),
                r,
                *mark,
                16,
                theme.text,
                DT_CENTER
            ));
            let lit = |x, y| image.sample(x, y) & 0xffffff != 0;
            assert!((4..36).any(|x| (4..36).any(|y| lit(x, y))), "{mark:?}");
            for n in 0..40 {
                assert!(!lit(n, 6) && !lit(6, n) && !lit(n, 33) && !lit(33, n));
            }
        }
    }

    #[test]
    fn viewport_offsets_move_direct2d_like_gdi() {
        let image = Surface::new(40, 40).unwrap();
        let dc = image.destination();
        let r = RECT {
            right: 10,
            bottom: 10,
            ..Default::default()
        };
        unsafe {
            let _ = OffsetViewportOrgEx(dc, 20, 12, None);
        }
        rounded(dc, r, 4, rgb(0xffffff));
        assert_eq!(image.sample(25, 17) & 0xffffff, 0xffffff);
        assert_eq!(image.sample(5, 5) & 0xffffff, 0);
    }

    #[test]
    fn a_cut_name_has_no_dot_or_space_before_the_sign() {
        let style = Style {
            family: Family::Inter,
            height: 13,
            weight: 400,
        };
        let text: Vec<u16> = "Road home.mov".encode_utf16().collect();
        let (mut cut, mut own) = (0, 0);
        for width in 24..90 {
            let size = (width as f32, 20.0);
            with(|e| {
                let layout = e.layout(&text, style, size, DT_END_ELLIPSIS)?;
                if let Some(n) = shown(&layout, text.len())? {
                    cut += 1;
                    assert!(n == 0 || !".  ".contains(char::from(text[n - 1] as u8)));
                }
                let mut about = DWRITE_TEXT_METRICS::default();
                unsafe { layout.GetMetrics(&mut about)? };
                assert!(about.width <= size.0, "{width}: {}", about.width);
                let whole = e.layout(&text, style, (1000.0, 20.0), DT_LEFT)?;
                let mut wide = DWRITE_TEXT_METRICS::default();
                unsafe { whole.GetMetrics(&mut wide)? };
                own += u32::from(wide.width > size.0 && shown(&layout, text.len())?.is_none());
                Ok(())
            })
            .unwrap();
        }
        assert!(cut > 20 && own > 2, "{cut} {own}");
        // Words of two directions, many times by turns.
        let mixed: Vec<u16> = "name שם. ".repeat(40).encode_utf16().collect();
        for width in [60.0, 500.0, 900.0] {
            with(|e| {
                let layout = e.layout(&mixed, style, (width, 20.0), DT_END_ELLIPSIS);
                layout.map(|_| ())
            })
            .unwrap();
        }
    }

    #[test]
    fn a_row_of_text_and_shapes_is_cheap() {
        let theme = Theme::new(96);
        let image = Surface::new(1584, 960).unwrap();
        let start = std::time::Instant::now();
        for row in 0..25 {
            let r = RECT {
                left: 220,
                top: row * 35,
                right: 1240,
                bottom: row * 35 + 33,
            };
            rounded(image.destination(), r, 14, theme.selected);
            for x in 0..4 {
                let cell = RECT {
                    left: 240 + x * 240,
                    right: 440 + x * 240,
                    ..r
                };
                text(
                    image.destination(),
                    cell,
                    "Orbit_Hero.png",
                    theme.body,
                    theme.text,
                    DT_LEFT | DT_VCENTER | DT_END_ELLIPSIS,
                );
            }
        }
        eprintln!("25 rows, 125 calls: {:?}", start.elapsed());
    }

    #[test]
    fn the_width_of_a_cut_name_ends_where_its_letters_do() {
        let theme = Theme::new(96);
        let name = "Windows PowerShell";
        let cut = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS;
        let whole = measure(theme.body, name).unwrap().0;
        assert_eq!(cut_width(theme.body, name, whole + 9, cut), Some(whole));
        for room in 40..whole {
            let seen = cut_width(theme.body, name, room, cut).unwrap();
            assert!(seen <= room && seen > room - 16, "{seen} of {room}");
            let image = Surface::new(whole + 9, 32).unwrap();
            fill_all(image.destination(), whole + 9, 32, 0);
            let r = RECT {
                right: room,
                bottom: 32,
                ..Default::default()
            };
            text(image.destination(), r, name, theme.body, rgb(0xffffff), cut);
            settle(image.destination());
            let lit = |&x: &i32| (0..32).any(|y| image.sample(x, y) & 0xffffff != 0);
            let last = (0..whole + 9).rev().find(lit).unwrap() + 1;
            assert!((seen - 3..=seen).contains(&last), "{last}, not {seen}");
        }
    }

    #[test]
    fn a_name_keeps_its_letter_between_two_digits() {
        let crossed = |text: &str| crossed(&text.encode_utf16().collect::<Vec<_>>());
        for name in ["FurMark 2.11 x64", "1920x1080.png", "2 x 16"] {
            assert!(crossed(name), "{name}");
        }
        for name in ["new_win.exe", "x64", "64-bit, x64", "Xbox 360", "7x", ""] {
            assert!(!crossed(name), "{name}");
        }
    }

    #[test]
    fn a_shared_drawing_gives_the_same_picture() {
        let theme = Theme::new(96);
        let small = Surface::new(8, 8).unwrap();
        fill_all(small.destination(), 8, 8, 0x336699);
        // The place of the picture begins at `x` in the coordinates of `dc`.
        let draw = |dc, x| {
            let r = |left, top, right, bottom| RECT {
                left: left - x,
                top,
                right: right - x,
                bottom,
            };
            rounded(dc, r(0, 0, 200, 120), 0, COLORREF(0x1d1514));
            framed(dc, r(10, 4, 190, 40), 14, theme.selected, theme.accent);
            text(
                dc,
                r(20, 6, 90, 38),
                "Orbit_Hero.png",
                theme.body,
                theme.text,
                DT_LEFT | DT_VCENTER | DT_END_ELLIPSIS,
            );
            text(
                dc,
                r(100, 6, 130, 38),
                "\u{e76c}",
                theme.symbol,
                theme.text,
                DT_CENTER | DT_VCENTER,
            );
            folder(dc, r(140, 8, 170, 36), true);
            // GDI may have to go on at any time.
            settle(dc);
            ring(dc, r(2, 2, 198, 118), 16, 2, theme.accent);
            curves(
                dc,
                r(10, 50, 100, 110),
                &[vec![(0.0, 0.2), (0.5, 0.9), (1.0, 0.4)]],
                theme.accent,
                theme.selected,
            );
            // GDI draws this one when it stands alone.
            rounded(dc, r(110, 50, 150, 51), 0, theme.text);
            picture(dc, r(120, 60, 150, 90), 8, &small, true);
        };
        let (alone, shared, moved) = (
            Surface::new(200, 120).unwrap(),
            Surface::new(200, 120).unwrap(),
            Surface::new(200, 120).unwrap(),
        );
        let area = RECT {
            right: 200,
            bottom: 120,
            ..Default::default()
        };
        draw(alone.destination(), 0);
        together(shared.destination(), area, || draw(shared.destination(), 0));
        // Drawing on another surface in between ends the shared one early.
        together(moved.destination(), area, || {
            rounded(
                small.destination(),
                RECT {
                    right: 8,
                    bottom: 8,
                    ..area
                },
                0,
                theme.text,
            );
            fill_all(small.destination(), 8, 8, 0x336699);
            draw(moved.destination(), 0);
        });
        let color = |s: &Surface| {
            s.pixels()
                .0
                .iter()
                .map(|p| p & 0xffffff)
                .collect::<Vec<_>>()
        };
        let expected = color(&alone);
        assert!(expected.iter().any(|p| *p != expected[0]));
        // The same in two pieces, each with coordinates of its own.
        let pieces = Surface::new(200, 120).unwrap();
        let dc = pieces.destination();
        assert!(!piece(dc, area, || unreachable!()));
        together(dc, area, || {
            for (left, right) in [(0, 90), (90, 200)] {
                let part = RECT {
                    left,
                    right,
                    ..area
                };
                assert!(piece(dc, part, || draw(dc, left)));
            }
        });
        // Direct2D rounds the parts of a smooth line at another place in its own
        // way, by two steps of a colour at most. Nobody can see that.
        let same = |s: &Surface| {
            let channel = |p: u32, shift: u32| p >> shift & 0xff;
            let near = |(a, b): (&u32, &u32)| {
                [0, 8, 16]
                    .into_iter()
                    .all(|n| channel(*a, n).abs_diff(channel(*b, n)) <= 2)
            };
            color(s).iter().zip(&expected).all(near)
        };
        assert!(same(&pieces));
        assert!(same(&shared));
        assert!(same(&moved));
        assert!(with(|e| Ok(e.shared.get().is_none())).unwrap());
    }

    #[test]
    fn rows_that_share_a_picture_look_like_single_ones() {
        let theme = Theme::new(96);
        let (one, other) = (Surface::new(300, 900).unwrap(), Surface::new(9, 9).unwrap());
        let draw = |dc, r: RECT, n: i32| {
            row(dc, r, || {
                let gdi = || {
                    settle(dc);
                    let part = RECT {
                        left: r.left + 40,
                        right: r.left + 50,
                        ..r
                    };
                    unsafe {
                        SetDCBrushColor(dc, COLORREF(0xff));
                        FillRect(dc, &part, HBRUSH(GetStockObject(DC_BRUSH).0));
                    }
                };
                // GDI can begin a row or go on in the middle of it.
                if n == 13 {
                    gdi();
                } else {
                    rounded(dc, r, 0, COLORREF(0x15_1515));
                }
                framed(dc, r, 14, theme.selected, theme.accent);
                if n == 5 {
                    gdi();
                }
                if n == 9 {
                    let whole = RECT {
                        right: 9,
                        bottom: 9,
                        ..Default::default()
                    };
                    rounded(other.destination(), whole, 4, theme.accent);
                }
                let align = DT_LEFT | DT_VCENTER;
                text(dc, r, &format!("Row {n}"), theme.body, theme.text, align);
            });
        };
        let whole = RECT {
            right: 300,
            bottom: 900,
            ..Default::default()
        };
        let dc = one.destination();
        let rows = || {
            // The rows need not follow each other, nor be alike.
            for n in 0..24 {
                let top = n * 36 + n % 3;
                let r = RECT {
                    left: n % 2 * 7,
                    top,
                    right: 300 - n % 5,
                    bottom: top + 30 + n % 4,
                };
                draw(dc, r, n);
            }
        };
        let all = |way: &dyn Fn()| {
            fill_all(dc, 300, 900, 0x33_6699);
            way();
            assert!(with(|e| Ok(e.strip.is_none() && e.open.is_none())).unwrap());
            one.pixels()
                .0
                .iter()
                .map(|p| p & 0xffffff)
                .collect::<Vec<_>>()
        };
        let gathered = || {
            gather(dc);
            rows();
            scatter(dc);
        };
        let expected = all(&rows);
        assert!(all(&gathered) == expected);
        // Inside of a shared drawing they are a part of it.
        assert!(all(&|| together(dc, whole, gathered)) == expected);
    }

    #[test]
    fn a_text_that_comes_back_looks_the_same_and_one_set_tighter_does_not() {
        let theme = Theme::new(96);
        let drawn = |spacing: Option<f32>| {
            let image = Surface::new(200, 40).unwrap();
            let dc = image.destination();
            let area = RECT {
                right: 200,
                bottom: 40,
                ..Default::default()
            };
            let words = || text(dc, area, "Orbit_Hero.png", theme.body, theme.text, DT_LEFT);
            fill_all(dc, 200, 40, 0x1d1514);
            match spacing {
                Some(spacing) => tracked(spacing, words),
                None => words(),
            }
            image.pixels().0.to_vec()
        };
        let kept = || with(|e| Ok(e.layouts.len())).unwrap();
        let first = drawn(None);
        let before = kept();
        assert!(drawn(None) == first && kept() == before);
        assert!(drawn(Some(-1.0)) != first && kept() == before + 1);
        assert!(drawn(None) == first);
    }

    fn fill_all(dc: HDC, right: i32, bottom: i32, color: u32) {
        let area = RECT {
            right,
            bottom,
            ..Default::default()
        };
        rounded(dc, area, 0, COLORREF(color));
    }
}
