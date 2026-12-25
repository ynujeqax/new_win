use super::{super::tests::Job, *};
use crate::native::archive::{
    Format,
    tests::{folder, pack},
};

fn start(archive: &Path, to: &Path, secret: Option<&str>) -> Job {
    let secret = secret.map(str::to_owned);
    Job::run(Arc::new(Transfer::unpack(
        archive.into(),
        to.into(),
        secret,
        None,
    )))
}

fn text(path: PathBuf) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap();
    let mut all: Vec<_> = entries
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    all.sort();
    all
}

#[test]
fn names_never_lead_outside() {
    for name in [
        "../a",
        "a/../../b",
        r"..\a",
        r"a\..\..\b",
        "/a",
        r"\a",
        r"\\server\share\a",
        "C:/a",
        "C:a",
        "a:stream",
        "con",
        "a/NUL.txt",
        "com1.log",
        "LPT²",
        "a.",
        "a ",
        ".. /b",
        "a\u{1}",
        "a*",
        r"\\?\C:\a",
        "conin$",
    ] {
        assert_eq!(inside(name), None, "{name}");
    }
    assert_eq!(inside("./a//b.txt"), Some(PathBuf::from(r"a\b.txt")));
    assert_eq!(inside(r"a\b/console"), Some(PathBuf::from(r"a\b\console")));
    assert_eq!(inside("com10/.git"), Some(PathBuf::from(r"com10\.git")));
}

