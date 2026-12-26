//! Settings of Windows in one place: the ones that people change after an
//! installation and that Windows keeps on many different pages. Every line is
//! the state of Windows itself and goes back with the same press.
use super::{foot, sections::Section, settings, *};
use crate::workspace::{
    chrome::Area,
    controls::{
        Button,
        sheet::{
            Sheet,
            setting::{EDGE, End, Setting},
        },
    },
};
use new_win::native::tweaks::Tweak;

const COUNT: usize = Tweak::ALL.len();
/// The first line is what the page gets the focus with, see `section_content`.
const FIRST: u16 = settings::LAST + 1;
const TITLES: u16 = FIRST + COUNT as u16 - 1;
pub(super) const LAST: u16 = TITLES + GROUPS.len() as u16 - 1;

type Caption = (&'static str, &'static str);

/// Two groups in each of the two columns. The number of the lines comes last.
const GROUPS: [(Caption, usize); 4] = [
    (("Look", "Вигляд"), 3),
    (("Games and input", "Ігри та введення"), 4),
    (("Windows Explorer", "Провідник Windows"), 3),
    (("Privacy", "Приватність"), 3),
];

/// What Windows says, None where it gave no answer.
pub(super) type Shown = [Option<bool>; COUNT];

/// A heading, and the space between two groups.
const HEAD: i32 = 38;
const GAP: i32 = 24;
/// Between the columns, with explanations and without.
const APART: [i32; 2] = [64, 40];
/// From this width of a line its explanation is whole.
const EXPLAINED: i32 = 440;
/// A line that has only its name is not taller, see `Setting::paint`.
const LOW: i32 = 39;

/// How the page is laid out: the width and the space of a column, the height of
/// a line, and whether the groups have their headings.
struct Plan {
    column: i32,
    apart: i32,
    step: i32,
    headed: bool,
}

fn plan(a: &Area) -> Plan {
    let columns = GROUPS.as_chunks::<2>().0;
    let most = columns.iter().map(|c| c[0].1 + c[1].1).max().unwrap_or(1) as i32;
    let wide = |apart: i32| ((a.width - 43 - apart) / 2).min(860);
    let explained = wide(APART[0]) >= EXPLAINED;
    let apart = APART[usize::from(!explained)];
    let room = (a.h - 46 - 158 - 2 * HEAD - GAP - 6) / most;
    // Low lines need the room of the headings.
    let headed = room >= if explained { 46 } else { 34 };
    let step = match headed {
        true => room.min(64),
        false => ((a.h - 46 - 140) / most).clamp(27, 64),
    };
    Plan {
        column: wide(apart),
        apart,
        step: if explained { step } else { step.min(LOW) },
        headed,
    }
}

fn id(line: usize) -> u16 {
    match line.checked_sub(1) {
        None => Section::Tweaks.list(),
        Some(n) => FIRST + n as u16,
    }
}

