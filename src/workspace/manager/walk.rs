//! The way of the keyboard through every page, with the made-up computer.
use super::*;
use crate::workspace::{chrome, controls};
use std::sync::mpsc::RecvTimeoutError;

/// Takes the answers of the workers until none of them is late.
fn rest(m: &mut Manager, win: &Window) {
    loop {
        match m.jobs.inbox.recv_timeout(Duration::from_millis(100)) {
            Ok(reply) => m.receive(win, reply),
            // The window shows several publishers together.
            Err(RecvTimeoutError::Timeout) => return m.show_publishers(win),
            Err(error) => panic!("{error}"),
        }
    }
}

/// The page of the users with a second session, so that its card has a menu.
fn two_sessions(m: &mut Manager, win: &Window) {
    let read = || match scene::section(Section::Users) {
        Some(sections::Data::Users(users, sample)) => (users, sample),
        _ => panic!("no users"),
    };
    let ((mut users, sample), (mut more, _)) = (read(), read());
    for user in &mut more {
        user.session.id += 1000;
        user.session.active = false;
    }
    users.append(&mut more);
    let data = sections::Data::Users(users, sample);
    m.section_read(win, Section::Users, Ok(data));
}

/// Opens every page in windows of every kind of size.
fn every_page(check: &mut dyn FnMut(&Window, &Manager, &str)) -> Result<()> {
    let mut win = Window::isolated(Surface::Manager)?;
    let mut m = Manager::new(&mut win)?;
    win.unhide();
    m.history_loaded(&win, Ok(scene::history()));
    m.timeline_loaded(&win, Ok(scene::load()));
    for (w, h) in [(1840, 990), (1240, 760), (940, 620), (700, 700), (640, 420)] {
        win.conceal();
        win.resize_hidden(win.px(w), win.px(h))?;
        win.unhide();
        let mut look = |win: &Window, m: &mut Manager, page: String| {
            // What has been read once is there for the other sizes. The checks
            // hold without it too, so a slow worker does no harm.
            if w == 1840 {
                rest(m, win);
            }
            check(win, m, &format!("{page} {w}"));
        };
        m.switch(&win, false);
        look(&win, &mut m, "Processes".into());
        for section in Section::ALL {
            m.open_section(&win, section);
            look(&win, &mut m, format!("{section:?}"));
        }
        m.open_section(&win, Section::Performance);
        for resource in Resource::ALL {
            m.show_resource(&win, Some(resource));
            look(&win, &mut m, format!("{resource:?}"));
        }
        m.show_resource(&win, None);
        m.open_section(&win, Section::Users);
        rest(&mut m, &win);
        two_sessions(&mut m, &win);
        look(&win, &mut m, "two sessions".into());
        // A failure has its button at the foot.
        m.history.error = Some("Not saved".into());
        m.open_section(&win, Section::History);
        m.show_retry(&win);
        look(&win, &mut m, "a failure".into());
        m.history.error = None;
        m.switch(&win, false);
        rest(&mut m, &win);
        let row = m.model.rows.iter().find(|r| r.pid.is_some());
        let row = row.unwrap().clone();
        for source in [None, Some(PathBuf::from("file"))] {
            m.show_properties(&win, row.clone(), source.clone());
            for tab in properties::Tab::ALL {
                m.open_tab(&win, tab);
                rest(&mut m, &win);
                look(&win, &mut m, format!("{tab:?} from {source:?}"));
            }
            m.close_properties(&win);
        }
        m.switch(&win, true);
        look(&win, &mut m, "no file".into());
        for name in ["file", "free", "partial"] {
            let path = PathBuf::from(format!(r"C:\Work\{name}.xlsx"));
            m.inspect(&win, Some(Request::Path(path)));
            rest(&mut m, &win);
            look(&win, &mut m, format!("the {name}"));
        }
        m.show_all(&win);
        look(&win, &mut m, "a file beside all processes".into());
    }
    Ok(())
}

/// What Tab stops at below the caption, in its order.
fn stops(win: &Window) -> Vec<(u16, [i32; 4])> {
    let own = |id: &u16| *id < chrome::APP;
    let stops = win.stops().into_iter().filter(own);
    stops.map(|id| (id, win.placed(id).unwrap())).collect()
}

/// Two stops of which the later one stands to the left in the same row, or
/// higher in the same column.
fn backwards(win: &Window) -> Vec<String> {
    let shared = |a: [i32; 4], b: [i32; 4], n: usize| {
        let both = (a[n] + a[n + 2]).min(b[n] + b[n + 2]) - a[n].max(b[n]);
        both * 2 > a[n + 2].min(b[n + 2])
    };
    // The ground of other controls lies under them, so it is the last one.
    let ground = |id| id == properties::SHEET;
    let stops = stops(win);
    let mut found = Vec::new();
    for (n, &(a, at)) in stops.iter().enumerate() {
        for &(b, to) in stops[n + 1..].iter().filter(|(b, _)| !ground(*b)) {
            let row = shared(at, to, 1);
            if row && to[0] < at[0] || !row && shared(at, to, 0) && to[1] < at[1] {
                found.push(format!("{a} {at:?} before {b} {to:?}"));
            }
        }
    }
    found
}

