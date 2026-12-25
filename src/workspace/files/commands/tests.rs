use super::*;
use crate::workspace::window::Menu;
use std::{fs, time::Duration};

struct Sample(PathBuf);

impl Drop for Sample {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn window(name: &str) -> Result<(Sample, Window, Files)> {
    let root = std::env::temp_dir().join(format!("nw-commands-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("files"))?;
    let sample = Sample(root);
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1200, 700)?;
    let mut f = Files::new(&mut win, sample.0.join("files"), Vec::new())?;
    f.commands.store = Some(Store(sample.0.join("store")));
    f.commands.list = Arc::new(vec![
        Command::sample("editor", &Place::ALL),
        Command::sample("console", &[Place::Current, Place::Folder]),
    ]);
    Ok((sample, win, f))
}

fn shown(win: &Window, f: &Files, place: Place) -> Vec<String> {
    let mut menu = Menu::default();
    f.program_commands(win, &mut menu, place);
    menu.labels().into_iter().map(str::to_owned).collect()
}

fn settle(f: &mut Files, win: &Window, done: impl Fn(&Files) -> bool) {
    for _ in 0..500 {
        f.ready(win);
        if done(f) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the answer did not come");
}

#[test]
fn a_hidden_command_leaves_every_menu_and_the_next_window() -> Result<()> {
    let (_sample, win, mut f) = window("hide")?;
    let (editor, console) = ("Open with editor", "Open with console");
    assert_eq!(shown(&win, &f, Place::Current), [editor, console]);
    assert_eq!(shown(&win, &f, Place::File), [editor]);
    f.save_commands_shown(&win, vec![("editor".into(), true)]);
    settle(&mut f, &win, |f| f.commands.hidden.has("editor"));
    assert_eq!(shown(&win, &f, Place::Folder), [console]);
    assert!(shown(&win, &f, Place::File).is_empty());
    // The next start reads the same choice together with real programs.
    f.commands.hidden = Hidden::default();
    f.read_commands();
    settle(&mut f, &win, |f| !f.commands.reading);
    assert!(f.commands.hidden.has("editor"));
    assert!(f.commands.list.iter().any(Command::is_terminal));
    Ok(())
}

#[test]
fn the_preview_follows_the_switches() -> Result<()> {
    let (_sample, win, f) = window("preview")?;
    let labels = |on: &[bool]| -> Vec<String> {
        let rows = sample(&win, &f.commands.list, on);
        rows.into_iter().map(|row| row.label).collect()
    };
    let console = "Open with console".to_owned();
    assert!(labels(&[true, true, true]).contains(&console));
    assert!(!labels(&[true, true, false]).contains(&console));
    let own = elevated(&win).to_owned();
    assert_eq!(labels(&[true, true, true])[1], own);
    assert!(!labels(&[false, true, true]).contains(&own));
    Ok(())
}

#[test]
fn a_command_checks_its_item_first() -> Result<()> {
    let (sample, win, mut f) = window("target")?;
    let list = f.commands.list.clone();
    let folder = sample.0.join("files");
    let mut run = |place, path: &Path| {
        f.run_command(&win, &list, FIRST, place, path.to_owned());
        assert!(f.launching);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            assert!(std::time::Instant::now() < deadline);
            let answer = f.jobs.inbox.try_iter().find_map(|reply| match reply {
                Reply::Open(_, result) => Some(result.map_err(|e| e.kind())),
                _ => None,
            });
            if let Some(answer) = answer {
                f.launching = false;
                return answer;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    assert_eq!(run(Place::Current, &folder), Ok(()));
    assert_eq!(run(Place::File, &folder), Err(io::ErrorKind::InvalidData));
    let gone = folder.join("gone");
    assert_eq!(run(Place::Folder, &gone), Err(io::ErrorKind::NotFound));
    // A number outside of the list starts nothing.
    f.run_command(&win, &list, LAST, Place::Current, folder);
    assert!(!f.launching);
    Ok(())
}
