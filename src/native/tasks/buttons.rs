//! Two orderings are required. Group activation follows MRU. Separate window
//! buttons keep their original slots even when another window gains focus.
use super::{
    pins::{Pin, Pins, updated},
    *,
};
use crate::taskbar::{
    Options,
    layout::{Layout, Words},
};

pub struct Buttons {
    /// As on the bar from left to right. A closed program has no windows.
    groups: Vec<Group>,
    stable: Vec<Target>,
    /// Which of the groups stay after their last window. The order is above.
    pins: Vec<Pin>,
    /// Files works without a window and keeps its button.
    busy: bool,
    /// Another display has neither Start nor pins, only what is open there.
    second: bool,
}

impl Default for Buttons {
    fn default() -> Self {
        let mut buttons = Self {
            groups: Vec::new(),
            stable: Vec::new(),
            pins: Vec::new(),
            busy: false,
            second: false,
        };
        buttons.restore(Pins::default(), &[]);
        buttons
    }
}

/// Whether the program has a button without a window.
fn stays(pins: &[Pin], busy: bool, app: &AppKey) -> bool {
    pins.iter().any(|p| p.app == *app) || busy && *app == AppKey::Files
}

impl Buttons {
    pub fn second() -> Self {
        Self {
            groups: Vec::new(),
            pins: Vec::new(),
            second: true,
            ..Self::default()
        }
    }

    pub fn update(&mut self, tasks: Vec<Task>) -> bool {
        let mut live: HashSet<_> = tasks.iter().map(|t| t.target).collect();
        self.stable.retain(|t| live.remove(t));
        self.stable.extend(
            tasks
                .iter()
                .filter(|t| live.remove(&t.target))
                .map(|t| t.target),
        );
        let old = self.groups.clone();
        self.follow_updates(&tasks);
        let (pins, busy) = (&self.pins, self.busy);
        reconcile(&mut self.groups, tasks, |app| stays(pins, busy, app));
        old != self.groups
    }

    /// The pin of a program goes on with its new version.
    fn follow_updates(&mut self, tasks: &[Task]) {
        for task in tasks {
            let AppKey::Image(new) = &task.app else {
                continue;
            };
            if self.groups.iter().any(|g| g.app == task.app) {
                continue;
            }
            let moved = |g: &&mut Group| {
                g.windows.is_empty()
                    && matches!(&g.app, AppKey::Image(old) if updated(old, new) && !old.exists())
            };
            if let Some(group) = self.groups.iter_mut().find(moved)
                && let Some(pin) = self.pins.iter_mut().find(|p| p.app == group.app)
            {
                pin.app = task.app.clone();
                group.app = task.app.clone();
            }
        }
    }

    pub fn pin(&self, app: &AppKey) -> Option<&Pin> {
        self.pins.iter().find(|p| p.app == *app)
    }

    /// All pins as they stand on the bar.
    pub fn pins(&self) -> Pins {
        let pins = self.groups.iter().filter_map(|g| self.pin(&g.app));
        Pins(pins.cloned().collect())
    }

    /// The last active window of a program.
    pub fn latest(&self, app: &AppKey) -> Option<Target> {
        let group = self.groups.iter().find(|g| g.app == *app)?;
        group.windows.first().map(|t| t.target)
    }

    pub fn order(&self) -> Vec<AppKey> {
        self.groups.iter().map(|g| g.app.clone()).collect()
    }

    /// Go back to an earlier list. Programs opened since then stay at the end.
    pub fn restore(&mut self, pins: Pins, order: &[AppKey]) {
        for pin in &pins.0 {
            if !self.groups.iter().any(|g| g.app == pin.app) {
                self.groups.push(Group {
                    app: pin.app.clone(),
                    windows: Vec::new(),
                });
            }
        }
        let place = |app: &AppKey| {
            let known = order.iter().position(|a| a == app);
            let pinned = || pins.0.iter().position(|p| p.app == *app);
            known.or_else(pinned).unwrap_or(usize::MAX)
        };
        self.groups.sort_by_key(|g| place(&g.app));
        self.pins = pins.0;
        self.drop_closed();
    }

    fn drop_closed(&mut self) {
        let (pins, busy) = (&self.pins, self.busy);
        self.groups
            .retain(|g| !g.windows.is_empty() || stays(pins, busy, &g.app));
    }

    /// A button of Files even when it is closed and not pinned.
    pub fn keep_files(&mut self, busy: bool) {
        self.busy = busy;
        if busy && !self.groups.iter().any(|g| g.app == AppKey::Files) {
            self.groups.push(Group {
                app: AppKey::Files,
                windows: Vec::new(),
            });
        }
        self.drop_closed();
    }

    /// A program after the last pin joins the end of the pins.
    pub fn add_pin(&mut self, pin: Pin) {
        if self.pin(&pin.app).is_some() {
            return;
        }
        let end = self
            .groups
            .iter()
            .rposition(|g| self.pin(&g.app).is_some())
            .map_or(0, |n| n + 1);
        match self.groups.iter().position(|g| g.app == pin.app) {
            Some(n) if n >= end => self.groups[end..=n].rotate_right(1),
            Some(_) => {}
            // The last window has closed in the meantime.
            None => self.groups.insert(
                end,
                Group {
                    app: pin.app.clone(),
                    windows: Vec::new(),
                },
            ),
        }
        self.pins.push(pin);
    }

    /// Open windows keep their place until the last one closes.
    pub fn unpin(&mut self, app: &AppKey) {
        self.pins.retain(|p| p.app != *app);
        self.drop_closed();
    }

