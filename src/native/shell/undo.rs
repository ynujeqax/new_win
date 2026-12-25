//! Take back the last change to files. Windows reports what it really did, so
//! only confirmed results are recorded, each with the identity of its file.
use super::{
    operations::{Outcome, other_drive, progress, shell_item, stopped},
    *,
};
use crate::files::{
    FolderOrigin,
    labels::{Shift, key as identity},
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    fs::File,
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::*,
        System::Com::{CLSCTX_ALL, CoCreateInstance},
    },
    core::{HRESULT, HSTRING, Ref, implement},
};

pub(super) type Stamp = (u64, [u8; 16]);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// Renamed or moved from `back` to `now`.
    Moved {
        now: PathBuf,
        stamp: Stamp,
        back: PathBuf,
    },
    /// A copy that did not exist before.
    Created { path: PathBuf, stamp: Stamp },
    /// In the Recycle Bin under a name that Windows chose.
    Recycled { bin: PathBuf, back: PathBuf },
}

/// What an operation did to all of its items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Moved,
    Renamed,
    Created,
    Recycled,
}

/// One finished operation.
#[derive(Debug, Default)]
pub struct Undo {
    pub(super) steps: Vec<Step>,
    /// Some items were deleted for good or went into something that was there.
    pub incomplete: bool,
    /// Which objects became which, for data that is kept by identity.
    pub shifts: Vec<Shift>,
}

impl Undo {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// None if there is nothing to take back or the items differ.
    pub fn kind(&self) -> Option<Kind> {
        let mut kinds = self.steps.iter().map(|step| match step {
            Step::Moved { now, back, .. } if now.parent() == back.parent() => Kind::Renamed,
            Step::Moved { .. } => Kind::Moved,
            Step::Created { .. } => Kind::Created,
            Step::Recycled { .. } => Kind::Recycled,
        });
        let first = kinds.next()?;
        kinds.all(|kind| kind == first).then_some(first)
    }

    pub fn len(&self) -> usize {
        self.steps.len()
    }

    /// The old place of the first item and how many there are, if all of them
    /// are in the Recycle Bin.
    pub fn recycled(&self) -> Option<(&Path, usize)> {
        let mut first = None;
        for step in &self.steps {
            let Step::Recycled { back, .. } = step else {
                return None;
            };
            first.get_or_insert(back.as_path());
        }
        first.map(|path| (path, self.steps.len()))
    }

    /// The only item that was made.
    pub fn created_one(&self) -> Option<&Path> {
        match &self.steps[..] {
            [Step::Created { path, .. }] => Some(path),
            _ => None,
        }
    }

    /// What can be taken back again after `result` of the first try. An item
    /// that is gone or another one now would only stop everything each time.
    pub fn again(mut self, result: &io::Result<Outcome>) -> Option<Self> {
        match result {
            Ok(Outcome::Done) => return None,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                ) =>
            {
                return None;
            }
            _ => {}
        }
        self.steps.retain(|step| match step {
            Step::Moved { now, stamp, .. } | Step::Created { path: now, stamp } => {
                self::stamp(now).is_ok_and(|there| there == *stamp)
            }
            Step::Recycled { bin, .. } => bin.symlink_metadata().is_ok(),
        });
        (!self.steps.is_empty()).then_some(self)
    }

    /// A folder this program has just created.
    pub fn created(path: PathBuf) -> Self {
        let steps = stamp(&path).map(|stamp| vec![Step::Created { path, stamp }]);
        Self {
            incomplete: steps.is_err(),
            steps: steps.unwrap_or_default(),
            shifts: Vec::new(),
        }
    }
}

pub(super) fn stamp(path: &Path) -> io::Result<Stamp> {
    let file = File::options()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)?;
    let mut info = FILE_ID_INFO::default();
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileIdInfo,
            (&raw mut info).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )?;
    }
    Ok((info.VolumeSerialNumber, info.FileId.Identifier))
}

pub(super) fn bytes((volume, id): Stamp) -> [u8; 24] {
    let mut info = FILE_ID_INFO {
        VolumeSerialNumber: volume,
        ..Default::default()
    };
    info.FileId.Identifier = id;
    identity(info)
}

