use super::*;
use std::time::{Duration, SystemTime};

fn item(path: &str, hours: u64, size: u64, folder: bool) -> Deleted {
    let name = path.replace(['\\', ':'], "");
    Deleted {
        back: path.into(),
        bin: format!(r"Q:\$Recycle.Bin\$R{name}").into(),
        time: Some(SystemTime::now() - Duration::from_secs(hours * 3600 + 86_400 * 3)),
        size,
        folder,
    }
}

fn items() -> Vec<Deleted> {
    vec![
        item(r"Q:\Orbit\Proof 10.png", 1, 300, false),
        item(r"Q:\Orbit\Proof 9.png", 5, 100, false),
        item(r"Q:\Audio\take.flac", 3, 200, false),
        item(r"R:\Delivery", 9, 900, true),
    ]
}

fn listed(items: Vec<Deleted>) -> Answer {
    Answer {
        done: Done::Listed,
        list: Ok((items, 0)),
    }
}

fn window() -> Result<(Window, Files)> {
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1400, 900)?;
    let mut f = Files::new(&mut win, r"Q:\Folder".into(), vec![])?;
    f.layout(&win);
    f.event(&win, Event::Button(BIN_NAV))?;
    f.bin_ready(&win, listed(items()));
    Ok((win, f))
}

fn names(f: &Files) -> Vec<String> {
    (0..f.bin.table.len())
        .map(|row| f.bin.table.value(row, 0))
        .collect()
}

fn choose(win: &Window, f: &mut Files, rows: &[usize]) {
    let selection = Selection {
        rows: rows.to_vec(),
        focus: rows.first().copied(),
        mark: rows.first().copied(),
    };
    controls::table(win.child(BIN), BIN, f.bin.table.clone(), &selection, false);
    f.bin_selection(win);
}

#[test]
fn the_bin_lists_what_was_deleted_and_sorts_every_column() -> Result<()> {
    let (win, mut f) = window()?;
    let newest = ["Delivery", "Proof 10.png", "take.flac", "Proof 9.png"];
    assert_eq!(names(&f), newest);
    assert_eq!(f.bin.table.value(1, 2), r"Q:\Orbit");
    assert_eq!(f.bin.table.value(0, 3), "900 B");
    assert_eq!(win.value(STATUS), "4 items");
    assert!(!win.tab_stop(BIN_RESTORE) && win.tab_stop(BIN_EMPTY));
    // Numbers in names go by value, folders stay first.
    f.event(&win, Event::Column(BIN, 0))?;
    assert_eq!(
        names(&f),
        ["Delivery", "Proof 9.png", "Proof 10.png", "take.flac"]
    );
    f.event(&win, Event::Column(BIN, 3))?;
    assert_eq!(
        names(&f),
        ["Delivery", "Proof 10.png", "take.flac", "Proof 9.png"]
    );
    f.event(&win, Event::Column(BIN, 2))?;
    assert_eq!(f.bin.table.value(0, 2), r"Q:\Audio");
    Ok(())
}

#[test]
fn a_shortcut_has_the_same_name_as_in_its_folder() -> Result<()> {
    let (win, mut f) = window()?;
    let items = vec![
        item(r"Q:\Orbit\Blender.lnk", 1, 1, false),
        item(r"Q:\Orbit\Folder.lnk", 2, 0, true),
    ];
    f.bin_ready(&win, listed(items));
    assert_eq!(names(&f), ["Folder.lnk", "Blender"]);
    Ok(())
}

