//! Bounded local image reads. Decode from memory on the worker so that WIC
//! cannot reopen an unverified name or discover a codec by file association.
mod encoding;
mod preview;
use super::*;
use crate::{
    files::{Entry, FolderOrigin, ImageFormat, Listing},
    native::shell::Apartment,
};
pub use encoding::{Depth, Encoding};
pub use preview::{Picture, can_preview, picture_item, thumbnail_item};
use std::io::Read;
use windows::{
    Win32::{
        Graphics::Imaging::*,
        System::Com::{
            CLSCTX_INPROC_SERVER, CoCreateInstance,
            StructuredStorage::{PROPVARIANT, PropVariantClear, PropVariantToUInt16},
        },
    },
    core::{GUID, w},
};

const MAX_BYTES: u64 = 64 * 1024 * 1024;
// Enough for the 61 megapixels of current cameras, 240 MiB while shown.
const MAX_PIXELS: u64 = 60 * 1024 * 1024;
const MAX_SIDE: u32 = 16_384;
pub const THUMBNAIL_EDGE: u32 = 512;

/// Tightly packed top-down premultiplied BGRA. No COM interface, path or
/// handle leaves the worker thread.
#[derive(Debug)]
pub struct Bitmap {
    pub source: (u32, u32),
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Debug)]
pub struct Thumbnail {
    pub bitmap: Bitmap,
    pub encoding: Encoding,
}

fn decoder(extension: &str) -> Option<(GUID, &'static [&'static [u8]])> {
    Some(match ImageFormat::from_extension(extension)? {
        ImageFormat::Png => (CLSID_WICPngDecoder, &[b"\x89PNG\r\n\x1a\n"]),
        ImageFormat::Jpeg => (CLSID_WICJpegDecoder, &[b"\xff\xd8\xff"]),
        ImageFormat::Bmp => (CLSID_WICBmpDecoder, &[b"BM"]),
        ImageFormat::Gif => (CLSID_WICGifDecoder, &[b"GIF87a", b"GIF89a"]),
        ImageFormat::Tiff => (CLSID_WICTiffDecoder, &[b"II*\0", b"MM\0*"]),
        ImageFormat::Icon => (CLSID_WICIcoDecoder, &[b"\0\0\x01\0"]),
    })
}

fn buffer(len: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(len)
        .map_err(|_| io::ErrorKind::OutOfMemory)?;
    bytes.resize(len, 0);
    Ok(bytes)
}

pub(super) fn check_cancelled(cancelled: &impl Fn() -> bool) -> io::Result<()> {
    if cancelled() {
        Err(io::ErrorKind::Interrupted.into())
    } else {
        Ok(())
    }
}

fn load(
    mut file: &File,
    length: u64,
    ext: &str,
    edge: u32,
    cancelled: &impl Fn() -> bool,
) -> io::Result<Thumbnail> {
    if !(1..=MAX_BYTES).contains(&length) || decoder(ext).is_none() {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let mut bytes = buffer(length as usize)?;
    for chunk in bytes.chunks_mut(256 * 1024) {
        check_cancelled(cancelled)?;
        file.read_exact(chunk)?;
    }
    check_cancelled(cancelled)?;
    let (bitmap, turned) = upright(&bytes, ext, edge)?;
    check_cancelled(cancelled)?;
    Ok(Thumbnail {
        bitmap,
        encoding: Encoding {
            turned,
            ..Encoding::read(&bytes, ext)
        },
    })
}

pub fn supported(entry: &Entry) -> bool {
    !entry.link
        && !entry.folder
        && matches!(entry.size, Some(1..=MAX_BYTES))
        && entry.modified.is_some()
        && decoder(entry.extension()).is_some()
}

fn fit(w: u32, h: u32, edge: u32) -> io::Result<(u32, u32)> {
    let longest = w.max(h);
    if w == 0
        || h == 0
        || edge == 0
        || longest > MAX_SIDE
        || u64::from(w) * u64::from(h) > MAX_PIXELS
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let scale = |d: u32| ((d * edge.min(longest) + longest / 2) / longest).max(1);
    Ok((scale(w), scale(h)))
}

fn jpeg_orientation(frame: &IWICBitmapFrameDecode) -> Option<u16> {
    unsafe {
        let reader = frame.GetMetadataQueryReader().ok()?;
        let mut value = PROPVARIANT::default();
        let tag = reader
            .GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut value)
            .and_then(|()| PropVariantToUInt16(&value));
        let _ = PropVariantClear(&mut value);
        tag.ok()
    }
}

