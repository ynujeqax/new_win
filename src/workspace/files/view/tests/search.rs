use super::*;
use std::fs;

fn start(suffix: &str) -> Result<(Window, Files, PathBuf)> {
    // Windows gives the number of an old process again.
    let root = std::env::temp_dir().join(format!(
        "nw-search-{suffix}-{}-{}",
        std::process::id(),
        std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
    ));
    fs::create_dir(&root)?;
    for dir in ["Alpha", "Beta"] {
        fs::create_dir(root.join(dir))?;
        fs::write(root.join(dir).join("orbit.txt"), dir)?;
    }
    fs::write(root.join("orbit.jpg"), "direct")?;
    let (win, mut f) = fixture()?;
    f.search_store = Some(new_win::start::scope::Store(root.with_extension("profile")));
    f.pane_mut().location = new_win::files::Location::new(root.clone());
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    Ok((win, f, root))
}

fn cleanup(root: PathBuf) -> io::Result<()> {
    for dir in ["Alpha", "Beta"] {
        fs::remove_file(root.join(dir).join("orbit.txt"))?;
        fs::remove_dir(root.join(dir))?;
    }
    fs::remove_file(root.join("orbit.jpg"))?;
    fs::remove_dir(root)
}

fn query(win: &Window, f: &mut Files, text: &str) -> Result<()> {
    win.text(FIND, text);
    f.event(win, Event::Change(FIND))?;
    f.event(win, Event::Timer(FILTER_TIMER))
}

fn finish(win: &Window, f: &mut Files) {
    let reply = f.next_reply();
    let Reply::Search(token, result) = reply else {
        panic!("missing search")
    };
    f.search_ready(win, token, result);
}

fn select(win: &Window, f: &mut Files, n: usize) {
    win.rows(f.list(), f.pane().view.clone(), Some(n), true);
    f.select(win, f.list());
}

#[test]
fn nested_search_is_opt_in_and_refining_reuses_the_same_result() -> Result<()> {
    let (win, mut f, root) = start("mode")?;
    select(&win, &mut f, 2);
    assert!(f.search_job.is_none());
    let sort = win.placed(SORT).unwrap();
    f.toggle_search(&win);
    assert!(f.pane().depth.waiting() && !f.can_detach(0));
    assert!(!f.tab().can_split());
    assert!(f.search_move_hint(&win, 0).unwrap().contains("subfolder"));
    // Without a name everything is shown.
    finish(&win, &mut f);
    assert_eq!(f.pane().view.len(), 5);
    assert_eq!(f.pane().path(), Some(root.join("orbit.jpg")));
    assert!(win.value(STATUS).contains("Items 5"));
    query(&win, &mut f, "orbit")?;
    f.apply_filter(&win, KindFilter::Documents);
    assert!(f.search_job.is_none());
    let snapshot = f.pane().current_listing().clone();
    assert_eq!(f.pane().view.len(), 2);
    assert!(win.tab_stop(GALLERY));
    assert_eq!(win.placed(SORT), Some(sort));
    assert!(win.value(STATUS).contains("Include subfolders"));
    assert_eq!(f.pane().view.value(0, 0), r"Alpha\orbit.txt");
    assert_eq!(f.pane().view.value(1, 0), r"Beta\orbit.txt");
    query(&win, &mut f, "Alpha")?;
    assert_eq!(f.pane().view.len(), 0);
    assert!(win.value(EMPTY_NOTE).contains(" and its subfolders "));
    // They have been searched already.
    assert!(win.placed(EMPTY_SEARCH).is_none() && win.tab_stop(EMPTY_CLEAR));
    query(&win, &mut f, "orbit")?;
    assert!(Arc::ptr_eq(&snapshot, f.pane().current_listing()));
    assert!(f.search_job.is_none());
    select(&win, &mut f, 1);
    f.change(&win, SPLIT);
    assert!(Arc::ptr_eq(&snapshot, f.tab().panes[1].current_listing()));
    f.clear_filter(&win);
    assert_eq!(f.pane().path(), Some(root.join("orbit.jpg")));
    assert_eq!(f.pane().view.len(), 3);
    assert!(!f.pane().depth.active() && !f.can_detach(0));
    f.activate_pane(&win, 1);
    assert_eq!(f.pane().path(), Some(root.join(r"Beta\orbit.txt")));
    f.toggle_search(&win);
    assert!(f.can_detach(0));
    assert!(f.search_move_hint(&win, 0).is_none());
    assert_eq!(f.pane().view.len(), 0);
    assert!(f.pane().selected().is_none());
    cleanup(root)?;
    Ok(())
}

