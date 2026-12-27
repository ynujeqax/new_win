//! All positions use logical half-open intervals. Each native button extends to
//! the bottom of its monitor. Previews and hit testing use these same positions.
use super::{Grouping, Options};

pub const MAX_BUTTONS: usize = 96;
pub const MAX_ICONS: usize = 32;
/// Width of a program icon beside the arrow: 18 between two of them.
pub const ICON: i32 = 38;
/// Between the grounds of two buttons.
const GAP: i32 = 4;
/// The ground of a program is narrower than its place by this on both sides.
pub const INSET: i32 = GAP / 2;
/// Between the last program icon and the arrow, which has no such inset.
const ARROW: i32 = GAP - INSET;
/// The buttons beside the clock. The arrow is narrower than its square, so
/// that 18 is visible between all of them.
/// shortcut: the narrow bar, which has one button for them, shows neither a
/// timer nor a microphone or camera in use. Give them a place there when
/// somebody has such a display.
fn signs(words: Words) -> impl Iterator<Item = (Role, i32)> {
    let shown = |on| if on { 30 } else { 0 };
    let timer = if words.timer > 0 {
        3 * LOAD + 16 + words.timer
    } else {
        0
    };
    [
        (Role::Tray, 24),
        (Role::Timer, timer),
        (Role::Microphone, shown(words.microphone)),
        (Role::Camera, shown(words.camera)),
        (Role::Language, 36),
        (Role::Network, 30),
        (Role::Audio, 30),
    ]
    .into_iter()
    .filter(|&(_, width)| width > 0)
}
/// The bell, and what is free after it: 15 is visible up to the line.
const BELL: (i32, i32) = (24, 2);
/// The one button of a narrow bar for the network and the sound.
const STATUS: i32 = 24;
/// Between the grounds on both sides of a line, 7 on each side of it.
pub const RULE: i32 = 15;
/// From the first and the last ground to the edge of the screen.
const END: i32 = 6;
/// Around the picture of a load, 16 wide, and around a number of two digits.
/// Its ground is always as wide, so nothing beside it moves with the number.
pub const LOAD: i32 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Desktops,
    Cpu,
    Gpu,
    Memory,
    /// What the network carries. `Network` is the button of the connection.
    Traffic,
    Start,
    App(usize),
    More,
    /// An icon of a program that the user put on the bar.
    Icon(usize),
    Tray,
    /// Only while a timer counts down or has not been answered.
    Timer,
    /// Only while a program listens, or sees.
    Microphone,
    Camera,
    Language,
    Network,
    Audio,
    Clock,
    Notifications,
    Edge,
    Status,
    Rest,
}

impl Role {
    /// The widgets, as they stand from the left.
    pub const WIDGETS: [Self; 4] = [Self::Cpu, Self::Gpu, Self::Memory, Self::Traffic];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub role: Role,
    pub left: i32,
    pub width: i32,
}

#[derive(Default, Debug)]
pub struct Layout {
    pub slots: Vec<Slot>,
    pub grouped: bool,
    pub visible: usize,
    /// The date stands below the time.
    pub dated: bool,
}

/// What Windows and the language decide: the widths of the words on the bar
/// and whether there is a bell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Words {
    pub desktop: i32,
    pub time: i32,
    pub date: i32,
    /// A load of two digits.
    pub load: i32,
    /// The longest speed of the network.
    pub speed: i32,
    /// What is left of a timer, 0 without one.
    pub timer: i32,
    pub microphone: bool,
    pub camera: bool,
    pub bell: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Density {
    Full,
    Short,
    Combined,
}

