//! One picture out of a video, for a tile. The player is not needed for it.
use super::{wave::Platform, *};
use std::sync::TryLockError;
use windows::{
    Win32::{
        Media::MediaFoundation::*,
        System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear},
    },
    core::GUID,
};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// A video that gives no picture for longer has none.
const PATIENCE: Duration = Duration::from_secs(5);
/// Where to look, in hundredths of the length. Many videos begin in the dark.
/// The picture comes from the nearest whole one before that place.
const PLACES: [i64; 3] = [10, 35, 70];
/// A long video is looked at in its first minutes, this much for a hundredth.
const FARTHEST: i64 = 6 * 10_000_000;

/// The picture is no larger than this. One video at a time is read, because the
/// decoder of a large one takes much memory.
pub(super) fn still(
    item: &Item,
    edge: u32,
    cancelled: impl Fn() -> bool,
) -> io::Result<image::Thumbnail> {
    static ONE: Mutex<()> = Mutex::new(());
    let (_, mime) = format(item.path()).ok_or_else(refused)?;
    let _alone = loop {
        image::check_cancelled(&cancelled)?;
        match ONE.try_lock() {
            Ok(guard) => break guard,
            Err(TryLockError::Poisoned(guard)) => break guard.into_inner(),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    let bitmap = read_item(item, |file| {
        apartment()?;
        let _platform = Platform::start()?;
        guarded(|| unsafe { read(file, mime, edge, &cancelled) })
    })?;
    Ok(image::Thumbnail {
        bitmap,
        encoding: image::Encoding::default(),
    })
}

/// Media Foundation has to be started.
unsafe fn read(
    file: &File,
    mime: &str,
    edge: u32,
    cancelled: &impl Fn() -> bool,
) -> io::Result<image::Bitmap> {
    unsafe {
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 1)?;
        let attributes = attributes.ok_or_else(refused)?;
        // It converts the colours and makes the picture small.
        attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        let reader = wave::reader(file, mime, Some(&attributes), VIDEO)?;
        let native = reader.GetNativeMediaType(VIDEO, 0)?;
        let halves = |value: u64| ((value >> 32) as u32, value as u32);
        let (coded, high) = halves(native.GetUINT64(&MF_MT_FRAME_SIZE)?);
        let shape = native.GetUINT64(&MF_MT_PIXEL_ASPECT_RATIO).map(halves);
        let (over, under) = shape.ok().filter(|s| s.0 > 0 && s.1 > 0).unwrap_or((1, 1));
        let wide = (u64::from(coded) * u64::from(over) / u64::from(under)) as u32;
        let longest = wide.max(high);
        if wide == 0 || high == 0 || longest > 16384 || edge == 0 {
            return Err(refused());
        }
        let edge = longest.min(edge);
        let side = |n: u32| (n * edge / longest).max(1);
        let (width, height) = (side(wide), side(high));
        let wanted = MFCreateMediaType()?;
        wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        wanted.SetUINT64(
            &MF_MT_FRAME_SIZE,
            u64::from(width) << 32 | u64::from(height),
        )?;
        wanted.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
        reader.SetCurrentMediaType(VIDEO, None, &wanted)?;
        let current = reader.GetCurrentMediaType(VIDEO)?;
        if halves(current.GetUINT64(&MF_MT_FRAME_SIZE)?) != (width, height) {
            return Err(refused());
        }
        let row = width as usize * 4;
        let below = current
            .GetUINT32(&MF_MT_DEFAULT_STRIDE)
            .is_ok_and(|stride| (stride as i32) < 0);
        let length = wave::length(&reader).unwrap_or(0);
        let start = Instant::now();
        let mut found = None;
        for place in PLACES.map(|share| share * (length / 100).min(FARTHEST)) {
            let mut place = PROPVARIANT::from(place);
            // From a stream that cannot move the first picture is taken.
            let moved = reader.SetCurrentPosition(&GUID::zeroed(), &place);
            let _ = PropVariantClear(&mut place);
            let Some(mut pixels) = next(&reader, row * height as usize, start, cancelled)? else {
                break;
            };
            if below {
                let rows: Vec<_> = pixels.chunks_exact(row).rev().collect();
                pixels = rows.concat();
            }
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel[3] = 255;
            }
            let seen = !dark(&pixels);
            found = Some(pixels);
            if seen || moved.is_err() || length == 0 {
                break;
            }
        }
        let bitmap = image::Bitmap {
            source: (wide, high),
            width,
            height,
            pixels: found.ok_or_else(refused)?,
        };
        let turned = native.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0);
        Ok(upright(bitmap, turned))
    }
}

/// The next picture as the reader gives it, or nothing at the end.
unsafe fn next(
    reader: &IMFSourceReader,
    size: usize,
    start: Instant,
    cancelled: &impl Fn() -> bool,
) -> io::Result<Option<Vec<u8>>> {
    loop {
        image::check_cancelled(cancelled)?;
        if start.elapsed() > PATIENCE {
            return Ok(None);
        }
        let (mut flags, mut sample) = (0, None);
        unsafe {
            reader.ReadSample(VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample))?;
            if let Some(sample) = sample {
                let buffer = sample.ConvertToContiguousBuffer()?;
                let (mut data, mut length) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut data, None, Some(&mut length))?;
                let pixels = std::slice::from_raw_parts(data, length as usize);
                let pixels = pixels.get(..size).map(<[u8]>::to_vec);
                buffer.Unlock()?;
                return Ok(Some(pixels.ok_or(io::ErrorKind::InvalidData)?));
            }
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            return Ok(None);
        }
    }
}

/// Nothing can be made out on it.
fn dark(pixels: &[u8]) -> bool {
    let bright = |p: &&[u8; 4]| p[..3].iter().any(|&c| c > 48);
    let all = pixels.as_chunks::<4>().0;
    all.iter().filter(bright).count() < all.len() / 50
}

/// A phone writes only how it was held.
fn upright(old: image::Bitmap, degrees: u32) -> image::Bitmap {
    let (w, h) = (old.width as usize, old.height as usize);
    let from = old.pixels.as_chunks::<4>().0;
    // Where a pixel of the new picture was before.
    let place = |x: usize, y: usize| match degrees {
        90 => (h - 1 - x) * w + y,
        180 => (h - 1 - y) * w + w - 1 - x,
        _ => x * w + w - 1 - y,
    };
    let (width, height, source) = match degrees {
        90 | 270 => (h, w, (old.source.1, old.source.0)),
        180 => (w, h, old.source),
        _ => return old,
    };
    let pixels = (0..height)
        .flat_map(|y| (0..width).flat_map(move |x| from[place(x, y)]))
        .collect();
    image::Bitmap {
        source,
        width: width as u32,
        height: height as u32,
        pixels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_of_a_phone_stands_upright() {
        // A B C
        // D E F
        let pixel = |n: u8| [n, n, n, 255];
        let turned = |degrees| {
            let old = image::Bitmap {
                source: (30, 20),
                width: 3,
                height: 2,
                pixels: b"ABCDEF".iter().flat_map(|&n| pixel(n)).collect(),
            };
            let new = upright(old, degrees);
            let seen: String = new
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| p[0] as char)
                .collect();
            (new.width, new.height, new.source, seen)
        };
        assert_eq!(turned(0), (3, 2, (30, 20), "ABCDEF".into()));
        assert_eq!(turned(90), (2, 3, (20, 30), "DAEBFC".into()));
        assert_eq!(turned(180), (3, 2, (30, 20), "FEDCBA".into()));
        assert_eq!(turned(270), (2, 3, (20, 30), "CFBEAD".into()));
    }
}