/// The controls that F6 stops at, from the first one until it is there again.
fn round(win: &Window) -> Vec<u16> {
    let first = view::section_target(win, 0, false);
    let next = |id: &u16| Some(view::section_target(win, *id, false)).filter(|id| *id != first);
    std::iter::successors(Some(first), next).take(100).collect()
}

/// What is wrong with the way of F6: it turns back, jumps over a table, or goes
/// another way with Shift.
fn astray(win: &Window) -> Vec<String> {
    let stops: Vec<_> = stops(win).into_iter().map(|(id, _)| id).collect();
    let round = round(win);
    let place = |id: &u16| stops.iter().position(|stop| stop == id);
    let mut found = Vec::new();
    if !round.is_sorted_by_key(place) || round.first() != stops.first() {
        found.push(format!("F6 goes {round:?} through {stops:?}"));
    }
    let list = |id: &&u16| !controls::is_button(**id);
    found.extend(
        stops
            .iter()
            .filter(list)
            .filter(|id| !round.contains(id))
            .map(|id| format!("F6 misses {id}")),
    );
    let next = round.iter().cycle().skip(1);
    for (id, next) in round.iter().zip(next) {
        if view::section_target(win, *next, true) != *id {
            found.push(format!("Shift+F6 from {next} misses {id}"));
        }
    }
    for id in &stops {
        let next = view::section_target(win, *id, false);
        if place(&next) <= place(id) && Some(&next) != round.first() {
            found.push(format!("F6 goes back from {id} to {next}"));
        }
    }
    found
}

/// Buttons that nobody can understand: a mark without a name in its hint, and
/// a grey command without the reason.
fn silent(win: &Window, m: &Manager) -> Vec<String> {
    let said = |id: u16| hint::words(m, win, id).is_some();
    let marks = stops(win).into_iter().filter(|(id, [_, _, width, _])| {
        // The narrowest one with words is wider.
        *width <= 46 && controls::is_button(*id) && !said(*id)
    });
    let marks = marks.map(|(id, _)| format!("{id} has only a mark"));
    let grey = gaps::commands().filter(|id| win.switched_off(*id) && !said(*id));
    let grey = grey.map(|id| format!("{id} \"{}\" is grey", win.value(id)));
    marks.chain(grey).collect()
}

fn walk() {
    use sections::{ACTION, launch, volumes};
    let list = Section::list;
    let (chart, link) = (performance::FIRST, settings::LINK);
    // Parts that F6 did not reach before.
    let (periods, folders) = (*performance::PERIODS.start(), volumes::FOLDER);
    let disks = [activity::LIST, list(Section::Storage), folders];
    // Its commands wait for a chosen program.
    let startup = list(Section::Startup);
    let users = [chart, list(Section::Users), link];
    let ways: [(&str, u16, &[u16]); 4] = [
        ("Performance 1840", periods, &[chart, side::ROWS, link]),
        ("Storage 1840", ACTION, &[&[chart], &disks[..]].concat()),
        ("Startup 1840", startup, &[launch::LIST]),
        ("two sessions 1840", ACTION, &users),
    ];
    let (mut wrong, mut seen) = (Vec::new(), 0);
    every_page(&mut |win, m, page| {
        let found = backwards(win).into_iter().chain(astray(win));
        let found = found.chain(silent(win, m));
        wrong.extend(found.map(|what| format!("{page}: {what}")));
        if let Some((_, commands, rest)) = ways.iter().find(|way| way.0 == page) {
            let way = [&[PROCS, SEARCH, *commands], *rest].concat();
            assert_eq!(round(win), way, "{page}");
            seen += 1;
        }
    })
    .unwrap();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!(seen, ways.len());
}

#[test]
fn the_keyboard_reaches_every_part_of_every_page_in_the_order_of_the_screen() {
    const NAME: &str = "workspace::manager::walk::the_keyboard_reaches_every_part_of_every_page_in_the_order_of_the_screen";
    const SCENE: &str = "NEW_WIN_TEST_SCENE";
    if std::env::var_os(SCENE).is_some() {
        let hidden = std::thread::spawn(|| crate::message::tests::unseen(walk));
        return hidden.join().unwrap();
    }
    // The made-up computer is there only for a whole process.
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", NAME, "--nocapture"])
        .env(SCENE, "1")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{text}\n{error}");
}
