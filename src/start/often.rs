//! How many times programs were opened from Start. Of two that fit the typed
//! words equally well the one that is opened more often stands first. The words
//! themselves are never here, and nothing is kept when Windows may not count.
use super::App;
use crate::{
    native::machine::counts_launches,
    storage::{PrivateStore, Saved, Shared},
};
use std::{
    io::{self, ErrorKind},
    path::Path,
};

/// So many programs are kept, the last ones, and only those with a usual ID.
const MOST: usize = 200;
const LONGEST: usize = 1024;
/// A number that gets here halves all of them. So old habits are forgotten.
const FULL: u32 = 64;

/// The program that was opened last stands first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Often(Vec<(String, u32)>);

const HEADER: &str = "new_win.often.v1";

impl Saved for Often {
    const FILE: PrivateStore<Self> = PrivateStore {
        name: "often.v1",
        lock: "often.lock",
        limit: 256 * 1024,
        encode,
        decode,
    };
}

/// An ID has no control characters, see `App::valid`.
fn encode(data: &Often) -> String {
    let lines = data.0.iter().map(|(id, count)| format!("{count}\t{id}\n"));
    format!("{HEADER}\n{}", lines.collect::<String>())
}

fn decode(bytes: &[u8]) -> io::Result<Often> {
    let read = |text: &str| {
        let line = |line: &str| {
            let (count, id) = line.split_once('\t')?;
            let count = count.parse().ok().filter(|n| (1..FULL).contains(n))?;
            (!id.is_empty()).then(|| (id.to_owned(), count))
        };
        let often = Often(text.lines().skip(1).map(line).collect::<Option<_>>()?);
        // Also checks the header and that nothing was left out.
        (often.0.len() <= MOST && encode(&often) == text).then_some(often)
    };
    let text = std::str::from_utf8(bytes).ok();
    text.and_then(read).ok_or(ErrorKind::InvalidData.into())
}

impl Often {
    pub fn count(&self, app: &App) -> u32 {
        let known = self.0.iter().find(|(id, _)| *id == app.id);
        known.map_or(0, |(_, count)| *count)
    }

    pub(super) fn add(&mut self, app: &App) {
        let count = self.count(app) + 1;
        self.0.retain(|(id, _)| *id != app.id);
        self.0.insert(0, (app.id.clone(), count));
        if count == FULL {
            self.0.retain_mut(|(_, count)| {
                *count /= 2;
                *count > 0
            });
        }
        self.0.truncate(MOST);
    }
}

/// Without the numbers everything is found all the same.
pub fn load(directory: &Path) -> Often {
    let known = counts_launches().then(|| Often::FILE.load(directory).ok());
    known.flatten().unwrap_or_default()
}

/// For a worker, after the program was opened.
pub fn record(directory: &Path, app: &App) -> io::Result<()> {
    let file = Shared::<Often>::new(directory.to_owned());
    if !counts_launches() {
        return file.clear(Often::default()).map(drop);
    }
    // The others are not found among the programs of Windows.
    if app.id.len() > LONGEST || app.folder().is_some() || app.command().is_some() {
        return Ok(());
    }
    file.change(|often| often.add(app)).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str) -> App {
        App {
            id: id.into(),
            name: id.into(),
        }
    }

    #[test]
    fn what_is_opened_is_counted_and_old_habits_fade() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-often-{}", std::process::id()));
        assert_eq!(load(&root), Often::default());
        for id in ["a", "Блокнот", "a"] {
            record(&root, &app(id))?;
        }
        record(&root, &app(&"x".repeat(LONGEST + 1)))?;
        record(&root, &App::for_folder(Path::new(r"C:\Demo")).unwrap())?;
        let often = load(&root);
        assert_eq!(often.0, [("a".into(), 2), ("Блокнот".into(), 1)]);
        std::fs::write(root.join(Often::FILE.name), "damaged")?;
        assert_eq!(load(&root), Often::default());
        record(&root, &app("b"))?;
        assert_eq!(load(&root).0, [("b".into(), 1)]);
        std::fs::remove_dir_all(root)?;

        let mut often = often;
        for _ in 2..FULL {
            often.add(&app("a"));
        }
        assert_eq!(often.0, [("a".into(), FULL / 2)]);
        for n in 0..MOST {
            often.add(&app(&n.to_string()));
        }
        assert_eq!((often.0.len(), often.count(&app("a"))), (MOST, 0));
        for line in ["0\ta", "64\ta", "1\t", "1", "01\ta"] {
            let text = format!("{HEADER}\n{line}\n");
            assert!(decode(text.as_bytes()).is_err(), "{line}");
        }
        Ok(())
    }
}
