//! The panel of one program: the folders pinned in Files or the recent files
//! and the commands of the program, then what the bar can do with it.
use super::{
    flyout::{self, Item, Panel, Style},
    *,
};
use crate::message::process::{self, Kind, Question};
use new_win::{
    files::bookmarks::{self, Collection},
    start::paths,
};
use std::path::{Path, PathBuf};

const PLACE: u16 = flyout::FIRST_ID;
const RECENT: u16 = 860;
const OFFER: u16 = 880;
const OPEN: u16 = 900;
const SHOW: u16 = 901;
const PIN: u16 = 902;
const MOVE: u16 = 903;
const CLOSE: u16 = 904;
const PROCESSES: u16 = 905;
const PERFORMANCE: u16 = 906;
const TASK: u16 = 907;
const ELEVATED: u16 = 908;
const LOCATION: u16 = 909;
const END: u16 = 910;
const ABOVE: u16 = 911;
const WIDTH: i32 = 286;
const ROW: i32 = crate::theme::size::NAV;
/// The commands of a program mostly take 40 to 80 ms.
const SOON: Duration = Duration::from_millis(120);

pub(super) struct View {
    pub panel: Panel,
    /// The rows keep their windows even when the bar changes behind them.
    group: Group,
    title: String,
    hung: Option<Hung>,
    pinned: bool,
    /// Only the bar with Start has pins.
    pins: bool,
    movable: bool,
    art: Option<flyout::Art>,
    places: Vec<paths::Item>,
    about: shell::About,
    /// The file of the program, known before the panel was shown. Rows that
    /// came later would push the others away from the pointer.
    file: Option<PathBuf>,
    order: Vec<u16>,
}

/// Those of the same name are told apart by the folder they are in.
fn names(places: &[&Path]) -> Vec<String> {
    let name = |path: &std::path::Path| match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => path.display().to_string(),
    };
    let short: Vec<_> = places.iter().map(|path| name(path)).collect();
    let twice = |n: usize| {
        let same = |other: &String| other.to_lowercase() == short[n].to_lowercase();
        short.iter().filter(|other| same(other)).count() > 1
    };
    let full = places.iter().enumerate().map(|(n, path)| {
        let parent = path.parent().filter(|_| twice(n));
        parent.map_or_else(
            || short[n].clone(),
            |parent| format!("{} · {}", short[n], name(parent)),
        )
    });
    full.collect()
}

/// A window that does not answer, with its owner.
#[derive(Clone)]
struct Hung {
    target: Target,
    image: PathBuf,
    window: String,
}

impl Hung {
    fn of(task: &Task) -> Option<Self> {
        let (target, image) = task.target.hung()?;
        Some(Self {
            target,
            image,
            window: task.title.clone(),
        })
    }

    /// The same question as in Task Manager.
    fn agreed(&self, win: &Window, group: &Group, title: &str) -> bool {
        // The button can belong to the picture that Windows shows instead.
        let own = matches!(&group.app, AppKey::Image(path) if *path == self.image);
        let stem = self.image.file_stem().unwrap_or_default().to_string_lossy();
        let name = if own { title } else { &stem };
        let question = Question {
            title: format!("{} {name}?", win.tr("End", "Завершити")),
            about: win
                .tr(
                    "Windows will force this process to close.",
                    "Windows примусово закриє цей процес.",
                )
                .into(),
            image: Some(&self.image),
            name,
            window: self.window.clone(),
            side: format!("PID {}", self.target.pid()),
            members: &[],
            open: false,
            warning: [
                win.tr(
                    "Unsaved changes may be lost.",
                    "Незбережені зміни може бути втрачено.",
                ),
                win.tr(
                    "If the app is only busy, it will answer again after a while.",
                    "Якщо програма лише зайнята, згодом вона знову відповість.",
                ),
            ],
            kind: Kind::Danger,
            action: win.tr("End task", "Завершити"),
            refuse: None,
        };
        process::show(win.handle, win.uk(), &question)
    }
}

