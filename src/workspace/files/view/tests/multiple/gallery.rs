use super::*;
use crate::workspace::controls::{gallery::grid, row_bounds};
use new_win::native::local::image::Thumbnail;
use windows::Win32::Foundation::RECT;

pub(super) fn result(f: &Files) -> (Token, io::Result<Thumbnail>) {
    let reply = f
        .jobs
        .inbox
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    let Reply::Thumbnail(token, bitmap) = reply else {
        panic!("expected thumbnail")
    };
    (token, bitmap)
}

/// A file takes the first row from the folder, which would ask for a cover.
fn only_files(sample: &Sample) -> Result<()> {
    fs::remove_dir_all(sample.0.join("folder"))?;
    fs::rename(sample.0.join("b.pdf"), sample.0.join("b.doc"))?;
    Ok(fs::write(sample.0.join("!.txt"), "first")?)
}

#[test]
fn split_galleries_release_hidden_surfaces_and_do_not_adopt_a_previous_tab_reply() -> Result<()> {
    let (sample, win, mut f) = Sample::open("gallery-owners")?;
    only_files(&sample)?;
    fs::write(sample.0.join("00.jpg"), images::jpeg(Some(6)))?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    f.switch_view(&win, true);
    f.change(&win, SPLIT);
    f.change(&win, SPLIT);
    f.activate_pane(&win, 2);
    f.change(&win, SPLIT);
    f.event(&win, Event::GalleryViewport)?;
    let views: Vec<_> = f.tab().panes.iter().map(|p| p.view.clone()).collect();
    assert_eq!(views.len(), 4);
    for _ in &views {
        let (token, value) = result(&f);
        assert!(value.is_ok());
        f.thumbnail_ready(&win, &token, value);
    }
    assert!(!f.thumbnails.running());
    assert!(views.iter().all(|v| v.thumbnail(1).is_some()));
    f.action(&win, ZOOM);
    for (n, v) in views.iter().enumerate() {
        if n != 2 {
            assert!(v.thumbnail(1).is_none());
        }
    }
    f.action(&win, ZOOM);
    let (token, value) = result(&f);
    let other = f.pane().duplicate();
    f.tabs.push(Tab::new(other));
    f.change(&win, NEXT_TAB);
    assert_eq!(f.active, 1);
    assert!(views.iter().all(|v| v.thumbnail(1).is_none()));
    assert!(cancelled(&token));
    f.thumbnail_ready(&win, &token, value);
    assert!(f.pane().view.thumbnail(1).is_none());
    let (token, value) = result(&f);
    assert!(value.is_ok());
    f.thumbnail_ready(&win, &token, value);
    assert!(f.pane().view.thumbnail(1).is_some());
    assert!(views.iter().all(|v| v.thumbnail(1).is_none()));
    // The list replaces the card with a small picture of its own.
    f.switch_view(&win, false);
    drain(&mut f, &win);
    assert!(f.pane().view.thumbnail(1).is_some());
    assert!(views.iter().all(|v| v.thumbnail(1).is_none()));
    Ok(())
}

#[test]
fn a_program_shows_its_own_icon_once_it_was_read_in_the_background() -> Result<()> {
    let (sample, win, mut f) = Sample::open("signs")?;
    let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
    fs::copy(system.join("regedit.exe"), sample.0.join("00.exe"))?;
    fs::write(sample.0.join("01.exe"), "not a program")?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    drain(&mut f, &win);
    let view = f.pane().view.clone();
    let row = |name: &str| {
        let named = |&n: &usize| view.entry(n).is_some_and(|e| e.name == name);
        (0..view.len()).find(named).unwrap()
    };
    let (own, plain) = (row("00.exe"), row("01.exe"));
    f.signs.on = true;
    f.event(&win, Event::GalleryViewport)?;
    // The rows are there at once with their line icons.
    assert!(view.sign(own, false).is_none() && view.icon(own).is_some());
    let wait = std::time::Duration::from_secs(5);
    let Ok(Reply::Signs(side, answer)) = f.jobs.inbox.recv_timeout(wait) else {
        panic!("expected icons")
    };
    f.signs_ready(&win, side, answer);
    assert!(view.sign(own, false).is_some() && view.sign(own, true).is_some());
    assert!(view.sign(plain, false).is_none());
    // Neither of them is read again.
    f.event(&win, Event::GalleryViewport)?;
    assert!(f.jobs.inbox.try_recv().is_err());
    Ok(())
}

