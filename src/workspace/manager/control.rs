//! Change how the selected process runs, or end it with everything it started.
//! Every change names its target, asks first and applies to this run only.
use super::ending::{about, asked};
use super::*;
use crate::{
    message::{
        affinity,
        process::{Kind, Member, Question},
    },
    popup,
    workspace::window::Menu,
};
use new_win::native::{
    pause,
    process_control::{self as control, Priority},
};

pub(super) fn label(win: &Window, priority: Priority) -> &'static str {
    let (en, uk) = match priority {
        Priority::Realtime => ("Realtime", "Реальний час"),
        Priority::High => ("High", "Високий"),
        Priority::AboveNormal => ("Above normal", "Підвищений"),
        Priority::Normal => ("Normal", "Звичайний"),
        Priority::BelowNormal => ("Below normal", "Знижений"),
        Priority::Low => ("Low", "Низький"),
    };
    win.tr(en, uk)
}

/// The levels, numbered from 1.
pub(super) fn priorities(win: &Window, now: Priority) -> Menu {
    let mut menu = Menu::default();
    for (n, (priority, _)) in (1..).zip(Priority::ALL) {
        let row = menu.option(n, label(win, priority), priority == now, true);
        if priority == Priority::Realtime {
            row.mark("\u{e7ba}").care();
        }
    }
    menu
}

/// A change of this kind ends with the process.
fn run_only(win: &Window) -> [&'static str; 2] {
    [
        win.tr(
            "This applies only to the current run.",
            "Зміна діє лише для цього запуску.",
        ),
        win.tr(
            "You can change it back from the process menu.",
            "Повернути можна в меню процесу.",
        ),
    ]
}

/// Ask until the answer is about the processes that are still there.
fn agreed(
    mut read: impl FnMut() -> io::Result<Vec<Member>>,
    mut ask: impl FnMut(&[Member], bool) -> bool,
) -> io::Result<Option<Vec<Member>>> {
    let mut changed = false;
    let mut members = read()?;
    loop {
        if members.is_empty() {
            return Err(io::ErrorKind::NotFound.into());
        }
        if !ask(&members, changed) {
            return Ok(None);
        }
        let now = read()?;
        if now == members {
            return Ok(Some(members));
        }
        (members, changed) = (now, true);
    }
}

impl Manager {
    /// The process on screen, by its number and start time.
    pub(super) fn target(&self, win: &Window) -> Option<(u32, u64, String)> {
        let row = self.selected_row(win)?;
        match row.key {
            Some(Key::Process(pid, started)) if row.pid == Some(pid) => {
                Some((pid, started, row.label.trim().to_owned()))
            }
            _ => None,
        }
    }

    pub(super) fn choose_priority(
        &mut self,
        win: &Window,
        show: impl FnOnce(Menu) -> Result<u16>,
    ) -> Result<()> {
        let Some((pid, started, _)) = self.target(win) else {
            return Ok(());
        };
        match control::priority(pid, started) {
            Ok(now) => {
                let mut menu = priorities(win, now);
                menu.name(win.tr("Base priority", "Базовий пріоритет"));
                menu.look(&popup::PRIORITY);
                let choice = show(menu)?;
                self.change_priority(win, choice)
            }
            Err(error) => {
                self.refused(win, &error);
                Ok(())
            }
        }
    }

    /// `choice` is a number from the menu of `priorities`.
    pub(super) fn change_priority(&mut self, win: &Window, choice: u16) -> Result<()> {
        let level = usize::from(choice).checked_sub(1);
        let Some(&(next, _)) = level.and_then(|n| Priority::ALL.get(n)) else {
            return Ok(());
        };
        let Some((pid, started, _)) = self.target(win) else {
            return Ok(());
        };
        let now = match control::priority(pid, started) {
            Ok(now) if now == next => return Ok(()),
            Ok(now) => now,
            Err(error) => {
                self.refused(win, &error);
                return Ok(());
            }
        };
        let Some(row) = self.selected_row(win) else {
            return Ok(());
        };
        let slow = matches!(next, Priority::High | Priority::Realtime);
        let question = Question {
            title: win.tr("Change the priority?", "Змінити пріоритет?").into(),
            about: format!("{} → {}", label(win, now), label(win, next)),
            warning: if slow {
                [
                    win.tr(
                        "Other programs may respond more slowly.",
                        "Інші програми можуть відповідати повільніше.",
                    ),
                    win.tr(
                        "Windows itself may become less responsive.",
                        "Сама Windows теж може відповідати повільніше.",
                    ),
                ]
            } else {
                run_only(win)
            },
            kind: if slow { Kind::Care } else { Kind::Calm },
            action: win.tr("Change", "Змінити"),
            ..about(row, pid, started)
        };
        if !asked(win, &question) {
            return Ok(());
        }
        match control::set_priority(pid, started, next) {
            Ok(applied) if applied != next => win.error(&format!(
                "{} {}",
                win.tr(
                    "Windows applied another priority:",
                    "Windows установила інший пріоритет:",
                ),
                label(win, applied)
            )),
            Ok(_) => {}
            Err(error) => self.refused(win, &error),
        }
        Ok(())
    }