impl View {
    fn know(&mut self, about: shell::About) {
        if !self.pinned && !about.name.is_empty() {
            self.title.clone_from(&about.name);
        }
        self.about = about;
    }

    fn actions(&self, win: &Window) -> Vec<(u16, &'static str, String)> {
        let count = self.group.windows.len();
        let mut rows: Vec<(u16, &str, String)> = Vec::new();
        if self.group.app == AppKey::Manager {
            // It has one window, which these pages open or turn.
            let page = win.tr("Processes", "Процеси");
            rows.push((PROCESSES, "\u{e71d}", page.into()));
            let page = win.tr("Performance", "Продуктивність");
            rows.push((PERFORMANCE, "\u{e9d9}", page.into()));
            let text = win.tr("Run new task…", "Нове завдання…");
            rows.push((TASK, "\u{e710}", text.into()));
        } else if count == 0 {
            rows.push((OPEN, "\u{e8a7}", win.tr("Open", "Відкрити").into()));
        } else {
            let text = win.tr("New window", "Нове вікно");
            rows.push((OPEN, "\u{ecaa}", text.into()));
        }
        if self.file.is_some() {
            let text = win.tr("Run as administrator", "Запустити від імені адміністратора");
            rows.push((ELEVATED, "\u{e83d}", text.into()));
            let text = win.tr("Open file location", "Відкрити розташування файла");
            rows.push((LOCATION, "\u{e838}", text.into()));
        }
        if count > 1 {
            let text = win.tr("Show windows", "Показати вікна");
            rows.push((SHOW, "\u{e81e}", format!("{text} ({count})")));
        }
        if let [task] = &*self.group.windows {
            let text = match task.target.above() {
                true => win.tr("No longer keep on top", "Не тримати поверх інших"),
                false => win.tr("Keep on top", "Тримати поверх інших"),
            };
            rows.push((ABOVE, above::SIGN, text.into()));
        }
        if self.pinned {
            let text = win.tr("Unpin from taskbar", "Відкріпити від панелі");
            rows.push((PIN, "\u{e77a}", text.into()));
        } else if self.pins && !matches!(self.group.app, AppKey::Window(_)) {
            let text = win.tr("Pin to taskbar", "Закріпити на панелі");
            rows.push((PIN, "\u{e718}", text.into()));
        }
        if self.movable {
            let text = win.tr("Move with arrow keys", "Перемістити стрілками");
            rows.push((MOVE, "\u{e7c2}", text.into()));
        }
        if count > 0 {
            let text = match count {
                1 => win.tr("Close window", "Закрити вікно").into(),
                _ => {
                    let text = win.tr("Close all windows", "Закрити всі вікна");
                    format!("{text} ({count})")
                }
            };
            rows.push((CLOSE, "\u{e711}", text));
        }
        // A request to close waits as long as the window does not answer.
        if self.hung.is_some() {
            let text = win.tr("End task (not responding)", "Завершити (не відповідає)");
            rows.push((END, "\u{e7ba}", text.into()));
        }
        rows
    }

