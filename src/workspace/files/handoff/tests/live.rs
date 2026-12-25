//! The same test executable is the peer so Windows can check its image,
//! process start time and HWND. No extra application routes or test hooks.
use super::*;
use new_win::native::tasks::tab_pipe::{Channel, INVITE, Peer, Signal};
use windows::Win32::{
    Foundation::{HWND, POINT},
    UI::WindowsAndMessaging::*,
};

const HOST: &str = "NEW_WIN_TEST_TAB_WINDOW";

fn wait_for<T>(deadline: Instant, mut check: impl FnMut() -> Option<T>) -> T {
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(Instant::now() < deadline, "no response");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn launch(test: &str, win: &Window) -> Command {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    let module = module_path!().split_once("::").unwrap().1;
    cmd.args([
        "--exact",
        &format!("{module}::{test}"),
        "--ignored",
        "--test-threads=1",
    ])
    .env(HOST, (win.handle.0 as usize).to_string());
    cmd
}

#[test]
#[ignore = "starts two isolated Windows processes and exchanges a test frame"]
fn live_tab_exchange() {
    let win = Window::isolated(Surface::Files).unwrap();
    assert!(Peer::capture(win.handle).is_none());
    unsafe {
        let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
    }
    let until = Instant::now() + TIMEOUT;
    let pt = POINT { x: -1500, y: 280 };
    let payload = vec![0xb7; MAX_BYTES];
    if let Ok(host) = std::env::var(HOST) {
        let host = HWND(host.parse::<usize>().unwrap() as *mut _);
        let peer = Peer::capture(host).unwrap();
        assert_ne!(peer.pid(), std::process::id());
        let mut sender = Channel::offer(win.handle, peer, pt, &payload, until, || false).unwrap();
        sender.signal(Signal::Commit).unwrap();
        wait_for(until, || sender.poll(Signal::Accepted).unwrap());
        return;
    }
    let mut child = launch("live_tab_exchange", &win).spawn().unwrap();
    let mut msg = MSG::default();
    wait_for(until, || {
        assert!(child.try_wait().unwrap().is_none());
        unsafe { PeekMessageW(&mut msg, Some(win.handle), INVITE, INVITE, PM_REMOVE) }
            .as_bool()
            .then_some(())
    });
    let peer = Peer::capture(HWND(msg.wParam.0 as *mut _)).unwrap();
    assert_eq!(peer.pid(), child.id());
    let (mut receiver, point, bytes) =
        Channel::receive(peer, msg.lParam.0 as u32, until, || false).unwrap();
    assert_eq!(point, pt);
    assert_eq!(bytes, payload);
    receiver.signal(Signal::Ready).unwrap();
    wait_for(until, || receiver.poll(Signal::Commit).unwrap());
    receiver.signal(Signal::Accepted).unwrap();
    drop(receiver);
    assert!(child.wait().unwrap().success());
    assert!(peer.window().is_none());
}

use windows::Win32::Foundation::{RECT, WPARAM};

fn place(win: &Window, y: i32) {
    unsafe {
        SetWindowPos(
            win.handle,
            Some(HWND_TOP),
            80,
            y,
            820,
            470,
            SWP_SHOWWINDOW | SWP_NOACTIVATE,
        )
        .unwrap();
    }
}

fn tab_point(hwnd: HWND) -> POINT {
    let mut rect = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &mut rect).unwrap();
    }
    POINT {
        x: rect.left + 15,
        y: rect.top + 12,
    }
}

// Run real WAKE, timer and invitation dispatch on both sides of a move.
// Negative cases below deliberately pause at specific handshake steps.
// A window takes and gives tabs only when it is open, so `start` waits for it.
fn pump_until(win: &Window, files: &mut Files, expected: usize, start: impl Fn(&mut Files)) {
    const LIMIT: usize = 100;
    const OPEN: usize = 101;
    struct Monitor<'a, F>(&'a mut Files, usize, F);
    impl<F: Fn(&mut Files)> Screen for Monitor<'_, F> {
        fn event(&mut self, win: &Window, event: Event) -> Result<()> {
            assert!(!matches!(event, Event::Timer(LIMIT)), "transfer timed out");
            if matches!(event, Event::Timer(OPEN)) {
                if Peer::capture(win.handle).is_some() {
                    win.stop_timer(OPEN);
                    self.2(self.0);
                }
                return Ok(());
            }
            self.0.event(win, event)?;
            if self.0.tabs.len() == self.1 {
                win.close();
            }
            Ok(())
        }
    }
    let list = files.list();
    assert!(win.try_timer(LIMIT, TIMEOUT.as_millis() as u32));
    assert!(win.try_timer(OPEN, 20));
    win.pump(&mut Monitor(files, expected, start), list)
        .unwrap();
    win.stop_timer(LIMIT);
    assert_eq!(files.tabs.len(), expected);
}

