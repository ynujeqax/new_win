use super::*;
mod cards;
mod favorites;
mod properties;
mod recent;
use new_win::start::settings::Language;
use std::{fs, time::Duration};

#[test]
fn saved_links_reject_replaced_rows_and_current_folders_before_opening_the_store() -> Result<()> {
    let root = std::env::temp_dir().join(format!("nw-stale-save-{}", std::process::id()));
    fs::create_dir(&root)?;
    let folder = root.join("Folder");
    fs::create_dir(&folder)?;
    let path = folder.join("data.txt");
    fs::write(&path, b"first")?;
    let listing = Listing::read(&folder, || false)?;
    let row = local::Listed::new(&folder, &listing, 0).unwrap();
    let current = || Source::Current(folder.clone(), listing.origin);
    assert_eq!(
        Source::Selected(row.clone()).resolve().unwrap(),
        row.item().unwrap()
    );
    assert_eq!(current().resolve().unwrap().path(), folder);
    let store = Store(root.join("profile"));
    fs::rename(&path, root.join("old.txt"))?;
    fs::write(&path, b"other")?;
    assert!(execute(&store, &[], Request::Add(Favorites, Source::Selected(row))).is_err());
    fs::rename(&folder, root.join("old"))?;
    fs::create_dir(&folder)?;
    assert!(execute(&store, &[], Request::Add(Pinned, current())).is_err());
    assert!(!store.0.exists());
    assert_eq!(fs::read(root.join("old.txt"))?, b"first");
    fs::remove_dir_all(root)?;
    Ok(())
}

fn current_case_path(folder: &Path, typed: PathBuf, store: &Store) -> Result<PathBuf> {
    if typed.try_exists()? {
        return Ok(typed);
    }
    // In a case-sensitive directory the second spelling can name a different folder.
    let original = Listing::read(folder, || false)?.origin;
    let add = || {
        let current = Source::Current(typed.clone(), original);
        execute(store, &[], Request::Add(Pinned, current))
    };
    assert_eq!(add().unwrap_err(), UNAVAILABLE);
    fs::create_dir(&typed)?;
    let other = Listing::read(&typed, || false)?.origin;
    assert!(matches!(other, FolderOrigin::Local(_)));
    assert_ne!(other, original);
    assert_eq!(add().unwrap_err(), NEEDS_REFRESH);
    assert!(!store.0.try_exists()?);
    Ok(folder.to_owned())
}

#[test]
fn current_folder_resolves_the_actual_name_without_rebinding_a_replaced_directory() -> Result<()> {
    let root = std::env::temp_dir().join(format!("nw-case-current-{}", std::process::id()));
    fs::create_dir(&root)?;
    let folder = root.join("Мої Дані");
    fs::create_dir(&folder)?;
    let typed = current_case_path(&folder, root.join("мої дані"), &Store(root.join("profile")))?;
    let original = Listing::read(&folder, || false)?.origin;
    let listing = Listing::read(&typed, || false)?;
    let current = || Source::Current(typed.clone(), listing.origin);
    let first = current().resolve();
    fs::rename(&folder, root.join("old"))?;
    fs::create_dir(&folder)?;
    let replacement = Listing::read(&typed, || false)?.origin;
    let stale = current().resolve();
    fs::remove_dir_all(root)?;

    assert!(matches!(original, FolderOrigin::Local(_)));
    assert_eq!(listing.origin, original);
    assert_ne!(replacement, original);
    let item = first.unwrap();
    assert_eq!(item.path(), folder);
    assert!(original.identifies(&item));
    assert_eq!(stale.unwrap_err(), NEEDS_REFRESH);
    Ok(())
}

#[test]
#[ignore = "uses the Windows user DPAPI profile for a disposable list"]
fn live_saved_current_folder_keeps_its_name_and_id_across_case_variants() -> Result<()> {
    let root = std::env::temp_dir().join(format!("nw-case-store-{}", std::process::id()));
    fs::create_dir(&root)?;
    let folder = root.join("Folder");
    fs::create_dir(&folder)?;
    let store = Store(root.join("profile"));
    let typed = current_case_path(&folder, root.join("fOlDeR"), &store)?;
    let origin = Listing::read(&typed, || false)?.origin;
    let add = |group, path| {
        execute(
            &store,
            &[],
            Request::Add(group, Source::Current(path, origin)),
        )
    };
    let first = add(Pinned, typed.clone());
    let snapshot = store.load()?;
    let profile = store.0.join("bookmarks.v1");
    let before = fs::read(&profile);
    let duplicate = add(Pinned, folder.clone());
    let after_duplicate = fs::read(&profile);
    fs::rename(&folder, root.join("old"))?;
    fs::create_dir(&folder)?;
    // The other list is empty, so duplicate detection cannot mask a stale source.
    let stale = add(Favorites, typed);
    let after_stale = fs::read(&profile);
    let final_data = store.load()?;
    fs::remove_dir_all(root)?;

    let (saved, group) = first.unwrap();
    assert_eq!(group, Some(Pinned));
    assert_eq!(*saved, snapshot);
    assert_eq!(snapshot.items(Pinned).len(), 1);
    let item = &snapshot.items(Pinned)[0];
    assert_eq!(item.path(), folder);
    assert!(origin.identifies(item.item().unwrap()));
    assert!(snapshot.items(Favorites).is_empty());
    assert_eq!(
        duplicate.unwrap_err(),
        ("Already in this list.", "Уже є в цьому списку.")
    );
    assert_eq!(stale.unwrap_err(), NEEDS_REFRESH);
    let before = before?;
    assert_eq!(after_duplicate?, before);
    assert_eq!(after_stale?, before);
    assert_eq!(final_data, snapshot);
    Ok(())
}

