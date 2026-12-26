//! Glass that new_win makes itself, for a Windows with its transparency effects
//! off. The blurred picture of the desktop lies under the translucent colours
//! of a window, painted together with them, so there is no empty first frame.
//! What stands above other windows shows a picture of them instead, see `look`,
//! and `live` for a window that stays open.
use new_win::native::{
    beneath, shell,
    wallpaper::{self, CELL, Scene},
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Mutex, MutexGuard, Once, OnceLock, mpsc},
    time::{Duration, SystemTime},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::{RDW_ALLCHILDREN, RDW_INVALIDATE, RedrawWindow},
        Storage::FileSystem::*,
        System::Threading::*,
        UI::WindowsAndMessaging::{IsWindow, PostMessageW, WM_APP},
    },
    core::HSTRING,
};

pub type Color = [u8; 3];

/// For a window that draws itself and its buttons as one picture. Told to paint
/// itself, it would show the new glass button by button.
pub const CHANGED: u32 = WM_APP + 53;

pub fn over(bottom: Color, top: Color, a: u8) -> Color {
    let a = u32::from(a);
    std::array::from_fn(|i| {
        ((u32::from(bottom[i]) * (255 - a) + u32::from(top[i]) * a + 127) / 255) as u8
    })
}

fn linear(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(color: Color) -> f64 {
    let [r, g, b] = color.map(|c| linear(f64::from(c) / 255.));
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub fn contrast(text: Color, background: Color) -> f64 {
    (luminance(text) + 0.05) / (luminance(background) + 0.05)
}

/// What a surface needs from its glass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    /// Standard deviation in logical pixels, half of the blur in the design.
    pub blur: u8,
    /// The part of the light that the shadow below the surface lets through.
    pub shade: u8,
    /// The lightest colour above the glass, and how opaque it is.
    pub stop: Color,
    pub alpha: u8,
    /// The faintest words that must stay readable.
    pub text: Color,
}

impl Material {
    /// The lightest grey that may shine through.
    fn limit(&self) -> f32 {
        let fits = |&v: &u8| contrast(self.text, over([v; 3], self.stop, self.alpha)) >= 4.6;
        (0..=255).rev().find(fits).unwrap_or(0).into()
    }
}

/// Channels of a cell in 1/256 of a step, so that a slow change has no bands.
type Cell = [u16; 3];

/// A premultiplied colour above the glass in the same small steps: its opacity,
/// red, green and blue. A gradient in whole steps would be seen as stripes.
pub type Fine = [u16; 4];

/// A premultiplied colour that has no smaller steps.
pub fn fine(color: u32) -> Fine {
    color.to_be_bytes().map(|v| u16::from(v) * 256)
}

/// A grey and its opacity, a part of the way from the first to the second one.
pub fn grey(from: [f32; 2], to: [f32; 2], part: f32) -> Fine {
    let [grey, alpha] = std::array::from_fn(|n| from[n] + (to[n] - from[n]) * part);
    let own = (grey * alpha / 255.0 * 256.0).round() as u16;
    [(alpha * 256.0).round() as u16, own, own, own]
}

/// All that lies over a pixel together with the light from below, both in
/// 1/256. Only the sum is rounded.
fn laid([alpha, own @ ..]: Fine, light: [u32; 3], dot: u32) -> u32 {
    const FULL: u32 = 255 * 256;
    let rest = FULL - u32::from(alpha);
    let [r, g, b] = std::array::from_fn(|i| {
        let sum = u32::from(own[i]) + light[i] * rest / FULL + dot;
        (sum >> 8).min(255)
    });
    0xff000000 | r << 16 | g << 8 | b
}

struct Layer {
    area: RECT,
    width: usize,
    height: usize,
    cells: Vec<Cell>,
}

/// Three averages in a row are close to the bell curve of the design. Each pass
/// also turns the picture on its side, so an even number of them turns it back.
fn average(from: &[[f32; 3]], width: usize, radius: f32) -> Vec<[f32; 3]> {
    let height = from.len() / width;
    let whole = radius as usize;
    let part = radius - whole as f32;
    let total = 2.0 * radius + 1.0;
    let mut out = vec![[0.0; 3]; from.len()];
    for (y, row) in from.chunks_exact(width).enumerate() {
        // The last cell of the display goes on beyond its edge.
        let at = |x: isize| row[x.clamp(0, width as isize - 1) as usize];
        let reach = whole as isize;
        let mut sum = [0.0f32; 3];
        for x in -reach..=reach {
            let cell = at(x);
            (0..3).for_each(|i| sum[i] += cell[i]);
        }
        for x in 0..width {
            let n = x as isize;
            let (before, after) = (at(n - reach - 1), at(n + reach + 1));
            out[x * height + y] =
                std::array::from_fn(|i| (sum[i] + part * (before[i] + after[i])) / total);
            let gone = at(n - reach);
            (0..3).for_each(|i| sum[i] += after[i] - gone[i]);
        }
    }
    out
}

impl Layer {
    fn new(scene: &Scene, material: &Material, dpi: u32) -> Self {
        let blur = f32::from(material.blur) * dpi as f32 / 96.0 / CELL as f32;
        let radius = ((4.0 * blur * blur + 1.0).sqrt() - 1.0) / 2.0;
        let shade = f32::from(material.shade) / 255.0;
        let cells = scene.pixels.iter().map(|pixel| {
            let [_, r, g, b] = pixel.to_be_bytes();
            [r, g, b].map(|v| f32::from(v) * shade)
        });
        let mut cells: Vec<_> = cells.collect();
        for _ in 0..3 {
            cells = average(&cells, scene.width, radius);
            cells = average(&cells, scene.height, radius);
        }
        let limit = material.limit();
        let knee = 0.6 * limit;
        let room = (limit - knee).max(1.0);
        let light: [f32; 256] = std::array::from_fn(|i| linear(i as f64 / 255.) as f32);
        let quiet = |mut cell: [f32; 3]| -> Cell {
            if cell.iter().any(|&v| v > knee) {
                let [r, g, b] = cell.map(|v| light[v.round() as usize & 255]);
                let sum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let grey = if sum <= 0.003_130_8 {
                    sum * 12.92
                } else {
                    1.055 * sum.powf(1.0 / 2.4) - 0.055
                } * 255.0;
                if grey > knee {
                    // Light parts come closer to the limit and never pass it.
                    let above = (grey - knee) / room;
                    let kept = (knee + room * above / (1.0 + above)) / grey;
                    cell = cell.map(|v| v * kept);
                }
            }
            cell.map(|v| (v * 256.0) as u16)
        };
        Self {
            area: scene.area,
            width: scene.width,
            height: scene.height,
            cells: cells.into_iter().map(quiet).collect(),
        }
    }

    /// Shows the picture under the colours. The row begins at the point of the
    /// screen and stays inside the display or beyond one edge of it.
    fn under(
        &self,
        row: &mut [u32],
        above: &mut impl Iterator<Item = Fine>,
        (x, y): (i32, i32),
        mixed: &mut Vec<[u32; 3]>,
    ) {
        let side = |v: i32, from: i32, to: i32| (v.clamp(from, to - 1) - from) as usize;
        let line = side(y, self.area.top, self.area.bottom);
        // One cell more on each side, or a button would differ from its ground.
        let first = side(x, self.area.left, self.area.right) / CELL;
        let last = side(x + row.len() as i32 - 1, self.area.left, self.area.right) / CELL;
        let (first, last) = (first.saturating_sub(1), (last + 1).min(self.width - 1));
        let rows = near(line / CELL, self.height).map(|n| &self.cells[n * self.width..]);
        let down = WEIGHTS[line % CELL];
        mixed.clear();
        mixed.extend((first..=last).map(|n| {
            std::array::from_fn(|i| {
                (0..3)
                    .map(|k| u32::from(rows[k][n][i]) * down[k])
                    .sum::<u32>()
                    >> 9
            })
        }));
        let dots = &DOTS[(y & 7) as usize];
        // The row comes first, or a colour of the next display would be lost.
        for ((n, pixel), above) in row.iter_mut().enumerate().zip(above) {
            let x = x + n as i32;
            let place = side(x, self.area.left, self.area.right);
            let [a, b, c] = near(place / CELL - first, mixed.len());
            let across = WEIGHTS[place % CELL];
            let light = std::array::from_fn(|i| {
                (mixed[a][i] * across[0] + mixed[b][i] * across[1] + mixed[c][i] * across[2]) >> 9
            });
            *pixel = laid(above, light, dots[(x & 7) as usize]);
        }
    }
}

fn near(n: usize, count: usize) -> [usize; 3] {
    [n.saturating_sub(1), n, (n + 1).min(count - 1)]
}

/// How much of the three nearest cells a pixel takes, in 1/512. The curve has
/// no corners, so the cells cannot be seen.
const WEIGHTS: [[u32; 3]; CELL] = {
    let mut all = [[0; 3]; CELL];
    let mut n = 0;
    while n < CELL {
        let (a, c) = ((15 - 2 * n as u32).pow(2), (2 * n as u32 + 1).pow(2));
        all[n] = [a, 512 - a - c, c];
        n += 1;
    }
    all
};

/// Spreads the rounding over 8 × 8 pixels. A dark picture has bands without it.
const DOTS: [[u32; 8]; 8] = {
    let mut all = [[0; 8]; 8];
    let mut n = 0;
    while n < 64 {
        let (x, y) = (n % 8, n / 8);
        let (mut value, mut bit) = (0, 0);
        while bit < 3 {
            let (a, b) = ((x >> bit) & 1, ((x ^ y) >> bit) & 1);
            value = value << 2 | b << 1 | a;
            bit += 1;
        }
        all[y][x] = value as u32 * 4 + 2;
        n += 1;
    }
    all
};

/// The glass of one surface on all displays, and what replaces it until the
/// picture of the desktop is known.
#[derive(Clone)]
pub struct Pane(Rc<[Layer]>, Color);

/// Two of the same picture of the desktop.
impl PartialEq for Pane {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Pane {
    /// Fills a row with the colours above the glass and what shines through
    /// them. The row begins at the point of the screen.
    pub fn under(
        &self,
        row: &mut [u32],
        above: impl IntoIterator<Item = Fine>,
        (mut x, y): (i32, i32),
    ) {
        thread_local! {static MIXED: RefCell<Vec<[u32; 3]>> = const { RefCell::new(Vec::new()) };}
        MIXED.with_borrow_mut(|mixed| {
            let (mut rest, mut above) = (row, above.into_iter());
            while !rest.is_empty() {
                let away = |v: i32, from: i32, to: i32| (from - v).max(v - to + 1).max(0);
                let layer = self.0.iter().min_by_key(|layer| {
                    let r = layer.area;
                    away(x, r.left, r.right) + away(y, r.top, r.bottom)
                });
                let Some(layer) = layer else {
                    let light = self.1.map(|v| u32::from(v) * 256);
                    let dots = &DOTS[(y & 7) as usize];
                    for ((pixel, above), x) in rest.iter_mut().zip(above).zip(x..) {
                        *pixel = laid(above, light, dots[(x & 7) as usize]);
                    }
                    return;
                };
                let ends = self.0.iter().flat_map(|l| [l.area.left, l.area.right]);
                let end = ends.filter(|&end| end > x).min().unwrap_or(i32::MAX);
                let count = rest.len().min(end.saturating_sub(x) as usize);
                let (part, after) = rest.split_at_mut(count);
                layer.under(part, &mut above, (x, y), mixed);
                x += count as i32;
                rest = after;
            }
        });
    }
}

#[derive(Default)]
struct State {
    /// The number of the last picture, a new one for each.
    last: u64,
    /// The one of the desktop.
    turn: u64,
    key: Option<u64>,
    scenes: Arc<[Scene]>,
    /// What lies below single windows, with the numbers of these pictures.
    beneath: Vec<(usize, u64, Arc<[Scene]>)>,
    /// The last picture that a window has asked for, by `arrive`.
    asked: Vec<(usize, u64)>,
    /// With the message that a window wants instead of being painted.
    windows: Vec<(usize, Option<u32>)>,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    let state = STATE.get_or_init(Mutex::default);
    state.lock().unwrap_or_else(|e| e.into_inner())
}

/// The glass of a window that `look` has shown what lies below it.
pub fn pane_for(window: HWND, material: Material, dpi: u32) -> Pane {
    type Made = (u64, Material, u32, Pane);
    thread_local! {static MADE: RefCell<Vec<Made>> = const { RefCell::new(Vec::new()) };}
    let (turn, scenes, known) = {
        let state = state();
        let own = state.beneath.iter().find(|b| b.0 == window.0 as usize);
        let (turn, scenes) = own.map_or((state.turn, &state.scenes), |b| (b.1, &b.2));
        let known = state.beneath.iter().map(|b| b.1).chain([state.turn]);
        (turn, scenes.clone(), known.collect::<Vec<_>>())
    };
    MADE.with_borrow_mut(|made| {
        made.retain(|m| known.contains(&m.0));
        if let Some(found) = made
            .iter()
            .find(|m| (m.0, m.1, m.2) == (turn, material, dpi))
        {
            return found.3.clone();
        }
        let layers = scenes.iter().map(|s| Layer::new(s, &material, dpi));
        let pane = Pane(layers.collect(), material.stop);
        if made.len() == 4 {
            made.remove(0);
        }
        made.push((turn, material, dpi, pane.clone()));
        pane
    })
}

/// Whether nobody sees a difference between the two through the glass.
fn alike(a: &Scene, b: &Scene) -> bool {
    let near = |(a, b): (&u32, &u32)| {
        let (a, b) = (a.to_le_bytes(), b.to_le_bytes());
        a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 4)
    };
    a.area == b.area && a.pixels.iter().zip(&b.pixels).all(near)
}

/// Puts what lies below a window under its colours, or the picture of the
/// desktop again. Tells whether the window has to be painted for that. Beyond
/// its edges the picture goes on as it ends there.
pub fn look(window: HWND, scene: Option<Scene>) -> bool {
    let mut state = state();
    let window = window.0 as usize;
    let known = state.beneath.iter().find(|b| b.0 == window);
    let same = match (known, &scene) {
        (Some(known), Some(scene)) => alike(&known.2[0], scene),
        (known, scene) => known.is_none() && scene.is_none(),
    };
    if !same {
        state.put(window, scene.into_iter().collect());
    }
    !same
}

/// The same with a picture for every display, none for the desktop.
pub fn put(window: HWND, scenes: Vec<Scene>) {
    state().put(window.0 as usize, scenes.into());
}

/// What a window shows below its colours, nothing for the desktop.
pub fn shown(window: HWND) -> Option<Arc<[Scene]>> {
    let state = state();
    let mut all = state.beneath.iter();
    all.find(|b| b.0 == window.0 as usize).map(|b| b.2.clone())
}

impl State {
    fn put(&mut self, window: usize, scenes: Arc<[Scene]>) {
        self.beneath.retain(|b| b.0 != window && there(b.0));
        if !scenes.is_empty() {
            self.last += 1;
            self.beneath.push((window, self.last, scenes));
        }
    }
}

/// A picture of what is below takes 10 ms, but up to a second while the computer
/// is busy. No window comes later than this because of it.
const PATIENCE: Duration = Duration::from_millis(40);

/// Looks at what is in the area now, before a window comes to the screen there.
/// A late picture comes under the window when it is ready. Tells whether that
/// is a program, also when nobody knows it yet.
pub fn arrive(window: HWND, area: RECT) -> bool {
    // Other tests open windows at the same time.
    if cfg!(test) {
        return false;
    }
    let picture = move || beneath::behind(HWND::default(), area, &desktop());
    arrive_with(window, picture).unwrap_or(true)
}

/// Whether the picture shows a program, None when it is late.
fn arrive_with(
    window: HWND,
    picture: impl FnOnce() -> Option<Scene> + Send + 'static,
) -> Option<bool> {
    let key = window.0 as usize;
    let turn = {
        let mut state = state();
        state.last += 1;
        let turn = state.last;
        state.asked.retain(|a| a.0 != key && there(a.0));
        state.asked.push((key, turn));
        turn
    };
    // Nothing is sent to somebody who does not wait any more.
    let (send, seen) = mpsc::sync_channel(0);
    let work = move || {
        let scene = picture();
        // The window has come again meanwhile and has asked for another one.
        if !state().asked.contains(&(key, turn)) {
            return;
        }
        let program = scene.is_some();
        let changed = look(HWND(key as *mut _), scene);
        if send.send(program).is_err() && changed {
            let found = state().windows.iter().find(|w| w.0 == key).copied();
            found.map(tell);
        }
    };
    let thread = std::thread::Builder::new().name("new_win.below".into());
    thread.spawn(work).ok()?;
    seen.recv_timeout(PATIENCE).ok()
}

/// Shows a window its new glass. False when the window is gone.
fn tell((window, message): (usize, Option<u32>)) -> bool {
    let window = Some(HWND(window as *mut _));
    let all = RDW_INVALIDATE | RDW_ALLCHILDREN;
    match message {
        Some(message) => unsafe { PostMessageW(window, message, WPARAM(0), LPARAM(0)) }.is_ok(),
        None => unsafe { RedrawWindow(window, None, None, all) }.as_bool(),
    }
}

fn there(window: usize) -> bool {
    unsafe { IsWindow(Some(HWND(window as *mut _))) }.as_bool()
}

/// The picture of the desktop, for what no window covers.
pub fn desktop() -> Arc<[Scene]> {
    state().scenes.clone()
}

fn show(key: u64, scenes: Vec<Scene>) {
    let mut state = state();
    state.last += 1;
    state.turn = state.last;
    state.key = Some(key);
    state.scenes = scenes.into();
    // A window that is gone is not asked again.
    state.windows.retain(|&window| tell(window));
    drop(state);
    // The desktop beside a program is in the picture of what is below.
    super::live::stir();
}

/// Shows another picture when the desktop has one. False if nobody could tell.
fn check(changed: Option<SystemTime>) -> bool {
    let Ok(folder) = shell::data_dir() else {
        return false;
    };
    let known = state().key;
    let found = wallpaper::latest(&folder, known, changed);
    if let Ok(Some((key, scenes))) = found {
        show(key, scenes);
        return true;
    }
    found.is_ok()
}

/// Set when Windows says that something about the desktop has changed.
fn signal() -> Option<HANDLE> {
    static SIGNAL: OnceLock<Option<usize>> = OnceLock::new();
    let made = SIGNAL.get_or_init(|| {
        let event = unsafe { CreateEventW(None, false, false, None) };
        event.ok().map(|e| e.0 as usize)
    });
    made.map(|e| HANDLE(e as *mut _))
}

/// The window has to look at the desktop again.
pub fn changed() {
    if let Some(signal) = signal() {
        let _ = unsafe { SetEvent(signal) };
    }
}

/// Keeps the glass of the window up to date. The last known picture is there at
/// once, a newer one follows from a thread that otherwise sleeps. A window with
/// many controls takes a message, or each of them would change at another time.
pub fn follow(window: HWND, message: Option<u32>) {
    if cfg!(test) {
        return;
    }
    state().windows.push((window.0 as usize, message));
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        if let Some((key, scenes)) = shell::data_dir()
            .ok()
            .and_then(|folder| wallpaper::load(&folder).ok())
        {
            show(key, scenes);
        }
        let _ = std::thread::Builder::new()
            .name("new_win.glass".into())
            .spawn(watch);
    });
}

