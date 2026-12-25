use super::*;
use crate::workspace::controls::gallery::grid;

fn screen(win: &Window, id: u16, x: i32, y: i32) -> POINT {
    let mut point = POINT { x, y };
    unsafe { ClientToScreen(win.child(id), &mut point).ok().unwrap() };
    point
}

#[test]
#[ignore = "gallery targets in a native list on a separate test desktop"]
fn live_marquee_gap_is_background_and_the_whole_painted_caption_is_a_target() -> Result<()> {
    let (_sample, win, mut f) = Sample::open("live-edges")?;
    let _keys = Keys::plain()?;
    unsafe {
        let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
    }
    f.switch_view(&win, true);
    drain(&win, &mut f)?;
    let list = win.child(LIST);
    let side = grid(list).unwrap().edge() as i32;
    let r = row_bounds(list, 0).unwrap();
    let x = r.left + (r.right - r.left - side) / 2;
    let y = r.top + win.px(8);
    let hit = |x, y| win.row_at(LIST, screen(&win, LIST, x, y));
    assert_eq!(hit(x + 1, y + side / 2), Some(0));
    assert_eq!(hit(r.right - 1, y + side / 2), None, "horizontal gap");
    assert_eq!(
        hit(x + 10, y + side + win.px(27)),
        Some(0),
        "lower left caption"
    );
    assert_eq!(
        hit(x + side - 12, y + side + win.px(27)),
        Some(0),
        "size on right"
    );
    assert_eq!(hit(x + 10, r.bottom - 1), None, "vertical gap");
    assert_eq!(hit(r.right + 2, y + side / 2), None, "next card margin");
    Ok(())
}

// Only the synthetic test window receives these events. During a capture
// the child still supplies our coordinate system, but the parent gets input.
fn pointer(win: &Window, f: &mut Files, list: u16, message: u32, at: (i32, i32), flags: u32) {
    let id = if unsafe { GetCapture() } == win.handle {
        0
    } else {
        list
    };
    let hwnd = if id == 0 { win.handle } else { win.child(id) };
    let pt = screen(win, list, at.0, at.1);
    let mut client = pt;
    unsafe {
        windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut client)
            .ok()
            .unwrap()
    };
    let lparam = ((client.y << 16) | (client.x & 65535)) as isize;
    let input = MSG {
        hwnd,
        message,
        wParam: WPARAM(flags as usize),
        lParam: LPARAM(lparam),
        pt,
        ..Default::default()
    };
    assert!(
        f.filter_pointer(win, id, &input),
        "unhandled {message} on {list} at {at:?}"
    );
}

fn gallery(label: &str) -> Result<(Sample, Window, Files)> {
    let (sample, win, mut f) = Sample::open(label)?;
    unsafe {
        let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
    }
    f.switch_view(&win, true);
    drain(&win, &mut f)?;
    Ok((sample, win, f))
}

fn first_gap(win: &Window, id: u16) -> (i32, i32) {
    let r = row_bounds(win.child(id), 0).unwrap();
    let gap = (r.right - 1, r.top + win.px(60));
    assert_eq!(win.row_at(id, screen(win, id, gap.0, gap.1)), None);
    gap
}

