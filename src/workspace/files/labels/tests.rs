use super::*;
use crate::workspace::files::operations;
use std::{fs, time::Duration};

struct Sample(PathBuf);

impl Drop for Sample {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn settle(f: &mut Files, win: &Window) {
    for _ in 0..250 {
        f.ready(win);
        f.watch_timer(win);
        // A held mouse button puts the check of the labels off.
        let read = f.label_store().and_then(|s| s.stamp()) == f.labels.seen;
        if read && f.operations.settled() && !f.labels.reading && f.pane().ready() {
            f.ready(win);
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the change did not finish");
}

fn window(name: &str) -> Result<(Sample, Window, Files)> {
    let root = std::env::temp_dir().join(format!("nw-color-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join(r"files\Inner"))?;
    for file in ["a.txt", "b.txt", "c.txt", r"Inner\deep.txt"] {
        fs::write(root.join("files").join(file), file)?;
    }
    let sample = Sample(root);
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1584, 960)?;
    let mut f = Files::new(&mut win, sample.0.join("files"), Vec::new())?;
    f.labels.store = Some(Store(sample.0.join("store")));
    f.layout(&win);
    f.initial_read(&win, None, None);
    settle(&mut f, &win);
    Ok((sample, win, f))
}

fn names(f: &Files) -> Vec<String> {
    let view = &f.pane().view;
    (0..view.len()).map(|row| view.value(row, 0)).collect()
}

fn choose(f: &mut Files, win: &Window, wanted: &[&str]) {
    let rows: Vec<_> = (0..names(f).len())
        .filter(|&row| wanted.contains(&names(f)[row].as_str()))
        .collect();
    assert_eq!(rows.len(), wanted.len());
    let selection = Selection {
        focus: rows.last().copied(),
        mark: rows.first().copied(),
        rows,
    };
    f.pane_mut().set_selection(selection);
    f.pane().render_selection(win, LIST, false);
    f.detail(win);
}

fn mark(f: &mut Files, win: &Window, wanted: &[&str], label: Option<Label>) {
    choose(f, win, wanted);
    let keys = f.label_keys().unwrap();
    f.set_label(win, keys, label);
    settle(f, win);
}

fn shown(f: &Files) -> Vec<(String, String)> {
    let view = &f.pane().view;
    let rows = 0..view.len();
    rows.map(|row| (view.value(row, 0), view.value(row, 4)))
        .filter(|(_, label)| !label.is_empty())
        .collect()
}

fn row(name: &str, label: &str) -> (String, String) {
    (name.into(), label.into())
}

#[test]
fn a_label_is_shown_sorted_filtered_and_undone() -> Result<()> {
    let (_sample, win, mut f) = window("list")?;
    assert_eq!(f.common_label(), None);
    mark(&mut f, &win, &["c.txt"], Some(Label::Approved));
    mark(&mut f, &win, &["b.txt", "Inner"], Some(Label::Draft));
    assert_eq!(
        shown(&f),
        [
            row("Inner", "Draft"),
            row("b.txt", "Draft"),
            row("c.txt", "Approved")
        ]
    );
    assert_eq!(f.common_label(), Some(Common::One(Label::Draft)));
    // The filter leaves only files without a label, but the column stays.
    assert!(f.pane().view.labelled.get());
    f.pane_mut()
        .edit_filter("a.txt".into(), KindFilter::All, None, 0);
    f.pane_mut().rebuild();
    assert!(names(&f) == ["a.txt"] && f.pane().view.labelled.get());
    f.pane_mut()
        .edit_filter(String::new(), KindFilter::All, None, 0);
    f.pane_mut().rebuild();
    choose(&mut f, &win, &["b.txt", "Inner"]);
    assert!(win.tab_stop(DETAIL_LABEL) && win.value(DETAIL_LABEL).ends_with(": Draft"));
    assert_eq!(f.pane().view.dot(2), Some((4, 0xbdb0ff)));

    f.sort_column(&win, Column::Label, false);
    assert_eq!(names(&f), ["Inner", "c.txt", "b.txt", "a.txt"]);
    f.sort_column(&win, Column::Label, true);
    assert_eq!(names(&f), ["Inner", "b.txt", "c.txt", "a.txt"]);

    // The sidebar shows one label, and the same row everything again.
    let draft = LABELED + 2;
    f.event(&win, Event::Button(draft))?;
    assert_eq!(names(&f), ["Inner", "b.txt"]);
    assert_eq!(win.value(TYPE_FILTER), "Draft");
    choose(&mut f, &win, &["b.txt"]);
    // An item that leaves the filter gives its place to a neighbour.
    let keys = f.label_keys().unwrap();
    f.set_label(&win, keys, Some(Label::Review));
    settle(&mut f, &win);
    assert_eq!(names(&f), ["Inner"]);
    assert_eq!(f.pane().selected(), Some(0));
    assert_eq!(win.value(OFFER), "Label changed");
    f.event(&win, Event::Button(OFFER_UNDO))?;
    assert!(win.placed(OFFER).is_none());
    settle(&mut f, &win);
    assert_eq!(names(&f), ["Inner", "b.txt"]);
    f.event(&win, Event::Button(draft))?;
    assert_eq!(names(&f).len(), 4);
    assert!(f.pane().label.is_none());

    // Undo keeps what another window has changed since.
    mark(&mut f, &win, &["b.txt", "c.txt"], Some(Label::Source));
    choose(&mut f, &win, &["c.txt"]);
    let keys = f.label_keys().unwrap();
    f.label_store().unwrap().set(&keys, Some(Label::Review))?;
    settle(&mut f, &win);
    choose(&mut f, &win, &["b.txt", "c.txt"]);
    assert_eq!(f.common_label(), Some(Common::Mixed));
    f.change_files(&win, operations::UNDO);
    settle(&mut f, &win);
    let labels = shown(&f);
    assert!(labels.contains(&row("b.txt", "Draft")) && labels.contains(&row("c.txt", "Review")));
    assert_eq!(
        win.value(STATUS),
        "Labels restored. Changed again later and kept: 1"
    );
    win.test_language(new_win::start::settings::Language::Ukrainian);
    f.relabel(&win);
    assert!(shown(&f).contains(&row("c.txt", "На перевірці")));
    Ok(())
}

#[test]
fn a_label_opens_a_page_with_all_folders() -> Result<()> {
    let (sample, win, mut f) = window("page")?;
    mark(&mut f, &win, &["a.txt", "Inner"], Some(Label::Source));
    f.read(&win, sample.0.join(r"files\Inner"), Move::Open);
    settle(&mut f, &win);
    mark(&mut f, &win, &["deep.txt"], Some(Label::Source));
    // The menu of places has the labels that some file has.
    let places = f.place_rows(&win, &[]);
    assert!(places.labels().contains(&"Source") && !places.labels().contains(&"Draft"));
    let found = |f: &mut Files| {
        for _ in 0..250 {
            f.ready(&win);
            f.watch_timer(&win);
            if f.labels.finding.is_none() && !f.labels.reading && f.operations.settled() {
                return f
                    .pane()
                    .view
                    .links
                    .iter()
                    .map(|r| r.value(0))
                    .collect::<Vec<_>>();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the files were not found");
    };
    // The menu leads there, and so does the sidebar.
    f.event(&win, Event::Button(HOME))?;
    let page = CollectionPage::Label(Label::Source);
    f.visit_page(&win, Move::Open, page);
    assert_eq!(f.pane().label_page(), Some(Label::Source));
    assert_eq!(found(&mut f), ["Inner", "a.txt", "deep.txt"]);
    assert_eq!(win.value(PAGE_TITLE), "Source: all folders");
    assert!(win.value(STATUS).contains("1") && win.placed(PAGE_EDIT).is_none());
    f.event(&win, Event::Button(LABELED + 2))?;
    assert_eq!(f.pane().label_page(), Some(Label::Draft));
    assert!(found(&mut f).is_empty());
    assert_eq!(win.value(EMPTY_TITLE), "No files with this label");
    f.action(&win, BACK);
    assert_eq!(found(&mut f).len(), 3);

    // The label goes away here too, and undo brings it back.
    f.choose_card(&win, 1);
    f.unlabel_page_link(&win);
    settle(&mut f, &win);
    assert_eq!(found(&mut f), ["Inner", "deep.txt"]);
    for (command, left) in [(operations::UNDO, 3), (operations::REDO, 2)] {
        f.change_files(&win, command);
        settle(&mut f, &win);
        assert_eq!(found(&mut f).len(), left);
    }
    f.change_files(&win, operations::UNDO);
    settle(&mut f, &win);
    assert_eq!(found(&mut f).len(), 3);
    fs::remove_file(sample.0.join(r"files\a.txt"))?;
    f.action(&win, REFRESH);
    assert_eq!(found(&mut f), ["Inner", "deep.txt"]);
    f.pane_mut().select_one(None);
    f.detail(&win);
    assert!(win.value(STATUS).ends_with("Not found  1"));
    // In a folder the same row only narrows the list.
    f.choose_card(&win, 0);
    f.open_page_item(&win);
    settle(&mut f, &win);
    f.event(&win, Event::Button(LABELED + 3))?;
    assert_eq!(f.pane().label, Some(Label::Source));
    assert_eq!(names(&f), ["deep.txt"]);
    Ok(())
}

#[test]
fn a_label_stays_with_the_renamed_file_and_not_with_its_copy() -> Result<()> {
    let (sample, win, mut f) = window("follow")?;
    let folder = sample.0.join("files");
    mark(&mut f, &win, &["a.txt", "b.txt"], Some(Label::Source));
    fs::rename(folder.join("a.txt"), folder.join("renamed.txt"))?;
    fs::copy(folder.join("b.txt"), folder.join("copy.txt"))?;
    f.action(&win, REFRESH);
    settle(&mut f, &win);
    assert_eq!(
        shown(&f),
        [row("b.txt", "Source"), row("renamed.txt", "Source")]
    );
    // A new name given here keeps it as well.
    choose(&mut f, &win, &["b.txt"]);
    let source = f.sources(&win).unwrap();
    let name = "again.txt".to_owned();
    let action = shell::operations::Change::Rename(name.clone());
    f.submit_change(&win, source, action, Some(name), None);
    settle(&mut f, &win);
    settle(&mut f, &win);
    assert_eq!(
        shown(&f),
        [row("again.txt", "Source"), row("renamed.txt", "Source")]
    );
    // The filter stays in this folder and returns with it.
    f.show_label(&win, Some(Label::Source));
    f.read(&win, folder.join("Inner"), Move::Open);
    settle(&mut f, &win);
    assert!(f.pane().label.is_none() && names(&f) == ["deep.txt"]);
    f.action(&win, BACK);
    settle(&mut f, &win);
    assert_eq!(f.pane().label, Some(Label::Source));
    assert_eq!(names(&f).len(), 2);
    f.clear_filter(&win);
    assert_eq!(names(&f).len(), 5);
    Ok(())
}

#[test]
fn only_files_can_be_shared() -> Result<()> {
    let (_sample, win, mut f) = window("share")?;
    choose(&mut f, &win, &["a.txt", "c.txt"]);
    f.layout(&win);
    assert!(f.can_share() && win.tab_stop(SHARE));
    choose(&mut f, &win, &["a.txt", "Inner"]);
    f.layout(&win);
    assert!(!f.can_share() && !win.tab_stop(SHARE));
    f.event(&win, Event::Button(SHARE))?;
    assert!(f.sharing.is_none());
    Ok(())
}

/// The folder of the design with its labels.
#[test]
fn the_folder_of_the_design_is_filtered_and_counted_as_there() -> Result<()> {
    let (sample, win, mut f) = window("frames")?;
    let folder = sample.0.join("files");
    fs::remove_dir_all(&folder)?;
    for name in ["Exports", "Compositing"] {
        fs::create_dir_all(folder.join(name))?;
    }
    const APPROVED: [&str; 4] = [
        "Delivery.zip",
        "Orbit_Front.png",
        "Orbit_Hero.png",
        "Orbit_Hinge.png",
    ];
    const REVIEW: [&str; 4] = [
        "Orbit_Dial.png",
        "Orbit_Mesh.png",
        "Slides.pdf",
        "Turntable.mp4",
    ];
    const SOURCE: [&str; 4] = [
        "Lighting.blend",
        "Lighting.hdr",
        "Orbit.blend",
        "Room_tone.flac",
    ];
    let plain = [
        "Materials.csv",
        "Notes.md",
        "Presentation.fig",
        "render-config.toml",
        "Scene_backup.7z",
    ];
    let files = [
        &APPROVED[..],
        &REVIEW,
        &["Orbit_Coral.png"],
        &SOURCE,
        &plain,
    ]
    .concat();
    for name in files {
        fs::write(folder.join(name), "1234")?;
    }
    f.action(&win, REFRESH);
    settle(&mut f, &win);
    let labels = [
        (Label::Approved, &APPROVED[..]),
        (Label::Review, &REVIEW),
        (Label::Draft, &["Orbit_Coral.png"]),
        (Label::Source, &SOURCE),
    ];
    for (label, names) in labels {
        mark(&mut f, &win, names, Some(label));
    }
    let before = shown(&f);
    assert_eq!((names(&f).len(), before.len()), (20, 13));

    for (n, (_, wanted)) in labels.iter().enumerate() {
        let button = Event::Button(LABELED + n as u16);
        f.event(&win, button)?;
        assert_eq!(names(&f), *wanted);
        choose(&mut f, &win, &wanted[..1]);
        let noun = if wanted.len() == 1 { "item" } else { "items" };
        let status = format!("{} {noun}   ·   1 selected   ·   4 B", wanted.len());
        assert_eq!(win.value(STATUS), status);
        f.event(&win, Event::Button(LABELED + n as u16))?;
    }
    win.text(FIND, "orbit");
    f.event(&win, Event::Change(FIND))?;
    f.event(&win, Event::Timer(FILTER_TIMER))?;
    let found = names(&f);
    assert!(found.len() == 7 && found.iter().all(|name| name.starts_with("Orbit")));
    win.text(FIND, "");
    f.event(&win, Event::Change(FIND))?;
    f.event(&win, Event::Timer(FILTER_TIMER))?;

    // Every change of Hero, and nobody else.
    let others = |all: &[(String, String)]| -> Vec<(String, String)> {
        let mut all = all.to_vec();
        all.retain(|(name, _)| name != "Orbit_Hero.png");
        all
    };
    for (label, word) in [
        (Some(Label::Review), "Review"),
        (Some(Label::Draft), "Draft"),
        (Some(Label::Source), "Source"),
        (None, ""),
    ] {
        mark(&mut f, &win, &["Orbit_Hero.png"], label);
        let now = shown(&f);
        assert_eq!(others(&now), others(&before));
        let hero = now.iter().find(|(name, _)| name == "Orbit_Hero.png");
        assert_eq!(hero.map_or("", |(_, label)| label), word);
        assert_eq!(names(&f).len(), 20);
    }
    Ok(())
}
