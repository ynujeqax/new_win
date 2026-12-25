use super::*;
use new_win::start::{menu::Names, paths::Query, scope::Mode};
use std::path::PathBuf;

fn setup(tag: &str) -> Result<(Ui, PathBuf)> {
    let root = std::env::temp_dir().join(format!("newwin-search-{tag}-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let mut scope = Scope::default();
    let folder = Query::parse(root.to_str().unwrap())
        .unwrap()
        .unwrap()
        .resolve()
        .unwrap();
    scope.add(Mode::Include, folder).unwrap();
    let mut ui = Ui::new()?;
    ui.menu.resize(Layout::fit(664, 448));
    ui.icon_request = true;
    ui.replace_scope(Some(Arc::new(scope)));
    Ok((ui, root))
}

fn scan(ui: &mut Ui) {
    let reply = ui.rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(reply, Reply::Names(_)));
    ui.receive(reply);
}

#[test]
fn late_exact_name_keeps_explicit_program_and_focus_while_new_input_reranks() -> Result<()> {
    let (mut ui, root) = setup("rank")?;
    let file = root.join("orbit");
    fs::write(&file, []).unwrap();
    let app = App {
        id: "orbit-app".into(),
        name: "Orbit Studio".into(),
    };
    ui.menu.replace_catalog(Index::new(vec![app.clone()]));
    change(&mut ui, "orb")?;
    assert!(matches!(ui.menu.names(), Names::Waiting));
    assert_eq!(ui.menu.default_target(), Some(&app));
    change(&mut ui, "orbit")?;
    let before = ui.activation(FIRST);
    ui.choose_result(0, false);
    scan(&mut ui);
    assert!(matches!(ui.menu.slot(0), Some(Slot::Name(_))));
    assert_eq!(ui.next_focus, Some(FIRST + 1));
    assert!(ui.activation(FIRST) != before);
    assert!(ui.activation(FIRST + 1) == before);
    assert!(ui.menu.default_target().is_none());
    assert_eq!(ui.menu.selected().and_then(Slot::app), Some(&app));
    change(&mut ui, "ORBIT")?;
    ui.redraw()?;
    assert!(matches!(ui.menu.selected(), Some(Slot::Name(_))));
    ui.act(PRIMARY);
    let reply = response(&ui);
    assert_eq!(ui.accept_path(reply).unwrap().1.path(), file);
    assert!(!ui.launching && !ui.saving);
    fs::remove_file(file).unwrap();
    fs::remove_dir(root).unwrap();
    Ok(())
}

#[test]
fn removing_file_hits_does_not_move_focus_to_the_next_program() -> Result<()> {
    let (mut ui, root) = setup("refresh-target")?;
    let file = root.join("orbit");
    fs::write(&file, []).unwrap();
    ui.menu.replace_catalog(Index::new(
        (0..2)
            .map(|i| App {
                id: i.to_string(),
                name: format!("Orbit Studio {i}"),
            })
            .collect(),
    ));
    change(&mut ui, "orbit")?;
    scan(&mut ui);
    fs::remove_file(file)?;
    fs::remove_dir(root)?;
    assert!(matches!(ui.menu.slot(0), Some(Slot::Name(_))));
    ui.choose_result(1, false);
    let chosen = ui.target(FIRST + 1).unwrap();
    ui.reset_names();
    assert_eq!(ui.menu.selected().and_then(Slot::app), Some(&chosen));
    assert_eq!(ui.next_focus, Some(FIRST));
    assert_eq!(ui.target(FIRST).as_ref(), Some(&chosen));
    assert_ne!(ui.target(FIRST + 1).as_ref(), Some(&chosen));
    Ok(())
}

#[test]
fn reload_preserves_the_program_across_catalog_and_scope_changes() -> Result<()> {
    let (mut ui, root) = setup("reload-target")?;
    let file = root.join("orbit");
    fs::write(&file, [])?;
    let apps: Vec<_> = (0..3)
        .map(|i| App {
            id: i.to_string(),
            name: format!("Orbit Studio {i}"),
        })
        .collect();
    ui.menu.replace_catalog(Index::new(apps.clone()));
    change(&mut ui, "orbit")?;
    scan(&mut ui);
    fs::remove_file(file)?;
    fs::remove_dir(root)?;
    assert!(matches!(ui.menu.slot(0), Some(Slot::Name(_))));
    ui.choose_result(2, false);
    assert_eq!(ui.target(FIRST + 2).as_ref(), Some(&apps[1]));

    let remaining = Index::new(apps[1..].to_vec());
    ui.receive(Reply::Loaded(
        None,
        Some((Box::new(remaining), 0)),
        None,
        None,
    ));
    assert_eq!(ui.menu.selected().and_then(Slot::app), Some(&apps[1]));
    assert_eq!(ui.next_focus, Some(FIRST));
    assert_eq!(ui.target(FIRST).as_ref(), Some(&apps[1]));
    Ok(())
}

// Keep a failed focus assertion from leaving fixtures behind for a reused PID.
struct PageFiles<'a> {
    root: &'a std::path::Path,
    created: Vec<PathBuf>,
}

