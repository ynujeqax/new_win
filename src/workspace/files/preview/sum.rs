//! Two commands of the card for a file that was downloaded: its checksum, and
//! the end of the warnings of Windows about it.
use super::*;
use crate::{
    theme::size,
    workspace::{
        chrome::Face,
        controls::sheet::properties::{Fact, Group},
    },
};
use local::origin;
use std::{sync::atomic::Ordering, time::Instant};

/// How often the card says how much was read.
const TOLD: Duration = Duration::from_millis(200);

pub(in crate::workspace::files) enum News {
    Read(u64),
    Done(io::Result<String>),
}

enum State {
    /// With the part that was read, in percent.
    Reading(u64),
    /// Whether the clipboard had the same sum, if it had any.
    Ready(String, Option<bool>),
    Failed(String),
}

pub(in crate::workspace::files) struct Sum {
    item: Item,
    token: Token,
    state: State,
    /// It has just been put on the clipboard.
    copied: bool,
}

impl Drop for Sum {
    fn drop(&mut self) {
        self.token.store(true, Ordering::Relaxed);
    }
}

impl Files {
    /// The only file on the card, if it could be read.
    fn card_file(&self) -> Option<Item> {
        let item = match &self.preview {
            Some(Preview::Link(link)) if matches!(link.result, Some(Ok(_))) => link.item.clone(),
            Some(Preview::Properties) if !self.pane().grouped() => self.pane().listed()?.item()?,
            _ => return None,
        };
        (!item.is_directory()).then_some(item)
    }

    fn sum(&self) -> Option<&Sum> {
        let item = self.card_file();
        self.facts
            .sum
            .as_ref()
            .filter(|sum| Some(&sum.item) == item.as_ref())
    }

    /// What came of both commands.
    pub(super) fn sum_groups(&self, win: &Window) -> impl Iterator<Item = Group> {
        let refused = self.facts.refused.clone().map(|why| vec![("", why)]);
        let facts = refused.into_iter().chain(self.sum_facts(win));
        facts.map(|facts| Group { title: "", facts })
    }

    fn sum_facts(&self, win: &Window) -> Option<Vec<Fact>> {
        let name = "SHA-256";
        Some(match &self.sum()?.state {
            State::Reading(part) => {
                let part = queue::percent(win, part);
                vec![(name, format!("{} {part}", win.tr("Reading…", "Читаю…")))]
            }
            State::Failed(why) => vec![(name, why.clone())],
            State::Ready(sum, same) => {
                let same = same.map(|same| match same {
                    true => win.tr(
                        "The copied sum is the same",
                        "Збігається зі скопійованою сумою",
                    ),
                    false => win.tr(
                        "The copied sum is different, so this is another file",
                        "Не збігається зі скопійованою сумою, тож це інший файл",
                    ),
                });
                let same = same.map(|text| ("", text.to_owned()));
                [(name, sum.clone())].into_iter().chain(same).collect()
            }
        })
    }

    /// The commands after the usual ones, with the names they have now.
    pub(super) fn sum_commands(
        &self,
        win: &Window,
    ) -> [(u16, Option<(&'static str, &'static str)>); 2] {
        let file = self.card_file();
        let about = self
            .about
            .as_ref()
            .filter(|about| Some(&about.item) == file.as_ref());
        let strange = about.is_some_and(|about| about.origin.is_some());
        let trust = ("\u{e785}", win.tr("Unblock", "Розблокувати"));
        let sum = match self.sum() {
            Some(Sum { copied: true, .. }) => ("\u{e73e}", win.tr("Copied", "Скопійовано")),
            Some(Sum {
                state: State::Ready(..),
                ..
            }) => ("\u{e8c8}", win.tr("Copy sum", "Копіювати суму")),
            _ => ("\u{e928}", win.tr("Checksum", "Контрольна сума")),
        };
        [
            (CARD_TRUST, strange.then_some(trust)),
            (CARD_SUM, file.map(|_| sum)),
        ]
    }

