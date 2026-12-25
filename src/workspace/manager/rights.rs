//! What Windows does not say without administrator rights. They are asked for
//! only by the button of the user, for one check of one file. Whatever the
//! answer is, the known results stay.
use super::{look::Instance, *};
use crate::message::process::{Kind, Question};
use new_win::native::file_use::rights as elevated;
use windows::Win32::System::RestartManager::RmRebootReasonPermissionDenied;

#[derive(Default)]
pub(super) enum Rights {
    #[default]
    Unasked,
    Waiting,
    Refused,
    Failed(String),
}

pub(super) type Answer = (Box<Inspection>, Vec<(Instance, u32)>);

fn read(owner: usize, path: &Path) -> io::Result<Answer> {
    let found = elevated::ask(owner, path)?;
    let users = found.report.users.iter().zip(&found.access);
    let access = users.filter_map(|(u, mask)| Some(((u.pid, u.started), (*mask)?)));
    let access = access.collect();
    let mut data = Inspection::check((found.file, found.report));
    data.approved = true;
    Ok((data.into(), access))
}

impl Inspection {
    /// Administrator rights may tell more.
    pub(super) fn limited(&self) -> bool {
        let denied = RmRebootReasonPermissionDenied.0 as u32;
        !self.approved && self.report.reboot_reasons & denied != 0
    }
}

impl Manager {
    pub(super) fn limited(&self) -> bool {
        matches!(&self.report, Some(Ok(data)) if data.limited())
    }

    pub(super) fn review_rights(&mut self, win: &Window) {
        if !self.limited() || matches!(self.rights, Rights::Waiting) {
            return;
        }
        let question = Question {
            title: win.tr("Review permissions", "Перевірити дозволи").into(),
            about: win
                .tr(
                    "Details for some processes are restricted.",
                    "Відомості про деякі процеси обмежені.",
                )
                .into(),
            image: None,
            name: "",
            window: String::new(),
            side: win
                .tr(
                    "Administrator approval may reveal more information.",
                    "Дозвіл адміністратора може відкрити більше відомостей.",
                )
                .into(),
            members: &[],
            open: false,
            warning: [
                win.tr(
                    "The result can still be incomplete.",
                    "Результат усе одно може бути неповним.",
                ),
                win.tr(
                    "Protected processes may stay hidden. No app will be closed.",
                    "Захищені процеси може бути не видно. Нічого не закриється.",
                ),
            ],
            kind: Kind::Calm,
            action: win.tr("Request access…", "Запросити доступ…"),
            refuse: Some(win.tr("Keep current access", "Залишити поточні права")),
        };
        if !ending::asked(win, &question) {
            return;
        }
        let Some(file) = &self.file else { return };
        let (file, generation) = (file.path().to_owned(), self.generation);
        let owner = win.handle.0 as usize;
        let asked = self
            .jobs
            .submit(move || Reply::Rights(generation, read(owner, &file)));
        if asked {
            self.rights = Rights::Waiting;
            // The button waits as well.
            win.focus(self.file_content(win));
            self.layout(win);
        }
    }

    pub(super) fn rights_answered(
        &mut self,
        win: &Window,
        generation: u64,
        answer: io::Result<Answer>,
    ) {
        // Another file, or a new check of the same one.
        if generation != self.generation || !self.file_page {
            return;
        }
        let Some(Ok(old)) = &mut self.report else {
            return;
        };
        self.rights = match answer {
            Ok((mut data, access)) if data.file == old.file => {
                data.item = old.item.take();
                self.pending_user = win.selection(USERS).and_then(|n| old.key(n));
                let access = access.into_iter().map(|(user, mask)| (user, Some(mask)));
                self.look.access.extend(access);
                self.rights = Rights::Unasked;
                return self.receive_report(win, Ok(*data));
            }
            Ok(_) => Rights::Failed(
                win.tr(
                    "The file has changed. Check it again.",
                    "Файл змінився. Перевірте його знову.",
                )
                .into(),
            ),
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Rights::Refused,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => Rights::Failed(
                win.tr(
                    "The check with administrator rights did not succeed.",
                    "Перевірка з правами адміністратора не вдалася.",
                )
                .into(),
            ),
            Err(error) => Rights::Failed(error.to_string()),
        };
        self.layout(win);
    }

