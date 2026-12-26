use super::{
    super::tests::{Job, Place},
    *,
};
use std::{
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};

impl Place {
    fn records(&self) -> PathBuf {
        self.at("records")
    }

    fn kept(&self) -> usize {
        fs::read_dir(self.records()).map_or(0, |all| all.count())
    }

    fn recorded(&self, names: &[&str], moving: bool) -> Transfer {
        let sources = names.iter().map(|n| Source::Named(self.at(n))).collect();
        Transfer::new(sources, self.at("to"), moving).recorded(Some(self.records()))
    }

    /// Goes until the first question and ends there, as with the session.
    fn cut_off(&self, names: &[&str], moving: bool) -> Transfer {
        let job = Job::run(Arc::new(self.recorded(names, moving)));
        job.asked();
        assert!(interrupted(&self.records()).is_empty(), "it still runs");
        stop(std::slice::from_ref(&job.transfer), Duration::from_secs(4));
        job.end();
        let mut found = interrupted(&self.records());
        assert_eq!((found.len(), self.partial()), (1, 0));
        found.pop().unwrap()
    }
}

#[test]
fn a_record_lives_as_long_as_its_transfer() {
    let p = Place::new("record");
    let job = Job::run(Arc::new(p.recorded(&["from/one.txt", "from/set"], false)));
    assert_eq!(job.end().0, Outcome::Done);
    assert_eq!((p.kept(), interrupted(&p.records()).len()), (0, 0));
    assert_eq!(interrupted(&p.at("nowhere")).len(), 0);
}

#[test]
fn an_interrupted_copy_goes_on_with_what_is_left() {
    let p = Place::new("resume");
    fs::write(p.at("from/last.txt"), "last").unwrap();
    fs::write(p.at("to/last.txt"), "older").unwrap();
    let names = ["from/one.txt", "from/set", "from/last.txt"];
    let left = p.cut_off(&names, false);
    assert_eq!(left.sources, names.map(|n| p.at(n)));
    assert!(left.interrupted.is_some() && left.task == Task::Files && !left.moving);
    assert!(left.announce() && !left.announce());
    drop(left);
    let left = interrupted(&p.records()).pop().unwrap();
    assert!(!left.announce(), "said in another window");
    // The size and the date say that it is whole, but its contents were lost.
    let path = p.at("to/set/two.txt");
    let time = p.at("from/set/two.txt").metadata().unwrap();
    let time = time.modified().unwrap();
    fs::write(&path, "\0\0\0").unwrap();
    let file = File::options().write(true).open(&path).unwrap();
    file.set_modified(time).unwrap();
    drop(file);
    // The folder that it made is not asked about, unlike these two files.
    let job = Job::run(Arc::new(left));
    let mut asked = Vec::new();
    for _ in 0..2 {
        let found = job.choose(Choice::Replace, false);
        assert_eq!(found.clash, Clash::Files);
        asked.push(found.existing.path);
        std::thread::sleep(Duration::from_millis(50));
    }
    asked.sort();
    assert_eq!(asked, [p.at("to/last.txt"), path]);
    let (outcome, done, status) = job.end();
    assert_eq!(outcome, Outcome::Done);
    assert_eq!((status.files, status.count, p.kept()), (4, 4, 0));
    assert_eq!((status.bytes, status.total), (15, 15));
    assert!(done.incomplete);
    for name in ["one.txt", "last.txt", "set/two.txt", "set/deep/three.txt"] {
        assert_eq!(
            p.text(&format!("to/{name}")),
            p.text(&format!("from/{name}"))
        );
    }
    assert_eq!(fs::read_dir(p.at("to")).unwrap().count(), 3);
}

#[test]
fn a_new_name_and_a_finished_move_are_found_again() {
    let p = Place::new("names");
    fs::write(p.at("from/last.txt"), "last").unwrap();
    for name in ["last.txt", "one.txt"] {
        fs::write(p.at("to").join(name), "older").unwrap();
    }
    let names = ["from/one.txt", "from/set", "from/last.txt"];
    let job = Job::run(Arc::new(p.recorded(&names, true)));
    job.choose(Choice::Both, false);
    while p.at("from/set").exists() {
        std::thread::sleep(Duration::from_millis(5));
    }
    job.asked();
    job.transfer.suspend();
    job.end();
    let left = interrupted(&p.records()).pop().unwrap();
    // Moved and new since then. It is not the file that was chosen.
    let job = Job::run(Arc::new(left));
    job.choose(Choice::Both, false);
    let (outcome, _, status) = job.end();
    assert_eq!((outcome, status.failed.len()), (Outcome::Done, 0));
    assert_eq!(
        p.text("to/one (2).txt") + &p.text("to/last (2).txt"),
        "onelast"
    );
    assert_eq!(p.text("to/one.txt") + &p.text("to/last.txt"), "olderolder");
    assert_eq!(p.text("to/set/deep/three.txt"), "three");
    assert_eq!(fs::read_dir(p.at("from")).unwrap().count(), 0);
}

