use super::*;
use crate::workspace::controls::picture::{Canvas, Zoom};
use std::{rc::Rc, time::Duration};

pub(super) fn finish(f: &mut Files, win: &Window) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while f.preview_job.is_some() || f.search_job.is_some() {
        assert!(Instant::now() < deadline, "preview job did not settle");
        f.ready(win);
        std::thread::yield_now();
    }
}

pub(super) fn canvas(f: &Files) -> &Rc<Canvas> {
    let Some(Preview::Picture(s)) = &f.preview else {
        panic!("picture expected")
    };
    &s.canvas
}

pub(super) fn choose(f: &mut Files, win: &Window, name: &str) {
    let p = f.pane();
    let row = (0..p.view.len())
        .find(|&i| p.view.value(i, 0) == name)
        .unwrap();
    win.rows(f.list(), p.view.clone(), Some(row), true);
    f.select(win, f.list());
}

fn press(f: &mut Files, win: &Window, key: VIRTUAL_KEY, id: u16) {
    assert!(f.key_with_modifiers(win, key, id, Modifiers::default()));
}

#[test]
fn a_folder_opens_as_a_map_and_its_button_closes_it() -> Result<()> {
    let (sample, win, mut f) = Sample::open("picture-map")?;
    fs::write(sample.0.join("folder/small.bin"), vec![1; 3000])?;
    choose(&mut f, &win, "folder");
    press(&mut f, &win, VK_SPACE, LIST);
    finish(&mut f, &win);
    assert!(canvas(&f).mapped());
    assert!(canvas(&f).map.get().unwrap().path().ends_with("folder"));
    // A file is no neighbour of a folder.
    assert!(!win.tab_stop(PREVIEW_PREV) && !win.tab_stop(PREVIEW_NEXT));
    assert!(win.tab_stop(PREVIEW_BUTTON));
    f.event(&win, Event::Button(PREVIEW_BUTTON))?;
    assert!(f.preview.is_none());
    assert_eq!(names(&win, &f), ["folder"]);
    Ok(())
}

#[test]
fn arrows_stay_in_the_sorted_gallery_and_escape_restores_the_last_file() -> Result<()> {
    let (sample, win, mut f) = Sample::open("picture-filter")?;
    fs::write(sample.0.join("Review-1.png"), images::PNG)?;
    fs::write(sample.0.join("Review-2.jpg"), images::jpeg(Some(6)))?;
    fs::write(sample.0.join("Review-3.txt"), "outside type")?;
    fs::write(sample.0.join("ZZZ.jpg"), images::jpeg(None))?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    win.text(FIND, "review");
    f.event(&win, Event::Change(FIND))?;
    f.apply_filter(&win, KindFilter::Images);
    f.apply_sort(
        &win,
        Sort {
            column: Column::Name,
            descending: true,
        },
    );
    assert_eq!(f.pane().view.len(), 2);
    f.switch_view(&win, true);
    f.event(&win, Event::GalleryViewport)?;
    choose(&mut f, &win, "Review-2.jpg");
    press(&mut f, &win, VK_SPACE, LIST);
    finish(&mut f, &win);
    assert_eq!(canvas(&f).name, "Review-2.jpg");
    assert!(win.value(PICTURE).contains("16 × 24 px"));
    assert!(win.tab_stop(PICTURE) && win.tab_stop(PREVIEW_NEXT));
    assert!(!win.tab_stop(PREVIEW_PREV));
    assert_eq!(win.placed(PICTURE), Some([0, 54, 1584, 906]));
    for id in [
        LIST,
        FIND,
        ADDRESS,
        GALLERY,
        INFO,
        STATUS,
        PREVIEW,
        PIC_DETAILS,
    ] {
        assert_eq!(win.placed(id), None, "control {id}");
    }
    let previous = Rc::downgrade(canvas(&f));
    f.event(&win, Event::Button(PIC_FIT))?;
    assert_eq!(canvas(&f).zoom.get(), Zoom::ACTUAL);
    press(&mut f, &win, VK_LEFT, PIC_FIT);
    assert_eq!(canvas(&f).zoom.get(), Zoom::ACTUAL);
    press(&mut f, &win, VK_RIGHT, PIC_FIT);
    assert!(previous.upgrade().is_none());
    finish(&mut f, &win);
    assert!(win.tab_stop(PREVIEW_PREV) && !win.tab_stop(PREVIEW_NEXT));
    assert_eq!(canvas(&f).name, "Review-1.png");
    assert_eq!(canvas(&f).zoom.get(), Zoom::Fit);
    let current = Rc::downgrade(canvas(&f));
    press(&mut f, &win, VK_RIGHT, PICTURE);
    assert!(f.preview_job.is_none());
    press(&mut f, &win, VK_ESCAPE, PICTURE);
    assert!(current.upgrade().is_none());
    assert!(f.pane().gallery && win.tab_stop(LIST));
    assert_eq!(names(&win, &f), ["Review-1.png"]);
    assert_eq!(f.pane().filter, "review");
    assert_eq!(f.pane().kind, KindFilter::Images);
    assert_eq!(win.value(FIND), "review");
    assert!((PICTURE..PIC_END).all(|id| win.placed(id).is_none()));
    Ok(())
}