#[test]
fn thumbnails_follow_the_viewport_skip_failed_images_and_leave_selection_alone() -> Result<()> {
    let (sample, win, mut f) = Sample::open("gallery-load")?;
    fs::write(sample.0.join("00-bad.png"), b"not an image")?;
    for n in 0..75 {
        fs::write(sample.0.join(format!("pic{n:03}.png")), images::PNG)?;
    }
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    let list = win.child(LIST);
    f.pane_mut().select_one(Some(1));
    f.pane().render_selection(&win, LIST, true);
    let before = Selection::read(list);
    f.switch_view(&win, true);
    f.event(&win, Event::GalleryViewport)?;
    let (bad, value) = result(&f);
    assert!(value.is_err());
    f.thumbnail_ready(&win, &bad, value);
    for _ in 0..100 {
        f.event(&win, Event::GalleryViewport)?;
    }
    let (early, value) = result(&f);
    assert!(value.is_ok() && !cancelled(&early));
    win.restore_first_row(LIST, 36);
    f.event(&win, Event::GalleryViewport)?;
    assert!(cancelled(&early));
    f.thumbnail_ready(&win, &early, value);
    let view = f.pane().view.clone();
    let visible = grid(list).unwrap().viewport(list, view.len());
    assert!(visible.contains(&36) && !visible.contains(&5));
    let mut completed = 0;
    while f.thumbnails.running() {
        assert!(completed < visible.len());
        let (token, value) = result(&f);
        assert!(value.is_ok());
        f.thumbnail_ready(&win, &token, value);
        completed += 1;
    }
    assert_eq!(completed, visible.len());
    for row in 0..view.len() {
        assert_eq!(view.thumbnail(row).is_some(), visible.contains(&row));
    }
    let dest = crate::surface::Surface::new(20, 20).unwrap();
    let r = RECT {
        right: 20,
        bottom: 20,
        ..Default::default()
    };
    assert!(view.thumbnail(36).unwrap().blend_fit(dest.destination(), r));
    assert_eq!(dest.sample(10, 10) & 0xffffff, 0x800000);
    assert_eq!(Selection::read(list), before);
    f.switch_view(&win, false);
    drain(&mut f, &win);
    let first = win.first_row(LIST);
    let shown = first..first + win.full_rows(LIST) + 1;
    assert!(view.thumbnail(first + 5).is_some());
    assert!((0..view.len()).all(|i| view.thumbnail(i).is_none() || shown.contains(&i)));
    Ok(())
}

#[test]
fn thumbnail_from_previous_listing_cannot_appear_after_refresh_or_toggle() -> Result<()> {
    let (sample, win, mut f) = Sample::open("gallery-stale")?;
    only_files(&sample)?;
    let path = sample.0.join("00.png");
    fs::write(&path, images::PNG)?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    f.switch_view(&win, true);
    f.event(&win, Event::GalleryViewport)?;
    let old = f.pane().view.clone();
    let (token, value) = result(&f);
    assert!(value.is_ok());
    fs::write(&path, b"broken")?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    assert!(!std::rc::Rc::ptr_eq(&old, &f.pane().view));
    assert!(cancelled(&token));
    f.thumbnail_ready(&win, &token, value);
    let (new, value) = result(&f);
    assert!(value.is_err());
    f.thumbnail_ready(&win, &new, value);
    for _ in 0..10 {
        f.event(&win, Event::GalleryViewport)?;
        assert!(!f.thumbnails.running());
    }
    assert!(f.pane().view.thumbnail(1).is_none());
    assert!(old.thumbnail(1).is_none());
    fs::write(&path, images::PNG)?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    f.event(&win, Event::GalleryViewport)?;
    let (token, value) = result(&f);
    assert!(value.is_ok());
    f.switch_view(&win, false);
    assert!(cancelled(&token));
    f.thumbnail_ready(&win, &token, value);
    assert!(f.pane().view.thumbnail(1).is_none());
    drain(&mut f, &win);
    assert!(f.pane().view.thumbnail(1).is_some());
    Ok(())
}

