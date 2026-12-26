//! Looks for typed words inside files, whatever the size of their letters. A
//! file is read piece by piece, so its size does not matter to the memory.
use std::io::{self, Read};

const PIECE: usize = 1 << 20;

/// Words in small letters, to be found one after another as they were typed.
pub struct Phrase(String);

impl Phrase {
    /// None for a single letter, which is in almost every file.
    pub fn new(words: &str) -> Option<Self> {
        let text = words.trim().to_lowercase();
        (text.chars().nth(1).is_some()).then_some(Self(text))
    }

    pub fn is_in_text(&self, text: &str) -> bool {
        text.to_lowercase().contains(&self.0)
    }

    /// Whether a file with plain text has the phrase. Anything else than text
    /// has not. `go` is asked before every piece.
    pub fn is_in(&self, mut file: impl Read, go: impl Fn() -> bool) -> io::Result<bool> {
        // The end of a piece is looked at again together with the next one. A
        // letter takes up to four bytes and can have another size than its pair.
        let edge = self.0.len() * 4;
        let mut bytes = Vec::new();
        let mut order = None;
        for piece in 0.. {
            if !go() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let old = bytes.len();
            file.by_ref().take(PIECE as u64).read_to_end(&mut bytes)?;
            let last = bytes.len() - old < PIECE;
            if piece == 0 {
                order = match bytes[..] {
                    [0xff, 0xfe, ..] => Some(u16::from_le_bytes as fn([u8; 2]) -> u16),
                    [0xfe, 0xff, ..] => Some(u16::from_be_bytes as _),
                    _ => None,
                };
                if order.is_some() {
                    bytes.drain(..2);
                }
            }
            let found = if let Some(order) = order {
                let units = bytes.as_chunks().0.iter().map(|&unit| order(unit));
                let text = char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}'));
                self.is_in_text(&text.collect::<String>())
            } else if bytes[old..].contains(&0) {
                return Ok(false);
            } else {
                // A piece can begin and end in the middle of a letter.
                match std::str::from_utf8(&bytes) {
                    Ok(text) => self.is_in_text(text),
                    Err(_) => {
                        self.is_in_text(&String::from_utf8_lossy(&bytes))
                            || super::legacy_text(&bytes, 1251)
                                .is_ok_and(|text| self.is_in_text(&text))
                    }
                }
            };
            if found || last {
                return Ok(found);
            }
            // An even number, or the halves of UTF-16 would change places.
            bytes.drain(..(bytes.len() - edge) & !1);
        }
        Ok(false)
    }

    /// The same for the words between the tags of a document.
    pub fn is_in_markup(&self, xml: &str) -> bool {
        self.is_in_text(&super::document::words(xml))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(words: &str, bytes: &[u8]) -> bool {
        Phrase::new(words).unwrap().is_in(bytes, || true).unwrap()
    }

    #[test]
    fn words_are_found_in_every_encoding_and_across_pieces() {
        assert!(Phrase::new(" я ").is_none() && Phrase::new("").is_none());
        let text = "Перший рядок\r\nРічний ЗВІТ за 2026";
        let wide = |mark: [u8; 2], order: fn(u16) -> [u8; 2]| {
            let units = text.encode_utf16().flat_map(order);
            mark.into_iter().chain(units).collect::<Vec<u8>>()
        };
        let old = b"\xd0\xb3\xf7\xed\xe8\xe9 \xc7\xc2\xb2\xd2 \xe7\xe0 2026";
        for bytes in [
            text.as_bytes().to_vec(),
            wide([0xff, 0xfe], u16::to_le_bytes),
            wide([0xfe, 0xff], u16::to_be_bytes),
            old.to_vec(),
        ] {
            assert!(found("річний звіт", &bytes) && found("ЗА 2026", &bytes));
            assert!(!found("річний план", &bytes));
        }
        // Something that is not text.
        assert!(!found("звіт", "звіт\0".as_bytes()));
        for shift in 0..12 {
            let mut long = "ї".repeat((PIECE - shift) / 2);
            long.push_str(&"x".repeat(shift % 3));
            long.push_str("Довге Слово");
            long.push_str(&"ґ".repeat(PIECE));
            assert!(found("довге слово", long.as_bytes()), "{shift}");
            let units = long.encode_utf16().flat_map(u16::to_le_bytes);
            let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain(units).collect();
            assert!(found("довге слово", &wide), "{shift}");
        }
        let stopped = Phrase::new("ab").unwrap().is_in(&b"ab"[..], || false);
        assert_eq!(stopped.unwrap_err().kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn a_word_in_several_tags_of_a_document_is_one_word() {
        let xml = r#"<w:p w:x="1"><w:r><w:t>Дого</w:t></w:r><w:r><w:t xml:space="preserve">вір &amp; акт</w:t></w:r></w:p><w:p><w:t>кінець</w:t></w:p>"#;
        let within = |words: &str| Phrase::new(words).unwrap().is_in_markup(xml);
        assert!(within("договір & АКТ") && within("кінець"));
        assert!(!within("акткінець") && !within("w:t") && !within("preserve"));
    }
}