#[test]
fn a_search_keeps_the_selection_and_never_limits_emptying() -> Result<()> {
    let (win, mut f) = window()?;
    choose(&win, &mut f, &[1, 2]);
    assert!(win.tab_stop(BIN_RESTORE) && win.tab_stop(BIN_ERASE));
    win.text(BIN_FIND, "proof");
    f.event(&win, Event::Change(BIN_FIND))?;
    assert_eq!(names(&f), ["Proof 10.png", "Proof 9.png"]);
    let chosen = f.bin_selected(&win);
    assert!(chosen.len() == 1 && chosen[0].back == items()[0].back);
    assert_eq!(win.value(STATUS), "2 of 4   ·   1 selected");
    let one = erase_question(&win, &chosen, false);
    assert!(
        one.starts_with("Permanently delete 1 item?\nProof 10.png, 300 B."),
        "{one}"
    );
    let all = erase_question(&win, &f.bin.table.all.items, true);
    assert!(
        all.contains("4 items, 1.5 KB") && all.ends_with("cannot be undone."),
        "{all}"
    );
    // Without an answer nothing starts.
    f.bin_action(&win, BIN_EMPTY);
    assert!(f.bin.job.is_none() && f.bin.table.all.items.len() == 4);

    win.text(BIN_FIND, "absent");
    f.event(&win, Event::Change(BIN_FIND))?;
    assert_eq!(win.value(EMPTY_TITLE), "No matches");
    assert_eq!(
        f.bin_key(&win, VK_ESCAPE, BIN_FIND, Modifiers::default()),
        Some(true)
    );
    assert!(f.bin_shown() && names(&f).len() == 4 && win.placed(EMPTY_TITLE).is_none());
    assert_eq!(
        f.bin_key(&win, VK_ESCAPE, BIN, Modifiers::default()),
        Some(true)
    );
    assert!(!f.bin_shown() && win.placed(BIN).is_none() && win.placed(ADDRESS).is_some());
    Ok(())
}

#[test]
fn the_result_says_what_really_happened() -> Result<()> {
    let (win, mut f) = window()?;
    let mut finish = |action, result: io::Result<usize>, left: usize| {
        let answer = Answer {
            done: Done::Finished(action, items(), result),
            list: Ok((items()[..left].to_vec(), 0)),
        };
        f.bin_ready(&win, answer);
        win.value(STATUS)
    };
    assert_eq!(
        finish(Action::Erase, Ok(4), 0),
        "Deleted permanently: 4 items"
    );
    assert_eq!(win.value(EMPTY_TITLE), "Recycle Bin is empty");
    assert_eq!(
        finish(Action::Erase, Ok(3), 1),
        "Deleted 3 of 4. The rest stay in the bin."
    );
    let changed = finish(Action::Restore, Err(io::ErrorKind::InvalidData.into()), 4);
    assert!(changed.contains("Nothing was done"), "{changed}");
    // A bin that cannot be read is not an empty one.
    let answer = Answer {
        done: Done::Listed,
        list: Err(io::ErrorKind::PermissionDenied.into()),
    };
    f.bin.table = Rc::default();
    f.bin.message.clear();
    f.bin_ready(&win, answer);
    assert_eq!(win.value(EMPTY_TITLE), "Recycle Bin unavailable");
    Ok(())
}

#[test]
fn every_taken_name_gets_an_answer_and_closing_one_question_stops_all() {
    use shell::transfer::{Clash, Facts};
    let taken: Vec<_> = items()
        .iter()
        .map(|item| {
            let facts = |path: &Path| Facts {
                path: path.to_owned(),
                size: 1,
                modified: None,
            };
            Conflict {
                clash: if item.folder {
                    Clash::Folders
                } else {
                    Clash::Files
                },
                incoming: facts(&item.bin),
                existing: facts(&item.back),
                following: 0,
            }
        })
        .collect();
    let answer = |choice, all| Some(Reaction::Conflict { choice, all });
    let mut answers = vec![
        answer(Choice::Skip, false),
        answer(Choice::Replace, true),
        answer(Choice::Both, false),
    ]
    .into_iter();
    let (left, replace) = decide(items(), &taken, |_| answers.next().unwrap()).unwrap();
    assert!(answers.next().is_none());
    let old: Vec<_> = taken[1..3]
        .iter()
        .map(|c| c.existing.path.clone())
        .collect();
    assert!(left.len() == 3 && replace == old);
    let mut answers = vec![answer(Choice::Replace, false), None].into_iter();
    assert!(decide(items(), &taken, |_| answers.next().unwrap()).is_none());
}

