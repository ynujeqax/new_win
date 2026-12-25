use super::*;
use new_win::native::shell::bin::Swept;
use new_win::native::tasks::Surface;
use std::{fs, path::Path};

const PLAIN: Modifiers = Modifiers {
    ctrl: false,
    alt: false,
    shift: false,
};

/// A folder in the part of a phone. Its items are found by what Windows calls
/// them, as those of a phone.
struct Device(PathBuf);

impl Device {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("nw-phone-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for folder in ["DCIM/Camera/Old", "DCIM/Screenshots", "Empty"] {
            fs::create_dir_all(root.join("Phone/Internal storage").join(folder)).unwrap();
        }
        let device = Self(root);
        for n in 0..5 {
            let file = device.write(&format!("DCIM/Camera/{n}.jpg"), &images::jpeg(None));
            let time = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + n);
            file.set_modified(time).unwrap();
        }
        device.write("DCIM/note.txt", b"text");
        device
    }

    fn write(&self, name: &str, data: &[u8]) -> fs::File {
        let path = self.0.join("Phone/Internal storage").join(name);
        fs::write(&path, data).unwrap();
        fs::File::options().write(true).open(path).unwrap()
    }

    fn phone(&self) -> Phone {
        Phone {
            id: Id::of_path(&self.0.join("Phone")),
            key: "one".into(),
            name: "Phone".into(),
            usb: true,
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn window(device: &Device) -> Result<(Window, Files)> {
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1584, 960)?;
    let mut f = Files::new(&mut win, r"Q:\Folder".into(), vec![])?;
    f.sync(&win);
    f.layout(&win);
    assert!(win.placed(PHONE_NAV).is_none());
    f.phones_ready(&win, vec![device.phone()]);
    f.event(&win, Event::Button(PHONE_NAV))?;
    settle(&win, &mut f);
    Ok((win, f))
}

fn until(win: &Window, f: &mut Files, done: impl Fn(&Files) -> bool) {
    let start = Instant::now();
    while !done(f) {
        assert!(start.elapsed().as_secs() < 20);
        std::thread::sleep(Duration::from_millis(5));
        f.ready(win);
    }
}

fn settle(win: &Window, f: &mut Files) {
    until(win, f, |f| !f.phone.page.reading && !f.phone.page.busy);
}

fn press(win: &Window, f: &mut Files, id: u16) {
    f.event(win, Event::Button(id)).unwrap();
    settle(win, f);
}

fn files(f: &Files) -> Vec<String> {
    let table = &f.phone.page.table;
    (0..table.len()).map(|row| table.value(row, 0)).collect()
}

#[test]
fn has_its_parts_in_their_places() {
    let a = Area {
        w: 1584,
        h: 960,
        x: 216,
        width: 1358,
        rail: true,
    };
    let shape = plan(a, 4, 6);
    assert_eq!((shape.top, shape.columns), (309, 4));
    assert_eq!((shape.cards, shape.files), (true, 455));
    // Many folders, or few in a low window, stand before the files.
    assert!(!plan(a, 21, 0).cards && plan(a, 20, 0).cards && !plan(a, 16, 6).cards);
    let low = Area { h: 560, ..a };
    assert!(!plan(low, 4, 6).cards && plan(low, 4, 0).cards);
    assert_eq!(plan(Area { width: 640, ..a }, 4, 0).columns, 2);
}

#[test]
fn folders_of_a_phone_open_and_close() -> Result<()> {
    let device = Device::new("open");
    let (win, mut f) = window(&device)?;
    assert_eq!(win.value(PHONE_NAV), "Phone");
    // There is nothing to choose between, so the only storage is open.
    assert_eq!(
        (win.value(ADDRESS), win.value(PHONE_NAME)),
        (r"Phone\Internal storage".into(), "Phone".into())
    );
    assert_eq!(win.value(STATUS), "2 folders");
    assert_eq!(win.value(PHONE_ABOUT), "USB     /     Internal storage");
    assert_eq!(win.value(PHONE_CARD), "DCIM, 3 items");
    // The first page is the whole storage.
    assert!(win.placed(PHONE_COPY).is_none());
    press(&win, &mut f, PHONE_CARD);
    // Two cards fill the line, also when the width leaves a rest.
    let end = |id| win.placed(id).map(|[x, _, w, _]| x + w).unwrap();
    let usual = f.area(&win);
    for w in [700, 701] {
        win.resize_hidden(w, 800)?;
        f.layout(&win);
        assert_eq!(end(PHONE_CARD + 1), end(PHONE_COPY), "{w}");
    }
    win.resize_hidden(usual.w, usual.h)?;
    f.layout(&win);
    assert_eq!(win.value(ADDRESS), r"Phone\Internal storage\DCIM");
    assert_eq!(win.value(STATUS), "2 folders   ·   1 file");
    assert_eq!(files(&f), ["note.txt"]);
    assert_eq!(win.value(PHONE_CARD), "Camera, 6 items");
    assert_eq!(win.value(PHONE_CARD + 1), "Screenshots, 0 items");
    press(&win, &mut f, PHONE_CARD);
    // The last photo is the first one.
    assert_eq!(files(&f), ["4.jpg", "3.jpg", "2.jpg", "1.jpg", "0.jpg"]);
    until(&win, &mut f, |f| f.phone.page.pictures.borrow().len() == 5);
    assert!((0..5).all(|row| f.phone.page.table.thumbnail(row).is_some()));
    f.phone_open(&win, 0);
    assert_eq!(win.value(STATUS), "Copy the file to open it");

    win.text(PHONE_FIND, "3");
    f.event(&win, Event::Change(PHONE_FIND))?;
    assert_eq!(
        (files(&f), f.phone.page.cards().len()),
        (vec!["3.jpg".into()], 0)
    );
    win.text(PHONE_FIND, "nothing");
    f.event(&win, Event::Change(PHONE_FIND))?;
    assert_eq!(win.value(EMPTY_TITLE), "No matches");
    assert_eq!(f.phone_key(&win, VK_ESCAPE, PHONE_FIND, PLAIN), Some(true));
    assert_eq!(files(&f).len(), 5);

    // The folder that was left is the chosen one.
    assert_eq!(f.phone_key(&win, VK_BACK, PHONE, PLAIN), Some(true));
    settle(&win, &mut f);
    assert_eq!(
        (win.value(PHONE_TITLE), f.phone.page.card),
        ("DCIM".into(), 0)
    );
    f.event(&win, Event::Crumb("Phone".into()))?;
    settle(&win, &mut f);
    assert_eq!(
        (win.value(ADDRESS), f.phone.page.trail.len()),
        (r"Phone\Internal storage".into(), 1)
    );
    f.phone_action(&win, PHONE_UP);
    assert!(!f.phone_shown() && win.placed(PHONE_CARD).is_none());
    assert_eq!(win.value(ADDRESS), r"Q:\Folder");
    Ok(())
}

#[test]
fn two_storages_are_a_choice() -> Result<()> {
    let device = Device::new("two");
    fs::create_dir_all(device.0.join("Phone/SD card/Music")).unwrap();
    let (win, mut f) = window(&device)?;
    assert_eq!(win.value(ADDRESS), "Phone");
    assert_eq!(win.value(PHONE_CARD), "Internal storage, 2 items");
    // Nobody wants the whole device by accident.
    assert!(win.placed(PHONE_COPY).is_none());
    press(&win, &mut f, PHONE_CARD + 1);
    assert_eq!(win.value(PHONE_CARD), "Music, 0 items");
    press(&win, &mut f, PHONE_UP);
    assert_eq!(win.value(ADDRESS), "Phone");
    assert_eq!(win.value(PHONE_CARD + 1), "SD card, 1 item");
    Ok(())
}

#[test]
fn a_card_that_was_put_in_later_appears_after_a_refresh() -> Result<()> {
    let device = Device::new("later");
    let (win, mut f) = window(&device)?;
    press(&win, &mut f, PHONE_REFRESH);
    assert_eq!(win.value(ADDRESS), r"Phone\Internal storage");
    assert_eq!(win.value(STATUS), "2 folders");
    fs::create_dir_all(device.0.join("Phone/SD card/Music")).unwrap();
    f.event(&win, Event::Button(PHONE_REFRESH))?;
    // The old folders cannot be opened from a page that is not theirs now.
    assert!(f.phone.page.reading && f.phone.page.cards().is_empty());
    settle(&win, &mut f);
    assert_eq!(win.value(ADDRESS), "Phone");
    assert_eq!(f.phone.page.cards().len(), 2);
    assert!(win.placed(PHONE_COPY).is_none());
    Ok(())
}

#[test]
fn a_phone_that_goes_away_says_so_and_comes_back() -> Result<()> {
    let device = Device::new("away");
    let (win, mut f) = window(&device)?;
    f.phones_ready(&win, Vec::new());
    assert_eq!(win.value(EMPTY_TITLE), "The phone is disconnected");
    assert!(win.placed(PHONE_NAV).is_none() && win.placed(PHONE_COPY).is_none());
    f.phones_ready(&win, vec![device.phone()]);
    settle(&win, &mut f);
    assert_eq!(win.value(STATUS), "2 folders");
    // An empty folder is not the sign of a lock, an empty storage is.
    press(&win, &mut f, PHONE_CARD + 1);
    assert_eq!(win.value(EMPTY_TITLE), "This folder is empty");
    f.phone_action(&win, PHONE_UP);
    settle(&win, &mut f);
    fs::remove_dir_all(device.0.join("Phone/Internal storage")).unwrap();
    fs::create_dir(device.0.join("Phone/Internal storage")).unwrap();
    press(&win, &mut f, PHONE_REFRESH);
    assert_eq!(win.value(EMPTY_TITLE), "The phone shows no files");
    Ok(())
}

#[test]
fn chosen_files_go_through_the_queue() -> Result<()> {
    let device = Device::new("copy");
    let _swept = Swept::new(&device.0);
    let (win, mut f) = window(&device)?;
    for _ in 0..2 {
        press(&win, &mut f, PHONE_CARD);
    }
    assert_eq!(f.phone_chosen(&win).len(), 6);
    let selection = Selection {
        rows: vec![0, 2],
        focus: Some(0),
        mark: Some(0),
    };
    let table = f.phone.page.table.clone();
    controls::table(win.child(PHONE), PHONE, table, &selection, false);
    f.phone_selection(&win);
    assert_eq!(win.value(STATUS), "1 folder   ·   5 files   ·   2 selected");
    let nodes = f.phone_chosen(&win);
    // A local folder has the same name as the one on the phone.
    let to = device.0.join("Camera");
    fs::create_dir(&to).unwrap();
    fs::write(to.join("mine.txt"), "mine").unwrap();
    f.phone_fetch(&win, nodes, to.clone());
    until(&win, &mut f, |f| f.queue.active() == 0);
    let name = |path: &Path| path.file_name().unwrap().to_string_lossy().into_owned();
    let mut found: Vec<_> = fs::read_dir(&to)
        .unwrap()
        .map(|e| name(&e.unwrap().path()))
        .collect();
    found.sort();
    assert_eq!(found, ["2.jpg", "4.jpg", "mine.txt"]);
    assert_eq!(fs::read(to.join("4.jpg")).unwrap(), images::jpeg(None));
    assert!(f.phone_shown());
    Ok(())
}
