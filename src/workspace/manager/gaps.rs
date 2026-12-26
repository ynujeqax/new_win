//! The free pixels between the commands of every page, measured in their
//! pictures. What a person sees counts, not the control around it.
use super::*;
use crate::surface::Surface as Picture;
use crate::workspace::controls;
use new_win::{native::processes, start::settings::Language};
use sections::{ACTION, Section};
use windows::Win32::UI::WindowsAndMessaging::{PRF_CLIENT, PRF_ERASEBKGND, WM_PRINT};

/// Everything that starts something with one click, but no rows of a list.
pub(super) fn commands() -> impl Iterator<Item = u16> {
    let own = [
        FIND,
        FILE,
        CHOOSE,
        EFFICIENT,
        RESUME,
        MORE,
        BROWSE,
        CHECK_AGAIN,
        DISMISS,
        STATUS_FILE,
        SHOW_FILE,
        GO_TO_WINDOW,
        OWNER_PROPERTIES,
        RECHECK,
        END_USER,
        COPY_FILE,
        ALL_PROCESSES,
        REVIEW,
        GLANCE_ALL,
    ];
    let page = [
        PROPERTY_BACK,
        OPEN_LOCATION,
        properties::PRIORITY,
        properties::PROCESSORS,
        properties::END,
        properties::RETURN,
        properties::INSPECT,
        handles::CHECK,
        settings::LINK,
        settings::RETRY,
        settings::CLEAR,
    ];
    own.into_iter().chain(page).chain(ACTION..sections::LIST)
}

#[derive(Debug)]
struct Seen {
    id: u16,
    /// Left, top, right and bottom of what stands out from the ground.
    edge: [i32; 4],
    framed: bool,
}

fn seen(win: &Window, id: u16) -> Option<Seen> {
    let [x, y, w, h] = win.placed(id)?;
    let picture = Picture::new(w, h)?;
    let parts = (PRF_CLIENT | PRF_ERASEBKGND) as isize;
    let dc = picture.destination().0 as usize;
    controls::send(win.child(id), WM_PRINT, dc, parts);
    // The corner is outside of a round frame.
    let ground = picture.sample(0, 0).to_le_bytes();
    let differs = |x, y| {
        let pixel = picture.sample(x, y).to_le_bytes();
        (0..3).any(|n| pixel[n].abs_diff(ground[n]) > 9)
    };
    let mut edge = [w, h, 0, 0];
    for (px, py) in (0..h).flat_map(|py| (0..w).map(move |px| (px, py))) {
        if differs(px, py) {
            let [left, top, right, bottom] = edge;
            edge = [
                left.min(px),
                top.min(py),
                right.max(px + 1),
                bottom.max(py + 1),
            ];
        }
    }
    let [left, top, right, bottom] = edge;
    Some(Seen {
        id,
        edge: [x + left, y + top, x + right, y + bottom],
        framed: edge == [0, 0, w, h],
    })
}

/// Neighbours with another distance than the others have.
fn uneven(win: &Window) -> Vec<String> {
    let all: Vec<_> = commands().filter_map(|id| seen(win, id)).collect();
    let mut wrong = Vec::new();
    // Along a row and then down a column.
    for (along, across) in [(0, 1), (1, 0)] {
        for a in &all {
            let beside = |b: &&Seen| {
                let common =
                    b.edge[across + 2].min(a.edge[across + 2]) - b.edge[across].max(a.edge[across]);
                b.edge[along] >= a.edge[along + 2] && common > 4
            };
            let next = all.iter().filter(beside).min_by_key(|b| b.edge[along]);
            let Some(b) = next else { continue };
            let gap = b.edge[along] - a.edge[along + 2];
            // What is further away belongs to another group.
            let good = match (a.framed && b.framed, along) {
                (true, 0) => gap == foot::APART || gap == 2 * foot::APART + 1 || gap > 40,
                (true, _) => gap == foot::APART || gap > 14,
                // Two marks are 18 pixels apart, words are 36.
                (false, 0) => (17..=20).contains(&gap) || gap >= 34,
                (false, _) => gap >= foot::APART,
            };
            if !good {
                wrong.push(format!(
                    "{} and {} are {gap} apart: {a:?} {b:?}",
                    a.id, b.id
                ));
            }
        }
    }
    wrong
}

#[test]
fn commands_beside_each_other_keep_one_distance() -> Result<()> {
    let found = processes::snapshot_where(|pid| pid == std::process::id())?;
    let mut wrong = Vec::new();
    for language in [Language::English, Language::Ukrainian] {
        for (w, h) in [(1840, 990), (1300, 990), (1100, 480), (640, 480)] {
            let mut win = Window::isolated(Surface::Manager)?;
            win.test_language(language);
            let mut m = Manager::new(&mut win)?;
            m.reading = true;
            m.inspecting = true;
            win.resize_hidden(w, h)?;
            let mut check = |win: &Window, state: &str| {
                let uneven = uneven(win).into_iter();
                wrong.extend(uneven.map(|pair| format!("{language:?} {w} {state}: {pair}")));
            };
            m.switch(&win, false);
            check(&win, "processes");
            // The foot has a button before its link after a failure.
            m.history.error = Some("Not saved".into());
            for section in Section::ALL {
                m.open_section(&win, section);
                m.show_retry(&win);
                check(&win, &format!("{section:?}"));
            }
            for source in [None, Some(PathBuf::from("file"))] {
                m.switch(&win, false);
                let mut row = Row::sample(&found[0], None);
                row.memory = Some(1);
                m.show_properties(&win, row, source.clone());
                for tab in properties::Tab::ALL {
                    m.open_tab(&win, tab);
                    check(&win, &format!("properties {tab:?} {source:?}"));
                }
                m.properties = None;
            }
            m.switch(&win, true);
            check(&win, "no file");
            m.file = Some(Request::Path(r"C:\Fixture\checked.txt".into()));
            let users = || inspection::tests::two_users(false);
            let mut nobody = users();
            nobody.report.users.clear();
            nobody.verified.clear();
            let mut limited = users();
            limited.report.reboot_reasons = 1;
            let refused = Err(io::ErrorKind::PermissionDenied.into());
            for (state, result) in [
                ("two users", Ok(users())),
                ("nobody", Ok(nobody)),
                ("limited", Ok(limited)),
                ("an error", refused),
            ] {
                m.receive_report(&win, result);
                for origin in [false, true] {
                    m.origin = origin;
                    m.layout(&win);
                    check(&win, &format!("{state}, from Files: {origin}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}