#[test]
fn another_file_under_an_old_name_is_left_alone() {
    let p = Place::new("other");
    fs::write(p.at("to/one.txt"), "older").unwrap();
    let left = p.cut_off(&["from/one.txt", "from/set"], true);
    fs::rename(p.at("from/one.txt"), p.at("from/kept.txt")).unwrap();
    fs::write(p.at("from/one.txt"), "new").unwrap();
    fs::remove_dir_all(p.at("from/set")).unwrap();
    let (outcome, _, status) = Job::run(Arc::new(left)).end();
    assert_eq!(outcome, Outcome::Partial);
    assert_eq!(status.failed[0], (p.at("from/one.txt"), Problem::Changed));
    assert!(status.failed[1].1.is(&[ERROR_FILE_NOT_FOUND]), "{status:?}");
    assert_eq!(p.text("from/one.txt") + &p.text("to/one.txt"), "newolder");
}

#[test]
fn a_folder_that_was_emptied_before_the_end_is_not_missing() {
    let p = Place::new("emptied");
    fs::create_dir(p.at("to/set")).unwrap();
    let left = p.cut_off(&["from/set", "from/one.txt"], true);
    // It moved the files into the folder there, and then its program ended.
    fs::remove_dir_all(p.at("from/set")).unwrap();
    left.plan.lock().unwrap().emptied(&p.at("from/set"));
    drop(left);
    let left = interrupted(&p.records()).pop().unwrap();
    let (outcome, _, status) = Job::run(Arc::new(left)).end();
    assert_eq!((outcome, &status.failed[..]), (Outcome::Done, &[][..]));
    assert_eq!((p.text("to/one.txt"), p.kept()), ("one".into(), 0));
}

#[test]
fn a_discarded_transfer_deletes_only_its_own_unfinished_files() {
    let p = Place::new("discard");
    fs::write(p.at("to/one.txt"), "older").unwrap();
    let left = p.cut_off(&["from/set", "from/one.txt"], false);
    fs::create_dir(p.at("to/set/deep")).unwrap();
    let ours = [
        format!("to/~{:x}-7.partial", left.id),
        format!("to/set/deep/~{:x}-12.partial", left.id),
    ];
    let foreign = [
        format!("to/~{:x}0-7.partial", left.id),
        format!("to/~{:x}-x.partial", left.id),
        "to/set/notes.partial".into(),
    ];
    for name in ours.iter().chain(&foreign) {
        fs::write(p.at(name), "").unwrap();
    }
    let mut rights = p.at(&ours[0]).metadata().unwrap().permissions();
    rights.set_readonly(true);
    fs::set_permissions(p.at(&ours[0]), rights).unwrap();
    left.discard().unwrap();
    assert!(ours.iter().all(|name| !p.at(name).exists()));
    assert!(foreign.iter().all(|name| p.at(name).exists()));
    assert!(p.kept() == 0 && p.at("to/set").exists());
    foreign
        .iter()
        .for_each(|name| fs::remove_file(p.at(name)).unwrap());
    // Another folder has the same path now.
    let left = p.cut_off(&["from/one.txt"], false);
    let name = format!("to/~{:x}-0.partial", left.id);
    fs::rename(p.at("to"), p.at("was")).unwrap();
    fs::create_dir(p.at("to")).unwrap();
    fs::write(p.at(&name), "").unwrap();
    assert!(left.discard().is_err() && p.at(&name).exists());
    assert_eq!(p.kept(), 0);
}

#[test]
fn a_damaged_record_says_only_what_is_certain() {
    let p = Place::new("torn");
    fs::write(p.at("to/one.txt"), "older").unwrap();
    let left = p.cut_off(&["from/set", "from/one.txt"], false);
    let path = p.records().join(format!("{:x}.v1", left.id));
    let known = left.plan.lock().unwrap().known.len();
    assert_eq!(known, 1);
    drop(left);
    let whole = fs::read(&path).unwrap();
    fs::write(&path, &whole[..whole.len() - 5]).unwrap();
    let left = interrupted(&p.records()).pop().unwrap();
    assert_eq!(left.plan.lock().unwrap().known.len(), 0);
    // What is added later must not follow the torn block.
    assert!(left.announce());
    drop(left);
    assert!(!interrupted(&p.records()).pop().unwrap().announce());
    let mut foreign = whole.clone();
    foreign[40] ^= 1;
    fs::write(&path, &foreign).unwrap();
    assert!(interrupted(&p.records()).is_empty() && fs::read(&path).unwrap() == foreign);
    // Without a whole intention nothing had begun.
    fs::write(&path, &whole[..40]).unwrap();
    assert!(interrupted(&p.records()).is_empty() && !path.exists());
}

/// The files of a crash, each with contents of its own.
fn contents(n: usize) -> Vec<u8> {
    let size = if n == 7 { 40 << 20 } else { 700_000 + n };
    (0..size)
        .map(|i| (i * 31 + i / 997 + n * 7) as u8)
        .collect()
}

const COUNT: usize = 40;

fn name(n: usize) -> String {
    match n % 3 {
        0 => format!("{n}.bin"),
        _ => format!("set/{}/{n}.bin", n % 5),
    }
}

