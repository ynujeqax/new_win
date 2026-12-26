//! The picture on the desktop as Windows places it on every display, small
//! enough to be blurred at once. Nothing is read from the screen.
use super::{
    local::image::{self, Bitmap},
    session_mutex::SessionMutex,
    shell::{Apartment, folder, take_string},
};
use crate::storage::replace;
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    time::SystemTime,
};
use windows::{
    Win32::{
        Foundation::RECT,
        System::Com::{CLSCTX_ALL, CoCreateInstance},
        UI::Shell::*,
    },
    core::PCWSTR,
};

/// One pixel of a scene stands for a square with this side on the display.
pub const CELL: usize = 8;
const FILE: &str = "wallpaper.v1";
const MAGIC: &[u8] = b"new_win.wallpaper.1\n";
const LIMIT: usize = 16;

/// A display and what lies on it behind the windows.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub area: RECT,
    pub width: usize,
    pub height: usize,
    /// 0xRRGGBB, the upper row first.
    pub pixels: Vec<u32>,
}

/// What the scenes are made from. Another key means that they are out of date.
#[derive(Debug, PartialEq)]
pub struct Sources {
    displays: Vec<(RECT, PathBuf)>,
    position: DESKTOP_WALLPAPER_POSITION,
    /// 0xRRGGBB, where the picture leaves room.
    color: u32,
}

/// Windows writes its own copy of the picture here at each change.
pub fn copies() -> io::Result<PathBuf> {
    let roaming = folder(&FOLDERID_RoamingAppData)?;
    Ok(roaming.join("Microsoft\\Windows\\Themes"))
}

fn stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let about = fs::metadata(path).ok()?;
    Some((about.len(), about.modified().ok()?))
}

impl Sources {
    pub fn read() -> io::Result<Self> {
        let _sta = Apartment::enter()?;
        let mut result = unsafe {
            let desktop: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)?;
            let mut displays = Vec::new();
            for n in 0..desktop.GetMonitorDevicePathCount()?.min(LIMIT as u32) {
                let name = take_string(desktop.GetMonitorDevicePathAt(n)?)?;
                let name = windows::core::HSTRING::from(name.as_os_str());
                // A display that is known but not connected has no place.
                let Ok(area) = desktop.GetMonitorRECT(PCWSTR(name.as_ptr())) else {
                    continue;
                };
                if area.left < area.right && area.top < area.bottom {
                    let path = desktop.GetWallpaper(PCWSTR(name.as_ptr()));
                    let path = path.and_then(|p| take_string(p)).unwrap_or_default();
                    displays.push((area, path.into()));
                }
            }
            let [r, g, b, _] = desktop.GetBackgroundColor()?.0.to_le_bytes();
            Self {
                displays,
                position: desktop.GetPosition()?,
                color: u32::from_be_bytes([0, r, g, b]),
            }
        };
        // A check looks at another picture without a change of the desktop.
        if cfg!(feature = "test-profile")
            && let Some(picture) = std::env::var_os("NEW_WIN_TEST_WALLPAPER")
        {
            // A small text file names the picture, so that it can change later.
            let named = fs::read_to_string(&picture).map(|s| s.trim().into());
            let picture: PathBuf = named.unwrap_or_else(|_| picture.into());
            result
                .displays
                .iter_mut()
                .for_each(|d| d.1.clone_from(&picture));
        }
        Ok(result)
    }

    pub fn key(&self) -> u64 {
        let mut hash = DefaultHasher::new();
        for (area, path) in &self.displays {
            [area.left, area.top, area.right, area.bottom].hash(&mut hash);
            (path, stamp(path)).hash(&mut hash);
        }
        (self.position.0, self.color).hash(&mut hash);
        hash.finish()
    }

    /// Takes as long as Windows needs to decode the pictures.
    pub fn render(&self) -> Vec<Scene> {
        let mut known: Vec<(&Path, Option<Bitmap>)> = Vec::new();
        for (_, path) in &self.displays {
            if !known.iter().any(|(p, _)| p == path) {
                let own = || image::wallpaper(&copies().ok()?.join("TranscodedWallpaper")).ok();
                let picture = match path.as_os_str().is_empty() {
                    true => None,
                    false => image::wallpaper(path).ok().or_else(own),
                };
                known.push((path, picture));
            }
        }
        let all = self.displays.iter().map(|d| d.0).reduce(|a, b| RECT {
            left: a.left.min(b.left),
            top: a.top.min(b.top),
            right: a.right.max(b.right),
            bottom: a.bottom.max(b.bottom),
        });
        let find = |path: &Path| known.iter().find(|(p, _)| *p == path)?.1.as_ref();
        let displays = self.displays.iter().zip(all.iter().cycle());
        displays
            .map(|((area, path), all)| scene(*area, *all, find(path), self.position, self.color))
            .collect()
    }
}