fn send_grid(host: HWND, scenario: &str) {
    // The window of the host may still be opening.
    let peer = wait_for(Instant::now() + TIMEOUT, || Peer::capture(host));
    assert_ne!(peer.pid(), std::process::id());
    let path = std::env::temp_dir().join(format!("new_win-adopt-{}", peer.pid()));
    let mut pane = Pane::new(path.clone(), "Folder");
    pane.begin_read();
    let read = pane.pending.take().unwrap();
    assert!(pane.commit(
        read,
        Move::Refresh,
        path.clone(),
        Listing::read(&path, || false).unwrap()
    ));
    pane.select_one(Some(0));
    let mut tab = Tab::new(pane);
    tab.split();
    tab.split();
    tab.active = 2;
    tab.split();
    tab.active = 3;
    use new_win::files::split::Divider;
    tab.splits.resize(Divider::Columns, 1010, 412);
    tab.splits.resize(Divider::Left, 809, 254);
    tab.splits.resize(Divider::Right, 809, 501);
    tab.panes[0].set_selection(Selection {
        rows: vec![0, 2],
        focus: Some(2),
        mark: Some(0),
    });
    tab.panes[0].gallery = true;
    tab.panes[1].draft = Some("draft".into());
    tab.panes[3].filter = "item".into();
    tab.panes[3].searching = true;
    tab.panes[3].rebuild();
    let mut win = Window::isolated(Surface::Files).unwrap();
    let mut files = Files::with_tab(&mut win, tab, vec![]).unwrap();
    files
        .tabs
        .push(Tab::new(Pane::new("neighbour".into(), "Folder")));
    if scenario == "append" {
        files.active = 1;
        files.pane_mut().draft = Some("untouched".into());
    }
    place(&win, 290);
    files.show_tab(&win);
    win.finish_page();
    if scenario == "accept" {
        pump_until(&win, &mut files, 1, |files| {
            drag(&win, files, host, scenario)
        });
        assert!(unsafe { IsWindowEnabled(win.handle) }.as_bool());
        assert_eq!(files.pane().address(), "neighbour");
        return;
    }
    drag(&win, &mut files, host, scenario);
    let reply = files.jobs.inbox.recv_timeout(TIMEOUT).unwrap();
    let Reply::Prepared(token, result) = reply else {
        panic!("wrong response")
    };
    if scenario == "escape" {
        assert!(files.key(&win, VK_ESCAPE, LIST));
    }
    files.prepared(&win, token, result);
    if matches!(scenario, "close" | "append" | "moved") {
        assert!(files.committing());
        assert_eq!(files.tabs.len(), 2);
    }
    wait_for(Instant::now() + TIMEOUT, || {
        files.event(&win, Event::Timer(HANDOFF_TIMER)).unwrap();
        files.handoff.is_none().then_some(())
    });
    assert!(unsafe { IsWindowEnabled(win.handle) }.as_bool());
    if scenario == "append" {
        assert_eq!(files.tabs.len(), 1);
        assert_eq!(files.active, 0);
        assert_eq!(win.value(ADDRESS), "untouched");
        return;
    }
    assert_eq!(files.tabs.len(), 2);
    assert_eq!(files.tab().panes[1].address(), "draft");
    assert_eq!(files.pane().filter, "item");
    verify_group(&win, &files);
}

/// Carries the first tab to the window of the host and lets it go there.
fn drag(win: &Window, files: &mut Files, host: HWND, scenario: &str) {
    let press = MSG {
        message: WM_LBUTTONDOWN,
        wParam: WPARAM(1),
        pt: tab_point(win.child(TAB)),
        ..Default::default()
    };
    let slot = if scenario == "append" { ADD_TAB } else { TAB };
    let hit = unsafe { GetDlgItem(Some(host), slot as i32) }.unwrap();
    let pt = tab_point(hit);
    assert_eq!(unsafe { WindowFromPoint(pt) }, hit);
    assert!(files.tab_pointer(win, TAB, &press));
    assert!(files.tab_pointer(
        win,
        0,
        &MSG {
            message: WM_MOUSEMOVE,
            pt,
            ..press
        }
    ));
    // Release directly on the previous marker. It must not cover the target.
    let release = if scenario == "accept" {
        POINT { x: pt.x - 15, ..pt }
    } else {
        pt
    };
    assert!(files.tab_pointer(
        win,
        0,
        &MSG {
            message: WM_LBUTTONUP,
            pt: release,
            ..Default::default()
        }
    ));
    assert!(files.handoff.is_some());
}

