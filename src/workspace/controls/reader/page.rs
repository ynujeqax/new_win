//! A Markdown file as a page: its headings, lists, tables and links as they are
//! meant, without the marks that make them. Marks that are not understood stay
//! as text, so nothing of a file is lost silently. As everywhere in the field,
//! every character of the file is escaped.
use super::{Language, Open, escape};
use std::{collections::HashMap, fmt::Write, iter::once, ops::Range};

/// The numbers of the colours in the markup.
pub const TEXT: usize = 1;
const FAINT: usize = 2;
const NUMBER: usize = 5;
pub const BRIGHT: usize = 7;
const LINE: usize = 8;
/// The frame around code. A ground would do as well, but the field draws all
/// text on the ground of a cell in white.
const FRAME: usize = 9;
const GROUND: usize = 10;
const LINK: usize = 11;

/// Lengths are twentieths of a point, 15 for a pixel at 100%.
const SIDE: i32 = 330;
/// Between two blocks, and between the points of a list.
const GAP: i32 = 180;
const CLOSE: i32 = 75;
/// From the edge of a cell to its text.
const INNER: i32 = 150;
/// From the mark of a point to its text.
const STEP: i32 = 330;
/// Deeper lists and quotes stay where the last step was.
const DEEP: usize = 8;
/// What is inside of so many blocks stays as it is written.
const DEEPEST: usize = 24;
/// The end of a link or of bold words is looked for only this far, so no file
/// can keep the window waiting.
const NEAR: usize = 1000;
/// A larger table stays as it is written. The field takes no more columns.
const COLUMNS: usize = 40;
const CELLS: usize = 4000;

#[derive(Default)]
pub struct Page {
    pub markup: String,
    /// Where the links are, in the characters of the field.
    pub links: Vec<(Range<i32>, String)>,
    /// What differs in a comparison, from its first character to its last.
    pub places: Vec<(i32, i32)>,
    /// Headings by the name that a link inside of the file has for them.
    heads: Vec<(String, i32)>,
    /// How many headings have the same name.
    same: HashMap<String, usize>,
    /// The width decides about something.
    pub rows: bool,
    at: i32,
    width: i32,
    /// `[name]: address`
    names: Vec<(String, String)>,
    /// The tag that keeps everything in the middle.
    middle: Option<String>,
    /// Something is above, so the next block keeps its distance.
    begun: bool,
    /// Blocks around this one.
    around: usize,
}

#[derive(Clone, Copy, Default)]
struct Place {
    left: i32,
    quoted: bool,
    deep: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Style {
    bold: bool,
    italic: bool,
    gone: bool,
    code: bool,
    faint: bool,
    link: Option<String>,
}

type Runs = Vec<(Style, String)>;

/// What the next block looks like.
struct Look {
    size: i32,
    line: i32,
    ink: usize,
    bold: bool,
    before: i32,
}

const BODY: Look = Look {
    size: 21,
    line: 330,
    ink: TEXT,
    bold: false,
    before: GAP,
};

pub fn page(text: &str, width: i32) -> Page {
    let mut page = Page {
        width,
        ..Page::default()
    };
    let lines: Vec<_> = text.split('\n').collect();
    let mut from = 0;
    // What programs keep before the text.
    if lines[0].trim_end() == "---"
        && let Some(end) = lines[1..].iter().position(|l| l.trim_end() == "---")
        && lines[1..=end].iter().any(|l| l.contains(':'))
    {
        page.code("yaml", &lines[1..=end], Place::default());
        from = end + 2;
    }
    page.names = lines.iter().filter_map(|line| name_of(line)).collect();
    page.blocks(&lines[from..], Place::default());
    page
}

/// `[name]: address "title"`
fn name_of(line: &str) -> Option<(String, String)> {
    let rest = line.trim_start().strip_prefix('[')?;
    let (name, rest) = rest.split_once("]:")?;
    let address = rest.split_whitespace().next()?;
    let address = address.trim_start_matches('<').trim_end_matches('>');
    let note = name.starts_with('^') || name.contains('[');
    (!note).then(|| (name.to_lowercase(), address.to_owned()))
}

/// A line of three or more of the same marks.
fn rule(line: &str) -> bool {
    let marks: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    marks.len() >= 3
        && ["-", "*", "_"]
            .iter()
            .any(|m| marks.replace(m, "").is_empty())
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let rest = line.trim_start().trim_start_matches('#');
    let level = line.trim_start().len() - rest.len();
    let real = (1..=6).contains(&level) && (rest.is_empty() || rest.starts_with([' ', '\t']));
    let text = rest.trim();
    let bare = text.trim_end_matches('#');
    let closed = bare.is_empty() || bare.ends_with([' ', '\t']);
    real.then_some((level, if closed { bare.trim_end() } else { text }))
}

fn fence(line: &str) -> Option<(char, usize, &str)> {
    let line = line.trim_start();
    let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let rest = line.trim_start_matches(mark);
    let count = line.len() - rest.len();
    // Three marks around words of a line are not a block.
    (count >= 3 && !rest.contains('`')).then(|| (mark, count, rest.trim()))
}

fn depth(line: &str) -> usize {
    let mut depth = 0;
    for c in line.chars() {
        match c {
            ' ' => depth += 1,
            '\t' => depth += 4 - depth % 4,
            _ => break,
        }
    }
    depth
}

/// The line without so many spaces before it.
fn without(line: &str, count: usize) -> &str {
    let mut depth = 0;
    for (at, c) in line.char_indices() {
        if depth >= count {
            return &line[at..];
        }
        match c {
            ' ' => depth += 1,
            '\t' => depth += 4 - depth % 4,
            _ => return &line[at..],
        }
    }
    ""
}

/// The mark of a point: how far its text is from the edge, and its number.
fn point(line: &str) -> Option<(usize, Option<&str>)> {
    let bare = line.trim_start();
    let digits = bare.bytes().take_while(u8::is_ascii_digit).count();
    let (mark, number) = if (1..10).contains(&digits) && bare[digits..].starts_with(['.', ')']) {
        (digits + 1, Some(&bare[..digits]))
    } else if bare.starts_with(['-', '*', '+']) && !rule(line) {
        (1, None)
    } else {
        return None;
    };
    let after = &bare[mark..];
    if !after.is_empty() && !after.starts_with([' ', '\t']) {
        return None;
    }
    // Five spaces and more belong to code in the point.
    let space = match depth(after) {
        n @ 1..=4 => n,
        _ => 1,
    };
    Some((depth(line) + mark + space, number))
}

/// The cells of a line of a table.
fn cells(line: &str) -> Vec<&str> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = match line.strip_suffix('|') {
        Some(rest) if !rest.ends_with('\\') => rest,
        _ => line,
    };
    let (mut all, mut from, mut code, mut skip) = (Vec::new(), 0, false, false);
    for (at, c) in line.char_indices() {
        if std::mem::take(&mut skip) {
            continue;
        }
        match c {
            '\\' => skip = true,
            '`' => code = !code,
            '|' if !code => {
                all.push(line[from..at].trim());
                from = at + 1;
            }
            _ => {}
        }
    }
    all.push(line[from..].trim());
    all
}

