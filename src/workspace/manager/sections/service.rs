//! The services of Windows: what each one is for, and the process it runs in.
use super::*;
use crate::workspace::chrome::Area;

/// Of a service whose program has no picture of its own.
pub(super) const ICON: (&str, u32) = ("\u{e9e9}", 0xc0c0c0);

/// Windows runs most of its own services in processes of this program.
pub(super) fn hosted(program: &Path) -> bool {
    let name = program.file_name();
    name.is_some_and(|name| name.eq_ignore_ascii_case("svchost.exe"))
}

/// Who a service runs as. Windows names nobody for the services that it makes
/// for each person who signs in.
fn runs_as(win: &Window, service: &Service) -> Option<String> {
    match &service.account {
        Some(name) => Some(account(win, name)),
        None if service.personal => Some(win.tr("Signed-in user", "Користувач у системі").into()),
        None => None,
    }
}

/// The three accounts of Windows itself have names for people.
pub(in super::super) fn account(win: &Window, name: &str) -> String {
    let own = name.rsplit('\\').next().unwrap_or(name).to_lowercase();
    match &*own {
        "localsystem" => win.tr("Local System", "Локальна система").into(),
        "localservice" => win.tr("Local Service", "Локальна служба").into(),
        "networkservice" => win.tr("Network Service", "Мережева служба").into(),
        _ => name.into(),
    }
}

/// The order is the same in both languages.
pub(super) fn state(win: &Window, state: services::State) -> (&'static str, u64) {
    match state {
        services::State::Running => (win.tr("Running", "Працює"), 3),
        services::State::Changing => (win.tr("Changing…", "Змінюється…"), 2),
        services::State::Paused => (win.tr("Paused", "Призупинено"), 1),
        services::State::Stopped => (win.tr("Stopped", "Зупинено"), 0),
    }
}

pub(super) fn start(win: &Window, start: services::Start) -> &'static str {
    match start {
        services::Start::Automatic => win.tr("Automatic", "Автоматично"),
        services::Start::Delayed => win.tr("Automatic, delayed", "Автоматично, із затримкою"),
        services::Start::Manual => win.tr("Manual", "Вручну"),
        services::Start::Disabled => win.tr("Disabled", "Вимкнено"),
    }
}

/// The name for people. Windows adds the number of the sign-in to the services
/// of every user, which the short name says already.
pub(super) fn title(service: &Service) -> &str {
    let number = service.name.rfind('_').map(|at| &service.name[at..]);
    number
        .filter(|n| n.len() > 1 && n[1..].bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|n| service.title.strip_suffix(n))
        .filter(|title| !title.is_empty())
        .unwrap_or(&service.title)
}

/// The short name after the clear one, unless that one has it already.
pub(super) fn short(service: &Service) -> &str {
    let title = service.title.to_lowercase();
    if title.contains(&service.name.to_lowercase()) {
        ""
    } else {
        &service.name
    }
}

/// Some descriptions only repeat the name.
pub(super) fn about(service: &Service) -> Option<String> {
    let words = service.about.description.clone();
    words.filter(|words| *words != service.title)
}

/// How many services run now.
pub(super) fn running(win: &Window, on: usize) -> String {
    let verb = win.noun(
        on as u64,
        ["running", "running"],
        ["працює", "працюють", "працює"],
    );
    format!("{on} {verb}")
}

pub(super) fn lines(win: &Window, services: Vec<Service>) -> Vec<Line> {
    services
        .into_iter()
        .map(|s| {
            let (state, rank) = state(win, s.state);
            let name = format!("{} {}", title(&s), short(&s));
            Line {
                key: s.name.clone(),
                cells: vec![
                    Cell::Text(name.trim_end().into()),
                    Cell::maybe(about(&s)),
                    s.pid.map_or(Cell::Missing, |pid| Cell::number(pid.into())),
                    Cell::Number(state.into(), rank),
                    Cell::maybe(s.start.map(|s| start(win, s).into())),
                    Cell::maybe(runs_as(win, &s)),
                ],
                subject: Subject::Service(s),
            }
        })
        .collect()
}

/// The process of this number at this moment.
fn process(pid: u32) -> windows::core::Result<Option<Row>> {
    let all = if scene::on() {
        scene::processes().rows
    } else {
        processes::snapshot()?
    };
    let found = all.iter().find(|p| p.pid == pid && p.started.is_some());
    Ok(found.map(|p| Row::sample(p, None)))
}