#[test]
fn an_empty_result_offers_to_search_deeper() -> Result<()> {
    let (win, mut f, root) = start("deeper")?;
    query(&win, &mut f, "orbit.txt")?;
    assert_eq!(f.pane().view.len(), 0);
    assert_eq!(win.value(STATUS), "");
    let [mut x, y, w, h] = win.placed(EMPTY_SEARCH).unwrap();
    x += w;
    for id in [EMPTY_INSIDE, EMPTY_CLEAR] {
        let next = win.placed(id).unwrap();
        assert_eq!((next[0], next[1], next[3]), (x + 9, y, h));
        x = next[0] + next[2];
    }
    // In a narrow pane they stand one below another.
    f.change(&win, SPLIT);
    win.test_language(new_win::start::settings::Language::Ukrainian);
    f.relabel(&win);
    win.resize_hidden(766, 616)?;
    f.layout(&win);
    let [x, mut y, w, h] = win.placed(EMPTY_SEARCH).unwrap();
    for id in [EMPTY_INSIDE, EMPTY_CLEAR] {
        let next = win.placed(id).unwrap();
        assert_eq!(next[1], y + h + 9, "{next:?}");
        y = next[1];
    }
    let [left, _, wide, _] = win.placed(f.list()).unwrap();
    assert!(left <= x && x + w <= left + wide);
    f.event(&win, Event::Button(EMPTY_SEARCH))?;
    finish(&win, &mut f);
    assert_eq!(f.pane().view.len(), 2);
    assert!(win.placed(EMPTY_SEARCH).is_none());
    // A page has nothing below it, and a label has a page for all folders.
    f.clear_filter(&win);
    f.narrow(&win, KindFilter::All, Some(labels::Label::Draft));
    assert!(win.placed(EMPTY_SEARCH).is_none() && win.tab_stop(EMPTY_CLEAR));
    cleanup(root)?;
    Ok(())
}

#[test]
fn everything_in_subfolders_is_shown_until_the_switch_is_off() -> Result<()> {
    let (win, mut f, root) = start("plain")?;
    f.toggle_search(&win);
    finish(&win, &mut f);
    query(&win, &mut f, "beta")?;
    assert_eq!(f.pane().view.len(), 1);
    query(&win, &mut f, "")?;
    assert_eq!(f.pane().view.len(), 5);
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    finish(&win, &mut f);
    assert_eq!(f.pane().view.len(), 5);
    f.clear_filter(&win);
    assert!(!f.pane().depth.active());
    assert_eq!(f.pane().view.len(), 3);
    // While it still searches, the folder itself stays on screen.
    f.toggle_search(&win);
    f.clear_filter(&win);
    finish(&win, &mut f);
    assert!(!f.pane().depth.active() && f.search_job.is_none());
    assert_eq!(f.pane().view.len(), 3);
    cleanup(root)?;
    Ok(())
}

#[test]
fn a_list_at_its_top_begins_with_the_first_result() -> Result<()> {
    let (win, mut f, root) = start("top")?;
    let first = root.join(r"Beta\Aaa");
    fs::create_dir(&first)?;
    f.toggle_search(&win);
    finish(&win, &mut f);
    let shown = f.pane().view.entry(0).unwrap().name.clone();
    assert_eq!((shown.to_str(), f.pane().top), (Some(r"Beta\Aaa"), 0));
    fs::remove_dir(first)?;
    cleanup(root)?;
    Ok(())
}

