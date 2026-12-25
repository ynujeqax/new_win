//! A drag never changes the saved grid. We resolve the final insertion once,
//! against the original identities, after logical removal of the source.
use super::{
    groups::Pin,
    menu::{Menu, View},
    settings::{Language, Settings},
};
use std::time::{Duration, Instant};

const HOLD: Duration = Duration::from_millis(450);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Insert { at: usize, after: bool },
    Merge(usize),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WaitFor {
    Page(isize),
    Merge(usize),
}

struct Hover {
    action: WaitFor,
    deadline: Instant,
    fired: bool,
}

pub struct Reorder {
    pub from: usize,
    pub target: Option<Target>,
    pins: Vec<Pin>,
    hover: Option<Hover>,
}
pub struct Change {
    pub settings: Settings,
    pub index: usize,
    pub group: Option<u64>,
}

impl Reorder {
    pub fn begin(menu: &Menu, slot: usize) -> Option<Self> {
        if menu.view() != View::Home || slot >= menu.visible() {
            return None;
        }
        let from = menu.page() * menu.layout.capacity(View::Home) + slot;
        Some(Self {
            pins: menu.settings.pins.clone(),
            from,
            target: Some(Target::Insert {
                at: from,
                after: false,
            }),
            hover: None,
        })
    }

    pub fn source(&self) -> &Pin {
        &self.pins[self.from]
    }

    pub fn position(&self) -> Option<usize> {
        match self.target? {
            Target::Insert { at, after } => {
                let gap = at + usize::from(after);
                Some(gap - usize::from(self.from < gap))
            }
            Target::Merge(_) => None,
        }
    }

    pub fn keyboard(&mut self, menu: &mut Menu, delta: isize) {
        let end = self.pins.len() - 1;
        let at = self
            .position()
            .unwrap_or(self.from)
            .saturating_add_signed(delta)
            .min(end);
        self.target = Some(Target::Insert {
            at,
            after: at > self.from,
        });
        menu.reveal_pin(at);
    }

    fn hit(&self, menu: &Menu, (x, y): (i32, i32)) -> (Option<Target>, Option<WaitFor>) {
        let (left, top, w, h) = menu.bounds(0);
        let cols = menu.layout.columns.min(self.pins.len()) as i32;
        let right = left + cols * w;
        let rows = (menu.height() - top - menu.settings.appearance.footer()) / h;
        if y < top || y >= top + rows * h || x < left - 20 || x >= right + 20 {
            return (None, None);
        }
        let edge = if x < left + 20 {
            Some(WaitFor::Page(-1))
        } else if x >= right - 20 {
            Some(WaitFor::Page(1))
        } else {
            None
        };
        if x < left || x >= right {
            return (None, edge);
        }
        let i = ((y - top) / h * cols + (x - left) / w) as usize;
        let at = menu.page() * menu.layout.capacity(View::Home) + i;
        if at >= self.pins.len() {
            return (
                Some(Target::Insert {
                    at: self.pins.len() - 1,
                    after: true,
                }),
                edge,
            );
        }
        let (cx, cy, _, _) = menu.bounds(i);
        let dx = x - cx - w / 2;
        let dy = y
            - cy
            - if menu.settings.appearance.large {
                39
            } else {
                31
            };
        let can_group = at != self.from
            && self.source().group().is_none()
            && (-20..20).contains(&dx)
            && (-20..20).contains(&dy);
        let wait = edge.or_else(|| can_group.then_some(WaitFor::Merge(at)));
        (Some(Target::Insert { at, after: dx >= 0 }), wait)
    }

    /// Keep the first deadline through small jitter. Never page twice on the same edge.
    pub fn pointer(
        &mut self,
        menu: &mut Menu,
        point: (i32, i32),
        now: Instant,
    ) -> Option<Duration> {
        let (target, wait) = self.hit(menu, point);
        self.target = target;
        if wait != self.hover.as_ref().map(|s| s.action) {
            self.hover = wait.map(|action| Hover {
                action,
                deadline: now + HOLD,
                fired: false,
            });
        }
        let hover = self.hover.as_mut()?;
        if now < hover.deadline {
            return Some(hover.deadline - now);
        }
        let fired = hover.fired;
        hover.fired = true;
        match hover.action {
            WaitFor::Merge(at) => self.target = Some(Target::Merge(at)),
            WaitFor::Page(delta) if !fired && menu.turn(delta) => {
                self.target = self.hit(menu, point).0;
            }
            WaitFor::Page(_) => {}
        }
        None
    }