/// How the columns are aligned, when this is the line under their names.
fn columns(line: &str) -> Option<Vec<&'static str>> {
    let all = cells(line);
    let side = |cell: &&str| {
        let dashes = cell.trim_matches(':');
        (!dashes.is_empty() && dashes.bytes().all(|b| b == b'-')).then(|| {
            match (cell.starts_with(':'), cell.ends_with(':')) {
                (true, true) => r"\qc",
                (false, true) => r"\qr",
                _ => r"\ql",
            }
        })
    };
    line.contains('-').then(|| all.iter().map(side).collect())?
}

/// A tag at the beginning: its name in small letters, whether it closes, what
/// it holds, and its length.
fn tag(text: &str) -> Option<(String, bool, &str, usize)> {
    let rest = text.strip_prefix('<')?;
    let close = rest.starts_with('/');
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let length = rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
    let name = rest[..length].to_ascii_lowercase();
    if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut quote = None;
    for (at, c) in rest[length..].char_indices().take(NEAR) {
        match (quote, c) {
            (Some(q), _) if q == c => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '<') => return None,
            (None, '>') => {
                let end = 1 + usize::from(close) + length + at + 1;
                return Some((name, close, &rest[length..length + at], end));
            }
            // An address or a comparison and not a tag.
            _ if at == 0 && !c.is_whitespace() && c != '/' => return None,
            _ => {}
        }
    }
    None
}

/// The value of an attribute of a tag.
fn value<'a>(inside: &'a str, name: &str) -> Option<&'a str> {
    let low = inside.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = low[from..].find(name).map(|at| at + from) {
        from = at + name.len();
        let word = low[..at].ends_with(char::is_whitespace);
        let Some(rest) = inside[from..].trim_start().strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start();
        if word {
            return match rest.chars().next() {
                Some(q @ ('"' | '\'')) => rest[1..].split(q).next(),
                _ => rest.split(|c: char| c.is_whitespace() || c == '/').next(),
            };
        }
    }
    None
}

const LARGE: [&str; 21] = [
    "p",
    "div",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "table",
    "tr",
    "center",
    "details",
    "summary",
    "blockquote",
    "section",
    "hr",
    "dl",
    "dt",
];

fn entity(text: &str) -> Option<(char, usize)> {
    let end = text.bytes().take(12).position(|b| b == b';')?;
    let name = text.get(1..end)?;
    let c = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "hellip" => '…',
        "mdash" => '—',
        "ndash" => '–',
        "laquo" => '«',
        "raquo" => '»',
        "middot" => '·',
        "bull" => '•',
        "rarr" => '→',
        "larr" => '←',
        "times" => '×',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16),
                None => number.parse(),
            };
            char::from_u32(code.ok()?).filter(|c| !c.is_control())?
        }
    };
    Some((c, end + 1))
}

/// Whether a click can open it: a page of the web, a file or a heading. Other
/// links are only words.
fn leads(link: &str) -> bool {
    !link.is_empty()
        && link.split_once(':').is_none_or(|(kind, _)| {
            kind.eq_ignore_ascii_case("https")
                || kind.eq_ignore_ascii_case("http")
                || kind.contains(['/', '#', '?'])
        })
}

/// Where the text in brackets ends, seen from after the first one.
fn closed(text: &str, open: char, close: char) -> Option<usize> {
    let (mut deep, mut skip) = (0, false);
    for (at, c) in text.char_indices().take(NEAR) {
        if std::mem::take(&mut skip) {
            continue;
        }
        if c == '\\' {
            skip = true;
        } else if c == open {
            deep += 1;
        } else if c == close {
            if deep == 0 {
                return Some(at);
            }
            deep -= 1;
        }
    }
    None
}

/// Where the marks that began a part of a line come again.
fn end_of(text: &str, mark: &str) -> Option<usize> {
    let (mut at, sign) = (0, mark.chars().next()?);
    while let Some(c) = text[at..].chars().next().filter(|_| at < NEAR) {
        let rest = &text[at..];
        if c == '\\' {
            at += 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
        } else if c == '`' {
            let count = rest.len() - rest.trim_start_matches('`').len();
            let after = rest[count..].find(&rest[..count]);
            at += after.map_or(count, |after| 2 * count + after);
        } else if c == sign {
            let count = rest.len() - rest.trim_start_matches(sign).len();
            let before = text[..at].chars().next_back();
            let after = rest[count..].chars().next();
            let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
            let ends = before.is_some_and(|c| !c.is_whitespace()) && (sign != '_' || !word(after));
            // Two marks inside of one are a part of their own.
            if ends && (count == mark.len() || count >= 3) {
                return Some(at + count - mark.len());
            }
            at += count;
        } else {
            at += c.len_utf8();
        }
    }
    None
}

