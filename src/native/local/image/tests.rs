use super::*;

#[path = "../../../../tests/fixtures/images.rs"]
pub(super) mod images;
use crate::start::paths::Query;
use images::PNG;

#[test]
fn explicit_pictures_use_the_verified_file_and_release_it_even_after_cancellation() -> io::Result<()>
{
    let root = std::env::temp_dir().join(format!("nw-image-preview-{}", std::process::id()));
    fs::create_dir(&root)?;
    let path = root.join("Фото.PnG");
    fs::write(&path, PNG)?;
    let listing = Listing::read(&root, || false)?;
    let row = Listed::new(&root, &listing, 0).unwrap();
    let link = Query::parse(path.to_str().unwrap())
        .unwrap()
        .unwrap()
        .resolve()
        .unwrap();
    let a = row.picture(|| false)?;
    let b = picture_item(&link, || false)?;
    assert_eq!(a.bytes, PNG.len() as u64);
    assert!(a.transparency && b.transparency);
    assert_eq!(a.bitmap.pixels, [24, 20, 147, 255]);
    assert_eq!(a.bitmap.pixels, b.bitmap.pixels);
    assert_eq!(
        thumbnail(&root, &listing, 0, 512, || false)?.pixels,
        [0, 0, 128, 128]
    );
    for n in 1..=6 {
        let calls = std::cell::Cell::new(0);
        let rejected = row.picture(|| {
            calls.set(calls.get() + 1);
            calls.get() == n
        });
        assert_eq!(rejected.unwrap_err().kind(), io::ErrorKind::Interrupted);
    }
    fs::rename(&path, root.join("old.png"))?;
    fs::write(&path, PNG)?;
    assert!(row.picture(|| false).is_err());
    assert!(picture_item(&link, || false).is_err());
    fs::remove_dir_all(root)
}

#[test]
fn preview_keeps_full_oriented_pixels_and_limits_reads_before_decoding() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("nw-image-limit-{}", std::process::id()));
    fs::create_dir(&root)?;
    let path = root.join("Фото.jPEG");
    let picture = || -> io::Result<Picture> {
        let listing = Listing::read(&root, || false)?;
        Listed::new(&root, &listing, 0).unwrap().picture(|| false)
    };
    fs::write(&path, images::jpeg(Some(6)))?;
    let img = picture()?;
    assert_eq!(img.bitmap.source, (16, 24));
    assert_eq!((img.bitmap.width, img.bitmap.height), img.bitmap.source);
    assert!(!img.transparency);
    fs::write(&path, PNG)?;
    assert_eq!(picture().unwrap_err().kind(), io::ErrorKind::InvalidData);
    fs::File::create(&path)?.set_len(MAX_BYTES + 1)?;
    assert_eq!(picture().unwrap_err().kind(), io::ErrorKind::Unsupported);
    fs::write(&path, [])?;
    assert_eq!(picture().unwrap_err().kind(), io::ErrorKind::Unsupported);
    assert!(can_preview(&path));
    assert!(!can_preview(&path.with_extension("png.exe")));
    fs::remove_dir_all(root)
}

fn blue_bmp() -> Vec<u8> {
    let mut b = vec![0; 54];
    b[..2].copy_from_slice(b"BM");
    b[2] = 78;
    b[10] = 54;
    b[14] = 40;
    b[18] = 4;
    b[22] = 2;
    b[26] = 1;
    b[28] = 24;
    for _ in 0..8 {
        b.extend([255, 0, 0]);
    }
    b
}

#[test]
fn built_in_decoders_keep_aspect_alpha_and_channel_order() -> io::Result<()> {
    let p = decode(PNG, "png", 512)?;
    assert_eq!((p.width, p.height), (1, 1));
    assert_eq!(p.pixels, [0, 0, 128, 128]);
    let jpeg = images::jpeg(None);
    for ext in ["jpg", "jpeg", "jfif", "jpe"] {
        let b = decode(&jpeg, ext, 16)?;
        assert_eq!((b.width, b.height), (16, 11));
        assert_eq!(&b.pixels[..4], [144, 144, 144, 255]);
    }
    let b = decode(&blue_bmp(), "bmp", 2)?;
    assert_eq!(b.source, (4, 2));
    assert_eq!((b.width, b.height), (2, 1));
    assert_eq!(b.pixels, [255, 0, 0, 255, 255, 0, 0, 255]);
    Ok(())
}

