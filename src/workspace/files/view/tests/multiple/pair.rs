use super::{
    media::samples::square,
    picture::{canvas, choose, finish},
    *,
};
use std::time::{Duration, SystemTime};
use windows::Win32::{
    Foundation::WPARAM,
    Graphics::Gdi::ClientToScreen,
    UI::WindowsAndMessaging::{MSG, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE},
};

/// Files whose age grows with their place, so the first one is the older one.
fn folder(sample: &Sample, f: &mut Files, win: &Window, files: &[(&str, &[u8])]) -> Result<()> {
    let first = SystemTime::now() - Duration::from_secs(9000);
    for (n, (name, data)) in files.iter().enumerate() {
        let path = sample.0.join(name);
        fs::write(&path, data)?;
        let file = fs::File::options().write(true).open(path)?;
        file.set_modified(first + Duration::from_secs(60 * n as u64))?;
    }
    f.action(win, REFRESH);
    complete(f, win);
    Ok(())
}

fn compare(f: &mut Files, win: &Window, names: [&str; 2]) {
    choose(f, win, names[0]);
    let view = &f.pane().view;
    let row = (0..view.len()).find(|&row| view.value(row, 0) == names[1]);
    change(win, f.list(), row.unwrap(), true);
    f.select(win, f.list());
    assert!(press(f, win, VK_SPACE, LIST));
    finish(f, win);
}

fn press(f: &mut Files, win: &Window, key: VIRTUAL_KEY, id: u16) -> bool {
    f.key_with_modifiers(win, key, id, Modifiers::default())
}

#[test]
fn two_pictures_lie_on_one_place_with_a_line_that_moves() -> Result<()> {
    let (sample, win, mut f) = Sample::open("pair-pictures")?;
    let (red, blue) = (square(200, [0, 0, 255]), square(200, [255, 0, 0]));
    let files = [("e.bmp", &red[..]), ("d.bmp", &blue), ("f.bmp", &red)];
    folder(&sample, &mut f, &win, &files)?;
    compare(&mut f, &win, ["d.bmp", "e.bmp"]);
    let title = win.value(PICTURE);
    assert!(title.starts_with("e.bmp  →  d.bmp"), "{title}");
    assert!(title.contains("Different pixels") && title.contains("100%"));
    assert_eq!(win.value(PIC_ONE), "Only e.bmp");
    assert_eq!(win.value(PIC_OTHER), "Only d.bmp");
    for id in [PREVIEW_PREV, PREVIEW_NEXT, PIC_OPEN, PIC_LEFT, PIC_BIN] {
        assert!(!win.tab_stop(id), "{id} belongs to one file");
    }
    let area = canvas(&f).image_area();
    let (width, y) = (area.right - area.left, (area.top + area.bottom) / 2);
    let at = |x| POINT { x, y };
    let line = |f: &Files| (area.left..=area.right).find(|&x| canvas(f).on_line(at(x)) == Some(0));
    let middle = line(&f).unwrap();
    assert!((middle - area.left - width / 2).abs() <= 1);
    press(&mut f, &win, VK_HOME, PICTURE);
    press(&mut f, &win, VK_LEFT, PICTURE);
    assert_eq!(line(&f), Some(area.left));
    press(&mut f, &win, VK_RIGHT, PICTURE);
    assert_eq!(line(&f), Some(area.left + (width + 25) / 50));
    // What is done with one file does nothing here.
    for key in [VK_DELETE, VK_R, VK_RETURN, VK_C] {
        assert!(press(&mut f, &win, key, PICTURE));
    }
    assert!(f.preview.is_some() && sample.0.join("d.bmp").exists());
    // The line is dragged, and a press elsewhere brings it.
    let hwnd = win.child(PICTURE);
    let mouse = |f: &mut Files, message, held, x| {
        let mut pt = at(x);
        assert!(unsafe { ClientToScreen(hwnd, &mut pt) }.as_bool());
        let input = MSG {
            hwnd,
            message,
            wParam: WPARAM(held),
            pt,
            ..Default::default()
        };
        f.picture_pointer(&win, PICTURE, &input);
    };
    mouse(&mut f, WM_LBUTTONDOWN, 1, area.right - 9);
    assert_eq!(line(&f), Some(area.right - 9));
    mouse(&mut f, WM_MOUSEMOVE, 1, area.left + 33);
    assert_eq!(line(&f), Some(area.left + 33));
    mouse(&mut f, WM_LBUTTONUP, 0, area.left + 33);
    mouse(&mut f, WM_MOUSEMOVE, 0, area.left + 90);
    assert_eq!(line(&f), Some(area.left + 33));
    // One of both, and the list has only it.
    f.event(&win, Event::Button(PIC_ONE))?;
    finish(&mut f, &win);
    assert!(!canvas(&f).compares() && win.tab_stop(PIC_OPEN));
    assert_eq!(names(&win, &f), ["e.bmp"]);
    press(&mut f, &win, VK_ESCAPE, PICTURE);

    compare(&mut f, &win, ["e.bmp", "f.bmp"]);
    assert!(!canvas(&f).compares());
    assert!(win.value(PICTURE).contains("byte for byte"));
    press(&mut f, &win, VK_ESCAPE, PICTURE);
    assert!(f.preview.is_none());
    assert_eq!(names(&win, &f), ["e.bmp", "f.bmp"]);
    Ok(())
}

