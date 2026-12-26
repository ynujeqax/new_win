use super::*;
use std::fs;

#[test]
fn context_tracks_the_clicked_pane_and_never_retargets_a_stale_item() -> Result<()> {
    let root = std::env::temp_dir().join(format!("new_win-context-{}", std::process::id()));
    fs::create_dir(&root)?;
    for name in ["alpha", "beta"] {
        fs::create_dir(root.join(name))?;
    }
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1200, 700)?;
    let mut f = Files::new(&mut win, root.clone(), vec![])?;
    let token = f.pane_mut().begin_read();
    f.directory(
        &win,
        token,
        Move::Refresh,
        root.clone(),
        Listing::read(&root, || false),
    );
    f.change(&win, SPLIT);
    let id = LIST + 1;
    Selection::select_all(win.child(id));
    let group = f.context_target(&win, id, Some(0)).unwrap();
    assert_eq!(group.subject, Subject::Group(vec![0, 1]));
    assert!(group.matches(&f, &win));
    assert!(f.context_target(&win, id, Some(1)).is_some());
    assert!(!f.size_requested());
    win.rows(id, f.tab().panes[1].view.clone(), Some(1), true);
    assert!(!group.matches(&f, &win));
    f.activate_pane(&win, 0);
    let target = f.context_target(&win, id, Some(1)).unwrap();
    assert_eq!(f.list(), id);
    assert_eq!(target.subject, Subject::Item(root.join("beta")));
    assert!(f.context_target(&win, id, Some(0)).is_none());
    assert!(f.context_target(&win, id, Some(2)).is_none());
    assert!(f.context_target(&win, id + 1, None).is_none());
    assert_eq!(
        f.context_target(&win, id, None).unwrap().subject,
        Subject::Background
    );
    assert_eq!(win.selection(id), Some(1));
    assert!(win.row_anchor(id, Some(1)).is_some());
    win.rows(id, f.pane().view.clone(), Some(0), true);
    assert!(!target.matches(&f, &win));
    f.select(&win, id);
    let target = f.context_target(&win, id, Some(0)).unwrap();
    f.pane_mut().begin_read();
    assert!(!target.matches(&f, &win));
    assert!(f.context_target(&win, id, Some(0)).is_none());
    f.pane_mut().cancel_read();
    f.properties(&win);
    assert!(!target.matches(&f, &win));
    f.end_preview(&win);
    f.activate_pane(&win, 0);
    assert!(!target.matches(&f, &win));
    f.activate_pane(&win, 1);
    win.text(FIND, "bet");
    f.filter_pending = true;
    assert!(f.context_target(&win, id, Some(0)).is_none());
    assert_eq!(f.pane().view.len(), 1);
    assert_eq!(win.selection(id), None);
    assert!(!target.matches(&f, &win));
    for name in ["alpha", "beta"] {
        fs::remove_dir(root.join(name))?;
    }
    fs::remove_dir(root)?;
    Ok(())
}

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sample(label: &str) -> Result<(Fixture, Window, Files)> {
    let dir = std::env::temp_dir().join(format!("new_win-context-{label}-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let root = Fixture(dir);
    for name in ["Renders", "Текстури & 100% # 🎨"] {
        let path = root.0.join(name);
        fs::create_dir(&path)?;
        fs::create_dir(path.join("Fabric"))?;
        fs::write(path.join("a.txt"), "a")?;
        fs::write(path.join("b.txt"), "b")?;
    }
    let path = root.0.join("Renders");
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1200, 700)?;
    let mut f = Files::new(&mut win, path.clone(), vec![])?;
    load(&mut f, &win, &path);
    Ok((root, win, f))
}

fn load(f: &mut Files, win: &Window, path: &Path) {
    let token = f.pane_mut().begin_read();
    f.directory(
        win,
        token,
        Move::Open,
        path.to_owned(),
        Listing::read(path, || false),
    );
    assert_eq!(f.pane().location.path, path);
    assert!(f.pane().ready());
    f.layout(win);
}

fn select(f: &mut Files, win: &Window, n: usize) {
    let id = f.list();
    win.rows(id, f.pane().view.clone(), Some(n), true);
    f.select(win, id);
}

#[test]
fn folder_item_and_group_copy_distinct_paths_in_display_order() -> Result<()> {
    let (root, win, mut f) = sample("paths")?;
    f.change(&win, SPLIT);
    f.activate_pane(&win, 1);
    let right = root.0.join("Текстури & 100% # 🎨");
    load(&mut f, &win, &right);
    let id = f.list();
    select(&mut f, &win, 0);
    f.pane_mut().draft = Some(r"Q:\draft".into());
    let folder = f.folder_target(&win).unwrap();
    assert_eq!(
        folder.subject.text(f.pane()).unwrap(),
        right.to_str().unwrap()
    );
    let item = f.context_target(&win, id, Some(0)).unwrap();
    assert_eq!(
        item.subject.text(f.pane()).unwrap(),
        right.join("Fabric").to_str().unwrap()
    );
    f.apply_sort(
        &win,
        Sort {
            column: Column::Name,
            descending: true,
        },
    );
    Selection::select_all(win.child(id));
    let group = f.context_target(&win, id, Some(2)).unwrap();
    let expected = ["Fabric", "b.txt", "a.txt"]
        .map(|v| right.join(v).into_os_string().into_string().unwrap())
        .join("\r\n");
    assert_eq!(group.subject.text(f.pane()).unwrap(), expected);
    assert!(!item.matches(&f, &win) && !folder.matches(&f, &win));
    let current = f.folder_target(&win).unwrap();
    f.activate_pane(&win, 0);
    assert!(!group.matches(&f, &win) && !current.matches(&f, &win));
    assert_eq!(
        f.folder_target(&win)
            .unwrap()
            .subject
            .text(f.pane())
            .unwrap(),
        root.0.join("Renders").to_str().unwrap()
    );
    f.activate_pane(&win, 1);
    assert!(current.matches(&f, &win));
    f.pane_mut().begin_read();
    assert!(f.folder_target(&win).is_none());
    assert!(!current.matches(&f, &win));
    Ok(())
}

#[test]
fn keyboard_targets_focus_without_collapsing_a_group_containing_it() -> Result<()> {
    let (_root, win, mut f) = sample("focus")?;
    let selection = Selection {
        rows: vec![0, 2],
        focus: Some(2),
        mark: Some(0),
    };
    f.pane_mut().set_selection(selection.clone());
    f.pane().render_selection(&win, LIST, true);
    f.context_menu(&win, LIST, None)?;
    assert_eq!(Selection::read(win.child(LIST)), selection);
    f.pane_mut().selection.focus = Some(1);
    f.pane().render_selection(&win, LIST, true);
    assert_eq!(Selection::context_row(win.child(LIST)), Some(1));
    assert!(!Selection::contains(win.child(LIST), 1));
    f.context_menu(&win, LIST, None)?;
    assert_eq!(win.selection(LIST), Some(1));
    assert_eq!(f.pane().selected(), Some(1));
    assert_eq!(f.pane().entry().unwrap().name, "a.txt");
    Ok(())
}

#[test]
fn even_in_place_size_reordering_expires_a_captured_menu() -> Result<()> {
    let (_root, win, mut f) = sample("reorder")?;
    f.apply_sort(
        &win,
        Sort {
            column: Column::Size,
            descending: true,
        },
    );
    select(&mut f, &win, 0);
    let target = f.context_target(&win, LIST, Some(0)).unwrap();
    let old = f.pane().view.clone();
    f.pane().begin_size();
    f.pane_mut().finish_size(Measurement::Ready(
        local::Size::default(),
        std::time::SystemTime::now(),
    ));
    assert!(f.pane().order_pending());
    f.pane_mut().apply_size_order(0, 5);
    assert!(Rc::ptr_eq(&old, &f.pane().view));
    assert!(!target.hit.current(f.pane()));
    assert!(!target.matches(&f, &win));
    Ok(())
}

#[test]
fn the_menu_of_a_folder_and_of_a_file_hold_only_their_own_commands() -> Result<()> {
    let (_root, win, mut f) = sample("menus")?;
    let unique = |menu: &Menu| {
        let mut ids = menu.ids();
        let count = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), count, "{:?}", menu.labels());
        assert!(ids.iter().all(|&id| id != 0 && id <= usize::from(u16::MAX)));
    };
    // The selected file changes nothing here.
    select(&mut f, &win, 1);
    let menu = f.folder_menu(&win);
    unique(&menu);
    let labels = menu.labels();
    assert_eq!(labels[..4], ["Renders", "New", "Paste", "Undo"]);
    for name in ["View", "Sort by", "Refresh", "Pin current folder"] {
        assert!(labels.contains(&name), "{name}: {labels:?}");
    }
    for name in ["Rename", "Properties", "Color label", "Calculate size"] {
        assert!(!labels.contains(&name), "{name}: {labels:?}");
    }
    assert_eq!(menu.labels_of("View")[..2], ["List", "Gallery"]);
    assert_eq!(menu.labels_of("Sort by").len(), 8);
    assert_eq!(menu.labels_of("New")[0], "Folder");

    // A file, then a folder.
    let menu = f.item_menu(&win, 1, Place::File);
    unique(&menu);
    let labels = menu.labels();
    assert_eq!(labels[..2], ["a.txt", "Open"]);
    for name in [
        "Who uses this file",
        "Copy path",
        "Move to Recycle Bin",
        "Properties",
    ] {
        assert!(labels.contains(&name), "{name}: {labels:?}");
    }
    for name in ["Paste", "Open in", "Calculate size", "Pin folder", "View"] {
        assert!(!labels.contains(&name), "{name}: {labels:?}");
    }
    select(&mut f, &win, 0);
    let menu = f.item_menu(&win, 0, Place::Folder);
    unique(&menu);
    let labels = menu.labels();
    assert_eq!(labels[0], "Fabric");
    assert!(labels.contains(&"Pin folder") && !labels.contains(&"Who uses this file"));
    assert_eq!(menu.labels_of("Open in").len(), 3);

    Selection::select_all(win.child(LIST));
    f.select(&win, LIST);
    let summary = f.pane().group_summary().unwrap();
    let menu = f.group_menu(&win, summary);
    unique(&menu);
    assert!(menu.labels()[0].starts_with("3 ") && menu.labels().contains(&"Copy paths"));
    Ok(())
}