#[test]
fn changing_files_discards_old_pixels_and_malformed_data_never_opens_a_handler() -> Result<()> {
    let (sample, win, mut f) = Sample::open("picture-race")?;
    let path = sample.0.join("d.png");
    fs::write(&path, images::PNG)?;
    fs::write(sample.0.join("e.jpg"), b"not a jpeg")?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    choose(&mut f, &win, "d.png");
    f.preview(&win);
    let token = f.preview_job.clone().unwrap();
    f.step_preview(&win, false);
    assert!(cancelled(&token));
    assert!(Arc::ptr_eq(f.preview_job.as_ref().unwrap(), &token));
    finish(&mut f, &win);
    assert_eq!(win.value(PREVIEW), "ccc");
    assert!(!canvas(&f).shown());
    f.step_preview(&win, true);
    finish(&mut f, &win);
    assert_eq!(canvas(&f).name, "d.png");
    f.event(&win, Event::Button(PREVIEW_NEXT))?;
    finish(&mut f, &win);
    assert!(win.value(PICTURE).contains("Image unavailable"));
    assert!(!canvas(&f).shown() && !f.launching);
    fs::rename(&path, sample.0.join("prior.png"))?;
    fs::write(&path, images::PNG)?;
    f.step_preview(&win, false);
    finish(&mut f, &win);
    assert_eq!(names(&win, &f), ["d.png"]);
    assert!(win.value(PICTURE).contains("F5"));
    assert!(!canvas(&f).shown());
    f.end_preview(&win);
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    choose(&mut f, &win, "d.png");
    f.preview(&win);
    f.end_preview(&win);
    finish(&mut f, &win);
    assert!(f.preview.is_none() && !win.tab_stop(PICTURE));
    Ok(())
}

#[test]
fn closing_after_a_resize_must_reveal_the_last_previewed_file_in_both_views() -> Result<()> {
    use crate::workspace::controls::row_bounds;
    use windows::Win32::{Foundation::RECT, UI::WindowsAndMessaging::GetClientRect};
    let (sample, win, mut f) = Sample::open("picture-scroll")?;
    for n in 0..120 {
        fs::write(sample.0.join(format!("item-{n:03}.txt")), b"test")?;
    }
    fs::write(sample.0.join("item-042a.png"), images::PNG)?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    for (gallery, steps) in [(false, 0), (false, 43), (true, 0), (true, 43)] {
        win.resize_hidden(1584, 960)?;
        f.layout(&win);
        f.switch_view(&win, gallery);
        choose(
            &mut f,
            &win,
            if steps == 0 {
                "item-015.txt"
            } else {
                "item-000.txt"
            },
        );
        f.preview(&win);
        for _ in 0..steps {
            f.step_preview(&win, true);
        }
        finish(&mut f, &win);
        if steps == 0 {
            assert_eq!(win.value(PREVIEW), "test");
        } else {
            assert_eq!(canvas(&f).name, "item-042a.png");
        }
        win.resize_hidden(640, 420)?;
        f.event(&win, Event::Layout)?;
        f.end_preview(&win);
        let list = win.child(LIST);
        let mut client = RECT::default();
        unsafe { GetClientRect(list, &mut client)? };
        let row = row_bounds(list, f.pane().selected().unwrap()).unwrap();
        assert_eq!(win.selection(LIST), f.pane().selected());
        assert!(
            row.top >= 0 && row.bottom <= client.bottom,
            "gallery {gallery}, {row:?} outside {client:?}"
        );
    }
    Ok(())
}

