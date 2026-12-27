use super::*;
mod marquee;
mod picture;
use crate::test_input::Keys;
use crate::workspace::controls::row_bounds;
use windows::Win32::System::SystemServices::{MK_CONTROL, MK_LBUTTON, MK_SHIFT};
use windows::Win32::{
    Foundation::{LPARAM, POINT, WPARAM},
    Graphics::Gdi::{ClientToScreen, UpdateWindow},
    UI::WindowsAndMessaging::*,
};

/// One step of the message loop, which ends with the finished page.
fn drain(win: &Window, f: &mut Files) -> Result<()> {
    for event in win.take_events() {
        if matches!(event, Event::Selection(_) | Event::Focus(_)) {
            f.event(win, event)?;
        }
    }
    win.finish_page();
    Ok(())
}

fn key(win: &Window, f: &mut Files, modifier: VIRTUAL_KEY, key: VIRTUAL_KEY) -> Result<()> {
    let keys = Keys::with((modifier.0 != 0).then_some(modifier))?;
    let msg = MSG {
        hwnd: win.child(win.focused()),
        message: WM_KEYDOWN,
        wParam: WPARAM(usize::from(key.0)),
        lParam: LPARAM(1),
        ..Default::default()
    };
    if !win.keyboard(f, &msg) {
        send(msg.hwnd, msg.message, msg.wParam.0, msg.lParam.0);
    }
    drop(keys);
    drain(win, f)
}

fn click(win: &Window, f: &mut Files, row: usize, modifier: Option<VIRTUAL_KEY>) -> Result<()> {
    let list = win.child(LIST);
    let r = row_bounds(list, row.min(f.pane().view.len() - 1)).unwrap();
    let y = if row == f.pane().view.len() {
        r.bottom + 20
    } else {
        (r.top + r.bottom) / 2
    };
    let x = r.left + (r.right - r.left).min(80) / 2;
    let pt = LPARAM(((y << 16) | x) as isize);
    let flag = match modifier {
        Some(VK_CONTROL) => MK_CONTROL.0 as usize,
        Some(VK_SHIFT) => MK_SHIFT.0 as usize,
        _ => 0,
    };
    let keys = Keys::with(modifier)?;
    // A native list may enter drag detection synchronously on button down.
    unsafe { PostMessageW(Some(list), WM_LBUTTONUP, WPARAM(flag), pt)? };
    let mut screen = POINT { x, y };
    unsafe { ClientToScreen(list, &mut screen).ok()? };
    let down = MSG {
        hwnd: list,
        message: WM_LBUTTONDOWN,
        wParam: WPARAM(flag | MK_LBUTTON.0 as usize),
        lParam: pt,
        pt: screen,
        ..Default::default()
    };
    if !f.filter_pointer(win, LIST, &down) {
        send(list, down.message, down.wParam.0, down.lParam.0);
    }
    let mut up = MSG::default();
    unsafe {
        if PeekMessageW(&mut up, Some(list), WM_LBUTTONUP, WM_LBUTTONUP, PM_REMOVE).as_bool() {
            assert_eq!(up.message, WM_LBUTTONUP);
            up.pt = screen;
            if !f.filter_pointer(win, LIST, &up) {
                DispatchMessageW(&up);
            }
        }
    }
    drop(keys);
    drain(win, f)
}

#[test]
#[ignore = "native gallery repaint on a separate test desktop"]
fn live_gallery_paint_queues_only_visible_tiles_and_updates_after_scroll() -> Result<()> {
    let (sample, win, mut f) = Sample::open("live-tiles")?;
    for n in 0..55 {
        fs::write(sample.0.join(format!("pic{n:03}.png")), images::PNG)?;
    }
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    unsafe {
        let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
    }
    let list = win.child(LIST);
    f.event(&win, Event::Button(GALLERY))?;
    drain(&win, &mut f)?;
    click(&win, &mut f, 1, None)?;
    let selected = Selection::read(list);
    let paint = |f: &mut Files| -> Result<()> {
        win.repaint(LIST);
        unsafe {
            UpdateWindow(list).ok()?;
        }
        let events = win.take_events();
        assert!(events.iter().any(|e| matches!(e, Event::GalleryViewport)));
        for event in events {
            if matches!(event, Event::Ready | Event::GalleryViewport) {
                f.event(&win, event)?;
            }
        }
        let limit = Instant::now() + std::time::Duration::from_secs(5);
        while f.thumbnails.running() {
            assert!(Instant::now() < limit);
            f.ready(&win);
            std::thread::yield_now();
        }
        unsafe {
            UpdateWindow(list).ok()?;
        }
        assert_eq!(Selection::read(list), selected);
        assert_eq!(win.focused(), LIST);
        Ok(())
    };
    paint(&mut f)?;
    assert!(f.pane().view.thumbnail(4).is_some());
    assert!(f.pane().view.thumbnail(30).is_none());
    win.restore_first_row(LIST, 30);
    paint(&mut f)?;
    assert!(f.pane().view.thumbnail(4).is_none());
    assert!(f.pane().view.thumbnail(30).is_some());
    Ok(())
}