#[test]
fn several_results_keep_their_own_folders() -> Result<()> {
    let (win, mut f, root) = start("several")?;
    fs::write(root.join(r"Beta\inner.png"), images::PNG)?;
    f.toggle_search(&win);
    finish(&win, &mut f);
    Selection::select_all(win.child(LIST));
    f.select(&win, LIST);
    assert_eq!(f.pane().selection.rows.len(), 6);
    // Two folders hold three of the files.
    let paths = |f: &mut Files| -> Vec<_> {
        let sources = f.sources(&win).unwrap();
        let mut paths: Vec<_> = sources.iter().map(|s| s.path().to_owned()).collect();
        paths.sort();
        paths
    };
    let all = ["Alpha", "Beta", "orbit.jpg"].map(|name| root.join(name));
    assert_eq!(paths(&mut f), all);
    // New names are checked against one folder only.
    assert!(!win.tab_stop(operations::RENAME) && win.tab_stop(operations::RECYCLE));
    query(&win, &mut f, "orbit")?;
    Selection::select_all(win.child(LIST));
    f.select(&win, LIST);
    let files = [r"Alpha\orbit.txt", r"Beta\orbit.txt", "orbit.jpg"].map(|name| root.join(name));
    assert_eq!(paths(&mut f), files);
    // The gallery reads the pictures of every folder.
    query(&win, &mut f, "inner")?;
    f.switch_view(&win, true);
    f.refresh_thumbnails(&win);
    let reply = f.next_reply();
    let Reply::Thumbnail(token, picture) = reply else {
        panic!("missing picture")
    };
    f.thumbnail_ready(&win, &token, picture);
    assert!(f.pane().view.thumbnail(0).is_some());
    fs::remove_file(root.join(r"Beta\inner.png"))?;
    cleanup(root)?;
    Ok(())
}

#[test]
fn jpeg_variants_keep_their_targets_in_folder_and_nested_image_filters() -> Result<()> {
    let (win, mut f, root) = start("jpeg")?;
    let jpeg = images::jpeg(Some(6));
    let images = ["scene.JpE", "scene.jFiF", "scene.JpEg", "scene.jPg"];
    let folders = [root.clone(), root.join("Alpha")];
    for dir in &folders {
        fs::create_dir(dir.join("scene-folder.jpe"))?;
        for name in images.into_iter().chain(["scene.jpg.bak", "other.JPE"]) {
            fs::write(dir.join(name), &jpeg)?;
        }
    }
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    let original = (0..f.pane().view.len())
        .find(|&row| f.pane().view.value(row, 0) == "scene.jFiF")
        .unwrap();
    select(&win, &mut f, original);
    query(&win, &mut f, "SCENE")?;
    f.apply_filter(&win, KindFilter::Images);
    let targets = |f: &mut Files| -> Result<Vec<PathBuf>> {
        let mut paths = Vec::new();
        for row in 0..f.pane().view.len() {
            select(&win, f, row);
            let pane = f.pane();
            let (path, picture) = if pane.depth.active() {
                let item = pane.search_item().unwrap();
                (
                    item.path().to_owned(),
                    local::image::picture_item(item, || false)?,
                )
            } else {
                let item = pane.listed().unwrap();
                (item.path().to_owned(), item.picture(|| false)?)
            };
            assert_eq!(pane.path().as_ref(), Some(&path));
            assert_eq!(picture.bitmap.source, (16, 24));
            paths.push(path);
        }
        paths.sort_unstable();
        Ok(paths)
    };
    let direct = targets(&mut f)?;
    f.toggle_search(&win);
    finish(&win, &mut f);
    let nested = targets(&mut f)?;
    let cleared = f.key(&win, VK_ESCAPE, FIND);
    fs::remove_dir_all(&root)?;

    let mut expected = images.map(|name| root.join(name)).to_vec();
    expected.sort_unstable();
    assert_eq!(direct, expected);
    expected.extend(images.map(|name| folders[1].join(name)));
    expected.sort_unstable();
    assert_eq!(nested, expected);
    assert!(cleared && !f.pane().filtered() && !f.pane().depth.active());
    assert!(win.value(FIND).is_empty());
    assert_eq!(f.pane().path(), Some(root.join("scene.jFiF")));
    Ok(())
}