#[test]
fn a_whole_archive_goes_into_a_new_folder_and_can_be_undone() {
    let root = folder("unpack-whole");
    let _swept = crate::native::shell::bin::Swept::new(&root);
    let archive = root.join("a.7z");
    let all: [(&str, &[u8]); 3] = [
        ("one.txt", b"one"),
        ("set/two.txt", b"two"),
        ("empty/", b""),
    ];
    pack(&archive, Format::SevenZip, None, &all);
    fs::write(beside(&archive, ZONE), "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
    let to = root.join("new/a");
    let (outcome, undo, status) = start(&archive, &to, None).end();
    assert_eq!(outcome, Outcome::Done);
    assert_eq!((status.files, status.count, status.bytes), (2, 2, 6));
    assert_eq!(names(&to), ["empty", "one.txt", "set"]);
    assert_eq!(text(to.join("set/two.txt")), "two");
    assert!(text(beside(&to.join("one.txt"), ZONE)).contains("ZoneId=3"));
    let time = fs::metadata(to.join("one.txt")).unwrap().modified();
    assert_eq!(
        time.unwrap(),
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000)
    );
    let made =
        |step: &Step| matches!(step, Step::Created { path, .. } if *path == root.join("new"));
    assert!(undo.steps.len() == 1 && made(&undo.steps[0]) && !undo.incomplete);
    let (result, _) = crate::native::shell::undo::undo(&undo);
    assert_eq!(result.unwrap(), Outcome::Done);
    assert!(!root.join("new").exists() && archive.exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn only_the_chosen_items_come_out() {
    let root = folder("unpack-chosen");
    let archive = root.join("a.zip");
    let all: [(&str, &[u8]); 6] = [
        ("set/x/one.txt", b"1"),
        ("set/x/deep/two.txt", b"22"),
        ("set/x/three.txt", b"333"),
        ("set/four.txt", b"4444"),
        ("set/x/../up.txt", b"5"),
        ("one.txt", b"666666"),
    ];
    pack(&archive, Format::Zip, None, &all);
    let take = |to: &Path, names: &[&str]| {
        let chosen = Chosen {
            folder: "set/x".into(),
            names: names.iter().map(|name| name.to_string()).collect(),
        };
        let transfer = Transfer::unpack(archive.clone(), to.into(), None, Some(chosen));
        Job::run(Arc::new(transfer)).end()
    };
    let to = root.join("to");
    let (outcome, _, status) = take(&to, &["one.txt", "deep"]);
    assert_eq!((outcome, status.count, status.total), (Outcome::Done, 2, 3));
    assert_eq!(names(&to), ["deep", "one.txt"]);
    assert_eq!(text(to.join("one.txt")), "1");
    assert_eq!(text(to.join("deep/two.txt")), "22");
    let (outcome, _, status) = take(&root.join("bad"), &[".."]);
    assert_eq!((outcome, status.failed.len()), (Outcome::Partial, 1));
    assert_eq!(status.failed[0].1, Problem::Name);
    let (_, _, status) = take(&root.join("none"), &["gone.txt"]);
    assert_eq!(status.failed[0].1, Problem::Changed);
    assert_eq!(names(&root), ["a.zip", "to"]);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn files_that_are_there_are_asked_about() {
    let root = folder("unpack-clash");
    let archive = root.join("a.zip");
    let all: [(&str, &[u8]); 3] = [("a.txt", b"new"), ("b.txt", b"new"), ("set/c.txt", b"new")];
    pack(&archive, Format::Zip, None, &all);
    let to = root.join("to");
    fs::create_dir_all(to.join("set")).unwrap();
    for name in ["a.txt", "b.txt", "set/c.txt"] {
        fs::write(to.join(name), "old").unwrap();
    }
    let job = start(&archive, &to, None);
    assert_eq!(job.choose(Choice::Replace, false).clash, Clash::Files);
    job.choose(Choice::Both, false);
    assert_eq!(job.choose(Choice::Replace, false).clash, Clash::Folders);
    job.choose(Choice::Skip, false);
    let (outcome, _, status) = job.end();
    assert_eq!((outcome, status.skipped), (Outcome::Partial, 1));
    assert_eq!(names(&to), ["a.txt", "b (2).txt", "b.txt", "set"]);
    let texts = ["a.txt", "b (2).txt", "b.txt", "set/c.txt"].map(|name| text(to.join(name)));
    assert_eq!(texts, ["new", "new", "old", "old"]);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_cancelled_one_leaves_nothing() {
    let root = folder("unpack-cancel");
    let archive = root.join("a.zip");
    pack(
        &archive,
        Format::Zip,
        None,
        &[("a.txt", b"new"), ("b.txt", b"new")],
    );
    let to = root.join("to");
    fs::create_dir(&to).unwrap();
    fs::write(to.join("a.txt"), "old").unwrap();
    let job = start(&archive, &to, None);
    job.asked();
    // Everything is written by now, but nothing looks finished.
    assert!(!to.join("b.txt").exists());
    job.transfer.cancel();
    let (outcome, undo, status) = job.end();
    assert!(outcome == Outcome::Partial && status.cancelled && undo.steps.is_empty());
    assert_eq!(names(&to), ["a.txt"]);
    let paused = Arc::new(Transfer::unpack(archive, root.join("new"), None, None));
    paused.cancel();
    assert!(Job::run(paused).end().2.cancelled && !root.join("new").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn dangerous_names_stay_in_the_archive() {
    let root = folder("unpack-names");
    let archive = root.join("a.tar");
    let all: [(&str, &[u8]); 5] = [
        ("../up.txt", b"x"),
        ("C:/drive.txt", b"x"),
        ("good.txt", b"good"),
        ("GOOD.txt", b"other"),
        ("good.txt/inner.txt", b"x"),
    ];
    pack(&archive, Format::Tar, None, &all);
    let to = root.join("in/to");
    let (outcome, _, status) = start(&archive, &to, None).end();
    assert_eq!(
        (outcome, status.files, status.count),
        (Outcome::Partial, 1, 5)
    );
    let why: Vec<_> = status.failed.iter().map(|(_, why)| why.clone()).collect();
    assert_eq!(why[..2], [Problem::Name, Problem::Name]);
    assert_eq!(names(&to), ["good.txt"]);
    assert_eq!(text(to.join("good.txt")), "good");
    assert_eq!(
        (names(&root), names(&root.join("in"))),
        (vec!["a.tar".into(), "in".into()], vec!["to".into()])
    );
    fs::remove_dir_all(root).unwrap();
}

/// A tar header with a link, and a file that would go through it.
#[test]
fn links_are_not_made() {
    let root = folder("unpack-links");
    let outside = root.join("outside");
    fs::create_dir(&outside).unwrap();
    let mut tar = Vec::new();
    let mut add = |name: &str, kind: u8, link: &str, data: &[u8]| {
        let mut head = [0u8; 512];
        head[..name.len()].copy_from_slice(name.as_bytes());
        head[100..107].copy_from_slice(b"0000644");
        head[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
        head[136..147].copy_from_slice(b"00000000001");
        head[156] = kind;
        head[157..157 + link.len()].copy_from_slice(link.as_bytes());
        head[257..265].copy_from_slice(b"ustar\x0000");
        head[148..156].fill(b' ');
        let sum: u32 = head.iter().map(|b| u32::from(*b)).sum();
        head[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        tar.extend(head);
        tar.extend(data);
        tar.resize(tar.len().next_multiple_of(512), 0);
    };
    let target = outside.to_string_lossy().replace('\\', "/");
    add("soft", b'2', &target, b"");
    add("soft/a.txt", b'0', "", b"inside");
    add("hard", b'1', "../../outside/b.txt", b"");
    tar.extend([0; 1024]);
    let archive = root.join("a.tar");
    fs::write(&archive, tar).unwrap();
    let to = root.join("to");
    let (_, _, status) = start(&archive, &to, None).end();
    assert_eq!(status.failed.len(), 2);
    assert!(status.failed.iter().all(|(_, why)| *why == Problem::Link));
    assert!(names(&outside).is_empty());
    assert_eq!(text(to.join("soft/a.txt")), "inside");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn damage_and_a_wrong_password_never_look_finished() {
    let root = folder("unpack-damage");
    let noise: Vec<u8> = (1..90_000u64)
        .map(|n| (n.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 51 ^ n >> 3) as u8)
        .collect();
    let archive = root.join("a.zip");
    pack(
        &archive,
        Format::Zip,
        None,
        &[("bad.bin", &noise), ("good.txt", b"good")],
    );
    let mut data = fs::read(&archive).unwrap();
    data[2000] ^= 255;
    fs::write(&archive, data).unwrap();
    let to = root.join("to");
    let (outcome, _, status) = start(&archive, &to, None).end();
    assert_eq!((outcome, status.files), (Outcome::Partial, 1));
    assert_eq!(status.failed[0].1, Problem::Archive(Fault::Damaged));
    assert_eq!(names(&to), ["good.txt"]);
    let locked = root.join("b.zip");
    pack(&locked, Format::Zip, Some("right"), &[("a.txt", b"secret")]);
    let (_, _, status) = start(&locked, &root.join("wrong"), Some("no")).end();
    assert_eq!(status.failed[0].1, Problem::Archive(Fault::Password));
    assert!(!root.join("wrong").exists());
    let (outcome, ..) = start(&locked, &root.join("right"), Some("right")).end();
    assert_eq!(outcome, Outcome::Done);
    assert_eq!(text(root.join("right/a.txt")), "secret");
    fs::write(root.join("c.zip"), "Not an archive.").unwrap();
    let (_, _, status) = start(&root.join("c.zip"), &root.join("none"), None).end();
    assert_eq!(status.failed[0].1, Problem::Archive(Fault::Unknown));
    assert!(!root.join("none").exists());
    fs::remove_dir_all(root).unwrap();
}

/// The archive says how large it is, so nothing has to be written first.
#[test]
fn too_much_for_the_disk_is_stopped_before_writing() {
    let root = folder("unpack-space");
    let archive = root.join("a.zip");
    pack(&archive, Format::Zip, None, &[("big.bin", &[1; 40_000])]);
    // The size in both headers of the only file.
    let mut data = fs::read(&archive).unwrap();
    let mut n = 0;
    for at in 0..data.len() - 30 {
        let shift = match &data[at..at + 4] {
            b"PK\x01\x02" => 24,
            b"PK\x03\x04" => 22,
            _ => continue,
        };
        data[at + shift..at + shift + 4].copy_from_slice(&0xffff_fff0u32.to_le_bytes());
        n += 1;
    }
    assert_eq!(n, 2);
    fs::write(&archive, &data).unwrap();
    let to = root.join("to");
    let transfer = Arc::new(Transfer::unpack(archive, to.clone(), None, None));
    *transfer.fault.lock().unwrap() = Some(ERROR_DISK_FULL);
    let job = Job::run(transfer);
    let status = job.until(|p| matches!(p, Phase::Blocked(_)));
    assert!(matches!(
        status.phase,
        Phase::Blocked(Obstacle::Space {
            need: 0xffff_fff0,
            ..
        })
    ));
    assert!(names(&to).is_empty());
    // The size is a lie, so the file is not taken for a whole one.
    job.transfer.answer(status.question, Answer::Retry);
    let (outcome, _, status) = job.end();
    assert_eq!(
        (outcome, status.files, status.failed.len()),
        (Outcome::Partial, 0, 1)
    );
    assert!(!to.exists());
    fs::remove_dir_all(root).unwrap();
}