#[test]
fn commands_fit_in_both_languages_and_a_restored_file_can_be_shown() -> Result<()> {
    use new_win::start::settings::Language;
    let (win, mut f) = window()?;
    let place = std::env::temp_dir().join(format!("nw-shown-{}", std::process::id()));
    std::fs::create_dir_all(&place).unwrap();
    f.bin.restored = Some(place.clone());
    for language in [Language::English, Language::Ukrainian] {
        win.test_language(language);
        for width in [660, 900, 1024, 1400] {
            win.resize_hidden(width, 700)?;
            f.layout(&win);
            win.check_grounds();
            let mut end = 0;
            for id in [BIN_RESTORE, BIN_ERASE, BIN_ALL, BIN_EMPTY, BIN_SHOW] {
                let [x, _, w, _] = win.placed(id).unwrap();
                let gap = match id {
                    BIN_ERASE | BIN_EMPTY => x == end + 9,
                    // A line stands in the middle.
                    BIN_ALL => x == end + 19,
                    _ => x >= end + 9,
                };
                assert!(gap && x + w <= width, "{id} at {width}, {language:?}");
                end = x + w;
            }
        }
    }
    f.bin_action(&win, BIN_SHOW);
    assert!(!f.bin_shown());
    let read = f.pane().pending.as_ref().unwrap();
    assert_eq!(read.reveal.as_deref(), place.file_name());
    std::fs::remove_dir(place).unwrap();
    Ok(())
}

#[test]
fn an_empty_bin_has_nothing_to_press_and_leads_to_what_came_back() -> Result<()> {
    let (win, mut f) = window()?;
    let commands = [BIN_FIND, BIN_RESTORE, BIN_ERASE, BIN_ALL, BIN_EMPTY];
    assert!(commands.iter().all(|&id| win.placed(id).is_some()));
    win.text(BIN_FIND, "proof");
    f.event(&win, Event::Change(BIN_FIND))?;
    f.bin_ready(&win, listed(Vec::new()));
    assert!(commands.iter().all(|&id| win.placed(id).is_none()));
    assert!(win.placed(BIN_SHOW).is_none() && win.placed(STATUS).is_none());
    assert_eq!(win.value(EMPTY_TITLE), "Recycle Bin is empty");
    f.bin.restored = Some(r"Q:\Orbit".into());
    f.bin_ready(&win, listed(Vec::new()));
    assert!(win.tab_stop(BIN_SHOW));
    // The next deleted file is shown whatever was searched for before.
    f.bin_ready(&win, listed(items()));
    assert!(commands.iter().all(|&id| win.placed(id).is_some()));
    assert_eq!((names(&f).len(), win.value(STATUS)), (4, "4 items".into()));
    // A drive that did not answer is not an empty bin.
    let answer = Answer {
        done: Done::Listed,
        list: Ok((Vec::new(), 1)),
    };
    f.bin_ready(&win, answer);
    assert_eq!(win.value(EMPTY_TITLE), "Some items are unavailable");
    assert!(win.placed(BIN_FIND).is_some());
    Ok(())
}

#[test]
fn everything_comes_back_only_after_an_answer() {
    let work = || {
        let (win, mut f) = window().unwrap();
        win.unhide();
        assert!(win.tab_stop(BIN_ALL) && !win.tab_stop(BIN_RESTORE));
        let text = restore_question(&win, &f.bin.table.all.items);
        assert!(
            text.starts_with("Restore everything?\nThe Recycle Bin holds 4 items, 1.5 KB."),
            "{text}"
        );
        let asked = crate::message::tests::agree(|| f.bin_action(&win, BIN_ALL));
        assert_eq!(asked, ["Restore everything?"]);
    };
    std::thread::spawn(move || crate::message::tests::unseen(work))
        .join()
        .unwrap();
}

#[test]
fn items_of_a_missing_drive_ask_for_another_folder_and_stay() {
    let work = || {
        let (win, mut f) = window().unwrap();
        win.unhide();
        choose(&win, &mut f, &[0]);
        let answer = Answer {
            done: Done::Missing(items(), true),
            list: Ok((items(), 0)),
        };
        let asked = crate::message::tests::agree(|| f.bin_ready(&win, answer));
        assert_eq!(asked, ["The drive is not connected"]);
        // Nothing starts until there is a folder, and no old one is made.
        assert!(f.bin.job.is_none() && f.bin.table.len() == 4);
    };
    std::thread::spawn(move || crate::message::tests::unseen(work))
        .join()
        .unwrap();
}
