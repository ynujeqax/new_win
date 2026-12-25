use super::*;
use std::cell::Cell;

#[test]
fn current_folder_accepts_only_the_same_id_and_a_case_change_in_the_leaf() {
    let mut id = FILE_ID_INFO {
        VolumeSerialNumber: 7,
        ..Default::default()
    };
    id.FileId.Identifier[0] = 1;
    let origin = FolderOrigin::local(id);
    let folder = Item::from_listing(r"C:\Root\Звіти".into(), id, true);
    let typed = Path::new(r"C:\Root\зВІТИ");
    assert!(origin.identifies_at(folder.path(), &folder));
    assert!(origin.identifies_at(typed, &folder));
    for other in [
        r"C:\Other\звіти",
        r"C:\root\звіти",
        r"C:\Root\Звіт",
        r" C:\Root\звіти",
        r#""C:\Root\звіти""#,
    ] {
        assert!(!origin.identifies_at(Path::new(other), &folder), "{other}");
    }
    let long = Item::from_listing(r"C:\Root\Project Files".into(), id, true);
    assert!(!origin.identifies_at(Path::new(r"C:\Root\PROJEC~1"), &long));
    let drive = Item::from_listing(r"C:\".into(), id, true);
    assert!(origin.identifies_at(drive.path(), &drive));
    assert!(!origin.identifies_at(Path::new(r"D:\"), &drive));

    let file = Item::from_listing(folder.path().to_owned(), id, false);
    assert!(!origin.identifies_at(typed, &file));
    assert!(!FolderOrigin::Unread.identifies_at(typed, &folder));
    assert!(!FolderOrigin::Unverified.identifies_at(typed, &folder));
    let mut replacement = id;
    replacement.FileId.Identifier[0] = 2;
    assert!(!FolderOrigin::local(replacement).identifies_at(folder.path(), &folder));
    id.VolumeSerialNumber += 1;
    assert!(!FolderOrigin::local(id).identifies_at(typed, &folder));
}

#[test]
fn only_a_verified_local_fallback_can_attach_an_entry_id() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("nw-entry-fallback-{}", std::process::id()));
    fs::create_dir(&root)?;
    let folder = root.join("Data");
    fs::create_dir(&folder)?;
    let path = folder.join("leaf.txt");
    fs::write(&path, b"data")?;
    let child = || fs::read_dir(&folder)?.next().unwrap();
    let origin = FolderOrigin::read(&folder);
    let item = origin.checked_folder(root.join("data"))?;
    assert_eq!(item.path(), folder);
    let mut listing = Listing {
        origin,
        entries: vec![fallback(child()?, origin)?],
        ..Default::default()
    };
    let verified = local::Listed::new(&folder, &listing, 0).unwrap();
    assert_eq!(
        listing.entries[0].created,
        fs::metadata(&path)?.created().ok()
    );
    assert_eq!(verified.preview()?.text, "data");
    assert!(listing.confirms(&folder, &verified.item().unwrap()));
    listing.entries[0] = fallback(child()?, FolderOrigin::Unverified)?;
    assert_eq!(listing.entries[0].file_id, None);
    let denied = local::Listed::new(&folder, &listing, 0).unwrap();
    assert!(denied.item().is_none());
    assert_eq!(
        denied.preview().unwrap_err().kind(),
        io::ErrorKind::Unsupported
    );
    assert!(denied.verify().is_err());
    assert!(!listing.confirms(&folder, &verified.item().unwrap()));
    listing.origin = FolderOrigin::Unverified;
    let unknown = local::Listed::new(&folder, &listing, 0).unwrap();
    assert!(unknown.verify().is_ok());
    assert!(unknown.preview().is_err());
    fs::rename(&folder, root.join("original"))?;
    fs::create_dir(&folder)?;
    assert!(origin.checked_folder(folder).is_err());
    fs::remove_dir_all(root)
}

#[test]
fn local_enumeration_matches_directory_entries_and_open_handles() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("new-win-ids-{}", std::process::id()));
    fs::create_dir(&root)?;
    let empty = Listing::read(&root, || false)?;
    assert!(empty.entries.is_empty() && empty.skipped == 0);
    let origin = empty.origin;
    assert!(matches!(origin, FolderOrigin::Local(_)));
    // Span several buffers. Include one folder and a path over MAX_PATH.
    fs::create_dir(root.join("Довга назва"))?;
    for i in 0u32..288 {
        fs::write(
            root.join(format!("{i:04} {}.PNG", "ї".repeat(221))),
            i.to_le_bytes(),
        )?;
    }
    let rows = Listing::read(&root, || false)?;
    assert_eq!(rows.origin, origin);
    assert_eq!(rows.skipped, 0);
    assert_eq!(rows.entries.len(), 289);
    let mut expected = fs::read_dir(&root)?
        .map(|e| Entry::read(e?))
        .collect::<io::Result<Vec<_>>>()?;
    expected.sort_by(|a, b| a.name.cmp(&b.name));
    let mut actual = rows.entries;
    actual.sort_by(|a, b| a.name.cmp(&b.name));
    for (i, (e, r)) in expected.iter().zip(&actual).enumerate() {
        assert_eq!(r.created, e.created);
        assert_eq!(
            (&r.name, r.folder, r.hidden, r.link, r.size, r.modified),
            (&e.name, e.folder, e.hidden, e.link, e.size, e.modified)
        );
        if i.is_multiple_of(31) || r.folder {
            let (_, id, directory) = local::identify(&root.join(&r.name))?;
            assert_eq!(r.file_id, Some(id.FileId.Identifier));
            assert_eq!(directory, r.folder);
        }
    }
    let n = Cell::new(0);
    let stopped = Listing::read(&root, || {
        n.set(n.get() + 1);
        n.get() == 127
    });
    assert_eq!(stopped.unwrap_err().kind(), io::ErrorKind::Interrupted);
    assert!(read(&root, FolderOrigin::Unverified, &|| false)?.is_none());
    assert_eq!(
        read(&root, FolderOrigin::Local([0; 24]), &|| false)
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );
    fs::remove_dir_all(root)
}

#[test]
fn invalid_record_offsets_lengths_and_separators_are_rejected() {
    let mut data = [0u64; 16];
    let mut out = Vec::new();
    assert!(append(&data[..5], &mut out, &|| false).is_err());
    for (next, name_bytes, unit) in [
        (0, 0, 65),
        (96, 3, 65),
        (12, 2, 65),
        (127, 2, 65),
        (256, 2, 65),
        (0, u32::MAX - 1, 65),
        (0, 2, 0),
        (0, 2, 92),
    ] {
        // Write just these fields, leaving alignment padding initialized.
        let header = data.as_mut_ptr().cast::<FILE_ID_EXTD_DIR_INFO>();
        unsafe {
            (&raw mut (*header).NextEntryOffset).write(next);
            (&raw mut (*header).FileNameLength).write(name_bytes);
            (&raw mut (*header).FileName).write([unit]);
        }
        assert_eq!(
            append(&data, &mut out, &|| false).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(out.is_empty());
    }
}
