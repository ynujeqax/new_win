//! End a process, or every process of a group, after an explicit answer.
use super::*;
use crate::message::process::{self, Kind, Member, Question};

/// The process of this row as the card of a question shows it. The rest says
/// what happens to it.
pub(super) fn about<'a>(row: &'a Row, pid: u32, started: u64) -> Question<'a> {
    Question {
        title: String::new(),
        about: String::new(),
        image: row.image.as_deref(),
        name: row.label.trim(),
        window: scene::windows(pid, started)
            .into_iter()
            .next()
            .unwrap_or_default(),
        side: format!("PID {pid}"),
        members: &[],
        open: false,
        warning: ["", ""],
        kind: Kind::Danger,
        action: "",
        refuse: None,
    }
}

/// The name a program gives itself, or the one of its file.
pub(super) fn named(row: &Row) -> &str {
    match row.title.trim() {
        "" => row.label.trim(),
        title => title,
    }
}

/// What every end of a program puts at risk.
pub(super) fn loss(win: &Window) -> [&'static str; 2] {
    [
        win.tr(
            "Unsaved changes may be lost.",
            "Незбережені зміни може бути втрачено.",
        ),
        win.tr(
            "Save your work and try closing the app normally first.",
            "Збережіть роботу й спершу спробуйте закрити програму звичайно.",
        ),
    ]
}

pub(super) fn asked(win: &Window, question: &Question) -> bool {
    win.finish_page();
    process::show(win.handle, win.uk(), question)
}

/// The question before any end of a program.
pub(super) fn confirmed(win: &Window, row: &Row, members: &[Member]) -> bool {
    let Some(first) = members.first() else {
        return false;
    };
    let mut question = Question {
        title: format!("{} {}?", win.tr("End", "Завершити"), named(row)),
        about: win
            .tr(
                "Windows will force this process to close.",
                "Windows примусово закриє цей процес.",
            )
            .into(),
        warning: loss(win),
        action: win.tr("End task", "Завершити"),
        ..about(row, first.pid, first.started)
    };
    if members.len() > 1 {
        let n = members.len();
        question.about = win
            .tr(
                "Windows will force all of its processes to close.",
                "Windows примусово закриє всі її процеси.",
            )
            .into();
        // Some members have names of their own.
        let file = row.image.as_deref().and_then(|p| p.file_name()?.to_str());
        question.name = file.unwrap_or(&first.name);
        question.window.clear();
        question.side = format!("{n} {}", processes_noun(win, n));
        question.members = members;
        if members.iter().any(|m| m.pid == std::process::id()) {
            question.about = win
                .tr(
                    "Windows will force all of its processes and this window to close.",
                    "Windows примусово закриє всі її процеси та це вікно.",
                )
                .into();
        }
    }
    asked(win, &question)
}

pub(super) fn processes_noun(win: &Window, n: usize) -> &'static str {
    win.noun(
        n as u64,
        ["process", "processes"],
        ["процес", "процеси", "процесів"],
    )
}

impl Manager {
    /// The running instances behind a row, each with the name that it has.
    pub(super) fn members_of(&self, row: &Row) -> Vec<Member> {
        let file = row.image.as_ref().and_then(|p| p.file_name());
        let name = file.map(|n| n.to_string_lossy().into_owned());
        let name = name.unwrap_or_else(|| row.label.trim().to_owned());
        let all = row.key.iter().flat_map(|key| self.model.members(key));
        all.map(|(pid, started)| Member {
            name: self.model.parts.get(&pid).unwrap_or(&name).clone(),
            pid,
            started,
        })
        .collect()
    }

    pub(super) fn end_processes(&mut self, win: &Window) {
        if !self.several().is_empty() {
            return self.end_several(win);
        }
        let Some(row) = self.selected_row(win) else {
            return;
        };
        if row.key.is_none() {
            win.error(win.tr(
                "Cannot confirm this process identity or path.",
                "Не вдалося підтвердити процес або шлях.",
            ));
            return;
        }
        let members = self.members_of(row);
        if confirmed(win, row, &members) {
            self.end_members(win, &members);
        }
    }

    /// The dialog may have been open for a while. Every PID is checked against
    /// the start time that was on screen. Returns what still runs.
    pub(super) fn end_members(&mut self, win: &Window, members: &[Member]) -> Vec<String> {
        // This program goes last, as its window does after a click on the cross.
        let (own, others): (Vec<_>, Vec<_>) =
            members.iter().partition(|m| m.pid == std::process::id());
        let failed: Vec<_> = others
            .iter()
            .filter_map(|m| {
                let error = processes::terminate(m.pid, m.started).err()?;
                let why = control::reason(win, &error);
                Some(format!("{}, PID {}: {why}", m.name, m.pid))
            })
            .collect();
        if !failed.is_empty() {
            win.error(&format!(
                "{}\n\n{}",
                win.tr(
                    "Some processes are still running.",
                    "Деякі процеси далі працюють.",
                ),
                failed.join("\n")
            ));
        }
        if own.is_empty() {
            self.refresh(win);
        } else {
            win.close();
        }
        failed
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::{
        os::windows::process::CommandExt,
        process::{Child, Command, Stdio},
    };
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    /// Waits for its input to close, so it ends with the test.
    pub(in super::super) fn child() -> (Child, Member) {
        let child = Command::new(r"C:\Windows\System32\cmd.exe")
            .args(["/d", "/c", "set /p x="])
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let member = member(child.id());
        (child, member)
    }

    fn member(pid: u32) -> Member {
        Member {
            name: "cmd.exe".into(),
            pid,
            started: processes::identity(pid).unwrap().0,
        }
    }

    #[test]
    fn a_group_ends_without_complaints_about_those_that_are_gone() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        let ((mut one, first), (mut two, second)) = (child(), child());
        drop(one.stdin.take());
        one.wait()?;
        drop(one);
        assert!(m.end_members(&win, &[first, second]).is_empty());
        assert_eq!(two.wait()?.code(), Some(1));
        let closes = || win.take_events().iter().any(|e| matches!(e, Event::Close));
        assert!(!closes());

        // The window of this program closes after the others have ended.
        let (mut three, third) = child();
        let own = member(std::process::id());
        assert!(m.end_members(&win, &[own, third]).is_empty());
        assert_eq!(three.wait()?.code(), Some(1));
        assert!(closes());
        Ok(())
    }
}
