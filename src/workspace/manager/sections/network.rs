//! Who this computer talks to. The connections of one program stand together
//! under its name, and a port that everybody knows has a name instead of a
//! number.
use super::*;
use new_win::native::adapters::{self, Adapter};
use std::{
    collections::BTreeMap,
    net::{IpAddr, SocketAddr},
};

/// So many letters of the protocols fit into their column.
const LISTED: usize = 20;
/// The columns that `lines` fills.
const REMOTE: usize = 3;
const LOCAL: usize = 4;
pub(super) const STATE: usize = 5;

/// An adapter with what Windows knows about the network behind it.
pub(in crate::workspace::manager) struct Around {
    pub adapter: Adapter,
    /// Of Wi-Fi, from 0 to 4.
    pub bars: Option<u8>,
    pub internet: Option<bool>,
}

/// The page asks every second, but only the bytes and the strength of a signal
/// are new each time. The rest is read again when Windows tells of a change, or
/// after a while, as it does not tell of a new address of a DNS server.
fn adapters() -> Vec<Adapter> {
    const RENEW: Duration = Duration::from_secs(10);
    static KNOWN: Mutex<Option<(Instant, Vec<Adapter>)>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let same = |at: Instant| at.elapsed() < RENEW && quick::networks_same(at);
    let (at, all) = match known.take().filter(|(at, _)| same(*at)) {
        Some((at, mut all)) => {
            let used = all.iter_mut().filter(|a| a.moved.is_some());
            used.for_each(Adapter::count);
            (at, all)
        }
        None => (Instant::now(), adapters::list().unwrap_or_default()),
    };
    known.insert((at, all)).1.clone()
}

pub(super) fn around() -> Vec<Around> {
    let networks = quick::networks_again().unwrap_or_default();
    let known = |adapter: Adapter| {
        let own = networks.iter().find(|n| {
            n.adapter
                .is_some_and(|id| adapter.id.eq_ignore_ascii_case(&format!("{id:?}")))
        });
        Around {
            adapter,
            bars: own.and_then(|n| n.bars),
            internet: own.map(|n| n.internet),
        }
    };
    adapters().into_iter().map(known).collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    /// A program with one connection.
    Alone,
    /// A program with several of them below.
    Head,
    Child,
}

pub(super) struct Link {
    /// The name of the file, and where it is.
    pub file: Option<String>,
    pub program: Option<PathBuf>,
    pub role: Role,
    /// Itself, or one of those below it.
    pub connected: bool,
    /// Where a process only waits for a call: its number and the port.
    pub waits: Option<(u32, u16)>,
}

/// How many programs have a connection to how many other computers.
pub(super) type Talk = (usize, usize);

/// The names of ports that a person can meet. The rest is only a number.
fn service(win: &Window, port: u16, tcp: bool) -> Option<&'static str> {
    Some(match (port, tcp) {
        (22, true) => "SSH",
        (25 | 465 | 587, true) => win.tr("Mail (SMTP)", "Пошта (SMTP)"),
        (110 | 995, true) => win.tr("Mail (POP3)", "Пошта (POP3)"),
        (143 | 993, true) => win.tr("Mail (IMAP)", "Пошта (IMAP)"),
        (53, _) => "DNS",
        (853, _) => win.tr("DNS over TLS", "DNS через TLS"),
        (67 | 68 | 546 | 547, false) => "DHCP",
        (80, true) => "HTTP",
        (443, true) => "HTTPS",
        (443, false) => "HTTPS (QUIC)",
        (123, false) => win.tr("Time (NTP)", "Час (NTP)"),
        (135, true) => "RPC",
        (137..=139, _) => "NetBIOS",
        (445, true) => win.tr("Shared files (SMB)", "Спільні файли (SMB)"),
        (500 | 4500, false) => win.tr("VPN (IPsec)", "VPN (IPsec)"),
        (1900 | 3702, false) | (5357, true) => win.tr("Device discovery", "Пошук пристроїв"),
        (3389, _) => win.tr("Remote desktop", "Віддалений стіл"),
        (3478, _) => win.tr("Calls (STUN)", "Дзвінки (STUN)"),
        (5228, true) => win.tr("Push notifications", "Сповіщення"),
        (5353 | 5355, false) => win.tr("Local names (mDNS)", "Локальні імена (mDNS)"),
        _ => return None,
    })
}

