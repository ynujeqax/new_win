//! File-use reports and selection are independent of the live process filter.
use super::{
    rows::{Known, PROGRAM},
    *,
};
use crate::{
    message::process::Member,
    surface::Surface as Pixels,
    workspace::{controls::Rows, process_model::Row},
};
use new_win::{
    native::{
        file_use::{self, Report},
        tasks::kept,
    },
    start::paths::{Item, Query},
};
use std::collections::{HashMap, HashSet};
use windows::Win32::Storage::FileSystem::FILE_ID_INFO;

pub(super) const SLOW: usize = 4;
/// Most checks answer sooner, and a button that only flashes is of no use.
const PATIENCE: u32 = 2000;

#[derive(Clone, Copy)]
pub(super) struct UserKey {
    file: FILE_ID_INFO,
    pid: u32,
    started: u64,
}

pub(super) struct Inspection {
    pub(super) file: FILE_ID_INFO,
    /// The same file for Files, when only its path was given.
    pub(super) item: Option<Item>,
    pub(super) report: Report,
    pub(super) verified: Vec<bool>,
    /// Checked with administrator rights.
    pub(super) approved: bool,
    owners: HashMap<(u32, u64), Row>,
}

impl Inspection {
    pub(super) fn check((file, mut report): (FILE_ID_INFO, Report)) -> Self {
        // The process table may be filtered, grouped or entirely hidden. Take
        // a sample on the inspection worker and key it by the full instance.
        let wanted: HashSet<_> = report
            .users
            .iter()
            .filter(|u| u.pid != 0 && u.started != 0)
            .map(|u| u.pid)
            .collect();
        let mut owners = HashMap::new();
        if !wanted.is_empty()
            && let Ok(sample) = scene::some(|pid| wanted.contains(&pid))
        {
            for p in sample {
                if let Some(started) = p.started {
                    owners.insert((p.pid, started), Row::sample(&p, None));
                }
            }
        }
        // Some programs describe themselves with nothing but a space.
        for user in &mut report.users {
            let owner: Option<&mut Row> = owners.get_mut(&(user.pid, user.started));
            match (user.application.trim(), owner) {
                ("", owner) => user.application = owner.map_or("", |r| r.label.trim()).into(),
                (name, Some(row)) => row.title = name.into(),
                _ => {}
            }
        }
        let verified = report
            .users
            .iter()
            .map(|u| owners.contains_key(&(u.pid, u.started)) || verified_user(u))
            .collect();
        Self {
            file,
            item: None,
            report,
            verified,
            approved: false,
            owners,
        }
    }

    /// Nobody to show, though Windows may have more to say.
    pub(super) fn empty(&self) -> bool {
        self.report.users.is_empty()
    }

    pub(super) fn complete(&self) -> bool {
        self.report.reboot_reasons == 0 && self.verified.iter().all(|&v| v)
    }

    /// The process on this line is still the one that was found.
    pub(super) fn confirmed(&self, n: usize) -> bool {
        self.verified.get(n) == Some(&true) && verified_user(&self.report.users[n])
    }

    pub(super) fn free(&self) -> bool {
        self.report.users.is_empty() && self.report.reboot_reasons == 0
    }

    pub(super) fn owner(&self, n: usize) -> Option<&Row> {
        let key = self.key(n)?;
        self.owners.get(&(key.pid, key.started))
    }

    /// The confirmed process on this line.
    pub(super) fn instance(&self, n: usize) -> Option<(u32, u64)> {
        self.key(n).map(|key| (key.pid, key.started))
    }

    pub(super) fn key(&self, n: usize) -> Option<UserKey> {
        let user = self.report.users.get(n)?;
        self.verified.get(n)?.then_some(UserKey {
            file: self.file,
            pid: user.pid,
            started: user.started,
        })
    }

    fn matching_row(&self, key: UserKey) -> Option<usize> {
        if self.file != key.file {
            return None;
        }
        self.report
            .users
            .iter()
            .zip(&self.verified)
            .position(|(u, &verified)| {
                verified && u.pid == key.pid && u.started == key.started && verified_user(u)
            })
    }
}

fn verified_user(user: &file_use::FileUser) -> bool {
    user.pid != 0
        && user.started != 0
        && scene::identity(user.pid).is_some_and(|(started, _)| started == user.started)
}