impl Page {
    /// Where a link to a heading of this file leads.
    pub fn head(&self, name: &str) -> Option<i32> {
        let name = name.to_lowercase();
        let head = self.heads.iter().find(|h| h.0 == name);
        head.map(|h| h.1)
    }

    fn blocks(&mut self, lines: &[&str], place: Place) {
        if self.around == DEEPEST {
            let plain = vec![(Style::default(), lines.join("\u{b}"))];
            return self.paragraph(&plain, &BODY, place, "");
        }
        self.around += 1;
        self.parts(lines, place);
        self.around -= 1;
    }

    fn parts(&mut self, lines: &[&str], place: Place) {
        let mut at = 0;
        while let Some(&line) = lines.get(at) {
            let rest = &lines[at..];
            if line.trim().is_empty() {
                at += 1;
            } else if let Some((mark, count, what)) = fence(line).filter(|_| depth(line) < 4) {
                let ends = |l: &&str| {
                    fence(l).is_some_and(|(m, n, rest)| m == mark && n >= count && rest.is_empty())
                };
                let end = rest[1..].iter().position(ends).unwrap_or(rest.len() - 1);
                let before = depth(line);
                let inner: Vec<_> = rest[1..=end].iter().map(|l| spare(l, before)).collect();
                self.code(what, &inner, place);
                at += end + 2;
            } else if depth(line) >= 4 {
                let part = |l: &&str| depth(l) >= 4 || l.trim().is_empty();
                let count = rest.iter().take_while(|l| part(l)).count();
                let mut inner: Vec<_> = rest[..count].iter().map(|l| spare(l, 4)).collect();
                while inner.last().is_some_and(|l| l.trim().is_empty()) {
                    inner.pop();
                }
                self.code("", &inner, place);
                at += count;
            } else if let Some((level, text)) = heading(line) {
                self.heading(level, text, place);
                at += 1;
            } else if rule(line) {
                self.rule(place);
                at += 1;
            } else if line.trim_start().starts_with('>') {
                let part = |l: &&&str| l.trim_start().starts_with('>') || goes_on(l);
                let part: Vec<_> = rest.iter().take_while(part).map(|l| bare(l)).collect();
                at += part.len();
                self.quote(&part, place);
            } else if point(line).is_some() {
                at += self.list(rest, place);
            } else if let Some(sides) = rest
                .get(1)
                .filter(|_| line.contains('|'))
                .and_then(|next| columns(next))
                .filter(|sides| sides.len() == cells(line).len())
            {
                let row = |l: &&&str| l.contains('|') && !l.trim().is_empty();
                let count = rest[2..].iter().take_while(row).count();
                if sides.len() > COLUMNS || sides.len() * (count + 1) > CELLS {
                    self.code("", &rest[..2 + count], place);
                } else {
                    self.table(&sides, line, &rest[2..2 + count], place);
                }
                at += 2 + count;
            } else if name_of(line).is_some() {
                at += 1;
            } else if line.trim_start().starts_with("<!--") {
                let end = rest.iter().position(|l| l.contains("-->"));
                at += end.map_or(rest.len(), |end| end + 1);
            } else if tag(line.trim_start()).is_some_and(|t| LARGE.contains(&t.0.as_str())) {
                let count = rest.iter().take_while(|l| !l.trim().is_empty()).count();
                self.html(&rest[..count].join("\n"), place);
                at += count;
            } else {
                let count = 1 + rest[1..].iter().take_while(|l| goes_on(l)).count();
                let text: Vec<_> = rest[..count].iter().map(|l| l.trim_start()).collect();
                let text = text.join("\n");
                at += count;
                // A line of marks under the words makes them a heading.
                let under = lines.get(at).map_or("", |l| l.trim());
                let marks = |mark| !under.is_empty() && under.trim_matches(mark).is_empty();
                match (marks('='), marks('-')) {
                    (false, false) => {
                        let runs = self.inline(&text);
                        self.paragraph(&runs, &BODY, place, "");
                        continue;
                    }
                    (first, _) => self.heading(if first { 1 } else { 2 }, &text, place),
                }
                at += 1;
            }
        }
    }