#[test]
fn a_nested_hit_reveals_its_verified_parent_and_back_restores_the_same_file() -> Result<()> {
    let (win, mut f, root) = start("reveal")?;
    query(&win, &mut f, "orbit.txt")?;
    f.toggle_search(&win);
    finish(&win, &mut f);
    select(&win, &mut f, 1);
    // Enter opens the file itself. Its folder is a separate command.
    f.activate(&win);
    assert!(f.launching && f.pane().depth.active());
    let Reply::Open(origin, result) = f.next_reply() else {
        panic!()
    };
    assert!(result.is_ok());
    f.open_ready(&win, origin, result);
    let item = f.pane().search_item().cloned().unwrap();
    f.read_link(&win, item);
    complete(&mut f, &win);
    let path = root.join(r"Beta\orbit.txt");
    assert_eq!(f.pane().path(), Some(path.clone()));
    assert_eq!(f.pane().location.path, root.join("Beta"));
    assert!(!f.pane().depth.active() && f.can_detach(0));
    let bytes = f.tab().snapshot().pack()?;
    let remote = new_win::files::transfer::State::unpack(&bytes, || false)?;
    f.action(&win, BACK);
    complete(&mut f, &win);
    finish(&win, &mut f);
    assert_eq!(f.pane().path(), Some(path.clone()));
    assert_eq!(win.selection(LIST), Some(1));
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    finish(&win, &mut f);
    assert_eq!(f.pane().path(), Some(path));
    *f.tab_mut() = Tab::restore(remote, "Folder");
    f.show_tab(&win);
    f.action(&win, BACK);
    complete(&mut f, &win);
    assert!(!f.pane().depth.active() && f.search_job.is_none());
    assert_eq!(f.pane().view.len(), 0);
    assert_eq!(f.pane().filter, "orbit.txt");
    cleanup(root)?;
    Ok(())
}

#[test]
fn stale_nested_file_cannot_be_previewed_revealed_or_reselected_after_f5() -> Result<()> {
    let (win, mut f, root) = start("replace")?;
    f.apply_filter(&win, KindFilter::Documents);
    f.toggle_search(&win);
    finish(&win, &mut f);
    select(&win, &mut f, 0);
    let path = root.join(r"Alpha\orbit.txt");
    let before = path.with_extension("before");
    fs::rename(&path, &before)?;
    fs::write(&path, "different")?;
    f.preview(&win);
    let reply = f.next_reply();
    let Reply::Preview(token, data) = reply else {
        panic!()
    };
    assert!(data.is_err());
    f.show_text(&win, token, data);
    assert!(!win.value(PREVIEW).contains("different"));
    f.end_preview(&win);
    f.activate(&win);
    let Reply::Open(_, result) = f.next_reply() else {
        panic!()
    };
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::NotFound);
    f.launching = false;
    let item = f.pane().search_item().cloned().unwrap();
    f.read_link(&win, item);
    complete(&mut f, &win);
    assert_eq!(f.pane().location.path, root);
    assert!(!f.launching && f.pane().message.contains("changed"));
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    finish(&win, &mut f);
    assert_eq!(f.pane().view.len(), 2);
    assert_eq!(win.selection(LIST), None);
    fs::remove_file(before)?;
    cleanup(root)?;
    Ok(())
}

#[test]
fn back_to_a_different_root_keeps_text_without_reapplying_search_permission() -> Result<()> {
    let (win, mut f, root) = start("return")?;
    let moved = root.with_extension("moved");
    let other = root.with_extension("other");
    fs::create_dir(&other)?;
    select(&win, &mut f, 2);
    query(&win, &mut f, "orbit")?;
    f.toggle_search(&win);
    finish(&win, &mut f);
    select(&win, &mut f, 1);
    f.read(&win, other.clone(), Move::Open);
    complete(&mut f, &win);
    fs::rename(&root, &moved)?;
    fs::create_dir(&root)?;
    fs::write(root.join("orbit.jpg"), "unrelated")?;
    f.action(&win, BACK);
    complete(&mut f, &win);
    assert_eq!(f.pane().filter, "orbit");
    assert_eq!(f.pane().view.len(), 1);
    assert!(f.search_job.is_none() && !f.pane().depth.active());
    assert_eq!(win.selection(LIST), None);
    f.clear_filter(&win);
    assert_eq!(win.selection(LIST), None);
    fs::remove_file(root.join("orbit.jpg"))?;
    fs::remove_dir(root)?;
    fs::remove_dir(other)?;
    cleanup(moved)?;
    Ok(())
}

#[test]
fn nested_previews_follow_the_verified_file_even_with_equal_leaf_names() -> Result<()> {
    let (win, mut f, root) = start("preview")?;
    f.apply_filter(&win, KindFilter::Documents);
    f.toggle_search(&win);
    finish(&win, &mut f);
    select(&win, &mut f, 0);
    f.preview(&win);
    for (n, text) in ["Alpha", "Beta"].into_iter().enumerate() {
        if n == 1 {
            f.step_preview(&win, true);
        }
        let Reply::Preview(token, data) = f.next_reply() else {
            panic!("expected a text preview");
        };
        f.show_text(&win, token, data);
        assert_eq!(win.value(PREVIEW), text);
        assert_eq!(f.pane().path(), Some(root.join(text).join("orbit.txt")));
    }
    f.end_preview(&win);
    assert_eq!(win.selection(LIST), Some(1));
    assert!(f.pane().depth.active() && !f.launching);
    cleanup(root)?;
    Ok(())
}