#[test]
#[ignore = "native gallery hit testing and selection on a separate test desktop"]
fn live_marquee_commits_on_release_and_draws_only_over_the_gallery() -> Result<()> {
    let _keys = Keys::plain()?;
    let (_sample, win, mut f) = gallery("live-band")?;
    let list = win.child(LIST);
    click(&win, &mut f, 3, None)?;
    let gap = first_gap(&win, LIST);
    let next = row_bounds(list, 1).unwrap();
    let to = (next.left + win.px(83), next.top + win.px(178));
    let held = MK_LBUTTON.0;
    pointer(&win, &mut f, LIST, WM_LBUTTONDOWN, gap, held);
    assert_eq!(unsafe { GetCapture() }, win.handle);
    pointer(&win, &mut f, LIST, WM_MOUSEMOVE, to, held);
    assert_eq!(names(&win, &f), ["c.TXT"]);
    let mut client = windows::Win32::Foundation::RECT::default();
    unsafe {
        GetClientRect(list, &mut client)?;
    }
    let surface = crate::surface::Surface::new(client.right, client.bottom).unwrap();
    let draw = || {
        send(
            list,
            WM_PRINTCLIENT,
            surface.destination().0 as usize,
            PRF_CLIENT as isize,
        )
    };
    draw();
    let border = surface.sample((gap.0 + to.0) / 2, gap.1) & 0xffffff;
    let inside = surface.sample((gap.0 + to.0) / 2, gap.1 + win.px(5)) & 0xffffff;
    assert_ne!(border, inside, "the marquee must be painted in the list");
    // The prior keyboard focus is preserved for cancellation, but it must
    // not look like an extra selection while the band is being drawn.
    let old = row_bounds(list, 3).unwrap();
    let x = (old.left + old.right) / 2;
    let old_edge = surface.sample(x, old.top + win.px(4)) & 0xffffff;
    pointer(&win, &mut f, LIST, WM_LBUTTONUP, to, 0);
    assert_ne!(unsafe { GetCapture() }, win.handle);
    drain(&win, &mut f)?;
    assert_eq!(names(&win, &f), ["a.txt"]);
    draw();
    assert_eq!(surface.sample((gap.0 + to.0) / 2, gap.1) & 0xffffff, inside);
    assert_eq!(surface.sample(x, old.top + win.px(4)) & 0xffffff, old_edge);
    // Ctrl toggles the hit items. Shift retains the existing selection.
    let blank = (next.left + win.px(110), next.bottom + win.px(55));
    let end = (win.px(60), win.px(80));
    for (flags, expected) in [(MK_CONTROL.0, vec![0, 3]), (MK_SHIFT.0, vec![0, 1, 3])] {
        pointer(&win, &mut f, LIST, WM_LBUTTONDOWN, blank, held | flags);
        pointer(&win, &mut f, LIST, WM_MOUSEMOVE, end, held | flags);
        pointer(&win, &mut f, LIST, WM_LBUTTONUP, end, flags);
        drain(&win, &mut f)?;
        assert_eq!(Selection::read(list).rows, expected);
        assert_eq!(f.pane().selection.rows, expected);
        assert_eq!(
            Selection::read(list).focus,
            Some(0),
            "focus should follow the release point"
        );
        assert_eq!(f.pane().selection.focus, Some(0));
    }
    // A click and even a double-click in a gutter must never open a folder.
    pointer(&win, &mut f, LIST, WM_LBUTTONDOWN, gap, held);
    pointer(&win, &mut f, LIST, WM_LBUTTONUP, gap, 0);
    pointer(&win, &mut f, LIST, WM_LBUTTONDBLCLK, gap, held);
    assert!(names(&win, &f).is_empty());
    assert!(
        !win.take_events()
            .iter()
            .any(|e| matches!(e, Event::Open(..)))
    );
    // A short native label doesn't cover the lower left of the painted name.
    let label = (
        next.left + win.px(24),
        next.top + grid(list).unwrap().edge() as i32 + win.px(35),
    );
    pointer(&win, &mut f, LIST, WM_LBUTTONDOWN, label, held);
    assert_eq!(names(&win, &f), ["a.txt"]);
    pointer(&win, &mut f, LIST, WM_LBUTTONDBLCLK, label, held);
    assert_eq!(
        win.take_events()
            .iter()
            .filter(|e| matches!(e, Event::Open(LIST, 1)))
            .count(),
        1
    );
    Ok(())
}

#[test]
#[ignore = "native capture, activation and cancellation on a separate test desktop"]
fn live_marquee_cancels_on_escape_lost_capture_or_layout_and_keeps_the_other_pane() -> Result<()> {
    let _keys = Keys::plain()?;
    let (_sample, win, mut f) = gallery("live-cancel")?;
    click(&win, &mut f, 2, None)?;
    f.change(&win, SPLIT);
    f.activate_pane(&win, 1);
    drain(&win, &mut f)?;
    let other = Selection::read(win.child(LIST + 1));
    let before = Selection::read(win.child(LIST));
    let gap = first_gap(&win, LIST);
    let to = (win.px(25), win.px(125));
    for action in 0..5 {
        pointer(&win, &mut f, LIST, WM_LBUTTONDOWN, gap, MK_LBUTTON.0);
        drain(&win, &mut f)?;
        assert_eq!(f.list(), LIST);
        pointer(&win, &mut f, LIST, WM_MOUSEMOVE, to, MK_LBUTTON.0);
        match action {
            0 => assert!(f.key(&win, VK_ESCAPE, LIST)),
            1 => {
                unsafe {
                    ReleaseCapture()?;
                }
                f.event(&win, Event::CaptureLost)?;
            }
            2 => f.event(&win, Event::Layout)?,
            3 => pointer(&win, &mut f, LIST, WM_MOUSEMOVE, to, 0),
            _ => f.event(&win, Event::Dismiss(win.handle))?,
        }
        assert!(f.marquee.is_none());
        assert_ne!(unsafe { GetCapture() }, win.handle);
        drain(&win, &mut f)?;
        assert_eq!(Selection::read(win.child(LIST)), before);
        assert_eq!(Selection::read(win.child(LIST + 1)), other);
    }
    pointer(&win, &mut f, LIST, WM_LBUTTONDOWN, gap, MK_LBUTTON.0);
    pointer(&win, &mut f, LIST, WM_MOUSEMOVE, to, MK_LBUTTON.0);
    pointer(&win, &mut f, LIST, WM_LBUTTONUP, to, 0);
    drain(&win, &mut f)?;
    assert_eq!(names(&win, &f), ["folder"]);
    assert_eq!(Selection::read(win.child(LIST + 1)), other);
    f.switch_view(&win, false);
    assert_eq!(names(&win, &f), ["folder"]);
    Ok(())
}