#[test]
fn gif_and_icons_show_their_first_picture() -> io::Result<()> {
    let gif =
        b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
    // An icon stores its picture as an ordinary PNG after a 22-byte header.
    let mut icon = b"\0\0\x01\0\x01\0\x01\x01\0\0\x01\0\x20\0".to_vec();
    icon.extend((PNG.len() as u32).to_le_bytes());
    icon.extend(22u32.to_le_bytes());
    icon.extend(PNG);
    for (data, ext) in [(&gif[..], "gif"), (&icon[..], "ico")] {
        assert!(can_preview(Path::new(&format!("photo.{ext}"))));
        let image = decode(data, ext, 20)?;
        assert_eq!((image.source, image.pixels.len()), ((1, 1), 4), "{ext}");
        assert!(decode(PNG, ext, 20).is_err());
        assert_eq!(Encoding::read(data, ext), Encoding::default());
    }
    Ok(())
}

#[test]
fn a_web_picture_keeps_its_colours_and_transparency() -> io::Result<()> {
    use image_webp::{ColorType, WebPEncoder};
    let file = |pixels: &[u8], kind| {
        let mut out = Vec::new();
        WebPEncoder::new(&mut out)
            .encode(pixels, 2, 1, kind)
            .unwrap();
        out
    };
    let image = decode(&file(&[255, 0, 0, 0, 0, 255], ColorType::Rgb8), "webp", 20)?;
    assert_eq!((image.source, image.width), ((2, 1), 2));
    assert_eq!(image.pixels, [0, 0, 255, 255, 255, 0, 0, 255]);
    let clear = file(&[255, 0, 0, 128, 0, 0, 255, 0], ColorType::Rgba8);
    assert_eq!(
        decode(&clear, "webp", 20)?.pixels,
        [0, 0, 128, 128, 0, 0, 0, 0]
    );
    // One pixel as cameras and web pages have it, with losses.
    let lossy = b"RIFF\x22\0\0\0WEBPVP8 \x16\0\0\0\x30\x01\0\x9d\x01\x2a\x01\0\x01\0\x0e\xc0\xfe\x25\xa4\0\x03\x70\0\0\0\0";
    assert_eq!(decode(lossy, "webp", 20)?.source, (1, 1));
    assert!(decode(&clear[..clear.len() - 9], "webp", 20).is_err());
    assert!(decode(PNG, "webp", 20).is_err());
    assert!(can_preview(Path::new("photo.WebP")) && can_preview(Path::new("mark.svg")));
    Ok(())
}

#[test]
fn a_web_photo_stands_as_the_camera_was_held() -> io::Result<()> {
    use image_webp::{ColorType, WebPEncoder};
    let little = b"II*\0\x08\0\0\0\x02\0\x0f\x01\x02\0\x01\0\0\0A\0\0\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
    let big = b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    for exif in [&little[..], big] {
        let mut file = Vec::new();
        let mut encoder = WebPEncoder::new(&mut file);
        encoder.set_exif_metadata(exif.to_vec());
        encoder
            .encode(&[255, 0, 0, 0, 0, 255], 2, 1, ColorType::Rgb8)
            .unwrap();
        let (image, turned) = upright(&file, "webp", Room::Within(20))?;
        assert_eq!((turned, image.source), (6, (1, 2)));
        assert_eq!(image.pixels, [0, 0, 255, 255, 255, 0, 0, 255]);
        for end in 0..exif.len() {
            exif_orientation(&exif[..end]);
        }
    }
    // The first list lies outside of the block.
    assert_eq!(exif_orientation(b"II*\0\xff\xff\xff\xff"), None);
    Ok(())
}

