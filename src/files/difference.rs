//! What differs between two texts: which lines are the same, and in a line that
//! was changed, which words.
use std::{collections::HashMap, hash::Hash, ops::Range};

/// Lines that both texts have, or a place where they differ, as the lines of
/// the first and of the second text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub same: bool,
    pub old: Range<usize>,
    pub new: Range<usize>,
}

/// After so many differences the rest counts as one, so that two texts with
/// nothing in common keep nobody waiting.
const MOST: usize = 1_000;

/// Both lists as parts that follow each other, equal ones and others in turn.
pub fn parts<T: Eq + Hash>(old: &[T], new: &[T]) -> Vec<Part> {
    // Numbers are compared faster than lines.
    let mut known = HashMap::new();
    let mut numbers = |all| -> Vec<usize> {
        let all: &[T] = all;
        let number = |one| {
            let next = known.len();
            *known.entry(one).or_insert(next)
        };
        all.iter().map(number).collect()
    };
    let (a, b) = (numbers(old), numbers(new));
    let same = |two: &(&usize, &usize)| two.0 == two.1;
    let before = a.iter().zip(&b).take_while(same).count();
    let (inner, other) = (&a[before..], &b[before..]);
    let ends = inner.iter().rev().zip(other.iter().rev());
    let after = ends.take_while(same).count();
    let inner = &inner[..inner.len() - after];
    let other = &other[..other.len() - after];

    let mut all: Vec<Part> = Vec::new();
    let mut add = |same: bool, old: Range<usize>, new: Range<usize>| {
        if old.is_empty() && new.is_empty() {
            return;
        }
        match all.last_mut().filter(|last| last.same == same) {
            Some(last) => (last.old.end, last.new.end) = (old.end, new.end),
            None => all.push(Part { same, old, new }),
        }
    };
    add(true, 0..before, 0..before);
    let mut at = (before, before);
    for (x, y) in shared(inner, other) {
        let (x, y) = (before + x, before + y);
        add(false, at.0..x, at.1..y);
        add(true, x..x + 1, y..y + 1);
        at = (x + 1, y + 1);
    }
    let end = (a.len() - after, b.len() - after);
    add(false, at.0..end.0, at.1..end.1);
    add(true, end.0..a.len(), end.1..b.len());
    all
}

/// The places of what both have, in their order and as many as there can be.
/// Eugene Myers: "An O(ND) Difference Algorithm and Its Variations", 1986.
fn shared(a: &[usize], b: &[usize]) -> Vec<(usize, usize)> {
    let (n, m) = (a.len() as i32, b.len() as i32);
    let middle = MOST as i32 + 1;
    // How far the first list was read on every diagonal, and the same after
    // every number of differences.
    let mut far = vec![0; 2 * middle as usize + 1];
    let mut steps: Vec<Vec<i32>> = Vec::new();
    let mut end = None;
    for d in 0..middle {
        for k in (-d..=d).step_by(2) {
            let at = (middle + k) as usize;
            let mut x = match k == -d || k != d && far[at - 1] < far[at + 1] {
                true => far[at + 1],
                false => far[at - 1] + 1,
            };
            while x < n && x - k < m && a[x as usize] == b[(x - k) as usize] {
                x += 1;
            }
            far[at] = x;
            if x >= n && x - k >= m {
                end = Some((n, m));
                break;
            }
        }
        steps.push(far[(middle - d) as usize..=(middle + d) as usize].to_vec());
        if end.is_some() {
            break;
        }
    }
    // Too many differences: what was read furthest counts.
    let (mut x, mut y) = end.unwrap_or_else(|| {
        let d = middle - 1;
        let ends = (-d..=d).step_by(2).map(|k| {
            let x = far[(middle + k) as usize];
            (x, x - k)
        });
        let inside = ends.filter(|&(x, y)| x <= n && (0..=m).contains(&y));
        inside.max_by_key(|(x, y)| x + y).unwrap_or_default()
    });
    let mut pairs = Vec::new();
    for d in (1..steps.len() as i32).rev() {
        let last = |k: i32| steps[d as usize - 1][(k + d - 1) as usize];
        let k = x - y;
        let down = k == -d || k != d && last(k - 1) < last(k + 1);
        let from = if down { k + 1 } else { k - 1 };
        let start = last(from) + i32::from(!down);
        while x > start {
            (x, y) = (x - 1, y - 1);
            pairs.push((x as usize, y as usize));
        }
        x = last(from);
        y = x - from;
    }
    while x > 0 && y > 0 {
        (x, y) = (x - 1, y - 1);
        pairs.push((x as usize, y as usize));
    }
    pairs.reverse();
    pairs
}

