//! A switch. Its knob goes to the other end after a change.
use super::*;
use crate::{ink, workspace::chrome::block};

/// The track, its frame and the knob.
pub type Look = [COLORREF; 3];

/// Draws the switch of a button, with its look when it is off and on.
pub fn draw(
    hwnd: HWND,
    dc: HDC,
    track: RECT,
    dpi: u32,
    (name, on): (&str, bool),
    [off, lit]: [Look; 2],
) {
    let px = |v| pixels(v, dpi);
    let part = way::value(hwnd, name, if on { 1.0 } else { 0.0 });
    let [fill, edge, knob] = std::array::from_fn(|n| match part {
        0.0 => off[n],
        1.0 => lit[n],
        _ => between(off[n], lit[n], part),
    });
    ink::framed(dc, track, px(18), fill, edge);
    let (first, last) = (track.left + px(3), track.right - px(15));
    let left = first + ((last - first) as f32 * part).round() as i32;
    let place = RECT {
        left,
        right: left + px(12),
        top: track.top + px(3),
        bottom: track.top + px(15),
    };
    block(dc, place, px(12), knob);
}

/// A colour on the way from one to the other. The highest byte is how much
/// shows through, see `theme::rgba`: a thin colour also adds little to the mix.
fn between(from: COLORREF, to: COLORREF, part: f32) -> COLORREF {
    let solid = |color: COLORREF| (255 - (color.0 >> 24)) as f32;
    let (old, new) = (solid(from) * (1.0 - part), solid(to) * part);
    let mixed = ink::blend(from, to, (new / (old + new) * 255.0).round() as u32);
    COLORREF(mixed.0 | (255 - (old + new).round() as u32) << 24)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{rgb, rgba};

    #[test]
    fn a_switch_never_shines_brighter_than_at_its_ends() {
        let seen = |color: COLORREF| {
            let shown = ink::blend(rgb(0x161616), color, 255 - (color.0 >> 24));
            [0, 8, 16].map(|shift| (shown.0 >> shift & 255) as i32)
        };
        let lit = rgb(0xb9a9ff);
        for off in [rgba(0xffffff15), rgba(0xffffff45), rgb(0x9a9a9a)] {
            assert_eq!([between(off, lit, 0.0), between(off, lit, 1.0)], [off, lit]);
            let steps: Vec<_> = (0..=20)
                .map(|n| seen(between(off, lit, n as f32 / 20.0)))
                .collect();
            for channel in 0..3 {
                let fits = |s: &[[i32; 3]]| s[1][channel] >= s[0][channel] - 1;
                assert!(steps.windows(2).all(fits), "{off:?} {steps:?}");
            }
        }
    }
}
