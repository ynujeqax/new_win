use super::super::picture::{canvas, choose, finish};
use super::*;
use crate::workspace::controls::picture::Zoom;

fn bmp() -> Vec<u8> {
    let (w, h) = (1408u32, 1024u32);
    let size = w * h * 3;
    let mut b = b"BM".to_vec();
    for v in [
        54 + size,
        0,
        54,
        40,
        w,
        h,
        (24 << 16) | 1,
        0,
        size,
        0,
        0,
        0,
        0,
    ] {
        b.extend(v.to_le_bytes());
    }
    b.resize(54 + size as usize, 140);
    b
}

fn message(win: &Window, f: &mut Files, kind: u32, flag: usize, mut pt: POINT) -> Result<()> {
    let hwnd = win.child(PICTURE);
    unsafe {
        ClientToScreen(hwnd, &mut pt).ok()?;
    }
    let (target, id) = if unsafe { GetCapture() } == win.handle {
        (win.handle, 0)
    } else {
        (hwnd, PICTURE)
    };
    let message = MSG {
        hwnd: target,
        message: kind,
        wParam: WPARAM(flag),
        pt,
        ..Default::default()
    };
    assert!(f.filter_pointer(win, id, &message));
    Ok(())
}

#[test]
#[ignore = "native picture preview on a separate test desktop"]
fn live_picture_owns_focus_wheel_drag_and_backdrop_without_clicking_through() -> Result<()> {
    let _keys = Keys::plain()?;
    let (sample, win, mut f) = Sample::open("live-picture")?;
    win.resize_hidden(920, 646)?;
    fs::write(sample.0.join("d.bmp"), bmp())?;
    fs::write(sample.0.join("e.png"), images::PNG)?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    unsafe {
        let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
    }
    f.layout(&win);
    choose(&mut f, &win, "d.bmp");
    win.focus(LIST);
    key(&win, &mut f, VIRTUAL_KEY(0), VK_SPACE)?;
    finish(&mut f, &win);
    win.finish_page();
    let picture = win.child(PICTURE);
    unsafe {
        UpdateWindow(picture).ok()?;
    }
    assert_eq!(win.focused(), PICTURE);
    assert_eq!(canvas(&f).zoom.get(), Zoom::Fit);
    for id in [PREVIEW_BUTTON, PREVIEW_NEXT, PIC_FIT, PIC_PLUS] {
        let child = win.child(id);
        let mut pt = POINT {
            x: win.px(12),
            y: win.px(12),
        };
        unsafe {
            ClientToScreen(child, &mut pt).ok()?;
        }
        assert_eq!(
            unsafe { WindowFromPoint(pt) },
            child,
            "covered control {id}"
        );
    }
    let v = canvas(&f).view();
    let origin = POINT {
        x: (v.area.left + v.area.right) / 2,
        y: (v.area.top + v.area.bottom) / 2,
    };
    for n in 0..2 {
        message(&win, &mut f, WM_MOUSEWHEEL, 60 << 16, origin)?;
        assert_eq!(canvas(&f).zoom.get() == Zoom::Fit, n == 0);
    }
    let old = canvas(&f).zoom.get();
    assert!(v.scale(old) > v.scale(Zoom::Fit));
    message(&win, &mut f, WM_LBUTTONDOWN, 1, origin)?;
    assert_eq!(unsafe { GetCapture() }, win.handle);
    let dest = POINT {
        x: origin.x - 24,
        y: origin.y,
    };
    message(&win, &mut f, WM_MOUSEMOVE, 1, dest)?;
    message(&win, &mut f, WM_LBUTTONUP, 0, dest)?;
    assert_ne!(unsafe { GetCapture() }, win.handle);
    assert_eq!(v.image(canvas(&f).zoom.get()).left, v.image(old).left - 24);
    key(&win, &mut f, VK_CONTROL, VK_1)?;
    assert_eq!(canvas(&f).zoom.get(), Zoom::ACTUAL);
    key(&win, &mut f, VK_CONTROL, VK_0)?;
    assert_eq!(canvas(&f).zoom.get(), Zoom::Fit);
    message(&win, &mut f, WM_LBUTTONDOWN, 1, origin)?;
    f.event(&win, Event::CaptureLost)?;
    assert_ne!(unsafe { GetCapture() }, win.handle);
    message(&win, &mut f, WM_LBUTTONDOWN, 1, origin)?;
    message(&win, &mut f, WM_MOUSEMOVE, 0, origin)?;
    assert_ne!(unsafe { GetCapture() }, win.handle);
    key(&win, &mut f, VIRTUAL_KEY(0), VK_RIGHT)?;
    finish(&mut f, &win);
    assert_eq!(canvas(&f).name, "e.png");
    assert_eq!(win.focused(), PICTURE);
    key(&win, &mut f, VIRTUAL_KEY(0), VK_ESCAPE)?;
    assert_eq!(win.focused(), LIST);
    assert_eq!(names(&win, &f), ["e.png"]);
    key(&win, &mut f, VIRTUAL_KEY(0), VK_SPACE)?;
    finish(&mut f, &win);
    let corner = POINT {
        x: win.px(5),
        y: win.px(5),
    };
    message(&win, &mut f, WM_LBUTTONDOWN, 1, corner)?;
    assert!(f.preview.is_some());
    message(&win, &mut f, WM_LBUTTONUP, 0, origin)?;
    assert!(f.preview.is_some());
    message(&win, &mut f, WM_LBUTTONDOWN, 1, corner)?;
    message(&win, &mut f, WM_LBUTTONUP, 0, corner)?;
    assert!(f.preview.is_none());
    assert_eq!(win.focused(), LIST);
    assert_eq!(names(&win, &f), ["e.png"]);
    assert_ne!(unsafe { GetCapture() }, win.handle);
    Ok(())
}
