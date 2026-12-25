//! Validated user choices and platform-independent Start geometry.
pub const ACCENTS: [u32; 6] = [0xbdb0ff, 0x83ccff, 0x6be1bd, 0xffca89, 0xff96a0, 0xf4f4f4];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Appearance {
    pub large: bool,
    pub compact: bool,
    pub labels: bool,
    pub accent: u8,
    pub opacity: u8,
    /// The desktop shines through the windows of new_win.
    pub glass: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            large: false,
            compact: true,
            labels: true,
            accent: 0,
            opacity: 64,
            glass: true,
        }
    }
}
impl Appearance {
    pub fn valid(self) -> bool {
        usize::from(self.accent) < ACCENTS.len() && (40..=100).contains(&self.opacity)
    }
    pub fn color(self) -> u32 {
        ACCENTS
            .get(usize::from(self.accent))
            .copied()
            .unwrap_or(ACCENTS[0])
    }
    pub fn icon(self) -> i32 {
        if self.large { 48 } else { 32 }
    }
    pub fn footer(self) -> i32 {
        if self.large { 62 } else { 56 }
    }
    pub fn cell(self) -> (i32, i32) {
        if self.large { (112, 108) } else { (96, 88) }
    }

    pub fn alpha(self) -> [u8; 3] {
        let q = i32::from(self.opacity.clamp(40, 100));
        let middle = (255 * q + 50) / 100;
        let span = (100 - q).min(36);
        let stop = |offset: i32| ((36 * middle + span * offset + 18) / 36).clamp(0, 255) as u8;
        [stop(-18), middle as u8, stop(21)]
    }

    pub fn slider_x(self, start: i32, width: i32) -> i32 {
        start + ((i32::from(self.opacity.clamp(40, 100)) - 40) * width + 30) / 60
    }
    pub fn slider_value(x: i32, start: i32, width: i32) -> u8 {
        let w = width.max(1);
        (40 + ((x - start).clamp(0, w) * 60 + w / 2) / w) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opacity_stops_and_slider_round_trip_every_value() {
        let mut settings = Appearance::default();
        assert_eq!(settings.alpha(), [145, 163, 184]);
        assert_eq!(settings.slider_x(345, 212), 430);
        let mut prev = [0; 3];
        for q in 40..=100 {
            settings.opacity = q;
            let x = settings.slider_x(345, 212);
            assert_eq!(Appearance::slider_value(x, 345, 212), q);
            let a = settings.alpha();
            assert!(a[0] <= a[1] && a[1] <= a[2]);
            assert!(a.iter().zip(prev).all(|(&v, p)| v >= p));
            prev = a;
        }
        assert_eq!(settings.alpha(), [255; 3]);
    }
}
