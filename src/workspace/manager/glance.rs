//! A short look at what the chosen process has open, under the table with the
//! users of the file. Everything is on the page with its handles.
use super::*;
use crate::workspace::{
    chrome::{Face, Text},
    controls::{self, Grid, Rows, sheet::Sheet},
};
use new_win::native::handles::{self as native, Handle, Handles, Kind};

const LINES: usize = 12;
/// The heights of the header and of one row.
const HEAD: i32 = 40;
const ROW: i32 = 42;
/// The button with the space over it.
const ALL: i32 = 51;
/// From the heading to the list.
const BELOW_TITLE: i32 = 45;

pub(super) struct Glance {
    pub access: Option<u32>,
    /// How many of the first lines are of the checked file.
    same: usize,
    lines: Vec<Handle>,
    total: usize,
}

impl Glance {
    /// The first handle of the checked file.
    pub(super) fn handle(&self) -> Option<usize> {
        self.lines
            .first()
            .filter(|_| self.same > 0)
            .map(|h| h.value)
    }

    /// The checked file, then other files. Those of Windows say the least.
    pub(super) fn new(all: Handles, file: &Path) -> Self {
        let windows = std::env::var("SystemRoot").unwrap_or_default();
        let windows = format!("{}\\", windows.to_lowercase());
        let same = native::of(file);
        let (access, total) = (all.access(file), all.found.len());
        let mut lines = all.found;
        // The rest are objects with names only for programmers. The page with
        // all handles has them.
        lines.retain(|h| {
            let known = matches!(
                h.kind,
                Kind::File | Kind::Folder | Kind::Pipe | Kind::Device | Kind::Key
            );
            known && h.name.is_some()
        });
        lines.sort_by_cached_key(|h| {
            let system = |name: &String| name.to_lowercase().starts_with(&windows);
            let own =
                matches!(h.kind, Kind::File | Kind::Folder) && !h.name.as_ref().is_some_and(system);
            (!same(h), !own)
        });
        lines.truncate(LINES);
        Self {
            access,
            same: lines.iter().filter(|h| same(h)).count(),
            lines,
            total,
        }
    }
}