/// Windows gives higher numbers than this to the end that has called.
const CALLERS: u16 = 49152;

fn protocol(win: &Window, c: &Connection) -> &'static str {
    let tcp = c.state.is_some();
    let named = |at: SocketAddr| service(win, at.port(), tcp);
    c.remote
        .and_then(named)
        .or_else(|| named(c.local).filter(|_| c.local.port() < CALLERS))
        .unwrap_or(if tcp { "TCP" } else { "UDP" })
}

fn established(c: &Connection) -> bool {
    c.state == Some(connections::State::Established)
}

/// The words and the place in the order: what is connected comes first.
fn state(win: &Window, c: &Connection) -> (&'static str, u64) {
    match c.state {
        Some(connections::State::Established) => (win.tr("Connected", "З’єднано"), 4),
        Some(connections::State::Connecting) => (win.tr("Connecting", "З’єднується"), 3),
        Some(connections::State::Closing) => (win.tr("Closing", "Закривається"), 2),
        Some(connections::State::Listening) => (win.tr("Listening", "Очікує"), 1),
        None => (win.tr("Open", "Відкрито"), 0),
    }
}

/// Without another end the question is who could become it.
fn remote(win: &Window, c: &Connection) -> String {
    match c.remote {
        Some(at) => at.to_string(),
        None if c.local.ip().is_loopback() => win.tr("This PC only", "Лише цей ПК").into(),
        None => win.tr("Any address", "Будь-яка адреса").into(),
    }
}

/// The only value of several, if they have only one.
fn same<T: PartialEq>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|v| v == first).then_some(first)
}

