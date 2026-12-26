//! No lookup, completion or outbound request during typing. A destination can
//! only be constructed from the visible text, and from an explicit engine
//! selection when that is no address.
use std::net::Ipv4Addr;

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
            || visible.chars().any(unseen)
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
        Some(Self(engine.prefix().to_owned() + &encoded(visible, b"")))
    }

    pub fn url(&self) -> &str {
        &self.0
    }
}

fn unseen(c: char) -> bool {
    c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Only letters, digits and these signs stay as they are.
fn encoded(text: &str, signs: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) || signs.contains(&b) {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[(b >> 4) as usize]));
            out.push(char::from(HEX[(b & 15) as usize]));
        }
    }
    out
}

/// The ends of names that are common for sites. Any two Latin letters are the
/// end of a country, except for these ends of files.
const ENDS: &[&str] = &[
    "com", "net", "org", "info", "biz", "dev", "app", "edu", "gov", "mil", "int", "pro", "xyz",
    "online", "site", "store", "shop", "tech", "cloud", "blog", "wiki", "live", "news", "page",
    "space", "website", "world", "media", "studio", "design", "agency", "team", "games", "game",
    "art", "name", "укр",
];
const FILES: &[&str] = &[
    "cs", "db", "go", "gz", "hs", "js", "kt", "md", "ps", "py", "rc", "rs", "sh", "ts", "ui", "vb",
    "xz",
];

/// An address of a site that was typed in full. The browser gets it only when
/// it is chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    typed: String,
    url: String,
}

impl Site {
    pub fn parse(text: &str) -> Option<Self> {
        let typed = text.trim();
        if typed.encode_utf16().count() > 512
            || typed.chars().any(|c| c.is_whitespace() || unseen(c))
        {
            return None;
        }
        let (scheme, rest) = match typed.split_once("://") {
            Some((s, rest)) if s.eq_ignore_ascii_case("https") => (Some("https"), rest),
            Some((s, rest)) if s.eq_ignore_ascii_case("http") => (Some("http"), rest),
            Some(_) => return None,
            None => (None, typed),
        };
        let (place, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
        let host = match place.split_once(':') {
            Some((host, port)) => {
                port.parse::<u16>().ok().filter(|&port| port != 0)?;
                host
            }
            None => place,
        };
        let label = |part: &str| {
            !part.is_empty()
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.chars().all(|c| c.is_alphanumeric() || c == '-')
        };
        if host.len() > 253 || !host.split('.').all(label) {
            return None;
        }
        // Such a place is near and seldom has a certificate.
        let near = host.eq_ignore_ascii_case("localhost") || host.parse::<Ipv4Addr>().is_ok();
        let known = || {
            let host = host.to_lowercase();
            host.rsplit_once('.').is_some_and(|(name, end)| {
                let letters = |s: &str| s.bytes().all(|b| b.is_ascii_alphabetic());
                name.starts_with("www.") && letters(end)
                    || ENDS.contains(&end)
                    || end.len() == 2 && letters(end) && (!FILES.contains(&end) || path.len() > 1)
            })
        };
        if scheme.is_none() && !near && !known() {
            return None;
        }
        let scheme = scheme.unwrap_or(if near { "http" } else { "https" });
        let path = encoded(path, b"/?#[]@!$&'()*+,;=:%");
        Some(Self {
            typed: typed.into(),
            url: format!("{scheme}://{place}{path}"),
        })
    }

    pub fn typed(&self) -> &str {
        &self.typed
    }

    pub fn url(&self) -> &str {
        &self.url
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
    fn only_a_whole_address_is_a_site() {
        for (typed, url) in [
            ("github.com", "https://github.com"),
            (" GitHub.com/a?b=1#c ", "https://GitHub.com/a?b=1#c"),
            ("http://router/", "http://router/"),
            ("HTTPS://example.org", "https://example.org"),
            ("192.168.1.1", "http://192.168.1.1"),
            ("localhost:3000", "http://localhost:3000"),
            ("docs.rs/windows", "https://docs.rs/windows"),
            ("www.gov.ua", "https://www.gov.ua"),
            ("приклад.укр", "https://приклад.укр"),
            // Nothing in the address can end its place in a command line.
            (
                "a.ua/ї\"<>|^`\\",
                "https://a.ua/%D1%97%22%3C%3E%7C%5E%60%5C",
            ),
        ] {
            let site = Site::parse(typed).unwrap_or_else(|| panic!("{typed}"));
            assert_eq!((site.typed(), site.url()), (typed.trim(), url));
        }
        for text in [
            "",
            "steam",
            "main.rs",
            "readme.txt",
            "report.pdf",
            "node.js",
            "1.5",
            "26.12.2026",
            "10.0.26100.1",
            "т.д",
            "github.com now",
            "me@example.com",
            "https://user:word@example.com",
            "https://",
            "ftp://example.com",
            "file:///C:/a.com",
            "javascript:alert(1).com",
            "a..com",
            "-a.com",
            "a.com:0",
            "a.com:99999",
            "a.com:80:80",
            r"\\server.com\share",
            "a\"b.com",
            "a.com/\u{202e}moc",
        ] {
            assert_eq!(Site::parse(text), None, "{text}");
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
