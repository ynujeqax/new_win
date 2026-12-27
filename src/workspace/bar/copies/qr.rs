//! A QR code for a link, so that a phone opens what was copied here. Nothing
//! leaves the computer. ISO/IEC 18004, bytes only, up to version 15.

/// For every version: how many bytes repair a block, and how many blocks there
/// are. First with little to repair, then with more.
const REPAIR: [[(usize, usize); 15]; 2] = [
    [
        (7, 1),
        (10, 1),
        (15, 1),
        (20, 1),
        (26, 1),
        (18, 2),
        (20, 2),
        (24, 2),
        (30, 2),
        (18, 4),
        (20, 4),
        (24, 4),
        (26, 4),
        (30, 4),
        (22, 6),
    ],
    [
        (10, 1),
        (16, 1),
        (26, 1),
        (18, 2),
        (24, 2),
        (16, 4),
        (18, 4),
        (22, 4),
        (22, 5),
        (26, 5),
        (30, 5),
        (22, 8),
        (22, 9),
        (24, 9),
        (24, 10),
    ],
];

pub(super) struct Code {
    pub side: usize,
    dark: Vec<bool>,
    /// The squares that belong to the pattern and not to the data.
    fixed: Vec<bool>,
}

/// The squares that are left for data and repair.
fn room(version: usize) -> usize {
    let all = (16 * version + 128) * version + 64;
    let marks = version / 7 + 2;
    match version {
        1 => all,
        2..7 => all - ((25 * marks - 10) * marks - 55),
        _ => all - ((25 * marks - 10) * marks - 55) - 36,
    }
}

/// How many bytes of data a version has.
fn bytes(version: usize, strong: bool) -> usize {
    let (repair, blocks) = REPAIR[usize::from(strong)][version - 1];
    room(version) / 8 - repair * blocks
}

/// The length of a text takes one byte, or two in a large code.
fn holds(version: usize, strong: bool) -> usize {
    bytes(version, strong) - if version < 10 { 2 } else { 3 }
}

/// A product in the field of 256 numbers that the repair counts in.
fn times(a: u8, b: u8) -> u8 {
    let mut out = 0;
    for bit in (0..8).rev() {
        out = (out << 1) ^ if out & 0x80 == 0 { 0 } else { 0x1d };
        if b >> bit & 1 != 0 {
            out ^= a;
        }
    }
    out
}

/// The bytes that repair a block: what is left of it after a division.
fn repair(data: &[u8], count: usize) -> Vec<u8> {
    let mut by = vec![0; count];
    by[count - 1] = 1;
    let mut root = 1;
    for _ in 0..count {
        for n in 0..count {
            by[n] = times(by[n], root) ^ by.get(n + 1).copied().unwrap_or(0);
        }
        root = times(root, 2);
    }
    let mut left = vec![0; count];
    for byte in data {
        let first = byte ^ left[0];
        left.rotate_left(1);
        left[count - 1] = 0;
        for (left, by) in left.iter_mut().zip(&by) {
            *left ^= times(*by, first);
        }
    }
    left
}

/// The text with its head and the filling, then the repair, in the order in
/// which the squares take them.
fn words(text: &[u8], version: usize, strong: bool) -> Vec<u8> {
    // Bytes, their number, the text: everything is half a byte off.
    let mut half = vec![4];
    let count = text.len();
    for shift in if version < 10 { 0..2 } else { 0..4 }.rev() {
        half.push((count >> (4 * shift)) as u8 & 15);
    }
    half.extend(text.iter().flat_map(|byte| [byte >> 4, byte & 15]));
    half.push(0);
    let mut data: Vec<_> = half.chunks(2).map(|two| two[0] << 4 | two[1]).collect();
    let fill = [0xec, 0x11].into_iter().cycle();
    data.extend(fill.take(bytes(version, strong) - data.len()));

    let (count, blocks) = REPAIR[usize::from(strong)][version - 1];
    let (short, longer) = (data.len() / blocks, data.len() % blocks);
    let mut rest = &data[..];
    let mut parts = Vec::new();
    for n in 0..blocks {
        let (part, after) = rest.split_at(short + usize::from(n >= blocks - longer));
        parts.push((part, repair(part, count)));
        rest = after;
    }
    let mut out = Vec::with_capacity(room(version) / 8);
    for n in 0..=short {
        out.extend(parts.iter().filter_map(|(part, _)| part.get(n)));
    }
    for n in 0..count {
        out.extend(parts.iter().map(|(_, repair)| repair[n]));
    }
    out
}

