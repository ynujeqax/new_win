use super::{Collection::*, *};
use crate::{start::paths::Query, storage};
use std::fs;

fn reference(path: &str, folder: bool, id: u128) -> Item {
    let kind = if folder { 'd' } else { 'f' };
    Item::from_request(Path::new(path), &format!("{kind}{:016x}{id:032x}", 7)).unwrap()
}

#[test]
fn a_folder_of_windows_is_known_by_both_names() {
    for name in ["Downloads", "downloads", " Завантаження "] {
        assert_eq!(Standard::called(name), Some(Standard::Downloads));
    }
    assert_eq!(Standard::called("Down"), None);
}

#[test]
fn manual_lists_are_independent_and_never_retarget_by_ordinal() {
    let alpha = reference(r"C:\Новий проєкт", true, 1);
    let beta = reference(r"D:\Photos", true, 2);
    let note = reference(r"C:\Новий проєкт\Текст & нотатки.md", false, 3);
    let mut data = Bookmarks::default();
    assert_eq!(data.add(Pinned, note.clone()), Err(Conflict::NotDirectory));
    for group in [Pinned, Favorites] {
        data.add(group, alpha.clone()).unwrap();
        data.add(group, beta.clone()).unwrap();
        assert_eq!(data.add(group, alpha.clone()), Err(Conflict::Duplicate));
    }
    data.add(Favorites, note.clone()).unwrap();
    assert!(data.move_to(Pinned, &beta, 0));
    assert_eq!(data.items(Pinned), [beta.clone(), alpha.clone()]);
    assert_eq!(
        data.items(Favorites),
        [alpha.clone(), beta.clone(), note.clone()]
    );
    let replacement = reference(r"C:\Новий проєкт", true, 42);
    let snapshot = data.clone();
    assert_eq!(
        data.add(Pinned, replacement.clone()),
        Err(Conflict::Changed)
    );
    assert!(!data.remove(Pinned, &replacement));
    assert!(!data.move_to(Pinned, &replacement, 0));
    assert!(!data.move_to(Pinned, &alpha, 2));
    assert!(!data.move_to(Favorites, &beta, 1));
    assert_eq!(snapshot, data);
    assert!(data.remove(Favorites, &alpha));
    assert_eq!(data.items(Pinned), [beta.clone(), alpha]);
    assert!(data.move_to(Favorites, &beta, 1));
    assert_eq!(data.items(Favorites), [note, beta]);
    assert_eq!(decode(encode(&data).as_bytes()).unwrap(), data);
}

#[test]
fn malformed_or_partial_bookmarks_never_become_an_empty_or_reordered_list() {
    let mut data = Bookmarks::default();
    let file = reference(r"C:\α\Звіт.txt", false, 9);
    data.add(Favorites, file.clone()).unwrap();
    let text = encode(&data);
    let record = text.split_once('\n').unwrap().1;
    for invalid in [
        text.replace(".v1", ".v3"),
        text.replace("\t0\t1", "\t1\t0"),
        text.replace("\t0\t1", "\t0\t257"),
        text.replace("\t0\t1", "\t0\t01"),
        text.replace("\t0\t1", "\t0\t1\t2"),
        text.replace(&file.stamp(), "fake"),
        text.replace("Звіт.txt", r"..\secret"),
        text.replace(r"C:\", r"\\server\share\"),
        text.replace("Звіт.txt", "Звіт.txt:stream"),
        text.replace("\t0\t1", "\t0\t2") + record,
        text.clone() + record,
        text.replace('\n', "\r\n"),
    ] {
        assert!(decode(invalid.as_bytes()).is_err(), "{invalid:?}");
    }
    for n in 0..text.len() {
        assert!(decode(&text.as_bytes()[..n]).is_err());
    }
    assert!(decode(&[0xff]).is_err());
}

#[test]
fn bounded_collections_round_trip_at_capacity() {
    let mut data = Bookmarks::default();
    for i in 0..Bookmarks::LIMIT {
        let path = format!(r"C:\{}\{}\{i}", "ї".repeat(245), "文".repeat(245));
        let item = reference(&path, true, i as u128 + 1);
        data.add(Pinned, item.clone()).unwrap();
        data.add(Favorites, item).unwrap();
    }
    assert_eq!(
        data.add(Pinned, reference(r"C:\Extra", true, 777)),
        Err(Conflict::Full)
    );
    let raw = encode(&data);
    assert!((raw.len() as u64) < FILE.limit);
    assert_eq!(decode(raw.as_bytes()).unwrap(), data);
}

#[test]
fn oversized_private_file_is_rejected_before_decode() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("new-win-large-bookmarks-{}", std::process::id()));
    fs::create_dir(&root)?;
    let path = root.join(FILE.name);
    fs::File::create_new(&path)?.set_len(FILE.limit + 1)?;
    assert_eq!(
        Store(root.clone()).load().unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    fs::remove_file(path)?;
    fs::remove_dir(root)
}

