//! Words inside one file: text of any kind, and the usual kinds of documents.
use super::*;
use crate::{
    files::{Text, contents::Phrase, document},
    native::archive::{Fault, Reader},
};

fn ending(path: &Path) -> String {
    let ending = path.extension().unwrap_or_default();
    ending.to_string_lossy().to_ascii_lowercase()
}

/// A kind of document whose words can be read.
pub fn is_document(path: &Path) -> bool {
    document::parts(&ending(path)).is_some()
}

/// Its words stand in columns.
pub fn is_table(path: &Path) -> bool {
    document::is_table(&ending(path))
}

fn is_sheet(name: &str) -> bool {
    name.starts_with("xl/worksheets/sheet")
}

/// Those parts of a document that hold its words. A document is an archive.
fn parts(path: &Path) -> Option<fn(&str) -> bool> {
    Some(match ending(path).as_str() {
        "docx" | "docm" | "dotx" => |name| {
            let name = name.strip_prefix("word/").unwrap_or_default();
            ["document", "footnotes", "endnotes", "header", "footer"]
                .iter()
                .any(|part| name.starts_with(part))
        },
        "xlsx" | "xlsm" => |name| name == "xl/sharedStrings.xml" || is_sheet(name),
        "pptx" | "pptm" | "ppsx" => |name| name.starts_with("ppt/slides/slide"),
        "odt" | "ods" | "odp" => |name| name == "content.xml",
        "epub" => |name| {
            [".xhtml", ".html", ".htm"]
                .iter()
                .any(|e| name.ends_with(e))
        },
        _ => return None,
    })
}

/// A file to be read from its beginning. A link, and a file that is only in the
/// cloud, are refused.
pub(super) fn open(path: &Path) -> io::Result<File> {
    let file = File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_SEQUENTIAL_SCAN.0)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_attributes() & SKIP != 0 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok(file)
}

fn bad(_: Fault) -> io::Error {
    io::ErrorKind::InvalidData.into()
}

/// The current part, no more of it than `most`, and whether it goes on.
fn part(from: &mut Reader, most: usize, go: impl Fn() -> bool) -> io::Result<(String, bool)> {
    let mut buffer = vec![0; 64 << 10];
    let mut markup = Vec::new();
    let more = loop {
        if !go() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let n = from.read(&mut buffer).map_err(bad)?;
        markup.extend_from_slice(&buffer[..n]);
        if n == 0 || markup.len() > most {
            break n > 0;
        }
    };
    Ok((String::from_utf8_lossy(&markup).into_owned(), more))
}

/// The first words of a document, None for any other kind of file.
pub(super) fn beginning(path: &Path, most: usize) -> io::Result<Option<Text>> {
    // All parts together, and one sheet. More is not needed for so few words.
    const ALL: usize = 64 << 20;
    const SHEET: usize = 2 << 20;
    let ending = ending(path);
    let Some(wanted) = document::parts(&ending) else {
        return Ok(None);
    };
    let mut from = Reader::open(path, None).map_err(bad)?;
    let (mut parts, mut room, mut cut) = (Vec::new(), ALL, false);
    while let Some(entry) = from.entry().map_err(bad)? {
        if !wanted(&entry.name) {
            continue;
        }
        if room == 0 || parts.len() == document::PARTS {
            cut = true;
            break;
        }
        let own = if is_sheet(&entry.name) {
            room.min(SHEET)
        } else {
            room
        };
        let (markup, more) = part(&mut from, own, || true)?;
        room = room.saturating_sub(markup.len());
        cut |= more;
        parts.push((entry.name, markup));
    }
    let (text, more) = document::read(&ending, parts, most);
    Ok(Some(Text {
        text,
        encoding: None,
        more: more || cut,
        guessed: None,
    }))
}

/// Whether the phrase is in this file. `go` is asked from time to time.
pub fn holds(path: &Path, phrase: &Phrase, go: impl Fn() -> bool) -> io::Result<bool> {
    let file = open(path)?;
    let Some(wanted) = parts(path) else {
        // They have words, but not as text. That is no answer about them.
        if matches!(&*ending(path), "pdf" | "doc" | "xls" | "ppt") {
            return Err(io::ErrorKind::Unsupported.into());
        }
        return phrase.is_in(file, go);
    };
    drop(file);
    // More than any real document has. It must not fill the memory.
    const MOST: usize = 64 << 20;
    let mut document = Reader::open(path, None).map_err(bad)?;
    let mut whole = true;
    while let Some(entry) = document.entry().map_err(bad)? {
        if !wanted(&entry.name) {
            continue;
        }
        let (markup, more) = part(&mut document, MOST, &go)?;
        whole &= !more;
        // A sheet has numbers and sometimes words of its own. The usual words
        // of all sheets are together in another part.
        let found = if is_sheet(&entry.name) {
            let (cells, _) = document::read("xlsx", vec![(entry.name, markup)], usize::MAX);
            phrase.is_in_text(&cells)
        } else {
            phrase.is_in_markup(&markup)
        };
        if found {
            return Ok(true);
        }
    }
    if whole {
        Ok(false)
    } else {
        Err(io::ErrorKind::FileTooLarge.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::archive::{Format, tests::pack};

    #[test]
    fn words_of_a_document_and_of_a_text_file_are_found() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-contents-{}", std::process::id()));
        fs::create_dir(&root)?;
        let (text, document) = (root.join("a.log"), root.join("b.docx"));
        fs::write(&text, "one Two")?;
        let page = "<w:p><w:t>Дого</w:t><w:t>вір</w:t></w:p>".as_bytes();
        let all = [
            ("[Content_Types].xml", &b"<x>types</x>"[..]),
            ("word/document.xml", page),
        ];
        pack(&document, Format::Zip, None, &all);
        let found = |path: &Path, words| holds(path, &Phrase::new(words).unwrap(), || true);
        assert!(found(&text, "ONE two")? && !found(&text, "three")?);
        assert!(found(&document, "договір")? && !found(&document, "types")?);
        assert!(found(&root, "one").is_err() && found(&root.join("c"), "one").is_err());
        let read = beginning(&document, 9_000)?.unwrap();
        assert_eq!(
            (&*read.text, read.encoding, read.more),
            ("Договір", None, false)
        );
        // A number of a sheet, words of its own, and an old chapter of a book.
        let (table, book) = (root.join("c.xlsx"), root.join("d.epub"));
        let sheet = r#"<row><c t="s"><v>31</v></c><c><v>1204567</v></c><c t="inlineStr"><is><t>сума</t></is></c></row>"#;
        let sheet = [("xl/worksheets/sheet1.xml", sheet.as_bytes())];
        pack(&table, Format::Zip, None, &sheet);
        pack(&book, Format::Zip, None, &[("a/b.htm", b"<p>amber</p>")]);
        assert!(found(&table, "1204567")? && found(&table, "СУМА")? && !found(&table, "31")?);
        assert!(found(&book, "amber")?);
        // Nobody looked at its words, so nobody can say that they are not there.
        let scan = root.join("e.PDF");
        fs::write(&scan, "%PDF-1.7 \0")?;
        assert!(found(&scan, "amber").is_err());
        assert!(
            beginning(&text, 9_000)?.is_none() && is_document(&document) && !is_document(&text)
        );
        fs::write(&document, "not an archive")?;
        assert!(found(&document, "archive").is_err() && beginning(&document, 9_000).is_err());
        fs::remove_dir_all(root)
    }
}