/// Two lines for the words of nearly every service, three in a narrow window.
fn card_height(a: &Area) -> i32 {
    entry::high(false) + entry::LINE * if a.width < 900 { 2 } else { 1 }
}

impl Page {
    /// Whether the lines say all that was found, in their exact order.
    pub(super) fn same(&self, found: &[Service]) -> bool {
        let lines = self.lines.iter().chain(&self.hidden);
        let known = lines.filter_map(|line| match &line.subject {
            Subject::Service(service) => Some((&*service.name, service)),
            _ => None,
        });
        let known: HashMap<_, _> = known.collect();
        let same = |service: &Service| known.get(&*service.name) == Some(&service);
        let whole = self.read && self.error.is_none() && !self.stale;
        let whole = whole && self.contrast == controls::high_contrast();
        whole && known.len() == found.len() && found.iter().all(same)
    }

    pub(super) fn running(&self) -> usize {
        let on = |line: &&Line| matches!(&line.subject, Subject::Service(s) if s.state == services::State::Running);
        self.lines.iter().filter(on).count()
    }
}

impl Manager {
    fn chosen_service(&self) -> Option<&Service> {
        match self.sections.pages[Services as usize].subject()? {
            Subject::Service(service) => Some(service),
            _ => None,
        }
    }

    /// Whether the chosen service runs now.
    pub(in super::super) fn service_runs(&self) -> bool {
        self.chosen_service().is_some_and(|s| s.pid.is_some())
    }

    /// The height of the table above the card of the chosen service. The card
    /// is as high for every service, so the table stays as it is on the way
    /// from one to the next.
    fn above_service(&self, a: &Area) -> Option<i32> {
        self.chosen_service()?;
        let (top, header, grid) = Services.table();
        let room = a.h - 46 - top - card_height(a) - 2 * size::GAP;
        // In a lower window the table is worth more than the card.
        (room >= header as i32 + 5 * grid.row).then_some(room)
    }

    /// Returns the height of the table.
    pub(super) fn layout_service(&self, win: &Window, a: &Area, top: i32) -> i32 {
        let room = a.h - 46 - top;
        let Some(height) = self.above_service(a) else {
            win.hide(BELOW);
            return room;
        };
        let y = top + height + size::GAP;
        win.place(BELOW, a.x + 22, y, a.width - 43, card_height(a));
        self.show_service(win);
        height
    }

    /// The card comes with the first chosen service and goes with the last.
    pub(super) fn fit_service(&self, win: &Window) {
        let chosen = self.above_service(&win.area(640)).is_some();
        if chosen == win.placed(BELOW).is_some() {
            return self.show_service(win);
        }
        self.layout(win);
        let row = self.sections.pages[Services as usize].index();
        if let Some(row) = row.filter(|_| chosen) {
            // The card may cover the line that it is about.
            win.reveal_row(Services.list(), row);
        }
    }

    /// What the table has no room to say about the chosen service.
    fn show_service(&self, win: &Window) {
        let Some(service) = self
            .chosen_service()
            .filter(|_| win.placed(BELOW).is_some())
        else {
            return;
        };
        let mut facts = Vec::new();
        if let Some(program) = &service.about.program {
            let name = win.tr("Program", "Програма");
            facts.push((name, program.display().to_string()));
        }
        let words = about(service);
        let wide = words.as_deref().and_then(controls::small_width);
        let room = Services.widths(win.area(640).width - 2)[1] - 9 - Services.table().2.trail;
        // Words that the table shows whole need no second place.
        if facts.is_empty() || wide.is_some_and(|wide| wide > win.px(room)) {
            let name = win.tr("Description", "Опис");
            facts.push((name, words.unwrap_or("—".into())));
        }
        let text = facts.iter().map(|(name, value)| format!("{name}: {value}"));
        let text = text.collect::<Vec<_>>().join("\n");
        let sheet = entry::Entry {
            facts,
            second: None,
            title: None,
        };
        foot::draw(win, BELOW, text, Sheet::Entry(sheet));
    }

    /// Leads from a service to the properties of the process it runs in.
    pub(in super::super) fn open_host(&mut self, win: &Window) {
        let service = self.chosen_service();
        let Some((name, pid)) = service.and_then(|s| Some((s.name.clone(), s.pid?))) else {
            return;
        };
        if !self.jobs.submit(move || Reply::Host(name, process(pid))) {
            self.no_host(win, "");
        }
    }

