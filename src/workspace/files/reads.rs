//! A blocked filesystem call keeps its slot until it returns, even if the
//! pane has already navigated elsewhere. Never block the UI waiting for it.
use super::*;
use std::collections::VecDeque;

const LIMIT: usize = 4;

#[derive(Clone)]
pub(super) enum Expected {
    Item(Item),
    Row(local::Listed),
}

impl Expected {
    fn verify(&self) -> io::Result<()> {
        match self {
            Self::Item(item) => item.verify().map_err(|_| io::ErrorKind::InvalidData.into()),
            Self::Row(row) => row.verify(),
        }
    }
}

// The checked request belongs only to the first read. Never substitute an
// unverified listing when the path changes before or during enumeration.
pub(super) fn checked_listing(
    path: &Path,
    expected: Option<&Expected>,
    read: impl FnOnce() -> io::Result<Listing>,
) -> io::Result<Listing> {
    let Some(item) = expected else { return read() };
    item.verify()?;
    let listing = read()?;
    let matches = match item {
        Expected::Item(item) => listing.confirms(path, item),
        Expected::Row(row) => row.item().is_none_or(|item| listing.confirms(path, &item)),
    };
    if !matches {
        return Err(io::ErrorKind::InvalidData.into());
    }
    item.verify()?;
    Ok(listing)
}

struct Request {
    token: Token,
    movement: Move,
    path: PathBuf,
    expected: Option<Expected>,
    looks: Option<looks::Store>,
}

impl Request {
    fn run(self) -> Reply {
        if let Some(looks) = &self.looks {
            looks.refresh();
        }
        let result = if cancelled(&self.token) {
            Err(io::ErrorKind::Interrupted.into())
        } else {
            checked_listing(&self.path, self.expected.as_ref(), || {
                Listing::read(&self.path, || cancelled(&self.token))
            })
        };
        // An address can name a file. Only the worker may ask the disk.
        if self.expected.is_none()
            && self.movement == Move::Open
            && result.is_err()
            && !cancelled(&self.token)
            && self.path.is_file()
        {
            return Reply::TypedFile(self.token, self.path);
        }
        Reply::Directory(self.token, self.movement, self.path, result)
    }
}

#[derive(Default)]
pub(super) struct Queue {
    running: Vec<Token>,
    waiting: VecDeque<Request>,
}

impl Files {
    pub(super) fn initial_read(
        &mut self,
        win: &Window,
        select: Option<OsString>,
        expected: Option<Expected>,
    ) {
        if !self.pane().loaded {
            self.pane_mut().initial_checked = expected.clone().map(|item| (item, select.clone()));
        }
        self.start_read(
            win,
            self.pane().location.path.clone(),
            Move::Refresh,
            expected,
        );
        if let Some(read) = &mut self.pane_mut().pending {
            read.reveal = select;
        }
    }

    /// The folder of a tab that is not on screen.
    pub(super) fn read_behind(&mut self, win: &Window, tab: usize, expected: Option<Expected>) {
        let pane = self.tabs[tab].pane_mut();
        pane.initial_checked = expected.clone().map(|item| (item, None));
        let token = pane.begin_read();
        if let Some(read) = &mut pane.pending {
            read.checked = expected.is_some();
        }
        pane.message = win.tr("Reading folder…", "Читаю папку…").into();
        let path = pane.location.path.clone();
        self.queue_read(win, token, Move::Refresh, path, expected);
    }

    pub(super) fn read(&mut self, win: &Window, path: PathBuf, movement: Move) {
        if self.pane().location.path == path
            && let Some((item, select)) = self.pane().initial_checked.clone()
        {
            // F5, including a retry after Esc, must repeat the same check.
            self.initial_read(win, select, Some(item));
            return;
        }
        self.start_read(win, path, movement, None);
    }