impl Manager {
    pub(super) fn open_owner_properties(&mut self, win: &Window) {
        if !self.file_page || self.properties.is_some() {
            return;
        }
        let Some(Ok(report)) = &self.report else {
            return;
        };
        let Some(index) = win.selection(USERS) else {
            return;
        };
        let Some(row) = report.owner(index) else {
            return;
        };
        let Some(file) = &self.file else { return };
        self.show_properties(win, row.clone(), Some(file.path().to_owned()));
    }

    pub(super) fn diagnostic_file(&self) -> Option<&Item> {
        if !self.file_page || self.properties.is_some() {
            return None;
        }
        let Some(Ok(report)) = &self.report else {
            return None;
        };
        match &self.file {
            Some(Request::Checked(item)) => (report.file == item.id()).then_some(item),
            _ => report.item.as_ref(),
        }
    }

    /// A check has no answer yet.
    pub(super) fn checking(&self) -> bool {
        self.report.is_none()
            && self.file.is_some()
            && (self.inspecting || self.requested.is_some())
    }

    /// The list has its place, also while it is read again.
    pub(super) fn listed(&self) -> bool {
        match &self.report {
            Some(Ok(data)) => !data.empty(),
            Some(Err(_)) => false,
            None => self.checking(),
        }
    }

    pub(super) fn switch_to_user(&mut self, win: &Window) {
        let Some(Ok(data)) = &self.report else { return };
        let Some(index) = win.selection(USERS) else {
            return;
        };
        let Some(key) = data.key(index) else { return };
        let windows = tasks::for_process(key.pid, key.started).unwrap_or_default();
        win.focus(self.owners(win));
        if windows.is_empty() {
            self.user_detail(win);
        } else {
            context::switch_window(win, &windows, |menu| menu.show(win, GO_TO_WINDOW));
        }
    }

    /// End the chosen process after an explicit answer. Nothing is done with
    /// the file, it is only checked again.
    pub(super) fn end_user(&mut self, win: &Window) {
        let Some(Ok(data)) = &self.report else { return };
        let Some(index) = win.selection(USERS) else {
            return;
        };
        let (Some(key), Some(row)) = (data.key(index), data.owner(index)) else {
            return;
        };
        let member = [Member {
            name: row.label.trim().to_owned(),
            pid: key.pid,
            started: key.started,
        }];
        if ending::confirmed(win, row, &member) {
            self.end_members(win, &member);
            self.inspect(win, self.file.clone());
        }
    }

    pub(super) fn inspect(&mut self, win: &Window, path: Option<Request>) {
        if let Some(Request::Graph(resource)) = path {
            self.open_section(win, Section::Performance);
            return self.show_resource(win, Some(resource));
        }
        self.sections.shown = None;
        let same = path.is_some() && self.file == path;
        if !same {
            self.whole = false;
            self.set_scope(None);
            self.pending_user = None;
            self.fresh = true;
        } else if let Some(Ok(previous)) = &self.report {
            self.pending_user = win.selection(USERS).and_then(|i| previous.key(i));
        }
        self.look.forget(same);
        self.generation = self.generation.wrapping_add(1);
        self.file = path.clone();
        self.report = None;
        self.rights = Default::default();
        self.origin = false;
        self.requested = path;
        self.slow = false;
        win.timer(SLOW, PATIENCE);
        win.rows(USERS, Rc::new(Vec::<Vec<String>>::new()), None, true);
        self.switch(win, true);
        self.run_inspection(win);
    }

    pub(super) fn slow_inspection(&mut self, win: &Window) {
        win.stop_timer(SLOW);
        self.slow = self.file_page && self.checking();
        if self.slow {
            self.layout(win);
        }
    }

    /// shortcut: Windows still finishes its reading and the answer is thrown
    /// away, so a new check waits for it. Try RmCancelCurrentTask if that is long.
    pub(super) fn cancel_inspection(&mut self, win: &Window) {
        self.generation = self.generation.wrapping_add(1);
        self.requested = None;
        self.receive_report(win, Err(io::ErrorKind::Interrupted.into()));
    }

