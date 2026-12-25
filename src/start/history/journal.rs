use super::{Edit, History, Ticket};
use crate::{
    native::account,
    storage::{acquire, replace},
};
use std::{
    fs::File,
    io::{self, ErrorKind, Read},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

const NAME: &str = "search.v1";
const LOCK: &str = "search.lock";
const MAX_BYTES: u64 = 64 * 1024;
#[derive(Clone)]
pub struct Journal(pub PathBuf);

fn now() -> io::Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(io::Error::other)
}

impl Journal {
    fn read(&self) -> io::Result<History> {
        let f = match File::open(self.0.join(NAME)) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(History::default()),
            Err(e) => return Err(e),
        };
        let mut bytes = Vec::new();
        f.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(ErrorKind::InvalidData.into());
        }
        let plain = account::unprotect(&bytes)?;
        History::decode(std::str::from_utf8(&plain).map_err(|_| ErrorKind::InvalidData)?)
    }

    fn write(&self, data: &History) -> io::Result<()> {
        let encrypted = account::protect(data.encode().as_bytes())?;
        replace(&self.0.join(NAME), &encrypted)
    }

    pub fn load(&self) -> io::Result<History> {
        let mut data = self.read()?;
        let count = data.items.len();
        data.expire(now()?);
        if count != data.items.len() {
            // Recheck under the writer lock so expiry cannot resurrect a deleted entry.
            let _lock = acquire(&self.0, LOCK)?;
            data = self.read()?;
            data.expire(now()?);
            self.write(&data)?;
        }
        Ok(data)
    }

    pub fn edit(&self, previous: &History, change: Edit) -> io::Result<History> {
        let _lock = acquire(&self.0, LOCK)?;
        let mut data = self.read()?;
        if data != *previous {
            return Err(ErrorKind::WouldBlock.into());
        }
        data.apply(change)?;
        data.expire(now()?);
        self.write(&data)?;
        Ok(data)
    }

    pub fn record(&self, ticket: Ticket) -> io::Result<()> {
        let _lock = acquire(&self.0, LOCK)?;
        let mut data = self.read()?;
        if data.record(ticket, now()?) {
            self.write(&data)?
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::start::App;
    use std::fs;
    #[test]
    #[ignore = "requires the Windows user DPAPI profile"]
    fn live_private_history_uses_only_disposable_data() -> io::Result<()> {
        let dir =
            std::env::temp_dir().join(format!("nw-history-{}-{}", std::process::id(), now()?));
        fs::create_dir(&dir)?;
        let journal = Journal(dir.clone());
        let off = journal.load()?;
        assert!(!off.enabled());
        assert_eq!(fs::read_dir(&dir)?.count(), 0);
        let on = journal.edit(&off, Edit::Enable(true))?;
        let app = App {
            id: "demo".into(),
            name: "Демонстрація".into(),
        };
        let ticket = || on.ticket("Демонстрація", &app, true).unwrap();
        journal.record(ticket())?;
        let path = dir.join(NAME);
        let bytes = fs::read(&path)?;
        assert!(
            !bytes
                .windows(app.name.len())
                .any(|p| p == app.name.as_bytes())
        );
        let after = Journal(dir.clone()).load()?;
        assert_eq!(after.entries().count(), 1);
        assert!(journal.edit(&on, Edit::Clear).is_err());
        let cleared = journal.edit(&after, Edit::Clear)?;
        journal.record(ticket())?;
        assert_eq!(journal.load()?.entries().count(), 0);
        assert!(cleared.enabled());
        fs::write(&path, b"truncated")?;
        assert!(journal.load().is_err());
        assert!(journal.edit(&cleared, Edit::Enable(false)).is_err());
        assert_eq!(fs::read(&path)?, b"truncated");
        fs::remove_file(path)?;
        fs::remove_file(dir.join(LOCK))?;
        fs::remove_dir(dir)
    }
}
