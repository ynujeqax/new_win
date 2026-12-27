//! A copy of a picture in another format or size. It has the colours of the
//! file, but not what the camera wrote about the place and the time.
use super::*;
use crate::start::paths::Item;
use windows::{
    Win32::System::{
        Com::StructuredStorage::{IPropertyBag2, PROPBAG2},
        Variant::VARIANT,
    },
    core::PWSTR,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    Jpeg,
    Png,
    /// Half as wide and high. A JPEG file stays one.
    Half,
}

impl Wanted {
    pub const ALL: [Self; 3] = [Self::Jpeg, Self::Png, Self::Half];

    /// Whether a file with this name is a picture that such a copy makes sense
    /// of. A drawing has no size of its own, and an icon has several.
    pub fn suits(self, path: &Path) -> bool {
        let format = format(path);
        match self {
            Self::Jpeg => !matches!(format, None | Some(ImageFormat::Icon | ImageFormat::Jpeg)),
            Self::Png => !matches!(format, None | Some(ImageFormat::Icon | ImageFormat::Png)),
            Self::Half => !matches!(format, None | Some(ImageFormat::Icon | ImageFormat::Svg)),
        }
    }

    /// The extension that the copy of a file gets.
    pub fn extension(self, path: &Path) -> &'static str {
        match (self, format(path)) {
            (Self::Jpeg, _) | (Self::Half, Some(ImageFormat::Jpeg)) => "jpg",
            _ => "png",
        }
    }
}

fn format(path: &Path) -> Option<ImageFormat> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    ImageFormat::from_extension(&ext)
}

/// The bytes of the new file, and how wide and high the copy is. Of a file with
/// several pictures this is the first one.
pub fn copied(item: &Item, wanted: Wanted) -> io::Result<(Vec<u8>, (u32, u32))> {
    let ext = item.path().extension().and_then(|v| v.to_str());
    let ext = ext.unwrap_or_default().to_ascii_lowercase();
    let jpeg = wanted.extension(item.path()) == "jpg";
    let room = match wanted {
        Wanted::Half => Room::Half,
        _ => Room::Within(MAX_SIDE),
    };
    read_item(item, |file| {
        let data = read(file, file.metadata()?.len(), &ext, &|| false)?;
        // Nobody can tell what is wrong inside, only that it is no picture.
        let (picture, _) = upright(&data, &ext, room).map_err(|e| match e.kind() {
            io::ErrorKind::OutOfMemory => e,
            _ => io::ErrorKind::Unsupported.into(),
        })?;
        let size = (picture.width, picture.height);
        let _apartment = Apartment::enter()?;
        // The data outlives everything that reads it.
        let file = unsafe { written(picture, jpeg, colours(&data, &ext).as_deref()) }?;
        Ok((file, size))
    })
}

/// The bytes of a PNG file.
pub fn as_png(picture: Bitmap) -> io::Result<Vec<u8>> {
    let _apartment = Apartment::enter()?;
    unsafe { written(picture, false, None) }
}

/// The profile that tells what the colours of the file are. One for ink or for
/// shades of grey says nothing about the red, green and blue of the copy.
fn colours(data: &[u8], ext: &str) -> Option<Vec<u8>> {
    let (clsid, _) = decoder(ext)?;
    let profile = if clsid == CLSID_WICWebpDecoder {
        image_webp::WebPDecoder::new(io::Cursor::new(data))
            .ok()?
            .icc_profile()
            .ok()??
    } else if clsid == GUID::zeroed() {
        return None;
    } else {
        // The data outlives the decoder.
        unsafe {
            let factory = factory().ok()?;
            let frame = open(&factory, &clsid, data).ok()?.GetFrame(0).ok()?;
            let mut found = [Some(factory.CreateColorContext().ok()?)];
            let mut count = 0;
            frame.GetColorContexts(&mut found, &mut count).ok()?;
            let context = found[0].take().filter(|_| count > 0)?;
            if context.GetType().ok()? != WICColorContextProfile {
                return None;
            }
            // Without room it only tells the length.
            count = 0;
            let _ = context.GetProfileBytes(&mut [], &mut count);
            let mut profile = buffer(count as usize).ok()?;
            context.GetProfileBytes(&mut profile, &mut count).ok()?;
            profile
        }
    };
    (profile.get(16..20) == Some(b"RGB ")).then_some(profile)
}

