use super::{Item, Mode, Scope};
use crate::storage::PrivateStore;
use std::{
    fmt::Write,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

const HEADER: &str = "new_win.locations.v1\n";
const FILE: PrivateStore<Scope> = PrivateStore {
    name: "locations.v1",
    lock: "locations.lock",
    limit: 128 * 1024,
    encode,
    decode,
};

#[derive(Clone)]
pub struct Store(pub PathBuf);

pub(super) fn encode(scope: &Scope) -> String {
    let mut data = String::from(HEADER);
    for rule in scope.rules() {
        let kind = if rule.mode == Mode::Include { '+' } else { '-' };
        // Item paths cannot contain tabs, line breaks, or invalid UTF-16.
        writeln!(
            data,
            "{kind}\t{}\t{}",
            rule.folder.stamp(),
            rule.folder.path().display()
        )
        .unwrap();
    }
    data
}

pub(super) fn decode(data: &[u8]) -> io::Result<Scope> {
    let invalid = ErrorKind::InvalidData;
    let text = std::str::from_utf8(data).map_err(|_| invalid)?;
    let mut scope = Scope::default();
    for row in text.strip_prefix(HEADER).ok_or(invalid)?.lines() {
        let mut parts = row.split('\t');
        let mode = match parts.next() {
            Some("+") => Mode::Include,
            Some("-") => Mode::Exclude,
            _ => return Err(invalid.into()),
        };
        let stamp = parts.next().ok_or(invalid)?;
        let path = Path::new(parts.next().ok_or(invalid)?);
        let folder = Item::from_request(path, stamp).ok_or(invalid)?;
        scope.add(mode, folder).map_err(|_| invalid)?;
    }
    if encode(&scope) != text {
        return Err(invalid.into());
    }
    Ok(scope)
}

impl Store {
    pub fn load(&self) -> io::Result<Scope> {
        FILE.load(&self.0)
    }

    pub fn save(&self, previous: &Scope, next: &Scope) -> io::Result<()> {
        FILE.save(&self.0, previous, next)
    }
}
