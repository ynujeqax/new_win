use super::*;
use crate::test_input::Keys;
use crate::workspace::controls::{row_bounds, send};
use windows::Win32::{
    Graphics::Gdi::ClientToScreen,
    System::SystemServices::MK_LBUTTON,
    UI::Controls::{
        LIST_VIEW_ITEM_STATE_FLAGS, LVIS_FOCUSED, LVIS_SELECTED, LVITEMW, LVM_GETCOLUMNWIDTH,
        LVM_SETITEMSTATE, NM_DBLCLK, NMHDR, NMITEMACTIVATE,
    },
    UI::Input::KeyboardAndMouse::SetKeyboardState,
};

const PID: u32 = 3_000_000_001;
const START: u64 = 133_000_000_000_000_000;

fn sample(start: u64) -> Sample {
    let rows = [(PID, start), (PID + 1, START)]
        .map(|(pid, started)| processes::Process {
            pid,
            started: Some(started),
            name: "demo.exe".into(),
            image: Some(r"C:\fixture\demo.exe".into()),
            cpu_ticks: None,
            working_set: None,
            handles: None,
            bytes: None,
            efficient: false,
            threads: 1,
        })
        .into();
    Sample {
        rows,
        system: Default::default(),
        at: Instant::now(),
        graphics: Default::default(),
    }
}

fn deliver(win: &Window, manager: &mut Manager, expected: Option<usize>) -> Result<()> {
    let mut opened = Vec::new();
    for event in win.take_events() {
        if let Event::Open(TABLE, index) = event {
            opened.push(index);
        }
        if matches!(event, Event::Selection(TABLE) | Event::Open(TABLE, _)) {
            manager.event(win, event)?;
        }
    }
    assert_eq!(opened, expected.as_slice());
    Ok(())
}

fn deliver_sample(win: &Window, manager: &mut Manager, started: u64) -> Result<()> {
    assert!(manager.processes_visible(win));
    assert!(!win.minimized());
    // The mouse rests, so a new process may take the line of the old one.
    manager.mouse = None;
    manager.reading = true;
    manager
        .jobs
        .out
        .send(Reply::Processes(Ok(sample(started))))
        .unwrap();
    manager.event(win, Event::Ready)?;
    assert!(!manager.reading);
    Ok(())
}

fn click(win: &Window, manager: &mut Manager, index: usize, message: u32) -> Result<()> {
    // The message loop does this after every event.
    win.finish_page();
    let table = win.child(TABLE);
    let bounds = row_bounds(table, index).unwrap();
    let x = if index == 0 {
        // On the name: the arrow before it opens the group with one press.
        bounds.left + win.px(60)
    } else {
        // Exercise the real first press and native notification in the PID column.
        bounds.left + send(table, LVM_GETCOLUMNWIDTH, 0, 0) as i32 + win.px(12)
    };
    let y = (bounds.top + bounds.bottom) / 2;
    let point = LPARAM(((y << 16) | x) as isize);
    let mut screen = POINT { x, y };
    unsafe { ClientToScreen(table, &mut screen).ok()? };
    assert_eq!(win.row_at(TABLE, screen), Some(index));
    let msg = MSG {
        hwnd: table,
        message,
        wParam: WPARAM(MK_LBUTTON.0 as usize),
        lParam: point,
        pt: screen,
        ..Default::default()
    };
    let _keys = Keys::plain()?;
    assert!(!held(VK_MENU) && !held(VK_CONTROL) && !held(VK_SHIFT));
    // The Manager pump sends double-clicks directly to the native list.
    if message == WM_LBUTTONDOWN {
        assert!(!manager.filter_pointer(win, TABLE, &msg));
        manager.pointer(win, TABLE, message);
        assert!(manager.holding);
    }
    // The list can consume the release synchronously during drag detection.
    unsafe { PostMessageW(Some(table), WM_LBUTTONUP, WPARAM(0), point)? };
    send(table, message, msg.wParam.0, point.0);
    deliver(win, manager, (message == WM_LBUTTONDBLCLK).then_some(index))?;
    let mut up = MSG::default();
    let pending = unsafe {
        PeekMessageW(&mut up, Some(table), WM_LBUTTONUP, WM_LBUTTONUP, PM_REMOVE).as_bool()
    };
    if pending {
        assert_eq!(up.message, WM_LBUTTONUP);
        up.pt = screen;
        assert!(!manager.filter_pointer(win, TABLE, &up));
    }
    // Always finish the synthetic gesture in Manager. Only the queued
    // release still needs dispatch to the native list.
    manager.pointer(win, TABLE, WM_LBUTTONUP);
    assert!(!manager.holding);
    if pending {
        unsafe { DispatchMessageW(&up) };
        deliver(win, manager, None)?;
    }
    Ok(())
}