impl Drop for PageFiles<'_> {
    fn drop(&mut self) {
        for path in &self.created {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_dir(self.root);
    }
}

#[test]
#[ignore = "native Start focus and file search on a separate test desktop"]
fn live_search_file_paging_and_refresh_never_open_a_substitute() -> Result<()> {
    use std::time::{SystemTime, UNIX_EPOCH};

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let (mut ui, root) = setup(&format!("file-pages-{nonce}"))?;
    let mut files = PageFiles {
        root: &root,
        created: Vec::new(),
    };
    for i in 0..9 {
        let file = root.join(format!("orbit-file-{i}.xyz"));
        fs::File::create_new(&file)?;
        files.created.push(file);
    }
    change(&mut ui, "orbit-file")?;
    scan(&mut ui);
    ui.redraw()?;
    ui.window.show();
    ui.choose_result(1, false);
    ui.redraw()?;
    let Slot::Name(chosen) = ui.menu.selected().unwrap() else {
        panic!("expected a file");
    };
    let path = chosen.item().path().to_owned();
    let focused = FIRST + 1;
    assert_eq!(ui.window.focus_id(), focused);
    let initial = ui.activation(focused).unwrap();
    ui.dispatch(&MSG {
        hwnd: ui.window.child(focused),
        message: WM_MOUSEWHEEL,
        wParam: WPARAM((-120_i16 as u16 as usize) << 16),
        ..Default::default()
    })?;
    assert_eq!(ui.menu.page(), 1);
    assert!(ui.activation(focused).as_ref() != Some(&initial));
    assert_eq!(ui.window.focus_id(), EDIT);
    let key = |ui: &mut Ui, key: VIRTUAL_KEY| {
        let _keys = crate::test_input::Keys::plain()?;
        ui.key(&MSG {
            hwnd: ui.window.child(ui.window.focus_id()),
            message: WM_KEYDOWN,
            wParam: WPARAM(key.0 as usize),
            ..Default::default()
        })
    };
    assert!(!ui.composing);
    assert!(key(&mut ui, VK_RETURN)?);
    assert!(!ui.paths.running && !ui.launching);
    assert_eq!(ui.window.focus_id(), focused);
    assert!(ui.activation(focused).as_ref() == Some(&initial));

    let chosen = files.created.iter().position(|p| *p == path).unwrap();
    fs::remove_file(&files.created[chosen])?;
    files.created.swap_remove(chosen);
    assert!(key(&mut ui, VK_F5)?);
    scan(&mut ui);
    ui.redraw()?;
    drop(files);
    assert!(!root.try_exists()?, "file search fixture was not removed");
    assert!(ui.menu.lost_selection());
    assert!(ui.menu.selected().is_none());
    assert_eq!(ui.window.focus_id(), EDIT);
    assert!(!ui.paths.running && !ui.launching);
    Ok(())
}

#[test]
fn cancelled_jobs_never_repopulate_results_or_retarget_actions() -> Result<()> {
    let (mut ui, root) = setup("stop")?;
    let file = root.join("alpha.xyz");
    fs::write(&file, []).unwrap();
    change(&mut ui, "alpha.xyz")?;
    change(&mut ui, "")?;
    change(&mut ui, "alpha.xyz")?;
    scan(&mut ui);
    assert!(ui.menu.selected().is_none());
    assert!(matches!(ui.menu.names(), Names::Waiting));
    scan(&mut ui);
    assert!(matches!(ui.menu.selected(), Some(Slot::Name(_))));
    ui.redraw()?;
    ui.act(RELATED);
    let reply = response(&ui);
    ui.replace_scope(Some(Arc::default()));
    assert!(ui.accept_path(reply).is_none());
    assert!(ui.menu.selected().is_none());
    assert!(!ui.paths.running && !ui.launching);
    assert!(ui.rx.try_recv().is_err());
    fs::remove_file(file).unwrap();
    fs::remove_dir(root).unwrap();
    Ok(())
}

