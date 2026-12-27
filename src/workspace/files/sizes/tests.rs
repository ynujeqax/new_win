use super::*;
use std::fs;

struct Sample(PathBuf);

impl Drop for Sample {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn window(name: &str) -> Result<(Sample, Window, Files)> {
    let root = std::env::temp_dir().join(format!("nw-auto-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for folder in ["alpha", "beta", "gamma"] {
        fs::create_dir_all(root.join("files").join(folder))?;
        fs::write(root.join("files").join(folder).join("data"), folder)?;
        // Windows writes the new time of the folder down when it is opened.
        fs::read_dir(root.join("files").join(folder))?.count();
    }
    let sample = Sample(root);
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1584, 960)?;
    let mut f = Files::new(&mut win, sample.0.join("files"), Vec::new())?;
    f.sizes.store = Some(Store(sample.0.join("store")));
    f.layout(&win);
    f.initial_read(&win, None, None);
    until(&mut f, &win, |f| f.pane().ready());
    Ok((sample, win, f))
}

/// A held mouse button puts the work off, so repeat like the timer does.
fn until(f: &mut Files, win: &Window, done: impl Fn(&Files) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !done(f) {
        assert!(Instant::now() < deadline, "{:?}", shown(f));
        f.ready(win);
        f.watch_timer(win);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn shown(f: &Files) -> Vec<String> {
    let view = &f.pane().view;
    (0..view.len()).map(|row| view.value(row, 2)).collect()
}

fn rest(f: &mut Files, win: &Window) {
    for _ in 0..10 {
        f.watch_timer(win);
        f.ready(win);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn other_folders_are_measured_only_after_a_choice() -> Result<()> {
    let (sample, win, mut f) = window("choice")?;
    let unknown = ["—"; 3];
    f.sizes.still = Some((0, 3, Instant::now() - 2 * STILL));
    rest(&mut f, &win);
    assert!(shown(&f) == unknown && f.scan.is_none());

    f.set_sizes(&win, Mode::Visible);
    // Its answer must not arrive after the next choice.
    f.sizes.mode = Mode::Manual;
    f.sizes.still = None;
    until(&mut f, &win, |f| f.sizes.mode == Mode::Visible);
    // The list has only just appeared.
    f.sizes.still = Some((0, 3, Instant::now()));
    f.next_size(&win);
    assert!(f.scan.is_none());
    f.sizes.still = Some((0, 3, Instant::now() - 2 * STILL));
    until(&mut f, &win, |f| shown(f) == ["5 B", "4 B", "5 B"]);
    assert!(f.pane().selected().is_none() && f.scan.is_none());
    let store = Store(sample.0.join("store"));
    until(&mut f, &win, |_| store.load().ok() == Some(Mode::Visible));

    // A changed folder keeps its size with a mark until it is measured.
    f.set_sizes(&win, Mode::Manual);
    fs::write(sample.0.join(r"files\beta\more"), "123456")?;
    // Windows writes the new time of the folder down when it is opened.
    fs::read_dir(sample.0.join(r"files\beta"))?.count();
    until(&mut f, &win, |f| shown(f)[1] == "~ 4 B");
    assert_eq!(shown(&f), ["5 B", "~ 4 B", "5 B"]);
    win.rows(LIST, f.pane().view.clone(), Some(1), true);
    f.select(&win, LIST);
    assert!(!f.size_requested(), "only manually");
    let has = |title| (DETAIL_KEY..PICTURE).any(|id| win.value(id) == title);
    assert!(has("Out of date"));
    f.action(&win, MEASURE);
    until(&mut f, &win, |f| shown(f)[1] == "10 B");
    assert!(has("Measured") && !has("Out of date"));
    assert!(!win.value(DETAIL_PIXELS).is_empty(), "the space on disk");
    Ok(())
}

#[test]
fn a_selection_goes_first_and_a_stop_lasts_until_the_next_one() -> Result<()> {
    let (_sample, win, mut f) = window("stop")?;
    f.sizes.mode = Mode::Visible;
    let row = f.pane().listed_row(0).unwrap();
    f.pane().begin_size_of(Some(0));
    f.sizes.running = true;
    f.scan_size(&win, row);
    assert!(f.pane().measuring() && !f.pane().measuring_selected());
    let first = f.scan.clone().unwrap();
    win.rows(LIST, f.pane().view.clone(), Some(2), true);
    f.select(&win, LIST);
    assert!(cancelled(&first) && f.size_due.is_some());
    f.start_size(&win);
    assert!(f.pending_size);
    until(&mut f, &win, |f| shown(f)[2] == "5 B");

    // The rest waits for a new selection after a stop.
    f.stop_size(&win);
    f.halt_sizes();
    until(&mut f, &win, |f| f.scan.is_none());
    let before = shown(&f);
    f.sizes.still = Some((0, 3, Instant::now() - 2 * STILL));
    rest(&mut f, &win);
    assert_eq!(shown(&f), before);
    // A question in the menu needs neither the choice nor a pause.
    f.sizes.mode = Mode::Manual;
    f.measure_rows(&win, vec![0, 1, 2]);
    until(&mut f, &win, |f| shown(f) == ["5 B", "4 B", "5 B"]);
    until(&mut f, &win, |f| f.sizes.asked.is_none());
    Ok(())
}

#[test]
fn a_selected_folder_waits_for_the_end_of_a_copy() -> Result<()> {
    let (sample, win, mut f) = window("calm")?;
    fs::write(sample.0.join("note.txt"), "x")?;
    fs::create_dir(sample.0.join("to"))?;
    let files = vec![sample.0.join("note.txt")];
    f.receive_files(&win, files, sample.0.join("to"), false, None);
    assert!(f.queue.working());
    win.rows(LIST, f.pane().view.clone(), Some(0), true);
    f.select(&win, LIST);
    f.size_due = Some(Instant::now());
    f.size_timer(&win);
    // It can still be asked for.
    assert!(f.scan.is_none() && f.sizes.later && !f.size_requested());
    let deadline = Instant::now() + Duration::from_secs(8);
    while f.queue.working() {
        assert!(Instant::now() < deadline);
        f.ready(&win);
        f.queue_changed(&win);
        std::thread::sleep(Duration::from_millis(5));
    }
    f.watch_timer(&win);
    assert!(!f.sizes.later && f.size_due.is_some());
    f.size_due = Some(Instant::now());
    f.size_timer(&win);
    until(&mut f, &win, |f| shown(f)[0] == "5 B");
    Ok(())
}

#[test]
fn a_copy_stops_the_scan_of_a_selection_but_not_one_that_was_asked_for() -> Result<()> {
    let (sample, win, mut f) = window("yield")?;
    fs::write(sample.0.join("note.txt"), "note")?;
    for (n, asked) in [false, true].into_iter().enumerate() {
        win.rows(LIST, f.pane().view.clone(), Some(n), true);
        f.select(&win, LIST);
        // The selection alone has already set its timer.
        f.stop_size(&win);
        if asked {
            f.action(&win, MEASURE);
        } else {
            // The hidden window of a test is never in front.
            f.sizes.unasked = true;
            f.start_size(&win);
        }
        // The answer waits in the channel until ready() is called.
        assert!(f.scan.as_ref().is_some_and(|s| !cancelled(s)));
        let to = sample.0.join(format!("to {n}"));
        fs::create_dir(&to)?;
        f.receive_files(&win, vec![sample.0.join("note.txt")], to, false, None);
        assert!(f.queue.working());
        assert_eq!(f.scan.as_ref().is_some_and(cancelled), !asked);
        assert_eq!(f.sizes.later, !asked);
        let deadline = Instant::now() + Duration::from_secs(8);
        while f.queue.working() || f.scan.is_some() {
            assert!(Instant::now() < deadline);
            f.ready(&win);
            f.queue_changed(&win);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(shown(&f)[n], if asked { "4 B" } else { "—" });
    }
    Ok(())
}

#[test]
fn several_folders_show_a_strip_until_they_are_done_or_stopped() -> Result<()> {
    let (sample, win, mut f) = window("batch")?;
    fs::write(sample.0.join(r"files\note.txt"), "x")?;
    until(&mut f, &win, |f| f.pane().view.len() == 4);
    f.sizes.mode = Mode::Manual;
    let list = win.placed(LIST).unwrap();
    assert!(win.placed(TASK_STOP).is_none());
    f.select_all_rows(&win, LIST);
    assert!(f.can_measure_group() && !f.can_measure());

    // Nothing is finished while another scan has the place.
    let other = Token::default();
    f.scan = Some(other.clone());
    f.action(&win, MEASURE);
    assert!(cancelled(&other));
    // The start is set by hand, so a slow computer changes nothing.
    let hour = Duration::from_secs(3600);
    f.sizes.asked.as_mut().unwrap().since = Instant::now() + hour;
    f.watch_timer(&win);
    assert!(win.placed(TASK_STOP).is_none(), "it may be done at once");
    f.sizes.asked.as_mut().unwrap().since = Instant::now() - LONG;
    f.watch_timer(&win);
    assert_eq!(
        win.value(TASK_NOTE),
        "0 of 3 folders scanned. You can keep browsing."
    );
    // The file is not counted, and the list makes room.
    assert_eq!(win.placed(LIST).unwrap()[1], list[1] + 93);
    f.action(&win, TASK_STOP);
    assert!(f.sizes.asked.is_none() && win.placed(TASK_STOP).is_none());
    assert_eq!(win.placed(LIST).unwrap()[1], list[1]);
    assert!(f.pane().grouped(), "the selection stays");

    f.scan = None;
    f.action(&win, MEASURE);
    assert_eq!(f.sizes.asked.as_ref().map(|b| b.total), Some(3));
    // A folder that has left the list is not counted either.
    f.sizes
        .asked
        .as_mut()
        .unwrap()
        .left
        .push_back("gone".into());
    f.sizes.asked.as_mut().unwrap().total += 1;
    until(&mut f, &win, |f| f.sizes.asked.is_none());
    assert_eq!(shown(&f)[..3], ["5 B", "4 B", "5 B"]);
    assert_eq!(win.value(INFO + 2), "15 B");
    assert!(win.placed(TASK).is_none());
    assert_eq!(win.placed(LIST).unwrap()[1], list[1]);
    Ok(())
}

#[test]
fn the_same_folder_in_another_pane_gets_the_size_too() -> Result<()> {
    let (_sample, win, mut f) = window("beside")?;
    f.sizes.mode = Mode::Manual;
    f.tab_mut().split();
    f.layout(&win);
    let row = f.pane().folder_row(OsStr::new("beta")).unwrap();
    f.measure_rows(&win, vec![row]);
    until(&mut f, &win, |f| f.scan.is_none() && f.batch().is_none());
    let sizes = |f: &Files| {
        let view = |pane: &Pane| {
            (0..3)
                .map(|row| pane.view.value(row, 2))
                .collect::<Vec<_>>()
        };
        f.tab().panes.iter().map(view).collect::<Vec<_>>()
    };
    assert_eq!(sizes(&f), [["—", "4 B", "—"]; 2]);
    // Another folder has nothing to do with it.
    f.tab_mut().panes[1].location.path.push("elsewhere");
    f.measure_rows(&win, vec![0]);
    until(&mut f, &win, |f| f.scan.is_none() && f.batch().is_none());
    assert_eq!(sizes(&f), [["5 B", "4 B", "—"], ["—", "4 B", "—"]]);
    Ok(())
}