impl Layout {
    /// The app counts are already in stable display order. A zero is a closed
    /// pin. There is no bell while Windows cannot notify. Only the primary
    /// display has Start and the widgets.
    pub fn fit(
        w: i32,
        primary: bool,
        options: Options,
        counts: &[usize],
        icons: usize,
        was_grouped: bool,
        words: Words,
    ) -> Self {
        let groups = counts.len() as i32;
        let closed = counts.iter().filter(|&&n| n == 0).count() as i32;
        let open = counts.iter().sum::<usize>() as i32;
        let pitch = options.pitch();
        let mut desk = if !options.desktops || w < 400 {
            0
        } else {
            (words.desktop + 59).min(120)
        };
        let mut density = if options.height == 40 {
            Density::Short
        } else {
            Density::Full
        };
        let edge = if options.edge { 15 } else { 0 };
        let bell = if words.bell { GAP + BELL.0 + BELL.1 } else { 0 };
        let clock = |d| match d {
            Density::Full => words.time.max(words.date) + 20,
            _ => words.time + 20,
        };
        let all_signs: i32 = signs(words).map(|(_, width)| width + GAP).sum();
        let right = |d| {
            w - edge
                - END
                - clock(d)
                - match d {
                    Density::Combined => 12 + STATUS + GAP,
                    _ => 12 + all_signs - GAP + RULE + bell,
                }
        };
        let widget = |role| {
            let words = match role {
                Role::Traffic => words.speed,
                _ => words.load,
            };
            3 * LOAD + 16 + words
        };
        let shown = |role: &Role| match role {
            Role::Cpu => options.cpu,
            Role::Gpu => options.gpu,
            Role::Memory => options.memory,
            _ => options.network,
        };
        let mut widgets: Vec<_> = Role::WIDGETS.into_iter().filter(shown).collect();
        if !primary {
            widgets.clear();
        }
        // A line stands after the desktops.
        let first = |desk| if desk == 0 { END } else { END + desk + RULE };
        let edges = |desk, widgets: &[Role]| match widgets {
            [] if desk == 0 => 12,
            [] => desk + 18,
            all => first(desk) + all.iter().map(|&w| widget(w) + GAP).sum::<i32>() + 8,
        };
        // The line behind Start is 15 from its picture and from the first
        // program. Buttons with words have a ground, and it begins sooner.
        let lead = |words| match () {
            _ if !primary => 0,
            _ if groups == 0 => 44,
            _ if words => 61,
            _ => 65 - (pitch - i32::from(options.icon)) / 2,
        };
        let start = lead(options.grouping != Grouping::Always);
        // Program icons take only what the smallest buttons leave free. The
        // others stay in the panel behind the arrow.
        let least = match options.grouping {
            Grouping::Never => open + closed,
            _ => groups,
        };
        while !widgets.is_empty()
            && right(density) - 12 - edges(desk, &widgets) - start < least * pitch
        {
            widgets.pop();
        }
        let left = |desk| edges(desk, &widgets);
        let spare = right(density) - 12 - left(desk) - start - least * pitch - ARROW;
        let icons = (icons.min(MAX_ICONS) as i32).min(spare / ICON).max(0);
        let shown = icons * ICON + if icons > 0 { ARROW } else { 0 };
        let available = |d, desk| right(d) - 12 - left(desk) - start - shown;
        let minimum = if options.grouping == Grouping::Always {
            groups * pitch
        } else {
            open * 112 + closed * pitch
        };
        if desk > 0 && minimum > available(density, desk) {
            desk = 44;
        }
        let space = available(density, desk);
        let grouped = match options.grouping {
            Grouping::Always => true,
            Grouping::Never => false,
            Grouping::WhenFull => space < minimum + if was_grouped { 44 } else { 0 },
        };
        let total = if grouped { groups } else { open + closed };
        if total * pitch > space {
            density = Density::Short;
        }
        if total * pitch > available(density, desk) {
            density = Density::Combined;
        }
        if total * pitch > available(density, desk) && desk > 0 && available(density, desk) < pitch
        {
            desk = 0;
        }
        let space = available(density, desk);
        let mut result = Self {
            grouped,
            ..Self::default()
        };
        if space < if total > 0 { pitch } else { 0 } {
            let split = if primary { 44.min(w / 2) } else { 0 };
            result.add(Role::Start, 0, split);
            result.add(Role::Rest, split, w - split);
            return result;
        }
        result.add(Role::Desktops, END, desk);
        let mut x = first(desk);
        for &role in &widgets {
            result.add(role, x, widget(role));
            x += widget(role) + GAP;
        }
        if primary || total > 0 {
            let text_width = if !grouped && open > 0 {
                ((space - closed * pitch) / open).min(184)
            } else {
                0
            };
            let overflow = total * pitch > space || total > MAX_BUTTONS as i32;
            let caption = if text_width < 112 || overflow {
                pitch
            } else {
                text_width
            };
            let visible = if overflow {
                (space / pitch - 1).clamp(0, MAX_BUTTONS as i32)
            } else {
                total
            };
            result.visible = visible as usize;
            let apps = if overflow {
                (visible + 1) * pitch
            } else if grouped {
                total * pitch
            } else {
                open * caption + closed * pitch
            };
            let start = lead(!grouped && caption > pitch && counts.first() > Some(&0));
            let width = start + apps;
            let end = right(density) - 12 - shown;
            let x = ((w - width) / 2).clamp(left(desk), end - width);
            result.add(Role::Start, x, if primary { 44 } else { 0 });
            let mut cursor = x + start;
            let mut slot = 0;
            for &count in counts {
                let width = if grouped || count == 0 {
                    pitch
                } else {
                    caption
                };
                let repeats = if grouped { 1 } else { count.max(1) };
                for _ in 0..repeats {
                    if slot >= result.visible {
                        break;
                    }
                    result.add(Role::App(slot), cursor, width);
                    cursor += width;
                    slot += 1;
                }
                if slot >= result.visible {
                    break;
                }
            }
            if overflow {
                result.add(Role::More, cursor, pitch);
            }
        }
        let x = right(density);
        let x = x + 12;
        for n in 0..icons {
            let left = x - shown + n * ICON;
            result.add(Role::Icon(n as usize), left, ICON);
        }
        let clock = clock(density);
        if density == Density::Combined {
            result.add(Role::Status, x, STATUS);
            result.add(Role::Clock, x + STATUS + GAP, clock);
        } else {
            let mut x = x;
            for (role, width) in signs(words) {
                result.add(role, x, width);
                x += width + GAP;
            }
            x += RULE - GAP;
            result.add(Role::Clock, x, clock);
            if words.bell {
                result.add(Role::Notifications, x + clock + GAP, BELL.0);
            }
        }
        result.dated = density == Density::Full;
        if edge > 0 {
            result.add(Role::Edge, w - 13, 13);
        }
        result
    }