    pub(super) fn start_read(
        &mut self,
        win: &Window,
        path: PathBuf,
        movement: Move,
        expected: Option<Expected>,
    ) {
        self.stop_size(win);
        self.finish_filter(win);
        // Keep the collection and its selection until a checked open succeeds.
        if expected.is_none() || self.saved_group().is_none() {
            self.end_preview(win);
        }
        if !path.is_absolute() {
            self.pane_mut().cancel_read();
            let why = (
                "There is no such folder or program",
                "Такої папки чи програми немає",
            );
            self.pane_mut().message = win.tr(why.0, why.1).into();
            self.layout(win);
            return;
        }
        let top = if self.cards_visible() {
            self.pane().top
        } else {
            win.first_row(self.list())
        };
        let pane = self.pane_mut();
        pane.top = top;
        let token = pane.begin_read();
        if let Some(read) = &mut pane.pending {
            read.checked = expected.is_some();
        }
        pane.message = win.tr("Reading folder…", "Читаю папку…").into();
        self.queue_read(win, token, movement, path, expected);
        // Most folders are read within a moment. Until then the old page stays
        // as it is, see `await_read`. Nothing waits in a hidden window.
        win.turn_page();
        self.await_page(win);
        if self.pane().view.len() == 0 {
            self.layout(win);
        } else {
            self.detail(win);
        }
    }

    /// What a held page still lacks is read before it is shown.
    pub(super) fn await_page(&self, win: &Window) {
        if new_win::native::tasks::held(win.handle) {
            crate::workspace::window::emit(Event::Timer(READ_TIMER));
        }
    }

    pub(super) fn await_read(&mut self, win: &Window) {
        if self.pane().is_page() {
            self.settle(win, READING, Self::expects);
        } else if self.pane().pending.is_none() {
            self.settle(win, READING, Self::draws);
        } else {
            self.settle(win, READING, |f, _| f.pane().pending.is_some());
            if self.pane().pending.is_none() {
                self.await_folder(win);
            }
        }
    }

