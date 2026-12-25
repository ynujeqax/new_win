use super::*;
use new_win::start::menu::Layout;
use std::fs;

mod names;

fn empty_scope() -> Result<Ui> {
    let mut ui = Ui::new()?;
    ui.replace_scope(Some(Arc::default()));
    Ok(ui)
}

fn change(ui: &mut Ui, query: &str) -> Result<()> {
    ui.window.set_query(query)?;
    ui.sync_query();
    Ok(())
}

fn response(ui: &Ui) -> Response {
    let Reply::Path(reply) = ui.rx.recv_timeout(Duration::from_secs(5)).unwrap() else {
        panic!("unexpected reply")
    };
    reply
}

fn settle(ui: &mut Ui) -> Result<()> {
    let reply = response(ui);
    assert!(reply.action.is_none());
    ui.receive_path(reply);
    ui.redraw()
}

#[test]
fn changing_exclusions_invalidates_the_current_result_and_an_in_flight_command() -> Result<()> {
    use new_win::start::{paths::Query, scope::Mode};
    let mut ui = Ui::new()?;
    let exe = std::env::current_exe().unwrap();
    let path = exe.to_str().unwrap();
    change(&mut ui, path)?;
    assert_eq!(ui.paths.found, Some(Err(Issue::Unavailable)));
    assert!(!ui.paths.running);
    ui.replace_scope(Some(Arc::default()));
    settle(&mut ui)?;
    ui.act(SECONDARY);
    let reply = response(&ui);
    let mut scope = Scope::default();
    let folder = Query::parse(exe.parent().unwrap().to_str().unwrap())
        .unwrap()
        .unwrap()
        .resolve()
        .unwrap();
    scope.add(Mode::Exclude, folder).unwrap();
    ui.replace_scope(Some(Arc::new(scope)));
    assert!(ui.accept_path(reply).is_none());
    settle(&mut ui)?;
    assert_eq!(ui.paths.found, Some(Err(Issue::Excluded)));
    assert!(!ui.window.order.contains(&PRIMARY) && !ui.window.order.contains(&RELATED));
    ui.replace_scope(Some(Arc::default()));
    settle(&mut ui)?;
    assert!(ui.window.order.contains(&PRIMARY));
    ui.replace_scope(None);
    ui.redraw()?;
    assert!(!ui.window.order.contains(&PRIMARY));
    change(&mut ui, "2+2")?;
    assert!(ui.menu.calculation().unwrap().is_ok());
    Ok(())
}

#[test]
fn older_check_cannot_activate_after_clear_and_identical_query() -> Result<()> {
    let mut ui = empty_scope()?;
    let path = std::env::current_exe().unwrap();
    let q = path.to_str().unwrap();
    change(&mut ui, q)?;
    assert!(ui.path_action(PRIMARY)); // Enter while waiting must not queue an action.
    settle(&mut ui)?;
    let pressed = ui.activation(PRIMARY);
    assert!(pressed.is_some());
    assert!(ui.path_action(SECONDARY));
    assert!(ui.path_action(PRIMARY));
    let reply = response(&ui);
    assert_eq!(reply.action, Some(Action::Copy));
    change(&mut ui, "")?;
    change(&mut ui, r"C:\a")?;
    change(&mut ui, q)?;
    assert!(ui.accept_path(reply).is_none());
    assert!(ui.paths.found.is_none());
    settle(&mut ui)?;
    assert!(ui.activation(PRIMARY) != pressed);
    assert!(ui.rx.try_recv().is_err());
    ui.act(SECONDARY);
    let reply = response(&ui);
    let (action, item) = ui.accept_path(reply).unwrap();
    assert_eq!(action, Action::Copy);
    assert_eq!(item.path(), path);
    ui.copy_result(true);
    assert_eq!(ui.notice, Notice::Copied);
    ui.copy_result(false);
    assert_eq!(ui.notice, Notice::CopyFailed);
    assert!(!ui.closing);
    ui.act(PRIMARY);
    let reply = response(&ui);
    ui.composing = true;
    assert!(ui.accept_path(reply).is_none());
    ui.composing = false;
    ui.act(PRIMARY);
    let reply = response(&ui);
    ui.window.clear(); // EN_CHANGE is still in the window queue.
    assert!(ui.accept_path(reply).is_none());
    Ok(())
}

