//! The words of documents without the programs that made them. A document is an
//! archive of markup, and all of it is foreign data: nothing is loaded, run or
//! followed, and what does not fit is left out.
use std::fmt::Write as _;

/// The most empty cells that are kept one after another.
const COLUMNS: usize = 64;

/// Of a document, the most parts that are looked at.
pub const PARTS: usize = 5000;

type Part = (String, String);

/// Those parts of a document that its beginning is made of. None for any other
/// kind of file. The ending is in small letters.
pub fn parts(ending: &str) -> Option<fn(&str) -> bool> {
    Some(match ending {
        "docx" | "docm" | "dotx" => |name| name == "word/document.xml",
        "xlsx" | "xlsm" => |name| {
            name.starts_with("xl/worksheets/sheet")
                || ["xl/sharedStrings.xml", "xl/styles.xml", "xl/workbook.xml"].contains(&name)
        },
        "pptx" | "pptm" | "ppsx" => |name| name.starts_with("ppt/slides/slide"),
        "odt" | "ods" | "odp" => |name| name == "content.xml",
        "epub" => |name| {
            let ending = name.rsplit('.').next().unwrap_or_default();
            ["xhtml", "html", "htm", "opf"].contains(&ending)
        },
        _ => return None,
    })
}

/// A sheet with columns, not a text with paragraphs.
pub fn is_table(ending: &str) -> bool {
    ["xlsx", "xlsm", "ods"].contains(&ending)
}

/// What a person would read first in these parts, no longer than `limit` bytes,
/// and whether there is more.
pub fn read(ending: &str, mut parts: Vec<Part>, limit: usize) -> (String, bool) {
    let mut out = String::new();
    if ending.starts_with("xls") {
        workbook(parts, limit, &mut out);
    } else {
        match ending {
            "epub" => parts = chapters(parts),
            _ => parts.sort_by_key(|part| number(&part.0)),
        }
        for (_, markup) in &parts {
            if out.len() > limit {
                break;
            }
            out.push_str(words(markup).trim_end());
            out.push_str("\n\n");
        }
    }
    let kept = out.trim_end().len();
    let start = out.len() - out.trim_start_matches('\n').len();
    let end = out.floor_char_boundary(kept.min(start + limit));
    (out[start.min(end)..end].to_owned(), kept > end)
}

/// Nine comes before ten in "slide10.xml".
fn number(name: &str) -> u32 {
    let digits = name.trim_matches(|c: char| !c.is_ascii_digit());
    digits.parse().unwrap_or(u32::MAX)
}

/// The value of an attribute as it is written.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = tag;
    loop {
        let at = rest.find(name)?;
        let before = rest[..at].ends_with([' ', '\n', '\r', '\t']);
        rest = &rest[at + name.len()..];
        if let Some(value) = rest.strip_prefix('=').filter(|_| before) {
            let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            return value[1..].split_once(quote).map(|(value, _)| value);
        }
    }
}

/// The name of a tag without its attributes.
fn name(tag: &str) -> &str {
    let end = tag.find([' ', '/', '\n', '\r', '\t']);
    &tag[..end.unwrap_or(tag.len())]
}

/// Adds words from between two tags. The line ends of the markup mean nothing.
fn push(out: &mut String, text: &str) {
    for (n, line) in text.split(['\n', '\r']).enumerate() {
        let mut rest = line;
        if n > 0 {
            rest = line.trim_start();
            if !out.is_empty() && !out.ends_with([' ', '\n', '\t']) {
                out.push(' ');
            }
        }
        while let Some((plain, sign)) = rest.split_once('&') {
            out.push_str(plain);
            // No name is longer. Without a limit every "&" would be looked
            // after to the end of the text.
            let end = sign.bytes().take(10).position(|b| b == b';');
            let known = end.and_then(|end| Some((letter(&sign[..end])?, end + 1)));
            let (letter, skip) = known.unwrap_or(('&', 0));
            out.push(letter);
            rest = &sign[skip..];
        }
        out.push_str(rest);
    }
}