pub(super) fn drain(f: &mut Files, win: &Window) {
    f.refresh_thumbnails(win);
    while f.thumbnails.running() {
        let (token, value) = result(f);
        f.thumbnail_ready(win, &token, value);
    }
}

fn view(win: &Window, id: u16) -> u32 {
    send(win.child(id), LVM_GETVIEW, 0, 0) as u32
}

#[test]
fn gallery_is_a_presentation_only_and_preserves_native_group_and_anchors() -> Result<()> {
    let (_sample, win, mut f) = Sample::open("gallery")?;
    let list = win.child(LIST);
    let selection = Selection {
        rows: vec![0, 2],
        focus: Some(1),
        mark: Some(2),
    };
    f.pane_mut().set_selection(selection.clone());
    f.pane().render_table(&win, LIST);
    assert_eq!(view(&win, LIST), LV_VIEW_DETAILS);
    assert!(win.tab_stop(GALLERY));
    let source = f.pane().view.clone();
    let saved = f.tab().snapshot();
    f.event(&win, Event::Button(GALLERY))?;
    assert!(f.pane().gallery);
    assert!(!f.tab().unchanged(&saved));
    // Another press on the chosen view changes nothing.
    f.event(&win, Event::Button(GALLERY))?;
    assert!(f.pane().gallery);
    assert!(std::rc::Rc::ptr_eq(&source, &f.pane().view));
    assert!(grid(list).is_some());
    assert_eq!(view(&win, LIST), LV_VIEW_ICON);
    assert_eq!(f.pane().kind, KindFilter::All);
    assert_eq!(f.pane().view.len(), 4);
    assert_eq!(names(&win, &f), ["folder", "b.pdf"]);
    assert_eq!(Selection::read(list), selection);
    let first = row_bounds(list, 0).unwrap();
    // Windows paints a changed item inside these bounds only.
    let card = grid(list).unwrap().target(first);
    assert!(
        card.top >= first.top && card.bottom <= first.bottom,
        "{card:?} {first:?}"
    );
    let second = row_bounds(list, 1).unwrap();
    assert!(first.right <= second.left && first.top == second.top);
    assert!(row_bounds(list, 3).unwrap().top >= first.bottom);
    f.change(&win, SPLIT);
    for id in [LIST, LIST + 1] {
        assert_eq!(view(&win, id), LV_VIEW_ICON);
        assert_eq!(Selection::read(win.child(id)), selection);
    }
    f.activate_pane(&win, 1);
    let mods = Modifiers {
        ctrl: true,
        alt: false,
        shift: true,
    };
    assert!(f.key_with_modifiers(&win, VK_6, LIST + 1, mods));
    assert_eq!(view(&win, LIST), LV_VIEW_ICON);
    assert_eq!(view(&win, LIST + 1), LV_VIEW_DETAILS);
    assert_eq!(names(&win, &f), ["folder", "b.pdf"]);
    f.select_all_rows(&win, LIST + 1);
    assert_eq!(count(&win, LIST), 2);
    assert_eq!(count(&win, LIST + 1), 4);
    assert!(f.key_with_modifiers(&win, VK_2, LIST + 1, mods));
    assert_eq!(view(&win, LIST + 1), LV_VIEW_ICON);
    assert_eq!(count(&win, LIST + 1), 4);
    f.switch_view(&win, false);
    f.activate_pane(&win, 0);
    f.change(&win, MERGE);
    assert_eq!(view(&win, LIST), LV_VIEW_DETAILS);
    assert_eq!(count(&win, LIST), 4);
    Ok(())
}

