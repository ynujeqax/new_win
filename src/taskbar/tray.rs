//! Which notification icons stand on the bar and in what order.
use crate::storage::{PrivateStore, Saved, Shared};
use std::io;

pub type Store = Shared<Arrangement>;
/// Icons of removed programs leave from the front of a full list.
const LIMIT: usize = 512;

/// Every icon that was ever arranged: its key and whether it is on the bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Arrangement(Vec<(String, bool)>);

impl Arrangement {
    /// Positions in `keys`: first those on the bar, then the hidden ones. New
    /// icons are hidden and come last.
    pub fn split(&self, keys: &[&str]) -> (Vec<usize>, Vec<usize>) {
        let place = |key: &str| self.0.iter().position(|(k, _)| k == key);
        let mut order: Vec<_> = (0..keys.len())
            .map(|n| (place(keys[n]).unwrap_or(usize::MAX), n))
            .collect();
        order.sort_unstable();
        order
            .into_iter()
            .map(|(_, n)| n)
            .partition(|&n| self.pinned(keys[n]))
    }

    pub fn pinned(&self, key: &str) -> bool {
        self.0.iter().any(|(k, on)| k == key && *on)
    }

    /// Put `key` before another icon, or last. `keys` are all present icons.
    pub fn put(&mut self, keys: &[&str], key: &str, pinned: bool, before: Option<&str>) {
        if before == Some(key) {
            return;
        }
        let (bar, hidden) = self.split(keys);
        for n in bar.into_iter().chain(hidden) {
            if !self.0.iter().any(|(k, _)| k == keys[n]) {
                self.0.push((keys[n].to_owned(), false));
            }
        }
        self.0.retain(|(k, _)| k != key);
        let at = before
            .and_then(|b| self.0.iter().position(|(k, _)| k == b))
            .unwrap_or(self.0.len());
        self.0.insert(at, (key.to_owned(), pinned));
        while self.0.len() > LIMIT {
            let gone = self.0.iter().position(|(k, _)| !keys.contains(&k.as_str()));
            self.0.remove(gone.unwrap_or(0));
        }
    }
}

impl Saved for Arrangement {
    const FILE: PrivateStore<Self> = PrivateStore {
        name: "tray.v1",
        lock: "tray.lock",
        limit: 1024 * 1024,
        encode,
        decode,
    };
}

fn encode(data: &Arrangement) -> String {
    let mut text = String::from("tray.v1\n");
    for (key, pinned) in &data.0 {
        text += &format!("{}\t{key}\n", u8::from(*pinned));
    }
    text
}

fn decode(bytes: &[u8]) -> io::Result<Arrangement> {
    let parse = || {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut rows: Vec<(String, bool)> = Vec::new();
        for line in text.strip_prefix("tray.v1\n")?.split_terminator('\n') {
            let (pinned, key) = line.split_once('\t')?;
            let pinned = match pinned {
                "0" => false,
                "1" => true,
                _ => return None,
            };
            let bad = key.is_empty() || key.contains(char::is_control);
            if bad || rows.len() == LIMIT || rows.iter().any(|(k, _)| k == key) {
                return None;
            }
            rows.push((key.to_owned(), pinned));
        }
        Some(Arrangement(rows))
    };
    parse().ok_or_else(|| io::ErrorKind::InvalidData.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_keep_their_place_while_programs_come_and_go() {
        let mut a = Arrangement::default();
        let all = ["one", "two", "three", "four"];
        assert_eq!(a.split(&all), (vec![], vec![0, 1, 2, 3]));
        a.put(&all, "three", true, None);
        a.put(&all, "four", false, Some("one"));
        assert_eq!(a.split(&all), (vec![2], vec![3, 0, 1]));
        // A second pinned icon goes before the first one.
        a.put(&all, "two", true, Some("three"));
        assert_eq!(a.split(&all), (vec![1, 2], vec![3, 0]));
        // "three" is closed, "new" appears, then "three" comes back.
        assert_eq!(a.split(&["new", "one", "two"]), (vec![2], vec![1, 0]));
        a.put(&["new", "one", "two"], "new", true, Some("two"));
        assert_eq!(a.split(&["three", "two", "new"]), (vec![2, 1, 0], vec![]));
        let before = a.clone();
        a.put(&all, "one", true, Some("one"));
        assert_eq!(a, before);
        assert_eq!(decode(encode(&a).as_bytes()).unwrap(), a);
        for text in [
            "",
            "tray.v1\n2\tx\n",
            "tray.v1\n1\tx\n0\tx\n",
            "tray.v1\n1\t\n",
        ] {
            assert!(decode(text.as_bytes()).is_err(), "{text:?}");
        }
    }

    #[test]
    fn a_full_list_forgets_only_absent_icons() {
        let mut a = Arrangement::default();
        let names: Vec<_> = (0..LIMIT).map(|n| format!("k{n}")).collect();
        let all: Vec<_> = names.iter().map(String::as_str).collect();
        a.put(&all, "k0", true, Some("k1"));
        a.put(&["k0", "new"], "new", true, None);
        assert_eq!(a.0.len(), LIMIT);
        assert!(a.pinned("k0") && a.pinned("new"));
        assert!(!a.0.iter().any(|(k, _)| k == "k1"));
        assert!(decode(encode(&a).as_bytes()).is_ok());
    }
}