#[test]
#[ignore = "native gallery messages on a separate test desktop"]
fn live_gallery_ranges_and_toggle_keep_the_same_native_control() -> Result<()> {
    let (_sample, win, mut f) = Sample::open("live-gallery")?;
    let _keys = Keys::plain()?;
    unsafe {
        let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
    }
    let list = win.child(LIST);
    f.event(&win, Event::Button(GALLERY))?;
    drain(&win, &mut f)?;
    assert_eq!(win.focused(), LIST);
    assert_eq!(send(list, LVM_GETVIEW, 0, 0), LV_VIEW_ICON as isize);
    click(&win, &mut f, 1, None)?;
    // The keyboard hint and context menu must anchor on the selected tile,
    // including when the native label is much narrower than the image.
    let mut anchor = win.row_anchor(LIST, Some(1)).unwrap();
    anchor.y -= 1;
    assert_eq!(win.row_at(LIST, anchor), Some(1));
    click(&win, &mut f, 3, Some(VK_CONTROL))?;
    assert_eq!(names(&win, &f), ["a.txt", "c.TXT"]);
    click(&win, &mut f, 1, None)?;
    click(&win, &mut f, 3, Some(VK_SHIFT))?;
    assert_eq!(names(&win, &f), ["a.txt", "b.pdf", "c.TXT"]);
    click(&win, &mut f, 1, None)?;
    key(&win, &mut f, VK_SHIFT, VK_RIGHT)?;
    assert_eq!(names(&win, &f), ["a.txt", "b.pdf"]);
    key(&win, &mut f, VK_SHIFT, VK_DOWN)?;
    assert_eq!(names(&win, &f), ["a.txt", "b.pdf", "c.TXT"]);
    key(&win, &mut f, VK_SHIFT, VK_LEFT)?;
    assert_eq!(names(&win, &f), ["a.txt", "b.pdf"]);
    key(&win, &mut f, VK_CONTROL, VK_A)?;
    assert_eq!(names(&win, &f).len(), 4);
    f.event(&win, Event::Button(crate::workspace::files::VIEW_LIST))?;
    drain(&win, &mut f)?;
    assert_eq!(win.child(LIST), list);
    assert_eq!(send(list, LVM_GETVIEW, 0, 0), LV_VIEW_DETAILS as isize);
    assert_eq!(names(&win, &f).len(), 4);
    f.switch_view(&win, true);
    click(&win, &mut f, 4, None)?;
    assert!(names(&win, &f).is_empty());
    Ok(())
}