#[test]
fn compact_details_do_not_cover_zoom_buttons_and_split_panes_recover() -> Result<()> {
    let (sample, win, mut f) = Sample::open("picture-compact")?;
    fs::write(sample.0.join("image.png"), images::PNG)?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    f.change(&win, SPLIT);
    f.activate_pane(&win, 1);
    choose(&mut f, &win, "image.png");
    f.preview(&win);
    finish(&mut f, &win);
    for size in [
        (640, 420),
        (820, 560),
        (831, 500),
        (832, 500),
        (1584, 960),
        (720, 500),
    ] {
        win.resize_hidden(size.0, size.1)?;
        f.event(&win, Event::Layout)?;
        let compact = size.0 < 832;
        assert_eq!(win.tab_stop(PIC_DETAILS), compact);
        assert!(win.tab_stop(PIC_OPEN));
        for id in [PIC_WITH, PIC_USAGE] {
            assert_eq!(win.tab_stop(id), !compact, "{id} in {size:?}");
        }
        // A low card has no room for all four, and both have keys.
        for id in [PIC_COPY, PIC_ROUTE] {
            assert_eq!(win.tab_stop(id), size.1 > 900, "{id} in {size:?}");
        }
        assert!(!win.tab_stop(LIST) && !win.tab_stop(LIST + 1));
        assert!(win.tab_stop(PIC_FIT) && win.tab_stop(PIC_PLUS));
        let [left, _, width, _] = win.placed(PIC_FIT).unwrap();
        assert!(left + width <= win.placed(PIC_PLUS).unwrap()[0]);
        if compact {
            f.event(&win, Event::Button(PIC_DETAILS))?;
            assert!(!canvas(&f).layout.get().image_visible());
            assert!((PIC_MINUS..=PIC_PLUS).all(|id| win.placed(id).is_none()));
            assert!(win.placed(PIC_LEFT).is_none() && win.placed(PIC_GRAB).is_none());
            let [x, y, width, _] = win.placed(PIC_WITH).unwrap();
            let [next, same, ..] = win.placed(PIC_USAGE).unwrap();
            assert!(x + width <= next && y == same);
            let [_, y, _, height] = win.placed(PIC_ROUTE).unwrap();
            let card = canvas(&f).layout.get();
            assert!(y + height < card.y + card.height);
            f.event(&win, Event::Button(PIC_DETAILS))?;
        }
    }
    f.event(&win, Event::Button(PREVIEW_BUTTON))?;
    assert_eq!(f.list(), LIST + 1);
    assert_eq!(names(&win, &f), ["image.png"]);
    assert!(win.tab_stop(LIST + 1));
    assert!(f.preview.is_none());
    Ok(())
}

