//! No lookup, completion or outbound request during typing. A destination can
//! only be constructed from an explicit engine selection and the visible text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Google,
    Bing,
    DuckDuckGo,
}

impl Engine {
    pub const ALL: [Self; 3] = [Self::Google, Self::Bing, Self::DuckDuckGo];

    pub fn name(self) -> &'static str {
        match self {
            Self::Google => "Google",
            Self::Bing => "Bing",
            Self::DuckDuckGo => "DuckDuckGo",
        }
    }
    fn prefix(self) -> &'static str {
        match self {
            Self::Google => "https://www.google.com/search?q=",
            Self::Bing => "https://www.bing.com/search?q=",
            Self::DuckDuckGo => "https://duckduckgo.com/?q=",
        }
    }
}

pub struct WebSearch(String);
impl WebSearch {
    pub fn new(
        engine: Engine,
        visible: &str,
        multiline: bool,
        confirm: impl FnOnce() -> bool,
    ) -> Option<Self> {
        if visible.trim().is_empty()
            || visible.encode_utf16().count() > 512
            || visible.chars().any(|c| {
                c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
        {
            return None;
        }
        // A plain question goes at once. A command with arguments must not be
        // sent by accident.
        let sensitive = multiline
            || (visible.split_whitespace().skip(1)).any(|word| word.starts_with('-'))
            || visible.contains(['/', '\\', '@', ':', '"', '\'', '=', '|', '&', '$', '%', '~']);
        if sensitive && !confirm() {
            return None;
        }
        let mut encoded = engine.prefix().to_owned();
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        for b in visible.bytes() {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                encoded.push(char::from(b));
            } else {
                encoded.push('%');
                encoded.push(char::from(HEX[(b >> 4) as usize]));
                encoded.push(char::from(HEX[(b & 15) as usize]));
            }
        }
        Some(Self(encoded))
    }

    pub fn url(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encodes_exact_utf8_and_does_not_turn_input_into_a_url_or_arguments() {
        let q = WebSearch::new(Engine::Bing, " Ґ+%&q=1# ", false, || true).unwrap();
        assert_eq!(
            q.url(),
            "https://www.bing.com/search?q=%20%D2%90%2B%25%26q%3D1%23%20"
        );
        let url =
            WebSearch::new(Engine::Google, "https://example.com?a=1", false, || true).unwrap();
        assert_eq!(
            url.url(),
            "https://www.google.com/search?q=https%3A%2F%2Fexample.com%3Fa%3D1"
        );
        for q in ["тест", "alpha beta", "що таке well-known", "-5 градусів"] {
            assert!(WebSearch::new(Engine::DuckDuckGo, q, false, || panic!()).is_some());
        }
    }
    #[test]
    fn cancels_sensitive_and_rejects_empty_hidden_or_oversized_input() {
        for q in [
            r"D:\test\demo.txt",
            "file.exe -arg",
            "tool  --token abc",
            "ping /t",
            r"\\server\share",
            "a/b",
            "a@b",
        ] {
            assert!(WebSearch::new(Engine::Google, q, false, || false).is_none());
        }
        assert!(WebSearch::new(Engine::Google, "text", true, || false).is_none());
        for q in ["", "  ", "\u{202e}name", "one\nline", &"1".repeat(513)] {
            assert!(WebSearch::new(Engine::Google, q, false, || true).is_none());
        }
    }
}