    pub(super) fn run_inspection(&mut self, win: &Window) {
        // A reading of the file would be found as one more user.
        if self.inspecting || self.look.busy() || self.landing.busy() {
            return;
        }
        let Some(path) = self.requested.take() else {
            return;
        };
        let gen_id = self.generation;
        self.inspecting = self.jobs.submit(move || {
            let result = match path {
                Request::Path(path) => scene::users(&path).map(|found| {
                    let mut data = Inspection::check(found);
                    data.item = same_file(&path, data.file);
                    data
                }),
                Request::Checked(item) => file_use::inspect_item(&item).map(Inspection::check),
                // Answered above without a worker.
                Request::Graph(_) => Err(io::ErrorKind::InvalidInput.into()),
            };
            Reply::File(gen_id, result)
        });
        if !self.inspecting {
            self.layout(win);
        }
    }

    pub(super) fn receive_report(&mut self, win: &Window, result: io::Result<Inspection>) {
        // Only a current, successful query can consume the saved identity. The
        // first process of another file is shown at once, but it never takes
        // the place of one that was chosen.
        let chosen = result.as_ref().ok().and_then(|data| {
            if std::mem::take(&mut self.fresh) {
                return (0..data.verified.len()).find(|&n| data.key(n).is_some());
            }
            self.pending_user
                .take()
                .and_then(|key| data.matching_row(key))
        });
        let file = result.as_ref().ok();
        self.origin = file
            .is_some_and(|data| kept::holder(&data.file).is_some() || scene::on() && data.free());
        self.report = Some(result);
        self.scope_to_users(win);
        self.show_report(win, chosen);
        self.render(win, false);
        self.choose_same(win, USERS);
        if let Some(Ok(data)) = &self.report {
            let known = self.look.icons.borrow();
            let mut programs: Vec<_> = data
                .owners
                .values()
                .filter_map(|r| r.image.clone())
                .collect();
            programs.retain(|path| !known.contains_key(path));
            drop(known);
            self.read_look(win, programs);
        }
        self.user_detail(win);
    }

    /// Back to the window where the user could not remove this file. False
    /// when it waits no more.
    pub(super) fn return_to_files(&mut self) -> bool {
        let Some(Ok(data)) = &self.report else {
            return false;
        };
        let window = kept::answer(&data.file, data.free());
        self.origin = window.is_some();
        // Tests do not take the focus from the user.
        window.is_some_and(|window| cfg!(test) || kept::raise(window))
    }

    pub(super) fn show_report(&mut self, win: &Window, selected: Option<usize>) {
        let rows = match &self.report {
            Some(Ok(data)) => data
                .report
                .users
                .iter()
                .zip(&data.verified)
                .map(|(u, &verified)| User {
                    name: match u.application.as_str() {
                        "" => "—".into(),
                        name => name.into(),
                    },
                    line: panel::line(win, u, verified),
                    verified,
                    image: data
                        .owners
                        .get(&(u.pid, u.started))
                        .and_then(|row| row.image.clone()),
                })
                .collect(),
            _ => Vec::new(),
        };
        let users = Users {
            rows,
            icons: self.look.icons.clone(),
        };
        win.rows(USERS, Rc::new(users), selected, true);
        self.layout(win);
    }

    /// The chosen process has changed, or something about it became known.
    pub(super) fn user_detail(&mut self, win: &Window) {
        if !self.file_page || self.properties.is_some() {
            return;
        }
        let chosen = win.selection(USERS);
        if let (Some(Ok(data)), Some(n)) = (&self.report, chosen)
            && let (Some(key), Some(row)) = (data.key(n), data.owner(n))
        {
            let image = row.image.clone();
            self.ask_access((key.pid, key.started));
            if let Some(image) = image.filter(|_| !cfg!(test)) {
                self.ask_publisher(image);
            }
        }
        self.layout_glance(win);
        self.show_state(win);
    }
}

/// What a path means now, when it is still the file that was checked.
fn same_file(path: &Path, id: FILE_ID_INFO) -> Option<Item> {
    let item = Query::parse(path.to_str()?).ok()??.resolve().ok()?;
    (item.id() == id).then_some(item)
}

const CARE: u32 = 0xffca89;

struct User {
    name: String,
    line: String,
    /// Still the process that was found.
    verified: bool,
    image: Option<PathBuf>,
}

