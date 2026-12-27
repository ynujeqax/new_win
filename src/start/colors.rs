//! A colour as it is written: «#8a7cff», «#fa0», «rgb(138, 124, 255)».
use super::calculation::{About, Answer};

pub fn parse(text: &str) -> Option<[u8; 3]> {
    let text = text.trim();
    if let Some(digits) = text.strip_prefix('#') {
        let digit = |n: usize| digits.chars().nth(n)?.to_digit(16);
        let [r, g, b] = match digits.len() {
            3 => [0, 1, 2].map(|n| Some(digit(n)? * 17)),
            6 => [0, 2, 4].map(|n| Some(digit(n)? * 16 + digit(n + 1)?)),
            _ => return None,
        };
        return Some([r? as u8, g? as u8, b? as u8]);
    }
    let start = text.get(..4).filter(|s| s.eq_ignore_ascii_case("rgb("))?;
    let inside = text[start.len()..].strip_suffix(')')?;
    let mut parts = inside.split([',', ' ']).filter(|part| !part.is_empty());
    let mut part = || parts.next()?.parse().ok();
    let rgb = [part()?, part()?, part()?];
    parts.next().is_none().then_some(rgb)
}

pub fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

pub fn ways([r, g, b]: [u8; 3]) -> [(&'static str, String); 3] {
    let [x, y, z] = [r, g, b].map(|c| f32::from(c) / 255.0);
    let (most, least) = (x.max(y).max(z), x.min(y).min(z));
    let (light, wide) = ((most + least) / 2.0, most - least);
    let full = match wide {
        0.0 => 0.0,
        _ => wide / (1.0 - (2.0 * light - 1.0).abs()),
    };
    let turn = match wide {
        0.0 => 0.0,
        _ if most == x => ((y - z) / wide).rem_euclid(6.0),
        _ if most == y => (z - x) / wide + 2.0,
        _ => (x - y) / wide + 4.0,
    };
    let (turn, full, light) = (turn * 60.0, full * 100.0, light * 100.0);
    [
        ("HEX", hex([r, g, b])),
        ("RGB", format!("rgb({r}, {g}, {b})")),
        ("HSL", format!("hsl({turn:.0}, {full:.0}%, {light:.0}%)")),
    ]
}

/// The other way to write it stands first, because that one is worth a copy.
pub fn answer(text: &str) -> Option<Answer> {
    let rgb = parse(text)?;
    let [(_, hex), (_, other), (_, hsl)] = ways(rgb);
    let (display, same) = match text.trim_start().starts_with('#') {
        true => (other, hex),
        false => (hex, other),
    };
    Some(Answer {
        number: display.clone(),
        with_unit: display.clone(),
        display,
        detail: format!("{same} · {hsl}"),
        about: About::Color(rgb),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_is_read_in_the_usual_ways() {
        assert_eq!(parse(" #fa0 "), Some([255, 170, 0]));
        for same in ["#8A7CFF", "rgb(138, 124, 255)", "RGB(138 124 255)"] {
            assert_eq!(parse(same), Some([138, 124, 255]), "{same}");
        }
        for wrong in [
            "",
            "#",
            "#fa",
            "fa0",
            "#ggg",
            "#фa",
            "#1234567",
            "rgb",
            "rgb()",
            "rgb(1, 2)",
            "rgb(1, 2, 256)",
            "rgb(1, 2, 3, 4)",
            "ргб(1, 2, 3)",
        ] {
            assert_eq!(parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_color_is_written_in_three_ways() {
        let all = |rgb| ways(rgb).map(|(_, value)| value).join(" ");
        assert_eq!(
            all([138, 124, 255]),
            "#8a7cff rgb(138, 124, 255) hsl(246, 100%, 74%)"
        );
        assert_eq!(all([255; 3]), "#ffffff rgb(255, 255, 255) hsl(0, 0%, 100%)");
        assert!(all([255, 0, 128]).ends_with("hsl(330, 100%, 50%)"));
        assert!(all([0, 128, 0]).ends_with("hsl(120, 100%, 25%)"));
        let shown = |text| answer(text).map(|a| (a.display, a.detail)).unwrap();
        assert_eq!(shown("#fff").0, "rgb(255, 255, 255)");
        let (value, below) = shown("rgb(0, 0, 0)");
        assert_eq!(
            (&*value, &*below),
            ("#000000", "rgb(0, 0, 0) · hsl(0, 0%, 0%)")
        );
    }
}
