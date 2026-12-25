//! The page of the sessions: one of them on a card, its programs in the table.
use super::*;
use crate::workspace::{chrome::Area, controls::sheet::session::Session as Card};
use new_win::native::{clock, processes};

/// Stands where other pages have their chart.
pub(super) const CARD: u16 = performance::FIRST;

/// From the header of the page to the table, with the card between them.
fn room(a: &Area) -> (i32, i32) {
    if a.h < 600 { (48, 66) } else { (72, 95) }
}

/// The session of the user comes first. One that has ended stays chosen, so no
/// command can reach another one in its place.
pub(super) fn choose(chosen: &mut Option<Session>, users: &[Usage]) {
    let own = sessions::of_process(std::process::id());
    let now = match chosen {
        Some(old) => users.iter().find(|u| u.session.is(old)),
        None => users
            .iter()
            .max_by_key(|u| (Some(u.session.id) == own, u.session.active)),
    };
    if let Some(user) = now {
        *chosen = Some(user.session.clone());
    }
}

fn load(row: &Row) -> [Option<u64>; 4] {
    [
        row.cpu.map(u64::from),
        row.memory.map(|n| n as u64),
        row.graphics.map(u64::from),
        row.traffic,
    ]
}

fn row(process: &processes::Process, model: &Model) -> Row {
    let known = model.sampled(process);
    known.unwrap_or_else(|| Row::sample(process, None))
}

/// The number of the processes and how many of them wait.
pub(super) fn suffix(win: &Window, row: &Row) -> String {
    let count = row.group.map(|(n, _)| format!("({n})"));
    let state = rows::trouble(row, win.uk());
    let both = format!("{} {state}", count.unwrap_or_default());
    both.trim().to_owned()
}

fn line(win: &Window, row: Row) -> Line {
    let key = match &row.key {
        Some(Key::Group(image)) => image.display().to_string(),
        Some(Key::Process(pid, started)) => format!("{pid}\n{started}"),
        None => format!("{:?}", row.pid),
    };
    let name = format!("{} {}", row.title, suffix(win, &row));
    let pid = row
        .pid
        .map_or(Cell::Missing, |pid| Cell::number(pid.into()));
    let state = process_state(win, &row);
    let mut cells = vec![
        Cell::Text(name.trim_end().into()),
        pid,
        Cell::Text(state.into()),
    ];
    cells.extend(load_cells(
        win,
        load(&row),
        [false, row.partial, false, false],
    ));
    Line {
        key,
        cells,
        subject: Subject::Process(Box::new(row)),
    }
}

/// The programs of a session. The processes of one stand together, as in the
/// list of all.
pub(super) fn lines(
    win: &Window,
    user: &Usage,
    open: &HashSet<PathBuf>,
    model: &Model,
) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut programs: HashMap<PathBuf, Vec<Row>> = HashMap::new();
    for row in user.members.iter().map(|p| row(p, model)) {
        match &row.image {
            Some(image) if row.key.is_some() => {
                programs.entry(image.clone()).or_default().push(row);
            }
            _ => lines.push(line(win, row)),
        }
    }
    for (image, rows) in programs {
        let many = rows.len() > 1;
        let open = open.contains(&image);
        if many {
            lines.push(line(win, model.group(&image, &rows, open)));
        }
        if open || !many {
            let rows = rows.into_iter().map(|row| Row { child: many, ..row });
            lines.extend(rows.map(|row| line(win, row)));
        }
    }
    lines
}

/// CPU, memory, GPU and traffic of everything in the session.
fn facts(win: &Window, user: &Usage, model: &Model) -> Vec<(&'static str, String)> {
    let loads: Vec<_> = user.members.iter().map(|p| load(&row(p, model))).collect();
    let mut sums: [_; 4] = std::array::from_fn(|i| {
        let known = loads.iter().filter_map(|l| l[i]);
        known.reduce(u64::saturating_add)
    });
    let mut partial: [_; 4] = std::array::from_fn(|i| loads.iter().any(|l| l[i].is_none()));
    // Engines work side by side, their loads do not add up.
    sums[2] = model
        .busiest(user.members.iter().map(|p| p.pid))
        .map(u64::from);
    partial[2] = false;
    let [cpu, _, gpu, traffic] = load_cells(win, sums, partial).map(|c| c.shown().to_owned());
    let sign = if partial[1] { "≥\u{a0}" } else { "" };
    let memory = sums[1].map_or("—".into(), |n| {
        format!("{sign}{}", performance::gigabytes(win, n as f64))
    });
    vec![
        ("CPU", cpu),
        (win.tr("Memory", "Пам’ять"), memory),
        ("GPU", gpu),
        (win.tr("All I/O", "Ввід-вивід"), traffic),
    ]
}

/// What tells one session from another one.
fn place(win: &Window, session: &Session) -> String {
    let number = format!("{} {}", win.tr("Session", "Сеанс"), session.id);
    match session.remote {
        Some(true) => format!("{number}, {}", win.tr("remote", "віддалений")),
        _ => number,
    }
}

/// Who it is and since when. The number helps only among several sessions.
fn note(win: &Window, user: &Usage, alone: bool) -> String {
    let mut parts = Vec::new();
    match user.administrator {
        Some(true) => parts.push(win.tr("Administrator", "Адміністратор").to_owned()),
        Some(false) => parts.push(win.tr("Standard user", "Звичайний користувач").into()),
        None => {}
    }
    let at = user.session.signed_in().map(|at| at as u64);
    if let Some(at) = at.and_then(|at| clock::span(at, at, win.uk(), false)) {
        parts.push(format!("{} {at}", win.tr("signed in", "у системі з")));
    }
    if !alone || user.session.remote == Some(true) {
        parts.push(place(win, &user.session));
    }
    let text = parts.join(", ");
    let mut letters = text.chars();
    let first = letters.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + letters.as_str()
}

