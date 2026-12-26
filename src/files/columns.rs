//! Widths of the columns that the user chose, by the number of the column.
//! Zero keeps the typical width, HIDDEN takes the column away. The date of
//! creation is the last one and is not there until somebody asks for it.
use crate::storage::PrivateStore;
use std::{
    io::{self, ErrorKind},
    path::PathBuf,
};

pub type Widths = [i32; 6];
pub const HIDDEN: i32 = -1;

const HEAD: &str = "new_win.columns.v1";
const WIDEST: i32 = 4000;

const FILE: PrivateStore<Widths> = PrivateStore {
    name: "columns.v1",
    lock: "columns.lock",
    limit: 4096,
    encode,
    decode,
};

// Version 2.0 knew five columns and still reads this file without the last one.
fn encode(widths: &Widths) -> String {
    written(&widths[..if widths[5] == 0 { 5 } else { 6 }])
}

fn written(widths: &[i32]) -> String {
    let words: String = widths.iter().map(|w| format!("\t{w}")).collect();
    format!("{HEAD}{words}\n")
}

fn decode(bytes: &[u8]) -> io::Result<Widths> {
    let bad = || io::Error::from(ErrorKind::InvalidData);
    let text = std::str::from_utf8(bytes).map_err(|_| bad())?;
    let mut widths = Widths::default();
    let words = text.trim_end().split('\t').skip(1);
    let count = words.clone().count().clamp(5, widths.len());
    for (w, word) in widths.iter_mut().zip(words) {
        *w = word.parse().map_err(|_| bad())?;
    }
    // The name is always there.
    let valid = widths[0] >= 0 && widths.iter().all(|w| (HIDDEN..=WIDEST).contains(w));
    // The exact text also refuses another version and anything after the end.
    (valid && written(&widths[..count]).as_bytes() == bytes)
        .then_some(widths)
        .ok_or_else(bad)
}

#[derive(Clone)]
pub struct Store(pub PathBuf);

impl Store {
    pub fn load(&self) -> io::Result<Widths> {
        FILE.load(&self.0)
    }

    pub fn save(&self, widths: Widths) -> io::Result<Widths> {
        let before = self.load()?;
        if before != widths {
            FILE.save(&self.0, &before, &widths)?;
        }
        Ok(widths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_widths_are_kept_and_a_broken_file_is_an_error() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-columns-{}", std::process::id()));
        let store = Store(root.clone());
        assert_eq!(store.load()?, Widths::default());
        for widths in [
            [0, 90, 0, 140, 0, 0],
            [0, 90, 0, 140, 0, 0],
            [0, HIDDEN, 90, 0, HIDDEN, 160],
            [0; 6],
        ] {
            store.save(widths)?;
            assert_eq!(store.load()?, widths);
        }
        let (old, text) = (
            [0, 90, 0, HIDDEN, 0, 0],
            "new_win.columns.v1\t0\t90\t0\t-1\t0\n",
        );
        assert_eq!((decode(text.as_bytes())?, encode(&old)), (old, text.into()));
        for bad in [
            "",
            "new_win.columns.v1\t0\t0\t0\t0\n",
            "new_win.columns.v1\t0\t-5\t0\t0\t0\n",
            "new_win.columns.v1\t-1\t0\t0\t0\t0\n",
            "new_win.columns.v1\t0\t99999\t0\t0\t0\n",
            "new_win.columns.v1\t0\t0\t0\t0\t0\t0\t0\n",
            "new_win.columns.v2\t0\t0\t0\t0\t0\n",
        ] {
            assert!(decode(bad.as_bytes()).is_err(), "{bad}");
        }
        std::fs::remove_dir_all(root)
    }
}