#[test]
fn duplicate_file_names_show_distinct_branches_even_before_a_long_name_is_clipped() -> Result<()> {
    use new_win::start::names::Index as NameIndex;

    let (mut ui, root) = setup("branches")?;
    let scope = ui.scope.as_deref().unwrap();
    let leaf = format!("orbit-{}.txt", "album-".repeat(14));
    let branches = ["A", "B", "C"];
    let files = branches.map(|branch| root.join(branch).join("photos").join(&leaf));
    for file in &files {
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(file, [])?;
    }
    let all = NameIndex::scan(scope, || false);
    fs::remove_file(&files[0])?;
    fs::remove_file(&files[2])?;
    let remaining = NameIndex::scan(scope, || false);
    fs::remove_file(&files[1])?;
    for branch in branches {
        fs::remove_dir(root.join(branch).join("photos"))?;
        fs::remove_dir(root.join(branch))?;
    }
    fs::remove_dir(root)?;

    ui.menu.set_query("orbit".into());
    ui.menu.replace_names(Names::Ready(all.unwrap()));
    assert!(ui.menu.ambiguous());
    for language in [Language::English, Language::Ukrainian] {
        ui.menu.settings.language = language;
        for (width, height, large) in [(410, 424, false), (640, 424, false), (736, 512, true)] {
            ui.menu.settings.appearance.large = large;
            ui.menu.resize(Layout::fit(width + 24, height + 24));
            ui.redraw()?;
            let frame = Frame::build(&ui.menu, 96, Notice::Idle, &ui.icons);
            for (branch, file) in branches.into_iter().zip(&files) {
                let path = file.to_str().unwrap();
                let row = frame
                    .controls
                    .iter()
                    .find(|c| (FIRST..SORT).contains(&c.id) && c.name.contains(path))
                    .unwrap();
                assert!(paint::hint_text(row.id).is_some_and(|text| text.contains(path)));
                assert!(row.name.starts_with(&format!(r"{branch}\photos · ")));
                // A 32 px row paints only text. Its subtitle alone cannot disambiguate it.
                let context = if row.bounds.3 == 32 {
                    row.text.split_once("orbit").unwrap().0
                } else {
                    &row.subtitle
                };
                assert!(
                    context
                        .split(|c: char| !c.is_alphanumeric())
                        .any(|part| part == branch),
                    "missing {branch} in visible context {context:?}"
                );

                // In compact mode the actions replace the list. The header paints
                // only text, and the status may show a notice or an identical tail.
                let slot = usize::from(row.id - FIRST);
                assert_eq!(ui.menu.choose(slot, true), Some(slot));
                for notice in [Notice::Idle, Notice::Copied] {
                    let actions = Frame::build(&ui.menu, 96, notice, &ui.icons);
                    let view = actions.result.as_ref().unwrap();
                    let caption = view.caption.as_ref().unwrap();
                    assert!(
                        caption.text.starts_with(&format!(r"{branch}\photos · ")),
                        "missing {branch} in action header {:?}",
                        caption.text
                    );
                    assert!(caption.text.ends_with(&leaf));
                    assert!(
                        actions
                            .controls
                            .iter()
                            .any(|c| c.id == PRIMARY && c.name.contains(path))
                    );
                    assert!(
                        caption.bounds.1 + caption.bounds.3 <= view.status.1
                            || view.status.1 + view.status.3 <= caption.bounds.1
                    );
                }
                assert_eq!(ui.menu.leave_actions(), Some(slot));
            }
        }
    }

    let middle = (0..ui.menu.visible())
        .find(|&i| matches!(ui.menu.slot(i), Some(Slot::Name(c)) if c.item().path() == files[1]))
        .unwrap();
    ui.choose_result(middle, false);
    ui.update_targets(|ui| ui.menu.replace_names(Names::Ready(remaining.unwrap())));
    assert_eq!(ui.menu.selected_slot(), Some(0));
    assert_eq!(ui.next_focus, Some(FIRST));
    assert!(matches!(ui.menu.selected(), Some(Slot::Name(c)) if c.item().path() == files[1]));
    assert!(!ui.menu.ambiguous() && !ui.launching);
    let unique = Frame::build(&ui.menu, 96, Notice::Idle, &ui.icons);
    assert_eq!(unique.result.unwrap().caption.unwrap().text, leaf);
    Ok(())
}

