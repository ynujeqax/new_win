//! The pictures of a moving GIF or WebP file. A thread draws each of them when
//! the one before was taken, so a long film needs as much memory as a short one.
use super::*;
use std::{
    sync::mpsc::{Receiver, SyncSender, sync_channel},
    time::Duration,
};

/// A larger film stays at its first picture: every one takes 16 MiB already.
const MOST: u32 = 4 * 1024 * 1024;

/// The file, until somebody wants to see it move.
#[derive(Debug)]
pub struct Film {
    bytes: Vec<u8>,
    gif: bool,
    pub count: u32,
}

/// One picture and how long it stays.
#[derive(Debug)]
pub struct Frame {
    pub(super) bitmap: Bitmap,
    pub(super) alpha: Option<Vec<u8>>,
    pub stays: Duration,
}

impl Film {
    /// Nothing for a file with a single picture.
    pub(super) fn new(bytes: Vec<u8>, ext: &str) -> Option<Self> {
        let gif = match ext {
            "gif" => true,
            "webp" => false,
            _ => return None,
        };
        let count = guarded(|| {
            if gif {
                gif_count(&bytes)
            } else {
                webp_count(&bytes)
            }
        });
        let count = count.ok().filter(|&n| n > 1)?;
        Some(Self { bytes, gif, count })
    }

    /// Goes round and round. Ends when nobody takes the pictures any more, or
    /// when the file is damaged.
    pub fn play(self) -> Option<Receiver<Frame>> {
        let (to, frames) = sync_channel(1);
        let work = move || {
            let _ = guarded(|| match self.gif {
                true => gif(&self.bytes, &to),
                false => webp(&self.bytes, &to),
            });
        };
        let thread = std::thread::Builder::new().name("film".into());
        thread.spawn(work).ok().map(|_| frames)
    }
}

fn send(to: &SyncSender<Frame>, pixels: Vec<u8>, size: (u32, u32), ms: u32) -> io::Result<()> {
    let mut bitmap = Bitmap {
        source: size,
        width: size.0,
        height: size.1,
        pixels,
    };
    let alpha = matte(&mut bitmap, &|| false)?;
    // Who writes nothing here means the usual time. Browsers take the same.
    let ms = if ms <= 10 { 100 } else { ms };
    let stays = Duration::from_millis(ms.into());
    let frame = Frame {
        bitmap,
        alpha,
        stays,
    };
    to.send(frame).map_err(|_| io::ErrorKind::BrokenPipe.into())
}