    /// Where its name has no room, a command is only its mark.
    pub(super) fn place_sum_commands(&self, win: &Window, mut x: i32, y: i32, end: i32) {
        for (id, command) in self.sum_commands(win) {
            let place = command.and_then(|(glyph, name)| {
                let whole = (Face::Quiet, properties::command_width(name));
                let mut ways = [whole, (Face::Icon, size::TOOL)].into_iter();
                let (face, width) = ways.find(|(_, width)| x + width <= end)?;
                Some((glyph, name, face, width))
            });
            let Some((glyph, name, face, width)) = place else {
                if win.focused() == id {
                    win.focus(PROPERTIES);
                }
                win.hide(id);
                continue;
            };
            win.tool(id, face, glyph, name, false);
            win.place(id, x, y, width, size::BUTTON);
            x += width + properties::GAP;
        }
    }

    pub(in crate::workspace::files) fn sum_pressed(&mut self, win: &Window) {
        let Some(item) = self.card_file() else { return };
        match self.sum().map(|sum| &sum.state) {
            Some(State::Reading(_)) => return,
            Some(State::Ready(sum, _)) => {
                let copied = context::copy_text(win, sum.clone());
                if let Some(sum) = self.facts.sum.as_mut().filter(|_| copied) {
                    sum.copied = true;
                    win.timer(COPIED_TIMER, super::picture::COPIED);
                }
                return self.detail(win);
            }
            _ => {}
        }
        let token = Token::default();
        let (job, file, send) = (token.clone(), item.clone(), self.jobs.sender());
        let started = self.jobs.submit(move || {
            let size = file.path().metadata().map_or(1, |about| about.len().max(1));
            let mut told = Instant::now();
            let done = origin::checksum(&file, |read| {
                if told.elapsed() > TOLD {
                    told = Instant::now();
                    send(Reply::Sum(
                        job.clone(),
                        News::Read(read.min(size) * 100 / size),
                    ));
                }
                !cancelled(&job)
            });
            Reply::Sum(job.clone(), News::Done(done))
        });
        let state = match started {
            true => State::Reading(0),
            false => State::Failed(win.tr("Try again.", "Спробуйте ще раз.").into()),
        };
        self.facts.sum = Some(Sum {
            item,
            token,
            state,
            copied: false,
        });
        // It stands at the end of the card.
        self.facts.offset.set(i32::MAX);
        self.detail(win);
    }

    pub(in crate::workspace::files) fn sum_ready(
        &mut self,
        win: &Window,
        token: &Token,
        news: News,
    ) {
        let Some(sum) = &mut self.facts.sum else {
            return;
        };
        if !Arc::ptr_eq(&sum.token, token) {
            return;
        }
        sum.state = match news {
            News::Read(part) => State::Reading(part),
            News::Done(Ok(sum)) => {
                // A test leaves the clipboard alone.
                let copied = match cfg!(test) {
                    true => String::new(),
                    false => crate::clipboard::read_for_paste(win.handle).unwrap_or_default(),
                };
                let same = origin::same_sum(&sum, &copied);
                State::Ready(sum, same)
            }
            News::Done(Err(error)) => State::Failed(win.why(&error)),
        };
        self.facts.offset.set(i32::MAX);
        self.detail(win);
    }

    pub(super) fn forget_copied_sum(&mut self) -> bool {
        let sum = self.facts.sum.as_mut();
        sum.is_some_and(|sum| std::mem::take(&mut sum.copied))
    }

    /// Windows stops asking about this file.
    pub(in crate::workspace::files) fn trust_file(&mut self, win: &Window) {
        let Some(item) = self.card_file() else { return };
        let done = origin::trust(&item);
        self.facts.refused = done.err().map(|error| win.why(&error));
        let about = self.about.as_mut().filter(|about| about.item == item);
        if let Some(about) = about.filter(|_| self.facts.refused.is_none()) {
            about.origin = None;
        }
        self.detail(win);
    }
}
