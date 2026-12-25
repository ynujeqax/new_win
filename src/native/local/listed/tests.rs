use super::*;

fn selected(folder: &Path) -> io::Result<Listed> {
    let listing = Listing::read(folder, || false)?;
    assert_eq!(listing.entries.len(), 1);
    Ok(Listed::new(folder, &listing, 0).unwrap())
}

#[test]
fn verified_preview_supports_a_volume_relative_name_longer_than_the_stack_buffer() -> io::Result<()>
{
    let root = std::env::temp_dir().join(format!("nw-row-long-{}", std::process::id()));
    fs::create_dir(&root)?;
    let mut folder = root.clone();
    for _ in 0..6 {
        folder.push("я".repeat(187));
        fs::create_dir(&folder)?;
    }
    fs::write(folder.join("Дані.txt"), b"long")?;
    let row = selected(&folder)?;
    let result = row.preview();
    let item = row.item().unwrap();
    assert!(Item::from_request(item.path(), &item.stamp()).is_none());
    let incoming = Item::from_window_request(item.path(), &item.stamp()).unwrap();
    assert_eq!(incoming, item);
    assert!(incoming.verify().is_ok());
    fs::remove_dir_all(root)?;
    assert!(incoming.verify().is_err());
    assert_eq!(result?.text, "long");
    Ok(())
}

#[test]
fn same_name_length_and_timestamp_do_not_allow_a_different_file() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("nw-row-id-{}", std::process::id()));
    let folder = root.join("список");
    fs::create_dir(&root)?;
    fs::create_dir(&folder)?;
    let file = folder.join("звіт.txt");
    let old = root.join("old.txt");
    fs::write(&file, b"first")?;
    let row = selected(&folder)?;
    assert_eq!(row.preview()?.text, "first");
    row.handoff(|p| {
        assert_eq!(p, file);
        assert!(fs::rename(p, &old).is_err());
    })?;
    fs::rename(&file, &old)?;
    fs::write(&file, b"other")?;
    fs::File::options()
        .write(true)
        .open(&file)?
        .set_modified(row.modified.unwrap())?;
    assert_eq!(fs::metadata(&file)?.modified()?, row.modified.unwrap());
    assert_eq!(fs::metadata(&file)?.len(), row.bytes.unwrap());
    assert!(row.item().unwrap().verify().is_err());
    assert_eq!(
        row.preview().unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert!(row.handoff(|_| panic!("dispatched replacement")).is_err());
    assert_eq!(selected(&folder)?.preview()?.text, "other");
    assert_eq!(fs::read(&old)?, b"first");
    fs::remove_dir_all(root)
}

#[test]
fn a_file_saved_after_the_folder_was_read_still_opens() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("nw-row-saved-{}", std::process::id()));
    fs::create_dir(&root)?;
    fs::write(root.join("notes.txt"), b"old")?;
    let row = selected(&root)?;
    fs::write(root.join("notes.txt"), b"new and longer")?;
    row.verify()?;
    assert_eq!(row.preview()?.text, "new and longer");
    row.handoff(|_| ())?;
    fs::remove_dir_all(root)
}

#[test]
fn moving_the_original_leaf_into_a_replacement_parent_invalidates_the_row() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("nw-row-parent-{}", std::process::id()));
    let folder = root.join("folder");
    let old = root.join("old");
    fs::create_dir(&root)?;
    fs::create_dir(&folder)?;
    let file = folder.join("report.txt");
    fs::write(&file, b"same")?;
    let row = selected(&folder)?;
    fs::rename(&folder, &old)?;
    fs::create_dir(&folder)?;
    fs::rename(old.join("report.txt"), &file)?;
    assert_eq!(selected(&folder)?.id, row.id);
    assert!(row.verify().is_err());
    assert!(
        row.read::<()>(|_| panic!("read in the new folder"))
            .is_err()
    );
    assert!(row.handoff(|_| panic!("dispatched replacement")).is_err());
    assert_eq!(selected(&folder)?.preview()?.text, "same");
    fs::remove_dir_all(root)
}

#[test]
fn folder_size_rejects_a_replacement_and_can_be_retried_after_refresh() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("nw-row-size-{}", std::process::id()));
    fs::create_dir(&root)?;
    let folder = root.join("folder");
    fs::create_dir(&folder)?;
    let row = selected(&root)?;
    assert!(row.is_directory());
    fs::write(folder.join("input"), b"five!")?;
    assert_eq!(row.size(|| false)?.exact_bytes(), Some(5));
    assert!(row.handoff(|_| panic!("directory")).is_err());
    assert_eq!(
        row.size(|| true).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    let old = root.join("old");
    fs::rename(&folder, &old)?;
    fs::create_dir(&folder)?;
    fs::write(folder.join("input"), b"new")?;
    assert_eq!(
        row.size(|| false).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    fs::remove_dir_all(old)?;
    assert_eq!(selected(&root)?.size(|| false)?.exact_bytes(), Some(3));
    fs::remove_dir_all(root)
}