    /// Why the list may miss something, beside the button of this page.
    pub(super) fn rights_note(&self, win: &Window) -> String {
        match &self.rights {
            Rights::Waiting => win
                .tr(
                    "Windows is asking for administrator approval. The known results stay here.",
                    "Windows запитує дозвіл адміністратора. Відомі результати лишаються тут.",
                )
                .into(),
            Rights::Refused => win
                .tr(
                    "No approval was given. The known results stay, but the list may be incomplete.",
                    "Дозволу не надано. Відомі результати збережено, але перелік може бути неповним.",
                )
                .into(),
            Rights::Failed(why) => {
                let kept = win.tr("The known results stay.", "Відомі результати збережено.");
                format!("{why} {kept}")
            }
            Rights::Unasked => win
                .tr(
                    "The process list may be incomplete. Some information requires higher permissions. No app was closed.",
                    "Перелік може бути неповним. Частина відомостей потребує вищих прав. Програми не закрито.",
                )
                .into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_results_stay_until_a_better_answer_comes() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1584, 960)?;
        let mut m = Manager::new(&mut win)?;
        m.reading = true;
        m.file = Some(Request::Path(r"C:\Fixture\checked.txt".into()));
        m.switch(&win, true);
        let limited = |empty: bool| {
            let mut data = inspection::tests::two_users(false);
            data.report.reboot_reasons = 1;
            if empty {
                data.report.users.clear();
                data.verified.clear();
            }
            data
        };
        m.receive_report(&win, Ok(limited(true)));
        assert!(win.tab_stop(REVIEW) && win.placed(USERS).is_none());
        assert!(win.value(FILE_NOTE).contains("higher permissions"));

        m.report = Some(Ok(limited(false)));
        m.show_report(&win, Some(1));
        m.user_detail(&win);
        assert_eq!(win.value(USERS_TITLE), "Partial results");
        assert_eq!(win.placed(REVIEW), Some([1242, 841, 240, 34]));
        assert!(win.placed(GO_TO_WINDOW).is_none());
        // Tests get no for an answer, so nothing is asked.
        m.event(&win, Event::Button(REVIEW))?;
        assert!(matches!(m.rights, Rights::Unasked));

        m.rights = Rights::Waiting;
        m.layout(&win);
        assert!(!win.tab_stop(REVIEW));
        let refusal = || Err(io::ErrorKind::PermissionDenied.into());
        m.rights_answered(&win, m.generation + 1, refusal());
        assert!(matches!(m.rights, Rights::Waiting), "not about this check");
        m.rights_answered(&win, m.generation, refusal());
        assert!(win.tab_stop(REVIEW) && win.value(FILE_NOTE).starts_with("No approval"));
        assert_eq!(win.selection(USERS), Some(1));

        let mut other = limited(false);
        other.file.VolumeSerialNumber += 1;
        m.rights_answered(&win, m.generation, Ok((other.into(), Vec::new())));
        assert!(win.value(FILE_NOTE).starts_with("The file has changed"));
        assert!(m.limited());

        let mut data = limited(false);
        data.approved = true;
        let me = data.instance(1).unwrap();
        let answer = (data.into(), vec![(me, 1)]);
        m.rights_answered(&win, m.generation, Ok(answer));
        assert!(win.placed(REVIEW).is_none() && win.placed(GO_TO_WINDOW).is_some());
        assert!(
            win.value(FILE_NOTE)
                .starts_with("Checked with administrator")
        );
        assert!(win.value(USER_FACTS).ends_with("Access: Read"));
        assert_eq!(win.selection(USERS), Some(1));
        Ok(())
    }
}
