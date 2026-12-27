//! The link of the settings that looks for a newer new_win.
use super::{sections::Section, *};
use new_win::native::{release, shell};

#[derive(Default)]
pub(super) enum News {
    #[default]
    Unasked,
    Asked,
    Newest,
    /// How much of a hundred is here.
    Loading(u64),
    Failed(String),
}

impl News {
    pub(super) fn words(&self, win: &Window) -> Option<String> {
        Some(match self {
            Self::Unasked => return None,
            Self::Asked => win.tr("Asking GitHub…", "Запитую GitHub…").into(),
            Self::Newest => win
                .tr("This is the newest version", "Це найновіша версія")
                .into(),
            Self::Loading(part) => {
                let part = win.percent(part);
                format!("{} {part}", win.tr("Downloading", "Завантаження"))
            }
            Self::Failed(why) => why.clone(),
        })
    }
}

impl Manager {
    pub(super) fn turn_news(&mut self, win: &Window, news: News) {
        self.settings.news = news;
        if self.sections.shown == Some(Section::Settings) {
            self.show_settings(win);
        }
    }

    pub(super) fn ask_release(&mut self, win: &Window) {
        // The link stays where it is, so that the keyboard stays there too.
        if matches!(self.settings.news, News::Asked | News::Loading(_)) {
            return;
        }
        let asked = self.jobs.submit(|| Reply::Release(release::newer()));
        if asked {
            self.turn_news(win, News::Asked);
        }
    }

    fn release_failed(&mut self, win: &Window, error: &io::Error) {
        let why = if release::offline(error) {
            win.tr("No connection to GitHub", "Немає зв’язку з GitHub")
                .into()
        } else if error.kind() == io::ErrorKind::InvalidData {
            win.tr(
                "GitHub sent something else, nothing has changed",
                "GitHub надіслав щось інше, нічого не змінено",
            )
            .into()
        } else {
            win.why(error)
        };
        self.turn_news(win, News::Failed(why));
    }

    pub(super) fn release_found(
        &mut self,
        win: &Window,
        found: io::Result<Option<release::Release>>,
    ) {
        let found = match found {
            Ok(Some(found)) => found,
            Ok(None) => return self.turn_news(win, News::Newest),
            Err(error) => return self.release_failed(win, &error),
        };
        self.turn_news(win, News::Unasked);
        let title = format!("new_win {}", found.number);
        // A copy that was not installed has nobody who could renew it.
        let Some(setup) = found.setup.filter(|_| release::renewable()) else {
            let text = win.tr(
                "This version is out. Open its page on GitHub?",
                "Ця версія вже вийшла. Відкрити її сторінку на GitHub?",
            );
            let action = win.tr("Open the page", "Відкрити сторінку");
            if win.confirm_action(&format!("{title}\n\n{text}"), action, false)
                && let Err(error) = shell::open_uri(release::PAGE)
            {
                win.error(&error.message());
            }
            return;
        };
        let size = performance::size(win, setup.size as f64);
        let text = if win.uk() {
            format!(
                "{title}\n\nЦя версія вже вийшла. Завантажити з GitHub її інсталятор ({size}) і відкрити? Він закриє new_win, оновить її та збереже ваші налаштування."
            )
        } else {
            format!(
                "{title}\n\nThis version is out. Download its installer ({size}) from GitHub and open it? It closes new_win, updates it and keeps your settings."
            )
        };
        if !win.confirm_action(&text, win.tr("Download", "Завантажити"), false) {
            return;
        }
        let send = self.jobs.sender();
        let load = move || Reply::Installer(setup.load(|part| send(Reply::Loaded(part))));
        if self.jobs.submit(load) {
            self.turn_news(win, News::Loading(0));
        }
    }

    pub(super) fn installer_came(&mut self, win: &Window, came: io::Result<release::Installer>) {
        match came.and_then(|installer| installer.start()) {
            Ok(()) => self.turn_news(win, News::Unasked),
            Err(error) => self.release_failed(win, &error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_foot_tells_what_became_of_the_question() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Section::Settings);
        let version = win.value(DETAIL);
        assert!(version.ends_with(env!("CARGO_PKG_VERSION")));
        let says = |m: &mut Manager, reply| {
            m.receive(&win, reply);
            assert!(win.placed(settings::LINK).is_some());
            win.value(DETAIL).replace(&version, "")
        };
        assert!(says(&mut m, Reply::Release(Ok(None))).contains("newest"));
        assert!(says(&mut m, Reply::Loaded(42)).contains("42%"));
        // A second press during the work changes nothing.
        m.event(&win, Event::Button(settings::LINK))?;
        assert!(win.value(DETAIL).contains("42%"));
        let wrong = io::ErrorKind::InvalidData.into();
        assert!(says(&mut m, Reply::Installer(Err(wrong))).contains("nothing has changed"));
        // 12007: the name of the site leads nowhere.
        let alone = io::Error::from_raw_os_error(12007);
        assert!(says(&mut m, Reply::Release(Err(alone))).contains("No connection"));
        // Nobody agreed, so nothing is loaded.
        let release = release::Release {
            number: "99.0.0".into(),
            setup: None,
        };
        assert_eq!(says(&mut m, Reply::Release(Ok(Some(release)))), "");
        Ok(())
    }
}