#[test]
fn same_name_distinguishes_parents_and_changed_items_need_a_new_choice() -> Result<()> {
    let (mut ui, root) = setup("same")?;
    let first = root.join("alpha");
    let second = root.join("beta");
    let name = "unique-fixture.txt";
    for p in [&first, &second] {
        fs::create_dir(p).unwrap();
        fs::write(p.join(name), []).unwrap();
    }
    change(&mut ui, name)?;
    scan(&mut ui);
    assert!(ui.menu.ambiguous() && ui.menu.default_target().is_none());
    ui.menu.resize(Layout::fit(664, 448));
    let frame = Frame::build(&ui.menu, 96, Notice::Idle, &ui.icons);
    for (i, parent) in [first.as_path(), second.as_path()].into_iter().enumerate() {
        let row = frame
            .controls
            .iter()
            .find(|c| c.id == FIRST + i as u16)
            .unwrap();
        assert!(row.hint && row.name.contains(parent.to_str().unwrap()));
        assert!(
            row.subtitle
                .contains(parent.file_name().unwrap().to_str().unwrap())
        );
    }
    ui.redraw()?;
    ui.act(FIRST + 1);
    let checked = response(&ui);
    ui.choose_result(0, false);
    assert!(ui.accept_path(checked).is_none());
    ui.choose_result(1, true);
    for (width, height) in [(320, 252), (390, 288), (599, 424), (640, 424), (736, 512)] {
        for large in [true, false] {
            ui.menu.settings.appearance.large = large;
            ui.menu.resize(Layout::fit(width + 24, height + 24));
            ui.menu.choose(1, true);
            let frame = Frame::build(&ui.menu, 96, Notice::Idle, &ui.icons);
            assert!(frame.status.ends_with(r"beta\unique-fixture.txt"));
            for id in [PRIMARY, SECONDARY, RELATED] {
                let control = frame.controls.iter().find(|c| c.id == id).unwrap();
                let (x, y, w, h) = control.bounds;
                assert!(
                    x >= 0
                        && x + w <= frame.width
                        && y + h <= frame.result.as_ref().unwrap().status.1
                );
            }
        }
    }
    ui.act(SECONDARY);
    let checked = response(&ui);
    let (action, item) = ui.accept_path(checked).unwrap();
    assert_eq!(item.path(), second.join(name));
    assert_eq!(action, Action::Copy);
    let old = second.join("previous.txt");
    fs::rename(item.path(), &old).unwrap();
    fs::write(item.path(), []).unwrap();
    ui.act(PRIMARY);
    let checked = response(&ui);
    assert!(ui.accept_path(checked).is_none());
    scan(&mut ui);
    assert!(ui.menu.lost_selection());
    assert!(ui.menu.selected().is_none());
    assert!(!ui.launching);
    fs::remove_file(old).unwrap();
    for p in [first, second] {
        fs::remove_file(p.join(name)).unwrap();
        fs::remove_dir(p).unwrap();
    }
    fs::remove_dir(root).unwrap();
    Ok(())
}

#[test]
fn implicit_file_action_never_selects_a_replacement_after_confirmation() -> Result<()> {
    let (mut ui, root) = setup("implicit")?;
    let file = root.join("implicit.xyz");
    let previous = root.join("old.xyz");
    fs::write(&file, []).unwrap();
    change(&mut ui, "implicit.xyz")?;
    scan(&mut ui);
    ui.redraw()?;
    ui.act(PATH_ALT);
    let reply = response(&ui);
    assert_eq!(ui.accept_path(reply).unwrap().0, Action::Open);
    fs::rename(&file, &previous).unwrap();
    fs::write(&file, []).unwrap();
    ui.associated(
        ui.paths.revision,
        shell::FileOpen::Unavailable(Issue::Changed),
    );
    scan(&mut ui);
    assert!(ui.menu.lost_selection() && ui.menu.selected().is_none());
    assert!(!ui.launching);
    fs::remove_file(file).unwrap();
    fs::remove_file(previous).unwrap();
    fs::remove_dir(root).unwrap();
    Ok(())
}

#[test]
fn partial_or_pending_source_cannot_report_no_matches_or_block_apps() -> Result<()> {
    let (mut ui, root) = setup("partial")?;
    let app = App {
        id: "app".into(),
        name: "Planet Studio".into(),
    };
    ui.menu.replace_catalog(Index::new(vec![app.clone()]));
    ui.menu.settings.language = Language::English;
    change(&mut ui, "not-present-xyz")?;
    let build = |ui: &Ui| Frame::build(&ui.menu, 96, Notice::Idle, &ui.icons);
    assert!(build(&ui).empty.is_empty());
    ui.names_tick()?;
    assert_eq!(build(&ui).empty, "Indexing files…");
    scan(&mut ui);
    assert_eq!(build(&ui).empty, "Nothing found");
    // Folders are chosen, so nothing offers to choose them.
    assert!(build(&ui).controls.iter().all(|c| c.id != MY_FILES));
    assert!(build(&ui).hint.starts_with("Check the spelling"));
    fs::remove_dir(root).unwrap();
    ui.reset_names();
    ui.search_path();
    scan(&mut ui);
    assert!(build(&ui).empty.contains("F5"));
    change(&mut ui, "planet")?;
    assert_eq!(ui.menu.default_target(), Some(&app));
    assert!(build(&ui).status.contains("F5"));
    change(&mut ui, "2+2")?;
    assert!(ui.menu.calculation().is_some());
    assert!(matches!(ui.menu.names(), Names::Disabled));
    Ok(())
}

