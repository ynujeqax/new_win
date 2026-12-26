//! The backdrop is owned by DWM. We only touch pixels drawn by our own HWND.
//! Colors in the lookup table are premultiplied, in Windows BGRA byte order.
use crate::surface::glass::{Fine, Material, contrast, grey, over};
use new_win::start::appearance::Appearance;

const STOPS: [[u8; 3]; 3] = [[35, 35, 35], [27, 27, 27], [22, 22, 22]];
/// A panel above the menu, from its first corner to the last one.
const PANEL: [[u8; 3]; 2] = [[42, 42, 42], [26, 26, 26]];
pub const SHADE: [u8; 3] = [12, 12, 12];
/// Its share out of 255.
pub const SHADED: u8 = 79;
const SHIELD: [u8; 3] = [13, 13, 13];
const MUTED: [u8; 3] = [193, 193, 193];

/// The glass of new_win keeps light places dark enough by itself.
pub fn glass(opacity: u8) -> Material {
    let look = Appearance {
        opacity,
        ..Default::default()
    };
    Material {
        blur: 34,
        shade: 191,
        stop: STOPS[0],
        alpha: look.alpha()[0],
        text: MUTED,
    }
}

// White behind the lightest stop is the limiting case. Test the dimmest
// paragraph text with a small margin for rounding to 8-bit premultiplied color.
fn shield(alpha: u8) -> u8 {
    for step in 0..=20 {
        let a = ((255 * step + 10) / 20) as u8;
        let worst = over(over([255; 3], SHIELD, a), STOPS[0], alpha);
        if contrast(MUTED, worst) >= 4.6 {
            return a;
        }
    }
    255
}

fn layer(base: u32, color: [u8; 3], alpha: u8) -> u32 {
    let [a, r, g, b] = base.to_be_bytes();
    let [r, g, b] = over([r, g, b], color, alpha);
    let combined = u32::from(alpha) + (u32::from(a) * u32::from(255 - alpha) + 127) / 255;
    u32::from_be_bytes([combined as u8, r, g, b])
}

// x contributes 25% and y 75%. Offsets refer to the menu, not the child
// control, keeping a continuous gradient at every cell and DPI boundary.
fn steps(origin: (i32, i32), size: (i32, i32)) -> impl Iterator<Item = usize> {
    let (x, y) = origin;
    let (w, h) = size;
    let off = 768 * y.clamp(0, h) / h.max(1);
    let step = (256_i64 << 16) / i64::from(w.max(1));
    let first = i64::from(x.max(0));
    (first..).map(move |n| (off as usize + ((n * step) >> 16) as usize).min(1024))
}

/// The ground of a panel above the menu.
pub fn panel(pixels: &mut [u32], origin: (i32, i32), size: (i32, i32)) {
    for (pixel, i) in pixels.iter_mut().zip(steps(origin, size)) {
        let [r, g, b] = over(PANEL[0], PANEL[1], (i * 255 / 1024) as u8);
        *pixel = u32::from_be_bytes([255, r, g, b]);
    }
}

/// Takes a drawing over its ground back to `ink`, and shades it.
pub fn finish(pixels: &mut [u32], ground: &[u32], modal: bool, ink: u8) {
    for pixel in &mut *pixels {
        *pixel |= 0xff000000;
    }
    if ink < 255 {
        for (pixel, ground) in pixels.iter_mut().zip(ground) {
            let [_, r, g, b] = pixel.to_be_bytes();
            *pixel = layer(*ground, [r, g, b], ink);
        }
    }
    if modal {
        for pixel in pixels {
            *pixel = layer(*pixel, SHADE, SHADED);
        }
    }
}

pub struct Gradient {
    pub opacity: u8,
    /// Windows puts its glass below, which can be as light as a white window.
    pub system: bool,
    pub shield: u8,
    ramp: Vec<[u32; 2]>,
    /// The same above the glass of new_win.
    fine: Vec<[Fine; 2]>,
}

impl Gradient {
    pub fn new(opacity: u8, system: bool) -> Self {
        let alpha = Appearance {
            opacity,
            ..Default::default()
        }
        .alpha();
        let shield = if system { shield(alpha[0]) } else { 0 };
        let backing = layer(0, SHIELD, shield);
        let ramp = (0..=1024)
            .map(|n| {
                let t = n as f64 / 1024.;
                let (i, p) = if t <= 0.52 {
                    (0, t / 0.52)
                } else {
                    (1, (t - 0.52) / 0.48)
                };
                let lerp =
                    |a: u8, b: u8| (f64::from(a) * (1. - p) + f64::from(b) * p).round() as u8;
                let c = std::array::from_fn(|j| lerp(STOPS[i][j], STOPS[i + 1][j]));
                let body = layer(backing, c, lerp(alpha[i], alpha[i + 1]));
                [body, layer(body, [9, 9, 9], 40)]
            })
            .collect();
        let fine = |n| {
            let t = n as f32 / 1024.0;
            let (i, part) = if t <= 0.52 {
                (0, t / 0.52)
            } else {
                (1, (t - 0.52) / 0.48)
            };
            let stop = |i: usize| [STOPS[i][0], alpha[i]].map(f32::from);
            let body = grey(stop(i), stop(i + 1), part);
            // The footer has 40 parts of 255 of a darker grey above that.
            let over = grey([9.0, 40.0], [9.0, 40.0], 0.0);
            let below = |v: u16| (u32::from(v) * (255 - 40) / 255) as u16;
            [body, std::array::from_fn(|n| over[n] + below(body[n]))]
        };
        Self {
            opacity,
            system,
            shield,
            ramp,
            fine: (0..=1024).map(fine).collect(),
        }
    }