    fn render(&mut self, win: &Window, focus: u16, keyboard: bool) -> Result<()> {
        let mark = match self.group.app {
            AppKey::Files => paint::Mark::Files,
            AppKey::Manager => paint::Mark::Manager,
            _ => paint::Mark::App,
        };
        let mut head = Item::label(
            [16, 14, WIDTH - 32, 24],
            Style::Program(mark, 15),
            &self.title,
        );
        head.art = self.art.clone();
        let paths: Vec<_> = self.places.iter().map(paths::Item::path).collect();
        let recent: Vec<_> = self.about.recent.iter().map(PathBuf::as_path).collect();
        let offers = self.about.offers.iter().map(|offer| offer.title.clone());
        let sections = [
            (
                win.tr("Pinned folders", "Закріплені папки"),
                (PLACE, Style::Folder, win.tr(", folder", ", папка")),
                names(&paths),
            ),
            (
                win.tr("Recent files", "Останні файли"),
                (
                    RECENT,
                    Style::Listed("\u{e8a5}"),
                    win.tr(", file", ", файл"),
                ),
                names(&recent),
            ),
            (
                win.tr("Program commands", "Команди програми"),
                (OFFER, Style::Listed("\u{e8a7}"), ""),
                offers.collect(),
            ),
        ];
        let mut v = vec![head];
        let mut y = 61;
        for (title, (first, style, kind), rows) in sections {
            if rows.is_empty() {
                continue;
            }
            let place = [20, y, WIDTH - 40, 18];
            v.push(Item::label(place, Style::Hint(false), title));
            y += 23;
            for (id, name) in (first..).zip(rows) {
                let spoken = format!("{name}{kind}");
                let place = [8, y, WIDTH - 16, ROW - 2];
                v.push(Item::label(place, style, name).button(id, spoken));
                y += ROW;
            }
            v.push(Item::label([17, y + 12, WIDTH - 34, 1], Style::Rule, ""));
            y += 22;
        }
        if v.len() == 1 {
            y = 52;
        }
        for (id, mark, text) in self.actions(win) {
            let place = [8, y, WIDTH - 16, ROW - 2];
            v.push(Item::label(place, Style::Listed(mark), text.clone()).button(id, text));
            y += ROW;
        }
        self.order = v.iter().map(|item| item.id).filter(|&id| id != 0).collect();
        self.panel.update(win, (WIDTH, y + 13), v, focus, keyboard)
    }
}

impl Bar {
    /// The icon that the button of the program has now.
    pub(super) fn art(&self, group: &Group) -> Option<flyout::Art> {
        let target = group.windows.first().map(|t| t.target);
        let icon = target.and_then(|t| self.icons.get(&t)?.as_ref());
        let icon = icon.or_else(|| self.pins.icons.get(&group.app)?.as_ref())?;
        let art = crate::surface::Surface::from_handle(icon.0)?;
        Some(flyout::Art(Rc::new(art)))
    }

    pub(super) fn jump_panel(&mut self, win: &Window, id: u16, keyboard: bool) -> Result<()> {
        let index = usize::from(id - FIRST);
        let Some(group) = self.buttons.get(index).cloned() else {
            return Ok(());
        };
        self.hide_panel(win);
        let pin = self.inventory.pin(&group.app);
        // A window title names one document. The name of the program comes from
        // Windows, until then its file has to do.
        let title = match (&group.app, pin) {
            (AppKey::Files | AppKey::Manager, _) => self.caption(win, &group).to_owned(),
            (_, Some(pin)) => pin.name.clone(),
            (AppKey::Image(path), None) => {
                let name = path.file_stem().unwrap_or(path.as_os_str());
                name.to_string_lossy().into_owned()
            }
            _ => self.caption(win, &group).to_owned(),
        };

        let mut view = View {
            panel: Panel::new(win, id, &title)?,
            title,
            hung: group.windows.iter().find_map(Hung::of),
            pinned: pin.is_some(),
            pins: win.primary(),
            // The mouse simply drags the button.
            movable: keyboard && self.layout.visible > 1,
            art: self.art(&group),
            places: Vec::new(),
            about: Default::default(),
            file: None,
            order: Vec::new(),
            group,
        };
        let files = view.group.app == AppKey::Files;
        let app = view.group.app.clone();
        let window = view.group.windows.first().map(|t| t.target);
        let pin = pin.cloned();
        // The panel opens with its commands and folders when they come soon.
        // Later ones make it grow, and it is useful without them.
        if matches!(app, AppKey::Image(_) | AppKey::App(_)) {
            let (send, ready) = channel();
            self.jobs.submit(move || {
                let window = window.and_then(|target| target.window());
                let about = shell::about(&app, pin.as_ref(), window);
                let _ = send.send(about.clone());
                Reply::About(app, about)
            });
            view.know(ready.recv_timeout(SOON).unwrap_or_default());
            view.file = view.about.file.clone();
        }
        if let Some(folder) = self.pins.folder.clone().filter(|_| files) {
            let (send, ready) = channel();
            self.jobs.submit(move || {
                let saved = bookmarks::Store(folder).load().unwrap_or_default();
                let own = saved.items(Collection::Pinned).iter();
                let places: Vec<_> = own.filter_map(|link| link.item().cloned()).collect();
                let _ = send.send(places.clone());
                Reply::Places(places)
            });
            view.places = ready.recv_timeout(SOON).unwrap_or_default();
        }
        let first = view.actions(win)[0].0;
        view.render(win, first, keyboard)?;
        self.overlay = Some(Overlay::Jump(Box::new(view)));
        self.layout(win);
        Ok(())
    }

