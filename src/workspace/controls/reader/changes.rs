//! Two texts as one: what was taken out, what came in, and some lines around.
//! The text is the one of `new_win::files::difference::Compared`, where the
//! number of equal lines that are left out can have words after it.
use super::{CHARRANGE, escape, page::Page};
use new_win::files::difference::{BEGIN, END};
use std::fmt::Write;

/// The numbers of the colours in the markup.
const TEXT: usize = 1;
const FAINT: usize = 2;
const GONE: usize = 3;
const NEW: usize = 4;
const GONE_GROUND: usize = 9;
const NEW_GROUND: usize = 10;
/// A letter of the field in twentieths of a point.
const LETTER: f64 = 115.5;
const SIDE: i32 = 240;

struct Row<'a> {
    sign: char,
    /// The number and the sign, equally long for all lines.
    before: String,
    body: &'a str,
}

fn left_out(body: &str) -> (usize, &str) {
    let end = body.find(|c: char| !c.is_ascii_digit());
    let (count, words) = body.split_at(end.unwrap_or(body.len()));
    (count.parse().unwrap_or(0), words.trim_start())
}

fn rows(text: &str) -> impl Iterator<Item = Row<'_>> {
    let parted = |line| {
        let mut letters = str::chars(line);
        (letters.next().unwrap_or(' '), letters.as_str())
    };
    // A line has the number that it has in its own text.
    let next = |at: &mut (usize, usize), sign, body| match sign {
        '-' => at.0 += 1,
        '+' => at.1 += 1,
        '~' => {
            let (count, _) = left_out(body);
            (at.0, at.1) = (at.0 + count, at.1 + count);
        }
        _ => (at.0, at.1) = (at.0 + 1, at.1 + 1),
    };
    let mut last = (0, 0);
    for line in text.split('\n') {
        let (sign, body) = parted(line);
        next(&mut last, sign, body);
    }
    let digits = last.0.max(last.1).to_string().len();
    let mut at = (0, 0);
    text.split('\n').map(move |line| {
        let (sign, body) = parted(line);
        next(&mut at, sign, body);
        let (number, shown, body) = match sign {
            '~' => (String::new(), '…', left_out(body).1),
            '-' => (at.0.to_string(), '−', body),
            '+' => (at.1.to_string(), '+', body),
            _ => (at.1.to_string(), ' ', body),
        };
        Row {
            sign,
            before: format!("{number:>digits$}  {shown} "),
            body,
        }
    })
}

/// The markup, and where every place that differs begins and ends.
pub(super) fn page(text: &str, contrast: bool) -> Page {
    let mut page = Page::default();
    let (mut at, mut changed) = (0, false);
    // Without colours the changed words have a line under them.
    let line = if contrast { r"\ul" } else { "" };
    for row in rows(text) {
        let out = &mut page.markup;
        if out.is_empty() {
            let own = (row.before.chars().count() as f64 * LETTER) as i32;
            let left = SIDE + own;
            let _ = write!(
                out,
                r"\pard\plain\b0\fi-{own}\li{left}\ri{SIDE}\sl-330\slmult0\f1\fs20"
            );
        }
        let (ink, ground) = match row.sign {
            '-' => (GONE, GONE_GROUND),
            '+' => (NEW, NEW_GROUND),
            '~' => (FAINT, 0),
            _ => (TEXT, 0),
        };
        let own = if ground == 0 { FAINT } else { ink };
        let _ = write!(out, r"{{\up4\fs21\cf{own} ");
        escape(out, &row.before);
        let _ = write!(out, r"\cf{ink} ");
        let mut length = row.before.encode_utf16().count();
        for (n, piece) in row.body.split([BEGIN, END]).enumerate() {
            length += piece.encode_utf16().count();
            if n % 2 == 0 {
                escape(out, piece);
            } else {
                let _ = write!(out, r"{{\highlight{ground}{line} ");
                escape(out, piece);
                out.push('}');
            }
        }
        out.push_str("}\\up4\\par\n");
        let end = at + length as i32;
        let differs = ground != 0;
        match page.places.last_mut().filter(|_| changed) {
            Some(place) if differs => place.1 = end,
            _ if differs => page.places.push((at, end)),
            _ => {}
        }
        changed = differs;
        at = end + 1;
    }
    page
}

/// A part of the field without the numbers and the signs.
pub(super) fn part(text: &str, range: CHARRANGE) -> String {
    let (from, to) = (range.cpMin.max(0) as usize, range.cpMax.max(0) as usize);
    let (mut out, mut at) = (String::new(), 0);
    for row in rows(text) {
        at += row.before.encode_utf16().count();
        let own = row.sign != '~';
        for letter in row.body.chars().filter(|c| ![BEGIN, END].contains(c)) {
            if own && (from..to).contains(&at) {
                out.push(letter);
            }
            at += letter.len_utf16();
        }
        if own && (from..to).contains(&at) {
            out.push_str("\r\n");
        }
        at += 1;
        if at >= to {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str =
        "~8 eight lines\n same\n-old \u{1}one\u{2}\n+new \u{1}{two}\u{2}\n+more\n end";

    #[test]
    fn every_line_has_the_number_of_its_own_text() {
        let before: Vec<_> = rows(TEXT).map(|row| row.before).collect();
        assert_eq!(
            before,
            ["    … ", " 9    ", "10  − ", "10  + ", "11  + ", "12    "]
        );
        let page = page(TEXT, false);
        // The numbers are characters of the field too.
        let own = "    … eight lines\n 9    same\n".chars().count() as i32;
        let place = "10  − old one\n10  + new {two}\n11  + more".chars().count() as i32;
        assert_eq!(page.places, [(own, own + place)]);
        assert!(page.markup.contains(r"\cf4 new {\highlight10 \{two\}}}"));
        assert!(page.markup.contains(r"\cf3 old {\highlight9 one}}"));
        assert!(
            super::page(TEXT, true)
                .markup
                .contains(r"\highlight9\ul one")
        );
    }

    #[test]
    fn a_copied_part_is_only_the_text() {
        let whole = |from, to| {
            let mut range = CHARRANGE::default();
            (range.cpMin, range.cpMax) = (from, to);
            part(TEXT, range)
        };
        assert_eq!(
            whole(0, 999),
            "same\r\nold one\r\nnew {two}\r\nmore\r\nend\r\n"
        );
        // From the middle of a line into the number of the next one.
        let old = "    … eight lines\n 9    same\n10  − ".chars().count() as i32;
        assert_eq!(whole(old + 4, old + 10), "one\r\n");
    }
}
