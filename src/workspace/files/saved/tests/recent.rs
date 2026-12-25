//! The newest files of the pinned folders on Home.
use super::*;

fn wait(f: &mut Files, win: &Window) {
    for _ in 0..250 {
        f.ready(win);
        if !f.folders.busy() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the folders were not read");
}

fn find(f: &mut Files, win: &Window, text: &str) -> Result<()> {
    win.text(FIND, text);
    f.event(win, Event::Change(FIND))?;
    f.finish_filter(win);
    Ok(())
}

fn page(root: &Path) -> Result<(Window, Files)> {
    let mut data = Bookmarks::default();
    for (folder, count) in [("One", 5), ("Two", 4)] {
        let folder = root.join(folder);
        fs::create_dir_all(&folder)?;
        for n in 0..count {
            let name = format!("{n} {}.txt", folder.file_name().unwrap().display());
            let time = SystemTime::now() - Duration::from_secs(60 * (n + 1) * count);
            fs::File::create(folder.join(name))?.set_modified(time)?;
        }
        let link = Query::parse(folder.to_str().unwrap()).unwrap().unwrap();
        data.add(Pinned, link.resolve().unwrap()).unwrap();
    }
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1184, 896)?;
    let tab = Tab::new(Pane::home(&win));
    let mut f = Files::with_tab(&mut win, tab, Vec::new())?;
    f.saved.data = Some(Arc::new(data));
    f.folders.live = true;
    f.refresh_page_rows(&win);
    f.layout(&win);
    Ok((win, f))
}

fn check(root: &Path) -> Result<()> {
    let (win, mut f) = page(root)?;
    // The cards stand in their places before the numbers come.
    let cards = [CARD, CARD + 1].map(|id| win.placed(id));
    assert_eq!(f.pane().view.links.len(), 2);
    assert!(win.placed(PAGE_RECENT).is_none());
    wait(&mut f, &win);
    assert_eq!([CARD, CARD + 1].map(|id| win.placed(id)), cards);
    assert!(win.value(CARD).ends_with(" · 5 items"));
    assert!(win.value(CARD + 1).ends_with(" · 4 items"));
    assert_eq!(f.pane().view.links.len(), 10);
    assert_eq!(win.value(PAGE_RECENT), "Recent changes");
    assert_eq!(win.value(STATUS), "");
    assert!(win.value(CARD + 2).starts_with("0 Two.txt · Two · "));
    assert!(!f.is_recent_card(CARD + 1) && f.is_recent_card(CARD + 2));

    // The arrows lead from the cards to the files.
    assert!(f.key(&win, VK_DOWN, CARD));
    assert!(f.key(&win, VK_DOWN, CARD + 2));
    let newest = root.join("One").join("0 One.txt");
    assert_eq!(f.page_pin().map(Link::path), Some(newest.as_path()));
    assert_eq!(win.value(STATUS), newest.to_string_lossy());
    assert!(f.can_preview_selection() && f.can_show_properties());

    // Fewer of them in a lower window, and none in the lowest.
    win.resize_hidden(1184, 560)?;
    f.layout(&win);
    assert_eq!(f.pane().view.links.len(), 5);
    assert_eq!(f.page_pin().map(Link::path), Some(newest.as_path()));
    win.resize_hidden(640, 420)?;
    f.layout(&win);
    assert_eq!(f.pane().view.links.len(), 2);
    assert!(win.placed(PAGE_RECENT).is_none() && win.placed(PAGE_NEXT).is_none());
    win.resize_hidden(1184, 896)?;
    f.layout(&win);
    assert_eq!(f.pane().view.links.len(), 10);

    // A filter finds folders and files that are on the page.
    find(&mut f, &win, "one")?;
    assert_eq!(f.pane().view.links.len(), 1 + 4);
    f.pane_mut().select_one(None);
    f.detail(&win);
    assert_eq!(win.value(STATUS), "5 of 10");
    find(&mut f, &win, "")?;

    // An old answer stays until the new one comes, also in the status line.
    f.choose_card(&win, 3);
    assert_eq!(f.page_pin().map(Link::path), Some(newest.as_path()));
    fs::remove_file(&newest)?;
    f.folders.expire();
    f.layout(&win);
    assert!(win.value(CARD).ends_with(" · 5 items"));
    wait(&mut f, &win);
    assert!(win.value(CARD).ends_with(" · 4 items"));
    let mut rows = f.pane().view.links.iter();
    assert!(rows.all(|row| row.target.path() != newest));
    assert_eq!(f.pane().selected(), None);
    assert_eq!(win.value(STATUS), "");

    // Two panes show lists, which have only the places.
    f.change(&win, SPLIT);
    assert_eq!(f.tab().panes[0].view.links.len(), 2);
    Ok(())
}

fn with_root(name: &str, check: fn(&Path) -> Result<()>) -> Result<()> {
    let root = std::env::temp_dir().join(format!("nw-{name}-{}", std::process::id()));
    fs::create_dir(&root)?;
    let result = std::panic::catch_unwind(|| check(&root));
    fs::remove_dir_all(&root)?;
    result.unwrap_or_else(|cause| std::panic::resume_unwind(cause))
}

#[test]
fn files_fill_only_the_room_below_the_cards() -> Result<()> {
    with_root("recent", check)
}

/// Many programs save like this: a new file takes the name of the old one.
fn save(file: &Path) -> Result<()> {
    let new = file.with_extension("new");
    fs::write(&new, b"changed")?;
    fs::rename(&new, file)?;
    Ok(())
}

fn come_back(f: &mut Files, win: &Window) {
    f.folders.away = true;
    f.watch_timer(win);
    assert!(f.folders.busy() && !f.folders.away);
    wait(f, win);
}

fn check_saved(root: &Path) -> Result<()> {
    let (win, mut f) = page(root)?;
    win.unhide();
    f.layout(&win);
    wait(&mut f, &win);
    f.watch_timer(&win);
    assert!(!f.folders.busy(), "nothing is read without a reason");
    let file = root.join("One").join("0 One.txt");
    f.choose_card(&win, 3);
    let chosen = |f: &Files| {
        let item = f.page_link().expect("the file lost its selection");
        assert_eq!(item.path(), file);
        item.verify().is_ok()
    };
    assert!(chosen(&f) && win.focused() == CARD + 3);

    // It becomes the newest one and keeps the selection and the focus.
    save(&file)?;
    assert!(!chosen(&f));
    come_back(&mut f, &win);
    assert!(chosen(&f));
    assert_eq!((f.pane().selected(), win.focused()), (Some(2), CARD + 2));
    assert_eq!(win.value(STATUS), file.to_string_lossy());

    // An attempt to open the old one finds the new one too.
    save(&file)?;
    f.open_page_item(&win);
    for _ in 0..250 {
        f.ready(&win);
        if !f.launching {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!f.launching && f.pane().message == NEEDS_REFRESH.0);
    wait(&mut f, &win);
    assert!(chosen(&f) && win.focused() == CARD + 2);

    // Enter must not open what comes to the place of a removed file.
    fs::remove_file(&file)?;
    come_back(&mut f, &win);
    assert_eq!((f.pane().selected(), win.focused()), (None, FIND));
    Ok(())
}

#[test]
fn a_file_that_was_saved_anew_is_found_again() {
    let work = || with_root("anew", check_saved).unwrap();
    std::thread::spawn(move || crate::message::tests::unseen(work))
        .join()
        .unwrap();
}