/// Where the picture begins on the display and how much it is enlarged.
fn placed(
    area: RECT,
    all: RECT,
    size: (f64, f64),
    position: DESKTOP_WALLPAPER_POSITION,
) -> ([f64; 2], [f64; 2]) {
    let side = |a: i32, b: i32| f64::from(b - a);
    let around = if position == DWPOS_SPAN { all } else { area };
    let (w, h) = (
        side(around.left, around.right),
        side(around.top, around.bottom),
    );
    let (x, y) = (w / size.0, h / size.1);
    let scale = match position {
        DWPOS_STRETCH => [x, y],
        DWPOS_FIT => [x.min(y); 2],
        DWPOS_FILL | DWPOS_SPAN => [x.max(y); 2],
        _ => [1.0; 2],
    };
    let from = match position {
        DWPOS_TILE => [0.0; 2],
        _ => [
            (w - size.0 * scale[0]) / 2.0 - side(around.left, area.left),
            (h - size.1 * scale[1]) / 2.0 - side(around.top, area.top),
        ],
    };
    (from, scale)
}

fn scene(
    area: RECT,
    all: RECT,
    picture: Option<&Bitmap>,
    position: DESKTOP_WALLPAPER_POSITION,
    color: u32,
) -> Scene {
    /// Samples of a cell along one side.
    const FINE: usize = 4;
    let cells = |a: i32, b: i32| ((b - a) as usize).div_ceil(CELL);
    let (width, height) = (cells(area.left, area.right), cells(area.top, area.bottom));
    let mut pixels = vec![color; width * height];
    let Some(picture) = picture else {
        return Scene {
            area,
            width,
            height,
            pixels,
        };
    };
    let size = [picture.source.0, picture.source.1].map(f64::from);
    let (from, scale) = placed(area, all, (size[0], size[1]), position);
    // The column or the row of the picture under each sample.
    let line = |n: usize, axis: usize, kept: u32| -> Vec<Option<usize>> {
        let at = |i: usize| {
            let place = (i as f64 + 0.5) * (CELL / FINE) as f64;
            let mut v = (place - from[axis]) / scale[axis];
            if position == DWPOS_TILE {
                v = v.rem_euclid(size[axis]);
            }
            let inside = (0.0..size[axis]).contains(&v);
            inside.then(|| ((v * f64::from(kept) / size[axis]) as usize).min(kept as usize - 1))
        };
        (0..n * FINE).map(at).collect()
    };
    let (columns, rows) = (
        line(width, 0, picture.width),
        line(height, 1, picture.height),
    );
    let ground = color.to_le_bytes().map(u32::from);
    for (n, pixel) in pixels.iter_mut().enumerate() {
        let (x, y) = (n % width * FINE, n / width * FINE);
        let mut sum = [0; 3];
        for row in &rows[y..y + FINE] {
            for column in &columns[x..x + FINE] {
                let part = row.zip(*column).map(|(r, c)| {
                    let at = (r * picture.width as usize + c) * 4;
                    <[u8; 4]>::try_from(&picture.pixels[at..at + 4]).unwrap_or_default()
                });
                let [b, g, r, a] = part.unwrap_or_default().map(u32::from);
                for (sum, (own, below)) in sum.iter_mut().zip([b, g, r].into_iter().zip(ground)) {
                    *sum += own + below * (255 - a) / 255;
                }
            }
        }
        let count = (FINE * FINE) as u32;
        let [b, g, r] = sum.map(|v| ((v + count / 2) / count).min(255));
        *pixel = r << 16 | g << 8 | b;
    }
    Scene {
        area,
        width,
        height,
        pixels,
    }
}