fn key(win: &Window, manager: &mut Manager, key: VIRTUAL_KEY) -> Result<()> {
    let msg = MSG {
        hwnd: win.child(win.focused()),
        message: WM_KEYDOWN,
        wParam: WPARAM(usize::from(key.0)),
        lParam: LPARAM(1),
        ..Default::default()
    };
    let _keys = Keys::plain()?;
    assert!(win.keyboard(manager, &msg));
    deliver(win, manager, None)
}

fn hidden_process_table() -> Result<(Window, Manager, usize)> {
    let mut win = Window::isolated(Surface::Manager)?;
    win.resize_hidden(1000, 520)?;
    let mut m = Manager::new(&mut win)?;
    m.layout(&win);
    m.model.update(sample(START));
    m.selected = m.model.rows[0].key.clone();
    m.expand(&win, Some(true));
    m.selected = Some(Key::Process(PID, START));
    m.render(&win, true);
    let index = win.selection(TABLE).unwrap();
    Ok((win, m, index))
}

#[test]
fn refresh_recovers_a_consumed_release_only_after_both_buttons_are_up() -> Result<()> {
    let (win, mut m, _) = hidden_process_table()?;
    let _plain = Keys::plain()?;
    m.reading = true; // Keep refresh from starting a background worker.
    for (message, button) in [(WM_LBUTTONDOWN, VK_LBUTTON), (WM_RBUTTONDOWN, VK_RBUTTON)] {
        m.pointer(&win, TABLE, message);
        {
            let _held = Keys::with(Some(button))?;
            // Somebody moves and presses the real mouse meanwhile.
            unsafe { SetKeyboardState(&[0; 256])? };
            m.refresh(&win);
            assert!(m.holding && m.reading);
        }
        // Native drag detection consumed the release before the controller saw it.
        unsafe { SetKeyboardState(&[0x80; 256])? };
        m.refresh(&win);
        assert!(!m.holding && m.reading);
    }
    Ok(())
}

#[test]
fn held_press_discards_a_sample_and_release_does_not_retarget_a_reused_pid() -> Result<()> {
    let (win, mut m, row) = hidden_process_table()?;
    let original = Key::Process(PID, START);
    m.remember_press(Some(row));
    m.pointer(&win, TABLE, WM_LBUTTONDOWN);
    assert!(m.holding);
    deliver_sample(&win, &mut m, START + 1)?;
    assert_eq!(m.model.index(Some(&original)), Some(row));
    assert_eq!(m.selected.as_ref(), Some(&original));
    assert_eq!(win.selection(TABLE), Some(row));

    m.pointer(&win, TABLE, WM_LBUTTONUP);
    assert!(!m.holding);
    assert_eq!(m.model.index(Some(&original)), Some(row));
    deliver_sample(&win, &mut m, START + 2)?;
    let replacement = Key::Process(PID, START + 2);
    assert_eq!(m.model.index(Some(&replacement)), Some(row));
    assert!(m.selected.is_none() && win.selection(TABLE).is_none());

    // Even a matching native selection must not validate the old press.
    m.selected = Some(replacement.clone());
    m.render(&win, true);
    assert_eq!(win.selection(TABLE), Some(row));
    assert_eq!(
        m.first_click.as_ref().unwrap().key.as_ref(),
        Some(&original)
    );
    m.event(&win, Event::Open(TABLE, row))?;
    assert!(m.properties.is_none());
    m.remember_press(Some(row));
    m.event(&win, Event::Open(TABLE, row))?;
    assert_eq!(m.properties.as_ref().unwrap().row.key, Some(replacement));
    Ok(())
}

