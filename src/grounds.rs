//! What lights up under the pointer, looked at on every page that a test
//! opens. A ground never meets the one beside it, nor the edge of what it
//! lies on. The numbers are of `docs/28-style.md`.
use crate::theme::size;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// It lights up. The parts of one shape have the same number and touch.
    Button(u16),
    /// The values of one setting stand on it.
    Track,
    /// A panel or a menu, up to its edge.
    Page,
    /// A disc or a ring that is drawn on a button.
    Mark,
}

#[derive(Clone, Debug)]
pub struct Ground {
    pub name: String,
    pub role: Role,
    /// Left, top, width and height without the scale of the display.
    pub area: [i32; 4],
}

/// Between two rows of one list, which have the same left and right edge.
const ROWS: i32 = 2;

fn end(area: [i32; 4], side: usize) -> i32 {
    area[side] + area[side + 2]
}

/// How far one lies inside of the other at its nearest edge.
fn inside(a: [i32; 4], b: [i32; 4]) -> i32 {
    let edges = [0, 1].map(|n| (a[n] - b[n]).min(end(b, n) - end(a, n)));
    edges[0].min(edges[1])
}

fn crowded(a: &Ground, b: &Ground) -> bool {
    let (one, two) = (a.area, b.area);
    let [x, y] = [0, 1].map(|n| (two[n] - end(one, n)).max(one[n] - end(two, n)));
    match (a.role, b.role) {
        (Role::Button(m), Role::Button(n)) if m == n && m != 0 => false,
        (Role::Button(_), Role::Button(_)) => match (x < 0, y < 0) {
            // A command on a card.
            (true, true) => inside(one, two).max(inside(two, one)) < size::APART,
            (false, true) => x < size::APART,
            (true, false) if (one[0], one[2]) == (two[0], two[2]) => y < ROWS,
            (true, false) => y < size::APART,
            _ => false,
        },
        (Role::Button(_), Role::Track) => x < 0 && y < 0 && inside(one, two) < size::WELL,
        (Role::Button(_), Role::Page) => inside(one, two) < size::APART,
        (Role::Button(_), Role::Mark) => x < 0 && y < 0 && inside(two, one) < size::WELL,
        (Role::Track | Role::Page | Role::Mark, Role::Button(_)) => crowded(b, a),
        _ => false,
    }
}

pub fn faults(all: &[Ground]) -> Vec<String> {
    let mut found = Vec::new();
    for (n, a) in all.iter().enumerate() {
        for b in all[n + 1..].iter().filter(|b| crowded(a, b)) {
            found.push(format!("{} {:?} - {} {:?}", a.name, a.area, b.name, b.area));
        }
    }
    found
}

/// Every test that opens a page checks it with this.
pub fn check(place: &str, all: &[Ground]) {
    if !std::thread::panicking() {
        let found = faults(all);
        assert!(found.is_empty(), "too near on {place}: {found:#?}");
    }
}

#[test]
fn a_ground_that_meets_another_is_found() {
    let ground = |role, area| Ground {
        name: String::new(),
        role,
        area,
    };
    let button = |area| ground(Role::Button(0), area);
    let near = |a: Ground, b: Ground| !faults(&[a, b]).is_empty();
    let first = || button([10, 10, 40, 26]);
    // Beside each other, and rows of a list.
    assert!(near(first(), button([50, 10, 40, 26])));
    assert!(near(button([53, 10, 40, 26]), first()));
    assert!(!near(first(), button([54, 10, 40, 26])));
    assert!(near(first(), button([10, 37, 40, 26])));
    assert!(!near(first(), button([10, 38, 40, 26])));
    assert!(near(first(), button([12, 38, 40, 26])));
    // The parts of one shape.
    let part = |x| ground(Role::Button(7), [x, 10, 40, 26]);
    assert!(!near(part(10), part(50)));
    // On a track, in a panel and on a card.
    let track = |x| ground(Role::Track, [x, 7, 46, 32]);
    assert!(!near(first(), track(7)) && near(first(), track(8)));
    let page = |x| ground(Role::Page, [x, 0, 90, 90]);
    assert!(!near(first(), page(6)) && near(first(), page(7)));
    assert!(!near(first(), button([0, 0, 90, 90])) && near(first(), button([8, 0, 90, 90])));
    // The ring of a chosen day, and the ground that was once lower than it.
    let ring = |y, side| ground(Role::Mark, [15, y, side, side]);
    assert!(!near(button([10, 10, 42, 39]), ring(13, 32)));
    assert!(near(button([10, 10, 42, 31]), ring(10, 32)));
    assert!(near(button([10, 10, 42, 36]), ring(12, 32)));
}

/// The four switches of the program stand on one layout.
#[test]
fn the_values_of_a_switch_never_touch() {
    let widths = [37, 88, 65];
    let area = [20, 5, crate::theme::track_width(&widths), size::FIELD];
    let mut all = vec![Ground {
        name: "track".into(),
        role: Role::Track,
        area,
    }];
    all.extend(crate::theme::track([20, 5], &widths).map(|area| Ground {
        name: "value".into(),
        role: Role::Button(0),
        area,
    }));
    assert_eq!(faults(&all), Vec::<String>::new());
    let last = all.pop().unwrap().area;
    assert_eq!(end(last, 0) + size::WELL, end(area, 0));
}