    pub fn finish(&self, menu: &Menu) -> Option<Change> {
        let state = &menu.settings;
        if menu.view() != View::Home || self.pins != state.pins {
            return None;
        }
        match self.target? {
            Target::Insert { .. } => {
                let index = self.position()?;
                let settings = state.move_pin(self.from, index)?;
                Some(Change {
                    settings,
                    index,
                    group: None,
                })
            }
            Target::Merge(at) => {
                let Pin::App(app) = self.source() else {
                    return None;
                };
                if at == self.from {
                    return None;
                }
                let items = std::slice::from_ref(app);
                let (settings, id) = match self.pins.get(at)? {
                    Pin::Group(g) => (state.add_to(g.id, items)?, g.id),
                    Pin::App(other) => {
                        let base = if state.language == Language::Ukrainian {
                            "Група"
                        } else {
                            "Group"
                        };
                        let (next, id) = state.create_group(other, &state.next_name(base))?;
                        (next.add_to(id, items)?, id)
                    }
                };
                let index = settings.group_index(id)?;
                Some(Change {
                    settings,
                    index,
                    group: Some(id),
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::start::{App, menu::Layout};
    fn menu(n: usize) -> Menu {
        Menu::new(
            Layout::fit(1920, 1080),
            Settings {
                pins: (0..n)
                    .map(|i| {
                        Pin::App(App {
                            id: i.to_string(),
                            name: format!("app {i}"),
                        })
                    })
                    .collect(),
                ..Default::default()
            },
        )
    }
    fn center(m: &Menu, i: usize) -> (i32, i32) {
        let (x, y, w, _) = m.bounds(i);
        (x + w / 2, y + 31)
    }
    #[test]
    fn all_keyboard_destinations_agree_with_removal_and_reinsertion() {
        for from in 0..38 {
            let mut m = menu(38);
            m.reveal_pin(from);
            let mut r = Reorder::begin(&m, from % 18).unwrap();
            for to in 0..38 {
                r.keyboard(&mut m, isize::MIN);
                r.keyboard(&mut m, to as isize);
                assert_eq!(m.page(), to / 18);
                assert_eq!(r.position(), Some(to));
                let result = r.finish(&m);
                if to == from {
                    assert!(result.is_none());
                    continue;
                }
                let next = result.unwrap();
                let mut expected = m.settings.pins.clone();
                let removed = expected.remove(from);
                expected.insert(to, removed);
                assert_eq!(next.settings.pins, expected);
            }
        }
    }
    #[test]
    fn before_after_self_outside_and_stale_order() {
        let mut m = menu(4);
        let mut r = Reorder::begin(&m, 1).unwrap();
        let now = Instant::now();
        let (x, y) = center(&m, 2);
        r.pointer(&mut m, (x - 10, y), now);
        assert!(r.finish(&m).is_none());
        r.pointer(&mut m, (x + 10, y), now);
        let next = r.finish(&m).unwrap();
        assert_eq!(
            next.settings
                .pins
                .iter()
                .map(Pin::label)
                .collect::<Vec<_>>(),
            ["app 0", "app 2", "app 1", "app 3"]
        );
        m.settings.pins.swap(0, 3);
        assert!(r.finish(&m).is_none());
        m.settings.pins.swap(0, 3);
        r.pointer(&mut m, (0, 0), now);
        assert!(r.finish(&m).is_none());
        assert_eq!(m.settings.pins, menu(4).settings.pins);
    }
    #[test]
    fn grouping_requires_a_continuous_hold_and_cannot_nest() {
        let mut m = menu(5);
        let mut r = Reorder::begin(&m, 0).unwrap();
        let t = Instant::now();
        let p = center(&m, 3);
        assert_eq!(r.pointer(&mut m, p, t), Some(HOLD));
        r.pointer(&mut m, (p.0 + 22, p.1), t + HOLD);
        r.pointer(&mut m, p, t + HOLD);
        r.pointer(&mut m, p, t + HOLD * 2 - Duration::from_millis(1));
        assert!(r.finish(&m).unwrap().group.is_none());
        r.pointer(&mut m, p, t + HOLD * 2);
        let change = r.finish(&m).unwrap();
        let id = change.group.unwrap();
        assert_eq!(change.index, 2);
        assert_eq!(change.settings.group(id).unwrap().members.len(), 2);
        m.change_settings(change.settings);
        let p = center(&m, 2);
        let mut r = Reorder::begin(&m, 1).unwrap();
        r.pointer(&mut m, p, t);
        r.pointer(&mut m, p, t + HOLD);
        let change = r.finish(&m).unwrap();
        assert_eq!(change.group, Some(id));
        assert_eq!(change.settings.group(id).unwrap().members.len(), 3);
        let mut r = Reorder::begin(&m, 2).unwrap();
        let p = center(&m, 1);
        assert!(r.pointer(&mut m, p, t).is_none());
    }
    #[test]
    fn edge_scrolls_once_and_empty_cell_means_end() {
        let mut m = menu(39);
        let mut r = Reorder::begin(&m, 0).unwrap();
        let p = (605, 125);
        let t = Instant::now();
        r.pointer(&mut m, p, t);
        r.pointer(&mut m, p, t + HOLD);
        r.pointer(&mut m, p, t + HOLD * 4);
        assert_eq!(m.page(), 1);
        r.pointer(&mut m, (400, 120), t + HOLD * 5);
        r.pointer(&mut m, p, t + HOLD * 6);
        r.pointer(&mut m, p, t + HOLD * 7);
        assert_eq!(m.page(), 2);
        r.pointer(&mut m, (478, 203), t + HOLD * 8);
        assert_eq!(r.finish(&m).unwrap().index, 38);
        assert_eq!(m.settings.pins.len(), 39);
    }
}
