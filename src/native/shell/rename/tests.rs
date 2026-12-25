use super::{super::undo::undo, *};
use std::{fs, path::PathBuf};

fn files(names: &[&str]) -> Vec<(String, bool)> {
    names.iter().map(|name| (name.to_string(), false)).collect()
}

fn names(items: &[(String, bool)], text: &str, start: u32) -> Vec<String> {
    let plan = plan(items, pattern(text, start), &HashSet::new());
    assert!(plan.iter().all(|row| row.fault.is_none()), "{plan:?}");
    plan.into_iter().map(|row| row.name).collect()
}

fn pattern(text: &str, start: u32) -> Pattern<'_> {
    Pattern {
        text,
        start,
        ending: Ending::Keep,
    }
}

struct Room(PathBuf);

impl Room {
    fn new(name: &str, all: &[&str]) -> Self {
        let path = std::env::temp_dir().join(format!("nw-rename-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        for name in all {
            fs::write(path.join(name), name).unwrap();
        }
        Self(path)
    }

    fn sources(&self, all: &[&str]) -> Vec<Source> {
        let source = |name: &&str| Source::Named(self.0.join(name));
        all.iter().map(source).collect()
    }

    /// Every file was made with its first name inside.
    fn state(&self) -> Vec<(String, String)> {
        let mut found: Vec<_> = fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap())
            .map(|entry| {
                let text = fs::read_to_string(entry.path()).unwrap();
                (entry.file_name().into_string().unwrap(), text)
            })
            .collect();
        found.sort();
        found
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn strings(all: &[&str]) -> Vec<String> {
    all.iter().map(|name| name.to_string()).collect()
}

#[test]
fn a_number_has_two_digits_or_more_and_extensions_stay() {
    let items = files(&["a.PNG", "b.tar.gz", ".gitignore", "c"]);
    assert_eq!(
        names(&items, "Orbit_[NN]", 98),
        ["Orbit_98.PNG", "Orbit_99.tar.gz", "Orbit_100", "Orbit_101"]
    );
    assert_eq!(names(&items[..1], " [nn] of x ", 1), ["01 of x.PNG"]);
    let folder = [("Release 1.2".to_owned(), true)];
    assert_eq!(names(&folder, "v[NN]", 7), ["v07"]);
    let lower = Pattern {
        ending: Ending::Lower,
        ..pattern("x[NN]", 1)
    };
    assert_eq!(plan(&items, lower, &HashSet::new())[0].name, "x01.png");
}

#[test]
fn names_that_cannot_be_used_are_explained() {
    let items = files(&["a.png", "b.png"]);
    let taken = HashSet::from([key("X_02.png")]);
    let faults = |text: &str| -> Vec<_> {
        let plan = plan(&items, pattern(text, 1), &taken);
        plan.into_iter().map(|row| row.fault).collect()
    };
    assert_eq!(faults("x_[NN]"), [None, Some(Fault::Taken)]);
    assert_eq!(faults("final"), [Some(Fault::Same); 2]);
    assert_eq!(faults("  "), [Some(Fault::Empty); 2]);
    assert_eq!(faults("a/[NN]"), [Some(Fault::Invalid); 2]);
    assert_eq!(faults(r"..\[NN]"), [Some(Fault::Invalid); 2]);
    assert_eq!(faults(&"a".repeat(256)), [Some(Fault::Invalid); 2]);
    assert_eq!(faults("COM1.[NN]"), [Some(Fault::Reserved); 2]);
    // 1 becomes 2 and 2 becomes 3, which is possible from the end.
    let items = files(&["n01", "n02"]);
    assert_eq!(names(&items, "n[NN]", 2), ["n02", "n03"]);
    let items = files(&["n02", "n01"]);
    let plan = plan(&items, pattern("N[NN]", 1), &HashSet::new());
    assert!(plan.iter().all(|row| row.fault == Some(Fault::Circle)));
}

#[test]
fn the_order_frees_every_name_before_it_is_taken() {
    assert_eq!(order(&["a", "b", "c"], &["b", "c", "d"]), Ok(vec![2, 1, 0]));
    assert_eq!(order(&["b", "a"], &["c", "B"]), Ok(vec![0, 1]));
    assert_eq!(order(&["a"], &["A"]), Ok(vec![0]));
    let circle = order(&["x", "a", "b", "c"], &["y", "b", "c", "a"]);
    assert_eq!(circle, Err(vec![1, 2, 3]));
}

#[test]
fn the_first_pattern_is_what_the_names_share() {
    let shared = |all: &[&str]| suggestion(&files(all));
    assert_eq!(shared(&["Orbit_Hero.png", "Orbit_Dial.png"]), "Orbit_[NN]");
    assert_eq!(shared(&["IMG_0001.jpg", "IMG_0002.jpg"]), "IMG_[NN]");
    assert_eq!(shared(&["a1.txt", "a2.txt"]), "a_[NN]");
    assert_eq!(shared(&["Звіт.txt", "Замір.txt"]), "З_[NN]");
    assert_eq!(shared(&["one.txt", "two.txt"]), "one_[NN]");
}

#[test]
fn a_chain_is_renamed_and_taken_back() {
    let room = Room::new("chain", &["n01", "n02", "n03", "keep"]);
    let all = ["n01", "n02", "n03"];
    let new = strings(&["n02", "n03", "N04"]);
    let (report, done) = rename(&room.0, &room.sources(&all), &new);
    assert!(
        report.renamed == 3 && report.failed.is_empty(),
        "{report:?}"
    );
    let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    let moved = [
        pair("N04", "n03"),
        pair("keep", "keep"),
        pair("n02", "n01"),
        pair("n03", "n02"),
    ];
    assert_eq!(room.state(), moved);
    assert!(!done.incomplete && done.shifts.is_empty());
    undo(&done).0.unwrap();
    let back = room.state();
    assert!(back.iter().all(|(name, text)| name == text), "{back:?}");
    assert_eq!(back.len(), 4);
    // Only the case changes.
    let (report, done) = rename(&room.0, &room.sources(&["keep"]), &strings(&["KEEP"]));
    assert_eq!(report.renamed, 1);
    assert_eq!(room.state()[0].0, "KEEP");
    undo(&done).0.unwrap();
}

#[test]
fn a_name_that_was_taken_meanwhile_stops_everything() {
    let room = Room::new("taken", &["a", "b", "new b"]);
    let before = room.state();
    let new = strings(&["new a", "new b"]);
    let (report, done) = rename(&room.0, &room.sources(&["a", "b"]), &new);
    assert_eq!(report.renamed, 0);
    let [(name, error)] = &report.failed[..] else {
        panic!("{report:?}")
    };
    assert_eq!((&**name, error.kind()), ("b", io::ErrorKind::AlreadyExists));
    assert!(done.is_empty() && room.state() == before);
    // The same for an item that is gone and for a name with a path in it.
    let sources = room.sources(&["a", "absent"]);
    assert_eq!(
        rename(&room.0, &sources, &strings(&["x", "y"])).0.renamed,
        0
    );
    let (report, _) = rename(&room.0, &room.sources(&["a"]), &strings(&[r"..\x"]));
    assert!(report.renamed == 0 && room.state() == before);
}

#[test]
fn a_file_in_use_keeps_its_name_and_the_others_can_be_taken_back() {
    use std::os::windows::fs::OpenOptionsExt;
    let room = Room::new("busy", &["a", "b", "c"]);
    let held = fs::File::options()
        .read(true)
        .share_mode(1)
        .open(room.0.join("b"))
        .unwrap();
    // The first one waits for the name of the second, which stays.
    let new = strings(&["b", "x", "y"]);
    let (report, done) = rename(&room.0, &room.sources(&["a", "b", "c"]), &new);
    assert_eq!(report.renamed, 1);
    let failed: Vec<_> = report.failed.iter().map(|(name, _)| &**name).collect();
    assert_eq!(failed, ["b", "a"]);
    assert_eq!(report.failed[0].1.raw_os_error(), Some(32));
    let taken = report.failed[1].1.kind();
    assert_eq!(taken, io::ErrorKind::AlreadyExists);
    assert_eq!(room.state().last().unwrap().0, "y");
    undo(&done).0.unwrap();
    drop(held);
    assert!(room.state().iter().all(|(name, text)| name == text));
}

#[test]
fn an_item_kept_for_a_moment_is_renamed_after_it() {
    use std::{os::windows::fs::OpenOptionsExt, thread, time::Duration};
    let room = Room::new("moment", &["a"]);
    let folder = room.0.join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("inner"), "inner").unwrap();
    for (from, held) in [("a", room.0.join("a")), ("folder", folder.join("inner"))] {
        let mut options = fs::File::options();
        let held = options.read(true).share_mode(1).open(held).unwrap();
        let (from, to) = (room.0.join(from), room.0.join(format!("{from} new")));
        // Without waiting this fails.
        let long = |path: &PathBuf| windows::core::HSTRING::from(path.as_path());
        let once = unsafe {
            windows::Win32::Storage::FileSystem::MoveFileExW(
                &long(&from),
                &long(&to),
                Default::default(),
            )
        };
        assert!(once.is_err());
        let other = thread::spawn(move || {
            thread::sleep(Duration::from_millis(120));
            drop(held);
        });
        transfer::rename(&from, &to, false, false).unwrap();
        other.join().unwrap();
        assert!(to.exists() && !from.exists());
    }
}
