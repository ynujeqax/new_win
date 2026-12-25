use super::*;
use new_win::native::archive::{Format, Level as Packed, Writer};

/// Names that end with a slash are folders.
fn pack(name: &str, format: Format, secret: Option<&str>, all: &[(&str, &[u8])]) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("nw-browse-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("a.zip");
    let mut writer = Writer::create(&path, format, Packed::Standard, secret).unwrap();
    for (name, data) in all {
        let size = data.len() as u64;
        writer.add(name, name.ends_with('/'), size, None).unwrap();
        writer.write(data).unwrap();
    }
    writer.finish().unwrap();
    path
}

fn remove(path: &Path) {
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

fn settle(win: &Window, f: &mut Files) {
    let start = Instant::now();
    while f.browse.job.is_some() {
        assert!(start.elapsed().as_secs() < 20);
        std::thread::sleep(std::time::Duration::from_millis(5));
        f.ready(win);
    }
}

fn window(path: &Path) -> Result<(Window, Files)> {
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1400, 900)?;
    let mut f = Files::new(&mut win, path.parent().unwrap().into(), vec![])?;
    f.sync(&win);
    f.layout(&win);
    f.show_archive(&win, path.into());
    settle(&win, &mut f);
    Ok((win, f))
}

fn names(f: &Files) -> Vec<String> {
    let table = &f.browse.table;
    (0..table.len()).map(|row| table.value(row, 0)).collect()
}

fn choose(win: &Window, f: &mut Files, rows: &[usize]) {
    let selection = Selection {
        rows: rows.to_vec(),
        focus: rows.first().copied(),
        mark: rows.first().copied(),
    };
    controls::table(
        win.child(ARC),
        ARC,
        f.browse.table.clone(),
        &selection,
        false,
    );
    f.browse_selection(win);
}

const PLAIN: Modifiers = Modifiers {
    ctrl: false,
    alt: false,
    shift: false,
};

#[test]
fn folders_are_shown_even_when_the_archive_does_not_name_them() -> Result<()> {
    let all: [(&str, &[u8]); 5] = [
        ("Set/deep/two.txt", b"22"),
        (r"Set\one.png", b"1"),
        ("b10.txt", b"1234567890"),
        ("b9.txt", b"123"),
        ("Empty/", b""),
    ];
    let path = pack("folders", Format::Zip, None, &all);
    let (win, mut f) = window(&path)?;
    assert_eq!(names(&f), ["Empty", "Set", "b9.txt", "b10.txt"]);
    assert_eq!(win.value(STATUS), "4 items");
    // The other end is about the whole archive, whatever folder is open.
    let size = |f: &Files| f.browse_size(&win).unwrap().1;
    let packed = format!("packed: {}", bytes(f.browse.size, false));
    let whole = format!("4 files{PARTS}16 B{PARTS}{packed}");
    assert_eq!(size(&f), whole);
    assert_eq!(win.value(ADDRESS), path.to_string_lossy());
    assert!(win.placed(ARC_LOCK).is_none() && !win.tab_stop(ARC_SOME));
    assert!(win.tab_stop(ARC_ALL) && win.tab_stop(ARC_CHECK));
    f.event(&win, Event::Column(ARC, 3))?;
    assert_eq!(names(&f)[2..], ["b10.txt", "b9.txt"]);
    f.event(&win, Event::Open(ARC, 1))?;
    assert_eq!(
        (names(&f), &*f.browse.place),
        (vec!["deep".into(), "one.png".into()], "Set")
    );
    assert!(win.value(ADDRESS).ends_with(r"a.zip\Set"));
    assert_eq!(size(&f), whole);
    f.event(&win, Event::Open(ARC, 0))?;
    assert_eq!(names(&f), ["two.txt"]);
    // A file is never started from an archive.
    f.event(&win, Event::Open(ARC, 0))?;
    assert_eq!(win.value(STATUS), "Extract the file to open it");
    assert_eq!(f.browse_key(&win, VK_BACK, ARC, PLAIN), Some(true));
    assert_eq!(f.browse_selected(&win), ["deep"]);
    f.event(&win, Event::Crumb(path.clone()))?;
    assert_eq!(names(&f).len(), 4);
    win.text(ARC_FIND, "b1");
    f.event(&win, Event::Change(ARC_FIND))?;
    assert_eq!(
        (names(&f), win.value(STATUS)),
        (vec!["b10.txt".into()], "1 of 4".into())
    );
    assert_eq!(f.browse_key(&win, VK_ESCAPE, ARC, PLAIN), Some(true));
    assert_eq!(names(&f).len(), 4);
    f.event(&win, Event::Crumb(path.parent().unwrap().into()))?;
    assert!(!f.archive_shown() && win.placed(ARC).is_none());
    assert_eq!(win.value(ADDRESS), path.parent().unwrap().to_string_lossy());
    remove(&path);
    Ok(())
}