fn letter(name: &str) -> Option<char> {
    let code = name.strip_prefix('#');
    let code = code.map(|code| match code.strip_prefix(['x', 'X']) {
        Some(code) => u32::from_str_radix(code, 16),
        None => code.parse(),
    });
    match (name, code) {
        (_, Some(code)) => char::from_u32(code.ok()?).filter(|c| !c.is_control()),
        ("lt", _) => Some('<'),
        ("gt", _) => Some('>'),
        ("amp", _) => Some('&'),
        ("quot", _) => Some('"'),
        ("apos", _) => Some('\''),
        ("nbsp", _) => Some('\u{a0}'),
        ("mdash", _) => Some('\u{2014}'),
        ("ndash", _) => Some('\u{2013}'),
        ("hellip", _) => Some('\u{2026}'),
        ("laquo", _) => Some('\u{ab}'),
        ("raquo", _) => Some('\u{bb}'),
        _ => None,
    }
}

/// The next line begins here. One empty line can stay between two others.
fn end_line(out: &mut String) {
    out.truncate(out.trim_end_matches([' ', '\t']).len());
    if !out.is_empty() && !out.ends_with("\n\n") {
        out.push('\n');
    }
}

fn new_line(out: &mut String) {
    let kept = out.trim_end_matches([' ', '\t']).len();
    if out[..kept].ends_with('\n') {
        // The empty cells of the last row are no part of this line.
        out.truncate(kept);
    } else {
        end_line(out);
    }
}

/// The words between the tags of a document, every paragraph and every row of a
/// table on its own line.
pub fn words(markup: &str) -> String {
    // The files of Office have numbers between tags that nobody sees.
    let office = ["schemas.openxmlformats.org", "purl.oclc.org/ooxml"]
        .iter()
        .any(|kind| markup.find(kind).is_some_and(|at| at < 4096));
    between(markup, office)
}

fn between(markup: &str, office: bool) -> String {
    /// Its words are not a part of the text.
    const SILENT: [&str; 13] = [
        "w:instrText",
        "w:delText",
        "mc:Fallback",
        "rPh",
        "office:automatic-styles",
        "office:font-face-decls",
        "office:scripts",
        "office:annotation",
        "text:tracked-changes",
        "head",
        "style",
        "script",
        "svg",
    ];
    let mut out = String::with_capacity(markup.len() / 4);
    // Where the words of a cell begin. All of them stay in one line.
    let mut cell = None;
    let mut first = true;
    let mut heard = !office;
    let mut rest = markup;
    while let Some((text, tail)) = rest.split_once('<') {
        if heard {
            push(&mut out, text);
        }
        if let Some(note) = tail.strip_prefix("!--") {
            rest = note.split_once("-->").map_or("", |(_, after)| after);
            continue;
        }
        if let Some(data) = tail.strip_prefix("![CDATA[") {
            let (data, after) = data.split_once("]]>").unwrap_or((data, ""));
            if heard {
                out.push_str(data);
            }
            rest = after;
            continue;
        }
        let Some((tag, after)) = tail.split_once('>') else {
            return out;
        };
        rest = after;
        let (closing, tag) = match tag.strip_prefix('/') {
            Some(tag) => (true, tag),
            None => (false, tag),
        };
        let (name, empty) = (name(tag), tag.ends_with('/'));
        if office {
            heard = !closing && !empty && name.rsplit(':').next() == Some("t");
        }
        if !closing && !empty && SILENT.contains(&name) {
            let end = format!("</{name}>");
            rest = rest.split_once(&end).map_or("", |(_, after)| after);
            continue;
        }
        match name {
            "w:p" | "a:p" | "si" | "text:p" | "text:h" | "p" | "li" | "h1" | "h2" | "h3" | "h4"
            | "h5" | "h6" | "w:br" | "a:br" | "br" | "text:line-break" => match cell {
                Some(start) if out.len() > start && !out.ends_with(' ') => out.push(' '),
                Some(_) => {}
                None if closing || empty => end_line(&mut out),
                None => new_line(&mut out),
            },
            "div" | "section" | "blockquote" | "draw:page" if cell.is_none() => new_line(&mut out),
            "w:tr" | "a:tr" | "tr" | "table:table-row" => {
                new_line(&mut out);
                (cell, first) = (None, true);
            }
            "w:tc" | "a:tc" | "td" | "th" | "table:table-cell" | "table:covered-table-cell" => {
                if closing {
                    out.truncate(out.trim_end_matches(' ').len());
                    cell = None;
                    continue;
                }
                // Empty cells one after another are written as one.
                let same = attribute(tag, "table:number-columns-repeated").filter(|_| empty);
                let same = same.and_then(|n| n.parse().ok()).unwrap_or(1);
                let tabs = same.clamp(1, COLUMNS) - usize::from(first);
                out.extend(std::iter::repeat_n('\t', tabs));
                (cell, first) = ((!empty).then_some(out.len()), false);
            }
            // With attributes it only says where the stops are.
            "w:tab" if tag.trim_end_matches(['/', ' ']) == name => out.push('\t'),
            "text:tab" => out.push('\t'),
            "text:s" => out.push(' '),
            _ => {}
        }
    }
    if heard {
        push(&mut out, rest);
    }
    out
}