    /// `ask` returns the new set, or None when the person cancels.
    pub(super) fn choose_processors(
        &mut self,
        win: &Window,
        mut ask: impl FnMut(&affinity::Question) -> Result<Option<usize>>,
    ) -> Result<()> {
        let Some((pid, started, name)) = self.target(win) else {
            return Ok(());
        };
        let process = format!("{name}   ·   PID {pid}");
        let mut changed = false;
        loop {
            let now = match control::processors(pid, started) {
                Ok(now) => now,
                Err(error) => {
                    self.refused(win, &error);
                    return Ok(());
                }
            };
            let question = affinity::Question {
                process: &process,
                own: now.0,
                all: now.1,
                changed,
            };
            let Some(next) = ask(&question)? else {
                return Ok(());
            };
            // The answer was about the set on screen.
            if control::processors(pid, started).is_ok_and(|current| current != now) {
                changed = true;
                continue;
            }
            match control::set_processors(pid, started, next) {
                Ok(applied) if applied != next => win.error(win.tr(
                    "Windows applied another set of processors.",
                    "Windows установила інший набір процесорів.",
                )),
                Ok(_) => {}
                Err(error) => self.refused(win, &error),
            }
            return Ok(());
        }
    }

    pub(super) fn toggle_efficiency(&mut self, win: &Window) {
        let Some((pid, started, _)) = self.target(win) else {
            return;
        };
        let on = match control::efficiency(pid, started) {
            Ok(on) => !on,
            Err(error) => return self.refused(win, &error),
        };
        let Some(row) = self.selected_row(win) else {
            return;
        };
        let question = if on {
            Question {
                title: win
                    .tr("Enable efficiency mode?", "Увімкнути режим ефективності?")
                    .into(),
                about: win
                    .tr(
                        "Limit the resources available to this process.",
                        "Обмежити ресурси, доступні цьому процесу.",
                    )
                    .into(),
                warning: [
                    win.tr(
                        "The app may take longer to respond.",
                        "Програма може відповідати повільніше.",
                    ),
                    win.tr(
                        "You can switch this off from the process menu.",
                        "Режим можна вимкнути в меню процесу.",
                    ),
                ],
                kind: Kind::Calm,
                action: win.tr("Enable", "Увімкнути"),
                ..about(row, pid, started)
            }
        } else {
            Question {
                title: win
                    .tr("Disable efficiency mode?", "Вимкнути режим ефективності?")
                    .into(),
                about: win
                    .tr(
                        "Give this process its usual resources back.",
                        "Повернути цьому процесу звичайні ресурси.",
                    )
                    .into(),
                warning: run_only(win),
                kind: Kind::Calm,
                action: win.tr("Disable", "Вимкнути"),
                ..about(row, pid, started)
            }
        };
        if asked(win, &question)
            && let Err(error) = control::set_efficiency(pid, started, on)
        {
            self.refused(win, &error);
        }
    }

    pub(super) fn suspend(&mut self, win: &Window) {
        let (Some((pid, started, name)), Some(row)) = (self.target(win), self.selected_row(win))
        else {
            return;
        };
        let question = Question {
            title: format!("{} {name}?", win.tr("Suspend", "Призупинити")),
            about: win
                .tr(
                    "This process will be paused until you resume it.",
                    "Процес буде призупинено, доки ви його не відновите.",
                )
                .into(),
            warning: [
                win.tr(
                    "The file may remain in use.",
                    "Файл може лишитися зайнятим.",
                ),
                win.tr(
                    "Suspending a process does not close its file handles.",
                    "Призупинення не закриває дескрипторів файлів процесу.",
                ),
            ],
            kind: Kind::Care,
            action: win.tr("Suspend", "Призупинити"),
            ..about(row, pid, started)
        };
        if asked(win, &question) {
            if let Err(error) = pause::suspend(pid, started) {
                self.refused(win, &error);
            }
            self.refresh(win);
        }
    }

    pub(super) fn resume(&mut self, win: &Window) {
        let (Some((pid, started, _)), Some(row)) = (self.target(win), self.selected_row(win))
        else {
            return;
        };
        let name = row.label.trim().to_owned();
        match pause::resume(pid, started) {
            Ok(true) => self.resumed = Some((Key::Process(pid, started), name, Instant::now())),
            Ok(false) => win.error(win.tr(
                "Windows itself holds this app in the background. It goes on when you open its window.",
                "Цю програму у фоні тримає сама Windows. Вона продовжить роботу, коли ви відкриєте її вікно.",
            )),
            Err(error) => self.refused(win, &error),
        }
        self.refresh(win);
    }