#[test]
fn a_page_replaces_another_only_when_it_is_complete() {
    let work = || {
        let all: [(&str, &[u8]); 2] = [("Set/one.txt", b"1"), ("two.txt", b"22")];
        let path = pack("whole", Format::Zip, None, &all);
        let (win, mut f) = window(&path).unwrap();
        win.unhide();
        let mut whole = |change: &dyn Fn(&mut Files)| {
            win.finish_page();
            assert!(!new_win::native::tasks::held(win.handle));
            change(&mut f);
            assert!(new_win::native::tasks::held(win.handle));
        };
        whole(&|f| f.browse_place(&win, "Set".into(), &[]));
        whole(&|f| f.leave_page(&win));
        whole(&|f| f.show_archive(&win, path.clone()));
        whole(&|f| f.show_queue(&win));
        whole(&|f| f.leave_page(&win));
        whole(&|f| f.layout(&win));
        win.finish_page();
        remove(&path);
    };
    std::thread::spawn(move || crate::message::tests::unseen(work))
        .join()
        .unwrap();
}

#[test]
fn a_locked_archive_shows_its_names_and_asks_for_the_password() -> Result<()> {
    let path = pack("locked", Format::Zip, Some("right"), &[("a.txt", b"a")]);
    let (win, mut f) = window(&path)?;
    assert_eq!(names(&f), ["a.txt"]);
    // The number of files is at the other end already.
    let (_, size, _) = f.browse_size(&win).unwrap();
    assert!(size.starts_with(&format!("1 B{PARTS}packed: ")), "{size}");
    assert_eq!(win.value(ARC_LOCK), "Password required to extract");
    assert!(win.placed(ARC_ENTER).is_some() && f.browse.table.locked(0, TYPE_COLUMN - 1));
    assert!(f.browse.summary(None).locked);
    // The question has no answer in tests, so nothing is checked.
    f.event(&win, Event::Button(ARC_CHECK))?;
    assert!(f.browse.job.is_none());
    f.browse_job(&win, What::Opening, |_| {
        Done::Opened("right".into(), true, Ok(()))
    });
    settle(&win, &mut f);
    assert!(win.placed(ARC_LOCK).is_none() && !f.browse.summary(None).locked);
    assert_eq!(win.value(STATUS), "No problems found");
    f.end_preview(&win);
    assert!(f.browse.secret.is_none());
    remove(&path);
    Ok(())
}

#[test]
fn a_check_leads_to_the_damaged_file() -> Result<()> {
    let noise: Vec<u8> = (1..90_000u64)
        .map(|n| (n.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 51 ^ n >> 3) as u8)
        .collect();
    let all: [(&str, &[u8]); 2] = [("Set/bad.bin", &noise), ("good.txt", b"good")];
    let path = pack("check", Format::Zip, None, &all);
    let mut data = std::fs::read(&path).unwrap();
    data[2000] ^= 255;
    std::fs::write(&path, data).unwrap();
    let (win, mut f) = window(&path)?;
    f.event(&win, Event::Button(ARC_CHECK))?;
    assert!(f.browse_checking());
    settle(&win, &mut f);
    assert_eq!(win.value(STATUS), "Archive check failed");
    // The folder shows it too.
    assert_eq!(f.browse.table.value(0, TYPE_COLUMN), "Has damaged files");
    assert_ne!(f.browse.table.icon(1), Some(("\u{e7ba}", 0xffca89)));
    f.browse_review(&win, "Set/bad.bin");
    assert_eq!(f.browse_selected(&win), ["bad.bin"]);
    assert_eq!(f.browse.table.value(0, TYPE_COLUMN), "Damaged");
    let found = Checked {
        files: 9,
        failed: vec![("Set/bad.bin".into(), Fault::Damaged); 3],
        ..Checked::default()
    };
    let report = Report::new(&win, &f.browse, &found);
    assert_eq!(report.body, "3 files in a.zip failed the integrity check.");
    assert_eq!(
        report.note,
        "bad.bin and 2 more\nThe source archive was left unchanged."
    );
    // Nothing is promised about contents without a sum.
    let body = |unproven| {
        let found = Checked {
            files: 9,
            unproven,
            ..Checked::default()
        };
        Report::new(&win, &f.browse, &found).body
    };
    assert!(body(0).contains("passed the integrity check"));
    assert!(body(1).contains("changed contents would not be noticed"));
    remove(&path);
    Ok(())
}

#[test]
fn chosen_items_come_out_and_other_files_are_explained() -> Result<()> {
    let all: [(&str, &[u8]); 3] = [("x/a.txt", b"a"), ("x/b.txt", b"bb"), ("c.txt", b"c")];
    let path = pack("chosen", Format::Zip, None, &all);
    let (win, mut f) = window(&path)?;
    choose(&win, &mut f, &[0]);
    assert!(win.tab_stop(ARC_SOME));
    let chosen = Chosen {
        folder: String::new(),
        names: f.browse_selected(&win).into_iter().collect(),
    };
    let summary = f.browse.summary(Some(&chosen));
    assert_eq!((summary.files, summary.size), (2, 3));
    // An answer for another page changes nothing.
    f.browse_ready(
        &win,
        &Token::default(),
        Done::Listed(Err(Fault::Damaged), 0),
    );
    assert_eq!(names(&f), ["x", "c.txt"]);
    f.end_preview(&win);
    std::fs::write(&path, "Only a text.").unwrap();
    f.show_archive(&win, path.clone());
    settle(&win, &mut f);
    assert_eq!(win.value(EMPTY_TITLE), "The archive cannot be opened");
    assert!(win.value(EMPTY_NOTE).starts_with("This is not an archive"));
    assert!(!win.value(EMPTY_NOTE).ends_with('.'));
    assert!(!win.tab_stop(ARC_ALL) && !win.tab_stop(ARC_CHECK));
    remove(&path);
    Ok(())
}
