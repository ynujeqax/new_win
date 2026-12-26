//! Change files through the Windows shell. It shows its own progress, asks
//! about conflicts, uses the Recycle Bin and reports what it did for undo.
use super::{
    undo::{Journal, Sink, Undo},
    *,
};
use crate::{native::local::Listed, start::paths::Item};
use std::{io, path::Path, rc::Rc};
use windows::{
    Win32::System::Com::{CLSCTX_ALL, CoCreateInstance},
    core::{HRESULT, HSTRING},
};

const CANCELLED: HRESULT = HRESULT(0x8027_0000_u32 as i32);

#[derive(Clone, Debug)]
pub enum Source {
    Listed(Listed),
    Found(Item),
    /// Chosen in another window and passed through the clipboard.
    Named(PathBuf),
}

impl Source {
    pub fn path(&self) -> &Path {
        match self {
            Self::Listed(item) => item.path(),
            Self::Found(item) => item.path(),
            Self::Named(path) => path,
        }
    }

    pub(super) fn verify(&self) -> io::Result<()> {
        match self {
            Self::Listed(item) => item.verify(),
            Self::Found(item) => item.verify().map_err(|_| io::ErrorKind::InvalidData.into()),
            Self::Named(path) if path.is_absolute() => path.symlink_metadata().map(drop),
            Self::Named(_) => Err(io::ErrorKind::InvalidInput.into()),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Change {
    Copy(PathBuf),
    Move(PathBuf),
    Rename(String),
    Recycle,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// The user cancelled it or skipped some of the items.
    Partial,
}

/// A name Windows accepts, or nothing. Trailing dots and spaces would be
/// dropped silently.
pub fn file_name(name: &str) -> Option<&str> {
    let name = name.trim_start().trim_end_matches([' ', '.']);
    let valid = !name.is_empty()
        && name.encode_utf16().count() <= 255
        && !name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
        && !name.chars().any(char::is_control);
    valid.then_some(name)
}

pub(super) fn same_folder(path: &Path, folder: &Path) -> bool {
    path.parent()
        .is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(folder.as_os_str()))
}

pub(super) fn shell_item(path: &Path) -> Result<IShellItem> {
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None) }
}

/// The user cancelled the operation or skipped some of its items.
pub(super) fn stopped(work: &IFileOperation, result: &Result<()>) -> Result<bool> {
    let aborted = unsafe { work.GetAnyOperationsAborted()? }.as_bool();
    Ok(aborted || result.as_ref().is_err_and(|e| e.code() == CANCELLED))
}

/// Every source is checked before the first one changes. Runs on a worker,
/// because Windows keeps its dialogs on the calling thread. What was done
/// before an error can be undone as well.
pub fn change(sources: &[Source], change: &Change) -> (io::Result<Outcome>, Undo) {
    for source in sources {
        if let Err(error) = source.verify() {
            return (Err(error), Undo::default());
        }
    }
    let sources: Vec<&Path> = sources
        .iter()
        .map(Source::path)
        .filter(|path| !matches!(change, Change::Move(to) if same_folder(path, to)))
        .collect();
    if sources.is_empty() {
        return (Ok(Outcome::Done), Undo::default());
    }
    let destination = match change {
        Change::Copy(to) | Change::Move(to) => Some(to.as_path()),
        _ => None,
    };
    if let (Change::Recycle | Change::Delete, [path]) = (change, &sources[..])
        && let Some(error) = in_use(path)
    {
        return (Err(error), Undo::default());
    }
    let journal = Journal::new(&sources, destination);
    let result = perform(sources, change, journal.clone());
    (result, journal.take())
}

/// Why another program keeps this file from being removed. Windows asks about
/// folders and groups itself, because a part of them can still be removed.
fn in_use(path: &Path) -> Option<io::Error> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{DELETE, FILE_FLAG_OPEN_REPARSE_POINT};
    if path.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    // By default the file is shared with everyone.
    let opened = std::fs::File::options()
        .access_mode(DELETE.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path);
    opened.err().filter(shared_badly)
}

