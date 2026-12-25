//! New names for several items of one folder. The names are planned first and
//! nothing changes until every one of them is good. Then the items are renamed
//! one by one, and an item that is already there is never replaced.
use super::{
    operations::{Source, file_name},
    transfer,
    undo::{Step, Undo, bytes, stamp},
};
use crate::{
    files::{FolderOrigin, labels::Shift},
    native::archive,
};
use std::{
    collections::{HashMap, HashSet},
    io,
    path::Path,
};

/// Stands for the number in a pattern.
pub const NUMBER: &str = "[NN]";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ending {
    #[default]
    Keep,
    Lower,
    Upper,
}

#[derive(Clone, Copy, Debug)]
pub struct Pattern<'a> {
    pub text: &'a str,
    pub start: u32,
    pub ending: Ending,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Empty,
    /// Windows does not allow it.
    Invalid,
    /// It means a device, like CON.
    Reserved,
    /// Another chosen item would have it too.
    Same,
    /// Another item of the folder has it.
    Taken,
    /// The items would have to change names with each other.
    Circle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
    pub name: String,
    pub fault: Option<Fault>,
}

/// How names are compared in a folder.
pub fn key(name: &str) -> String {
    name.to_lowercase()
}

/// The part before the extension. A folder has none.
fn stem(name: &str, folder: bool) -> &str {
    if folder {
        return name;
    }
    let plain = || name.rfind('.').filter(|&at| at > 0).map(|at| &name[..at]);
    archive::stem(name).or_else(plain).unwrap_or(name)
}

/// What the names have in common, with a number after it.
pub fn suggestion(items: &[(String, bool)]) -> String {
    let mut stems = items.iter().map(|(name, folder)| stem(name, *folder));
    let first = stems.next().unwrap_or_default();
    let common = stems.fold(first, |common, stem| {
        let same = common.char_indices().zip(stem.chars());
        let end = same.take_while(|((_, a), b)| a == b).last();
        &common[..end.map_or(0, |((at, c), _)| at + c.len_utf8())]
    });
    let cut = match common.rfind(['_', '-', ' ']) {
        Some(at) => &common[..=at],
        None => common.trim_end_matches(|c: char| c.is_ascii_digit()),
    };
    let base = if cut.trim().is_empty() { first } else { cut };
    numbered(base)
}

/// The pattern with a number at its end.
pub fn numbered(text: &str) -> String {
    let between = if text.is_empty() || text.ends_with(['_', '-', ' ']) {
        ""
    } else {
        "_"
    };
    format!("{text}{between}{NUMBER}")
}

/// `taken` holds the keys of all other names in the folder.
pub fn plan(items: &[(String, bool)], pattern: Pattern, taken: &HashSet<String>) -> Vec<Planned> {
    let text = pattern.text.trim();
    let mut plan: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(n, (old, folder))| {
            let number = format!("{:02}", u64::from(pattern.start) + n as u64);
            let ending = &old[stem(old, *folder).len()..];
            let ending = match pattern.ending {
                Ending::Keep => ending.to_owned(),
                Ending::Lower => ending.to_lowercase(),
                Ending::Upper => ending.to_uppercase(),
            };
            let full = text.replace(NUMBER, &number).replace("[nn]", &number) + &ending;
            // Windows would quietly drop dots and spaces at the end.
            let name = file_name(&full).unwrap_or(&full).to_owned();
            let fault = if text.is_empty() {
                Some(Fault::Empty)
            } else if file_name(&full).is_none() {
                Some(Fault::Invalid)
            } else if transfer::device(&name) {
                Some(Fault::Reserved)
            } else if taken.contains(&key(&name)) {
                Some(Fault::Taken)
            } else {
                None
            };
            Planned { name, fault }
        })
        .collect();
    let mut count = HashMap::new();
    for row in &plan {
        *count.entry(key(&row.name)).or_insert(0) += 1;
    }
    for row in &mut plan {
        if row.fault.is_none() && count[&key(&row.name)] > 1 {
            row.fault = Some(Fault::Same);
        }
    }
    if plan.iter().all(|row| row.fault.is_none()) {
        let old: Vec<_> = items.iter().map(|(name, _)| &**name).collect();
        let new: Vec<_> = plan.iter().map(|row| &*row.name).collect();
        if let Err(circle) = order(&old, &new) {
            for n in circle {
                plan[n].fault = Some(Fault::Circle);
            }
        }
    }
    plan
}