#[test]
fn gallery_scrolls_by_icon_rows_and_resizes_without_reassigning_focus() -> Result<()> {
    let (sample, win, mut f) = Sample::open("gallery-scroll")?;
    for n in 0..180 {
        fs::write(sample.0.join(format!("picture-{n:03}.dat")), [])?;
    }
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    let list = win.child(LIST);
    f.pane_mut().select_one(Some(102));
    f.pane().render_selection(&win, LIST, true);
    assert!(win.first_row(LIST) > 0);
    f.switch_view(&win, true);
    assert_eq!(view(&win, LIST), LV_VIEW_ICON);
    assert_eq!(count(&win, LIST), 1);
    assert_eq!(win.selection(LIST), Some(102));
    assert!(win.full_rows(LIST) < 20);
    assert!(row_bounds(list, 102).unwrap().top >= 0);
    assert!(row_bounds(list, 102).unwrap().bottom <= win.px(757));
    for row in [63, 117, 15, 159, 0] {
        win.restore_first_row(LIST, row);
        let r = row_bounds(list, row).unwrap();
        assert_eq!(r.top, 0);
        assert_eq!(win.first_row(LIST), row);
    }
    win.restore_first_row(LIST, 102);
    for (w, h) in [(890, 600), (1584, 960), (836, 515), (1280, 720)] {
        win.resize_hidden(w, h)?;
        f.layout(&win);
        let top = win.first_row(LIST);
        assert!(top.abs_diff(102) < 5, "{w}x{h}, top {top}");
        assert_eq!(win.selection(LIST), Some(102));
    }
    f.switch_view(&win, false);
    assert_eq!(view(&win, LIST), LV_VIEW_DETAILS);
    assert_eq!(win.selection(LIST), Some(102));
    assert!(win.first_row(LIST).abs_diff(102) < 5);
    Ok(())
}

#[test]
fn gallery_never_changes_a_filter_and_empty_or_home_keeps_normal_controls() -> Result<()> {
    let (_sample, win, mut f) = Sample::open("gallery-filter")?;
    f.switch_view(&win, true);
    win.text(FIND, ".txt");
    f.event(&win, Event::Change(FIND))?;
    f.finish_filter(&win);
    f.select_all_rows(&win, LIST);
    assert_eq!(names(&win, &f), ["a.txt", "c.TXT"]);
    assert_eq!(view(&win, LIST), LV_VIEW_ICON);
    win.text(FIND, "missing");
    f.event(&win, Event::Change(FIND))?;
    f.finish_filter(&win);
    assert!(win.placed(EMPTY_TITLE).is_some());
    assert_eq!(view(&win, LIST), LV_VIEW_DETAILS);
    f.clear_filter(&win);
    assert_eq!(view(&win, LIST), LV_VIEW_ICON);
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    assert_eq!(view(&win, LIST), LV_VIEW_ICON);
    f.visit_page(&win, Move::Open, CollectionPage::Home);
    assert!(win.placed(GALLERY).is_none());
    f.change(&win, SPLIT);
    assert_eq!(view(&win, LIST), LV_VIEW_DETAILS);
    f.action(&win, BACK);
    // Home can also post results for the saved locations and volume space.
    // Drain the real queue until navigation commits, regardless of delivery order.
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while f.pane().pending.is_some() {
        assert!(Instant::now() < deadline);
        f.ready(&win);
        std::thread::yield_now();
    }
    assert!(f.pane().ready() && !f.pane().is_page());
    assert_eq!(view(&win, LIST), LV_VIEW_ICON);
    assert_eq!(view(&win, LIST + 1), LV_VIEW_DETAILS);
    Ok(())
}

#[test]
fn marquee_geometry_matches_native_slots_at_the_end_of_a_hundred_thousand_items() -> Result<()> {
    use crate::workspace::controls::{self, gallery::Slots};
    use windows::Win32::Foundation::POINT;
    struct Virtual;
    impl Rows for Virtual {
        fn len(&self) -> usize {
            100_000
        }
        fn multiple(&self) -> bool {
            true
        }
        fn value(&self, n: usize, _: usize) -> String {
            format!("row-{n}")
        }
    }
    let (win, mut f) = fixture()?;
    let list = win.child(LIST);
    let rows = std::rc::Rc::new(Virtual);
    controls::table(list, LIST, rows, &Selection::default(), false);
    let usual = Some(controls::gallery::USUAL);
    for (w, h) in [(620, 217), (1040, 757), (1842, 1016), (430, 320)] {
        let shape = [w, h, controls::gallery::ABOVE];
        controls::gallery::configure(list, LIST, usual, shape, win.dpi());
        win.place(LIST, 0, 0, w - 20, h - 8);
        let g = grid(list).unwrap();
        for n in [0, 53, 89_800, 99_999, 22_120, 8] {
            win.reveal_row(LIST, n);
            let r = row_bounds(list, n).unwrap();
            let slots = Slots::read(list, g).unwrap();
            let pt = POINT {
                x: (r.left + r.right) / 2,
                y: r.top + g.edge() as i32 / 2,
            };
            assert_eq!(
                slots.hit(pt),
                Some(n),
                "{w} x {h} {n} {r:?}, {:?}",
                slots.origin()
            );
            assert_eq!(
                slots.hit(POINT {
                    x: r.right - 1,
                    ..pt
                }),
                None
            );
        }
    }
    f.layout(&win);
    Ok(())
}