/// Words, spaces between them, and every other sign on its own.
fn pieces(line: &str) -> Vec<Range<usize>> {
    let kind = |c: char| match c {
        _ if c.is_alphanumeric() || c == '_' => 1,
        _ if c.is_whitespace() => 2,
        _ => 0,
    };
    let mut all: Vec<Range<usize>> = Vec::new();
    let mut last = 0;
    for (at, c) in line.char_indices() {
        let end = at + c.len_utf8();
        let kind = kind(c);
        match all.last_mut().filter(|_| kind > 0 && kind == last) {
            Some(piece) => piece.end = end,
            None => all.push(at..end),
        }
        last = kind;
    }
    all
}

/// What differs in two lines, as bytes of both. Nothing when they have so
/// little in common that one is no change of the other.
pub fn words(old: &str, new: &str) -> Option<[Vec<Range<usize>>; 2]> {
    let (first, second) = (pieces(old), pieces(new));
    let own = |line: &str, all: &[Range<usize>]| -> Vec<String> {
        all.iter().map(|piece| line[piece.clone()].into()).collect()
    };
    let parts = parts(&own(old, &first), &own(new, &second));
    let letters = |text: &str| text.chars().filter(|c| !c.is_whitespace()).count();
    let same: usize = parts
        .iter()
        .filter(|part| part.same)
        .flat_map(|part| &first[part.old.clone()])
        .map(|piece| letters(&old[piece.clone()]))
        .sum();
    if same * 5 < letters(old).max(letters(new)) * 2 {
        return None;
    }
    let mut found: [Vec<Range<usize>>; 2] = Default::default();
    for part in parts.iter().filter(|part| !part.same) {
        let sides = [
            (&first[part.old.clone()], old),
            (&second[part.new.clone()], new),
        ];
        for ((pieces, line), found) in sides.into_iter().zip(&mut found) {
            let (Some(from), Some(to)) = (pieces.first(), pieces.last()) else {
                continue;
            };
            let next = from.start..to.end;
            // Only a space between two changed words is no word of its own.
            match found.last_mut() {
                Some(last) if line[last.end..next.start].trim().is_empty() => last.end = next.end,
                _ => found.push(next),
            }
        }
    }
    Some(found)
}

/// The marks around words that were changed in a line.
pub const BEGIN: char = '\u{1}';
pub const END: char = '\u{2}';
/// So many equal lines stay before and after a change.
const AROUND: usize = 3;
/// Nobody reads more, and a field would take long to show it.
const SHOWN: usize = 256 << 10;

/// Two texts as one with only what differs and some lines around. Every line
/// begins with a sign: a space for a line of both, `-` and `+` for one that only
/// the first or the second has, `~` and a number for equal lines left out.
/// Nothing when no line differs.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Compared {
    pub text: String,
    /// The lines that only the first text has, and only the second.
    pub gone: usize,
    pub new: usize,
    /// There are more differences than the text shows.
    pub more: bool,
}

