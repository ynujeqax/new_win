//! One optional box-filtered raster, bounded independently of the viewport.
use super::*;

// 4 Mi pixels take 16 MiB. Small photos keep a single buffer.
fn factor(w: u32, h: u32) -> Option<u32> {
    if w * h <= 4 * 1024 * 1024 {
        None
    } else if w.div_ceil(2) * h.div_ceil(2) <= 2 * 1024 * 1024 {
        Some(2)
    } else {
        Some(4)
    }
}

pub(super) fn prepare(
    source: &Bitmap,
    cancelled: &impl Fn() -> bool,
) -> io::Result<Option<Bitmap>> {
    let Some(step) = factor(source.width, source.height) else {
        return Ok(None);
    };
    check_cancelled(cancelled)?;
    match shrink(source, step, cancelled) {
        Ok(bitmap) => Ok(Some(bitmap)),
        Err(error) if error.kind() == io::ErrorKind::OutOfMemory => Ok(None),
        Err(error) => Err(error),
    }
}

// The background has already been composited. Each sample covers a
// disjoint block of 2×2 or 4×4 opaque pixels, including partial edges.
fn shrink(src: &Bitmap, step: u32, cancelled: &impl Fn() -> bool) -> io::Result<Bitmap> {
    let width = src.width.div_ceil(step);
    let height = src.height.div_ceil(step);
    let mut pixels = buffer((width * height * 4) as usize)?;
    let stride = src.width as usize;
    let step = step as usize;
    let source = src.pixels.as_chunks::<4>().0;
    let output = pixels.as_chunks_mut::<4>().0;
    for (band, row) in source
        .chunks(step * stride)
        .zip(output.chunks_mut(width as usize))
    {
        check_cancelled(cancelled)?;
        let rows = band.len() / stride;
        for (x, dest) in row.iter_mut().enumerate() {
            let start = x * step;
            let count = step.min(stride - start);
            let n = (count * rows) as u16;
            let mut sums = [n / 2; 3];
            for scan in band.chunks_exact(stride) {
                for p in &scan[start..start + count] {
                    sums[0] += u16::from(p[0]);
                    sums[1] += u16::from(p[1]);
                    sums[2] += u16::from(p[2]);
                }
            }
            *dest = [
                (sums[0] / n) as u8,
                (sums[1] / n) as u8,
                (sums[2] / n) as u8,
                255,
            ];
        }
    }
    Ok(Bitmap {
        source: src.source,
        width,
        height,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_view_preserves_partial_edges_and_never_replaces_original_pixels() -> io::Result<()> {
        let src = Bitmap {
            width: 5,
            height: 3,
            source: (5, 3),
            pixels: (0..15u8).flat_map(|v| [v, v * 2, 255, 255]).collect(),
        };
        assert!(prepare(&src, &|| false)?.is_none());
        assert_eq!(
            shrink(&src, 2, &|| true).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        let half = shrink(&src, 2, &|| false)?;
        assert_eq!((half.width, half.height), (3, 2));
        assert_eq!(
            half.pixels,
            [
                3, 6, 255, 255, 5, 10, 255, 255, 7, 13, 255, 255, 11, 21, 255, 255, 13, 25, 255,
                255, 14, 28, 255, 255
            ]
        );
        let quarter = shrink(&src, 4, &|| false)?;
        assert_eq!(quarter.pixels, [7, 13, 255, 255, 9, 18, 255, 255]);
        let image = Picture {
            bitmap: src,
            overview: Some(half),
            bytes: 0,
            modified: None,
            transparency: false,
            colors: Vec::new(),
            light: Vec::new(),
            alpha: None,
            film: None,
            turns: 0,
            encoding: Encoding::default(),
        };
        assert_eq!(image.raster(2, 1).width, 3);
        for (w, h) in [(3, 3), (4, 1), (5, 3), (50, 30)] {
            assert!(std::ptr::eq(image.raster(w, h), &image.bitmap));
        }
        Ok(())
    }

    #[test]
    fn a_single_overview_stays_below_sixteen_mib_at_the_decoder_limits() {
        assert_eq!(factor(2048, 2048), None);
        assert_eq!(factor(2049, 2048), Some(2));
        assert_eq!(factor(8192, 4096), Some(4));
        for w in 1..=MAX_SIDE {
            let h = MAX_SIDE.min(MAX_PIXELS as u32 / w);
            if let Some(step) = factor(w, h) {
                assert!(w.div_ceil(step) * h.div_ceil(step) * 4 < 16 * 1024 * 1024);
            }
        }
    }
}