#[test]
fn the_slider_changes_the_tiles_and_keeps_their_pictures_and_the_selection() -> Result<()> {
    let (sample, win, mut f) = Sample::open("gallery-size")?;
    fs::write(sample.0.join("00.jpg"), images::jpeg(Some(6)))?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    assert!(win.placed(TILE_SIZE).is_none());
    f.switch_view(&win, true);
    assert!(
        [SMALLER, TILE_SIZE, LARGER]
            .map(|id| win.placed(id))
            .iter()
            .all(Option::is_some)
    );
    assert!(win.placed(FREE).is_none());
    f.event(&win, Event::GalleryViewport)?;
    let (token, value) = result(&f);
    f.thumbnail_ready(&win, &token, value);
    assert!(f.pane().view.thumbnail(1).is_some());

    let list = win.child(LIST);
    let selection = Selection::read(list);
    let usual = grid(list).unwrap();
    f.event(&win, Event::Button(SMALLER))?;
    let small = grid(list).unwrap();
    assert!(small.edge() < usual.edge());
    assert_eq!(Selection::read(list), selection);
    // The old picture is on show until the one of the new size is read.
    f.event(&win, Event::GalleryViewport)?;
    assert!(f.pane().view.thumbnail(1).is_some());

    let plain = Modifiers::default();
    assert!(f.key_with_modifiers(&win, VK_HOME, TILE_SIZE, plain));
    assert!(grid(list).unwrap().edge() < small.edge());
    assert!(!win.tab_stop(SMALLER) && win.tab_stop(LARGER));
    assert!(f.key_with_modifiers(&win, VK_END, TILE_SIZE, plain));
    assert!(grid(list).unwrap().edge() >= usual.edge());
    assert!(win.tab_stop(SMALLER) && !win.tab_stop(LARGER));
    f.switch_view(&win, false);
    assert!(win.placed(TILE_SIZE).is_none());
    Ok(())
}

#[test]
fn a_folder_of_the_gallery_shows_its_first_picture_and_keeps_it_while_it_changes() -> Result<()> {
    let (sample, win, mut f) = Sample::open("covers")?;
    let album = sample.0.join("00-album");
    fs::create_dir(&album)?;
    let picture = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><rect width="200" height="200" fill="#ff0000"/></svg>"##;
    fs::write(album.join("1.svg"), picture)?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    drain(&mut f, &win);
    let row = |f: &Files| {
        let view = &f.pane().view;
        let named = |&n: &usize| view.entry(n).is_some_and(|e| e.name == "00-album");
        (0..view.len()).find(named).unwrap()
    };
    assert!(f.pane().view.cover(row(&f)).is_none());
    f.switch_view(&win, true);
    f.event(&win, Event::GalleryViewport)?;
    drain(&mut f, &win);
    let shown = f.pane().view.cover(row(&f)).unwrap();
    // The other places draw a folder as before.
    assert!(f.pane().view.thumbnail(row(&f)).is_none());
    // Windows tells the new time of a folder once somebody has asked for it.
    fs::write(album.join("2.txt"), "text")?;
    fs::metadata(&album)?;
    let path = f.pane().location.path.clone();
    let listing = Listing::read(&path, || false).unwrap();
    f.pane_mut().replace_listing(path, listing);
    assert!(std::rc::Rc::ptr_eq(
        &shown,
        &f.pane().view.cover(row(&f)).unwrap()
    ));
    f.event(&win, Event::GalleryViewport)?;
    drain(&mut f, &win);
    assert!(!std::rc::Rc::ptr_eq(
        &shown,
        &f.pane().view.cover(row(&f)).unwrap()
    ));
    f.switch_view(&win, false);
    drain(&mut f, &win);
    assert!(f.pane().view.cover(row(&f)).is_none());
    Ok(())
}