#[test]
fn a_picture_turns_and_names_its_place_among_the_files() -> Result<()> {
    let (sample, win, mut f) = Sample::open("picture-turn")?;
    fs::write(sample.0.join("wide.jpg"), images::jpeg(None))?;
    fs::write(sample.0.join("x.txt"), "test")?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    choose(&mut f, &win, "wide.jpg");
    f.preview(&win);
    finish(&mut f, &win);
    let files = (0..f.pane().view.len()).filter(|&row| !f.pane().view.entry(row).unwrap().folder);
    let count = files.count();
    let place = canvas(&f).place();
    assert!(place.ends_with(&format!(" / {count}")), "{place}");
    f.step_preview(&win, true);
    finish(&mut f, &win);
    assert_ne!(canvas(&f).place(), place);
    f.step_preview(&win, false);
    finish(&mut f, &win);
    assert_eq!(canvas(&f).place(), place);
    let size = |f: &Files| (canvas(f).view().width, canvas(f).view().height);
    let first = size(&f);
    assert_ne!(first.0, first.1);
    let press = |f: &mut Files, shift| {
        let mods = Modifiers {
            shift,
            ..Default::default()
        };
        f.key_with_modifiers(&win, VK_R, PICTURE, mods);
    };
    press(&mut f, false);
    assert_eq!(size(&f), (first.1, first.0));
    press(&mut f, true);
    assert_eq!(size(&f), first);
    // Each colour has a button, and none stays behind on a text.
    let colors = canvas(&f).colors().len();
    let shown = |win: &Window| {
        (PIC_COLOR..PIC_COLOR_END)
            .filter(|&id| win.tab_stop(id))
            .count()
    };
    assert!(colors > 0 && shown(&win) == colors);
    f.end_preview(&win);
    choose(&mut f, &win, "x.txt");
    f.preview(&win);
    finish(&mut f, &win);
    assert!(canvas(&f).text() && shown(&win) == 0);
    Ok(())
}

#[test]
fn picture_actions_cannot_redirect_failures_or_target_a_replacement() -> Result<()> {
    use shell::FileOpen;
    let (sample, win, mut f) = Sample::open("picture-chooser")?;
    let file = sample.0.join("photo.png");
    let next = sample.0.join("poster.png");
    fs::write(&file, images::PNG)?;
    fs::write(&next, images::PNG)?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    choose(&mut f, &win, "photo.png");
    f.preview(&win);
    finish(&mut f, &win);
    let receive = |f: &Files| {
        let Reply::PictureAction(token, result) =
            f.jobs.inbox.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("expected command result")
        };
        (token, result)
    };
    f.picture_action(&win, PIC_OPEN, move |item| {
        assert_eq!(item.path(), file);
        FileOpen::Cancelled
    });
    assert!(!win.tab_stop(PIC_OPEN) && !win.tab_stop(PIC_USAGE));
    let unexpected = |_: &Item| panic!("an unverified operation started");
    f.picture_action(&win, PIC_USAGE, unexpected);
    let (token, result) = receive(&f);
    assert_eq!(result, FileOpen::Cancelled);
    f.picture_action_ready(&win, token, result);
    assert!(canvas(&f).notice.get().is_none() && win.tab_stop(PIC_OPEN));
    f.picture_action(&win, PIC_USAGE, |_| FileOpen::Failed);
    let (token, result) = receive(&f);
    f.step_preview(&win, true);
    finish(&mut f, &win);
    assert!(cancelled(&token));
    f.picture_action_ready(&win, token, result);
    assert_eq!(canvas(&f).name, "poster.png");
    assert!(canvas(&f).notice.get().is_none() && win.tab_stop(PIC_USAGE));
    fs::rename(&next, sample.0.join("old.png"))?;
    fs::write(&next, images::PNG)?;
    f.picture_action(&win, PIC_OPEN, unexpected);
    let (token, result) = receive(&f);
    assert!(matches!(result, FileOpen::Unavailable(_)));
    f.picture_action_ready(&win, token, result);
    assert!(canvas(&f).notice.get().unwrap().0.contains("F5"));
    assert_eq!(names(&win, &f), ["poster.png"]);
    Ok(())
}

