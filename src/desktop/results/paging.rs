use super::*;
use new_win::start::menu::Layout;

fn search(width: i32) -> Result<Ui> {
    let mut ui = Ui::new()?;
    ui.menu.resize(Layout::fit(width + 24, 448));
    ui.menu.replace_catalog(Index::new(
        (0..16)
            .map(|i| App {
                id: i.to_string(),
                name: format!("Orbit Studio {i:02}"),
            })
            .collect(),
    ));
    ui.icon_request = true;
    ui.window.set_query("orbit")?;
    ui.sync_query();
    Ok(ui)
}

#[test]
fn paging_expires_pending_row_and_arrow_focus_but_keeps_the_chosen_app() -> Result<()> {
    for width in [410, 640] {
        let mut ui = search(width)?;
        ui.choose_result(2, false);
        let chosen = ui.target(FIRST + 2).unwrap();
        assert!(!ui.page(-1));
        assert_eq!(ui.next_focus, Some(FIRST + 2));

        assert!(ui.page(1));
        assert_ne!(ui.target(FIRST + 2).unwrap(), chosen);
        assert_eq!(ui.next_focus, Some(EDIT));
        assert_eq!(ui.menu.selected().and_then(Slot::app), Some(&chosen));
        assert_eq!(ui.menu.selected_slot(), None);

        ui.next_focus = Some(PIN + 2);
        assert!(ui.page(-1));
        assert_eq!(ui.next_focus, Some(EDIT));
        assert_eq!(ui.menu.selected_slot(), Some(2));
        assert_eq!(ui.menu.selected().and_then(Slot::app), Some(&chosen));
    }
    Ok(())
}

#[test]
fn reflow_on_an_unselected_arrow_does_not_choose_its_app() -> Result<()> {
    let mut ui = search(640)?;
    ui.choose_result(2, false);
    let chosen = ui.target(FIRST + 2).unwrap();
    // Shift+Tab can reach the previous arrow without activating it.
    ui.next_focus = Some(PIN + 1);
    ui.resize_menu(ui.menu.layout);
    assert_eq!(ui.menu.selected().and_then(Slot::app), Some(&chosen));
    assert_eq!(ui.next_focus, Some(PIN + 1));
    Ok(())
}

#[test]
fn resizing_keeps_focus_on_the_same_result_or_returns_it_to_search() -> Result<()> {
    // On the second page, this row moves to the last visible slot. The next one
    // falls just outside the resized page.
    for (width, capacity, last, new_width, new_capacity) in
        [(640, 5, 0, 410, 6), (410, 6, 3, 640, 5)]
    {
        for row in [last, last + 1] {
            let mut ui = search(width)?;
            assert!(ui.page(1));
            assert_eq!(ui.menu.visible(), capacity);
            ui.choose_result(row, false);
            let chosen = ui.target(FIRST + row as u16).unwrap();

            ui.resize_menu(Layout::fit(new_width + 24, 448));
            assert_eq!(ui.menu.visible(), new_capacity);
            assert_eq!(ui.menu.selected().and_then(Slot::app), Some(&chosen));
            if row == last {
                let moved = FIRST + (new_capacity - 1) as u16;
                assert_eq!(ui.next_focus, Some(moved));
                assert_eq!(ui.target(moved).as_ref(), Some(&chosen));
            } else {
                assert_eq!(ui.menu.selected_slot(), None);
                assert_eq!(ui.next_focus, Some(EDIT));
            }
        }
    }
    Ok(())
}

fn key(ui: &mut Ui, key: VIRTUAL_KEY) -> Result<bool> {
    let _keys = crate::test_input::Keys::plain()?;
    ui.key(&MSG {
        hwnd: ui.window.child(ui.window.focus_id()),
        message: WM_KEYDOWN,
        wParam: WPARAM(key.0 as usize),
        ..Default::default()
    })
}