#[test]
fn hidden_names_need_opt_in_and_skipped_files_never_look_like_an_exhaustive_search() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
    let (win, mut f, root) = start("skip")?;
    let private = root.join(r"Beta\private.txt");
    let system = root.join(r"Beta\private.sys");
    for (file, attr) in [
        (&private, FILE_ATTRIBUTE_HIDDEN),
        (&system, FILE_ATTRIBUTE_SYSTEM),
    ] {
        fs::File::options()
            .write(true)
            .create_new(true)
            .attributes(attr.0)
            .open(file)?;
    }
    query(&win, &mut f, "private")?;
    f.toggle_search(&win);
    finish(&win, &mut f);
    assert_eq!(f.pane().view.len(), 0);
    assert_eq!(win.value(EMPTY_TITLE), "No matches in scanned items");
    assert!(win.value(STATUS).contains("Skipped 1"));
    f.hidden_items(&win);
    finish(&win, &mut f);
    assert_eq!(f.pane().view.len(), 1);
    select(&win, &mut f, 0);
    assert_eq!(f.pane().path().as_ref(), Some(&private));
    f.hidden_items(&win);
    finish(&win, &mut f);
    assert_eq!(win.selection(LIST), None);
    assert_eq!(f.pane().view.len(), 0);
    fs::remove_file(private)?;
    fs::remove_file(system)?;
    cleanup(root)?;
    Ok(())
}

#[test]
fn changing_rules_drops_both_cached_and_pending_results_without_an_implicit_rescan() -> Result<()> {
    let (win, mut f, root) = start("rules")?;
    query(&win, &mut f, "orbit.txt")?;
    f.toggle_search(&win);
    finish(&win, &mut f);
    f.change(&win, SPLIT);
    f.activate_pane(&win, 1);
    f.hidden_items(&win);
    let job = f.search_job.clone().unwrap();
    f.event(&win, Event::LocationsChanged)?;
    assert!(cancelled(&job));
    finish(&win, &mut f);
    assert!(f.search_job.is_none());
    assert!(
        f.tab()
            .panes
            .iter()
            .all(|p| { !p.depth.active() && p.view.len() == 0 && p.filter == "orbit.txt" })
    );
    assert!(f.can_detach(0));
    assert!(win.value(STATUS).contains("Search locations changed"));
    f.search_store = None;
    f.toggle_search(&win);
    finish(&win, &mut f);
    assert!(!f.pane().depth.active() && f.pane().view.len() == 0);
    assert!(win.value(STATUS).contains("Check search locations"));
    cleanup(root)?;
    Ok(())
}

#[test]
#[ignore = "checks a native window notification and disposable DPAPI search rules"]
fn live_search_location_change_clears_preview_and_rechecks_exclusions() -> Result<()> {
    use new_win::{
        native::tasks::{LOCATIONS_CHANGED, notify_locations},
        start::{paths::Query, scope::Mode},
    };
    use windows::Win32::UI::WindowsAndMessaging::{MSG, PM_REMOVE, PeekMessageW};
    let (win, mut f, root) = start("scope")?;
    let store = f.search_store.clone().unwrap();
    fs::create_dir(&store.0)?;
    let before = store.load()?;
    let mut next = before.clone();
    let excluded = Query::parse(root.join("Alpha").to_str().unwrap())
        .unwrap()
        .unwrap();
    next.add(Mode::Exclude, excluded.resolve().unwrap())
        .unwrap();
    query(&win, &mut f, "orbit.txt")?;
    f.toggle_search(&win);
    finish(&win, &mut f);
    select(&win, &mut f, 0);
    f.preview(&win);
    let Reply::Preview(token, data) = f.next_reply() else {
        panic!("expected a preview");
    };
    store.save(&before, &next)?;
    notify_locations();
    let mut msg = MSG::default();
    assert!(
        unsafe {
            PeekMessageW(
                &mut msg,
                Some(win.handle),
                LOCATIONS_CHANGED,
                LOCATIONS_CHANGED,
                PM_REMOVE,
            )
        }
        .as_bool()
    );
    assert_eq!((msg.wParam.0, msg.lParam.0), (0, 0));
    f.event(&win, Event::LocationsChanged)?;
    f.show_text(&win, token, data);
    assert!(f.preview.is_none() && win.value(PREVIEW).is_empty());
    assert_eq!(f.pane().view.len(), 0);
    f.toggle_search(&win);
    finish(&win, &mut f);
    assert_eq!(f.pane().view.len(), 1);
    assert_eq!(f.pane().view.value(0, 0), r"Beta\orbit.txt");
    fs::remove_file(store.0.join("locations.v1"))?;
    fs::remove_file(store.0.join("locations.lock"))?;
    fs::remove_dir(store.0)?;
    cleanup(root)?;
    Ok(())
}

