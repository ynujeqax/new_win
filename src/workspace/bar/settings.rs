use super::*;

use crate::workspace::window::Menu;
use new_win::taskbar::{Grouping, Hide};

impl Bar {
    fn submit_save(&self, write: impl FnOnce() -> std::io::Result<()> + Send + 'static) -> bool {
        let Some(ticket) = self.writers.upgrade() else {
            return false;
        };
        self.jobs.submit(move || {
            let _ticket = ticket;
            Reply::Saved(write())
        })
    }

    pub(super) fn save_options(&mut self, win: &Window, options: Options) {
        let old = win.bar_options();
        if self.saving || old == options || !options.valid() {
            return;
        }
        self.saving = self.submit_save(move || {
            let root = shell::data_dir().map_err(std::io::Error::other)?;
            Store(root).save_taskbar(old, options)?;
            tasks::notify_settings();
            Ok(())
        });
        if !self.saving {
            self.command_error(win)
        }
    }

    pub(super) fn panel_menu(&mut self, win: &Window, id: u16) -> Result<()> {
        let mut opts = win.bar_options();
        let mut menu = Menu::default();
        let tr = |en, uk| win.tr(en, uk);
        let processes = tr(
            "Task Manager\tCtrl+Shift+Esc",
            "Диспетчер завдань\tCtrl+Shift+Esc",
        );
        menu.action(1, processes).mark("\u{e9d9}");
        menu.action(2, tr("Show desktop\tWin+D", "Показати робочий стіл\tWin+D"))
            .mark("\u{e7f4}");
        menu.separator();
        menu.option(
            3,
            tr("Group windows", "Групувати вікна"),
            opts.grouping != Grouping::Never,
            !self.saving,
        )
        .mark("\u{f007}")
        .switch();
        menu.option(
            4,
            tr("Hide automatically", "Автоматично приховувати"),
            opts.hides(),
            !self.saving,
        )
        .mark("\u{f008}")
        .switch();
        menu.option(
            5,
            tr("Taskbar settings", "Параметри панелі"),
            false,
            !self.saving,
        )
        .mark("\u{e9e9}");
        match menu.show(win, id)? {
            1 => launch(win, "--processes", None),
            2 => self.perform(win, EDGE)?,
            3 => {
                opts.grouping = if opts.grouping == Grouping::Never {
                    Grouping::Always
                } else {
                    Grouping::Never
                };
                self.save_options(win, opts);
            }
            4 => {
                opts.hide = match opts.hide {
                    Hide::Never => Hide::Always,
                    _ => Hide::Never,
                };
                self.save_options(win, opts);
            }
            5 => self.settings_panel(win)?,
            _ => {}
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::TryRecvError;

    #[test]
    fn exit_waits_for_confirmed_save_but_not_for_an_idle_panel() -> Result<()> {
        let (owner, done) = channel();
        let owner = Arc::new(owner);
        let mut win = Window::isolated(Surface::Bar)?;
        let bar = Bar::build(&mut win, None, Arc::downgrade(&owner))?;
        let (release, permission) = channel();
        assert!(bar.submit_save(move || {
            permission.recv().unwrap();
            Ok(())
        }));
        drop(owner);
        assert_eq!(done.try_recv(), Err(TryRecvError::Empty));
        release.send(()).unwrap();
        assert_eq!(
            done.recv_timeout(Duration::from_secs(5)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
        assert!(!bar.submit_save(|| Ok(())));
        assert!(matches!(
            bar.jobs.inbox.recv_timeout(Duration::from_secs(5)),
            Ok(Reply::Saved(Ok(())))
        ));
        Ok(())
    }
}
