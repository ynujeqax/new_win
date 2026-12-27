//! What the failures of a month can mean, and what helps then. The log only has
//! codes and names, so this is a guess and says so.
use super::*;
use new_win::native::failures::{Failure, Kind, MemoryCheck};

type Words = (&'static str, &'static str);

/// The likeliest reason, from the surest sign to the vaguest one.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reason {
    BadMemory,
    Processor,
    /// Windows stopped with codes that have nothing in common.
    Mixed,
    Memory,
    Graphics,
    Driver,
    System,
    Unknown,
    Power,
    /// Several programs without anything in common.
    Programs,
    Program,
}

/// A saved copy of the memory adds a bit to the code.
fn plain(code: u32) -> u32 {
    code & 0x0fff_ffff
}

/// What Windows saw when it stopped, by the code on the blue screen.
fn seen(code: u32) -> Option<(Reason, Words)> {
    let foreign = (
        "a driver used memory that was not its own",
        "драйвер звернувся до чужої пам’яті",
    );
    let part = (
        "a driver or a part of Windows made a mistake",
        "помилився драйвер або частина Windows",
    );
    Some(match plain(code) {
        0x0a | 0xd1 => (Reason::Driver, foreign),
        0x1e | 0x3b | 0x7e => (Reason::Driver, part),
        0x1a => (
            Reason::Memory,
            (
                "the records about memory were damaged",
                "записи про пам’ять були пошкоджені",
            ),
        ),
        0x50 => (
            Reason::Memory,
            (
                "Windows looked for data in memory and it was not there",
                "Windows шукала дані в пам’яті, а їх там не було",
            ),
        ),
        0x9f => (
            Reason::Driver,
            (
                "a driver did not manage to sleep or wake up",
                "драйвер не зміг заснути або прокинутися",
            ),
        ),
        0xef => (
            Reason::System,
            (
                "a main process of Windows ended",
                "закрився один із головних процесів Windows",
            ),
        ),
        0x116 => (
            Reason::Graphics,
            (
                "the graphics card stopped answering",
                "відеокарта перестала відповідати",
            ),
        ),
        0x124 => (
            Reason::Processor,
            (
                "the hardware itself reported an error",
                "саме обладнання повідомило про помилку",
            ),
        ),
        0x133 => (
            Reason::Driver,
            ("a driver worked for too long", "драйвер працював задовго"),
        ),
        0x139 => (
            Reason::Driver,
            (
                "a check found damaged data",
                "перевірка знайшла пошкоджені дані",
            ),
        ),
        _ => return None,
    })
}

/// The codes of the blue screens, the latest first, each of them once.
fn codes(failures: &[Failure]) -> Vec<u32> {
    let mut codes = Vec::new();
    for failure in failures.iter().rev() {
        if let Kind::BlueScreen(code) = failure.kind
            && !codes.contains(&code)
        {
            codes.push(code);
        }
    }
    codes
}

fn programs(failures: &[Failure]) -> usize {
    let mut names: Vec<_> = failures
        .iter()
        .filter_map(|failure| match &failure.kind {
            Kind::Crash(name) | Kind::Hang(name) => Some(name.to_lowercase()),
            _ => None,
        })
        .collect();
    names.sort();
    names.dedup();
    names.len()
}

fn reason(failures: &[Failure], check: Option<MemoryCheck>) -> Option<Reason> {
    let codes = codes(failures);
    let reasons: Vec<_> = codes
        .iter()
        .map(|code| seen(*code).map_or(Reason::Unknown, |s| s.0))
        .collect();
    let of = |reason| reasons.contains(&reason).then_some(reason);
    let programs = programs(failures);
    check
        .filter(|check| !check.good)
        .map(|_| Reason::BadMemory)
        .or(of(Reason::Processor))
        .or((codes.len() > 1).then_some(Reason::Mixed))
        .or(reasons.first().copied())
        .or(failures.iter().any(Failure::stops).then_some(Reason::Power))
        .or((programs > 2).then_some(Reason::Programs))
        .or((programs > 0).then_some(Reason::Program))
}