#[test]
fn changed_file_requires_explicit_refresh_and_folder_gets_its_own_action() -> Result<()> {
    let mut ui = empty_scope()?;
    let dir = std::env::temp_dir().join(format!("new-win-start-ui-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("дані & 1.txt");
    let old = dir.join("previous.txt");
    fs::write(&file, b"one").unwrap();
    change(&mut ui, &format!("\"{}\"", file.display()))?;
    settle(&mut ui)?;
    fs::rename(&file, &old).unwrap();
    fs::write(&file, b"replacement").unwrap();
    ui.act(PRIMARY);
    let reply = response(&ui);
    assert_eq!(reply.result, Err(Issue::Changed));
    ui.receive_path(reply);
    ui.redraw()?;
    assert!(!ui.window.order.contains(&PRIMARY));
    assert!(!ui.window.order.contains(&SECONDARY));
    ui.search_path();
    settle(&mut ui)?;
    ui.act(PRIMARY);
    let reply = response(&ui);
    let (action, item) = ui.accept_path(reply).unwrap();
    assert_eq!(action, Action::Show);
    assert!(!item.is_directory());
    assert_eq!(item.path(), file);
    change(&mut ui, dir.to_str().unwrap())?;
    settle(&mut ui)?;
    assert!(!ui.window.order.contains(&RELATED));
    assert!(ui.window.order.contains(&MORE_ACTIONS));
    assert!(ui.window.order.contains(&PATH_ALT));
    ui.path_key(VK_DOWN, PRIMARY);
    assert_eq!(ui.next_focus, Some(PATH_ALT));
    ui.path_key(VK_UP, SECONDARY);
    assert_eq!(ui.next_focus, Some(PATH_ALT));
    ui.act(PATH_ALT);
    let reply = response(&ui);
    let (action, folder) = ui.accept_path(reply).unwrap();
    assert_eq!(action, Action::Parent);
    assert_eq!(folder.path(), dir);
    ui.act(RELATED);
    assert!(!ui.paths.running);
    ui.act(PRIMARY);
    let reply = response(&ui);
    let (action, item) = ui.accept_path(reply).unwrap();
    assert_eq!(action, Action::Show);
    assert!(item.is_directory());
    fs::remove_file(old).unwrap();
    fs::remove_file(file).unwrap();
    fs::remove_dir(dir).unwrap();
    Ok(())
}

#[test]
fn file_open_requires_explicit_choice_and_replacement_disables_buttons_until_retry() -> Result<()> {
    let mut ui = empty_scope()?;
    let path = std::env::current_exe().unwrap();
    change(&mut ui, path.to_str().unwrap())?;
    settle(&mut ui)?;
    let revision = ui.paths.revision;
    ui.act(PATH_ALT);
    let reply = response(&ui);
    assert_eq!(ui.accept_path(reply).unwrap().0, Action::Open);
    assert!(!ui.launching);
    ui.launching = true;
    ui.associated(revision, shell::FileOpen::Cancelled);
    assert!(!ui.closing && !ui.launching);
    assert_eq!(ui.paths.revision, revision);
    ui.launching = true;
    ui.associated(revision, shell::FileOpen::Unavailable(Issue::Changed));
    ui.redraw()?;
    assert!(!ui.paths.running && !ui.launching);
    assert_eq!(ui.paths.found, Some(Err(Issue::Changed)));
    for id in [FIRST, PRIMARY, PATH_ALT, SECONDARY, RELATED] {
        assert!(!ui.window.order.contains(&id));
    }
    ui.search_path();
    settle(&mut ui)?;
    assert!(ui.window.order.contains(&PATH_ALT));
    ui.associated(revision, shell::FileOpen::Unavailable(Issue::Changed));
    assert!(matches!(ui.paths.found, Some(Ok(_))));
    Ok(())
}

#[test]
fn parent_action_is_absent_at_drive_root_and_fits_short_windows() -> Result<()> {
    let mut ui = empty_scope()?;
    for path in [r"C:\", r"C:\Example"] {
        ui.menu.set_query(path.to_owned());
        let item = Item::from_request(std::path::Path::new(path), &format!("d{:048x}", 9)).unwrap();
        ui.paths.found = Some(Ok(item));
        for (width, height) in [(320, 252), (372, 280), (600, 410), (640, 424), (736, 512)] {
            for large in [false, true] {
                ui.menu.settings.appearance.large = large;
                ui.menu.resize(Layout::fit(width + 24, height + 24));
                for lang in [Language::English, Language::Ukrainian] {
                    ui.menu.settings.language = lang;
                    let mut frame = Frame::build(&ui.menu, 96, Notice::Idle, &ui.icons);
                    ui.paths.render(&mut frame, &ui.menu);
                    let controls: Vec<_> = frame
                        .controls
                        .iter()
                        .filter(|c| (PRIMARY..=MORE_ACTIONS).contains(&c.id))
                        .collect();
                    let parent = path.len() > 3;
                    assert_eq!(controls.len(), if parent { 4 } else { 3 });
                    assert_eq!(controls.iter().any(|c| c.id == PATH_ALT), parent);
                    let end = frame.result.as_ref().unwrap().status.1;
                    for (i, c) in controls.iter().enumerate() {
                        let (x, y, w, h) = c.bounds;
                        assert!(
                            x >= 0 && x + w <= frame.width && y + h <= end && w >= 130 && h >= 32
                        );
                        for other in &controls[..i] {
                            let (left, top, width, height) = other.bounds;
                            assert!(x >= left + width || y >= top + height);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn invalid_path_never_becomes_an_app_or_a_calculation() -> Result<()> {
    let mut ui = empty_scope()?;
    let invalid = r"C:\aux.exe";
    change(&mut ui, invalid)?;
    ui.menu.replace_catalog(Index::new(vec![App {
        id: "test".into(),
        name: invalid.into(),
    }]));
    assert_eq!(ui.paths.found, Some(Err(Issue::Invalid)));
    assert!(!ui.paths.running);
    assert_eq!(ui.menu.visible(), 0);
    assert!(ui.menu.default_target().is_none());
    change(&mut ui, "3+4")?;
    assert!(ui.menu.calculation().unwrap().is_ok());
    assert!(ui.paths.found.is_none());
    change(&mut ui, "aux")?;
    assert_eq!(ui.menu.visible(), 1);
    Ok(())
}

#[test]
fn diagnosis_requires_an_explicit_file_command_and_the_current_revision() -> Result<()> {
    let mut ui = empty_scope()?;
    let file = std::env::current_exe().unwrap();
    change(&mut ui, file.to_str().unwrap())?;
    settle(&mut ui)?;
    assert!(ui.window.order.contains(&RELATED));
    ui.path_key(VK_DOWN, SECONDARY);
    assert_eq!(ui.next_focus, Some(RELATED));
    ui.path_key(VK_UP, RELATED);
    assert_eq!(ui.next_focus, Some(SECONDARY));
    ui.act(RELATED);
    let reply = response(&ui);
    let (action, item) = ui.accept_path(reply).unwrap();
    assert_eq!(action, Action::Diagnose);
    assert_eq!(item.path(), file);
    ui.act(RELATED);
    change(&mut ui, "")?;
    let reply = response(&ui);
    assert!(ui.accept_path(reply).is_none());
    assert!(!ui.paths.running && !ui.launching);
    Ok(())
}

#[test]
fn path_actions_fit_the_smallest_and_split_layouts() -> Result<()> {
    let mut ui = empty_scope()?;
    let file = std::env::current_exe().unwrap();
    change(&mut ui, file.to_str().unwrap())?;
    settle(&mut ui)?;
    for (w, h) in [
        (320, 252),
        (372, 280),
        (599, 424),
        (600, 422),
        (640, 424),
        (736, 512),
    ] {
        for large in [true, false] {
            ui.menu.settings.appearance.large = large;
            ui.menu.resize(Layout::fit(w + 24, h + 24));
            for lang in [Language::Ukrainian, Language::English] {
                ui.menu.settings.language = lang;
                let mut frame = Frame::build(&ui.menu, 96, Notice::Idle, &ui.icons);
                ui.paths.render(&mut frame, &ui.menu);
                assert!(frame.empty.is_empty());
                let split = ui.menu.layout.results().split;
                let view = frame.result.as_ref().unwrap();
                let caption = view.caption.as_ref().unwrap().bounds;
                let mut bottom = caption.1 + caption.3;
                let mut previous = None;
                for id in [PRIMARY, SECONDARY, RELATED] {
                    let c = frame.controls.iter().find(|c| c.id == id).unwrap();
                    assert!(c.hint && c.name.contains(file.to_str().unwrap()));
                    let (x, y, width, height) = c.bounds;
                    assert!(x >= 0 && x + width <= frame.width && y >= caption.1 + caption.3);
                    if y < bottom {
                        assert_eq!(id, RELATED);
                        let (left, top, other_width, _) = previous.unwrap();
                        assert!(y == top && left + other_width < x && width >= 130);
                    }
                    previous = Some(c.bounds);
                    bottom = bottom.max(y + height);
                }
                assert!(bottom <= view.status.1, "{w}x{h} {large}");
                assert_eq!(frame.controls.iter().any(|c| c.id == FIRST), split);
            }
        }
    }
    Ok(())
}