#[test]
fn a_program_can_start_as_administrator_and_a_document_cannot() -> Result<()> {
    let (root, win, mut f) = sample("elevated")?;
    let folder = root.0.join("Renders");
    for name in ["run me.bat", "setup.msi", "tool.exe"] {
        fs::write(folder.join(name), "x")?;
    }
    load(&mut f, &win, &folder);
    let name = "Run as administrator";
    let keys = Modifiers {
        ctrl: true,
        shift: true,
        alt: false,
    };
    for (row, file) in [
        "Fabric",
        "a.txt",
        "b.txt",
        "run me.bat",
        "setup.msi",
        "tool.exe",
    ]
    .iter()
    .enumerate()
    {
        select(&mut f, &win, row);
        assert_eq!(f.pane().path().unwrap(), folder.join(file));
        let menu = f.item_menu(&win, row, Place::File);
        let program = row > 2;
        assert_eq!(menu.labels()[2] == name, program, "{file}");
        assert_eq!(menu.labels().contains(&name), program, "{file}");
        if program {
            assert!(f.key_with_modifiers(&win, VK_RETURN, LIST, keys));
            assert!(f.launching);
            f.launching = false;
        }
    }
    Ok(())
}

#[test]
fn a_choice_in_a_submenu_reaches_its_command() -> Result<()> {
    let (root, win, mut f) = sample("choice")?;
    let choose = |f: &mut Files, id| {
        let target = f.folder_target(&win).unwrap();
        let shown = f.shown();
        f.chosen(&win, id, target, shown, Place::Current, None)
    };
    choose(&mut f, SORT_ROWS + 3)?;
    assert_eq!(f.pane().sort.column, Column::Size);
    let descending = f.pane().sort.descending;
    choose(&mut f, SORT_ROWS + if descending { 10 } else { 11 })?;
    assert_ne!(f.pane().sort.descending, descending);
    choose(&mut f, TYPE_ROWS + 4)?;
    assert_eq!(f.pane().kind, KindFilter::OPTIONS[3]);
    choose(&mut f, TYPE_ROWS + 1)?;
    assert_eq!(f.pane().kind, KindFilter::All);
    choose(&mut f, GALLERY_VIEW)?;
    assert!(f.pane().gallery);
    choose(&mut f, GALLERY_VIEW)?;
    assert!(f.pane().gallery);
    choose(&mut f, LIST_VIEW)?;
    assert!(!f.pane().gallery);

    // Another folder arrived: a command for the old one does nothing.
    let target = f.folder_target(&win).unwrap();
    let shown = f.shown();
    load(&mut f, &win, &root.0.join("Текстури & 100% # 🎨"));
    f.chosen(
        &win,
        operations::NEW_FOLDER,
        target,
        shown,
        Place::Current,
        None,
    )?;
    assert!(f.operations.idle());
    Ok(())
}

