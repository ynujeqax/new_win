//! Whole scenarios of Start, from the first step
//! to the last one. The programs are made up and the windows open on a desktop
//! that is never shown.
use super::*;
use crate::{message::tests::unseen, test_input::Keys};
use new_win::start::{
    groups::{Group, Pin},
    menu::Layout,
    search::Reason,
    web::Engine,
};
use std::{
    cell::{Cell, RefCell},
    time::Duration,
};

thread_local! {
    static ANSWER: Cell<Option<&'static str>> = const { Cell::new(None) };
    static ROWS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The row that a scenario chooses in the menu that opens now.
pub(super) fn chosen(rows: &[Row]) -> Option<i32> {
    let all = rows.iter().flat_map(|r| std::iter::once(r).chain(&r.sub));
    let all: Vec<_> = all.filter(|r| r.enabled && !r.separator).collect();
    ROWS.set(all.iter().map(|r| r.label.clone()).collect());
    let label = ANSWER.take()?;
    let row = all.iter().find(|r| r.label == label);
    Some(
        row.unwrap_or_else(|| panic!("no {label} in {:?}", ROWS.take()))
            .id as i32,
    )
}

fn app(name: &str) -> App {
    App {
        id: format!("new_win.test.{name}"),
        name: name.into(),
    }
}

fn apps(names: &[&str]) -> Vec<App> {
    names.iter().map(|name| app(name)).collect()
}

fn numbered(count: usize) -> Vec<App> {
    (1..=count).map(|n| app(&format!("App {n:02}"))).collect()
}

/// A profile that outlives the windows of a scenario.
struct Profile {
    store: Store,
    apps: Vec<App>,
}

impl Profile {
    fn new(tag: &str, apps: Vec<App>, pins: Vec<Pin>) -> Self {
        let name = format!("new_win-scenario-{tag}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir(&folder).unwrap();
        let store = Store(folder);
        let settings = Settings {
            pins,
            ..Default::default()
        };
        store.save(&Snapshot::default(), &settings).unwrap();
        Self { store, apps }
    }

    fn with_pins(tag: &str, count: usize) -> Self {
        let pins = numbered(count).into_iter().map(Pin::App).collect();
        Self::new(tag, numbered(count.max(30)), pins)
    }

    fn open(&self) -> Result<Ui> {
        let mut ui = Ui::new()?;
        ui.window.animations = false;
        ui.icon_request = true;
        ui.snapshot = self.store.load().unwrap();
        ui.store = Some(self.store.clone());
        ui.menu.change_settings(ui.snapshot.settings.clone());
        ui.menu.resize(Layout::fit(2560, 1392));
        ui.menu.replace_catalog(Index::new(self.apps.clone()));
        ui.redraw()?;
        ui.window.show();
        ui.window.uncover();
        settle(&mut ui)?;
        assert_eq!(ui.window.focus_id(), EDIT);
        Ok(ui)
    }

    fn saved(&self) -> Vec<Pin> {
        self.store.load().unwrap().settings.pins
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.store.0);
    }
}

/// Everything that was asked for has happened.
fn settle(ui: &mut Ui) -> Result<()> {
    ui.drain()?;
    while ui.busy() {
        let reply = ui.rx.recv_timeout(Duration::from_secs(10)).unwrap();
        ui.receive(reply);
    }
    ui.redraw()
}

fn send(ui: &mut Ui, message: u32, w: usize, l: isize) -> Result<()> {
    ui.dispatch(&MSG {
        hwnd: ui.window.child(ui.window.focus_id()),
        message,
        wParam: WPARAM(w),
        lParam: LPARAM(l),
        ..Default::default()
    })?;
    ui.drain()
}

fn press(ui: &mut Ui, key: VIRTUAL_KEY) -> Result<()> {
    let _keys = Keys::plain()?;
    send(ui, WM_KEYDOWN, key.0.into(), 0)
}

fn press_with(ui: &mut Ui, held: VIRTUAL_KEY, key: VIRTUAL_KEY) -> Result<()> {
    let _keys = Keys::with(Some(held))?;
    send(ui, WM_KEYDOWN, key.0.into(), 0)
}

fn typed(ui: &mut Ui, text: &str) -> Result<()> {
    let _keys = Keys::plain()?;
    for unit in text.encode_utf16() {
        send(ui, WM_CHAR, unit.into(), 0)?;
    }
    Ok(())
}

/// The click of a button that is on the page.
fn click(ui: &mut Ui, id: u16) -> Result<()> {
    assert!(ui.window.order.contains(&id), "no control {id}");
    ui.act(id);
    settle(ui)
}

/// Chooses a row in the menu of a control.
fn choose(ui: &mut Ui, id: u16, label: &'static str) -> Result<()> {
    ANSWER.set(Some(label));
    ui.context(id)?;
    assert_eq!(ANSWER.take(), None, "no menu for {id}");
    settle(ui)
}

fn offered(ui: &mut Ui, id: u16) -> Result<Vec<String>> {
    ui.context(id)?;
    Ok(ROWS.take())
}

fn names(ui: &Ui) -> Vec<String> {
    (0..ui.menu.visible())
        .map(|n| match ui.menu.slot(n).unwrap() {
            Slot::App { app, .. } => app.name.clone(),
            Slot::Group(group) => group.name.clone(),
            Slot::Command(cmd, _) => cmd.name(Language::English).into(),
            Slot::Name(_) => "file".into(),
            Slot::Window(task, _) => task.label().into(),
            Slot::Site(site) => site.url().into(),
            Slot::Timer(Later::Timer(asked)) => format!("{} s", asked.length.seconds(0)),
            Slot::Timer(Later::Reminder(one)) => format!("! {}", one.text),
        })
        .collect()
}

/// The same tile, wherever it is on the page.
fn tile(ui: &Ui, name: &str) -> u16 {
    let place = names(ui).iter().position(|n| n == name);
    FIRST + place.unwrap_or_else(|| panic!("no {name}")) as u16
}

/// The height, the page and the tiles of the first screen.
fn face(ui: &Ui) -> (i32, usize, Vec<String>) {
    let mut at = RECT::default();
    unsafe { GetWindowRect(ui.window.handle, &mut at) }.unwrap();
    assert_eq!(
        at.bottom - at.top,
        pixels(ui.menu.height(), ui.window.dpi),
        "the window has another height"
    );
    (ui.menu.height(), ui.menu.page(), names(ui))
}

#[test]
fn the_first_letter_is_kept_and_erasing_brings_the_same_page_back() -> Result<()> {
    unseen(|| {
        for (pins, page) in [(0, 0), (5, 0), (12, 0), (18, 0), (27, 1)] {
            let profile = Profile::with_pins("i03", pins);
            let mut ui = profile.open()?;
            ui.page(page);
            ui.redraw()?;
            let before = face(&ui);
            assert_eq!(before.1, page as usize);
            for start in [EDIT, FIRST] {
                if !ui.window.order.contains(&start) {
                    continue;
                }
                ui.window.focus(start);
                ui.redraw()?;
                assert_eq!(face(&ui), before, "focus alone changes nothing");
                for (n, letter) in ["ц", "ф", "к", "з"].into_iter().enumerate() {
                    typed(&mut ui, letter)?;
                    let text: String = "цфкз".chars().take(n + 1).collect();
                    assert_eq!((ui.menu.query(), ui.window.focus_id()), (&*text, EDIT));
                    assert_eq!(ui.menu.view(), View::Results);
                }
                for left in (0..4).rev() {
                    typed(&mut ui, "\u{8}")?;
                    assert_eq!(ui.menu.query().chars().count(), left);
                }
                assert_eq!(face(&ui), before);
                assert_eq!(ui.window.focus_id(), start);
            }
            assert!(!ui.launching && !ui.closing);
        }
        Ok(())
    })
}

#[test]
fn nothing_is_marked_in_a_start_that_just_opened_and_a_letter_goes_to_the_search() -> Result<()> {
    unseen(|| {
        let profile = Profile::with_pins("calm", 5);
        let mut ui = profile.open()?;
        // The taskbar of an older version tells that a key opened it.
        let from = Some(WPARAM(1));
        unsafe { SendMessageW(ui.window.handle, tasks::OPEN_START, from, None) };
        settle(&mut ui)?;
        for key in [VK_LWIN, VK_SHIFT, VK_CONTROL, VK_MENU, VK_CAPITAL] {
            press(&mut ui, key)?;
            assert!(!paint::lit(true), "{key:?}");
        }
        typed(&mut ui, "к")?;
        assert_eq!((ui.menu.query(), ui.window.focus_id()), ("к", EDIT));
        typed(&mut ui, "\u{8}")?;
        press(&mut ui, VK_TAB)?;
        assert!(ui.window.focus_id() != EDIT && paint::keys(true));
        Ok(())
    })
}

#[test]
fn a_start_that_opens_forgets_where_the_pointer_was() -> Result<()> {
    unseen(|| {
        let profile = Profile::with_pins("lying", 5);
        let mut ui = profile.open()?;
        paint::hover(FIRST);
        ui.appear();
        ui.arrive(true);
        assert_eq!(paint::hover(0), 0);
        Ok(())
    })
}

#[test]
fn whatever_is_typed_first_goes_to_the_search_also_before_the_programs_are_there() -> Result<()> {
    unseen(|| {
        let profile = Profile::with_pins("first", 5);
        for first in ["k", "ї", "7", " ", "é"] {
            let mut ui = profile.open()?;
            typed(&mut ui, first)?;
            assert_eq!((&*ui.window.text(EDIT), ui.menu.query()), (first, first));
            assert_eq!(ui.window.focus_id(), EDIT);
        }
        // Without a text these two have nothing to do.
        let mut ui = profile.open()?;
        let home = face(&ui);
        for (key, letter) in [(VK_RETURN, "\r"), (VK_BACK, "\u{8}")] {
            press(&mut ui, key)?;
            typed(&mut ui, letter)?;
            assert_eq!((face(&ui), ui.window.focus_id()), (home.clone(), EDIT));
            assert!(!ui.launching && !ui.closing, "{key:?}");
        }
        drop(ui);
        let mut ui = Ui::new()?;
        (ui.icon_request, ui.loading) = (true, true);
        ui.redraw()?;
        ui.window.show();
        typed(&mut ui, "app 07")?;
        let found = Box::new(Index::new(profile.apps.clone()));
        let data = (profile.store.clone(), profile.store.load().unwrap());
        ui.receive(Reply::Loaded(Some(data), Some((found, 0)), None, None));
        ui.redraw()?;
        assert_eq!((ui.menu.query(), ui.window.focus_id()), ("app 07", EDIT));
        assert_eq!(names(&ui)[0], "App 07");
        Ok(())
    })
}

#[test]
fn the_keyboard_reaches_everything_and_leaves_from_everywhere() -> Result<()> {
    unseen(|| {
        let mut pins: Vec<_> = numbered(27).into_iter().map(Pin::App).collect();
        pins[0] = Pin::App(app("Files"));
        pins[4] = Pin::Group(Group {
            id: 1,
            name: "Work".into(),
            members: apps(&["Alpha", "Beta"]),
        });
        let mut known = numbered(30);
        known.extend(apps(&["Files", "Alpha", "Beta"]));
        let profile = Profile::new("i04", known, pins);
        let mut ui = profile.open()?;
        let walk = |ui: &mut Ui, back: bool| -> Result<Vec<u16>> {
            let mut seen = vec![ui.window.focus_id()];
            loop {
                if back {
                    press_with(ui, VK_SHIFT, VK_TAB)?;
                } else {
                    press(ui, VK_TAB)?;
                }
                let next = ui.window.focus_id();
                if next == seen[0] {
                    return Ok(seen);
                }
                assert!(!seen.contains(&next), "{next} comes twice");
                seen.push(next);
            }
        };
        let forward = walk(&mut ui, false)?;
        // The arrow to the page before the first one is there but off.
        let mut all = ui.window.order.clone();
        all.retain(|&id| id != PREV);
        all.sort();
        let mut reached = forward.clone();
        reached.sort();
        assert_eq!(reached, all);
        for id in [ALL, APPEARANCE, POWER, NEXT] {
            assert!(all.contains(&id), "{id}");
        }
        let mut back = walk(&mut ui, true)?;
        back[1..].reverse();
        assert_eq!(back, forward);

        // The arrows walk over the grid, and Enter takes the tile in focus.
        press(&mut ui, VK_DOWN)?;
        assert_eq!(ui.window.focus_id(), tile(&ui, "Files"));
        for (key, name) in [
            (VK_RIGHT, "App 02"),
            (VK_DOWN, "App 08"),
            (VK_LEFT, "App 07"),
            (VK_UP, "Files"),
        ] {
            press(&mut ui, key)?;
            assert_eq!(ui.window.focus_id(), tile(&ui, name));
        }
        assert!(ui.activation(ui.window.focus_id()) == Some(PressedTarget::App(app("Files"))));
        press(&mut ui, VK_RETURN)?;
        assert_eq!(ui.notice, Notice::Launching);
        settle(&mut ui)?;
        // Windows does not know this program.
        assert_eq!(ui.notice, Notice::LaunchFailed);
        for id in forward {
            ui.window.focus(id);
            assert_eq!(ui.window.focus_id(), id);
            press(&mut ui, VK_ESCAPE)?;
            assert!(std::mem::take(&mut ui.closing), "no way out of {id}");
        }
        Ok(())
    })
}

#[test]
fn escape_leaves_one_level_and_a_late_release_starts_nothing() -> Result<()> {
    unseen(|| {
        let group = Pin::Group(Group {
            id: 1,
            name: "Work".into(),
            members: apps(&["Alpha", "Beta"]),
        });
        let pins = vec![Pin::App(app("Files")), group, Pin::App(app("Warp"))];
        let known = apps(&["Files", "Warp", "Alpha", "Beta"]);
        let profile = Profile::new("i05", known, pins);
        let mut ui = profile.open()?;
        ui.window.focus(FIRST + 1);
        press(&mut ui, VK_RETURN)?;
        assert_eq!(ui.window.focus_id(), ITEM);
        // The menu of a member closes first. Its own levels are in `popup`.
        press(&mut ui, VK_APPS)?;
        assert!(ROWS.take().contains(&"Take out of group".into()));
        assert!(ui.group.is_some() && ui.window.focus_id() == ITEM);
        press(&mut ui, VK_ESCAPE)?;
        assert!(ui.group.is_none() && !ui.closing);
        assert_eq!(ui.window.focus_id(), FIRST + 1);
        {
            // The same key, still held down.
            let _keys = Keys::plain()?;
            send(&mut ui, WM_KEYDOWN, VK_ESCAPE.0.into(), 1 << 30)?;
        }
        assert!(!ui.closing);

        // Pressed on one tile and released on another one.
        ui.pressed = ui.activation(FIRST).map(|target| (FIRST, target));
        let other = ui.window.child(FIRST + 2);
        unsafe {
            let id = WPARAM(usize::from(FIRST + 2));
            SendMessageW(
                ui.window.handle,
                WM_COMMAND,
                Some(id),
                Some(LPARAM(other.0 as isize)),
            );
        }
        ui.drain()?;
        assert!(!ui.launching && ui.notice == Notice::Idle);
        press(&mut ui, VK_ESCAPE)?;
        assert!(ui.closing);
        Ok(())
    })
}

#[test]
fn an_empty_start_gets_exactly_the_program_that_was_pinned() -> Result<()> {
    unseen(|| {
        let profile = Profile::with_pins("p01", 0);
        let mut ui = profile.open()?;
        assert_eq!(ui.menu.count(), 0);
        click(&mut ui, ALL)?;
        assert_eq!(ui.menu.view(), View::Catalog);
        let id = tile(&ui, "App 03");
        choose(&mut ui, id, "Pin to Start")?;
        let rows = offered(&mut ui, id)?;
        assert!(rows.contains(&"Unpin from Start".into()));
        assert!(!rows.contains(&"Pin to Start".into()));
        click(&mut ui, ALL)?;
        assert_eq!(
            (ui.menu.view(), names(&ui)),
            (View::Home, vec!["App 03".into()])
        );
        // An opened program does not get a pin by itself.
        ui.window.set_query("App 05")?;
        settle(&mut ui)?;
        press(&mut ui, VK_RETURN)?;
        assert!(ui.launching);
        settle(&mut ui)?;
        ui.window.clear();
        settle(&mut ui)?;
        assert_eq!(names(&ui), ["App 03"]);
        assert_eq!(profile.saved(), [Pin::App(app("App 03"))]);
        Ok(())
    })
}

#[test]
fn the_last_pin_goes_comes_back_and_nothing_replaces_it() -> Result<()> {
    unseen(|| {
        let profile = Profile::with_pins("p02", 1);
        let mut ui = profile.open()?;
        let before = face(&ui);
        choose(&mut ui, FIRST, "Unpin from Start")?;
        assert_eq!(names(&ui), [""; 0]);
        // Said beside the button that takes it back, and nowhere else.
        assert!(ui.window.order.contains(&UNDO));
        assert_eq!(ui.notice, Notice::Unpinned);
        assert_eq!(paint::status_line(), "");
        ui.end_toast()?;
        assert!(!ui.window.order.contains(&UNDO));
        assert_eq!(paint::status_line(), "");
        ui.undo_pins();
        settle(&mut ui)?;
        choose(&mut ui, FIRST, "Unpin from Start")?;
        click(&mut ui, UNDO)?;
        assert_eq!(face(&ui), before);
        assert_eq!(profile.saved().len(), 1);
        choose(&mut ui, FIRST, "Unpin from Start")?;
        assert_eq!(names(&ui), [""; 0]);
        assert_eq!(ui.window.focus_id(), EDIT);
        // The program itself stays.
        assert!(ui.menu.catalog().available(&app("App 01")));
        drop(ui);
        let ui = profile.open()?;
        assert_eq!(names(&ui), [""; 0]);
        assert_eq!(ui.menu.height(), 248);
        assert_eq!(profile.saved(), []);
        Ok(())
    })
}

#[test]
fn a_page_lives_until_start_closes_and_goes_with_its_last_pin() -> Result<()> {
    unseen(|| {
        let profile = Profile::with_pins("p03", 18);
        let mut ui = profile.open()?;
        assert!(!ui.window.order.contains(&NEXT));
        click(&mut ui, ALL)?;
        let id = tile(&ui, "App 19");
        choose(&mut ui, id, "Pin to Start")?;
        click(&mut ui, ALL)?;
        click(&mut ui, NEXT)?;
        let second = (424, 1, vec!["App 19".to_owned()]);
        assert_eq!(face(&ui), second);
        typed(&mut ui, "app 02")?;
        assert_eq!(names(&ui)[0], "App 02");
        click(&mut ui, CLEAR)?;
        assert_eq!(face(&ui), second);
        drop(ui);
        let mut ui = profile.open()?;
        assert_eq!((ui.menu.page(), ui.menu.pages()), (0, 2));
        click(&mut ui, NEXT)?;
        choose(&mut ui, FIRST, "Unpin from Start")?;
        assert_eq!((ui.menu.page(), ui.menu.pages()), (0, 1));
        assert_eq!(names(&ui).len(), 18);
        for gone in [PREV, NEXT, PAGE] {
            assert!(!ui.window.order.contains(&gone));
        }
        assert!(ui.window.order.contains(&ui.window.focus_id()));
        Ok(())
    })
}

#[test]
fn a_search_returns_to_the_same_place_of_the_list() -> Result<()> {
    unseen(|| {
        let mut profile = Profile::with_pins("p04", 5);
        profile.apps = numbered(60);
        let mut ui = profile.open()?;
        let home = face(&ui);
        click(&mut ui, ALL)?;
        assert_eq!(names(&ui)[0], "App 01");
        click(&mut ui, SORT)?;
        // The new order begins where the same program is now.
        assert_eq!(ui.menu.page(), 2);
        ui.window.focus(EDIT);
        press(&mut ui, VK_PRIOR)?;
        let place = face(&ui);
        assert!(place.1 == 1 && place.2[0] > place.2[1], "{place:?}");
        typed(&mut ui, "app 07")?;
        assert_eq!(names(&ui)[0], "App 07");
        click(&mut ui, CLEAR)?;
        assert_eq!((ui.menu.view(), face(&ui)), (View::Catalog, place));
        click(&mut ui, ALL)?;
        assert_eq!((ui.menu.view(), face(&ui)), (View::Home, home));
        assert_eq!(profile.saved().len(), 5);
        Ok(())
    })
}

#[test]
fn a_group_grows_moves_shrinks_and_returns() -> Result<()> {
    unseen(|| {
        let profile = Profile::with_pins("p06", 11);
        let mut ui = profile.open()?;
        let members = |profile: &Profile, name: &str| -> Vec<String> {
            let pins = profile.saved();
            let group = pins.iter().filter_map(Pin::group).find(|g| g.name == name);
            group.map_or(Vec::new(), |g| {
                g.members.iter().map(|a| a.name.clone()).collect()
            })
        };
        let add = |ui: &mut Ui, name: &str| -> Result<()> {
            ui.window.focus(INPUT);
            press_with(ui, VK_CONTROL, VK_A)?;
            typed(ui, name)?;
            click(ui, ITEM)
        };
        choose(&mut ui, FIRST, "New group…")?;
        assert_eq!(ui.window.focus_id(), INPUT);
        typed(&mut ui, "Tools")?;
        press(&mut ui, VK_RETURN)?;
        settle(&mut ui)?;
        assert_eq!(members(&profile, "Tools"), ["App 01"]);
        // The group is open again. One more program, then six at once.
        click(&mut ui, ADD)?;
        add(&mut ui, "App 02")?;
        click(&mut ui, APPLY)?;
        assert_eq!(members(&profile, "Tools"), ["App 01", "App 02"]);
        click(&mut ui, APPLY)?;
        press_with(&mut ui, VK_CONTROL, VK_A)?;
        typed(&mut ui, "Work")?;
        press(&mut ui, VK_RETURN)?;
        settle(&mut ui)?;
        assert_eq!(members(&profile, "Tools"), [""; 0]);
        click(&mut ui, ADD)?;
        for n in 3..=8 {
            add(&mut ui, &format!("App {n:02}"))?;
        }
        click(&mut ui, APPLY)?;
        let eight: Vec<_> = numbered(8).into_iter().map(|a| a.name).collect();
        assert_eq!(members(&profile, "Work"), eight);
        // Its pages do not turn the pages of Start.
        click(&mut ui, FORWARD)?;
        assert_eq!(ui.menu.page(), 0);
        click(&mut ui, DISMISS)?;

        // Another group takes a member of the first one.
        let id = tile(&ui, "App 09");
        choose(&mut ui, id, "New group…")?;
        typed(&mut ui, "Play")?;
        press(&mut ui, VK_RETURN)?;
        settle(&mut ui)?;
        click(&mut ui, ADD)?;
        add(&mut ui, "App 02")?;
        click(&mut ui, APPLY)?;
        assert_eq!(members(&profile, "Play"), ["App 09", "App 02"]);
        assert_eq!(members(&profile, "Work").len(), 7);

        // One member keeps the group, and none does not.
        choose(&mut ui, ITEM, "Take out of group")?;
        assert_eq!(members(&profile, "Play"), ["App 02"]);
        choose(&mut ui, ITEM, "Unpin from Start")?;
        assert!(!names(&ui).contains(&"Play".into()));
        assert!(names(&ui).contains(&"App 09".into()));
        click(&mut ui, UNDO)?;
        assert_eq!(members(&profile, "Play"), ["App 02"]);
        let id = tile(&ui, "Work");
        choose(&mut ui, id, "Ungroup")?;
        assert_eq!(members(&profile, "Work"), [""; 0]);
        click(&mut ui, UNDO)?;
        assert_eq!(members(&profile, "Work").len(), 7);
        Ok(())
    })
}

fn centre(ui: &Ui, id: u16) -> POINT {
    let mut r = RECT::default();
    unsafe { GetWindowRect(ui.window.child(id), &mut r) }.unwrap();
    POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

/// A message of the mouse over the window that gets it now.
fn mouse(ui: &mut Ui, message: u32, id: u16, pt: POINT) -> Result<()> {
    let _keys = Keys::plain()?;
    let captured = unsafe { GetCapture() };
    let hwnd = if captured.is_invalid() {
        ui.window.child(id)
    } else {
        captured
    };
    ui.dispatch(&MSG {
        hwnd,
        message,
        wParam: WPARAM(usize::from(message != WM_LBUTTONUP)),
        pt,
        ..Default::default()
    })?;
    ui.drain()
}

#[test]
fn a_pin_moves_only_when_it_is_dropped_on_the_page() -> Result<()> {
    unseen(|| {
        let start = apps(&["Files", "Firefox", "Warp", "VS Code"]);
        let after = ["Files", "Warp", "Firefox", "VS Code"];
        let pins: Vec<_> = start.iter().cloned().map(Pin::App).collect();
        for by_mouse in [true, false] {
            let profile = Profile::new("p07", start.clone(), pins.clone());
            let mut ui = profile.open()?;
            let begin = |ui: &mut Ui| -> Result<POINT> {
                let from = centre(ui, FIRST + 1);
                if by_mouse {
                    mouse(ui, WM_LBUTTONDOWN, FIRST + 1, from)?;
                    let near = POINT {
                        x: from.x + 40,
                        ..from
                    };
                    mouse(ui, WM_MOUSEMOVE, FIRST + 1, near)?;
                } else {
                    choose(ui, FIRST + 1, "Move…")?;
                    press(ui, VK_RIGHT)?;
                }
                assert!(ui.drag.active() && !ui.saving);
                Ok(from)
            };
            // Escape, and a release outside the window.
            begin(&mut ui)?;
            press(&mut ui, VK_ESCAPE)?;
            assert!(!ui.drag.active() && !ui.closing);
            if by_mouse {
                let from = begin(&mut ui)?;
                let away = POINT {
                    y: from.y - 600,
                    ..from
                };
                mouse(&mut ui, WM_MOUSEMOVE, FIRST + 1, away)?;
                mouse(&mut ui, WM_LBUTTONUP, FIRST + 1, away)?;
                assert!(!ui.drag.active());
            }
            settle(&mut ui)?;
            assert_eq!(profile.saved(), pins);

            begin(&mut ui)?;
            if by_mouse {
                let to = centre(&ui, FIRST + 2);
                let to = POINT { x: to.x + 20, ..to };
                mouse(&mut ui, WM_MOUSEMOVE, FIRST + 1, to)?;
                mouse(&mut ui, WM_LBUTTONUP, FIRST + 1, to)?;
            } else {
                press(&mut ui, VK_RETURN)?;
            }
            assert!(!ui.launching);
            settle(&mut ui)?;
            assert_eq!(names(&ui), after);
            drop(ui);
            assert_eq!(names(&profile.open()?), after);
        }
        Ok(())
    })
}

#[test]
fn a_write_that_failed_can_be_repeated_and_leaves_no_doubles() -> Result<()> {
    unseen(|| {
        let profile = Profile::with_pins("p08", 3);
        let folder = profile.store.0.clone();
        let away = folder.with_extension("away");
        let mut ui = profile.open()?;
        std::fs::rename(&folder, &away).unwrap();
        // A file in the place of the folder, so that nothing can be written.
        std::fs::write(&folder, []).unwrap();
        choose(&mut ui, FIRST, "Unpin from Start")?;
        assert_eq!(ui.notice, Notice::SaveFailed);
        assert_eq!(names(&ui).len(), 3);
        std::fs::remove_file(&folder).unwrap();
        std::fs::rename(&away, &folder).unwrap();
        assert_eq!(profile.saved().len(), 3);
        choose(&mut ui, ALL, "Retry saving")?;
        assert_eq!(names(&ui), ["App 02", "App 03"]);
        assert_eq!(profile.saved().len(), 2);
        assert!(!offered(&mut ui, ALL)?.contains(&"Retry saving".into()));

        // Another window has saved its own order since then.
        let other = profile.store.load().unwrap();
        let next = other.settings.toggled(&app("App 09"));
        profile.store.save(&other, &next).unwrap();
        choose(&mut ui, FIRST, "Unpin from Start")?;
        assert_eq!(ui.notice, Notice::Conflict);
        assert_eq!(profile.saved(), next.pins);
        Ok(())
    })
}

#[test]
fn the_other_layout_finds_the_program_and_its_pin() -> Result<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
    unseen(|| {
        let layout = || unsafe { GetKeyboardLayout(0) }.0 as usize;
        for pinned in [true, false] {
            let known = apps(&["Files", "Warp", "Steam"]);
            let mut pins = vec![Pin::App(app("Files"))];
            pins.extend(pinned.then(|| Pin::App(app("Warp"))));
            let profile = Profile::new("q01", known, pins);
            for (n, text) in ["warp", "цфкз"].into_iter().enumerate() {
                let mut ui = profile.open()?;
                let before = layout();
                typed(&mut ui, text)?;
                assert_eq!(names(&ui)[0], "Warp");
                assert_eq!((ui.window.text(EDIT), layout()), (text.into(), before));
                let there = pinned == (n == 0);
                let rows = offered(&mut ui, FIRST)?;
                assert_eq!(rows.contains(&"Unpin from Start".into()), there);
                assert_eq!(rows.contains(&"Pin to Start".into()), !there);
                // The commands beside the list wait for the file of the program.
                ui.sources.insert(app("Warp").id, None);
                ui.redraw()?;
                click(&mut ui, SECONDARY)?;
                assert_eq!(ui.window.text(EDIT), text);
                click(&mut ui, CLEAR)?;
                assert_eq!(names(&ui).contains(&"Warp".into()), !there);
                assert_eq!(profile.saved().contains(&Pin::App(app("Warp"))), !there);
            }
        }
        Ok(())
    })
}

#[test]
fn a_correction_is_offered_and_never_starts_by_itself() -> Result<()> {
    unseen(|| {
        let mut profile = Profile::with_pins("q02", 0);
        profile.apps = apps(&["Blender", "Warp"]);
        for (text, found, reason) in [
            ("диспетчер", "Task Manager", Reason::Literal),
            ("dyspetcher", "Task Manager", Reason::Transliteration),
            ("блендер", "Blender", Reason::Transliteration),
            ("blenfer", "Blender", Reason::Typo),
        ] {
            let mut ui = profile.open()?;
            typed(&mut ui, text)?;
            assert_eq!(names(&ui)[0], found, "{text}");
            let (Slot::App { reason: r, .. } | Slot::Command(_, r)) = ui.menu.slot(0).unwrap()
            else {
                unreachable!()
            };
            assert_eq!(r, reason, "{text}");
            assert_eq!(ui.window.text(EDIT), text);
            assert!(!ui.launching);
            if reason == Reason::Typo {
                press(&mut ui, VK_RETURN)?;
                assert!(!ui.launching && ui.notice == Notice::Choose, "{text}");
                assert_eq!(ui.window.text(EDIT), text);
            }
        }
        // A page of settings is guessed and waits too. The commands of the
        // power have no corrections at all.
        for (text, found) in [
            ("dispkay", "Display"),
            ("блютус", "Bluetooth"),
            ("restrat", ""),
            ("shut dwon", ""),
        ] {
            let mut ui = profile.open()?;
            typed(&mut ui, text)?;
            assert_eq!(names(&ui).first().map_or("", |n| n), found, "{text}");
            assert_eq!(ui.menu.default_command(), None, "{text}");
            press(&mut ui, VK_RETURN)?;
            assert!(!ui.launching && !ui.power.open(), "{text}");
        }
        profile.apps.push(app("Blenfer"));
        let mut ui = profile.open()?;
        typed(&mut ui, "blenfer")?;
        assert_eq!(names(&ui)[..2], ["Blenfer", "Blender"]);
        Ok(())
    })
}

#[test]
fn new_and_late_answers_never_change_what_was_chosen() -> Result<()> {
    unseen(|| {
        let mut profile = Profile::with_pins("q03", 5);
        profile.apps = apps(&["Terminal", "Terminal Preview", "Terminus"]);
        let mut ui = profile.open()?;
        let home = face(&ui);
        typed(&mut ui, "term")?;
        press(&mut ui, VK_DOWN)?;
        press(&mut ui, VK_DOWN)?;
        let chosen = ui.menu.selected().and_then(Slot::app).cloned().unwrap();
        assert_eq!(chosen.name, "Terminal Preview");
        let found = |names: &[&str]| Reply::Programs(Some((Box::new(Index::new(apps(names))), 0)));
        ui.receive(found(&["Term", "Terminal", "Terminal Preview"]));
        ui.redraw()?;
        assert_eq!(ui.menu.selected().and_then(Slot::app), Some(&chosen));
        assert_eq!(ui.target(ui.window.focus_id()), Some(chosen));
        // The program is gone. Nothing else takes its place.
        ui.receive(found(&["Term", "Terminal"]));
        ui.redraw()?;
        assert!(ui.menu.lost_selection());
        press(&mut ui, VK_RETURN)?;
        assert!(!ui.launching);
        // Late answers after the text was cleared, and after the end.
        ui.window.clear();
        settle(&mut ui)?;
        ui.receive(found(&["Terminal", "Terminus"]));
        ui.receive(Reply::Names(None));
        ui.redraw()?;
        assert_eq!((ui.menu.query(), ui.menu.view()), ("", View::Home));
        assert_eq!(face(&ui), home);
        ui.closing = true;
        ui.receive(found(&["Terminal"]));
        ui.redraw()?;
        assert!(ui.closing && !ui.launching);
        Ok(())
    })
}

#[test]
fn only_a_separate_confirmation_sends_one_request() -> Result<()> {
    unseen(|| {
        for pins in [5, 18] {
            let profile = Profile::with_pins("v01", pins);
            for (steps, query, name) in [
                (3, "sign out", "Sign out"),
                (4, "shut down", "Shut down"),
                (5, "reboot", "Restart"),
            ] {
                for from_search in [false, true] {
                    let mut ui = profile.open()?;
                    let ask = |ui: &mut Ui| -> Result<()> {
                        if from_search {
                            assert_eq!(names(ui)[0], name);
                            press(ui, VK_RETURN)?;
                        } else {
                            ui.window.focus(ITEM + steps - 1);
                            press(ui, VK_RETURN)?;
                        }
                        assert!(ui.power.open() && !ui.power.pending());
                        assert_eq!(ui.window.focus_id(), DISMISS);
                        Ok(())
                    };
                    if from_search {
                        typed(&mut ui, query)?;
                    } else {
                        click(&mut ui, POWER)?;
                        assert_eq!(ui.window.focus_id(), PANEL);
                        for _ in 0..steps {
                            press(&mut ui, VK_DOWN)?;
                        }
                        assert_eq!(ui.window.focus_id(), ITEM + steps - 1);
                    }
                    ask(&mut ui)?;
                    // The key that asked is still held down.
                    let _keys = Keys::plain()?;
                    send(&mut ui, WM_KEYDOWN, VK_RETURN.0.into(), 1 << 30)?;
                    assert!(ui.power.open() && !ui.power.pending());
                    press(&mut ui, VK_ESCAPE)?;
                    assert!(!ui.power.pending() && !ui.closing);
                    if from_search {
                        assert!(!ui.power.open());
                        assert_eq!((ui.menu.query(), ui.window.focus_id()), (query, EDIT));
                    } else {
                        assert!(ui.power.open());
                        assert_eq!(ui.window.focus_id(), ITEM + steps - 1);
                    }
                    // Enter on the first button in focus only cancels.
                    ask(&mut ui)?;
                    press(&mut ui, VK_RETURN)?;
                    assert!(!ui.power.pending());
                    // The second click of a double click is no answer.
                    ask(&mut ui)?;
                    let at = centre(&ui, APPLY);
                    mouse(&mut ui, WM_LBUTTONDOWN, APPLY, at)?;
                    mouse(&mut ui, WM_LBUTTONUP, APPLY, at)?;
                    assert!(ui.power.open() && !ui.power.pending());
                    press(&mut ui, VK_TAB)?;
                    if ui.window.focus_id() != APPLY {
                        press(&mut ui, VK_TAB)?;
                    }
                    press(&mut ui, VK_RETURN)?;
                    assert!(ui.power.pending());
                    press(&mut ui, VK_RETURN)?;
                    // The stand-in of Windows refuses, and nothing is repeated.
                    settle(&mut ui)?;
                    assert!(!ui.power.pending() && !ui.closing);
                    assert!(ui.rx.try_recv().is_err());
                }
            }
        }
        Ok(())
    })
}

#[test]
fn lock_and_sleep_from_the_search_go_out_once_and_only_by_their_whole_name() -> Result<()> {
    unseen(|| {
        let profile = Profile::with_pins("lock", 5);
        for (part, whole, name) in [("loc", "lock", "Lock"), ("slee", "sleep", "Sleep")] {
            let mut ui = profile.open()?;
            typed(&mut ui, part)?;
            assert!(!names(&ui).iter().any(|n| n == name), "{part}");
            ui.window.clear();
            typed(&mut ui, whole)?;
            assert_eq!(names(&ui)[0], name);
            press(&mut ui, VK_RETURN)?;
            assert!(ui.power.pending(), "{whole}");
            press(&mut ui, VK_RETURN)?;
            // The stand-in of Windows refuses, and nothing is repeated.
            settle(&mut ui)?;
            assert!(ui.power.open() && !ui.power.pending() && !ui.closing);
            assert!(ui.rx.try_recv().is_err());
        }
        Ok(())
    })
}

#[test]
fn the_web_asks_for_an_engine_once_and_then_names_it() -> Result<()> {
    unseen(|| {
        let profile = Profile::with_pins("web", 5);
        let saved = || profile.store.load().unwrap().settings.web;
        let button = |ui: &Ui| paint::hint_text(WEB).unwrap_or_else(|| ui.window.text(WEB));
        let mut ui = profile.open()?;
        typed(&mut ui, "alpha beta")?;
        assert_eq!(button(&ui), "Search the web");
        // Closing the menu sends and remembers nothing.
        ROWS.take();
        click(&mut ui, WEB)?;
        assert_eq!(ROWS.take(), ["Google", "Bing", "DuckDuckGo"]);
        assert!(!ui.closing && saved().is_none());
        ANSWER.set(Some("Bing"));
        click(&mut ui, WEB)?;
        assert!(ui.closing);
        assert_eq!(saved(), Some(Engine::Bing));
        drop(ui);

        let mut ui = profile.open()?;
        typed(&mut ui, "alpha beta")?;
        assert_eq!(button(&ui), "Search Bing");
        ROWS.take();
        click(&mut ui, WEB)?;
        assert!(ui.closing && ROWS.take().is_empty());
        drop(ui);

        // Another engine comes from the menu of the button.
        let mut ui = profile.open()?;
        typed(&mut ui, "alpha beta")?;
        choose(&mut ui, WEB, "DuckDuckGo")?;
        assert!(ui.closing);
        assert_eq!(saved(), Some(Engine::DuckDuckGo));
        assert_eq!(profile.saved().len(), 5);
        Ok(())
    })
}

#[test]
fn a_typed_address_opens_and_never_takes_the_place_of_a_program() -> Result<()> {
    unseen(|| {
        let profile = Profile::new("site", apps(&["Draw.io", "Alpha"]), Vec::new());
        let mut ui = profile.open()?;
        typed(&mut ui, "github.co")?;
        assert_eq!(names(&ui), ["https://github.co"]);
        typed(&mut ui, "m")?;
        assert_eq!(names(&ui), ["https://github.com"]);
        assert!(ui.window.text(PRIMARY).starts_with("Open in browser · "));
        press(&mut ui, VK_RETURN)?;
        assert!(ui.launching);
        settle(&mut ui)?;
        assert!(ui.closing);
        drop(ui);

        let mut ui = profile.open()?;
        typed(&mut ui, "draw.io")?;
        assert_eq!(names(&ui), ["Draw.io", "https://draw.io"]);
        assert_eq!(ui.menu.default_target().unwrap().name, "Draw.io");
        // The second row opens the site.
        press(&mut ui, VK_DOWN)?;
        press(&mut ui, VK_DOWN)?;
        assert!(matches!(ui.menu.selected(), Some(Slot::Site(_))));
        press(&mut ui, VK_RETURN)?;
        settle(&mut ui)?;
        assert!(ui.closing);
        Ok(())
    })
}

#[test]
fn a_side_button_of_the_mouse_leaves_one_level_but_never_start_itself() -> Result<()> {
    unseen(|| {
        let group = Pin::Group(Group {
            id: 1,
            name: "Work".into(),
            members: apps(&["Alpha", "Beta"]),
        });
        let known = apps(&["Files", "Alpha", "Beta"]);
        let profile = Profile::new("side", known, vec![Pin::App(app("Files")), group]);
        let mut ui = profile.open()?;
        let side = |ui: &mut Ui, button: u16| {
            let _keys = Keys::plain()?;
            send(ui, WM_XBUTTONUP, usize::from(button) << 16, 0)
        };
        ui.window.focus(FIRST + 1);
        press(&mut ui, VK_RETURN)?;
        side(&mut ui, XBUTTON2)?;
        assert!(ui.group.is_some());
        side(&mut ui, XBUTTON1)?;
        assert!(ui.group.is_none());
        click(&mut ui, ALL)?;
        assert!(ui.menu.view() == View::Catalog);
        side(&mut ui, XBUTTON1)?;
        assert!(ui.menu.view() == View::Home);
        typed(&mut ui, "alpha")?;
        side(&mut ui, XBUTTON1)?;
        assert_eq!(names(&ui), ["Alpha"]);
        press(&mut ui, VK_ESCAPE)?;
        side(&mut ui, XBUTTON1)?;
        assert!(!ui.closing && ui.menu.view() == View::Home);
        Ok(())
    })
}

#[test]
fn a_timer_starts_from_its_words_and_yields_to_a_program() -> Result<()> {
    unseen(|| {
        let profile = Profile::new("timer", apps(&["Timer", "Alpha"]), Vec::new());
        let mut ui = profile.open()?;
        typed(&mut ui, "timer")?;
        // The settings of Windows know this word too.
        assert_eq!(names(&ui)[..2], ["Timer", "300 s"]);
        assert_eq!(ui.menu.default_target().unwrap().name, "Timer");
        typed(&mut ui, " 1:30")?;
        assert_eq!(names(&ui), ["90 s"]);
        assert!(ui.window.text(PRIMARY).starts_with("Start timer · "));
        press(&mut ui, VK_RETURN)?;
        settle(&mut ui)?;
        assert!(ui.closing);
        Ok(())
    })
}

#[test]
fn a_reminder_is_kept_from_its_words() -> Result<()> {
    unseen(|| {
        let profile = Profile::new("remind", apps(&["Alpha"]), Vec::new());
        let mut ui = profile.open()?;
        typed(&mut ui, "remind me tomorrow at 10 to call Ann")?;
        assert_eq!(names(&ui), ["! Call Ann"]);
        assert!(ui.window.text(PRIMARY).starts_with("Remind me · "));
        let folder = ui.store.as_ref().unwrap().0.clone();
        press(&mut ui, VK_RETURN)?;
        settle(&mut ui)?;
        assert!(ui.closing);
        let kept = reminders::Store::new(folder).load().unwrap();
        let one = kept.iter().next().unwrap();
        assert_eq!(
            (one.at.clock().as_str(), one.text.as_str()),
            (new_win::native::clock::at(600).as_str(), "Call Ann")
        );
        Ok(())
    })
}

#[test]
fn an_open_window_is_found_by_its_title_after_the_programs() -> Result<()> {
    unseen(|| {
        let profile = Profile::new("windows", apps(&["Telegram", "Alpha"]), Vec::new());
        let mut ui = profile.open()?;
        let target = tasks::Target::capture(ui.window.handle).unwrap();
        let task = |title: &str| tasks::Task {
            target,
            app: tasks::AppKey::Window(target),
            title: title.into(),
            active: false,
        };
        ui.receive(Reply::Windows(vec![
            task("Budget 2027 - Sheets"),
            task("Telegram"),
        ]));
        typed(&mut ui, "tele")?;
        assert_eq!(names(&ui), ["Telegram", "Telegram"]);
        // Enter still starts the program.
        assert_eq!(ui.menu.default_target().unwrap().name, "Telegram");
        ui.window.clear();
        typed(&mut ui, "2027")?;
        assert_eq!(names(&ui), ["Budget 2027 - Sheets"]);
        assert!(ui.window.text(PRIMARY).starts_with("Go to window · "));
        // A guess leads to no window.
        ui.window.clear();
        typed(&mut ui, "bugdet")?;
        assert!(names(&ui).is_empty());
        ui.window.clear();
        typed(&mut ui, "budget")?;
        press(&mut ui, VK_RETURN)?;
        assert!(ui.launching);
        settle(&mut ui)?;
        assert!(ui.closing);
        Ok(())
    })
}

#[test]
fn another_language_keeps_the_text_and_the_order() -> Result<()> {
    unseen(|| {
        let profile = Profile::with_pins("v07", 5);
        let mut ui = profile.open()?;
        let home = face(&ui);
        choose(&mut ui, ALL, "Українська")?;
        assert_eq!(face(&ui), home);
        assert!(ui.window.order.contains(&POWER) && ui.window.order.contains(&APPEARANCE));
        typed(&mut ui, "app 02")?;
        let found = names(&ui);
        choose(&mut ui, ALL, "English")?;
        assert_eq!((ui.menu.query(), names(&ui)), ("app 02", found));
        assert_eq!(ui.window.text(EDIT), "app 02");
        click(&mut ui, CLEAR)?;
        assert_eq!(face(&ui), home);
        Ok(())
    })
}

fn bounds(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.unwrap();
    r
}

fn meet(a: RECT, b: RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

#[test]
fn a_hint_repeats_no_name_covers_no_icon_and_goes_before_the_action() -> Result<()> {
    unseen(|| {
        let long = "A program with a name of many words";
        let known = apps(&["Files", long, "Steam"]);
        let pins = known.iter().cloned().map(Pin::App).collect();
        let profile = Profile::new("g05", known, pins);
        let mut ui = profile.open()?;
        let tip = |ui: &mut Ui, id: u16| -> Result<Option<RECT>> {
            let at = centre(ui, id);
            let hwnd = ui.window.child(id);
            ui.window.mouse(hwnd, at);
            ui.window.show_hint()?;
            let tip = unsafe { FindWindowW(windows::core::w!("new_win.Hint.v1"), None) };
            let shown = |tip: &HWND| unsafe { IsWindowVisible(*tip) }.as_bool();
            Ok(tip.ok().filter(shown).map(bounds))
        };
        assert!(tip(&mut ui, FIRST)?.is_none(), "the whole name is there");
        let area = tip(&mut ui, FIRST + 1)?.expect("a hint for a cut name");
        assert_eq!(paint::hint_text(FIRST + 1).as_deref(), Some(long));
        for id in FIRST..FIRST + 3 {
            assert!(!meet(area, bounds(ui.window.child(id))), "over {id}");
        }
        assert!(
            tip(&mut ui, FIRST + 2)?.is_none(),
            "it stayed for another tile"
        );
        assert!(tip(&mut ui, FIRST + 1)?.is_some());
        let at = centre(&ui, FIRST + 1);
        mouse(&mut ui, WM_LBUTTONDOWN, FIRST + 1, at)?;
        let found = unsafe { FindWindowW(windows::core::w!("new_win.Hint.v1"), None) }?;
        assert!(!unsafe { IsWindowVisible(found) }.as_bool() && !ui.launching);
        let away = POINT { x: 0, y: 0 };
        mouse(&mut ui, WM_LBUTTONUP, FIRST + 1, away)?;

        // Without names every tile has its hint.
        ui.menu.settings.appearance.labels = false;
        ui.redraw()?;
        for (n, name) in ["Files", long, "Steam"].into_iter().enumerate() {
            let id = FIRST + n as u16;
            let area = tip(&mut ui, id)?.expect(name);
            assert_eq!(paint::hint_text(id).as_deref(), Some(name));
            for id in FIRST..FIRST + 3 {
                assert!(!meet(area, bounds(ui.window.child(id))), "over {id}");
            }
        }
        Ok(())
    })
}

#[test]
fn one_row_of_the_settings_opens_the_folders_and_the_history_of_the_search() -> Result<()> {
    use super::{appearance::SEARCH, locations::Picked};
    unseen(|| {
        let mut ui = Profile::new("search-row", numbered(3), Vec::new()).open()?;
        ui.menu.settings.language = Language::English;
        ui.replace_scope(Some(Default::default()));
        ui.log.data = Some(Default::default());
        ui.act(APPEARANCE);
        settle(&mut ui)?;
        ui.window.focus(SEARCH);
        assert_eq!(ui.window.focus_id(), SEARCH);

        ANSWER.set(Some("Search history…"));
        press(&mut ui, VK_RETURN)?;
        settle(&mut ui)?;
        assert!(ui.log.open && ui.editor.is_some());
        press(&mut ui, VK_ESCAPE)?;
        settle(&mut ui)?;
        assert!(!ui.log.open && ui.editor.is_some());
        assert_eq!(ui.window.focus_id(), SEARCH);

        // The menu of the folders follows, nothing is chosen in it.
        ANSWER.set(Some("Search folders…"));
        press(&mut ui, VK_RETURN)?;
        settle(&mut ui)?;
        let rows = ROWS.take();
        assert_eq!(rows[0], "Add a local folder…", "{rows:?}");
        // The answer about a folder reaches the page it was chosen on.
        ui.picked(Picked {
            mode: new_win::start::scope::Mode::Include,
            item: Err(Notice::LocationDuplicate),
        });
        ui.redraw()?;
        assert_eq!(ui.search_words(), "Folder already listed");
        assert_eq!(ui.window.focus_id(), SEARCH);
        Ok(())
    })
}

#[test]
fn every_page_fits_every_width_and_all_of_it_can_be_reached() -> Result<()> {
    unseen(|| {
        let long = "Довга назва програми з багатьох слів і знаків";
        let mut known = numbered(40);
        known.push(app(long));
        let mut pins: Vec<_> = numbered(27).into_iter().map(Pin::App).collect();
        pins[0] = Pin::App(app(long));
        let members = known[27..38].to_vec();
        pins[1] = Pin::Group(Group {
            id: 1,
            name: "Група з довгою назвою для перевірки".into(),
            members,
        });
        let profile = Profile::new("g08", known, pins);
        for width in [640, 600, 560, 480, 400, 320] {
            let mut ui = profile.open()?;
            ui.menu.settings.language = Language::Ukrainian;
            ui.menu.settings.web = Some(Engine::DuckDuckGo);
            ui.menu.resize(Layout::fit(width + 24, 448));
            // No folder is chosen, so an empty page offers to choose some.
            ui.replace_scope(Some(Default::default()));
            // The longest commands of a program are those of one with a file.
            let mut source = shell::Source::default();
            source.file = r"C:\Tools\long.exe".into();
            ui.sources.insert(app(long).id, Some(source));
            for page in [
                "home", "second", "catalog", "found", "page", "actions", "sum", "wrong", "nothing",
                "group", "rename", "add", "look", "power", "question", "toast",
            ] {
                ui.redraw()?;
                match page {
                    "second" => drop(ui.page(1)),
                    "catalog" => ui.act(ALL),
                    "found" => ui.window.set_query("довга")?,
                    "page" => ui.window.set_query("дисплей")?,
                    "actions" => {
                        ui.window.set_query("довга")?;
                        ui.drain()?;
                        ui.act(PIN);
                    }
                    "sum" => ui.window.set_query("2.5 GiB in MiB")?,
                    "wrong" => ui.window.set_query("1/0")?,
                    "nothing" => ui.window.set_query("orbit_export_v9")?,
                    "group" => ui.act(FIRST + 1),
                    "rename" | "add" => {
                        ui.act(FIRST + 1);
                        ui.redraw()?;
                        ui.act(if page == "add" { ADD } else { APPLY });
                    }
                    "look" => ui.act(APPEARANCE),
                    "power" => ui.act(POWER),
                    "question" => {
                        ui.act(POWER);
                        ui.redraw()?;
                        ui.power_action(ITEM + 3);
                    }
                    "toast" => choose(&mut ui, FIRST, "Відкріпити від меню «Пуск»")?,
                    _ => {}
                }
                settle(&mut ui)?;
                let whole = bounds(ui.window.handle);
                let layer = ui.window.order.iter().any(|&id| id > PANEL && id != UNDO);
                let mut order = ui.window.order.clone();
                order.retain(|&id| !layer || id > PANEL);
                assert!(!order.is_empty());
                for (n, &id) in order.iter().enumerate() {
                    let area = bounds(ui.window.child(id));
                    let inside = area.left >= whole.left && area.right <= whole.right;
                    assert!(inside, "{width} {page}: {id} is outside");
                    for &other in &order[..n] {
                        let other_area = bounds(ui.window.child(other));
                        assert!(
                            !meet(area, other_area),
                            "{width} {page}: {id} lies on {other}"
                        );
                    }
                    let enabled = unsafe {
                        windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(
                            ui.window.child(id),
                        )
                    };
                    if enabled.as_bool() {
                        ui.window.focus(id);
                        assert_eq!(ui.window.focus_id(), id, "{width} {page}");
                    }
                }
                // Neighbours in a row are at the same distance everywhere.
                for (framed, apart) in [(true, crate::theme::size::FRAMES), (false, 4)] {
                    for two in paint::row_of(framed, layer).windows(2) {
                        let ((y, x, w), next) = (two[0], two[1]);
                        // Far from each other are two groups.
                        let gap = next.1 - x - w;
                        let right = y != next.0 || gap == apart || gap >= 4 * apart;
                        assert!(right, "{width} {page}: {gap} after {x}, {y}");
                    }
                }
                let cut = paint::cut_commands();
                assert!(cut.is_empty(), "{width} {page}: {cut:?}");
                if page == "toast" {
                    click(&mut ui, UNDO)?;
                }
                // Escape leads back to the first page from every one of them.
                ui.page(-1);
                for level in 0.. {
                    assert!(level < 4, "{width} {page}: no way back");
                    press(&mut ui, VK_ESCAPE)?;
                    if std::mem::take(&mut ui.closing) {
                        break;
                    }
                    settle(&mut ui)?;
                }
                assert_eq!((ui.menu.view(), ui.menu.query()), (View::Home, ""));
            }
        }
        Ok(())
    })
}

#[test]
fn a_new_picture_of_the_desktop_reaches_all_buttons_at_once() -> Result<()> {
    use windows::Win32::Graphics::Gdi::{GetUpdateRect, InvalidateRect};
    unseen(|| {
        let profile = Profile::with_pins("glass", 6);
        let ui = profile.open()?;
        let tiles = [FIRST, FIRST + 1, ALL].map(|id| ui.window.child(id));
        let wait = || tiles.map(|t| unsafe { GetUpdateRect(t, None, false) }.as_bool());
        for tile in tiles {
            let _ = unsafe { InvalidateRect(Some(tile), None, false) };
        }
        assert_eq!(wait(), [true; 3]);
        let changed = crate::surface::glass::CHANGED;
        unsafe { SendMessageW(ui.window.handle, changed, None, None) };
        assert_eq!(wait(), [false; 3]);
        Ok(())
    })
}

#[test]
fn the_rows_stand_still_whatever_the_reason_of_a_match_is() -> Result<()> {
    unseen(|| {
        let profile = Profile::new(
            "reasons",
            apps(&["Orbit", "Orbit Studio", "Planet"]),
            Vec::new(),
        );
        let mut ui = profile.open()?;
        ui.replace_scope(Some(Default::default()));
        let build = |ui: &Ui| Frame::build(&ui.menu, 96, Notice::Idle, &ui.icons);
        let mut rows = None;
        for (query, reason, heading) in [
            ("orbit", Reason::Literal, Some("Best match")),
            ("orbot", Reason::Typo, Some("Did you mean")),
            ("planat", Reason::Typo, None),
            ("щкише", Reason::Layout, None),
        ] {
            ui.window.set_query(query)?;
            settle(&mut ui)?;
            let found = matches!(ui.menu.slot(0), Some(Slot::App { reason: r, .. }) if r == reason);
            assert!(found, "{query}");
            let frame = build(&ui);
            let place = |id| {
                let row = frame.controls.iter().find(|c| c.id == id);
                row.map(|c| c.bounds)
            };
            let now = [FIRST, PRIMARY].map(place);
            assert_eq!(*rows.get_or_insert(now), now, "{query}");
            // One row above the best match says what it is or what was meant.
            let view = frame.result.as_ref().unwrap();
            let first = view.headings.first().filter(|h| h.0.1 < now[0].unwrap().1);
            assert_eq!(first.map(|h| &*h.1), heading, "{query}");
            let meant = place(ALTERNATIVE);
            assert_eq!(meant.is_some(), heading.is_none(), "{query}");
            assert!(meant.is_none_or(|m| m.1 + m.3 <= now[0].unwrap().1));
            assert_eq!(frame.status, "", "{query}");
        }
        Ok(())
    })
}

#[test]
fn the_heading_and_the_suggestion_belong_to_the_best_match() -> Result<()> {
    unseen(|| {
        let known = apps(&["Orbit", "Orbis", "Planet", "Planets"]);
        let profile = Profile::new("guess", known, Vec::new());
        let mut ui = profile.open()?;
        ui.replace_scope(Some(Default::default()));
        for (query, heading, meant) in [
            ("orbit", "Best match", None),
            ("planat", "More matches", Some("Planet")),
        ] {
            ui.window.set_query(query)?;
            settle(&mut ui)?;
            for (row, status) in [(0, ""), (1, "Similar name")] {
                ui.choose_result(row, false);
                let frame = Frame::build(&ui.menu, 96, Notice::Idle, &ui.icons);
                assert_eq!(frame.status, status, "{query} {row}");
                let shown = frame.controls.iter().find(|c| c.id == ALTERNATIVE);
                assert_eq!(shown.map(|c| &*c.subtitle), meant, "{query} {row}");
                assert_eq!(frame.result.unwrap().headings[0].1, heading);
            }
        }
        // The other row is selected, and the button does what it says.
        assert_eq!(ui.menu.selected().unwrap().app().unwrap().name, "Planets");
        settle(&mut ui)?;
        click(&mut ui, ALTERNATIVE)?;
        assert_eq!(ui.menu.query(), "Planet");
        Ok(())
    })
}

#[test]
fn the_main_button_is_as_wide_as_its_words_in_the_middle_of_its_pane() -> Result<()> {
    unseen(|| {
        let profile = Profile::with_pins("primary", 0);
        let mut ui = profile.open()?;
        let mut widths = Vec::new();
        for (query, title) in [
            ("app 01", "App 01"),
            ("display", "Display"),
            ("restart", ""),
        ] {
            ui.window.set_query(query)?;
            settle(&mut ui)?;
            let pane = ui.menu.layout.results().right;
            let whole = bounds(ui.window.handle);
            let button = bounds(ui.window.child(PRIMARY));
            let at = |x| whole.left + pixels(x, ui.window.dpi);
            let middle = (button.left + button.right) / 2;
            assert!((middle - at(pane + 118)).abs() <= 2, "{query}");
            let least = pixels(96, ui.window.dpi) - 1;
            widths.push(button.right - button.left);
            assert!(button.right - button.left >= least && button.left > at(pane + 20));
            // The button of a question already says what the title would say.
            let frame = Frame::build(&ui.menu, 96, Notice::Idle, &ui.icons);
            let caption = frame.result.unwrap().caption.unwrap();
            assert_eq!(caption.text, title);
        }
        assert!(
            widths[0] == widths[1] && widths[1] < widths[2],
            "{widths:?}"
        );
        assert!(!ui.launching);
        Ok(())
    })
}

#[test]
fn a_page_of_windows_is_pinned_and_keeps_its_glyph_and_both_names() -> Result<()> {
    unseen(|| {
        let profile = Profile::with_pins("page", 1);
        let mut ui = profile.open()?;
        ui.window.set_query("display")?;
        settle(&mut ui)?;
        click(&mut ui, SECONDARY)?;
        let page = App::for_command(Command::Display).unwrap();
        assert_eq!(profile.saved()[1], Pin::App(page.clone()));
        assert_eq!(offered(&mut ui, FIRST)?, ["Open", "Unpin from Start"]);
        ui.window.set_query("restart")?;
        settle(&mut ui)?;
        assert!(!ui.window.order.contains(&SECONDARY));
        assert_eq!(offered(&mut ui, FIRST)?, ["Restart…"]);

        ui.window.set_query("")?;
        for (language, name) in [
            (Language::English, "Display"),
            (Language::Ukrainian, "Дисплей"),
        ] {
            ui.menu.settings.language = language;
            settle(&mut ui)?;
            let frame = Frame::build(&ui.menu, 96, Notice::Idle, &ui.icons);
            let tile = frame.controls.iter().find(|c| c.id == FIRST + 1).unwrap();
            assert_eq!((&*tile.text, &*tile.name), (name, name));
            assert_eq!(tile.mark, "\u{e7f4}");
        }
        // Nothing is asked about it as if it were a program.
        ui.icon_request = false;
        ui.request_icons();
        assert!(!ui.tried.contains(&page.id));
        choose(&mut ui, FIRST + 1, "Відкріпити від меню «Пуск»")?;
        assert_eq!(profile.saved().len(), 1);
        assert!(!ui.launching);
        Ok(())
    })
}

#[test]
fn the_field_ends_at_its_last_pixel_and_its_cross_only_clears() -> Result<()> {
    unseen(|| {
        let profile = Profile::with_pins("g09", 18);
        let mut ui = profile.open()?;
        let whole = bounds(ui.window.handle);
        let at = |x: i32, y: i32| POINT {
            x: whole.left + pixels(x, ui.window.dpi),
            y: whole.top + pixels(y, ui.window.dpi),
        };
        for (y, id) in [(19, 0), (20, EDIT), (51, EDIT), (52, 0)] {
            assert_eq!(ui.window.under(ui.window.handle, at(30, y)), id, "row {y}");
        }
        let home = face(&ui);
        typed(&mut ui, "app")?;
        let cross = centre(&ui, CLEAR);
        // The second click of a double click meets the field and not a tile.
        for _ in 0..2 {
            let id = if ui.window.order.contains(&CLEAR) {
                CLEAR
            } else {
                0
            };
            if id == CLEAR {
                mouse(&mut ui, WM_LBUTTONDOWN, CLEAR, cross)?;
                ui.act(CLEAR);
                settle(&mut ui)?;
            }
            assert_eq!(ui.window.under(ui.window.handle, cross), EDIT);
        }
        assert_eq!(face(&ui), home);
        assert!(!ui.launching && ui.window.focus_id() == EDIT);
        Ok(())
    })
}

#[test]
fn a_click_beside_an_open_folder_closes_it_and_reaches_what_lies_there() -> Result<()> {
    unseen(|| {
        let folder = |id, name: &str, member| {
            Pin::Group(Group {
                id,
                name: name.into(),
                members: apps(&[member]),
            })
        };
        let pins = vec![
            Pin::App(app("Files")),
            folder(1, "Mess", "Alpha"),
            folder(2, "Work", "Beta"),
            Pin::App(app("Warp")),
        ];
        let known = apps(&["Files", "Alpha", "Beta", "Warp"]);
        let profile = Profile::new("beside", known, pins.clone());
        let mut ui = profile.open()?;
        let click = |ui: &mut Ui, id| -> Result<()> {
            let at = centre(ui, id);
            mouse(ui, WM_LBUTTONDOWN, id, at)?;
            mouse(ui, WM_LBUTTONUP, id, at)
        };
        // The window itself, where no control is.
        let beside = |ui: &mut Ui, message, pt| -> Result<()> {
            ui.dispatch(&MSG {
                hwnd: ui.window.handle,
                message,
                pt,
                ..Default::default()
            })?;
            ui.drain()
        };
        let (mess, work) = (FIRST + 1, FIRST + 2);
        let open = |ui: &mut Ui, layer: &str| -> Result<()> {
            match layer {
                "folder" => click(ui, mess)?,
                "history" => {
                    ui.log.data = Some(Default::default());
                    ui.open_history();
                    ui.redraw()?;
                }
                _ => click(ui, POWER)?,
            }
            assert!(ui.group.is_some() || ui.log.open || ui.power.open());
            Ok(())
        };
        let shut = |ui: &Ui| ui.group.is_none() && !ui.log.open && !ui.power.open();

        for layer in ["folder", "history"] {
            // A program starts at once.
            open(&mut ui, layer)?;
            click(&mut ui, FIRST)?;
            assert!(shut(&ui) && ui.notice == Notice::Launching, "{layer}");
            settle(&mut ui)?;
            // Windows does not know it.
            assert_eq!(ui.notice, Notice::LaunchFailed);

            // An empty place only closes.
            open(&mut ui, layer)?;
            let at = centre(&ui, ALL);
            let empty = POINT {
                x: at.x + pixels(200, ui.window.dpi),
                ..at
            };
            beside(&mut ui, WM_LBUTTONDOWN, empty)?;
            assert!(shut(&ui) && !ui.launching && !ui.closing, "{layer}");

            // The field, also where the layer lay over it.
            open(&mut ui, layer)?;
            let whole = bounds(ui.window.handle);
            let field = POINT {
                x: whole.left + pixels(30, ui.window.dpi),
                y: whole.bottom - pixels(ui.menu.height() - 35, ui.window.dpi),
            };
            beside(&mut ui, WM_LBUTTONDOWN, field)?;
            assert!(shut(&ui) && ui.window.focus_id() == EDIT, "{layer}");

            // The button below, and back.
            open(&mut ui, layer)?;
            click(&mut ui, ALL)?;
            assert!(shut(&ui) && ui.menu.view() == View::Catalog, "{layer}");
            click(&mut ui, ALL)?;
            assert_eq!(ui.menu.view(), View::Home);

            // The right button opens the menu of the program.
            open(&mut ui, layer)?;
            ANSWER.set(Some("Move…"));
            let at = centre(&ui, FIRST);
            mouse(&mut ui, WM_RBUTTONDOWN, FIRST, at)?;
            let row = WPARAM(ui.window.child(FIRST).0 as usize);
            unsafe { SendMessageW(ui.window.handle, WM_CONTEXTMENU, Some(row), None) };
            ui.drain()?;
            assert!(shut(&ui) && ui.drag.active(), "{layer}");
            press(&mut ui, VK_ESCAPE)?;

            // A pin can be taken away from its place.
            open(&mut ui, layer)?;
            let from = centre(&ui, FIRST);
            mouse(&mut ui, WM_LBUTTONDOWN, FIRST, from)?;
            let near = POINT {
                x: from.x + 40,
                ..from
            };
            mouse(&mut ui, WM_MOUSEMOVE, FIRST, near)?;
            assert!(shut(&ui) && ui.drag.active(), "{layer}");
            press(&mut ui, VK_ESCAPE)?;

            open(&mut ui, layer)?;
            press(&mut ui, VK_ESCAPE)?;
            assert!(shut(&ui) && !ui.closing, "{layer}");
        }

        // Another folder takes the place of the first, its own tile only closes.
        open(&mut ui, "folder")?;
        click(&mut ui, work)?;
        assert_eq!(ui.group.as_ref().map(|open| open.source), Some(work));
        click(&mut ui, work)?;
        assert!(shut(&ui));

        // The first press beside the power menu only closes it. The second one
        // counts, although Windows takes both for a double click.
        open(&mut ui, "power")?;
        click(&mut ui, FIRST)?;
        assert!(shut(&ui) && !ui.launching);
        let at = centre(&ui, FIRST);
        mouse(&mut ui, WM_LBUTTONDBLCLK, FIRST, at)?;
        mouse(&mut ui, WM_LBUTTONUP, FIRST, at)?;
        assert_eq!(ui.notice, Notice::Launching);
        settle(&mut ui)?;
        assert_eq!(profile.saved(), pins);
        Ok(())
    })
}

#[test]
fn quick_presses_on_an_arrow_all_turn_the_page() -> Result<()> {
    unseen(|| {
        let profile = Profile::with_pins("arrows", 80);
        let mut ui = profile.open()?;
        assert!(ui.menu.pages() > 3);
        for (arrow, pages) in [(NEXT, [1, 2, 3]), (PREV, [2, 1, 0])] {
            let at = centre(&ui, arrow);
            for (press, page) in [WM_LBUTTONDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN]
                .into_iter()
                .zip(pages)
            {
                mouse(&mut ui, press, arrow, at)?;
                mouse(&mut ui, WM_LBUTTONUP, arrow, at)?;
                assert_eq!(ui.menu.page(), page);
            }
        }
        Ok(())
    })
}
