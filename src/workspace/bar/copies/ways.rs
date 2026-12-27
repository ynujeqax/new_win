//! Other ways to paste a copied text, each only when it changes something.
use super::*;

/// A long text has not all been typed by hand in the wrong layout.
const TYPED: usize = 300;

/// The names of the ways and what each of them pastes.
pub(super) fn of(win: &Window, text: &str) -> Vec<(&'static str, String)> {
    if site(text).is_some() {
        let name = win.tr("Without tracking", "Без стеження");
        return clean(text.trim())
            .map(|link| (name, link))
            .into_iter()
            .collect();
    }
    let one = one_line(text).map(|text| (win.tr("In one line", "Одним рядком"), text));
    let other = mistyped(text).map(|text| (win.tr("Other layout", "Інша розкладка"), text));
    one.into_iter().chain(other).collect()
}

/// A text from a page or a document without the ends of its lines.
fn one_line(text: &str) -> Option<String> {
    let lines = text.lines().filter(|line| !line.trim().is_empty());
    (lines.count() > 1).then(|| text.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The link without the marks by which a site knows where a visitor comes from.
fn clean(link: &str) -> Option<String> {
    const MARKS: [&str; 12] = [
        "fbclid", "gclid", "dclid", "msclkid", "yclid", "twclid", "ttclid", "igsh", "igshid",
        "mc_cid", "mc_eid", "_hsenc",
    ];
    let (address, rest) = link.split_once('?')?;
    // An address in the part after # belongs to the page.
    if address.contains('#') {
        return None;
    }
    let (query, place) = match rest.find('#') {
        Some(at) => rest.split_at(at),
        None => (rest, ""),
    };
    let marked = |pair: &&str| {
        let name = pair.split('=').next().unwrap_or_default();
        let name = name.to_ascii_lowercase();
        name.starts_with("utm_") || MARKS.contains(&&*name)
    };
    let kept: Vec<_> = query.split('&').filter(|pair| !marked(pair)).collect();
    if kept.len() == query.split('&').count() {
        return None;
    }
    let mark = if kept.is_empty() { "" } else { "?" };
    Some(format!("{address}{mark}{}{place}", kept.join("&")))
}

/// What the same keys write in the other layout, when that looks more like a
/// language than the text itself: «ghbdsn» is «привіт».
fn mistyped(text: &str) -> Option<String> {
    const EN: &str = "qwertyuiop[]asdfghjkl;'zxcvbnm,./`QWERTYUIOP{}ASDFGHJKL:\"ZXCVBNM<>?@#$^&";
    const UK: &str = "йцукенгшщзхїфівапролджєячсмитьбю.'ЙЦУКЕНГШЩЗХЇФІВАПРОЛДЖЄЯЧСМИТЬБЮ,\"№;:?";
    let letters = || text.chars().filter(|c| c.is_alphabetic());
    if !(3..=TYPED).contains(&text.chars().take(TYPED + 1).count()) {
        return None;
    }
    let (from, to) = match () {
        _ if letters().all(|c| c.is_ascii()) => (EN, UK),
        _ if letters().all(|c| UK.contains(c)) => (UK, EN),
        _ => return None,
    };
    let key = |c: char| {
        let other = from.chars().zip(to.chars()).find(|(from, _)| *from == c);
        other.map_or(c, |(_, to)| to)
    };
    let other: String = text.trim_end().chars().map(key).collect();
    (consonants(text) >= consonants(&other) + 2).then_some(other)
}

/// The longest row of consonants. A language has only short ones.
fn consonants(text: &str) -> usize {
    let mut longest = 0;
    let mut row = 0;
    for c in text.to_lowercase().chars() {
        let vowel = "aeiouyаеєиіїоуюяь".contains(c);
        row = if c.is_alphabetic() && !vowel {
            row + 1
        } else {
            0
        };
        longest = longest.max(row);
    }
    longest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_in_the_wrong_layout_is_written_again() {
        let other = |text| mistyped(text).unwrap_or_default();
        assert_eq!(other("Ghbdsn^ zr cghfdb&"), "Привіт: як справи?");
        assert_eq!(other("nfr"), "так");
        assert_eq!(other("ntrcn \r\n"), "текст");
        assert_eq!(other("Руддщ цщкдв!"), "Hello world!");
        assert_eq!(other("g'znm"), "пєять");
        for right in [
            "Привіт, як справи?",
            "Hello world",
            "Дякую! Звіт надішлю до п’ятниці",
            "The first street in London is long",
            "Windows",
            "Львів, вул. Зелена, 20",
            "12:30",
            "ok",
            "Привіт world",
            "",
        ] {
            assert_eq!(mistyped(right), None, "{right}");
        }
        assert_eq!(mistyped(&"ghbdsn ".repeat(50)), None);
    }

    #[test]
    fn a_link_loses_only_the_marks_of_its_visitor() {
        let link = |text| clean(text).unwrap_or_default();
        assert_eq!(
            link("https://example.com/a?utm_source=mail&id=7&fbclid=x#top"),
            "https://example.com/a?id=7#top"
        );
        assert_eq!(
            link("https://example.com/?UTM_Campaign=x"),
            "https://example.com/"
        );
        for same in [
            "https://example.com/a",
            "https://example.com/?id=7&q=utm_source",
            "https://example.com/#/page?utm_source=x",
        ] {
            assert_eq!(clean(same), None, "{same}");
        }
    }

    #[test]
    fn several_lines_become_one() {
        assert_eq!(
            one_line("one\r\n  two \n\nthree\n").as_deref(),
            Some("one two three")
        );
        assert_eq!(one_line("one  two\n"), None);
    }
}
