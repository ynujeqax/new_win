//! A root slot contains either one application or one flat group.
//! All edits return a complete candidate. Persistence publishes it atomically.
use super::{App, settings::Settings};
use std::collections::HashSet;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum Pin {
    App(App),
    Group(Group),
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Group {
    pub id: u64,
    pub name: String,
    pub members: Vec<App>,
}

impl Pin {
    pub fn label(&self) -> &str {
        match self {
            Self::App(a) => &a.name,
            Self::Group(g) => &g.name,
        }
    }
    pub fn members(&self) -> &[App] {
        match self {
            Self::App(a) => std::slice::from_ref(a),
            Self::Group(g) => &g.members,
        }
    }
    pub fn group(&self) -> Option<&Group> {
        if let Self::Group(g) = self {
            Some(g)
        } else {
            None
        }
    }
}

pub fn valid_name(name: &str) -> bool {
    name == name.trim()
        && !name.is_empty()
        && name.len() <= 4096
        && !name.chars().any(char::is_control)
        && name.graphemes(true).take(65).count() <= 64
}

impl Settings {
    pub fn pin_index(&self, app: &App) -> Option<usize> {
        self.pins
            .iter()
            .position(|p| p.members().iter().any(|m| m.id == app.id))
    }
    pub fn group_index(&self, id: u64) -> Option<usize> {
        self.pins
            .iter()
            .position(|p| p.group().is_some_and(|g| g.id == id))
    }
    pub fn group(&self, id: u64) -> Option<&Group> {
        self.pins.get(self.group_index(id)?)?.group()
    }

    fn remove_app(&mut self, app: &App) -> Option<usize> {
        let i = self.pin_index(app)?;
        if let Pin::Group(g) = &mut self.pins[i] {
            g.members.retain(|v| v.id != app.id);
            if !g.members.is_empty() {
                return Some(i);
            }
        }
        self.pins.remove(i);
        Some(i)
    }

    pub fn toggled(&self, app: &App) -> Self {
        let mut next = self.clone();
        if next.remove_app(app).is_none() {
            next.pins.push(Pin::App(app.clone()));
        }
        next
    }

    pub fn move_pin(&self, from: usize, to: usize) -> Option<Self> {
        if from >= self.pins.len() || to >= self.pins.len() || from == to {
            return None;
        }
        let mut next = self.clone();
        let pin = next.pins.remove(from);
        next.pins.insert(to, pin);
        Some(next)
    }

    pub fn reordered(&self, app: &App, delta: isize) -> Option<Self> {
        let i = self.pin_index(app)?;
        if self.pins[i].group().is_some() {
            return None;
        }
        self.move_pin(i, i.checked_add_signed(delta)?)
    }

    pub fn name_allowed(&self, name: &str, except: Option<u64>) -> bool {
        valid_name(name)
            && !self.pins.iter().any(|p| {
                p.group().is_none_or(|g| Some(g.id) != except)
                    && p.label().to_lowercase() == name.to_lowercase()
            })
    }

    pub fn next_name(&self, base: &str) -> String {
        let names: HashSet<_> = self.pins.iter().map(|p| p.label().to_lowercase()).collect();
        if !names.contains(&base.to_lowercase()) {
            return base.to_owned();
        }
        for n in 2..=names.len() + 2 {
            let name = format!("{base} {n}");
            if !names.contains(&name.to_lowercase()) {
                return name;
            }
        }
        unreachable!("more candidates than names")
    }

    pub fn create_group(&self, app: &App, name: &str) -> Option<(Self, u64)> {
        let name = name.trim_matches(|c: char| c.is_whitespace() && !c.is_control());
        if !app.valid() || !self.name_allowed(name, None) {
            return None;
        }
        let ids = self.pins.iter().filter_map(Pin::group).map(|g| g.id);
        let id = match ids.clone().max().unwrap_or(0).checked_add(1) {
            Some(next) => next,
            None => {
                // Imported IDs need not be consecutive or leave room at the top.
                let used: HashSet<_> = ids.collect();
                (1..=u64::MAX).find(|candidate| !used.contains(candidate))?
            }
        };
        let mut next = self.clone();
        let pos = next.remove_app(app).unwrap_or(next.pins.len());
        next.pins.insert(
            pos,
            Pin::Group(Group {
                id,
                name: name.into(),
                members: vec![app.clone()],
            }),
        );
        Some((next, id))
    }

    pub fn renamed(&self, id: u64, name: &str) -> Option<Self> {
        let name = name.trim_matches(|c: char| c.is_whitespace() && !c.is_control());
        if !self.name_allowed(name, Some(id)) {
            return None;
        }
        let mut next = self.clone();
        let Pin::Group(group) = &mut next.pins[self.group_index(id)?] else {
            return None;
        };
        group.name = name.to_owned();
        Some(next)
    }

    pub fn add_to(&self, id: u64, items: &[App]) -> Option<Self> {
        let group = self.group(id)?;
        let mut seen: HashSet<_> = group.members.iter().map(|a| a.id.as_str()).collect();
        if items.is_empty() || !items.iter().all(|a| a.valid() && seen.insert(&a.id)) {
            return None;
        }
        let mut next = self.clone();
        for app in items {
            next.remove_app(app);
        }
        let idx = next.group_index(id)?;
        let Pin::Group(group) = &mut next.pins[idx] else {
            return None;
        };
        group.members.extend_from_slice(items);
        Some(next)
    }

    pub fn extract(&self, id: u64, member: usize) -> Option<Self> {
        let i = self.group_index(id)?;
        let app = self.group(id)?.members.get(member)?.clone();
        let mut next = self.toggled(&app);
        let at = i + usize::from(self.group(id)?.members.len() > 1);
        next.pins.insert(at, Pin::App(app));
        Some(next)
    }

    pub fn ungroup(&self, id: u64) -> Option<Self> {
        let i = self.group_index(id)?;
        let mut next = self.clone();
        let Pin::Group(g) = next.pins.remove(i) else {
            return None;
        };
        next.pins.splice(i..i, g.members.into_iter().map(Pin::App));
        Some(next)
    }

    pub fn move_member(&self, id: u64, from: usize, delta: isize) -> Option<Self> {
        let to = from.checked_add_signed(delta)?;
        let mut next = self.clone();
        let Pin::Group(g) = &mut next.pins[self.group_index(id)?] else {
            return None;
        };
        if from >= g.members.len() || to >= g.members.len() {
            return None;
        }
        g.members.swap(from, to);
        Some(next)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Panel {
    pub width: i32,
    pub height: i32,
    pub columns: usize,
    pub per_page: usize,
    pub pages: usize,
}

impl Panel {
    pub fn fit(count: usize, width: i32) -> Self {
        Self::for_icons(count, width, false)
    }
    pub fn for_icons(count: usize, width: i32, large: bool) -> Self {
        let (cw, ch) = if large { (104, 100) } else { (88, 80) };
        let columns = (((width - 48) / cw).clamp(1, 4) as usize).min(count + 1);
        let rows = (count + 1).div_ceil(columns).clamp(1, 2);
        let per_page = (rows * columns - 1).max(1);
        let pages = count.div_ceil(per_page).max(1);
        Self {
            width: 24 + columns as i32 * cw,
            height: 64 + rows as i32 * ch + if pages > 1 { 36 } else { 0 },
            columns,
            per_page,
            pages,
        }
    }

    pub fn offset(&self, menu_width: i32, tile: (i32, i32, i32, i32)) -> (i32, i32) {
        let x = tile.0 + (tile.2 - self.width) / 2;
        (
            x.clamp(12, (menu_width - self.width - 12).max(12)),
            tile.1 - 8 - self.height,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app(n: usize) -> App {
        App {
            id: format!("ID{n}"),
            name: format!("App {n}"),
        }
    }
    fn root() -> Settings {
        Settings {
            pins: (1..=4).map(|n| Pin::App(app(n))).collect(),
            ..Default::default()
        }
    }
    #[test]
    fn grapheme_limit_counts_user_perceived_characters() {
        assert!(valid_name(&"👩‍💻".repeat(64)));
        assert!(!valid_name(&"а\u{301}".repeat(65)));
        assert!(!valid_name("work\nhome"));
        assert!(!valid_name(" "));
        assert!(root().create_group(&app(1), "Work\n").is_none());
        let (s, id) = root().create_group(&app(1), "  Work  ").unwrap();
        assert_eq!(s.group(id).unwrap().name, "Work");
        assert!(s.renamed(id, "\rName").is_none());
        assert!(root().create_group(&app(1), "app 2").is_none());
    }
    #[test]
    fn maximum_imported_id_still_allows_new_groups() {
        let (one, _) = root().create_group(&app(1), "First").unwrap();
        let (mut two, _) = one.create_group(&app(2), "Second").unwrap();
        let Pin::Group(group) = &mut two.pins[1] else {
            unreachable!()
        };
        group.id = u64::MAX;
        let (three, id) = two.create_group(&app(3), "Third").unwrap();
        assert_eq!(id, 2);
        assert_eq!(three.group(1).unwrap().name, "First");
        assert_eq!(three.group(u64::MAX).unwrap().name, "Second");
        assert_eq!(three.group(id).unwrap().members, [app(3)]);
    }

    #[test]
    fn moves_preserve_unique_members_and_replace_an_empty_group() {
        let (a, id) = root().create_group(&app(2), "Work").unwrap();
        let b = a.add_to(id, &[app(4), app(1)]).unwrap();
        assert_eq!(b.group_index(id), Some(0));
        assert_eq!(b.group(id).unwrap().members, [app(2), app(4), app(1)]);
        assert_eq!(b.pins.len(), 2);
        assert!(b.add_to(id, &[app(4)]).is_none());
        assert_eq!(
            b.ungroup(id).unwrap().pins,
            [2, 4, 1, 3].map(|n| Pin::App(app(n)))
        );
        let one = b.toggled(&app(4)).toggled(&app(1));
        assert_eq!(one.group(id).unwrap().members.len(), 1);
        assert_eq!(
            one.extract(id, 0).unwrap().pins,
            [Pin::App(app(2)), Pin::App(app(3))]
        );
        assert_eq!(one.toggled(&app(2)).pins, [Pin::App(app(3))]);
        assert_eq!(a.extract(id, 0).unwrap(), root());
    }
    #[test]
    fn move_between_groups_removes_only_last_member_of_source() {
        let (a, one) = root().create_group(&app(1), "One").unwrap();
        let (b, two) = a.create_group(&app(2), "Two").unwrap();
        let c = b.add_to(two, &[app(1)]).unwrap();
        assert!(c.group(one).is_none());
        assert_eq!(c.group(two).unwrap().members, [app(2), app(1)]);
        let d = c.move_member(two, 1, -1).unwrap();
        assert_eq!(d.group(two).unwrap().members, [app(1), app(2)]);
        assert!(d.renamed(two, "App 3").is_none());
        assert_eq!(
            d.renamed(two, "  Робота  ")
                .unwrap()
                .group(two)
                .unwrap()
                .name,
            "Робота"
        );
    }
    #[test]
    fn group_geometry_matches_the_approved_anchor_and_page_capacity() {
        for (n, w, h) in [
            (1, 200, 144),
            (2, 288, 144),
            (3, 376, 144),
            (4, 376, 224),
            (7, 376, 224),
            (8, 376, 260),
        ] {
            let panel = Panel::fit(n, 640);
            assert_eq!((panel.width, panel.height), (w, h));
            let (left, top) = panel.offset(640, (4, 64, 96, 88));
            assert_eq!(left, 12);
            assert_eq!(top + h + 8, 64);
        }
        assert_eq!(Panel::fit(15, 640).pages, 3);
    }
}
