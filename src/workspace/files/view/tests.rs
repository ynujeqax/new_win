use super::*;
use reads::checked_listing;
fn fixture() -> Result<(Window, Files)> {
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1584, 960)?;
    let mut f = Files::new(
        &mut win,
        "A".into(),
        vec![("Documents", "Документи", "", PathBuf::from("A"))],
    )?;
    f.layout(&win);
    Ok((win, f))
}

mod filters;
mod multiple;
mod refresh;
mod search;

/// The picture of a new page against every control on its own.
#[test]
fn no_control_is_missing_in_the_picture_of_a_page() {
    let work = || {
        let root = std::env::temp_dir().join(format!("nw-covered-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Folder")).unwrap();
        std::fs::write(root.join("a.txt"), "a").unwrap();
        let mut win = Window::isolated(Surface::Files).unwrap();
        let mut f = Files::new(&mut win, root.clone(), Vec::new()).unwrap();
        f.layout(&win);
        f.initial_read(&win, None, None);
        let mut wrong = Vec::new();
        for (w, h) in [(1584, 960), (1000, 640), (640, 480)] {
            win.conceal();
            win.resize_hidden(w, h).unwrap();
            win.unhide();
            f.layout(&win);
            for (step, page) in [
                (None, "list"),
                (Some(DETAILS), "details"),
                (Some(DETAILS), "no details"),
                (Some(VIEW_LIST), "gallery"),
                (Some(VIEW_LIST), "list again"),
                (Some(SPLIT), "two panes"),
                (Some(SPLIT), "three panes"),
                (Some(MERGE), "two panes again"),
                (Some(MERGE), "one pane"),
                (Some(ADD_TAB), "home"),
                (Some(CLOSE_TAB), "after home"),
            ] {
                match step {
                    Some(VIEW_LIST) => f.switch_view(&win, page == "gallery"),
                    Some(id) => f.change(&win, id),
                    None => {}
                }
                for _ in 0..20 {
                    f.ready(&win);
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                win.finish_page();
                let (stale, covered) = (win.stale(), win.covered());
                if !stale.is_empty() || !covered.is_empty() {
                    wrong.push(format!("{w} {page}: {stale:?} {covered:?}"));
                }
            }
        }
        std::fs::remove_dir_all(root).unwrap();
        assert!(wrong.is_empty(), "{wrong:#?}");
    };
    std::thread::spawn(move || crate::message::tests::unseen(work))
        .join()
        .unwrap();
}

/// A control with round corners shows those below it beside its edge, whether
/// it is painted alone, together with the page or after them.
#[test]
fn round_controls_have_the_same_edge_however_they_are_painted() {
    let work = || {
        use crate::workspace::chrome::Offer;
        let root = std::env::temp_dir().join(format!("nw-edge-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        for n in 0..40 {
            std::fs::write(root.join(format!("{n:03}.txt")), "row").unwrap();
        }
        let mut win = Window::isolated(Surface::Files).unwrap();
        let mut f = Files::new(&mut win, root.clone(), Vec::new()).unwrap();
        f.layout(&win);
        f.initial_read(&win, None, None);
        let mut wrong = Vec::new();
        // In the narrow one the details lie over the list too.
        for (w, h) in [(1584, 700), (1000, 640)] {
            win.conceal();
            win.resize_hidden(w, h).unwrap();
            win.unhide();
            f.layout(&win);
            for _ in 0..20 {
                f.ready(&win);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            f.offer(&win, Offer::Recycled, "a.txt", "moved".into());
            win.finish_page();
            let [_, y, _, high] = win.placed(OFFER).unwrap();
            // The rows that reach below the notice, then none of them.
            let below = (0..40).filter(|&row| {
                let list = win.child(LIST);
                let at = win.placed(LIST).unwrap()[1];
                let r = crate::workspace::controls::row_bounds(list, row);
                r.is_some_and(|r| at + r.bottom > y && at + r.top < y + high)
            });
            let below: Vec<_> = below.collect();
            assert!(!below.is_empty(), "{w}");
            for row in below.into_iter().chain([0]) {
                win.rows(LIST, f.pane().view.clone(), Some(row), true);
                let stale = win.stale();
                if !stale.is_empty() {
                    wrong.push(format!("{w}, row {row}: {stale:?}"));
                }
            }
        }
        std::fs::remove_dir_all(root).unwrap();
        assert!(wrong.is_empty(), "{wrong:#?}");
    };
    std::thread::spawn(move || crate::message::tests::unseen(work))
        .join()
        .unwrap();
}

/// The folder under a card is copied from the display, where a control can
/// still wait for its turn.
#[test]
fn no_blank_control_gets_into_the_picture_under_a_card() {
    use windows::Win32::{
        Foundation::RECT,
        Graphics::Gdi::InvalidateRect,
        Graphics::Gdi::{FillRect, GetDC, GetStockObject, HBRUSH, ReleaseDC, WHITE_BRUSH},
    };
    let work = || {
        let root = std::env::temp_dir().join(format!("nw-blank-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut win = Window::isolated(Surface::Files).unwrap();
        let mut f = Files::new(&mut win, root.clone(), Vec::new()).unwrap();
        win.resize_hidden(1000, 640).unwrap();
        win.unhide();
        f.layout(&win);
        f.initial_read(&win, None, None);
        for _ in 0..20 {
            f.ready(&win);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        win.finish_page();
        assert!(win.stale().is_empty());
        let picture = || {
            crate::workspace::chrome::still(&win, true)
                .unwrap()
                .pixels()
                .0
                .to_vec()
        };
        let before = picture();
        let button = win.child(REFRESH);
        let [.., right, bottom] = win.placed(REFRESH).unwrap();
        let all = RECT {
            right,
            bottom,
            ..Default::default()
        };
        unsafe {
            let dc = GetDC(Some(button));
            FillRect(dc, &all, HBRUSH(GetStockObject(WHITE_BRUSH).0));
            ReleaseDC(Some(button), dc);
            let _ = InvalidateRect(Some(button), None, false);
        }
        let differ = picture()
            .iter()
            .zip(&before)
            .filter(|(a, b)| a != b)
            .count();
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(differ, 0);
    };
    std::thread::spawn(move || crate::message::tests::unseen(work))
        .join()
        .unwrap();
}

/// Only what has changed is drawn for a new page.
#[test]
fn nothing_of_the_page_before_stays_on_the_display() {
    use crate::workspace::controls::send;
    use new_win::start::settings::Language;
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER,
        SetWindowPos, WM_KEYDOWN, WM_KEYUP, WM_TIMER,
    };
    let work = || {
        let root = std::env::temp_dir().join(format!("nw-stale-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Folder").join("Inner")).unwrap();
        for n in 0..60 {
            std::fs::write(root.join(format!("{n:02}.txt")), "words\n".repeat(n)).unwrap();
        }
        for name in ["y.png", "z.png"] {
            std::fs::write(root.join(name), images::tagged_png()).unwrap();
        }
        let mut win = Window::isolated(Surface::Files).unwrap();
        win.resize_hidden(1184, 896).unwrap();
        let mut f = Files::new(&mut win, root.clone(), Vec::new()).unwrap();
        f.layout(&win);
        win.unhide();
        f.initial_read(&win, None, None);
        let press = |key: VIRTUAL_KEY| {
            let list = win.child(LIST);
            send(list, WM_KEYDOWN, key.0 as usize, 0);
            send(list, WM_KEYUP, key.0 as usize, 0);
        };
        type Step<'a> = (&'a str, &'a dyn Fn(&mut Files));
        let find = |f: &mut Files, words: &str| {
            win.text(FIND, words);
            f.event(&win, Event::Change(FIND)).unwrap();
            f.event(&win, Event::Timer(FILTER_TIMER)).unwrap();
        };
        let act = |f: &mut Files, id| f.event(&win, Event::Button(id)).unwrap();
        let speak = |f: &mut Files, language| {
            win.test_language(language);
            f.event(&win, Event::Preferences).unwrap();
            f.event(&win, Event::Layout).unwrap();
        };
        let size = |f: &mut Files, w, h| {
            let only = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
            unsafe { SetWindowPos(win.handle, None, 0, 0, win.px(w), win.px(h), only) }.unwrap();
            f.event(&win, Event::Layout).unwrap();
        };
        let steps: &[Step] = &[
            ("first", &|_| {}),
            ("a folder is chosen", &|_| press(VK_HOME)),
            ("a file is chosen", &|_| press(VK_DOWN)),
            ("the next file", &|_| press(VK_DOWN)),
            ("the end of the list", &|_| press(VK_END)),
            ("the details", &|f| act(f, DETAILS)),
            ("a file with details", &|_| press(VK_UP)),
            ("a folder with details", &|_| press(VK_HOME)),
            ("a filter", &|f| find(f, "1")),
            ("a file of the filter", &|_| press(VK_DOWN)),
            ("nothing is found", &|f| find(f, "nothing")),
            ("no filter", &|f| find(f, "")),
            ("a file again", &|_| press(VK_DOWN)),
            ("a preview", &|f| f.preview(&win)),
            ("no preview", &|f| f.preview(&win)),
            ("another file", &|_| press(VK_DOWN)),
            ("Ukrainian", &|f| speak(f, Language::Ukrainian)),
            ("a file in Ukrainian", &|_| press(VK_DOWN)),
            ("English", &|f| speak(f, Language::English)),
            ("the theme", &|f| {
                assert!(!win.deliver(f, Event::Theme).unwrap());
            }),
            ("a file with the theme", &|_| press(VK_DOWN)),
            ("smaller", &|f| size(f, 900, 700)),
            ("a file of the smaller one", &|_| press(VK_DOWN)),
            ("larger", &|f| size(f, 1300, 800)),
            ("another folder", &|f| {
                f.event(&win, Event::Open(LIST, 0)).unwrap()
            }),
            ("its folder", &|_| press(VK_HOME)),
            ("back", &|f| act(f, BACK)),
            ("the gallery", &|f| f.switch_view(&win, true)),
            ("a tile", &|_| press(VK_RIGHT)),
            ("the list", &|f| f.switch_view(&win, false)),
            ("no details", &|f| act(f, DETAILS)),
            ("the last file", &|_| press(VK_DOWN)),
            ("a photo", &|_| press(VK_END)),
            ("details beside the photo", &|f| act(f, DETAILS)),
            ("another photo", &|_| press(VK_UP)),
            ("a text after it", &|_| press(VK_UP)),
            ("a photo with details", &|_| press(VK_DOWN)),
            ("no room for the details", &|f| size(f, 900, 700)),
            ("a photo without room", &|_| press(VK_DOWN)),
            ("room for the details", &|f| size(f, 1300, 800)),
            ("no details again", &|f| act(f, DETAILS)),
        ];
        let mut wrong = Vec::new();
        // The second time every step begins before the one before is painted.
        for painted in [true, false] {
            for (name, step) in steps {
                step(&mut f);
                for _ in 0..12 {
                    let mut msg = MSG::default();
                    while unsafe { PeekMessageW(&mut msg, None, WM_TIMER, WM_TIMER, PM_REMOVE) }
                        .as_bool()
                    {
                        unsafe { DispatchMessageW(&msg) };
                    }
                    for event in win.take_events() {
                        win.deliver(&mut f, event).unwrap();
                    }
                    f.ready(&win);
                    win.finish_page();
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                let stale = if painted { win.stale() } else { Vec::new() };
                if !stale.is_empty() {
                    wrong.push(format!("{name}: {stale:?}"));
                }
            }
            let stale = win.stale();
            if !stale.is_empty() {
                wrong.push(format!("painted {painted}, at the end: {stale:?}"));
            }
        }
        std::fs::remove_dir_all(root).unwrap();
        assert!(wrong.is_empty(), "{wrong:#?}");
    };
    std::thread::spawn(move || crate::message::tests::unseen(work))
        .join()
        .unwrap();
}

/// The window is on show, so its page turns without drawing.
#[test]
fn back_from_home_returns_a_long_list_to_its_first_row() {
    let work = || {
        let root = std::env::temp_dir().join(format!("nw-back-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        for n in 0..120 {
            std::fs::write(root.join(format!("{n:03}.txt")), "").unwrap();
        }
        let mut win = Window::isolated(Surface::Files).unwrap();
        win.resize_hidden(1184, 896).unwrap();
        let mut f = Files::new(&mut win, root.clone(), Vec::new()).unwrap();
        f.layout(&win);
        win.unhide();
        let settle = |f: &mut Files| {
            for _ in 0..40 {
                f.ready(&win);
                win.finish_page();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        f.initial_read(&win, None, None);
        settle(&mut f);
        let mut seen = Vec::new();
        for row in [60, 5, 119] {
            win.restore_first_row(LIST, row);
            let before = win.first_row(LIST);
            for id in [HOME, BACK] {
                f.event(&win, Event::Button(id)).unwrap();
                settle(&mut f);
            }
            seen.push((before, win.first_row(LIST)));
        }
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(seen[0].0, 60);
        assert!(seen.iter().all(|(a, b)| a == b), "{seen:?}");
    };
    std::thread::spawn(move || crate::message::tests::unseen(work))
        .join()
        .unwrap();
}

/// Larger text of Windows is the same window with less room, never cut text.
#[test]
fn larger_text_enlarges_the_rows_and_buttons_with_the_letters() -> Result<()> {
    let root = std::env::temp_dir().join(format!("nw-text-{}", std::process::id()));
    std::fs::create_dir_all(&root)?;
    std::fs::write(root.join("a.txt"), "a")?;
    let look = |percent, panes| -> Result<_> {
        crate::theme::set_text_size(percent);
        let mut win = Window::isolated(Surface::Files)?;
        assert_eq!(win.px(100), percent as i32);
        win.resize_hidden(792, 660)?;
        let mut f = Files::new(&mut win, root.clone(), Vec::new())?;
        f.layout(&win);
        f.initial_read(&win, None, None);
        while !f.pane().ready() {
            f.ready(&win);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for _ in 1..panes {
            f.change(&win, SPLIT);
        }
        let places = win.places();
        let row = crate::workspace::controls::row_bounds(win.child(LIST), 0).unwrap();
        let row = row.bottom - row.top;
        // It is measured at its end, still with the larger text.
        drop((f, win));
        crate::theme::set_text_size(100);
        Ok((places, row))
    };
    for panes in [1, 4] {
        let (usual, row) = look(100, panes)?;
        assert!(usual.values().flatten().count() > 12);
        for percent in [125, 150, 200] {
            let (places, taller) = look(percent, panes)?;
            for ((id, a), (_, b)) in usual.iter().zip(&places) {
                match (a, b) {
                    (Some(a), Some(b)) => {
                        // One from rounding, and one that a button with words
                        // gets at a scale that is not whole.
                        assert!(
                            a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 2),
                            "{id} {a:?} {b:?}"
                        )
                    }
                    (a, b) => assert_eq!(a, b, "{id}"),
                }
            }
            assert!(
                (taller * 100 - row * percent as i32).abs() <= 200,
                "{row} {taller}"
            );
        }
    }
    std::fs::remove_dir_all(root)?;

    // A small window that is already open becomes large enough.
    let win = Window::isolated(Surface::Files)?;
    win.resize_hidden(700, 440)?;
    crate::theme::set_text_size(150);
    win.grow_to_least();
    assert_eq!(win.size(), (640, 420));
    crate::theme::set_text_size(100);
    win.grow_to_least();
    assert_eq!(win.size(), (960, 630), "it does not shrink back");
    Ok(())
}

/// The setting may change while the window is open.
#[test]
fn a_window_already_open_takes_the_new_text_size_as_a_whole() -> Result<()> {
    let root = std::env::temp_dir().join(format!("nw-text-now-{}", std::process::id()));
    std::fs::create_dir_all(&root)?;
    std::fs::write(root.join("a.txt"), "a")?;
    let open = |grid: bool, panes| -> Result<(Window, Files)> {
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1200, 900)?;
        let mut f = Files::new(&mut win, root.clone(), Vec::new())?;
        f.layout(&win);
        f.initial_read(&win, None, None);
        while !f.pane().ready() {
            f.ready(&win);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for _ in 1..panes {
            f.change(&win, SPLIT);
        }
        if grid {
            f.action(&win, GALLERY);
        }
        Ok((win, f))
    };
    let look = |win: &Window| {
        let row = crate::workspace::controls::row_bounds(win.child(LIST), 0);
        (win.size(), win.places(), row)
    };
    for (grid, panes) in [(false, 1), (true, 1), (false, 4)] {
        crate::theme::set_text_size(100);
        let (win, mut f) = open(grid, panes)?;
        crate::theme::set_text_size(150);
        let (fresh, _other) = open(grid, panes)?;
        // The way of a change in Windows: a posted message, then the event.
        win.take_events();
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, GetParent, MSG, PM_REMOVE, PeekMessageW,
        };
        let hwnd = unsafe { GetParent(win.child(LIST))? };
        crate::surface::restyle(hwnd)?;
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        let events = win.take_events();
        assert!(events.iter().any(|e| matches!(e, Event::Theme)));
        for event in events {
            win.deliver(&mut f, event)?;
        }
        let (mut size, mut whole) = (0u32, 0u32);
        crate::workspace::controls::send(
            win.child(PREVIEW),
            windows::Win32::UI::Controls::RichEdit::EM_GETZOOM,
            &raw mut size as usize,
            &raw mut whole as isize,
        );
        assert_eq!((size, whole), (150, 100), "the text of the preview card");
        win.resize_hidden(1200, 900)?;
        f.layout(&win);
        assert_eq!(look(&win), look(&fresh), "{grid} {panes}");
        crate::theme::set_text_size(100);
    }
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn empty_states_distinguish_a_failed_refresh_hidden_items_and_partial_results() -> Result<()> {
    let (win, mut f) = fixture()?;
    use std::fs;
    let root = std::env::temp_dir().join(format!("new_win-empty-{}", std::process::id()));
    let reply = |f: &mut Files, result| {
        let token = f.pane_mut().begin_read();
        f.layout(&win);
        assert!(win.placed(EMPTY_TITLE).is_none());
        let movement = if f.pane().loaded {
            Move::Refresh
        } else {
            Move::Open
        };
        f.directory(&win, token, movement, root.clone(), result);
    };
    reply(&mut f, Ok(Listing::default()));
    assert_eq!(win.value(EMPTY_TITLE), "This folder is empty");
    assert!((EMPTY_SEARCH..=EMPTY_RETRY).all(|id| win.placed(id).is_none()));
    // Only the message, in the middle of the whole page.
    assert!(win.tab_stop(EMPTY_CREATE) && f.details && !f.metadata_visible(&win));
    assert!((DETAIL_CLOSE..PICTURE).all(|id| win.placed(id).is_none()));
    let wide = crate::workspace::controls::command_width("New folder", true);
    let left = 216 + (1358 - wide) / 2;
    assert_eq!(win.placed(EMPTY_CREATE), Some([left, 556, wide, 31]));
    assert_eq!(win.value(STATUS), "0 items");
    let stale = f.pane_mut().begin_read();
    f.layout(&win);
    assert!(win.placed(EMPTY_TITLE).is_none());
    assert!(f.key(&win, VK_ESCAPE, LIST));
    assert!(cancelled(&stale));
    assert!(win.placed(EMPTY_TITLE).is_some());
    f.directory(
        &win,
        stale,
        Move::Refresh,
        root.clone(),
        Err(io::ErrorKind::PermissionDenied.into()),
    );
    assert_eq!(win.value(EMPTY_TITLE), "This folder is empty");
    reply(&mut f, Err(io::ErrorKind::PermissionDenied.into()));
    assert_eq!(win.value(EMPTY_TITLE), "Folder unavailable");
    assert!(win.tab_stop(EMPTY_ADDRESS));
    assert!(
        !f.can_detach(0),
        "a failed refresh leaves no confirmed folder to transfer"
    );
    assert_eq!(win.value(EMPTY_NOTE), "Access is denied");
    assert_eq!(win.value(STATUS), "");
    f.event(&win, Event::Button(EMPTY_ADDRESS))?;
    assert!(f.pane().pending.is_none());
    reply(
        &mut f,
        Ok(Listing {
            skipped: 3,
            ..Default::default()
        }),
    );
    assert!(win.value(STATUS).contains("3 unavailable"));
    assert!(win.tab_stop(EMPTY_RETRY));
    assert!(f.can_detach(0));
    assert!(!win.tab_stop(EMPTY_ADDRESS));
    let token = f.pane_mut().begin_read();
    f.pane_mut().pending.as_mut().unwrap().checked = true;
    f.directory(
        &win,
        token,
        Move::Open,
        root.clone(),
        Err(io::ErrorKind::InvalidData.into()),
    );
    assert!(
        f.can_detach(0),
        "a rejected file is not a failed refresh of its parent"
    );
    assert!(!f.pane().unavailable);
    fs::create_dir(&root)?;
    let sample = root.join("sample");
    fs::write(&sample, "x")?;
    let mut listing = Listing::read(&root, || false)?;
    fs::remove_file(sample)?;
    fs::remove_dir(&root)?;
    listing.entries[0].hidden = true;
    reply(&mut f, Ok(listing));
    assert_eq!(win.value(EMPTY_TITLE), "All items are hidden");
    assert!(win.tab_stop(EMPTY_HIDDEN));
    f.event(&win, Event::Button(EMPTY_HIDDEN))?;
    assert_eq!(f.pane().view.len(), 1);
    assert!(win.placed(EMPTY_TITLE).is_none());
    assert_eq!(win.placed(LIST).unwrap()[3], 757);
    f.event(&win, Event::Button(EMPTY_HIDDEN))?;
    assert!(f.pane().hidden);
    Ok(())
}

#[test]
fn a_standard_folder_has_one_name_and_its_real_address() -> Result<()> {
    let (win, mut f) = fixture()?;
    f.places = vec![("Desktop", "Робочий стіл", "", r"C:\Users\Me\Desktop".into())];
    // The case of a typed address does not matter.
    let path = PathBuf::from(r"c:\users\me\desktop");
    f.pane_mut().location = new_win::files::Location::new(path);
    win.test_language(new_win::start::settings::Language::Ukrainian);
    f.relabel(&win);
    assert_eq!(
        f.pane().shown_name(&win, &f.places, &f.drives),
        "Робочий стіл"
    );
    assert_eq!(win.value(INFO), "Робочий стіл");
    assert_eq!(win.value(ADDRESS), r"c:\users\me\desktop");
    let other = Pane::new(r"C:\Users\Me\Desktop\Old".into(), "Папка");
    assert_eq!(other.shown_name(&win, &f.places, &f.drives), "Old");
    Ok(())
}

#[test]
fn files_of_windows_stay_out_of_sight_until_they_are_asked_for() -> Result<()> {
    use std::{fs, os::windows::fs::OpenOptionsExt};
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
    let (win, mut f) = fixture()?;
    let root = std::env::temp_dir().join(format!("new-win-protected-{}", std::process::id()));
    fs::create_dir(&root)?;
    let make = |name: &str, attributes: u32| {
        let mut new = fs::File::options();
        new.write(true).create_new(true).attributes(attributes);
        new.open(root.join(name)).map(drop)
    };
    let (hidden, system) = (FILE_ATTRIBUTE_HIDDEN.0, FILE_ATTRIBUTE_SYSTEM.0);
    make("desktop.ini", hidden | system)?;
    let show = |f: &mut Files| {
        let token = f.pane_mut().begin_read();
        let listing = Listing::read(&root, || false);
        f.directory(&win, token, Move::Open, root.clone(), listing);
    };
    show(&mut f);
    // Such a folder is empty, and there is nothing to show in it.
    assert_eq!(win.value(EMPTY_TITLE), "This folder is empty");
    assert!(win.placed(EMPTY_HIDDEN).is_none() && f.bare());
    assert_eq!(win.value(STATUS), "0 items");
    make("hidden.txt", hidden)?;
    show(&mut f);
    assert_eq!(win.value(EMPTY_TITLE), "All items are hidden");
    f.event(&win, Event::Button(EMPTY_HIDDEN))?;
    assert_eq!(f.pane().view.len(), 1);
    f.system_items(&win);
    assert_eq!(f.pane().view.len(), 2);
    // Without hidden items there are no files of Windows either.
    f.hidden_items(&win);
    assert_eq!(f.pane().view.len(), 0);
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn empty_query_actions_follow_the_active_pane_and_reject_a_new_draft() -> Result<()> {
    let (win, mut f) = fixture()?;
    let token = f.pane_mut().begin_read();
    f.directory(
        &win,
        token,
        Move::Open,
        "folder".into(),
        Ok(Listing {
            skipped: 2,
            ..Default::default()
        }),
    );
    f.change(&win, SPLIT);
    f.change(&win, SPLIT);
    f.change(&win, SPLIT);
    win.resize_hidden(766, 616)?;
    f.layout(&win);
    f.edit_field(&win, FIND);
    win.text(FIND, "  orbit  ");
    f.event(&win, Event::Change(FIND))?;
    f.event(&win, Event::Timer(FILTER_TIMER))?;
    let note = "No names with “orbit” in the folder “folder”";
    assert_eq!(win.value(EMPTY_NOTE), note);
    assert!(win.value(STATUS).contains("2 unavailable"));
    let [x, y, w, h] = win.placed(LIST).unwrap();
    for id in [EMPTY_SEARCH, EMPTY_CLEAR] {
        let [a, b, c, d] = win.placed(id).unwrap();
        assert!(x <= a && a + c <= x + w && b >= y + h && b + d <= y + 152);
    }
    win.text(FIND, "new");
    f.event(&win, Event::Change(FIND))?;
    f.event(&win, Event::Button(EMPTY_CLEAR))?;
    assert_eq!(win.value(FIND), "new");
    f.activate_pane(&win, 1);
    assert!(!win.tab_stop(EMPTY_CLEAR));
    assert!(win.tab_stop(EMPTY_RETRY));
    f.activate_pane(&win, 0);
    let note = "No names with “new” in the folder “folder”";
    assert_eq!(win.value(EMPTY_NOTE), note);
    f.event(&win, Event::Button(EMPTY_CLEAR))?;
    assert!(f.pane().filter.is_empty());
    assert!(win.tab_stop(EMPTY_RETRY));
    assert!(f.tab().panes.iter().all(|p| p.filter.is_empty()));
    Ok(())
}

#[test]
fn moving_a_four_pane_tab_preserves_edits_jobs_and_active_view() -> Result<()> {
    use std::rc::Rc;
    let (win, mut f) = fixture()?;
    f.tab_mut().split();
    f.tab_mut().split();
    f.tab_mut().active = 2;
    f.tab_mut().split();
    f.tab_mut().active = 3;
    f.tab_mut().zoomed = true;
    for i in 1..10 {
        f.tabs
            .push(Tab::new(Pane::new(format!("Tab-{i}").into(), "Folder")));
    }
    f.show_tab(&win);
    win.text(ADDRESS, "draft address");
    f.event(&win, Event::Change(ADDRESS))?;
    let original = f.pane().view.clone();
    let read = f.tab_mut().panes[1].begin_read();
    let other = f.tabs[1].pane_mut().begin_read();
    let scan = Token::default();
    f.scan = Some(scan.clone());
    f.tab_mut().panes[2].filter = "filter in third pane".into();
    f.move_tab(&win, 0, 9);
    assert_eq!(f.active, 9);
    assert!(f.tab_offset > 0 && f.active < f.tab_offset + TAB_SLOTS);
    assert_eq!(f.tab().visual_order(), [0, 2, 1, 3]);
    assert!(f.tab().zoomed && f.tab().active == 3);
    assert!(Rc::ptr_eq(&original, &f.pane().view));
    assert_eq!(f.pane().address(), "draft address");
    assert_eq!(win.value(ADDRESS), "draft address");
    assert_eq!(f.tab().panes[2].filter, "filter in third pane");
    assert!(!cancelled(&scan) && !cancelled(&read) && !cancelled(&other));
    f.directory(
        &win,
        other,
        Move::Open,
        "other".into(),
        Ok(Listing::default()),
    );
    assert_eq!(f.tabs[0].pane().location.path, Path::new("other"));
    f.directory(&win, read, Move::Open, "new".into(), Ok(Listing::default()));
    assert_eq!(f.tab().panes[1].location.path, Path::new("new"));
    assert_eq!(win.value(ADDRESS), "draft address");
    f.shift_tab(&win, 9, true);
    assert_eq!(f.active, 9);
    f.move_tab(&win, 0, 9);
    assert_eq!(f.active, 8);
    assert!(Rc::ptr_eq(&original, &f.pane().view));
    assert_eq!(f.tabs[9].pane().location.path, Path::new("other"));
    f.shift_tab(&win, 8, false);
    assert_eq!(f.active, 7);
    f.move_tab(&win, 7, 0);
    assert_eq!(f.tab_offset, 0);
    assert_eq!(f.active, 0);
    f.shift_tab(&win, 0, false);
    assert_eq!(f.active, 0);
    assert!(Rc::ptr_eq(&original, &f.pane().view));
    Ok(())
}

#[test]
fn ime_draft_survives_filter_timer_and_late_directory_results() -> Result<()> {
    use crate::workspace::controls::{composing, send};
    use windows::Win32::UI::WindowsAndMessaging::{WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION};

    let (win, mut f) = fixture()?;
    let token = f.pane_mut().begin_read();
    win.text(FIND, "a");
    f.event(&win, Event::Change(FIND))?;
    assert!(f.filter_pending);
    send(win.child(FIND), WM_IME_STARTCOMPOSITION, 0, 0);
    win.text(FIND, "aに");
    f.event(&win, Event::Timer(FILTER_TIMER))?;
    assert!(f.pane().filter.is_empty());
    f.directory(&win, token, Move::Open, "B".into(), Ok(Listing::default()));
    assert_eq!(win.value(FIND), "aに");
    assert!(composing(FIND));
    win.text(FIND, "a日本");
    send(win.child(FIND), WM_IME_ENDCOMPOSITION, 0, 0);
    f.event(&win, Event::Change(FIND))?;
    f.event(&win, Event::Timer(FILTER_TIMER))?;
    assert_eq!(f.pane().filter, "a日本");
    assert!(!f.filter_pending && !composing(FIND));

    let token = f.pane_mut().begin_read();
    send(win.child(ADDRESS), WM_IME_STARTCOMPOSITION, 0, 0);
    win.text(ADDRESS, "C:/に");
    f.directory(&win, token, Move::Open, "C".into(), Ok(Listing::default()));
    assert_eq!(win.value(ADDRESS), "C:/に");
    assert_eq!(f.pane().location.path, Path::new("C"));
    win.text(ADDRESS, "C:/日本");
    send(win.child(ADDRESS), WM_IME_ENDCOMPOSITION, 0, 0);
    f.event(&win, Event::Change(ADDRESS))?;
    assert_eq!(f.pane().address(), "C:/日本");
    assert_eq!(f.pane().location.path, Path::new("C"));
    Ok(())
}

#[test]
fn long_addresses_retain_the_full_edit_selection_across_layouts_and_panes() -> Result<()> {
    use crate::workspace::controls::send;
    use windows::Win32::UI::Controls::EM_GETSEL;

    let (win, mut f) = fixture()?;
    let path = format!(r"C:\{}остання 🧭", r"Зразок & дані\".repeat(30));
    f.pane_mut().location.path = path.clone().into();
    f.sync(&win);
    f.change(&win, SPLIT);
    let original = f.tab().active;
    for width in [640, 746, 810, 990, 1280, 1584] {
        win.resize_hidden(width, 680)?;
        f.layout(&win);
        let [x, _, w, _] = win.placed(PANE).unwrap();
        let [edit, _, size, _] = win.placed(ADDRESS).unwrap();
        assert!(win.placed(FIND).is_none() && win.placed(PATH_MENU).is_none());
        let find = win.placed(PANE_FIND + original as u16).unwrap()[0];
        assert!(edit + size <= x && size >= 70 && x + w < find);
        assert_eq!(win.value(ADDRESS), path);
        win.select_all(ADDRESS);
        let selection = send(win.child(ADDRESS), EM_GETSEL, 0, 0) as usize;
        assert_eq!(selection, path.encode_utf16().count() << 16);
    }
    win.text(ADDRESS, "invalid draft");
    f.event(&win, Event::Change(ADDRESS))?;
    f.event(&win, Event::Button(PATH_MENU))?; // simulated popup cancellation
    assert_eq!(win.value(ADDRESS), "invalid draft");
    f.activate_pane(&win, 1 - original);
    assert_eq!(win.value(ADDRESS), path);
    f.activate_pane(&win, original);
    assert_eq!(win.value(ADDRESS), "invalid draft");
    Ok(())
}

#[test]
fn split_filter_switches_only_its_header_and_esc_preserves_the_address_draft() -> Result<()> {
    let (win, mut f) = fixture()?;
    for width in [640, 810, 1280, 1584] {
        win.resize_hidden(width, 680)?;
        f.layout(&win);
        let [x, _, w, _] = win.placed(ADDRESS).unwrap();
        let [filter, _, size, _] = win.placed(FIND).unwrap();
        assert!(w >= 140 && x + w < filter && size >= 160);
    }
    f.change(&win, SPLIT);
    let caption = win.placed(LABEL + 1).unwrap();
    win.text(ADDRESS, "draft");
    f.event(&win, Event::Change(ADDRESS))?;
    f.event(&win, Event::Button(PANE_FIND))?;
    assert!(win.placed(ADDRESS).is_none() && win.placed(PANE).is_none());
    assert_eq!(win.placed(LABEL + 1), Some(caption));
    for width in [640, 766, 810, 990, 1584] {
        win.resize_hidden(width, 680)?;
        f.layout(&win);
        let [x, _, w, _] = win.placed(FIND).unwrap();
        assert!(w >= 200 && x + w < win.placed(PANE_FIND).unwrap()[0]);
    }
    win.text(FIND, "report");
    f.event(&win, Event::Change(FIND))?;
    assert!(f.filter_pending);
    f.edit_field(&win, ADDRESS);
    f.event(&win, Event::Timer(FILTER_TIMER))?;
    assert_eq!(f.pane().filter, "report");
    assert_eq!(win.value(ADDRESS), "draft");
    assert!(win.placed(FIND).is_none());
    assert_eq!(win.value(PANE_FIND), "Edit active filter · Ctrl+F");
    f.edit_field(&win, FIND);
    assert_eq!(win.value(FIND), "report");
    f.activate_pane(&win, 1);
    assert!(win.placed(FIND).is_none());
    assert_eq!(win.value(ADDRESS), "A");
    f.activate_pane(&win, 0);
    assert!(win.placed(FIND).is_some());
    assert_eq!(win.value(FIND), "report");
    assert!(f.key(&win, VK_ESCAPE, LIST));
    assert!(f.pane().filter.is_empty());
    assert!(win.placed(ADDRESS).is_some());
    assert_eq!(win.value(ADDRESS), "draft");
    assert!(f.key(&win, VK_ESCAPE, LIST));
    assert_eq!(win.value(ADDRESS), "A");
    Ok(())
}

#[test]
fn navigation_restores_the_filter_header_and_ignores_late_timers_after_clear() -> Result<()> {
    let (win, mut f) = fixture()?;
    f.change(&win, SPLIT);
    f.edit_field(&win, FIND);
    win.text(FIND, "зразок");
    f.event(&win, Event::Change(FIND))?;
    assert!(f.key(&win, VK_RETURN, FIND));
    let token = f.pane_mut().begin_read();
    f.directory(&win, token, Move::Open, "B".into(), Ok(Listing::default()));
    assert!(win.placed(ADDRESS).is_some());
    let token = f.pane_mut().begin_read();
    f.directory(&win, token, Move::Back, "A".into(), Ok(Listing::default()));
    assert!(win.placed(FIND).is_some());
    assert_eq!(win.value(FIND), "зразок");
    win.text(FIND, "new");
    f.event(&win, Event::Change(FIND))?;
    f.event(&win, Event::Button(PANE_FIND))?;
    f.event(&win, Event::Timer(FILTER_TIMER))?;
    assert_eq!(win.value(ADDRESS), "A");
    assert!(win.placed(ADDRESS).is_some() && win.placed(FIND).is_none());
    assert!(win.value(FIND).is_empty() && f.pane().filter.is_empty());
    Ok(())
}

#[test]
fn rejected_navigation_cancels_old_read_and_keeps_split_status_visible() -> Result<()> {
    let (win, mut f) = fixture()?;
    f.change(&win, SPLIT);
    let prior = f.pane_mut().begin_read();
    f.read(&win, "relative".into(), Move::Open);
    f.directory(
        &win,
        prior,
        Move::Open,
        "stale".into(),
        Ok(Listing::default()),
    );
    assert_eq!(f.pane().location.path, Path::new("A"));
    assert!(f.pane().pending.is_none());
    assert!(win.value(STATUS).contains("no such folder or program"));
    assert!(win.placed(STATUS).is_some());
    f.action(&win, DETAILS);
    assert!(win.placed(STATUS).is_some());
    Ok(())
}

#[test]
fn failed_navigation_preserves_address_until_escape_in_its_own_pane() -> Result<()> {
    let (win, mut f) = fixture()?;
    f.change(&win, SPLIT);
    f.activate_pane(&win, 1);
    let draft = r"C:\Неіснуюча папка";
    win.text(ADDRESS, draft);
    f.event(&win, Event::Change(ADDRESS))?;
    let token = f.pane_mut().begin_read();
    f.directory(
        &win,
        token,
        Move::Open,
        draft.into(),
        Err(io::ErrorKind::NotFound.into()),
    );
    assert_eq!(win.value(ADDRESS), draft);
    assert_eq!(f.pane().location.path, Path::new("A"));
    assert!(f.pane().location.back().is_none());
    f.activate_pane(&win, 0);
    assert_eq!(win.value(ADDRESS), "A");
    f.activate_pane(&win, 1);
    assert_eq!(win.value(ADDRESS), draft);
    assert!(f.key(&win, VK_ESCAPE, f.list()));
    assert_eq!(win.value(ADDRESS), "A");
    assert!(f.pane().message.is_empty());
    Ok(())
}

#[test]
fn completed_navigation_keeps_new_input_even_after_the_filter_timer() -> Result<()> {
    let (win, mut f) = fixture()?;
    let token = f.pane_mut().begin_read();
    win.text(FIND, "звіт");
    f.event(&win, Event::Change(FIND))?;
    f.event(&win, Event::Timer(FILTER_TIMER))?;
    win.text(ADDRESS, "C");
    f.event(&win, Event::Change(ADDRESS))?;
    f.directory(&win, token, Move::Open, "B".into(), Ok(Listing::default()));
    assert_eq!(f.pane().location.path, Path::new("B"));
    assert_eq!(win.value(FIND), "звіт");
    assert_eq!(win.value(ADDRESS), "C");
    Ok(())
}

#[test]
fn background_navigation_cannot_take_edits_from_the_active_pane() -> Result<()> {
    let (win, mut f) = fixture()?;
    f.change(&win, SPLIT);
    f.activate_pane(&win, 1);
    win.text(ADDRESS, "B");
    f.event(&win, Event::Change(ADDRESS))?;
    win.text(FIND, "old filter");
    f.event(&win, Event::Change(FIND))?;
    f.finish_filter(&win);
    let token = f.pane_mut().begin_read();
    f.activate_pane(&win, 0);
    win.text(ADDRESS, "other draft");
    f.event(&win, Event::Change(ADDRESS))?;
    win.text(FIND, "other filter");
    f.event(&win, Event::Change(FIND))?;
    f.directory(&win, token, Move::Open, "B".into(), Ok(Listing::default()));
    assert_eq!(win.value(ADDRESS), "other draft");
    assert_eq!(win.value(FIND), "other filter");
    f.activate_pane(&win, 1);
    assert_eq!(win.value(ADDRESS), "B");
    assert_eq!(win.value(FIND), "");
    assert!(f.pane().draft.is_none());
    f.activate_pane(&win, 0);
    assert_eq!(win.value(ADDRESS), "other draft");
    assert_eq!(win.value(FIND), "other filter");
    Ok(())
}

#[test]
fn refresh_keeps_address_and_only_escape_in_the_address_discards_it() -> Result<()> {
    let (win, mut f) = fixture()?;
    win.text(ADDRESS, "draft");
    f.event(&win, Event::Change(ADDRESS))?;
    let token = f.pane_mut().begin_read();
    f.directory(
        &win,
        token,
        Move::Refresh,
        "A".into(),
        Ok(Listing::default()),
    );
    assert_eq!(win.value(ADDRESS), "draft");
    win.text(FIND, "filter");
    f.event(&win, Event::Change(FIND))?;
    assert!(f.key(&win, VK_ESCAPE, ADDRESS));
    assert_eq!(win.value(ADDRESS), "A");
    assert_eq!(win.value(FIND), "filter");
    assert_eq!(f.pane().filter, "filter");
    Ok(())
}

#[test]
fn alt_enter_shows_listing_properties_without_opening_a_file_or_changing_folders() -> Result<()> {
    use new_win::start::settings::Language;
    use std::fs;

    let root = std::env::temp_dir().join(format!("new_win-properties-{}", std::process::id()));
    fs::create_dir(&root)?;
    let child = root.join("папка");
    let file = root.join("data & files.txt");
    fs::create_dir(&child)?;
    fs::write(&file, "never read this")?;
    let (win, mut f) = fixture()?;
    let token = f.pane_mut().begin_read();
    f.directory(
        &win,
        token,
        Move::Open,
        root.clone(),
        Listing::read(&root, || false),
    );
    fs::remove_file(file)?;
    f.change(&win, SPLIT);
    for id in [LIST, LIST + 1, ADDRESS, FIND, PREVIEW_BUTTON] {
        assert!(f.enter(&win, id, true));
        assert!(f.preview.is_none() && !f.launching && f.pane().pending.is_none());
    }
    win.rows(LIST, f.pane().view.clone(), Some(0), true);
    f.select(&win, LIST);
    assert!(f.enter(&win, LIST, true));
    assert_eq!(f.pane().location.path, root);
    assert!(f.pane().pending.is_none() && !f.launching);
    assert!(win.value(PROPERTIES).contains("папка"));
    assert!(win.placed(PROPERTIES).is_some() && win.placed(PREVIEW).is_none());
    // The card measures the folder and asks for nothing else.
    assert!(matches!(f.next_reply(), Reply::Size(..)));
    assert!(f.key(&win, VK_ESCAPE, PROPERTIES));
    assert_eq!(win.selection(LIST), Some(0));

    win.rows(LIST, f.pane().view.clone(), Some(1), true);
    assert!(f.enter(&win, LIST, true)); // model and control disagree
    assert!(f.preview.is_none());
    f.select(&win, LIST);
    f.pane_mut().begin_read();
    assert!(f.enter(&win, LIST, true));
    assert!(f.preview.is_none());
    f.pane_mut().cancel_read();
    assert!(f.enter(&win, LIST, true));
    let summary = win.value(PROPERTIES);
    assert!(summary.contains("data & files.txt") && summary.contains("15 bytes"));
    assert!(!summary.contains("never read this"));
    assert!(summary.starts_with("Properties"));
    assert!(f.jobs.inbox.try_recv().is_err() && !f.launching);
    win.test_language(Language::Ukrainian);
    f.relabel(&win);
    assert!(win.value(PROPERTIES).contains("Властивості"));
    f.action(&win, PREVIEW_BUTTON);
    assert!(win.value(PROPERTIES).is_empty() && win.placed(PROPERTIES).is_none());
    assert_eq!(win.selection(LIST), Some(1));
    fs::remove_dir(child)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
fn preview_arrows_follow_the_filtered_order_and_coalesce_fast_requests() -> Result<()> {
    use std::fs;
    fn receive(f: &mut Files, win: &Window) {
        let reply = f.next_reply();
        let Reply::Preview(token, result) = reply else {
            panic!("expected text")
        };
        f.show_text(win, token, result);
    }

    let root = std::env::temp_dir().join(format!("new_win-arrows-{}", std::process::id()));
    fs::create_dir(&root)?;
    fs::create_dir(root.join("show-folder"))?;
    let files = [
        "show-a.txt",
        "show-b.txt",
        "show-bb.txt",
        "show-c.txt",
        "elsewhere.txt",
    ];
    for name in files {
        fs::write(root.join(name), name)?;
    }
    let (win, mut f) = fixture()?;
    f.read(&win, root.clone(), Move::Open);
    complete(&mut f, &win);
    f.change(&win, SPLIT);
    f.activate_pane(&win, 1);
    let id = f.list();
    win.text(FIND, "show-");
    f.filter_pending = true;
    f.apply_sort(
        &win,
        Sort {
            column: Column::Name,
            descending: true,
        },
    );
    win.rows(id, f.pane().view.clone(), Some(1), true);
    assert!(f.key(&win, VK_SPACE, id));
    assert!(f.preview.is_none()); // Selection notification has not arrived.
    f.select(&win, id);
    assert!(f.key(&win, VK_SPACE, id));
    assert!(win.value(PICTURE).starts_with("show-c.txt"));
    let enabled = |id| unsafe { IsWindowEnabled(win.child(id)).as_bool() };
    assert!(!enabled(PREVIEW_PREV) && enabled(PREVIEW_NEXT)); // Folder precedes the file.
    let first = f.preview_job.clone().unwrap();
    assert!(f.key(&win, VK_LEFT, PICTURE));
    assert!(!cancelled(&first));
    for _ in 0..5 {
        assert!(f.key(&win, VK_RIGHT, PICTURE));
    }
    assert!(cancelled(&first));
    assert!(Arc::ptr_eq(&first, f.preview_job.as_ref().unwrap()));
    assert!(win.value(PICTURE).starts_with("show-a.txt"));
    assert!(enabled(PREVIEW_PREV) && !enabled(PREVIEW_NEXT));
    receive(&mut f, &win);
    assert!(!win.value(PREVIEW).contains("show-c.txt"));
    receive(&mut f, &win);
    assert_eq!(win.value(PREVIEW), "show-a.txt");
    // The name of the program can still be on its way.
    let next = f.jobs.inbox.try_recv();
    assert!(f.preview_job.is_none() && !matches!(next, Ok(Reply::Preview(..))));
    fs::remove_file(root.join("show-b.txt"))?;
    f.event(&win, Event::Button(PREVIEW_PREV))?;
    receive(&mut f, &win);
    assert!(win.value(PICTURE).contains("unavailable"));
    assert!(win.value(PICTURE).starts_with("show-b.txt"));
    assert!(!f.key(&win, VK_SPACE, PREVIEW_NEXT));
    assert!(!f.key(&win, VK_SPACE, PREVIEW_PREV));
    assert!(!f.key(&win, VK_SPACE, ADDRESS));
    assert!(!f.key(&win, VK_SPACE, FIND));
    f.event(&win, Event::Button(PREVIEW_NEXT))?;
    let last = f.preview_job.clone().unwrap();
    assert!(f.key(&win, VK_ESCAPE, PREVIEW));
    assert!(cancelled(&last));
    receive(&mut f, &win);
    assert!(f.preview.is_none() && f.preview_job.is_none());
    assert!(win.value(PREVIEW).is_empty() && win.placed(PICTURE).is_none());
    assert_eq!(win.selection(id), Some(4));
    assert_eq!(f.pane().filter, "show-");
    assert_eq!(f.pane().path(), Some(root.join("show-a.txt")));
    assert_eq!(f.tab().panes[0].selected(), None);
    assert!(!f.launching);
    for name in files {
        if name != "show-b.txt" {
            fs::remove_file(root.join(name))?;
        }
    }
    fs::remove_dir(root.join("show-folder"))?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
fn replies_from_text_preview_cannot_replace_properties_or_a_newer_preview() -> Result<()> {
    let (win, mut f) = fixture()?;
    let old = Token::default();
    let next = Token::default();
    f.preview = Some(f.loading(&win, old.clone()));
    f.preview_job = Some(old.clone());
    f.end_preview(&win);
    assert!(cancelled(&old));
    f.preview = Some(Preview::Properties);
    win.text(PROPERTIES, "metadata");
    f.jobs
        .out
        .send(Reply::Preview(old, Err(io::ErrorKind::NotFound.into())))
        .unwrap();
    f.ready(&win);
    assert_eq!(win.value(PROPERTIES), "metadata");
    assert!(win.value(PREVIEW).is_empty());
    f.end_preview(&win);
    f.preview = Some(f.loading(&win, next.clone()));
    f.preview_job = Some(next.clone());
    for (token, shown) in [(Token::default(), false), (next.clone(), true)] {
        let missing = Err(io::ErrorKind::NotFound.into());
        f.jobs.out.send(Reply::Preview(token, missing)).unwrap();
        f.ready(&win);
        assert_eq!(win.value(PICTURE).contains("unavailable"), shown);
    }
    let last = Token::default();
    f.preview = Some(f.loading(&win, last.clone()));
    drop(f);
    assert!(cancelled(&last));
    Ok(())
}

#[test]
fn refresh_cannot_discard_a_pending_filter_or_reopen_a_closed_preview() -> Result<()> {
    let (win, mut f) = fixture()?;
    let token = f.pane_mut().begin_read();
    win.text(FIND, "typed during refresh");
    f.filter_pending = true;
    f.directory(
        &win,
        token,
        Move::Refresh,
        "A".into(),
        Ok(Listing::default()),
    );
    f.finish_filter(&win);
    assert_eq!(f.pane().filter, "typed during refresh");
    let preview = Token::default();
    f.preview = Some(f.loading(&win, preview.clone()));
    f.hidden_items(&win);
    assert!(cancelled(&preview) && f.preview.is_none());
    Ok(())
}

#[test]
fn stale_timer_cannot_restart_a_stopped_scan_even_with_details_hidden() -> Result<()> {
    use std::{fs, time::Duration};
    let root = std::env::temp_dir().join(format!("new_win-stop-{}", std::process::id()));
    fs::create_dir(&root)?;
    let folder = root.join("folder");
    fs::create_dir(&folder)?;
    let (win, mut f) = fixture()?;
    let token = f.pane_mut().begin_read();
    f.directory(
        &win,
        token,
        Move::Open,
        root.clone(),
        Listing::read(&root, || false),
    );
    f.action(&win, DETAILS);
    assert!(!f.metadata_visible(&win));
    f.event(&win, Event::Timer(SIZE_TIMER))?;
    assert!(f.scan.is_none());
    win.rows(LIST, f.pane().view.clone(), Some(0), true);
    f.select(&win, LIST);
    assert!(f.size_requested());
    f.size_due = Some(Instant::now() + Duration::from_secs(5));
    f.event(&win, Event::Timer(SIZE_TIMER))?;
    assert!(f.scan.is_none());
    f.action(&win, STOP_MEASURE);
    assert_eq!(f.pane().view.value(0, 2), "■");
    assert!(!f.size_requested());
    f.event(&win, Event::Timer(SIZE_TIMER))?;
    assert!(f.scan.is_none());
    f.action(&win, MEASURE);
    let first = f.scan.clone().unwrap();
    f.action(&win, STOP_MEASURE);
    assert!(cancelled(&first));
    f.event(&win, Event::Timer(SIZE_TIMER))?;
    assert!(!f.pending_size);
    let Reply::Size(token, result) = f.jobs.inbox.recv_timeout(Duration::from_secs(4)).unwrap()
    else {
        panic!()
    };
    f.show_size(&win, token, result);
    assert_eq!(f.pane().view.value(0, 2), "■");
    assert!(f.scan.is_none());
    f.action(&win, MEASURE);
    let Reply::Size(token, result) = f.jobs.inbox.recv_timeout(Duration::from_secs(4)).unwrap()
    else {
        panic!()
    };
    f.show_size(&win, token, result);
    assert_eq!(f.pane().view.value(0, 2), "0 B");
    f.action(&win, STOP_MEASURE);
    assert!(!f.size_requested());
    f.change(&win, SPLIT);
    f.action(&win, MEASURE);
    use new_win::start::settings::Language;
    for language in [Language::English, Language::Ukrainian] {
        win.test_language(language);
        f.event(&win, Event::Preferences)?;
        for width in [640, 700, 746, 810, 990, 1046, 1280, 1584] {
            win.resize_hidden(width, 680)?;
            f.layout(&win);
            let [x, _, w, _] = win.placed(MORE).unwrap();
            let [sort, _, long, _] = win.placed(SORT).unwrap();
            assert!(x + w < sort);
            // The marks in one group stand equally far from each other.
            let next = [operations::CUT, operations::COPY].map(|id| win.placed(id).unwrap()[0]);
            assert_eq!(next[1] - next[0], 34);
            // From the words of Sort to the views, and from the views across
            // the line to the words of Details, is as much space.
            if win.placed(GALLERY).is_some() && long > 30 {
                let views = win.placed(VIEW_LIST).unwrap()[0] - 3;
                let [last, _, wide, _] = win.placed(SPLIT).unwrap();
                let details = win.placed(DETAILS).unwrap()[0];
                assert_eq!(views - (sort + long - 16), 24, "{width}");
                assert_eq!(details + 16 - (last + wide + 3), 49, "{width}");
            }
        }
    }
    let last = f.scan.clone().unwrap();
    let _completed = f.jobs.inbox.recv_timeout(Duration::from_secs(4)).unwrap();
    drop(f);
    assert!(cancelled(&last));
    fs::remove_dir(folder)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
fn folder_results_follow_the_row_and_do_not_survive_a_new_listing() -> Result<()> {
    use std::fs;
    fn receive(f: &mut Files, win: &Window) {
        let reply = f.next_reply();
        let Reply::Size(token, size) = reply else {
            panic!("expected measurement")
        };
        f.show_size(win, token, size);
    }
    fn choose(f: &mut Files, win: &Window, row: usize) {
        let list = f.list();
        win.rows(list, f.pane().view.clone(), Some(row), true);
        f.select(win, list);
        f.start_size(win);
    }
    let root = std::env::temp_dir().join(format!("new_win-measure-{}", std::process::id()));
    fs::create_dir(&root)?;
    for name in ["alpha", "beta", "gamma"] {
        fs::create_dir(root.join(name))?;
    }
    let item = root.join("gamma").join("sample");
    fs::write(&item, b"12345")?;
    let (win, mut f) = fixture()?;
    let token = f.pane_mut().begin_read();
    f.directory(
        &win,
        token,
        Move::Open,
        root.clone(),
        Listing::read(&root, || false),
    );
    f.start_size(&win);
    assert!(f.scan.is_none());
    choose(&mut f, &win, 2);
    assert_eq!(f.pane().view.value(2, 2), "…");
    f.sort_column(&win, Column::Size, false);
    receive(&mut f, &win);
    assert_eq!(f.pane().path(), Some(root.join("gamma")));
    assert_eq!(win.selection(LIST), Some(0));
    assert_eq!(f.pane().view.value(0, 2), "5 B");
    assert_eq!(win.value(INFO + 2), "5 B");
    for title in ["All files", "Measured"] {
        assert!((DETAIL_KEY..PICTURE).any(|id| win.value(id) == title));
    }
    f.change(&win, SPLIT);
    f.activate_pane(&win, 1);
    choose(&mut f, &win, 1);
    let first = f.scan.clone().unwrap();
    choose(&mut f, &win, 2);
    assert!(cancelled(&first));
    assert!(f.pending_size);
    receive(&mut f, &win);
    assert_eq!(f.pane().view.value(1, 2), "—");
    assert_eq!(f.pane().view.value(2, 2), "…");
    f.show_size(&win, first, Ok(local::Size::default()));
    assert!(f.pane().measuring());
    receive(&mut f, &win);
    assert_eq!(f.pane().path(), Some(root.join("beta")));
    assert_eq!(win.selection(LIST + 1), Some(1));
    assert_eq!(f.pane().view.value(1, 2), "0 B");
    // The other pane has the same folder, so it knows the size too and keeps its order.
    let other = &f.tab().panes[0].view;
    assert_eq!(
        [0, 1, 2].map(|row| other.value(row, 0)),
        ["gamma", "beta", "alpha"]
    );
    assert_eq!(
        [0, 1, 2].map(|row| other.value(row, 2)),
        ["5 B", "0 B", "—"]
    );
    f.event(&win, Event::Column(LIST + 1, 2))?;
    assert_eq!(f.pane().view.value(0, 2), "0 B");
    win.text(FIND, "beta");
    f.event(&win, Event::Change(FIND))?;
    f.finish_filter(&win);
    assert_eq!(f.pane().view.value(0, 2), "0 B");
    let token = f.pane_mut().begin_read();
    f.directory(
        &win,
        token,
        Move::Refresh,
        root.clone(),
        Listing::read(&root, || false),
    );
    assert_eq!(f.pane().view.value(0, 2), "—");
    assert!(!f.pane().measuring());
    assert!(f.scan.is_none());
    fs::remove_file(item)?;
    for name in ["alpha", "beta", "gamma"] {
        fs::remove_dir(root.join(name))?;
    }
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
fn sort_preserves_selection_across_panes_and_hidden_columns() -> Result<()> {
    use std::fs;
    let root = std::env::temp_dir().join(format!("new_win-sort-{}", std::process::id()));
    fs::create_dir(&root)?;
    for (name, data) in [("a.zip", "A"), ("b.txt", "BBB"), ("c.dat", "CC")] {
        fs::write(root.join(name), data)?;
    }
    let (win, mut f) = fixture()?;
    let token = f.pane_mut().begin_read();
    f.directory(
        &win,
        token,
        Move::Open,
        root.clone(),
        Listing::read(&root, || false),
    );
    win.rows(LIST, f.pane().view.clone(), Some(1), true);
    f.select(&win, LIST);
    f.change(&win, SPLIT);
    f.event(&win, Event::Column(LIST + 1, 2))?;
    assert_eq!(win.selection(LIST + 1), Some(0));
    assert_eq!(f.pane().path(), Some(root.join("b.txt")));
    assert!(f.pane().sort.descending);
    f.sort_column(&win, Column::Size, false);
    assert!(f.pane().sort.descending);
    f.event(&win, Event::Column(LIST + 1, 2))?;
    assert!(!f.pane().sort.descending);
    assert_eq!(win.selection(LIST + 1), Some(2));
    f.sort_column(&win, Column::Kind, false);
    assert_eq!(win.selection(LIST + 1), Some(1));
    win.resize_hidden(970, 690)?;
    f.layout(&win);
    assert_eq!(f.pane().sort.column, Column::Kind);
    assert_eq!(f.pane().view.value(0, 0), "c.dat");
    assert_eq!(f.pane().path(), Some(root.join("b.txt")));
    f.apply_sort(
        &win,
        Sort {
            column: Column::Kind,
            descending: true,
        },
    );
    assert_eq!(f.pane().view.value(0, 0), "a.zip");
    f.event(&win, Event::Column(LIST + 1, 9))?;
    assert_eq!(f.pane().sort.column, Column::Kind);
    f.activate_pane(&win, 0);
    assert_eq!(f.pane().sort, Sort::default());
    assert_eq!(win.selection(LIST), Some(1));
    assert_eq!(f.pane().path(), Some(root.join("b.txt")));
    for name in ["a.zip", "b.txt", "c.dat"] {
        fs::remove_file(root.join(name))?;
    }
    fs::remove_dir(root)?;
    Ok(())
}

fn complete(f: &mut Files, win: &Window) {
    let reply = f.next_reply();
    let Reply::Directory(token, movement, path, result) = reply else {
        panic!("expected a directory reply");
    };
    f.directory(win, token, movement, path, result);
}

#[test]
fn typed_request_rejects_a_replacement_before_or_during_the_initial_read() -> Result<()> {
    use new_win::start::paths::Query;
    use std::fs;
    let root = std::env::temp_dir().join(format!("new-win-checked-{}", std::process::id()));
    fs::create_dir(&root)?;
    let file = root.join("Робота & Звіт.Txt");
    fs::write(&file, b"first")?;
    let resolve = |p: &Path| {
        Query::parse(p.to_str().unwrap())
            .unwrap()
            .unwrap()
            .resolve()
            .unwrap()
    };
    let original = resolve(&file);
    let incoming =
        reads::Expected::Item(Item::from_request(original.path(), &original.stamp()).unwrap());
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1100, 680)?;
    let mut f = Files::new(&mut win, root.clone(), vec![])?;
    f.layout(&win);
    let name = file.file_name().unwrap().to_owned();
    f.initial_read(&win, Some(name.clone()), Some(incoming.clone()));
    complete(&mut f, &win);
    assert_eq!(f.pane().path(), Some(file.clone()));
    let previous = root.join("old.txt");
    let result = checked_listing(&root, Some(&incoming), || {
        let list = Listing::read(&root, || false)?;
        fs::rename(&file, &previous)?;
        fs::write(&file, b"second")?;
        Ok(list)
    });
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
    let err = checked_listing(&root, Some(&incoming), || {
        panic!("stale item must not trigger enumeration")
    })
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    // A fresh window does not inherit the previous selection.
    drop(f);
    drop(win);
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1100, 680)?;
    let mut target = Files::new(&mut win, root.clone(), vec![])?;
    target.layout(&win);
    target.initial_read(&win, Some(name), Some(incoming));
    complete(&mut target, &win);
    assert!(target.pane().selected().is_none());
    assert_eq!(target.pane().view.len(), 0);
    assert!(win.value(EMPTY_NOTE).contains("changed"));
    assert!(!target.can_detach(0));
    let folder = resolve(&root);
    let incoming = Item::from_request(folder.path(), &folder.stamp()).unwrap();
    assert!(incoming.is_directory());
    let incoming = reads::Expected::Item(incoming);
    assert_eq!(
        checked_listing(&root, Some(&incoming), || Listing::read(&root, || false))?
            .entries
            .len(),
        2
    );
    fs::remove_file(previous)?;
    fs::remove_file(file)?;
    let old_dir = root.with_extension("old");
    fs::rename(&root, &old_dir)?;
    fs::create_dir(&root)?;
    assert!(checked_listing(&root, Some(&incoming), || panic!("replaced folder")).is_err());
    fs::remove_dir(root)?;
    fs::remove_dir(old_dir)?;
    Ok(())
}

#[test]
fn external_selection_reveals_an_exact_name_only_on_its_initial_read() -> Result<()> {
    use std::fs;
    let root = std::env::temp_dir().join(format!("new_win-reveal-{}", std::process::id()));
    fs::create_dir(&root)?;
    for i in 0..70 {
        fs::write(root.join(format!("{i:02}.txt")), [])?;
    }
    let name = "звіт & план.txt";
    fs::write(root.join(name), "do not open")?;
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1100, 680)?;
    let mut f = Files::new(&mut win, root.clone(), vec![])?;
    f.layout(&win);
    f.initial_read(&win, Some(name.into()), None);
    complete(&mut f, &win);
    assert_eq!(f.pane().location.path, root);
    assert_eq!(f.pane().path(), Some(root.join(name)));
    assert_eq!(win.selection(LIST), Some(70));
    assert!(win.row_visible(LIST, 70));
    assert!(f.preview.is_none() && !f.launching && f.preview_job.is_none());
    // A file that is on show anyway does not scroll the list.
    f.initial_read(&win, Some("03.txt".into()), None);
    complete(&mut f, &win);
    assert_eq!(win.selection(LIST), Some(3));
    assert_eq!(win.first_row(LIST), 0);

    fs::remove_file(root.join(name))?;
    f.initial_read(&win, Some(name.into()), None);
    complete(&mut f, &win);
    assert_eq!(win.selection(LIST), None);
    assert!(win.value(STATUS).contains("missing"));
    assert_eq!(f.pane().view.len(), 70);

    // A newer request cannot inherit the previous target, even in the
    // same directory with a different order of completion.
    f.initial_read(&win, Some("09.txt".into()), None);
    f.read(&win, root.clone(), Move::Refresh);
    complete(&mut f, &win);
    complete(&mut f, &win);
    assert!(f.pane().selected().is_none() && f.pane().message.is_empty());
    f.initial_read(&win, Some("31.txt".into()), None);
    win.text(FIND, "69.txt");
    f.filter_pending = true;
    complete(&mut f, &win);
    assert!(f.pane().selected().is_none());
    assert_eq!(f.pane().filter, "69.txt");
    assert_eq!(f.pane().view.len(), 1);
    f.clear_filter(&win);
    let token = f.pane_mut().begin_read();
    f.pane_mut().pending.as_mut().unwrap().reveal = Some("15.txt".into());
    let mut listing = Listing::read(&root, || false)?;
    listing
        .entries
        .iter_mut()
        .find(|e| e.name == "15.txt")
        .unwrap()
        .hidden = true;
    f.directory(&win, token, Move::Refresh, root.clone(), Ok(listing));
    assert!(f.pane().hidden);
    assert_eq!(f.pane().path(), Some(root.join("15.txt")));
    for i in 0..70 {
        fs::remove_file(root.join(format!("{i:02}.txt")))?;
    }
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
fn explicit_folder_destinations_are_independent_and_cannot_replace_the_source() -> Result<()> {
    use std::fs;
    let base = std::env::temp_dir().join(format!("new_win-target-{}", std::process::id()));
    let child = base.join("дані & архів");
    fs::create_dir(&base)?;
    fs::create_dir(&child)?;
    let (win, mut f) = fixture()?;
    f.read(&win, base.clone(), Move::Open);
    complete(&mut f, &win);
    f.action(&win, OPEN_TAB);
    assert_eq!(f.tabs.len(), 1);
    f.edit_field(&win, FIND);
    win.text(FIND, "АРХІВ");
    f.event(&win, Event::Change(FIND))?;
    f.finish_filter(&win);
    win.rows(LIST, f.pane().view.clone(), Some(0), true);
    f.select(&win, LIST);
    assert_eq!(f.selected_folder(&win).unwrap().path(), child);
    f.action(&win, OPEN_PANE);
    assert_eq!(f.tab().active, 1);
    assert!(f.pane().pending.is_some());
    assert!(f.pane().filter.is_empty());
    assert!(f.pane().location.back().is_none());
    assert_eq!(win.value(ADDRESS), child.to_string_lossy());
    assert_eq!(win.selection(LIST), Some(0));
    f.activate_pane(&win, 0);
    complete(&mut f, &win);
    assert_eq!(win.value(FIND), "АРХІВ");
    assert_eq!(f.pane().location.path, base);
    assert_eq!(f.tab().panes[1].location.path, child);
    f.action(&win, OPEN_TAB);
    assert_eq!(f.tabs.len(), 2);
    assert_eq!(f.active, 1);
    complete(&mut f, &win);
    assert_eq!(f.pane().location.path, child);
    assert!(f.pane().location.back().is_none());
    f.change(&win, CLOSE_TAB);
    assert_eq!(win.selection(LIST), Some(0));
    assert_eq!(win.value(FIND), "АРХІВ");
    fs::remove_dir(&child)?;
    f.action(&win, OPEN_PANE);
    complete(&mut f, &win);
    assert_eq!(f.tab().panes.len(), 3);
    assert_eq!(f.tab().active, 1);
    assert_eq!(f.pane().location.path, child);
    assert_eq!(win.value(EMPTY_NOTE), "Windows cannot find it");
    f.activate_pane(&win, 0);
    f.action(&win, OPEN_PANE); // no free slot in this column
    assert_eq!(f.tab().panes.len(), 3);
    assert_eq!(f.tab().active, 0);
    assert_eq!(f.pane().path(), Some(child));
    assert!(f.jobs.inbox.try_recv().is_err());
    fs::remove_dir(base)?;
    Ok(())
}

#[test]
fn history_restores_live_rows_by_name_and_does_not_retarget_a_missing_file() -> Result<()> {
    use std::fs;

    let root = std::env::temp_dir().join(format!("new_win-visits-{}", std::process::id()));
    fs::create_dir(&root)?;
    let child = root.join("other");
    fs::create_dir(&child)?;
    let item = |n: u32| root.join(format!("звіт-{n:03}.txt"));
    for n in 1..=90 {
        fs::write(item(n), b"fixture")?;
    }
    let (win, mut f) = fixture()?;
    f.read(&win, root.clone(), Move::Open);
    complete(&mut f, &win);
    win.text(FIND, "звіт");
    f.event(&win, Event::Change(FIND))?;
    f.finish_filter(&win);
    assert_eq!(f.pane().view.len(), 90);
    win.rows(LIST, f.pane().view.clone(), Some(42), true);
    f.select(&win, LIST);
    win.restore_first_row(LIST, 35);
    assert_eq!(win.first_row(LIST), 35);
    assert_eq!(f.pane().path(), Some(item(43)));

    f.read(&win, child.clone(), Move::Open);
    complete(&mut f, &win);
    assert_eq!(win.value(FIND), "");
    assert_eq!(win.selection(LIST), None);
    fs::write(item(0), b"earlier")?;
    f.action(&win, BACK);
    complete(&mut f, &win);
    assert_eq!(win.value(FIND), "звіт");
    assert_eq!(win.first_row(LIST), 36);
    assert_eq!(win.selection(LIST), Some(43));
    assert_eq!(f.pane().path(), Some(item(43)));

    f.change(&win, SPLIT);
    assert_eq!(win.first_row(LIST + 1), 36);
    f.activate_pane(&win, 1);
    win.restore_first_row(LIST + 1, 11);
    for visible in [false, true] {
        f.action(&win, ZOOM);
        assert_eq!(win.placed(LIST).is_some(), visible);
        assert_eq!(win.first_row(LIST + 1), 11);
        assert_eq!(win.selection(LIST + 1), Some(43));
        assert_eq!(win.value(FIND), "звіт");
    }
    assert_eq!(win.first_row(LIST), 36);
    f.action(&win, NEXT);
    complete(&mut f, &win);
    assert_eq!(f.pane().location.path, child);
    assert_eq!(win.first_row(LIST), 36);
    fs::remove_file(item(43))?;
    f.action(&win, BACK);
    complete(&mut f, &win);
    assert_eq!(win.first_row(LIST + 1), 11);
    assert_eq!(win.selection(LIST + 1), None);
    assert!(f.pane().path().is_none());
    f.change(&win, MERGE);
    assert_eq!(win.first_row(LIST), 36);
    assert_eq!(win.selection(LIST), Some(43));
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    assert_eq!(win.selection(LIST), None);
    assert_eq!(win.first_row(LIST), 36);

    fs::remove_dir(&child)?;
    f.action(&win, NEXT);
    complete(&mut f, &win);
    assert!(win.value(STATUS).contains("Could not open"));
    assert_eq!(f.pane().location.forward(), Some(child.as_path()));
    assert_eq!(win.first_row(LIST), 36);
    assert_eq!(win.value(FIND), "звіт");
    for n in (0..=90).filter(|n| *n != 43) {
        fs::remove_file(item(n))?;
    }
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
fn focus_mode_is_per_tab_and_keeps_background_replies_in_the_right_pane() -> Result<()> {
    let (win, mut f) = fixture()?;
    f.change(&win, SPLIT);
    f.change(&win, SPLIT);
    let token = f.tab_mut().panes[1].begin_read();
    f.action(&win, ZOOM);
    assert!(f.tab().zoomed);
    assert!(win.placed(ZOOM).is_some());
    assert_eq!(win.placed(LIST), Some([225, 157, 1340, 701]));
    assert!(win.placed(LIST + 1).is_none());
    f.directory(
        &win,
        token,
        Move::Open,
        "other".into(),
        Ok(Listing::default()),
    );
    assert_eq!(f.tab().active, 0);
    assert!(win.placed(LIST + 1).is_none());
    f.tabs.push(Tab::new(Pane::new("new".into(), "Folder")));
    f.change(&win, NEXT_TAB);
    assert!(!f.tab().zoomed);
    assert!(win.placed(ZOOM).is_none());
    f.change(&win, PREV_TAB);
    assert!(f.tab().zoomed);
    assert!(f.pane_shortcut(&win, VK_3, LIST));
    assert_eq!(win.value(ADDRESS), "other");
    assert!(win.placed(LIST).is_none());
    assert!(win.placed(LIST + 1).is_some());
    for width in [640, 700, 810, 990, 1240, 1584] {
        win.resize_hidden(width, 680)?;
        f.layout(&win);
        let [x, _, w, _] = win.placed(ADDRESS).unwrap();
        let [filter, _, fw, _] = win.placed(PANE_FIND + f.tab().active as u16).unwrap();
        let [restore, _, rw, _] = win.placed(ZOOM).unwrap();
        assert_eq!(
            win.value(ZOOM),
            if width < 766 {
                "Exit focus mode"
            } else {
                "Show all panes"
            }
        );
        assert!(w >= 70 && x + w < filter && filter + fw < restore && restore + rw <= width);
        assert_eq!(
            (LIST..LABEL).filter(|&id| win.placed(id).is_some()).count(),
            1
        );
    }
    win.text(ADDRESS, "draft");
    f.event(&win, Event::Change(ADDRESS))?;
    assert!(f.key(&win, VK_ESCAPE, ADDRESS));
    assert!(f.tab().zoomed);
    assert_eq!(win.value(ADDRESS), "other");
    assert!(f.key(&win, VK_ESCAPE, f.list()));
    assert!(!f.tab().zoomed);
    assert!((LIST..LIST + 3).all(|id| win.placed(id).is_some()));
    f.action(&win, ZOOM);
    f.change(&win, MERGE);
    assert!(!f.tab().zoomed);
    assert_eq!(f.tab().panes.len(), 2);
    f.action(&win, ZOOM);
    f.change(&win, SPLIT);
    assert!(!f.tab().zoomed);
    assert_eq!(f.tab().panes.len(), 3);
    Ok(())
}

#[test]
fn split_stays_put_and_shortcuts_address_rows_in_both_three_pane_layouts() -> Result<()> {
    use new_win::start::settings::Language;
    for (column, order) in [(0, [0, 2, 1]), (1, [0, 1, 2])] {
        let (win, mut f) = fixture()?;
        f.change(&win, SPLIT);
        assert_eq!(f.tab().active, 0);
        f.activate_pane(&win, column);
        win.text(ADDRESS, "draft");
        f.event(&win, Event::Change(ADDRESS))?;
        f.change(&win, SPLIT);
        assert_eq!(f.tab().active, column);
        assert_eq!(win.value(ADDRESS), "draft");
        assert!(f.tab().panes[column + 1].draft.is_none());
        assert_eq!(f.tab().visual_order(), order);
        for (i, pane) in f.tab_mut().panes.iter_mut().enumerate() {
            pane.location.path = format!(r"C:\test\item-{i}").into();
        }
        f.sync(&win);
        f.layout(&win);
        for id in [ADDRESS, FIND, PREVIEW] {
            assert!(!f.pane_shortcut(&win, VK_3, id));
            assert_eq!(f.tab().active, column);
        }
        assert!(f.pane_shortcut(&win, VK_4, f.list()));
        assert_eq!(f.tab().active, column);
        for (rank, i) in order.into_iter().enumerate() {
            let n = rank + 1;
            assert!(f.pane_shortcut(&win, [VK_1, VK_2, VK_3][rank], f.list()));
            assert_eq!(f.tab().active, i);
            assert_eq!(win.value(PANE), format!("Pane {n} of 3, item-{i}, active"));
            assert!(f.key(&win, VK_F6, f.list()));
            assert_eq!(f.tab().active, order[n % 3]);
        }
        win.test_language(Language::Ukrainian);
        f.layout(&win);
        assert_eq!(win.value(PANE), "Область 1 з 3, item-0, активна");
        // Close the tall column. The stacked folders now appear side by side.
        f.activate_pane(&win, order[1 - column]);
        f.change(&win, MERGE);
        assert_eq!(f.tab().visual_order(), [0, 1]);
        assert_eq!(f.tab().panes[0].draft.as_deref(), Some("draft"));
        assert_eq!(
            f.tab().panes[1].location.path,
            PathBuf::from(format!(r"C:\test\item-{}", column + 1))
        );
    }
    Ok(())
}

#[test]
fn custom_panes_recover_their_proportions_after_zoom_fold_and_clamping() -> Result<()> {
    use new_win::files::split::Divider::*;
    let (win, mut f) = fixture()?;
    f.change(&win, SPLIT);
    f.change(&win, SPLIT);
    f.activate_pane(&win, 2);
    f.change(&win, SPLIT);
    let splits = &mut f.tab_mut().splits;
    splits.resize(Columns, 1342, 535);
    splits.resize(Left, 753, 210);
    splits.resize(Right, 753, 528);
    f.layout(&win);
    let before = f.tab().splits;
    let full = || {
        (LIST..LABEL)
            .map(|id| win.placed(id).unwrap())
            .collect::<Vec<_>>()
    };
    let expected = [
        [225, 157, 533, 158],
        [225, 376, 533, 482],
        [770, 157, 795, 476],
        [770, 694, 795, 164],
    ];
    assert_eq!(full(), expected);
    f.action(&win, ZOOM);
    assert_eq!(
        (LIST..LABEL).filter(|id| win.placed(*id).is_some()).count(),
        1
    );
    f.action(&win, ZOOM);
    win.resize_hidden(766, 616)?;
    f.layout(&win);
    assert_eq!(
        full(),
        [
            [19, 157, 358, 148],
            [19, 366, 358, 148],
            [389, 157, 358, 148],
            [389, 366, 358, 148],
        ]
    );
    for (w, h) in [(765, 616), (766, 615)] {
        win.resize_hidden(w, h)?;
        f.layout(&win);
        assert_eq!(
            (LIST..LABEL).filter(|id| win.placed(*id).is_some()).count(),
            1
        );
    }
    win.resize_hidden(1584, 960)?;
    f.layout(&win);
    assert_eq!(f.tab().splits, before);
    assert_eq!(full(), expected);
    Ok(())
}

#[test]
fn one_to_four_panes_fit_then_fold_without_losing_locations() -> Result<()> {
    let (win, mut f) = fixture()?;
    assert_eq!(win.placed(LIST), Some([216, 157, 1040, 757]));
    assert_eq!(win.placed(PLACE), Some([9, 57, 198, 34]));
    assert_eq!(win.placed(INFO).unwrap()[0], 1274);
    f.change(&win, SPLIT);
    assert_eq!(win.placed(LIST), Some([225, 157, 664, 701]));
    assert_eq!(win.placed(LIST + 1), Some([901, 157, 664, 701]));
    assert_eq!(win.placed(INFO).unwrap()[1], 891);
    f.activate_pane(&win, 1);
    f.change(&win, SPLIT);
    f.activate_pane(&win, 0);
    f.change(&win, SPLIT);
    for (i, p) in f.tab_mut().panes.iter_mut().enumerate() {
        p.location.path = PathBuf::from(format!("Folder {i}"));
    }
    let before: Vec<_> = (LIST..LABEL).map(|id| win.placed(id).unwrap()).collect();
    assert_eq!(f.tab().visual_order(), [0, 2, 1, 3]);
    for expected in [2, 1, 3, 0] {
        assert!(f.key(&win, VK_F6, f.list()));
        assert_eq!(f.tab().active, expected);
    }
    assert_eq!(
        before,
        [
            [225, 157, 664, 320],
            [225, 538, 664, 320],
            [901, 157, 664, 320],
            [901, 538, 664, 320]
        ]
    );
    win.resize_hidden(810, 720)?;
    f.layout(&win);
    assert!(win.placed(PLACE).is_none());
    assert!((LIST..LABEL).all(|id| win.placed(id).is_some()));
    win.resize_hidden(700, 480)?;
    f.layout(&win);
    assert_eq!(
        (LIST..LABEL).filter(|id| win.placed(*id).is_some()).count(),
        1
    );
    assert!(win.placed(PANE).is_some());
    f.activate_pane(&win, 3);
    assert!(win.placed(LIST + 3).is_some());
    assert!(f.key(&win, VK_F6, LIST + 3));
    assert_eq!(f.tab().active, 0);
    win.resize_hidden(1584, 960)?;
    f.layout(&win);
    assert!(win.placed(PLACE).is_some());
    assert_eq!(
        before,
        (LIST..LABEL)
            .map(|id| win.placed(id).unwrap())
            .collect::<Vec<_>>()
    );
    for (i, p) in f.tab().panes.iter().enumerate() {
        assert_eq!(p.location.path, PathBuf::from(format!("Folder {i}")));
    }
    Ok(())
}

#[test]
fn background_tab_close_preserves_selected_tab_and_windows_buttons() -> Result<()> {
    let (win, mut f) = fixture()?;
    for i in 1..11 {
        f.tabs
            .push(Tab::new(Pane::new(format!("Test {i}").into(), "Folder")));
    }
    f.active = 8;
    for width in [640, 720, 810, 990, 1050, 1240, 1584, 1920] {
        win.resize_hidden(width, 710)?;
        f.layout(&win);
        assert!(win.placed(ADD_TAB).is_some());
        for id in (TAB..TAB_X_END).chain([ADD_TAB, NEXT_TAB, PREV_TAB]) {
            if let Some([x, _, w, _]) = win.placed(id) {
                assert!(x + w <= width - 164, "{width} {id} {x} {w}");
            }
        }
    }
    assert!(f.tab_offset < f.active);
    f.change(&win, TAB_X);
    assert_eq!(f.active, 7);
    assert_eq!(f.pane().location.path, PathBuf::from("Test 8"));
    Ok(())
}

#[test]
fn the_tabs_of_a_closed_window_come_back_in_another_one() -> Result<()> {
    let root = std::env::temp_dir().join(format!("nw-last-window-{}", std::process::id()));
    let [first, second] = ["first", "second"].map(|name| root.join(name));
    for folder in [&first, &second] {
        std::fs::create_dir_all(folder)?;
        std::fs::write(folder.join("a.txt"), b"a")?;
    }
    let store = || Some(new_win::files::menu::Store(root.join("store")));
    let settle = |win: &Window, f: &mut Files| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while f
            .tabs
            .iter()
            .flat_map(|t| &t.panes)
            .any(|p| p.pending.is_some())
        {
            assert!(std::time::Instant::now() < end, "a folder was not read");
            std::thread::sleep(std::time::Duration::from_millis(5));
            f.ready(win);
        }
    };
    let looks = || Some(looks::Store::new(root.join("data")));
    let (win, mut f) = fixture()?;
    (f.commands.store, f.looks) = (store(), looks());
    f.read(&win, first.clone(), Move::Open);
    settle(&win, &mut f);
    f.change(&win, SPLIT);
    f.activate_pane(&win, 1);
    f.read(&win, second.clone(), Move::Open);
    settle(&win, &mut f);
    // The folder is shown like that from now on.
    let newest = Sort {
        column: Column::Modified,
        descending: true,
    };
    f.switch_view(&win, true);
    f.apply_sort(&win, newest);
    f.change(&win, ADD_TAB);
    settle(&win, &mut f);
    f.read(&win, second.clone(), Move::Open);
    settle(&win, &mut f);
    f.change(&win, ADD_TAB);
    f.change(&win, PREV_TAB);
    f.change(&win, PREV_TAB);
    // The file has it too, whatever the workers have done until now.
    f.looks.as_ref().unwrap().write()?;
    // Windows can end the session and still ask the window to close.
    f.event(&win, Event::SessionEnds)?;
    assert!(new_win::files::last::any(&root.join("store")));
    assert!(f.close(&win));

    // A new window with nothing but Home gives its place to them.
    let (win, mut f) = fixture()?;
    (f.commands.store, f.looks) = (store(), looks());
    f.tabs = vec![Tab::new(Pane::home(&win))];
    f.show_tab(&win);
    // It has nothing that another window could need.
    assert!(f.close(&win));
    f.reopen_tab(&win);
    settle(&win, &mut f);
    assert_eq!((f.tabs.len(), f.active), (2, 0));
    let shown: Vec<_> = (f.tabs.iter().flat_map(|t| &t.panes))
        .map(|p| (&p.location.path, p.view.len(), p.gallery, p.sort))
        .collect();
    let other = (&second, 1, true, newest);
    assert_eq!(shown, [(&first, 1, false, Sort::default()), other, other]);
    // Only once.
    f.reopen_tab(&win);
    assert_eq!(f.tabs.len(), 2);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn a_closed_tab_comes_back_to_its_place_with_its_panes_and_history() -> Result<()> {
    let root = std::env::temp_dir().join(format!("nw-closed-tab-{}", std::process::id()));
    let [first, second] = ["first", "second"].map(|name| root.join(name));
    for folder in [&first, &second] {
        std::fs::create_dir_all(folder)?;
        std::fs::write(folder.join("a.txt"), b"a")?;
    }
    let (win, mut f) = fixture()?;
    let ctrl_shift = Modifiers {
        ctrl: true,
        shift: true,
        ..Default::default()
    };
    // Pictures and other parts of a page come between the folders.
    let settle = |f: &mut Files| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while f.tab().panes.iter().any(|p| p.pending.is_some()) {
            assert!(std::time::Instant::now() < end, "a folder was not read");
            std::thread::sleep(std::time::Duration::from_millis(5));
            f.ready(&win);
        }
    };
    // Nothing was closed yet.
    f.key_with_modifiers(&win, VK_T, LIST, ctrl_shift);
    assert_eq!(f.tabs.len(), 1);
    f.change(&win, ADD_TAB);
    f.read(&win, root.clone(), Move::Open);
    settle(&mut f);
    f.read(&win, first.clone(), Move::Open);
    settle(&mut f);
    f.change(&win, SPLIT);
    f.activate_pane(&win, 1);
    f.read(&win, second.clone(), Move::Open);
    settle(&mut f);
    f.pane_mut().gallery = true;
    f.change(&win, PREV_TAB);
    f.change(&win, TAB_X + 1);
    assert_eq!((f.tabs.len(), f.closed.len()), (1, 1));
    // Without the rows of its folders.
    let lists = f.closed[0].1.panes.iter();
    assert!(
        lists
            .map(|p| p.location.listing.entries.len())
            .sum::<usize>()
            == 0
    );

    f.key_with_modifiers(&win, VK_T, LIST, ctrl_shift);
    settle(&mut f);
    assert_eq!((f.tabs.len(), f.active, f.closed.len()), (2, 1, 0));
    assert_eq!((f.tab().panes.len(), f.tab().active), (2, 1));
    let shown = f.tab().panes.iter();
    let shown: Vec<_> = shown
        .map(|p| (&p.location.path, p.view.len(), p.gallery))
        .collect();
    assert_eq!(shown, [(&first, 1, false), (&second, 1, true)]);
    f.action(&win, BACK);
    settle(&mut f);
    assert_eq!(f.pane().location.path, first);

    // A copy of a tab is there at once and has the same rows.
    f.duplicate_tab(&win, 1);
    assert_eq!((f.tabs.len(), f.active), (3, 2));
    let of = |tab: &Tab| -> Vec<_> {
        let rows = |p: &Pane| (p.location.path.clone(), p.view.len());
        tab.panes.iter().map(rows).collect()
    };
    assert_eq!(of(&f.tabs[2]), of(&f.tabs[1]));
    assert_eq!(of(&f.tabs[2]), [(first.clone(), 1), (first.clone(), 1)]);
    // The one on screen is among those that close.
    f.close_others(&win, 1, true);
    assert_eq!((f.tabs.len(), f.active, f.closed.len()), (2, 1, 1));
    f.reopen_tab(&win);
    settle(&mut f);
    f.close_others(&win, 1, false);
    assert_eq!((f.tabs.len(), f.active, f.closed.len()), (1, 0, 2));
    assert_eq!(f.tab().panes.len(), 2);
    f.reopen_tab(&win);
    f.reopen_tab(&win);
    settle(&mut f);
    let panes: Vec<_> = f.tabs.iter().map(|tab| tab.panes.len()).collect();
    assert_eq!((panes, f.active), (vec![1, 2, 2], 2));
    let ctrl = Modifiers {
        ctrl: true,
        ..Default::default()
    };
    for (key, shown) in [(VK_1, 0), (VK_2, 1), (VK_4, 1), (VK_9, 2)] {
        assert!(f.key_with_modifiers(&win, key, f.list(), ctrl));
        assert_eq!(f.active, shown);
    }
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn bare_marks_stand_on_even_steps_and_the_line_in_the_middle() -> Result<()> {
    use crate::theme::size::MARKS;
    let (win, mut f) = fixture()?;
    win.resize_hidden(640, 680)?;
    f.layout(&win);
    let left = |id| win.placed(id).unwrap()[0];
    let row = [
        operations::CREATE,
        operations::CUT,
        operations::COPY,
        operations::PASTE,
        operations::RENAME,
        operations::RECYCLE,
        MORE,
    ];
    for pair in row.windows(2) {
        assert_eq!(left(pair[1]) - left(pair[0]), MARKS);
    }
    // They stand under the way back of the line above.
    assert_eq!(left(operations::CREATE), left(BACK));
    assert_eq!(left(operations::CUT), left(NEXT));
    // The plate of a button that is on, the line, the mark of Details.
    f.change(&win, SPLIT);
    let line = left(DETAILS) - 9;
    let [split, _, width, _] = win.placed(SPLIT).unwrap();
    assert_eq!(line - (split + width), 25);
    assert_eq!(left(DETAILS) + 17 - (line + 1), 25);
    Ok(())
}