/// Whether this very file is still kept. An error means that it is another
/// file now, or that it is gone.
pub fn kept(source: &Source) -> io::Result<bool> {
    source.verify()?;
    Ok(in_use(source.path()).is_some())
}

/// Sharing and lock violations.
pub fn shared_badly(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(32 | 33))
}

/// The progress window of Windows takes the focus even when the work ends
/// before it can be seen, so only work that can last has one. Questions and
/// errors are shown in any case.
pub(super) fn progress(lasting: bool) -> FILEOPERATION_FLAGS {
    // Tests must not disturb the person at the computer.
    if lasting && !cfg!(test) {
        FILEOPERATION_FLAGS(0)
    } else {
        FOF_SILENT
    }
}

/// Deleting some files is quick, a folder can hold any number of them.
pub(super) fn many(items: usize, folders: bool) -> bool {
    folders || items > 100
}

/// Only then the contents have to be copied.
pub(super) fn other_drive(a: &Path, b: &Path) -> bool {
    let drive = |path: &Path| {
        path.components()
            .next()
            .map(|c| c.as_os_str().to_ascii_lowercase())
    };
    drive(a) != drive(b)
}

fn empty(folder: &Path) -> bool {
    std::fs::read_dir(folder).is_ok_and(|mut items| items.next().is_none())
}

fn perform(sources: Vec<&Path>, change: &Change, journal: Rc<Journal>) -> io::Result<Outcome> {
    let _sta = Apartment::enter()?;
    unsafe {
        let work: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        let mut flags = FOF_NOCONFIRMMKDIR;
        flags |= match change {
            Change::Copy(to) if sources.iter().any(|path| same_folder(path, to)) => {
                FOF_ALLOWUNDO | FOF_RENAMEONCOLLISION
            }
            Change::Recycle => FOF_ALLOWUNDO | FOF_WANTNUKEWARNING | FOFX_RECYCLEONDELETE,
            // The caller has asked, and names exactly what goes.
            Change::Delete => FOF_NOCONFIRMATION,
            // Two files from different folders can have one name, and in an
            // empty folder only they can meet. Both of them have to stay.
            Change::Move(to) if empty(to) => FOF_ALLOWUNDO | FOF_RENAMEONCOLLISION,
            _ => FOF_ALLOWUNDO,
        };
        flags |= progress(match change {
            Change::Copy(_) | Change::Move(_) => true,
            Change::Delete => many(sources.len(), sources.iter().any(|path| path.is_dir())),
            // These only change where a name is kept.
            _ => false,
        });
        work.SetOperationFlags(flags)?;
        let sink: IFileOperationProgressSink = Sink(journal).into();
        work.Advise(&sink)?;
        let destination = match change {
            Change::Copy(to) | Change::Move(to) => Some(shell_item(to)?),
            _ => None,
        };
        for path in sources {
            let item = shell_item(path)?;
            match (change, &destination) {
                (Change::Copy(_), Some(to)) => work.CopyItem(&item, to, None, None)?,
                (Change::Move(_), Some(to)) => work.MoveItem(&item, to, None, None)?,
                (Change::Rename(name), _) => work.RenameItem(&item, &HSTRING::from(name), None)?,
                _ => work.DeleteItem(&item, None)?,
            }
        }
        let result = work.PerformOperations();
        if stopped(&work, &result)? {
            return Ok(Outcome::Partial);
        }
        result?;
    }
    Ok(Outcome::Done)
}