    fn heading(&mut self, level: usize, text: &str, place: Place) {
        let look = |size, line, before| Look {
            size,
            line,
            ink: BRIGHT,
            bold: true,
            before,
        };
        let look = match level {
            1 => look(39, 525, 330),
            2 => look(30, 435, 330),
            3 => look(25, 375, 285),
            _ => look(22, 345, 240),
        };
        let runs = self.inline(text);
        let name: String = runs.iter().map(|run| run.1.as_str()).collect();
        let good = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | ' ');
        let name = name.trim().to_lowercase().replace(|c| !good(c), "");
        let name = name.replace(' ', "-");
        let same = self.same.entry(name.clone()).or_default();
        *same += 1;
        let name = match *same {
            1 => name,
            n => format!("{name}-{}", n - 1),
        };
        self.heads.push((name, self.at));
        self.paragraph(&runs, &look, place, "");
    }

    fn quote(&mut self, lines: &[&str], place: Place) {
        if place.quoted {
            return self.blocks(lines, place);
        }
        self.space(GAP);
        self.begun = false;
        let quoted = true;
        self.blocks(lines, Place { quoted, ..place });
        self.begun = true;
    }

    /// One list, and how many lines it takes.
    fn list(&mut self, lines: &[&str], place: Place) -> usize {
        let (edge, ordered) = (
            depth(lines[0]),
            point(lines[0]).is_some_and(|p| p.1.is_some()),
        );
        // Where every point begins, and whether a line without text is between.
        let (mut starts, mut loose, mut at, mut inner) = (Vec::new(), false, 0, 0);
        while let Some(line) = lines.get(at) {
            let blank = at > 0 && lines[at - 1].trim().is_empty();
            if line.trim().is_empty() {
                at += 1;
                continue;
            }
            let near = depth(line);
            let next = point(line).filter(|_| near < inner.max(edge + 2) && near + 3 >= edge);
            if let Some((text, number)) = next.filter(|_| starts.is_empty() || near < inner) {
                if number.is_some() != ordered {
                    break;
                }
                loose |= blank && !starts.is_empty();
                starts.push((at, text));
                inner = text;
            } else if near < inner && (blank || !goes_on(line)) {
                break;
            }
            at += 1;
        }
        let mut end = at;
        while end > 0 && lines[end - 1].trim().is_empty() {
            end -= 1;
        }
        for (n, &(from, text)) in starts.iter().enumerate() {
            let to = starts.get(n + 1).map_or(end, |next| next.0);
            let bare = lines[from].trim_start();
            let mark = bare.find(char::is_whitespace).unwrap_or(bare.len());
            let first = without(&bare[mark..], text - depth(lines[from]) - mark);
            let mut inside = vec![first];
            inside.extend(lines[from + 1..to].iter().map(|l| spare(l, text)));
            let number = point(lines[from]).and_then(|p| p.1);
            let before = if n == 0 && place.deep == 0 || loose {
                GAP - 30
            } else {
                CLOSE
            };
            self.item(number, &inside, before, place);
        }
        end.max(1)
    }

    fn item(&mut self, number: Option<&str>, lines: &[&str], before: i32, place: Place) {
        let task = |mark: &str| {
            let rest = lines[0].trim_start().strip_prefix(mark)?;
            rest.starts_with([' ', '\t']).then_some(rest)
        };
        let done = task("[x]").or_else(|| task("[X]"));
        let open = task("[ ]");
        let mark = match (number, place.deep) {
            _ if done.is_some() => "\u{2611}".into(),
            _ if open.is_some() => "\u{2610}".into(),
            (Some(number), _) => format!("{number}."),
            (_, 0) => "•".into(),
            (_, 1) => "◦".into(),
            _ => "▪".into(),
        };
        // The text of the point up to the next block in it.
        let first = done.or(open).unwrap_or(lines[0]);
        let plain = fence(first).is_none() && heading(first).is_none() && point(first).is_none();
        let count = match plain {
            true => 1 + lines[1..].iter().take_while(|l| goes_on(l)).count(),
            false => 0,
        };
        let text: Vec<_> = once(first)
            .chain(lines.iter().skip(1).copied())
            .take(count)
            .map(str::trim_start)
            .collect();
        let runs = self.inline(&text.join("\n"));
        let left = place.left + if place.deep < DEEP { STEP } else { 0 };
        let look = Look { before, ..BODY };
        let inner = Place { left, ..place };
        self.paragraph(&runs, &look, inner, &mark);
        let deep = place.deep + 1;
        let rest: Vec<_> = match count {
            0 => once(first).chain(lines[1..].iter().copied()).collect(),
            n => lines[n..].to_vec(),
        };
        self.blocks(&rest, Place { deep, ..inner });
    }

    /// The properties of a cell that reaches so far, and its lines above, at the
    /// left, below and at the right. The field makes up those that are not told.
    fn cell(&mut self, to: i32, lines: [usize; 4]) {
        for (side, ink) in ['t', 'l', 'b', 'r'].into_iter().zip(lines) {
            let width = if ink == LINE && side == 'l' { 45 } else { 15 };
            let _ = write!(self.markup, r"\clbrdr{side}\brdrs\brdrw{width}\brdrcf{ink}");
        }
        let _ = write!(self.markup, r"\cellx{to}");
    }

    fn row(&mut self, left: i32) {
        self.rows = true;
        let _ = write!(self.markup, r"\trowd\trgaph{INNER}\trleft{left}");
        // The field has two signs before a row, and two after it.
        self.at += 2;
    }

    fn end_row(&mut self) {
        self.markup.push_str("\\row\n");
        self.at += 2;
    }

    fn end_cell(&mut self) {
        self.markup.push_str(r"\cell");
        self.at += 1;
    }

    /// Rows have no distance of their own, and two tables would be one.
    fn space(&mut self, height: i32) {
        if self.begun {
            let _ = writeln!(self.markup, r"\pard\plain\sl-{height}\slmult0\fs2\par");
            self.at += 1;
        }
        self.begun = true;
    }

    fn end(&self, place: Place) -> i32 {
        (self.width - SIDE).max(SIDE + place.left + 900)
    }

    /// `mark` is the one of a point.
    fn paragraph(&mut self, runs: &Runs, look: &Look, place: Place, mark: &str) {
        if runs.iter().all(|run| run.1.trim().is_empty()) && mark.is_empty() {
            return;
        }
        let before = if self.begun { look.before } else { 0 };
        self.begun = true;
        // In a cell the distance from its edge is there already.
        let mut left = SIDE + place.left;
        if place.quoted {
            self.row(SIDE);
            self.cell(self.end(place), [GROUND, LINE, GROUND, GROUND]);
            left -= SIDE - 45;
        }
        let out = &mut self.markup;
        out.push_str(r"\pard\plain");
        if place.quoted {
            out.push_str(r"\intbl");
        }
        if self.middle.is_some() {
            out.push_str(r"\qc");
        }
        if !mark.is_empty() {
            let _ = write!(out, r"\fi-{STEP}\tx{left}");
        }
        let _ = write!(
            out,
            r"\li{left}\ri{}\sb{before}\sl-{}\slmult0",
            if place.quoted { 0 } else { SIDE },
            look.line,
        );
        if !mark.is_empty() {
            let ink = if mark == "\u{2611}" { 3 } else { FAINT };
            let _ = write!(out, r"{{\up4\f0\fs{}\cf{ink} ", look.size);
            escape(out, mark);
            out.push_str(r"\tab}");
            self.at += mark.encode_utf16().count() as i32 + 1;
        }
        let ink = if place.quoted && look.ink == TEXT {
            FAINT
        } else {
            look.ink
        };
        self.runs(runs, look, ink);
        if place.quoted {
            self.end_cell();
            self.end_row();
        } else {
            self.markup.push_str("\\par\n");
            self.at += 1;
        }
    }

    fn runs(&mut self, runs: &Runs, look: &Look, ink: usize) {
        // A higher line has its letters lower.
        let up = 4 + (look.line - 330) / 60;
        for (style, text) in runs {
            let ink = match style {
                Style { link: Some(_), .. } => LINK,
                Style { code: true, .. } => NUMBER,
                Style { faint: true, .. } => FAINT,
                _ => ink,
            };
            let (font, size) = match style.code {
                true => (1, look.size - 1),
                false => (0, look.size),
            };
            let out = &mut self.markup;
            let _ = write!(out, r"{{\up{up}\f{font}\fs{size}\cf{ink}");
            for (on, word) in [
                (style.bold || look.bold, r"\b"),
                (style.italic, r"\i"),
                (style.gone, r"\strike"),
            ] {
                if on {
                    out.push_str(word);
                }
            }
            out.push(' ');
            for (n, part) in text.split('\u{b}').enumerate() {
                if n > 0 {
                    out.push_str(r"\line ");
                }
                escape(out, part);
            }
            out.push('}');
            let from = self.at;
            self.at += text.encode_utf16().count() as i32;
            if let Some(link) = &style.link {
                match self.links.last_mut() {
                    Some((range, last)) if range.end == from && last == link => range.end = self.at,
                    _ => self.links.push((from..self.at, link.clone())),
                }
            }
        }
    }

    fn code(&mut self, what: &str, lines: &[&str], place: Place) {
        let name = what.trim_start_matches('{').trim_start_matches('.');
        let good = |c: char| c.is_alphanumeric() || matches!(c, '+' | '#');
        let name = name.split(|c| !good(c)).next().unwrap_or_default();
        let name = name.to_lowercase();
        let language = Language::of(match name.as_str() {
            "rust" => "rs",
            "javascript" | "node" => "js",
            "typescript" => "ts",
            "python" => "py",
            "csharp" | "c#" => "cs",
            "c++" => "cpp",
            "powershell" | "pwsh" => "ps1",
            "shell" | "console" | "zsh" => "sh",
            "batch" | "dos" => "bat",
            "kotlin" => "kt",
            "golang" => "go",
            name => name,
        });
        self.space(GAP);
        self.row(SIDE + place.left);
        self.cell(self.end(place), [FRAME; 4]);
        let mut open = Open::default();
        for (n, line) in lines.iter().enumerate() {
            let (before, after) = (
                if n == 0 { 105 } else { 0 },
                if n + 1 == lines.len() { 120 } else { 0 },
            );
            let out = &mut self.markup;
            let _ = write!(
                out,
                r"\pard\plain\intbl\li45\sb{before}\sa{after}\sl-300\slmult0{{\up3\f1\fs20\cf{TEXT} "
            );
            let line = line.replace('\t', "    ");
            match language {
                Some(language) => {
                    for (kind, range) in language.pieces(&line, &mut open) {
                        out.push_str(super::ink(kind));
                        escape(out, &line[range]);
                    }
                }
                None => escape(out, &line),
            }
            out.push('}');
            self.at += line.encode_utf16().count() as i32;
            if n + 1 < lines.len() {
                self.markup.push_str("\\par\n");
                self.at += 1;
            }
        }
        if lines.is_empty() {
            self.markup.push_str(r"\pard\plain\intbl");
        }
        self.end_cell();
        self.end_row();
    }

    fn rule(&mut self, place: Place) {
        self.space(GAP);
        self.row(SIDE + place.left);
        self.cell(self.end(place), [GROUND, GROUND, LINE, GROUND]);
        self.markup.push_str(r"\pard\plain\intbl\sl-30\slmult0\fs2");
        self.end_cell();
        self.end_row();
    }

    fn table(&mut self, sides: &[&str], names: &str, rows: &[&str], place: Place) {
        let all: Vec<Vec<Runs>> = once(names)
            .chain(rows.iter().copied())
            .map(|line| {
                let mut cells = cells(line);
                cells.resize(sides.len(), "");
                cells.into_iter().map(|cell| self.inline(cell)).collect()
            })
            .collect();
        let long = |runs: &Runs, name: bool| {
            let text = runs.iter().flat_map(|run| run.1.chars());
            let wide: i32 = text.take(400).map(letter).sum();
            2 * INNER + if name { wide * 8 / 7 } else { wide }.max(150)
        };
        let wanted: Vec<_> = (0..sides.len())
            .map(|n| {
                let rows = all.iter().enumerate();
                rows.map(|(at, row)| long(&row[n], at == 0))
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        let left = SIDE + place.left;
        let widths = share(&wanted, self.end(place) - left);
        self.space(GAP);
        for (n, row) in all.iter().enumerate() {
            self.row(left);
            let mut to = left;
            for width in &widths {
                to += width;
                // Where two rows meet the field takes the line of the lower one.
                let above = if n == 0 { GROUND } else { LINE };
                self.cell(to, [above, GROUND, LINE, GROUND]);
            }
            for (runs, side) in row.iter().zip(sides) {
                let _ = write!(
                    self.markup,
                    r"\pard\plain\intbl{side}\li0\sb60\sa60\sl-300\slmult0"
                );
                let look = Look {
                    size: 20,
                    line: 300,
                    bold: n == 0,
                    ..BODY
                };
                let ink = if n == 0 { BRIGHT } else { TEXT };
                self.runs(runs, &look, ink);
                self.end_cell();
            }
            self.end_row();
        }
    }

    /// Of a page inside of the page only the words stay, and what they are.
    fn html(&mut self, text: &str, place: Place) {
        let (mut rest, mut from, mut now) = (text, 0, String::new());
        let mut mark = "";
        let tell = |page: &mut Self, part: &str, now: &str, mark: &str| {
            let part = part.split_whitespace().collect::<Vec<_>>().join(" ");
            if part.is_empty() {
                return;
            }
            let level = now.strip_prefix('h').and_then(|n| n.parse().ok());
            if let Some(level) = level {
                page.heading(level, &part, place);
                return;
            }
            let mut runs = page.inline(&part);
            for run in &mut runs {
                run.0.bold |= matches!(now, "summary" | "dt");
            }
            let left = place.left + if mark.is_empty() { 0 } else { STEP };
            page.paragraph(&runs, &BODY, Place { left, ..place }, mark);
        };
        while let Some(at) = rest[from..].find('<').map(|at| at + from) {
            if rest[at..].starts_with("<!--") {
                let end = rest[at..]
                    .find("-->")
                    .map_or(rest.len(), |end| at + end + 3);
                tell(self, &rest[..at], &now, mark);
                (rest, from) = (&rest[end..], 0);
                continue;
            }
            let Some((name, close, inside, length)) = tag(&rest[at..]) else {
                from = at + 1;
                continue;
            };
            if !LARGE.contains(&name.as_str()) {
                from = at + length;
                continue;
            }
            tell(self, &rest[..at], &now, mark);
            mark = "";
            (rest, from) = (&rest[at + length..], 0);
            let centred = name == "center"
                || value(inside, "align").is_some_and(|v| v.eq_ignore_ascii_case("center"));
            match name.as_str() {
                "hr" => self.rule(place),
                "li" if !close => mark = "•",
                _ => {}
            }
            if close && self.middle.as_ref() == Some(&name) {
                self.middle = None;
            } else if !close && centred && self.middle.is_none() {
                self.middle = Some(name.clone());
            }
            now = if close { String::new() } else { name };
        }
        tell(self, rest, &now, mark);
    }

    fn inline(&self, text: &str) -> Runs {
        let mut runs = Runs::new();
        self.spans(text.trim_end(), Style::default(), &mut runs, 0);
        runs.retain(|run| !run.1.is_empty());
        runs
    }

    fn spans(&self, text: &str, mut now: Style, out: &mut Runs, deep: usize) {
        let mut plain = String::new();
        let mut at = 0;
        fn flush(out: &mut Runs, now: &Style, plain: &mut String) {
            if !plain.is_empty() {
                out.push((now.clone(), std::mem::take(plain)));
            }
        }
        while let Some(c) = text[at..].chars().next() {
            let rest = &text[at..];
            let before = text[..at].chars().next_back();
            let word = before.is_some_and(char::is_alphanumeric);
            let count = rest.len() - rest.trim_start_matches(c).len();
            match c {
                '\\' if rest[1..].starts_with('\n') => {
                    plain.push('\u{b}');
                    at += 2;
                    continue;
                }
                '\\' if rest[1..].starts_with(|c: char| c.is_ascii_punctuation()) => {
                    plain.push(char::from(rest.as_bytes()[1]));
                    at += 2;
                    continue;
                }
                '\n' => {
                    let hard = plain.ends_with("  ");
                    plain.truncate(plain.trim_end_matches(' ').len());
                    plain.push(if hard { '\u{b}' } else { ' ' });
                    at += 1;
                    continue;
                }
                '`' => {
                    let mut from = count;
                    let end = loop {
                        let Some(next) = rest[from..].find('`').map(|n| n + from) else {
                            break None;
                        };
                        let run = rest[next..].len() - rest[next..].trim_start_matches('`').len();
                        if run == count {
                            break Some(next);
                        }
                        from = next + run;
                    };
                    if let Some(end) = end {
                        flush(out, &now, &mut plain);
                        let inner = rest[count..end].replace('\n', " ");
                        let inner = inner
                            .strip_prefix(' ')
                            .and_then(|i| i.strip_suffix(' '))
                            .filter(|i| !i.trim().is_empty())
                            .unwrap_or(&inner);
                        let style = Style {
                            code: true,
                            ..now.clone()
                        };
                        out.push((style, inner.to_owned()));
                        at += end + count;
                        continue;
                    }
                }
                '*' | '_' | '~' if deep < DEEP && (c != '_' || !word) => {
                    let strike = c == '~';
                    let size = if strike { 2 } else { count.min(3) };
                    let inner = rest.get(size..).unwrap_or_default();
                    let begins = count >= size && inner.starts_with(|c: char| !c.is_whitespace());
                    let end = begins.then(|| end_of(inner, &rest[..size])).flatten();
                    if let Some(end) = end {
                        flush(out, &now, &mut plain);
                        let style = Style {
                            bold: now.bold || !strike && size >= 2,
                            italic: now.italic || !strike && size != 2,
                            gone: now.gone || strike,
                            ..now.clone()
                        };
                        self.spans(&inner[..end], style, out, deep + 1);
                        at += end + 2 * size;
                        continue;
                    }
                    plain.push_str(&rest[..count]);
                    at += count;
                    continue;
                }
                '!' | '[' if deep < DEEP => {
                    if let Some((name, link, length)) = self.link(rest) {
                        flush(out, &now, &mut plain);
                        if c == '!' {
                            // The words that the picture has for those who do
                            // not see it.
                            let faint = now.link.is_none();
                            let style = Style {
                                faint,
                                ..now.clone()
                            };
                            out.push((style, name.to_owned()));
                        } else {
                            let link = Some(link).filter(|link| leads(link));
                            let style = Style {
                                link,
                                ..now.clone()
                            };
                            self.spans(name, style, out, deep + 1);
                        }
                        at += length;
                        continue;
                    }
                }
                '<' => {
                    if rest.starts_with("<!--") {
                        at += rest.find("-->").map_or(rest.len(), |end| end + 3);
                        continue;
                    }
                    let address = rest[1..].split('>').next().unwrap_or_default();
                    let web = address.starts_with("http://") || address.starts_with("https://");
                    if web && rest.len() > address.len() + 1 && !address.contains(' ') {
                        flush(out, &now, &mut plain);
                        let link = Some(address.to_owned());
                        out.push((
                            Style {
                                link,
                                ..now.clone()
                            },
                            address.to_owned(),
                        ));
                        at += address.len() + 2;
                        continue;
                    }
                    if let Some((name, close, inside, length)) = tag(rest) {
                        let mut next = now.clone();
                        match name.as_str() {
                            "br" => plain.push('\u{b}'),
                            "b" | "strong" => next.bold = !close,
                            "i" | "em" => next.italic = !close,
                            "s" | "del" | "strike" => next.gone = !close,
                            "code" | "kbd" | "samp" | "tt" => next.code = !close,
                            "a" if close => next.link = None,
                            "a" => {
                                next.link = value(inside, "href")
                                    .filter(|link| leads(link))
                                    .map(str::to_owned)
                            }
                            "img" => plain.push_str(value(inside, "alt").unwrap_or_default()),
                            "td" | "th" if close => plain.push_str("   "),
                            _ => {}
                        }
                        if next != now {
                            flush(out, &now, &mut plain);
                            now = next;
                        }
                        at += length;
                        continue;
                    }
                }
                '&' => {
                    if let Some((c, length)) = entity(rest) {
                        plain.push(c);
                        at += length;
                        continue;
                    }
                }
                'h' if !word && now.link.is_none() => {
                    let web = ["https://", "http://"]
                        .iter()
                        .find(|p| rest.starts_with(**p));
                    if let Some(web) = web {
                        let end = rest.find(|c: char| c.is_whitespace() || "<>\"`".contains(c));
                        let mut address = &rest[..end.unwrap_or(rest.len())];
                        // The end of the sentence is not a part of it.
                        loop {
                            let shorter =
                                address.trim_end_matches(['.', ',', ';', ':', '!', '?', '*']);
                            let shorter = match shorter.strip_suffix(')') {
                                Some(less) if !less.contains('(') => less,
                                _ => shorter,
                            };
                            if shorter == address {
                                break;
                            }
                            address = shorter;
                        }
                        if address.len() > web.len() {
                            flush(out, &now, &mut plain);
                            let link = Some(address.to_owned());
                            out.push((
                                Style {
                                    link,
                                    ..now.clone()
                                },
                                address.to_owned(),
                            ));
                            at += address.len();
                            continue;
                        }
                    }
                }
                _ => {}
            }
            plain.push(c);
            at += c.len_utf8();
        }
        flush(out, &now, &mut plain);
    }

    /// `[words](address "title")`, `[words][name]` or `[name]`, also with a mark
    /// before it: the words, the address and the length.
    fn link<'a>(&self, text: &'a str) -> Option<(&'a str, String, usize)> {
        let start = 1 + usize::from(text.starts_with('!'));
        let inner = text
            .get(start..)
            .filter(|_| text[start - 1..].starts_with('['))?;
        let end = closed(inner, '[', ']')?;
        let (words, after) = (&inner[..end], &inner[end + 1..]);
        let length = start + end + 1;
        if let Some(rest) = after.strip_prefix('(') {
            let close = closed(rest, '(', ')')?;
            let address = rest[..close].trim();
            let address = match address.strip_prefix('<') {
                Some(rest) => rest.split('>').next(),
                None => address.split_whitespace().next(),
            };
            let address = address.unwrap_or_default().to_owned();
            return Some((words, address, length + close + 2));
        }
        let named = |name: &str| {
            let name = name.to_lowercase();
            let found = self.names.iter().find(|n| n.0 == name);
            found.map(|n| n.1.clone())
        };
        if let Some(rest) = after.strip_prefix('[') {
            let close = closed(rest, '[', ']')?;
            let name = if close == 0 { words } else { &rest[..close] };
            return Some((words, named(name)?, length + close + 2));
        }
        Some((words, named(words)?, length))
    }
}

