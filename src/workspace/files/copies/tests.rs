use super::*;
use std::{fs, time::Duration};

struct Sample(PathBuf);

impl Drop for Sample {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Waits for the copies, and then for the folder with them.
fn settle(f: &mut Files, win: &Window) {
    for again in [true, false] {
        let done = (0..500).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            f.ready(win);
            f.operations.settled() && f.pane().ready()
        });
        assert!(done, "the copies did not finish");
        f.ready(win);
        if again {
            f.action(win, REFRESH);
        }
    }
}

fn choose(f: &mut Files, win: &Window, wanted: &[&str]) {
    let names = f.pane().view.clone();
    let rows: Vec<_> = (0..names.len())
        .filter(|&row| wanted.contains(&names.value(row, 0).as_str()))
        .collect();
    assert_eq!(rows.len(), wanted.len());
    f.pane_mut().set_selection(Selection {
        focus: rows.last().copied(),
        mark: rows.first().copied(),
        rows,
    });
    f.pane().render_selection(win, LIST, false);
    f.detail(win);
}

#[test]
fn copies_stand_beside_the_pictures_and_ctrl_z_takes_them_back() -> Result<()> {
    let root = std::env::temp_dir().join(format!("nw-copies-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root)?;
    let root = Sample(root);
    // The camera was held upright, so the photo is 16 wide and 24 high.
    let (photo, note) = (images::jpeg(Some(6)), b"words");
    fs::write(root.0.join("a.JPG"), &photo)?;
    fs::write(root.0.join("b.png"), images::PNG)?;
    fs::write(root.0.join("c.txt"), note)?;
    fs::write(root.0.join("d.png"), b"\x89PNG\r\n\x1a\nbroken")?;
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1584, 960)?;
    let mut f = Files::new(&mut win, root.0.clone(), Vec::new())?;
    f.layout(&win);
    f.initial_read(&win, None, None);
    settle(&mut f, &win);
    let there = || {
        let mut names: Vec<_> = fs::read_dir(&root.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    let before = there();
    let rows = |f: &Files| {
        let mut menu = Menu::default();
        f.copies_command(&win, &mut menu);
        let rows = menu.labels_of("Save a copy").into_iter();
        rows.map(str::to_owned).collect::<Vec<_>>()
    };
    choose(&mut f, &win, &["a.JPG"]);
    assert_eq!(rows(&f), ["As PNG", "Half the size"]);
    choose(&mut f, &win, &["a.JPG", "b.png"]);
    assert_eq!(rows(&f), ["As JPEG", "As PNG", "Half the size"]);
    choose(&mut f, &win, &["a.JPG", "c.txt"]);
    assert!(rows(&f).is_empty());

    choose(&mut f, &win, &["a.JPG", "b.png", "d.png"]);
    f.copy_pictures(&win, 3);
    settle(&mut f, &win);
    let mut new = there();
    new.retain(|name| !before.contains(name));
    assert_eq!(new, ["a 8x12.jpg", "b 1x1.png"]);
    assert_eq!(win.value(OFFER), "2 copies created");
    // A photo is no JPEG copy of itself, and no file loses its place.
    choose(&mut f, &win, &["a.JPG", "b.png"]);
    f.copy_pictures(&win, 1);
    settle(&mut f, &win);
    choose(&mut f, &win, &["b.png"]);
    f.copy_pictures(&win, 1);
    settle(&mut f, &win);
    let after = there();
    assert_eq!(after.len(), before.len() + 4);
    assert!(root.0.join("b.jpg").exists() && root.0.join("b (2).jpg").exists());
    assert_eq!(fs::read(root.0.join("a.JPG"))?, photo);

    // The second key also leaves nothing of this test in the Recycle Bin.
    for (key, names) in [(operations::UNDO, before), (operations::REDO, after)] {
        for _ in 0..3 {
            f.change_files(&win, key);
            settle(&mut f, &win);
        }
        assert_eq!(there(), names);
    }
    Ok(())
}