pub(super) fn shown<'a>(users: &'a [Usage], chosen: Option<&Session>) -> Option<&'a Usage> {
    users
        .iter()
        .find(|u| chosen.is_some_and(|c| u.session.is(c)))
}

impl Sections {
    pub(super) fn user(&self) -> Option<&Usage> {
        shown(&self.users, self.session.as_ref())
    }
}

impl Manager {
    /// Returns the height that the table has to leave.
    pub(super) fn layout_session(&self, win: &Window, a: &Area) -> i32 {
        let (height, below) = room(a);
        if self.sections.pages[Users as usize].failed() {
            // The card would be an empty frame.
            win.hide(CARD);
        } else {
            win.place(CARD, a.x + 22, 158, a.width - 43, height);
        }
        below
    }

    pub(super) fn render_session(&self, win: &Window) {
        let sections = &self.sections;
        if win.placed(CARD).is_some() == sections.pages[Users as usize].failed() {
            self.layout_session(win, &win.area(640));
        }
        let alone = sections.users.len() == 1;
        let card = match (sections.user(), &sections.session) {
            (Some(user), _) => Card {
                user: user.session.user.clone(),
                place: note(win, user, alone),
                state: match user.session.active {
                    // Who else would work here.
                    true if alone => None,
                    true => Some((win.tr("Active", "Активний"), true)),
                    false => Some((win.tr("Disconnected", "Від’єднаний"), false)),
                },
                facts: facts(win, user, &self.model),
                choice: !alone,
            },
            (None, Some(gone)) => Card {
                user: gone.user.clone(),
                choice: true,
                place: win
                    .tr(
                        "This session has ended. Choose another one",
                        "Цей сеанс завершено. Виберіть інший",
                    )
                    .into(),
                ..Default::default()
            },
            (None, None) => Card::default(),
        };
        let mut text = vec![card.user.clone(), card.place.clone()];
        text.extend(card.state.map(|(state, _)| state.to_owned()));
        text.extend(
            card.facts
                .iter()
                .map(|(name, value)| format!("{name} {value}")),
        );
        let sheet = Button {
            sheet: Some(Rc::new(Sheet::Session(card))),
            ..Default::default()
        };
        win.draw_button(CARD, &text.join(", "), sheet);
        let choice = sections.users.len() > 1 || sections.user().is_none();
        win.enable(CARD, choice && !sections.users.is_empty());
    }

    pub(super) fn choose_session(&mut self, win: &Window) {
        let mut menu = Menu::default();
        menu.title(win.tr("Sessions", "Сеанси"));
        let chosen = self.sections.user().map(|u| u.session.id);
        for (n, user) in (1..).zip(&self.sections.users) {
            let session = &user.session;
            let title = format!("{}\t{}", session.user, place(win, session));
            menu.option(n, &title, chosen == Some(session.id), true);
        }
        match menu.show(win, CARD) {
            Ok(n) => self.show_session(win, usize::from(n)),
            Err(error) => win.error(&error.message()),
        }
    }

    /// `n` counts from one, as in the menu.
    pub(super) fn show_session(&mut self, win: &Window, n: usize) {
        let Some(user) = n.checked_sub(1).and_then(|n| self.sections.users.get(n)) else {
            return;
        };
        self.sections.session = Some(user.session.clone());
        self.page(Users).selected = None;
        self.fill_session(win);
        self.render_section(win, Users);
    }

    pub(super) fn fill_session(&mut self, win: &Window) {
        let sections = &self.sections;
        let lines = sections.user().map_or_else(Vec::new, |user| {
            lines(win, user, &sections.unfolded, &self.model)
        });
        let page = &mut self.sections.pages[Users as usize];
        page.fill(lines);
        page.narrow(Users, &self.model.companies);
    }

    /// The number of a process also finds it inside a closed program.
    pub(super) fn unfold_found(&mut self, win: &Window) {
        let Ok(pid) = self.sections.query(Users).parse::<u32>() else {
            return;
        };
        let members = self.sections.user().into_iter().flat_map(|u| &u.members);
        let image = members
            .filter(|p| p.pid == pid)
            .find_map(|p| p.image.clone());
        if image.is_some_and(|image| self.sections.unfolded.insert(image)) {
            self.fill_session(win);
        }
    }

    /// Opens or closes a program of the list. No process changes its state.
    pub(crate) fn unfold(&mut self, win: &Window, row: Option<usize>, open: Option<bool>) -> bool {
        let page = &self.sections.pages[Users as usize];
        let Some(line) = row.and_then(|n| page.lines.get(n)) else {
            return false;
        };
        let Subject::Process(program) = &line.subject else {
            return false;
        };
        let (Some((_, now)), Some(image)) = (program.group, program.image.clone()) else {
            return false;
        };
        let open = open.unwrap_or(!now);
        if open == now {
            return true;
        }
        let (key, had) = (line.key.clone(), page.selected.is_some());
        if open {
            self.sections.unfolded.insert(image);
        } else {
            self.sections.unfolded.remove(&image);
        }
        self.fill_session(win);
        let page = self.page(Users);
        if had && page.index().is_none() {
            // The chosen process is out of sight now.
            page.selected = Some(key);
        }
        self.render_section(win, Users);
        true
    }
}
