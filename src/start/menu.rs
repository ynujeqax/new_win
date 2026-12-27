//! One menu instance represents one opening. Page positions are never persisted.
pub mod catalog;
pub mod results;
use super::{
    App,
    appearance::Appearance,
    calculation::{self, About, Calculation},
    commands::{self, Command, Hit},
    groups::{Group, Pin},
    reminders::{self, Reminder},
    search::{Index, Match, Reason, alias_match},
    settings::{Language, Settings},
    timer,
    web::Site,
};
#[cfg(windows)]
use crate::native::tasks::Task;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum View {
    Home,
    Catalog,
    Results,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Escape {
    Clear,
    Back,
    Close,
}

/// What the bar does for the query later.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Later {
    Timer(timer::Asked),
    Reminder(Reminder),
}

impl Later {
    fn parse(query: &str) -> Option<Self> {
        let timer = timer::parse(query).map(Self::Timer);
        timer.or_else(|| {
            let now = reminders::Moment::now()?;
            reminders::parse(query, now).map(Self::Reminder)
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Slot<'a> {
    App {
        app: &'a App,
        available: bool,
        reason: Reason,
    },
    Group(&'a Group),
    #[cfg(windows)]
    Name(&'a super::names::Candidate),
    /// A window that is open now.
    #[cfg(windows)]
    Window(&'a Task, Reason),
    Command(Command, Reason),
    /// The query itself is an address.
    Site(&'a Site),
    /// The query asks for a countdown or to be reminded.
    Timer(&'a Later),
}
impl<'a> Slot<'a> {
    pub fn app(self) -> Option<&'a App> {
        if let Self::App { app, .. } = self {
            Some(app)
        } else {
            None
        }
    }
    pub fn available(self) -> bool {
        !matches!(
            self,
            Self::App {
                available: false,
                ..
            }
        )
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub width: i32,
    pub max_height: i32,
    pub columns: usize,
    rows: usize,
    available: (i32, i32),
    large: bool,
}

impl Layout {
    /// Logical work area in DIPs. The caller converts shared *edges* to physical pixels.
    pub fn fit(width: i32, height: i32) -> Self {
        Self {
            width: 0,
            max_height: 0,
            columns: 1,
            rows: 1,
            available: (width, height),
            large: false,
        }
        .for_size(false)
    }

    pub fn for_size(self, large: bool) -> Self {
        let (max_w, max_h, cell, row, rest) = if large {
            (736, 512, 112, 108, 188)
        } else {
            (640, 424, 96, 88, 160)
        };
        let width = (self.available.0 - 24).clamp(1, max_w);
        let max_height = (self.available.1 - 24).clamp(1, max_h);
        Self {
            width,
            max_height,
            large,
            columns: ((width - 64) / cell).clamp(1, 6) as usize,
            rows: ((max_height - rest) / row).clamp(1, 3) as usize,
            ..self
        }
    }

    pub fn capacity(self, view: View) -> usize {
        if view == View::Catalog {
            let grid = self.catalog();
            grid.rows * grid.columns
        } else if view == View::Home {
            self.columns * self.rows
        } else {
            self.results().capacity
        }
    }
}

pub fn pixels(edge: i32, dpi: u32) -> i32 {
    let scaled = i64::from(edge) * i64::from(dpi);
    ((scaled + 48 * scaled.signum()) / 96) as i32
}

#[cfg(windows)]
#[derive(Debug, Default)]
pub enum Names {
    #[default]
    Disabled,
    Waiting,
    Scanning,
    Ready(super::names::Index),
    Failed,
}

#[derive(Debug)]
pub struct Menu {
    pub layout: Layout,
    pub settings: Settings,
    index: std::sync::Arc<Index>,
    matches: Vec<Hit>,
    selection: results::Selection,
    calculation: Option<Calculation>,
    #[cfg(windows)]
    path: Option<Result<super::paths::Query, super::paths::Issue>>,
    #[cfg(windows)]
    names: Names,
    #[cfg(windows)]
    windows: Vec<Task>,
    site: Option<Site>,
    timer: Option<Later>,
    catalog: bool,
    descending: bool,
    query: String,
    home_page: usize,
    catalog_page: usize,
    search_page: usize,
}

impl Menu {
    pub fn new(layout: Layout, settings: Settings) -> Self {
        Self {
            layout: layout.for_size(settings.appearance.large),
            settings,
            index: Default::default(),
            matches: Vec::new(),
            selection: Default::default(),
            calculation: None,
            #[cfg(windows)]
            path: None,
            #[cfg(windows)]
            names: Names::Disabled,
            #[cfg(windows)]
            windows: Vec::new(),
            site: None,
            timer: None,
            catalog: false,
            descending: false,
            query: String::new(),
            home_page: 0,
            catalog_page: 0,
            search_page: 0,
        }
    }

    pub fn replace_catalog(&mut self, index: Index) {
        self.index = index.into();
        self.search();
    }

    /// For the same programs, only opened more often since then. They keep their
    /// places on the screen until something else is typed.
    pub fn renew_catalog(&mut self, index: Index) {
        self.index = index.into();
    }

    pub fn change_settings(&mut self, next: Settings) {
        let changed = self.settings.language != next.language;
        let size_changed = self.settings.appearance.large != next.appearance.large;
        self.settings = next;
        if size_changed {
            self.resize(self.layout)
        }
        // The results include pinned folders.
        if changed || self.view() == View::Results {
            self.search()
        } else {
            self.clamp_pages()
        }
    }

    pub fn preview(&self, appearance: Appearance) -> Self {
        let mut settings = self.settings.clone();
        settings.appearance = appearance;
        let mut preview = Self::new(self.layout, settings);
        preview.index = self.index.clone();
        preview.reveal_pin(self.home_page * self.layout.capacity(View::Home));
        preview
    }

    pub fn resize(&mut self, layout: Layout) {
        let layout = layout.for_size(self.settings.appearance.large);
        let old_home = self.layout.capacity(View::Home);
        let old_list = self.layout.capacity(View::Catalog);
        let old_results = self.layout.capacity(View::Results);
        self.layout = layout;
        self.home_page = self.home_page * old_home / layout.capacity(View::Home);
        self.catalog_page = self.catalog_page * old_list / layout.capacity(View::Catalog);
        self.search_page = self.search_page * old_results / layout.capacity(View::Results);
        self.clamp_pages();
    }

    pub fn view(&self) -> View {
        if !self.query.trim().is_empty() {
            View::Results
        } else if self.catalog {
            View::Catalog
        } else {
            View::Home
        }
    }

    pub fn source_catalog(&self) -> bool {
        self.catalog
    }

    pub fn catalog(&self) -> &Index {
        &self.index
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn set_query(&mut self, query: String) {
        #[cfg(windows)]
        {
            self.path = super::paths::Query::parse(&query).transpose();
        }
        self.site = Site::parse(&query);
        self.timer = Later::parse(&query);
        self.query = query;
        self.selection = Default::default();
        self.search_page = 0;
        self.search();
    }

    pub fn calculation(&self) -> Option<&Calculation> {
        self.calculation.as_ref()
    }

    #[cfg(windows)]
    pub fn path_query(&self) -> Option<&Result<super::paths::Query, super::paths::Issue>> {
        self.path.as_ref()
    }

    #[cfg(windows)]
    pub fn names(&self) -> &Names {
        &self.names
    }

    #[cfg(windows)]
    pub fn searches_names(&self) -> bool {
        self.view() == View::Results && self.path.is_none() && self.calculation.is_none()
    }

    #[cfg(windows)]
    pub fn replace_names(&mut self, names: Names) {
        let update = matches!(self.names, Names::Ready(_)) || matches!(names, Names::Ready(_));
        self.names = names;
        if update && self.searches_names() {
            self.search();
        }
    }

    /// The windows that are open now. Nothing of them is ever saved.
    #[cfg(windows)]
    pub fn replace_windows(&mut self, windows: Vec<Task>) {
        self.windows = windows;
        if self.view() == View::Results {
            self.search();
        }
    }

    /// The titles that have the text. A guess never leads to a window.
    #[cfg(windows)]
    fn window_matches(&self) -> impl Iterator<Item = Hit> {
        self.windows.iter().enumerate().filter_map(|(index, task)| {
            let (reason, score) = alias_match(&self.query, std::iter::once(task.label()))?;
            (reason != Reason::Typo).then_some(Hit::Window(Match {
                index,
                reason,
                score,
            }))
        })
    }

    #[cfg(windows)]
    fn name_at(&self, index: usize) -> Option<&super::names::Candidate> {
        match &self.names {
            Names::Ready(indexed) => indexed.get(index),
            _ => None,
        }
    }

    /// The answer is the time in another city, or so long from now.
    pub fn runs(&self) -> bool {
        matches!(&self.timer, Some(Later::Reminder(_)))
            || matches!(&self.calculation, Some(Ok(a)) if matches!(a.about, About::Time(_)))
    }

    pub fn next_minute(&mut self) {
        if self.runs() {
            self.timer = Later::parse(&self.query);
            self.search();
        }
    }

    fn search(&mut self) {
        #[cfg(windows)]
        if self.path.is_some() {
            // A missing or invalid path must never fall back to a program.
            self.calculation = None;
            self.matches.clear();
            self.clamp_pages();
            return;
        }
        let language = self.settings.language;
        self.calculation = calculation::evaluate(&self.query, language)
            .filter(|answer| answer.is_ok() || self.site.is_none())
            .or_else(|| super::colors::answer(&self.query).map(Ok));
        #[cfg(windows)]
        if self.calculation.is_none() && !self.query.is_empty() {
            let uk = language == Language::Ukrainian;
            let now = crate::native::clock::local(uk);
            let day = now.and_then(|now| super::dates::answer(&self.query, uk, now.today));
            let other = day.or_else(|| super::cities::answer(&self.query, uk));
            self.calculation = other.map(Ok);
        }
        self.matches = if self.calculation.is_some() || self.view() == View::Home {
            Vec::new()
        } else if self.view() == View::Catalog {
            self.index
                .ordered(self.settings.language, self.descending)
                .into_iter()
                .map(Hit::App)
                .collect()
        } else {
            commands::results(&self.index, &self.query)
        };
        if self.view() == View::Results && self.calculation.is_none() {
            #[cfg(windows)]
            if let Names::Ready(names) = &self.names {
                self.matches
                    .extend(names.matches(&self.query).map(Hit::Name));
            }
            let folders = self.folder_matches();
            self.matches.extend(folders);
            #[cfg(windows)]
            {
                let windows: Vec<_> = self.window_matches().collect();
                self.matches.extend(windows);
            }
            self.matches
                .extend(self.site.is_some().then_some(Hit::Site));
            self.matches
                .extend(self.timer.is_some().then_some(Hit::Timer));
            self.matches.sort_by_key(|hit| (hit.rank(), hit.priority()));
        }
        self.restore_selection();
        self.clamp_pages();
    }

    fn pinned_folders(&self) -> impl Iterator<Item = &App> {
        let apps = self.settings.pins.iter().flat_map(Pin::members);
        apps.filter(|app| app.folder().is_some())
    }

    /// Pinned folders that the file search has not found itself. Its results
    /// offer more actions.
    fn folder_matches(&self) -> Vec<Hit> {
        self.pinned_folders()
            .enumerate()
            .filter_map(|(index, app)| {
                let name = std::iter::once(app.name.as_str());
                let (reason, score) = alias_match(&self.query, name)?;
                let found = self.matches.iter().any(|hit| self.shows_folder(hit, app));
                (!found).then_some(Hit::Folder(Match {
                    index,
                    reason,
                    score,
                }))
            })
            .collect()
    }

    /// The same folder can be a pin at first and a file result later.
    fn shows_folder(&self, hit: &Hit, app: &App) -> bool {
        match hit {
            Hit::Folder(m) => self.pinned_folders().nth(m.index) == Some(app),
            #[cfg(windows)]
            Hit::Name(m) => {
                self.name_at(m.index)
                    .zip(app.folder())
                    .is_some_and(|(found, folder)| {
                        let path = found.item().path().as_os_str();
                        path.eq_ignore_ascii_case(folder)
                    })
            }
            _ => false,
        }
    }

    pub fn toggle_catalog(&mut self) {
        self.catalog = !self.catalog;
        self.catalog_page = 0;
        self.set_query(String::new());
    }

    pub fn escape(&self) -> Escape {
        if !self.query.is_empty() {
            Escape::Clear
        } else if self.catalog {
            Escape::Back
        } else {
            Escape::Close
        }
    }

    pub fn height(&self) -> i32 {
        if self.view() != View::Home || !self.settings.appearance.compact {
            return self.layout.max_height;
        }
        let rows = self
            .settings
            .pins
            .len()
            .div_ceil(self.layout.columns)
            .clamp(1, self.layout.rows);
        let (base, cell) = if self.layout.large {
            (188, 108)
        } else {
            (160, 88)
        };
        (base + cell * rows as i32).min(self.layout.max_height)
    }

    /// Local logical x, y, width, height of a visible pin or result.
    pub fn bounds(&self, slot: usize) -> (i32, i32, i32, i32) {
        let w = self.layout.width;
        if self.view() == View::Catalog {
            return self.layout.catalog().slot(slot);
        }
        if self.view() == View::Results {
            return self.layout.results().bounds(slot);
        }
        let cols = self.layout.columns.min(self.settings.pins.len()).max(1);
        let (cw, ch) = self.settings.appearance.cell();
        let top = if self.layout.large {
            (self.height() - 62 - 24 - 108).clamp(78, 98)
        } else {
            79
        };
        let start = (w - cw * cols as i32) / 2;
        (
            start + cw * (slot % cols) as i32,
            top + ch * (slot / cols) as i32,
            cw,
            ch,
        )
    }

    pub fn page(&self) -> usize {
        match self.view() {
            View::Home => self.home_page,
            View::Catalog => self.catalog_page,
            View::Results => self.search_page,
        }
    }

    pub fn has_duplicate_name(&self, name: &str) -> bool {
        self.index.repeated(name)
    }

    pub fn count(&self) -> usize {
        if self.view() == View::Home {
            self.settings.pins.len()
        } else {
            self.matches.len()
        }
    }

    pub fn pages(&self) -> usize {
        self.count()
            .div_ceil(self.layout.capacity(self.view()))
            .max(1)
    }

    fn clamp_pages(&mut self) {
        self.home_page = self
            .home_page
            .min(self.settings.pins.len().saturating_sub(1) / self.layout.capacity(View::Home));
        let last = self.matches.len().saturating_sub(1) / self.layout.capacity(self.view());
        match self.view() {
            View::Catalog => self.catalog_page = self.catalog_page.min(last),
            View::Results => self.search_page = self.search_page.min(last),
            _ => {}
        }
    }

    pub fn turn(&mut self, delta: isize) -> bool {
        let next = self
            .page()
            .saturating_add_signed(delta)
            .min(self.pages() - 1);
        if next == self.page() {
            return false;
        }
        match self.view() {
            View::Home => self.home_page = next,
            View::Catalog => self.catalog_page = next,
            View::Results => self.search_page = next,
        }
        true
    }

    pub fn reveal_pin(&mut self, index: usize) {
        self.home_page = index / self.layout.capacity(View::Home);
        self.clamp_pages();
    }

    pub fn visible(&self) -> usize {
        let capacity = self.layout.capacity(self.view());
        self.count()
            .saturating_sub(self.page() * capacity)
            .min(capacity)
    }

    /// The programs that the next step shows: the first page of the whole list,
    /// or the page after this one.
    pub fn ahead(&self) -> impl Iterator<Item = &App> {
        let count = self.layout.capacity(View::Catalog);
        let first = match self.view() {
            View::Home => Some(0),
            View::Catalog => Some((self.catalog_page + 1) * count),
            View::Results => None,
        };
        first.into_iter().flat_map(move |first| {
            let all = self.index.ordered(self.settings.language, self.descending);
            let next = all.into_iter().skip(first).take(count);
            next.filter_map(|m| self.index.get(m.index))
        })
    }

    /// A group mark uses the first two installed apps in the owner's order.
    pub fn group_preview<'a>(&'a self, group: &'a Group) -> impl Iterator<Item = &'a App> {
        group
            .members
            .iter()
            .filter(|a| self.index.available(a))
            .take(2)
    }

    pub fn slot(&self, slot: usize) -> Option<Slot<'_>> {
        if slot >= self.visible() {
            return None;
        }
        let i = self.page() * self.layout.capacity(self.view()) + slot;
        if self.view() == View::Home {
            Some(match self.settings.pins.get(i)? {
                Pin::App(app) => Slot::App {
                    app,
                    available: self.index.available(app),
                    reason: Reason::Literal,
                },
                Pin::Group(group) => Slot::Group(group),
            })
        } else {
            self.match_slot(i)
        }
    }

    fn match_slot(&self, i: usize) -> Option<Slot<'_>> {
        Some(match *self.matches.get(i)? {
            Hit::App(m) => Slot::App {
                app: self.index.get(m.index)?,
                available: true,
                reason: m.reason,
            },
            Hit::Folder(m) => Slot::App {
                app: self.pinned_folders().nth(m.index)?,
                available: true,
                reason: m.reason,
            },
            Hit::Command(command, reason, _) => Slot::Command(command, reason),
            #[cfg(windows)]
            Hit::Name(m) => Slot::Name(self.name_at(m.index)?),
            #[cfg(windows)]
            Hit::Window(m) => Slot::Window(self.windows.get(m.index)?, m.reason),
            Hit::Site => Slot::Site(self.site.as_ref()?),
            Hit::Timer => Slot::Timer(self.timer.as_ref()?),
        })
    }

    /// Whether others are as good as the first match. A program goes before the
    /// pages and tools that only have the same letters somewhere. An open
    /// window, an address and a timer never stand in the way of what was found
    /// before them.
    pub fn ambiguous(&self) -> bool {
        let Some((first, others)) = self.matches.split_first() else {
            return false;
        };
        let (reason, score) = first.rank();
        let program = matches!(first, Hit::App(_)) && reason != Reason::Typo && score > 0;
        others
            .iter()
            .take_while(|hit| hit.rank() == first.rank())
            .any(|hit| match hit {
                Hit::Command(..) => !program,
                Hit::Site | Hit::Timer => false,
                #[cfg(windows)]
                Hit::Window(_) => matches!(first, Hit::Window(_)),
                _ => true,
            })
    }

    /// The same for a tool or a page of settings. A command of Windows and a
    /// guessed name wait for an explicit choice.
    pub fn default_command(&self) -> Option<Command> {
        let first = self.page() == 0 && self.selected_slot() == Some(0) && !self.ambiguous();
        match self.selected()? {
            Slot::Command(Command::Winver, _) | Slot::Command(_, Reason::Typo) => None,
            Slot::Command(cmd, _) if first => Some(cmd),
            _ => None,
        }
    }

    /// Enter from the editor is only a shortcut for a unique best search result.
    pub fn default_target(&self) -> Option<&App> {
        if self.view() != View::Results || self.page() != 0 || self.selected_slot() != Some(0) {
            return None;
        }
        let (Hit::App(first) | Hit::Folder(first)) = *self.matches.first()? else {
            return None;
        };
        if first.reason == Reason::Typo || self.ambiguous() {
            return None;
        }
        self.match_slot(0)?.app()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps(count: usize) -> Vec<App> {
        (0..count)
            .map(|n| App {
                id: format!("id{n}"),
                name: format!("test {n:02}"),
            })
            .collect()
    }
    fn menu(count: usize) -> Menu {
        let mut m = Menu::new(
            Layout::fit(2560, 1392),
            Settings {
                pins: apps(count).into_iter().map(Pin::App).collect(),
                ..Default::default()
            },
        );
        m.replace_catalog(Index::new(apps(count.max(30))));
        m
    }

    #[test]
    fn offsets_round_symmetrically_at_fractional_dpi() {
        for dpi in [96, 120, 144, 168, 192, 240, 288] {
            for edge in 0..=512 {
                assert_eq!(pixels(-edge, dpi), -pixels(edge, dpi));
            }
        }
    }

    #[test]
    fn compact_boundaries_and_slot_alignment() {
        for (n, height, pages, x) in [
            (0, 248, 1, 0),
            (1, 248, 1, 272),
            (5, 248, 1, 80),
            (6, 248, 1, 32),
            (7, 336, 1, 32),
            (12, 336, 1, 32),
            (13, 424, 1, 32),
            (17, 424, 1, 32),
            (18, 424, 1, 32),
            (19, 424, 2, 32),
            (27, 424, 2, 32),
            (36, 424, 2, 32),
            (37, 424, 3, 32),
            (99, 424, 6, 32),
        ] {
            let mut m = menu(n);
            assert_eq!((m.height(), m.pages()), (height, pages));
            assert_eq!(m.visible(), n.min(18));
            if n != 0 {
                assert_eq!(m.bounds(0).0, x);
            }
            assert!(!m.turn(-1));
            m.turn(100);
            assert_eq!(m.page(), pages - 1);
            assert!(!m.turn(1));
            if n > 18 {
                assert_eq!(m.bounds(0).0, 32);
            }
        }
    }

    #[test]
    fn empty_home_focus_does_not_reveal_catalog() {
        let mut m = menu(0);
        assert_eq!(m.visible(), 0);
        m.set_query("  ".into());
        assert_eq!(m.height(), 248);
        assert_eq!(m.visible(), 0);
        assert_eq!(m.escape(), Escape::Clear);
        m.set_query("  t".into());
        assert_eq!(m.height(), 424);
        assert_eq!(m.view(), View::Results);
        m.set_query(String::new());
        assert_eq!(m.escape(), Escape::Close);
        assert_eq!(m.visible(), 0);
    }

    #[test]
    fn clearing_query_restores_source_and_full_reopen_resets_page() {
        let mut m = menu(19);
        m.replace_catalog(Index::new(apps(73)));
        m.turn(1);
        m.toggle_catalog();
        m.turn(2);
        m.set_query("test 09".into());
        assert_eq!(m.default_target().unwrap().id, "id9");
        assert_eq!(m.page(), 0);
        m.set_query(String::new());
        assert_eq!((m.escape(), m.page()), (Escape::Back, 2));
        m.toggle_catalog();
        assert_eq!((m.view(), m.page(), m.visible()), (View::Home, 1, 1));
        m.set_query("irrelevant".into());
        assert!(m.default_target().is_none());
        m.set_query(String::new());
        assert_eq!(m.page(), 1);
        let reopened = Menu::new(m.layout, m.settings);
        assert_eq!(reopened.page(), 0);
    }

    #[test]
    fn changing_locale_or_query_replaces_math_and_never_launches_a_stale_app() {
        let mut m = menu(19);
        m.turn(1);
        m.set_query("test 01".into());
        assert!(m.default_target().is_some());
        m.set_query("2,5 ГіБ у МіБ".into());
        assert!(m.calculation().unwrap().is_err());
        assert!(m.default_target().is_none());
        let mut settings = m.settings.clone();
        settings.language = crate::start::settings::Language::Ukrainian;
        m.change_settings(settings);
        assert_eq!(m.calculation().unwrap().as_ref().unwrap().number, "2560");
        assert_eq!(m.visible(), 0);
        m.set_query(String::new());
        assert_eq!(m.page(), 1);
        assert!(m.calculation().is_none());
    }

    #[test]
    fn deleting_last_slot_clamps_page_and_missing_app_is_retained() {
        let mut m = menu(19);
        m.turn(1);
        m.replace_catalog(Index::new(apps(5)));
        assert!(!m.slot(0).unwrap().available());
        assert!(m.slot(1).is_none());
        let settings = m.settings.toggled(m.slot(0).unwrap().app().unwrap());
        m.change_settings(settings);
        assert_eq!(m.page(), 0);
        assert_eq!(m.visible(), 18);
    }

    #[test]
    fn ambiguous_results_require_explicit_selection() {
        let mut m = menu(0);
        m.set_query("test".into());
        assert!(m.default_target().is_none());
        m.set_query("test 01".into());
        let mut duplicates = apps(2);
        duplicates[0].name = duplicates[1].name.clone();
        m.replace_catalog(Index::new(duplicates));
        assert!(m.default_target().is_none());
        assert_ne!(
            m.slot(0).unwrap().app().unwrap().id,
            m.slot(1).unwrap().app().unwrap().id
        );
    }

    #[test]
    fn a_page_of_settings_does_not_keep_enter_from_a_program() {
        let mut m = menu(0);
        let app = |id: &str, name: &str| App {
            id: id.into(),
            name: name.into(),
        };
        let mut known = vec![app("steam", "Steam")];
        m.replace_catalog(Index::new(known.clone()));
        // Startup apps and Storage start with the same letters.
        for text in ["st", "іе"] {
            m.set_query(text.into());
            assert!(m.count() > 1, "{text}");
            assert_eq!(m.default_target().unwrap().id, "steam", "{text}");
        }
        // Two programs, and a program and a page of one name, still wait.
        known.extend([app("own", "Storage"), app("stats", "Stats")]);
        m.replace_catalog(Index::new(known));
        for text in ["st", "storage"] {
            m.set_query(text.into());
            assert!(m.default_target().is_none(), "{text}");
        }
    }

    #[test]
    fn large_icons_preserve_source_and_use_the_available_space() {
        for (n, height) in [(0, 296), (1, 296), (7, 404), (13, 512), (19, 512)] {
            let m = menu(n);
            let big = m.preview(Appearance {
                large: true,
                ..Default::default()
            });
            assert_eq!((big.layout.width, big.height()), (736, height));
            assert_eq!(big.layout.capacity(View::Results), 7);
            assert_eq!(big.bounds(0).1, 98);
            if n > 6 {
                assert_eq!(big.bounds(0), (32, 98, 112, 108));
            }
            assert_eq!(m.layout.width, 640);
        }
        let mut m = menu(37);
        m.resize(Layout::fit(665, 1010));
        assert!(m.turn(1));
        let big = m.preview(Appearance {
            large: true,
            ..Default::default()
        });
        assert_eq!(big.layout.columns, 5);
        assert!((0..big.visible()).any(|slot| big.slot(slot).unwrap().app().unwrap().id == "id18"));
        assert_eq!(m.page(), 1);
        // Large icons have the pixels of the usual ones at 150 %, but
        // stand closer.
        let look = |large| Appearance {
            large,
            ..Default::default()
        };
        let shown = |large, dpi| {
            let (w, h) = look(large).cell();
            [look(large).icon(), w, h].map(|n| pixels(n, dpi))
        };
        assert_eq!(shown(false, 144), [48, 144, 132]);
        assert_eq!(shown(true, 96), [48, 112, 108]);
        assert_eq!(shown(true, 120)[0], 60);
        let fixed = menu(1).preview(Appearance {
            compact: false,
            ..Default::default()
        });
        assert_eq!(fixed.height(), 424);
        assert_eq!(fixed.visible(), 1);
    }

    #[test]
    fn scaling_rounds_shared_edges_and_keeps_the_first_pin_on_resize() {
        for (dpi, x1, x2) in [
            (96, 22, 618),
            (120, 28, 773),
            (144, 33, 927),
            (168, 39, 1082),
            (192, 44, 1236),
        ] {
            assert_eq!((pixels(22, dpi), pixels(618, dpi)), (x1, x2));
        }
        let mut m = menu(37);
        m.turn(1);
        m.resize(Layout::fit(600, 400));
        assert_eq!(m.layout.columns, 5);
        assert_eq!(m.layout.capacity(View::Home), 10);
        assert!((0..m.visible()).any(|i| m.slot(i).unwrap().app().unwrap().id == "id18"));
    }
}