fn head_cells(win: &Window, name: &str, all: &[Connection]) -> Vec<Cell> {
    let count = all.len() as u64;
    let mut kinds: Vec<&str> = Vec::new();
    for c in all {
        // The lines below have the whole name, such as "Shared files (SMB)".
        let kind = protocol(win, c).split(" (").next().unwrap_or_default();
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    // A name says more than the way of transport, and a short one leaves room
    // for the others. Windows gives connections in any order, the words must
    // not change places with every reading.
    kinds.sort_by_key(|kind| {
        let transport = matches!(*kind, "TCP" | "UDP");
        (transport, kind.chars().count(), *kind)
    });
    let mut listed = kinds.join(", ");
    if listed.chars().count() > LISTED && kinds.len() > 1 {
        let (first, more) = (kinds[0], kinds.len() - 1);
        listed = match win.uk() {
            true => format!("{first} і ще {more}"),
            false => format!("{first} and {more} more"),
        };
    }
    // Those that wait for a call say nothing about whom the program talks to.
    let called: Vec<_> = all.iter().filter(|c| c.remote.is_some()).cloned().collect();
    let ends: HashSet<_> = called.iter().filter_map(|c| c.remote).collect();
    let places: HashSet<_> = ends.iter().map(SocketAddr::ip).collect();
    let there = match places.len() {
        0 => same(all.iter().map(|c| remote(win, c)))
            .unwrap_or_else(|| win.tr("Any address", "Будь-яка адреса").into()),
        1 if ends.len() == 1 => ends
            .iter()
            .next()
            .map(ToString::to_string)
            .unwrap_or_default(),
        1 => places
            .iter()
            .next()
            .map(ToString::to_string)
            .unwrap_or_default(),
        n => addresses(win, n),
    };
    let connected = all.iter().filter(|c| established(c)).count() as u64;
    let words = match same(all.iter().map(|c| state(win, c).0)) {
        Some(one) => one.to_owned(),
        None if connected > 0 && win.uk() => format!("З’єднано {connected} з {count}"),
        None if connected > 0 => format!("{connected} of {count} connected"),
        None => win.tr("Listening", "Очікує").to_owned(),
    };
    vec![
        Cell::Text(format!("{name} ({count})")),
        same(all.iter().map(|c| c.pid)).map_or(Cell::Missing, number),
        Cell::Text(listed),
        Cell::Text(there),
        Cell::Text(own_end(win, if called.is_empty() { all } else { &called })),
        Cell::Number(words, rank(all)),
    ]
}

/// Those that talk come first, and among them the ones that talk the most.
fn rank(all: &[Connection]) -> u64 {
    let connected = all.iter().filter(|c| established(c)).count() as u64;
    let called = all.iter().any(|c| c.remote.is_some());
    connected * 10_000 + u64::from(called) * 5000 + (all.len() as u64).min(4999)
}

/// Windows itself has the connections of programs that have ended.
fn number(pid: u32) -> Cell {
    match pid {
        0 => Cell::Missing,
        pid => Cell::number(pid.into()),
    }
}

/// The address of this computer or, where a program waits, its ports.
fn own_end(win: &Window, all: &[Connection]) -> String {
    if all.iter().any(|c| c.remote.is_some()) {
        let places: HashSet<_> = all.iter().map(|c| c.local.ip()).collect();
        return match places.iter().next() {
            Some(one) if places.len() == 1 => one.to_string(),
            _ => addresses(win, places.len()),
        };
    }
    let mut ports: Vec<_> = all.iter().map(|c| c.local.port()).collect();
    ports.sort();
    ports.dedup();
    match ports[..] {
        [one] => format!("{} {one}", win.tr("Port", "Порт")),
        [one, two] => format!("{} {one}, {two}", win.tr("Ports", "Порти")),
        _ => {
            let n = ports.len() as u64;
            let noun = win.noun(n, ["port", "ports"], ["порт", "порти", "портів"]);
            format!("{n} {noun}")
        }
    }
}

fn addresses(win: &Window, n: usize) -> String {
    let n = n as u64;
    let noun = win.noun(n, ["address", "addresses"], ["адреса", "адреси", "адрес"]);
    format!("{n} {noun}")
}

fn cells(win: &Window, name: String, c: &Connection, role: Role) -> Vec<Cell> {
    let (words, order) = state(win, c);
    let order = match role {
        Role::Child => order,
        _ => rank(std::slice::from_ref(c)),
    };
    vec![
        Cell::Text(name),
        number(c.pid),
        Cell::Text(protocol(win, c).into()),
        Cell::Text(remote(win, c)),
        Cell::Text(c.local.to_string()),
        Cell::Number(words.into(), order),
    ]
}

pub(super) fn lines(
    win: &Window,
    connections: Vec<(Connection, Option<String>)>,
    model: &Model,
) -> (Vec<Line>, Talk) {
    type Program = (String, Option<PathBuf>, Vec<(Connection, Option<String>)>);
    let mut programs: BTreeMap<String, Program> = BTreeMap::new();
    for (c, file) in connections {
        // Windows keeps the finished connections of all programs for a while.
        // Nobody can tell whose they were, and Windows itself talks to no one.
        let file = file.filter(|_| c.pid != 0);
        let program = file.as_ref().and_then(|name| model.program(c.pid, name));
        let title = match (&file, c.pid) {
            (_, 0) => win.tr("Finished connections", "Завершені з’єднання").into(),
            (Some(name), _) => model.title(c.pid, name),
            (None, pid) => format!("PID {pid}"),
        };
        let key = match &program {
            Some(path) => path.display().to_string(),
            None => title.clone(),
        };
        let place = programs.entry(key);
        let (_, _, all) = place.or_insert_with(|| (title, program, Vec::new()));
        all.push((c, file));
    }
    let mut lines = Vec::new();
    let (mut talking, mut places) = (0, HashSet::<IpAddr>::new());
    for (key, (title, program, all)) in programs {
        let far = all.iter().filter(|(c, _)| established(c));
        let far = far.filter_map(|(c, _)| c.remote.map(|at| at.ip()));
        let far: Vec<_> = far.filter(|ip| !ip.is_loopback()).collect();
        talking += usize::from(!far.is_empty());
        places.extend(far);
        let many = all.len() > 1;
        if many {
            let own: Vec<_> = all.iter().map(|(c, _)| *c).collect();
            lines.push(Line {
                key,
                cells: head_cells(win, &title, &own),
                subject: Subject::Connection(Link {
                    file: all[0].1.clone(),
                    program: program.clone(),
                    role: Role::Head,
                    connected: own.iter().any(established),
                    waits: None,
                }),
            });
        }
        for (c, file) in all {
            let role = if many { Role::Child } else { Role::Alone };
            // The line above has the name of the program already.
            let name = match (&file, role) {
                (Some(file), Role::Child) => file.clone(),
                _ => title.clone(),
            };
            let kind = if c.state.is_some() { "TCP" } else { "UDP" };
            lines.push(Line {
                key: format!("{} {kind} {} {:?}", c.pid, c.local, c.remote),
                cells: cells(win, name, &c, role),
                subject: Subject::Connection(Link {
                    file,
                    program: program.clone(),
                    role,
                    connected: established(&c),
                    waits: c.remote.is_none().then(|| (c.pid, c.local.port())),
                }),
            });
        }
    }
    (lines, (talking, places.len()))
}

/// The answer to the question of the page.
pub(super) fn summary(win: &Window, (programs, places): Talk) -> String {
    if programs == 0 {
        let none = win.tr(
            "No app is connected to another computer",
            "Жодна програма не з’єднана з іншим комп’ютером",
        );
        return none.into();
    }
    let (n, m) = (programs as u64, places as u64);
    let talk = win.noun(
        n,
        ["app is connected to", "apps are connected to"],
        [
            "програма має зв’язок із",
            "програми мають зв’язок із",
            "програм мають зв’язок із",
        ],
    );
    let ends = win.noun(
        m,
        ["address", "addresses"],
        ["адресою", "адресами", "адресами"],
    );
    format!("{n} {talk} {m} {ends}")
}

/// The connections, and the ports where somebody only waits. One port can have
/// a line for each kind of address.
fn numbers<'a>(lines: impl Iterator<Item = &'a Line>) -> [u64; 2] {
    let (mut connections, mut ports) = (0, HashSet::new());
    for line in lines.filter(|l| !l.is_head()) {
        match &line.subject {
            Subject::Connection(Link {
                waits: Some(at), ..
            }) => drop(ports.insert(*at)),
            _ => connections += 1,
        }
    }
    [connections, ports.len() as u64]
}