/// Which squares a mask turns over.
fn turns(mask: u32, x: usize, y: usize) -> bool {
    0 == match mask {
        0 => (x + y) % 2,
        1 => y % 2,
        2 => x % 3,
        3 => (x + y) % 3,
        4 => (x / 3 + y / 2) % 2,
        5 => x * y % 2 + x * y % 3,
        6 => (x * y % 2 + x * y % 3) % 2,
        _ => ((x + y) % 2 + x * y % 3) % 2,
    }
}

impl Code {
    /// None for a text that is too long to be read from a screen.
    pub fn new(text: &str) -> Option<Self> {
        let text = text.as_bytes();
        let version = (1..=15).find(|&v| text.len() <= holds(v, false))?;
        // More to repair when it costs no larger code.
        let strong = text.len() <= holds(version, true);
        let side = 17 + 4 * version;
        let mut code = Self {
            side,
            dark: vec![false; side * side],
            fixed: vec![false; side * side],
        };
        code.pattern(version);
        code.fill(&words(text, version, strong));
        let best = (0..8).min_by_key(|&mask| {
            code.mask(mask, strong);
            let bad = code.bad();
            code.turn(mask);
            bad
        });
        code.mask(best.unwrap_or(0), strong);
        Some(code)
    }

    pub fn dark(&self, x: usize, y: usize) -> bool {
        self.dark[y * self.side + x]
    }

    fn fix(&mut self, x: usize, y: usize, dark: bool) {
        self.dark[y * self.side + x] = dark;
        self.fixed[y * self.side + x] = true;
    }

    fn pattern(&mut self, version: usize) {
        let end = self.side - 1;
        for n in 0..=end {
            self.fix(6, n, n % 2 == 0);
            self.fix(n, 6, n % 2 == 0);
        }
        // The three corners by which a camera finds the code, with an edge.
        for (cx, cy) in [(3, 3), (end - 3, 3), (3, end - 3)] {
            for y in cy.saturating_sub(4)..=(cy + 4).min(end) {
                for x in cx.saturating_sub(4)..=(cx + 4).min(end) {
                    let far = x.abs_diff(cx).max(y.abs_diff(cy));
                    self.fix(x, y, far != 2 && far != 4);
                }
            }
        }
        let places = Self::marks(version);
        let last = places.len().saturating_sub(1);
        for (n, &cy) in places.iter().enumerate() {
            for (m, &cx) in places.iter().enumerate() {
                if [(0, 0), (0, last), (last, 0)].contains(&(n, m)) {
                    continue;
                }
                for y in cy - 2..=cy + 2 {
                    for x in cx - 2..=cx + 2 {
                        self.fix(x, y, x.abs_diff(cx).max(y.abs_diff(cy)) != 1);
                    }
                }
            }
        }
        // Their place is taken now, what stands there comes with the mask.
        self.format(0);
        if version >= 7 {
            let mut left = version;
            for _ in 0..12 {
                left = (left << 1) ^ ((left >> 11) * 0x1f25);
            }
            let bits = version << 12 | left;
            for n in 0..18 {
                let (a, b) = (end - 10 + n % 3, n / 3);
                self.fix(a, b, bits >> n & 1 != 0);
                self.fix(b, a, bits >> n & 1 != 0);
            }
        }
    }

    /// The middles of the small marks, in both directions.
    fn marks(version: usize) -> Vec<usize> {
        if version == 1 {
            return Vec::new();
        }
        let count = version / 7 + 2;
        let step = (version * 8 + count * 3 + 5) / (count * 4 - 4) * 2;
        let last = 17 + 4 * version - 7;
        let mut out: Vec<_> = (0..count - 1).rev().map(|n| last - n * step).collect();
        out.insert(0, 6);
        out
    }

    /// How much can be repaired and which mask there is, written twice.
    fn format(&mut self, data: usize) {
        let mut left = data;
        for _ in 0..10 {
            left = (left << 1) ^ ((left >> 9) * 0x537);
        }
        let bits = (data << 10 | left) ^ 0x5412;
        let bit = |n: usize| bits >> n & 1 != 0;
        let side = self.side;
        for n in 0..15 {
            // Down beside the first corner, and then to the left below it.
            let (x, y) = match n {
                0..6 => (8, n),
                6 | 7 => (8, n + 1),
                8 => (7, 8),
                _ => (14 - n, 8),
            };
            self.fix(x, y, bit(n));
            let (x, y) = match n {
                0..8 => (side - 1 - n, 8),
                _ => (8, side - 15 + n),
            };
            self.fix(x, y, bit(n));
        }
        self.fix(8, side - 8, true);
    }