fn transform(tag: u16) -> WICBitmapTransformOptions {
    match tag {
        2 => WICBitmapTransformFlipHorizontal,
        3 => WICBitmapTransformRotate180,
        4 => WICBitmapTransformFlipVertical,
        5 => WICBitmapTransformOptions(
            WICBitmapTransformFlipVertical.0 | WICBitmapTransformRotate90.0,
        ),
        6 => WICBitmapTransformRotate90,
        7 => WICBitmapTransformOptions(
            WICBitmapTransformFlipHorizontal.0 | WICBitmapTransformRotate90.0,
        ),
        8 => WICBitmapTransformRotate270,
        _ => WICBitmapTransformRotate0,
    }
}

fn decode(data: &[u8], extension: &str, edge: u32) -> io::Result<Bitmap> {
    Ok(upright(data, extension, edge)?.0)
}

/// The picture as it should be seen, and how the file has it turned.
fn upright(data: &[u8], extension: &str, edge: u32) -> io::Result<(Bitmap, u16)> {
    let (clsid, signatures) = decoder(extension).ok_or(io::ErrorKind::Unsupported)?;
    if !signatures.iter().any(|s| data.starts_with(s)) || data.len() as u64 > MAX_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let _apartment = Apartment::enter()?;
    // The input slice outlives stream, decoder, frame and all transforms.
    // Only read operations are used. Output size and stride are bounded.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(data)?;
        let decoder: IWICBitmapDecoder = CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER)?;
        decoder.Initialize(&stream, WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        let (mut width, mut height) = fit(w, h, edge)?;
        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(&frame, width, height, WICBitmapInterpolationModeFant)?;
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let tag = if clsid == CLSID_WICJpegDecoder {
            jpeg_orientation(&frame).unwrap_or(1)
        } else {
            1
        };
        let tag = if (2..=8).contains(&tag) { tag } else { 0 };
        let mut pixels = buffer((width * height * 4) as usize)?;
        if tag != 0 {
            // WIC requests individual pixels while rotating. Buffer only the
            // scaled result to avoid repeatedly decoding the original rows.
            let scaled = factory.CreateBitmapFromSource(&converter, WICBitmapCacheOnLoad)?;
            let rotator = factory.CreateBitmapFlipRotator()?;
            rotator.Initialize(&scaled, transform(tag))?;
            if tag >= 5 {
                std::mem::swap(&mut width, &mut height);
                std::mem::swap(&mut w, &mut h);
            }
            rotator.CopyPixels(std::ptr::null(), width * 4, &mut pixels)?;
        } else {
            converter.CopyPixels(std::ptr::null(), width * 4, &mut pixels)?;
        }
        let bitmap = Bitmap {
            source: (w, h),
            width,
            height,
            pixels,
        };
        Ok((bitmap, tag))
    }
}

/// Whether the name is one of a picture that `wallpaper` can read.
pub fn named(path: &Path) -> bool {
    let ext = path.extension().and_then(|v| v.to_str()).unwrap_or("");
    ImageFormat::from_extension(&ext.to_ascii_lowercase()).is_some()
}

/// The desktop background. Windows keeps its own copy as a JPEG file without
/// an extension.
pub fn wallpaper(path: &Path) -> io::Result<Bitmap> {
    let file = File::open(path)?;
    let ext = path.extension().and_then(|v| v.to_str()).unwrap_or("jpg");
    let ext = ext.to_ascii_lowercase();
    Ok(
        load(&file, file.metadata()?.len(), &ext, THUMBNAIL_EDGE, &|| {
            false
        })?
        .bitmap,
    )
}

/// Read from the exact row shown by the gallery and recheck after decode.
pub fn thumbnail(
    folder: &Path,
    listing: &Listing,
    source: usize,
    edge: u32,
    cancelled: impl Fn() -> bool,
) -> io::Result<Bitmap> {
    Ok(thumbnail_with_info(folder, listing, source, edge, cancelled)?.bitmap)
}

/// Preserve the source declarations alongside the reduced raster. The
/// pixel format of the display surface is not the file's bit depth.
pub fn thumbnail_with_info(
    folder: &Path,
    listing: &Listing,
    source: usize,
    edge: u32,
    cancelled: impl Fn() -> bool,
) -> io::Result<Thumbnail> {
    let entry = listing
        .entries
        .get(source)
        .ok_or(io::ErrorKind::InvalidInput)?;
    if !supported(entry)
        || !(1..=THUMBNAIL_EDGE).contains(&edge)
        || !matches!(listing.origin, FolderOrigin::Local(_))
        || Path::new(&entry.name).file_name() != Some(entry.name.as_os_str())
    {
        return Err(io::ErrorKind::Unsupported.into());
    }
    check_cancelled(&cancelled)?;
    let target = Listed::new(folder, listing, source).ok_or(io::ErrorKind::InvalidInput)?;
    target.read(|file| {
        let length = file.metadata()?.len();
        load(file, length, entry.extension(), edge, &cancelled)
    })
}

#[cfg(test)]
mod tests;
