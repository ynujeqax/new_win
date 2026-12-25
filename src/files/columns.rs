//! Widths of the columns that the user chose, by the number of the column.
//! Zero keeps the typical width, HIDDEN takes the column away.
use crate::storage::PrivateStore;
use std::{
    io::{self, ErrorKind},
    path::PathBuf,
};

pub type Widths = [i32; 5];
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

fn encode(widths: &Widths) -> String {
    let words = widths.map(|w| format!("\t{w}")).concat();
    format!("{HEAD}{words}\n")
}

fn decode(bytes: &[u8]) -> io::Result<Widths> {
    let bad = || io::Error::from(ErrorKind::InvalidData);
    let text = std::str::from_utf8(bytes).map_err(|_| bad())?;
    let mut widths = Widths::default();
    let mut words = text.trim_end().split('\t').skip(1);
    for w in &mut widths {
        *w = words.next().and_then(|v| v.parse().ok()).ok_or_else(bad)?;
    }
    // The name is always there.
    let valid = widths[0] >= 0 && widths.iter().all(|w| (HIDDEN..=WIDEST).contains(w));
    // The exact text also refuses another version and anything after the end.
    (valid && encode(&widths).as_bytes() == bytes)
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
            [0, 90, 0, 140, 0],
            [0, 90, 0, 140, 0],
            [0, HIDDEN, 90, 0, HIDDEN],
            [0; 5],
        ] {
            store.save(widths)?;
            assert_eq!(store.load()?, widths);
        }
        for bad in [
            "",
            "new_win.columns.v1\t0\t0\t0\t0\n",
            "new_win.columns.v1\t0\t-5\t0\t0\t0\n",
            "new_win.columns.v1\t-1\t0\t0\t0\t0\n",
            "new_win.columns.v1\t0\t99999\t0\t0\t0\n",
            "new_win.columns.v1\t0\t0\t0\t0\t0\t0\n",
            "new_win.columns.v2\t0\t0\t0\t0\t0\n",
        ] {
            assert!(decode(bad.as_bytes()).is_err(), "{bad}");
        }
        std::fs::remove_dir_all(root)
    }
}
