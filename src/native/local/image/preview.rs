//! Full-resolution, explicitly requested still image. Decode and prepare
//! a smaller raster for large sources before handing them to the window.
use super::*;
use crate::start::paths::Item;
mod film;
mod overview;
mod palette;
pub use film::{Film, Frame};

#[derive(Debug)]
pub struct Picture {
    pub bitmap: Bitmap,
    overview: Option<Bitmap>,
    pub bytes: u64,
    pub modified: Option<SystemTime>,
    pub transparency: bool,
    pub encoding: Encoding,
    /// The strongest colours, 0xRRGGBB. None for a page of a document.
    pub colors: Vec<u32>,
    /// How much of the image is dark, on the left, and light, on the right.
    pub light: Vec<u8>,
    /// How opaque every pixel was before it got the squares behind it.
    alpha: Option<Vec<u8>>,
    /// What comes after this picture, in a file that moves.
    pub film: Option<Film>,
    /// Quarters of a turn to the right.
    turns: u8,
}

impl Picture {
    /// Pixels that Windows drew into a BMP file in memory. `actual` is the
    /// size at 100%, the raster itself has more detail.
    pub(in crate::native::local) fn drawn(
        bytes: &[u8],
        actual: (u32, u32),
        file: &fs::Metadata,
        cancelled: &impl Fn() -> bool,
    ) -> io::Result<Self> {
        let mut bitmap = decode(bytes, "bmp", MAX_SIDE)?;
        bitmap.source = actual;
        let overview = overview::prepare(&bitmap, cancelled)?;
        Ok(Self {
            bitmap,
            overview,
            bytes: file.len(),
            modified: file.modified().ok(),
            transparency: false,
            encoding: Encoding::default(),
            colors: Vec::new(),
            light: Vec::new(),
            alpha: None,
            film: None,
            turns: 0,
        })
    }

    /// A quarter of a turn, only of what is on show.
    pub fn rotate(&mut self, right: bool) -> io::Result<()> {
        self.turn(right)?;
        self.turns = (self.turns + if right { 1 } else { 3 }) % 4;
        Ok(())
    }

    /// The next picture of the film, turned as the one before it.
    pub fn show(&mut self, frame: Frame) -> io::Result<()> {
        self.bitmap = frame.bitmap;
        self.alpha = frame.alpha;
        self.overview = None;
        match self.turns {
            3 => self.turn(false),
            turns => (0..turns).try_for_each(|_| self.turn(true)),
        }
    }

    fn turn(&mut self, right: bool) -> io::Result<()> {
        let (w, h) = (self.bitmap.width as usize, self.bitmap.height as usize);
        // Where a pixel of the new image was before.
        let from = |x: usize, y: usize| match right {
            true => (y, h - 1 - x),
            false => (w - 1 - y, x),
        };
        let mut pixels = buffer(self.bitmap.pixels.len())?;
        let mut alpha = match &self.alpha {
            Some(alpha) => Some(buffer(alpha.len())?),
            None => None,
        };
        let old = self.bitmap.pixels.as_chunks::<4>().0;
        let rows = pixels.as_chunks_mut::<4>().0.chunks_exact_mut(h);
        for (y, row) in rows.enumerate() {
            for (x, pixel) in row.iter_mut().enumerate() {
                let (a, b) = from(x, y);
                *pixel = old[b * w + a];
                if let (Some(new), Some(old)) = (&mut alpha, &self.alpha) {
                    let opaque = old[b * w + a];
                    new[y * h + x] = opaque;
                    // The squares behind the image do not turn.
                    lift(pixel, opaque, square(a, b));
                    lay(pixel, opaque, square(x, y));
                }
            }
        }
        let bitmap = Bitmap {
            source: (self.bitmap.source.1, self.bitmap.source.0),
            width: h as u32,
            height: w as u32,
            pixels,
        };
        self.overview = overview::prepare(&bitmap, &|| false)?;
        self.bitmap = bitmap;
        self.alpha = alpha;
        Ok(())
    }

    /// The image as other programs take it from the clipboard, which know no
    /// transparency: a header and the rows from the bottom, on white.
    pub fn dib(&self) -> io::Result<Vec<u8>> {
        let Bitmap { width, height, .. } = self.bitmap;
        let (w, size) = (width as usize, self.bitmap.pixels.len());
        let mut out = Vec::new();
        out.try_reserve_exact(40 + size)
            .map_err(|_| io::ErrorKind::OutOfMemory)?;
        for value in [40, width, height, 32 << 16 | 1, 0, size as u32, 0, 0, 0, 0] {
            out.extend(value.to_le_bytes());
        }
        let rows = self.bitmap.pixels.chunks_exact(w * 4).enumerate();
        for (y, row) in rows.rev() {
            let start = out.len();
            out.extend_from_slice(row);
            let Some(alpha) = &self.alpha else { continue };
            let pixels = out[start..].as_chunks_mut::<4>().0;
            for (x, pixel) in pixels.iter_mut().enumerate() {
                let opaque = alpha[y * w + x];
                lift(pixel, opaque, square(x, y));
                lay(pixel, opaque, [255; 3]);
            }
        }
        Ok(out)
    }

