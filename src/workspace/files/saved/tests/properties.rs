use super::*;

fn receive(f: &mut Files, win: &Window) {
    match f.next_reply() {
        Reply::LinkProperties(token, result) => f.show_properties(win, token, result),
        Reply::Preview(token, result) => f.show_text(win, token, result),
        _ => panic!("unexpected job"),
    }
}

#[test]
fn properties_and_text_share_a_slot_and_never_publish_a_replaced_items_attributes() -> Result<()> {
    let root = std::env::temp_dir().join(format!("new-win-link-props-{}", std::process::id()));
    fs::create_dir(&root)?;
    let file = root.join("вміст.txt");
    let backup = root.join("copy");
    fs::write(&file, b"sample")?;
    let resolve = |path: &Path| {
        Query::parse(path.to_str().unwrap())
            .unwrap()
            .unwrap()
            .resolve()
            .unwrap()
    };
    let original = resolve(&file);
    let mut data = Bookmarks::default();
    data.add(Pinned, resolve(&root)).unwrap();
    data.add(Favorites, original.clone()).unwrap();
    let (win, mut f) = setup(&root)?;
    f.saved.data = Some(Arc::new(data));
    f.open_place(&win, HOME);
    assert!(f.enter(&win, CARD, true));
    receive(&mut f, &win);
    assert!(win.value(PROPERTIES).contains("Folder"));
    assert!(!win.value(PROPERTIES).contains("Size"));
    assert!(!win.tab_stop(PREVIEW_PREV) && !win.tab_stop(PREVIEW_NEXT));
    assert!(win.tab_stop(PREVIEW_BUTTON));
    f.action(&win, PREVIEW_BUTTON);
    assert!(f.preview.is_none());
    f.open_place(&win, FAVORITES);
    assert!(f.enter(&win, CARD, true));
    assert!(win.value(PROPERTIES).contains("Reading"));
    assert!(win.value(PROPERTIES).contains("вміст.txt"));
    assert!(win.value(PROPERTIES).contains(root.to_str().unwrap()));
    let token = f.preview_job.clone().unwrap();
    assert!(f.key(&win, VK_ESCAPE, PROPERTIES));
    assert!(cancelled(&token));
    assert!(f.key(&win, VK_SPACE, CARD));
    assert!(Arc::ptr_eq(&token, f.preview_job.as_ref().unwrap()));
    receive(&mut f, &win);
    assert!(win.value(PROPERTIES).is_empty());
    receive(&mut f, &win);
    assert_eq!(win.value(PREVIEW), "sample");
    assert!(f.key(&win, VK_ESCAPE, PREVIEW));
    assert!(f.key(&win, VK_SPACE, CARD));
    assert!(f.key(&win, VK_ESCAPE, PREVIEW));
    assert!(f.enter(&win, CARD, true));
    receive(&mut f, &win);
    assert!(win.value(PREVIEW).is_empty());
    receive(&mut f, &win);
    assert!(win.value(PROPERTIES).contains("6 bytes"));
    assert!(!win.value(PROPERTIES).contains("sample"));
    win.test_language(Language::Ukrainian);
    f.relabel(&win);
    assert!(win.value(PROPERTIES).contains("6 байтів"));
    assert!(win.value(PROPERTIES).contains("Розташування"));
    assert!(f.key(&win, VK_ESCAPE, PROPERTIES));
    f.change(&win, SPLIT);
    fs::rename(&file, &backup)?;
    fs::write(&file, b"replacement")?;
    assert_eq!(
        original.metadata().unwrap_err(),
        new_win::start::paths::Issue::Changed
    );
    assert!(f.enter(&win, f.list(), true));
    receive(&mut f, &win);
    let message = win.value(PROPERTIES);
    assert!(message.contains("змінився"));
    assert!(message.contains(root.to_str().unwrap()));
    assert!(!message.contains("Розмір") && !message.contains("Створено"));
    assert!(f.key(&win, VK_ESCAPE, PROPERTIES));
    fs::remove_file(&file)?;
    assert!(f.enter(&win, f.list(), true));
    receive(&mut f, &win);
    assert!(win.value(PROPERTIES).contains("недоступний"));
    assert!(f.pane().pending.is_none() && !f.launching);
    assert_eq!(fs::read(&backup)?, b"sample");
    fs::remove_file(backup)?;
    fs::remove_dir(root)?;
    Ok(())
}