fn path(item: Ref<IShellItem>) -> Option<PathBuf> {
    path_of(item.as_ref()?)
}

pub(super) fn path_of(item: &IShellItem) -> Option<PathBuf> {
    unsafe {
        let raw = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        take_string(raw).ok().map(Into::into)
    }
}

pub(super) fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// Everything one operation did, collected while it runs.
#[derive(Default)]
pub(super) struct Journal {
    steps: RefCell<Vec<Step>>,
    incomplete: Cell<bool>,
    /// Paths that were there before. Merging into one of them cannot be undone
    /// without touching files that the operation did not create.
    existed: HashSet<String>,
    /// Only results directly in this folder. Windows also reports the contents
    /// of copied folders.
    folder: Option<String>,
    shifts: RefCell<Vec<Shift>>,
    /// Objects on their way to another place.
    leaving: RefCell<HashMap<String, Stamp>>,
    /// Without a stable identity there is nothing to follow.
    follows: bool,
}

impl Journal {
    pub(super) fn new(sources: &[&Path], destination: Option<&Path>) -> Rc<Self> {
        let existed = destination
            .into_iter()
            .flat_map(|to| sources.iter().filter_map(|p| Some(to.join(p.file_name()?))))
            .filter(|p| p.symlink_metadata().is_ok())
            .map(|p| key(&p))
            .collect();
        Rc::new(Self {
            existed,
            folder: destination.map(key),
            follows: destination
                .is_none_or(|to| matches!(FolderOrigin::read(to), FolderOrigin::Local(_))),
            ..Default::default()
        })
    }

    pub(super) fn take(&self) -> Undo {
        Undo {
            steps: self.steps.take(),
            incomplete: self.incomplete.take(),
            shifts: self.shifts.take(),
        }
    }

    fn follow(&self, from: Option<Stamp>, to: Stamp) {
        self.shifts.borrow_mut().push(Shift {
            from: from.map(bytes),
            to: bytes(to),
        });
    }

    fn own(&self, created: &Path) -> bool {
        let here = self
            .folder
            .as_ref()
            .is_none_or(|f| created.parent().is_some_and(|p| key(p) == *f));
        let existed = self.existed.contains(&key(created));
        if here && existed {
            self.incomplete.set(true);
        }
        here && !existed
    }

    fn leaves(&self, item: Ref<IShellItem>) {
        if self.follows
            && let Some(path) = path(item)
            && let Ok(stamp) = stamp(&path)
        {
            self.leaving.borrow_mut().insert(key(&path), stamp);
        }
    }

    fn moved(&self, from: Ref<IShellItem>, to: Ref<IShellItem>, done: HRESULT) {
        let (true, Some(back), Some(now)) = (done.is_ok(), path(from), path(to)) else {
            return;
        };
        let Ok(stamp) = stamp(&now) else { return };
        // A source that could not be removed keeps what belongs to it.
        let left = self.leaving.borrow_mut().remove(&key(&back));
        if self.follows && left != Some(stamp) {
            let gone = left.filter(|id| !self::stamp(&back).is_ok_and(|there| there == *id));
            self.follow(gone, stamp);
        }
        if self.own(&now) {
            self.steps
                .borrow_mut()
                .push(Step::Moved { now, stamp, back });
        }
    }
}

#[implement(IFileOperationProgressSink)]
pub(super) struct Sink(pub(super) Rc<Journal>);