/// The chapters of a book in the order they are read.
fn chapters(mut parts: Vec<Part>) -> Vec<Part> {
    let Some(at) = parts.iter().position(|part| part.0.ends_with(".opf")) else {
        return parts;
    };
    let (_, book) = parts.remove(at);
    parts.retain(|part| !part.0.ends_with(".opf"));
    let tags = |wanted| {
        let tags = book.split('<').filter_map(|part| part.split_once('>'));
        tags.map(|(tag, _)| tag)
            .filter(move |tag| name(tag).rsplit(':').next() == Some(wanted))
    };
    let files: std::collections::HashMap<_, _> = tags("item")
        .filter_map(|tag| Some((attribute(tag, "id")?, attribute(tag, "href")?)))
        .collect();
    let mut sorted = Vec::new();
    for tag in tags("itemref").take(PARTS) {
        let file = attribute(tag, "idref").and_then(|id| files.get(id));
        let Some(file) = file.map(|file| file.trim_start_matches(['.', '/'])) else {
            continue;
        };
        if let Some(at) = parts.iter().position(|part| part.0.ends_with(file)) {
            sorted.push(parts.remove(at));
        }
    }
    // A name can be written in another way than in the archive.
    if sorted.is_empty() { parts } else { sorted }
}

/// How the number of a cell is meant.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    Plain,
    Percent,
    Day,
    Time,
    Both,
}

impl Shape {
    fn of(id: u32, code: Option<&str>) -> Self {
        match (id, code) {
            (9 | 10, _) => Self::Percent,
            (14..=17 | 27..=31 | 36 | 50..=54 | 57 | 58, _) => Self::Day,
            (18..=21 | 32..=35 | 45..=47 | 55 | 56, _) => Self::Time,
            (22, _) => Self::Both,
            (_, Some(code)) => Self::written(code),
            _ => Self::Plain,
        }
    }

    /// From a code like `[$-422]d mmmm yyyy" р."`.
    fn written(code: &str) -> Self {
        let mut signs = String::new();
        let mut letters = code.split(';').next().unwrap_or_default().chars();
        while let Some(c) = letters.next() {
            match c {
                '"' => drop(letters.by_ref().find(|&c| c == '"')),
                '[' => drop(letters.by_ref().find(|&c| c == ']')),
                '\\' | '_' | '*' => drop(letters.next()),
                _ => signs.extend(c.to_lowercase()),
            }
        }
        let time = signs.contains(['h', 's']);
        let day = signs.contains(['d', 'y']) || signs.contains('m') && !time;
        match (day, time) {
            (true, true) => Self::Both,
            (true, false) => Self::Day,
            (false, true) => Self::Time,
            _ if signs.contains('%') => Self::Percent,
            _ => Self::Plain,
        }
    }

    fn write(self, value: &str, from_1904: bool) -> String {
        let Ok(number) = value.parse::<f64>() else {
            return value.to_owned();
        };
        // Office shows 15 digits and keeps 17.
        let round = |n: f64| format!("{n:.14e}").parse::<f64>().unwrap_or(n);
        if self == Self::Percent {
            return format!("{}%", round(number * 100.0));
        }
        let days = number + if from_1904 { 1462.0 } else { 0.0 };
        if self == Self::Plain || !(0.0..2_958_466.0).contains(&days) {
            return round(number).to_string();
        }
        let minutes = (days * 1440.0).round() as i64;
        let (whole, minutes) = (minutes / 1440, minutes % 1440);
        let mut out = String::new();
        if self != Self::Time {
            // Day 60 is the 29th of February 1900, which never was.
            let (year, month, day) = date(whole - 25_569 + i64::from(whole < 60));
            let _ = write!(out, "{year}-{month:02}-{day:02}");
        }
        if self == Self::Both {
            out.push(' ');
        }
        if self != Self::Day {
            let _ = write!(out, "{:02}:{:02}", minutes / 60, minutes % 60);
        }
        out
    }
}

