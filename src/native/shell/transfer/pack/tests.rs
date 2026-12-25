use super::{super::tests::Job, *};
use crate::native::archive::{
    Fault, Reader, inspect,
    tests::{folder, read},
};

/// Two files, one of them in a folder, and an empty folder.
fn room(name: &str) -> PathBuf {
    let root = folder(name);
    fs::create_dir_all(root.join(r"from\set\Порожня")).unwrap();
    fs::create_dir(root.join("to")).unwrap();
    fs::write(root.join(r"from\one.txt"), "one").unwrap();
    fs::write(root.join(r"from\set\Їжак.txt"), "two").unwrap();
    root
}

fn start(root: &Path, name: &str, format: Format, level: Level, secret: Option<&str>) -> Transfer {
    let sources = ["one.txt", "set"].map(|n| Source::Named(root.join("from").join(n)));
    let pack = Pack {
        name: name.into(),
        format,
        level,
    };
    Transfer::pack(
        sources.into(),
        root.join("to"),
        pack,
        secret.map(str::to_owned),
    )
}

fn inside(path: &Path, secret: Option<&str>) -> Vec<(String, String)> {
    let mut all: Vec<_> = read(path, secret)
        .unwrap()
        .into_iter()
        .map(|(entry, data)| (entry.name, String::from_utf8(data).unwrap()))
        .collect();
    all.sort();
    all
}

fn files(folder: &Path) -> Vec<String> {
    fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect()
}

#[test]
fn every_kind_and_level_holds_all_files_and_can_be_undone() {
    let root = room("pack-kinds");
    let wanted = [
        ("one.txt", "one"),
        ("set/", ""),
        ("set/Порожня/", ""),
        ("set/Їжак.txt", "two"),
    ]
    .map(|(name, text)| (name.to_owned(), text.to_owned()));
    for format in [Format::Zip, Format::SevenZip, Format::Tar] {
        for level in [Level::None, Level::Standard, Level::Smallest] {
            let name = format!("a{}", format.ending(level));
            let transfer = start(&root, &name, format, level, None);
            let (outcome, undo, status) = Job::run(Arc::new(transfer)).end();
            assert_eq!((outcome, status.bytes), (Outcome::Done, 6), "{name}");
            let path = root.join("to").join(&name);
            let mut sorted = wanted.to_vec();
            sorted.sort();
            assert_eq!(inside(&path, None), sorted, "{name}");
            assert!(matches!(&undo.steps[..], [Step::Created { path: made, .. }] if *made == path));
            fs::remove_file(path).unwrap();
        }
    }
    assert_eq!(fs::read(root.join(r"from\one.txt")).unwrap(), b"one");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_password_protects_and_an_old_archive_stays() {
    let root = room("pack-password");
    let to = root.join("to");
    fs::write(to.join("a.zip"), "old").unwrap();
    let transfer = start(&root, "a.zip", Format::Zip, Level::Standard, Some("їжак"));
    assert_eq!(Job::run(Arc::new(transfer)).end().0, Outcome::Done);
    assert_eq!(fs::read(to.join("a.zip")).unwrap(), b"old");
    let made = to.join("a (2).zip");
    assert!(inspect(&made, Duration::MAX, || false).unwrap().locked);
    assert_eq!(read(&made, Some("no")), Err(Fault::Password));
    assert_eq!(inside(&made, Some("їжак"))[0].1, "one");
    // Never an unprotected one instead.
    let transfer = start(&root, "b.7z", Format::SevenZip, Level::None, Some("x"));
    let transfer = Arc::new(transfer);
    assert!(transfer.run().0.is_err());
    assert_eq!(files(&to).len(), 2);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_file_in_use_is_left_out_and_named() {
    let root = room("pack-busy");
    let busy = File::options()
        .read(true)
        .share_mode(0)
        .open(root.join(r"from\one.txt"))
        .unwrap();
    let transfer = start(&root, "a.zip", Format::Zip, Level::Standard, None);
    let (outcome, _, status) = Job::run(Arc::new(transfer)).end();
    assert_eq!((outcome, status.failed.len()), (Outcome::Partial, 1));
    assert!(status.failed[0].1.is(&[ERROR_SHARING_VIOLATION]));
    let path = root.join(r"to\a.zip");
    assert!(
        inside(&path, None)
            .iter()
            .all(|(name, _)| name != "one.txt")
    );
    drop(busy);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_full_disk_waits_and_a_cancelled_one_leaves_nothing() {
    let root = room("pack-full");
    let to = root.join("to");
    let transfer = Arc::new(start(
        &root,
        "a.7z",
        Format::SevenZip,
        Level::Standard,
        None,
    ));
    *transfer.fault.lock().unwrap() = Some(ERROR_DISK_FULL);
    let job = Job::run(transfer);
    let status = job.until(|p| matches!(p, Phase::Blocked(Obstacle::Space { .. })));
    assert!(files(&to).is_empty());
    job.transfer.answer(status.question, Answer::Retry);
    assert_eq!(job.end().0, Outcome::Done);
    assert_eq!(files(&to), ["a.7z"]);

    let transfer = Arc::new(start(&root, "b.zip", Format::Zip, Level::Standard, None));
    *transfer.fault.lock().unwrap() = Some(ERROR_DISK_FULL);
    let job = Job::run(transfer);
    job.until(|p| matches!(p, Phase::Blocked(_)));
    job.transfer.cancel();
    let (_, undo, status) = job.end();
    assert!(status.cancelled && status.files == 0 && undo.steps.is_empty());
    assert_eq!(files(&to), ["a.7z"]);
    assert!(Reader::open(&to.join("a.7z"), None).is_ok());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn equal_names_from_different_folders_stay_apart() {
    let root = room("pack-equal");
    fs::create_dir(root.join("other")).unwrap();
    fs::write(root.join(r"other\ONE.txt"), "three").unwrap();
    fs::write(root.join(r"other\one (2).txt"), "four").unwrap();
    fs::create_dir(root.join(r"other\set")).unwrap();
    let from = [
        r"from\one.txt",
        r"other\ONE.txt",
        r"other\one (2).txt",
        r"from\set",
        r"other\set",
    ];
    let pack = Pack {
        name: "a.zip".into(),
        format: Format::Zip,
        level: Level::Standard,
    };
    let sources = from.map(|name| Source::Named(root.join(name)));
    let transfer = Transfer::pack(sources.into(), root.join("to"), pack, None);
    assert_eq!(Job::run(Arc::new(transfer)).end().0, Outcome::Done);
    let inside = inside(&root.join(r"to\a.zip"), None);
    let names: Vec<_> = inside.iter().map(|(name, _)| name.as_str()).collect();
    let wanted = [
        "ONE (2).txt",
        "one (2) (2).txt",
        "one.txt",
        "set (2)/",
        "set/",
        "set/Їжак.txt",
        "set/Порожня/",
    ];
    assert_eq!(names, wanted);
    fs::remove_dir_all(root).unwrap();
}
