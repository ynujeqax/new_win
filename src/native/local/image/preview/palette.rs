//! A few colours that stand for a whole image. Similar shades count together,
//! and a colour that is close to a stronger one is left out.
use super::*;

const COLORS: usize = 5;
/// Enough to see every part of an image, whatever its size.
const SAMPLES: usize = 40_000;
/// The least distance of two colours, in the units of a channel.
const APART: i32 = 48;
/// The bars of the light.
const STEPS: usize = 64;

fn samples(image: &Bitmap) -> impl Iterator<Item = &[u8; 4]> {
    let pixels = image.pixels.as_chunks::<4>().0;
    // An odd step does not follow the columns of an even image.
    let step = (pixels.len() / SAMPLES) | 1;
    pixels.iter().step_by(step).filter(|p| p[3] >= 128)
}

/// The share of every step of brightness, 255 for the largest one. Roots keep
/// a plain background from hiding everything else.
pub(super) fn light(image: &Bitmap) -> Vec<u8> {
    let mut counts = [0u32; STEPS];
    for &[b, g, r, _] in samples(image) {
        let light = (u32::from(r) * 54 + u32::from(g) * 183 + u32::from(b) * 19) / 256;
        counts[light as usize * STEPS / 256] += 1;
    }
    let most = f64::from(counts.iter().copied().max().unwrap_or(0).max(1));
    let share = |&count: &u32| ((f64::from(count) / most).sqrt() * 255.).round() as u8;
    counts.iter().map(share).collect()
}

pub(super) fn strongest(image: &Bitmap) -> Vec<u32> {
    let mut shades = vec![[0u32; 4]; 1 << 12];
    for pixel in samples(image) {
        let shade = pixel[..3]
            .iter()
            .fold(0, |at, &c| at << 4 | usize::from(c >> 4));
        for (sum, &channel) in shades[shade].iter_mut().zip(&pixel[..3]) {
            *sum += u32::from(channel);
        }
        shades[shade][3] += 1;
    }
    shades.retain(|shade| shade[3] > 0);
    shades.sort_by_key(|shade| std::cmp::Reverse(shade[3]));
    let mut found: Vec<[i32; 3]> = Vec::new();
    for [b, g, r, count] in shades {
        let color = [r, g, b].map(|sum| (sum / count) as i32);
        let near = |old: &[i32; 3]| {
            let square = |n: usize| (old[n] - color[n]).pow(2);
            square(0) + square(1) + square(2) < APART * APART
        };
        if !found.iter().any(near) {
            found.push(color);
            if found.len() == COLORS {
                break;
            }
        }
    }
    let hex = |color: &[i32; 3]| color.iter().fold(0, |all, &c| all << 8 | c as u32);
    found.iter().map(hex).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_areas_come_first_and_close_shades_count_once() {
        let mut pixels = Vec::new();
        for (count, bgra) in [
            (50, [10, 20, 200, 255]),
            (30, [240, 240, 240, 255]),
            (15, [12, 22, 204, 255]),
            (90, [0, 255, 0, 0]),
        ] {
            pixels.extend([bgra; 1].repeat(count).concat());
        }
        let image = Bitmap {
            source: (185, 1),
            width: 185,
            height: 1,
            pixels,
        };
        assert_eq!(strongest(&image), [0xc8140a, 0xf0f0f0]);
        let light = light(&image);
        // Reds are darker than they are strong, and nothing counts as black.
        let some: Vec<_> = (0..STEPS).filter(|&n| light[n] > 0).collect();
        assert_eq!(some, [14, 60]);
        assert_eq!((light[14], light[60], light[0]), (255, 173, 0));
    }
}