/// "31 connections, 33 waiting ports", or how many of them a search has found.
pub(super) fn count(win: &Window, page: &Page, narrowed: bool) -> String {
    let all = numbers(page.lines.iter().chain(&page.hidden));
    // What is only closed is there all the same.
    let found = match narrowed {
        true => numbers(page.lines.iter()),
        false => all,
    };
    let part = |n: usize| {
        let (found, all) = (found[n], all[n]);
        let en = [
            ["connection", "connections"],
            ["waiting port", "waiting ports"],
        ][n];
        if narrowed {
            let uk = [
                ["з’єднання", "з’єднань", "з’єднань"],
                [
                    "порту, що очікує",
                    "портів, що очікують",
                    "портів, що очікують",
                ],
            ][n];
            let noun = win.noun(all, en, uk);
            return format!("{found} {} {all} {noun}", win.tr("of", "з"));
        }
        let uk = [
            ["з’єднання", "з’єднання", "з’єднань"],
            ["порт очікує", "порти очікують", "портів очікують"],
        ][n];
        format!("{found} {}", win.noun(found, en, uk))
    };
    let parts: Vec<_> = (0..2).filter(|&n| found[n] > 0).map(part).collect();
    if parts.is_empty() {
        return part(0);
    }
    parts.join(", ")
}

impl Page {
    /// A program that comes is closed, those that the user has opened stay so.
    pub(super) fn close_programs(&mut self, new: &[Line]) {
        let known = self.lines.iter().chain(&self.hidden);
        let open = known.filter(|l| l.is_head() && !self.folded.contains(&l.key));
        let open: HashSet<&String> = open.map(|l| &l.key).collect();
        let heads = new.iter().filter(|l| l.is_head() && !open.contains(&l.key));
        self.folded = heads.map(|l| l.key.clone()).collect();
    }
}