fn words(tweak: Tweak) -> (char, Caption, Caption) {
    match tweak {
        Tweak::DarkApps => (
            '\u{e708}',
            ("Dark apps", "Темні програми"),
            (
                "Apps that follow Windows take dark colors",
                "Програми, що зважають на Windows, стають темними",
            ),
        ),
        Tweak::Transparency => (
            '\u{e790}',
            ("Transparency", "Прозорість"),
            (
                "Menus and windows let the wallpaper through",
                "Крізь меню та вікна видно кольори шпалер",
            ),
        ),
        Tweak::Animation => (
            '\u{e768}',
            ("Animation", "Анімація"),
            (
                "Windows, menus and new_win move smoothly",
                "Вікна, меню та new_win рухаються плавно",
            ),
        ),
        Tweak::Acceleration => (
            '\u{e962}',
            ("Mouse acceleration", "Прискорення миші"),
            (
                "A fast move takes the pointer farther",
                "Швидкий рух веде вказівник далі, ніж повільний",
            ),
        ),
        Tweak::StickyKeys => (
            '\u{e765}',
            ("Sticky Keys", "Залипання клавіш"),
            (
                "Offered after five presses of Shift",
                "Windows пропонує його після п’яти натискань Shift",
            ),
        ),
        Tweak::GameMode => (
            '\u{ec4a}',
            ("Game Mode", "Ігровий режим"),
            (
                "Windows does less in the background during a game",
                "Під час гри Windows менше працює у фоні",
            ),
        ),
        Tweak::Recording => (
            '\u{e714}',
            ("Background recording", "Фоновий запис ігор"),
            (
                "Keeps the last moments of a game and slows it a little",
                "Зберігає останні миті гри й трохи її сповільнює",
            ),
        ),
        Tweak::Extensions => (
            '\u{e8a5}',
            ("File name extensions", "Розширення файлів"),
            (
                "Shows whether a file is a .pdf or an .exe",
                "Видно, чи це .pdf, чи .exe",
            ),
        ),
        Tweak::Hidden => (
            '\u{e890}',
            ("Hidden files", "Приховані файли"),
            (
                "Windows Explorer shows them paler",
                "Провідник Windows показує їх блідішими",
            ),
        ),
        Tweak::ThisPc => (
            '\u{e7f4}',
            ("Begin with This PC", "Починати з «Цей ПК»"),
            (
                "Windows Explorer opens the drives, not Home",
                "Провідник Windows відкриває диски, а не «Головну»",
            ),
        ),
        Tweak::Tips => (
            '\u{e946}',
            ("Tips and suggestions", "Поради й реклама"),
            (
                "In Start, in Settings and on the lock screen",
                "У «Пуску», параметрах і на екрані блокування",
            ),
        ),
        Tweak::AdvertisingId => (
            '\u{e8ec}',
            ("Advertising ID", "Рекламний ID"),
            (
                "Apps choose ads by what you do",
                "Програми добирають рекламу за вашими діями",
            ),
        ),
        Tweak::Tailored => (
            '\u{e77b}',
            ("Personal offers", "Персональні пропозиції"),
            (
                "Made from the diagnostic data of this PC",
                "Їх складають за діагностичними даними цього ПК",
            ),
        ),
    }
}

pub(super) fn create(win: &mut Window) -> Result<()> {
    for line in 0..COUNT {
        win.button(id(line), "")?;
    }
    for title in TITLES..=LAST {
        win.canvas(title)?;
        // Only words, no command.
        win.enable(title, false);
    }
    Ok(())
}

impl Manager {
    /// Windows can have changed them itself since the page was open.
    pub(super) fn read_tweaks(&mut self, win: &Window) {
        self.sections.tweaks = Tweak::ALL.map(|tweak| tweak.is_on().ok());
        self.show_tweaks(win);
    }

    pub(super) fn show_tweaks(&self, win: &Window) {
        let mut ends = GROUPS.iter().scan(0, |end, (_, lines)| {
            *end += lines;
            Some(*end - 1)
        });
        let ends: [usize; GROUPS.len()] = std::array::from_fn(|_| ends.next().unwrap_or(0));
        // Without the headings a column is one group.
        let headed = plan(&win.area(640)).headed;
        let end = |n| ends.iter().position(|&e| e == n);
        let last = |n| end(n).is_some_and(|group| headed || group % 2 == 1);
        for (n, on) in self.sections.tweaks.into_iter().enumerate() {
            let (icon, name, note) = words(Tweak::ALL[n]);
            let (name, mut note) = (win.tr(name.0, name.1), win.tr(note.0, note.1));
            let state = match on {
                Some(true) => win.tr(": on", ": увімкнено"),
                Some(false) => win.tr(": off", ": вимкнено"),
                None => {
                    note = win.tr("Windows did not say", "Windows не повідомила стан");
                    ""
                }
            };
            let line = Setting {
                icon,
                name: name.into(),
                note: note.into(),
                end: End::Switch(on == Some(true)),
                last: last(n),
            };
            let button = Button {
                sheet: Some(Rc::new(Sheet::Setting(line))),
                ..Default::default()
            };
            win.draw_button(id(n), &format!("{name}{state}. {note}"), button);
            win.enable(id(n), on.is_some());
        }
        for (title, ((en, uk), _)) in (TITLES..).zip(GROUPS) {
            foot::draw(win, title, win.tr(en, uk).into(), Sheet::Title);
        }
        let about = win.tr(
            "Only for your account, every line can be switched back",
            "Лише для вашого облікового запису, усе можна повернути",
        );
        foot::about(win, about);
        let later = win.tr(
            "Some open apps change only after they start again",
            "Деякі відкриті програми зміняться лише після перезапуску",
        );
        foot::say(win, later);
        self.section_actions(win, Section::Tweaks);
    }