#[test]
fn case_only_rename_invalidates_an_explicitly_selected_row_even_with_the_same_id() -> Result<()> {
    let root = std::env::temp_dir().join(format!("nw-case-row-{}", std::process::id()));
    fs::create_dir(&root)?;
    let folder = root.join("Folder");
    let renamed = root.join("folder");
    fs::create_dir(&folder)?;
    let listing = Listing::read(&root, || false)?;
    let row = local::Listed::new(&root, &listing, 0).unwrap();
    let original = row.item().unwrap();
    fs::rename(&folder, root.join("temporary"))?;
    fs::rename(root.join("temporary"), &renamed)?;
    let origin = Listing::read(&renamed, || false)?.origin;
    let store = Store(root.join("profile"));
    let result = execute(&store, &[], Request::Add(Pinned, Source::Selected(row)));
    let wrote = store.0.try_exists()?;
    fs::remove_dir_all(root)?;
    assert!(origin.identifies(&original));
    assert_eq!(original.path(), folder);
    assert!(result.is_err() && !wrote);
    Ok(())
}

#[test]
fn saved_folder_sources_reject_unverified_or_rewritten_paths_before_saving() -> Result<()> {
    let root = std::env::temp_dir().join(format!("nw-invalid-folder-{}", std::process::id()));
    fs::create_dir(&root)?;
    let folder = root.join("Folder");
    let file = root.join("file.txt");
    fs::create_dir(&folder)?;
    fs::write(&file, b"untouched")?;
    let origin = Listing::read(&folder, || false)?.origin;
    let exact = Source::Picked(folder.clone()).resolve();
    let quoted = PathBuf::from(format!("\"{}\"", folder.display()));
    let store = Store(root.join("profile"));
    let sources = [
        ("picked case", Source::Picked(root.join("fOlDeR"))),
        (
            "unverified",
            Source::Current(folder.clone(), FolderOrigin::Unverified),
        ),
        ("current file", Source::Current(file.clone(), origin)),
        ("quoted", Source::Current(quoted, origin)),
    ];
    // A file can be chosen for Favorites, but never pinned.
    let chosen = Source::Picked(file.clone()).resolve();
    let pinned = execute(
        &store,
        &[],
        Request::Add(Pinned, Source::Picked(file.clone())),
    );
    // Favorites accepts files, so collection rules cannot hide a bad folder source.
    let errors = sources.map(|(case, source)| {
        (
            case,
            execute(&store, &[], Request::Add(Favorites, source)).err(),
        )
    });
    let profile_created = store.0.try_exists()?;
    fs::remove_dir_all(root)?;

    assert!(matches!(origin, FolderOrigin::Local(_)));
    assert_eq!(exact.unwrap().path(), folder);
    assert_eq!(chosen.unwrap().path(), file);
    assert_eq!(pinned.err(), Some(UNAVAILABLE));
    for (case, error) in errors {
        assert!(
            matches!(error, Some(NEEDS_REFRESH | UNAVAILABLE)),
            "{case}: {error:?}"
        );
    }
    assert!(!profile_created);
    Ok(())
}

fn setup(path: &Path) -> Result<(Window, Files)> {
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1060, 600)?;
    let mut f = Files::new(
        &mut win,
        path.to_owned(),
        vec![("Home", "Головна", "", path.to_owned())],
    )?;
    f.layout(&win);
    Ok((win, f))
}

fn reference(path: &str, id: u128) -> Link {
    let stamp = format!("d{:016x}{id:032x}", 1);
    Item::from_request(Path::new(path), &stamp).unwrap().into()
}

fn display<T: Clone + Into<Link>>(
    f: &mut Files,
    win: &Window,
    data: &Bookmarks,
    group: Collection,
    item: &T,
) {
    f.saved.data = Some(Arc::new(data.clone()));
    f.preview = Some(Preview::Saved(group));
    f.layout(win);
    f.saved_rows(win, Some(&item.clone().into()));
}

#[test]
fn saved_lists_filter_by_name_and_keep_the_directory_untouched() -> Result<()> {
    let (win, mut f) = setup(Path::new(r"C:\chosen"))?;
    let a = reference(r"D:\База\Робота", 3);
    let b = reference(r"D:\Робота\Інше", 4);
    let mut data = Bookmarks::default();
    data.add(Pinned, b.clone()).unwrap();
    data.add(Favorites, a.clone()).unwrap();
    data.add(Favorites, b.clone()).unwrap();
    f.pane_mut().draft = Some("draft".into());
    f.pane_mut().filter = "old".into();
    f.sync(&win);
    display(&mut f, &win, &data, Favorites, &a);
    assert_eq!(win.selection(SAVED), Some(0));
    assert_eq!(win.value(STATUS), r"D:\База\Робота");
    assert!(win.tab_stop(SAVED_DOWN));
    assert!(!win.tab_stop(SAVED_UP));
    win.text(SAVED_FIND, "   рОбОта ");
    f.event(&win, Event::Change(SAVED_FIND))?;
    assert_eq!(f.saved.visible, [0]);
    assert_eq!(win.selection(SAVED), Some(0));
    assert!(!win.tab_stop(SAVED_DOWN));
    f.saved_action(&win, SAVED_DOWN);
    assert!(f.saved.task.is_none());
    win.text(SAVED_FIND, "інше");
    f.event(&win, Event::Change(SAVED_FIND))?;
    assert_eq!(f.saved.visible, [1]);
    assert_eq!(win.selection(SAVED), None);
    assert!(!win.tab_stop(SAVED_OPEN));
    // The words of an empty list stay when the page is laid out again.
    win.text(SAVED_FIND, "absent");
    f.event(&win, Event::Change(SAVED_FIND))?;
    assert!(f.saved.visible.is_empty());
    f.layout(&win);
    assert!(win.placed(EMPTY_TITLE).is_some());
    assert_eq!(win.value(EMPTY_TITLE), "No matches");
    assert!(f.key(&win, VK_ESCAPE, SAVED_FIND));
    assert_eq!(f.saved.visible, [0, 1]);
    assert!(f.key(&win, VK_ESCAPE, SAVED));
    assert!(f.preview.is_none());
    assert_eq!(win.value(ADDRESS), "draft");
    assert_eq!(win.value(FIND), "old");
    assert_eq!(f.pane().location.path, Path::new(r"C:\chosen"));
    Ok(())
}