/// Another run of this program that is ended in the middle of its work.
#[test]
fn the_other_program() {
    let Ok(asked) = std::env::var("NW_TRANSFER_CRASH") else {
        return;
    };
    let [from, to, records, how] = asked.split('|').collect::<Vec<_>>()[..] else {
        panic!("{asked}")
    };
    go_on(
        Transfer::new(everything(Path::new(from)), to.into(), how == "move")
            .recorded(Some(records.into())),
    );
}

fn everything(folder: &Path) -> Vec<Source> {
    let all = fs::read_dir(folder).unwrap();
    all.map(|entry| Source::Named(entry.unwrap().path()))
        .collect()
}

/// Replaces every file and merges every folder.
fn go_on(transfer: Transfer) -> Status {
    let job = Job::run(Arc::new(transfer));
    loop {
        let status = job.transfer.status();
        match status.phase {
            Phase::Ended => return job.end().2,
            Phase::Asking(_) => {
                let choice = Choice::Replace;
                job.transfer
                    .answer(status.question, Answer::Conflict { choice, all: true });
            }
            _ => std::thread::sleep(Duration::from_millis(1)),
        }
    }
}

/// Ends the program after another time in every round. No file may be lost.
fn crash(root: &Path, to: &Path, moving: bool, rounds: u64) -> usize {
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;
    let (from, records) = (root.join("crash"), root.join("records"));
    let wanted: Vec<_> = (0..COUNT).map(contents).collect();
    let mut cut = 0;
    for round in 0..rounds {
        for (n, data) in wanted.iter().enumerate() {
            let path = from.join(name(n));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data).unwrap();
        }
        // Every fifth file takes the place of an older one.
        for n in (0..COUNT).step_by(5) {
            let path = to.join(name(n));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("older {n}")).unwrap();
        }
        let parts = [&from, to, &records].map(|p| p.to_str().unwrap().to_owned());
        let how = if moving { "move" } else { "copy" };
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "native::shell::transfer::record::tests::the_other_program",
                "--exact",
            ])
            .env("NW_TRANSFER_CRASH", format!("{}|{how}", parts.join("|")))
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        while fs::read_dir(&records).map_or(0, |all| all.count()) == 0 {
            assert!(child.try_wait().unwrap().is_none_or(|s| s.success()));
            if child.try_wait().unwrap().is_some() {
                break;
            }
            std::hint::spin_loop();
        }
        std::thread::sleep(Duration::from_millis(round * 9));
        child.kill().unwrap();
        child.wait().unwrap();
        let read = |folder: &Path, n: usize| fs::read(folder.join(name(n))).ok();
        for (n, data) in wanted.iter().enumerate() {
            let (source, target) = (read(&from, n), read(to, n));
            let there = target.as_ref() == Some(data);
            assert!(
                source.as_ref() == Some(data) || moving && source.is_none() && there,
                "lost {n}"
            );
            let older = n % 5 == 0 && target == Some(format!("older {n}").into());
            let free = n % 5 != 0 && target.is_none();
            assert!(
                there || older || free,
                "{n} looks finished in round {round}"
            );
        }
        let left = interrupted(&records).pop();
        cut += usize::from(left.is_some());
        let left = left.or_else(|| {
            let begun = (0..COUNT).any(|n| read(to, n).as_ref() == Some(&wanted[n]));
            (!begun).then(|| Transfer::new(everything(&from), to.into(), moving))
        });
        if let Some(left) = left {
            let status = go_on(left);
            assert!(
                status.failed.is_empty() && status.left.is_empty(),
                "{status:?}"
            );
        }
        for (n, data) in wanted.iter().enumerate() {
            assert!(read(to, n).as_ref() == Some(data), "{n} in round {round}");
            assert_eq!(read(&from, n).is_none(), moving);
        }
        assert_eq!(fs::read_dir(&records).unwrap().count(), 0);
        let tops = fs::read_dir(to).unwrap();
        let tops = tops
            .filter(|e| e.as_ref().unwrap().path().is_file())
            .count();
        assert_eq!(
            tops,
            (0..COUNT).filter(|n| n % 3 == 0).count(),
            "round {round}"
        );
        fs::remove_dir_all(to).unwrap();
        fs::create_dir(to).unwrap();
    }
    cut
}

#[test]
fn a_crash_loses_no_file_and_the_copy_goes_on() {
    let p = Place::new("crash");
    assert!(crash(&p.0, &p.at("to"), false, 6) > 0);
    // On one disk a move is over before anybody can stop it.
    crash(&p.0, &p.at("to"), true, 3);
}

/// Needs a folder of its own on another volume: NW_OTHER_VOLUME.
#[test]
#[ignore]
fn a_crash_during_a_move_to_another_volume_loses_no_file() {
    let p = Place::new("crash-move");
    let other = PathBuf::from(std::env::var_os("NW_OTHER_VOLUME").unwrap()).join("to");
    fs::create_dir(&other).unwrap();
    assert!(crash(&p.0, &other, true, 24) > 5);
    fs::remove_dir(other).unwrap();
}