impl Reason {
    /// What it looks like, and what to do first.
    fn advice(self) -> [Words; 2] {
        match self {
            Self::BadMemory => [
                (
                    "The check of the memory found errors",
                    "Перевірка пам’яті знайшла помилки",
                ),
                (
                    "Turn off EXPO or XMP in the BIOS. If it stays so, replace the memory.",
                    "Вимкніть EXPO або XMP у BIOS. Якщо не допоможе, замініть пам’ять.",
                ),
            ],
            Self::Processor => [
                (
                    "It looks like the processor or its power",
                    "Схоже на процесор або його живлення",
                ),
                (
                    "Undo overclocking in the BIOS and look at the cooling.",
                    "Скасуйте розгін у BIOS і перевірте охолодження.",
                ),
            ],
            Self::Mixed => [
                (
                    "Different blue screens are often a sign of unstable memory",
                    "Різні сині екрани часто є ознакою нестабільної пам’яті",
                ),
                (
                    "Turn off EXPO or XMP in the BIOS for a while and check the memory.",
                    "Тимчасово вимкніть EXPO або XMP у BIOS і перевірте пам’ять.",
                ),
            ],
            Self::Memory => [
                (
                    "It looks like the memory or a driver",
                    "Схоже на пам’ять або драйвер",
                ),
                (
                    "Check the memory first, then update the drivers.",
                    "Спершу перевірте пам’ять, потім оновіть драйвери.",
                ),
            ],
            Self::Graphics => [
                (
                    "It looks like the driver of the graphics card",
                    "Схоже на драйвер відеокарти",
                ),
                (
                    "Install another version of it, a newer or the previous one.",
                    "Установіть іншу його версію, новішу або попередню.",
                ),
            ],
            Self::Driver => [
                ("It looks like a driver", "Схоже на драйвер"),
                (
                    "Update the one that changed before the first failure.",
                    "Оновіть той, що змінився перед першим збоєм.",
                ),
            ],
            Self::System => [
                (
                    "It looks like the drive or the files of Windows",
                    "Схоже на диск або файли Windows",
                ),
                (
                    "Look at the health of the disk on the Storage page.",
                    "Гляньте на стан диска на сторінці «Накопичувачі».",
                ),
            ],
            Self::Unknown => [
                ("This code is a rare one", "Цей код трапляється рідко"),
                (
                    "A search for it on the web can tell the reason.",
                    "Пошук за ним в інтернеті може підказати причину.",
                ),
            ],
            Self::Power => [
                (
                    "The power was gone, or the PC froze",
                    "Зникло живлення або ПК завис",
                ),
                (
                    "If nobody cut the power, check the power supply and the cooling.",
                    "Якщо світло не зникало, перевірте блок живлення й охолодження.",
                ),
            ],
            Self::Programs => [
                (
                    "Several programs fail, Windows does not",
                    "Збої мають кілька програм, а Windows ні",
                ),
                (
                    "Update them. If that does not help, check the memory.",
                    "Оновіть їх. Якщо не допоможе, перевірте пам’ять.",
                ),
            ],
            Self::Program => [
                (
                    "This is about the program, not about Windows",
                    "Річ у самій програмі, а не у Windows",
                ),
                (
                    "Update it or install it again.",
                    "Оновіть її або встановіть знову.",
                ),
            ],
        }
    }

    /// Whether the check of Windows can tell more.
    fn asks_memory(self) -> bool {
        matches!(self, Self::Mixed | Self::Memory | Self::Programs)
    }
}

/// What the window says.
#[derive(Debug, PartialEq)]
pub(super) struct Meaning {
    pub body: String,
    pub note: String,
    /// The memory should be checked.
    pub memory: bool,
}

