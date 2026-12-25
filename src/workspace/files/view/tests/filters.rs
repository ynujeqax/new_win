use super::*;
use new_win::files::transfer::State;
use std::fs;

fn filter(win: &Window, f: &mut Files, text: &str) -> Result<()> {
    win.text(FIND, text);
    f.event(win, Event::Change(FIND))?;
    f.event(win, Event::Timer(FILTER_TIMER))
}

#[test]
fn language_change_during_debounce_preserves_typed_filter_and_navigation() -> Result<()> {
    let (win, mut f) = fixture()?;
    let token = f.pane_mut().begin_read();
    win.text(FIND, "Бюджет");
    f.event(&win, Event::Change(FIND))?;
    win.test_language(new_win::start::settings::Language::Ukrainian);
    f.event(&win, Event::Preferences)?;
    assert_eq!(win.value(FIND), "Бюджет");
    f.event(&win, Event::Timer(FILTER_TIMER))?;
    f.directory(&win, token, Move::Open, "B".into(), Ok(Listing::default()));
    assert_eq!(win.value(FIND), "Бюджет");
    assert_eq!(f.pane().filter, "Бюджет");
    assert_eq!(win.value(EMPTY_TITLE), "Збігів немає");
    Ok(())
}

#[test]
fn clearing_text_does_not_redirect_an_item_command_to_the_restored_row() -> Result<()> {
    let root = std::env::temp_dir().join(format!("new_win-retarget-{}", std::process::id()));
    fs::create_dir(&root)?;
    for name in ["alpha", "beta"] {
        fs::create_dir(root.join(name))?;
    }
    let (win, mut f) = fixture()?;
    f.read(&win, root.clone(), Move::Open);
    complete(&mut f, &win);
    win.rows(LIST, f.pane().view.clone(), Some(0), true);
    f.select(&win, LIST);
    for command in [PROPERTIES, OPEN_TAB, OPEN_PANE, OPEN_ITEM, MEASURE] {
        filter(&win, &mut f, "beta")?;
        win.rows(LIST, f.pane().view.clone(), Some(0), true);
        f.select(&win, LIST);
        assert_eq!(f.pane().path(), Some(root.join("beta")));
        win.text(FIND, "");
        f.event(&win, Event::Change(FIND))?;
        if command == OPEN_ITEM {
            f.event(&win, Event::Open(LIST, 0))?;
        } else {
            f.action(&win, command);
        }
        assert_eq!(f.pane().path(), Some(root.join("alpha")));
        assert!(f.preview.is_none());
        assert_eq!((f.tabs.len(), f.tab().panes.len()), (1, 1));
        assert!(f.pane().pending.is_none() && !f.size_requested());
    }
    win.text(FIND, "alp");
    f.event(&win, Event::Change(FIND))?;
    f.properties(&win);
    assert!(matches!(f.preview, Some(Preview::Properties)));
    for name in ["alpha", "beta"] {
        fs::remove_dir(root.join(name))?;
    }
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
fn type_and_text_filters_are_independent_and_scoped_to_the_visit() -> Result<()> {
    let root = std::env::temp_dir().join(format!(
        "new_win-types-{}-{}",
        std::process::id(),
        std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
    ));
    fs::create_dir(&root)?;
    let child = root.join("orbit.jpg");
    fs::create_dir(&child)?;
    let names = [
        "Orbit.png",
        "знімок.JPEG",
        "orbit.pdf",
        "orbit.wav",
        "orbit.mp4",
        "Orbit.tar.gz",
        "orbit.jpg.bak",
        ".png",
    ];
    for name in names {
        fs::write(root.join(name), b"")?;
    }
    let (win, mut f) = fixture()?;
    f.pane_mut().location = new_win::files::Location::new(root.clone());
    f.read(&win, root.clone(), Move::Open);
    complete(&mut f, &win);
    for (kind, count) in KindFilter::OPTIONS
        .into_iter()
        .zip([9, 1, 8, 2, 1, 1, 1, 1])
    {
        f.apply_filter(&win, kind);
        assert_eq!(f.pane().view.len(), count, "{kind:?}");
        assert_eq!(win.tab_stop(TYPE_FILTER), kind != KindFilter::All);
    }
    win.text(FIND, " Orbit ");
    f.event(&win, Event::Change(FIND))?;
    f.apply_filter(&win, KindFilter::Images);
    assert_eq!(f.pane().view.len(), 1);
    assert_eq!(f.pane().view.value(0, 0), "Orbit.png");
    assert_eq!(win.value(TYPE_FILTER), "Images");
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    f.read(&win, child.clone(), Move::Open);
    complete(&mut f, &win);
    assert_eq!(f.pane().kind, KindFilter::All);
    assert!(f.pane().filter.is_empty());
    let frame = f.tab().snapshot().pack()?;
    *f.tab_mut() = Tab::restore(State::unpack(&frame, || false)?, "Folder");
    f.show_tab(&win);
    f.action(&win, BACK);
    complete(&mut f, &win);
    assert_eq!(f.pane().kind, KindFilter::Images);
    assert_eq!(win.value(FIND), " Orbit ");
    assert_eq!(f.pane().view.len(), 1);
    f.change(&win, SPLIT);
    filter(&win, &mut f, "")?;
    assert_eq!(f.pane().view.len(), 2);
    filter(&win, &mut f, ".pdf")?;
    // The folder has a name of 40 letters or more, so only its beginning is here.
    let note = win.value(EMPTY_NOTE);
    assert!(
        note.starts_with("Nothing in the folder “new_win-types-"),
        "{note}"
    );
    assert!(
        note.ends_with("” matches every part of the filter"),
        "{note}"
    );
    f.event(&win, Event::Button(EMPTY_CLEAR))?;
    assert_eq!(f.pane().view.len(), 9);
    assert!(!f.pane().filtered());
    f.activate_pane(&win, 1);
    assert_eq!(f.pane().view.len(), 1);
    f.apply_filter(&win, KindFilter::All);
    assert_eq!(f.pane().view.len(), 7);
    assert_eq!(win.value(FIND), " Orbit ");
    for name in names {
        fs::remove_file(root.join(name))?;
    }
    fs::remove_dir(child)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
fn the_chip_of_a_narrowed_list_fits_and_follows_the_language() -> Result<()> {
    use new_win::start::settings::Language;
    let (win, mut f) = fixture()?;
    assert!(win.placed(TYPE_FILTER).is_none());
    f.apply_filter(&win, KindFilter::Images);
    for lang in [Language::English, Language::Ukrainian] {
        win.test_language(lang);
        for split in [false, true] {
            if split {
                f.change(&win, SPLIT);
            }
            for width in [640, 766, 810, 966, 990, 1046, 1085, 1280, 1584] {
                win.resize_hidden(width, 680)?;
                for id in [ADDRESS, FIND] {
                    f.edit_field(&win, id);
                    f.layout(&win);
                    let [x, _, w, _] = win.placed(id).unwrap();
                    let [tx, _, tw, _] = win.placed(TYPE_FILTER).unwrap();
                    let [mx, _, mw, _] = win.placed(MORE).unwrap();
                    assert!(w >= 120 && x + w < width);
                    assert!(mx + mw <= tx && tx + tw < win.placed(SORT).unwrap()[0]);
                    assert_eq!(win.value(TYPE_FILTER), win.tr("Images", "Зображення"));
                }
            }
            if split {
                f.change(&win, MERGE);
            }
        }
    }
    // A text alone has no frame around its mark: 18 px to another mark, 36 to
    // words. In Ukrainian the words of the chip have no room at these widths.
    f.apply_filter(&win, KindFilter::All);
    filter(&win, &mut f, "x")?;
    for (width, gap) in [(1050, 18 - 14), (1100, 36 - 23)] {
        win.resize_hidden(width, 680)?;
        f.layout(&win);
        let [x, _, w, _] = win.placed(TYPE_FILTER).unwrap();
        assert_eq!((w, win.placed(SORT).unwrap()[0] - x - w), (30, gap));
    }
    f.change(&win, ADD_TAB);
    assert!(!win.tab_stop(TYPE_FILTER));
    Ok(())
}

#[test]
fn clearing_after_history_split_and_transfer_restores_the_original_rows() -> Result<()> {
    let root = std::env::temp_dir().join(format!("new_win-filter-{}", std::process::id()));
    fs::create_dir(&root)?;
    let item = |i| root.join(format!("звіт-{i:03}.txt"));
    for i in 1..=90 {
        fs::write(item(i), b"")?;
    }
    let (win, mut f) = fixture()?;
    f.pane_mut().location = new_win::files::Location::new(root.clone());
    f.read(&win, root.clone(), Move::Open);
    complete(&mut f, &win);
    win.rows(LIST, f.pane().view.clone(), Some(42), true);
    f.select(&win, LIST);
    win.restore_first_row(LIST, 35);
    assert_eq!(win.first_row(LIST), 35);
    filter(&win, &mut f, "  ")?;
    filter(&win, &mut f, "090")?;
    filter(&win, &mut f, "немає")?;
    assert_eq!(win.selection(LIST), None);
    let child = root.join("other");
    fs::create_dir(&child)?;
    f.read(&win, child.clone(), Move::Open);
    complete(&mut f, &win);
    fs::remove_dir(child)?;
    fs::write(item(0), b"")?;
    f.action(&win, BACK);
    complete(&mut f, &win);
    assert_eq!(win.value(FIND), "немає");
    f.change(&win, SPLIT);
    let frame = f.tab().snapshot().pack()?;
    *f.tab_mut() = Tab::restore(State::unpack(&frame, || false)?, "Folder");
    f.show_tab(&win);
    f.event(&win, Event::Button(EMPTY_CLEAR))?;
    assert_eq!(f.pane().path(), Some(item(43)));
    assert_eq!(win.selection(LIST), Some(43));
    assert_eq!(win.first_row(LIST), 36);
    f.activate_pane(&win, 1);
    assert_eq!(win.value(FIND), "немає");
    fs::remove_file(item(43))?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    assert!(f.key(&win, VK_ESCAPE, FIND));
    assert_eq!(win.selection(LIST + 1), None);
    assert_eq!(win.first_row(LIST + 1), 36);
    assert_eq!(win.selection(LIST), Some(43));
    for i in (0..=90).filter(|i| *i != 43) {
        fs::remove_file(item(i))?;
    }
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
fn clearing_while_refresh_finishes_keeps_the_pre_filter_selection() -> Result<()> {
    let (win, mut f) = fixture()?;
    let path = std::env::temp_dir().join(format!("new_win-filter-f5-{}", std::process::id()));
    fs::create_dir(&path)?;
    let file = path.join("оригінал.txt");
    fs::write(&file, b"")?;
    f.read(&win, path.clone(), Move::Open);
    complete(&mut f, &win);
    win.rows(LIST, f.pane().view.clone(), Some(0), true);
    f.select(&win, LIST);
    for success in [true, false] {
        filter(&win, &mut f, "absent")?;
        let token = f.pane_mut().begin_read();
        win.text(FIND, "");
        f.event(&win, Event::Change(FIND))?;
        let result = if success {
            Listing::read(&path, || false)
        } else {
            Err(io::ErrorKind::PermissionDenied.into())
        };
        f.directory(&win, token, Move::Refresh, path.clone(), result);
        assert_eq!(win.selection(LIST), Some(0));
        assert_eq!(f.pane().path().as_ref(), Some(&file));
        assert!(!f.filter_pending);
    }
    fs::remove_file(file)?;
    fs::remove_dir(path)?;
    Ok(())
}