fn encode(key: u64, scenes: &[Scene]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend(key.to_le_bytes());
    out.extend((scenes.len() as u32).to_le_bytes());
    for scene in scenes {
        let area = scene.area;
        for side in [area.left, area.top, area.right, area.bottom] {
            out.extend(side.to_le_bytes());
        }
        for pixel in &scene.pixels {
            out.extend(&pixel.to_le_bytes()[..3]);
        }
    }
    out
}

fn decode(bytes: &[u8]) -> Option<(u64, Vec<Scene>)> {
    let mut rest = bytes.strip_prefix(MAGIC)?;
    let mut take = |n: usize| rest.split_off(..n);
    let key = u64::from_le_bytes(take(8)?.try_into().ok()?);
    let count = u32::from_le_bytes(take(4)?.try_into().ok()?) as usize;
    let mut scenes = Vec::new();
    for _ in 0..count.min(LIMIT) {
        let mut side = || Some(i32::from_le_bytes(take(4)?.try_into().ok()?));
        let area = RECT {
            left: side()?,
            top: side()?,
            right: side()?,
            bottom: side()?,
        };
        let cells = |a: i32, b: i32| {
            let side = usize::try_from(b.checked_sub(a)?).ok()?;
            (1..=32_768).contains(&side).then(|| side.div_ceil(CELL))
        };
        let width = cells(area.left, area.right)?;
        let height = cells(area.top, area.bottom)?;
        let pixels = take(width * height * 3)?;
        let pixels = pixels.as_chunks().0.iter();
        let pixels = pixels.map(|&[b, g, r]| u32::from_be_bytes([0, r, g, b]));
        scenes.push(Scene {
            area,
            width,
            height,
            pixels: pixels.collect(),
        });
    }
    Some((key, scenes))
}

/// Another picture than the known one, if the desktop has it. All new_win hear of
/// a change together, and it is enough when one of them asks Windows and decodes.
pub fn latest(
    folder: &Path,
    known: Option<u64>,
    changed: Option<SystemTime>,
) -> io::Result<Option<(u64, Vec<Scene>)>> {
    // Without a turn every one makes the picture for itself.
    let _turn = SessionMutex::acquire("Local\\new_win.wallpaper", 3000);
    let file = folder.join(FILE);
    let now = SystemTime::now();
    // The time of the file says when somebody looked at the desktop.
    let looked = fs::metadata(&file).and_then(|about| about.modified()).ok();
    let mut saved = load(folder).ok();
    let fresh = changed.is_some_and(|c| looked.is_some_and(|at| (c..=now).contains(&at)));
    if !fresh || saved.is_none() {
        let sources = Sources::read()?;
        let key = sources.key();
        saved = saved.filter(|(made, _)| *made == key);
        if saved.is_none() {
            let scenes = sources.render();
            // Without the file the next window only opens later with it.
            let _ = save(folder, key, &scenes);
            saved = Some((key, scenes));
        }
        let kept = fs::File::options().write(true).open(&file);
        let _ = kept.and_then(|file| file.set_modified(now));
    }
    Ok(saved.filter(|(key, _)| known != Some(*key)))
}

/// The scenes that some new_win made last, and the key of their sources.
pub fn load(directory: &Path) -> io::Result<(u64, Vec<Scene>)> {
    decode(&fs::read(directory.join(FILE))?).ok_or_else(|| ErrorKind::InvalidData.into())
}