#[test]
#[ignore = "native list keyboard and mouse messages on a separate test desktop"]
fn live_multiple_selection_handles_ranges_toggles_and_edit_focus() -> Result<()> {
    let (_sample, win, mut f) = Sample::open("live")?;
    let _keys = Keys::plain()?;
    unsafe {
        let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
    }
    win.focus(LIST);
    drain(&win, &mut f)?;
    assert_eq!(win.focused(), LIST);
    click(&win, &mut f, 1, None)?;
    assert_eq!(names(&win, &f), ["a.txt"]);
    click(&win, &mut f, 3, Some(VK_CONTROL))?;
    assert_eq!(names(&win, &f), ["a.txt", "c.TXT"]);
    click(&win, &mut f, 3, Some(VK_CONTROL))?;
    assert_eq!(names(&win, &f), ["a.txt"]);
    click(&win, &mut f, 1, None)?;
    click(&win, &mut f, 3, Some(VK_SHIFT))?;
    assert_eq!(names(&win, &f), ["a.txt", "b.pdf", "c.TXT"]);
    key(&win, &mut f, VK_SHIFT, VK_UP)?;
    assert_eq!(names(&win, &f), ["a.txt", "b.pdf"]);
    key(&win, &mut f, VK_CONTROL, VK_DOWN)?;
    assert_eq!(names(&win, &f), ["a.txt", "b.pdf"]);
    assert_eq!(f.pane().selection.focus, Some(3));
    key(&win, &mut f, VK_CONTROL, VK_SPACE)?;
    assert_eq!(names(&win, &f), ["a.txt", "b.pdf", "c.TXT"]);
    assert!(f.preview.is_none());
    win.focus(ADDRESS);
    send(win.child(ADDRESS), EM_SETSEL, 2, 3);
    key(&win, &mut f, VK_CONTROL, VK_A)?;
    let len = win.value(ADDRESS).encode_utf16().count();
    assert_eq!(
        send(win.child(ADDRESS), EM_GETSEL, 0, 0) as usize,
        len << 16
    );
    assert_eq!(count(&win, LIST), 3);
    win.focus(LIST);
    key(&win, &mut f, VK_CONTROL, VK_A)?;
    assert_eq!(names(&win, &f).len(), 4);
    click(&win, &mut f, 1, Some(VK_CONTROL))?;
    assert_eq!(names(&win, &f), ["folder", "b.pdf", "c.TXT"]);
    click(&win, &mut f, 4, None)?;
    assert!(names(&win, &f).is_empty());
    assert!(!f.size_requested());
    Ok(())
}

#[test]
#[ignore = "native details on a separate test desktop"]
fn live_details_scroll_focus_actions_and_minimize_follow_the_native_window() -> Result<()> {
    use super::details::{sample, settle};
    use super::picture::{choose, finish};
    use crate::workspace::files::gallery::DetailImage;
    let _keys = Keys::plain()?;
    let (_sample, win, mut f) = sample("live-details")?;
    win.resize_hidden(1240, 535)?;
    unsafe {
        let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
    }
    f.layout(&win);
    choose(&mut f, &win, "Hero.png");
    win.focus(LIST);
    settle(&win, &mut f)?;
    win.finish_page();
    assert_eq!(win.focused(), LIST);
    assert_eq!(win.value(DETAIL_PIXELS), "1 × 1 px");
    for id in [DETAIL_THUMB, DETAIL_DOWN, DETAIL_ALL, DETAIL_CLOSE] {
        let child = win.child(id);
        let mut pt = POINT {
            x: win.px(11),
            y: win.px(11),
        };
        unsafe {
            UpdateWindow(child).ok()?;
            ClientToScreen(child, &mut pt).ok()?;
            assert_eq!(WindowFromPoint(pt), child, "covered action {id}");
        }
    }
    let mut pt = POINT {
        x: win.px(12),
        y: win.px(12),
    };
    unsafe {
        ClientToScreen(win.child(DETAIL_THUMB), &mut pt).ok()?;
    }
    let wheel = MSG {
        message: WM_MOUSEWHEEL,
        hwnd: win.child(LIST),
        wParam: WPARAM(((-60i16) as u16 as usize) << 16),
        pt,
        ..Default::default()
    };
    assert!(win.placed(INFO + 2).is_some());
    for n in 0..2 {
        assert!(f.filter_pointer(&win, LIST, &wheel));
        assert_eq!(win.placed(INFO + 2).is_some(), n == 0);
    }
    assert!(win.placed(DETAIL_PIXELS).is_some());
    assert_eq!(win.focused(), LIST);
    win.focus(DETAIL_DOWN);
    key(&win, &mut f, VIRTUAL_KEY(0), VK_END)?;
    assert_eq!(win.focused(), DETAIL_UP);
    assert!(win.placed(INFO + 3).is_some());
    key(&win, &mut f, VIRTUAL_KEY(0), VK_HOME)?;
    assert_eq!(win.focused(), DETAIL_DOWN);
    assert!(win.placed(INFO + 2).is_some());
    key(&win, &mut f, VIRTUAL_KEY(0), VK_ESCAPE)?;
    assert_eq!(win.focused(), LIST);
    let DetailImage::Done(Ok(tile)) = f.detail_image(&win) else {
        panic!("image missing")
    };
    let weak = std::rc::Rc::downgrade(&tile.surface);
    drop(tile);
    unsafe {
        let _ = ShowWindow(win.handle, SW_SHOWMINNOACTIVE);
    }
    f.event(&win, Event::Layout)?;
    f.event(&win, Event::Timer(WATCH_TIMER))?;
    assert!(win.minimized() && weak.upgrade().is_some());
    // After a while its memory is of more use to others.
    f.watch.away = Instant::now().checked_sub(watch::KEEPS);
    f.event(&win, Event::Timer(WATCH_TIMER))?;
    assert!(weak.upgrade().is_none());
    unsafe {
        let _ = ShowWindow(win.handle, SW_RESTORE);
    }
    f.event(&win, Event::Layout)?;
    settle(&win, &mut f)?;
    assert_eq!(win.value(DETAIL_PIXELS), "1 × 1 px");
    win.focus(DETAIL_ALL);
    key(&win, &mut f, VIRTUAL_KEY(0), VK_RETURN)?;
    assert_eq!(win.focused(), PROPERTIES);
    assert!(win.value(PROPERTIES).contains("300 ppi"));
    key(&win, &mut f, VIRTUAL_KEY(0), VK_ESCAPE)?;
    assert_eq!(win.focused(), LIST);
    for target in [DETAIL_THUMB, DETAIL_CLOSE] {
        send(win.child(target), BM_CLICK, 0, 0);
        let event = win
            .take_events()
            .into_iter()
            .find(|e| matches!(e, Event::Button(id) if *id==target));
        f.event(&win, event.expect("button was not delivered"))?;
        if target == DETAIL_THUMB {
            finish(&mut f, &win);
            assert_eq!(win.focused(), PICTURE);
            key(&win, &mut f, VIRTUAL_KEY(0), VK_ESCAPE)?;
            settle(&win, &mut f)?;
        }
        assert_eq!(win.focused(), LIST);
        assert_eq!(names(&win, &f), ["Hero.png"]);
    }
    assert!(!f.metadata_visible(&win));
    Ok(())
}