#[test]
#[ignore = "requires the Windows user DPAPI profile"]
fn live_bookmarks_survive_restart_missing_sources_and_competing_windows() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("new-win-bookmarks-{}", std::process::id()));
    fs::create_dir(&root)?;
    let folder = root.join("Доступ & файл");
    fs::create_dir(&folder)?;
    let path = folder.join("Звіт 01.txt");
    fs::write(&path, b"unchanged")?;
    let resolve = |p: &Path| {
        Query::parse(p.to_str().unwrap())
            .unwrap()
            .unwrap()
            .resolve()
            .unwrap()
    };
    let dir = resolve(&folder);
    let note = resolve(&path);
    let left = Store(root.clone());
    let right = Store(root.clone());
    let empty = left.load()?;
    let mut first = empty.clone();
    first.add(Pinned, dir.clone()).unwrap();
    first.add(Favorites, note.clone()).unwrap();
    first.add(Favorites, dir.clone()).unwrap();
    left.save(&empty, &first)?;
    assert_eq!(right.load()?, first);
    let file = root.join(FILE.name);
    let bytes = fs::read(&file)?;
    let name = folder.to_str().unwrap().as_bytes();
    assert!(!bytes.windows(name.len()).any(|chunk| chunk == name));
    assert_eq!(
        right.save(&empty, &empty).unwrap_err().kind(),
        ErrorKind::WouldBlock
    );
    let lock = storage::acquire(&root, FILE.lock)?;
    assert_eq!(
        left.save(&first, &empty).unwrap_err().kind(),
        ErrorKind::WouldBlock
    );
    drop(lock);
    assert_eq!(fs::read(&file)?, bytes);
    // Explorer messages may carry paths longer than the persisted format.
    let long = format!(r"C:\{}tail", "segment\\".repeat(70));
    let window_only = Item::from_window_request(Path::new(&long), &format!("d{:048x}", 7)).unwrap();
    let mut invalid = first.clone();
    invalid.add(Favorites, window_only).unwrap();
    assert_eq!(
        left.save(&first, &invalid).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(right.load()?, first);

    assert_eq!(fs::read(&file)?, bytes);
    let moved = root.join("temporary-source");
    fs::rename(&folder, &moved)?;
    assert!(note.verify().is_err());
    let mut next = Store(root.clone()).load()?;
    assert_eq!(next, first);
    assert!(next.move_to(Favorites, &dir, 0));
    right.save(&first, &next)?;
    assert_eq!(left.load()?, next);
    fs::create_dir(&folder)?;
    fs::write(&path, b"replacement")?;
    assert!(note.verify().is_err());
    assert!(dir.verify().is_err());
    assert_eq!(next.add(Favorites, resolve(&path)), Err(Conflict::Changed));
    let mut removed = next.clone();
    assert!(removed.remove(Favorites, &note));
    assert!(removed.remove(Pinned, &dir));
    left.save(&next, &removed)?;
    assert_eq!(right.load()?, removed);
    assert_eq!(fs::read(&path)?, b"replacement");
    let original = moved.join("Звіт 01.txt");
    assert_eq!(fs::read(&original)?, b"unchanged");
    fs::write(&file, b"broken")?;
    assert!(right.load().is_err());
    assert!(left.save(&empty, &first).is_err());
    assert_eq!(fs::read(&file)?, b"broken");
    for target in [path, original, file, root.join(FILE.lock)] {
        fs::remove_file(target)?;
    }
    fs::remove_dir(folder)?;
    fs::remove_dir(moved)?;
    fs::remove_dir(root)
}

#[test]
fn folders_of_windows_are_offered_once_and_come_back_on_request() {
    let standard = |folder, path: &str| Link::Standard(folder, path.into());
    let folders = [
        standard(Standard::Documents, r"C:\Me\Documents"),
        standard(Standard::Videos, r"C:\Me\Videos"),
    ];
    let own = reference(r"D:\Photos", true, 2);
    let mut data = Bookmarks::default();
    data.add(Pinned, reference(r"C:\me\documents", true, 1))
        .unwrap();
    data.add(Pinned, own.clone()).unwrap();
    assert!(encode(&data).starts_with(OLD_HEADER));
    data.offer(&folders);
    let [documents, videos] = folders.clone();
    let own = Link::from(own);
    let pins = [documents.clone(), videos.clone(), own.clone()];
    assert_eq!(data.items(Pinned), pins);
    assert!(!data.lacks(&folders));

    assert!(data.remove(Pinned, &videos));
    data.offer(&folders);
    assert_eq!(data.items(Pinned), [documents.clone(), own.clone()]);
    let text = encode(&data);
    assert!(text.starts_with(HEADER) && text.contains("standard\tDocuments\n"));
    assert_eq!(decode(text.as_bytes()).unwrap(), data);
    for invalid in [
        text.replace(HEADER, OLD_HEADER),
        text.replace("standard\tDocuments", "standard\tSecrets"),
        text.replace("\t2\t0\n", "\t0\t2\n"),
    ] {
        assert!(decode(invalid.as_bytes()).is_err(), "{invalid:?}");
    }
    // An empty list stays empty, and that is known on disk too.
    let mut empty = data.clone();
    assert!(empty.remove(Pinned, &documents) && empty.remove(Pinned, &own));
    let mut empty = decode(encode(&empty).as_bytes()).unwrap();
    empty.offer(&folders);
    assert!(empty.items(Pinned).is_empty() && empty.lacks(&folders));

    data.restore(&folders);
    let pins = [documents.clone(), own.clone(), videos.clone()];
    assert_eq!(data.items(Pinned), pins);
    data.pin_at(videos.clone(), 0).unwrap();
    data.pin_at(documents.clone(), 3).unwrap();
    assert_eq!(data.items(Pinned), [videos.clone(), own, documents.clone()]);
    data.pin_at(reference(r"D:\New", true, 5).into(), 1)
        .unwrap();
    assert_eq!(data.items(Pinned)[1].path(), Path::new(r"D:\New"));
    let file = reference(r"D:\note.txt", false, 6);
    assert_eq!(data.pin_at(file.into(), 0), Err(Conflict::NotDirectory));
    assert_eq!(data.items(Pinned).len(), 4);
}
