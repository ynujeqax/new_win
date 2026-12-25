//! The Recycle Bin of the current user on every connected drive. Windows
//! finds the items. Their old places come from the record beside each one.
use super::{
    operations::{Change, Source, change, many, progress, shell_item, stopped},
    transfer::{Clash, Conflict, Facts, free_name},
    undo::path_of,
    *,
};
use std::{
    collections::HashMap,
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use windows::{
    Win32::{
        Foundation::ERROR_CANCELLED,
        System::Com::{CLSCTX_ALL, CoCreateInstance},
    },
    core::HSTRING,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deleted {
    /// Where the item was before.
    pub back: PathBuf,
    /// Its place in the bin, under a name that Windows chose.
    pub bin: PathBuf,
    pub time: Option<SystemTime>,
    pub size: u64,
    pub folder: bool,
}

impl Deleted {
    fn gone(&self) -> bool {
        gone(&self.bin)
    }

    /// Where it goes: the old place or the same name in another folder.
    fn place(&self, to: Option<&Path>) -> PathBuf {
        match (to, self.back.file_name()) {
            (Some(folder), Some(name)) => folder.join(name),
            _ => self.back.clone(),
        }
    }
}

fn gone(bin: &Path) -> bool {
    let found = bin.symlink_metadata();
    found.is_err_and(|e| e.kind() == ErrorKind::NotFound)
}

/// Windows takes the file out of the bin but can leave its record behind.
pub(super) fn forget(bin: &Path) {
    if gone(bin)
        && let Some(record) = record(bin)
    {
        let _ = fs::remove_file(record);
    }
}

/// "$RABC.txt" is described by "$IABC.txt" in the same folder.
fn record(bin: &Path) -> Option<PathBuf> {
    let name = bin.file_name()?.to_str()?.strip_prefix("$R")?;
    Some(bin.with_file_name(format!("$I{name}")))
}

/// Size, time and old path. The first version has a path of a fixed length.
fn parse(data: &[u8]) -> Option<(u64, u64, PathBuf)> {
    use std::os::windows::ffi::OsStringExt;
    let number = |at: usize| Some(u64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?));
    let path = match number(0)? {
        1 => data.get(24..)?,
        2 => data.get(28..)?,
        _ => return None,
    };
    let units: Vec<u16> = path
        .as_chunks()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .take_while(|&c| c != 0)
        .collect();
    let path = PathBuf::from(OsString::from_wide(&units));
    (path.is_absolute() && path.file_name().is_some()).then_some((number(8)?, number(16)?, path))
}

fn read(bin: PathBuf) -> Option<Deleted> {
    // 24 bytes, a length and the longest path of Windows.
    const LONGEST: u64 = 28 + 2 * 32_768;
    let record = record(&bin)?;
    if fs::metadata(&record).ok()?.len() > LONGEST {
        return None;
    }
    let (size, ticks, back) = parse(&fs::read(record).ok()?)?;
    let since_1970 = ticks.checked_sub(116_444_736_000_000_000);
    Some(Deleted {
        folder: bin.symlink_metadata().ok()?.is_dir(),
        time: since_1970.map(|t| SystemTime::UNIX_EPOCH + Duration::from_nanos(t * 100)),
        back,
        bin,
        size,
    })
}

fn every(mut visit: impl FnMut(IShellItem) -> io::Result<bool>) -> io::Result<()> {
    unsafe {
        let folder: IShellItem =
            SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        while let Some(item) = next(&items)? {
            if !visit(item)? {
                break;
            }
        }
    }
    Ok(())
}

/// The items and the number of those whose record cannot be read.
pub fn list() -> io::Result<(Vec<Deleted>, usize)> {
    // A folder with such files, so that a test window never shows the real bin.
    #[cfg(feature = "test-profile")]
    if let Some(folder) = std::env::var_os("NEW_WIN_TEST_BIN") {
        let all = fs::read_dir(folder)?.flatten().map(|entry| entry.path());
        return Ok((all.filter_map(read).collect(), 0));
    }
    let _sta = Apartment::enter()?;
    let (mut found, mut skipped) = (Vec::new(), 0);
    every(|item| {
        match path_of(&item).and_then(read) {
            Some(item) => found.push(item),
            None => skipped += 1,
        }
        Ok(true)
    })?;
    Ok((found, skipped))
}

/// Nothing starts unless every item is still the one that was shown.
fn unchanged(items: &[Deleted]) -> io::Result<()> {
    if items
        .iter()
        .all(|i| read(i.bin.clone()).as_ref() == Some(i))
    {
        Ok(())
    } else {
        Err(ErrorKind::InvalidData.into())
    }
}

fn has_drive(path: &Path) -> bool {
    path.ancestors().last().is_some_and(Path::is_dir)
}

/// Old folders that have to be made again. One that is among the items comes
/// back by itself, and without its drive none can be made.
pub fn missing_folders(items: &[Deleted]) -> usize {
    let mut folders: Vec<_> = items.iter().filter_map(|i| i.back.parent()).collect();
    folders.sort_unstable();
    folders.dedup();
    folders
        .into_iter()
        .filter(|folder| {
            !folder.is_dir()
                && has_drive(folder)
                && !items
                    .iter()
                    .any(|i| i.folder && folder.starts_with(&i.back))
        })
        .count()
}

/// None of the items has its drive, so they can go only to another folder.
pub fn drive_missing(items: &[Deleted]) -> bool {
    !items.iter().any(|item| has_drive(&item.back))
}

fn visit_each(
    items: &[Deleted],
    mut act: impl FnMut(&IShellItem, &Deleted) -> io::Result<()>,
) -> io::Result<()> {
    let mut left: HashMap<&Path, &Deleted> = items.iter().map(|i| (&*i.bin, i)).collect();
    every(|item| {
        if let Some(found) = path_of(&item).and_then(|path| left.remove(path.as_path())) {
            act(&item, found)?;
        }
        Ok(!left.is_empty())
    })?;
    if left.is_empty() {
        Ok(())
    } else {
        Err(ErrorKind::NotFound.into())
    }
}

/// What has the names of the items now, in the old places or in `to`.
pub fn conflicts(items: &[Deleted], to: Option<&Path>) -> Vec<Conflict> {
    let facts = |path: &Path, size: Option<u64>| {
        let data = path.symlink_metadata().ok()?;
        let facts = Facts {
            path: path.to_owned(),
            size: size.unwrap_or(data.len()),
            modified: data.modified().ok(),
        };
        Some((facts, data.is_dir()))
    };
    let mut found: Vec<_> = items
        .iter()
        .filter_map(|item| {
            let (existing, folder) = facts(&item.place(to), None)?;
            let (incoming, _) = facts(&item.bin, Some(item.size))?;
            Some(Conflict {
                clash: match (item.folder, folder) {
                    (true, true) => Clash::Folders,
                    (false, false) => Clash::Files,
                    _ => Clash::Mixed,
                },
                incoming,
                existing,
                following: 0,
            })
        })
        .collect();
    for n in 0..found.len() {
        let later = found[n + 1..].iter();
        found[n].following = later.filter(|c| c.clash == found[n].clash).count();
    }
    found
}

/// How many items left the bin. Files that are to be replaced go into the bin
/// first. An item whose old name is still taken gets a new one, and `back`
/// becomes its real place. A missing old folder is created again, another
/// folder `to` has to be there. One that cannot go back does not keep the
/// others in the bin.
pub fn restore(items: &mut [Deleted], to: Option<&Path>, replace: &[PathBuf]) -> io::Result<usize> {
    unchanged(items)?;
    if to.is_some_and(|folder| !folder.is_dir()) {
        return Err(ErrorKind::NotFound.into());
    }
    let old: Vec<_> = replace
        .iter()
        .filter(|path| path.symlink_metadata().is_ok_and(|m| !m.is_dir()))
        .map(|path| Source::Named(path.clone()))
        .collect();
    if !old.is_empty() {
        change(&old, &Change::Recycle).0?;
    }
    let _sta = Apartment::enter()?;
    let mut found = Vec::new();
    let mut result = visit_each(items, |item, one| {
        found.push((item.clone(), one.clone()));
        Ok(())
    });
    // Windows lists them in any order. A folder goes before what was deleted
    // from it earlier, or its name would be taken.
    found.sort_by_key(|(_, one)| one.back.components().count());
    // Moving the file out by hand would leave its record behind in the bin.
    let put_back = |item: &IShellItem, one: &Deleted| -> io::Result<PathBuf> {
        let mut place = one.place(to);
        if place.symlink_metadata().is_ok() {
            place = free_name(&place, one.folder)?;
        }
        undelete(item, &place)?;
        Ok(place)
    };
    let mut places = HashMap::new();
    for (item, one) in found {
        match put_back(&item, &one) {
            Ok(place) => {
                places.insert(one.bin, place);
            }
            Err(error) => {
                let refused = error.raw_os_error() == Some(ERROR_CANCELLED.to_hresult().0);
                result = result.and(Err(error));
                // Windows would ask the same about each of the others.
                if refused {
                    break;
                }
            }
        }
    }
    for item in items.iter_mut() {
        if let Some(place) = places.remove(&item.bin) {
            item.back = place;
        }
    }
    done(items, result)
}

/// Deletes only the given items, for good and without another question.
pub fn erase(items: &[Deleted]) -> io::Result<usize> {
    unchanged(items)?;
    let _sta = Apartment::enter()?;
    let result = (|| unsafe {
        let work: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        let lasting = many(items.len(), items.iter().any(|i| i.folder));
        work.SetOperationFlags(FOF_NOCONFIRMATION | progress(lasting))?;
        visit_each(items, |item, _| Ok(work.DeleteItem(item, None)?))?;
        Ok(work.PerformOperations()?)
    })();
    done(items, result)
}

/// Tests use the real bin of the user. Held by a test, this erases what was
/// deleted from its own folder, also when the test fails. An older test can
/// have had a folder of the same name, and its files are not touched.
pub struct Swept {
    folder: PathBuf,
    since: SystemTime,
}

impl Swept {
    pub fn new(folder: &Path) -> Self {
        Self {
            folder: folder.into(),
            // The clock of the records is a little behind.
            since: SystemTime::now() - Duration::from_secs(1),
        }
    }
}

impl Drop for Swept {
    fn drop(&mut self) {
        let temp = std::env::temp_dir();
        if self.folder == temp || !self.folder.starts_with(&temp) {
            return;
        }
        if let Ok((mut items, _)) = list() {
            items.retain(|i| {
                i.back.starts_with(&self.folder) && i.time.is_some_and(|t| t >= self.since)
            });
            if !items.is_empty() {
                let _ = erase(&items);
            }
        }
    }
}

/// What is gone from the bin is a fact even when Windows reports an error.
fn done(items: &[Deleted], result: io::Result<()>) -> io::Result<usize> {
    items.iter().for_each(|i| forget(&i.bin));
    match items.iter().filter(|i| i.gone()).count() {
        0 => result.map(|()| 0),
        count => Ok(count),
    }
}

/// The command of the bin itself would take the focus with its window. This
/// also clears the record of the item, because the item comes from the bin.
pub(super) fn undelete(item: &IShellItem, back: &Path) -> io::Result<()> {
    let (Some(folder), Some(name)) = (back.parent(), back.file_name()) else {
        return Err(ErrorKind::InvalidInput.into());
    };
    fs::create_dir_all(folder)?;
    unsafe {
        let work: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        work.SetOperationFlags(progress(false))?;
        work.MoveItem(item, &shell_item(folder)?, &HSTRING::from(name), None)?;
        let result = work.PerformOperations();
        // Windows can call it a success when the user refused.
        if stopped(&work, &result)? {
            return Err(windows::core::Error::from(ERROR_CANCELLED).into());
        }
        Ok(result?)
    }
}
#[cfg(test)]
mod tests {
    use super::{
        super::operations::{Change, Source, change},
        *,
    };

    #[test]
    fn a_record_gives_the_size_the_time_and_the_old_path() {
        let path = |text: &str| -> Vec<u8> {
            text.encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect()
        };
        let head = |version: u64| [version, 7, 9].map(u64::to_le_bytes).concat();
        let expected = Some((7, 9, PathBuf::from(r"C:\Тека\a.txt")));
        let new = [head(2), vec![14, 0, 0, 0], path(r"C:\Тека\a.txt")].concat();
        assert_eq!(parse(&new), expected);
        let mut old = [head(1), path(r"C:\Тека\a.txt")].concat();
        old.resize(24 + 520, 0);
        assert_eq!(parse(&old), expected);
        let relative = [head(2), vec![2, 0, 0, 0], path("a")].concat();
        for bad in [
            &[][..],
            &new[..20],
            &[head(3), new.clone()].concat(),
            &relative,
        ] {
            assert_eq!(parse(bad), None);
        }
        assert_eq!(record(Path::new(r"C:\$R1.txt")), Some(r"C:\$I1.txt".into()));
        assert_eq!(record(Path::new(r"C:\other.txt")), None);
    }

    #[test]
    fn a_failed_test_leaves_nothing_in_the_bin() {
        let root = std::env::temp_dir().join(format!("nw-swept-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let one = root.join("one.txt");
        fs::write(&one, "one").unwrap();
        let mine = || {
            let mut items = list().unwrap().0;
            items.retain(|i| i.back == one);
            items
        };
        let failed = std::panic::catch_unwind(|| {
            let _swept = Swept::new(&root);
            let result = change(&[Source::Named(one.clone())], &Change::Recycle).0;
            assert!(result.is_ok() && mine().len() == 1);
            std::panic::resume_unwind(Box::new("the test fails here"));
        });
        assert_eq!(
            *failed.unwrap_err().downcast::<&str>().unwrap(),
            "the test fails here"
        );
        assert!(mine().is_empty());

        // What was there before the guard stays.
        fs::write(&one, "older").unwrap();
        change(&[Source::Named(one.clone())], &Change::Recycle)
            .0
            .unwrap();
        let mut later = Swept::new(&root);
        later.since += Duration::from_secs(60);
        drop(later);
        assert_eq!(erase(&mine()).unwrap(), 1);
        fs::remove_dir(root).unwrap();
    }

    // Touches only files that this test puts into the bin itself.
    #[test]
    fn only_the_given_items_come_back_or_disappear() {
        let root = std::env::temp_dir().join(format!("nw-bin-{}", std::process::id()));
        let _swept = Swept::new(&root);
        let inner = root.join("inner");
        fs::create_dir_all(inner.join("dir")).unwrap();
        for name in ["one.txt", "two.txt", r"dir\deep.txt"] {
            fs::write(inner.join(name), name).unwrap();
        }
        let names = ["one.txt", "two.txt", "dir"].map(|n| inner.join(n));
        let sources = names.clone().map(Source::Named);
        change(&sources, &Change::Recycle).0.unwrap();
        let mine = || {
            let mut items = list().unwrap().0;
            items.retain(|i| i.back.starts_with(&root));
            items.sort_by(|a, b| a.back.cmp(&b.back));
            items
        };
        let items = mine();
        let backs: Vec<_> = items.iter().map(|i| i.back.clone()).collect();
        assert_eq!(backs, [&names[2], &names[0], &names[1]].map(Clone::clone));
        assert!(items[0].folder && !items[1].folder && items[1].size == 7);
        let age = SystemTime::now().duration_since(items[1].time.unwrap());
        assert!(age.is_ok_and(|age| age < Duration::from_secs(120)));

        // The old folder comes back together with the file.
        fs::remove_dir(&inner).unwrap();
        assert_eq!(missing_folders(&items), 1);
        assert!(conflicts(&items, None).is_empty() && !drive_missing(&items));
        let mut far = items[..2].to_vec();
        let letter = ('E'..='Z').find(|c| !Path::new(&format!(r"{c}:\")).exists());
        far[1].back = format!(r"{}:\far\one.txt", letter.unwrap()).into();
        // Only what has no drive at all needs another folder.
        assert!(!drive_missing(&far) && missing_folders(&far) == 1);
        assert!(drive_missing(&far[1..]) && missing_folders(&far[1..]) == 0);
        assert_eq!(restore(&mut items[..2].to_vec(), None, &[]).unwrap(), 2);
        assert_eq!(fs::read_to_string(&names[0]).unwrap(), "one.txt");
        assert!(names[2].join("deep.txt").exists());
        assert_eq!(mine(), items[2..]);
        assert!(!record(&items[0].bin).unwrap().exists());
        assert!(restore(&mut items[..1].to_vec(), None, &[]).is_err());

        // The old name of the last one is taken: both stay, or the new file
        // goes into the bin.
        fs::write(&names[1], "newer").unwrap();
        let mut last = items[2..].to_vec();
        let [conflict] = &conflicts(&last, None)[..] else {
            panic!("one name is taken");
        };
        assert_eq!((conflict.clash, conflict.existing.size), (Clash::Files, 5));
        assert_eq!(restore(&mut last, None, &[]).unwrap(), 1);
        assert_eq!(last[0].back, inner.join("two (2).txt"));
        assert_eq!(fs::read_to_string(&names[1]).unwrap(), "newer");
        assert_eq!(fs::read_to_string(&last[0].back).unwrap(), "two.txt");
        change(&[Source::Named(last[0].back.clone())], &Change::Recycle)
            .0
            .unwrap();
        let mut again = mine();
        fs::rename(&names[1], &last[0].back).unwrap();
        let taken = again[0].back.clone();
        assert_eq!(
            restore(&mut again, None, std::slice::from_ref(&taken)).unwrap(),
            1
        );
        assert_eq!(fs::read_to_string(&taken).unwrap(), "two.txt");
        let items = mine();
        assert!(items.len() == 1 && items[0].size == 5);

        // Another folder gets the item under its old name, or a free one.
        let other = root.join("other");
        let mut moved = items.clone();
        assert!(restore(&mut moved, Some(&other), &[]).is_err() && mine() == items);
        fs::create_dir(&other).unwrap();
        fs::write(other.join("two (2).txt"), "taken").unwrap();
        assert_eq!(conflicts(&moved, Some(&other)).len(), 1);
        assert_eq!(restore(&mut moved, Some(&other), &[]).unwrap(), 1);
        assert_eq!(moved[0].back.parent(), Some(&*other));
        assert_eq!(fs::read_to_string(&moved[0].back).unwrap(), "newer");
        assert_eq!(fs::read(other.join("two (2).txt")).unwrap(), b"taken");
        change(&[Source::Named(moved[0].back.clone())], &Change::Recycle)
            .0
            .unwrap();
        let items = mine();

        // An item that is not there any more stops the whole request.
        assert!(erase(&[&again[..], &items].concat()).is_err() && mine().len() == 1);
        assert_eq!(erase(&items).unwrap(), 1);
        assert!(mine().is_empty() && !record(&items[0].bin).unwrap().exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_folder_comes_back_whole_and_one_failure_does_not_stop_the_others() {
        let root = std::env::temp_dir().join(format!("nw-whole-{}", std::process::id()));
        let _swept = Swept::new(&root);
        let dir = root.join("dir");
        fs::create_dir_all(dir.join("deep")).unwrap();
        let delete = |path: &Path| {
            let source = [Source::Named(path.to_owned())];
            change(&source, &Change::Recycle).0.unwrap();
        };
        let mine = || {
            let mut items = list().unwrap().0;
            items.retain(|i| i.back.starts_with(&root));
            items
        };
        // Some files go first, and the folder with the last one follows.
        let names = ["a.txt", "b.txt", "c.txt", "last.txt"].map(|n| dir.join(n));
        for name in &names {
            fs::write(name, "x").unwrap();
        }
        names[..3].iter().for_each(|name| delete(name));
        delete(&dir);
        let mut items = mine();
        assert_eq!((items.len(), missing_folders(&items)), (4, 0));
        items.retain(|i| !i.folder);
        assert_eq!((items.len(), missing_folders(&items)), (3, 1));
        assert_eq!(restore(&mut mine(), None, &[]).unwrap(), 4);
        assert!(names.iter().all(|name| name.exists()));
        assert!(!root.join("dir (2)").exists() && mine().is_empty());

        // A file has the name of the old folder, so the first cannot go back.
        let (stays, goes) = (root.join(r"lost\one.txt"), dir.join(r"deep\two.txt"));
        fs::create_dir(root.join("lost")).unwrap();
        for path in [&stays, &goes] {
            fs::write(path, "x").unwrap();
            delete(path);
        }
        fs::remove_dir(root.join("lost")).unwrap();
        fs::write(root.join("lost"), "a file").unwrap();
        assert_eq!(restore(&mut mine(), None, &[]).unwrap(), 1);
        let mut left = mine();
        assert!(goes.exists() && left.len() == 1 && left[0].back == stays);
        assert!(restore(&mut left, None, &[]).is_err() && mine() == left);
        assert_eq!(erase(&left).unwrap(), 1);
        fs::remove_dir_all(root).unwrap();
    }
}