#[test]
#[ignore = "compact details on a separate test desktop"]
fn live_details_overlay_blocks_the_rows_under_its_gaps_and_releases_them_on_escape() -> Result<()> {
    let _keys = Keys::plain()?;
    let (_sample, win, mut f) = super::details::sample("live-overlay")?;
    win.resize_hidden(640, 420)?;
    unsafe {
        let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
    }
    f.layout(&win);
    super::picture::choose(&mut f, &win, "Hero.png");
    win.focus(LIST);
    for gallery in [false, true] {
        f.switch_view(&win, gallery);
        let before = win.placed(LIST);
        f.action(&win, DETAILS);
        super::details::settle(&win, &mut f)?;
        win.finish_page();
        assert_eq!(win.placed(LIST), before);
        assert_eq!(win.placed(DETAIL_BACKING), Some([304, 165, 318, 237]));
        for id in [LIST, DETAIL_BACKING, DETAIL_THUMB, DETAIL_CLOSE, DETAIL_ALL] {
            win.repaint(id);
            unsafe {
                UpdateWindow(win.child(id)).ok()?;
            }
        }
        let at = |id, x, y| -> Result<_> {
            let mut p = POINT {
                x: win.px(x),
                y: win.px(y),
            };
            unsafe {
                ClientToScreen(win.child(id), &mut p).ok()?;
            }
            Ok(p)
        };
        for id in [DETAIL_THUMB, DETAIL_CLOSE, DETAIL_ALL] {
            let p = at(id, 12, 12)?;
            assert_eq!(
                unsafe { WindowFromPoint(p) },
                win.child(id),
                "action {id} covered"
            );
        }
        let gap = at(DETAIL_BACKING, 9, 95)?;
        assert_eq!(
            unsafe { WindowFromPoint(gap) },
            win.child(DETAIL_BACKING),
            "gap passes through"
        );
        let original = names(&win, &f);
        key(&win, &mut f, VIRTUAL_KEY(0), VK_ESCAPE)?;
        assert_eq!(win.placed(DETAIL_BACKING), None);
        assert_eq!(win.placed(LIST), before);
        assert_eq!(unsafe { WindowFromPoint(gap) }, win.child(LIST));
        assert_eq!(names(&win, &f), original);
        assert_eq!(win.focused(), LIST);
    }
    Ok(())
}
