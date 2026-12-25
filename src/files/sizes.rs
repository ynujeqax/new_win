//! Which folders get a size without a question.
use crate::storage::PrivateStore;
use std::{
    io::{self, ErrorKind},
    path::PathBuf,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Only the one that the user selects.
    #[default]
    Selected,
    /// Also the others on screen, one after another.
    Visible,
    Manual,
}

const FILE: PrivateStore<Mode> = PrivateStore {
    name: "sizes.v1",
    lock: "sizes.lock",
    limit: 4096,
    encode,
    decode,
};

fn encode(mode: &Mode) -> String {
    let word = match mode {
        Mode::Selected => "selected",
        Mode::Visible => "visible",
        Mode::Manual => "manual",
    };
    format!("new_win.sizes.v1\t{word}\n")
}

fn decode(bytes: &[u8]) -> io::Result<Mode> {
    [Mode::Selected, Mode::Visible, Mode::Manual]
        .into_iter()
        .find(|mode| encode(mode).as_bytes() == bytes)
        .ok_or_else(|| ErrorKind::InvalidData.into())
}

#[derive(Clone)]
pub struct Store(pub PathBuf);

impl Store {
    pub fn load(&self) -> io::Result<Mode> {
        FILE.load(&self.0)
    }

    pub fn save(&self, mode: Mode) -> io::Result<Mode> {
        let before = self.load()?;
        if before != mode {
            FILE.save(&self.0, &before, &mode)?;
        }
        Ok(mode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_is_kept_and_a_broken_file_is_an_error() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-sizes-{}", std::process::id()));
        let store = Store(root.clone());
        assert_eq!(store.load()?, Mode::Selected);
        for mode in [Mode::Manual, Mode::Visible, Mode::Visible, Mode::Selected] {
            store.save(mode)?;
            assert_eq!(store.load()?, mode);
        }
        for bad in ["", "new_win.sizes.v1\tall\n", "new_win.sizes.v2\tmanual\n"] {
            assert!(decode(bad.as_bytes()).is_err());
        }
        std::fs::remove_dir_all(root)
    }
}
