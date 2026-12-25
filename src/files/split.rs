//! Relative pane sizes in logical pixels. A smaller window can temporarily
//! clamp the drawn position without overwriting the user's preferred split.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Divider {
    Columns,
    Left,
    Right,
}

impl Divider {
    pub const ALL: [Self; 3] = [Self::Columns, Self::Left, Self::Right];

    pub fn present(self, count: usize, left: usize) -> bool {
        match self {
            Self::Columns => count >= 2,
            Self::Left => left == 2,
            Self::Right => count == left + 2,
        }
    }

    pub const fn gap(self) -> i32 {
        match self {
            Self::Columns => 10,
            _ => 9,
        }
    }

    pub const fn minimum(self) -> i32 {
        match self {
            Self::Columns => 360,
            _ => 200,
        }
    }

    pub const fn minimum_span(self) -> i32 {
        self.minimum() * 2 + self.gap()
    }
}

const UNIT: i64 = 1 << 16;
const HALF: u16 = (UNIT / 2) as u16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Splits(pub(super) [u16; 3]);

impl Default for Splits {
    fn default() -> Self {
        Self([HALF; 3])
    }
}

impl Splits {
    /// Span includes the divider. The last pane gets the rounding remainder.
    pub fn position(self, divider: Divider, span: i32) -> i32 {
        let free = span.saturating_sub(divider.gap()).max(0);
        let min = divider.minimum().min(free / 2);
        let value = i64::from(free) * i64::from(self.0[divider as usize]) / UNIT;
        (value as i32).clamp(min, free - min)
    }

    pub fn resize(&mut self, divider: Divider, span: i32, position: i32) {
        if span <= divider.minimum_span() {
            return;
        }
        let free = span - divider.gap();
        let min = divider.minimum();
        let pos = position.clamp(min, free - min);
        if pos == self.position(divider, span) {
            return;
        }
        // Round up so converting back to a pixel offset by flooring is exact.
        let ratio = (i64::from(pos) * UNIT + i64::from(free) - 1) / i64::from(free);
        self.0[divider as usize] = if pos == free / 2 {
            HALF
        } else {
            ratio.min(UNIT - 1) as u16
        };
    }

    pub fn reset(&mut self, divider: Divider) {
        self.0[divider as usize] = HALF;
    }

    pub fn retain_visible(&mut self, count: usize, left: usize) {
        for d in Divider::ALL {
            if !d.present(count, left) {
                self.reset(d);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Divider::*, *};

    #[test]
    fn all_offsets_round_trip_and_respect_both_minima() {
        for d in Divider::ALL {
            let min = d.minimum();
            let mut splits = Splits::default();
            for span in [
                d.minimum_span(),
                d.minimum_span() + 1,
                1001,
                1920,
                5127,
                65535,
            ] {
                let free = span - d.gap();
                for pos in -1..=span {
                    splits.resize(d, span, pos);
                    assert_eq!(splits.position(d, span), pos.clamp(min, free - min));
                }
                splits.reset(d);
                assert_eq!(splits.position(d, span), free / 2);
            }
        }
    }

    #[test]
    fn minimum_window_does_not_rewrite_proportions() {
        let mut s = Splits::default();
        s.resize(Columns, 1010, 390);
        s.resize(Left, 809, 512);
        s.resize(Right, 809, 248);
        let original = s;
        for d in Divider::ALL {
            assert_eq!(s.position(d, d.minimum_span()), d.minimum());
            s.resize(d, d.minimum_span(), i32::MAX);
            let span = d.minimum_span() + 1;
            s.resize(d, span, s.position(d, span));
        }
        assert_eq!(s, original);
        assert_eq!(s.position(Columns, 2010), 780);
        assert_eq!(s.position(Left, 809), 512);
        assert_eq!(s.position(Right, 809), 248);
        s.reset(Right);
        assert_eq!(s.position(Right, 809), 400);
        assert_eq!(s.position(Left, 809), 512);
    }
}
