//! Disambiguate names across the whole snapshot, including other pages.
use super::{Entry, HashMap, Identity, identity};
use std::{borrow::Cow, collections::HashSet, path::Path};
use unicode_segmentation::UnicodeSegmentation;
use windows::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, GetLastError},
    Globalization::{NormalizationKC, NormalizeString},
};

pub(super) fn build(entries: &[Entry]) -> HashMap<Identity, String> {
    let mut order: Vec<_> = entries
        .iter()
        .filter_map(|e| {
            let item = &e.target.item;
            let parent = item.path().parent()?;
            let name = display_key(&e.folded).unwrap_or(Cow::Borrowed(&e.folded));
            Some((name, parent, item))
        })
        .collect();
    // Sort a view, never the results. Paths sharing a suffix are adjacent,
    // so the two neighbours determine the shortest distinguishing suffix.
    order.sort_unstable_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.components().rev().cmp(b.1.components().rev()))
    });
    let mut labels = HashMap::new();
    let mut fragments = Vec::new();
    for group in order.chunk_by(|a, b| a.0 == b.0).filter(|g| g.len() > 1) {
        let across = shared(group[0].1, group[group.len() - 1].1);
        let mut left = (0, 0);
        for (i, &(_, parent, _)) in group.iter().enumerate() {
            let right = group
                .get(i + 1)
                .map_or((0, 0), |&(_, next, _)| shared(parent, next));
            fragments.push(label(parent, left.max(right), across));
            left = right;
        }
        // Different branches may still share the same abbreviated fragments.
        // On a normalization error, number only this set to avoid ambiguity.
        let mut seen = HashSet::new();
        let number = fragments
            .iter()
            .any(|s| display_key(s).is_none_or(|key| !seen.insert(key)));
        for (i, (&(_, _, item), mut text)) in group.iter().zip(fragments.drain(..)).enumerate() {
            if number {
                text = format!("{} · {text}", i + 1);
            }
            labels.insert(identity(item), text);
        }
    }
    labels
}

// Normalize only the presentation keys of names and locations. Keep the
// original spelling for painting, selection, full paths and file operations.
fn display_key(text: &str) -> Option<Cow<'_, str>> {
    if text.is_ascii() {
        return Some(Cow::Borrowed(text));
    }
    let input: Vec<_> = text.encode_utf16().collect();
    // A shortened location may have three ellipses. NFKC expands each to "...".
    let mut output = vec![0; input.len() + 6];
    loop {
        // The slices have explicit UTF-16 lengths and do not overlap.
        let n = unsafe { NormalizeString(NormalizationKC, &input, Some(&mut output)) };
        if n > 0 {
            let key = &output[..n as usize];
            if key == input {
                return Some(Cow::Borrowed(text));
            }
            return String::from_utf16(key).ok().map(Cow::Owned);
        }
        // Only a buffer error returns a negative size estimate.
        if unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
            return None;
        }
        let needed = n.checked_neg()? as usize;
        if needed <= output.len() {
            return None;
        }
        output.resize(needed, 0);
    }
}

// Count common trailing directories, then common graphemes at the start
// of the first differing directory. Long project names often differ at the end.
fn shared(a: &Path, b: &Path) -> (usize, usize) {
    let mut depth = 0;
    for (x, y) in a.components().rev().zip(b.components().rev()) {
        if x != y {
            let x = x.as_os_str().to_string_lossy();
            let y = y.as_os_str().to_string_lossy();
            let prefix = x
                .graphemes(true)
                .zip(y.graphemes(true))
                .take_while(|(a, b)| a == b)
                .count();
            return (depth, prefix);
        }
        depth += 1;
    }
    (depth, 0)
}

fn label(parent: &Path, (depth, prefix): (usize, usize), across: (usize, usize)) -> String {
    let suffix = parent
        .ancestors()
        .nth(depth + 1)
        .and_then(|base| parent.strip_prefix(base).ok())
        .unwrap_or(parent)
        .to_string_lossy();
    // Leave space for the file name in the one-line results. Keep the
    // beginning of long names as well as the part where they diverge.
    const LIMIT: usize = 12;
    const HEAD: usize = 5;
    const BEFORE: usize = 2;
    // Both the first split in the group (project A/B) and the nearest
    // neighbour's split (version 01/02) may be well inside the same name.
    let start = if across.0 == depth && (HEAD..prefix).contains(&across.1) {
        across.1 - BEFORE
    } else {
        0
    };
    let mut text = String::new();
    if start > 0 {
        text.push('…');
    }
    let (skip, take) = if prefix > start + HEAD + BEFORE + 1 {
        text.extend(suffix.graphemes(true).skip(start).take(HEAD));
        text.push('…');
        (prefix - BEFORE, LIMIT - HEAD)
    } else {
        (start, LIMIT)
    };
    let mut parts = suffix.graphemes(true).skip(skip);
    text.extend(parts.by_ref().take(take));
    if parts.next().is_some() {
        text.push('…');
    }
    text
}
