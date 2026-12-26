//! How a folder is shown: the order of its files, in a table or as pictures.
//! What somebody chose for a folder also holds for all folders in it.
use super::{Column, Sort};
use crate::storage::{PrivateStore, Saved, Shared};
use std::{
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// So many folders are kept, the ones that were changed last.
const LIMIT: usize = 300;
const HEADER: &str = "new_win.looks.v1";
const COLUMNS: [(Column, &str); 6] = [
    (Column::Name, "name"),
    (Column::Kind, "kind"),
    (Column::Size, "size"),
    (Column::Modified, "modified"),
    (Column::Label, "label"),
    (Column::Created, "created"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub sort: Sort,
    pub gallery: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Looks(Vec<(PathBuf, Look)>);

impl Saved for Looks {
    const FILE: PrivateStore<Self> = PrivateStore {
        name: "looks.v1",
        lock: "looks.lock",
        limit: 1024 * 1024,
        encode,
        decode,
    };
}

impl Looks {
    /// That of the folder or of the closest one above it. A whole drive has it
    /// only for itself.
    fn of(&self, folder: &Path) -> Look {
        let above = folder.ancestors().skip(1).filter(|p| p.parent().is_some());
        std::iter::once(folder)
            .chain(above)
            .find_map(|path| self.0.iter().find(|(own, _)| same(own, path)))
            .map_or_default(|(_, look)| *look)
    }

    fn set(&mut self, folder: &Path, look: Look) {
        self.0.retain(|(path, _)| !same(path, folder));
        if self.of(folder) != look {
            self.0.push((folder.to_owned(), look));
            self.0.drain(..self.0.len().saturating_sub(LIMIT));
        }
    }
}

fn same(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

/// No name of a file has a tab or a new line.
fn encode(looks: &Looks) -> String {
    let mut text = format!("{HEADER}\n");
    for (path, Look { sort, gallery }) in &looks.0 {
        let column = COLUMNS.iter().find(|(column, _)| *column == sort.column);
        let column = column.map_or("", |(_, name)| name);
        let order = if sort.descending { "-" } else { "+" };
        let view = if *gallery { "gallery" } else { "list" };
        text += &format!("{column}{order}\t{view}\t{}\n", path.to_string_lossy());
    }
    text
}

fn decode(bytes: &[u8]) -> io::Result<Looks> {
    let line = |line: &str| {
        let mut parts = line.splitn(3, '\t');
        let (sort, view, path) = (parts.next()?, parts.next()?, PathBuf::from(parts.next()?));
        let name = sort.trim_end_matches(['+', '-']);
        let sort = Sort {
            column: COLUMNS.iter().find(|(_, known)| *known == name)?.0,
            descending: sort.ends_with('-'),
        };
        let gallery = view == "gallery";
        path.is_absolute().then_some((path, Look { sort, gallery }))
    };
    let read = |text: &str| {
        let all: Option<Vec<_>> = text.lines().skip(1).map(line).collect();
        let looks = Looks(all.filter(|all| all.len() <= LIMIT)?);
        // Also checks the header and that nothing was left out.
        (encode(&looks) == text).then_some(looks)
    };
    let text = std::str::from_utf8(bytes).ok();
    text.and_then(read).ok_or(ErrorKind::InvalidData.into())
}

/// What is known about the folders of one window. Clones share it.
#[derive(Clone)]
pub struct Store(Arc<Inner>);

struct Inner {
    directory: PathBuf,
    /// The file as it was read last, and the choices that it does not have yet.
    state: Mutex<(Looks, Looks)>,
    /// Workers reach the file one after another. The window never waits here.
    file: Mutex<()>,
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Store {
    pub fn new(directory: PathBuf) -> Self {
        Self(Arc::new(Inner {
            directory,
            state: Mutex::default(),
            file: Mutex::default(),
        }))
    }

    pub fn of(&self, folder: &Path) -> Look {
        let state = lock(&self.0.state);
        let mut now = state.0.clone();
        for (path, look) in &state.1.0 {
            now.set(path, *look);
        }
        now.of(folder)
    }

    /// The choice counts at once. `write` puts it into the file.
    pub fn choose(&self, folder: &Path, look: Look) {
        let new = &mut lock(&self.0.state).1.0;
        new.retain(|(path, _)| !same(path, folder));
        new.push((folder.to_owned(), look));
    }

    /// For a worker. Another window may have written the file.
    pub fn refresh(&self) {
        let _one = lock(&self.0.file);
        // A damaged file says nothing.
        if let Ok(looks) = Looks::FILE.load(&self.0.directory) {
            lock(&self.0.state).0 = looks;
        }
    }

    /// For a worker. After a failure the choices still count in this window.
    pub fn write(&self) -> io::Result<()> {
        let _one = lock(&self.0.file);
        let new = lock(&self.0.state).1.clone();
        let file = Shared::<Looks>::new(self.0.directory.clone());
        let looks = file.change(|looks| {
            for (path, look) in &new.0 {
                looks.set(path, *look);
            }
        })?;
        let mut state = lock(&self.0.state);
        state.0 = looks;
        state.1.0.retain(|choice| !new.0.contains(choice));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(column: Column, descending: bool, gallery: bool) -> Look {
        let sort = Sort { column, descending };
        Look { sort, gallery }
    }

    #[test]
    fn a_folder_gives_its_look_to_the_folders_in_it_but_a_drive_does_not() {
        let mut looks = Looks::default();
        let mut set = |path: &str, look| looks.set(path.as_ref(), look);
        let (dates, pictures) = (
            look(Column::Modified, true, false),
            look(Column::Name, false, true),
        );
        set(r"C:\", look(Column::Size, true, false));
        set(r"C:\Down", dates);
        set(r"C:\Down\Photos", pictures);
        set(r"C:\Down\Names", Look::default());
        set(r"\\server\share\", dates);
        let of = |path: &str| looks.of(path.as_ref());
        assert_eq!(of(r"C:\").sort.column, Column::Size);
        assert_eq!(of(r"C:\Other"), Look::default());
        assert_eq!(of(r"c:\DOWN\a\b"), dates);
        assert_eq!(of(r"C:\Down\Photos\2026"), pictures);
        assert_eq!(of(r"C:\Down\Names\a"), Look::default());
        assert_eq!(of(r"\\server\share\a"), Look::default());
        assert_eq!(decode(encode(&looks).as_bytes()).unwrap(), looks);

        // What a folder would have anyway takes no place.
        looks.set(r"C:\Down\Names".as_ref(), dates);
        looks.set(r"C:\Down\Photos".as_ref(), dates);
        assert_eq!(looks.0.len(), 3);
        for n in 0..LIMIT {
            looks.set(format!(r"D:\{n}").as_ref(), pictures);
        }
        assert_eq!(looks.0.len(), LIMIT);
        assert_eq!(looks.of(r"C:\Down".as_ref()), Look::default());
    }

    #[test]
    fn a_choice_is_kept_for_other_windows_and_a_damaged_file_starts_again() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-looks-{}", std::process::id()));
        let (store, other) = (Store::new(root.clone()), Store::new(root.clone()));
        let (first, second) = (Path::new(r"C:\Тека 🧭"), Path::new(r"C:\b"));
        let labels = look(Column::Label, false, true);
        let kinds = look(Column::Kind, true, false);
        store.choose(first, kinds);
        store.choose(first, labels);
        assert_eq!(store.of(first), labels);
        store.write()?;
        other.choose(second, kinds);
        other.write()?;
        assert_eq!((other.of(first), other.of(second)), (labels, kinds));
        assert_eq!(store.of(second), Look::default());
        store.refresh();
        assert_eq!((store.of(first), store.of(second)), (labels, kinds));

        std::fs::write(root.join(Looks::FILE.name), "damaged")?;
        store.refresh();
        assert_eq!(store.of(second), kinds);
        store.choose(first, kinds);
        store.write()?;
        other.refresh();
        assert_eq!(
            (other.of(first), other.of(second)),
            (kinds, Look::default())
        );
        for bad in [
            "name+\tlist\ta",
            "names+\tlist\tC:\\a",
            "name\tlist\tC:\\a",
            "name+\ttable\tC:\\a",
            "name+\tC:\\a",
        ] {
            assert!(
                decode(format!("{HEADER}\n{bad}\n").as_bytes()).is_err(),
                "{bad}"
            );
        }
        std::fs::remove_dir_all(root)
    }
}
