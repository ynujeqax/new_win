//! Only one metadata request at a time. There is no queue of user actions.
use super::*;
use new_win::start::{
    names::Candidate,
    paths::{Issue, Item},
};
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

pub(super) const TIMER: usize = 23;
type Found = std::result::Result<Item, Issue>;

#[derive(Default)]
pub(super) struct Search {
    revision: u64,
    running: bool,
    found: Option<Found>,
    pending_since: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Show,
    Parent,
    Open,
    Copy,
    Diagnose,
    Manage,
}

pub(super) struct Response {
    revision: u64,
    result: Found,
    action: Option<Action>,
    source: Option<Candidate>,
}

impl Response {
    fn checked(
        revision: u64,
        item: Item,
        action: Action,
        scope: &Scope,
        source: Option<Candidate>,
    ) -> Self {
        let verified = match &source {
            Some(target) => target.verify(scope),
            None => scope.verify(&item),
        };
        Self {
            revision,
            result: verified.map(|()| item),
            action: Some(action),
            source,
        }
    }
}

impl Search {
    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn render(&self, frame: &mut Frame, menu: &Menu) {
        let pending = self
            .pending_since
            .is_some_and(|start| start.elapsed() >= Duration::from_millis(150));
        frame.path_result(menu, self.found.as_ref(), pending);
    }
}

impl Ui {
    pub(super) fn search_path(&mut self) {
        self.paths.revision = self.paths.revision.wrapping_add(1);
        self.paths.found = None;
        self.paths.pending_since = None;
        self.reset_notice();
        self.search_names();
        match self.menu.path_query() {
            None => (),
            Some(Err(issue)) => self.paths.found = Some(Err(*issue)),
            Some(Ok(_)) => {
                self.paths.pending_since = Some(Instant::now());
                unsafe {
                    SetTimer(Some(self.window.handle), TIMER, 150, None);
                }
                self.lookup_path();
            }
        }
    }

    fn lookup_path(&mut self) {
        if self.paths.running || self.closing {
            return;
        }
        let Some(Ok(query)) = self.menu.path_query().cloned() else {
            return;
        };
        let Some(scope) = self.scope.clone() else {
            if !self.saving && !self.loading {
                self.paths.found = Some(Err(Issue::Unavailable));
                self.notice = Notice::LocationsFailed;
            }
            return;
        };
        let revision = self.paths.revision;
        self.paths.running = self.worker(move || {
            Reply::Path(Response {
                revision,
                result: scope.resolve(query),
                action: None,
                source: None,
            })
        });
        if !self.paths.running {
            self.paths.found = Some(Err(Issue::Unavailable));
        }
    }

    pub(super) fn path_tick(&mut self) -> Result<()> {
        if self.paths.found.is_none()
            && let Some(start) = self.paths.pending_since
        {
            if start.elapsed() < Duration::from_millis(150) {
                return Ok(());
            }
            self.redraw()?;
        }
        unsafe {
            let _ = KillTimer(Some(self.window.handle), TIMER);
        }
        Ok(())
    }

    fn path_current(&self) -> bool {
        !self.closing
            && !self.composing
            && !self.busy()
            && !self.log.open
            && self.editor.is_none()
            && (self.menu.path_query().is_some() || self.menu.searches_names())
            && self.window.text(EDIT) == self.menu.query()
    }

    pub(super) fn path_target(&self, id: u16) -> Option<PressedTarget> {
        (matches!(
            id,
            FIRST | PRIMARY | PATH_ALT | SECONDARY | RELATED | MORE_ACTIONS
        ) && matches!(self.paths.found, Some(Ok(_))))
        .then_some(PressedTarget::Path(self.paths.revision))
    }

    pub(super) fn path_action(&mut self, id: u16) -> bool {
        if !matches!(id,FIRST..SORT | PRIMARY..=MORE_ACTIONS) {
            return false;
        }
        let (item, source) = if self.menu.path_query().is_some() {
            let Some(Ok(item)) = self.paths.found.clone() else {
                return true;
            };
            (item, None)
        } else if let Some(Slot::Name(target)) = self.slot_for(id) {
            (target.item().clone(), Some(target.clone()))
        } else {
            return false;
        };
        let action = match id {
            FIRST..SORT | PRIMARY => Action::Show,
            PATH_ALT if item.is_directory() => Action::Parent,
            PATH_ALT => Action::Open,
            SECONDARY => Action::Copy,
            RELATED => Action::Diagnose,
            MORE_ACTIONS => Action::Manage,
            _ => return false,
        };
        if !self.paths.running
            && self.path_current()
            && let Some(scope) = self.scope.clone()
            && !(action == Action::Diagnose && item.is_directory())
            && !(action == Action::Manage && !item.is_directory())
            && !(action == Action::Parent && item.path().file_name().is_none())
        {
            if source.is_some() {
                if (FIRST..SORT).contains(&id) {
                    self.menu.choose(usize::from(id - FIRST), false);
                } else {
                    self.menu.remember_selection();
                }
            }
            let revision = self.paths.revision;
            self.paths.running = self.worker(move || {
                Reply::Path(Response::checked(revision, item, action, &scope, source))
            });
            if !self.paths.running {
                if self.menu.path_query().is_some() {
                    self.paths.found = Some(Err(Issue::Unavailable));
                } else {
                    self.notice = Notice::LocationsFailed;
                }
            }
        }
        true
    }