pub(super) fn meaning(
    win: &Window,
    failures: &[Failure],
    check: Option<MemoryCheck>,
) -> Option<Meaning> {
    let reason = reason(failures, check)?;
    let tr = |(en, uk): Words| win.tr(en, uk);
    let mut lines: Vec<String> = codes(failures)
        .into_iter()
        .filter_map(|code| Some(format!("0x{:X}: {}.", plain(code), tr(seen(code)?.1))))
        .collect();
    let stops = failures.iter().filter(|f| f.kind == Kind::Stopped).count() as u64;
    if stops > 0 {
        let times = match stops {
            1 => String::new(),
            n => format!(
                ", {n}\u{a0}{}",
                win.noun(n, ["times", "times"], ["раз", "рази", "разів"])
            ),
        };
        lines.push(match win.uk() {
            true => format!(
                "Неочікуване вимкнення{times}: зникло світло, хтось тримав кнопку або ПК завис. Windows цього не розрізняє."
            ),
            false => format!(
                "Unexpected shutdown{times}: the power was cut, somebody held the button, or the PC froze. Windows cannot tell which."
            ),
        });
    }
    if let Some(check) = check.filter(|check| check.good) {
        let day = system::moment(win, check.at);
        lines.push(match win.uk() {
            true => format!(
                "Перевірка пам’яті ({day}) помилок не знайшла, але рідкісні може пропустити."
            ),
            false => {
                format!(
                    "The check of the memory ({day}) found no errors, but it can miss rare ones."
                )
            }
        });
    }
    lines.push(
        win.tr(
            "This is a guess from the log of Windows and not a proof.",
            "Це припущення за журналом Windows, а не доказ.",
        )
        .into(),
    );
    let [what, help] = reason.advice().map(tr);
    Some(Meaning {
        body: lines.join("\n"),
        note: format!("{what}\n{help}"),
        memory: reason.asks_memory(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(kinds: &[Kind]) -> Vec<Failure> {
        let failure = |(n, kind): (usize, &Kind)| Failure {
            kind: kind.clone(),
            at: 1_798_000_000.0 + n as f64 * 86_400.0,
            until: None,
        };
        kinds.iter().enumerate().map(failure).collect()
    }

    #[test]
    fn the_surest_sign_names_the_reason() {
        use Kind::*;
        let crash = |name: &str| Crash(name.into());
        for (kinds, wanted) in [
            (vec![], None),
            (
                vec![BlueScreen(0x3b), BlueScreen(0x50)],
                Some(Reason::Mixed),
            ),
            (
                vec![BlueScreen(0x50), BlueScreen(0x50)],
                Some(Reason::Memory),
            ),
            (
                vec![BlueScreen(0x124), BlueScreen(0x50), Stopped],
                Some(Reason::Processor),
            ),
            (vec![BlueScreen(0x1000_007e), Stopped], Some(Reason::Driver)),
            (
                vec![BlueScreen(0x77), crash("a.exe")],
                Some(Reason::Unknown),
            ),
            (vec![Stopped, crash("a.exe")], Some(Reason::Power)),
            (
                vec![crash("a.exe"), Hang("A.exe".into())],
                Some(Reason::Program),
            ),
            (
                vec![crash("a.exe"), crash("b.exe"), crash("c.exe")],
                Some(Reason::Programs),
            ),
        ] {
            assert_eq!(reason(&at(&kinds), None), wanted, "{kinds:?}");
        }
        let check = |good| Some(MemoryCheck { at: 0.0, good });
        let screens = at(&[BlueScreen(0x3b), BlueScreen(0x50)]);
        assert_eq!(reason(&screens, check(false)), Some(Reason::BadMemory));
        assert_eq!(reason(&screens, check(true)), Some(Reason::Mixed));
    }

    #[test]
    fn every_code_is_told_once_and_the_check_of_the_memory_too() -> Result<()> {
        use Kind::*;
        let win = Window::isolated(Surface::Manager)?;
        let kinds = [
            BlueScreen(0x3b),
            Stopped,
            BlueScreen(0x50),
            BlueScreen(0x50),
            Stopped,
        ];
        let check = MemoryCheck {
            at: 1_798_400_000.0,
            good: true,
        };
        let told = meaning(&win, &at(&kinds), Some(check)).unwrap();
        let lines: Vec<_> = told.body.lines().collect();
        assert!(lines[0].starts_with("0x50: ") && lines[1].starts_with("0x3B: "));
        assert!(lines[2].starts_with("Unexpected shutdown, 2\u{a0}times: "));
        assert!(lines[3].contains("found no errors") && lines.len() == 5);
        assert!(told.memory && told.note.lines().count() == 2);
        assert_eq!(meaning(&win, &[], None), None);
        Ok(())
    }
}
