use super::*;
use crate::workspace::controls::send;
use std::fs;
use windows::Win32::UI::Controls::*;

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