#[test]
fn filter_only_image_suffixes_do_not_enable_decoding_or_metadata() {
    let jpeg = images::jpeg(None);
    for ext in ["heic", "heif", "avif", "jxl"] {
        assert!(!can_preview(Path::new(&format!("photo.{ext}"))), "{ext}");
        assert_eq!(
            decode(&jpeg, ext, 20).unwrap_err().kind(),
            io::ErrorKind::Unsupported,
            "{ext}"
        );
        assert_eq!(Encoding::read(&jpeg, ext), Encoding::default(), "{ext}");
    }
}

#[test]
fn jpeg_orientation_keeps_correct_dimensions_and_block_order() -> io::Result<()> {
    let expected = [
        [1, 2, 3, 4, 5, 6],
        [3, 2, 1, 6, 5, 4],
        [6, 5, 4, 3, 2, 1],
        [4, 5, 6, 1, 2, 3],
        [1, 4, 2, 5, 3, 6],
        [4, 1, 5, 2, 6, 3],
        [6, 3, 5, 2, 4, 1],
        [3, 6, 2, 5, 1, 4],
    ];
    for tag in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, u16::MAX] {
        let jpeg = images::jpeg(Some(tag));
        let (b, turned) = upright(&jpeg, "jpg", Room::Within(512))?;
        assert_eq!(turned, if (2..=8).contains(&tag) { tag } else { 0 });
        let swapped = (5..=8).contains(&tag);
        assert_eq!(b.source, if swapped { (16, 24) } else { (24, 16) });
        assert_eq!((b.width, b.height), b.source);
        let cols = b.width as usize / 8;
        let order = std::array::from_fn::<_, 6, _>(|i| {
            let at = (8 * (i / cols) + 4) * b.width as usize + 8 * (i % cols) + 4;
            (b.pixels[at * 4] - 128) / 16
        });
        let i = if (1..=8).contains(&tag) { tag - 1 } else { 0 };
        assert_eq!(order, expected[i as usize], "tag {tag}");
        let small = decode(&jpeg, "jpg", 12)?;
        assert_eq!(small.source, b.source);
        assert_eq!((small.width, small.height), (b.width / 2, b.height / 2));
    }
    Ok(())
}