impl Manager {
    pub(in crate::workspace::manager) fn connection_menu(
        &mut self,
        win: &Window,
        point: Option<POINT>,
    ) -> Result<()> {
        const TOGGLE: u16 = 1;
        const THERE: u16 = 2;
        const HERE: u16 = 3;
        const FILE_PLACE: u16 = 4;
        let list = Network.list();
        let page = &self.sections.pages[Network as usize];
        let Some(row) = page.index() else {
            return Ok(());
        };
        if point.is_some_and(|p| win.row_at(list, p) != Some(row)) {
            return Ok(());
        }
        let Some(at) = point.or_else(|| win.row_anchor(list, Some(row))) else {
            return Ok(());
        };
        let line = &page.lines[row];
        let Subject::Connection(link) = &line.subject else {
            return Ok(());
        };
        let program = link.program.clone();
        let mut menu = Menu::default();
        if link.role == Role::Head {
            let label = match page.is_folded(&line.key) {
                true => win.tr("Show connections", "Показати з’єднання"),
                false => win.tr("Hide connections", "Сховати з’єднання"),
            };
            menu.action(TOGGLE, label).mark("\u{f168}");
        } else {
            // The words in place of a missing end are not an address.
            let there = line.cells[REMOTE].shown().contains(':');
            let label = win.tr("Copy remote address", "Копіювати віддалену адресу");
            menu.option(THERE, label, false, there).mark("\u{e8c8}");
            let label = win.tr("Copy local address", "Копіювати локальну адресу");
            menu.action(HERE, label);
        }
        menu.separator();
        let label = win.tr("Open file location", "Відкрити розташування файла");
        menu.option(FILE_PLACE, label, false, program.is_some())
            .mark("\u{e838}");
        let [there, here] = [REMOTE, LOCAL].map(|n| line.cells[n].shown().to_owned());
        match menu.at(win, at)? {
            TOGGLE => {
                self.fold(win, Network, row, None);
            }
            THERE => clipboard::copy(win.handle, &there)?,
            HERE => clipboard::copy(win.handle, &here)?,
            FILE_PLACE => launch(win, "--select", program.as_deref()),
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tcp(pid: u32, local: &str, remote: Option<&str>) -> (Connection, Option<String>) {
        let state = match remote {
            Some(_) => connections::State::Established,
            None => connections::State::Listening,
        };
        let connection = Connection {
            pid,
            local: local.parse().unwrap(),
            remote: remote.map(|at| at.parse().unwrap()),
            state: Some(state),
        };
        (connection, Some(format!("{pid}.exe")))
    }

    #[test]
    fn an_adapter_is_the_same_when_nothing_has_changed() {
        let [first, second] = [(); 2].map(|()| around());
        assert_eq!(first.len(), second.len());
        for (first, second) in first.into_iter().zip(second) {
            let still = |a: &Around| {
                (
                    a.internet,
                    Adapter {
                        moved: None,
                        ..a.adapter.clone()
                    },
                )
            };
            assert_eq!(still(&first), still(&second));
            let bytes = |a: &Around| a.adapter.moved.unwrap_or_default();
            assert!((0..2).all(|n| bytes(&first)[n] <= bytes(&second)[n]));
        }
    }

    fn found() -> Vec<(Connection, Option<String>)> {
        let mut found = vec![
            tcp(7, "192.0.2.7:50001", Some("203.0.113.1:443")),
            tcp(7, "192.0.2.7:50002", Some("203.0.113.2:443")),
            tcp(7, "127.0.0.1:8080", None),
            tcp(9, "0.0.0.0:445", None),
            tcp(8, "192.0.2.7:50003", Some("203.0.113.2:4070")),
        ];
        let (c, file) = tcp(9, "0.0.0.0:5353", None);
        found.push((Connection { state: None, ..c }, file));
        found
    }

    #[test]
    fn connections_stand_under_their_program_with_names_of_known_ports() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let (lines, talk) = lines(&win, found(), &Model::default());
        assert_eq!(talk, (2, 2));
        assert_eq!(summary(&win, talk), "2 apps are connected to 2 addresses");
        let shown = |line: &Line| line.cells.iter().map(|c| c.shown().to_owned()).collect();
        let row = |key: &str| -> Vec<String> {
            shown(lines.iter().find(|l| l.key.starts_with(key)).unwrap())
        };
        // The program itself, then one of its connections.
        assert_eq!(
            row("7.exe"),
            [
                "7.exe (3)",
                "7",
                "HTTPS, TCP",
                "2 addresses",
                "192.0.2.7",
                "2 of 3 connected"
            ]
        );
        assert_eq!(
            row("7 TCP 127"),
            [
                "7.exe",
                "7",
                "TCP",
                "This PC only",
                "127.0.0.1:8080",
                "Listening"
            ]
        );
        assert_eq!(row("9.exe")[4], "Ports 445, 5353");
        // The order of Windows does not change the words.
        let mut turned = found();
        turned.reverse();
        let (other, _) = super::lines(&win, turned, &Model::default());
        let same = other.iter().find(|l| l.key == "9.exe").unwrap();
        assert_eq!(same.cells[2].shown(), row("9.exe")[2]);
        assert!(number(0) == Cell::Missing && number(7) != Cell::Missing);
        assert_eq!(row("9 TCP")[2..4], ["Shared files (SMB)", "Any address"]);
        assert_eq!(row("9 UDP")[2], "Local names (mDNS)");
        assert_eq!(row("9 UDP")[5], "Open");
        // One connection needs no line above it.
        assert_eq!(row("8 TCP")[3], "203.0.113.2:4070");
        assert!(lines.iter().filter(|l| l.is_head()).count() == 2);
        Ok(())
    }

    #[test]
    fn what_has_ended_is_not_a_program_and_long_words_are_counted() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let ended = |n: u16| {
            let (local, remote) = (format!("192.0.2.7:{n}"), format!("203.0.113.9:{n}"));
            let (c, _) = tcp(0, &local, Some(&remote));
            let state = Some(connections::State::Closing);
            (Connection { state, ..c }, Some("[System Process]".into()))
        };
        let mut all = vec![ended(50001), ended(50002)];
        // One port for both kinds of address, and three services.
        all.extend(["0.0.0.0:445", "[::]:445", "0.0.0.0:135"].map(|at| tcp(5, at, None)));
        let (c, file) = tcp(5, "0.0.0.0:5353", None);
        all.push((Connection { state: None, ..c }, file));
        let (lines, _) = lines(&win, all, &Model::default());
        let words = |n: usize| -> Vec<&str> { lines.iter().map(|l| l.cells[n].shown()).collect() };
        let names = words(0);
        assert!(names.contains(&"Finished connections (2)"), "{names:?}");
        assert!(names.iter().all(|name| !name.contains("System Process")));
        assert!(words(2).contains(&"RPC and 2 more"), "{:?}", words(2));
        assert!(words(2).contains(&"Shared files (SMB)"));
        win.test_language(new_win::start::settings::Language::Ukrainian);
        let mut page = Page {
            lines,
            ..Default::default()
        };
        assert_eq!(count(&win, &page, false), "2 з’єднання, 3 порти очікують");
        let mut own = page.lines.iter();
        let one = own.position(|l| l.key.starts_with("0 TCP")).unwrap();
        page.hidden.push(page.lines.remove(one));
        assert_eq!(
            count(&win, &page, true),
            "1 з 2 з’єднань, 3 з 3 портів, що очікують"
        );
        Ok(())
    }