#[test]
fn double_click_uses_the_hit_row_outside_the_first_column() -> Result<()> {
    let (win, mut m, index) = hidden_process_table()?;
    let table = win.child(TABLE);
    let bounds = row_bounds(table, index).unwrap();
    let notify = |from, x, y, reported| {
        let item = NMITEMACTIVATE {
            hdr: NMHDR {
                hwndFrom: from,
                idFrom: usize::from(TABLE),
                code: NM_DBLCLK,
            },
            iItem: reported,
            ptAction: POINT { x, y },
            ..Default::default()
        };
        send(
            win.handle,
            WM_NOTIFY,
            usize::from(TABLE),
            std::ptr::from_ref(&item) as isize,
        );
    };
    let y = (bounds.top + bounds.bottom) / 2;
    let mut x = bounds.left;
    m.remember_press(Some(index));
    notify(win.child(USERS), x + 4, y, index as i32);
    deliver(&win, &mut m, None)?;
    assert!(m.properties.is_none());
    for column in 0..3 {
        x += send(table, LVM_GETCOLUMNWIDTH, column, 0) as i32;
        m.remember_press(Some(index));
        // Outside the first label, Windows may omit the index or supply a stale one.
        notify(table, x + 4, y, if column == 0 { -1 } else { 0 });
        deliver(&win, &mut m, Some(index))?;
        assert_eq!(m.properties.as_ref().unwrap().row.pid, Some(PID));
        m.close_properties(&win);
    }
    m.remember_press(Some(index));
    notify(
        table,
        x + 4,
        bounds.bottom + 4 * (bounds.bottom - bounds.top),
        index as i32,
    );
    deliver(&win, &mut m, None)?;
    assert!(m.properties.is_none());
    Ok(())
}

#[test]
#[ignore = "native process list notifications on a separate test desktop"]
fn live_process_activation_keeps_the_instance_from_the_first_click() -> Result<()> {
    let mut win = Window::isolated(Surface::Manager)?;
    win.resize_hidden(1000, 520)?;
    let mut m = Manager::new(&mut win)?;
    m.layout(&win);
    m.model.update(sample(START));
    m.render(&win, true);
    unsafe {
        let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
    }
    win.focus(TABLE);
    assert_eq!(win.focused(), TABLE);

    click(&win, &mut m, 0, WM_LBUTTONDOWN)?;
    assert!(matches!(m.selected, Some(Key::Group(_))));
    assert!(m.properties.is_none() && m.model.expanded.is_empty());
    click(&win, &mut m, 0, WM_LBUTTONDBLCLK)?;
    assert!(m.properties.is_none());
    assert_eq!(m.model.rows.len(), 3);

    let original = Key::Process(PID, START);
    let row = m.model.index(Some(&original)).unwrap();
    click(&win, &mut m, row, WM_LBUTTONDOWN)?;
    assert_eq!(m.selected.as_ref(), Some(&original));
    assert!(m.properties.is_none());
    click(&win, &mut m, row, WM_LBUTTONDBLCLK)?;
    for keyboard in [false, true] {
        if keyboard {
            key(&win, &mut m, VK_RETURN)?;
        }
        assert_eq!(
            m.properties.as_ref().unwrap().row.key.as_ref(),
            Some(&original)
        );
        assert_eq!(win.focused(), PROPERTY_TEXT);
        key(&win, &mut m, VK_ESCAPE)?;
        assert!(m.properties.is_none());
        assert_eq!(win.focused(), TABLE);
        assert_eq!(win.selection(TABLE), Some(row));
    }

    // The same PID and list index now belong to a different instance.
    click(&win, &mut m, row, WM_LBUTTONDOWN)?;
    let press = m.first_click.as_ref().unwrap();
    assert_eq!(press.index, row);
    assert_eq!(press.key.as_ref(), Some(&original));
    assert_eq!(press.pid, Some(PID));
    deliver_sample(&win, &mut m, START + 1)?;
    let replacement = Key::Process(PID, START + 1);
    assert_eq!(m.model.index(Some(&replacement)), Some(row));
    assert!(m.selected.is_none() && win.selection(TABLE).is_none());

    // Force the native selection notification before NM_DBLCLK. Comparing
    // only the current selection with the index would now open the wrong row.
    let flags = LIST_VIEW_ITEM_STATE_FLAGS(LVIS_FOCUSED.0 | LVIS_SELECTED.0);
    let state = LVITEMW {
        stateMask: flags,
        state: flags,
        ..Default::default()
    };
    send(
        win.child(TABLE),
        LVM_SETITEMSTATE,
        row,
        std::ptr::from_ref(&state) as isize,
    );
    deliver(&win, &mut m, None)?;
    assert_eq!(m.selected.as_ref(), Some(&replacement));
    click(&win, &mut m, row, WM_LBUTTONDBLCLK)?;
    assert!(m.properties.is_none());
    click(&win, &mut m, row, WM_LBUTTONDOWN)?;
    click(&win, &mut m, row, WM_LBUTTONDBLCLK)?;
    assert_eq!(m.properties.as_ref().unwrap().row.key, Some(replacement));
    Ok(())
}
