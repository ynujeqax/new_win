use super::*;
use windows::Win32::UI::WindowsAndMessaging::{MSG, WM_LBUTTONDOWN};

fn pins<T: Into<Link>>(items: impl IntoIterator<Item = T>) -> Arc<Bookmarks> {
    let mut data = Bookmarks::default();
    for item in items {
        data.add(Pinned, item).unwrap();
    }
    Arc::new(data)
}

fn tab_entries(win: &Window) -> Vec<u16> {
    (CARD..CARD_END).filter(|&id| win.tab_stop(id)).collect()
}

#[test]
fn clearing_a_filter_restores_the_card_by_identity() -> Result<()> {
    let (win, mut f) = setup(Path::new(r"C:\base"))?;
    let first = reference(r"C:\saved\first", 1);
    let last = reference(r"C:\saved\last", 2);
    f.saved.data = Some(pins([first.clone(), last.clone()]));
    f.change(&win, ADD_TAB);
    assert!(f.key(&win, VK_RIGHT, CARD));
    assert_eq!(f.page_pin(), Some(&last));
    for id in [2, 3] {
        win.text(FIND, "absent");
        f.event(&win, Event::Change(FIND))?;
        f.finish_filter(&win);
        assert_eq!(f.pane().selected(), None);
        f.saved_ready(
            &win,
            Ok((pins([reference(r"C:\saved\last", id), first.clone()]), None)),
        );
        f.clear_filter(&win);
        assert_eq!(f.pane().selected(), (id == 2).then_some(0));
    }
    Ok(())
}

#[test]
fn card_history_restores_identity_after_reorder_but_not_a_replacement() -> Result<()> {
    let root = std::env::temp_dir().join(format!("new-win-home-card-{}", std::process::id()));
    fs::create_dir(&root)?;
    let resolve = |name: &str| {
        let path = root.join(name);
        fs::create_dir(&path).unwrap();
        Query::parse(path.to_str().unwrap())
            .unwrap()
            .unwrap()
            .resolve()
            .unwrap()
    };
    let a = resolve("alpha");
    let b = resolve("beta");
    let (win, mut f) = setup(&root)?;
    f.saved.data = Some(pins([a.clone(), b.clone()]));
    f.change(&win, ADD_TAB);
    assert_eq!(tab_entries(&win), [CARD]);
    assert!(f.key(&win, VK_RIGHT, CARD));
    assert_eq!(tab_entries(&win), [CARD + 1]);
    assert!(f.key(&win, VK_RETURN, CARD + 1));
    complete(&mut f, &win);
    assert_eq!(f.pane().location.folder(), Some(b.path()));
    assert!(win.tab_stop(LIST));
    assert!(tab_entries(&win).is_empty());
    f.saved_ready(&win, Ok((pins([b.clone(), a.clone()]), None)));
    f.action(&win, BACK);
    assert!(f.cards_visible());
    assert_eq!(f.pane().selected(), Some(0));
    assert_eq!(f.content_focus(), CARD);
    assert_eq!(win.value(STATUS), b.path().to_string_lossy());
    f.action(&win, NEXT);
    complete(&mut f, &win);
    let replacement = reference(b.path().to_str().unwrap(), 9999);
    f.saved_ready(&win, Ok((pins([replacement, a.clone().into()]), None)));
    f.action(&win, BACK);
    assert!(f.pane().is_home());
    assert_eq!(f.pane().selected(), None);
    fs::remove_dir(b.path())?;
    fs::remove_dir(a.path())?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
fn cards_page_in_both_languages_and_reject_clicks_after_refresh() -> Result<()> {
    let (win, mut f) = setup(Path::new(r"C:\base"))?;
    f.places.push(("", "", "", r"Q:\".into()));
    let items = (1..=40).map(|n| reference(&format!(r"C:\saved\item-{n}"), n));
    f.saved.data = Some(pins(items.clone()));
    f.change(&win, ADD_TAB);
    for lang in [Language::English, Language::Ukrainian] {
        win.test_language(lang);
        for width in [640, 866, 975, 1060, 1280, 1584] {
            win.resize_hidden(width, 420)?;
            f.layout(&win);
            let mut last = 0;
            for id in [
                PAGE_TITLE,
                PAGE_PREV,
                PAGE_NUMBER,
                PAGE_NEXT,
                HOME_ADD,
                PAGE_EDIT,
                SPLIT,
                MORE,
            ] {
                let [x, y, w, h] = win.placed(id).unwrap();
                assert!(
                    x >= last && y + h <= win.placed(PAGE_FOLDERS).unwrap()[1],
                    "{width} {id}"
                );
                last = x + w;
            }
            assert!(last < width);
            // Its name is the first thing to read on a page.
            assert!(win.placed(PAGE_TITLE).unwrap()[2] >= 130, "{width}");
        }
    }
    win.resize_hidden(640, 420)?;
    f.layout(&win);
    assert!(!win.tab_stop(LIST));
    assert_eq!(tab_entries(&win), [CARD]);
    f.wheel_cards(&win, -60);
    assert_eq!(f.pane().top, 0);
    // The low cards stand in two rows of two.
    f.wheel_cards(&win, -60);
    assert_eq!(f.pane().top, 4);
    assert_eq!(win.value(PAGE_NUMBER), "2 / 11");
    assert!(f.key(&win, VK_NEXT, CARD));
    assert_eq!(f.pane().selected(), Some(8));
    assert!(f.key(&win, VK_END, CARD));
    // The drive follows the pins.
    assert_eq!(f.pane().selected(), Some(40));
    assert!(!win.tab_stop(PAGE_NEXT));
    for mods in [
        Modifiers {
            shift: true,
            ..Default::default()
        },
        Modifiers {
            ctrl: true,
            ..Default::default()
        },
        Modifiers {
            alt: true,
            ..Default::default()
        },
    ] {
        assert!(!f.key_with_modifiers(&win, VK_HOME, CARD, mods));
        assert_eq!(f.pane().selected(), Some(40));
    }
    assert!(f.key(&win, VK_HOME, CARD));
    assert_eq!(f.pane().top, 0);
    f.track_card(
        CARD,
        &MSG {
            message: WM_LBUTTONDOWN,
            ..Default::default()
        },
    );
    f.saved_ready(&win, Ok((pins(items.rev()), None)));
    f.event(&win, Event::Button(CARD))?;
    assert_eq!(f.pane().selected(), Some(39));
    assert!(f.pane().pending.is_none());
    let original = tab_entries(&win);
    assert_eq!(original, [CARD + 3]);
    win.text(FIND, "absent");
    f.event(&win, Event::Change(FIND))?;
    f.finish_filter(&win);
    assert!(tab_entries(&win).is_empty());
    assert_eq!(f.content_focus(), FIND);
    assert!(f.key(&win, VK_ESCAPE, FIND));
    assert_eq!(f.pane().selected(), Some(39));
    assert_eq!(tab_entries(&win), original);
    assert!(f.key(&win, VK_HOME, f.content_focus()));
    assert_eq!(tab_entries(&win), [CARD]);
    f.change(&win, SPLIT);
    assert!(tab_entries(&win).is_empty());
    assert!(win.tab_stop(LIST));
    Ok(())
}