#[test]
fn two_texts_show_only_what_differs_and_the_way_between_the_places() -> Result<()> {
    let (sample, win, mut f) = Sample::open("pair-texts")?;
    let old: Vec<_> = (1..=40).map(|n| format!("line {n}")).collect();
    let mut new = old.clone();
    new[1] = "line two".into();
    new.push("the end".into());
    let (old, new, unix) = (old.join("\r\n"), new.join("\r\n"), old.join("\n"));
    let files = [
        ("old.txt", old.as_bytes()),
        ("new.txt", new.as_bytes()),
        ("unix.txt", unix.as_bytes()),
        ("x.bin", &[0, 1, 2, 3]),
    ];
    folder(&sample, &mut f, &win, &files)?;
    compare(&mut f, &win, ["new.txt", "old.txt"]);
    let shown = win.value(PREVIEW);
    for words in ["line two", "32 same lines", "the end"] {
        assert!(shown.contains(words), "{words} in {shown}");
    }
    assert!(!shown.contains("line 20") && !shown.contains('\u{1}'));
    let said = win.value(PICTURE);
    assert!(said.starts_with("old.txt  →  new.txt") && said.contains("Added lines"));
    assert_eq!(canvas(&f).matches.get(), Some((1, 2)));
    f.event(&win, Event::Button(PIC_AFTER))?;
    assert_eq!(canvas(&f).matches.get(), Some((2, 2)));
    f.event(&win, Event::Button(PIC_AFTER))?;
    assert_eq!(canvas(&f).matches.get(), Some((1, 2)));
    // Words are looked for in what is on show, and without them the ways
    // lead to the differences again.
    win.text(PIC_FIND, "line 4");
    f.event(&win, Event::Change(PIC_FIND))?;
    finish(&mut f, &win);
    assert_eq!(canvas(&f).matches.get(), Some((1, 2)));
    win.text(PIC_FIND, "same lines");
    f.event(&win, Event::Change(PIC_FIND))?;
    finish(&mut f, &win);
    assert_eq!(canvas(&f).matches.get(), Some((1, 1)));
    win.text(PIC_FIND, "");
    f.event(&win, Event::Change(PIC_FIND))?;
    finish(&mut f, &win);
    // The next one after the words that were found.
    assert_eq!(canvas(&f).matches.get(), Some((2, 2)));
    press(&mut f, &win, VK_ESCAPE, PREVIEW);
    assert!(f.preview.is_none() && win.value(PREVIEW).is_empty());

    for (name, words) in [
        ("unix.txt", "Only the encoding or the line endings differ"),
        ("x.bin", "The files differ."),
    ] {
        compare(&mut f, &win, ["old.txt", name]);
        assert!(win.value(PICTURE).contains(words), "{name}");
        assert!(!win.tab_stop(PREVIEW) && !win.tab_stop(PIC_AFTER));
        press(&mut f, &win, VK_ESCAPE, PICTURE);
    }
    // The other file went away after the list was read.
    fs::remove_file(sample.0.join("new.txt"))?;
    compare(&mut f, &win, ["old.txt", "new.txt"]);
    assert!(f.preview.is_none() || win.value(PICTURE).contains("Comparison unavailable"));
    Ok(())
}

#[test]
fn a_file_is_compared_with_the_chosen_one_in_the_next_pane() -> Result<()> {
    let (sample, win, mut f) = Sample::open("pair-panes")?;
    fs::write(sample.0.join("folder").join("a.txt"), "ab")?;
    // Two files and a folder, or three files, are no pair.
    choose(&mut f, &win, "a.txt");
    assert!(f.chosen_pair().is_none() && f.pair_across().is_none());
    change(&win, LIST, 0, true);
    f.select(&win, LIST);
    assert!(f.pane().selection.rows.len() == 2 && f.chosen_pair().is_none());
    choose(&mut f, &win, "a.txt");
    f.change(&win, SPLIT);
    f.activate_pane(&win, 1);
    f.read(&win, sample.0.join("folder"), Move::Open);
    complete(&mut f, &win);
    assert!(f.pair_across().is_none());
    choose(&mut f, &win, "a.txt");
    assert!(f.pair_across().is_some());
    f.action(&win, COMPARE);
    finish(&mut f, &win);
    // Equal names stand after their folders.
    let said = win.value(PICTURE);
    assert!(said.contains("folder\\a.txt") && said.contains("Added lines"));
    assert_eq!(win.value(PIC_OTHER), "Only folder\\a.txt");
    f.event(&win, Event::Button(PIC_ONE))?;
    finish(&mut f, &win);
    assert_eq!(f.tab().active, 0, "the other file is in the first pane");
    assert!(win.value(PICTURE).starts_with("a.txt"));
    Ok(())
}
