//! Bounded local image reads. Decode from memory on the worker so that WIC
//! cannot reopen an unverified name or discover a codec by file association.
mod copies;
mod encoding;
mod preview;
mod vector;
use super::*;
use crate::{
    files::{Entry, FolderOrigin, ImageFormat, Listing},
    native::shell::Apartment,
};
pub use copies::{Wanted, as_png, copied};
pub use encoding::{Depth, Encoding};
pub use preview::{Film, Frame, Picture, can_preview, cover, picture_item, thumbnail_item};
use std::io::Read;
use windows::{
    Win32::{
        Graphics::{
            Gdi::{BI_BITFIELDS, BI_COMPRESSION},
            Imaging::*,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, CoCreateInstance, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
            StructuredStorage::{PROPVARIANT, PropVariantClear, PropVariantToUInt16},
        },
        UI::Shell::SHCreateMemStream,
    },
    core::{GUID, PCWSTR, w},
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

/// The size that a picture gets.
#[derive(Clone, Copy)]
pub enum Room {
    /// Neither side is longer.
    Within(u32),
    /// The shorter side fills a square, unless too much would be cut off.
    Cover(u32),
    /// Half as wide and high.
    Half,
}

impl Room {
    /// The longest side of a picture that is large enough.
    pub fn longest(self, (w, h): (u32, u32)) -> u32 {
        match self {
            Self::Cover(edge) if covers((w, h), (1, 1)) => {
                let long = u64::from(edge) * u64::from(w.max(h));
                long.div_ceil(w.min(h).into()) as u32
            }
            Self::Within(edge) | Self::Cover(edge) => edge,
            Self::Half => w.max(h).div_ceil(2),
        }
    }
}

/// Whether the middle of a picture can fill a place. No more than a third of it
/// is cut off, as from a photo of 3:2 in a square. Others are shown whole.
pub fn covers((w, h): (u32, u32), (wide, high): (u32, u32)) -> bool {
    let (a, b) = (
        u64::from(w) * u64::from(high),
        u64::from(h) * u64::from(wide),
    );
    0 < a.min(b) && 2 * a.max(b) <= 3 * a.min(b)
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
        ImageFormat::WebP => (CLSID_WICWebpDecoder, &[b"RIFF"]),
        // Text has no signature. `vector` reads it.
        ImageFormat::Svg => (GUID::zeroed(), &[b""]),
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

fn read(
    mut file: &File,
    length: u64,
    ext: &str,
    cancelled: &impl Fn() -> bool,
) -> io::Result<Vec<u8>> {
    if !(1..=MAX_BYTES).contains(&length) || decoder(ext).is_none() {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let mut bytes = buffer(length as usize)?;
    for chunk in bytes.chunks_mut(256 * 1024) {
        check_cancelled(cancelled)?;
        file.read_exact(chunk)?;
    }
    Ok(bytes)
}

fn load(
    file: &File,
    length: u64,
    ext: &str,
    room: Room,
    cancelled: &impl Fn() -> bool,
) -> io::Result<Thumbnail> {
    draw(&read(file, length, ext, cancelled)?, ext, room, cancelled)
}

fn draw(
    bytes: &[u8],
    ext: &str,
    room: Room,
    cancelled: &impl Fn() -> bool,
) -> io::Result<Thumbnail> {
    check_cancelled(cancelled)?;
    let (bitmap, turned) = upright(bytes, ext, room)?;
    check_cancelled(cancelled)?;
    Ok(Thumbnail {
        bitmap,
        encoding: Encoding {
            turned,
            ..Encoding::read(bytes, ext)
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

fn number(about: &IWICMetadataQueryReader, name: PCWSTR) -> Option<u16> {
    unsafe {
        let mut value = PROPVARIANT::default();
        let number = about
            .GetMetadataByName(name, &mut value)
            .and_then(|()| PropVariantToUInt16(&value));
        let _ = PropVariantClear(&mut value);
        number.ok()
    }
}

fn jpeg_orientation(frame: &IWICBitmapFrameDecode) -> Option<u16> {
    let about = unsafe { frame.GetMetadataQueryReader() }.ok()?;
    number(&about, w!("/app1/ifd/{ushort=274}"))
}

/// The same number in a block of Exif that Windows does not read by itself.
fn exif_orientation(exif: &[u8]) -> Option<u16> {
    let tiff = exif.strip_prefix(b"Exif\0\0").unwrap_or(exif);
    let little = match tiff.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let short = |at: usize| {
        let bytes = *tiff.get(at..)?.first_chunk()?;
        Some(if little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    };
    let bytes = *tiff.get(4..)?.first_chunk()?;
    let first = if little {
        u32::from_le_bytes(bytes)
    } else {
        u32::from_be_bytes(bytes)
    };
    let first = (first as usize).checked_add(2)?;
    (0..usize::from(short(first - 2)?))
        .map(|n| first + n * 12)
        .find(|&at| short(at) == Some(274))
        .and_then(|at| short(at + 8))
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
    Ok(upright(data, extension, Room::Within(edge))?.0)
}

fn broken(_: image_webp::DecodingError) -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn factory() -> io::Result<IWICImagingFactory> {
    Ok(unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }?)
}

/// Never looks for a codec by the contents.
///
/// # Safety
/// The data must outlive the decoder and all that comes from it.
unsafe fn open(
    factory: &IWICImagingFactory,
    clsid: &GUID,
    data: &[u8],
) -> io::Result<IWICBitmapDecoder> {
    unsafe {
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(data)?;
        let decoder: IWICBitmapDecoder = CoCreateInstance(clsid, None, CLSCTX_INPROC_SERVER)?;
        decoder.Initialize(&stream, WICDecodeMetadataCacheOnDemand)?;
        Ok(decoder)
    }
}

fn premultiplied(
    factory: &IWICImagingFactory,
    source: &IWICBitmapSource,
) -> io::Result<IWICFormatConverter> {
    unsafe {
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            source,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        Ok(converter)
    }
}

/// Windows has a decoder for these only with an extension from its store. Of
/// moving pictures this is the first one.
fn webp(factory: &IWICImagingFactory, data: &[u8]) -> io::Result<(IWICBitmap, Option<u16>)> {
    let mut decoder = image_webp::WebPDecoder::new(io::Cursor::new(data)).map_err(broken)?;
    decoder.set_memory_limit(MAX_BYTES as usize);
    let (w, h) = decoder.dimensions();
    fit(w, h, MAX_SIDE)?;
    let (format, each) = match decoder.has_alpha() {
        true => (&GUID_WICPixelFormat32bppRGBA, 4),
        false => (&GUID_WICPixelFormat24bppRGB, 3),
    };
    let mut pixels = buffer((w * h * each) as usize)?;
    decoder.read_image(&mut pixels).map_err(broken)?;
    let exif = decoder.exif_metadata().ok().flatten();
    let picture = unsafe { factory.CreateBitmapFromMemory(w, h, format, w * each, &pixels) }?;
    Ok((picture, exif.and_then(|exif| exif_orientation(&exif))))
}

/// The picture as it should be seen, and how the file has it turned.
fn upright(data: &[u8], extension: &str, room: Room) -> io::Result<(Bitmap, u16)> {
    let (clsid, signatures) = decoder(extension).ok_or(io::ErrorKind::Unsupported)?;
    if !signatures.iter().any(|s| data.starts_with(s)) || data.len() as u64 > MAX_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let _apartment = Apartment::enter()?;
    if clsid == GUID::zeroed() {
        return Ok((super::guarded(|| vector::draw(data, room))?, 0));
    }
    // The input slice outlives stream, decoder, frame and all transforms.
    // Only read operations are used. Output size and stride are bounded.
    unsafe {
        let factory = factory()?;
        let (mut tag, mut w, mut h) = (0, 0, 0);
        let frame: IWICBitmapSource = if clsid == CLSID_WICWebpDecoder {
            let (picture, turned) = super::guarded(|| webp(&factory, data))?;
            tag = turned.unwrap_or(1);
            picture.into()
        } else {
            let frame = open(&factory, &clsid, data)?.GetFrame(0)?;
            if clsid == CLSID_WICJpegDecoder {
                tag = jpeg_orientation(&frame).unwrap_or(1);
            }
            frame.into()
        };
        frame.GetSize(&mut w, &mut h)?;
        let (mut width, mut height) = fit(w, h, room.longest((w, h)))?;
        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(&frame, width, height, WICBitmapInterpolationModeFant)?;
        let converter = premultiplied(&factory, &scaler.into())?;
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

/// A PNG file of a picture from the clipboard, which is a BMP file without its
/// first 14 bytes.
pub fn png(dib: &[u8]) -> io::Result<Vec<u8>> {
    let number = |at: usize| {
        let bytes = dib.get(at..at + 4).ok_or(io::ErrorKind::InvalidData)?;
        Ok::<_, io::Error>(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    };
    let (header, bits, packed, used) = (number(0)?, number(12)? >> 16, number(16)?, number(32)?);
    // Where the colours of the pixels are in 16 or 32 bits.
    let masks = match (header, BI_COMPRESSION(packed)) {
        (40, BI_BITFIELDS) => 12,
        _ => 0,
    };
    let colours = match (used, bits) {
        (0, 1..=8) => 1 << bits,
        _ => used,
    };
    let before = u64::from(header) + masks + u64::from(colours) * 4;
    if header < 40 || before > dib.len() as u64 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut file = Vec::with_capacity(14 + dib.len());
    file.extend(b"BM");
    for value in [14 + dib.len() as u32, 0, 14 + before as u32] {
        file.extend(value.to_le_bytes());
    }
    file.extend(dib);
    let _apartment = Apartment::enter()?;
    // The file outlives everything that reads it.
    unsafe {
        let factory = factory()?;
        let decoder = open(&factory, &CLSID_WICBmpDecoder, &file)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        fit(w, h, MAX_SIDE)?;
        encoded(&frame)
    }
}

/// A PNG file of a picture that was drawn. Without a transparent pixel the file
/// knows no transparency.
pub fn png_of(image: &Bitmap) -> io::Result<Vec<u8>> {
    let solid = image.pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
    let format = match solid {
        true => GUID_WICPixelFormat32bppBGR,
        false => GUID_WICPixelFormat32bppPBGRA,
    };
    let _apartment = Apartment::enter()?;
    unsafe {
        let factory = factory()?;
        let (w, h) = (image.width, image.height);
        let bitmap = factory.CreateBitmapFromMemory(w, h, &format, w * 4, &image.pixels)?;
        encoded(&bitmap)
    }
}

fn encoded(picture: &IWICBitmapSource) -> io::Result<Vec<u8>> {
    unsafe {
        let out = SHCreateMemStream(None).ok_or(io::ErrorKind::OutOfMemory)?;
        let encoder: IWICBitmapEncoder =
            CoCreateInstance(&CLSID_WICPngEncoder, None, CLSCTX_INPROC_SERVER)?;
        encoder.Initialize(&out, WICBitmapEncoderNoCache)?;
        let mut page = None;
        encoder.CreateNewFrame(&mut page, std::ptr::null_mut())?;
        let page = page.ok_or(io::ErrorKind::Other)?;
        page.Initialize(None)?;
        page.WriteSource(picture, std::ptr::null())?;
        page.Commit()?;
        encoder.Commit()?;
        let mut about = STATSTG::default();
        out.Stat(&mut about, STATFLAG_NONAME)?;
        let mut png = buffer(about.cbSize as usize)?;
        out.Seek(0, STREAM_SEEK_SET, None)?;
        let mut read = 0;
        let len = png.len() as u32;
        out.Read(png.as_mut_ptr().cast(), len, Some(&mut read))
            .ok()?;
        if read != len {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(png)
    }
}

/// A picture that another file carries. Its name is unknown, only its beginning
/// tells what it is.
pub(crate) fn carried(file: &[u8], edge: u32) -> io::Result<Bitmap> {
    let is = |ext: &&str| {
        decoder(ext).is_some_and(|(_, signatures)| signatures.iter().any(|s| file.starts_with(s)))
    };
    let known = ["jpg", "png", "gif", "bmp", "webp"].into_iter().find(is);
    decode(file, known.ok_or(io::ErrorKind::Unsupported)?, edge)
}

/// A PNG file from memory, not larger than this.
pub fn of_png(png: &[u8], edge: u32) -> io::Result<Bitmap> {
    decode(png, "png", edge)
}

/// The same picture for programs that know no PNG and no transparency: a
/// header and the rows from the bottom, on white.
pub fn dib_of_png(png: &[u8]) -> io::Result<Vec<u8>> {
    let image = of_png(png, MAX_SIDE)?;
    let size = image.pixels.len();
    let mut out = Vec::new();
    out.try_reserve_exact(40 + size)
        .map_err(|_| io::ErrorKind::OutOfMemory)?;
    let (width, height) = (image.width, image.height);
    for value in [40, width, height, 32 << 16 | 1, 0, size as u32, 0, 0, 0, 0] {
        out.extend(value.to_le_bytes());
    }
    for row in image.pixels.chunks_exact(width as usize * 4).rev() {
        for &[b, g, r, a] in row.as_chunks::<4>().0 {
            let white = |c: u8| c.saturating_add(255 - a);
            out.extend([white(b), white(g), white(r), 255]);
        }
    }
    Ok(out)
}

/// Whether the name is one of a picture that `wallpaper` can read.
pub fn named(path: &Path) -> bool {
    let ext = path.extension().and_then(|v| v.to_str()).unwrap_or("");
    ImageFormat::from_extension(&ext.to_ascii_lowercase()).is_some()
}

/// The desktop background. Windows keeps its own copy as a JPEG file without
/// an extension.
pub fn wallpaper(path: &Path) -> io::Result<Bitmap> {
    of_file(path, THUMBNAIL_EDGE)
}

/// A small picture of a file for a list. Only from a fixed disk of this PC: a
/// share can keep the reader waiting, and a file in the cloud would be fetched.
pub fn small(path: &Path, edge: u32) -> io::Result<Bitmap> {
    if !named(path) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    super::validate_file(path)?;
    of_file(path, edge)
}

fn of_file(path: &Path, edge: u32) -> io::Result<Bitmap> {
    let file = File::open(path)?;
    let ext = path.extension().and_then(|v| v.to_str()).unwrap_or("jpg");
    let ext = ext.to_ascii_lowercase();
    let room = Room::Within(edge);
    Ok(load(&file, file.metadata()?.len(), &ext, room, &|| false)?.bitmap)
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
        let room = Room::Cover(edge);
        load(file, length, entry.extension(), room, &cancelled)
    })
}

#[cfg(test)]
mod tests;
