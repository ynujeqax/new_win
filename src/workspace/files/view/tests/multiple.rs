use super::*;
use crate::workspace::controls::send;
use std::fs;
use windows::Win32::{
    Foundation::{POINT, RECT},
    UI::{Controls::*, WindowsAndMessaging::GetWindowRect},
};

mod details;
mod document;
mod gallery;
mod live;
mod media;
mod picture;

struct Sample(PathBuf);

impl Sample {
    fn open(label: &str) -> Result<(Self, Window, Files)> {
        let root =
            std::env::temp_dir().join(format!("new_win-multi-{label}-{}", std::process::id()));
        fs::create_dir(&root)?;
        let sample = Self(root);
        fs::create_dir(sample.0.join("folder"))?;
        for (name, data) in [("a.txt", "aa"), ("b.pdf", "bbbb"), ("c.TXT", "ccc")] {
            fs::write(sample.0.join(name), data)?;
        }
        let (win, mut f) = fixture()?;
        // Handed-off history must contain only real, absolute locations.
        f.pane_mut().location = new_win::files::Location::new(sample.0.clone());
        f.read(&win, sample.0.clone(), Move::Open);
        complete(&mut f, &win);
        Ok((sample, win, f))
    }
}

impl Drop for Sample {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn change(win: &Window, id: u16, row: usize, on: bool) {
    let item = LVITEMW {
        stateMask: LVIS_SELECTED,
        state: if on {
            LVIS_SELECTED
        } else {
            Default::default()
        },
        ..Default::default()
    };
    send(
        win.child(id),
        LVM_SETITEMSTATE,
        row,
        std::ptr::from_ref(&item) as isize,
    );
}

fn count(win: &Window, id: u16) -> isize {
    send(win.child(id), LVM_GETSELECTEDCOUNT, 0, 0)
}

fn names(win: &Window, f: &Files) -> Vec<String> {
    let native = Selection::read(win.child(f.list()));
    assert_eq!(native.rows, f.pane().selection.rows);
    native
        .rows
        .iter()
        .map(|&i| f.pane().view.value(i, 0))
        .collect()
}

/// Every page of a window in four sizes and in both languages: what lights up
/// stays away from its neighbours, and a single command is as wide as what it
/// holds.
#[test]
fn what_lights_up_keeps_its_distance_on_every_page() -> Result<()> {
    use new_win::start::settings::Language;
    let (_sample, win, mut f) = Sample::open("grounds")?;
    let list = f.list();
    for language in [Language::English, Language::Ukrainian] {
        win.test_language(language);
        f.event(&win, Event::Preferences)?;
        for (w, h) in [(1840, 990), (1300, 990), (1000, 640), (640, 480)] {
            win.resize_hidden(w, h)?;
            f.layout(&win);
            let check = |win: &Window, single: &[u16]| {
                win.check_grounds();
                for &id in [SETTINGS, PLACE_MENU].iter().chain(single) {
                    win.check_width(id);
                }
            };
            check(&win, &[]);
            for row in [0, 1] {
                win.rows(list, f.pane().view.clone(), Some(row), true);
                f.select(&win, list);
                f.layout(&win);
                check(&win, &[DETAIL_LABEL]);
            }
            f.switch_view(&win, true);
            f.layout(&win);
            check(&win, &[]);
            f.switch_view(&win, false);
            f.change(&win, SPLIT);
            f.layout(&win);
            check(&win, &[]);
            f.change(&win, MERGE);
            for page in [HOME, FAVORITES, QUEUE_NAV] {
                f.change(&win, ADD_TAB);
                f.open_place(&win, page);
                f.layout(&win);
                check(&win, &[]);
                f.change(&win, CLOSE_TAB);
            }
        }
    }
    Ok(())
}

#[test]
fn the_notice_stays_small_and_in_the_corner_of_the_files() -> Result<()> {
    use crate::workspace::chrome::Offer;
    use new_win::start::settings::Language;
    let (_sample, win, mut f) = Sample::open("notice")?;
    for language in [Language::English, Language::Ukrainian] {
        win.test_language(language);
        f.event(&win, Event::Preferences)?;
        for (w, h) in [(1840, 990), (1300, 800), (1000, 640), (640, 480)] {
            win.resize_hidden(w, h)?;
            for split in [false, true] {
                f.change(&win, if split { SPLIT } else { MERGE });
                for (look, name) in [
                    (Offer::Recycled, "a long name of a picture 20261227.jpg"),
                    (Offer::Renamed, ""),
                    (Offer::Label, ""),
                ] {
                    let text = win.tr("moved to the Recycle Bin", "переміщено до Кошика");
                    f.offer(&win, look, name, text.into());
                    f.layout(&win);
                    let at = format!("{language:?} {w} {split}");
                    let [x, y, wide, high] = win.placed(OFFER).unwrap();
                    let last = (0..4).rev().find_map(|n| win.placed(LIST + n)).unwrap();
                    let end = f.side_panel(&win).map_or(last[0] + last[2], |s| s.x);
                    assert!(wide <= 380 && high == 36, "{at}: {wide}");
                    assert!(
                        x >= last[0] && (12..=16).contains(&(end - x - wide)),
                        "{at}"
                    );
                    let below = last[1] + last[3] - y - high;
                    assert!((8..=16).contains(&below), "{at}: {below}");
                    let undo = win.placed(OFFER_UNDO).unwrap();
                    assert_eq!(undo[1] - y, 5, "{at}");
                    assert_eq!(x + wide - undo[0] - undo[2], 5, "{at}");
                    win.check_grounds();
                }
            }
        }
    }
    Ok(())
}

#[test]
fn a_folder_and_a_tab_open_under_dragged_files() -> Result<()> {
    let (sample, win, mut f) = Sample::open("dwell")?;
    let row = (0..f.pane().view.len())
        .find(|&n| f.pane().view.value(n, 0) == "folder")
        .unwrap();
    let over = |folder: &Path, name: &str| {
        Event::Dwell(Box::new(crate::workspace::files::Over::Folder {
            pane: 0,
            folder: folder.to_owned(),
            row,
            name: name.into(),
        }))
    };
    // The list or the row is another one by now.
    f.event(&win, over(&sample.0.join("other"), "folder"))?;
    f.event(&win, over(&sample.0, "a.txt"))?;
    assert!(f.pane().pending.is_none());
    f.event(&win, over(&sample.0, "folder"))?;
    complete(&mut f, &win);
    assert_eq!(f.pane().location.path, sample.0.join("folder"));
    f.action(&win, ADD_TAB);
    assert_eq!(f.active, 1);
    let tab = crate::workspace::files::Over::Tab(TAB);
    f.event(&win, Event::Dwell(Box::new(tab)))?;
    assert_eq!(f.active, 0);
    Ok(())
}

#[test]
fn names_follow_sort_filter_history_and_refresh_without_selecting_new_neighbours() -> Result<()> {
    let (sample, win, mut f) = Sample::open("restore")?;
    win.rows(LIST, f.pane().view.clone(), Some(3), true);
    change(&win, LIST, 1, true);
    send(win.child(LIST), LVM_SETSELECTIONMARK, 0, 1);
    f.select(&win, LIST);
    assert_eq!(names(&win, &f), ["a.txt", "c.TXT"]);
    f.apply_sort(
        &win,
        Sort {
            column: Column::Name,
            descending: true,
        },
    );
    assert_eq!(names(&win, &f), ["c.TXT", "a.txt"]);
    let current = Selection::read(win.child(LIST));
    assert_eq!(
        current.focus.map(|i| f.pane().view.value(i, 0)).as_deref(),
        Some("c.TXT")
    );
    assert_eq!(
        current.mark.map(|i| f.pane().view.value(i, 0)).as_deref(),
        Some("a.txt")
    );
    win.text(FIND, "a.");
    f.event(&win, Event::Change(FIND))?;
    f.finish_filter(&win);
    assert_eq!(names(&win, &f), ["a.txt"]);
    f.clear_filter(&win);
    assert_eq!(names(&win, &f), ["c.TXT", "a.txt"]);
    f.read(&win, sample.0.join("folder"), Move::Open);
    complete(&mut f, &win);
    assert!(names(&win, &f).is_empty());
    fs::write(sample.0.join("zz.txt"), b"z")?;
    f.action(&win, BACK);
    complete(&mut f, &win);
    assert_eq!(names(&win, &f), ["c.TXT", "a.txt"]);
    fs::remove_file(sample.0.join("a.txt"))?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    assert_eq!(names(&win, &f), ["c.TXT"]);
    assert!(!f.size_requested());
    Ok(())
}

#[test]
fn select_all_is_local_to_the_visible_filter_and_survives_a_split() -> Result<()> {
    let (_sample, win, mut f) = Sample::open("split")?;
    f.select_all_rows(&win, LIST);
    assert_eq!(count(&win, LIST), 4);
    f.change(&win, SPLIT);
    assert_eq!(count(&win, LIST + 1), 4);
    assert_eq!(f.list(), LIST);
    f.activate_pane(&win, 1);
    win.text(FIND, ".txt");
    f.event(&win, Event::Change(FIND))?;
    f.finish_filter(&win);
    assert_eq!(names(&win, &f), ["a.txt", "c.TXT"]);
    change(&win, LIST + 1, usize::MAX, false);
    f.select(&win, LIST + 1);
    f.select_all_rows(&win, LIST);
    assert!(names(&win, &f).is_empty());
    f.select_all_rows(&win, LIST + 1);
    assert_eq!(count(&win, LIST + 1), 2);
    assert_eq!(count(&win, LIST), 4);
    f.activate_pane(&win, 0);
    assert_eq!(names(&win, &f).len(), 4);
    assert!(!f.size_requested());
    Ok(())
}

#[test]
fn everything_but_the_chosen_rows_is_chosen_and_back() -> Result<()> {
    let (_sample, win, mut f) = Sample::open("invert")?;
    let all = ["folder", "a.txt", "b.pdf", "c.TXT"];
    change(&win, LIST, usize::MAX, false);
    for row in [1, 3] {
        change(&win, LIST, row, true);
    }
    f.select(&win, LIST);
    for shown in [&[all[0], all[2]][..], &[all[1], all[3]], &[all[0], all[2]]] {
        f.invert_rows(&win, LIST);
        assert_eq!(names(&win, &f), shown);
        assert_eq!(Selection::read(win.child(LIST)), f.pane().selection);
    }
    f.select_all_rows(&win, LIST);
    f.invert_rows(&win, LIST);
    assert!(names(&win, &f).is_empty() && f.pane().selected().is_none());
    f.invert_rows(&win, LIST);
    assert_eq!(names(&win, &f), all);
    Ok(())
}

#[test]
fn detached_focus_survives_sort_without_becoming_the_selected_file() -> Result<()> {
    let (_sample, win, mut f) = Sample::open("focus")?;
    f.pane_mut().set_selection(Selection {
        rows: vec![1],
        focus: Some(3),
        mark: Some(1),
    });
    f.pane().render_table(&win, LIST);
    f.apply_sort(
        &win,
        Sort {
            column: Column::Name,
            descending: true,
        },
    );
    let native = Selection::read(win.child(LIST));
    assert_eq!(native, f.pane().selection);
    assert_eq!(native.focus, Some(1));
    assert_eq!(native.mark, Some(3));
    assert_eq!(names(&win, &f), ["a.txt"]);
    assert_eq!(f.pane().entry().unwrap().name, "a.txt");
    Ok(())
}

#[test]
fn transferred_filter_and_unfiltered_group_never_include_new_files() -> Result<()> {
    use new_win::files::transfer::State;
    let (sample, win, mut f) = Sample::open("handoff")?;
    f.select_all_rows(&win, LIST);
    f.apply_filter(&win, KindFilter::Files);
    change(&win, LIST, 1, false);
    f.select(&win, LIST);
    assert_eq!(names(&win, &f), ["a.txt", "c.TXT"]);
    let state = f.tab().snapshot();
    assert!(f.tab().unchanged(&state));
    let bytes = state.pack()?;
    change(&win, LIST, 0, false);
    change(&win, LIST, 1, true);
    f.select(&win, LIST);
    assert!(!f.tab().unchanged(&state));
    fs::write(sample.0.join("bb.txt"), b"new")?;
    let tab = Tab::restore(State::unpack(&bytes, || false)?, "Folder");
    *f.tab_mut() = tab;
    f.show_tab(&win);
    assert_eq!(names(&win, &f), ["a.txt", "c.TXT"]);
    f.clear_filter(&win);
    assert_eq!(names(&win, &f), ["folder", "a.txt", "b.pdf", "c.TXT"]);
    assert_eq!(f.pane().view.len(), 5);
    assert!(!f.size_requested());
    Ok(())
}

#[test]
fn details_and_properties_count_known_bytes_in_both_languages_without_io() -> Result<()> {
    use new_win::start::settings::Language;
    let (sample, win, mut f) = Sample::open("summary")?;
    fs::remove_file(sample.0.join("a.txt"))?;
    f.select_all_rows(&win, LIST);
    assert_eq!(win.value(INFO + 1), "3 files · 1 folder");
    assert_eq!(win.value(INFO + 2), "9 B");
    assert_eq!(win.value(INFO + 3), "Known for 3 of 4");
    assert_eq!(win.value(INFO + 4), "Mixed");
    assert!(win.value(STATUS).contains("4 of 4"));
    assert!(f.enter(&win, LIST, true));
    let text = win.value(PROPERTIES);
    assert!(text.contains("3 files · 1 folder") && text.contains("Known for    3 of 4"));
    assert!(!text.contains("a.txt") && text.contains(&*sample.0.to_string_lossy()));
    assert!(f.preview_job.is_none() && f.scan.is_none());
    win.test_language(Language::Ukrainian);
    f.event(&win, Event::Preferences)?;
    let text = win.value(PROPERTIES);
    assert!(text.contains("Відомо для    3 із 4") && text.contains("3 файли · 1 папка"));
    f.end_preview(&win);
    assert_eq!(count(&win, LIST), 4);
    change(&win, LIST, 0, false);
    change(&win, LIST, 2, false);
    f.select(&win, LIST);
    assert_eq!(win.value(INFO + 1), "2 файли");
    assert_eq!(win.value(INFO + 2), "5\u{a0}Б");
    assert_eq!(win.value(INFO + 3), "Документ TXT");
    assert!(win.value(INFO + 4).is_empty());
    assert!(!f.size_requested() && f.preview_job.is_none());
    Ok(())
}

#[test]
fn group_properties_reject_a_replaced_selection_or_pending_filter() -> Result<()> {
    let (_sample, win, mut f) = Sample::open("properties")?;
    change(&win, LIST, 0, true);
    change(&win, LIST, 1, true);
    f.select(&win, LIST);
    change(&win, LIST, 1, false);
    change(&win, LIST, 2, true);
    f.properties(&win);
    assert!(f.preview.is_none());
    f.select(&win, LIST);
    win.text(FIND, ".pdf");
    f.event(&win, Event::Change(FIND))?;
    f.properties(&win);
    assert!(f.preview.is_none());
    f.finish_filter(&win);
    assert_eq!(names(&win, &f), ["b.pdf"]);
    Ok(())
}

#[test]
fn group_sums_ignore_partial_results_and_do_not_wrap() -> Result<()> {
    let (sample, win, mut f) = Sample::open("size")?;
    fs::create_dir(sample.0.join("folder2"))?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    for (row, partial) in [(0, true), (1, true), (0, false)] {
        win.rows(LIST, f.pane().view.clone(), Some(row), true);
        f.select(&win, LIST);
        f.stop_size(&win);
        f.pane().begin_size();
        f.pane_mut().finish_size(Measurement::Ready(
            local::Size {
                bytes: u64::MAX,
                partial,
                ..Default::default()
            },
            std::time::SystemTime::UNIX_EPOCH,
        ));
        change(&win, LIST, 1 - row, true);
        f.select(&win, LIST);
        assert!(!f.size_requested());
        if partial {
            assert_eq!(win.value(INFO + 2), "Size unknown");
            assert_eq!(win.value(INFO + 3), "Known for 0 of 2");
        }
    }
    f.select_all_rows(&win, LIST);
    assert_eq!(win.value(INFO + 3), "Known for 4 of 5");
    assert_eq!(
        f.pane().group_summary().unwrap().bytes,
        u128::from(u64::MAX) + 9
    );
    assert!(win.value(INFO + 2).contains("18446744073709551624"));
    Ok(())
}

#[test]
fn several_rows_never_open_or_measure_an_arbitrary_member() -> Result<()> {
    let (_sample, win, mut f) = Sample::open("actions")?;
    change(&win, LIST, 0, true);
    f.select(&win, LIST);
    assert!(f.size_requested());
    change(&win, LIST, 1, true);
    f.select(&win, LIST);
    assert_eq!(count(&win, LIST), 2);
    assert_eq!(win.selection(LIST), None);
    assert!(f.pane().entry().is_none());
    assert!(!f.size_requested());
    f.event(&win, Event::Timer(SIZE_TIMER))?;
    for action in [
        OPEN_TAB,
        OPEN_PANE,
        STOP_MEASURE,
        PREVIEW_BUTTON,
        CHECK,
        SAVE_ITEM,
    ] {
        f.action(&win, action);
    }
    f.enter(&win, LIST, false);
    f.event(&win, Event::Open(LIST, 0))?;
    assert_eq!((f.tab().panes.len(), f.tabs.len()), (1, 1));
    assert!(f.pane().pending.is_none() && !f.size_requested() && f.scan.is_none());
    assert!(f.preview.is_none() && !f.launching && !f.saved.busy());
    change(&win, LIST, 0, false);
    f.select(&win, LIST);
    assert_eq!(f.pane().entry().unwrap().name, "a.txt");
    Ok(())
}

/// Takes the answers of the workers, also when there are none.
fn rest(f: &mut Files, win: &Window) {
    for _ in 0..500 {
        f.ready(win);
        if f.tab().panes.iter().all(|p| p.pending.is_none()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("a folder was not read");
}

#[test]
fn the_side_buttons_of_the_mouse_go_back_and_forward_as_alt_with_an_arrow_does() -> Result<()> {
    let (sample, win, mut f) = Sample::open("travel")?;
    let (root, inside) = (sample.0.clone(), sample.0.join("folder"));
    let middle = |id: u16| {
        let mut r = RECT::default();
        unsafe { GetWindowRect(win.child(id), &mut r) }.unwrap();
        Some(POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        })
    };
    let alt = Modifiers {
        alt: true,
        ..Default::default()
    };
    f.read(&win, inside.clone(), Move::Open);
    rest(&mut f, &win);
    // One step for a press, and nothing where the history ends.
    for (back, there) in [
        (true, &root),
        (false, &inside),
        (false, &inside),
        (true, &root),
    ] {
        f.event(&win, Event::Travel(back, middle(LIST)))?;
        rest(&mut f, &win);
        assert_eq!(&f.pane().location.path, there);
    }
    assert!(f.key_with_modifiers(&win, VK_RIGHT, LIST, alt));
    rest(&mut f, &win);
    assert_eq!(f.pane().location.path, inside);
    assert!(f.key_with_modifiers(&win, VK_LEFT, ADDRESS, alt));
    rest(&mut f, &win);

    // The quick look goes to the file before or after and stays open.
    let row = |f: &Files, name| (0..4).find(|&n| f.pane().view.value(n, 0) == name);
    let first = row(&f, "a.txt");
    win.rows(LIST, f.pane().view.clone(), first, true);
    f.select(&win, LIST);
    assert!(f.key(&win, VK_SPACE, LIST));
    f.event(&win, Event::Travel(false, None))?;
    assert!(win.value(PICTURE).starts_with("b.pdf"));
    assert!(f.key_with_modifiers(&win, VK_LEFT, PICTURE, alt));
    assert!(win.value(PICTURE).starts_with("a.txt"));
    f.event(&win, Event::Travel(true, None))?;
    assert!(win.value(PICTURE).starts_with("a.txt") && f.pane().location.path == root);
    f.end_preview(&win);

    // A page over the folder is one step back and has nothing after it.
    f.show_queue(&win);
    f.event(&win, Event::Travel(false, None))?;
    assert!(f.queue_shown());
    f.event(&win, Event::Travel(true, None))?;
    assert!(!f.queue_shown() && f.pane().location.path == root);

    // Only the pane below the mouse moves, also when another one was active.
    f.change(&win, SPLIT);
    f.activate_pane(&win, 1);
    f.read(&win, inside.clone(), Move::Open);
    rest(&mut f, &win);
    f.activate_pane(&win, 0);
    f.read(&win, inside.clone(), Move::Open);
    rest(&mut f, &win);
    f.event(&win, Event::Travel(true, middle(LIST + 1)))?;
    rest(&mut f, &win);
    let paths = |f: &Files| {
        f.tab()
            .panes
            .iter()
            .map(|p| p.location.path.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        (f.tab().active, paths(&f)),
        (1, vec![inside.clone(), root.clone()])
    );
    f.event(&win, Event::Travel(false, middle(LIST)))?;
    assert_eq!((f.tab().active, paths(&f)), (1, vec![inside, root]));
    Ok(())
}

#[test]
fn a_step_back_accepts_the_name_in_the_field() -> Result<()> {
    let (sample, win, mut f) = Sample::open("travel-name")?;
    f.read(&win, sample.0.join("folder"), Move::Open);
    rest(&mut f, &win);
    for (n, by_key) in [(1, false), (2, true)] {
        let old = sample.0.join("folder").join(format!("{n}.txt"));
        fs::write(&old, "1")?;
        f.action(&win, REFRESH);
        rest(&mut f, &win);
        let row =
            (0..f.pane().view.len()).find(|&r| f.pane().view.value(r, 0) == format!("{n}.txt"));
        win.rows(LIST, f.pane().view.clone(), row, true);
        f.select(&win, LIST);
        f.change_files(&win, crate::workspace::files::operations::RENAME);
        let name = crate::workspace::files::operations::NAME;
        win.text(name, &format!("new {n}.txt"));
        if by_key {
            let alt = Modifiers {
                alt: true,
                ..Default::default()
            };
            assert!(f.key_with_modifiers(&win, VK_LEFT, name, alt));
        } else {
            f.event(&win, Event::Travel(true, None))?;
        }
        rest(&mut f, &win);
        assert_eq!(f.pane().location.path, sample.0);
        let new = sample.0.join("folder").join(format!("new {n}.txt"));
        for _ in 0..200 {
            f.ready(&win);
            if new.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(new.exists() && !old.exists());
        f.event(&win, Event::Travel(false, None))?;
        rest(&mut f, &win);
    }
    Ok(())
}