#[test]
#[ignore = "native Start focus and wheel messages on a separate test desktop"]
fn live_search_wheel_clears_reused_tiles_but_explicit_page_keys_keep_the_slot() -> Result<()> {
    use new_win::start::groups::Pin;
    let mut ui = Ui::new()?;
    ui.icon_request = true;
    ui.menu.resize(Layout::fit(664, 448));
    let apps: Vec<_> = (0..40)
        .map(|i| App {
            id: i.to_string(),
            name: format!("Orbit Studio {i:02}"),
        })
        .collect();
    ui.menu.settings.pins = apps.iter().cloned().map(Pin::App).collect();
    ui.menu.replace_catalog(Index::new(apps));
    ui.redraw()?;
    ui.window.show();
    for view in [View::Home, View::Catalog] {
        if view == View::Catalog {
            ui.menu.toggle_catalog();
            ui.redraw()?;
        }
        assert_eq!(ui.menu.view(), view);
        let id = FIRST + 1;
        ui.window.focus(id);
        let original = ui.target(id).unwrap();
        assert!(key(&mut ui, VK_NEXT)?);
        assert_eq!(ui.menu.page(), 1);
        assert_eq!(ui.window.focus_id(), id);
        assert_ne!(ui.target(id).unwrap(), original);
        ui.dispatch(&MSG {
            hwnd: ui.window.child(id),
            message: WM_MOUSEWHEEL,
            wParam: WPARAM(120 << 16),
            ..Default::default()
        })?;
        assert_eq!(ui.menu.page(), 0);
        assert_eq!(ui.target(id), Some(original));
        assert_eq!(ui.window.focus_id(), EDIT);
        assert!(!ui.launching);
    }
    Ok(())
}

#[test]
#[ignore = "native Start focus and wheel messages on a separate test desktop"]
fn live_search_paging_does_not_activate_a_reused_result() -> Result<()> {
    let mut ui = search(640)?;
    ui.redraw()?;
    ui.window.show();
    for _ in 0..3 {
        assert!(key(&mut ui, VK_DOWN)?);
    }
    assert_eq!(ui.window.focus_id(), FIRST + 2);
    let chosen = ui.target(FIRST + 2).unwrap();
    ui.dispatch(&MSG {
        hwnd: ui.window.child(FIRST + 2),
        message: WM_MOUSEWHEEL,
        wParam: WPARAM((-120_i16 as u16 as usize) << 16),
        ..Default::default()
    })?;
    assert_eq!(ui.menu.page(), 1);
    assert_ne!(ui.target(FIRST + 2).unwrap(), chosen);
    assert_eq!(ui.menu.selected().and_then(Slot::app), Some(&chosen));

    // Check these preconditions before Enter so a regression cannot reach Shell.
    assert_eq!(ui.window.focus_id(), EDIT);
    assert!(!key(&mut ui, VK_SPACE)?);
    assert_eq!(ui.window.focus_id(), EDIT);
    assert!(ui.menu.default_target().is_none());
    assert!(key(&mut ui, VK_RETURN)?);
    assert!(!ui.launching);
    assert_eq!(ui.window.focus_id(), FIRST + 2);
    assert_eq!(ui.target(FIRST + 2).as_ref(), Some(&chosen));

    assert!(key(&mut ui, VK_NEXT)?);
    assert_eq!(ui.menu.page(), 1);
    assert_eq!(ui.window.focus_id(), EDIT);
    ui.window.focus(PIN + 2);
    assert_eq!(ui.window.focus_id(), PIN + 2);
    assert!(key(&mut ui, VK_PRIOR)?);
    assert_eq!(ui.menu.page(), 0);
    assert_eq!(ui.window.focus_id(), EDIT);
    assert_eq!(ui.menu.selected().and_then(Slot::app), Some(&chosen));

    ui.window.focus(PRIMARY);
    assert!(key(&mut ui, VK_NEXT)?);
    assert_eq!(ui.menu.page(), 1);
    assert_eq!(ui.window.focus_id(), PRIMARY);
    assert_eq!(ui.target(PRIMARY).as_ref(), Some(&chosen));
    ui.window.focus(FIRST + 1);
    assert!(key(&mut ui, VK_PRIOR)?);
    assert_eq!(ui.window.focus_id(), EDIT);
    assert!(!key(&mut ui, VK_SPACE)?);
    {
        let _keys = crate::test_input::Keys::plain()?;
        ui.dispatch(&MSG {
            hwnd: ui.window.child(EDIT),
            message: WM_CHAR,
            wParam: WPARAM(' ' as usize),
            lParam: LPARAM(1),
            ..Default::default()
        })?;
    }
    assert!(ui.window.text(EDIT).contains(' '));
    assert!(!ui.launching);
    Ok(())
}