struct Users {
    rows: Vec<User>,
    icons: Known,
}

impl Rows for Users {
    fn len(&self) -> usize {
        self.rows.len()
    }

    fn value(&self, row: usize, column: usize) -> String {
        self.rows.get(row).map_or(String::new(), |u| match column {
            0 => u.name.clone(),
            _ => u.line.clone(),
        })
    }

    fn icon(&self, row: usize) -> Option<(&'static str, u32)> {
        let lost = self.rows.get(row).is_some_and(|u| !u.verified);
        Some(if lost { ("\u{ea19}", CARE) } else { PROGRAM })
    }

    fn tint(&self, row: usize, _column: usize) -> Option<u32> {
        self.rows.get(row).filter(|u| !u.verified).map(|_| CARE)
    }

    fn thumbnail(&self, row: usize) -> Option<Rc<Pixels>> {
        let path = self.rows.get(row)?.image.as_ref()?;
        self.icons.borrow().get(path)?.clone()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn a_long_check_can_be_cancelled_and_its_late_answer_is_dropped() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        (m.reading, m.inspecting) = (true, true);
        m.inspect(&win, Some(Request::Path("file".into())));
        let asked = m.generation;
        assert!(!win.tab_stop(CHECK_AGAIN) && win.value(CHECK_AGAIN) == "Check again");
        m.event(&win, Event::Timer(SLOW))?;
        assert!(win.tab_stop(CHECK_AGAIN) && win.value(CHECK_AGAIN) == "Cancel check");

        m.event(&win, Event::Button(CHECK_AGAIN))?;
        assert!(!m.checking() && m.requested.is_none() && m.generation != asked);
        assert!(win.value(FILE_NOTE).starts_with("Check cancelled"));
        assert!(m.file.is_some() && win.tab_stop(RECHECK));

        // The reading that was thrown away has not ended, the new one waits.
        m.event(&win, Event::Button(RECHECK))?;
        assert!(m.checking() && m.requested.is_some() && !win.tab_stop(CHECK_AGAIN));
        m.receive_report(&win, Ok(two_users(false)));
        assert_eq!(win.value(CHECK_AGAIN), "Check again");
        // A late timer changes nothing.
        m.event(&win, Event::Timer(SLOW))?;
        assert!(!m.slow && win.value(CHECK_AGAIN) == "Check again");
        Ok(())
    }

    #[test]
    fn only_a_confirmed_diagnosis_links_back_to_the_original_file() -> Result<()> {
        use new_win::start::paths::Query;
        let exe = std::env::current_exe().unwrap();
        let item = Query::parse(exe.to_str().unwrap())
            .unwrap()
            .unwrap()
            .resolve()
            .unwrap();
        let mut win = Window::isolated(Surface::Manager)?;
        let mut manager = Manager::new(&mut win)?;
        manager.reading = true;
        manager.inspecting = true;
        manager.inspect(&win, Some(Request::Checked(item.clone())));
        assert!(!win.tab_stop(SHOW_FILE));
        assert_eq!(win.value(FILE_TITLE), "Who uses this file");
        manager.receive_report(&win, Ok(two_users(false)));
        assert!(!win.tab_stop(SHOW_FILE));
        let mut confirmed = two_users(false);
        confirmed.file = item.id();
        manager.receive_report(&win, Ok(confirmed));
        assert_eq!(manager.diagnostic_file(), Some(&item));
        for (w, h) in [(640, 420), (1028, 560), (1234, 960), (1584, 960)] {
            win.resize_hidden(w, h)?;
            manager.layout(&win);
            let [x, y, width, height] = win.placed(SHOW_FILE).unwrap();
            assert!(win.tab_stop(SHOW_FILE) && x + width <= w);
            // Over the list, beside the name or the path of the file.
            assert!(y + height <= win.placed(USERS_TITLE).unwrap()[1]);
            for id in [GO_TO_WINDOW, CHECK_AGAIN, END_USER] {
                let [x, y, width, height] = win.placed(id).unwrap();
                assert!(x + width <= w && y + height <= h);
            }
        }
        manager.event(&win, Event::Button(CHECK_AGAIN))?;
        assert!(manager.diagnostic_file().is_none() && !win.tab_stop(SHOW_FILE));
        manager.inspect(&win, Some(Request::Path(exe)));
        assert!(win.placed(SHOW_FILE).is_none());
        manager.switch(&win, false);
        assert!(manager.diagnostic_file().is_none());
        Ok(())
    }