// Windows calls these on the thread that runs the operation.
impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn PostRenameItem(
        &self,
        _: u32,
        item: Ref<IShellItem>,
        _: &PCWSTR,
        done: HRESULT,
        created: Ref<IShellItem>,
    ) -> Result<()> {
        self.0.moved(item, created, done);
        Ok(())
    }

    fn PostMoveItem(
        &self,
        _: u32,
        item: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        done: HRESULT,
        created: Ref<IShellItem>,
    ) -> Result<()> {
        self.0.moved(item, created, done);
        Ok(())
    }

    fn PostCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        done: HRESULT,
        created: Ref<IShellItem>,
    ) -> Result<()> {
        let Some(path) = path(created).filter(|_| done.is_ok()) else {
            return Ok(());
        };
        let own = self.0.own(&path);
        if !own && !self.0.follows {
            return Ok(());
        }
        let Ok(stamp) = stamp(&path) else {
            return Ok(());
        };
        if self.0.follows {
            self.0.follow(None, stamp);
        }
        if own {
            self.0
                .steps
                .borrow_mut()
                .push(Step::Created { path, stamp });
        }
        Ok(())
    }

    fn PostDeleteItem(
        &self,
        _: u32,
        item: Ref<IShellItem>,
        done: HRESULT,
        created: Ref<IShellItem>,
    ) -> Result<()> {
        if done.is_err() || done == COPYENGINE_S_USER_IGNORED {
            return Ok(());
        }
        // Without a new item the file was deleted for good.
        match (path(item), path(created)) {
            (Some(back), Some(bin)) => {
                self.0.steps.borrow_mut().push(Step::Recycled { bin, back });
            }
            _ => self.0.incomplete.set(true),
        }
        Ok(())
    }

    fn StartOperations(&self) -> Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, item: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        self.0.leaves(item);
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _: u32,
        item: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> Result<()> {
        self.0.leaves(item);
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> Result<()> {
        Ok(())
    }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> Result<()> {
        Ok(())
    }
}

/// Nothing changes unless every file is still the one that was recorded and
/// its old place is free. Runs on a worker, like the operation itself.
pub fn undo(change: &Undo) -> (io::Result<Outcome>, Vec<Shift>) {
    let journal = Journal::new(&[], None);
    let result = take_back(change, journal.clone());
    (result, journal.take().shifts)
}

fn take_back(change: &Undo, journal: Rc<Journal>) -> io::Result<Outcome> {
    let steps = &change.steps;
    // Items are taken back from the last one, so it frees its place first.
    let leaves = |id: &Stamp, after: usize| {
        let mut later = steps[after..].iter();
        later.any(|step| matches!(step, Step::Moved { stamp, .. } if stamp == id))
    };
    for (n, step) in steps.iter().enumerate() {
        let (now, known, back) = match step {
            Step::Moved { now, stamp, back } => (now, Some(stamp), Some(back)),
            Step::Created { path, stamp } => (path, Some(stamp), None),
            Step::Recycled { bin, back } => (bin, None, Some(back)),
        };
        let found = stamp(now)?;
        if known.is_some_and(|known| *known != found) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let Some(back) = back else { continue };
        // Changing only the case of a name leaves the same file in its place.
        if stamp(back).is_ok_and(|there| there != found && !leaves(&there, n + 1)) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        if !back.parent().is_some_and(Path::is_dir) {
            return Err(io::ErrorKind::NotFound.into());
        }
    }
    let _sta = Apartment::enter()?;
    let work: IFileOperation = unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_ALL)? };
    let mut queued = false;
    unsafe {
        // A copy can have been edited since. Without a bin Windows asks first.
        let flags = FOF_ALLOWUNDO | FOF_WANTNUKEWARNING | FOFX_RECYCLEONDELETE;
        let lasting = steps
            .iter()
            .any(|step| matches!(step, Step::Moved { now, back, .. } if other_drive(now, back)));
        work.SetOperationFlags(flags | progress(lasting))?;
        let sink: IFileOperationProgressSink = Sink(journal).into();
        work.Advise(&sink)?;
        for step in steps.iter().rev() {
            match step {
                Step::Moved { now, back, .. } => {
                    let name = back.file_name().ok_or(io::ErrorKind::InvalidInput)?;
                    let name = HSTRING::from(name);
                    let item = shell_item(now)?;
                    if now.parent() == back.parent() {
                        work.RenameItem(&item, &name, None)?;
                    } else {
                        let folder = back.parent().ok_or(io::ErrorKind::InvalidInput)?;
                        work.MoveItem(&item, &shell_item(folder)?, &name, None)?;
                    }
                }
                Step::Created { path, .. } => work.DeleteItem(&shell_item(path)?, None)?,
                Step::Recycled { .. } => continue,
            }
            queued = true;
        }
        if queued {
            let result = work.PerformOperations();
            if stopped(&work, &result)? {
                return Ok(Outcome::Partial);
            }
            result?;
        }
    }
    let bins: HashMap<String, &Path> = steps
        .iter()
        .filter_map(|step| match step {
            Step::Recycled { bin, back } => Some((key(bin), &**back)),
            _ => None,
        })
        .collect();
    if !bins.is_empty() {
        let result = restore(bins);
        for step in steps {
            if let Step::Recycled { bin, .. } = step {
                super::bin::forget(bin);
            }
        }
        result?;
    }
    Ok(Outcome::Done)
}

