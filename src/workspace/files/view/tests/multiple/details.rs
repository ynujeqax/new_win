use super::*;
use crate::workspace::controls::row_bounds;
use windows::Win32::{Foundation::RECT, UI::WindowsAndMessaging::GetClientRect};

#[test]
fn toggling_details_preserves_visible_focus_and_an_independent_scroll() -> Result<()> {
    let (sample, win, mut f) = Sample::open("toggle-details")?;
    for n in 0..100 {
        fs::write(sample.0.join(format!("item-{n:03}.txt")), b"file")?;
    }
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    f.change(&win, SPLIT);
    f.action(&win, DETAILS);
    for gallery in [false, true] {
        f.activate_pane(&win, 0);
        f.switch_view(&win, gallery);
        let last = win.full_rows(LIST) - 1;
        win.rows(LIST, f.pane().view.clone(), Some(last), true);
        f.select(&win, LIST);
        f.activate_pane(&win, 1);
        win.rows(LIST + 1, f.pane().view.clone(), Some(1), true);
        f.select(&win, LIST + 1);
        win.restore_first_row(LIST + 1, 44);
        assert_eq!(win.first_row(LIST + 1), 44);
        for _ in 0..2 {
            f.action(&win, DETAILS);
            let mut client = RECT::default();
            unsafe { GetClientRect(win.child(LIST), &mut client)? };
            let row = row_bounds(win.child(LIST), last).unwrap();
            assert_eq!(win.selection(LIST), Some(last));
            assert_eq!(win.selection(LIST + 1), Some(1));
            assert_eq!(win.first_row(LIST + 1), 44);
            assert!(
                row.top >= 0 && row.bottom <= client.bottom,
                "gallery {gallery}, {row:?} outside {client:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_split_keeps_the_chosen_file_in_the_lower_pane() -> Result<()> {
    let (sample, win, mut f) = Sample::open("split-choice")?;
    for n in 0..100 {
        fs::write(sample.0.join(format!("item-{n:03}.txt")), b"file")?;
    }
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    f.change(&win, SPLIT);
    let last = win.full_rows(LIST) - 1;
    for (top, away) in [(60, true), (0, false)] {
        win.rows(LIST, f.pane().view.clone(), Some(last), true);
        f.select(&win, LIST);
        win.restore_first_row(LIST, top);
        assert_eq!(win.first_row(LIST), top);
        f.change(&win, SPLIT);
        assert_eq!(f.tab().panes.len(), 3);
        // A list scrolled away from the file stays where it is.
        assert_eq!(win.first_row(LIST) == top, away);
        let end = win.first_row(LIST) + win.full_rows(LIST);
        assert!(away || end > last);
        f.change(&win, MERGE);
    }
    Ok(())
}

use super::picture::choose;
use new_win::start::settings::Language;
use std::{
    rc::Rc,
    time::{Duration, SystemTime},
};

// Drain only view notifications, like the window pump after a selection.
pub(super) fn settle(win: &Window, f: &mut Files) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(Instant::now() < deadline, "thumbnail queue did not settle");
        for event in win.take_events() {
            if matches!(event, Event::GalleryViewport | Event::Ready) {
                f.event(win, event)?;
            }
        }
        if !f.thumbnails.running() {
            return Ok(());
        }
        f.ready(win);
        std::thread::yield_now();
    }
}

pub(super) fn sample(label: &str) -> Result<(Sample, Window, Files)> {
    let (sample, win, mut f) = Sample::open(label)?;
    fs::write(sample.0.join("Hero.png"), images::tagged_png())?;
    fs::write(sample.0.join("Dial.jpg"), images::jpeg(Some(6)))?;
    fs::write(sample.0.join("Broken.png"), b"no picture")?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    Ok((sample, win, f))
}

#[test]
fn the_first_picture_of_a_window_has_every_row_and_thumbnail() -> Result<()> {
    let (sample, win, mut f) = Sample::open("first-picture")?;
    let names: Vec<_> = (0..9).map(|n| format!("picture-{n}.png")).collect();
    for name in &names {
        fs::write(sample.0.join(name), images::tagged_png())?;
    }
    f.thumbnails.limit = 4;
    f.initial_read(&win, None, None);
    f.settle(&win, Duration::from_secs(5), Files::expects);
    assert!(f.pane().ready() && !f.expects(&win));
    let p = f.pane();
    for name in &names {
        let found = |i: &usize| p.location.listing.entries[*i].name == name.as_str();
        let source = (0..p.location.listing.entries.len()).find(found);
        let source = source.expect("the file is listed");
        assert!(p.view.thumbnails.borrow().get(source).is_some(), "{name}");
    }
    // An answer that never comes does not hold the window back.
    f.initial_read(&win, None, None);
    let start = Instant::now();
    f.settle(&win, Duration::ZERO, Files::expects);
    assert!(start.elapsed() < Duration::from_secs(1));
    Ok(())
}

#[test]
fn current_details_and_copyable_properties_share_original_fields() -> Result<()> {
    let (sample, win, mut f) = sample("details-original")?;
    assert_eq!(
        win.value(INFO),
        sample.0.file_name().unwrap().to_string_lossy()
    );
    assert!(win.value(INFO + 1).starts_with("1 folder · 6 files · "));
    assert!((INFO + 2..TAB).all(|id| win.placed(id).is_none()));
    assert!(win.placed(DETAIL_PATH).is_none() && win.placed(DETAIL_ALL).is_none());
    choose(&mut f, &win, "Hero.png");
    assert_eq!(win.value(DETAIL_PIXELS), "Reading…");
    assert_eq!(win.placed(DETAIL_THUMB), Some([1274, 207, 282, 282]));
    assert_eq!(win.placed(DETAIL_CLOSE), Some([1536, 169, 26, 26]));
    assert_eq!(win.placed(DETAIL_ALL), Some([1534, 503, 30, 30]));
    let wide = controls::command_width("View image", true);
    assert_eq!(win.placed(DETAIL_VIEW), Some([1274, 901, wide, 31]));
    assert_eq!(win.value(DETAIL_VIEW), "View image");
    settle(&win, &mut f)?;
    assert_eq!(win.value(DETAIL_PIXELS), "1 × 1 px");
    assert_eq!(win.value(DETAIL_DEPTH), "8 bits/channel, alpha");
    assert_eq!(win.value(DETAIL_PROFILE), "sRGB");
    assert_eq!(win.value(DETAIL_DENSITY), "300 ppi");
    let created = fs::metadata(sample.0.join("Hero.png"))?.created()?;
    assert_eq!(
        win.value(DETAIL_CREATED),
        local::short_date(created, false).unwrap()
    );
    win.test_language(Language::Ukrainian);
    f.event(&win, Event::Preferences)?;
    assert_eq!(win.value(DETAIL_DEPTH), "8 біт/канал, альфа-канал");
    assert_eq!(win.value(DETAIL_ALL), "Усі відомості");
    f.event(&win, Event::Button(DETAIL_ALL))?;
    assert!(win.placed(DETAIL_THUMB).is_none());
    let text = win.value(PROPERTIES);
    for part in [
        "Розташування",
        "Створено",
        "8 біт/канал",
        "sRGB",
        "1 × 1 px",
        "300 ppi",
        "Hero.png",
        &sample.0.to_string_lossy(),
    ] {
        assert!(text.contains(part), "{text}");
    }
    assert!(!f.thumbnails.running());
    f.end_preview(&win);
    choose(&mut f, &win, "Dial.jpg");
    // Every row that a picture can have is there with a bar for its value.
    for id in [DETAIL_PIXELS, DETAIL_PROFILE, DETAIL_DEPTH, DETAIL_DENSITY] {
        assert!(win.value(id) == "Читаю…" && win.placed(id).is_some());
    }
    settle(&win, &mut f)?;
    assert!(win.value(DETAIL_PROFILE).is_empty() && win.value(DETAIL_DENSITY).is_empty());
    assert_eq!(win.value(DETAIL_PIXELS), "16 × 24 px, повернуто на 90°");
    assert_eq!(win.value(DETAIL_DEPTH), "8 біт/канал");
    f.event(&win, Event::Button(DETAIL_THUMB))?;
    picture::finish(&mut f, &win);
    assert_eq!(picture::canvas(&f).name, "Dial.jpg");
    assert!((DETAIL_CLOSE..PICTURE).all(|id| win.placed(id).is_none()));
    f.end_preview(&win);
    assert_eq!(names(&win, &f), ["Dial.jpg"]);
    choose(&mut f, &win, "Broken.png");
    settle(&win, &mut f)?;
    assert_eq!(win.value(DETAIL_PIXELS), "Не вдалося прочитати файл");
    // Without a picture there is only a small sign.
    assert_eq!(win.placed(DETAIL_THUMB), Some([1274, 207, 50, 50]));
    assert!(win.value(DETAIL_PATH).is_empty());
    for _ in 0..5 {
        f.event(&win, Event::GalleryViewport)?;
        assert!(!f.thumbnails.running());
    }
    Ok(())
}

#[test]
fn an_open_folder_tells_its_kinds_and_its_largest_files() -> Result<()> {
    let (sample, win, mut f) = Sample::open("makeup")?;
    for n in 0..40 {
        fs::write(sample.0.join(format!("{n:02}.zip")), vec![0; 100 + n])?;
    }
    fs::write(sample.0.join("rest.bin"), vec![0; 90])?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    let line = format!("1 folder · 44 files · {}", bytes(4_879, false));
    assert_eq!(win.value(INFO + 1), line);
    assert!(win.value(DETAIL_PART).starts_with("Archives: "));
    // The other files are no filter, so their row is no button.
    assert!(win.value(DETAIL_ROW).starts_with("Other files\n90"));
    assert_eq!(win.placed(DETAIL_PART), Some([1266, 292, 298, 40]));
    assert_eq!(win.placed(DETAIL_ROW), Some([1266, 332, 298, 40]));
    assert!(win.placed(DETAIL_PART + 1).is_none() && win.placed(DETAIL_PART + 2).is_some());
    let side = f.side_panel(&win).unwrap();
    let bounds = [side.x, side.y, side.x + side.w, side.y + side.h];
    inside(&win, bounds, false);
    assert_eq!(win.value(DETAIL_LARGE), "39.zip: 139 B");
    // The filter leaves the numbers of the folder alone.
    f.event(&win, Event::Button(DETAIL_PART))?;
    assert_eq!(f.pane().kind, KindFilter::Archives);
    assert_eq!(win.value(INFO + 1), line);
    assert!(win.value(DETAIL_PART).ends_with(", selected"));
    assert!(win.placed(DETAIL_LARGE).is_none());
    f.event(&win, Event::Button(DETAIL_PART))?;
    assert_eq!(f.pane().kind, KindFilter::All);
    f.event(&win, Event::Button(DETAIL_LARGE))?;
    assert_eq!(names(&win, &f), ["39.zip"]);
    assert!(win.placed(DETAIL_PART).is_none() && win.placed(DETAIL_ALL).is_some());
    // What does not fit completely is left out.
    f.pane_mut().select_one(None);
    f.pane().render_selection(&win, LIST, true);
    win.resize_hidden(640, 420)?;
    f.layout(&win);
    if !f.metadata_visible(&win) {
        f.action(&win, DETAILS);
    }
    assert!(win.placed(INFO + 1).is_some() && win.placed(DETAIL_PARTS).is_none());
    // An empty folder has no panel.
    f.read(&win, sample.0.join("folder"), Move::Open);
    complete(&mut f, &win);
    assert!(!f.metadata_visible(&win));
    // The strip tells its name and that it is empty.
    win.resize_hidden(1584, 960)?;
    f.layout(&win);
    f.change(&win, SPLIT);
    show(&win, &mut f);
    assert_eq!(
        (win.value(INFO), win.value(INFO + 1)),
        ("folder".into(), "Empty".into())
    );
    assert!(win.placed(INFO).is_some() && win.placed(INFO + 1).is_some());
    assert!((INFO + 2..TAB).all(|id| win.placed(id).is_none()));
    // The other pane shows the same folder, and says the same.
    let told = |n: usize| crate::workspace::controls::vacant_words(LIST + n as u16);
    let other = 1 - f.tab().active;
    assert_eq!(told(other).unwrap()[1], "This folder is empty");
    assert!(told(f.tab().active).is_none() && win.placed(EMPTY_TITLE).is_some());
    Ok(())
}

/// Shows the details if they are hidden for this size.
fn show(win: &Window, f: &mut Files) {
    if !f.metadata_visible(win) {
        f.action(win, DETAILS);
    }
    assert!(f.metadata_visible(win));
}

/// Reads the chosen object when its turn comes, until `done`.
fn read_until(f: &mut Files, win: &Window, done: impl Fn() -> bool) -> Result<()> {
    f.event(win, Event::GalleryViewport)?;
    f.event(win, Event::Timer(ABOUT_TIMER))?;
    let deadline = Instant::now() + Duration::from_secs(8);
    while !done() {
        assert!(Instant::now() < deadline);
        f.ready(win);
        std::thread::yield_now();
    }
    Ok(())
}

#[test]
fn a_changed_file_is_read_again_while_its_old_lines_stay() -> Result<()> {
    let (sample, win, mut f) = Sample::open("about-again")?;
    let (note, inner) = (sample.0.join("h.md"), sample.0.join(r"folder\inner.txt"));
    fs::write(&note, "one\r\ntwo\r\n")?;
    fs::write(&inner, "1")?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    let text = |lines: &str| win.value(DETAIL_TEXT) == lines;
    choose(&mut f, &win, "h.md");
    read_until(&mut f, &win, || text("one\ntwo"))?;
    // The list alone is new, like after a change that the watch has seen.
    fs::write(&note, "three\r\nfour five\r\n")?;
    f.read(&win, sample.0.clone(), Move::Refresh);
    complete(&mut f, &win);
    f.event(&win, Event::GalleryViewport)?;
    assert!(text("one\ntwo") && win.placed(DETAIL_TEXT).is_some());
    assert_eq!(win.value(DETAIL_PIXELS), "2");
    read_until(&mut f, &win, || text("three\nfour five"))?;
    // A change does not stop the reading, or a growing file would never be
    // read. It is read once more after the answer.
    f.outdate_about();
    f.event(&win, Event::GalleryViewport)?;
    f.event(&win, Event::Timer(ABOUT_TIMER))?;
    let token = f.about.as_ref().unwrap().token.clone();
    f.outdate_about();
    f.event(&win, Event::GalleryViewport)?;
    f.event(&win, Event::Timer(ABOUT_TIMER))?;
    assert!(!cancelled(&token));
    let Reply::About(answered, app, data) = f.next_reply() else {
        panic!("expected the facts")
    };
    f.show_about(&win, &answered, app, data);
    fs::write(&note, "six\r\n")?;
    read_until(&mut f, &win, || text("six"))?;
    // Nothing old stays beside a failure.
    f.show_about(
        &win,
        &token,
        Default::default(),
        Err(io::ErrorKind::NotFound.into()),
    );
    assert!(text("") && win.placed(DETAIL_TEXT).is_none());
    assert_eq!(win.value(DETAIL_PIXELS), "Could not read the file");

    // A file inside changes without a new time of its folder.
    let row = |size: &str| win.value(DETAIL_ROW) == format!("inner.txt\n{size}");
    choose(&mut f, &win, "folder");
    read_until(&mut f, &win, || row("1 B"))?;
    fs::write(&inner, "12345")?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    f.event(&win, Event::GalleryViewport)?;
    assert!(row("1 B") && win.placed(DETAIL_ROW).is_some());
    read_until(&mut f, &win, || row("5 B"))
}

#[test]
fn what_is_only_in_the_cloud_is_not_called_broken() -> Result<()> {
    use windows::{
        Win32::Storage::FileSystem::{FILE_ATTRIBUTE_OFFLINE, SetFileAttributesW},
        core::HSTRING,
    };
    let (sample, win, mut f) = sample("about-cloud")?;
    for name in ["folder", "b.pdf", "a.txt", "Hero.png"] {
        let path = HSTRING::from(sample.0.join(name).as_os_str());
        unsafe { SetFileAttributesW(&path, FILE_ATTRIBUTE_OFFLINE) }?;
    }
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    for name in ["b.pdf", "a.txt", "Hero.png"] {
        choose(&mut f, &win, name);
        read_until(&mut f, &win, || {
            win.value(DETAIL_PIXELS) == "Only in the cloud"
        })?;
        settle(&win, &mut f)?;
        assert_eq!(win.value(DETAIL_PIXELS), "Only in the cloud", "{name}");
        assert!(win.placed(DETAIL_PIXELS).is_some());
    }
    choose(&mut f, &win, "folder");
    read_until(&mut f, &win, || {
        win.value(DETAIL_COUNTS) == "Only in the cloud"
    })?;
    assert!(win.placed(DETAIL_COUNTS).is_some() && win.placed(DETAIL_ROW).is_none());
    Ok(())
}

/// The places of the values, of their names and of what is below them.
fn places(win: &Window) -> Vec<(u16, Option<[i32; 4]>)> {
    let ids = (INFO..TAB).chain(DETAIL_CLOSE..PICTURE);
    ids.map(|id| (id, win.placed(id))).collect()
}

#[test]
fn the_rows_of_a_folder_stay_where_they_are_while_it_is_measured() -> Result<()> {
    let (sample, win, mut f) = Sample::open("rows")?;
    let folder = sample.0.join("folder");
    for n in 0..8 {
        fs::create_dir(folder.join(format!("sub {n}")))?;
    }
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    let size = local::Size {
        bytes: 2048,
        on_disk: Some(4096),
        files: 3,
        skipped: 2,
        partial: false,
    };
    // Beside the list, and along the bottom below two panes.
    for (w, h, split) in [(1584, 960, false), (1184, 896, false), (1400, 896, true)] {
        win.resize_hidden(w, h)?;
        f.change(&win, if split { SPLIT } else { MERGE });
        choose(&mut f, &win, "a.txt");
        choose(&mut f, &win, "folder");
        f.event(&win, Event::GalleryViewport)?;
        f.event(&win, Event::Timer(ABOUT_TIMER))?;
        read_until(&mut f, &win, || win.value(DETAIL_COUNTS) == "8 folders")?;
        let waits = [INFO + 2, DETAIL_PROFILE, DETAIL_PIXELS, INFO + 4];
        assert_eq!(waits.map(|id| win.value(id)), ["Calculating…"; 4], "{w}");
        let before = places(&win);
        for answer in [
            None,
            Some(Measurement::Ready(size, SystemTime::now())),
            Some(Measurement::Unavailable),
            Some(Measurement::Busy),
        ] {
            f.stop_size(&win);
            f.pane().begin_size();
            if let Some(answer) = answer {
                f.pane_mut().finish_size(answer);
            }
            f.detail(&win);
            assert!(
                places(&win) == before,
                "{w}, answer {}",
                win.value(INFO + 2)
            );
        }
        // While the folder is measured again the last answer stays.
        f.pane_mut()
            .finish_size(Measurement::Ready(size, SystemTime::now()));
        let row = f.pane().selected();
        f.pane().begin_size_of(row);
        f.pane_mut()
            .finish_size(Measurement::Old(size, SystemTime::now()));
        f.pane().begin_size();
        f.detail(&win);
        assert!(places(&win) == before && win.value(INFO + 2) == "At least 2 KB");
        f.stop_size(&win);
        f.pane().begin_size();
        f.pane_mut().finish_size(Measurement::Stopped);
    }
    Ok(())
}

#[test]
fn a_folder_that_is_chosen_after_a_way_back_is_read_and_measured() -> Result<()> {
    let (sample, win, mut f) = Sample::open("way-back")?;
    fs::write(sample.0.join(r"folder\inner.txt"), "one")?;
    choose(&mut f, &win, "folder");
    f.stop_size(&win);
    f.read(&win, sample.0.join("folder"), Move::Open);
    let deadline = Instant::now() + Duration::from_secs(8);
    while f.pane().pending.is_some() {
        assert!(Instant::now() < deadline);
        f.ready(&win);
        std::thread::yield_now();
    }
    f.action(&win, BACK);
    while f.pane().pending.is_some() || f.size_requested() || f.reads_about(&win) {
        assert!(Instant::now() < deadline);
        f.ready(&win);
        std::thread::yield_now();
    }
    assert_eq!(names(&win, &f), ["folder"]);
    assert_eq!(win.value(INFO + 2), "3 B");
    assert_eq!(win.value(DETAIL_COUNTS), "1 file");
    Ok(())
}

/// A slow file has shown its empty places, so every row stays.
#[test]
fn the_rows_of_a_slow_file_stay_where_they_are() -> Result<()> {
    let (sample, win, mut f) = sample("slow")?;
    fs::write(sample.0.join("one.txt"), "one line")?;
    fs::write(sample.0.join("empty.txt"), "")?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    for name in ["one.txt", "empty.txt", "Dial.jpg", "Broken.png", "b.pdf"] {
        for kept in [true, false] {
            choose(&mut f, &win, "folder");
            f.about = None;
            choose(&mut f, &win, name);
            f.panel.keep_places(kept);
            let before = places(&win);
            settle(&win, &mut f)?;
            f.event(&win, Event::Timer(ABOUT_TIMER))?;
            let deadline = Instant::now() + Duration::from_secs(8);
            while f.reads_about(&win) {
                assert!(Instant::now() < deadline, "{name}");
                f.ready(&win);
                std::thread::yield_now();
            }
            let rows = |all: &[(u16, Option<[i32; 4]>)]| {
                let keys = |id| (DETAIL_KEY..PICTURE).contains(&id);
                let rows = all.iter().filter(|(id, at)| keys(*id) && at.is_some());
                rows.map(|(id, _)| win.value(*id)).collect::<Vec<_>>()
            };
            let (first, last) = (rows(&before), rows(&places(&win)));
            if kept {
                assert_eq!(first, last, "{name}");
                assert!(
                    before.contains(&(DETAIL_THUMB, win.placed(DETAIL_THUMB))),
                    "{name}"
                );
            }
            assert!(kept || !last.is_empty());
        }
    }
    Ok(())
}

#[test]
fn a_failed_measurement_keeps_the_rows_and_is_not_told_during_the_next() -> Result<()> {
    let (_sample, win, mut f) = Sample::open("measure-again")?;
    choose(&mut f, &win, "folder");
    f.stop_size(&win);
    let failed = "Unavailable";
    let has = |title: &str| (DETAIL_KEY..PICTURE).any(|id| win.value(id) == title);
    f.pane().begin_size();
    f.pane_mut().finish_size(Measurement::Unavailable);
    f.detail(&win);
    assert_eq!(win.value(INFO + 2), failed);
    assert!(has("Size") && has("Measured") && win.value(INFO + 4) == "—");
    f.pane().begin_size();
    f.detail(&win);
    assert!(win.value(INFO + 2) == "Calculating…" && has("Size"));
    f.pane_mut().finish_size(Measurement::Unavailable);
    f.change(&win, SPLIT);
    choose(&mut f, &win, "folder");
    f.pane().begin_size();
    f.pane_mut().finish_size(Measurement::Unavailable);
    for w in [1000, 1184, 1584] {
        win.resize_hidden(w, 768)?;
        f.layout(&win);
        show(&win, &mut f);
        assert_eq!(win.value(INFO + 2), failed);
        assert!(win.placed(INFO + 2).is_some(), "{w}");
    }
    Ok(())
}

#[test]
fn a_chosen_folder_shows_its_first_rows_under_the_same_head_as_a_file() -> Result<()> {
    let (sample, win, mut f) = Sample::open("inside")?;
    let folder = sample.0.join("folder");
    fs::create_dir(folder.join("sub"))?;
    for n in 0..8 {
        fs::write(folder.join(format!("{n}.png")), vec![0; 10 + n])?;
    }
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    let head = [INFO, INFO + 1, DETAIL_THUMB, DETAIL_ALL, DETAIL_KEY];
    choose(&mut f, &win, "a.txt");
    let file = head.map(|id| win.placed(id));
    choose(&mut f, &win, "folder");
    f.event(&win, Event::GalleryViewport)?;
    assert_eq!(win.value(DETAIL_COUNTS), "Reading…");
    // Three bars stand where its rows will be.
    assert!(win.placed(DETAIL_ROW + 2).is_some() && win.placed(DETAIL_ROW + 3).is_none());
    let read = |f: &mut Files| -> Result<()> {
        f.event(&win, Event::Timer(ABOUT_TIMER))?;
        let deadline = Instant::now() + Duration::from_secs(8);
        while win.value(DETAIL_COUNTS) == "Reading…" {
            assert!(Instant::now() < deadline);
            f.ready(&win);
            std::thread::yield_now();
        }
        Ok(())
    };
    read(&mut f)?;
    assert_eq!(head.map(|id| win.placed(id)), file);
    assert_eq!(win.value(DETAIL_COUNTS), "1 folder · 8 files");
    assert_eq!(win.value(DETAIL_ROW), "sub\n");
    assert_eq!(win.value(DETAIL_ROW + 5), "4.png\n14 B");
    assert_eq!(win.value(DETAIL_MORE), "3 more");
    for (w, h) in [
        (2560, 1392),
        (1584, 960),
        (1184, 896),
        (1200, 710),
        (980, 535),
        (640, 420),
    ] {
        win.resize_hidden(w, h)?;
        for name in ["folder", "a.txt", ""] {
            if name.is_empty() {
                f.pane_mut().select_one(None);
                f.pane().render_selection(&win, LIST, true);
            } else {
                choose(&mut f, &win, name);
            }
            f.layout(&win);
            if !f.metadata_visible(&win) {
                f.action(&win, DETAILS);
            }
            f.refresh_about(&win);
            if name == "folder" {
                read(&mut f)?;
            }
            let side = f.side_panel(&win).unwrap();
            let bounds = [side.x, side.y, side.x + side.w, side.y + side.h];
            inside(&win, bounds, false);
        }
    }
    win.resize_hidden(1584, 960)?;
    f.layout(&win);
    // An empty folder says so.
    choose(&mut f, &win, "a.txt");
    fs::remove_dir_all(&folder)?;
    fs::create_dir(&folder)?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    choose(&mut f, &win, "folder");
    f.event(&win, Event::GalleryViewport)?;
    read(&mut f)?;
    assert_eq!(win.value(DETAIL_COUNTS), "Empty");
    assert!(win.placed(DETAIL_ROW).is_none() && win.placed(DETAIL_MORE).is_none());
    Ok(())
}

#[test]
fn selection_changes_cancel_reads_and_cannot_reuse_another_files_picture() -> Result<()> {
    let (_sample, win, mut f) = sample("details-stale")?;
    choose(&mut f, &win, "Hero.png");
    f.event(&win, Event::GalleryViewport)?;
    let (old, value) = gallery::result(&f);
    assert!(value.is_ok());
    choose(&mut f, &win, "Dial.jpg");
    f.event(&win, Event::GalleryViewport)?;
    assert!(cancelled(&old));
    f.thumbnail_ready(&win, &old, value);
    assert_eq!(win.value(DETAIL_PIXELS), "Reading…");
    let (next, value) = gallery::result(&f);
    f.event(&win, Event::Button(DETAIL_CLOSE))?;
    assert!(!f.metadata_visible(&win));
    assert!(cancelled(&next));
    f.thumbnail_ready(&win, &next, value);
    assert_eq!(win.placed(LIST), Some([216, 157, 1358, 757]));
    assert_eq!(names(&win, &f), ["Dial.jpg"]);
    assert!((DETAIL_CLOSE..PICTURE).all(|id| win.placed(id).is_none()));
    f.event(&win, Event::Button(DETAIL_THUMB))?;
    f.event(&win, Event::Button(DETAIL_ALL))?;
    assert!(f.preview.is_none());
    settle(&win, &mut f)?;
    f.action(&win, DETAILS);
    settle(&win, &mut f)?;
    assert_eq!(win.value(DETAIL_PIXELS), "16 × 24 px, rotated 90°");
    choose(&mut f, &win, "Hero.png");
    f.event(&win, Event::GalleryViewport)?;
    let (pending, value) = gallery::result(&f);
    f.select_all_rows(&win, LIST);
    f.thumbnail_ready(&win, &pending, value);
    assert_eq!(win.value(INFO), "Selected · 7");
    assert_eq!(win.value(INFO + 1), "6 files · 1 folder");
    assert!(win.value(DETAIL_PIXELS).is_empty());
    assert!(!win.tab_stop(DETAIL_THUMB));
    assert!(!f.thumbnails.running());
    Ok(())
}

#[test]
fn a_chosen_file_waits_for_its_picture_unless_a_key_goes_past_it() {
    let work = || {
        let (_sample, win, mut f) = sample("choice").unwrap();
        win.unhide();
        win.finish_page();
        win.take_events();
        let held = || new_win::native::tasks::held(win.handle);
        choose(&mut f, &win, "Hero.png");
        assert!(held() && !f.passing);
        f.event(&win, Event::Timer(CHOICE_TIMER)).unwrap();
        // Everything is there before the page is shown.
        assert!(held());
        assert_eq!(win.value(DETAIL_PIXELS), "1 × 1 px");
        win.finish_page();
        // The next one comes too soon to be looked at, however slow the test.
        f.chosen = Some(Instant::now() + Duration::from_secs(9));
        choose(&mut f, &win, "Dial.jpg");
        assert!(held() && f.passing);
        f.refresh_thumbnails(&win);
        assert_eq!(win.value(DETAIL_PIXELS), "Reading…");
        f.event(&win, Event::Timer(CHOICE_TIMER)).unwrap();
        assert!(!f.passing && win.value(DETAIL_PIXELS).ends_with("rotated 90°"));
    };
    std::thread::spawn(move || crate::message::tests::unseen(work))
        .join()
        .unwrap();
}

#[test]
fn a_filter_keeps_the_picture_of_the_chosen_file_and_its_button_clears_it() -> Result<()> {
    let (_sample, win, mut f) = sample("details-filter")?;
    choose(&mut f, &win, "Hero.png");
    settle(&win, &mut f)?;
    assert_eq!(win.value(DETAIL_PIXELS), "1 × 1 px");
    assert!(win.placed(FIND_CLEAR).is_none());
    win.text(FIND, "hero");
    f.event(&win, Event::Change(FIND))?;
    assert!(win.placed(FIND_CLEAR).is_some());
    f.event(&win, Event::Timer(FILTER_TIMER))?;
    assert_eq!(names(&win, &f), ["Hero.png"]);
    // It is not read again.
    assert_eq!(win.value(DETAIL_PIXELS), "1 × 1 px");
    f.event(&win, Event::Button(FIND_CLEAR))?;
    assert!(win.value(FIND).is_empty() && !f.pane().filtered());
    assert!(win.placed(FIND_CLEAR).is_none());
    assert_eq!(win.value(DETAIL_PIXELS), "1 × 1 px");
    Ok(())
}

#[test]
fn the_shared_strip_tracks_only_the_active_pane_and_reuses_gallery_pixels() -> Result<()> {
    use crate::workspace::files::gallery::DetailImage;
    let (_sample, win, mut f) = sample("details-split")?;
    f.switch_view(&win, true);
    choose(&mut f, &win, "Hero.png");
    settle(&win, &mut f)?;
    let row = f.pane().selected().unwrap();
    let card = f.pane().view.thumbnail(row).unwrap();
    let DetailImage::Done(Ok(tile)) = f.detail_image(&win) else {
        panic!("missing tile")
    };
    assert!(Rc::ptr_eq(&tile.surface, &card));
    let weak = Rc::downgrade(&card);
    drop((tile, card));
    f.switch_view(&win, false);
    settle(&win, &mut f)?;
    assert!(weak.upgrade().is_some() && !f.thumbnails.running());
    f.switch_view(&win, true);
    settle(&win, &mut f)?;
    assert!(Rc::ptr_eq(
        &weak.upgrade().unwrap(),
        &f.pane().view.thumbnail(row).unwrap()
    ));
    f.switch_view(&win, false);
    f.change(&win, SPLIT);
    assert_eq!(win.placed(DETAIL_THUMB), Some([232, 886, 50, 50]));
    assert!(win.placed(DETAIL_CLOSE).is_none());
    assert_eq!(win.placed(INFO).unwrap()[0], 297);
    assert_eq!(win.placed(INFO + 2).unwrap()[0], 482);
    f.activate_pane(&win, 1);
    choose(&mut f, &win, "Dial.jpg");
    settle(&win, &mut f)?;
    assert_eq!(win.value(DETAIL_PIXELS), "16 × 24 px, rotated 90°");
    // The list of the first pane still shows the small picture.
    assert!(weak.upgrade().is_some());
    f.change(&win, SPLIT);
    f.activate_pane(&win, 0);
    f.change(&win, SPLIT);
    for n in [1, 0, 3, 2] {
        f.activate_pane(&win, n);
        settle(&win, &mut f)?;
        let name = names(&win, &f)[0].clone();
        assert_eq!(win.value(INFO), name);
        assert_eq!(
            win.value(DETAIL_PIXELS),
            if name == "Hero.png" {
                "1 × 1 px"
            } else {
                "16 × 24 px, rotated 90°"
            }
        );
        assert_eq!(win.placed(DETAIL_THUMB), Some([232, 886, 50, 50]));
    }
    for _ in 0..3 {
        f.change(&win, MERGE);
    }
    settle(&win, &mut f)?;
    assert_eq!(win.placed(DETAIL_THUMB), Some([1274, 207, 282, 282]));
    Ok(())
}

fn inside(win: &Window, bounds: [i32; 4], bottom: bool) {
    let [left, top, right, end] = bounds;
    let mut taken = Vec::new();
    for id in (INFO..TAB)
        .chain(DETAIL_CLOSE..PICTURE)
        .chain(bottom.then_some(STATUS))
    {
        let Some([x, y, w, h]) = win.placed(id) else {
            continue;
        };
        assert!(
            x >= left && y >= top && x + w <= right && y + h <= end && w > 0 && h > 0,
            "{id} at {x} {y} {w} {h} outside {bounds:?}"
        );
        for &(other, x0, y0, x1, y1) in &taken {
            assert!(
                x >= x1 || x + w <= x0 || y >= y1 || y + h <= y0,
                "{id} intersects {other} inside {bounds:?}"
            );
        }
        taken.push((id, x, y, x + w, y + h));
    }
}

#[test]
fn small_large_and_split_geometry_keeps_the_actions_and_all_fields_reachable() -> Result<()> {
    let (sample, win, mut f) = sample("details-size")?;
    let name = format!("{} 👩🏽‍💻.png", "Макет ".repeat(30));
    fs::write(sample.0.join(&name), images::tagged_png())?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    choose(&mut f, &win, &name);
    win.test_language(Language::Ukrainian);
    settle(&win, &mut f)?;
    for (w, h) in [
        (2560, 1392),
        (1584, 960),
        (1184, 896),
        (1200, 710),
        (980, 535),
        (920, 513),
        (640, 420),
    ] {
        win.resize_hidden(w, h)?;
        f.layout(&win);
        if !f.metadata_visible(&win) {
            f.action(&win, DETAILS);
        }
        settle(&win, &mut f)?;
        if w == 2560 {
            assert_eq!(win.placed(DETAIL_THUMB), Some([2136, 207, 396, 396]));
        }
        let side = f.side_panel(&win).unwrap();
        let bounds = [side.x, side.y, side.x + side.w, side.y + side.h];
        assert_eq!(
            win.placed(DETAIL_BACKING),
            side.overlay.then_some([side.x, side.y, side.w, side.h])
        );
        inside(&win, bounds, false);
        assert_eq!(win.value(INFO), name);
        let bottom = win.placed(DETAIL_ALL);
        assert!(win.tab_stop(DETAIL_CLOSE) && win.tab_stop(DETAIL_ALL));
        // The picture gives its room to the fields first.
        assert_eq!(win.placed(DETAIL_DOWN).is_some(), h <= 710, "{w}x{h}");
        if h <= 710 {
            assert!(win.tab_stop(DETAIL_DOWN));
            assert!(win.placed(INFO + 3).is_none());
            assert!(f.key_with_modifiers(&win, VK_END, DETAIL_ALL, Modifiers::default()));
            assert!(win.placed(DETAIL_LABEL).is_some());
            assert_eq!(win.placed(DETAIL_ALL), bottom);
            assert!(win.tab_stop(DETAIL_UP) && !win.tab_stop(DETAIL_DOWN));
            inside(&win, bounds, false);
            assert!(f.key_with_modifiers(&win, VK_HOME, DETAIL_ALL, Modifiers::default()));
            assert!(win.placed(INFO + 2).is_some());
        }
        assert_eq!(names(&win, &f), [name.as_str()]);
    }
    f.change(&win, SPLIT);
    for (w, h) in [
        (640, 420),
        (812, 526),
        (920, 540),
        (1000, 768),
        (1090, 768),
        (1584, 960),
        (2560, 1392),
    ] {
        win.resize_hidden(w, h)?;
        f.layout(&win);
        let a = f.area(&win);
        inside(&win, [a.x, h - 88, w - 10, h - 10], true);
        assert!(win.tab_stop(DETAIL_ALL));
        assert!(win.placed(INFO).is_some());
        assert!(win.placed(INFO + 2).is_some());
        assert_eq!(win.value(INFO), name);
        assert_eq!(win.placed(DETAIL_THUMB), Some([a.x + 16, h - 74, 50, 50]));
        // Without a choice the strip looks the same and tells the folder.
        let at = win.placed(INFO);
        f.pane_mut().select_one(None);
        f.detail(&win);
        inside(&win, [a.x, h - 88, w - 10, h - 10], true);
        assert_eq!(win.placed(DETAIL_THUMB), Some([a.x + 16, h - 74, 50, 50]));
        assert_eq!(
            win.placed(INFO).map(|r| r[..2].to_vec()),
            at.map(|r| r[..2].to_vec())
        );
        assert!(win.placed(INFO + 1).is_some() && win.placed(DETAIL_ALL).is_none());
        // All three numbers have a field, or one line has them all.
        for id in [INFO + 2, INFO + 3, INFO + 4] {
            assert_eq!(win.placed(id).is_some(), a.width >= 856, "{w}");
        }
        assert_eq!(win.value(INFO + 1) == "Папка", a.width >= 856, "{w}");
        choose(&mut f, &win, &name);
    }
    f.event(&win, Event::Button(DETAIL_ALL))?;
    let text = win.value(PROPERTIES);
    assert!(text.contains(&name) && text.contains(&*sample.0.to_string_lossy()));
    Ok(())
}

#[test]
fn metadata_rechecks_the_file_and_never_opens_an_unverified_or_hidden_source() -> Result<()> {
    let (sample, win, mut f) = sample("details-origin")?;
    let hero = sample.0.join("Hero.png");
    choose(&mut f, &win, "Hero.png");
    fs::rename(&hero, sample.0.join("old.png"))?;
    fs::write(&hero, images::PNG)?;
    settle(&win, &mut f)?;
    assert_eq!(win.value(DETAIL_PIXELS), "Could not read the file");
    assert!(win.value(DETAIL_PROFILE).is_empty());
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    settle(&win, &mut f)?;
    assert_eq!(win.value(DETAIL_PIXELS), "1 × 1 px");
    f.action(&win, DETAILS);
    choose(&mut f, &win, "Dial.jpg");
    f.event(&win, Event::GalleryViewport)?;
    assert!(!f.thumbnails.running());
    f.properties(&win);
    settle(&win, &mut f)?;
    assert!(win.value(PROPERTIES).contains("16 × 24 px, rotated 90°"));
    f.end_preview(&win);
    f.action(&win, DETAILS);
    settle(&win, &mut f)?;
    let mut listing = Listing::read(&sample.0, || false)?;
    listing.origin = new_win::files::FolderOrigin::Unverified;
    let token = f.pane_mut().begin_read();
    f.directory(&win, token, Move::Refresh, sample.0.clone(), Ok(listing));
    choose(&mut f, &win, "Hero.png");
    f.event(&win, Event::GalleryViewport)?;
    assert!(!f.thumbnails.running());
    assert_eq!(win.value(DETAIL_PIXELS), "");
    assert!(win.placed(DETAIL_PIXELS).is_none());
    assert_eq!(win.value(INFO), "Hero.png");
    Ok(())
}

#[test]
fn compact_details_do_not_reflow_the_list_or_override_the_wide_preference() -> Result<()> {
    let (_sample, win, mut f) = Sample::open("details-compact")?;
    choose(&mut f, &win, "b.pdf");
    for gallery in [false, true] {
        win.resize_hidden(1584, 960)?;
        f.layout(&win);
        assert!(f.metadata_visible(&win));
        f.switch_view(&win, gallery);
        for width in [640, 820, 1030, 1183] {
            win.resize_hidden(width, 520)?;
            f.layout(&win);
            assert!(!f.metadata_visible(&win));
            let before = win.placed(LIST).unwrap();
            f.action(&win, DETAILS);
            assert!(f.metadata_visible(&win));
            assert_eq!(win.placed(LIST), Some(before));
            assert_eq!(names(&win, &f), ["b.pdf"]);
            f.event(&win, Event::Button(DETAIL_CLOSE))?;
            assert_eq!(win.placed(LIST), Some(before));
        }
        win.resize_hidden(1184, 520)?;
        f.layout(&win);
        assert!(f.metadata_visible(&win));
        f.action(&win, DETAILS);
        win.resize_hidden(640, 520)?;
        f.layout(&win);
        f.action(&win, DETAILS);
        assert!(f.metadata_visible(&win));
        win.resize_hidden(1184, 520)?;
        f.layout(&win);
        assert!(!f.metadata_visible(&win));
        f.action(&win, DETAILS);
    }
    Ok(())
}