    /// The panel grows upwards, so its actions stay under the pointer.
    pub(super) fn places_ready(&mut self, win: &Window, places: Vec<paths::Item>) {
        let Some(Overlay::Jump(view)) = &mut self.overlay else {
            return;
        };
        if view.group.app != AppKey::Files || view.places == places {
            return;
        }
        view.places = places;
        self.grown(win);
    }

    pub(super) fn about_ready(&mut self, win: &Window, app: AppKey, about: shell::About) {
        let Some(Overlay::Jump(view)) = &mut self.overlay else {
            return;
        };
        if view.group.app != app || view.about == about {
            return;
        }
        view.know(about);
        self.grown(win);
    }

    fn grown(&mut self, win: &Window) {
        let Some(Overlay::Jump(view)) = &mut self.overlay else {
            return;
        };
        let (focus, keyboard) = (view.panel.focused(), view.panel.keyboard());
        if view.render(win, focus, keyboard).is_err() {
            self.hide_panel(win);
        }
    }

    pub(super) fn place_missing(&self, win: &Window) {
        win.error(win.tr(
            "The folder is unavailable\nIt was moved, deleted or its drive is not connected. \
             The link stays in Files.",
            "Папка недоступна\nЇї переміщено, видалено або її диск не під’єднано. \
             Посилання лишається у Провіднику.",
        ));
    }

    pub(super) fn jump_click(&mut self, win: &Window, id: u16) {
        let Some(Overlay::Jump(view)) = &self.overlay else {
            return;
        };
        if !view.order.contains(&id) {
            return;
        }
        let place = view.places.get(usize::from(id - PLACE)).cloned();
        let nth = |first| id.checked_sub(first).map(usize::from);
        let offer = nth(OFFER).and_then(|n| view.about.offers.get(n)).cloned();
        let recent = nth(RECENT).and_then(|n| view.about.recent.get(n)).cloned();
        let recent = recent.zip(view.about.file.clone());
        let (group, pinned, file) = (view.group.clone(), view.pinned, view.file.clone());
        let (hung, title) = (view.hung.clone(), view.title.clone());
        self.hide_panel(win);
        match id {
            OPEN => self.another(win, &group),
            PROCESSES => launch(win, "--processes", None),
            PERFORMANCE => launch(win, "--performance", Some("cpu".as_ref())),
            TASK => crate::message::run::show(win.handle, win.uk()),
            ELEVATED => {
                let Some(file) = file else { return };
                let owner = win.handle.0 as usize;
                self.start_job(win, move || actions::elevated(owner, &file));
            }
            LOCATION => {
                let Some(file) = file else { return };
                self.start_job(win, move || {
                    file.is_file() && crate::workspace::select(&file).is_ok()
                });
            }
            SHOW => {
                let now = self.buttons.iter().position(|g| g.app == group.app);
                if let Some(n) = now.filter(|&n| n < self.layout.visible) {
                    self.show(win, FIRST + n as u16, 0, true);
                }
            }
            ABOVE => {
                if let Some(task) = group.windows.first() {
                    self.window_above(win, task.target);
                }
            }
            PIN if pinned => self.unpin(win, &group.app),
            PIN => self.pin(win, &group),
            MOVE => self.begin_move(win, &group.app),
            CLOSE => {
                let all = group.windows.iter().map(|t| t.target).collect();
                self.close_windows(win, all);
            }
            END => {
                let Some(hung) = hung else { return };
                if hung.agreed(win, &group, &title) {
                    // It can have answered again while the question was open,
                    // and then nothing has to be lost.
                    self.start_job(win, move || {
                        hung.target.hung().is_none() || hung.target.end().is_ok()
                    });
                }
            }
            _ => {
                if let Some(offer) = offer {
                    return self.start_job(win, move || offer.run().is_ok());
                }
                if let Some((file, program)) = recent {
                    return self.start_job(win, move || {
                        file.is_file() && incoming::open_with(&program, &[file])
                    });
                }
                let Some(place) = place else { return };
                // Another folder may stand at the saved path by now.
                let sent = self.jobs.submit(move || {
                    let open = || crate::workspace::spawn_component("--files", Some(place.path()));
                    Reply::Place(place.verify().is_ok() && open().is_ok())
                });
                if !sent {
                    self.command_error(win);
                }
            }
        }
    }