#[test]
fn the_way_to_a_folder_keeps_its_ends() {
    let trail = |path: &str| super::trail(Path::new(path));
    assert_eq!(trail(r"D:\"), None);
    assert_eq!(trail(r"D:\Work").unwrap(), "D:");
    assert_eq!(
        trail(r"D:\Work\Orbit\Renders").unwrap(),
        r"D: / Work / Orbit"
    );
    assert_eq!(trail(r"C:\a\b\c\d\e").unwrap(), "C: / … / c / d");
}

mod live;

#[test]
fn replacing_a_tab_in_the_same_slot_expires_its_secondary_press() -> Result<()> {
    use windows::Win32::UI::WindowsAndMessaging::{MSG, WM_RBUTTONDOWN};
    let (_root, win, mut f) = sample("slot")?;
    let other = Tab::new(f.pane().duplicate());
    f.tabs.push(other);
    f.layout(&win);
    let down = MSG {
        hwnd: win.child(TAB),
        message: WM_RBUTTONDOWN,
        ..Default::default()
    };
    assert!(!f.filter_pointer(&win, TAB, &down));
    assert_eq!(f.tab_context(&win, TAB, Some(down.pt)), Some(0));
    assert_eq!(f.tab_context(&win, TAB, Some(down.pt)), None);
    assert!(!f.filter_pointer(&win, TAB, &down));
    f.move_tab(&win, 1, 0);
    assert_eq!(f.tab_context(&win, TAB, Some(down.pt)), None);
    assert_eq!(f.tab_context(&win, TAB, None), Some(0));
    assert_eq!(f.tab_context(&win, TAB + 1, None), Some(1));
    assert_eq!(f.tab_context(&win, TAB + 2, None), None);
    Ok(())
}

#[test]
fn all_commands_come_once_with_the_thing_that_they_are_about() -> Result<()> {
    let (_root, win, mut f) = sample("all")?;
    let list = |f: &mut Files| {
        let (targets, items, sources) = f.every_command(&win, &[]);
        assert_eq!(items.len(), sources.len());
        assert!(items.iter().all(|item| item.row.marked()));
        let names = items.into_iter().map(|item| (item.row.label, item.from));
        (targets.len(), names.collect::<Vec<_>>())
    };
    let count = |names: &[(String, String)], label: &str| {
        names.iter().filter(|(name, _)| name == label).count()
    };
    let has = |names: &[(String, String)], label: &str, from: &str| {
        names.contains(&(label.to_owned(), from.to_owned()))
    };
    let (targets, names) = list(&mut f);
    assert_eq!(targets, 1);
    assert!(!has(&names, "Copy path", "a.txt"));
    select(&mut f, &win, 1);
    let (targets, names) = list(&mut f);
    assert_eq!(targets, 2);
    for from in ["a.txt", "Renders"] {
        assert!(has(&names, "Copy path", from), "{names:?}");
    }
    assert!(has(&names, "Size", "Sort by") && has(&names, "Home", "Locations"));
    assert!(has(&names, "Select all", "") && has(&names, "Rename", ""));
    for label in ["Customize menu…", "Refresh", "Split pane", "New tab"] {
        assert_eq!(count(&names, label), 1, "{label}");
    }
    // What cannot be done now, and the window itself.
    for label in ["Back", "Next tab", "Next pane", "All commands…"] {
        assert_eq!(count(&names, label), 0, "{label}");
    }
    f.window_command(&win, ADD_TAB)?;
    assert_eq!((f.tabs.len(), f.pane().is_page()), (2, true));
    let (targets, names) = list(&mut f);
    assert_eq!((targets, count(&names, "Next tab")), (0, 1));
    assert_eq!(count(&names, "Select all"), 0);
    Ok(())
}