#[test]
fn saved_headers_and_actions_fit_in_both_languages() -> Result<()> {
    let (win, mut f) = setup(Path::new(r"C:\base"))?;
    let folder = reference(r"C:\Saved", 1);
    let mut data = Bookmarks::default();
    data.add(Pinned, folder.clone()).unwrap();
    for language in [Language::English, Language::Ukrainian] {
        win.test_language(language);
        for w in [640, 700, 866, 975, 1280, 1584] {
            win.resize_hidden(w, 420)?;
            display(&mut f, &win, &data, Pinned, &folder);
            win.check_grounds();
            let a = f.area(&win);
            let right = a.x + a.width - 16;
            // The name, the refresh and the filter stand in the first line.
            let [x, _, width, _] = win.placed(PREVIEW_NAME).unwrap();
            let [refresh, _, side, _] = win.placed(SAVED_REFRESH).unwrap();
            let [field, _, size, _] = win.placed(SAVED_FIND).unwrap();
            assert!(
                width >= 180
                    && x + width < refresh
                    && refresh + side < field
                    && field + size <= right,
                "{w} {width}"
            );
            // The commands follow below, between the filter and the list. All
            // of them have frames, 9 apart, and a line in a gap of its own.
            let list = win.placed(SAVED).unwrap()[1];
            let mut end = a.x + 16 - 9;
            for id in [SAVED_OPEN, SAVED_UP, SAVED_DOWN, SAVED_REMOVE, SAVED_CHECK] {
                let [left, top, width, height] = win.placed(id).unwrap();
                let gap = if id == SAVED_CHECK { 19 } else { 9 };
                assert_eq!(left, end + gap, "{w} {id}");
                assert!(top >= 98 && top + height <= list, "{w} {id}");
                end = left + width;
            }
            assert!(end <= right, "{w} {end}");
            for id in [
                SAVED,
                SAVED_OPEN,
                SAVED_CHECK,
                SAVED_UP,
                SAVED_DOWN,
                SAVED_REMOVE,
                SAVED_REFRESH,
                PREVIEW_BUTTON,
            ] {
                let [left, top, width, height] = win.placed(id).unwrap();
                assert!(left >= 0 && top >= 0 && left + width <= w && top + height <= 420);
            }
            for id in [ADDRESS, FIND, LIST, PREVIEW, PROPERTIES, PREVIEW_PREV, ZOOM] {
                assert!(win.placed(id).is_none());
            }
            assert_eq!(win.placed(FAVORITES).is_some(), w >= 866);
        }
    }
    Ok(())
}

#[test]
fn the_tab_key_follows_the_order_on_screen() -> Result<()> {
    use windows::Win32::UI::WindowsAndMessaging::{GW_HWNDNEXT, GetDlgCtrlID, GetWindow};
    let (win, _f) = setup(Path::new(r"C:\base"))?;
    let next =
        |child: &windows::Win32::Foundation::HWND| unsafe { GetWindow(*child, GW_HWNDNEXT) }.ok();
    let all = std::iter::successors(Some(win.child(SAVED_REFRESH)), next)
        .map(|child| unsafe { GetDlgCtrlID(child) } as u16);
    let own = all.filter(|id| (SAVED..=SAVED_CHECK).contains(id));
    let expected = [
        SAVED_REFRESH,
        SAVED_FIND,
        SAVED_OPEN,
        SAVED_UP,
        SAVED_DOWN,
        SAVED_REMOVE,
        SAVED_CHECK,
        SAVED,
    ];
    assert_eq!(own.collect::<Vec<_>>(), expected);
    Ok(())
}

fn complete(f: &mut Files, win: &Window) {
    let Reply::Directory(token, movement, path, result) =
        f.jobs.inbox.recv_timeout(Duration::from_secs(5)).unwrap()
    else {
        panic!()
    };
    f.directory(win, token, movement, path, result);
}