    /// The share of the pixels that look different, from 0 to 1. Nothing for
    /// images of different sizes. A photo that was saved again has a few steps
    /// of a colour almost everywhere, which nobody can see.
    pub fn differs(&self, other: &Self) -> Option<f64> {
        const SEEN: u8 = 16;
        let size = |b: &Bitmap| (b.source, b.width, b.height);
        if size(&self.bitmap) != size(&other.bitmap) {
            return None;
        }
        let [own, other] = [self, other].map(|p| p.bitmap.pixels.as_chunks::<4>().0);
        let seen = |(a, b): (&[u8; 4], &[u8; 4])| (0..3).any(|n| a[n].abs_diff(b[n]) >= SEEN);
        let count = own.iter().zip(other).filter(|&pair| seen(pair)).count();
        Some(count as f64 / own.len().max(1) as f64)
    }

    /// Only use the overview when both dimensions still shrink. In
    /// particular, never enlarge its pixels to supply a 1:1 view.
    pub fn raster(&self, width: u32, height: u32) -> &Bitmap {
        self.overview
            .as_ref()
            .filter(|b| width <= b.width && height <= b.height)
            .unwrap_or(&self.bitmap)
    }
}

fn extension(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?;
    if ext.len() > 4 {
        return None;
    }
    let ext = ext.to_ascii_lowercase();
    decoder(&ext).map(|_| ext)
}

pub fn can_preview(path: &Path) -> bool {
    extension(path).is_some()
}

impl Listed {
    pub fn picture(&self, cancelled: impl Fn() -> bool) -> io::Result<Picture> {
        check_cancelled(&cancelled)?;
        let ext = extension(self.path()).ok_or(io::ErrorKind::Unsupported)?;
        self.read(|file| prepare(file, &ext, &cancelled))
    }
}

pub fn picture_item(item: &Item, cancelled: impl Fn() -> bool) -> io::Result<Picture> {
    check_cancelled(&cancelled)?;
    let ext = extension(item.path()).ok_or(io::ErrorKind::Unsupported)?;
    read_item(item, |file| prepare(file, &ext, &cancelled))
}

/// A small raster of a file that is known by itself, without its folder.
pub fn thumbnail_item(
    item: &Item,
    edge: u32,
    cancelled: impl Fn() -> bool,
) -> io::Result<Thumbnail> {
    check_cancelled(&cancelled)?;
    let ext = extension(item.path()).ok_or(io::ErrorKind::Unsupported)?;
    read_item(item, |file| {
        let length = file.metadata()?.len();
        load(file, length, &ext, Room::Cover(edge), &cancelled)
    })
}

/// The first picture that lies in a folder, for the folder itself, or that of
/// its first sound or video. A file that is hidden, or that Windows would have
/// to fetch first, is not read.
pub fn cover(folder: &Item, edge: u32, cancelled: impl Fn() -> bool) -> io::Result<Thumbnail> {
    /// Enough for the pictures behind a few documents. The rest is not looked at.
    const SEEN: usize = 256;
    const TRIED: usize = 3;
    const BYTES: u64 = 24 * 1024 * 1024;
    /// An icon would only be a blur.
    const LEAST: u32 = 96;

    folder.verify().map_err(|_| io::ErrorKind::InvalidData)?;
    let mut left = TRIED;
    let mut other = None;
    for child in fs::read_dir(folder.path())?.take(SEEN) {
        check_cancelled(&cancelled)?;
        let child = child?;
        if left == 0 {
            break;
        }
        if other.is_none() && media::kind(&child.path()).is_some() {
            other = Item::enumerated(&child, false).ok();
        }
        if extension(&child.path()).is_none()
            || !child.metadata()?.is_file()
            || !(1..=BYTES).contains(&child.metadata()?.len())
        {
            continue;
        }
        let Ok(item) = Item::enumerated(&child, false) else {
            continue;
        };
        left -= 1;
        match thumbnail_item(&item, edge, &cancelled) {
            Ok(found) if found.bitmap.source.0.min(found.bitmap.source.1) >= LEAST => {
                folder.verify().map_err(|_| io::ErrorKind::InvalidData)?;
                return Ok(found);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => return Err(error),
            _ => {}
        }
    }
    let found = media::cover(&other.ok_or(io::ErrorKind::NotFound)?, edge, &cancelled)?;
    folder.verify().map_err(|_| io::ErrorKind::InvalidData)?;
    Ok(found)
}

fn prepare(file: &File, ext: &str, cancelled: &impl Fn() -> bool) -> io::Result<Picture> {
    let original = file.metadata()?;
    let bytes = read(file, original.len(), ext, cancelled)?;
    let Thumbnail {
        mut bitmap,
        encoding,
    } = draw(&bytes, ext, Room::Within(MAX_SIDE), cancelled)?;
    let (colors, light) = (palette::strongest(&bitmap), palette::light(&bitmap));
    let alpha = matte(&mut bitmap, cancelled)?;
    let overview = overview::prepare(&bitmap, cancelled)?;
    check_cancelled(cancelled)?;
    let current = file.metadata()?;
    if original.len() != current.len() || original.modified().ok() != current.modified().ok() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Picture {
        bitmap,
        overview,
        bytes: original.len(),
        modified: original.modified().ok(),
        transparency: alpha.is_some(),
        encoding,
        colors,
        light,
        alpha,
        film: Film::new(bytes, ext),
        turns: 0,
    })
}

