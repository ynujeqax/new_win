use super::{
    super::{bin::Swept, undo::undo},
    *,
};
use std::sync::Arc;

pub(super) struct Place(pub(super) PathBuf);

impl Place {
    pub(super) fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("nw-transfer-{name}-{}", std::process::id()));
        for folder in ["from/set/deep", "to"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        fs::write(root.join("from/one.txt"), "one").unwrap();
        fs::write(root.join("from/set/two.txt"), "two").unwrap();
        fs::write(root.join("from/set/deep/three.txt"), "three").unwrap();
        Self(root)
    }

    pub(super) fn at(&self, path: &str) -> PathBuf {
        self.0.join(path.replace('/', r"\"))
    }

    pub(super) fn text(&self, path: &str) -> String {
        fs::read_to_string(self.at(path)).unwrap_or_default()
    }

    fn start(&self, names: &[&str], moving: bool) -> Job {
        let sources = names.iter().map(|n| Source::Named(self.at(n))).collect();
        Job::run(Arc::new(Transfer::new(sources, self.at("to"), moving)))
    }

    pub(super) fn partial(&self) -> usize {
        fn count(folder: &Path) -> usize {
            fs::read_dir(folder)
                .unwrap()
                .map(|e| e.unwrap().path())
                .map(|p| match p.is_dir() {
                    true => count(&p),
                    false => usize::from(p.extension().is_some_and(|e| e == "partial")),
                })
                .sum()
        }
        count(&self.0)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

type Ended = (io::Result<Outcome>, Undo);

pub(super) struct Job {
    pub(super) transfer: Arc<Transfer>,
    thread: std::thread::JoinHandle<Ended>,
}

impl Job {
    pub(super) fn run(transfer: Arc<Transfer>) -> Self {
        let worker = transfer.clone();
        Self {
            transfer,
            thread: std::thread::spawn(move || worker.run()),
        }
    }

    pub(super) fn until(&self, ready: impl Fn(&Phase) -> bool) -> Status {
        for _ in 0..1000 {
            let status = self.transfer.status();
            if ready(&status.phase) {
                return status;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{:?}", self.transfer.status());
    }

    pub(super) fn asked(&self) -> (Conflict, u32) {
        let status = self.until(|p| matches!(p, Phase::Asking(_)));
        let Phase::Asking(conflict) = status.phase else {
            unreachable!()
        };
        (conflict, status.question)
    }

    pub(super) fn choose(&self, choice: Choice, all: bool) -> Conflict {
        let (conflict, question) = self.asked();
        self.transfer
            .answer(question, Answer::Conflict { choice, all });
        conflict
    }

    pub(super) fn end(self) -> (Outcome, Undo, Status) {
        self.until(|p| *p == Phase::Ended);
        let (result, undo) = self.thread.join().unwrap();
        (result.unwrap(), undo, self.transfer.status())
    }
}

#[test]
fn a_copy_leaves_the_sources_and_can_be_undone() {
    let p = Place::new("copy");
    let _swept = Swept::new(&p.0);
    let (outcome, done, status) = p.start(&["from/one.txt", "from/set"], false).end();
    assert_eq!(outcome, Outcome::Done);
    assert_eq!((status.files, status.count), (3, 3));
    assert_eq!((status.bytes, status.total), (11, 11));
    assert_eq!(p.text("to/set/deep/three.txt"), "three");
    assert_eq!(p.text("from/set/deep/three.txt"), "three");
    assert_eq!(
        (done.steps.len(), done.incomplete, p.partial()),
        (2, false, 0)
    );
    assert_eq!(done.shifts.len(), 5);
    undo(&done).0.unwrap();
    assert_eq!(fs::read_dir(p.at("to")).unwrap().count(), 0);
}

#[test]
fn a_copy_in_the_same_folder_gets_a_free_name() {
    let p = Place::new("same");
    for _ in 0..2 {
        let one = Source::Named(p.at("from/one.txt"));
        let job = Job::run(Arc::new(Transfer::new(vec![one], p.at("from"), false)));
        assert_eq!(job.end().0, Outcome::Done);
    }
    assert_eq!(
        p.text("from/one (2).txt") + &p.text("from/one (3).txt"),
        "oneone"
    );
}

#[test]
fn a_move_in_one_volume_keeps_the_object_and_goes_back() {
    let p = Place::new("move");
    let before = Mark::read(&p.at("from/set")).unwrap();
    let (outcome, done, _) = p.start(&["from/one.txt", "from/set"], true).end();
    assert_eq!(outcome, Outcome::Done);
    assert!(Mark::read(&p.at("to/set")).unwrap().same(&before));
    assert!(!p.at("from/set").exists() && !p.at("from/one.txt").exists());
    assert!(done.shifts.is_empty());
    undo(&done).0.unwrap();
    assert_eq!(
        p.text("from/set/two.txt") + &p.text("from/one.txt"),
        "twoone"
    );
}

#[test]
fn a_folder_never_goes_into_itself() {
    let p = Place::new("inside");
    for moving in [false, true] {
        let set = Source::Named(p.at("from/set"));
        let job = Job::run(Arc::new(Transfer::new(
            vec![set],
            p.at("from/set/deep"),
            moving,
        )));
        let (outcome, _, status) = job.end();
        assert_eq!(outcome, Outcome::Partial);
        assert_eq!(status.failed, [(p.at("from/set"), Problem::Inside)]);
        assert_eq!(fs::read_dir(p.at("from/set/deep")).unwrap().count(), 1);
    }
}

#[test]
fn a_paused_copy_stands_still_and_a_cancelled_one_leaves_no_partial_file() {
    let p = Place::new("pause");
    let big = vec![7; 48 << 20];
    fs::write(p.at("from/big.bin"), &big).unwrap();
    let transfer = Arc::new(Transfer::new(
        vec![
            Source::Named(p.at("from/one.txt")),
            Source::Named(p.at("from/big.bin")),
        ],
        p.at("to"),
        true,
    ));
    // The same volume would only rename.
    transfer.plan.lock().unwrap().rules = [Some(Choice::Skip); 3];
    transfer.pause(true);
    let job = Job::run(transfer);
    job.until(|p| *p == Phase::Paused);
    assert!(p.at("from/one.txt").exists() && fs::read_dir(p.at("to")).unwrap().count() == 0);
    job.transfer.cancel();
    let (outcome, done, status) = job.end();
    assert!(outcome == Outcome::Partial && status.cancelled && done.is_empty());
    assert!(p.at("from/big.bin").exists());

    // Paused in the middle of the file.
    let job = p.start(&["from/big.bin"], false);
    while job.transfer.status().bytes == 0 {
        assert!(!job.thread.is_finished());
        std::hint::spin_loop();
    }
    job.transfer.pause(true);
    let held = job.until(|p| *p == Phase::Paused).bytes;
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(job.transfer.status().bytes, held);
    assert!(held < 48 << 20 && !p.at("to/big.bin").exists() && p.partial() == 1);
    job.transfer.pause(false);
    assert_eq!(job.end().0, Outcome::Done);
    assert!(fs::read(p.at("to/big.bin")).unwrap() == big);
    fs::remove_file(p.at("to/big.bin")).unwrap();

    let job = p.start(&["from/big.bin"], false);
    while job.transfer.status().bytes == 0 {
        std::hint::spin_loop();
    }
    job.transfer.cancel();
    assert_eq!(job.end().0, Outcome::Partial);
    assert_eq!(fs::read_dir(p.at("to")).unwrap().count(), 0);
    assert!(fs::read(p.at("from/big.bin")).unwrap() == big);
}

#[test]
fn every_choice_in_a_conflict_does_only_what_it_says() {
    let p = Place::new("conflict");
    let names = ["from/one.txt", "from/b.txt", "from/c.txt", "from/d.txt"];
    for name in &names[1..] {
        fs::write(p.at(name), "new").unwrap();
    }
    for name in ["one", "b", "c", "d"] {
        fs::write(p.at(&format!("to/{name}.txt")), "old").unwrap();
    }
    let job = p.start(&names, false);
    let first = job.choose(Choice::Both, false);
    assert_eq!((first.clash, first.following), (Clash::Files, 3));
    assert_eq!((first.incoming.size, first.existing.size), (3, 3));
    // An answer to an older question changes nothing.
    let (_, question) = job.asked();
    let choice = Choice::Replace;
    job.transfer
        .answer(question - 1, Answer::Conflict { choice, all: true });
    job.choose(Choice::Skip, false);
    // The file that was shown is no longer the one that is there.
    job.asked();
    fs::write(p.at("to/c.txt"), "newer").unwrap();
    job.choose(Choice::Replace, false);
    let again = job.asked().0;
    assert_eq!(
        (again.existing.size, p.text("to/c.txt").as_str()),
        (5, "newer")
    );
    job.choose(Choice::Replace, true);
    let (outcome, done, status) = job.end();
    assert!(outcome == Outcome::Partial && status.skipped == 1 && done.incomplete);
    assert_eq!(p.text("to/one.txt") + &p.text("to/one (2).txt"), "oldone");
    assert_eq!(
        p.text("to/b.txt") + &p.text("to/c.txt") + &p.text("to/d.txt"),
        "oldnewnew"
    );
    assert_eq!(p.partial(), 0);
}

#[test]
fn replacing_all_never_replaces_what_the_same_move_has_brought() {
    let p = Place::new("twins");
    for folder in ["a/set", "b/set", "to/set"] {
        fs::create_dir_all(p.at(folder)).unwrap();
        fs::write(p.at(folder).join("Звіт.txt"), folder).unwrap();
    }
    fs::write(p.at("a/one.txt"), "a").unwrap();
    fs::write(p.at("b/ONE.txt"), "b").unwrap();
    fs::write(p.at("to/one.txt"), "old").unwrap();
    let names = ["a/one.txt", "a/set", "b/ONE.txt", "b/set"];
    let sources = names.iter().map(|n| Source::Named(p.at(n))).collect();
    let transfer = Transfer::new(sources, p.at("to"), true);
    transfer.plan.lock().unwrap().rules = [Some(Choice::Replace); 3];
    assert_eq!(Job::run(Arc::new(transfer)).end().0, Outcome::Done);
    assert_eq!(p.text("to/one.txt") + &p.text("to/ONE (2).txt"), "ab");
    assert_eq!(
        p.text("to/set/Звіт.txt") + &p.text("to/set/Звіт (2).txt"),
        "a/setb/set"
    );

    // A folder that came as a whole holds files of this move as well.
    fs::create_dir(p.at("new")).unwrap();
    fs::create_dir_all(p.at("b/set")).unwrap();
    fs::write(p.at("b/set/two.txt"), "other").unwrap();
    let sources = ["from/set", "b/set"].map(|n| Source::Named(p.at(n)));
    let transfer = Transfer::new(sources.into(), p.at("new"), true);
    transfer.plan.lock().unwrap().rules = [Some(Choice::Replace); 3];
    assert_eq!(Job::run(Arc::new(transfer)).end().0, Outcome::Done);
    assert_eq!(
        p.text("new/set/two.txt") + &p.text("new/set/two (2).txt"),
        "twoother"
    );
}

#[test]
fn folders_merge_only_after_a_choice_and_files_inside_are_separate() {
    let p = Place::new("merge");
    fs::create_dir_all(p.at("to/set")).unwrap();
    fs::write(p.at("to/set/two.txt"), "old").unwrap();
    fs::write(p.at("to/set/own.txt"), "own").unwrap();
    let job = p.start(&["from/set"], true);
    assert_eq!(job.choose(Choice::Replace, true).clash, Clash::Folders);
    assert_eq!(job.choose(Choice::Skip, false).clash, Clash::Files);
    let (outcome, done, _) = job.end();
    assert!(outcome == Outcome::Partial && done.incomplete);
    assert_eq!(p.text("to/set/deep/three.txt"), "three");
    assert_eq!(
        p.text("to/set/two.txt") + &p.text("to/set/own.txt"),
        "oldown"
    );
    // The skipped file stays where it was.
    assert_eq!(p.text("from/set/two.txt"), "two");
    assert!(!p.at("from/set/deep").exists());

    fs::create_dir(p.at("to/one.txt")).unwrap();
    let job = p.start(&["from/one.txt"], true);
    let (conflict, question) = job.asked();
    assert_eq!(conflict.clash, Clash::Mixed);
    let choice = Choice::Replace;
    job.transfer
        .answer(question, Answer::Conflict { choice, all: false });
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(job.asked().1, question);
    job.choose(Choice::Both, false);
    assert_eq!(job.end().0, Outcome::Done);
    assert_eq!(p.text("to/one (2).txt"), "one");
}

#[test]
fn a_failed_replacement_keeps_both_files_and_can_be_repeated() {
    let p = Place::new("busy");
    fs::write(p.at("to/one.txt"), "old").unwrap();
    let busy = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(p.at("to/one.txt"))
        .unwrap();
    let job = p.start(&["from/one.txt"], false);
    job.choose(Choice::Replace, false);
    let transfer = job.transfer.clone();
    let (_, _, status) = job.end();
    assert_eq!((status.failed.len(), status.files, status.bytes), (1, 0, 0));
    assert_eq!(p.text("from/one.txt") + &p.text("to/one.txt"), "oneold");
    assert_eq!(p.partial(), 0);
    drop(busy);
    transfer.retry();
    let job = Job::run(transfer);
    job.choose(Choice::Replace, false);
    let (outcome, _, status) = job.end();
    assert_eq!((outcome, status.files), (Outcome::Done, 1));
    assert_eq!(p.text("to/one.txt"), "one");
}

#[test]
fn a_full_disk_waits_and_the_rest_can_go_to_another_folder() {
    let p = Place::new("space");
    fs::create_dir(p.at("other")).unwrap();
    let transfer = Arc::new(Transfer::new(
        vec![Source::Named(p.at("from/set"))],
        p.at("to"),
        false,
    ));
    *transfer.fault.lock().unwrap() = Some(ERROR_DISK_FULL);
    let job = Job::run(transfer);
    let status = job.until(|p| matches!(p, Phase::Blocked(_)));
    assert!(matches!(
        status.phase,
        Phase::Blocked(Obstacle::Space { need: 8, free: 1.. })
    ));
    job.transfer
        .answer(status.question, Answer::Folder(p.at("other")));
    let (outcome, done, _) = job.end();
    assert_eq!(outcome, Outcome::Done);
    assert_eq!(
        p.text("other/set/two.txt") + &p.text("other/set/deep/three.txt"),
        "twothree"
    );
    assert_eq!(p.text("from/set/two.txt"), "two");
    assert!(done.incomplete && p.partial() == 0);
}

#[test]
fn another_folder_with_the_same_path_is_not_the_destination() {
    let p = Place::new("swap");
    let transfer = Arc::new(Transfer::new(
        vec![
            Source::Named(p.at("from/one.txt")),
            Source::Named(p.at("from/set")),
        ],
        p.at("to"),
        true,
    ));
    fs::write(p.at("to/one.txt"), "old").unwrap();
    let job = Job::run(transfer);
    job.asked();
    fs::rename(p.at("to"), p.at("real")).unwrap();
    fs::create_dir(p.at("to")).unwrap();
    job.choose(Choice::Both, false);
    let status = job.until(|p| *p == Phase::Blocked(Obstacle::DestinationGone));
    job.transfer.answer(status.question, Answer::Retry);
    let status = job.until(|p| *p == Phase::Blocked(Obstacle::DestinationGone));
    assert!(p.at("from/set/two.txt").exists());
    fs::remove_dir_all(p.at("to")).unwrap();
    fs::rename(p.at("real"), p.at("to")).unwrap();
    // The answer can come before the next question is on screen.
    while !matches!(job.transfer.status().phase, Phase::Ended) {
        let now = job.transfer.status();
        job.transfer
            .answer(now.question.max(status.question), Answer::Retry);
        std::thread::sleep(Duration::from_millis(5));
    }
    job.end();
    assert_eq!(p.text("to/set/two.txt"), "two");
    assert!(!p.at("from/set").exists());
}

#[test]
fn a_source_is_removed_only_while_it_is_the_copied_file() {
    let p = Place::new("remove");
    let one = p.at("from/one.txt");
    let mark = Mark::read(&one).unwrap();
    let writer = File::options().append(true).open(&one).unwrap();
    assert!(
        remove(&one, &mark)
            .unwrap_err()
            .is(&[ERROR_SHARING_VIOLATION])
    );
    drop(writer);
    fs::write(&one, "changed").unwrap();
    assert_eq!(remove(&one, &mark), Err(Problem::Changed));
    assert_eq!(p.text("from/one.txt"), "changed");
    let mut rights = fs::metadata(&one).unwrap().permissions();
    rights.set_readonly(true);
    fs::set_permissions(&one, rights).unwrap();
    remove(&one, &Mark::read(&one).unwrap()).unwrap();
    assert!(!one.exists());
    assert!(remove_folder(&p.at("from/set")).is_err());
    assert_eq!(p.text("from/set/two.txt"), "two");
}

#[test]
fn a_link_to_a_folder_is_copied_as_a_link() {
    let p = Place::new("link");
    let link = p.at("from/set/link");
    let made = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .args([&link, &p.at("from/set/deep")])
        .output()
        .unwrap();
    assert!(made.status.success());
    let job = p.start(&["from/set"], false);
    let transfer = job.transfer.clone();
    let (outcome, _, status) = job.end();
    assert_eq!((outcome, status.count), (Outcome::Done, 3), "{status:?}");
    assert!(p.at("to/set/link").symlink_metadata().unwrap().is_symlink());
    assert_eq!(p.text("to/set/link/three.txt"), "three");

    // The copy of a link leads to the same place, until somebody changes it.
    let check = || Job::run(Arc::new(transfer.check())).end().2;
    assert_eq!((check().files, check().count), (3, 3));
    fs::remove_dir(p.at("to/set/link")).unwrap();
    fs::create_dir(p.at("to/set/link")).unwrap();
    assert_eq!((check().files, check().failed.len()), (2, 1));
}

/// Needs a folder of its own on another volume: NW_OTHER_VOLUME.
#[test]
#[ignore]
fn a_move_to_another_volume_removes_a_source_only_after_its_copy() {
    let p = Place::new("volumes");
    let other = PathBuf::from(std::env::var_os("NW_OTHER_VOLUME").unwrap());
    for folder in ["from/set/deep", "from/set"] {
        date(&p.at(folder), 133_444_736_000_000_000);
    }
    let busy = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(p.at("from/set/two.txt"))
        .unwrap();
    let sources = ["from/one.txt", "from/set"].map(|n| Source::Named(p.at(n)));
    let transfer = Arc::new(Transfer::new(sources.into(), other.clone(), true));
    let job = Job::run(transfer.clone());
    let (outcome, done, status) = job.end();
    assert_eq!(outcome, Outcome::Partial);
    // A file that could not be removed later is not copied at all.
    assert!(
        status.failed.len() == 1 && status.left.is_empty(),
        "{status:?}"
    );
    assert!(!p.at("from/one.txt").exists() && !p.at("from/set/deep").exists());
    assert_eq!(p.text("from/set/two.txt"), "two");
    assert!(!other.join("set/two.txt").exists());
    assert!(done.incomplete && done.steps.len() == 1);
    drop(busy);
    transfer.retry();
    let (outcome, done, _) = Job::run(transfer).end();
    assert_eq!(outcome, Outcome::Done);
    assert!(!done.incomplete && done.steps.len() == 1);
    assert!(!p.at("from/set").exists());
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    for folder in ["set/deep", "set"] {
        let data = other.join(folder).metadata().unwrap();
        assert_eq!(data.modified().unwrap(), old, "{folder}");
    }
    for (name, text) in [
        ("one.txt", "one"),
        ("set/two.txt", "two"),
        ("set/deep/three.txt", "three"),
    ] {
        assert_eq!(fs::read_to_string(other.join(name)).unwrap(), text);
        fs::remove_file(other.join(name)).unwrap();
    }
    fs::remove_dir(other.join("set/deep")).unwrap();
    fs::remove_dir(other.join("set")).unwrap();
}

#[test]
fn a_folder_that_was_made_goes_on_without_a_question() {
    let p = Place::new("again");
    let job = p.start(&["from/set"], false);
    let transfer = job.transfer.clone();
    job.end();
    // As if its contents could not be read after it was made.
    fs::remove_dir_all(p.at("to/set")).unwrap();
    fs::create_dir(p.at("to/set")).unwrap();
    {
        let mut plan = transfer.plan.lock().unwrap();
        plan.nodes.truncate(1);
        plan.nodes[0].listed = false;
        plan.nodes[0].state = State::Failed(Problem::Changed);
    }
    transfer.retry();
    assert_eq!(Job::run(transfer).end().0, Outcome::Done);
    assert_eq!(
        p.text("to/set/two.txt") + &p.text("to/set/deep/three.txt"),
        "twothree"
    );
}

#[test]
fn an_answer_for_all_does_not_repeat_the_same_work_for_ever() {
    let p = Place::new("rule");
    fs::write(p.at("to/one.txt"), "old").unwrap();
    let transfer = Transfer::new(vec![Source::Named(p.at("from/one.txt"))], p.at("to"), false);
    transfer.plan.lock().unwrap().rules = [Some(Choice::Replace); 3];
    *transfer.fault.lock().unwrap() = Some(ERROR_ALREADY_EXISTS);
    let job = Job::run(Arc::new(transfer));
    assert_eq!(job.choose(Choice::Skip, false).clash, Clash::Files);
    job.end();
    assert_eq!(p.text("to/one.txt"), "old");
}

#[test]
fn a_file_too_large_for_the_disk_is_a_problem_of_its_own() {
    assert_eq!(largest_file("FAT32"), Some(0xffff_ffff));
    assert_eq!(largest_file("NTFS"), None);
    assert_eq!(abilities(&std::env::temp_dir()), (true, None));
    let p = Place::new("large");
    let transfer = Transfer::new(vec![Source::Named(p.at("from/set"))], p.at("to"), false);
    *transfer.fault.lock().unwrap() = Some(ERROR_ACCESS_DENIED);
    let transfer = Arc::new(transfer);
    transfer.run().0.unwrap();
    transfer.plan.lock().unwrap().largest = Some(2);
    transfer.retry();
    transfer.run().0.unwrap();
    let failed = transfer.status().failed;
    assert!(failed.len() == 1 && failed[0].1.is(&[ERROR_FILE_TOO_LARGE]));
}

#[test]
fn the_end_of_the_session_leaves_no_unfinished_file() {
    let p = Place::new("session");
    fs::write(p.at("from/big.bin"), vec![7; 48 << 20]).unwrap();
    let job = p.start(&["from/big.bin"], false);
    while job.transfer.status().bytes == 0 {
        std::hint::spin_loop();
    }
    job.transfer.pause(true);
    job.until(|phase| *phase == Phase::Paused);
    assert_eq!(p.partial(), 1);
    let mine = |t: &Weak<Transfer>| std::ptr::eq(t.as_ptr(), Arc::as_ptr(&job.transfer));
    assert!(running().iter().any(mine));
    stop(std::slice::from_ref(&job.transfer), Duration::from_secs(4));
    assert_eq!(job.transfer.status().phase, Phase::Ended);
    assert_eq!(
        (p.partial(), fs::read_dir(p.at("to")).unwrap().count()),
        (0, 0)
    );
    assert!(!running().iter().any(mine));
    assert_eq!(fs::metadata(p.at("from/big.bin")).unwrap().len(), 48 << 20);
}

#[test]
fn the_computer_may_sleep_again_after_a_transfer() {
    stay_awake(true);
    assert!(stay_awake(true).contains(ES_SYSTEM_REQUIRED));
    let p = Place::new("sleep");
    let one = Source::Named(p.at("from/one.txt"));
    let transfer = Arc::new(Transfer::new(vec![one], p.at("to"), false));
    transfer.run().0.unwrap();
    assert!(!stay_awake(false).contains(ES_SYSTEM_REQUIRED));
}

#[test]
fn a_copy_is_compared_with_its_original() {
    let p = Place::new("check");
    let _swept = Swept::new(&p.0);
    // Longer than one part, and its end is not a whole sector.
    let long: Vec<u8> = (0..5_000_123u32).map(|n| (n % 251) as u8).collect();
    fs::write(p.at("from/set/long.bin"), &long).unwrap();
    fs::write(p.at("from/set/empty.txt"), "").unwrap();
    let copy = p.start(&["from/one.txt", "from/set"], false);
    let transfer = copy.transfer.clone();
    assert_eq!(copy.end().2.files, 5);
    let check = |transfer: &Transfer| {
        let job = Job::run(Arc::new(transfer.check()));
        let transfer = job.transfer.clone();
        let (outcome, undo, status) = job.end();
        assert!(undo.is_empty() && !undo.incomplete);
        (outcome, status, transfer)
    };
    let (outcome, status, checked) = check(&transfer);
    assert_eq!((outcome, status.files, status.count), (Outcome::Done, 5, 5));
    assert_eq!((status.bytes, status.total), (5_000_134, 5_000_134));

    // The same size, and only the last byte is another one.
    let mut other = long;
    *other.last_mut().unwrap() ^= 1;
    fs::write(p.at("to/set/long.bin"), other).unwrap();
    fs::write(p.at("to/set/two.txt"), "two and more").unwrap();
    fs::remove_file(p.at("to/one.txt")).unwrap();
    let (outcome, status, _) = check(&checked);
    assert_eq!((outcome, status.files), (Outcome::Partial, 2));
    let mut failed = status.failed;
    failed.sort_by_key(|(path, _)| path.clone());
    let gone = Problem::Os(ERROR_FILE_NOT_FOUND.0 as i32);
    let expected = [
        (p.at("from/one.txt"), gone),
        (p.at("from/set/long.bin"), Problem::Differs),
        (p.at("from/set/two.txt"), Problem::Differs),
    ];
    assert_eq!(failed, expected);
}

/// Everything below a folder, with the contents of the files.
fn everything(folder: &Path) -> std::collections::BTreeMap<PathBuf, Option<Vec<u8>>> {
    let (mut found, mut folders) = (std::collections::BTreeMap::new(), vec![folder.to_owned()]);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let inside = (!path.is_dir()).then(|| fs::read(&path).unwrap());
            if inside.is_none() {
                folders.push(path.clone());
            }
            found.insert(path, inside);
        }
    }
    found
}

/// NW_CHAINS asks for more of them, each with other changes.
#[test]
fn any_changes_are_taken_back_and_made_again_one_by_one() {
    use super::super::operations::{Change, change, gather};
    let count = std::env::var("NW_CHAINS").map_or(2, |n| n.parse().unwrap());
    for chain in 1..=count {
        let p = Place::new("chain");
        let _swept = Swept::new(&p.0);
        let mut seed = 0x9e37_79b9_7f4a_7c15u64.wrapping_mul(chain);
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) as usize % n
        };
        let (mut states, mut done, mut told) = (vec![everything(&p.0)], Vec::new(), Vec::new());
        for step in 0..8 {
            let now = states.last().unwrap();
            let mut folders: Vec<_> = now.iter().filter(|(_, file)| file.is_none()).collect();
            // The items of one folder, as they are chosen in a window.
            let (from, _) = folders[next(folders.len())];
            let mut items: Vec<_> = now.keys().filter(|p| p.parent() == Some(from)).collect();
            items.retain(|_| next(3) > 0);
            folders.retain(|(to, _)| !items.iter().any(|item| to.starts_with(item)));
            let (to, _) = folders[next(folders.len())];
            if items.is_empty() {
                continue;
            }
            let sources = || items.iter().map(|p| Source::Named(p.to_path_buf()));
            let what = next(6);
            told.push(format!("{what} {items:?} {to:?}"));
            let undo = match what {
                0..=2 => {
                    let transfer = Transfer::new(sources().collect(), to.clone(), what > 0);
                    let job = Job::run(Arc::new(transfer));
                    loop {
                        let ready = |p: &Phase| matches!(p, Phase::Ended | Phase::Asking(_));
                        if job.until(ready).phase == Phase::Ended {
                            break job.end().1;
                        }
                        job.choose(Choice::Both, true);
                    }
                }
                3 => {
                    change(
                        &[sources().next().unwrap()],
                        &Change::Rename(format!("{step}")),
                    )
                    .1
                }
                4 => change(&sources().collect::<Vec<_>>(), &Change::Recycle).1,
                _ => gather(&sources().collect::<Vec<_>>(), from, "new").2,
            };
            assert!(!undo.incomplete, "{told:#?}");
            if !undo.is_empty() {
                done.push(undo);
                states.push(everything(&p.0));
            }
        }
        // Back, there and back again. Each way gives what the next one takes.
        for way in 0..3 {
            let mut taken = Vec::new();
            states.reverse();
            for (n, change) in done.iter().rev().enumerate() {
                let (result, back) = undo(change);
                let seen = format!("chain {chain}, way {way}, {n} from its end: {told:#?}");
                assert_eq!(result.unwrap(), Outcome::Done, "{seen}");
                assert!(everything(&p.0) == states[n + 1], "{seen}");
                taken.push(back);
            }
            done = taken;
        }
    }
}

#[test]
fn a_copied_folder_keeps_its_date_and_no_neighbour_is_copied_by_mistake() {
    let p = Place::new("dates");
    let date = |path: &str| p.at(path).metadata().unwrap().modified().unwrap();
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    for folder in ["from/set/deep", "from/set"] {
        super::date(&p.at(folder), 133_444_736_000_000_000);
        assert_eq!(date(folder), old);
    }
    assert_eq!(p.start(&["from/set"], false).end().0, Outcome::Done);
    assert_eq!((date("to/set"), date("to/set/deep")), (old, old));

    // Windows opens the file without the dot when it is asked for the other.
    let exact = |path: &str| PathBuf::from(format!(r"\\?\{}", p.at(path).display()));
    fs::create_dir_all(exact("from/odd/folder.")).unwrap();
    for name in ["folder./in", "file.", "file ", "file"] {
        fs::write(exact(&format!("from/odd/{name}")), name).unwrap();
    }
    fs::create_dir(p.at("from/odd/folder")).unwrap();
    let (outcome, _, status) = p.start(&["from/odd"], false).end();
    assert_eq!((outcome, status.files), (Outcome::Partial, 1));
    assert!(status.failed.iter().all(|(_, p)| *p == Problem::Name));
    assert_eq!(status.failed.len(), 3, "{status:?}");
    assert_eq!(p.text("to/odd/file"), "file");
    // In one volume the folder moves as it is.
    fs::remove_dir_all(p.at("to/odd")).unwrap();
    assert_eq!(p.start(&["from/odd"], true).end().0, Outcome::Done);
    assert_eq!(
        fs::read_to_string(exact("to/odd/folder./in")).unwrap(),
        "folder./in"
    );
    fs::remove_dir_all(exact("to/odd")).unwrap();
}