    pub(super) fn jump_key(&mut self, win: &Window, key: VIRTUAL_KEY, shift: bool) {
        let Some(Overlay::Jump(view)) = &mut self.overlay else {
            return;
        };
        match key {
            VK_ESCAPE => {
                let from = view.panel.from;
                self.hide_panel(win);
                win.focus(from);
            }
            VK_TAB => view.panel.tab(win, &view.order, shift),
            VK_DOWN => view.panel.tab(win, &view.order, false),
            VK_UP => view.panel.tab(win, &view.order, true),
            VK_RETURN | VK_SPACE => {
                let id = view.panel.focused();
                self.jump_click(win, id);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bookmarks::Bookmarks;
    use std::fs;

    fn saved(path: &Path) -> paths::Item {
        let query = paths::Query::parse(path.to_str().unwrap());
        query.ok().flatten().unwrap().resolve().ok().unwrap()
    }

    fn view(bar: &Bar) -> &View {
        match &bar.overlay {
            Some(Overlay::Jump(view)) => view,
            _ => panic!("the panel is closed"),
        }
    }

    fn wait(bar: &mut Bar, win: &Window, done: impl Fn(&Bar) -> bool) {
        let start = Instant::now();
        while !done(bar) {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
            bar.ready(win);
        }
    }

    #[test]
    fn shows_the_folders_of_files_and_only_possible_actions() -> Result<()> {
        let root = std::env::temp_dir().join(format!("new_win-jump-{}", std::process::id()));
        let folders = ["Projects", "Renders", r"Old\renders"].map(|name| root.join(name));
        let mut marks = Bookmarks::default();
        for folder in &folders {
            fs::create_dir_all(folder)?;
            marks.add(Collection::Pinned, saved(folder)).unwrap();
        }
        let places: Vec<_> = folders.iter().map(|folder| saved(folder)).collect();
        let own = root.file_name().unwrap().to_str().unwrap();
        let paths: Vec<_> = places.iter().map(paths::Item::path).collect();
        assert_eq!(
            names(&paths),
            [
                "Projects".to_owned(),
                format!("Renders · {own}"),
                "renders · Old".into()
            ]
        );
        bookmarks::Store(root.clone()).save(&Bookmarks::default(), &marks)?;

        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        let p = |v| win.px(v);
        win.bounds.set(RECT {
            left: 0,
            top: -p(1000),
            right: p(1440),
            bottom: p(48),
        });
        bar.open_pins(root.clone());
        bar.layout(&win);
        // Closed and pinned: nothing to show or to close.
        bar.jump_panel(&win, FIRST, true)?;
        wait(&mut bar, &win, |bar| view(bar).places.len() == 3);
        let all = [PLACE, PLACE + 1, PLACE + 2, OPEN, PIN, MOVE];
        assert_eq!(view(&bar).order, all);
        assert_eq!(view(&bar).panel.focused(), OPEN);
        let mut r = RECT::default();
        unsafe { GetWindowRect(view(&bar).panel.hwnd, &mut r)? };
        let size = [r.right - r.left, r.bottom - r.top];
        assert_eq!(size, [286, 84 + 3 * 34 + 22 + 3 * 34 + 13].map(p));

        // Folders read for Files never reach the panel of another program. The
        // mouse needs no row for moving, and Task Manager has one window.
        bar.jump_panel(&win, FIRST + 1, false)?;
        bar.places_ready(&win, places.to_vec());
        assert_eq!(view(&bar).order, [PROCESSES, PERFORMANCE, TASK, PIN]);
        assert_eq!(view(&bar).panel.focused(), PROCESSES);

        // A folder that is gone is reported and its link is kept.
        fs::remove_dir(&folders[0])?;
        bar.jump_panel(&win, FIRST, true)?;
        wait(&mut bar, &win, |bar| view(bar).places.len() == 3);
        bar.jump_key(&win, VK_DOWN, false);
        for _ in 0..4 {
            bar.jump_key(&win, VK_UP, false);
        }
        assert_eq!(view(&bar).panel.focused(), PLACE);
        assert!(places[0].verify().is_err());
        bar.jump_key(&win, VK_RETURN, false);
        assert!(bar.overlay.is_none());
        let kept = bookmarks::Store(root.clone()).load()?;
        assert_eq!(kept.items(Collection::Pinned).len(), 3);
        drop(bar);
        fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn a_program_that_does_not_answer_is_ended_from_its_menu() -> Result<()> {
        use std::process::{Command, Stdio};
        const CHILD: &str = "NEW_WIN_HANGS_CHILD";
        const NAME: windows::core::PCWSTR = windows::core::w!("new_win hangs for a test");
        const CLASS: windows::core::PCWSTR = windows::core::w!("STATIC");
        if std::env::var_os(CHILD).is_some() {
            let style = WS_OVERLAPPEDWINDOW;
            let ex = WINDOW_EX_STYLE(0);
            unsafe { CreateWindowExW(ex, CLASS, NAME, style, 0, 0, 9, 9, None, None, None, None) }?;
            // Nobody reads the messages of the window. It is never shown.
            std::thread::sleep(Duration::from_secs(40));
            return Ok(());
        }
        let test =
            "workspace::bar::jump::tests::a_program_that_does_not_answer_is_ended_from_its_menu";
        let start = || -> Result<_> {
            let child = Command::new(std::env::current_exe()?)
                .args(["--exact", test])
                .env(CHILD, "1")
                .stdout(Stdio::null())
                .spawn()?;
            let start = Instant::now();
            loop {
                assert!(start.elapsed() < Duration::from_secs(30));
                let window = unsafe { FindWindowW(CLASS, NAME) };
                let target = window.ok().and_then(Target::capture);
                if let Some(target) = target.filter(|t| t.pid() == child.id()) {
                    return Ok((child, target, start));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        crate::message::tests::unseen(|| {
            let mut win = Window::isolated(Surface::Bar)?;
            let mut bar = Bar::build(&mut win, None, Writers::new())?;
            win.resize_hidden(1440, 48)?;
            let _ = unsafe { ShowWindow(win.handle, SW_SHOWNOACTIVATE) };
            // After some seconds Windows says that it hangs, so everything else
            // is ready before. Only another thread sees its window.
            let started = std::thread::scope(|s| s.spawn(start).join().unwrap());
            let (mut child, target, start) = started?;
            let task = Task {
                target,
                app: AppKey::Image(r"C:\new_win-test\one.exe".into()),
                title: "Document".into(),
                active: false,
            };
            let open = |bar: &mut Bar, win: &Window| -> Result<bool> {
                let at = bar.buttons.iter().position(|g| g.app == task.app);
                bar.jump_panel(win, FIRST + at.unwrap() as u16, true)?;
                Ok(view(bar).order.contains(&END))
            };
            bar.inventory.update(vec![task.clone()]);
            bar.layout(&win);
            assert!(!open(&mut bar, &win)?, "it was busy only for a moment");
            // Windows waits some seconds before it says so.
            while target.hung().is_none() {
                assert!(start.elapsed() < Duration::from_secs(30));
                std::thread::sleep(Duration::from_millis(100));
            }
            assert!(open(&mut bar, &win)?);
            bar.jump_click(&win, END);
            assert!(child.try_wait()?.is_none(), "nobody agreed");
            assert!(open(&mut bar, &win)?);
            let asked = crate::message::tests::agree(|| bar.jump_click(&win, END));
            // The name comes from the file that really runs.
            let image = std::env::current_exe()?;
            let name = image.file_stem().unwrap().to_string_lossy().into_owned();
            assert_eq!(asked, [format!("End {name}?")]);
            assert_eq!(child.wait()?.code(), Some(1));
            assert_eq!(target.hung(), None);
            Ok(())
        })
    }

    #[test]
    fn follows_the_number_of_windows_and_the_pin() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1440, 48)?;
        let task = |hwnd| Task {
            target: Target::capture(hwnd).unwrap(),
            app: AppKey::Image(r"C:\new_win-test\one.exe".into()),
            title: "Document".into(),
            active: false,
        };
        let (first, second) = (task(win.handle), task(win.child(FIRST)));
        bar.inventory.update(vec![first.clone()]);
        bar.layout(&win);
        let at = |bar: &Bar| {
            let n = bar.buttons.iter().position(|g| g.app == first.app);
            FIRST + n.unwrap() as u16
        };
        let id = at(&bar);
        bar.jump_panel(&win, id, false)?;
        assert_eq!(view(&bar).order, [OPEN, ABOVE, PIN, CLOSE]);
        assert!(!view(&bar).pinned);
        assert_eq!(view(&bar).title, "one");

        // Commands read for another program never reach this panel.
        let offer = |title: &str| shell::Offer {
            title: title.into(),
            file: r"C:\no such folder\test.exe".into(),
            arguments: String::new(),
            folder: String::new(),
        };
        let about = shell::About {
            name: "One for tests".into(),
            file: Some(r"C:\new_win-test\one.exe".into()),
            recent: vec![r"D:\a\Plan.txt".into(), r"D:\b\plan.txt".into()],
            offers: ["Private", "Empty"].map(offer).to_vec(),
        };
        bar.about_ready(&win, AppKey::Image(r"C:\other.exe".into()), about.clone());
        assert_eq!(view(&bar).order, [OPEN, ABOVE, PIN, CLOSE]);
        bar.about_ready(&win, first.app.clone(), about.clone());
        // It came late, so the rows under the pointer stay where they are.
        let read = [RECENT, RECENT + 1, OFFER, OFFER + 1];
        assert_eq!(
            view(&bar).order,
            [&read[..], &[OPEN, ABOVE, PIN, CLOSE]].concat()
        );
        assert_eq!(view(&bar).panel.focused(), OPEN);
        assert_eq!(view(&bar).title, "One for tests");
        let mut r = RECT::default();
        unsafe { GetWindowRect(view(&bar).panel.hwnd, &mut r)? };
        let sections = 2 * (23 + 2 * 34 + 22);
        assert_eq!(r.bottom - r.top, win.px(61 + sections + 4 * 34 + 13));
        let Some(Overlay::Jump(open)) = &mut bar.overlay else {
            panic!("the panel is closed")
        };
        open.file = about.file;
        let rows = open.actions(&win);
        let ids: Vec<_> = rows.iter().map(|row| row.0).collect();
        assert_eq!(ids, [OPEN, ELEVATED, LOCATION, ABOVE, PIN, CLOSE]);

        bar.inventory.update(vec![first.clone(), second]);
        bar.layout(&win);
        let id = at(&bar);
        bar.jump_panel(&win, id, true)?;
        assert_eq!(view(&bar).order, [OPEN, SHOW, PIN, MOVE, CLOSE]);
        bar.jump_click(&win, MOVE);
        assert!(bar.overlay.is_none());
        assert!(bar.move_state(&win, &first.app).is_some());
        Ok(())
    }
}