    /// Put a program before another one or last. Its pin does not change.
    pub fn place(&mut self, app: &AppKey, before: Option<&AppKey>) {
        let at = |groups: &[Group], app: &AppKey| groups.iter().position(|g| g.app == *app);
        if before == Some(app) {
            return;
        }
        if let Some(from) = at(&self.groups, app) {
            let group = self.groups.remove(from);
            let to = before.and_then(|app| at(&self.groups, app));
            self.groups.insert(to.unwrap_or(self.groups.len()), group);
        }
    }

    pub fn arrange(
        &self,
        w: i32,
        options: Options,
        icons: usize,
        was_grouped: bool,
        words: Words,
    ) -> (Layout, Vec<Group>) {
        let groups = self.groups.clone();
        let counts: Vec<_> = groups.iter().map(|g| g.windows.len()).collect();
        let first = !self.second;
        let layout = Layout::fit(w, first, options, &counts, icons, was_grouped, words);
        if layout.grouped {
            return (layout, groups);
        }
        let order: HashMap<_, _> = self
            .stable
            .iter()
            .enumerate()
            .map(|(i, &v)| (v, i))
            .collect();
        let mut separate = Vec::with_capacity(self.stable.len() + 2);
        for mut group in groups {
            if group.windows.len() <= 1 {
                separate.push(group);
                continue;
            }
            group
                .windows
                .sort_by_key(|t| order.get(&t.target).copied().unwrap_or(usize::MAX));
            separate.extend(group.windows.into_iter().map(|t| Group {
                app: t.app.clone(),
                windows: vec![t],
            }));
        }
        (layout, separate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(name: &str) -> AppKey {
        AppKey::Image(format!(r"C:\no such folder\{name}.exe").into())
    }
    fn pin(app: AppKey) -> Pin {
        Pin {
            app,
            id: String::new(),
            name: "Name".into(),
        }
    }
    fn task(id: usize, app: AppKey) -> Task {
        Task {
            target: Target {
                handle: id,
                pid: 42,
                started: Some(7),
            },
            app,
            title: "Title".into(),
            active: false,
        }
    }

    #[test]
    fn pins_stay_closed_and_a_removed_pin_stays_until_its_last_window() {
        let (a, b, c) = (image("a"), image("b"), image("c"));
        let own = [AppKey::Files, AppKey::Manager];
        let with = |rest: &[&AppKey]| -> Vec<AppKey> {
            own.iter().chain(rest.iter().copied()).cloned().collect()
        };
        let mut list = Buttons::default();
        list.update(vec![task(1, a.clone()), task(2, b.clone())]);
        assert_eq!(list.order(), with(&[&a, &b]));
        list.add_pin(pin(b.clone()));
        list.add_pin(pin(b.clone()));
        assert_eq!(list.order(), with(&[&b, &a]));
        list.update(vec![task(3, c.clone())]);
        assert_eq!(list.order(), with(&[&b, &c]));
        // The window of "a" closed while its pin was prepared.
        list.add_pin(pin(a.clone()));
        assert_eq!(list.order(), with(&[&b, &a, &c]));
        list.update(vec![task(3, c.clone()), task(4, b.clone())]);
        let saved = (list.pins(), list.order());
        list.unpin(&b);
        list.unpin(&a);
        assert_eq!(list.order(), with(&[&b, &c]));
        assert_eq!(list.pins(), Pins::default());
        // A new pin before the last one keeps the place of its window.
        list.place(&AppKey::Files, None);
        list.add_pin(pin(b.clone()));
        assert_eq!(
            list.order(),
            [AppKey::Manager, b.clone(), c.clone(), AppKey::Files]
        );
        list.update(vec![task(3, c.clone()), task(5, image("d"))]);
        list.restore(saved.0.clone(), &saved.1);
        assert_eq!(list.order(), with(&[&b, &a, &c, &image("d")]));
        assert_eq!(list.pins(), saved.0);
        list.update(vec![]);
        assert_eq!(list.order(), with(&[&b, &a]));
        list.restore(Pins(vec![pin(a.clone())]), &[]);
        assert_eq!(list.order(), [a]);
    }

    #[test]
    fn a_program_moves_with_all_its_windows() {
        let (a, b) = (image("a"), image("b"));
        let mut list = Buttons::default();
        list.update(vec![
            task(1, a.clone()),
            task(2, b.clone()),
            task(3, a.clone()),
        ]);
        list.place(&a, Some(&AppKey::Files));
        list.place(&AppKey::Files, None);
        list.place(&b, Some(&b));
        let moved = [a.clone(), AppKey::Manager, b.clone(), AppKey::Files];
        assert_eq!(list.order(), moved);
        let options = Options {
            grouping: crate::taskbar::Grouping::Never,
            ..Default::default()
        };
        let (_, separate) = list.arrange(2560, options, 0, false, Words::default());
        let handles: Vec<_> = separate[..2]
            .iter()
            .map(|g| g.windows[0].target.handle)
            .collect();
        assert_eq!(handles, [1, 3]);
        let own = [AppKey::Manager, AppKey::Files].map(Pin::own);
        assert_eq!(list.pins().0, own);
        assert!(!list.update(vec![
            task(1, a.clone()),
            task(2, b.clone()),
            task(3, a.clone())
        ]));
    }

    #[test]
    fn the_pin_follows_an_updated_program() {
        let version = |n| AppKey::Image(format!(r"C:\no such folder\app-{n}\a.exe").into());
        let mut list = Buttons::default();
        list.add_pin(pin(version(1)));
        list.update(vec![task(1, version(2))]);
        assert_eq!(list.order().len(), 3);
        assert_eq!(list.pins().0[2].app, version(2));
        // The other version runs as well, so both keep their buttons.
        list.update(vec![task(1, version(2)), task(2, version(3))]);
        assert_eq!(list.order().len(), 4);
    }
}
