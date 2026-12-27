use super::*;
use std::fs;

struct Sample(PathBuf);

impl Sample {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("nw-side-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for folder in [
            r"Projects\Orbit\Renders",
            r"Projects\Orbit\Textures",
            "Zeta",
        ] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        fs::write(root.join("note.txt"), "a").unwrap();
        Self(root)
    }
}

impl Drop for Sample {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn window(root: &Path, height: i32) -> Result<(Window, Files)> {
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1400, height)?;
    let places = vec![
        ("Documents", "Документи", "", r"Q:\Documents".into()),
        ("", "", "", root.to_owned()),
    ];
    let mut f = Files::new(&mut win, r"Q:\Folder".into(), places)?;
    f.layout(&win);
    Ok((win, f))
}

fn settle(f: &mut Files, win: &Window) {
    for _ in 0..250 {
        f.ready(win);
        if !f.sidebar.branches.values().any(|b| b.busy) && f.pane().pending.is_none() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the branch was not read");
}

fn tree(f: &Files) -> Vec<(String, u8, Option<bool>)> {
    let folders = f.sidebar.rows.iter().filter_map(|row| match &row.kind {
        Kind::Folder { path, level, open } => {
            let name = path.file_name().unwrap().to_string_lossy();
            Some((name.into_owned(), *level, *open))
        }
        Kind::Note(level, text) => Some((text.to_string(), *level, None)),
        _ => None,
    });
    folders.collect()
}

fn row(name: &str, level: u8, open: Option<bool>) -> (String, u8, Option<bool>) {
    (name.into(), level, open)
}

const DRIVE: u16 = LOCATION + 1;
/// The first folder below the drive. One pin stands above it.
const BRANCH: u16 = NODE + 1;

#[test]
fn a_branch_opens_by_keys_and_shows_only_folders() -> Result<()> {
    let sample = Sample::new("keys");
    let (win, mut f) = window(&sample.0, 900)?;
    assert!(tree(&f).is_empty());
    assert!(f.side_key(&win, VK_RIGHT, DRIVE));
    // The rows below move once, there is no picture with a line about reading.
    let closed = [row("Projects", 1, Some(false)), row("Zeta", 1, None)];
    assert_eq!(tree(&f), closed);
    settle(&mut f, &win);
    assert_eq!(win.value(BRANCH), "Projects, collapsed");

    assert!(f.side_key(&win, VK_RIGHT, BRANCH));
    settle(&mut f, &win);
    assert!(f.side_key(&win, VK_RIGHT, BRANCH + 1));
    settle(&mut f, &win);
    let opened = [
        row("Projects", 1, Some(true)),
        row("Orbit", 2, Some(true)),
        row("Renders", 3, None),
        row("Textures", 3, None),
        row("Zeta", 1, None),
    ];
    assert_eq!(tree(&f), opened);
    // A closed drive remembers what was open inside.
    assert!(f.side_key(&win, VK_LEFT, DRIVE));
    assert!(tree(&f).is_empty() && win.placed(BRANCH).is_none());
    assert!(f.side_key(&win, VK_RIGHT, DRIVE));
    settle(&mut f, &win);
    assert_eq!(tree(&f), opened);
    Ok(())
}

#[test]
fn the_arrow_opens_a_branch_and_the_name_goes_there() -> Result<()> {
    let sample = Sample::new("click");
    let (win, mut f) = window(&sample.0, 900)?;
    f.sidebar.press = Some(WIDTH - 10);
    f.side_click(&win, DRIVE);
    settle(&mut f, &win);
    assert_eq!(f.pane().location.path, Path::new(r"Q:\Folder"));
    f.sidebar.press = Some(indent(1) + 6);
    f.side_click(&win, BRANCH);
    settle(&mut f, &win);
    assert_eq!(tree(&f)[0], row("Projects", 1, Some(true)));
    f.sidebar.press = Some(90);
    f.side_click(&win, BRANCH + 1);
    settle(&mut f, &win);
    assert_eq!(f.pane().location.path, sample.0.join(r"Projects\Orbit"));
    // Enter has no pointer, so it goes to the folder as well.
    f.side_click(&win, BRANCH);
    settle(&mut f, &win);
    assert_eq!(f.pane().location.path, sample.0.join("Projects"));
    Ok(())
}

#[test]
fn a_branch_follows_the_folder_on_screen_and_a_refresh() -> Result<()> {
    let sample = Sample::new("follow");
    let (win, mut f) = window(&sample.0, 900)?;
    f.toggle_branch(&win, sample.0.clone());
    settle(&mut f, &win);
    fs::create_dir(sample.0.join("Alpha")).unwrap();
    f.side_click(&win, DRIVE);
    settle(&mut f, &win);
    assert_eq!(tree(&f)[0].0, "Alpha");
    // Zeta is empty, and that stays known.
    assert_eq!(tree(&f)[2], row("Zeta", 1, None));

    f.toggle_branch(&win, sample.0.join("Projects"));
    settle(&mut f, &win);
    fs::remove_dir_all(sample.0.join(r"Projects\Orbit")).unwrap();
    f.action(&win, REFRESH);
    settle(&mut f, &win);
    assert_eq!(tree(&f)[1], row("Projects", 1, None));
    fs::remove_dir_all(&sample.0).unwrap();
    f.action(&win, REFRESH);
    settle(&mut f, &win);
    assert_eq!(tree(&f), [row("Unavailable", 1, None)]);
    Ok(())
}

#[test]
fn a_long_tree_scrolls_and_the_keyboard_reaches_every_row() -> Result<()> {
    let sample = Sample::new("scroll");
    for n in 0..40 {
        fs::create_dir(sample.0.join(format!("Folder {n:02}"))).unwrap();
    }
    let (win, mut f) = window(&sample.0, 640)?;
    f.toggle_branch(&win, sample.0.clone());
    settle(&mut f, &win);
    // The opened branch is in view, and so is its drive.
    assert!(win.placed(PLACE_MENU).is_some() && win.placed(DRIVE).is_some());
    assert!(win.placed(BRANCH + 3).is_some());
    let last = f.sidebar.rows.len() - 1;
    assert_eq!(f.sidebar.rows[last].id, 0);
    f.scroll_side(&win, 500);
    assert!(f.sidebar.rows[last].id != 0 && win.placed(HOME).is_none());
    let [_, top, _, height] = win.placed(f.sidebar.rows[last].id).unwrap();
    let [_, menu, ..] = win.placed(PLACE_MENU).unwrap();
    assert!(top + height <= menu);
    let id = f.sidebar.rows[last].id;
    assert!(f.side_key(&win, VK_HOME, id));
    assert!(win.placed(HOME).is_some());
    let mut steps = 0;
    let mut at = 0;
    while at < last {
        let id = f.sidebar.rows[at].id;
        assert!(id != 0, "row {at} is hidden");
        assert!(f.side_key(&win, VK_DOWN, id));
        at += 1 + usize::from(!f.sidebar.rows[at + 1].selectable());
        steps += 1;
        assert!(steps < 200);
    }
    assert!(f.sidebar.rows[last].id != 0);
    // Without a branch everything fits again.
    f.toggle_branch(&win, sample.0.clone());
    assert!(win.placed(PLACE_MENU).is_none() && win.placed(HOME).is_some());
    Ok(())
}

#[test]
fn a_group_closes_under_its_caption() -> Result<()> {
    let sample = Sample::new("group");
    let (win, mut f) = window(&sample.0, 900)?;
    let locations = GROUP + Group::Locations as u16;
    assert_eq!(win.value(locations), "Locations, expanded");
    f.event(&win, Event::Button(locations))?;
    assert_eq!(win.value(locations), "Locations, collapsed");
    assert!(win.placed(DRIVE).is_none() && win.placed(BIN_NAV).is_none());
    assert!(win.placed(NODE).is_some() && win.placed(HOME).is_some());
    // The arrow keys close, open and pass over the caption.
    assert!(f.side_key(&win, VK_LEFT, locations));
    assert!(win.placed(DRIVE).is_none());
    assert!(f.side_key(&win, VK_RIGHT, locations));
    assert!(win.placed(DRIVE).is_some() && win.placed(BIN_NAV).is_some());

    // A low window keeps the captions, so a closed group can open again.
    let (win, mut f) = pinned(&sample.0)?;
    f.places.push(("", "", "", sample.0.clone()));
    f.event(&win, Event::Button(locations))?;
    let drive = |row: &Row| row.kind == Kind::Place(3);
    assert!(!f.sidebar.rows.iter().any(drive));
    win.resize_hidden(1400, 420)?;
    f.layout(&win);
    assert!(!f.sidebar.rows.iter().any(drive));
    f.scroll_side(&win, 500);
    assert!(win.placed(locations).is_some());
    Ok(())
}

#[test]
fn a_caption_stands_only_with_its_first_row() -> Result<()> {
    let rows = [
        (Kind::Fixed(HOME), 36),
        (Kind::Caption(Group::Pinned), 49),
        (Kind::Caption(Group::Locations), 49),
        (Kind::Fixed(BIN_NAV), 36),
    ];
    let side = Sidebar {
        rows: rows.map(|(kind, height)| Row::new(kind, height)).into(),
        ..Default::default()
    };
    // The first group is closed, so its caption is all there is.
    assert_eq!(side.end(0, 36 + 49), 2);
    assert_eq!(side.end(0, 36 + 98), 2);
    assert_eq!(side.end(0, 36 + 98 + 36), 4);
    assert_eq!(side.end(2, 49), 3, "something must be there");

    let sample = Sample::new("caption");
    let (win, mut f) = pinned(&sample.0)?;
    f.places.push(("", "", "", sample.0.clone()));
    let caption = |row: &Row| matches!(row.kind, Kind::Caption(_));
    for height in 420..=900 {
        win.resize_hidden(1400, height)?;
        f.layout(&win);
        let rows = &f.sidebar.rows;
        let last = rows.iter().rposition(|row| row.id != 0).unwrap();
        assert!(!caption(&rows[last]), "height {height}");
    }
    for height in (420..=620).step_by(10) {
        win.resize_hidden(1400, height)?;
        f.layout(&win);
        let count = f.sidebar.rows.len();
        f.focus_side(&win, 0);
        for (key, order) in [
            (VK_DOWN, (0..count).collect::<Vec<_>>()),
            (VK_UP, (0..count).rev().collect()),
        ] {
            for n in order {
                let rows = &f.sidebar.rows;
                assert!(rows[n].id != 0, "height {height}, row {n}");
                assert!(!caption(&rows[n]) || rows[n + 1].id != 0);
                let id = rows[n].id;
                assert!(f.side_key(&win, key, id));
            }
        }
    }
    Ok(())
}

#[test]
fn the_thumb_follows_the_height_without_jumps_and_never_comes_back() -> Result<()> {
    let sample = Sample::new("thumb");
    let (win, mut f) = pinned(&sample.0)?;
    f.places.push(("", "", "", sample.0.clone()));
    for end in [false, true] {
        let mut old: Option<(i32, i32)> = None;
        for height in (420..=900).rev() {
            win.resize_hidden(1400, height)?;
            f.layout(&win);
            if end {
                f.scroll_side(&win, 500);
            }
            let captions = f.sidebar.rows.iter();
            let captions = captions.filter(|row| matches!(row.kind, Kind::Caption(_)));
            assert_eq!(captions.count(), 2, "height {height}");
            let space = f.side_space(&win);
            let new = f.sidebar.thumb(space, space);
            if let Some((top, high)) = old {
                let (now, size) = new.expect("the thumb went away again");
                // One pixel of the window is less than one of the thumb.
                assert!((0..=2).contains(&(high - size)), "height {height}");
                assert!(end || top == 0 && now == 0, "height {height}");
                assert!(now + size <= space && (top + high - now - size).abs() <= 2);
            }
            old = new;
        }
        assert!(old.is_some());
    }
    Ok(())
}

const PINNED_GROUP: u16 = GROUP + Group::Pinned as u16;

fn pin_names(f: &Files, win: &Window) -> Vec<String> {
    let rows = f.sidebar.rows.iter();
    rows.filter_map(|row| match &row.kind {
        Kind::Pin(link) => Some(saved::view::link_name(win, link)),
        Kind::PinFolder => Some("+".into()),
        Kind::PinStandard => Some("*".into()),
        _ => None,
    })
    .collect()
}

fn pinned(root: &Path) -> Result<(Window, Files)> {
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1400, 900)?;
    let places = ["Documents", "Music", "Videos"].map(|name| (name, "", "", root.join(name)));
    let mut f = Files::new(&mut win, r"Q:\Folder".into(), places.into())?;
    f.saved.use_store(root.join("profile"));
    f.layout(&win);
    Ok((win, f))
}

