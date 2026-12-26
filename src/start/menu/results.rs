//! The selected identity and the visible block are separate. Scrolling alone
//! never changes what the action column will open.
use super::{App, Command, Hit, Layout, Menu, Slot, View};
#[cfg(windows)]
use crate::native::tasks::Target;

#[derive(Debug, Default)]
pub(super) struct Selection {
    index: usize,
    explicit: Option<Key>,
    lost: bool,
    details: bool,
}

#[derive(Debug, PartialEq)]
enum Key {
    App(App),
    #[cfg(windows)]
    Name(crate::start::names::Candidate),
    #[cfg(windows)]
    Window(Target),
    Command(Command),
    Site,
    Timer,
}

#[derive(Debug, Clone, Copy)]
pub struct Results {
    pub split: bool,
    pub top: i32,
    pub left: i32,
    pub right: i32,
    pub capacity: usize,
    others: i32,
    step: i32,
    width: i32,
}
impl Layout {
    pub fn results(self) -> Results {
        let top = if self.large && self.max_height < 272 {
            67
        } else if self.large {
            79
        } else {
            65
        };
        let left = if self.large { 24 } else { 22 };
        // Below the rows there is a line for notices.
        let bottom = self.max_height - if self.large { 86 } else { 80 };
        let split = self.width >= 600 && bottom >= top + 266;
        let right = self.width - 278;
        let (others, step) = if self.large { (205, 32) } else { (201, 36) };
        let capacity = if split {
            1 + ((bottom - others + step - 32) / step).clamp(1, 7) as usize
        } else {
            ((self.max_height - 160) / 44).clamp(1, if self.large { 8 } else { 6 }) as usize
        };
        Results {
            split,
            top,
            left,
            right,
            capacity,
            others,
            step,
            width: self.width,
        }
    }
}
impl Results {
    pub fn bounds(self, slot: usize) -> (i32, i32, i32, i32) {
        if !self.split {
            return (
                self.left,
                self.top - if self.left == 24 { 5 } else { 1 } + slot as i32 * 44,
                self.width - 2 * self.left,
                44,
            );
        }
        let width = self.right - 34 - self.left;
        if slot == 0 {
            (self.left, self.top + 39, width, 53)
        } else {
            (
                self.left,
                self.others + (slot as i32 - 1) * self.step,
                width - 2,
                32.min(self.step - 2),
            )
        }
    }
}

impl Menu {
    fn key_at(&self, i: usize) -> Option<Key> {
        Some(match *self.matches.get(i)? {
            Hit::App(m) => Key::App(self.index.get(m.index)?.clone()),
            Hit::Folder(m) => Key::App(self.pinned_folders().nth(m.index)?.clone()),
            Hit::Command(cmd, ..) => Key::Command(cmd),
            #[cfg(windows)]
            Hit::Name(m) => Key::Name(self.name_at(m.index)?.clone()),
            #[cfg(windows)]
            Hit::Window(m) => Key::Window(self.windows.get(m.index)?.target),
            Hit::Site => Key::Site,
            Hit::Timer => Key::Timer,
        })
    }
    pub(super) fn restore_selection(&mut self) {
        let Some(key) = self.selection.explicit.as_ref() else {
            return;
        };
        let index = self.matches.iter().position(|m| match (m, key) {
            (Hit::App(m), Key::App(app)) => self.index.get(m.index) == Some(app),
            (hit, Key::App(app)) => self.shows_folder(hit, app),
            (Hit::Command(cmd, ..), Key::Command(old)) => cmd == old,
            #[cfg(windows)]
            (Hit::Name(m), Key::Name(old)) => self.name_at(m.index) == Some(old),
            #[cfg(windows)]
            (Hit::Window(m), Key::Window(old)) => {
                self.windows.get(m.index).is_some_and(|w| w.target == *old)
            }
            (Hit::Site, Key::Site) | (Hit::Timer, Key::Timer) => true,
            #[cfg(windows)]
            (Hit::Folder(_), Key::Name(old)) => {
                App::for_folder(old.item().path()).is_some_and(|app| self.shows_folder(m, &app))
            }
            _ => false,
        });
        self.selection.lost = index.is_none();
        if let Some(index) = index {
            self.selection.index = index;
            self.search_page = index / self.layout.capacity(View::Results);
        } else {
            self.selection.details = false;
        }
    }

    pub fn lost_selection(&self) -> bool {
        self.view() == View::Results && self.selection.lost
    }

    pub fn details(&self) -> bool {
        self.view() == View::Results && self.selection.details && !self.layout.results().split
    }