/// An item can take the name of another one only after that one has left it.
/// The new names are all different. Err holds the items that wait in a circle.
fn order(old: &[&str], new: &[&str]) -> Result<Vec<usize>, Vec<usize>> {
    let places: HashMap<_, _> = old.iter().enumerate().map(|(n, s)| (key(s), n)).collect();
    let before = |n: usize| places.get(&key(new[n])).copied().filter(|&m| m != n);
    let mut placed = vec![false; old.len()];
    let mut order = Vec::with_capacity(old.len());
    for n in 0..old.len() {
        let mut chain = Vec::new();
        let mut next = Some(n);
        while let Some(m) = next.filter(|&m| !placed[m]) {
            placed[m] = true;
            chain.push(m);
            next = before(m);
            // Nothing else can lead into a circle but the item it began with.
            if next == Some(n) {
                return Err(chain);
            }
        }
        order.extend(chain.into_iter().rev());
    }
    Ok(order)
}

/// What happened to the items.
#[derive(Debug, Default)]
pub struct Report {
    pub renamed: usize,
    /// The old names of the others.
    pub failed: Vec<(String, io::Error)>,
}

/// Windows wraps its own code into a longer one, which has no kind.
fn plain(error: io::Error) -> io::Error {
    match error.raw_os_error() {
        Some(code) if code as u32 >> 16 == 0x8007 => io::Error::from_raw_os_error(code & 0xffff),
        _ => error,
    }
}

/// Everything is checked again first. When something is wrong by then, nothing
/// is renamed. Later one failure does not stop the others. Runs on a worker.
pub fn rename(folder: &Path, sources: &[Source], names: &[String]) -> (Report, Undo) {
    let (mut report, mut undo) = (Report::default(), Undo::default());
    let old: Vec<_> = sources
        .iter()
        .map(|source| source.path().file_name().unwrap_or_default())
        .map(|name| name.to_string_lossy())
        .collect();
    let leaving: HashSet<_> = old.iter().map(|name| key(name)).collect();
    for (n, source) in sources.iter().enumerate() {
        let there = || folder.join(&names[n]).symlink_metadata().is_ok();
        let result = if let Err(error) = source.verify() {
            Err(error)
        } else if source.path().parent() != Some(folder) || file_name(&names[n]).is_none() {
            Err(io::ErrorKind::InvalidInput.into())
        } else if !leaving.contains(&key(&names[n])) && there() {
            Err(io::ErrorKind::AlreadyExists.into())
        } else {
            Ok(())
        };
        if let Err(error) = result {
            report.failed.push((old[n].to_string(), error));
        }
    }
    let old: Vec<_> = old.iter().map(|name| &**name).collect();
    let new: Vec<_> = names.iter().map(String::as_str).collect();
    let order = match order(&old, &new) {
        Ok(order) if report.failed.is_empty() => order,
        Ok(_) => return (report, undo),
        Err(circle) => {
            for n in circle {
                let error = io::ErrorKind::AlreadyExists.into();
                report.failed.push((old[n].to_owned(), error));
            }
            return (report, undo);
        }
    };
    let follows = matches!(FolderOrigin::read(folder), FolderOrigin::Local(_));
    for n in order {
        let from = sources[n].path();
        if old[n] == names[n] {
            report.renamed += 1;
            continue;
        }
        let to = folder.join(&names[n]);
        let before = stamp(from);
        let result = sources[n]
            .verify()
            .and_then(|()| transfer::rename(from, &to, false, true));
        let after = stamp(&to);
        // A network can lose the answer after the work was done.
        let same = matches!((&before, &after), (Ok(a), Ok(b)) if a == b);
        if let Err(error) = result
            && !(same && from.symlink_metadata().is_err())
        {
            report.failed.push((old[n].to_owned(), plain(error)));
            continue;
        }
        report.renamed += 1;
        let Ok(stamp) = after else {
            undo.incomplete = true;
            continue;
        };
        if follows && let Some(before) = before.ok().filter(|id| *id != stamp) {
            undo.shifts.push(Shift {
                from: Some(bytes(before)),
                to: bytes(stamp),
            });
        }
        undo.steps.push(Step::Moved {
            now: to,
            stamp,
            back: from.to_owned(),
        });
    }
    (report, undo)
}

#[cfg(test)]
mod tests;