/// The colour behind a transparent place of an image.
fn square(x: usize, y: usize) -> [u16; 3] {
    if ((x / 12) ^ (y / 12)) & 1 == 0 {
        [0x31, 0x28, 0x27]
    } else {
        [0x40, 0x37, 0x36]
    }
}

fn share(opaque: u8, ground: u16) -> u8 {
    (((255 - u16::from(opaque)) * ground + 127) / 255) as u8
}

/// Puts a premultiplied pixel on a ground.
fn lay(pixel: &mut [u8; 4], opaque: u8, ground: [u16; 3]) {
    for (channel, ground) in pixel[..3].iter_mut().zip(ground) {
        *channel = channel.saturating_add(share(opaque, ground));
    }
    pixel[3] = 255;
}

/// Takes the ground away again.
fn lift(pixel: &mut [u8; 4], opaque: u8, ground: [u16; 3]) {
    for (channel, ground) in pixel[..3].iter_mut().zip(ground) {
        *channel = channel.saturating_sub(share(opaque, ground));
    }
}

// Keep the gallery's alpha intact. Only the full image is composited
// in place for a direct top-down DIB blit, including during pan and zoom.
fn matte(bitmap: &mut Bitmap, cancelled: &impl Fn() -> bool) -> io::Result<Option<Vec<u8>>> {
    let all = bitmap.pixels.as_chunks_mut::<4>().0;
    if all.iter().all(|pixel| pixel[3] == 255) {
        return Ok(None);
    }
    let mut alpha = buffer(all.len())?;
    let width = bitmap.width as usize;
    let rows = all
        .chunks_exact_mut(width)
        .zip(alpha.chunks_exact_mut(width));
    for (y, (row, kept)) in rows.enumerate() {
        if y.is_multiple_of(32) {
            check_cancelled(cancelled)?;
        }
        for (x, (pixel, kept)) in row.iter_mut().zip(kept).enumerate() {
            *kept = pixel[3];
            if pixel[3] != 255 {
                lay(pixel, *kept, square(x, y));
            }
        }
    }
    Ok(Some(alpha))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture() -> Picture {
        // Two by three pixels, premultiplied, the last ones transparent.
        let mut bitmap = Bitmap {
            source: (2, 3),
            width: 2,
            height: 3,
            pixels: [
                [1, 0, 0, 255],
                [2, 0, 0, 255],
                [3, 0, 0, 255],
                [4, 0, 0, 255],
                [0, 0, 100, 128],
                [0, 0, 0, 0],
            ]
            .concat(),
        };
        let alpha = matte(&mut bitmap, &|| false).unwrap();
        Picture {
            bitmap,
            overview: None,
            bytes: 0,
            modified: None,
            transparency: alpha.is_some(),
            encoding: Encoding::default(),
            colors: Vec::new(),
            light: Vec::new(),
            alpha,
            film: None,
            turns: 0,
        }
    }

    #[test]
    fn four_turns_bring_the_same_pixels_back() {
        let first = picture();
        let mut turned = picture();
        turned.rotate(true).unwrap();
        assert_eq!((turned.bitmap.width, turned.bitmap.source), (3, (3, 2)));
        // The lower left corner has become the upper left one.
        assert_eq!(turned.bitmap.pixels[8..11], [1, 0, 0]);
        for _ in 0..3 {
            turned.rotate(true).unwrap();
        }
        assert_eq!(turned.bitmap.pixels, first.bitmap.pixels);
        turned.rotate(false).unwrap();
        turned.rotate(true).unwrap();
        assert_eq!(turned.bitmap.pixels, first.bitmap.pixels);
    }

    #[test]
    fn a_copy_starts_from_the_bottom_and_has_white_behind_it() {
        let dib = picture().dib().unwrap();
        assert_eq!(dib.len(), 40 + 24);
        assert_eq!(dib[..12], [40, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0]);
        // Half of a red and nothing at all, then the rows above them.
        assert_eq!(dib[40..48], [127, 127, 227, 255, 255, 255, 255, 255]);
        assert_eq!(dib[56..60], [1, 0, 0, 255]);
    }
}
