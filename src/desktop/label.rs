//! Measure unmodified grapheme clusters with the active native font.
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Label {
    pub first: String,
    pub second: String,
    pub clipped: bool,
}

fn inside_word(s: &str, cut: usize) -> bool {
    let (left, right) = s.split_at(cut);
    let join = ['\'', '’', 'ʼ'];
    left.ends_with(join) || right.starts_with(join)
}

pub(super) fn fit(text: &str, mut fits: impl FnMut(&str) -> bool) -> Label {
    if fits(text) {
        return Label {
            first: text.into(),
            second: String::new(),
            clipped: false,
        };
    }
    let mut cut = 0;
    let mut word = 0;
    for (i, g) in text.grapheme_indices(true) {
        let end = i + g.len();
        if g.trim().is_empty() && i > 0 {
            word = i
        }
        if !fits(&text[..end]) {
            break;
        }
        if !inside_word(text, end) {
            cut = end;
        }
    }
    if word > 0 {
        let tail = text[word..].trim_start();
        if fits(tail) || !fits(text[cut..].trim_start()) {
            cut = word;
        }
    }
    let first = text[..cut].trim_end().to_owned();
    let rest = text[cut..].trim_start();
    if fits(rest) {
        return Label {
            first,
            second: rest.into(),
            clipped: false,
        };
    }
    let mut second = String::from("…");
    for (i, g) in rest.grapheme_indices(true) {
        let end = i + g.len();
        if inside_word(rest, end) {
            continue;
        }
        let candidate = format!("{}…", rest[..end].trim_end());
        if !fits(&candidate) {
            break;
        }
        second = candidate;
    }
    Label {
        first,
        second,
        clipped: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn splits_at_words_then_whole_graphemes() {
        let n = |s: &str| s.graphemes(true).count();
        let title = fit("Диспетчер завдань", |s| n(s) <= 10);
        assert_eq!(
            (&*title.first, &*title.second, title.clipped),
            ("Диспетчер", "завдань", false)
        );
        let icon = "👩‍💻а\u{301}бвгде";
        let label = fit(icon, |s| n(s) <= 3);
        assert_eq!(label.first, "👩‍💻а\u{301}б");
        assert_eq!(label.second, "вг…");
        assert!(label.clipped);
        let joined = fit("об’єкт", |s| n(s) <= 3);
        assert!(!joined.first.ends_with('’'));
        assert!(!joined.second.starts_with('’'));
    }
}