    fn accept_path(&mut self, reply: Response) -> Option<(Action, Item)> {
        self.paths.running = false;
        if self.closing {
            return None;
        }
        if reply.revision != self.paths.revision {
            // Edits replace the pending lookup, including a clear followed by identical text.
            self.lookup_path();
            return None;
        }
        self.paths.pending_since = None;
        if let Some(source) = reply.source {
            if !self.path_current()
                || !matches!(self.menu.selected(), Some(Slot::Name(current)) if current == &source)
            {
                return None;
            }
            return match reply.result {
                Ok(item) => Some((reply.action?, item)),
                Err(_) => {
                    self.reset_names();
                    self.search_path();
                    self.notice = Notice::NameChanged;
                    None
                }
            };
        }
        if let Some(action) = reply.action
            && let Ok(item) = &reply.result
        {
            return (self.path_current() && self.paths.found.as_ref() == Some(&reply.result))
                .then(|| (action, item.clone()));
        }
        self.paths.found = Some(reply.result);
        None
    }

    pub(super) fn receive_path(&mut self, reply: Response) {
        let Some((action, item)) = self.accept_path(reply) else {
            return;
        };
        match action {
            Action::Manage => self.locations_menu(Some(item)),
            Action::Show => self.perform(move || crate::workspace::reveal(&item).is_ok()),
            Action::Parent => self.perform(move || crate::workspace::reveal_parent(&item).is_ok()),
            Action::Open => self.open_file(item),
            Action::Diagnose => self.perform(move || crate::workspace::diagnose(&item).is_ok()),
            Action::Copy => {
                let copied = item
                    .path()
                    .to_str()
                    .is_some_and(|text| crate::clipboard::copy(self.window.handle, text).is_ok());
                self.copy_result(copied);
            }
        }
    }

    fn open_file(&mut self, item: Item) {
        let Some(scope) = self.scope.clone() else {
            return;
        };
        let source = match self.menu.selected() {
            Some(Slot::Name(candidate)) if candidate.item() == &item => Some(candidate.clone()),
            _ if self.menu.path_query().is_some() => None,
            _ => return,
        };
        let revision = self.paths.revision;
        self.submit_launch(move || {
            let verified = match source {
                Some(target) => target.verify(&scope),
                None => scope.verify(&item),
            };
            let outcome = match verified {
                Ok(()) => shell::open_associated(&item),
                Err(issue) => shell::FileOpen::Unavailable(issue),
            };
            Reply::Associated(revision, outcome)
        });
    }

    pub(super) fn associated(&mut self, revision: u64, outcome: shell::FileOpen) {
        self.launching = false;
        match outcome {
            shell::FileOpen::Accepted => self.closing = true,
            _ if self.closing || self.paths.revision != revision => self.reset_notice(),
            shell::FileOpen::Cancelled => self.reset_notice(),
            shell::FileOpen::Failed => self.notice = Notice::LaunchFailed,
            shell::FileOpen::Unavailable(issue) if self.menu.path_query().is_some() => {
                // Never put buttons for a replacement under the user's pointer.
                self.paths.revision = self.paths.revision.wrapping_add(1);
                self.paths.found = Some(Err(issue));
                self.reset_notice();
            }
            shell::FileOpen::Unavailable(_) => {
                self.reset_names();
                self.search_path();
                self.notice = Notice::NameChanged;
            }
        }
    }

    pub(super) fn path_key(&mut self, key: VIRTUAL_KEY, id: u16) {
        let alternate = self.window.order.contains(&PATH_ALT);
        let last = if self.window.order.contains(&RELATED) {
            RELATED
        } else if self.window.order.contains(&MORE_ACTIONS) {
            MORE_ACTIONS
        } else {
            SECONDARY
        };
        let row = if self.window.order.contains(&FIRST) {
            FIRST
        } else {
            PRIMARY
        };
        self.next_focus = Some(if !self.window.order.contains(&PRIMARY) {
            if id == EDIT { ALL } else { EDIT }
        } else {
            match (id, key) {
                (_, VK_HOME) => row,
                (_, VK_END) => last,
                (EDIT, VK_UP) | (ALL | WEB, VK_UP) => last,
                (FIRST, VK_UP | VK_LEFT) => EDIT,
                (FIRST, _) => PRIMARY,
                (PRIMARY, VK_UP | VK_LEFT) if row == FIRST => FIRST,
                (PRIMARY, VK_UP | VK_LEFT) => EDIT,
                (PRIMARY, _) if alternate => PATH_ALT,
                (PRIMARY, _) => SECONDARY,
                (PATH_ALT, VK_UP | VK_LEFT) => PRIMARY,
                (PATH_ALT, _) => SECONDARY,
                (SECONDARY, VK_UP | VK_LEFT) if alternate => PATH_ALT,
                (SECONDARY, VK_UP | VK_LEFT) => PRIMARY,
                (SECONDARY, _) if last != SECONDARY => last,
                (RELATED | MORE_ACTIONS, VK_UP | VK_LEFT) => SECONDARY,
                (SECONDARY | RELATED | MORE_ACTIONS, _) => ALL,
                _ => row,
            }
        });
    }
}
