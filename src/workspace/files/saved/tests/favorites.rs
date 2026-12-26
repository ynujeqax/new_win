use super::*;

#[test]
#[ignore = "uses a disposable DPAPI collection to simulate a competing editor"]
fn live_page_removal_requires_the_original_snapshot_and_never_touches_the_source() -> Result<()> {
    let root = std::env::temp_dir().join(format!("new-win-page-removal-{}", std::process::id()));
    fs::create_dir(&root)?;
    let file = root.join("original.txt");
    fs::write(&file, b"unchanged")?;
    let resolve = |path: &Path| {
        Query::parse(path.to_str().unwrap())
            .unwrap()
            .unwrap()
            .resolve()
            .unwrap()
    };
    let item = resolve(&file);
    let folder = resolve(&root);
    let mut original = Bookmarks::default();
    original.add(Favorites, item.clone()).unwrap();
    let profile = root.join("profile");
    let store = Store(profile.clone());
    store.save(&Bookmarks::default(), &original)?;
    let (win, mut f) = setup(&root)?;
    f.saved.store = Some(store.clone());
    f.open_place(&win, FAVORITES);
    finish_job(&mut f, &win);
    f.event(&win, Event::Context(CARD, None))?;
    assert_eq!(f.page_link(), Some(&item));
    let mut edited = original.clone();
    edited.add(Pinned, folder.clone()).unwrap();
    store.save(&original, &edited)?;
    f.remove_page_link(&win);
    finish_job(&mut f, &win);
    assert_eq!(f.saved.error, Some(CONFLICT));
    assert_eq!(store.load()?, edited);
    assert_eq!(fs::read(&file)?, b"unchanged");
    f.load_collections(&win, true);
    finish_job(&mut f, &win);
    assert_eq!(f.pane().selected(), None);
    f.event(&win, Event::Context(CARD, None))?;
    fs::rename(&file, root.join("moved.txt"))?;
    fs::write(&file, b"replacement")?;
    f.remove_page_link(&win);
    finish_job(&mut f, &win);
    assert!(store.load()?.items(Favorites).is_empty());
    assert_eq!(store.load()?.items(Pinned), [folder]);
    assert!(f.pane().view.links.is_empty());
    f.open_place(&win, HOME);
    f.event(&win, Event::Context(CARD, None))?;
    f.remove_page_link(&win);
    finish_job(&mut f, &win);
    assert_eq!(store.load()?, Bookmarks::default());
    assert_eq!(fs::read(&file)?, b"replacement");
    assert_eq!(fs::read(root.join("moved.txt"))?, b"unchanged");
    fs::remove_file(file)?;
    fs::remove_file(root.join("moved.txt"))?;
    fs::remove_file(profile.join("bookmarks.v1"))?;
    fs::remove_file(profile.join("bookmarks.lock"))?;
    fs::remove_dir(profile)?;
    fs::remove_dir(root)?;
    Ok(())
}

fn find(f: &mut Files, win: &Window, text: &str) -> Result<()> {
    win.text(FIND, text);
    f.event(win, Event::Change(FIND))?;
    f.finish_filter(win);
    Ok(())
}