    pub(super) fn end_tree(&mut self, win: &Window) {
        let (Some((pid, started, _)), Some(row)) = (self.target(win), self.selected_row(win))
        else {
            return;
        };
        let read = || -> io::Result<Vec<Member>> {
            let tree = control::tree(&control::nodes()?, (pid, started));
            let member = |node: control::Node| Member {
                name: node.name,
                pid: node.pid,
                started: node.started,
            };
            Ok(tree.into_iter().map(member).collect())
        };
        let ask = |members: &[Member], changed: bool| {
            let name = ending::named(row);
            let below = members.len() - 1;
            let mut question = Question {
                title: win
                    .tr("End the process tree?", "Завершити дерево процесів?")
                    .into(),
                about: win
                    .tr(
                        "This process has not started any others.",
                        "Цей процес не запускав інших.",
                    )
                    .into(),
                warning: ending::loss(win),
                action: win.tr("End process tree", "Завершити дерево"),
                ..about(row, pid, started)
            };
            if below > 0 {
                let children = win.noun(
                    below as u64,
                    ["child process", "child processes"],
                    ["дочірній процес", "дочірні процеси", "дочірніх процесів"],
                );
                question.about = format!(
                    "{} {name} {} {below} {children}.",
                    win.tr("This will stop", "Буде завершено"),
                    win.tr("and", "і ще"),
                );
                question.members = members;
            }
            if changed {
                question.open = below > 0;
                question.warning = [
                    win.tr(
                        "The set of processes has changed.",
                        "Склад процесів змінився.",
                    ),
                    win.tr(
                        "Nothing was ended. Check the list again.",
                        "Нічого не завершено. Перевірте перелік ще раз.",
                    ),
                ];
            }
            asked(win, &question)
        };
        match agreed(read, ask) {
            Ok(Some(members)) => drop(self.end_members(win, &members)),
            Ok(None) => {}
            Err(error) => self.refused(win, &error),
        }
    }

    /// Nothing is left to say about a process that has ended: its row goes away.
    pub(super) fn refused(&mut self, win: &Window, error: &io::Error) {
        if error.kind() == io::ErrorKind::NotFound {
            return self.refresh(win);
        }
        win.error(&format!(
            "{}\n\n{}",
            win.tr(
                "This did not work for the process.",
                "Для цього процесу дія не вдалася.",
            ),
            reason(win, error)
        ));
    }
}

/// Why a process that still runs stays as it was.
pub(super) fn reason(win: &Window, error: &io::Error) -> String {
    let text = if sections::denied(error) {
        win.tr(
            "Windows protects it, or it runs with administrator rights.",
            "Цей процес захищено системою Windows, або він працює з правами адміністратора.",
        )
    } else if error.kind() == io::ErrorKind::Unsupported {
        win.tr(
            "Windows or this program cannot work without it.",
            "Без нього не працюватиме Windows або ця програма.",
        )
    } else {
        return error.to_string();
    };
    text.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    #[test]
    fn a_changed_tree_is_asked_about_again() {
        let set = |pids: &[u32]| -> Vec<Member> {
            let member = |&pid| Member {
                name: format!("{pid}.exe"),
                pid,
                started: 1,
            };
            pids.iter().map(member).collect()
        };
        // A child starts while the question is open, and later one ends.
        let mut sets = vec![set(&[1, 2]), set(&[1, 2]), set(&[1, 2, 3]), set(&[1])];
        let mut asked = Vec::new();
        let found = agreed(
            || Ok(sets.pop().unwrap()),
            |members, changed| {
                asked.push((members.len(), changed));
                true
            },
        );
        assert_eq!(found.unwrap(), Some(set(&[1, 2])));
        assert_eq!(asked, [(1, false), (3, true), (2, true)]);

        // Nothing is left to end, or the person cancels.
        let mut sets = vec![Vec::new(), set(&[1])];
        assert!(agreed(|| Ok(sets.pop().unwrap()), |_, _| true).is_err());
        assert_eq!(agreed(|| Ok(set(&[1])), |_, _| false).unwrap(), None);
    }

    #[test]
    fn processors_are_asked_again_after_a_change_from_outside() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.layout(&win);
        // Waits for its input to close, so it ends with the test.
        let mut child = Command::new(r"C:\Windows\System32\cmd.exe")
            .args(["/d", "/c", "set /p x="])
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let (started, image) = processes::identity(pid).unwrap();
        m.model.update(Sample {
            rows: vec![processes::Process {
                pid,
                started: Some(started),
                name: "cmd.exe".into(),
                image,
                cpu_ticks: None,
                working_set: None,
                handles: None,
                bytes: None,
                efficient: false,
                threads: 1,
            }],
            at: Instant::now(),
            graphics: Default::default(),
            system: Default::default(),
        });
        m.selected = m.model.rows[0].key.clone();
        m.render(&win, true);
        let own = || control::processors(pid, started).unwrap().0;
        let before = own();
        m.choose_processors(&win, |_| Ok(None)).unwrap();
        assert_eq!(own(), before);
        let mut asked = Vec::new();
        m.choose_processors(&win, |q| {
            asked.push((q.own, q.changed));
            if !q.changed {
                control::set_processors(pid, started, 1).unwrap();
            }
            Ok(Some(2))
        })
        .unwrap();
        assert_eq!(asked, [(before, false), (1, true)]);
        assert_eq!(own(), 2);
        drop(child.stdin.take());
        child.wait().unwrap();
        Ok(())
    }
}