    #[test]
    fn only_a_window_with_a_failed_operation_is_offered_to_return_to() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.reading = true;
        m.inspecting = true;
        let mut file = FILE_ID_INFO::default();
        file.FileId.Identifier[3] = 42;
        let check = |m: &mut Manager, mut data: Inspection, free: bool| {
            data.file = file;
            if free {
                data = Inspection::check((
                    file,
                    Report {
                        users: vec![],
                        reboot_reasons: 0,
                    },
                ));
            }
            m.inspect(&win, Some(Request::Path("file".into())));
            m.receive_report(&win, Ok(data));
        };
        // The user only looked. Nothing speaks about an operation.
        check(&mut m, two_users(false), true);
        assert!(!win.tab_stop(SHOW_FILE) && win.value(FILE_NOTE).contains("may still be"));
        assert!(win.placed(USERS).is_none() && win.placed(END_USER).is_none());
        assert_eq!(win.value(USERS_TITLE), "No matches found");

        let other = Window::isolated(Surface::Files)?;
        let files = other.handle;
        kept::publish(files, Some(&file));
        check(&mut m, two_users(false), false);
        assert!(win.tab_stop(SHOW_FILE) && win.tab_stop(USERS));
        assert_eq!(win.value(SHOW_FILE), "Return to Files");
        check(&mut m, two_users(false), true);
        assert!(m.origin && win.value(FILE_NOTE).contains("Try the operation again"));
        assert_eq!(win.value(SHOW_FILE), "Return to Files");
        assert_eq!(m.file_content(&win), SHOW_FILE);
        assert!(win.placed(GO_TO_WINDOW).is_none());
        m.event(&win, Event::Button(SHOW_FILE))?;
        let mut told = MSG::default();
        let (id, remove) = (kept::RETURN, PM_REMOVE);
        assert!(unsafe { PeekMessageW(&mut told, Some(files), id, id, remove) }.as_bool());
        assert_eq!((told.wParam.0, told.lParam.0), (1, kept::key(&file)));