fn small((w, h): (u32, u32)) -> io::Result<(u32, u32)> {
    fit(w, h, MAX_SIDE)?;
    if w * h > MOST {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok((w, h))
}

/// The pictures of a file can be smaller than the film.
fn gif_size(decoder: &IWICBitmapDecoder) -> io::Result<(u32, u32)> {
    let (mut w, mut h) = (0, 0);
    unsafe {
        decoder.GetFrame(0)?.GetSize(&mut w, &mut h)?;
        let about = decoder.GetMetadataQueryReader()?;
        let side = |name| number(&about, name).map_or(0, u32::from);
        w = w.max(side(w!("/logscrdesc/Width")));
        h = h.max(side(w!("/logscrdesc/Height")));
    }
    small((w, h))
}

fn gif_count(data: &[u8]) -> io::Result<u32> {
    let _apartment = Apartment::enter()?;
    // The data outlives the decoder, here and below.
    unsafe {
        let decoder = open(&factory()?, &CLSID_WICGifDecoder, data)?;
        gif_size(&decoder)?;
        Ok(decoder.GetFrameCount()?)
    }
}

/// A picture of a GIF file. Clear pixels leave what was there before.
struct Part {
    left: usize,
    top: usize,
    width: usize,
    pixels: Vec<u8>,
    ms: u32,
    after: u16,
}

impl Part {
    fn read(factory: &IWICImagingFactory, decoder: &IWICBitmapDecoder, n: u32) -> io::Result<Self> {
        let (mut w, mut h) = (0, 0);
        unsafe {
            let frame = decoder.GetFrame(n)?;
            frame.GetSize(&mut w, &mut h)?;
            small((w, h))?;
            let about = frame.GetMetadataQueryReader()?;
            let value = |name| number(&about, name).unwrap_or(0);
            let mut pixels = buffer((w * h * 4) as usize)?;
            premultiplied(factory, &frame.into())?.CopyPixels(
                std::ptr::null(),
                w * 4,
                &mut pixels,
            )?;
            Ok(Self {
                left: value(w!("/imgdesc/Left")).into(),
                top: value(w!("/imgdesc/Top")).into(),
                width: w as usize,
                pixels,
                ms: u32::from(value(w!("/grctlext/Delay"))) * 10,
                after: value(w!("/grctlext/Disposal")),
            })
        }
    }

    /// Every pixel of the film under this picture together with its own.
    fn each(&self, film: &mut [u8], width: usize, mut change: impl FnMut(&mut [u8; 4], [u8; 4])) {
        let rows = film.as_chunks_mut::<4>().0.chunks_exact_mut(width);
        let own = self.pixels.as_chunks::<4>().0.chunks_exact(self.width);
        for (row, own) in rows.skip(self.top).zip(own) {
            for (pixel, own) in row.iter_mut().skip(self.left).zip(own) {
                change(pixel, *own);
            }
        }
    }
}

fn gif(data: &[u8], to: &SyncSender<Frame>) -> io::Result<()> {
    let _apartment = Apartment::enter()?;
    unsafe {
        let factory = factory()?;
        let decoder = open(&factory, &CLSID_WICGifDecoder, data)?;
        let (w, h) = gif_size(&decoder)?;
        let width = w as usize;
        let mut film = buffer((w * h * 4) as usize)?;
        loop {
            film.fill(0);
            for n in 0..decoder.GetFrameCount()? {
                let part = match Part::read(&factory, &decoder, n) {
                    Ok(part) => part,
                    // The end of a file that was not downloaded completely.
                    Err(_) if n > 1 => break,
                    Err(e) => return Err(e),
                };
                let before = (part.after == 3).then(|| film.clone());
                part.each(&mut film, width, |pixel, own| {
                    if own[3] != 0 {
                        *pixel = own;
                    }
                });
                send(to, film.clone(), (w, h), part.ms)?;
                if part.after == 2 {
                    part.each(&mut film, width, |pixel, _| *pixel = [0; 4]);
                }
                film = before.unwrap_or(film);
            }
        }
    }
}

fn web(data: &[u8]) -> io::Result<image_webp::WebPDecoder<io::Cursor<&[u8]>>> {
    let decoder = image_webp::WebPDecoder::new(io::Cursor::new(data));
    let mut decoder = decoder.map_err(broken)?;
    decoder.set_memory_limit(MAX_BYTES as usize);
    small(decoder.dimensions())?;
    Ok(decoder)
}

/// Nought for a file that does not move.
fn webp_count(data: &[u8]) -> io::Result<u32> {
    Ok(web(data)?.num_frames())
}

fn webp(data: &[u8], to: &SyncSender<Frame>) -> io::Result<()> {
    let mut decoder = web(data)?;
    let size = decoder.dimensions();
    let count = (size.0 * size.1) as usize;
    let each = if decoder.has_alpha() { 4 } else { 3 };
    let mut film = buffer(count * each)?;
    loop {
        for n in 0..decoder.num_frames() {
            let ms = match decoder.read_frame(&mut film) {
                Ok(ms) => ms,
                Err(_) if n > 1 => break,
                Err(e) => return Err(broken(e)),
            };
            let mut pixels = buffer(count * 4)?;
            for (pixel, own) in pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(film.chunks_exact(each))
            {
                let opaque = own.get(3).copied().unwrap_or(255);
                let part = |c: u8| ((u16::from(c) * u16::from(opaque) + 127) / 255) as u8;
                *pixel = [part(own[2]), part(own[1]), part(own[0]), opaque];
            }
            send(to, pixels, size, ms)?;
        }
        decoder.reset_animation();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::local::image::tests::images;

    /// Every picture as letters for the colours, with its time.
    fn watch(bytes: Vec<u8>, ext: &str, count: usize) -> Vec<(String, u64)> {
        let frames = Film::new(bytes, ext).unwrap().play().unwrap();
        let letter = |p: &[u8; 4]| match p {
            [0, 0, 255, 255] => 'r',
            [0, 255, 0, 255] => 'g',
            [255, 0, 0, 255] => 'b',
            // The square behind a clear place.
            [0x31, 0x28, 0x27, 255] => '.',
            other => panic!("{other:?}"),
        };
        let frames = frames.iter().take(count).map(|frame| {
            let pixels = frame.bitmap.pixels.as_chunks::<4>().0;
            let rows = pixels.chunks(frame.bitmap.width as usize);
            let rows: Vec<String> = rows.map(|row| row.iter().map(letter).collect()).collect();
            (rows.join("/"), frame.stays.as_millis() as u64)
        });
        frames.collect()
    }

    fn expected(frames: &[(&str, u64)]) -> Vec<(String, u64)> {
        frames.iter().map(|&(rows, ms)| (rows.into(), ms)).collect()
    }

    const GIF: [([u8; 4], u8, u8, u8); 4] = [
        ([0, 0, 4, 2], 1, 5, 1),
        // Without a time, and its place is clear afterwards.
        ([1, 0, 1, 1], 2, 0, 2),
        // What was there before comes back. A part is out of the film.
        ([3, 1, 2, 2], 3, 3, 3),
        ([0, 0, 1, 1], 2, 4, 0),
    ];

    #[test]
    fn a_gif_goes_round_and_every_picture_leaves_what_the_file_says() {
        let round = [
            ("rrrr/rrrr", 50),
            ("rgrr/rrrr", 100),
            ("r.rr/rrrb", 30),
            ("g.rr/rrrr", 40),
        ];
        let film = images::gif((4, 2), &GIF);
        assert_eq!(Film::new(film.clone(), "gif").unwrap().count, 4);
        assert_eq!(watch(film.clone(), "gif", 8), expected(&round.repeat(2)));
        // Half of the third picture was not downloaded. The others go on.
        let cut = film.len() - 30;
        let seen = watch(film[..cut].to_vec(), "gif", 5);
        assert_eq!(seen[..2], expected(&round[..2]));
        assert_eq!(seen.len(), 5);
    }

    #[test]
    fn only_a_file_with_more_pictures_of_a_usual_size_moves() {
        let one = images::gif((4, 2), &GIF[..1]);
        for (bytes, ext) in [
            (one, "gif"),
            (images::gif((4, 2), &GIF), "png"),
            (images::gif((4, 2), &GIF), "webp"),
            (b"GIF89a".to_vec(), "gif"),
            (web(&[]), "webp"),
        ] {
            assert!(Film::new(bytes, ext).is_none(), "{ext}");
        }
        assert!(small((2048, 2048)).is_ok() && small((2049, 2048)).is_err());
    }

    fn chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = name.to_vec();
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        out.extend(&[0][..data.len() % 2]);
        out
    }

    /// A film of 2 × 1 pixels. The encoder makes single pictures only.
    fn web(frames: &[([u8; 8], u8)]) -> Vec<u8> {
        use image_webp::{ColorType, WebPEncoder};
        let mut body = b"WEBP".to_vec();
        body.extend(chunk(b"VP8X", &[0x12, 0, 0, 0, 1, 0, 0, 0, 0, 0]));
        body.extend(chunk(b"ANIM", &[0; 6]));
        for (pixels, ms) in frames {
            let mut file = Vec::new();
            WebPEncoder::new(&mut file)
                .encode(pixels, 2, 1, ColorType::Rgba8)
                .unwrap();
            let at = file.windows(4).position(|w| w == b"VP8L").unwrap();
            let mut frame = vec![0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, *ms, 0, 0, 2];
            frame.extend(&file[at..]);
            body.extend(chunk(b"ANMF", &frame));
        }
        chunk(b"RIFF", &body)
    }

    #[test]
    fn a_web_picture_moves_too() {
        let film = web(&[
            ([255, 0, 0, 255, 0, 255, 0, 255], 70),
            ([0, 0, 255, 255, 9, 9, 9, 0], 0),
        ]);
        let round = [("rg", 70), ("b.", 100)];
        assert_eq!(watch(film, "webp", 4), expected(&round.repeat(2)));
    }

    #[test]
    fn the_next_picture_is_turned_as_the_one_before() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("nw-film-{}.gif", std::process::id()));
        fs::write(&path, images::gif((4, 2), &GIF))?;
        for (turns, right) in [(1, true), (2, true), (1, false)] {
            let mut picture = prepare(&File::open(&path)?, "gif", &|| false)?;
            let frames = picture.film.take().unwrap().play().unwrap();
            frames.recv().unwrap();
            let second = frames.recv().unwrap();
            for _ in 0..turns {
                picture.rotate(right)?;
            }
            picture.show(second)?;
            // Green is the second of four in the upper row.
            let green = |p: &[u8; 4]| *p == [0, 255, 0, 255];
            let pixels = picture.bitmap.pixels.as_chunks::<4>().0;
            let at = pixels.iter().position(green).unwrap();
            let expected = match (turns, right) {
                (1, true) => ((2, 4), 3),
                (2, _) => ((4, 2), 6),
                _ => ((2, 4), 4),
            };
            assert_eq!((picture.bitmap.source, at), expected);
        }
        fs::remove_file(path)
    }
}