/// About the width of a letter in the size of a table, rather more than less.
fn letter(c: char) -> i32 {
    match c {
        ' ' | '\u{a0}' | 'i' | 'j' | 'l' | 'I' | 'і' | 'ї' | 'І' | 'Ї' => 66,
        '.' | ',' | ':' | ';' | '!' | '|' | '\'' | '’' => 66,
        'f' | 'r' | 't' | '(' | ')' | '[' | ']' | '/' | '-' | '"' | '1' => 90,
        'm' | 'w' | 'M' | 'W' | 'ж' | 'м' | 'ф' | 'ш' | 'щ' | 'ю' => 185,
        'Ж' | 'М' | 'Ф' | 'Ш' | 'Щ' | 'Ю' | '—' | '%' | '@' => 200,
        '\u{2e80}'.. => 220,
        c if c.is_uppercase() => 156,
        _ => 128,
    }
}

/// The widths of columns that want so much and have together at most `room`.
fn share(wanted: &[i32], room: i32) -> Vec<i32> {
    if wanted.iter().sum::<i32>() <= room {
        return wanted.to_vec();
    }
    // The narrow ones keep what they want, the others share the rest.
    let mut widths = vec![0; wanted.len()];
    let (mut rest, mut left): (i32, Vec<usize>) = (room, (0..wanted.len()).collect());
    loop {
        let part = rest / left.len().max(1) as i32;
        let (narrow, wide): (Vec<_>, Vec<_>) = left.iter().partition(|&&n| wanted[n] <= part);
        for n in &narrow {
            widths[*n] = wanted[*n];
            rest -= wanted[*n];
        }
        left = wide;
        if narrow.is_empty() || left.is_empty() {
            break;
        }
    }
    let sum: i64 = left
        .iter()
        .map(|&n| i64::from(wanted[n].min(3 * room)))
        .sum();
    // None gets so little that its words break.
    let least = rest / left.len().max(1) as i32 / 2;
    let free = i64::from(rest - least * left.len() as i32);
    for n in left {
        let own = i64::from(wanted[n].min(3 * room));
        widths[n] = least + (free * own / sum.max(1)) as i32;
    }
    widths
}