pub fn compared(old: &str, new: &str) -> Compared {
    // The ends of lines may differ, and the marks are only ours.
    let clean = |text: &str| {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        text.replace([BEGIN, END], " ")
    };
    let (old, new) = (clean(old), clean(new));
    let (a, b): (Vec<_>, Vec<_>) = (old.lines().collect(), new.lines().collect());
    let all = parts(&a, &b);
    let mut found = Compared::default();
    if all.iter().all(|part| part.same) {
        return found;
    }
    let mut add = |sign: char, line: &str| {
        if !found.text.is_empty() {
            found.text.push('\n');
        }
        found.text.push(sign);
        found.text.push_str(line);
        found.more = found.text.len() > SHOWN;
        !found.more
    };
    'all: for (n, part) in all.iter().enumerate() {
        let (old, new) = (&a[part.old.clone()], &b[part.new.clone()]);
        if !part.same {
            let [old, new] = marked(old, new);
            let old = old.iter().map(|line| ('-', line));
            for (sign, line) in old.chain(new.iter().map(|line| ('+', line))) {
                if !add(sign, line) {
                    break 'all;
                }
            }
            continue;
        }
        let before = if n == 0 { 0 } else { AROUND };
        let after = if n + 1 == all.len() { 0 } else { AROUND };
        // A single line takes no more room than the words about it.
        let left = new.len().saturating_sub(before + after);
        let (before, left) = match left {
            0 | 1 => (new.len(), 0),
            _ => (before, left),
        };
        for line in &new[..before] {
            add(' ', line);
        }
        if left > 0 {
            add('~', &left.to_string());
            for line in &new[before + left..] {
                add(' ', line);
            }
        }
    }
    let other = |part: &&Part| !part.same;
    found.gone = all.iter().filter(other).map(|part| part.old.len()).sum();
    found.new = all.iter().filter(other).map(|part| part.new.len()).sum();
    found
}