/// Moves the items into a new folder with this or a similar name, which is
/// returned unless not one of them could go there.
pub fn gather(
    sources: &[Source],
    parent: &Path,
    name: &str,
) -> (io::Result<Outcome>, Option<String>, Undo) {
    let name = match create_folder(parent, name) {
        Ok(name) => name,
        Err(error) => return (Err(error), None, Undo::default()),
    };
    let folder = parent.join(&name);
    let (result, moved) = change(sources, &Change::Move(folder.clone()));
    if moved.is_empty() {
        // Only an empty folder can go this way.
        let _ = std::fs::remove_dir(&folder);
        let left = folder.is_dir().then_some(name);
        return (result, left, moved);
    }
    // Undoing starts from the last step, so the folder is empty when it goes.
    let mut undo = Undo::created(folder);
    undo.steps.extend(moved.steps);
    undo.incomplete |= moved.incomplete;
    undo.shifts = moved.shifts;
    (result, Some(name), undo)
}

/// Creates an empty folder with the first free name.
pub fn create_folder(parent: &Path, name: &str) -> io::Result<String> {
    for n in 1..10_000 {
        let name = match n {
            1 => name.to_owned(),
            n => format!("{name} ({n})"),
        };
        match std::fs::create_dir(parent.join(&name)) {
            Ok(()) => return Ok(name),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn only_lasting_work_shows_a_window() {
        let other = |a, b| other_drive(Path::new(a), Path::new(b));
        assert!(!other(r"C:\a\b", r"c:\d") && !other(r"\\s\one\a", r"\\S\ONE\b"));
        assert!(other(r"C:\a", r"D:\a") && other(r"\\s\one\a", r"\\s\two\a"));
        assert!(!many(3, false) && many(1, true) && many(101, false));
        assert_eq!(progress(true), FOF_SILENT);
    }

    #[test]
    fn a_file_that_another_program_keeps_is_not_removed() -> io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let path = std::env::temp_dir().join(format!("nw-in-use-{}.txt", std::process::id()));
        fs::write(&path, "kept")?;
        // Readable by everyone, but nobody can remove it.
        let held = fs::File::options().read(true).share_mode(1).open(&path)?;
        let source = [Source::Named(path.clone())];
        for action in [Change::Recycle, Change::Delete] {
            let (result, undo) = change(&source, &action);
            assert!(shared_badly(&result.unwrap_err()));
            assert!(undo.is_empty() && !undo.incomplete);
        }
        assert!(kept(&source[0])?);
        assert_eq!(fs::read_to_string(&path)?, "kept");
        drop(held);
        assert!(!kept(&source[0])?);
        fs::remove_file(path)?;
        assert!(kept(&source[0]).is_err());
        Ok(())
    }

    #[test]
    fn items_go_into_a_new_folder_and_come_back_from_it() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-gather-{}", std::process::id()));
        let _swept = super::super::bin::Swept::new(&root);
        fs::create_dir_all(root.join("New"))?;
        fs::create_dir(root.join("sub"))?;
        fs::write(root.join("a.txt"), "a")?;
        let sources = ["a.txt", "sub"].map(|name| Source::Named(root.join(name)));
        let (result, name, undo) = gather(&sources, &root, "New");
        assert_eq!((result?, name.as_deref()), (Outcome::Done, Some("New (2)")));
        assert_eq!(fs::read_to_string(root.join(r"New (2)\a.txt"))?, "a");
        assert!(root.join(r"New (2)\sub").is_dir() && !root.join("a.txt").exists());
        assert_eq!(super::super::undo::undo(&undo).0?, Outcome::Done);
        assert!(root.join("a.txt").exists() && root.join("sub").is_dir());
        assert!(!root.join("New (2)").exists());

        // Files with one name from different folders do not replace each other.
        fs::write(root.join(r"sub\a.txt"), "other")?;
        let sources = ["a.txt", r"sub\a.txt"].map(|name| Source::Named(root.join(name)));
        let (result, _, undo) = gather(&sources, &root, "New");
        assert_eq!((result?, undo.len()), (Outcome::Done, 3));
        let mut texts: Vec<_> = fs::read_dir(root.join("New (2)"))?
            .map(|item| fs::read_to_string(item.unwrap().path()).unwrap())
            .collect();
        texts.sort();
        assert_eq!(texts, ["a", "other"]);
        assert_eq!(super::super::undo::undo(&undo).0?, Outcome::Done);
        assert_eq!(fs::read_to_string(root.join("a.txt"))?, "a");
        assert_eq!(fs::read_to_string(root.join(r"sub\a.txt"))?, "other");

        // An empty folder does not stay when nothing could be moved.
        let missing = [Source::Named(root.join("absent.txt"))];
        let (result, name, undo) = gather(&missing, &root, "New");
        assert!(result.is_err() && name.is_none() && undo.is_empty());
        assert!(!root.join("New (2)").exists());
        fs::remove_dir_all(root)
    }

    #[test]
    fn changes_in_a_deep_folder_can_be_taken_back() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-deep-{}", std::process::id()));
        let deep = (0..8).fold(root.clone(), |at, _| at.join("d".repeat(40)));
        let (file, sub) = (deep.join("a.txt"), deep.join("sub"));
        fs::create_dir_all(&sub)?;
        fs::write(&file, "a")?;
        let source = [Source::Named(file.clone())];
        for (act, new) in [
            (Change::Rename("b.txt".into()), deep.join("b.txt")),
            (Change::Move(sub.clone()), sub.join("a.txt")),
            (Change::Copy(sub.clone()), sub.join("a.txt")),
        ] {
            let (result, undo) = change(&source, &act);
            assert_eq!((result?, undo.len()), (Outcome::Done, 1), "{act:?}");
            assert!(new.exists() && !undo.incomplete);
            if matches!(act, Change::Copy(_)) {
                // The bin does not take such a long name, so Windows would ask.
                continue;
            }
            assert_eq!(super::super::undo::undo(&undo).0?, Outcome::Done);
            assert!(file.exists() && !new.exists(), "{act:?}");
        }
        fs::remove_dir_all(root)
    }

    #[test]
    fn names_that_windows_rejects_or_rewrites_are_not_used() {
        assert_eq!(file_name(" звіт.txt "), Some("звіт.txt"));
        assert_eq!(file_name("name. ."), Some("name"));
        for bad in ["", " ", "..", r"..\up", "a/b", "a:b", "what?", "a\nb"] {
            assert_eq!(file_name(bad), None, "{bad:?}");
        }
        assert!(file_name(&"a".repeat(256)).is_none());
    }

    #[test]
    fn copies_moves_and_renames_only_the_given_files() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-operations-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        fs::create_dir_all(&a)?;
        fs::create_dir_all(&b)?;
        fs::write(a.join("one.txt"), "one")?;
        fs::write(a.join("two.txt"), "two")?;
        let one = [Source::Named(a.join("one.txt"))];

        assert_eq!(change(&one, &Change::Copy(b.clone())).0?, Outcome::Done);
        assert_eq!(fs::read_to_string(b.join("one.txt"))?, "one");
        change(&one, &Change::Copy(a.clone())).0?;
        assert_eq!(fs::read_dir(&a)?.count(), 3);

        // Moving into its own folder must not ask or fail.
        assert_eq!(change(&one, &Change::Move(a.clone())).0?, Outcome::Done);
        assert!(a.join("one.txt").exists());
        change(&one, &Change::Rename("три.txt".into())).0?;
        assert_eq!(fs::read_to_string(a.join("три.txt"))?, "one");

        let missing = [
            Source::Named(a.join("two.txt")),
            Source::Named(a.join("absent.txt")),
        ];
        assert!(change(&missing, &Change::Move(b.clone())).0.is_err());
        assert!(a.join("two.txt").exists());

        assert_eq!(create_folder(&b, "New")?, "New");
        assert_eq!(create_folder(&b, "New")?, "New (2)");
        fs::remove_dir_all(root)
    }
}
