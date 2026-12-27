use super::*;
use crate::workspace::{Surface, controls::command_width};
use new_win::files::sizes::Mode;
use new_win::start::{paths::Query, settings::Language};
use std::fs;
use windows::Win32::{Foundation::WPARAM, Graphics::Gdi::ClientToScreen};

struct Sample(PathBuf);

impl Drop for Sample {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Two folders and three files in this order.
fn window(name: &str, size: (i32, i32)) -> Result<(Sample, Window, Files)> {
    let root = std::env::temp_dir().join(format!("nw-facts-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for folder in ["alpha", "beta"] {
        fs::create_dir_all(root.join(folder))?;
    }
    fs::write(root.join("a.txt"), "one two\nthree")?;
    fs::write(root.join("b.bin"), vec![0; 21_705_523])?;
    fs::write(root.join("c.txt"), "1")?;
    let sample = Sample(root);
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(size.0, size.1)?;
    let mut f = Files::new(&mut win, sample.0.clone(), Vec::new())?;
    f.layout(&win);
    f.initial_read(&win, None, None);
    until(&mut f, &win, |f| f.pane().ready());
    Ok((sample, win, f))
}

fn until(f: &mut Files, win: &Window, done: impl Fn(&Files) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !done(f) {
        assert!(Instant::now() < deadline, "no answer");
        f.ready(win);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn choose(f: &mut Files, win: &Window, name: &str) {
    let view = f.pane().view.clone();
    let row = (0..view.len()).find(|&row| view.value(row, 0) == name);
    win.rows(LIST, view, Some(row.unwrap()), true);
    f.select(win, LIST);
}

/// The value of a fact, which must be told only once.
fn fact(win: &Window, title: &str) -> Option<String> {
    let text = win.value(PROPERTIES);
    let start = format!("{title}    ");
    let mut found = text.lines().filter_map(|line| line.strip_prefix(&start));
    let value = found.next().map(str::to_owned);
    assert!(found.next().is_none(), "{title} twice in {text}");
    value
}

#[test]
fn a_file_tells_its_size_dates_and_attributes() -> Result<()> {
    let (sample, win, mut f) = window("file", (1184, 896))?;
    choose(&mut f, &win, "b.bin");
    f.properties(&win);
    let size = |win: &Window, title| fact(win, title).unwrap();
    assert_eq!(size(&win, "Size"), "20.7 MB (21,705,523 bytes)");
    assert_eq!(fact(&win, "Name").unwrap(), "b.bin");
    assert_eq!(fact(&win, "Location").unwrap(), sample.0.to_string_lossy());
    let modified = fs::metadata(sample.0.join("b.bin"))?.modified()?;
    assert_eq!(fact(&win, "Modified"), local::full_date(modified, false));
    assert!(fact(&win, "Created").is_some());
    assert_eq!(fact(&win, "Attributes").unwrap(), "None");
    win.test_language(Language::Ukrainian);
    f.relabel(&win);
    assert_eq!(
        size(&win, "Розмір"),
        "20,7\u{a0}МБ (21\u{a0}705\u{a0}523 байти)"
    );
    assert_eq!(fact(&win, "Змінено"), local::full_date(modified, true));
    assert_eq!(fact(&win, "Атрибути").unwrap(), "Немає");
    f.end_preview(&win);
    assert!(win.value(PROPERTIES).is_empty() && win.placed(PIC_ROUTE).is_none());
    Ok(())
}

#[test]
fn a_downloaded_file_names_its_site_and_has_a_sum() -> Result<()> {
    let (sample, win, mut f) = window("origin", (1184, 896))?;
    let note = sample.0.join("a.txt:Zone.Identifier");
    fs::write(
        &note,
        "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://a.example/a",
    )?;
    // That was a change of the file, so its row is old now.
    f.action(&win, REFRESH);
    until(&mut f, &win, |f| f.pane().ready());
    choose(&mut f, &win, "a.txt");
    f.properties(&win);
    f.refresh_about(&win);
    f.read_about(&win);
    let site = |win: &Window| fact(win, "Downloaded from");
    until(&mut f, &win, |_| site(&win).is_some());
    assert_eq!(site(&win).unwrap(), "a.example");
    assert!(win.tab_stop(CARD_TRUST) && win.tab_stop(CARD_SUM));
    // Where the second name has no room, its mark stays.
    let mark = crate::theme::size::TOOL;
    let end = super::command_width("Unblock") + super::GAP + mark;
    f.place_sum_commands(&win, 0, 0, end);
    assert_eq!(win.placed(CARD_SUM).unwrap()[2], mark);
    f.place_sum_commands(&win, 0, 0, end - 1);
    assert!(!win.tab_stop(CARD_SUM));
    f.layout(&win);
    f.event(&win, Event::Button(CARD_SUM))?;
    until(&mut f, &win, |_| win.value(CARD_SUM) == "Copy sum");
    assert_eq!(fact(&win, "SHA-256").unwrap().len(), 64);
    f.event(&win, Event::Button(CARD_TRUST))?;
    assert!(site(&win).is_none() && !win.tab_stop(CARD_TRUST) && !note.exists());
    f.end_preview(&win);
    assert!(f.facts.sum.is_none() && !win.tab_stop(CARD_SUM));
    // A folder has neither.
    choose(&mut f, &win, "alpha");
    f.properties(&win);
    assert!(!win.tab_stop(CARD_SUM) && !win.tab_stop(CARD_TRUST));
    Ok(())
}

#[test]
fn only_the_attributes_that_are_set_are_named() -> Result<()> {
    let win = Window::isolated(Surface::Files)?;
    let named = |flags: u32, folder| attributes(&win, Some(flags), folder).facts.remove(0).1;
    let all = FILE_ATTRIBUTE_READONLY.0 | FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0;
    assert_eq!(named(all, false), "Read-only, hidden, system");
    assert_eq!(named(all, true), "Hidden, system");
    assert_eq!(named(FILE_ATTRIBUTE_READONLY.0, true), "None");
    win.test_language(Language::Ukrainian);
    assert_eq!(named(all, false), "Лише для читання, прихований, системний");
    assert_eq!(named(FILE_ATTRIBUTE_SYSTEM.0, false), "Системний");
    Ok(())
}

#[test]
fn a_folder_tells_what_was_measured_and_when() -> Result<()> {
    let (_sample, win, mut f) = window("folder", (1184, 896))?;
    choose(&mut f, &win, "alpha");
    f.stop_size(&win);
    f.properties(&win);
    // The card has the places of what it reads from its first picture.
    let titles = ["Size", "All files", "Size on disk", "Measured"];
    assert!(titles.map(|title| fact(&win, title)) == titles.map(|_| Some("Reading…".into())));
    assert!(fact(&win, "Application").is_none());
    let before = f.facts.layout.get().unwrap();
    f.stop_size(&win);
    f.pane().begin_size();
    f.pane_mut().finish_size(Measurement::Unavailable);
    f.detail(&win);
    assert_eq!(fact(&win, "Size").unwrap(), "Unavailable");
    assert_eq!(fact(&win, "Measured").unwrap(), "—");
    assert!(before.outline() == f.facts.layout.get().unwrap().outline());
    f.end_preview(&win);
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let size = local::Size {
        bytes: 2048,
        on_disk: Some(4096),
        files: 3,
        skipped: 2,
        partial: false,
    };
    f.pane().begin_size();
    f.pane_mut().finish_size(Measurement::Ready(size, time));
    f.properties(&win);
    let text = win.value(PROPERTIES);
    assert_eq!(fact(&win, "All files").unwrap(), "3, skipped 2", "{text}");
    assert!(fact(&win, "Size").is_some() && fact(&win, "Size on disk").is_some());
    assert_eq!(fact(&win, "Measured"), local::full_date(time, false));
    Ok(())
}

#[test]
fn the_card_of_a_folder_measures_it_also_when_only_commands_do() -> Result<()> {
    let (sample, win, mut f) = window("measure", (1184, 896))?;
    fs::write(sample.0.join(r"alpha\inside.bin"), vec![1; 700])?;
    f.sizes_ready(&win, false, Ok(Mode::Manual));
    choose(&mut f, &win, "alpha");
    assert!(!f.size_requested());
    f.properties(&win);
    assert_eq!(fact(&win, "Size").unwrap(), "Reading…");
    until(&mut f, &win, |f| !f.size_requested());
    let text = win.value(PROPERTIES);
    assert_eq!(fact(&win, "Size").unwrap(), "700 bytes", "{text}");
    assert_eq!(fact(&win, "All files").unwrap(), "1");
    // What comes late stands last, so nothing below it moves.
    assert!(text.find("Attributes").unwrap() < text.find("Size").unwrap());
    // Opened again, it does not measure once more.
    f.end_preview(&win);
    f.properties(&win);
    assert!(!f.size_requested() && fact(&win, "Measured").is_some());
    Ok(())
}

#[test]
fn the_folder_of_the_card_is_measured_before_others_and_after_a_break() -> Result<()> {
    let (sample, win, mut f) = window("first", (1184, 896))?;
    fs::write(sample.0.join(r"beta\inside.bin"), vec![1; 700])?;
    f.sizes_ready(&win, false, Ok(Mode::Manual));
    choose(&mut f, &win, "beta");
    // Another folder is being measured and would take long.
    let other = Token::default();
    f.scan = Some(other.clone());
    f.properties(&win);
    assert!(cancelled(&other) && f.size_requested());
    f.show_size(&win, other, Err(std::io::ErrorKind::Interrupted.into()));
    until(&mut f, &win, |f| !f.size_requested());
    assert_eq!(fact(&win, "Size").unwrap(), "700 bytes");
    f.end_preview(&win);

    // Minimized, the window stops to measure.
    choose(&mut f, &win, "alpha");
    f.properties(&win);
    f.stop_size(&win);
    until(&mut f, &win, |f| f.scan.is_none());
    assert!(f.pane().measurement().is_none());
    f.event(&win, Event::Layout)?;
    until(&mut f, &win, |f| !f.size_requested());
    assert_eq!(fact(&win, "Size").unwrap(), "0 bytes");
    Ok(())
}

#[test]
fn a_file_only_in_the_cloud_is_not_called_an_image() -> Result<()> {
    let (_sample, win, mut f) = window("cloud", (1184, 896))?;
    let title = |f: &Files| content_title(&win, f.pane().entry().unwrap());
    choose(&mut f, &win, "b.bin");
    assert_eq!(title(&f), "");
    choose(&mut f, &win, "a.txt");
    assert_eq!(title(&f), "Text");
    Ok(())
}

#[test]
fn a_group_tells_its_kinds_and_one_location() -> Result<()> {
    let (sample, win, mut f) = window("group", (1184, 896))?;
    f.select_all_rows(&win, LIST);
    f.properties(&win);
    assert_eq!(fact(&win, "Selected").unwrap(), "5 items");
    assert_eq!(
        fact(&win, "Known size").unwrap(),
        "20.7 MB (21,705,537 bytes)"
    );
    assert_eq!(fact(&win, "Known for").unwrap(), "3 of 5");
    let kinds = fact(&win, "Types").unwrap();
    assert!(kinds.contains("Folder (2)"), "{kinds}");
    assert!(kinds.contains("TXT") && kinds.contains("(2), "), "{kinds}");
    assert_eq!(fact(&win, "Location").unwrap(), sample.0.to_string_lossy());
    assert_eq!(win.value(PIC_ROUTE), "Copy paths");
    assert!(win.placed(operations::SHOW_ITEM).is_none());
    Ok(())
}

/// What a timer starts in a window that nobody sees.
fn read(f: &mut Files, win: &Window) {
    f.await_choice(win);
    until(f, win, |f| {
        f.about
            .as_ref()
            .is_some_and(|about| matches!(about.found, Found::Rows(_)))
    });
}

#[test]
fn the_content_of_a_file_comes_later_as_a_group() -> Result<()> {
    let (_sample, win, mut f) = window("content", (1184, 896))?;
    choose(&mut f, &win, "a.txt");
    f.properties(&win);
    let before = f.facts.layout.get().unwrap();
    assert!(fact(&win, "Lines") == Some("Reading…".into()));
    read(&mut f, &win);
    assert!(f.facts_shown());
    let after = f.facts.layout.get().unwrap();
    // The card only grows downward.
    assert_eq!((before.x, before.y), (after.x, after.y));
    assert_eq!(fact(&win, "Lines").as_deref(), Some("2"));
    Ok(())
}

/// Every computer has other programs, so the test names them.
#[test]
fn the_program_is_the_last_line_and_only_when_there_is_one() -> Result<()> {
    let (_sample, win, mut f) = window("program", (1184, 896))?;
    for name in ["a.txt", "b.bin"] {
        choose(&mut f, &win, name);
        f.properties(&win);
        read(&mut f, &win);
        f.about.as_mut().unwrap().app = None;
        f.detail(&win);
        let without = win.value(PROPERTIES);
        assert!(!without.contains("Application"), "{without}");
        f.about.as_mut().unwrap().app = Some("Paint".into());
        f.detail(&win);
        // What was there has not moved.
        let with = win.value(PROPERTIES);
        assert_eq!(with, format!("{without}\r\nApplication    Paint"));
        f.end_preview(&win);
    }
    Ok(())
}

#[test]
fn nothing_of_the_status_strip_lies_over_a_card() -> Result<()> {
    let (_sample, win, mut f) = window("strip", (640, 420))?;
    choose(&mut f, &win, "a.txt");
    assert!(win.placed(STATUS).is_some());
    for quick in [false, true] {
        if quick {
            f.preview(&win);
        } else {
            f.properties(&win);
        }
        // An answer about the disk or a size comes while the card is open.
        f.show_free(&win);
        f.detail(&win);
        assert!(win.placed(STATUS).is_none() && win.placed(FREE).is_none());
        f.end_preview(&win);
        assert!(win.placed(STATUS).is_some());
    }
    Ok(())
}

#[test]
fn every_card_fits_its_window_in_both_languages() -> Result<()> {
    for size in [(640, 420), (1184, 896)] {
        let (sample, win, mut f) = window(&format!("fits-{}", size.0), size)?;
        let item = Query::parse(sample.0.join("c.txt").to_str().unwrap());
        let item = item.unwrap().unwrap().resolve().unwrap();
        for language in [Language::English, Language::Ukrainian] {
            win.test_language(language);
            for case in ["file", "folder", "group", "link", "split"] {
                match case {
                    "file" => choose(&mut f, &win, "a.txt"),
                    "group" => f.select_all_rows(&win, LIST),
                    _ => choose(&mut f, &win, "alpha"),
                }
                if case == "split" {
                    f.change(&win, SPLIT);
                    f.activate_pane(&win, 0);
                    choose(&mut f, &win, "alpha");
                }
                f.properties(&win);
                if case == "link" {
                    // From another folder, so both commands are there.
                    let link = LinkProperties::new(item.clone());
                    f.preview = Some(Preview::Link(Box::new(link)));
                    f.pane_mut().location.path = sample.0.join("beta");
                    f.layout(&win);
                }
                check(&f, &win, size, case);
                win.check_grounds();
                f.end_preview(&win);
                f.pane_mut().location.path = sample.0.clone();
                if case == "split" {
                    f.change(&win, MERGE);
                }
            }
        }
    }
    Ok(())
}

fn check(f: &Files, win: &Window, (w, h): (i32, i32), case: &str) {
    let l = f.facts.layout.get().unwrap();
    assert_eq!(l.width, 560.min(w - 32));
    assert!(l.x >= 16 && l.x + l.width <= w - 16, "{case} {l:?}");
    assert!(l.y >= TOP + 16 && l.y + l.height <= h - 16, "{case} {l:?}");
    assert_eq!(win.placed(PROPERTIES), Some([0, TOP, w, h - TOP]));
    for id in [LIST, FIND, ADDRESS, MORE, STATUS, INFO, PREVIEW, PICTURE] {
        assert!(win.placed(id).is_none(), "{case} {id}");
    }
    let copy = win.placed(PIC_ROUTE).unwrap();
    let close = win.placed(PREVIEW_BUTTON).unwrap();
    let show = win.placed(operations::SHOW_ITEM);
    assert_eq!(show.is_some(), case == "link");
    // The head and the foot are apart, whatever is left for the facts.
    assert!(close[1] >= l.y && close[1] + close[3] < l.y + 86);
    assert!(copy[1] > l.y + l.height - 48, "{case}");
    for [x, y, width, height] in [Some(copy), Some(close), show].into_iter().flatten() {
        assert!(x >= l.x && x + width <= l.x + l.width, "{case}");
        assert!(y >= l.y && y + height <= l.y + l.height, "{case}");
    }
    // The first mark stands under the names, and a highlight keeps its 4 to
    // the edge.
    assert_eq!(copy[0] + PAD, l.x + INNER);
    assert!(copy[0] >= l.x + 4 && l.y + l.height - copy[1] - copy[3] >= 4);
    for (id, place) in [(PIC_ROUTE, Some(copy)), (operations::SHOW_ITEM, show)] {
        let Some(place) = place else { continue };
        let words = command_width(&win.value(id), true) - 32;
        assert_eq!(place[2], words + 2 * PAD, "{case}");
    }
    assert!(show.is_none_or(|show| show[0] >= copy[0] + copy[2]));
    // What does not fit can be scrolled to.
    let (limit, room) = f.facts.room.get();
    assert!(room >= STEP && (limit == 0 || l.y + l.height == h - 16));
}

#[test]
fn the_keys_scroll_a_low_card_and_close_it() -> Result<()> {
    let (_sample, win, mut f) = window("keys", (640, 420))?;
    choose(&mut f, &win, "a.txt");
    f.properties(&win);
    let (limit, _) = f.facts.room.get();
    assert!(limit > 0);
    let at = |f: &Files| f.facts.offset.get();
    assert!(f.key(&win, VK_DOWN, PROPERTIES));
    assert_eq!(at(&f), STEP.min(limit));
    assert!(f.key(&win, VK_END, PROPERTIES));
    assert_eq!(at(&f), limit);
    assert!(f.key(&win, VK_NEXT, PIC_ROUTE));
    assert_eq!(at(&f), limit);
    assert!(f.key(&win, VK_HOME, PROPERTIES));
    assert_eq!(at(&f), 0);
    // Enter has nothing to press on the card, and must not open the file.
    assert!(f.key(&win, VK_RETURN, PROPERTIES));
    assert!(f.facts_shown() && !f.launching);
    // The space bar presses the button that has the focus.
    assert!(!f.key(&win, VK_SPACE, PIC_ROUTE));
    assert!(f.enter(&win, PROPERTIES, true) || !f.facts_shown());
    f.end_preview(&win);
    for close in [VK_ESCAPE, VK_SPACE] {
        f.properties(&win);
        assert!(f.facts_shown());
        assert!(f.key(&win, close, PROPERTIES));
        assert!(!f.facts_shown() && win.placed(PROPERTIES).is_none());
        assert!(win.placed(LIST).is_some());
    }
    Ok(())
}

#[test]
fn the_wheel_scrolls_by_parts_and_only_a_click_beside_the_card_closes_it() -> Result<()> {
    let (_sample, win, mut f) = window("mouse", (640, 420))?;
    choose(&mut f, &win, "a.txt");
    f.properties(&win);
    read(&mut f, &win);
    let hwnd = win.child(PROPERTIES);
    let send = |f: &mut Files, message, (x, y), wheel: i16| {
        let mut pt = POINT { x, y };
        let _ = unsafe { ClientToScreen(hwnd, &mut pt) };
        let msg = MSG {
            hwnd,
            message,
            wParam: WPARAM(usize::from(wheel as u16) << 16),
            pt,
            ..Default::default()
        };
        f.filter_pointer(&win, PROPERTIES, &msg)
    };
    assert!(f.facts.room.get().0 >= 3 * STEP);
    for offset in [3 * STEP / 2, 3 * STEP] {
        assert!(send(&mut f, WM_MOUSEWHEEL, (300, 200), -60));
        assert_eq!(f.facts.offset.get(), offset);
    }
    assert!(send(&mut f, WM_MOUSEWHEEL, (300, 200), 240));
    assert_eq!(f.facts.offset.get(), 0);
    let (inside, beside) = ((300, 200), (5, 200));
    for (down, up, open) in [
        (inside, inside, true),
        (inside, beside, true),
        (beside, inside, true),
        (beside, beside, false),
    ] {
        assert!(send(&mut f, WM_LBUTTONDOWN, down, 0));
        assert!(send(&mut f, WM_LBUTTONUP, up, 0));
        assert_eq!(f.facts_shown(), open);
    }
    Ok(())
}

#[test]
fn escape_and_alt_enter_give_the_focus_back() {
    let work = || {
        let (_sample, win, mut f) = window("focus", (1184, 896)).unwrap();
        win.unhide();
        f.layout(&win);
        win.focus(LIST);
        assert_eq!(win.focused(), LIST);
        choose(&mut f, &win, "a.txt");
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        for (key, mods) in [(VK_ESCAPE, Modifiers::default()), (VK_RETURN, alt)] {
            assert!(f.enter(&win, LIST, true));
            assert_eq!(win.focused(), PROPERTIES);
            assert!(win.tab_stop(PREVIEW_BUTTON) && win.tab_stop(PIC_ROUTE));
            assert!(f.key_with_modifiers(&win, key, PROPERTIES, mods));
            assert!(!f.facts_shown());
            assert_eq!(win.focused(), LIST);
        }
    };
    std::thread::spawn(move || crate::message::tests::unseen(work))
        .join()
        .unwrap();
}
