use super::*;
use new_win::native::shell::bin::Swept;
use std::{fs, os::windows::fs::OpenOptionsExt};

/// Its own folder with "from" and "to", removed at the end.
struct Room(PathBuf);

impl Room {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("nw-queue-{name}-{}", std::process::id()));
        fs::create_dir_all(root.join("from")).unwrap();
        fs::create_dir_all(root.join("to")).unwrap();
        Self(root)
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, text).unwrap();
        path
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).unwrap()
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn window(height: i32) -> Result<(Window, Files)> {
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1400, height)?;
    let mut f = Files::new(&mut win, r"Q:\Folder".into(), vec![])?;
    f.layout(&win);
    f.event(&win, Event::Button(QUEUE_NAV))?;
    Ok((win, f))
}

fn until(f: &mut Files, win: &Window, done: impl Fn(&Files) -> bool) {
    for _ in 0..500 {
        f.ready(win);
        f.queue_changed(win);
        if done(f) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the transfer did not get there");
}

fn press(win: &Window, f: &mut Files, id: u16) {
    f.event(win, Event::Button(id)).unwrap();
}

#[test]
fn a_copy_leaves_a_record_that_can_be_cleared_and_undone() -> Result<()> {
    let room = Room::new("copy");
    let _swept = Swept::new(&room.0);
    let (win, mut f) = window(900)?;
    assert_eq!(win.value(EMPTY_TITLE), "No transfers");
    assert!(win.placed(EMPTY_TITLE).is_some() && !win.tab_stop(QUEUE_CLEAR));
    let files = vec![
        room.write("from/a.txt", "a"),
        room.write("from/b.txt", "bb"),
    ];
    f.receive_files(&win, files, room.0.join("to"), false, None);
    assert_eq!(f.queue.active(), 1);
    assert_eq!(win.value(QUEUE_NAV), "Transfers, active: 1");
    until(&mut f, &win, |f| f.queue.active() == 0);
    assert_eq!(
        (room.text("to/a.txt"), room.text("to/b.txt")),
        ("a".into(), "bb".into())
    );
    let said = win.value(QUEUE_ITEM);
    assert!(said.starts_with("Copied: 2 items. 3 B   ·   "), "{said}");
    // One transfer is on screen anyway, so nothing counts it.
    assert!(win.placed(STATUS).is_none() && f.drives.strip.is_none());
    assert_eq!(win.value(QUEUE_MAIN), "Show in folder");
    assert_eq!(win.value(QUEUE_STOP), "Remove from the list");
    press(&win, &mut f, QUEUE_CLEAR);
    assert!(f.queue.jobs.is_empty() && win.placed(QUEUE_ITEM).is_none());
    assert!(room.0.join("to/a.txt").exists());

    f.end_preview(&win);
    f.change_files(&win, operations::UNDO);
    until(&mut f, &win, |f| f.operations.settled());
    assert!(!room.0.join("to/a.txt").exists() && room.0.join("from/a.txt").exists());
    Ok(())
}

#[test]
fn a_finished_row_leads_to_its_result_and_can_go() -> Result<()> {
    let room = Room::new("result");
    let _swept = Swept::new(&room.0);
    let (win, mut f) = window(900)?;
    for names in [&["a.txt"][..], &["b.txt", "c.txt"]] {
        let files = names.iter().map(|n| room.write(&format!("from/{n}"), "x"));
        f.receive_files(&win, files.collect(), room.0.join("to"), false, None);
        until(&mut f, &win, |f| f.queue.active() == 0);
    }
    assert_eq!(win.value(STATUS), "2 completed");
    // The newest is the first: two files, so none of them is selected.
    let mut shown = |id| {
        press(&win, &mut f, id);
        assert!(!f.queue_shown());
        let name = f.pane().pending.as_ref().unwrap().reveal.clone();
        until(&mut f, &win, |f| f.pane().ready());
        assert_eq!(f.pane().location.folder(), Some(&*room.0.join("to")));
        f.show_queue(&win);
        name
    };
    assert_eq!(shown(QUEUE_MAIN), None);
    assert_eq!(shown(QUEUE_MAIN + 1), Some("a.txt".into()));
    assert_eq!(shown(QUEUE_ITEM + 1), Some("a.txt".into()));
    press(&win, &mut f, QUEUE_STOP);
    assert_eq!(f.queue.jobs.len(), 1);
    assert!(win.value(QUEUE_ITEM).starts_with("Copied: a.txt. 1 B"));
    assert!(win.placed(STATUS).is_none());
    assert!(room.0.join("to/b.txt").exists());
    Ok(())
}

#[test]
fn the_buttons_stay_inside_their_rows_in_both_languages() -> Result<()> {
    use new_win::start::settings::Language;
    let room = Room::new("fit");
    let _swept = Swept::new(&room.0);
    let (win, mut f) = window(900)?;
    let done = room.write("from/done.txt", "x");
    f.receive_files(&win, vec![done], room.0.join("to"), false, None);
    until(&mut f, &win, |f| f.queue.active() == 0);
    let file = room.write("from/a.txt", "new");
    room.write("to/a.txt", "old");
    f.receive_files(&win, vec![file], room.0.join("to"), false, None);
    until(&mut f, &win, |f| f.queue.jobs[1].asking());
    for language in [Language::English, Language::Ukrainian] {
        win.test_language(language);
        for (width, height) in [(640, 420), (900, 700), (1400, 900)] {
            win.resize_hidden(width, height)?;
            f.layout(&win);
            win.check_grounds();
            for slot in 0..f.queue.slots.len() as u16 {
                let [x, y, w, h] = win.placed(QUEUE_ITEM + slot).unwrap();
                let mut end = x;
                let mut row = vec![QUEUE_STOP + slot, QUEUE_MAIN + slot];
                row.extend(win.placed(QUEUE_CHECK + slot).map(|_| QUEUE_CHECK + slot));
                row.sort_by_key(|&id| win.placed(id).unwrap()[0]);
                for id in row {
                    let [left, top, wide, high] = win.placed(id).unwrap();
                    assert!(left >= x && left + wide <= x + w, "{id} at {width}");
                    assert!(top >= y && top + high <= y + h, "{id} at {height}");
                    assert!(left >= end, "{id} at {width}, {language:?}");
                    end = left + wide;
                }
            }
            if let Some([x, y, w, h]) = win.placed(QUEUE_CLEAR) {
                let [left, top, wide, high] = win.placed(QUEUE_PART + 2).unwrap();
                assert!(left + wide < x && x + w <= width);
                assert!((y..y + h).contains(&(top + high / 2)));
            }
        }
    }
    assert!(win.placed(QUEUE_CLEAR).is_some());
    f.queue.jobs[1].transfer.cancel();
    until(&mut f, &win, |f| f.queue.active() == 0);
    Ok(())
}

#[test]
fn a_long_title_takes_the_place_of_the_time() -> Result<()> {
    let _window = window(900)?;
    let fits = |title: &str, width| {
        let line = Line {
            glyph: "",
            color: 0,
            title: title.into(),
            note: String::new(),
            path: String::new(),
            time: "Сьогодні, 18:49".into(),
            problems: Vec::new(),
            more: String::new(),
            buttons: 190,
        };
        time_fits(&line, width)
    };
    // A row in the smallest window and in a usual one.
    let long = "Копіювання перервано: 11 об’єктів";
    assert!(!fits(long, 568) && fits(long, 900));
    assert!(fits("Скопійовано: a.txt", 568));
    Ok(())
}

#[test]
fn after_the_last_row_the_focus_goes_to_something_that_is_seen() {
    let work = || {
        let room = Room::new("focus");
        let _swept = Swept::new(&room.0);
        let (win, mut f) = window(700).unwrap();
        for (width, rest) in [(1400, QUEUE_NAV), (800, PREVIEW_BUTTON)] {
            win.conceal();
            win.resize_hidden(width, 700).unwrap();
            win.unhide();
            f.layout(&win);
            for button in [QUEUE_STOP, QUEUE_CLEAR] {
                let file = room.write(&format!("from/{width}-{button}.txt"), "x");
                f.receive_files(&win, vec![file], room.0.join("to"), false, None);
                until(&mut f, &win, |f| f.queue.active() == 0);
                win.focus(button);
                assert_eq!(win.focused(), button);
                press(&win, &mut f, button);
                assert!(f.queue.jobs.is_empty() && win.tab_stop(rest));
                assert_eq!(win.focused(), rest, "{width}");
            }
        }
    };
    std::thread::spawn(move || crate::message::tests::unseen(work))
        .join()
        .unwrap();
}

#[test]
fn a_cancelled_extraction_leads_to_a_folder_that_is_still_there() -> Result<()> {
    use new_win::native::archive::{Format, Level, Writer};
    let room = Room::new("gone");
    let (win, mut f) = window(900)?;
    let path = room.0.join("from/a.zip");
    let mut archive = Writer::create(&path, Format::Zip, Level::None, None).unwrap();
    archive.add("one.txt", false, 1, None).unwrap();
    archive.write(b"1").unwrap();
    archive.finish().unwrap();
    let transfer = Transfer::unpack(path.clone(), room.0.join(r"to\new\a"), None, None);
    transfer.cancel();
    f.enqueue(&win, transfer, path, None);
    until(&mut f, &win, |f| f.queue.active() == 0);
    assert!(!room.0.join("to/new").exists());
    assert_eq!(win.value(QUEUE_MAIN), "Show in folder");
    press(&win, &mut f, QUEUE_MAIN);
    until(&mut f, &win, |f| f.pane().ready());
    assert_eq!(f.pane().location.folder(), Some(&*room.0.join("to")));
    Ok(())
}

#[test]
fn the_whole_share_counts_bytes_and_a_request_shows_the_page() -> Result<()> {
    let share = |sizes: &[(u64, u64)]| whole_share(sizes.iter().copied());
    assert_eq!(share(&[(10, 10), (0, 990)]), Some(100));
    assert_eq!(share(&[(5, 5)]), Some(9_999));
    assert_eq!(share(&[(0, 0)]), None);
    let (win, mut f) = window(900)?;
    f.end_preview(&win);
    assert!(!f.queue_shown());
    f.event(&win, Event::ShowTransfers)?;
    assert!(f.queue_shown());
    Ok(())
}

#[test]
fn a_stop_tells_what_is_done_and_what_is_missing() -> Result<()> {
    let room = Room::new("numbers");
    let (win, mut f) = window(900)?;
    let file = room.write("from/a.txt", "new");
    room.write("to/a.txt", "old");
    f.receive_files(&win, vec![file], room.0.join("to"), false, None);
    until(&mut f, &win, |f| f.queue.jobs[0].asking());
    // The numbers of the design.
    let mb = |n: f64| (n * 1024. * 1024.) as u64;
    f.queue.jobs[0].status.bytes = mb(70.3);
    f.queue.jobs[0].status.total = mb(109.8);
    let words = |obstacle| {
        assert!(f.ask_obstacle(&win, 0, &obstacle).is_none());
        crate::message::choice::tests::ASKED.take()
    };
    let safe = "The original files have not changed.";
    let share = ["70.3 MB of 109.8 MB", "Paused   ·   64%"];
    let space = words(Obstacle::Space {
        need: mb(39.5),
        free: mb(18.),
    });
    assert_eq!(space[0], "Not enough space");
    let (first, last) = ("The remaining files need 39.5 MB. ", " has 18 MB free.");
    assert!(space[1].starts_with(first) && space[1].ends_with(last));
    assert_eq!(space[2..], [safe, share[0], share[1]]);
    let gone = words(Obstacle::DestinationGone);
    let first = "to is not available. Connect the drive or choose another folder.";
    assert_eq!(gone[1..], [first, safe, share[0], share[1]]);
    f.queue.jobs[0].transfer.cancel();
    until(&mut f, &win, |f| f.queue.active() == 0);
    Ok(())
}

#[test]
fn a_closed_window_waits_for_the_answer_and_then_ends() -> Result<()> {
    let room = Room::new("close");
    let (win, mut f) = window(900)?;
    let file = room.write("from/a.txt", "new");
    room.write("to/a.txt", "old");
    f.receive_files(&win, vec![file], room.0.join("to"), true, None);
    until(&mut f, &win, |f| f.queue.jobs[0].asking());
    assert!(win.value(QUEUE_ITEM).contains("Already there: a.txt"));
    assert_eq!(win.value(QUEUE_PART), "Needs your choice");
    assert_eq!(win.value(QUEUE_MAIN), "Choose…");
    assert_eq!(room.text("to/a.txt"), "old");
    assert!(f.queue.signal().unwrap().asking);
    let told = signal::details(win.handle);
    assert!(told.len() == 1 && told[0].moving && told[0].items == 1);
    assert_eq!((&*told[0].from, &*told[0].to), ("from", "to"));
    // A pause from the taskbar does not take the question away.
    f.event(&win, Event::PauseTransfers(true))?;
    assert!(f.queue.jobs[0].asking());
    // Nobody answers in a test, so it goes on waiting.
    press(&win, &mut f, QUEUE_MAIN);
    assert!(f.queue.jobs[0].asking());

    assert!(!f.close(&win));
    win.take_events();
    let job = &f.queue.jobs[0];
    let choice = Choice::Both;
    let answer = Answer::Conflict { choice, all: false };
    job.transfer.answer(job.status.question, answer);
    until(&mut f, &win, |f| f.queue.active() == 0);
    assert!(win.take_events().iter().any(|e| matches!(e, Event::Close)));
    assert!(f.close(&win));
    assert_eq!(
        (room.text("to/a.txt"), room.text("to/a (2).txt")),
        ("old".into(), "new".into())
    );
    assert!(!room.0.join("from/a.txt").exists());
    Ok(())
}

#[test]
fn a_cancelled_move_keeps_the_rest_where_it_was() -> Result<()> {
    let room = Room::new("cancel");
    let (win, mut f) = window(900)?;
    let files = ["a.txt", "b.txt"].map(|n| room.write(&format!("from/{n}"), "new"));
    room.write("to/b.txt", "old");
    f.receive_files(&win, files.to_vec(), room.0.join("to"), true, None);
    until(&mut f, &win, |f| f.queue.jobs[0].asking());
    // An older change is not taken back while this one is not over.
    f.change_files(&win, operations::UNDO);
    assert!(f.pane().message.starts_with("Available when"));
    press(&win, &mut f, QUEUE_STOP);
    until(&mut f, &win, |f| f.queue.active() == 0);
    assert!(
        win.value(QUEUE_ITEM)
            .starts_with("Moving cancelled: 2 items. 1 of 2 items")
    );
    assert_eq!(
        (room.text("from/b.txt"), room.text("to/b.txt")),
        ("new".into(), "old".into())
    );
    assert!(room.0.join("to/a.txt").exists());
    Ok(())
}

#[test]
fn a_problem_stays_after_clearing_and_only_it_is_repeated() -> Result<()> {
    let room = Room::new("problem");
    let (win, mut f) = window(900)?;
    let files = ["a.txt", "b.txt"].map(|n| room.write(&format!("from/{n}"), "x"));
    let busy = fs::File::options().read(true).share_mode(0).open(&files[1]);
    f.receive_files(&win, files.to_vec(), room.0.join("to"), false, None);
    until(&mut f, &win, |f| f.queue.active() == 0);
    let said = win.value(QUEUE_ITEM);
    assert!(said.contains("b.txt: in use by another program"), "{said}");
    assert_eq!(win.value(QUEUE_PART + 1), "Not everything worked");
    assert!(!win.tab_stop(QUEUE_CLEAR));
    press(&win, &mut f, QUEUE_CLEAR);
    assert_eq!(f.queue.jobs.len(), 1);

    drop(busy);
    room.write("to/a.txt", "changed later");
    press(&win, &mut f, QUEUE_MAIN);
    until(&mut f, &win, |f| f.queue.active() == 0);
    assert!(win.value(QUEUE_ITEM).starts_with("Copied: 2 items. 2 B"));
    assert_eq!(
        (room.text("to/a.txt"), room.text("to/b.txt")),
        ("changed later".into(), "x".into())
    );
    Ok(())
}

#[test]
fn a_long_list_scrolls_by_keys_and_nothing_overlaps() -> Result<()> {
    let room = Room::new("list");
    let (win, mut f) = window(560)?;
    for n in 0..12 {
        let file = room.write(&format!("from/{n}.txt"), "x");
        f.receive_files(&win, vec![file], room.0.join("to"), false, None);
        until(&mut f, &win, |f| f.queue.active() == 0);
    }
    let shown = |f: &Files| f.queue.slots.iter().map(|s| s.0).collect::<Vec<_>>();
    let all: Vec<_> = f
        .queue_list()
        .iter()
        .filter_map(|row| match row {
            Row::Item(n) => Some(f.queue.jobs[*n].id),
            Row::Caption(_) => None,
        })
        .collect();
    assert_eq!((all[0], all.len()), (12, 12));
    assert_eq!(shown(&f)[0], 12);
    let mut id = QUEUE_ITEM;
    for job in &all[1..] {
        f.queue_key(&win, VK_DOWN, id, Modifiers::default());
        let slot = shown(&f).iter().position(|n| n == job).unwrap();
        id = QUEUE_ITEM + slot as u16;
        let [_, y, _, h] = win.placed(id).unwrap();
        assert!(y >= TOP && y + h <= 560 - 46, "{job}: {y} {h}");
    }
    f.queue_key(&win, VK_HOME, id, Modifiers::default());
    assert!(shown(&f)[0] == 12 && win.placed(QUEUE_PART + 2).is_some());
    assert_eq!(
        f.queue_key(&win, VK_ESCAPE, id, Modifiers::default()),
        Some(true)
    );
    assert!(!f.queue_shown() && win.placed(QUEUE_ITEM).is_none());
    Ok(())
}

#[test]
fn the_time_left_is_told_only_when_the_speed_is_steady() {
    let start = Instant::now();
    let at = |ms, bytes| (start + Duration::from_millis(ms), bytes);
    let steady = [at(0, 0), at(1500, 1500), at(3000, 3000)].into();
    assert_eq!(pace(&steady), Some((1000.0, true)));
    let uneven = [at(0, 0), at(1500, 100), at(3000, 3000)].into();
    assert!(pace(&uneven).is_some_and(|(_, steady)| !steady));
    assert_eq!(pace(&[at(0, 0), at(500, 900)].into()), None);
    assert_eq!(pace(&[at(0, 5), at(3000, 5)].into()), None);
}

#[test]
fn a_folder_stays_current_while_a_move_waits() -> Result<()> {
    let room = Room::new("current");
    let (win, mut f) = window(900)?;
    f.end_preview(&win);
    f.read(&win, room.0.join("from"), Move::Open);
    let file = room.write("from/a.txt", "new");
    room.write("to/a.txt", "old");
    until(&mut f, &win, |f| f.pane().ready());
    f.receive_files(&win, vec![file], room.0.join("to"), true, None);
    until(&mut f, &win, |f| f.queue.jobs[0].asking());
    room.write("from/later.txt", "x");
    until(&mut f, &win, |f| f.pane().ready());
    for _ in 0..500 {
        f.watch_timer(&win);
        f.ready(&win);
        if f.pane().view.len() == 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(f.pane().view.len(), 2);
    assert!(f.queue.jobs[0].asking());
    // The list does not hold the folder, so it could be moved as well.
    fs::rename(&room.0, room.0.with_extension("moved"))?;
    fs::rename(room.0.with_extension("moved"), &room.0)?;
    Ok(())
}

#[test]
fn an_archive_is_extracted_like_a_transfer() -> Result<()> {
    use new_win::native::archive::{Format, Level, Writer};
    let room = Room::new("archive");
    let _swept = Swept::new(&room.0);
    let (win, mut f) = window(900)?;
    let path = room.0.join("from/a.zip");
    let mut archive = Writer::create(&path, Format::Zip, Level::None, None).unwrap();
    for (name, data) in [("one.txt", "1"), ("../two.txt", "22")] {
        archive.add(name, false, data.len() as u64, None).unwrap();
        archive.write(data.as_bytes()).unwrap();
    }
    archive.finish().unwrap();
    f.start_unpacking(&win, path.clone(), room.0.join(r"to\a"), None, None);
    until(&mut f, &win, |f| f.queue.active() == 0);
    assert_eq!(room.text("to/a/one.txt"), "1");
    assert!(!room.0.join("to/two.txt").exists() && path.exists());
    let said = win.value(QUEUE_ITEM);
    assert!(said.starts_with("Extracted: a.zip. 1 of 2 items"), "{said}");
    assert!(said.contains("two.txt: its name is not allowed"), "{said}");
    // There is no password to try again with.
    assert_eq!(
        (win.tab_stop(QUEUE_MAIN), win.tab_stop(QUEUE_STOP)),
        (false, true)
    );
    f.end_preview(&win);
    f.change_files(&win, operations::UNDO);
    until(&mut f, &win, |f| f.operations.settled());
    assert!(!room.0.join("to/a").exists() && path.exists());
    Ok(())
}

#[test]
fn files_are_archived_like_a_transfer() -> Result<()> {
    use new_win::native::{
        archive::{Format, Level},
        shell::operations::Source,
    };
    let room = Room::new("pack");
    let _swept = Swept::new(&room.0);
    let (win, mut f) = window(900)?;
    let one = room.write("from/one.txt", "1");
    let pack = Pack {
        name: "a.zip".into(),
        format: Format::Zip,
        level: Level::Standard,
    };
    let to = room.0.join("to");
    f.start_packing(
        &win,
        vec![Source::Named(one.clone())],
        to.clone(),
        pack,
        None,
    );
    let told = signal::details(win.handle);
    assert_eq!((told[0].task, told[0].moving), (Task::Pack, false));
    until(&mut f, &win, |f| f.queue.active() == 0);
    assert!(one.exists() && to.join("a.zip").exists());
    let said = win.value(QUEUE_ITEM);
    assert!(said.starts_with("Archived: one.txt. 1 B"), "{said}");
    f.end_preview(&win);
    f.change_files(&win, operations::UNDO);
    until(&mut f, &win, |f| f.operations.settled());
    assert!(one.exists() && !to.join("a.zip").exists());
    Ok(())
}

#[test]
fn an_interrupted_copy_waits_for_a_decision() -> Result<()> {
    let room = Room::new("interrupted");
    let records = Some(room.0.join("records"));
    // The window ends while a question is open, as after a fault.
    let cut_off = |name: &str| -> Result<()> {
        let (win, mut f) = window(900)?;
        f.queue.records = records.clone();
        let names = [format!("from/{name}"), "from/b.txt".into()];
        let files = names.map(|n| room.write(&n, "new")).to_vec();
        room.write("to/b.txt", "old");
        f.receive_files(&win, files, room.0.join("to"), false, None);
        until(&mut f, &win, |f| f.queue.jobs[0].asking());
        Ok(())
    };
    let open = || -> Result<(Window, Files)> {
        let (win, mut f) = window(900)?;
        f.queue.records = records.clone();
        f.find_interrupted();
        until(&mut f, &win, |f| f.queue.interrupted() == 1);
        Ok((win, f))
    };
    let kept = || fs::read_dir(room.0.join("records")).unwrap().count();
    cut_off("a.txt")?;
    let (win, mut f) = open()?;
    assert_eq!(win.value(QUEUE_NAV), "Transfers, interrupted: 1");
    assert_eq!(win.value(QUEUE_MAIN), "Continue");
    assert_eq!(win.value(QUEUE_STOP), "Remove with its unfinished file");
    let said = win.value(QUEUE_ITEM);
    let start = "Copying interrupted: 2 items. ";
    assert!(said.starts_with(start) && !said[start.len()..].contains("items"));
    assert!(f.queue_text(&win).is_none());
    f.end_preview(&win);
    let (_, text, _) = f.queue_text(&win).unwrap();
    assert_eq!(text, "A transfer was interrupted");
    // Nothing goes on by itself, and the window can be closed.
    assert_eq!((room.text("to/b.txt"), f.queue.active()), ("old".into(), 0));
    assert!(f.close(&win));
    drop((win, f));

    let (win, mut f) = open()?;
    press(&win, &mut f, QUEUE_MAIN);
    until(&mut f, &win, |f| f.queue.jobs[0].asking());
    assert_eq!(f.queue.interrupted(), 0);
    let job = &f.queue.jobs[0];
    let choice = Choice::Replace;
    let answer = Answer::Conflict { choice, all: false };
    job.transfer.answer(job.status.question, answer);
    until(&mut f, &win, |f| f.queue.active() == 0);
    let said = win.value(QUEUE_ITEM);
    assert!(said.starts_with("Copied: 2 items. 6 B"), "{said}");
    assert_eq!((room.text("to/b.txt"), kept()), ("new".into(), 0));
    drop((win, f));

    cut_off("c.txt")?;
    let (win, mut f) = open()?;
    press(&win, &mut f, QUEUE_STOP);
    until(&mut f, &win, |f| f.queue.jobs.is_empty());
    for _ in 0..200 {
        if kept() == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!((kept(), room.text("to/c.txt")), (0, "new".into()));
    assert_eq!(room.text("to/b.txt"), "old");
    Ok(())
}

#[test]
fn chosen_files_go_to_the_pane_that_f6_opens() -> Result<()> {
    let room = Room::new("across");
    let _swept = Swept::new(&room.0);
    room.write("from/a.txt", "a");
    room.write("from/b.txt", "b");
    let (win, mut f) = window(900)?;
    f.end_preview(&win);
    let open = |f: &mut Files, folder: &str| {
        let folder = room.0.join(folder);
        f.read(&win, folder.clone(), Move::Open);
        until(f, &win, |f| {
            f.pane().ready() && f.pane().location.path == folder
        });
    };
    let press = |f: &mut Files, key| {
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let list = f.list();
        f.key_with_modifiers(&win, key, list, ctrl);
    };
    let choose = |f: &mut Files| {
        let list = f.list();
        win.rows(list, f.pane().view.clone(), Some(0), true);
        f.select(&win, list);
    };
    open(&mut f, "from");
    f.change(&win, SPLIT);
    // Both panes show the same folder, so there is nowhere to go.
    choose(&mut f);
    press(&mut f, VK_F5);
    assert!(f.queue.jobs.is_empty());
    f.activate_pane(&win, 1);
    open(&mut f, "to");
    f.activate_pane(&win, 0);
    choose(&mut f);
    press(&mut f, VK_F5);
    until(&mut f, &win, |f| f.queue.active() == 0);
    assert_eq!(room.text("to/a.txt"), "a");
    assert!(room.0.join("from/a.txt").exists());
    fs::remove_file(room.0.join("to/a.txt")).unwrap();
    press(&mut f, VK_F6);
    until(&mut f, &win, |f| f.queue.active() == 0);
    assert_eq!(room.text("to/a.txt"), "a");
    assert!(!room.0.join("from/a.txt").exists() && room.0.join("from/b.txt").exists());
    assert_eq!(f.tab().active, 0);

    // What the other folder has in the same state is not chosen.
    let [from, to] = ["from", "to"].map(|folder| room.0.join(folder));
    fs::copy(from.join("b.txt"), to.join("b.txt")).unwrap();
    room.write("from/c.txt", "new");
    room.write("to/c.txt", "older one");
    let different = |f: &mut Files| {
        for (pane, folder) in [(1, "to"), (0, "from")] {
            f.activate_pane(&win, pane);
            open(f, folder);
        }
        f.action(&win, operations::DIFFERENT);
        let pane = f.pane();
        let rows = pane.selection.rows.iter();
        rows.map(|&row| pane.view.value(row, 0)).collect::<Vec<_>>()
    };
    assert_eq!(different(&mut f), ["c.txt"]);
    fs::copy(from.join("c.txt"), to.join("c.txt")).unwrap();
    assert!(different(&mut f).is_empty() && f.pane().message.ends_with(" 2."));
    // Nobody looked into these folders, so nobody may think they are the same.
    for folder in [&from, &to] {
        fs::create_dir(folder.join("set")).unwrap();
    }
    room.write("from/set/only here.txt", "new");
    assert!(different(&mut f).is_empty());
    let said = "differs from pane 2. Folders with the same name were not compared inside.";
    assert!(f.pane().message.ends_with(said), "{}", f.pane().message);
    room.write("from/c.txt", "newest of all");
    assert_eq!(different(&mut f), ["c.txt"]);
    assert!(f.pane().message.starts_with("Folders with"));
    // The files of subfolders would lose their places on the way.
    f.search_store = Some(new_win::start::scope::Store(room.0.join("none")));
    f.toggle_search(&win);
    until(&mut f, &win, |f| {
        f.pane().ready() && f.pane().depth.active()
    });
    let before = f.pane().selection.rows.clone();
    f.action(&win, operations::DIFFERENT);
    assert_eq!(f.pane().selection.rows, before);
    Ok(())
}

#[test]
fn a_finished_copy_can_be_compared_with_its_original() -> Result<()> {
    let room = Room::new("check");
    let _swept = Swept::new(&room.0);
    let (win, mut f) = window(900)?;
    let files = vec![
        room.write("from/a.txt", "a"),
        room.write("from/b.txt", "bb"),
    ];
    f.receive_files(&win, files, room.0.join("to"), false, None);
    assert!(!win.tab_stop(QUEUE_CHECK));
    until(&mut f, &win, |f| f.queue.active() == 0);
    assert_eq!(win.value(QUEUE_CHECK), "Compare with the original");
    press(&win, &mut f, QUEUE_CHECK);
    assert_eq!((f.queue.jobs.len(), f.queue.active()), (1, 1));
    until(&mut f, &win, |f| f.queue.active() == 0);
    let said = win.value(QUEUE_ITEM);
    let start = "Compared: 2 items. all copies match their originals   ·   3 B";
    assert!(said.starts_with(start), "{said}");

    room.write("to/a.txt", "x");
    press(&win, &mut f, QUEUE_CHECK);
    until(&mut f, &win, |f| f.queue.active() == 0);
    let said = win.value(QUEUE_ITEM);
    assert!(said.contains("a.txt: differs from the original"), "{said}");
    assert_eq!(win.value(QUEUE_PART + 1), "Not everything worked");
    // Nothing repairs a copy by itself, and the comparison can be repeated.
    assert!(win.placed(QUEUE_MAIN).is_none() && win.tab_stop(QUEUE_CHECK));

    // A part of a copy is not "all copies", and what is missing stays in sight.
    let there = room.write("from/d.txt", "d");
    let away = room.write("from/e.txt", "e");
    let held = fs::File::options().read(true).share_mode(0).open(&away);
    f.receive_files(&win, vec![there, away], room.0.join("to"), false, None);
    until(&mut f, &win, |f| f.queue.active() == 0);
    drop(held);
    let partly = f.queue.jobs.pop().unwrap();
    assert_eq!((partly.status.files, partly.status.count), (1, 2));
    assert!(!partly.can_check());

    // The original of a moved file is not there any more.
    let file = room.write("from/c.txt", "c");
    f.receive_files(&win, vec![file], room.0.join("to"), true, None);
    until(&mut f, &win, |f| f.queue.active() == 0);
    assert!(win.value(QUEUE_ITEM + 1).starts_with("Moved: c.txt"));
    assert!(win.placed(QUEUE_CHECK + 1).is_none());
    Ok(())
}