fn verify_group(win: &Window, files: &Files) {
    let p = &files.tab().panes[0];
    assert!(p.gallery);
    assert!(!files.tab().panes[1].gallery);
    assert_eq!(p.selection.rows, [0, 2]);
    assert_eq!((p.selection.focus, p.selection.mark), (Some(2), Some(0)));
    assert_eq!(p.view.value(0, 0), "item.txt");
    assert_eq!(p.view.value(2, 0), "zebra.txt");
    assert_eq!(Selection::read(win.child(LIST)), p.selection);
    assert_eq!(win.selection(LIST), None);
    assert!(!files.size_requested());
}

#[test]
#[ignore = "moves disposable four-pane tabs between native Windows processes"]
fn live_tab_adoption() {
    if let Ok(host) = std::env::var(HOST) {
        return send_grid(
            HWND(host.parse::<usize>().unwrap() as *mut _),
            &std::env::var("NEW_WIN_DROP_CASE").unwrap(),
        );
    }
    let root = std::env::temp_dir().join(format!("new_win-adopt-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("item.txt"), "test").unwrap();
    fs::write(root.join("report.pdf"), "middle").unwrap();
    fs::write(root.join("zebra.txt"), "last").unwrap();
    for scenario in ["accept", "append", "escape", "decline", "moved", "close"] {
        let (win, mut files) = setup().unwrap();
        place(&win, 55);
        files.show_tab(&win);
        win.finish_page();
        let mut child = launch("live_tab_adoption", &win)
            .env("NEW_WIN_DROP_CASE", scenario)
            .spawn()
            .unwrap();
        if scenario == "accept" {
            pump_until(&win, &mut files, 3, |_| ());
            assert_eq!(files.active, 0);
            assert_eq!(files.tab().panes.len(), 4);
            assert_eq!(files.tab().active, 3);
            assert_eq!(files.tab().bounds(1, 1010, 809), (0, 263, 412, 546));
            assert_eq!(files.tab().bounds(3, 1010, 809), (422, 510, 588, 299));
            assert_eq!(files.tab().panes[1].address(), "draft");
            assert_eq!(files.pane().filter, "item");
            assert_eq!(files.pane().entry().unwrap().name, "item.txt");
            verify_group(&win, &files);
            assert!(child.wait().unwrap().success());
            continue;
        }
        let until = Instant::now() + TIMEOUT;
        let mut msg = MSG::default();
        wait_for(until, || {
            assert!(child.try_wait().unwrap().is_none());
            unsafe { PeekMessageW(&mut msg, Some(win.handle), INVITE, INVITE, PM_REMOVE) }
                .as_bool()
                .then_some(())
        });
        let source = HWND(msg.wParam.0 as *mut _);
        assert_eq!(Peer::capture(source).unwrap().pid(), child.id());
        files
            .event(&win, Event::TabInvite(msg.wParam.0, msg.lParam.0 as u32))
            .unwrap();
        let Reply::Arrival(token, delivery) = files.jobs.inbox.recv_timeout(TIMEOUT).unwrap()
        else {
            panic!("wrong response")
        };
        if scenario == "decline" {
            assert!(files.key(&win, VK_ESCAPE, LIST));
        }
        files.receive_offer(&win, token, delivery);
        assert_eq!(files.tabs.len(), 2);
        if scenario == "moved" {
            place(&win, 165);
        }
        if scenario == "close" {
            wait_for(until, || {
                (!unsafe { IsWindowEnabled(source) }.as_bool()).then_some(())
            });
            drop(files);
            drop(win);
        } else {
            wait_for(until, || {
                files.event(&win, Event::Timer(ARRIVAL_TIMER)).unwrap();
                files.arrival.is_none().then_some(())
            });
            if scenario == "append" {
                assert_eq!(files.tabs.len(), 3);
                assert_eq!(files.active, 2);
                assert_eq!(files.tab().panes.len(), 4);
                assert_eq!(files.tabs[0].pane().address(), "A");
                verify_group(&win, &files);
            } else {
                assert_eq!(files.tabs.len(), 2);
                assert_eq!(files.pane().address(), "A");
            }
        }
        assert!(child.wait().unwrap().success(), "{scenario}");
    }
    fs::remove_file(root.join("item.txt")).unwrap();
    fs::remove_file(root.join("report.pdf")).unwrap();
    fs::remove_file(root.join("zebra.txt")).unwrap();
    fs::remove_dir(root).unwrap();
}