#[test]
fn a_replaced_root_cannot_supply_a_tree_until_a_new_read_succeeds() -> Result<()> {
    let (win, mut f, root) = start("origin")?;
    let moved = root.with_extension("moved");
    fs::rename(&root, &moved)?;
    fs::create_dir(&root)?;
    fs::write(root.join("foreign.txt"), "other")?;
    query(&win, &mut f, "foreign")?;
    f.toggle_search(&win);
    finish(&win, &mut f);
    assert_eq!(f.pane().view.len(), 0);
    assert!(f.pane().unavailable && !f.can_detach(0));
    assert!(win.value(EMPTY_NOTE).contains("F5"));
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    assert_eq!(f.pane().view.len(), 1);
    assert!(f.pane().ready());
    fs::remove_file(root.join("foreign.txt"))?;
    fs::remove_dir(root)?;
    cleanup(moved)?;
    Ok(())
}

#[test]
fn failed_refresh_blocks_new_scans_until_the_folder_is_available() -> Result<()> {
    let (win, mut f, root) = start("missing")?;
    let moved = root.with_extension("moved");
    query(&win, &mut f, "orbit")?;
    f.toggle_search(&win);
    finish(&win, &mut f);
    fs::rename(&root, &moved)?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    assert!(f.pane().unavailable);
    f.hidden_items(&win);
    assert!(f.search_job.is_none());
    f.clear_filter(&win);
    assert!(f.search_job.is_none() && !f.pane().ready());
    fs::rename(&moved, &root)?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    assert!(f.pane().ready());
    cleanup(root)?;
    Ok(())
}

#[test]
fn a_user_selection_during_refresh_wins_over_an_older_search_anchor() -> Result<()> {
    let (win, mut f, root) = start("select")?;
    query(&win, &mut f, "orbit")?;
    f.toggle_search(&win);
    finish(&win, &mut f);
    select(&win, &mut f, 1);
    assert_eq!(f.pane().path(), Some(root.join(r"Alpha\orbit.txt")));
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    assert!(f.pane().depth.waiting());
    select(&win, &mut f, 0);
    finish(&win, &mut f);
    assert_eq!(f.pane().path(), Some(root.join("orbit.jpg")));
    cleanup(root)?;
    Ok(())
}

#[test]
fn cancelled_search_cannot_steal_another_panes_filter_or_publish_stale_hits() -> Result<()> {
    let (win, mut f, root) = start("cancel")?;
    f.change(&win, SPLIT);
    query(&win, &mut f, "orbit")?;
    f.toggle_search(&win);
    let first = f.search_job.clone().unwrap();
    f.clear_filter(&win);
    assert!(cancelled(&first));
    f.activate_pane(&win, 1);
    query(&win, &mut f, "nothing")?;
    f.toggle_search(&win);
    assert!(Arc::ptr_eq(f.search_job.as_ref().unwrap(), &first));
    finish(&win, &mut f);
    assert!(f.pane().depth.waiting() && !f.pane().ready());
    win.text(FIND, "orbit.txt");
    f.event(&win, Event::Change(FIND))?;
    finish(&win, &mut f);
    assert_eq!(f.pane().view.len(), 2);
    assert_eq!(win.value(FIND), "orbit.txt");
    assert_eq!(f.tab().panes[0].view.len(), 3);
    assert!(!f.tab().panes[0].depth.active());
    cleanup(root)?;
    Ok(())
}