#[test]
fn saved_files_reveal_exact_names_and_never_launch_replacements() -> Result<()> {
    let root = std::env::temp_dir().join(format!("saved-reveal-{}", std::process::id()));
    fs::create_dir(&root)?;
    let file = root.join("Звіт.txt");
    let original = root.join("old.txt");
    fs::write(&file, b"one")?;
    let item = Query::parse(file.to_str().unwrap())
        .unwrap()
        .unwrap()
        .resolve()
        .unwrap();
    let (win, mut f) = setup(&root)?;
    let mut data = Bookmarks::default();
    data.add(Favorites, item.clone()).unwrap();
    f.pane_mut().filter = "other".into();
    f.sync(&win);
    display(&mut f, &win, &data, Favorites, &item);
    assert!(f.key(&win, VK_RETURN, SAVED));
    complete(&mut f, &win);
    assert_eq!(f.pane().path(), Some(file.clone()));
    assert!(f.pane().filter.is_empty() && f.preview.is_none() && !f.launching);
    display(&mut f, &win, &data, Favorites, &item);
    f.saved_action(&win, SAVED_OPEN);
    win.text(FIND, "new query");
    f.filter_pending = true;
    complete(&mut f, &win);
    assert_eq!(f.pane().filter, "new query");
    assert_eq!(f.pane().selected(), None);
    f.pane_mut().draft = Some("keep".into());
    fs::rename(&file, &original)?;
    fs::write(&file, b"two")?;
    display(&mut f, &win, &data, Favorites, &item);
    f.saved_action(&win, SAVED_OPEN);
    complete(&mut f, &win);
    assert_eq!(f.pane().draft.as_deref(), Some("keep"));
    assert!(win.value(STATUS).contains("changed"));
    assert_eq!(f.saved_group(), Some(Favorites));
    assert_eq!(f.selected_saved(&win), Some((0, &item.clone().into())));
    assert!(win.tab_stop(SAVED_CHECK) && win.tab_stop(SAVED_REMOVE));
    probe(&mut f, &win, &item, "Changed");
    assert!(!f.launching);
    assert_eq!(fs::read(&file)?, b"two");
    assert_eq!(fs::read(&original)?, b"one");
    fs::remove_file(file)?;
    fs::remove_file(original)?;
    fs::remove_dir(root)?;
    Ok(())
}

fn probe(f: &mut Files, win: &Window, item: &Item, expected: &str) {
    let item = &Link::from(item.clone());
    f.saved_action(win, SAVED_CHECK);
    assert_eq!(f.saved.availability(win, item), "Checking…");
    assert!(!win.tab_stop(SAVED_REMOVE));
    let Reply::Availability(token, result) =
        f.jobs.inbox.recv_timeout(Duration::from_secs(5)).unwrap()
    else {
        panic!()
    };
    f.availability_ready(win, &token, result);
    assert_eq!(f.saved.availability(win, item), expected);
    assert!(win.tab_stop(SAVED_REMOVE));
    assert_eq!(f.selected_saved(win).unwrap().1, item);
}