    pub(super) fn typed_file(&mut self, win: &Window, token: Token, path: PathBuf) {
        let here = self.pane().pending.as_ref();
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return;
        };
        if !here.is_some_and(|p| p.matches(&token)) {
            // The user has moved to another tab. Report there, open nothing.
            let error = Err(io::ErrorKind::NotADirectory.into());
            self.directory(win, token, Move::Open, path, error);
            return;
        }
        self.release_read(win, &token);
        self.start_read(win, folder.to_owned(), Move::Open, None);
        if let Some(read) = &mut self.pane_mut().pending {
            read.reveal = Some(name.to_owned());
            read.open = true;
        }
    }

    pub(super) fn directory(
        &mut self,
        win: &Window,
        token: Token,
        movement: Move,
        path: PathBuf,
        result: io::Result<Listing>,
    ) {
        self.release_read(win, &token);
        if cancelled(&token) || !self.accept_saved_read(win, &token, &result) {
            return;
        }
        let filter_changed = self
            .pane()
            .pending
            .as_ref()
            .is_some_and(|p| p.matches(&token))
            && self.capture_filter(win, self.pane().kind, self.pane().label);
        let look = self.looks.as_ref().map(|looks| looks.of(&path));
        for (t, tab) in self.tabs.iter_mut().enumerate() {
            for (i, pane) in tab.panes.iter_mut().enumerate() {
                let Some(mut read) = pane.pending.take_if(|p| p.matches(&token)) else {
                    continue;
                };
                let open = read.open && t == self.active && tab.active == i;
                let id = LIST + i as u16;
                if t == self.active && win.tab_stop(id) {
                    pane.top = win.first_row(id);
                }
                let mut chosen = None;
                match result {
                    Ok(listing) => {
                        read.look = look;
                        let reveal = read.reveal.is_some();
                        if !pane.commit(read, movement, path, listing) {
                            // The visit is gone from history. Keep the list as it was.
                            pane.message.clear();
                        } else if reveal {
                            chosen = pane.selected();
                            if chosen.is_none() {
                                pane.message = win
                                    .tr(
                                        "Requested item is missing or outside the current filter.",
                                        "Запитаного об’єкта немає у списку або його відсіяно фільтром.",
                                    )
                                    .into();
                            }
                        }
                    }
                    Err(e) => {
                        if filter_changed && !pane.is_page() {
                            pane.rebuild();
                        }
                        // A failed check of a specific saved file does not by
                        // itself invalidate an already displayed parent folder.
                        if (!read.checked || !pane.loaded)
                            && pane.location.folder() == Some(path.as_path())
                        {
                            pane.unavailable = true;
                            if pane.depth.waiting() {
                                pane.depth = search::Depth::Here;
                            }
                        }
                        pane.message = if read.checked && e.kind() == io::ErrorKind::InvalidData {
                            win.tr(
                                "Item changed or unavailable. Check the location.",
                                "Об’єкт змінився або недоступний. Перевірте розташування.",
                            )
                            .into()
                        } else {
                            format!(
                                "{} {}",
                                win.tr(empty::CLOSED.0, empty::CLOSED.1),
                                win.why(&e)
                            )
                        }
                    }
                }
                if t == self.active {
                    if filter_changed && pane.is_page() {
                        self.filter_page(win);
                        return;
                    }
                    self.drives.stale = true;
                    win.turn_page();
                    if chosen.is_some() {
                        pane.top = 0;
                    }
                    pane.render_table(win, id);
                    if tab.active == i {
                        // A slow reply must not hide a field opened after navigation.
                        match win.focused() {
                            FIND => pane.searching = true,
                            ADDRESS => pane.searching = false,
                            _ => {}
                        }
                        self.sync(win);
                    }
                    self.layout(win);
                    // The height of the list is known only now. A file that is
                    // on show already leaves the list at its start.
                    if let Some(row) = chosen {
                        win.reveal_row(id, row);
                    }
                }
                self.dispatch_search(win);
                self.dispatch_inside(win);
                if open && chosen.is_some() {
                    self.activate(win);
                }
                return;
            }
        }
    }

    fn queue_read(
        &mut self,
        win: &Window,
        token: Token,
        movement: Move,
        path: PathBuf,
        expected: Option<Expected>,
    ) {
        // A pane owns at most one live token. Rapid F5 or typing an address
        // should not accumulate obsolete paths behind a slow device.
        self.reads.waiting.retain(|r| !cancelled(&r.token));
        self.reads.waiting.push_back(Request {
            token,
            movement,
            path,
            expected,
            looks: self.looks.clone(),
        });
        self.dispatch_reads(win);
    }

    fn release_read(&mut self, win: &Window, token: &Token) {
        if let Some(i) = self
            .reads
            .running
            .iter()
            .position(|t| Arc::ptr_eq(t, token))
        {
            self.reads.running.swap_remove(i);
            self.dispatch_reads(win);
        }
    }

    fn dispatch_reads(&mut self, win: &Window) {
        while self.reads.running.len() < LIMIT {
            let Some(request) = self.reads.waiting.pop_front() else {
                break;
            };
            if cancelled(&request.token) {
                continue;
            }
            let token = request.token.clone();
            let movement = request.movement;
            let path = request.path.clone();
            match self.jobs.tracked(move || request.run()) {
                Ok(_) => self.reads.running.push(token),
                // An unstarted token holds no slot. Route the error to the
                // originating pane even if it is now in the background.
                Err(error) => self.directory(win, token, movement, path, Err(error)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Duration};

    #[test]
    fn a_transient_replacement_during_a_checked_read_cannot_commit_its_listing() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-folder-aba-{}", std::process::id()));
        fs::create_dir(&root)?;
        let folder = root.join("folder");
        fs::create_dir(&folder)?;
        let listing = Listing::read(&root, || false)?;
        let target = local::Listed::new(&root, &listing, 0).unwrap();
        let expected = Expected::Row(target.clone());
        let moved = root.join("original");
        let result = checked_listing(&folder, Some(&expected), || {
            fs::rename(&folder, &moved)?;
            fs::create_dir(&folder)?;
            fs::write(folder.join("other.txt"), b"other")?;
            let transient = Listing::read(&folder, || false)?;
            fs::rename(&folder, root.join("temporary"))?;
            fs::rename(&moved, &folder)?;
            Ok(transient)
        });
        target.verify()?;
        fs::remove_dir_all(root)?;
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        Ok(())
    }

    #[test]
    fn an_address_accepts_variables_and_opens_a_file_in_its_folder() -> Result<()> {
        let temp = std::env::var("TEMP").unwrap();
        assert_eq!(with_variables(r"%TEMP%\a%b"), format!(r"{temp}\a%b"));
        assert_eq!(with_variables("%no such name%"), "%no such name%");

        let root = std::env::temp_dir().join(format!("nw-typed-{}", std::process::id()));
        std::fs::create_dir(&root)?;
        for name in ["a.txt", "b.txt"] {
            std::fs::write(root.join(name), b"x")?;
        }
        let mut win = Window::isolated(Surface::Files)?;
        let mut f = Files::new(&mut win, std::env::temp_dir(), Vec::new())?;
        f.read(&win, root.join("b.txt"), Move::Open);
        while f.pane().pending.is_some() {
            match f.jobs.inbox.recv_timeout(Duration::from_secs(5)).unwrap() {
                Reply::TypedFile(token, path) => f.typed_file(&win, token, path),
                Reply::Directory(token, movement, path, result) => {
                    f.directory(&win, token, movement, path, result)
                }
                _ => {}
            }
        }
        assert_eq!(f.pane().location.path, root);
        assert_eq!(f.pane().path(), Some(root.join("b.txt")));
        // The row that was read is opened, not the text of the address.
        assert!(f.launching);
        let opened = std::iter::from_fn(|| f.jobs.inbox.recv_timeout(Duration::from_secs(5)).ok())
            .find_map(|reply| match reply {
                Reply::Open(_, result) => Some(result.is_ok()),
                _ => None,
            });
        assert_eq!(opened, Some(true));
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn an_address_takes_names_of_the_open_folder_and_of_programs() -> Result<()> {
        let root = std::env::temp_dir().join(format!("nw-names-{}", std::process::id()));
        std::fs::create_dir_all(root.join(r"cmd\deep"))?;
        let mut win = Window::isolated(Surface::Files)?;
        let mut f = Files::new(&mut win, root.clone(), Vec::new())?;
        let read = |f: &mut Files, win: &Window| {
            while f.pane().pending.is_some() {
                let reply = f.jobs.inbox.recv_timeout(Duration::from_secs(5));
                if let Reply::Directory(token, movement, path, result) = reply.unwrap() {
                    f.directory(win, token, movement, path, result);
                }
            }
        };
        let go = |f: &mut Files, win: &Window, text: &str| {
            win.text(ADDRESS, text);
            f.event(win, Event::Change(ADDRESS)).unwrap();
            f.enter(win, ADDRESS, false);
            read(f, win);
        };
        f.initial_read(&win, None, None);
        read(&mut f, &win);
        // A folder wins over a program with the same name.
        go(&mut f, &win, r"CMD\deep");
        assert_eq!(f.pane().location.path, root.join(r"CMD\deep"));
        go(&mut f, &win, r"..\..");
        assert_eq!(f.pane().location.path, root);
        go(&mut f, &win, r".\cmd");
        assert!(!f.launching && f.pane().location.path == root.join("cmd"));
        // Here the name means only the program, and the folder stays open.
        go(&mut f, &win, "cmd /k dir");
        assert!(f.launching && f.pane().location.path == root.join("cmd"));
        assert_eq!(win.value(ADDRESS), root.join("cmd").display().to_string());
        f.launching = false;
        go(&mut f, &win, "no such program 7431");
        assert!(!f.launching && f.pane().message.contains("folder or program"));
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn an_f5_burst_bounds_work_and_releases_slots_on_cancelled_replies() -> Result<()> {
        let root = std::env::temp_dir().join(format!("nw-reads-{}", std::process::id()));
        fs::create_dir(&root)?;
        fs::write(root.join("current.txt"), b"data")?;
        let mut win = Window::isolated(Surface::Files)?;
        let mut f = Files::new(&mut win, root.clone(), vec![])?;
        f.change(&win, SPLIT);
        // Hold replies in the inbox, as if four operating system calls
        // were still in progress. Both panes must keep their latest request.
        for pane in 0..2 {
            f.activate_pane(&win, pane);
            for _ in 0..100 {
                f.action(&win, REFRESH);
            }
        }
        assert_eq!(f.reads.running.len(), LIMIT);
        assert_eq!(f.reads.waiting.len(), 2);
        for _ in 0..LIMIT + 2 {
            let reply = f.jobs.inbox.recv_timeout(Duration::from_secs(5)).unwrap();
            let Reply::Directory(token, movement, path, result) = reply else {
                panic!()
            };
            f.directory(&win, token, movement, path, result);
            assert!(f.reads.running.len() <= LIMIT);
        }
        assert!(f.reads.running.is_empty() && f.reads.waiting.is_empty());
        assert!(f.tab().panes.iter().all(|p| p.ready() && p.view.len() == 1));
        assert_eq!(f.tab().active, 1);
        fs::remove_file(root.join("current.txt"))?;
        fs::remove_dir(root)?;
        Ok(())
    }
}