    fn add(&mut self, role: Role, left: i32, width: i32) {
        if width > 0 {
            self.slots.push(Slot { role, left, width });
        }
    }

    pub fn find(&self, role: Role) -> Option<Slot> {
        self.slots.iter().find(|s| s.role == role).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Role::*;

    /// «Стіл 1», «01:46» and «Пт, 25 гру».
    const WORDS: Words = Words {
        desktop: 32,
        time: 34,
        date: 52,
        load: 24,
        speed: 60,
        timer: 0,
        microphone: false,
        camera: false,
        bell: true,
    };

    #[test]
    fn measured_targets_and_labels() {
        let opt = Options::default();
        let layout = Layout::fit(2560, true, opt, &[1; 10], 2, false, WORDS);
        for (role, left, width) in [
            (Desktops, 6, 91),
            (Start, 1032, 44),
            (App(0), 1087, 44),
            (App(9), 1483, 44),
            (Icon(0), 2212, 38),
            (Icon(1), 2250, 38),
            (Tray, 2290, 24),
            (Language, 2318, 36),
            (Network, 2358, 30),
            (Audio, 2392, 30),
            (Clock, 2437, 72),
            (Notifications, 2513, 24),
            (Edge, 2547, 13),
        ] {
            assert_eq!(layout.find(role), Some(Slot { role, left, width }));
        }
        let never = Options {
            grouping: Grouping::Never,
            ..opt
        };
        // Without the bell everything beside it moves up to the edge.
        let quiet = Words {
            bell: false,
            ..WORDS
        };
        let quiet = Layout::fit(2560, true, opt, &[1; 10], 2, false, quiet);
        assert_eq!(quiet.find(Notifications), None);
        for role in [Icon(0), Tray, Language, Network, Audio, Clock] {
            let left = |layout: &Layout| layout.find(role).unwrap().left;
            assert_eq!(left(&quiet), left(&layout) + 30);
        }
        // Something in use stands beside the arrow and moves nothing after it.
        let busy = Words {
            timer: 24,
            microphone: true,
            camera: true,
            ..WORDS
        };
        let busy = Layout::fit(2560, true, opt, &[1; 10], 2, false, busy);
        for (role, left, width) in [
            (Tray, 2154, 24),
            (Timer, 2182, 64),
            (Microphone, 2250, 30),
            (Camera, 2284, 30),
            (Language, 2318, 36),
            (App(0), 1087, 44),
        ] {
            assert_eq!(busy.find(role), Some(Slot { role, left, width }));
        }
        // Longer words take their room from the left.
        let long = Words { date: 60, ..WORDS };
        let long = Layout::fit(2560, true, opt, &[1; 10], 2, false, long);
        assert_eq!(long.find(Audio).unwrap().left, 2384);
        assert_eq!(long.find(Clock).unwrap().width, 80);
        // Another display has the same programs without Start before them.
        let second = Layout::fit(2560, false, opt, &[1; 3], 0, false, WORDS);
        assert_eq!(second.find(App(0)).unwrap().left, (2560 - 3 * 44) / 2);
        assert_eq!((second.visible, second.find(Start)), (3, None));
        let spread = Layout::fit(2560, true, never, &[2, 1, 2], 0, false, WORDS);
        assert_eq!(spread.find(Start).unwrap().left, 789);
        for i in 0..5 {
            assert_eq!(spread.find(App(i)).unwrap().width, 184);
        }
    }

    #[test]
    fn loads_stand_after_the_desktops_and_leave_before_programs_do() {
        let opt = Options {
            cpu: true,
            gpu: true,
            ..Options::default()
        };
        let place = |opt, w, role| {
            let slot = Layout::fit(w, true, opt, &[1; 10], 0, false, WORDS).find(role);
            slot.map(|s| (s.left, s.width))
        };
        assert_eq!(place(opt, 2560, Cpu), Some((112, 64)));
        assert_eq!(place(opt, 2560, Gpu), Some((180, 64)));
        let desktops = false;
        assert_eq!(place(Options { desktops, ..opt }, 2560, Cpu), Some((6, 64)));
        assert_eq!(
            place(Options { cpu: false, ..opt }, 2560, Gpu),
            Some((112, 64))
        );
        assert_eq!(place(Options::default(), 2560, Cpu), None);
        // Ten programs of 44 fit beside both values from this width on. The
        // last one leaves first.
        assert!(place(opt, 1045, Gpu).is_some());
        assert_eq!(place(opt, 1044, Gpu), None);
        assert!(place(opt, 1044, Cpu).is_some() && place(opt, 1044, App(9)).is_some());
        assert_eq!(place(opt, 976, Cpu), None);
        let all = Options {
            memory: true,
            network: true,
            ..opt
        };
        assert_eq!(place(all, 2560, Memory), Some((248, 64)));
        assert_eq!(place(all, 2560, Traffic), Some((316, 100)));
    }

    #[test]
    fn conditional_grouping_has_a_stable_return_margin() {
        let opt = Options {
            grouping: Grouping::WhenFull,
            desktops: false,
            ..Default::default()
        };
        let width = 12 + 61 + 3 * 112 + 12 + 282;
        let counts = [2, 1];
        assert!(!Layout::fit(width, true, opt, &counts, 0, false, WORDS).grouped);
        assert!(Layout::fit(width - 1, true, opt, &counts, 0, false, WORDS).grouped);
        assert!(Layout::fit(width + 43, true, opt, &counts, 0, true, WORDS).grouped);
        assert!(!Layout::fit(width + 44, true, opt, &counts, 0, true, WORDS).grouped);
        let opt = Options {
            grouping: Grouping::Never,
            ..opt
        };
        let narrow = Layout::fit(width - 1, true, opt, &counts, 0, false, WORDS);
        assert_eq!(narrow.find(App(2)).unwrap().width, 44);
    }

    #[test]
    fn no_collision_or_second_monitor_targets_even_on_compressed_bars() {
        for width in (80..1600).step_by(7).chain([1920, 2560, 3840, 8192]) {
            for grouping in [Grouping::Always, Grouping::WhenFull, Grouping::Never] {
                for primary in [true, false] {
                    for (height, icon) in [(40, 20), (48, 24), (56, 28), (64, 32)] {
                        let opt = Options {
                            height,
                            icon,
                            grouping,
                            edge: width % 2 == 0,
                            cpu: width % 3 == 0,
                            gpu: width % 5 < 2,
                            memory: width % 4 == 0,
                            network: width % 7 < 3,
                            ..Default::default()
                        };
                        for counts in [&[][..], &[0, 0, 1, 2, 1], &[3; 12], &[5; 120]] {
                            let icons = (width / 7 % 3 * 5) as usize;
                            let layout =
                                Layout::fit(width, primary, opt, counts, icons, true, WORDS);
                            let mut end = 0;
                            for slot in &layout.slots {
                                assert!(
                                    slot.left >= end
                                        && slot.width > 0
                                        && slot.left + slot.width <= width,
                                    "width {width}, primary {primary} {opt:?} {layout:?}"
                                );
                                end = slot.left + slot.width;
                                if !primary {
                                    assert!(slot.role != Start);
                                    assert!(!Role::WIDGETS.contains(&slot.role));
                                }
                            }
                            assert_eq!(layout.find(Start).is_some(), primary);
                            if !counts.is_empty() {
                                let total = if layout.grouped {
                                    counts.len()
                                } else {
                                    counts.iter().map(|n| (*n).max(1)).sum()
                                };
                                assert_eq!(
                                    layout.visible < total,
                                    layout.find(More).is_some() || layout.find(Rest).is_some()
                                );
                            }
                            if !opt.edge {
                                assert!(layout.find(Edge).is_none())
                            }
                        }
                    }
                }
            }
        }
    }
}
