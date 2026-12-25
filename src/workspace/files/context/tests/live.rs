use super::*;
use crate::workspace::controls::{row_bounds, send};
use windows::Win32::{
    Foundation::{LPARAM, RECT, WPARAM},
    Graphics::Gdi::ClientToScreen,
    System::SystemServices::MK_RBUTTON,
    UI::WindowsAndMessaging::*,
};

fn press(win: &Window, f: &mut Files, id: u16, x: i32, y: i32, kind: u32) -> (MSG, bool) {
    let hwnd = win.child(id);
    let mut pt = POINT { x, y };
    unsafe {
        ClientToScreen(hwnd, &mut pt).ok().unwrap();
    }
    let msg = MSG {
        hwnd,
        message: kind,
        wParam: WPARAM(MK_RBUTTON.0 as usize),
        lParam: LPARAM(((y << 16) | (x & 0xffff)) as isize),
        pt,
        ..Default::default()
    };
    let handled = f.filter_pointer(win, id, &msg);
    (msg, handled)
}

fn release(win: &Window, f: &mut Files, id: u16, msg: &MSG) -> Option<Hit> {
    win.take_events();
    send(msg.hwnd, WM_RBUTTONUP, 0, msg.lParam.0);
    let mut contexts = win.take_events().into_iter().filter_map(|e| match e {
        Event::Context(control, Some(point)) => Some((control, point)),
        _ => None,
    });
    assert_eq!(contexts.next(), Some((id, msg.pt)));
    assert_eq!(contexts.next(), None);
    f.take_context(win, id, Some(msg.pt))
}

#[test]
#[ignore = "native secondary click on a separate test desktop"]
fn live_context_background_press_cannot_follow_a_completed_read() -> Result<()> {
    let (root, win, mut f) = sample("background")?;
    unsafe {
        let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
    }
    let list = win.child(LIST);
    select(&mut f, &win, 1);
    let mut bounds = RECT::default();
    unsafe { GetClientRect(list, &mut bounds)? }
    let background = |f: &mut Files, kind| {
        let (msg, handled) = press(&win, f, LIST, 35, bounds.bottom - 45, kind);
        assert!(handled);
        assert_eq!(win.row_at(LIST, msg.pt), None);
        msg
    };
    for kind in [WM_RBUTTONDOWN, WM_RBUTTONDBLCLK] {
        let msg = background(&mut f, kind);
        let hit = release(&win, &mut f, LIST, &msg).unwrap();
        assert_eq!(hit.row, None);
        assert_eq!(win.selection(LIST), Some(1));
        assert!(f.take_context(&win, LIST, Some(msg.pt)).is_none());
    }
    for interrupted in [
        Event::CaptureLost,
        Event::Dismiss(win.handle),
        Event::Layout,
    ] {
        let msg = background(&mut f, WM_RBUTTONDOWN);
        f.event(&win, interrupted)?;
        assert!(release(&win, &mut f, LIST, &msg).is_none());
        assert_eq!(win.selection(LIST), Some(1));
    }
    let msg = background(&mut f, WM_RBUTTONDOWN);
    load(&mut f, &win, &root.0.join("Текстури & 100% # 🎨"));
    assert!(release(&win, &mut f, LIST, &msg).is_none());
    let next = f.pane_mut().begin_read();
    let msg = background(&mut f, WM_RBUTTONDOWN);
    let path = root.0.join("Renders");
    f.directory(
        &win,
        next,
        Move::Open,
        path.clone(),
        Listing::read(&path, || false),
    );
    assert!(release(&win, &mut f, LIST, &msg).is_none());
    assert_eq!(f.pane().location.path, path);
    let msg = background(&mut f, WM_RBUTTONDOWN);
    assert!(release(&win, &mut f, LIST, &msg).is_some());
    Ok(())
}

