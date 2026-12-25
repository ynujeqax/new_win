//! Optional source fields from the same in-memory bytes WIC decoded.
//! Read fixed-size fields only. Never inflate a profile, scan pixel data,
//! or report the decoder's assumed density when the file has none.
use crate::files::ImageFormat;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    Channel(u8),
    Index(u8),
    Pixel(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Encoding {
    pub depth: Option<Depth>,
    /// Rounded print density, only when both axes agree and have units.
    pub ppi: Option<u32>,
    pub srgb: bool,
    /// Only a PNG file says so.
    pub alpha: bool,
    /// How a camera was held, from 2 to 8 as in Exif. Zero is upright.
    pub turned: u16,
}

fn density(x: u32, y: u32, per_metre: bool) -> Option<u32> {
    if x == 0 || x != y {
        return None;
    }
    let value = if per_metre {
        ((u64::from(x) * 254 + 5000) / 10000) as u32
    } else {
        x
    };
    (value > 0).then_some(value)
}

// Limit the optional walk even for tiny ancillary chunks or empty segments.
const MAX_HEADERS: usize = 128;

impl Encoding {
    pub(super) fn read(data: &[u8], ext: &str) -> Self {
        let mut info = Self::default();
        let _ = match ImageFormat::from_extension(ext) {
            Some(ImageFormat::Png) => info.png(data),
            Some(ImageFormat::Bmp) => info.bmp(data),
            Some(ImageFormat::Jpeg) => info.jpeg(data),
            // The other formats show their size only.
            _ => None,
        };
        info
    }

    fn png(&mut self, data: &[u8]) -> Option<()> {
        let [bits, kind, ..] = *data.get(24..)? else {
            return None;
        };
        self.depth = match (kind, bits) {
            (3, 1 | 2 | 4 | 8) => Some(Depth::Index(bits)),
            (0, 1 | 2 | 4) | (0 | 2 | 4 | 6, 8 | 16) => Some(Depth::Channel(bits)),
            _ => None,
        };
        self.alpha = matches!(kind, 4 | 6);
        let mut rest = data.get(33..)?;
        let mut srgb = false;
        let mut conflict = false;
        for _ in 0..MAX_HEADERS {
            let len = u32::from_be_bytes(*rest.first_chunk()?) as usize;
            let name = rest.get(4..8)?;
            if name == b"IDAT" {
                self.srgb = srgb && !conflict;
                break;
            }
            let (value, after) = rest.get(8..)?.split_at_checked(len)?;
            rest = after.get(4..)?; // CRC
            match (name, value) {
                (b"sRGB", [0..=3]) => srgb = true,
                (b"iCCP" | b"cICP", _) => conflict = true,
                (b"tRNS", _) => self.alpha = true,
                (b"pHYs", [.., 1]) if len == 9 => {
                    let x = u32::from_be_bytes(*value.first_chunk()?);
                    let y = u32::from_be_bytes(*value.get(4..)?.first_chunk()?);
                    self.ppi = density(x, y, true);
                }
                _ => {}
            }
        }
        Some(())
    }

    fn bmp(&mut self, data: &[u8]) -> Option<()> {
        let dib = data.get(14..)?;
        if !matches!(u32::from_le_bytes(*dib.first_chunk()?), 40 | 108 | 124) {
            return None;
        }
        if let [bits @ (1 | 4 | 8 | 16 | 24 | 32), 0] = *dib.get(14..16)? {
            self.depth = Some(Depth::Pixel(bits));
        }
        let x = i32::from_le_bytes(*dib.get(24..)?.first_chunk()?);
        let y = i32::from_le_bytes(*dib.get(28..)?.first_chunk()?);
        self.ppi = density(x.try_into().ok()?, y.try_into().ok()?, true);
        Some(())
    }

    fn jpeg(&mut self, data: &[u8]) -> Option<()> {
        let mut rest = data.strip_prefix(b"\xff\xd8")?;
        for _ in 0..MAX_HEADERS {
            let [0xff, marker, hi, lo, ..] = *rest else {
                break;
            };
            let len = usize::from(u16::from_be_bytes([hi, lo])).checked_sub(2)?;
            let (field, tail) = rest.get(4..)?.split_at_checked(len)?;
            rest = tail;
            match marker {
                0xc0..=0xc2 => {
                    if let [bits @ (8 | 12), ..] = *field {
                        self.depth = Some(Depth::Channel(bits));
                    }
                    break;
                }
                0xe0 if field.starts_with(b"JFIF\0") => {
                    let x = u16::from_be_bytes(*field.get(8..)?.first_chunk()?) as u32;
                    let y = u16::from_be_bytes(*field.get(10..)?.first_chunk()?) as u32;
                    self.ppi = match field[7] {
                        1 => density(x, y, false),
                        2 => density(x * 100, y * 100, true),
                        _ => None,
                    };
                }
                0xda | 0xd9 => break,
                _ => {}
            }
        }
        Some(())
    }
}