    /// Two columns at a time, up and down, from the right.
    fn fill(&mut self, words: &[u8]) {
        let mut bits = words
            .iter()
            .flat_map(|byte| (0..8).rev().map(move |n| byte >> n & 1 != 0));
        let (side, mut right, mut up) = (self.side, self.side - 1, true);
        while right > 0 {
            // The column of the pattern does not count.
            if right == 6 {
                right = 5;
            }
            for n in 0..side {
                let y = if up { side - 1 - n } else { n };
                for x in [right, right - 1] {
                    if !self.fixed[y * side + x] {
                        self.dark[y * side + x] = bits.next().unwrap_or(false);
                    }
                }
            }
            up = !up;
            right = right.saturating_sub(2);
        }
    }

    fn mask(&mut self, mask: u32, strong: bool) {
        self.format(usize::from(!strong) << 3 | mask as usize);
        self.turn(mask);
    }

    fn turn(&mut self, mask: u32) {
        for y in 0..self.side {
            for x in 0..self.side {
                let n = y * self.side + x;
                self.dark[n] ^= !self.fixed[n] && turns(mask, x, y);
            }
        }
    }

    /// How hard it is for a camera to read this.
    fn bad(&self) -> usize {
        let side = self.side;
        let mut bad = 0;
        for across in [true, false] {
            let at = |a: usize, b: usize| match across {
                true => self.dark(b, a),
                false => self.dark(a, b),
            };
            for a in 0..side {
                // The same for a long time.
                let mut run = 0;
                for b in 0..side {
                    run = if b > 0 && at(a, b) == at(a, b - 1) {
                        run + 1
                    } else {
                        1
                    };
                    bad += match run {
                        5 => 3,
                        6.. => 1,
                        _ => 0,
                    };
                }
                // What looks like a corner.
                for b in 0..side - 10 {
                    let row = (0..11).fold(0, |row, n| row << 1 | u32::from(at(a, b + n)));
                    if matches!(row, 0b10111010000 | 0b00001011101) {
                        bad += 40;
                    }
                }
            }
        }
        for y in 1..side {
            for x in 1..side {
                let all = [(x - 1, y), (x, y - 1), (x - 1, y - 1)];
                if all.iter().all(|&(a, b)| self.dark(a, b) == self.dark(x, y)) {
                    bad += 3;
                }
            }
        }
        // As much dark as light is best.
        let dark = self.dark.iter().filter(|dark| **dark).count();
        bad + (dark * 20).abs_diff(side * side * 10) / (side * side) * 10
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_version_holds_what_the_standard_says() {
        let little = [
            17, 32, 53, 78, 106, 134, 154, 192, 230, 271, 321, 367, 425, 458, 520,
        ];
        let more = [
            14, 26, 42, 62, 84, 106, 122, 152, 180, 213, 251, 287, 331, 362, 412,
        ];
        for version in 1..=15 {
            assert_eq!(holds(version, false), little[version - 1], "{version}");
            assert_eq!(holds(version, true), more[version - 1], "{version}");
        }
        assert_eq!(Code::marks(7), [6, 22, 38]);
        assert_eq!(Code::marks(14), [6, 26, 46, 66]);
        assert_eq!(Code::marks(15), [6, 26, 48, 70]);
        assert!(Code::new(&"a".repeat(521)).is_none());
    }

    #[test]
    fn the_repair_is_the_one_of_the_known_example() {
        // «HELLO WORLD» in version 1, as in many descriptions of the standard.
        let data = [
            32, 91, 11, 120, 209, 114, 220, 77, 67, 64, 236, 17, 236, 17, 236, 17,
        ];
        let expected = [196, 35, 39, 119, 235, 215, 231, 226, 93, 23];
        assert_eq!(repair(&data, 10), expected);
    }

    #[test]
    fn the_signs_beside_the_corners_are_those_of_the_standard() {
        let mut code = Code::new(&"a".repeat(150)).unwrap();
        assert_eq!(code.side, 45);
        let known = [
            (true, 0, 0b101010000010010),
            (true, 5, 0b100000011001110),
            (false, 0, 0b111011111000100),
            (false, 7, 0b110100101110110),
        ];
        for (strong, mask, bits) in known {
            code.format(usize::from(!strong) << 3 | mask);
            let read = (0..8).map(|x| (44 - x, 8)).chain((38..45).map(|y| (8, y)));
            let read = read.enumerate().filter(|(_, (x, y))| code.dark(*x, *y));
            assert_eq!(
                read.map(|(n, _)| 1 << n).sum::<i32>(),
                bits,
                "{strong} {mask}"
            );
        }
        // The version, which only large codes write.
        let read = (0..18).filter(|n| code.dark(34 + n % 3, n / 3));
        assert_eq!(read.map(|n| 1 << n).sum::<i32>(), 0b000111110010010100);
        assert!(!code.dark(7, 7) && code.dark(8, 37) && code.dark(22, 22));
    }

    /// Reads a code again as a camera does, after its corners are found.
    fn read(code: &Code) -> String {
        let version = (code.side - 17) / 4;
        let bit = |x, y| usize::from(code.dark(x, y));
        let mut head = 0;
        for x in [0, 1, 2, 3, 4, 5, 7, 8] {
            head = head << 1 | bit(x, 8);
        }
        for y in [7, 5, 4, 3, 2, 1, 0] {
            head = head << 1 | bit(8, y);
        }
        let head = (head ^ 0x5412) >> 10;
        let (strong, mask) = (head >> 3 == 0, head as u32 & 7);
        let mut plain = Code {
            side: code.side,
            dark: code.dark.clone(),
            fixed: vec![false; code.dark.len()],
        };
        plain.pattern(version);
        plain.turn(mask);
        let mut bits = Vec::new();
        let (mut right, mut up) = (code.side - 1, true);
        while right > 0 {
            right -= usize::from(right == 6);
            for n in 0..code.side {
                let y = if up { code.side - 1 - n } else { n };
                for x in [right, right - 1] {
                    if !plain.fixed[y * code.side + x] {
                        bits.push(plain.dark(x, y));
                    }
                }
            }
            up = !up;
            right = right.saturating_sub(2);
        }
        let all: Vec<u8> = bits
            .as_chunks::<8>()
            .0
            .iter()
            .map(|byte| byte.iter().fold(0, |all, bit| all << 1 | u8::from(*bit)))
            .collect();
        let (count, blocks) = REPAIR[usize::from(strong)][version - 1];
        let total = bytes(version, strong);
        let (short, longer) = (total / blocks, total % blocks);
        let mut parts = vec![Vec::new(); blocks];
        let mut from = all.iter();
        for n in 0..=short {
            for (m, part) in parts.iter_mut().enumerate() {
                if n < short || m >= blocks - longer {
                    part.push(*from.next().unwrap());
                }
            }
        }
        for n in 0..count {
            for part in &parts {
                assert_eq!(repair(part, count)[n], *from.next().unwrap());
            }
        }
        let data = parts.concat();
        let half: Vec<u8> = data.iter().flat_map(|b| [b >> 4, b & 15]).collect();
        assert_eq!(half[0], 4);
        let digits = if version < 10 { 2 } else { 4 };
        let number = |half: &[u8]| half.iter().fold(0, |all, &n| all << 4 | usize::from(n));
        let count = number(&half[1..1 + digits]);
        let text = half[1 + digits..].chunks(2).take(count);
        String::from_utf8(text.map(|two| number(two) as u8).collect()).unwrap()
    }

    #[test]
    fn what_is_written_can_be_read_in_every_version() {
        let mut last = 0;
        for long in [
            1, 14, 15, 32, 40, 78, 100, 134, 150, 192, 230, 271, 300, 367, 425, 458, 520,
        ] {
            let text: String = "https://example.com/ґ/"
                .chars()
                .cycle()
                .take(long)
                .collect();
            let text = text.replace('ґ', "g");
            let code = Code::new(&text).unwrap();
            assert_eq!(read(&code), text);
            assert!(code.side >= last, "{long}");
            last = code.side;
        }
        assert_eq!(last, 77);
        assert_eq!(
            read(&Code::new("https://приклад.укр/ґава").unwrap()),
            "https://приклад.укр/ґава"
        );
    }

    /// For another reader: every code as rows of 0 and 1.
    #[test]
    fn a_code_is_written_down_for_another_reader() {
        let Some(to) = std::env::var_os("NEW_WIN_QR") else {
            return;
        };
        let long = format!("https://example.com/?q={}", "abc123/".repeat(50));
        let mut out = String::new();
        for text in [
            "a",
            "https://example.com/new-win?tab=files",
            &long[..150],
            &long,
        ] {
            let code = Code::new(text).unwrap();
            let squares = code.dark.iter().map(|dark| if *dark { '1' } else { '0' });
            out += &format!("{text}\t{}\t{}\n", code.side, squares.collect::<String>());
        }
        std::fs::write(to, out).unwrap();
    }
}