#[test]
fn nested_image_uses_the_search_result_identity_and_closes_on_scope_change() -> Result<()> {
    let (sample, win, mut f) = Sample::open("picture-nested")?;
    fs::write(
        sample.0.join("folder").join("inner.jpg"),
        images::jpeg(None),
    )?;
    f.search_store = Some(new_win::start::scope::Store(sample.0.join("profile")));
    f.toggle_search(&win);
    win.text(FIND, "inner");
    f.event(&win, Event::Change(FIND))?;
    f.event(&win, Event::Timer(FILTER_TIMER))?;
    finish(&mut f, &win);
    choose(&mut f, &win, r"folder\inner.jpg");
    f.preview(&win);
    finish(&mut f, &win);
    assert_eq!(canvas(&f).name, "inner.jpg");
    assert!(!win.tab_stop(PREVIEW_NEXT) && !win.tab_stop(PREVIEW_PREV));
    let old = Rc::downgrade(canvas(&f));
    f.event(&win, Event::LocationsChanged)?;
    assert!(!f.pane().depth.active() && f.preview.is_none());
    assert!(old.upgrade().is_none());
    assert!(!win.tab_stop(PICTURE));
    Ok(())
}

#[test]
fn a_moving_picture_changes_only_its_own_place() -> Result<()> {
    use windows::Win32::{
        Foundation::*,
        Graphics::Gdi::IntersectClipRect,
        UI::{Controls::DRAWITEMSTRUCT, WindowsAndMessaging::*},
    };
    let (sample, win, mut f) = Sample::open("picture-film")?;
    let film = [([0, 0, 40, 30], 1, 1, 1), ([10, 10, 20, 10], 2, 1, 1)];
    fs::write(sample.0.join("film.gif"), images::gif((40, 30), &film))?;
    fs::write(
        sample.0.join("still.gif"),
        images::gif((40, 30), &film[..1]),
    )?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    choose(&mut f, &win, "film.gif");
    f.preview(&win);
    finish(&mut f, &win);
    let child = win.child(PICTURE);
    let mut client = RECT::default();
    unsafe { GetClientRect(child, &mut client)? };
    let draw = |surface: &crate::surface::Surface| {
        let info = DRAWITEMSTRUCT {
            CtlType: windows::Win32::UI::Controls::ODT_BUTTON,
            CtlID: PICTURE.into(),
            hwndItem: child,
            hDC: surface.destination(),
            rcItem: client,
            ..Default::default()
        };
        let (w, l) = (WPARAM(PICTURE.into()), LPARAM(&raw const info as isize));
        unsafe { SendMessageW(win.handle, WM_DRAWITEM, Some(w), Some(l)) };
        crate::ink::settle(surface.destination());
    };
    let surface = || crate::surface::Surface::new(client.right, client.bottom).unwrap();
    // The card without its head, which has a small copy of the picture.
    let body = |surface: &crate::surface::Surface| {
        let (pixels, w, _) = surface.pixels();
        pixels[w as usize * 90..].to_vec()
    };
    let green = |f: &Files| {
        let dib = canvas(f).dib().unwrap();
        dib[40..].as_chunks::<4>().0.contains(&[0, 255, 0, 255])
    };
    let next = |f: &mut Files, wanted: bool| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while green(f) != wanted {
            assert!(Instant::now() < deadline, "the picture stays");
            std::thread::sleep(Duration::from_millis(5));
            f.event(&win, Event::Timer(FILM_TIMER)).unwrap();
        }
    };
    let kept = surface();
    draw(&kept);
    let first = body(&kept);
    f.play_film(&win);
    next(&mut f, true);
    let area = canvas(&f).image_area();
    let dc = kept.destination();
    unsafe { IntersectClipRect(dc, area.left, area.top, area.right, area.bottom) };
    draw(&kept);
    let whole = surface();
    draw(&whole);
    assert!(
        body(&kept) == body(&whole),
        "the film differs from the card"
    );
    assert!(first != body(&kept));
    // It goes on when it was turned.
    f.event(&win, Event::Button(PIC_RIGHT))?;
    assert_eq!((canvas(&f).view().width, green(&f)), (30, true));
    next(&mut f, false);
    assert_eq!(canvas(&f).view().width, 30);
    next(&mut f, true);
    // The other file has one picture, and the thread of the first one ends.
    f.step_preview(&win, true);
    finish(&mut f, &win);
    assert_eq!(canvas(&f).name, "still.gif");
    f.play_film(&win);
    f.event(&win, Event::Timer(FILM_TIMER))?;
    assert!(!green(&f));
    Ok(())
}