    pub(super) fn layout_tweaks(&self, win: &Window, a: &Area) {
        let Plan {
            column,
            apart,
            step,
            headed,
        } = plan(a);
        // In line with the title of the page.
        let left = a.x + 22;
        let (mut line, mut title) = (0, TITLES);
        for (n, groups) in GROUPS.as_chunks::<2>().0.iter().enumerate() {
            let x = left + n as i32 * (column + apart);
            let mut top = if headed { 158 } else { 140 };
            for (_, lines) in groups {
                if headed {
                    win.place(title, x - 2, top, column, 32);
                    top += HEAD;
                } else {
                    win.hide(title);
                }
                title += 1;
                for _ in 0..*lines {
                    // The light under the mouse goes beyond the words.
                    win.place(id(line), x - EDGE, top, column + 2 * EDGE, step);
                    line += 1;
                    top += step;
                }
                top += if headed { GAP } else { 0 };
            }
        }
        // A line has a rule or none, as the headings come and go.
        self.show_tweaks(win);
    }

    pub(super) fn switch_tweak(&mut self, win: &Window, pressed: u16) {
        let Some(n) = (0..COUNT).find(|&n| id(n) == pressed) else {
            return;
        };
        let Some(on) = self.sections.tweaks[n] else {
            return;
        };
        if let Err(error) = Tweak::ALL[n].switch(!on) {
            let note = win.tr(
                "Windows did not accept the change.",
                "Windows не прийняла зміну.",
            );
            win.error(&format!("{note}\n\n{}", win.why(&error)));
        }
        self.read_tweaks(win);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::start::settings::Language;

    #[test]
    fn every_line_belongs_to_a_group_and_has_words_of_its_own() {
        assert_eq!(GROUPS.iter().map(|g| g.1).sum::<usize>(), COUNT);
        let mut names: Vec<_> = Tweak::ALL.map(|t| words(t).1).into();
        names.extend(Tweak::ALL.map(|t| words(t).2));
        for n in 0..names.len() {
            let same = |other: &Caption| other.0 == names[n].0 || other.1 == names[n].1;
            assert!(!names[n + 1..].iter().any(same), "{:?}", names[n]);
        }
    }

    #[test]
    fn the_lines_fit_and_what_they_say_is_whole() -> Result<()> {
        let theme = crate::theme::Theme::new(96);
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        for (w, h) in [
            (2560, 1400),
            (1584, 960),
            (1240, 760),
            (900, 620),
            (640, 420),
        ] {
            win.resize_hidden(w, h)?;
            // Only a window that is shown takes the keyboard.
            win.unhide();
            m.open_section(&win, Section::Tweaks);
            assert_eq!(win.focused(), id(0));
            let mut end = [0; 2];
            for n in 0..COUNT {
                let [x, y, width, height] = win.placed(id(n)).unwrap();
                let side = usize::from(n >= GROUPS[0].1 + GROUPS[1].1);
                assert!(y >= end[side].max(139), "{n} {w}");
                assert!(x + width <= w && y + height <= h - 46, "{n} {w}");
                end[side] = y + height;
                // The switch, its space and the mark before the words.
                let room = width - EDGE - 32 - 16 - (EDGE + 43);
                let (_, name, note) = words(Tweak::ALL[n]);
                for (font, text, shown) in
                    [(theme.medium, name, true), (theme.body, note, height >= 40)]
                {
                    for text in [text.0, text.1].into_iter().filter(|_| shown) {
                        let (wide, _) = crate::ink::measure(font, text).unwrap();
                        assert!(wide <= room, "{text}: {wide} of {room}, {w}");
                    }
                }
            }
            for title in TITLES..=LAST {
                assert_eq!(win.placed(title).is_some(), h > 420, "{title} {h}");
            }
        }
        m.open_section(&win, Section::System);
        assert!((0..COUNT).all(|n| win.placed(id(n)).is_none()));
        Ok(())
    }

    // The settings of a test are numbers that Windows never reads.
    #[test]
    fn a_press_switches_a_line_and_the_next_one_brings_it_back() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.test_language(Language::English);
        m.open_section(&win, Section::Tweaks);
        for n in 0..COUNT {
            let before = m.sections.tweaks;
            m.event(&win, Event::Button(id(n)))?;
            let changed = |k: &usize| m.sections.tweaks[*k] != before[*k];
            assert_eq!((0..COUNT).filter(changed).collect::<Vec<_>>(), [n]);
            let state = if before[n] == Some(true) {
                ": off"
            } else {
                ": on"
            };
            assert!(win.value(id(n)).contains(state), "{}", win.value(id(n)));
            m.event(&win, Event::Button(id(n)))?;
            assert_eq!(m.sections.tweaks, before);
        }
        Ok(())
    }
}