#[test]
#[ignore = "autoscroll and offscreen native items on a separate test desktop"]
fn live_marquee_scroll_preserves_the_content_origin_and_rejects_reordered_rows() -> Result<()> {
    let _keys = Keys::plain()?;
    let (sample, win, mut f) = gallery("live-scroll")?;
    for n in 0..95 {
        fs::write(sample.0.join(format!("item-{n:02}.txt")), [])?;
    }
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    drain(&win, &mut f)?;
    let list = win.child(LIST);
    let grid = grid(list).unwrap();
    let cols = grid.columns(list);
    let mut client = windows::Win32::Foundation::RECT::default();
    unsafe {
        GetClientRect(list, &mut client)?;
    }
    let gap = first_gap(&win, LIST);
    let to = (win.px(40), client.bottom + win.px(23));
    let held = MK_LBUTTON.0;
    pointer(&win, &mut f, LIST, WM_LBUTTONDOWN, gap, held);
    pointer(&win, &mut f, LIST, WM_MOUSEMOVE, to, held);
    for _ in 0..25 {
        f.event(&win, Event::Timer(MARQUEE_TIMER))?;
    }
    let first = win.first_row(LIST);
    let offset = row_bounds(list, 0).unwrap().top;
    assert!(first >= cols && offset < 0);
    let expected = (0..f.pane().view.len())
        .step_by(cols)
        .take_while(|&n| row_bounds(list, n).unwrap().top + win.px(3) < client.bottom)
        .collect::<Vec<_>>();
    pointer(&win, &mut f, LIST, WM_LBUTTONUP, to, 0);
    assert!(f.marquee.is_none());
    assert_eq!(f.pane().selection.rows, expected);
    assert_eq!(Selection::read(list).rows, expected);
    assert_eq!(row_bounds(list, 0).unwrap().top, offset);
    f.event(&win, Event::Timer(MARQUEE_TIMER))?;
    assert_eq!(win.first_row(LIST), first);
    win.finish_page();
    for row in grid.viewport(list, f.pane().view.len()) {
        let r = row_bounds(list, row).unwrap();
        let x = (r.left + r.right) / 2;
        let y = r.top + win.px(22);
        if (0..client.bottom).contains(&y) {
            assert_eq!(win.row_at(LIST, screen(&win, LIST, x, y)), Some(row));
        }
    }
    drain(&win, &mut f)?;
    win.restore_first_row(LIST, 0);
    pointer(&win, &mut f, LIST, WM_LBUTTONDOWN, gap, held);
    pointer(
        &win,
        &mut f,
        LIST,
        WM_MOUSEMOVE,
        (win.px(43), win.px(240)),
        held,
    );
    let sort = &mut f.pane_mut().sort;
    sort.descending = !sort.descending;
    f.pane_mut().rebuild();
    f.pane().render_table(&win, LIST);
    let next = Selection::read(list);
    pointer(&win, &mut f, LIST, WM_LBUTTONUP, to, 0);
    assert_ne!(unsafe { GetCapture() }, win.handle);
    assert_eq!(Selection::read(list), next);
    assert_eq!(f.pane().selection.rows, next.rows);
    Ok(())
}

#[test]
#[ignore = "marquee next to a compact sidebar on a separate test desktop"]
fn live_marquee_must_not_extend_under_the_compact_details_panel() -> Result<()> {
    let _keys = Keys::plain()?;
    let (_sample, win, mut f) = Sample::open("live-band-details")?;
    win.resize_hidden(640, 420)?;
    unsafe {
        let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
    }
    f.switch_view(&win, true);
    f.action(&win, DETAILS);
    drain(&win, &mut f)?;
    assert!(f.side_panel(&win).unwrap().overlay);
    let list = win.child(LIST);
    let left = screen(&win, DETAIL_BACKING, 0, 0).x;
    let mut client = windows::Win32::Foundation::RECT::default();
    unsafe {
        GetClientRect(list, &mut client)?;
    }
    let start = (1, win.px(51));
    let end = (client.right - win.px(35), win.px(91));
    let mut expected = Vec::new();
    for i in 0..f.pane().view.len() {
        let r = row_bounds(list, i).unwrap();
        if r.top == 0 && screen(&win, LIST, r.left + win.px(5), 0).x < left {
            expected.push(i);
        }
    }
    assert!(!expected.is_empty() && expected.len() < grid(list).unwrap().columns(list));
    pointer(&win, &mut f, LIST, WM_LBUTTONDOWN, start, MK_LBUTTON.0);
    pointer(&win, &mut f, LIST, WM_MOUSEMOVE, end, MK_LBUTTON.0);
    pointer(&win, &mut f, LIST, WM_LBUTTONUP, end, 0);
    drain(&win, &mut f)?;
    assert_eq!(Selection::read(list).rows, expected);
    assert_eq!(f.pane().selection.rows, expected);
    Ok(())
}