#[test]
fn focused_action_keeps_its_program_when_a_file_arrives_after_scrolling() -> Result<()> {
    let (mut ui, root) = setup("scrolled-action")?;
    let file = root.join("orbit");
    fs::write(&file, []).unwrap();
    ui.menu.replace_catalog(Index::new(
        (0..16)
            .map(|i| App {
                id: format!("app-{i}"),
                name: format!("Orbit Studio {i:02}"),
            })
            .collect(),
    ));
    change(&mut ui, "orbit")?;
    let app = ui.menu.selected().and_then(Slot::app).unwrap().clone();
    assert!(ui.page(1));
    assert!(ui.menu.selected_slot().is_none());
    assert!(
        Frame::build(&ui.menu, 96, Notice::Idle, &ui.icons)
            .controls
            .iter()
            .any(|c| c.id == PRIMARY)
    );
    ui.next_focus = Some(PRIMARY);
    scan(&mut ui);
    fs::remove_file(file).unwrap();
    fs::remove_dir(root).unwrap();
    assert_eq!(ui.menu.selected().and_then(Slot::app), Some(&app));
    assert_eq!(ui.next_focus, Some(PRIMARY));
    assert!(!ui.launching);
    Ok(())
}

#[test]
fn focused_action_is_not_reassigned_by_a_catalog_refresh() -> Result<()> {
    let mut ui = Ui::new()?;
    ui.menu.resize(Layout::fit(664, 448));
    ui.icon_request = true;
    let app = App {
        id: "selected".into(),
        name: "Orbit Studio".into(),
    };
    let other = App {
        id: "first".into(),
        name: "Orbit".into(),
    };
    ui.menu.replace_catalog(Index::new(vec![app.clone()]));
    change(&mut ui, "orbit")?;
    assert_eq!(ui.menu.default_target(), Some(&app));
    ui.next_focus = Some(PRIMARY);
    let load = |apps| Reply::Loaded(None, Some((Box::new(Index::new(apps)), 0)), None, None);
    ui.receive(load(vec![other.clone(), app.clone()]));
    assert_eq!(ui.menu.selected().and_then(Slot::app), Some(&app));
    assert_eq!(ui.next_focus, Some(PRIMARY));
    ui.receive(load(vec![other]));
    assert!(ui.menu.selected().is_none());
    assert!(!ui.launching);
    Ok(())
}

#[test]
fn a_pinned_folder_is_found_by_name_and_only_once() -> Result<()> {
    let (mut ui, root) = setup("pinned")?;
    let folder = root.join("orbit");
    fs::create_dir(&folder)?;
    let near = App::for_folder(&folder).unwrap();
    let far = App::for_folder(std::path::Path::new(r"C:\no such place\Orbit far")).unwrap();
    let mut settings = ui.menu.settings.toggled(&near);
    settings
        .pins
        .push(new_win::start::groups::Pin::App(far.clone()));
    ui.menu.change_settings(settings.clone());
    change(&mut ui, "orbit")?;
    // Before the files are read, both pins are there.
    assert_eq!(ui.menu.count(), 2);
    assert_eq!(ui.menu.default_target(), Some(&near));
    ui.choose_result(0, false);
    ui.redraw()?;
    scan(&mut ui);
    assert_eq!(ui.menu.count(), 2);
    let chosen =
        |ui: &Ui| matches!(ui.menu.selected(), Some(Slot::Name(c)) if c.item().path() == folder);
    assert!(chosen(&ui) && !ui.menu.lost_selection());
    assert_eq!(ui.menu.slot(1).and_then(Slot::app), Some(&far));
    ui.reset_names();
    assert_eq!(ui.menu.selected().and_then(Slot::app), Some(&near));
    // An unpinned folder leaves the results at once.
    ui.menu.change_settings(settings.toggled(&far));
    assert_eq!(ui.menu.count(), 1);
    fs::remove_dir(&folder)?;
    fs::remove_dir(root)?;
    Ok(())
}