/// The date of a day counted from 1970.
fn date(days: i64) -> (i64, i64, i64) {
    // Years that begin in March have the odd day at their end.
    let days = days + 719_468;
    let (era, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    (era * 400 + year + i64::from(month <= 2), month, day)
}

/// The shape of every style that a cell can have.
fn shapes(styles: &str) -> Vec<Shape> {
    let tags = |part: &'static str, wanted: &'static str| {
        let begin = styles.split_once(&format!("<{part}")).map_or("", |p| p.1);
        let all = begin.split(&format!("</{part}>")).next();
        let tags = all.unwrap_or_default().split('<').skip(1);
        tags.filter(move |tag| name(tag.split('>').next().unwrap_or_default()) == wanted)
    };
    let id = |tag| attribute(tag, "numFmtId").and_then(|id| id.parse::<u32>().ok());
    let codes: std::collections::HashMap<_, _> = tags("numFmts", "numFmt")
        .filter_map(|tag| {
            let mut code = String::new();
            push(&mut code, attribute(tag, "formatCode")?);
            Some((id(tag)?, code))
        })
        .collect();
    let shape = |tag| {
        let id = id(tag).unwrap_or(0);
        Shape::of(id, codes.get(&id).map(String::as_str))
    };
    tags("cellXfs", "xf").map(shape).collect()
}

/// The number of a column in a name like "AB12", from zero.
fn column(cell: &str) -> usize {
    let letters = cell.bytes().take_while(u8::is_ascii_uppercase).take(3);
    let number = letters.fold(0, |n, letter| n * 26 + usize::from(letter - b'A') + 1);
    number.saturating_sub(1)
}

fn workbook(parts: Vec<Part>, limit: usize, out: &mut String) {
    let find = |wanted: &str| {
        let part = parts.iter().find(|part| part.0 == wanted);
        part.map_or("", |part| &part.1)
    };
    let strings: Vec<_> = find("xl/sharedStrings.xml")
        .split("<si")
        .skip(1)
        .map(|part| between(part, true).trim_end().replace('\n', " "))
        .collect();
    let shapes = shapes(find("xl/styles.xml"));
    let old = find("xl/workbook.xml");
    let old = ["date1904=\"1\"", "date1904=\"true\""]
        .iter()
        .any(|told| old.contains(told));
    let mut sheets: Vec<_> = parts
        .iter()
        .filter(|part| part.0.starts_with("xl/worksheets/"))
        .collect();
    sheets.sort_by_key(|part| number(&part.0));
    for (_, sheet) in sheets {
        let (mut kind, mut shape, mut at, mut next) = ("", Shape::Plain, 0, 0);
        for part in sheet.split('<').skip(1) {
            let Some((tag, text)) = part.split_once('>') else {
                continue;
            };
            match name(tag) {
                "row" => {
                    new_line(out);
                    (at, next) = (0, 0);
                }
                "c" => {
                    kind = attribute(tag, "t").unwrap_or_default();
                    let style = attribute(tag, "s").and_then(|s| s.parse::<usize>().ok());
                    let style = style.and_then(|style| shapes.get(style));
                    shape = style.copied().unwrap_or(Shape::Plain);
                    // Without a place it is the next one.
                    let to = attribute(tag, "r").map_or(next, column).max(at);
                    out.extend(std::iter::repeat_n('\t', (to - at).min(COLUMNS)));
                    (at, next) = (to, to.saturating_add(1));
                }
                "v" if kind == "s" => {
                    let text = text.trim().parse().ok().and_then(|n: usize| strings.get(n));
                    out.push_str(text.map_or("", String::as_str));
                }
                "v" if kind == "b" => out.push_str(if text == "1" { "TRUE" } else { "FALSE" }),
                "v" if kind.is_empty() || kind == "n" => out.push_str(&shape.write(text, old)),
                "v" | "t" => push(out, text),
                _ => {}
            }
            // Also in the middle of a row: all its cells can name one long text.
            if out.len() > limit && !out.ends_with(['\t', '\n']) {
                return;
            }
        }
        end_line(out);
        end_line(out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_all(ending: &str, parts: &[(&str, &str)]) -> String {
        let own = |part: &(&str, &str)| (part.0.to_owned(), part.1.to_owned());
        read(ending, parts.iter().map(own).collect(), 1000).0
    }

    #[test]
    fn a_text_has_its_paragraphs_and_tables_and_nothing_hidden() {
        let xml = r#"<?xml version="1.0"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
<w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="720"/></w:tabs></w:pPr><w:r><w:t>Дого</w:t></w:r><w:r><w:t xml:space="preserve">вір &#8470;&#x20;1 </w:t><w:tab/><w:t>&amp; акт</w:t></w:r></w:p>
<w:p/><w:p/><w:p/>
<w:p><wp:posOffset>123</wp:posOffset><w:instrText>PAGE</w:instrText><w:delText>old</w:delText><w:t>a</w:t><w:br/><w:t>b</w:t></w:p>
<w:tbl><w:tr><w:tc><w:p><w:t>1</w:t></w:p><w:p><w:t>2</w:t></w:p></w:tc><w:tc><w:p/></w:tc><w:tc><w:p><w:t>3</w:t></w:p></w:tc></w:tr></w:tbl><w:p><w:t>end</w:t></w:p></w:body></w:document>"#;
        let text = read_all("docx", &[("word/document.xml", xml)]);
        assert_eq!(text, "Договір № 1 \t& акт\n\na\nb\n1 2\t\t3\nend");
        let slide =
            |text| format!("<x a='schemas.openxmlformats.org'><a:p><a:t>{text}</a:t></a:p>");
        let (ten, nine) = (slide("ten"), slide("nine"));
        let slides = [
            ("ppt/slides/slide10.xml", &*ten),
            ("ppt/slides/slide9.xml", &nine),
        ];
        assert_eq!(read_all("pptx", &slides), "nine\n\nten");
        let odf = r#"<office:automatic-styles><number:text>.</number:text></office:automatic-styles><text:h>Звіт</text:h><table:table-row><table:table-cell><text:p>a</text:p></table:table-cell><table:table-cell table:number-columns-repeated="2"/><table:table-cell><text:p>b<text:s/>c</text:p></table:table-cell></table:table-row>"#;
        assert_eq!(read_all("ods", &[("content.xml", odf)]), "Звіт\na\t\t\tb c");
    }

    #[test]
    fn empty_cells_do_not_move_the_next_row() {
        let page =
            "<p>a</p><table><tr><td></td><td></td></tr><tr><td>b</td><td>c</td></tr></table>";
        assert_eq!(read_all("epub", &[("a.xhtml", page)]), "a\nb\tc");
        let sheet = r#"<row r="1"><c r="A1"><v>1</v></c></row><row r="2"><c r="B2" s="1"/><c r="C2" s="1"/></row><row r="3"><c r="A3"><v>5</v></c></row>"#;
        let parts = [("xl/worksheets/sheet1.xml", sheet)];
        assert_eq!(read_all("xlsx", &parts), "1\n5");
    }

    #[test]
    fn a_long_text_in_every_cell_of_a_row_is_not_read_to_the_end() {
        let strings = format!("<sst><si><t>{}</t></si></sst>", "я".repeat(5_000));
        let sheet = format!("<row>{}</row>", r#"<c t="s"><v>0</v></c>"#.repeat(9_000));
        let part = |name: &str, text| (name.to_owned(), text);
        let parts = vec![
            part("xl/sharedStrings.xml", strings),
            part("xl/worksheets/sheet1.xml", sheet),
        ];
        let mut out = String::new();
        workbook(parts, 25_000, &mut out);
        // Three texts and what stands between them.
        assert_eq!(out.len(), 3 * 10_000 + 2);
    }

    #[test]
    fn a_book_is_read_in_its_own_order() {
        let book = r#"<opf:manifest><opf:item id="b" href="text/2.xhtml"/><opf:item href="text/1.xhtml" id="a"/></opf:manifest><spine><itemref idref="b"/><itemref idref="a"/></spine>"#;
        let parts = [
            ("OEBPS/text/1.xhtml", "<p>one</p><!-- <p>no</p> -->"),
            ("OEBPS/content.opf", book),
            (
                "OEBPS/text/2.xhtml",
                "<html><head><title>T</title></head>\n<body><h1>Two</h1>\n<p>of\n  <b>many</b>&nbsp;R&D</p></body></html>",
            ),
        ];
        assert_eq!(read_all("epub", &parts), "Two\nof many\u{a0}R&D\n\none");
        assert_eq!(read_all("epub", &parts[..1]), "one");
    }

    #[test]
    fn a_sheet_has_its_columns_dates_and_numbers() {
        let strings =
            "<sst><si><t>Назва</t></si><si/><si><r><t>Ці</t></r><r><t>на</t></r></si></sst>";
        let styles = r#"<numFmts count="1"><numFmt numFmtId="164" formatCode="[$-422]d mmmm yyyy&quot; р.&quot;"/></numFmts><cellStyleXfs><xf numFmtId="14"/></cellStyleXfs><cellXfs count="4"><xf numFmtId="0"/><xf numFmtId="164"><alignment/></xf><xf numFmtId="22"/><xf numFmtId="10"/></cellXfs>"#;
        let sheet = r#"<sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1" t="s"><v>2</v></c></row><row r="2"><c r="B2" s="1"><v>46382</v></c><c r="C2" s="2"><v>46382.5</v></c><c r="D2" s="3"><v>0.15</v></c><c r="E2"><f>1+1</f><v>0.30000000000000004</v></c><c r="F2" t="b"><v>1</v></c><c r="G2" t="inlineStr"><is><t>x</t></is></c><c r="H2" t="s"><v>99</v></c></row></sheetData>"#;
        let parts = [
            ("xl/worksheets/sheet1.xml", sheet),
            ("xl/sharedStrings.xml", strings),
            ("xl/styles.xml", styles),
        ];
        assert_eq!(
            read_all("xlsx", &parts),
            "Назва\t\tЦіна\n\t2026-12-26\t2026-12-26 12:00\t15%\t0.3\tTRUE\tx"
        );
        // No values stand together, however wide the sheet is.
        let row: Vec<_> = (0..100).map(|n| n.to_string()).collect();
        let cells = |place: bool| {
            let cell = |(n, v): (usize, &String)| match (place, n) {
                (true, 0..26) => format!(r#"<c r="{}1"><v>{v}</v></c>"#, (b'A' + n as u8) as char),
                _ => format!("<c><v>{v}</v></c>"),
            };
            let cells: String = row.iter().enumerate().map(cell).collect();
            format!(r#"<row>{cells}<c r="XFD1"><v>end</v></c></row>"#)
        };
        for place in [true, false] {
            let text = read_all("xlsx", &[("xl/worksheets/sheet1.xml", &cells(place))]);
            assert_eq!(
                text,
                format!("{}{}end", row.join("\t"), "\t".repeat(COLUMNS))
            );
        }
        for (code, shape) in [
            ("#,##0.00\\ \"грн\"", Shape::Plain),
            ("General", Shape::Plain),
            ("0.0%", Shape::Percent),
            ("mm:ss", Shape::Time),
            ("dd.mm.yyyy hh:mm", Shape::Both),
            ("[Red]0;[Blue]d", Shape::Plain),
        ] {
            assert_eq!(Shape::of(170, Some(code)), shape, "{code}");
        }
        // Around the day that never was, and in the calendar of old Macs.
        assert_eq!(Shape::Day.write("1", false), "1900-01-01");
        assert_eq!(Shape::Day.write("61", false), "1900-03-01");
        assert_eq!(Shape::Day.write("0", true), "1904-01-01");
        assert_eq!(Shape::Day.write("-1", false), "-1");
        assert_eq!(Shape::Percent.write("-0.07", false), "-7%");
    }

    #[test]
    fn only_the_beginning_is_kept_and_broken_markup_ends_quietly() {
        let long = format!("<p>{}</p>", "ї".repeat(600));
        let (text, more) = read("epub", vec![("a.xhtml".into(), long)], 1001);
        assert!(more && text.len() == 1000);
        for text in [
            "<",
            "<p",
            "&",
            "a&#xffffffff;<![CDATA[b",
            "<!--",
            "<style>",
            "</",
            "< >",
        ] {
            words(text);
            between(text, true);
            read_all(
                "xlsx",
                &[("xl/worksheets/sheet1.xml", text), ("xl/styles.xml", text)],
            );
        }
        assert_eq!(words("a &lt; b<![CDATA[ <c>]]>"), "a < b <c>");
    }
}