#[test]
fn favorite_picture_skips_a_folder_and_returns_to_the_exact_card() -> Result<()> {
    let root = std::env::temp_dir().join(format!("new-win-fav-picture-{}", std::process::id()));
    fs::create_dir(&root)?;
    let first = root.join("one.png");
    let last = root.join("два.jpg");
    fs::write(&first, images::PNG)?;
    fs::write(&last, images::jpeg(Some(8)))?;
    let resolve = |p: &Path| {
        Query::parse(p.to_str().unwrap())
            .unwrap()
            .unwrap()
            .resolve()
            .unwrap()
    };
    let second = resolve(&last);
    let mut data = Bookmarks::default();
    for item in [resolve(&first), resolve(&root), second.clone()] {
        data.add(Favorites, item).unwrap();
    }
    let (win, mut f) = setup(&root)?;
    f.saved.data = Some(Arc::new(data));
    f.open_place(&win, FAVORITES);
    let next = |f: &mut Files| {
        loop {
            match f.next_reply() {
                Reply::Picture(token, data) => return f.show_picture(&win, token, data),
                Reply::CardPicture(token, data) => f.picture_ready(&win, &token, data),
                _ => panic!("picture reply expected"),
            }
        }
    };
    // The single-pane collection groups folders before files.
    assert!(f.key_with_modifiers(&win, VK_END, CARD, Modifiers::default()));
    assert!(f.key_with_modifiers(&win, VK_LEFT, f.content_focus(), Modifiers::default()));
    assert_eq!(f.page_link().map(Item::path), Some(first.as_path()));
    assert!(f.key_with_modifiers(&win, VK_SPACE, f.content_focus(), Modifiers::default()));
    next(&mut f);
    assert!(win.value(PICTURE).contains("one.png"));
    assert!(!win.tab_stop(PREVIEW_PREV));
    assert!(f.key_with_modifiers(&win, VK_RIGHT, PICTURE, Modifiers::default()));
    next(&mut f);
    assert!(win.value(PICTURE).contains("два.jpg"));
    assert!(win.value(PICTURE).contains("16 × 24 px"));
    assert!(f.key_with_modifiers(&win, VK_SPACE, PICTURE, Modifiers::default()));
    assert_eq!(f.page_link(), Some(&second));
    assert!(f.cards_visible() && win.tab_stop(f.content_focus()));
    assert!(!win.tab_stop(PICTURE) && !f.launching);
    fs::remove_file(first)?;
    fs::remove_file(last)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
fn favorite_preview_checks_the_read_handle_and_skips_folders_when_stepping() -> Result<()> {
    let root = std::env::temp_dir().join(format!("new-win-fav-preview-{}", std::process::id()));
    fs::create_dir(&root)?;
    let a = root.join("one.txt");
    let b = root.join("два.txt");
    let old = root.join("original");
    fs::write(&a, "one")?;
    fs::write(&b, "два")?;
    let resolve = |p: &Path| {
        Query::parse(p.to_str().unwrap())
            .unwrap()
            .unwrap()
            .resolve()
            .unwrap()
    };
    let mut data = Bookmarks::default();
    let folder = resolve(&root);
    let first = resolve(&a);
    let second = resolve(&b);
    assert!(local::preview_item(&folder).is_err());
    for item in [first.clone(), folder, second.clone()] {
        data.add(Favorites, item).unwrap();
    }
    let (win, mut f) = setup(&root)?;
    f.saved.data = Some(Arc::new(data));
    f.open_place(&win, FAVORITES);
    let receive = |f: &mut Files| {
        let Reply::Preview(token, data) = f.next_reply() else {
            panic!("text reply expected")
        };
        f.show_text(&win, token, data);
    };
    assert!(f.key(&win, VK_END, CARD));
    assert!(f.key(&win, VK_SPACE, f.content_focus()));
    assert!(win.value(PICTURE).starts_with("два.txt"));
    assert!(!f.launching && f.pane().pending.is_none());
    let pending = f.preview_job.clone().unwrap();
    assert!(f.key(&win, VK_LEFT, PREVIEW));
    assert!(cancelled(&pending));
    receive(&mut f);
    assert!(!win.value(PREVIEW).contains("два"));
    receive(&mut f);
    assert_eq!(win.value(PREVIEW), "one");
    assert!(f.key(&win, VK_ESCAPE, PREVIEW));
    assert_eq!(f.page_link(), Some(&first));
    assert!(win.tab_stop(f.content_focus()));
    f.change(&win, SPLIT);
    assert_eq!(f.pane().selected(), Some(0));
    assert!(f.key(&win, VK_SPACE, f.list()));
    receive(&mut f);
    assert_eq!(win.value(PREVIEW), "one");
    assert!(f.key(&win, VK_RIGHT, PREVIEW));
    receive(&mut f);
    assert_eq!(win.value(PREVIEW), "два");
    assert_eq!(f.pane().selected(), Some(2));
    assert!(f.key(&win, VK_ESCAPE, PREVIEW));
    assert_eq!(win.selection(f.list()), Some(2));
    fs::rename(&b, &old)?;
    fs::write(&b, "never display this replacement")?;
    assert!(local::preview_item(&second).is_err());
    assert!(f.key(&win, VK_SPACE, f.list()));
    receive(&mut f);
    assert!(win.value(PICTURE).contains("unavailable"));
    assert!(!win.value(PREVIEW).contains("replacement"));
    let shift = Modifiers {
        shift: true,
        ..Default::default()
    };
    assert!(!f.key_with_modifiers(&win, VK_LEFT, PREVIEW, shift));
    assert_eq!(f.pane().selected(), Some(2));
    assert!(f.preview_job.is_none());
    assert!(f.key(&win, VK_LEFT, PREVIEW));
    assert!(f.key(&win, VK_ESCAPE, PREVIEW));
    receive(&mut f);
    assert!(win.value(PREVIEW).is_empty());
    assert!(f.preview_job.is_none() && f.preview.is_none() && !f.launching);
    for path in [a, b, old] {
        fs::remove_file(path)?;
    }
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
fn favorites_cards_keep_group_order_and_remap_selection_when_the_panes_split() -> Result<()> {
    let (win, mut f) = setup(Path::new(r"C:\root"))?;
    win.resize_hidden(640, 420)?;
    let file = |name: &str, n: u128| {
        let item = Item::from_request(Path::new(name), &format!("f{:016x}{n:032x}", 1));
        Link::from(item.unwrap())
    };
    let original = [
        file(r"C:\x\other.txt", 10),
        reference(r"C:\x\second", 11),
        file(r"C:\x\README", 12),
        reference(r"C:\x\first", 13),
    ];
    let mut data = Bookmarks::default();
    for item in &original {
        data.add(Favorites, item.clone()).unwrap();
    }
    f.saved.data = Some(Arc::new(data));
    f.open_place(&win, FAVORITES);
    assert!(f.cards_visible() && !win.tab_stop(LIST));
    assert!(win.value(STATUS).contains("2 folders"));
    assert!(win.value(STATUS).contains("2 files"));
    for (idx, name) in ["second", "first", "other.txt", "README"]
        .into_iter()
        .enumerate()
    {
        assert_eq!(f.pane().view.value(idx, 0), name);
    }
    assert_eq!(win.placed(CARD).unwrap()[2..], [180, 118]);
    assert!(f.key(&win, VK_NEXT, CARD));
    assert_eq!(f.page_pin(), Some(&original[0]));
    assert_eq!(win.placed(CARD).unwrap()[2..], [277, 172]);
    assert_eq!(win.value(PAGE_SECONDARY), "Files");
    assert!(!win.tab_stop(HOME_ADD));
    assert_eq!(win.value(CARD), r"File · C:\x\other.txt");
    assert!(f.key(&win, VK_RIGHT, CARD));
    assert_eq!(f.page_pin(), Some(&original[2]));
    assert_eq!(f.content_focus(), CARD + 1);
    assert_eq!(f.pane().top, 2);
    win.resize_hidden(1280, 960)?;
    f.layout(&win);
    assert_eq!(f.pane().top, 0);
    assert_eq!(f.page_pin(), Some(&original[2]));
    assert_eq!(f.content_focus(), CARD + 3);
    f.change(&win, SPLIT);
    assert_eq!(f.pane().selected(), Some(2));
    assert_eq!(win.selection(f.list()), Some(2));
    assert!(win.tab_stop(LIST));
    f.change(&win, MERGE);
    assert!(f.cards_visible());
    assert_eq!(f.page_pin(), Some(&original[2]));
    assert_eq!(f.pane().selected(), Some(3));
    assert_eq!(f.saved.data.as_ref().unwrap().items(Favorites), original);
    find(&mut f, &win, "other.txt")?;
    assert_eq!(f.pane().view.len(), 1);
    assert_eq!(win.placed(CARD).unwrap()[2], 324);
    assert!(win.placed(PAGE_FOLDERS).is_none());
    assert!(win.placed(PAGE_NEXT).is_none());
    win.test_language(Language::Ukrainian);
    f.relabel(&win);
    assert_eq!(win.value(PAGE_SECONDARY), "Файли");
    find(&mut f, &win, "absent")?;
    assert_eq!(f.content_focus(), FIND);
    assert!(win.placed(CARD).is_none());
    assert_eq!(win.value(EMPTY_TITLE), "Збігів немає");
    let note = "Немає назв із «absent» на сторінці «Обране»";
    assert_eq!(win.value(EMPTY_NOTE), note);
    assert_eq!(win.value(EMPTY_CLEAR), "Очистити фільтр");
    assert!(win.placed(EMPTY_SEARCH).is_none());
    f.event(&win, Event::Button(EMPTY_CLEAR))?;
    assert!(win.placed(EMPTY_CLEAR).is_none());
    assert_eq!(f.pane().view.len(), original.len());
    assert_eq!(f.saved.data.as_ref().unwrap().items(Favorites), original);
    Ok(())
}

#[test]
fn an_empty_page_of_favorites_offers_to_choose_a_file() -> Result<()> {
    let (win, mut f) = setup(Path::new(r"C:\base"))?;
    f.saved.data = Some(Bookmarks::default().into());
    f.open_place(&win, FAVORITES);
    assert_eq!(win.value(EMPTY_TITLE), "No favorites yet");
    assert!(win.tab_stop(EMPTY_PICK) && win.value(EMPTY_PICK) == "Choose a file");
    f.open_place(&win, HOME);
    assert!(win.placed(EMPTY_PICK).is_none());
    Ok(())
}

#[test]
fn home_and_favorites_keep_distinct_filters_and_tab_local_rows_after_transfer() -> Result<()> {
    let (win, mut f) = setup(Path::new(r"C:\base"))?;
    f.places.push(("", "", "", r"Q:\".into()));
    let mut data = Bookmarks::default();
    data.add(Pinned, reference(r"C:\only-pin", 1)).unwrap();
    data.add(Favorites, reference(r"C:\work\Проєкт", 2))
        .unwrap();
    data.add(Favorites, reference(r"C:\work\Archive", 3))
        .unwrap();
    f.saved.data = Some(Arc::new(data));
    f.change(&win, ADD_TAB);
    find(&mut f, &win, "pin")?;
    assert_eq!(f.pane().view.len(), 1);
    f.event(&win, Event::Button(FAVORITES))?;
    assert_eq!(win.value(TAB + 1), "Favorites");
    assert_eq!(win.value(ADDRESS), "Favorites");
    assert_eq!(win.value(FIND), "");
    assert_eq!(f.pane().view.len(), 2);
    assert!(!win.tab_stop(HOME_ADD));
    assert!(win.tab_stop(PAGE_EDIT));
    assert!(f.preview.is_none());
    find(&mut f, &win, "  проЄкт ")?;
    assert_eq!(f.pane().view.len(), 1);
    assert_eq!(f.pane().view.value(0, 0), "Проєкт");
    f.action(&win, BACK);
    assert!(f.pane().is_home());
    assert_eq!(win.value(FIND), "pin");
    assert_eq!(f.pane().view.value(0, 0), "only-pin");
    assert!(win.tab_stop(NEXT));
    f.action(&win, NEXT);
    assert!(f.pane().is_favorites());
    assert_eq!(win.value(FIND), "  проЄкт ");
    f.change(&win, SPLIT);
    f.activate_pane(&win, 1);
    f.open_place(&win, HOME);
    assert_eq!(f.pane().view.len(), 2);
    assert!(f.tab().panes[0].is_favorites());
    assert_eq!(f.tab().panes[0].view.len(), 1);
    let bytes = f.tab().snapshot().pack()?;
    let restored = new_win::files::transfer::State::unpack(&bytes, || false)?;
    let mut next = Bookmarks::default();
    next.add(Favorites, reference(r"D:\other\Проєкт-2", 4))
        .unwrap();
    f.saved.data = Some(Arc::new(next));
    f.tabs[1] = Tab::restore(restored, "Folder");
    f.show_tab(&win);
    assert_eq!(f.tab().panes[0].view.value(0, 0), "Проєкт-2");
    assert_eq!(f.tab().panes[1].view.value(0, 0), "Drive (Q:)");
    win.test_language(Language::Ukrainian);
    f.activate_pane(&win, 0);
    f.event(&win, Event::Preferences)?;
    f.layout(&win);
    assert_eq!(win.value(TAB + 1), "Обране");
    assert_eq!(win.value(ADDRESS), "Обране");
    assert_eq!(f.pane().view.value(0, 1), "Папка");
    Ok(())
}

#[test]
fn favorites_reveal_the_original_file_restore_its_link_and_reject_a_replacement() -> Result<()> {
    let root = std::env::temp_dir().join(format!("new-win-fav-page-{}", std::process::id()));
    fs::create_dir(&root)?;
    let file = root.join("звіт.txt");
    let other = root.join("other.txt");
    let backup = root.join("old.txt");
    fs::write(&other, b"other")?;
    fs::write(&file, b"initial")?;
    let resolve = |p: &Path| {
        Query::parse(p.to_str().unwrap())
            .unwrap()
            .unwrap()
            .resolve()
            .unwrap()
    };
    let mut data = Bookmarks::default();
    data.add(Favorites, resolve(&root)).unwrap();
    data.add(Favorites, resolve(&file)).unwrap();
    let (win, mut f) = setup(&root)?;
    f.saved.data = Some(Arc::new(data));
    f.open_place(&win, HOME);
    f.open_place(&win, FAVORITES);
    find(&mut f, &win, "ЗВІТ")?;
    assert_eq!(f.pane().view.len(), 1);
    f.change(&win, SPLIT);
    let choose = |f: &mut Files| {
        let id = f.list();
        win.rows(id, f.pane().view.clone(), Some(0), true);
        f.select(&win, id);
        assert!(f.key(&win, VK_RETURN, id));
        let Reply::Open(..) = f.jobs.inbox.recv_timeout(Duration::from_secs(5)).unwrap() else {
            panic!()
        };
        f.launching = false;
        let item = f.page_link().cloned().unwrap();
        f.read_link(&win, item);
        complete(f, &win);
    };
    choose(&mut f);
    assert_eq!(f.pane().path(), Some(file.clone()));
    assert_eq!(f.pane().filter, "");
    assert!(!f.launching);
    f.action(&win, BACK);
    assert!(f.pane().is_favorites());
    assert_eq!(f.pane().filter, "ЗВІТ");
    assert_eq!(f.pane().selected(), Some(0));
    assert_eq!(f.page_link().unwrap().path(), file);
    fs::rename(&file, &backup)?;
    fs::write(&file, b"replacement")?;
    choose(&mut f);
    assert!(f.pane().is_favorites() && !f.pane().message.is_empty());
    assert!(f.tab().panes[1].is_favorites());
    assert_eq!(f.pane().location.forward(), Some(root.as_path()));
    assert!(!f.launching);
    assert_eq!(fs::read(&backup)?, b"initial");
    assert_eq!(fs::read(&file)?, b"replacement");
    for path in [file, backup, other] {
        fs::remove_file(path)?;
    }
    fs::remove_dir(root)?;
    Ok(())
}
