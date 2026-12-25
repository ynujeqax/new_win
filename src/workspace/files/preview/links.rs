//! A collection row is only a reference. Its original location is known
//! even if Windows cannot supply verified attributes for the item.
use super::*;
use new_win::start::paths::Issue;
use std::fs::Metadata;

pub(crate) type Attributes = std::result::Result<Metadata, Issue>;

pub(crate) struct LinkProperties {
    pub(super) token: Token,
    pub(super) item: Item,
    pub(super) result: Option<Attributes>,
}

impl LinkProperties {
    pub(super) fn new(item: Item) -> Self {
        Self {
            token: Token::default(),
            item,
            result: None,
        }
    }
}

/// Why nothing else is known about the item.
pub(super) fn reason(win: &Window, issue: &Issue) -> &'static str {
    match issue {
        Issue::Changed => win.tr(
            "The original item has changed",
            "Початковий об’єкт змінився",
        ),
        Issue::Denied => win.tr("Access denied", "Немає доступу"),
        _ => win.tr("Original item unavailable", "Початковий об’єкт недоступний"),
    }
}

impl Files {
    pub(super) fn request_properties(&mut self, win: &Window) {
        let Some(Preview::Link(properties)) = &mut self.preview else {
            return;
        };
        if properties.result.is_some() {
            return;
        }
        let token = properties.token.clone();
        let item = properties.item.clone();
        if self.jobs.submit(move || {
            let data = if cancelled(&token) {
                Err(Issue::Unavailable)
            } else {
                item.metadata()
            };
            Reply::LinkProperties(token, data)
        }) {
            self.preview_job = Some(properties.token.clone());
        } else {
            properties.result = Some(Err(Issue::Unavailable));
            self.detail(win);
        }
    }

    pub(crate) fn show_properties(&mut self, win: &Window, token: Token, result: Attributes) {
        if self.finish_preview_job(win, &token)
            && let Some(Preview::Link(properties)) = &mut self.preview
        {
            properties.result = Some(result);
            self.detail(win);
        }
    }
}