pub fn save(directory: &Path, key: u64, scenes: &[Scene]) -> io::Result<()> {
    fs::create_dir_all(directory)?;
    replace(&directory.join(FILE), &encode(key, scenes))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DISPLAY: RECT = RECT {
        left: 0,
        top: 0,
        right: 160,
        bottom: 80,
    };

    /// The left half is red, the right half is green.
    fn halves(width: u32, height: u32) -> Bitmap {
        let pixels = (0..width * height).flat_map(|n| match n % width < width / 2 {
            true => [0, 0, 255, 255],
            false => [0, 255, 0, 255],
        });
        Bitmap {
            source: (width, height),
            width,
            height,
            pixels: pixels.collect(),
        }
    }

    #[test]
    fn a_picture_lies_as_windows_places_it() {
        let look = |size: (u32, u32), position, at: (usize, usize)| {
            let picture = halves(size.0, size.1);
            let scene = scene(DISPLAY, DISPLAY, Some(&picture), position, 0x0000ff);
            assert_eq!((scene.width, scene.height), (20, 10));
            scene.pixels[at.1 * scene.width + at.0]
        };
        let (red, green, blue) = (0xff0000, 0x00ff00, 0x0000ff);
        // A square leaves room at the sides, is cut or is stretched.
        assert_eq!(look((40, 40), DWPOS_FIT, (4, 5)), blue);
        assert_eq!(look((40, 40), DWPOS_FIT, (5, 0)), red);
        assert_eq!(look((40, 40), DWPOS_FIT, (15, 9)), blue);
        assert_eq!(look((40, 40), DWPOS_FILL, (0, 0)), red);
        assert_eq!(look((40, 40), DWPOS_FILL, (19, 9)), green);
        assert_eq!(look((40, 40), DWPOS_STRETCH, (9, 0)), red);
        assert_eq!(look((40, 40), DWPOS_STRETCH, (10, 9)), green);
        assert_eq!(look((32, 16), DWPOS_CENTER, (8, 4)), red);
        assert_eq!(look((32, 16), DWPOS_CENTER, (7, 4)), blue);
        assert_eq!(look((32, 16), DWPOS_CENTER, (11, 5)), green);
        assert_eq!(look((32, 16), DWPOS_CENTER, (11, 6)), blue);
        assert_eq!(look((32, 16), DWPOS_TILE, (4, 9)), red);
        assert_eq!(look((32, 16), DWPOS_TILE, (6, 0)), green);
    }

    #[test]
    fn one_picture_spans_two_displays_and_none_leaves_the_colour() {
        let right = RECT {
            left: 160,
            right: 320,
            ..DISPLAY
        };
        let all = RECT {
            right: 320,
            ..DISPLAY
        };
        let picture = halves(64, 16);
        for (area, color) in [(DISPLAY, 0xff0000), (right, 0x00ff00)] {
            let scene = scene(area, all, Some(&picture), DWPOS_SPAN, 0);
            assert!(scene.pixels.iter().all(|&p| p == color));
        }
        let scene = scene(right, all, None, DWPOS_FILL, 0x102030);
        assert!(scene.pixels.iter().all(|&p| p == 0x102030));
        let bytes = encode(7, std::slice::from_ref(&scene));
        assert_eq!(decode(&bytes), Some((7, vec![scene])));
        assert_eq!(decode(&bytes[..bytes.len() - 1]), None);
        assert_eq!(decode(b"another file"), None);
    }

    #[test]
    fn one_look_at_the_desktop_is_enough_for_all() {
        let folder = std::env::temp_dir().join(format!("nw-look-{}", std::process::id()));
        let scene = scene(DISPLAY, DISPLAY, None, DWPOS_FILL, 0x102030);
        save(&folder, 7, &[scene]).unwrap();
        let before = SystemTime::now() - std::time::Duration::from_secs(9);
        let key = |known, changed| {
            let next = latest(&folder, known, changed);
            next.map(|next| next.map(|(key, _)| key))
        };
        // Somebody has looked after the change.
        assert_eq!(key(None, Some(before)).unwrap(), Some(7));
        assert_eq!(key(Some(7), Some(before)).unwrap(), None);
        // The file is older than the change, or nobody knows. There is no
        // desktop on a build server.
        if let Ok(own) = key(Some(7), Some(SystemTime::now())) {
            assert!(own.is_some());
            assert_eq!(key(own, None).unwrap(), None);
            assert_eq!(key(None, Some(before)).unwrap(), own);
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_desktop_of_this_computer_can_be_read() {
        // There is no desktop on a build server.
        let Ok(sources) = Sources::read() else { return };
        assert_eq!(sources.key(), sources.key());
        for scene in sources.render() {
            assert_eq!(scene.pixels.len(), scene.width * scene.height);
        }
    }
}