#[test]
fn invalid_images_or_dimensions_do_not_get_a_large_output_buffer() {
    assert_eq!(fit(1, MAX_SIDE, 32).unwrap(), (1, 32));
    assert_eq!(fit(1280, 719, 314).unwrap(), (314, 176));
    for (w, h) in [
        (0, 20),
        (1, 0),
        (MAX_SIDE + 1, 1),
        (u32::MAX, u32::MAX),
        (8192, 8192),
    ] {
        assert!(fit(w, h, 512).is_err());
    }
    for ext in ["jpg", "jpeg", "jfif", "jpe"] {
        assert_eq!(
            decode(PNG, ext, 20).unwrap_err().kind(),
            io::ErrorKind::InvalidData,
            "{ext}"
        );
    }
    assert_eq!(
        decode(&images::jpeg(None), "png", 20).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert!(decode(&blue_bmp(), "png", 20).is_err());
    assert!(decode(PNG, "txt", 20).is_err());
    assert!(decode(&PNG[..21], "png", 20).is_err());
    assert!(decode(b"BMshort", "bmp", 20).is_err());
    assert!(decode(&[255, 216, 255, 0], "jpg", 20).is_err());
}

#[test]
fn local_thumbnail_read_rejects_stale_directory_metadata_rename_and_cancellation() -> io::Result<()>
{
    let root = std::env::temp_dir().join(format!("new_win-thumbnail-{}", std::process::id()));
    fs::create_dir(&root)?;
    let sub = root.join("Картки");
    fs::create_dir(&sub)?;
    let path = sub.join("Вода.PNG");
    fs::write(&path, PNG)?;
    let listing = Listing::read(&sub, || false)?;
    assert!(supported(&listing.entries[0]));
    assert_eq!(
        thumbnail(&sub, &listing, 0, 314, || false)?.pixels,
        [0, 0, 128, 128]
    );
    assert_eq!(fs::read(&path)?, PNG);
    assert_eq!(
        thumbnail(&sub, &listing, 0, 314, || true)
            .unwrap_err()
            .kind(),
        io::ErrorKind::Interrupted
    );
    assert!(thumbnail(&sub, &listing, 0, 0, || false).is_err());
    assert!(thumbnail(&sub, &listing, 0, 513, || false).is_err());
    assert!(thumbnail(&sub, &listing, 1, 314, || false).is_err());
    // Change the name between opening the handle and returning the bytes.
    let called = std::cell::Cell::new(0);
    let result = thumbnail(&sub, &listing, 0, 314, || {
        called.set(called.get() + 1);
        if called.get() == 3 {
            fs::rename(&path, root.join("moved.png")).unwrap();
            fs::write(&path, PNG).unwrap();
        }
        false
    });
    assert!(called.get() >= 3 && result.is_err());
    let listing = Listing::read(&sub, || false)?;
    let modified = listing.entries[0].modified.unwrap();
    fs::rename(&path, root.join("other.png"))?;
    fs::write(&path, PNG)?;
    fs::File::options()
        .write(true)
        .open(&path)?
        .set_modified(modified)?;
    assert_eq!(fs::metadata(&path)?.modified()?, modified);
    assert_eq!(
        thumbnail(&sub, &listing, 0, 314, || false)
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );
    let listing = Listing::read(&sub, || false)?;
    fs::write(&path, [PNG, b"changed"].concat())?;
    assert!(thumbnail(&sub, &listing, 0, 314, || false).is_ok());
    fs::write(&path, PNG)?;
    let listing = Listing::read(&sub, || false)?;
    fs::rename(&sub, root.join("old"))?;
    fs::create_dir(&sub)?;
    fs::rename(root.join("old").join("Вода.PNG"), &path)?;
    assert!(thumbnail(&sub, &listing, 0, 314, || false).is_err());
    fs::remove_dir_all(root)
}

#[test]
fn source_encoding_keeps_units_and_omits_defaults() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("nw-image-info-{}", std::process::id()));
    fs::create_dir(&root)?;
    let tagged = images::tagged_png();
    let mut bmp = blue_bmp();
    bmp[38..42].copy_from_slice(&3780i32.to_le_bytes());
    bmp[42..46].copy_from_slice(&3780i32.to_le_bytes());
    let mut jpg = vec![0xff, 0xd8];
    jpg.extend(b"\xff\xe0\0\x10JFIF\0\x01\x02\x01\0H\0H\0\0");
    jpg.extend(&images::jpeg(Some(6))[2..]);
    for (name, bytes, size, depth, ppi, srgb) in [
        ("a.png", PNG, (1, 1), Depth::Channel(8), None, false),
        ("b.PnG", &tagged, (1, 1), Depth::Channel(8), Some(300), true),
        ("c.bMp", &bmp, (4, 2), Depth::Pixel(24), Some(96), false),
        ("d.JpG", &jpg, (16, 24), Depth::Channel(8), Some(72), false),
        ("e.jPeG", &jpg, (16, 24), Depth::Channel(8), Some(72), false),
        ("f.JfIf", &jpg, (16, 24), Depth::Channel(8), Some(72), false),
        ("g.jPe", &jpg, (16, 24), Depth::Channel(8), Some(72), false),
    ] {
        let path = root.join(name);
        fs::write(&path, bytes)?;
        assert!(can_preview(&path), "{name}");
        let listing = Listing::read(&root, || false)?;
        let tile = thumbnail_with_info(&root, &listing, 0, 2, || false)?;
        assert_eq!(tile.bitmap.source, size);
        // The shorter side of a photo fills its place, the other one is cut off there.
        let (w, h) = (tile.bitmap.width, tile.bitmap.height);
        assert!(w.min(h) <= 2 && w.max(h) <= 3);
        assert_eq!(
            tile.encoding,
            Encoding {
                depth: Some(depth),
                ppi,
                srgb,
                // Both PNG samples have a fourth channel.
                alpha: bytes.starts_with(b"\x89PNG"),
                turned: if bytes.starts_with(b"\xff\xd8") { 6 } else { 0 },
            }
        );
        fs::remove_file(path)?;
        let ext = listing.entries[0].extension();
        for end in 0..bytes.len() {
            let _ = Encoding::read(&bytes[..end], ext);
        }
    }
    fs::remove_dir(root)
}