#[test]
fn availability_is_explicit_and_never_authorizes_a_later_open() -> Result<()> {
    let root = std::env::temp_dir().join(format!("saved-check-{}", std::process::id()));
    let folder = root.join("team");
    let absent = root.join("offline");
    fs::create_dir(&root)?;
    fs::create_dir(&folder)?;
    let item = Query::parse(folder.to_str().unwrap())
        .unwrap()
        .unwrap()
        .resolve()
        .unwrap();
    let (win, mut f) = setup(&root)?;
    let mut data = Bookmarks::default();
    data.add(Pinned, item.clone()).unwrap();
    display(&mut f, &win, &data, Pinned, &item);
    assert_eq!(f.saved.availability(&win, &item.clone().into()), "");
    assert!(f.jobs.inbox.try_recv().is_err());
    probe(&mut f, &win, &item, "Available");
    fs::rename(&folder, &absent)?;
    f.saved_action(&win, SAVED_OPEN);
    assert_eq!(f.saved_group(), Some(Pinned));
    complete(&mut f, &win);
    assert_eq!(f.pane().location.path, root);
    assert!(f.pane().pending.is_none());
    assert_eq!(f.saved_group(), Some(Pinned));
    assert_eq!(
        f.saved.availability(&win, &item.clone().into()),
        "Unavailable"
    );
    probe(&mut f, &win, &item, "Unavailable");
    fs::rename(&absent, &folder)?;
    probe(&mut f, &win, &item, "Available");
    f.saved_action(&win, SAVED_OPEN);
    assert!(f.key(&win, VK_ESCAPE, SAVED));
    complete(&mut f, &win);
    assert_eq!(f.pane().location.path, root);
    assert_eq!(f.saved_group(), Some(Pinned));
    assert!(f.pane().pending.is_none());
    f.saved_action(&win, SAVED_OPEN);
    complete(&mut f, &win);
    assert_eq!(f.pane().location.path, folder);
    assert!(f.saved_group().is_none());
    assert!(f.saved.reports.is_empty());
    fs::remove_dir(folder)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
fn canceled_check_cannot_update_a_new_selection_or_a_reopened_list() -> Result<()> {
    use new_win::start::paths::Issue;
    let (win, mut f) = setup(Path::new(r"C:\base"))?;
    let a = reference(r"C:\a", 1);
    let b = reference(r"C:\b", 2);
    let mut data = Bookmarks::default();
    data.add(Pinned, a.clone()).unwrap();
    data.add(Pinned, b.clone()).unwrap();
    display(&mut f, &win, &data, Pinned, &a);
    let old = Token::default();
    f.begin_probe(&win, old.clone(), a.clone(), false);
    f.saved_rows(&win, Some(&b));
    f.event(&win, Event::Selection(SAVED))?;
    assert!(cancelled(&old));
    let new = Token::default();
    f.begin_probe(&win, new.clone(), b.clone(), false);
    f.availability_ready(&win, &old, Ok(()));
    assert_eq!(f.saved.availability(&win, &a), "");
    assert_eq!(f.saved.availability(&win, &b), "Checking…");
    f.availability_ready(&win, &new, Err(Issue::Denied));
    assert_eq!(f.saved.availability(&win, &b), "Access denied");
    win.test_language(Language::Ukrainian);
    f.relabel(&win);
    assert_eq!(f.saved.availability(&win, &b), "Немає доступу");
    let late = Token::default();
    f.begin_probe(&win, late.clone(), b.clone(), false);
    f.end_preview(&win);
    display(&mut f, &win, &data, Pinned, &b);
    f.availability_ready(&win, &late, Ok(()));
    assert!(f.saved.reports.is_empty());
    Ok(())
}

#[test]
fn home_tabs_filter_only_destinations_and_keep_each_pane_independent() -> Result<()> {
    let (win, mut f) = setup(Path::new(r"C:\anchor"))?;
    f.places.push(("", "", "", r"Q:\".into()));
    let mut data = Bookmarks::default();
    let alpha = reference(r"C:\missing\Alpha", 17);
    let beta = reference(r"C:\missing\Beta", 18);
    data.add(Pinned, alpha.clone()).unwrap();
    data.add(Pinned, beta.clone()).unwrap();
    data.add(Favorites, reference(r"C:\other\unlisted", 19))
        .unwrap();
    f.saved.data = Some(Arc::new(data));
    f.pane_mut().draft = Some("unfinished".into());
    f.sync(&win);
    f.change(&win, ADD_TAB);
    assert_eq!(f.tabs.len(), 2);
    assert!(f.pane().is_home() && f.pane().loaded && f.pane().pending.is_none());
    assert_eq!(win.value(ADDRESS), "Home");
    assert!(f.pane().location.back().is_none());
    assert_eq!(f.pane().view.len(), 3);
    assert_eq!(f.pane().view.value(0, 0), "Alpha");
    f.saved.origin = Rc::downgrade(&f.pane().view);
    f.saved_ready(&win, Err(("Duplicate", "Дублікат")));
    assert_eq!(f.pane().view.len(), 3);
    assert_eq!(win.value(STATUS), "Duplicate");
    f.saved.error = None;
    assert_eq!(f.pane().view.value(2, 0), "Drive (Q:)");
    assert!(f.pane().view.entry(0).is_none());
    assert!(win.tab_stop(HOME_ADD) && win.tab_stop(PAGE_EDIT));
    assert!(!win.tab_stop(SORT));
    f.change(&win, SPLIT);
    let sibling = f.tab().panes[1].view.clone();
    for (filter, count) in [("missing", 0), ("unlisted", 0), ("  BeTA ", 1)] {
        win.text(FIND, filter);
        f.event(&win, Event::Change(FIND))?;
        f.finish_filter(&win);
        assert_eq!(f.pane().view.len(), count);
        assert!(Rc::ptr_eq(&sibling, &f.tab().panes[1].view));
    }
    assert_eq!(f.pane().view.value(0, 0), "Beta");
    f.activate_pane(&win, 1);
    assert_eq!(win.value(FIND), "");
    win.rows(LIST + 1, f.pane().view.clone(), Some(1), true);
    f.select(&win, LIST + 1);
    assert!(f.pane().path().is_none());
    let mut next = Bookmarks::default();
    next.add(Pinned, beta).unwrap();
    next.add(Pinned, alpha).unwrap();
    f.saved_ready(&win, Ok((Arc::new(next), None)));
    assert_eq!(win.selection(LIST + 1), Some(0));
    let mut replaced = Bookmarks::default();
    replaced
        .add(Pinned, reference(r"C:\missing\Beta", 800))
        .unwrap();
    f.saved_ready(&win, Ok((Arc::new(replaced), None)));
    assert_eq!(win.selection(LIST + 1), None);
    assert!(f.key(&win, VK_RETURN, LIST + 1));
    assert!(f.pane().pending.is_none());
    f.change(&win, CLOSE_TAB);
    assert_eq!(win.value(ADDRESS), "unfinished");
    assert_eq!(f.pane().location.folder(), Some(Path::new(r"C:\anchor")));
    assert!(!win.tab_stop(HOME_ADD) && !win.tab_stop(PAGE_EDIT));
    Ok(())
}

#[test]
fn the_editor_starts_with_the_first_line_when_the_chosen_one_fits() {
    fn check() -> Result<()> {
        let (win, mut f) = setup(Path::new(r"C:\chosen"))?;
        let mut data = Bookmarks::default();
        for i in 0..40 {
            let item = reference(&format!(r"C:\sample\entry-{i:02}"), i + 1);
            data.add(Favorites, item).unwrap();
        }
        f.saved.data = Some(Arc::new(data));
        win.unhide();
        f.layout(&win);
        // A reading that goes on keeps this list, without the profile of Windows.
        f.saved.task = Some(std::thread::spawn(|| {}));
        f.event(&win, Event::Button(FAVORITES))?;
        win.finish_page();
        assert_eq!(f.pane().view.len(), 40);
        f.pane_mut().select_one(Some(4));
        f.show_saved(&win, FAVORITES);
        win.finish_page();
        assert_eq!(win.selection(SAVED), Some(4));
        assert_eq!(win.first_row(SAVED), 0);
        f.end_preview(&win);
        f.pane_mut().select_one(Some(30));
        f.show_saved(&win, FAVORITES);
        win.finish_page();
        assert_eq!(win.selection(SAVED), Some(30));
        let first = win.first_row(SAVED);
        assert_eq!(first + win.full_rows(SAVED), 31, "the chosen one is whole");
        Ok(())
    }
    std::thread::spawn(|| crate::message::tests::unseen(|| check().unwrap()))
        .join()
        .unwrap();
}

#[test]
fn home_history_opens_a_verified_folder_and_keeps_failed_navigation_on_home() -> Result<()> {
    let root = std::env::temp_dir().join(format!("new-win-home-{}", std::process::id()));
    let child = root.join("child");
    let backup = root.join("old");
    fs::create_dir(&root)?;
    fs::create_dir(&child)?;
    fs::write(child.join("entry.txt"), "initial")?;
    let item = Query::parse(child.to_str().unwrap())
        .unwrap()
        .unwrap()
        .resolve()
        .unwrap();
    let mut data = Bookmarks::default();
    data.add(Pinned, item).unwrap();
    let (win, mut f) = setup(&root)?;
    f.saved.data = Some(Arc::new(data));
    f.initial_read(&win, None, None);
    complete(&mut f, &win);
    f.open_place(&win, HOME);
    assert!(f.pane().is_home());
    assert_eq!(f.pane().location.back(), Some(root.as_path()));
    win.text(FIND, "CH");
    f.event(&win, Event::Change(FIND))?;
    f.finish_filter(&win);
    let open = |f: &mut Files| {
        win.rows(LIST, f.pane().view.clone(), Some(0), true);
        f.select(&win, LIST);
        f.activate(&win);
    };
    open(&mut f);
    complete(&mut f, &win);
    assert_eq!(f.pane().location.folder(), Some(child.as_path()));
    assert_eq!(win.value(FIND), "");
    assert_eq!(f.pane().view.value(0, 0), "entry.txt");
    win.rows(LIST, f.pane().view.clone(), Some(0), true);
    f.select(&win, LIST);
    f.action(&win, BACK);
    assert!(f.pane().is_home());
    assert_eq!(win.value(FIND), "CH");
    assert_eq!(f.pane().location.forward(), Some(child.as_path()));
    f.action(&win, NEXT);
    complete(&mut f, &win);
    assert_eq!(f.pane().path(), Some(child.join("entry.txt")));
    f.action(&win, BACK);
    fs::rename(&child, &backup)?;
    fs::create_dir(&child)?;
    fs::write(child.join("replacement.txt"), "replacement")?;
    open(&mut f);
    win.text(FIND, "hil");
    f.event(&win, Event::Change(FIND))?;
    complete(&mut f, &win);
    assert!(f.pane().is_home() && !f.pane().message.is_empty());
    assert_eq!(f.pane().location.forward(), Some(child.as_path()));
    assert_eq!(f.pane().filter, "hil");
    assert_eq!(f.pane().view.value(0, 0), "child");
    assert!(f.pane().location.listing.entries.is_empty());
    assert!(!f.launching);
    f.action(&win, BACK);
    complete(&mut f, &win);
    assert_eq!(f.pane().location.folder(), Some(root.as_path()));
    assert!(f.pane().location.leads_home(Move::Forward));
    f.action(&win, NEXT);
    assert!(f.pane().is_home());
    assert_eq!(win.value(FIND), "hil");
    assert_eq!(fs::read(backup.join("entry.txt"))?, b"initial");
    assert_eq!(fs::read(child.join("replacement.txt"))?, b"replacement");
    fs::remove_file(backup.join("entry.txt"))?;
    fs::remove_file(child.join("replacement.txt"))?;
    fs::remove_dir(backup)?;
    fs::remove_dir(child)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
fn home_startup_and_handoff_use_local_collections_and_ignore_superseded_reads() -> Result<()> {
    let (win, mut f) = setup(Path::new(r"C:\not-visited"))?;
    f.saved.data = Some(Arc::new(Bookmarks::default()));
    let token = f.pane_mut().begin_read();
    f.open_place(&win, HOME);
    assert!(cancelled(&token));
    f.directory(
        &win,
        token,
        Move::Refresh,
        "stale".into(),
        Ok(Listing::default()),
    );
    assert!(f.pane().is_home());
    assert!(win.tab_stop(HOME));
    win.test_language(Language::Ukrainian);
    f.event(&win, Event::Preferences)?;
    f.event(&win, Event::Layout)?;
    assert_eq!(win.value(ADDRESS), "Головна");
    assert_eq!(win.value(TAB), "Головна");
    assert!(f.pane().draft.is_none());
    let state = f.tab().snapshot();
    let packed = state.pack()?;
    let decoded = new_win::files::transfer::State::unpack(&packed, || false)?;
    let mut data = Bookmarks::default();
    data.add(Pinned, reference(r"C:\new-window\local", 22))
        .unwrap();
    f.saved.data = Some(Arc::new(data));
    f.tabs[0] = Tab::restore(decoded, "Папка");
    f.show_tab(&win);
    assert_eq!(f.pane().view.value(0, 0), "local");
    assert!(f.pane().is_home() && f.pane().pending.is_none());
    Ok(())
}

#[test]
fn only_local_removal_moves_focus_to_a_neighbor() -> Result<()> {
    let (win, mut f) = setup(Path::new(r"C:\base"))?;
    let items = [
        reference(r"C:\a", 1),
        reference(r"C:\b", 2),
        reference(r"C:\c", 3),
    ];
    let mut data = Bookmarks::default();
    for item in &items {
        data.add(Favorites, item.clone()).unwrap();
    }
    display(&mut f, &win, &data, Favorites, &items[2]);
    f.saved.removing = Some(Favorites);
    data.remove(Favorites, &items[2]);
    f.saved_ready(&win, Ok((Arc::new(data.clone()), None)));
    assert_eq!(f.selected_saved(&win), Some((1, &items[1])));
    data.remove(Favorites, &items[1]);
    f.saved_ready(&win, Ok((Arc::new(data.clone()), None)));
    assert!(f.selected_saved(&win).is_none());
    assert!(!win.tab_stop(SAVED_REMOVE));
    f.end_preview(&win);
    f.pane_mut().message = "untouched".into();
    f.saved.origin = Rc::downgrade(&f.pane().view);
    f.pane_mut().rebuild();
    f.saved_ready(&win, Ok((Arc::new(data), Some(Favorites))));
    assert_eq!(f.pane().message, "untouched");
    Ok(())
}

#[test]
fn saved_drag_cancels_before_any_edit_and_rejects_filtered_lists() -> Result<()> {
    let (win, mut f) = setup(Path::new(r"C:\base"))?;
    let a = reference(r"C:\alpha", 1);
    let b = reference(r"C:\beta", 2);
    let mut data = Bookmarks::default();
    data.add(Pinned, a.clone()).unwrap();
    data.add(Pinned, b.clone()).unwrap();
    display(&mut f, &win, &data, Pinned, &a);
    for event in [
        Event::Layout,
        Event::CaptureLost,
        Event::Dismiss(win.handle),
    ] {
        f.event(&win, Event::BeginDrag(SAVED, 0))?;
        assert!(f.dragging_saved());
        f.event(&win, event)?;
        assert!(!f.dragging_saved());
        assert_ne!(unsafe { GetCapture() }, win.handle);
    }
    f.event(&win, Event::BeginDrag(SAVED, 0))?;
    assert!(f.key(&win, VK_ESCAPE, SAVED));
    assert!(!f.dragging_saved());
    assert_eq!(f.saved_group(), Some(Pinned));
    f.event(&win, Event::BeginDrag(SAVED, 1))?;
    assert!(!f.dragging_saved());
    win.text(SAVED_FIND, "a");
    f.saved_filter(&win);
    assert_eq!(f.saved.visible, [0, 1]);
    f.event(&win, Event::BeginDrag(SAVED, 0))?;
    assert!(!f.dragging_saved() && f.saved.task.is_none());
    assert_eq!(f.saved.data.as_deref(), Some(&data));
    Ok(())
}

fn finish_job(f: &mut Files, win: &Window) {
    let Reply::Saved(result) = f.jobs.inbox.recv_timeout(Duration::from_secs(5)).unwrap() else {
        panic!()
    };
    f.saved_ready(win, result);
}

#[test]
#[ignore = "uses a visible list and the Windows user DPAPI profile"]
fn live_saved_drag_scroll_and_stale_release() -> Result<()> {
    use crate::workspace::controls;
    use windows::Win32::{
        Foundation::{RECT, WPARAM},
        Graphics::Gdi::{ClientToScreen, UpdateWindow},
        UI::WindowsAndMessaging::*,
    };
    let profile = std::env::temp_dir().join(format!("new-win-saved-drag-{}", std::process::id()));
    fs::create_dir(&profile)?;
    let store = Store(profile.clone());
    let mut data = Bookmarks::default();
    for i in 0..40 {
        data.add(
            Favorites,
            reference(&format!(r"C:\sample\entry-{i}"), i + 1),
        )
        .unwrap();
    }
    store.save(&Bookmarks::default(), &data)?;
    let source = data.items(Favorites)[0].clone();
    let (win, mut f) = setup(&profile)?;
    f.saved.store = Some(store.clone());
    display(&mut f, &win, &data, Favorites, &source);
    unsafe {
        let _ = ShowWindow(win.handle, SW_SHOW);
        let _ = SetForegroundWindow(win.handle);
        let _ = UpdateWindow(win.handle);
    }
    win.finish_page();
    win.focus(SAVED);
    let list = win.child(SAVED);
    let mut r = RECT::default();
    unsafe {
        GetClientRect(list, &mut r)?;
    }
    let screen = |y| {
        let mut pt = POINT { x: 60, y };
        assert!(unsafe { ClientToScreen(list, &mut pt) }.as_bool());
        pt
    };
    let mouse = |pt, message| MSG {
        pt,
        message,
        wParam: WPARAM(usize::from(message == WM_MOUSEMOVE)),
        ..Default::default()
    };
    // The rows came while the window was hidden.
    win.restore_first_row(SAVED, 0);
    f.start_saved_drag(&win, 0);
    let edge = screen(r.bottom - 6);
    for _ in 0..3 {
        f.saved.drag.as_mut().unwrap().follow(&win, edge, true);
    }
    assert!(win.first_row(SAVED) >= 3);
    let top = screen(
        controls::row_bounds(list, win.first_row(SAVED))
            .unwrap()
            .top
            + 4,
    );
    f.saved.drag.as_mut().unwrap().follow(&win, top, true);
    assert!(win.first_row(SAVED) < 3);
    let outside = screen(-20);
    assert!(f.saved_pointer(&win, &mouse(outside, WM_LBUTTONUP)));
    assert!(!f.dragging_saved() && f.saved.task.is_none());
    assert_eq!(store.load()?, data);
    win.restore_first_row(SAVED, 0);
    let at = screen(controls::row_bounds(list, 2).unwrap().bottom - 1);
    f.start_saved_drag(&win, 0);
    assert!(f.saved_pointer(&win, &mouse(at, WM_MOUSEMOVE)));
    assert!(f.saved_pointer(&win, &mouse(at, WM_LBUTTONUP)));
    finish_job(&mut f, &win);
    assert!(data.move_to(Favorites, &source, 2));
    assert_eq!(store.load()?, data);
    assert_eq!(win.selection(SAVED), Some(2));
    f.start_saved_drag(&win, 2);
    let mut other = data.clone();
    other.remove(Favorites, &data.items(Favorites)[6]);
    store.save(&data, &other)?;
    let first = screen(controls::row_bounds(list, 0).unwrap().top + 1);
    assert!(f.saved_pointer(&win, &mouse(first, WM_LBUTTONUP)));
    finish_job(&mut f, &win);
    assert_eq!(f.saved.error, Some(CONFLICT));
    assert_eq!(store.load()?, other);
    assert_ne!(unsafe { GetCapture() }, win.handle);
    fs::remove_file(profile.join("bookmarks.v1"))?;
    fs::remove_file(profile.join("bookmarks.lock"))?;
    fs::remove_dir(profile)?;
    Ok(())
}

#[test]
#[ignore = "uses the Windows user DPAPI profile for a disposable list"]
fn live_saved_links_commit_before_close_and_reject_stale_edits() -> Result<()> {
    let root = std::env::temp_dir().join(format!("new-win-saved-links-{}", std::process::id()));
    let profile = root.join("profile");
    let folder = root.join("Файли");
    fs::create_dir(&root)?;
    fs::create_dir(&folder)?;
    let file = folder.join("документ.txt");
    fs::write(&file, b"untouched")?;
    let store = Store(profile.clone());
    {
        let (win, mut f) = setup(&folder)?;
        f.saved.store = Some(store.clone());
        f.initial_read(&win, Some("документ.txt".into()), None);
        complete(&mut f, &win);
        f.add_saved(&win, SAVE_ITEM);
        assert!(f.saved.task.is_some());
        // Do not pump the reply before closing.
    }
    let snapshot = store.load()?;
    let item = &snapshot.items(Favorites)[0];
    assert_eq!(item.path(), file);
    let (win, mut f) = setup(&folder)?;
    f.saved.store = Some(store.clone());
    f.event(&win, Event::Button(FAVORITES))?;
    finish_job(&mut f, &win);
    assert!(f.pane().is_favorites());
    f.pane_mut().select_one(Some(0));
    f.event(&win, Event::Button(PAGE_EDIT))?;
    assert_eq!(f.selected_saved(&win), Some((0, item)));
    finish_job(&mut f, &win);
    assert_eq!(f.saved.visible, [0]);
    assert_eq!(f.selected_saved(&win), Some((0, item)));
    f.saved_rows(&win, Some(item));
    let original = folder.join("moved.txt");
    fs::rename(&file, &original)?;
    let mut other = snapshot.clone();
    let target = Query::parse(folder.to_str().unwrap())
        .unwrap()
        .unwrap()
        .resolve()
        .unwrap();
    other.add(Pinned, target).unwrap();
    store.save(&snapshot, &other)?;
    f.saved_action(&win, SAVED_REMOVE);
    finish_job(&mut f, &win);
    assert_eq!(f.saved.error, Some(CONFLICT));
    assert_eq!(store.load()?, other);
    assert!(win.selection(SAVED).is_none());
    f.saved_action(&win, SAVED_REFRESH);
    finish_job(&mut f, &win);
    f.saved_rows(&win, Some(item));
    assert!(f.key(&win, VK_DELETE, SAVED));
    finish_job(&mut f, &win);
    let result = store.load()?;
    assert_eq!(result.items(Pinned), other.items(Pinned));
    assert!(result.items(Favorites).is_empty());
    assert_eq!(fs::read(&original)?, b"untouched");
    fs::remove_file(original)?;
    fs::remove_dir(folder)?;
    fs::remove_file(profile.join("bookmarks.v1"))?;
    fs::remove_file(profile.join("bookmarks.lock"))?;
    fs::remove_dir(profile)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "native saved row replacement on a separate test desktop"]
fn live_context_saved_refresh_and_removal_cannot_target_the_next_link() -> Result<()> {
    use crate::workspace::controls::row_bounds;
    use windows::Win32::{Graphics::Gdi::ClientToScreen, UI::WindowsAndMessaging::*};
    let (win, mut f) = setup(Path::new(r"C:\base"))?;
    let a = reference(r"C:\Projects\Renders", 101);
    let b = reference(r"C:\Projects\Textures", 102);
    let mut pins = Bookmarks::default();
    pins.add(Pinned, a.clone()).unwrap();
    pins.add(Pinned, b.clone()).unwrap();
    display(&mut f, &win, &pins, Pinned, &a);
    unsafe {
        let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
    }
    win.finish_page();
    let list = win.child(SAVED);
    let rect = row_bounds(list, 0).unwrap();
    let mut pt = POINT {
        x: rect.left + 25,
        y: (rect.top + rect.bottom) / 2,
    };
    unsafe { ClientToScreen(list, &mut pt).ok()? }
    let down = MSG {
        hwnd: list,
        message: WM_RBUTTONDOWN,
        pt,
        ..Default::default()
    };
    assert!(!f.filter_pointer(&win, SAVED, &down));
    assert!(f.saved_target(&win, Some(pt)).is_some());
    assert!(f.saved_target(&win, Some(pt)).is_none());
    assert!(!f.filter_pointer(&win, SAVED, &down));
    f.saved.removing = Some(Pinned);
    let mut after = Bookmarks::default();
    after.add(Pinned, b.clone()).unwrap();
    f.saved_ready(&win, Ok((Arc::new(after.clone()), None)));
    assert_eq!(win.selection(SAVED), Some(0));
    assert_eq!(f.selected_saved(&win), Some((0, &b)));
    assert!(f.saved_target(&win, Some(pt)).is_none());
    assert!(f.saved_target(&win, None).is_some());
    win.finish_page();
    assert!(!f.filter_pointer(&win, SAVED, &down));
    f.saved_ready(&win, Ok((Arc::new(after), None)));
    assert!(f.saved_target(&win, Some(pt)).is_none());
    assert!(!f.saved.busy());
    Ok(())
}
