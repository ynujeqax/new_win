use super::*;
use windows::Win32::Foundation::WPARAM;

fn grid() -> Result<(Window, Files)> {
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1584, 960)?;
    let mut f = Files::new(&mut win, "a".into(), vec![])?;
    f.layout(&win);
    assert!((DIVIDER..DIVIDER_END).all(|id| !win.tab_stop(id)));
    f.change(&win, SPLIT);
    assert!(win.tab_stop(DIVIDER));
    assert!(!win.tab_stop(DIVIDER + 1) && !win.tab_stop(DIVIDER + 2));
    f.change(&win, SPLIT);
    assert!(win.tab_stop(DIVIDER + 1) && !win.tab_stop(DIVIDER + 2));
    f.activate_pane(&win, 2);
    f.change(&win, SPLIT);
    assert!((DIVIDER..DIVIDER_END).all(|id| win.tab_stop(id)));
    Ok((win, f))
}

fn mouse(f: &mut Files, win: &Window, id: u16, message: u32, x: i32, y: i32) {
    let msg = MSG {
        message,
        pt: POINT {
            x: win.px(x),
            y: win.px(y),
        },
        wParam: WPARAM(usize::from(message != WM_LBUTTONUP)),
        hwnd: if id == 0 { win.handle } else { win.child(id) },
        ..Default::default()
    };
    assert!(f.filter_pointer(win, id, &msg));
}

#[test]
fn mouse_capture_reset_and_interruption_have_distinct_results() -> Result<()> {
    let (win, mut f) = grid()?;
    assert_eq!(win.placed(DIVIDER), Some([890, 110, 10, 753]));
    assert_eq!(win.placed(DIVIDER + 1), Some([224, 482, 666, 9]));
    assert_eq!(win.placed(DIVIDER + 2), Some([900, 482, 666, 9]));
    let original = f.tab().snapshot();
    for event in [
        Event::Layout,
        Event::Dismiss(win.handle),
        Event::CaptureLost,
        Event::Preferences,
    ] {
        mouse(&mut f, &win, DIVIDER, WM_LBUTTONDOWN, 893, 485);
        mouse(&mut f, &win, 0, WM_MOUSEMOVE, 1013, 600);
        assert_eq!(win.placed(DIVIDER), Some([1010, 110, 10, 753]));
        assert_eq!(win.placed(DIVIDER + 1), Some([224, 482, 786, 9]));
        assert_eq!(win.placed(DIVIDER + 2), Some([1020, 482, 546, 9]));
        f.event(&win, event)?;
        assert!(f.sizing.is_none());
        assert_ne!(unsafe { GetCapture() }, win.handle);
        assert!(f.tab().unchanged(&original));
    }
    mouse(&mut f, &win, DIVIDER + 2, WM_LBUTTONDOWN, 904, 485);
    mouse(&mut f, &win, 0, WM_MOUSEMOVE, 404, 405);
    assert!(f.key(&win, VK_ESCAPE, DIVIDER + 2));
    assert!(f.tab().unchanged(&original));
    mouse(&mut f, &win, DIVIDER + 2, WM_LBUTTONDOWN, 904, 485);
    mouse(&mut f, &win, 0, WM_LBUTTONUP, 404, 405);
    assert_eq!(win.placed(DIVIDER + 2), Some([900, 402, 666, 9]));
    assert_eq!(win.placed(DIVIDER + 1), Some([224, 482, 666, 9]));
    assert_eq!(f.tab().active, 2);
    assert!(f.sizing.is_none());
    mouse(&mut f, &win, DIVIDER + 2, WM_LBUTTONDBLCLK, 904, 405);
    assert!(f.tab().unchanged(&original));
    Ok(())
}

#[test]
fn arrows_and_home_are_reversible_until_confirmed() -> Result<()> {
    let (win, mut f) = grid()?;
    for (id, key, coordinate) in [
        (DIVIDER, VK_RIGHT, 0),
        (DIVIDER + 1, VK_DOWN, 1),
        (DIVIDER + 2, VK_DOWN, 1),
    ] {
        let start = win.placed(id).unwrap()[coordinate];
        for i in 1..=3 {
            assert!(f.key(&win, key, id));
            assert_eq!(win.placed(id).unwrap()[coordinate], start + i * 8);
        }
        assert!(f.key(&win, VK_ESCAPE, id));
        assert_eq!(win.placed(id).unwrap()[coordinate], start);
        assert!(f.key(&win, key, id));
        assert!(f.key(&win, VK_RETURN, id));
        assert!(f.sizing.is_none());
        assert!(f.key(&win, VK_HOME, id));
        assert_eq!(win.placed(id).unwrap()[coordinate], start);
        assert!(f.key(&win, VK_ESCAPE, id));
        assert_eq!(win.placed(id).unwrap()[coordinate], start + 8);
        assert!(f.key(&win, VK_HOME, id));
        assert!(!f.key(&win, VK_TAB, id));
        assert!(f.sizing.is_none());
    }
    f.action(&win, ZOOM);
    assert!((DIVIDER..DIVIDER_END).all(|id| !win.tab_stop(id)));
    f.action(&win, ZOOM);
    win.resize_hidden(765, 616)?;
    f.event(&win, Event::Layout)?;
    assert!((DIVIDER..DIVIDER_END).all(|id| !win.tab_stop(id)));
    assert_eq!(f.tab().splits, Splits::default());
    Ok(())
}

#[test]
fn pixel_deltas_scale_symmetrically_without_accumulating_rounding_errors() {
    for dpi in [96, 120, 144, 168, 192, 240] {
        for logical in 0..=1600 {
            let pixels = (logical * dpi as i32 + 48) / 96;
            assert_eq!(offset(pixels, dpi), logical);
            assert_eq!(offset(-pixels, dpi), -logical);
        }
    }
}