    #[test]
    fn a_program_opens_by_key_stays_open_and_a_search_finds_what_is_closed() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.open_section(&win, Network);
        let read = |m: &mut Manager, found| {
            let data = Data::Network(found, Vec::new());
            m.section_read(&win, Network, Ok(data));
        };
        read(&mut m, found());
        let names = |m: &Manager| -> Vec<String> {
            let lines = m.sections.pages[Network as usize].lines.iter();
            lines.map(|l| l.cells[0].shown().to_owned()).collect()
        };
        // The one with the most connections comes first.
        assert_eq!(names(&m), ["7.exe (3)", "8.exe", "9.exe (2)"]);
        let count = |m: &Manager| m.sections.pages[Network as usize].count.clone();
        assert_eq!(count(&m), "3 connections, 3 waiting ports");
        let list = Network.list();
        let plain = Modifiers::default();
        m.page(Network).selected = Some("7.exe".into());
        m.render_section(&win, Network);
        assert!(m.section_key(&win, Network, VK_RIGHT, list, plain));
        assert_eq!(names(&m).len(), 6);
        read(&mut m, found());
        assert_eq!(names(&m).len(), 6, "a reading leaves it open");
        assert!(m.section_key(&win, Network, VK_RETURN, list, plain));
        assert_eq!(names(&m).len(), 3);
        // A double click does the same, and nothing on a single connection.
        for (row, expected) in [(0, 6), (0, 3), (1, 3)] {
            m.event(&win, Event::Open(list, row))?;
            assert_eq!(names(&m).len(), expected);
        }
        // A closed program is searched too, by address, port and name of it.
        for (query, expected, found) in [
            (
                "203.0.113.2:443",
                &["7.exe (3)", "7.exe"][..],
                "1 of 3 connections",
            ),
            ("smb", &["9.exe (2)", "9.exe"], "1 of 3 waiting ports"),
            ("4070", &["8.exe"], "1 of 3 connections"),
            ("nothing", &[], "0 of 3 connections"),
        ] {
            win.text(SEARCH, query);
            m.section_query(&win, Network);
            assert_eq!(names(&m), expected, "{query}");
            assert_eq!(count(&m), found, "{query}");
        }
        win.text(SEARCH, "");
        m.section_query(&win, Network);
        assert_eq!(names(&m).len(), 3);
        Ok(())
    }
}