        // The window did something else in between.
        kept::publish(files, None);
        assert!(!m.return_to_files() && !m.origin);
        assert!(!unsafe { PeekMessageW(&mut told, Some(files), id, id, remove) }.as_bool());
        Ok(())
    }

    #[test]
    fn diagnostic_rechecks_never_switch_to_a_different_file_at_the_same_path() -> Result<()> {
        use new_win::start::paths::Query;
        use std::{fs, time::Duration};
        let root = std::env::temp_dir().join(format!("new-win-diagnostic-{}", std::process::id()));
        fs::create_dir(&root)?;
        let path = root.join("тест & файл.txt");
        let original = root.join("first.txt");
        fs::write(&path, b"original")?;
        let item = Query::parse(path.to_str().unwrap())
            .unwrap()
            .unwrap()
            .resolve()
            .unwrap();
        fs::rename(&path, &original)?;
        fs::write(&path, b"second")?;
        let mut win = Window::isolated(Surface::Manager)?;
        let mut manager = Manager::new(&mut win)?;
        manager.reading = true;
        let request = Request::Checked(item);
        manager.event(&win, Event::Inspect(Some(request.clone())))?;
        for step in 0..3 {
            match step {
                1 => assert!(manager.key(&win, VK_F5, USERS)),
                2 => manager.event(&win, Event::Button(CHECK_AGAIN))?,
                _ => {}
            }
            let reply = manager
                .jobs
                .inbox
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            assert!(
                matches!(&reply,Reply::File(_, Err(e)) if e.kind() == io::ErrorKind::InvalidData)
            );
            assert!(manager.jobs.out.send(reply).is_ok());
            manager.ready(&win);
            assert!(win.value(FILE_NOTE).contains("changed"));
            assert_eq!(manager.file.as_ref(), Some(&request));
            assert!(!manager.inspecting && !win.tab_stop(GO_TO_WINDOW));
        }
        manager.event(&win, Event::Button(DISMISS))?;
        assert!(manager.file.is_none() && manager.report.is_none());
        assert_eq!(fs::read(&path)?, b"second");
        assert_eq!(fs::read(&original)?, b"original");
        fs::remove_file(path)?;
        fs::remove_file(original)?;
        fs::remove_dir(root)?;
        Ok(())
    }

    pub(in super::super) fn two_users(reverse: bool) -> Inspection {
        let pid = std::process::id();
        let started = processes::identity(pid).unwrap().0;
        let mut users = vec![
            file_use::FileUser {
                pid: 4_000_000_001,
                started: 1,
                application: "Other".into(),
                service: String::new(),
            },
            file_use::FileUser {
                pid,
                started,
                application: "Current".into(),
                service: String::new(),
            },
        ];
        if reverse {
            users.reverse();
        }
        Inspection::check((
            FILE_ID_INFO::default(),
            Report {
                users,
                reboot_reasons: 0,
            },
        ))
    }

    #[test]
    fn owner_properties_preserve_inspection_in_a_filtered_and_narrow_window() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1234, 540)?;
        let mut m = Manager::new(&mut win)?;
        m.reading = true;
        m.model.set_filter("hidden-by-filter".into());
        win.text(SEARCH, &m.model.filter);
        let source = PathBuf::from(r"C:\Fixture\checked.txt");
        m.file = Some(Request::Path(source.clone()));
        m.switch(&win, true);
        let mut report = two_users(false);
        let current = report.report.users.last().unwrap().pid;
        assert_eq!(current, std::process::id());
        assert!(report.owner(0).is_none());
        // The question before the end of it has the name of the program.
        assert_eq!(ending::named(report.owner(1).unwrap()), "Current");
        report.report.users.splice(
            0..0,
            (0..20).map(|i| file_use::FileUser {
                pid: 4_000_001_000 + i,
                started: 1,
                application: "Other".into(),
                service: String::new(),
            }),
        );
        report.verified.splice(0..0, std::iter::repeat_n(false, 20));
        m.report = Some(Ok(report));
        m.show_report(&win, Some(21));
        let top = win.first_row(USERS);
        assert!(top > 0 && win.tab_stop(OWNER_PROPERTIES));
        assert!(m.model.rows.is_empty());
        m.event(&win, Event::Button(OWNER_PROPERTIES))?;
        assert!(m.properties.as_ref().unwrap().tab == properties::Tab::Handles);
        // The way back has its name there, the commands are on the other tabs.
        assert_eq!(win.value(properties::RETURN), "Back to file check");
        assert!(win.tab_stop(properties::RETURN) && win.placed(properties::END).is_none());
        m.open_tab(&win, properties::Tab::Overview);
        assert!(!win.tab_stop(properties::RETURN) && win.placed(properties::END).is_some());
        m.open_tab(&win, properties::Tab::Handles);
        m.event(&win, Event::Button(properties::RETURN))?;
        assert!(m.properties.is_none() && !win.tab_stop(properties::RETURN));
        m.open_owner_properties(&win);
        let page = m.properties.as_ref().unwrap();
        assert_eq!(page.row.pid, Some(current));
        assert!(win.value(PROPERTY_TEXT).contains("checked.txt"));
        assert!(!win.tab_stop(OWNER_PROPERTIES));
        m.event(&win, Event::Button(PROPERTY_BACK))?;
        assert_eq!(win.first_row(USERS), top);
        assert_eq!(win.selection(USERS), Some(21));
        m.open_owner_properties(&win);
        win.resize_hidden(640, 420)?;
        m.layout(&win);
        assert!(m.key(&win, VK_ESCAPE, PROPERTY_TEXT));
        assert_eq!(win.selection(USERS), Some(21));
        let first = win.first_row(USERS);
        assert!(
            first <= 21 && first + win.full_rows(USERS) > 21,
            "first={first}, old={top}"
        );
        assert_eq!(m.file, Some(Request::Path(source)));
        assert_eq!(m.model.filter, "hidden-by-filter");
        assert!(win.tab_stop(OWNER_PROPERTIES));
        assert!(win.value(PROPERTY_TEXT).is_empty());
        m.open_owner_properties(&win);
        assert!(m.properties.is_some());
        m.inspecting = true;
        m.event(&win, Event::Inspect(Some(Request::Path("next.txt".into()))))?;
        assert!(m.properties.is_none() && m.report.is_none());
        assert!(win.value(PROPERTY_TEXT).is_empty());
        assert_eq!(win.value(FILE_NAME), "next.txt");
        assert!(!win.tab_stop(OWNER_PROPERTIES));
        Ok(())
    }

    #[test]
    fn owner_properties_refuse_unconfirmed_or_reused_instances() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut manager = Manager::new(&mut win)?;
        manager.reading = true;
        manager.file = Some(Request::Path("file.txt".into()));
        manager.switch(&win, true);
        manager.report = Some(Ok(two_users(false)));
        manager.show_report(&win, Some(0));
        assert!(!win.tab_stop(END_USER) && win.value(USER_FACTS).contains("Not confirmed"));
        assert!(win.value(FILE_NOTE).contains("may be incomplete"));
        manager.open_owner_properties(&win);
        assert!(manager.properties.is_none() && !win.tab_stop(OWNER_PROPERTIES));
        let owner = manager
            .report
            .as_mut()
            .unwrap()
            .as_mut()
            .unwrap()
            .owners
            .values_mut()
            .next()
            .unwrap();
        let Some(Key::Process(_, ref mut started)) = owner.key else {
            panic!("missing process")
        };
        *started += 1;
        manager.show_report(&win, Some(1));
        manager.open_owner_properties(&win);
        assert!(manager.properties.is_none() && !win.tab_stop(OWNER_PROPERTIES));
        assert!(win.value(FILE_NOTE).contains("no longer verified"));
        Ok(())
    }

    #[test]
    fn matches_the_same_file_and_verified_instance_only() {
        let first = two_users(false);
        assert!(first.key(0).is_none());
        let key = first.key(1).unwrap();
        let mut next = two_users(true);
        assert_eq!(next.matching_row(key), Some(0));
        next.file.FileId.Identifier[0] = 1;
        assert_eq!(next.matching_row(key), None);
        next.file = first.file;
        next.file.VolumeSerialNumber += 1;
        assert_eq!(next.matching_row(key), None);
        next.file = first.file;
        next.report.users[0].started += 1;
        assert_eq!(next.matching_row(key), None);
        next.report.users[0].started -= 1;
        next.verified[0] = false;
        assert_eq!(next.matching_row(key), None);
    }

    #[test]
    fn recheck_preserves_selection_across_reordering_and_discards_stale_replies() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.reading = true;
        m.file = Some(Request::Path("file".into()));
        m.switch(&win, true);
        m.report = Some(Ok(two_users(false)));
        m.show_report(&win, Some(1));
        assert_eq!(win.value(GO_TO_WINDOW), "Switch to Current");
        // Keep the job pending and deliver controlled replies to the real mailbox.
        m.inspecting = true;
        assert!(m.key(&win, VK_F5, USERS));
        let old = m.generation;
        assert!(m.key(&win, VK_F5, USERS));
        assert_eq!(win.selection(USERS), None);
        assert_eq!(win.value(GO_TO_WINDOW), "Switch to window");
        m.requested = None;
        m.jobs
            .out
            .send(Reply::File(old, Ok(two_users(false))))
            .unwrap();
        m.ready(&win);
        assert!(m.report.is_none() && m.pending_user.is_some());
        m.jobs
            .out
            .send(Reply::File(m.generation, Ok(two_users(true))))
            .unwrap();
        m.ready(&win);
        assert_eq!(win.selection(USERS), Some(0));
        assert_eq!(win.value(GO_TO_WINDOW), "Switch to Current");
        assert!(win.value(USER_FACTS).contains("No available window"));
        assert!(!win.tab_stop(GO_TO_WINDOW));
        assert!(m.key(&win, VK_RETURN, USERS));
        assert_eq!(win.selection(USERS), Some(0));
        assert!(win.value(FILE_NOTE).contains("may be incomplete"));
        m.event(&win, Event::Preferences)?;
        assert_eq!(win.value(GO_TO_WINDOW), "Switch to Current");
        m.inspecting = true;
        m.event(&win, Event::Button(CHECK_AGAIN))?;
        m.receive_report(&win, Err(io::ErrorKind::PermissionDenied.into()));
        assert!(m.pending_user.is_some() && win.selection(USERS).is_none());
        m.inspect(&win, Some(Request::Path("another".into())));
        m.receive_report(&win, Ok(two_users(true)));
        assert!(m.pending_user.is_none());
        assert_eq!(win.selection(USERS), Some(0), "the first of another file");
        // One that has ended leaves nothing chosen.
        m.inspect(&win, Some(Request::Path("another".into())));
        let mut gone = two_users(false);
        gone.report.users[1].started += 1;
        gone.verified[1] = false;
        m.receive_report(&win, Ok(gone));
        assert!(win.selection(USERS).is_none());
        m.inspect(&win, Some(Request::Path("another".into())));
        m.receive_report(&win, Ok(two_users(true)));
        assert!(win.selection(USERS).is_none());
        assert_eq!(win.value(GO_TO_WINDOW), "Switch to window");
        // A name that would lose its end is left out.
        let mut long = two_users(true);
        long.report.users[0].application = "Windows PowerShell and more".into();
        m.inspect(&win, Some(Request::Path("long".into())));
        m.receive_report(&win, Ok(long));
        assert_eq!(win.selection(USERS), Some(0));
        assert_eq!(win.value(GO_TO_WINDOW), "Switch to window");
        Ok(())
    }

    #[test]
    fn a_drive_that_went_away_leaves_nothing_to_act_on() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1584, 960)?;
        let mut m = Manager::new(&mut win)?;
        m.reading = true;
        m.file = Some(Request::Path(r"E:\Fixture\checked.txt".into()));
        m.switch(&win, true);
        // Windows reports the same as a plain code and as an HRESULT.
        for code in [21, 433, 1006, 1167, 0x8007_048f_u32 as i32] {
            m.fresh = true;
            m.receive_report(&win, Ok(two_users(true)));
            assert!(win.tab_stop(END_USER) && win.tab_stop(OWNER_PROPERTIES));
            m.receive_report(&win, Err(io::Error::from_raw_os_error(code)));
            let note = win.value(FILE_NOTE);
            assert!(note.contains("The drive was disconnected."), "{note}");
            for id in [USERS, SHOW_FILE, GO_TO_WINDOW, OWNER_PROPERTIES, END_USER] {
                assert!(!win.tab_stop(id), "{id} after {code}");
            }
            assert!(m.diagnostic_file().is_none());
            assert!(win.tab_stop(RECHECK) || win.tab_stop(CHECK_AGAIN));
        }
        Ok(())
    }

    #[test]
    fn stale_inspection_cannot_replace_a_newer_result_or_reopen_closed_details() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.reading = true;
        m.inspecting = true;
        m.inspect(&win, Some(Request::Path("current".into())));
        m.requested = None;
        let stale = m.generation.wrapping_sub(1);
        let reply = |id| {
            Reply::File(
                id,
                Ok(Inspection::check((
                    FILE_ID_INFO::default(),
                    Report {
                        users: vec![],
                        reboot_reasons: 0,
                    },
                ))),
            )
        };
        assert!(m.jobs.out.send(reply(stale)).is_ok());
        m.ready(&win);
        assert!(m.report.is_none());
        assert_eq!(win.value(FILE_NAME), "current");
        assert!(m.jobs.out.send(reply(m.generation)).is_ok());
        m.ready(&win);
        assert!(m.report.is_some());
        assert!(win.value(FILE_NOTE).contains("may still be in use"));
        m.inspecting = true;
        m.inspect(&win, Some(Request::Path("queued".into())));
        let prior = m.generation;
        // The shortcut of Processes keeps the check beside the list.
        m.event(&win, Event::Processes)?;
        assert!(m.file_page && m.requested.is_some());
        m.event(&win, Event::Button(DISMISS))?;
        assert!(!m.file_page && m.requested.is_none() && m.file.is_none());
        assert!(m.jobs.out.send(reply(prior)).is_ok());
        m.ready(&win);
        assert!(m.report.is_none());
        assert!(win.value(FILE_NAME).is_empty() && win.value(FILE_NOTE).is_empty());
        Ok(())
    }
}