/// The line of code without the spaces that belong to its place.
fn spare(line: &str, count: usize) -> &str {
    if depth(line) >= count {
        without(line, count)
    } else {
        line.trim_start()
    }
}

/// The line of a quote without its mark.
fn bare(line: &str) -> &str {
    let rest = line.trim_start();
    let rest = rest.strip_prefix('>').unwrap_or(rest);
    rest.strip_prefix(' ').unwrap_or(rest)
}

/// Whether a line only goes on with the paragraph above it.
fn goes_on(line: &str) -> bool {
    let bare = line.trim_start();
    let list = point(line).is_some_and(|(_, number)| number.is_none_or(|n| n == "1"));
    let under = !bare.is_empty() && bare.trim_end().trim_matches('=').is_empty();
    !bare.is_empty()
        && !under
        && !bare.starts_with('>')
        && fence(line).is_none()
        && heading(line).is_none()
        && !rule(line)
        && !list
        && !tag(bare).is_some_and(|t| LARGE.contains(&t.0.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words of the page without its markup, with a line for each block.
    fn told(text: &str) -> String {
        let page = page(text, 9000);
        let mut out = String::new();
        let mut rest = page.markup.as_str();
        while let Some(c) = rest.chars().next() {
            rest = &rest[c.len_utf8()..];
            match c {
                '{' | '}' | '\n' => {}
                '\\' if rest.starts_with(['\\', '{', '}']) => {
                    out.push(char::from(rest.as_bytes()[0]));
                    rest = &rest[1..];
                }
                '\\' => {
                    let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '-');
                    let (word, after) = rest.split_at(end.unwrap_or(rest.len()));
                    rest = after.strip_prefix(' ').unwrap_or(after);
                    match word {
                        "par" | "row" | "line" => out.push('\n'),
                        "cell" => out.push('|'),
                        "tab" => out.push('\t'),
                        _ => {
                            let sign = word.strip_prefix('u').and_then(|n| n.parse::<i32>().ok());
                            out.extend(sign.and_then(|n| char::from_u32(n as u32)));
                        }
                    }
                }
                c => out.push(c),
            }
        }
        out
    }

    #[test]
    fn the_words_of_a_file_stay_and_its_marks_become_a_page() {
        for (text, page) in [
            ("# A *b*\n\nc\nd  \ne\\\nf", "A b\nc d\ne\nf\n"),
            (
                "- a\n- b\n  - c\n    more\n    - d\n\n1) e\n2) f",
                "•\ta\n•\tb\n◦\tc more\n▪\td\n1.\te\n2.\tf\n",
            ),
            ("- [x] a\n- [ ] b\n- [c](d)", "☑\ta\n☐\tb\n•\tc\n"),
            (
                "- a\n\n  b\n\n      code\n- # c",
                "•\ta\nb\n\ncode|\n•\t\nc\n",
            ),
            ("a\n===\nb\n---\nc", "a\nb\nc\n"),
            ("> a\n> b\n>\n> - c\nlazy\n\nd", "a b|\n•\tc lazy|\nd\n"),
            ("a\n\n***\n\nb", "a\n\n|\nb\n"),
            ("|a|b|\n|-|:-:|\n|`x\\|y`|\n\n|c|", "a|b|\nx\\|y||\n|c|\n"),
            ("a | b\nc", "a | b c\n"),
            (
                "```rust\nfn a() {}\n\n# b\n```\nc",
                "fn a() {}\n\n# b|\nc\n",
            ),
            ("```\nnot closed", "not closed|\n"),
            (
                "**a** __b__ ~~c~~ ***d*** 2*3*4 snake_case_name",
                "a b c d 234 snake_case_name\n",
            ),
            (
                "**not closed, * alone \\*x\\* a**",
                "not closed, * alone *x* a\n",
            ),
            (
                "[a](b \"c\") ![d](e) [f][g] [h] <http://i.j>\n\n[g]: k",
                "a d f [h] http://i.j\n",
            ),
            (
                "&lt;a&gt; &amp;&nope; &#1078; `&lt;`",
                "<a> &&nope; ж &lt;\n",
            ),
            (
                "<p align=\"center\">a<br>b</p>\n\n<!-- c -->\n<b>d</b> 1 < 2",
                "a\nb\nd 1 < 2\n",
            ),
            ("---\na: b\n---\n# c", "a: b|\nc\n"),
            ("---\n\na", "|\na\n"),
            ("{\\b} \\ \u{1f642}", "{\\b} \\ \n"),
        ] {
            assert_eq!(told(text), page, "{text}");
        }
        let text = "## Ж, a b\n# c\n## c\n[d](#c) http://e.f/(g). [h](mailto:i@j.k)";
        let page = page(text, 9000);
        let heads: Vec<_> = page.heads.iter().map(|h| h.0.as_str()).collect();
        assert_eq!(heads, ["ж-a-b", "c", "c-1"]);
        assert_eq!((page.head("C"), page.head("c-1")), (Some(7), Some(9)));
        assert_eq!(page.head("no"), None);
        let links: Vec<_> = page
            .links
            .iter()
            .map(|l| (l.0.clone(), l.1.as_str()))
            .collect();
        assert_eq!(links, [(11..12, "#c"), (13..27, "http://e.f/(g)")]);
    }

    #[test]
    fn no_file_stops_the_page() {
        let sample = include_str!("page.md");
        assert!(!page(sample, 9000).markup.is_empty());
        // Every beginning of a file, as when only a part of it is read.
        for (end, _) in sample.char_indices() {
            page(&sample[..end], 9000);
        }
        for part in [
            ">",
            "> ",
            "- ",
            "1. ",
            "* ",
            "#",
            "# a\n",
            "`",
            "```\n",
            "~~~",
            "[",
            "![",
            "[a](",
            "*a ",
            "**",
            "_",
            "~~",
            "<",
            "<a \"",
            "<p>",
            "<!--",
            "|",
            "|-",
            "|\n",
            "|a|\n|-|\n",
            "&",
            "&#",
            "\\",
            "\n",
            "  ",
            "\t",
            "[a]: b\n",
            "[a]",
            "---\n",
            "a\n===\n",
            "h",
            "http://",
            "\u{1f642}",
            "\u{b}",
            "- a\n  > b\n",
            "  - a\n",
        ] {
            let count = 10_000 / part.len();
            let begun = std::time::Instant::now();
            page(&part.repeat(count), 9000);
            page(&(part.repeat(count) + "Ж"), 3000);
            let took = begun.elapsed().as_millis();
            assert!(took < 4000, "{part:?} {took} ms");
        }
    }
}