#[test]
fn absent_or_ambiguous_image_headers_do_not_invent_density_or_profile() {
    let mut png = images::tagged_png();
    png[25] = 3;
    png[62] = 0; // unknown unit
    let info = Encoding::read(&png, "png");
    assert_eq!(info.depth, Some(Depth::Index(8)));
    assert!(!info.alpha);
    let chunk = png[37..41].to_vec();
    png[37..41].copy_from_slice(b"tRNS");
    assert!(Encoding::read(&png, "png").alpha);
    png[37..41].copy_from_slice(&chunk);
    assert_eq!(info.ppi, None);
    png[62] = 1;
    png[61] = 1; // unequal axes
    assert_eq!(Encoding::read(&png, "png").ppi, None);
    png[50..54].copy_from_slice(b"iCCP");
    assert!(!Encoding::read(&png, "png").srgb);
    png[33..37].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(!Encoding::read(&png, "png").srgb);
    assert_eq!(
        Encoding::read(b"\xff\xd8\xff\xe1\0\x01\xff\xc0\0\x03\x08", "jpg"),
        Encoding::default()
    );
    let mut jpg = vec![0xff, 0xd8];
    for _ in 0..129 {
        jpg.extend([0xff, 0xe1, 0, 2]);
    }
    jpg.extend(&images::jpeg(None)[2..]);
    assert_eq!(Encoding::read(&jpg, "jpg"), Encoding::default());
}

#[test]
fn a_picture_of_the_clipboard_becomes_a_png_file() -> io::Result<()> {
    // Two pixels from left to right, then the row above them.
    let rows = [[1u8, 2, 3, 0, 4, 5, 6, 0], [7, 8, 9, 0, 10, 11, 12, 0]];
    let dib = |packed: u32, masks: &[u32]| -> Vec<u8> {
        let head = [40, 2, 2, 32 << 16 | 1, packed, 0, 0, 0, 0, 0];
        let head = head.iter().chain(masks).flat_map(|v| v.to_le_bytes());
        head.chain(rows.concat()).collect()
    };
    let up = [7, 8, 9, 255, 10, 11, 12, 255, 1, 2, 3, 255, 4, 5, 6, 255];
    for picture in [dib(0, &[]), dib(3, &[0xff0000, 0xff00, 0xff])] {
        let file = png(&picture)?;
        assert_eq!(decode(&file, "png", 512)?.pixels, up);
    }
    // A palette of two colours, and rows of whole four bytes.
    let head = [
        40u32,
        9,
        1,
        1 << 16 | 1,
        0,
        0,
        0,
        0,
        0,
        0,
        0x112233,
        0xffffff,
    ];
    let mut dib: Vec<u8> = head.iter().flat_map(|v| v.to_le_bytes()).collect();
    dib.extend([0b1010_0000, 0, 0, 0]);
    let pixels = decode(&png(&dib)?, "png", 512)?.pixels;
    assert_eq!(pixels[..8], [255, 255, 255, 255, 0x33, 0x22, 0x11, 255]);
    // Cut off, or not what it says.
    assert!(png(&dib[..30]).is_err());
    assert!(png(&dib[..44]).is_err());
    assert!(png(&[255; 60]).is_err());
    Ok(())
}

#[test]
fn a_drawn_picture_becomes_a_png_file_with_the_same_colours() -> io::Result<()> {
    for alpha in [255, 51] {
        let pixels = vec![7, 8, 9, 255, 10, 11, 12, alpha];
        let image = Bitmap {
            source: (2, 1),
            width: 2,
            height: 1,
            pixels: pixels.clone(),
        };
        assert_eq!(decode(&png_of(&image)?, "png", 512)?.pixels, pixels);
    }
    Ok(())
}

#[test]
fn a_photo_fills_a_square_and_a_long_picture_stays_whole() {
    let longest = |w, h| Room::Cover(300).longest((w, h));
    assert_eq!((longest(4000, 3000), longest(2000, 3000)), (400, 450));
    assert_eq!((longest(1920, 1080), longest(9, 0)), (300, 300));
    assert_eq!(longest(u32::MAX, u32::MAX), 300);
    assert_eq!(Room::Within(300).longest((4000, 3000)), 300);
    // A low place takes a wide picture, not a high one.
    assert!(covers((1920, 1080), (282, 180)) && !covers((3, 4), (282, 180)));
}