    fn no_host(&self, win: &Window, why: &str) {
        let note = win.tr(
            "Could not find the process of this service.",
            "Не вдалося знайти процес цієї служби.",
        );
        foot::say(win, format!("{note} {why}").trim_end());
    }

    pub(in super::super) fn host_found(
        &mut self,
        win: &Window,
        name: &str,
        found: windows::core::Result<Option<Row>>,
    ) {
        // The user may have gone on to something else.
        let here = self.sections.shown == Some(Services) && self.properties.is_none();
        if !here || self.chosen_service().is_none_or(|s| s.name != name) {
            return;
        }
        match found {
            Ok(Some(row)) => {
                self.sections.shown = None;
                self.show_properties(win, row, None);
                if let Some(page) = &mut self.properties {
                    page.section = Some(Services);
                }
            }
            Ok(None) => self.no_host(win, ""),
            Err(error) => self.no_host(win, &error.message()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::manager::sections::tests::service;
    use services::State::*;

    #[test]
    fn a_service_has_its_clear_name_first_and_a_description_that_says_more() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let named = |name: &str, title: &str, about: &str| {
            let mut service = service(name, None, Stopped);
            service.title = title.into();
            service.about.description = Some(about.into());
            service
        };
        let all = vec![
            named("BITS", "Background Transfer", "Moves files."),
            named("cbdhsvc_a0061", "Clipboard User Service_a0061", "Copies."),
            named("Power", "Power", "Power"),
            named("my_service", "My_service", "Other words"),
            named("AppXSvc", "AppX Deployment Service (AppXSVC)", "Installs."),
        ];
        let lines = lines(&win, all);
        let shown = |n: usize| [0, 1].map(|c| lines[n].cells[c].shown());
        assert_eq!(shown(0), ["Background Transfer BITS", "Moves files."]);
        assert_eq!(
            shown(1),
            ["Clipboard User Service cbdhsvc_a0061", "Copies."]
        );
        assert_eq!(shown(2), ["Power", "—"]);
        assert_eq!(shown(3), ["My_service", "Other words"]);
        assert_eq!(shown(4)[0], "AppX Deployment Service (AppXSVC)");
        // The search looks at both names and at the description.
        for (query, line) in [
            ("bits", 0),
            ("transfer", 0),
            ("copies", 1),
            ("a0061", 1),
            ("appxsvc", 4),
        ] {
            let found = |l: &Line| l.found(Services, query, &Model::default());
            assert_eq!(lines.iter().position(found), Some(line), "{query}");
        }
        assert!(hosted(Path::new(r"C:\WINDOWS\System32\SvcHost.exe")));
        assert!(!hosted(Path::new(r"C:\Demo\host.exe")));
        Ok(())
    }

    #[test]
    fn lines_are_made_again_only_when_something_has_changed() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.open_section(&win, Services);
        let mut all: Vec<_> = ["a", "b"].map(|n| service(n, None, Stopped)).into();
        // Whether a reading leaves a mark on the lines where it is.
        let kept = |m: &mut Manager, all: &[Service]| {
            m.page(Services).lines[0].cells[1] = Cell::Text("mark".into());
            m.section_read(&win, Services, Ok(Data::Services(all.to_vec())));
            let page = m.page(Services);
            assert!(!page.reading && page.lines.len() == all.len());
            page.lines.iter().any(|l| l.cells[1].shown() == "mark")
        };
        m.section_read(&win, Services, Ok(Data::Services(all.clone())));
        assert!(kept(&mut m, &all));
        all[1].state = Running;
        assert!(!kept(&mut m, &all));
        assert!(kept(&mut m, &all));
        all.push(service("c", None, Stopped));
        assert!(!kept(&mut m, &all));
        all.remove(0);
        assert!(!kept(&mut m, &all));
        // Another language, lines that kept their places, a failure before.
        m.sections.renew();
        assert!(!kept(&mut m, &all));
        assert!(kept(&mut m, &all));
        m.section_read(&win, Services, Err(io::ErrorKind::TimedOut.into()));
        assert!(!kept(&mut m, &all));
        assert!(m.page(Services).error.is_none());
        Ok(())
    }

    #[test]
    fn a_service_without_an_account_runs_as_the_person_only_if_its_type_says_so() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let of = |name: &str, account: Option<&str>, personal| {
            let mut service = service(name, None, Stopped);
            (service.account, service.personal) = (account.map(Into::into), personal);
            runs_as(&win, &service)
        };
        assert_eq!(of("cbdhsvc_a0061", None, true).unwrap(), "Signed-in user");
        // The number alone proves nothing.
        assert_eq!(of("odd_a0061", None, false), None);
        let local = Some(r"NT AUTHORITY\LocalService");
        assert_eq!(of("a", local, false).unwrap(), "Local Service");
        Ok(())
    }