    pub fn selected(&self) -> Option<Slot<'_>> {
        if self.view() != View::Results || self.selection.lost {
            return None;
        }
        self.match_slot(self.selection.index)
    }
    pub fn selected_slot(&self) -> Option<usize> {
        let cap = self.layout.capacity(View::Results);
        let i = self.selection.index;
        (self.selected().is_some() && self.search_page == i / cap).then_some(i % cap)
    }

    /// An action button may target the implicit best match, even after the
    /// list has scrolled away. Treat that choice as explicit on refresh.
    pub fn remember_selection(&mut self) {
        if self.selected().is_some() {
            self.selection.explicit = self.key_at(self.selection.index);
        }
    }

    fn select(&mut self, i: usize, details: bool) -> Option<usize> {
        if self.view() != View::Results {
            return None;
        }
        let key = self.key_at(i)?;
        self.selection = Selection {
            index: i,
            explicit: Some(key),
            details: details && !self.layout.results().split,
            lost: false,
        };
        let cap = self.layout.capacity(View::Results);
        self.search_page = i / cap;
        Some(i % cap)
    }

    pub fn choose(&mut self, slot: usize, details: bool) -> Option<usize> {
        if slot >= self.visible() {
            return None;
        }
        self.select(
            self.search_page * self.layout.capacity(View::Results) + slot,
            details,
        )
    }
    pub fn step_result(&mut self, delta: isize) -> Option<usize> {
        let end = self.matches.len().checked_sub(1)?;
        self.select(
            self.selection.index.saturating_add_signed(delta).min(end),
            false,
        )
    }
    pub fn leave_actions(&mut self) -> Option<usize> {
        if self.selection.lost {
            return None;
        }
        self.select(self.selection.index, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::start::{search::Index, settings::Settings};

    fn items(skip: &str) -> Index {
        Index::new(
            (0..32)
                .map(|i| App {
                    id: i.to_string(),
                    name: format!("Item {i:02}"),
                })
                .filter(|app| app.id != skip)
                .collect(),
        )
    }
    #[test]
    fn enter_never_substitutes_a_higher_ranked_app_for_the_chosen_result() {
        let mut menu = Menu::new(Layout::fit(1920, 1080), Settings::default());
        menu.replace_catalog(Index::new(vec![
            App {
                id: "one".into(),
                name: "Editor".into(),
            },
            App {
                id: "two".into(),
                name: "Editor Plus".into(),
            },
        ]));
        menu.set_query("editor".into());
        assert_eq!(menu.default_target().unwrap().id, "one");
        assert_eq!(menu.choose(1, false), Some(1));
        assert_eq!(menu.selected().unwrap().app().unwrap().id, "two");
        assert!(menu.default_target().is_none());
    }

    #[test]
    fn choice_survives_scroll_and_removal_cannot_retarget_enter() {
        let mut menu = Menu::new(Layout::fit(1920, 1080), Settings::default());
        menu.replace_catalog(items(""));
        menu.set_query("item".into());
        assert_eq!(menu.bounds(0), (22, 104, 306, 53));
        assert_eq!(menu.bounds(3), (22, 273, 304, 32));
        assert_eq!(menu.visible(), 5);
        assert_eq!(menu.choose(2, false), Some(2));
        menu.turn(1);
        assert!(menu.selected_slot().is_none());
        assert_eq!(menu.selected().unwrap().app().unwrap().id, "2");
        menu.replace_catalog(items("1"));
        assert_eq!(menu.selected_slot(), Some(1));
        assert_eq!(menu.selected().unwrap().app().unwrap().id, "2");
        menu.replace_catalog(items("2"));
        assert!(menu.lost_selection());
        assert!(menu.selected().is_none() && menu.default_target().is_none());
        menu.choose(0, false);
        assert!(!menu.lost_selection());
    }

    #[test]
    fn compact_action_page_returns_to_same_result_without_losing_input() {
        let mut menu = Menu::new(Layout::fit(496, 430), Settings::default());
        menu.replace_catalog(items(""));
        menu.set_query("item".into());
        menu.turn(2);
        let original = menu.slot(1).unwrap().app().unwrap().clone();
        menu.choose(1, true);
        assert!(menu.details());
        assert_eq!(menu.leave_actions(), Some(1));
        assert_eq!(menu.page(), 2);
        assert_eq!(menu.selected().unwrap().app(), Some(&original));
        assert_eq!(menu.query(), "item");
        assert!(!menu.details());
    }
}