/// The lines and how many of the first ones are of the checked file.
struct Lines(Vec<(&'static str, u32, Vec<String>)>, usize);

impl Rows for Lines {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn value(&self, row: usize, column: usize) -> String {
        let text = self.0.get(row).and_then(|row| row.2.get(column));
        text.cloned().unwrap_or_default()
    }
    fn icon(&self, row: usize) -> Option<(&'static str, u32)> {
        self.0.get(row).map(|row| (row.0, row.1))
    }
    fn ground(&self, row: usize) -> Option<u32> {
        (row < self.1).then_some(0x1e1e1e)
    }
    fn plain(&self, row: usize) -> bool {
        row >= self.1
    }
    fn ruled(&self) -> bool {
        true
    }
}

pub(super) fn create(win: &mut Window) -> Result<()> {
    win.label(GLANCE_TITLE)?;
    win.lettering(GLANCE_TITLE, Text::Section);
    win.canvas(GLANCE_COUNT)?;
    win.enable(GLANCE_COUNT, false);
    win.later(GLANCE, table);
    win.button(GLANCE_ALL, "")
}

fn table(win: &Window) -> Result<()> {
    win.list(
        GLANCE,
        &[
            ("Name", "Назва"),
            ("Type", "Тип"),
            ("Access", "Доступ"),
            ("Handle", "Дескриптор"),
        ],
        &[],
    )?;
    win.name_table(GLANCE, ("Open handles", "Відкриті дескриптори"));
    let list = win.child(GLANCE);
    controls::header_height(list, HEAD as usize);
    let grid = Grid {
        row: ROW,
        icon: 20,
        name: 49,
        head: 21,
        lead: 3,
        inset: 7,
        trail: 9,
        second: None,
        end: 9,
        path: None,
        strong: true,
        large: false,
        cards: false,
    };
    controls::grid(list, GLANCE, grid);
    Ok(())
}

/// What has room under `rows` processes of a table that would go from `top` to
/// `bottom`.
#[derive(Debug, PartialEq)]
struct Places {
    title: i32,
    lines: usize,
    /// The button for all handles.
    all: bool,
}

fn places(rows: usize, top: i32, bottom: i32) -> Option<Places> {
    let title = top + scope::HEAD + scope::ROW * rows as i32 + 49;
    let room = bottom - title - BELOW_TITLE - HEAD;
    [true, false].into_iter().find_map(|all| {
        let lines = (room - if all { ALL + 10 } else { 8 }) / ROW;
        (lines >= 1).then_some(Places {
            title,
            lines: (lines as usize).min(LINES),
            all,
        })
    })
}

impl Manager {
    fn glanced(&self, win: &Window) -> Option<(look::Instance, String)> {
        let Some(Ok(data)) = self.report.as_ref().filter(|_| self.scoped()) else {
            return None;
        };
        let n = win.selection(USERS)?;
        let name = match data.report.users[n].application.as_str() {
            "" => data.owner(n)?.label.trim(),
            name => name,
        };
        Some((data.instance(n)?, name.to_owned()))
    }

    /// The button for all handles of the chosen process has its place under
    /// the table.
    pub(super) fn has_button(&self, win: &Window) -> bool {
        let bottom = win.area(1008).h - 46;
        win.placed(TABLE)
            .filter(|_| self.glanced(win).is_some())
            .and_then(|[_, top, ..]| places(self.model.rows.len(), top, bottom))
            .is_some_and(|place| place.all)
    }

    /// The processes keep their place. Without room for one line the button
    /// for all handles in the side panel is enough.
    pub(super) fn layout_glance(&self, win: &Window) {
        if !self.scoped() || !self.processes_visible(win) || win.minimized() {
            return;
        }
        let Some([x, top, width, _]) = win.placed(TABLE) else {
            return;
        };
        let bottom = win.area(1008).h - 46;
        let found = self.glanced(win).filter(|_| !self.users_gone());
        let place = places(self.model.rows.len(), top, bottom);
        let Some(((user, name), place)) = found.zip(place) else {
            if matches!(win.focused(), GLANCE | GLANCE_ALL) {
                win.focus(TABLE);
            }
            for id in [GLANCE, GLANCE_TITLE, GLANCE_COUNT, GLANCE_ALL] {
                win.hide(id);
            }
            return win.place(TABLE, x, top, width, bottom - top);
        };
        let title = place.title;
        win.place(TABLE, x, top, width, title - 28 - top);
        win.rule([x + 21, title - 24, width - 41, 1]);
        win.place(GLANCE_TITLE, x + 21, title, width - 221, 28);
        win.place(GLANCE_COUNT, x + width - 196, title + 5, 180, 20);
        // The button follows the lines, so it waits until they are known.
        let open = self.look.open.get(&user).and_then(Option::as_ref);
        let lines = open.map_or(place.lines, |g| g.lines.len().min(place.lines));
        let height = HEAD + ROW * lines as i32 + 2;
        win.place(GLANCE, x, title + BELOW_TITLE, width, height);
        if place.all && open.is_some() {
            let all = win.tr("View all handles", "Усі дескриптори");
            win.tool(GLANCE_ALL, Face::Tool, "\u{f168}", all, false);
            let (y, width) = (
                title + BELOW_TITLE + height + 15,
                foot::command_width(win, all, true),
            );
            win.place(GLANCE_ALL, x + 21, y, width, 32);
        } else {
            if win.focused() == GLANCE_ALL {
                win.focus(TABLE);
            }
            win.hide(GLANCE_ALL);
        }
        win.widths(GLANCE, &[width - 407, 129, 178, 100]);
        self.show_glance(win, user, &name, lines);
    }

    fn show_glance(&self, win: &Window, user: look::Instance, name: &str, room: usize) {
        let open = self.look.open.get(&user);
        let known = open.and_then(Option::as_ref);
        let about: String = match (open, known) {
            (None, _) => win.tr("Reading…", "Зчитування…").into(),
            (_, None) => win
                .tr("Windows does not show them", "Windows їх не показує")
                .into(),
            (_, Some(g)) => format!("{room} {} {}", win.tr("of", "з"), g.total),
        };
        let title = win.tr("Open handles in", "Відкриті дескриптори:");
        win.text(GLANCE_TITLE, &format!("{title} {name}"));
        let count = controls::Button {
            sheet: Some(Rc::new(Sheet::Note {
                end: Some((about.clone(), 0)),
            })),
            ..Default::default()
        };
        win.draw_button(GLANCE_COUNT, &about, count);
        let lines = known.map_or(&[][..], |g| &g.lines[..room]);
        let rows = lines.iter().enumerate().map(|(n, h)| {
            // The checked file has the colour of the advice about it.
            let (mark, color) = match known {
                Some(g) if n < g.same => ("\u{e72e}", 0xffca89),
                _ => (handles::mark(h), 0xc0c0c0),
            };
            let text = vec![
                handles::title(h).unwrap_or_default().to_owned(),
                handles::kind(win, h),
                handles::access(win, h),
                format!("0x{:04X}", h.value),
            ];
            (mark, color, text)
        });
        // Another process starts without a chosen line.
        let now = Some((user, known.is_some()));
        let selected = (self.look.glanced.replace(now) == now)
            .then(|| win.selection(GLANCE))
            .flatten();
        let same = known.map_or(0, |g| g.same);
        let rows = Lines(rows.collect(), same);
        win.rows(GLANCE, Rc::new(rows), selected, false);
    }

    /// Everything the chosen process has open, with the checked file chosen.
    pub(super) fn open_checked(&mut self, win: &Window) {
        let user = match &self.report {
            Some(Ok(data)) => win.selection(USERS).and_then(|n| data.instance(n)),
            _ => None,
        };
        let open = user.and_then(|user| self.look.open.get(&user)?.as_ref());
        self.open_handles(win, open.and_then(Glance::handle));
    }

    /// The same line among everything the process has open.
    pub(super) fn open_glance(&mut self, win: &Window) {
        let value = self.glanced(win).and_then(|(user, _)| {
            let glance = self.look.open.get(&user)?.as_ref()?;
            Some(glance.lines.get(win.selection(GLANCE)?)?.value)
        });
        if value.is_some() {
            self.open_handles(win, value);
            win.focus(handles::LIST);
        }
    }

    fn open_handles(&mut self, win: &Window, value: Option<usize>) {
        self.open_owner_properties(win);
        if let Some(page) = &mut self.properties {
            page.open.selected = value;
        }
        self.open_tab(win, properties::Tab::Handles);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handle(value: usize, kind: Kind, name: Option<&str>) -> Handle {
        Handle {
            value,
            access: 1,
            kind,
            kind_name: "File".into(),
            name: name.map(str::to_owned),
        }
    }

    fn some(first: &str) -> Handles {
        let system = format!(r"{}\System32\a.mui", std::env::var("SystemRoot").unwrap());
        Handles {
            found: vec![
                handle(4, Kind::File, Some(&system)),
                handle(8, Kind::File, Some(r"D:\Orbit\B.exr")),
                handle(12, Kind::File, Some(first)),
                handle(16, Kind::Folder, Some(r"D:\Orbit")),
                handle(20, Kind::Key, Some(r"HKLM\SOFTWARE")),
                handle(24, Kind::Other, Some(r"Local\Ready")),
                handle(28, Kind::Other, None),
            ],
            unavailable: 0,
        }
    }

    #[test]
    fn the_checked_file_goes_first_and_the_files_of_windows_after_the_others() {
        let values = |g: &Glance| g.lines.iter().map(|h| h.value).collect::<Vec<_>>();
        let g = Glance::new(
            some(r"D:\Orbit\Hero.png"),
            Path::new(r"\\?\d:\orbit\HERO.png"),
        );
        assert_eq!(values(&g), [12, 8, 16, 4, 20]);
        assert_eq!((g.same, g.total, g.access), (1, 7, Some(1)));
        let g = Glance::new(some(r"D:\x"), Path::new(r"D:\Orbit\Hero.png"));
        assert_eq!((g.same, g.access), (0, None));
        // The lines fill the page, and the button gives way to the last one.
        let fits = |rows, bottom| places(rows, 123, bottom).map(|p| (p.lines, p.all));
        assert_eq!(fits(2, 1400), Some((LINES, true)));
        assert_eq!(fits(2, 914), Some((10, true)));
        assert_eq!(fits(5, 914), Some((7, true)));
        assert_eq!(fits(2, 500), Some((1, true)));
        assert_eq!(fits(2, 450), Some((1, false)));
        assert_eq!(fits(20, 914), None);
    }

    #[test]
    fn the_short_list_belongs_to_the_chosen_process_and_opens_its_handles() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1234, 960)?;
        let mut m = Manager::new(&mut win)?;
        (m.reading, m.inspecting) = (true, true);
        let pid = std::process::id();
        let started = processes::identity(pid).unwrap().0;
        m.model.update(Sample {
            rows: vec![processes::Process {
                pid,
                started: Some(started),
                name: "app.exe".into(),
                image: None,
                cpu_ticks: None,
                working_set: None,
                handles: None,
                bytes: None,
                efficient: false,
                threads: 1,
            }],
            system: Default::default(),
            at: Instant::now(),
            graphics: Default::default(),
        });
        let file = r"D:\Orbit\Hero.png";
        m.inspect(&win, Some(Request::Path(file.into())));
        m.receive_report(&win, Ok(inspection::tests::two_users(false)));
        assert!(m.scoped() && win.placed(GLANCE).is_some());
        assert_eq!(win.selection(USERS), Some(1), "the first confirmed one");
        m.show_report(&win, None);
        m.user_detail(&win);
        assert!(win.placed(GLANCE).is_none(), "nobody is chosen");
        let whole = win.placed(TABLE).unwrap()[3];

        m.show_report(&win, Some(1));
        m.user_detail(&win);
        assert_eq!(win.value(GLANCE_COUNT), "Reading…");
        let found = Glance::new(some(file), Path::new(file));
        m.show_access(&win, m.generation, (pid, started), Some(found));
        // One of them has no name and one says something only to programmers.
        assert_eq!(win.value(GLANCE_COUNT), "5 of 7");
        let [_, y, _, h] = win.placed(TABLE).unwrap();
        let [_, at, _, height] = win.placed(GLANCE).unwrap();
        assert!(h < whole && y + h < win.placed(GLANCE_TITLE).unwrap()[1]);
        assert!(at + height <= y + whole && win.full_rows(GLANCE) == 5);
        assert_eq!(win.full_rows(TABLE), 1);
        assert_eq!(view::section_target(&win, TABLE, false), GLANCE);

        // The unconfirmed process gets nothing of the other one.
        m.show_report(&win, Some(0));
        m.user_detail(&win);
        assert!(win.placed(GLANCE).is_none());
        assert_eq!(win.placed(TABLE).unwrap()[3], whole);

        m.show_report(&win, Some(1));
        m.user_detail(&win);
        m.look.glanced.set(Some(((pid, started), true)));
        win.rows(GLANCE, Rc::new(vec![vec![String::new()]; 5]), Some(1), true);
        assert!(m.key(&win, VK_RETURN, GLANCE));
        let page = m.properties.as_ref().unwrap();
        assert!(page.tab == properties::Tab::Handles && page.open.selected == Some(8));
        assert!(win.placed(GLANCE).is_none());
        m.close_properties(&win);
        assert!(win.placed(GLANCE).is_some() && win.selection(USERS) == Some(1));
        m.event(&win, Event::Button(GLANCE_ALL))?;
        let page = m.properties.as_ref().unwrap();
        assert_eq!(page.open.selected, Some(12), "the checked file");
        m.close_properties(&win);

        // A low window and all processes leave it out.
        win.resize_hidden(1234, 440)?;
        m.layout(&win);
        assert!(win.placed(GLANCE).is_none());
        win.resize_hidden(1234, 960)?;
        m.layout(&win);
        assert!(win.placed(GLANCE).is_some());
        m.show_all(&win);
        assert!(win.placed(GLANCE).is_none() && win.placed(GLANCE_TITLE).is_none());
        Ok(())
    }
}