    /// The colours above the glass of new_win.
    pub fn above(
        &self,
        origin: (i32, i32),
        size: (i32, i32),
        footer: bool,
    ) -> impl Iterator<Item = Fine> {
        steps(origin, size).map(move |i| self.fine[i][usize::from(footer)])
    }

    /// The ground without glass, before anything is drawn on it.
    pub fn ground(&self, pixels: &mut [u32], origin: (i32, i32), size: (i32, i32), footer: bool) {
        for (pixel, i) in pixels.iter_mut().zip(steps(origin, size)) {
            *pixel = self.ramp[i][usize::from(footer)];
        }
    }

    pub fn row(
        &self,
        pixels: &mut [u32],
        origin: (i32, i32),
        size: (i32, i32),
        modal: bool,
        ink: u8,
    ) {
        for (pixel, i) in pixels.iter_mut().zip(steps(origin, size)) {
            let value = match *pixel & 0xffffff {
                0x1d1d1e => self.ramp[i][0],
                0x171718 => self.ramp[i][1],
                _ if ink < 255 => {
                    let [_, r, g, b] = pixel.to_be_bytes();
                    layer(self.ramp[i][0], [r, g, b], ink)
                }
                _ => *pixel | 0xff000000,
            };
            *pixel = if modal {
                layer(value, SHADE, SHADED)
            } else {
                value
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn published_white_background_example_and_conservative_fallback() {
        let white = over([255; 3], STOPS[0], 145);
        assert_eq!(white, [130, 130, 130]);
        assert!((contrast([242, 242, 242], white) - 3.43).abs() < 0.02);
        for opacity in 40..=100 {
            let gradient = Gradient::new(opacity, true);
            for pixel in gradient.ramp.iter().flatten() {
                let [a, r, g, b] = pixel.to_be_bytes();
                assert!(r <= a && g <= a && b <= a);
                let worst = [r, g, b].map(|v| v + (255 - a));
                assert!(contrast(MUTED, worst) >= 4.5, "{opacity} {worst:?}");
            }
        }
    }

    #[test]
    fn fading_ink_blends_over_the_same_premultiplied_background() {
        let gradient = Gradient::new(64, true);
        let color = |pixel, ink| {
            let mut sample = [pixel];
            gradient.row(&mut sample, (32, 79), (640, 248), false, ink);
            sample[0]
        };
        let base = color(0x1d1d1e, 255);
        assert_eq!(color(0xffffff, 0), base);
        assert_eq!(color(0xffffff, 255), 0xffffffff);
        for ink in 0..=255 {
            let [a, r, g, b] = color(0x6789ab, ink).to_be_bytes();
            assert!(r <= a && g <= a && b <= a);
            assert_eq!(color(0x1d1d1e, ink), base);
        }
    }

    #[test]
    fn cells_align_and_text_remains_opaque() {
        let gradient = Gradient::new(64, true);
        assert!(gradient.shield > 0);
        let mut row = vec![0x1d1d1e; 640];
        gradient.row(&mut row, (0, 79), (640, 248), false, 255);
        let mut cell = [0x1d1d1e; 96];
        gradient.row(&mut cell, (32, 79), (640, 248), false, 255);
        assert_eq!(row[32..128], cell);
        let mut test = [0x1d1d1e, 0xf2f2f2, 0x171718];
        gradient.row(&mut test, (0, 10), (640, 248), false, 255);
        assert_eq!(test[1], 0xfff2f2f2);
        assert!(test[0] >> 24 < 255 && test[2] >> 24 < 255);
        let opaque = Gradient::new(100, false);
        let mut ready = [0; 3];
        opaque.ground(&mut ready, (32, 79), (640, 248), false);
        let mut late = [0x1d1d1e; 3];
        opaque.row(&mut late, (32, 79), (640, 248), false, 255);
        assert_eq!(ready, late);
        let ground = ready;
        finish(&mut ready, &ground, false, 64);
        assert_eq!(ready, late);
        assert_eq!(opaque.shield, 0);
        assert_eq!(opaque.ramp[0][0], 0xff232323);
        assert_eq!(opaque.ramp[1024][0], 0xff161616);
    }
}
