//! Commands of other programs that the user does not want in the menus of
//! Files. The programs and their own settings stay as they are.
use crate::storage::PrivateStore;
use std::{
    collections::BTreeSet,
    io::{self, ErrorKind},
    path::PathBuf,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hidden(BTreeSet<String>);

impl Hidden {
    const LIMIT: usize = 512;

    pub fn has(&self, key: &str) -> bool {
        self.0.contains(key)
    }

    pub fn set(&mut self, key: &str, hidden: bool) {
        if hidden {
            self.0.insert(key.to_owned());
        } else {
            self.0.remove(key);
        }
    }
}

const HEADER: &str = "new_win.menu.v1";
const FILE: PrivateStore<Hidden> = PrivateStore {
    name: "menu.v1",
    lock: "menu.lock",
    limit: 1024 * 1024,
    encode,
    decode,
};

fn encode(data: &Hidden) -> String {
    let mut text = format!("{HEADER}\t{}\n", data.0.len());
    for key in &data.0 {
        text.push_str(key);
        text.push('\n');
    }
    text
}

fn decode(bytes: &[u8]) -> io::Result<Hidden> {
    let invalid = ErrorKind::InvalidData;
    let text = std::str::from_utf8(bytes).map_err(|_| invalid)?;
    let data = Hidden(text.lines().skip(1).map(str::to_owned).collect());
    // Also checks the header, the count and the order.
    if data.0.len() > Hidden::LIMIT || encode(&data) != text {
        return Err(invalid.into());
    }
    Ok(data)
}

#[derive(Clone)]
pub struct Store(pub PathBuf);

impl Store {
    pub fn load(&self) -> io::Result<Hidden> {
        FILE.load(&self.0)
    }

    /// Only these commands change, whatever another window has saved.
    pub fn save(&self, changes: &[(String, bool)]) -> io::Result<Hidden> {
        let before = self.load()?;
        let mut next = before.clone();
        for (key, hidden) in changes {
            next.set(key, *hidden);
        }
        if next != before {
            FILE.save(&self.0, &before, &next)?;
        }
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_survives_and_a_damaged_file_is_not_replaced() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-menu-{}", std::process::id()));
        let store = Store(root.clone());
        assert_eq!(store.load()?, Hidden::default());
        let key = |name: &str| format!(r"c:\програма\{name}.exe|open");
        store.save(&[(key("a"), true), (key("b"), true)])?;
        // Another window changes only its own command.
        let both = store.save(&[(key("a"), false), (key("c"), true)])?;
        assert!(!both.has(&key("a")) && both.has(&key("b")) && both.has(&key("c")));
        assert_eq!(store.load()?, both);
        assert!(store.save(&[("two\nlines".into(), true)]).is_err());
        assert_eq!(store.load()?, both);
        let file = root.join(FILE.name);
        std::fs::write(&file, "damaged")?;
        assert!(store.load().is_err() && store.save(&[(key("a"), true)]).is_err());
        assert_eq!(std::fs::read(&file)?, b"damaged");
        std::fs::remove_file(file)?;
        std::fs::remove_file(root.join(FILE.lock))?;
        std::fs::remove_dir(root)
    }
}
