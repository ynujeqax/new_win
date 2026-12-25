//! All apps uses column-major blocks. A search has its own row height and page.
use super::{Layout, Menu, View};

#[derive(Debug, Clone, Copy)]
pub struct Catalog {
    pub rows: usize,
    pub columns: usize,
    pub top: i32,
    pub step: i32,
    pub width: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scroll {
    pub track: i32,
    pub length: i32,
    pub offset: i32,
}

impl Catalog {
    pub fn slot(&self, i: usize) -> (i32, i32, i32, i32) {
        let col = (i / self.rows) as i32;
        let row = (i % self.rows) as i32;
        (
            18 + col * (self.width + 9),
            self.top + row * self.step,
            self.width,
            self.step - 2,
        )
    }
}

impl Layout {
    pub fn catalog(self) -> Catalog {
        let (top, step, footer, min_width) = if self.large {
            (116, 38, 62, 204)
        } else {
            (102, 32, 56, 172)
        };
        let rows = ((self.max_height - top - footer - 10) / step).clamp(1, 8) as usize;
        let span = (self.width - 49 + 9).max(10);
        let columns = (span / (min_width + 9)).clamp(1, 3) as usize;
        Catalog {
            rows,
            columns,
            top,
            step,
            width: span / (columns as i32) - 9,
        }
    }
}

impl Menu {
    pub fn descending(&self) -> bool {
        self.descending
    }
    /// Preserve the chosen identity, including a second app with the same title.
    pub fn reverse_catalog(&mut self, slot: usize) -> Option<usize> {
        if self.view() != View::Catalog || self.visible() == 0 {
            return None;
        }
        let cap = self.layout.capacity(View::Catalog);
        let old = self.catalog_page * cap + slot.min(self.visible() - 1);
        let new = self.matches.len() - 1 - old;
        self.descending = !self.descending;
        self.matches.reverse();
        self.catalog_page = new / cap;
        Some(new % cap)
    }

    pub fn scroll(&self) -> Option<Scroll> {
        if self.view() != View::Catalog || self.pages() < 2 {
            return None;
        }
        let layout = self.layout.catalog();
        let track = layout.step * layout.rows as i32 - 10;
        let cap = self.layout.capacity(View::Catalog);
        let length = ((track as usize * cap / self.count()) as i32)
            .max(28)
            .min(track - 1);
        let offset = ((track - length) as usize * self.page() / (self.pages() - 1)) as i32;
        Some(Scroll {
            track,
            length,
            offset,
        })
    }

    pub fn scroll_to(&mut self, thumb_top: i32) -> bool {
        let Some(s) = self.scroll() else { return false };
        let travel = s.track - s.length;
        let p = thumb_top.clamp(0, travel) as usize;
        let page = (p * (self.pages() - 1) + travel as usize / 2) / travel as usize;
        if self.catalog_page == page {
            return false;
        }
        self.catalog_page = page;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::start::{
        App,
        search::Index,
        settings::{Language, Settings},
    };
    fn catalog(n: usize) -> Menu {
        let mut m = Menu::new(Layout::fit(1920, 1080), Settings::default());
        m.replace_catalog(Index::new(
            (0..n)
                .map(|i| App {
                    id: i.to_string(),
                    name: format!("Test {i}"),
                })
                .collect(),
        ));
        m.toggle_catalog();
        m
    }
    #[test]
    fn three_columns_down_then_right_and_scroll_ends() {
        let mut m = catalog(52);
        assert_eq!(m.visible(), 24);
        assert_eq!(m.bounds(0), (18, 102, 191, 30));
        assert_eq!(m.bounds(7), (18, 326, 191, 30));
        assert_eq!(m.bounds(8), (218, 102, 191, 30));
        assert_eq!(m.bounds(23), (418, 326, 191, 30));
        let s = m.scroll().unwrap();
        assert_eq!(
            s,
            Scroll {
                track: 246,
                length: 113,
                offset: 0
            }
        );
        assert!(m.scroll_to(2000));
        assert_eq!(m.page(), 2);
        assert_eq!(m.visible(), 4);
        let s = m.scroll().unwrap();
        assert_eq!(s.offset + s.length, s.track);
        assert!(m.scroll_to(-54));
        assert_eq!(m.page(), 0);
        assert!(catalog(24).scroll().is_none());
    }
    #[test]
    fn reverse_and_resize_keep_context_and_clear_restores_page() {
        let mut m = catalog(75);
        m.turn(1);
        let id = m.slot(2).unwrap().app().unwrap().id.clone();
        assert_eq!(id, "26");
        let slot = m.reverse_catalog(2).unwrap();
        assert_eq!(m.slot(slot).unwrap().app().unwrap().id, id);
        let saved = m.page();
        m.set_query("Test".to_owned());
        m.turn(6);
        m.resize(Layout::fit(1920, 1080));
        assert_eq!(m.page(), 6);
        m.set_query(String::new());
        assert!(m.descending());
        assert_eq!(m.page(), saved);
        m.resize(Layout::fit(400, 340));
        assert_eq!(m.layout.catalog().columns, 1);
        assert_eq!(m.layout.catalog().rows, 4);
        assert_eq!(m.slot(0).unwrap().app().unwrap().id, id);
    }
    #[test]
    fn locale_and_natural_numbers_and_duplicate_titles() {
        let mut m = Menu::new(
            Layout::fit(1200, 1000),
            Settings {
                language: Language::Ukrainian,
                ..Default::default()
            },
        );
        let names = [
            "Їжа",
            "Єнот",
            "1",
            "12",
            "2",
            "Гора",
            "Ґанок",
            "Ім’я",
            "Екран",
            "Єнот",
        ];
        m.replace_catalog(Index::new(
            names
                .iter()
                .enumerate()
                .map(|(i, &name)| App {
                    id: i.to_string(),
                    name: name.into(),
                })
                .collect(),
        ));
        m.toggle_catalog();
        let result: Vec<_> = (0..m.visible())
            .map(|i| m.slot(i).unwrap().app().unwrap().name.as_str())
            .collect();
        assert_eq!(
            result,
            [
                "1",
                "2",
                "12",
                "Гора",
                "Ґанок",
                "Екран",
                "Єнот",
                "Єнот",
                "Ім’я",
                "Їжа"
            ]
        );
        let i = m.reverse_catalog(7).unwrap();
        assert_eq!(m.slot(i).unwrap().app().unwrap().id, "9");
    }
}