#[test]
#[ignore = "native menu targets on a separate test desktop"]
fn live_context_list_gallery_and_other_pane_keep_independent_targets() -> Result<()> {
    let (_root, win, mut f) = sample("context-grid")?;
    unsafe {
        let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
    }
    f.change(&win, SPLIT);
    f.activate_pane(&win, 1);
    let right = LIST + 1;
    select(&mut f, &win, 1);
    win.finish_page();
    let r = row_bounds(win.child(right), 1).unwrap();
    let (first, _) = press(
        &win,
        &mut f,
        right,
        r.left + 20,
        (r.top + r.bottom) / 2,
        WM_RBUTTONDOWN,
    );
    assert_eq!(win.row_at(right, first.pt), Some(1));
    let other = win.row_anchor(LIST, Some(1)).unwrap();
    assert!(f.take_context(&win, LIST, Some(other)).is_none());
    let (second, _) = press(
        &win,
        &mut f,
        right,
        r.left + 20,
        (r.top + r.bottom) / 2,
        WM_RBUTTONDOWN,
    );
    let mut moved = second.pt;
    moved.y += r.bottom - r.top;
    assert_eq!(win.row_at(right, moved), Some(2));
    assert!(f.take_context(&win, right, Some(moved)).is_none());
    f.switch_view(&win, true);
    win.finish_page();
    let list = win.child(right);
    let card = row_bounds(list, 0).unwrap();
    let y = card.top + win.px(34);
    let (gap, consumed) = press(&win, &mut f, right, card.right - 1, y, WM_RBUTTONDOWN);
    assert!(consumed);
    assert_eq!(win.row_at(right, gap.pt), None);
    assert!(release(&win, &mut f, right, &gap).unwrap().row.is_none());
    assert_eq!(win.selection(right), Some(1));
    let (card_hit, _) = press(&win, &mut f, right, card.left + 30, y, WM_RBUTTONDOWN);
    assert_eq!(win.row_at(right, card_hit.pt), Some(0));
    f.sort_column(&win, Column::Name, true);
    assert!(f.take_context(&win, right, Some(card_hit.pt)).is_none());
    assert_eq!(win.selection(LIST), None);
    Ok(())
}

#[test]
#[ignore = "native empty pane on a separate test desktop"]
fn live_context_empty_message_only_owns_the_unused_part_of_its_pane() -> Result<()> {
    let (root, win, mut f) = sample("empty")?;
    unsafe {
        let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
    }
    f.change(&win, SPLIT);
    f.activate_pane(&win, 1);
    let dir = root.0.join("Renders").join("Fabric");
    load(&mut f, &win, &dir);
    let area = f.empty_area.unwrap();
    let x = area.left + (area.right - area.left) / 2;
    let y = area.bottom - win.px(12);
    let mut pt = POINT { x, y };
    unsafe {
        ClientToScreen(win.handle, &mut pt).ok()?;
    }
    let press = MSG {
        hwnd: win.handle,
        message: WM_RBUTTONDOWN,
        pt,
        ..Default::default()
    };
    assert!(f.over_empty_area(&win, pt));
    assert!(!f.over_empty_area(
        &win,
        POINT {
            x: pt.x - (x - area.left) - 1,
            y: pt.y
        }
    ));
    assert!(f.filter_pointer(&win, 0, &press));
    win.take_events();
    send(
        win.handle,
        WM_RBUTTONUP,
        0,
        ((y << 16) | (x & 0xffff)) as isize,
    );
    let ctx = win
        .take_events()
        .into_iter()
        .find(|e| matches!(e,Event::Context(0,Some(p)) if *p==pt));
    f.event(
        &win,
        ctx.expect("the parent must forward its own background click"),
    )?;
    assert!(f.context_press.is_none());
    assert_eq!(f.list(), LIST + 1);
    assert_eq!(
        f.folder_target(&win)
            .unwrap()
            .subject
            .text(f.pane())
            .unwrap(),
        dir.to_str().unwrap()
    );
    assert!(f.filter_pointer(&win, 0, &press));
    load(&mut f, &win, &root.0.join("Renders"));
    assert!(f.empty_area.is_none());
    assert!(!f.over_empty_area(&win, pt));
    assert!(f.take_context(&win, LIST + 1, Some(pt)).is_none());
    Ok(())
}