    #[test]
    fn the_card_says_what_the_table_cuts_and_nothing_moves_on_the_way() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1240, 760)?;
        m.open_section(&win, Services);
        let long = "Keeps the words of a long description. ".repeat(4);
        let all = (0..60).map(|n| {
            let mut service = service(&format!("s{n:02}"), None, Stopped);
            service.about = services::About {
                description: match n % 3 {
                    0 => Some(long.clone()),
                    1 => Some("Short.".into()),
                    _ => None,
                },
                program: (n % 6 != 5).then(|| r"C:\Demo\host.exe".into()),
            };
            service
        });
        m.section_read(&win, Services, Ok(Data::Services(all.collect())));
        let list = Services.list();
        let table = |win: &Window| win.placed(list).unwrap();
        let whole = table(&win);
        assert!(win.placed(BELOW).is_none());
        // The last line in sight stays there when the card takes its place.
        let choose = |m: &mut Manager, n: usize| {
            m.page(Services).selected = Some(format!("s{n:02}"));
            m.render_section(&win, Services);
            win.value(BELOW)
        };
        let row = (0..60).rfind(|&n| win.row_visible(list, n)).unwrap();
        choose(&mut m, row);
        assert!(win.row_visible(list, row));
        let above = table(&win);
        assert!(above[3] < whole[3]);
        let card = win.placed(BELOW);
        let program = r"Program: C:\Demo\host.exe";
        for (n, text) in [
            (0, format!("{program}\nDescription: {long}")),
            (1, program.to_owned()),
            (2, program.to_owned()),
            (5, "Description: —".to_owned()),
        ] {
            assert_eq!(choose(&mut m, n), text, "{n}");
            assert_eq!((table(&win), win.placed(BELOW)), (above, card), "{n}");
        }
        // The table is worth more in a low window.
        win.resize_hidden(1240, 420)?;
        m.layout(&win);
        assert!(win.placed(BELOW).is_none());
        win.resize_hidden(1240, 760)?;
        m.layout(&win);
        assert_eq!(win.placed(BELOW), card);
        // The card belongs to a line, and to this page.
        m.section_read(&win, Services, Ok(Data::Services(Vec::new())));
        assert_eq!((table(&win), win.placed(BELOW)), (whole, None));
        Ok(())
    }

    #[test]
    fn a_running_service_leads_to_its_process_and_back() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Services);
        let own = std::process::id();
        let all = vec![
            service("a", Some(own), Running),
            service("b", None, Stopped),
        ];
        m.section_read(&win, Services, Ok(Data::Services(all)));
        assert_eq!(win.value(SUMMARY), "2 services, 1 running");
        let list = Services.list();
        let link = |win: &Window| win.placed(settings::LINK).is_some();
        assert!(!link(&win));
        for (name, runs) in [("b", false), ("a", true)] {
            m.page(Services).selected = Some(name.into());
            m.render_section(&win, Services);
            assert_eq!(link(&win), runs, "{name}");
        }
        assert!(m.key(&win, VK_RETURN, list));
        let wait = std::time::Duration::from_secs(20);
        let (name, found) = loop {
            if let Reply::Host(name, found) = m.jobs.inbox.recv_timeout(wait).unwrap() {
                break (name, found?);
            }
        };
        let row = found.unwrap();
        assert_eq!((&*name, row.pid), ("a", Some(own)));
        // An answer for a service that is no longer chosen changes nothing.
        m.host_found(&win, "b", Ok(Some(row.clone())));
        assert!(m.properties.is_none());
        m.host_found(&win, "a", Ok(None));
        assert!(m.properties.is_none());
        assert!(win.value(DETAIL).starts_with("Could not find the process"));
        m.host_found(&win, "a", Ok(Some(row)));
        assert!(m.properties.is_some() && m.sections.shown.is_none());
        m.close_properties(&win);
        assert_eq!(m.sections.shown, Some(Services));
        assert_eq!(m.page(Services).selected.as_deref(), Some("a"));
        Ok(())
    }
}