fn watch() {
    unsafe {
        let folder = wallpaper::copies().unwrap_or_default();
        let kinds = FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_FILE_NAME;
        let folder = HSTRING::from(folder.as_path());
        let copies = FindFirstChangeNotificationW(&folder, false, kinds).ok();
        let waits: Vec<_> = signal().into_iter().chain(copies).collect();
        if waits.is_empty() {
            check(None);
            return;
        }
        let (mut changed, mut failed) = (None, 0);
        loop {
            failed = if check(changed) { 0 } else { failed + 1 };
            // Explorer answers about the desktop. It can still be busy with its
            // own start, but it is not asked for ever.
            let mut wait = match failed {
                1..=5 => 2000 << failed,
                _ => INFINITE,
            };
            loop {
                match WaitForMultipleObjects(&waits, false, wait) {
                    WAIT_FAILED => return,
                    WAIT_TIMEOUT => break,
                    _ => {}
                }
                // Windows writes several files and then tells about them.
                (changed, failed) = (Some(SystemTime::now()), 0);
                wait = 300;
                if let Some(copies) = copies {
                    let _ = FindNextChangeNotification(copies);
                }
            }
        }
    }
}

#[cfg(test)]
const PLAIN: Material = Material {
    blur: 24,
    shade: 255,
    stop: [19, 19, 19],
    alpha: 191,
    text: [223, 223, 223],
};

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::*;

    const DISPLAY: RECT = RECT {
        left: 0,
        top: 0,
        right: 640,
        bottom: 320,
    };

    fn scene(area: RECT, color: impl Fn(usize, usize) -> u32) -> Scene {
        let cells = |a: i32, b: i32| ((b - a) as usize).div_ceil(CELL);
        let (width, height) = (cells(area.left, area.right), cells(area.top, area.bottom));
        let pixels = (0..width * height).map(|n| color(n % width, n / width));
        Scene {
            area,
            width,
            height,
            pixels: pixels.collect(),
        }
    }

    fn pane(scenes: &[Scene]) -> Pane {
        let layers = scenes.iter().map(|s| Layer::new(s, &PLAIN, 96));
        Pane(layers.collect(), PLAIN.stop)
    }

    #[test]
    fn a_button_repeats_exactly_the_glass_that_it_covers() {
        let waves = scene(DISPLAY, |x, y| (x * 3 % 256) as u32 | ((y * 5) as u32) << 8);
        let pane = pane(&[waves]);
        for y in [0, 7, 150, 319] {
            let own = || std::iter::repeat(fine(0x40101010));
            let mut row = [0; 640];
            pane.under(&mut row, own(), (0, y));
            for (from, to) in [(0, 1), (3, 47), (100, 101), (593, 640)] {
                let mut part = vec![0; to - from];
                pane.under(&mut part, own(), (from as i32, y));
                assert_eq!(part, row[from..to]);
            }
            assert!(row.iter().all(|p| p >> 24 == 255));
        }
    }

    #[test]
    fn what_lies_below_one_window_is_not_below_the_others() -> windows::core::Result<()> {
        let kind = windows::core::w!("STATIC");
        let (style, extra) = (WS_POPUP, WINDOW_EX_STYLE::default());
        let window = unsafe {
            CreateWindowExW(extra, kind, None, style, 0, 0, 9, 9, None, None, None, None)?
        };
        let color = |window| {
            let mut row = [0; 64];
            pane_for(window, PLAIN, 96).under(&mut row, [[0; 4]; 64], (200, 100));
            assert!(row.iter().all(|p| *p == row[0]));
            row[0]
        };
        let desktop = color(window);
        assert!(!look(window, None));
        assert!(look(window, Some(scene(DISPLAY, |_, _| 0x300000))));
        assert_eq!(color(window), 0xff300000);
        assert_eq!(color(HWND::default()), desktop);
        // Another number, but nobody sees that.
        assert!(!look(
            window,
            Some(scene(DISPLAY, |x, _| 0x300000 + x as u32 % 4))
        ));
        assert!(look(window, Some(scene(DISPLAY, |_, _| 0x003000))));
        assert_eq!(color(window), 0xff003000);
        assert!(look(window, None));
        assert_eq!(color(window), desktop);
        unsafe { DestroyWindow(window) }
    }

    #[test]
    fn a_window_does_not_wait_for_a_late_picture_and_shows_it_afterwards()
    -> windows::core::Result<()> {
        let kind = windows::core::w!("STATIC");
        let (style, extra) = (WS_POPUP, WINDOW_EX_STYLE::default());
        let window = unsafe {
            CreateWindowExW(extra, kind, None, style, 0, 0, 9, 9, None, None, None, None)?
        };
        let red = || Some(scene(DISPLAY, |_, _| 0xff0000));
        let first = |window| shown(window).map(|all| all[0].pixels[0]);
        // Quick ones are there before the window, also when nothing is below.
        assert_eq!(arrive_with(window, red), Some(true));
        assert_eq!(first(window), Some(0xff0000));
        assert_eq!(arrive_with(window, || None), Some(false));
        assert_eq!(first(window), None);
        // The first one is so late that the second is already there.
        state().windows.push((window.0 as usize, Some(CHANGED)));
        let late = |wait: u64, color: u32| {
            let (done, seen) = mpsc::channel::<()>();
            let picture = move || {
                let _done = done;
                std::thread::sleep(Duration::from_millis(wait));
                Some(scene(DISPLAY, |_, _| color))
            };
            let start = std::time::Instant::now();
            assert_eq!(arrive_with(window, picture), None);
            assert!(start.elapsed() < Duration::from_millis(wait));
            seen
        };
        let (old, new) = (late(1500, 0x00ff00), late(700, 0x0000ff));
        let mut msg = MSG::default();
        let told = |msg: &mut MSG| unsafe {
            let of = Some(window);
            PeekMessageW(msg, of, CHANGED, CHANGED, PM_REMOVE).as_bool()
        };
        assert!(!told(&mut msg) && first(window).is_none());
        assert!(new.recv().is_err());
        unsafe {
            assert!(GetMessageW(&mut msg, Some(window), CHANGED, CHANGED).as_bool());
        }
        assert_eq!(first(window), Some(0x0000ff));
        assert!(old.recv().is_err());
        std::thread::sleep(Duration::from_millis(50));
        assert!(!told(&mut msg));
        assert_eq!(first(window), Some(0x0000ff));
        unsafe { DestroyWindow(window) }
    }

    #[test]
    fn a_white_desktop_never_hides_the_faintest_words() {
        let white = pane(&[scene(DISPLAY, |_, _| 0xffffff)]);
        let mut stop = PLAIN
            .stop
            .map(u32::from)
            .map(|v| v * u32::from(PLAIN.alpha) / 255);
        stop.reverse();
        let own = u32::from(PLAIN.alpha) << 24 | stop[2] << 16 | stop[1] << 8 | stop[0];
        let mut row = [0; 64];
        white.under(&mut row, [fine(own); 64], (200, 100));
        for pixel in row {
            let [_, r, g, b] = pixel.to_be_bytes();
            assert!(contrast(PLAIN.text, [r, g, b]) >= 4.5, "{pixel:x}");
        }
        // Darker places keep their order below the limit.
        let light = |v: u32| {
            let grey = pane(&[scene(DISPLAY, |_, _| v * 0x010101)]);
            let mut row = [0; 64];
            grey.under(&mut row, [[0; 4]; 64], (200, 100));
            row.iter().map(|p| p & 255).sum::<u32>()
        };
        assert!(light(20) < light(120) && light(120) < light(250));
        assert_eq!(light(20), 20 * 64);
    }

    #[test]
    fn two_displays_meet_without_a_gap_and_no_picture_still_has_a_colour() {
        let right = RECT {
            left: 640,
            right: 1280,
            ..DISPLAY
        };
        let both = [
            scene(DISPLAY, |_, _| 0x200000),
            scene(right, |_, _| 0x002000),
        ];
        let mut row = [0; 100];
        pane(&both).under(&mut row, [[0; 4]; 100], (600, 400));
        assert_eq!((row[39], row[40]), (0xff200000, 0xff002000));
        let mut row = [0; 2];
        let above = [0x80100000, 0xff123456].map(fine);
        Pane(Rc::new([]), [0x20; 3]).under(&mut row, above, (-5, 0));
        assert_eq!(row[1], 0xff123456);
        assert!([0xff1f0f0f, 0xff201010].contains(&row[0]), "{:x}", row[0]);
    }

    /// The eye takes the average of a few pixels. A step of only half a level
    /// along a line is seen as a stripe.
    #[test]
    fn a_slow_gradient_above_the_glass_has_no_steps() {
        const SIDE: usize = 8;
        let (width, height) = (640, 320);
        for below in [0x000000, 0x202020, 0x808080, 0xffffff] {
            let glass = pane(&[scene(DISPLAY, |_, _| below)]);
            let part = |x: usize, y: usize| (x * 430 / width + y * 594 / height) as f32 / 1024.0;
            let above = |x, y| grey([38.0, 161.0], [22.0, 180.0], part(x, y));
            let mut all = vec![0; width * height];
            for (y, row) in all.chunks_exact_mut(width).enumerate() {
                glass.under(row, (0..).map(|x| above(x, y)), (0, y as i32));
            }
            let light = f32::from(glass.0[0].cells[0][0]);
            for n in 0..width * height / (SIDE * SIDE) {
                let (x, y) = (n * SIDE % width, n * SIDE / width * SIDE);
                let (mut seen, mut exact) = (0.0, 0.0);
                for (x, y) in (0..SIDE * SIDE).map(|n| (x + n % SIDE, y + n / SIDE)) {
                    let [alpha, own, ..] = above(x, y).map(f32::from);
                    seen += (all[y * width + x] & 255) as f32;
                    exact += (own + light * (65280.0 - alpha) / 65280.0) / 256.0;
                }
                let away = (seen - exact).abs() / (SIDE * SIDE) as f32;
                assert!(away < 0.1, "{below:x} at {x}, {y}: {away}");
            }
        }
    }
}