fn saved(f: &mut Files, win: &Window) {
    for _ in 0..250 {
        f.ready(win);
        if !f.saved.waits() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the list was not saved");
}

#[test]
#[ignore = "uses the Windows user DPAPI profile for a disposable list"]
fn live_pins_move_and_go_by_keys_and_every_window_follows() -> Result<()> {
    let sample = Sample::new("pins");
    let ctrl = Modifiers {
        ctrl: true,
        ..Default::default()
    };
    let plain = Modifiers::default();
    let (win, mut f) = pinned(&sample.0)?;
    let (other, mut g) = pinned(&sample.0)?;
    assert_eq!(win.value(PINNED_GROUP), "Pinned, expanded");
    assert_eq!(pin_names(&f, &win), ["Documents", "Music", "Videos"]);
    assert!(f.pin_key(&win, VK_DOWN, NODE, ctrl));
    saved(&mut f, &win);
    assert_eq!(pin_names(&f, &win), ["Music", "Documents", "Videos"]);
    assert!(f.pin_key(&win, VK_DELETE, NODE + 2, plain));
    saved(&mut f, &win);
    assert_eq!(pin_names(&f, &win), ["Music", "Documents"]);
    assert!(win.value(STATUS).starts_with("Unpinned."));
    // Not a pin, and nowhere to go.
    assert!(!f.pin_key(&win, VK_DELETE, HOME, plain));
    assert!(f.pin_key(&win, VK_UP, NODE, ctrl) && !f.saved.waits());

    g.check_links();
    saved(&mut g, &other);
    assert_eq!(pin_names(&g, &other), ["Music", "Documents"]);
    for _ in 0..2 {
        assert!(g.pin_key(&other, VK_DELETE, NODE, plain));
        saved(&mut g, &other);
    }
    assert_eq!(pin_names(&g, &other), ["+", "*"]);
    // The other window still shows the old list. It must not win.
    f.edit_pins(
        &win,
        saved::Edit::Pin(vec![sample.0.join("Zeta"), sample.0.join("Projects")], 0),
    );
    saved(&mut f, &win);
    assert_eq!(pin_names(&f, &win), ["Zeta", "Projects"]);
    f.restore_pins(&win);
    saved(&mut f, &win);
    let all = ["Zeta", "Projects", "Documents", "Music", "Videos"];
    assert_eq!(pin_names(&f, &win), all);
    // Home shows the same list, and the folders themselves are untouched.
    f.action(&win, ADD_TAB);
    let cards = f.pane().view.links.iter().take(all.len());
    assert!(cards.map(|row| row.name.as_str()).eq(all));
    assert!(sample.0.join(r"Projects\Orbit\Renders").is_dir());
    Ok(())
}

#[test]
fn only_labels_in_use_have_a_row() -> Result<()> {
    let sample = Sample::new("labels");
    let (win, mut f) = window(&sample.0, 900)?;
    let group = GROUP + Group::Labels as u16;
    assert!(win.placed(group).is_none() && win.placed(LABELED).is_none());
    f.pane_mut().label = Some(labels::Label::ALL[1]);
    f.layout(&win);
    assert!(win.placed(group).is_some() && win.placed(LABELED + 1).is_some());
    assert!(win.placed(LABELED).is_none());
    Ok(())
}
