use super::*;
use new_win::start::paths::Query;
use std::fs;

#[test]
fn a_delayed_open_rejection_cannot_overwrite_new_folder_status() -> Result<()> {
    let root = std::env::temp_dir().join(format!("nw-delayed-open-{}", std::process::id()));
    fs::create_dir(&root)?;
    let next = root.join("next");
    fs::create_dir(&next)?;
    let (win, mut f) = fixture()?;
    f.read(&win, root.clone(), Move::Open);
    complete(&mut f, &win);
    let origin = Arc::downgrade(&f.pane().location.listing);
    f.open_ready(&win, origin.clone(), Err(io::ErrorKind::InvalidData.into()));
    assert!(win.value(STATUS).contains("F5"));
    f.read(&win, next, Move::Open);
    complete(&mut f, &win);
    let status = win.value(STATUS);
    assert!(!status.contains("F5"));
    f.launching = true;
    f.jobs
        .out
        .send(Reply::Open(origin, Err(io::ErrorKind::InvalidData.into())))
        .unwrap();
    f.ready(&win);
    assert!(!f.launching);
    assert_eq!(win.value(STATUS), status);
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn replacing_a_visible_file_before_space_does_not_preview_its_successor() -> Result<()> {
    let root = std::env::temp_dir().join(format!("nw-preview-row-{}", std::process::id()));
    fs::create_dir(&root)?;
    let path = root.join("same.txt");
    fs::write(&path, b"first")?;
    let (win, mut f) = fixture()?;
    f.read(&win, root.clone(), Move::Open);
    complete(&mut f, &win);
    win.rows(LIST, f.pane().view.clone(), Some(0), true);
    f.select(&win, LIST);
    let stamp = f.pane().entry().unwrap().modified.unwrap();
    fs::rename(&path, root.join("original.txt"))?;
    fs::write(&path, b"other")?;
    fs::File::options()
        .write(true)
        .open(&path)?
        .set_modified(stamp)?;
    let show = |f: &mut Files| {
        f.preview(&win);
        let Reply::Preview(token, data) = f.next_reply() else {
            panic!("preview")
        };
        f.show_text(&win, token, data);
        let shown = [win.value(PREVIEW), win.value(PICTURE)];
        f.end_preview(&win);
        shown
    };
    let [text, card] = show(&mut f);
    assert!(text.is_empty() && card.contains("F5"));
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    assert_eq!(f.pane().path(), Some(path));
    assert_eq!(show(&mut f)[0], "other");
    assert_eq!(fs::read(root.join("original.txt"))?, b"first");
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn replacing_a_folder_blocks_enter_tabs_and_panes_until_original_returns() -> Result<()> {
    let root = std::env::temp_dir().join(format!("nw-row-navigation-{}", std::process::id()));
    fs::create_dir(&root)?;
    let child = root.join("folder");
    fs::create_dir(&child)?;
    fs::write(child.join("original.txt"), b"one")?;
    let (win, mut f) = fixture()?;
    f.read(&win, root.clone(), Move::Open);
    complete(&mut f, &win);
    win.rows(LIST, f.pane().view.clone(), Some(0), true);
    f.select(&win, LIST);
    let back = f.pane().location.back().map(Path::to_owned);
    fs::rename(&child, root.join("moved"))?;
    fs::create_dir(&child)?;
    fs::write(child.join("wrong.txt"), b"other")?;
    f.activate(&win);
    complete(&mut f, &win);
    assert_eq!(f.pane().location.path, root);
    assert_eq!(f.pane().location.back(), back.as_deref());
    assert!(f.pane().message.contains("changed"));
    for command in [OPEN_TAB, OPEN_PANE] {
        f.action(&win, command);
        complete(&mut f, &win);
        assert!(f.pane().unavailable && !f.pane().loaded);
        assert_eq!(f.pane().view.len(), 0);
        f.action(&win, REFRESH);
        complete(&mut f, &win);
        assert!(f.pane().unavailable && !f.pane().loaded);
        if command == OPEN_TAB {
            f.change(&win, CLOSE_TAB);
        }
    }
    fs::rename(&child, root.join("replacement"))?;
    fs::rename(root.join("moved"), &child)?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    assert!(f.pane().ready());
    assert_eq!(f.pane().view.entry(0).unwrap().name, "original.txt");
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn failed_refresh_blocks_commands_on_a_stale_listing_until_reloaded() -> Result<()> {
    let root = std::env::temp_dir().join(format!("new-win-stale-{}", std::process::id()));
    let old = root.with_extension("old");
    fs::create_dir(&root)?;
    fs::create_dir(root.join("folder"))?;
    fs::write(root.join("data.txt"), "first")?;
    let (win, mut f) = fixture()?;
    f.read(&win, root.clone(), Move::Open);
    complete(&mut f, &win);
    win.rows(LIST, f.pane().view.clone(), Some(1), true);
    f.select(&win, LIST);
    assert!(f.can_preview_selection());
    fs::rename(&root, &old)?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    assert!(f.pane().unavailable);
    assert_eq!(f.pane().view.len(), 2);
    fs::create_dir(&root)?;
    fs::write(root.join("data.txt"), "different")?;
    assert!(!f.can_preview_selection());
    assert!(!f.can_show_properties());
    f.action(&win, PREVIEW_BUTTON);
    assert!(f.preview.is_none() && f.preview_job.is_none());
    f.action(&win, SAVE_ITEM);
    assert!(!f.saved.busy());
    win.rows(LIST, f.pane().view.clone(), Some(0), true);
    f.select(&win, LIST);
    assert!(!f.can_measure() && !f.size_requested());
    assert!(f.selected_folder(&win).is_none());
    f.activate(&win);
    assert!(f.pane().pending.is_none() && !f.launching);
    f.change(&win, SPLIT);
    assert!(f.tab().panes.iter().all(|p| p.unavailable));
    fs::remove_file(root.join("data.txt"))?;
    fs::remove_dir(&root)?;
    fs::rename(&old, &root)?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    assert!(f.can_measure());
    assert_eq!(f.selected_folder(&win).unwrap().path(), root.join("folder"));
    assert!(f.tab().panes[1].unavailable);
    assert_eq!(fs::read(root.join("data.txt"))?, b"first");
    fs::remove_file(root.join("data.txt"))?;
    fs::remove_dir(root.join("folder"))?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
fn failed_checked_open_cannot_become_an_unchecked_refresh_or_history_visit() -> Result<()> {
    let root = std::env::temp_dir().join(format!("new-win-retry-{}", std::process::id()));
    let file = root.join("report.txt");
    let old = root.join("old.txt");
    fs::create_dir(&root)?;
    fs::write(&file, "first")?;
    let item = Query::parse(file.to_str().unwrap())
        .unwrap()
        .unwrap()
        .resolve()
        .unwrap();
    fs::rename(&file, &old)?;
    fs::write(&file, "different")?;
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1100, 680)?;
    let mut f = Files::new(&mut win, root.clone(), vec![])?;
    f.layout(&win);
    f.initial_read(
        &win,
        Some("report.txt".into()),
        Some(reads::Expected::Item(item)),
    );
    assert!(f.key(&win, VK_ESCAPE, LIST));
    assert!(f.pane().pending.is_none());
    complete(&mut f, &win);
    assert!(!f.pane().loaded);
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    assert!(f.pane().unavailable);
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    assert!(!f.pane().loaded && f.pane().unavailable);
    assert_eq!(f.pane().view.len(), 0);
    f.change(&win, SPLIT);
    f.activate_pane(&win, 1);
    fs::remove_file(&file)?;
    fs::rename(&old, &file)?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    assert!(f.pane().loaded && !f.pane().unavailable);
    assert_eq!(f.pane().path(), Some(file.clone()));
    f.activate_pane(&win, 0);
    assert!(f.pane().unavailable);
    f.open_place(&win, HOME);
    assert!(f.pane().location.back().is_none());
    fs::remove_file(file)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
fn an_outside_change_appears_by_itself_and_keeps_the_selection() -> Result<()> {
    let root = std::env::temp_dir().join(format!("nw-auto-refresh-{}", std::process::id()));
    fs::create_dir(&root)?;
    fs::write(root.join("b.txt"), b"one")?;
    let (win, mut f) = fixture()?;
    f.read(&win, root.clone(), Move::Open);
    complete(&mut f, &win);
    win.rows(LIST, f.pane().view.clone(), Some(0), true);
    f.select(&win, LIST);
    f.watch_timer(&win);
    assert!(f.jobs.inbox.try_recv().is_err(), "nothing has changed yet");
    fs::write(root.join("a.txt"), b"new")?;
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while f.pane().view.len() != 2 && Instant::now() < deadline {
        f.watch_timer(&win);
        std::thread::sleep(std::time::Duration::from_millis(20));
        f.ready(&win);
    }
    assert_eq!(f.pane().view.len(), 2);
    assert_eq!(f.pane().entry().unwrap().name, "b.txt");
    assert_eq!(win.selection(LIST), Some(1));
    assert!(f.pane().ready() && f.pane().message.is_empty());
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn rows_of_windows_have_room_for_icons_in_high_contrast() -> Result<()> {
    use windows::Win32::{
        Foundation::{LPARAM, RECT, WPARAM},
        UI::Controls::{LVIR_ICON, LVM_GETITEMRECT},
        UI::WindowsAndMessaging::SendMessageW,
    };
    let root = std::env::temp_dir().join(format!("nw-contrast-{}", std::process::id()));
    fs::create_dir_all(root.join("folder"))?;
    let (win, mut f) = fixture()?;
    controls::test_contrast();
    f.read(&win, root.clone(), Move::Open);
    complete(&mut f, &win);
    let mut icon = RECT {
        left: LVIR_ICON as i32,
        ..Default::default()
    };
    let at = LPARAM(&raw mut icon as isize);
    unsafe { SendMessageW(win.child(LIST), LVM_GETITEMRECT, Some(WPARAM(0)), Some(at)) };
    assert_eq!(icon.right - icon.left, 28);
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn the_header_of_windows_shows_an_order_that_is_older_than_high_contrast() -> Result<()> {
    use windows::Win32::UI::Controls::{
        HDF_SORTDOWN, HDF_SORTUP, HDI_FORMAT, HDITEMW, HDM_GETITEMW, LVM_GETHEADER,
    };
    let (win, _f) = fixture()?;
    let list = win.child(LIST);
    let head =
        windows::Win32::Foundation::HWND(controls::send(list, LVM_GETHEADER, 0, 0) as *mut _);
    let arrows = || {
        [0, 1].map(|n| {
            let mut item = HDITEMW {
                mask: HDI_FORMAT,
                ..Default::default()
            };
            controls::send(head, HDM_GETITEMW, n, &raw mut item as isize);
            item.fmt.0 & (HDF_SORTUP.0 | HDF_SORTDOWN.0)
        })
    };
    controls::sorted(list, LIST, 1, true);
    controls::test_contrast();
    controls::style_table(list);
    assert_eq!(arrows(), [0, HDF_SORTDOWN.0]);
    Ok(())
}