#[test]
fn the_cover_of_a_folder_is_its_first_picture_that_is_whole_seen_and_large_enough() -> io::Result<()>
{
    let root = std::env::temp_dir().join(format!("nw-image-cover-{}", std::process::id()));
    fs::create_dir(&root)?;
    let picture = |name: &str, side: u32, fill: &str| {
        let text = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{side}" height="{side}"><rect width="{side}" height="{side}" fill="{fill}"/></svg>"#
        );
        fs::write(root.join(name), text)
    };
    let folder = Query::parse(root.to_str().unwrap())
        .unwrap()
        .unwrap()
        .resolve()
        .unwrap();
    let missing = || cover(&folder, 128, || false).unwrap_err().kind();
    assert_eq!(missing(), io::ErrorKind::NotFound);
    fs::create_dir(root.join("0.png"))?;
    fs::write(root.join("1.txt"), "text")?;
    fs::write(root.join("2.png"), "not a picture")?;
    picture("3.svg", 32, "#00ff00")?;
    assert_eq!(missing(), io::ErrorKind::NotFound);
    picture("4.svg", 200, "#0000ff")?;
    picture("5.svg", 200, "#ff0000")?;
    let found = cover(&folder, 128, || false)?.bitmap;
    assert_eq!((found.width, found.height), (128, 128));
    assert_eq!(found.pixels[..4], [255, 0, 0, 255]);
    let stopped = cover(&folder, 128, || true).unwrap_err();
    assert_eq!(stopped.kind(), io::ErrorKind::Interrupted);
    let hidden = HSTRING::from(root.join("4.svg").as_os_str());
    unsafe { SetFileAttributesW(&hidden, FILE_ATTRIBUTE_HIDDEN) }?;
    let found = cover(&folder, 128, || false)?.bitmap;
    assert_eq!(found.pixels[..4], [0, 0, 255, 255]);
    fs::remove_dir_all(root)
}

#[test]
fn a_difference_counts_only_seen_pixels_of_equal_sizes() -> io::Result<()> {
    let folder = std::env::temp_dir().join(format!("nw-image-differs-{}", std::process::id()));
    fs::create_dir(&folder)?;
    // Two rows of two pixels as BMP, one shade for each pixel.
    let read = |name: &str, (width, height): (u32, u32), shades: &[u8]| {
        let size = height * (width * 3).next_multiple_of(4);
        let mut data = b"BM".to_vec();
        for word in [
            54 + size,
            0,
            54,
            40,
            width,
            height,
            0x0018_0001,
            0,
            size,
            0,
            0,
            0,
            0,
        ] {
            data.extend(word.to_le_bytes());
        }
        for row in shades.chunks(width as usize) {
            let start = data.len();
            data.extend(row.iter().flat_map(|&shade| [shade; 3]));
            data.resize(start + (row.len() * 3).next_multiple_of(4), 0);
        }
        let path = folder.join(name);
        fs::write(&path, data)?;
        let link = Query::parse(path.to_str().unwrap());
        picture_item(&link.unwrap().unwrap().resolve().unwrap(), || false)
    };
    let one = read("one.bmp", (2, 2), &[10, 100, 200, 0])?;
    assert_eq!(
        one.differs(&read("same.bmp", (2, 2), &[10, 100, 200, 0])?),
        Some(0.)
    );
    // What only the packing of a photo changes is not a difference.
    assert_eq!(
        one.differs(&read("near.bmp", (2, 2), &[14, 97, 205, 3])?),
        Some(0.)
    );
    assert_eq!(
        one.differs(&read("far.bmp", (2, 2), &[10, 100, 150, 0])?),
        Some(0.25)
    );
    assert_eq!(
        one.differs(&read("wide.bmp", (4, 1), &[10, 100, 200, 0])?),
        None
    );
    fs::remove_dir_all(folder)
}
