//! Why a command is grey. The words stand in its hint and are read aloud with
//! its name.
use super::*;
use crate::workspace::manager::settings::{CLEAR, PROGRAMS, RECORDING};

/// Everything that can be grey. The switches of the history say the reason in
/// their own lines.
fn commands() -> impl Iterator<Item = u16> {
    let own = [
        CHOOSE,
        EFFICIENT,
        RECHECK,
        CHECK_AGAIN,
        REVIEW,
        GO_TO_WINDOW,
        OWNER_PROPERTIES,
        END_USER,
        OPEN_LOCATION,
        handles::CHECK,
        CLEAR,
    ];
    let process = properties::PRIORITY..=properties::PARENT;
    own.into_iter().chain(ACTIONS).chain(process)
}

impl Manager {
    /// Tells a screen reader why a command cannot be used now.
    pub(in super::super) fn describe_off(&self, win: &Window) {
        for id in commands() {
            win.describe(id, self.why_off(win, id));
        }
    }

    /// Nothing for a command that works.
    pub(in super::super) fn why_off(&self, win: &Window, id: u16) -> Option<&'static str> {
        if !win.switched_off(id) {
            return None;
        }
        if let Some(page) = &self.properties {
            return page.why_off(win, id);
        }
        if let Some(section) = self.sections.shown {
            return self.section_why_off(win, section, id);
        }
        Some(match id {
            CHOOSE if self.selected.is_some() || !self.several().is_empty() => win.tr(
                "Close the file check first",
                "Спершу закрийте перевірку файла",
            ),
            EFFICIENT if self.of_group() || !self.several().is_empty() => {
                win.tr("Choose a single process", "Виберіть один процес")
            }
            CHOOSE | EFFICIENT => choose_process(win),
            RECHECK | CHECK_AGAIN => win.tr("The check is still running", "Перевірка ще триває"),
            REVIEW => win.tr(
                "Windows is asking for your permission",
                "Windows чекає на ваш дозвіл",
            ),
            GO_TO_WINDOW | OWNER_PROPERTIES | END_USER => self.user_why_off(win, id),
            _ => return None,
        })
    }

    fn user_why_off(&self, win: &Window, id: u16) -> &'static str {
        let data = self.report.as_ref().and_then(|r| r.as_ref().ok());
        match data.zip(win.selection(USERS)) {
            _ if self.checking() => win.tr("The check is still running", "Перевірка ще триває"),
            _ if self.users_gone() => win.tr("This program has closed", "Цю програму закрито"),
            None => win.tr("Choose a program first", "Спершу виберіть програму"),
            Some((data, n)) if !data.confirmed(n) => win.tr(
                "This program is not confirmed",
                "Цю програму не підтверджено",
            ),
            _ if id == GO_TO_WINDOW => win.tr(
                "This program has no window to show",
                "Ця програма не має вікна",
            ),
            _ => no_access(win),
        }
    }

    fn section_why_off(&self, win: &Window, section: Section, id: u16) -> Option<&'static str> {
        const FIRST: u16 = ACTION;
        const SECOND: u16 = ACTION + 1;
        let page = &self.sections.pages[section as usize];
        let reading = win.tr("Still reading", "Ще зчитується");
        Some(match (section, id) {
            (_, FIRST..LIST) if page.busy => win.tr(
                "The last command is still running",
                "Попередня команда ще виконується",
            ),
            (Startup, FIRST..LIST) => match page.subject() {
                Some(_) => win.tr("File not found", "Файл не знайдено"),
                None => win.tr("Choose an app first", "Спершу виберіть програму"),
            },
            (Services, FIRST..LIST) => match page.subject() {
                Some(Subject::Service(service)) => service_why_off(win, service, id - ACTION),
                _ => win.tr("Choose a service first", "Спершу виберіть службу"),
            },
            (Details, FIRST..LIST) => match self.chosen_process() {
                Some(_) => no_access(win),
                None if !self.several().is_empty() => {
                    win.tr("Choose a single process", "Виберіть один процес")
                }
                None => choose_process(win),
            },
            (Users, FIRST..LIST) if self.sections.users.is_empty() => reading,
            (Users, SECOND) => win.tr("Choose a session first", "Спершу виберіть сеанс"),
            (Users, FIRST) => match self.sections.user() {
                Some(_) => win.tr(
                    "This session is already disconnected",
                    "Цей сеанс уже від’єднано",
                ),
                None => win.tr("Choose a session first", "Спершу виберіть сеанс"),
            },
            (History, FIRST) => win.tr("The history is not read", "Історію не прочитано"),
            (Settings, CLEAR) => win.tr("There is nothing to clear", "Очищати ще нічого"),
            // A very low line has no room for the note that says it.
            (Settings, RECORDING | PROGRAMS) if win.placed(id).is_some_and(|r| r[3] < 40) => {
                match self.history.known() {
                    true => win.tr("Turn on PC history first", "Спершу ввімкніть історію ПК"),
                    false => win.tr(
                        "The history cannot be read. Clear it to start again.",
                        "Історію не вдалося прочитати. Очистьте її, щоб почати знову.",
                    ),
                }
            }
            (Sensors | System | Hardware, FIRST..LIST) => reading,
            _ => return None,
        })
    }
}

pub(in super::super) fn no_access(win: &Window) -> &'static str {
    win.tr(
        "Windows gives no access to this process",
        "Windows не дає доступу до цього процесу",
    )
}

fn choose_process(win: &Window) -> &'static str {
    win.tr("Choose a process first", "Спершу виберіть процес")
}

/// The commands of a service: start, stop and restart are 1, 2 and 3.
fn service_why_off(win: &Window, service: &Service, command: u16) -> &'static str {
    use services::State;
    let start = command == 1;
    match service.state {
        State::Changing => win.tr(
            "This service is changing its state now",
            "Служба саме змінює свій стан",
        ),
        State::Paused if start => win.tr("This service is paused", "Цю службу призупинено"),
        State::Running if start => {
            win.tr("This service is already running", "Ця служба вже працює")
        }
        State::Stopped if !start => win.tr("This service is not running", "Ця служба не працює"),
        State::Running | State::Paused if !service.can_stop => win.tr(
            "Windows does not let this service be stopped",
            "Windows не дозволяє зупинити цю службу",
        ),
        // It cannot be started, so it would not come back after a stop.
        _ => win.tr("This service is disabled", "Цю службу вимкнено"),
    }
}