/// The lines of one place with marks around the words that differ, where a line
/// of the second text is a change of one of the first.
fn marked(old: &[&str], new: &[&str]) -> [Vec<String>; 2] {
    const MANY: usize = 4_000;
    let own = |lines: &[&str]| lines.iter().map(|line| (*line).to_owned()).collect();
    let mut all: [Vec<String>; 2] = [own(old), own(new)];
    let alike = old.len() == new.len();
    if !alike && old.len() * new.len() > MANY {
        return all;
    }
    let with = |line: &str, places: &[Range<usize>]| {
        let (mut out, mut from) = (String::with_capacity(line.len() + 2 * places.len()), 0);
        for place in places {
            out.push_str(&line[from..place.start]);
            out.push(BEGIN);
            out.push_str(&line[place.clone()]);
            out.push(END);
            from = place.end;
        }
        out.push_str(&line[from..]);
        out
    };
    let mut next = 0;
    for (n, line) in new.iter().enumerate() {
        let mut places = if alike { n..n + 1 } else { next..old.len() };
        let found = places.find_map(|at| Some((at, words(old[at], line)?)));
        if let Some((at, [first, second])) = found {
            all[0][at] = with(old[at], &first);
            all[1][n] = with(line, &second);
            next = at + 1;
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every part once more, and whether the parts make up both lists.
    fn told<T: Eq + Hash + std::fmt::Debug>(old: &[T], new: &[T]) -> Vec<Part> {
        let all = parts(old, new);
        let mut at = (0, 0);
        for (n, part) in all.iter().enumerate() {
            assert_eq!((part.old.start, part.new.start), at);
            assert!(n == 0 || all[n - 1].same != part.same);
            assert!(!part.old.is_empty() || !part.new.is_empty());
            assert!(!part.same || old[part.old.clone()] == new[part.new.clone()]);
            at = (part.old.end, part.new.end);
        }
        assert_eq!(at, (old.len(), new.len()));
        all
    }

    fn same(parts: &[Part]) -> usize {
        let same = parts.iter().filter(|part| part.same);
        same.map(|part| part.old.len()).sum()
    }

    #[test]
    fn the_longest_common_order_stays() {
        let letters = |text: &str| text.chars().collect::<Vec<_>>();
        let count = |a: &str, b: &str| same(&told(&letters(a), &letters(b)));
        assert_eq!(count("abcabba", "cbabac"), 4);
        assert_eq!(count("", ""), 0);
        assert_eq!(count("", "ab"), 0);
        assert_eq!(count("ab", ""), 0);
        assert_eq!(count("same", "same"), 4);
        assert_eq!(count("xaby", "zabw"), 2);
        assert_eq!(count("aXbXc", "abc"), 3);
        // Against the slow and simple way, for many small lists.
        let mut seed = 7u32;
        let mut next = |most: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % most
        };
        for _ in 0..400 {
            let mut list = || -> Vec<u32> {
                let count = next(14);
                (0..count).map(|_| next(4)).collect()
            };
            let (a, b) = (list(), list());
            let mut most = vec![vec![0; b.len() + 1]; a.len() + 1];
            for x in 0..a.len() {
                for y in 0..b.len() {
                    most[x + 1][y + 1] = match a[x] == b[y] {
                        true => most[x][y] + 1,
                        false => most[x][y + 1].max(most[x + 1][y]),
                    };
                }
            }
            assert_eq!(same(&told(&a, &b)), most[a.len()][b.len()], "{a:?} {b:?}");
        }
    }

    #[test]
    fn two_foreign_texts_end_soon_and_keep_their_beginning() {
        let old: Vec<_> = (0..60_000).collect();
        let mut new: Vec<_> = (100_000..160_000).collect();
        assert_eq!(told(&old, &new).len(), 1);
        new[..500].copy_from_slice(&old[..500]);
        new[600] = 550;
        let parts = told(&old, &new);
        assert_eq!((parts[0].same, parts[0].old.clone()), (true, 0..500));
        let line = |n: i32| if n % 3 == 0 { -n } else { n };
        // Two of three lines stay, and there are more changes than are looked for.
        let changed: Vec<_> = old.iter().map(|&n| line(n + 1)).collect();
        let own: Vec<_> = old.iter().map(|&n| n + 1).collect();
        assert!(same(&told(&own, &changed)) > 500);
    }

    #[test]
    fn changed_words_are_found_in_a_line() {
        let of = |old: &str, new: &str| {
            words(old, new).map(|[a, b]| {
                let text = |line: &str, all: Vec<Range<usize>>| -> Vec<String> {
                    all.into_iter().map(|r| line[r].to_owned()).collect()
                };
                (text(old, a), text(new, b))
            })
        };
        let (old, new) = of(
            "Ціна договору 1500 грн на місяць",
            "Ціна договору 1800 грн на місяць",
        )
        .unwrap();
        assert_eq!((old, new), (vec!["1500".into()], vec!["1800".into()]));
        let (old, new) = of("let a = old_name(1);", "let a = new_name(1, 2);").unwrap();
        assert_eq!(old, ["old_name"]);
        assert_eq!(new, ["new_name", ", 2"]);
        // Two changed words beside each other are one place.
        let (old, new) = of(
            "one two three four five six",
            "one zwei drei four five six",
        )
        .unwrap();
        assert_eq!((old, new), (vec!["two three".into()], vec!["zwei drei".into()]));
        assert_eq!(of("nothing here is alike", "зовсім інший рядок"), None);
        assert_eq!(of("", "new"), None);
        assert_eq!(of("a", "a"), Some((vec![], vec![])));
    }

    #[test]
    fn two_texts_become_one_with_only_the_changes() {
        let text = |lines: std::ops::Range<i32>| -> Vec<String> {
            lines.map(|n| format!("line {n}")).collect()
        };
        let old = text(1..31);
        let mut new = old.clone();
        new[9] = "line ten".into();
        new.remove(19);
        new.insert(29, "one more".into());
        // Neither the ends of the lines nor our own marks count.
        let found = compared(&old.join("\r\n"), &(new.join("\n") + "\n"));
        let lines: Vec<_> = found.text.lines().collect();
        assert_eq!(
            lines,
            [
                "~6",
                " line 7",
                " line 8",
                " line 9",
                "-line \u{1}10\u{2}",
                "+line \u{1}ten\u{2}",
                " line 11",
                " line 12",
                " line 13",
                "~3",
                " line 17",
                " line 18",
                " line 19",
                "-line 20",
                " line 21",
                " line 22",
                " line 23",
                "~4",
                " line 28",
                " line 29",
                " line 30",
                "+one more",
            ]
        );
        assert_eq!((found.gone, found.new, found.more), (2, 2, false));
        assert_eq!(compared("a\r\nb", "a\nb\n"), Compared::default());
        assert_eq!(compared("a\u{1}b", "a b"), Compared::default());
        assert_eq!(compared("", "a").text, "+a");
        // A changed line is found also when its place has other new ones.
        let found = compared("start\nlet total = 5;", "start\n// a note\nlet total = 7;");
        let wanted = " start\n-let total = \u{1}5\u{2};\n+// a note\n+let total = \u{1}7\u{2};";
        assert_eq!(found.text, wanted);
        let long = "word ".repeat(80_000);
        let found = compared(&long.replace(' ', "\n"), "other");
        assert!(found.more && found.text.len() < SHOWN + 100);
        assert_eq!((found.gone, found.new), (80_000, 1));
    }
}