/// Call it in an apartment.
unsafe fn written(mut picture: Bitmap, jpeg: bool, profile: Option<&[u8]>) -> io::Result<Vec<u8>> {
    /// Hardly to be told apart from the original, at a third of its size.
    const QUALITY: f32 = 0.92;
    let (w, h) = (picture.width, picture.height);
    let solid = picture
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .all(|p| p[3] == 255);
    if jpeg && !solid {
        // JPEG knows no clear places. They become white, as on paper.
        for pixel in picture.pixels.as_chunks_mut::<4>().0 {
            let clear = 255 - pixel[3];
            pixel[..3]
                .iter_mut()
                .for_each(|c| *c = c.saturating_add(clear));
        }
    }
    let (from, to) = match solid || jpeg {
        true => (&GUID_WICPixelFormat32bppBGR, &GUID_WICPixelFormat24bppBGR),
        false => (
            &GUID_WICPixelFormat32bppPBGRA,
            &GUID_WICPixelFormat32bppBGRA,
        ),
    };
    let encoder = match jpeg {
        true => &CLSID_WICJpegEncoder,
        false => &CLSID_WICPngEncoder,
    };
    unsafe {
        let factory = factory()?;
        let source = factory.CreateBitmapFromMemory(w, h, from, w * 4, &picture.pixels)?;
        // It has its own copy of them.
        drop(picture);
        let converter = factory.CreateFormatConverter()?;
        let (dither, palette) = (WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom);
        converter.Initialize(&source, to, dither, None, 0.0, palette)?;
        let out = SHCreateMemStream(None).ok_or(io::ErrorKind::OutOfMemory)?;
        let encoder: IWICBitmapEncoder = CoCreateInstance(encoder, None, CLSCTX_INPROC_SERVER)?;
        encoder.Initialize(&out, WICBitmapEncoderNoCache)?;
        let (mut page, mut options) = (None, None::<IPropertyBag2>);
        encoder.CreateNewFrame(&mut page, &mut options)?;
        let page = page.ok_or(io::ErrorKind::Other)?;
        if let Some(options) = options.as_ref().filter(|_| jpeg) {
            let quality = PROPBAG2 {
                pstrName: PWSTR(w!("ImageQuality").0.cast_mut()),
                ..Default::default()
            };
            options.Write(1, &quality, &VARIANT::from(QUALITY))?;
        }
        page.Initialize(options.as_ref())?;
        page.SetSize(w, h)?;
        page.SetPixelFormat(&mut to.clone())?;
        if let Some(profile) = profile {
            let context = factory.CreateColorContext()?;
            context.InitializeFromMemory(profile)?;
            page.SetColorContexts(&[Some(context)])?;
        }
        page.WriteSource(&converter, std::ptr::null())?;
        page.Commit()?;
        encoder.Commit()?;
        let mut about = STATSTG::default();
        out.Stat(&mut about, STATFLAG_NONAME)?;
        let mut file = buffer(about.cbSize as usize)?;
        out.Seek(0, STREAM_SEEK_SET, None)?;
        let (mut read, len) = (0, file.len() as u32);
        out.Read(file.as_mut_ptr().cast(), len, Some(&mut read))
            .ok()?;
        if read != len {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(file)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::images;
    use super::*;
    use crate::start::paths::Query;

    /// Two rows: red, green that lets half through, clear.
    fn sample() -> Bitmap {
        let row = [[0, 0, 255, 255], [0, 128, 0, 128], [0; 4]];
        Bitmap {
            source: (3, 2),
            width: 3,
            height: 2,
            pixels: [row, row].as_flattened().as_flattened().to_vec(),
        }
    }

    fn near(a: &[u8], b: [u8; 4]) -> bool {
        a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 3)
    }

    #[test]
    fn a_copy_keeps_clear_places_and_the_meaning_of_its_colours() -> io::Result<()> {
        let _apartment = Apartment::enter()?;
        let folder = std::env::var_os("SystemRoot").unwrap();
        let profile = r"System32\spool\drivers\color\sRGB Color Space Profile.icm";
        let profile = fs::read(Path::new(&folder).join(profile))?;
        let png = unsafe { written(sample(), false, Some(&profile)) }?;
        assert_eq!(decode(&png, "png", 9)?.pixels, sample().pixels);
        assert_eq!(colours(&png, "png").as_ref(), Some(&profile));
        assert_eq!(colours(images::PNG, "png"), None);

        // Large areas, because JPEG mixes the colours of neighbours.
        let mut large = sample();
        (large.width, large.height) = (48, 16);
        large.pixels = (0..48 * 16)
            .flat_map(|n| sample().pixels[n % 48 / 16 * 4..][..4].to_vec())
            .collect();
        let jpeg = unsafe { written(large, true, Some(&profile)) }?;
        assert_eq!(colours(&jpeg, "jpg").as_ref(), Some(&profile));
        let seen = decode(&jpeg, "jpg", 48)?;
        let at = |x: usize| &seen.pixels[(8 * 48 + x) * 4..][..4];
        assert!(near(at(4), [0, 0, 255, 255]), "{:?}", at(4));
        assert!(near(at(24), [127, 255, 127, 255]), "{:?}", at(24));
        assert!(near(at(44), [255; 4]), "{:?}", at(44));
        Ok(())
    }

    #[test]
    fn a_copy_of_a_photo_stands_upright() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("nw-copied-{}.jpg", std::process::id()));
        fs::write(&path, images::jpeg(Some(6)))?;
        let item = Query::parse(path.to_str().unwrap());
        let item = item.unwrap().unwrap().resolve().unwrap();
        for (wanted, ext, size) in [
            (Wanted::Half, "jpg", (8, 12)),
            (Wanted::Png, "png", (16, 24)),
        ] {
            assert_eq!(wanted.extension(&path), ext);
            let (file, told) = copied(&item, wanted)?;
            let (picture, tag) = upright(&file, ext, Room::Within(99))?;
            assert_eq!((told, picture.source, tag), (size, size, 0));
            // The light end of the greys is still where it was.
            let grey = |x: u32, y: u32| picture.pixels[((y * size.0 + x) * 4) as usize];
            let (top, bottom) = (grey(0, 0), grey(0, size.1 - 1));
            assert!(top < bottom, "{top} {bottom}");
        }
        fs::remove_file(path)
    }

    #[test]
    fn only_a_picture_that_changes_gets_a_copy() {
        let suits = |name: &str| Wanted::ALL.map(|wanted| wanted.suits(Path::new(name)));
        assert_eq!(suits("a.JPEG"), [false, true, true]);
        assert_eq!(suits("a.png"), [true, false, true]);
        assert_eq!(suits("a.webp"), [true; 3]);
        assert_eq!(suits("a.svg"), [true, true, false]);
        for name in ["a.ico", "a.txt", "png"] {
            assert_eq!(suits(name), [false; 3], "{name}");
        }
    }
}