/// Moving the file out by hand would leave its record behind in the bin.
fn restore(mut bins: HashMap<String, &Path>) -> io::Result<()> {
    unsafe {
        let folder: IShellItem =
            SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        while !bins.is_empty() {
            let mut slot = [None];
            let mut count = 0;
            items.Next(&mut slot, Some(&mut count))?;
            let Some(item) = slot[0].take() else { break };
            if let Some(back) = path_of(&item).and_then(|p| bins.remove(&key(&p))) {
                super::bin::undelete(&item, back)?;
            }
        }
    }
    if bins.is_empty() {
        Ok(())
    } else {
        Err(io::ErrorKind::NotFound.into())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::operations::{Change, Source, change},
        *,
    };
    use std::fs;

    fn run(sources: &[&Path], action: Change) -> Undo {
        let sources: Vec<_> = sources
            .iter()
            .map(|p| Source::Named(p.to_path_buf()))
            .collect();
        let (result, undo) = change(&sources, &action);
        assert_eq!(result.unwrap(), Outcome::Done);
        undo
    }

    fn folder(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("nw-undo-{name}-{}", std::process::id()));
        fs::create_dir_all(root.join("b")).unwrap();
        fs::write(root.join("one.txt"), "one").unwrap();
        fs::create_dir(root.join("dir")).unwrap();
        fs::write(root.join(r"dir\inner.txt"), "inner").unwrap();
        root
    }

    #[test]
    fn a_move_and_a_rename_return_only_to_a_free_place() {
        let root = folder("move");
        let (one, dir, b) = (root.join("one.txt"), root.join("dir"), root.join("b"));
        let done = run(&[&one, &dir], Change::Move(b.clone()));
        assert!(done.steps.len() == 2 && !done.incomplete, "{done:?}");
        assert_eq!(done.kind(), Some(Kind::Moved));
        // The same volume keeps every identity.
        assert!(done.shifts.is_empty(), "{done:?}");
        assert!(!one.exists() && b.join(r"dir\inner.txt").exists());
        undo(&done).0.unwrap();
        assert_eq!(fs::read_to_string(&one).unwrap(), "one");
        assert!(dir.join("inner.txt").exists() && fs::read_dir(&b).unwrap().count() == 0);

        // A new name is not a new file, so its label stays.
        let done = run(&[&one], Change::Rename("ONE.txt".into()));
        assert!(done.shifts.is_empty(), "{done:?}");
        let (result, shifts) = undo(&done);
        result.unwrap();
        assert!(shifts.is_empty(), "{shifts:?}");
        let names: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(names.contains(&"one.txt".into()), "{names:?}");

        // Another file has taken the old name since.
        let done = run(&[&one], Change::Rename("two.txt".into()));
        assert_eq!(done.kind(), Some(Kind::Renamed));
        assert!(done.shifts.is_empty(), "{done:?}");
        fs::write(&one, "new").unwrap();
        let (result, _) = undo(&done);
        let kind = result.as_ref().unwrap_err().kind();
        assert_eq!(kind, io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&one).unwrap(), "new");
        // It can be taken back once that name is free.
        let done = done.again(&result).unwrap();
        assert_eq!(done.kind(), Some(Kind::Renamed));
        // The renamed file was replaced.
        fs::remove_file(&one).unwrap();
        fs::rename(root.join("two.txt"), root.join("kept.txt")).unwrap();
        fs::write(root.join("two.txt"), "other").unwrap();
        let (result, _) = undo(&done);
        let kind = result.as_ref().unwrap_err().kind();
        assert_eq!(kind, io::ErrorKind::InvalidData);
        assert!(done.again(&result).is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_second_try_takes_back_only_what_is_left() {
        let root = folder("again");
        let one = root.join("one.txt");
        let mut done = run(&[&one], Change::Rename("two.txt".into()));
        done.steps.push(Step::Created {
            path: root.join("gone.txt"),
            stamp: (0, [0; 16]),
        });
        // Someone stopped it halfway in a question of Windows.
        let left = done.again(&Ok(Outcome::Partial)).unwrap();
        assert_eq!(left.len(), 1);
        let result = undo(&left).0;
        assert!(one.exists() && left.again(&result).is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_copy_is_recorded_unless_it_joined_a_folder_that_was_there() {
        let root = folder("copy");
        let (one, b) = (root.join("one.txt"), root.join("b"));
        let done = run(&[&one], Change::Copy(b.clone()));
        assert!(
            matches!(&done.steps[..], [Step::Created { path, .. }] if *path == b.join("one.txt"))
        );
        assert_eq!(done.kind(), Some(Kind::Created));
        let to = bytes(stamp(&b.join("one.txt")).unwrap());
        assert_eq!(done.shifts, [Shift { from: None, to }]);
        fs::remove_file(b.join("one.txt")).unwrap();
        // The copy was replaced since. The new file must stay.
        fs::write(b.join("one.txt"), "mine").unwrap();
        assert_eq!(
            undo(&done).0.unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(b.join("one.txt").exists());

        // Nothing but a merged folder: the file that was there is not listed.
        let journal = Journal::new(&[&root.join("dir")], Some(&b));
        assert!(journal.own(&b.join("dir")));
        fs::create_dir(b.join("dir")).unwrap();
        let journal = Journal::new(&[&root.join("dir")], Some(&b));
        assert!(!journal.own(&b.join(r"dir\inner.txt")) && !journal.incomplete.get());
        assert!(!journal.own(&b.join("dir")) && journal.take().incomplete);
        fs::remove_dir_all(root).unwrap();
    }

    /// Needs a folder of its own on another volume: NW_OTHER_VOLUME.
    #[test]
    #[ignore]
    fn identities_follow_a_move_to_another_volume_and_back() {
        let root = folder("volumes");
        let other = PathBuf::from(std::env::var_os("NW_OTHER_VOLUME").unwrap());
        let dir = root.join("dir");
        let inner = |place: &Path| bytes(stamp(&place.join(r"dir\inner.txt")).unwrap());
        let before = inner(&root);
        let done = run(&[&dir], Change::Move(other.clone()));
        let there = inner(&other);
        let moved = |from, to| Shift {
            from: Some(from),
            to,
        };
        assert!(done.shifts.contains(&moved(before, there)), "{done:?}");
        let (result, shifts) = undo(&done);
        result.unwrap();
        assert!(shifts.contains(&moved(there, inner(&root))), "{shifts:?}");
        fs::remove_dir_all(root).unwrap();
    }

    // Leaves nothing in the Recycle Bin: the only file comes back.
    #[test]
    fn a_recycled_file_comes_back_with_its_contents() {
        let root = folder("bin");
        let _swept = super::super::bin::Swept::new(&root);
        let one = root.join("one.txt");
        let done = run(&[&one], Change::Recycle);
        assert!(!one.exists());
        let [Step::Recycled { bin, back }] = &done.steps[..] else {
            panic!("{done:?}")
        };
        assert!(*back == one && bin.exists());
        assert_eq!(done.kind(), Some(Kind::Recycled));
        undo(&done).0.unwrap();
        assert_eq!(fs::read_to_string(&one).unwrap(), "one");
        assert!(!bin.exists() && undo(&done).0.is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
