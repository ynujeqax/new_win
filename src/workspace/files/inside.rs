//! The words of the filter are looked for inside files too, when somebody asks
//! for it. The names are there at once, and the files that hold the words join
//! them while others are still being read.
use super::*;
use new_win::files::{Entry, Wanted, contents::Phrase};
use std::{
    collections::HashSet,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

/// How often the list takes what was found meanwhile.
const TOLD: Duration = Duration::from_millis(250);
/// Files read at the same time. More of them would only wait for the drive.
const READERS: usize = 4;

/// Everything that decides which files are read.
#[derive(Clone, PartialEq)]
struct Request {
    words: String,
    kind: KindFilter,
    hidden: bool,
    system: bool,
}

/// What the readers tell. Numbers of files are of the listing they were given.
pub(super) struct News {
    found: Vec<usize>,
    seen: usize,
    skipped: usize,
    done: bool,
}

#[derive(Default)]
pub(super) struct Inside {
    request: Option<Request>,
    listing: std::sync::Weak<Listing>,
    pub(super) found: HashSet<usize>,
    /// The list still shows what was found for the words before these.
    old: bool,
    seen: usize,
    all: usize,
    skipped: usize,
    /// Some while files are being read.
    reading: Option<Token>,
}

impl Drop for Inside {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Inside {
    fn stop(&mut self) {
        if let Some(token) = self.reading.take() {
            token.store(true, Ordering::Relaxed);
        }
    }

    pub(super) fn reading(&self) -> bool {
        self.reading.is_some()
    }

    /// For another pane with the same files. One that still reads belongs only
    /// to its own pane.
    pub(super) fn duplicate(&self) -> Option<Box<Self>> {
        (!self.reading()).then(|| {
            Box::new(Self {
                request: self.request.clone(),
                listing: self.listing.clone(),
                found: self.found.clone(),
                old: self.old,
                seen: self.seen,
                all: self.all,
                skipped: self.skipped,
                reading: None,
            })
        })
    }

    /// The folder was read again by itself. What was found stays with those
    /// files that `kept` still knows.
    pub(super) fn follow(
        &mut self,
        old: &Arc<Listing>,
        new: &Arc<Listing>,
        kept: impl Fn(usize) -> Option<usize>,
    ) {
        if !self.reading() && self.about(old) {
            self.found = self.found.iter().filter_map(|&i| kept(i)).collect();
            self.listing = Arc::downgrade(new);
        }
    }

    /// Whether what was found is about these files.
    pub(super) fn about(&self, listing: &Arc<Listing>) -> bool {
        self.listing.ptr_eq(&Arc::downgrade(listing))
    }
}

/// Which files are read, and what is looked for in them.
pub(super) fn wanted(filter: &str) -> Option<(Wanted, Phrase)> {
    let (files, words) = Wanted::inside(filter);
    Some((files, Phrase::new(&words)?))
}

/// Pictures, sounds and archives have no words. They are not even opened.
fn wordless(entry: &Entry) -> bool {
    [
        KindFilter::Images,
        KindFilter::Audio,
        KindFilter::Video,
        KindFilter::Archives,
    ]
    .iter()
    .any(|kind| kind.matches(entry))
}

fn read(
    listing: &Listing,
    folder: &Path,
    rows: &[usize],
    phrase: &Phrase,
    token: &Token,
    tell: impl Fn(News) + Sync,
) -> News {
    let skipped = AtomicUsize::new(0);
    let found = Mutex::new(Vec::new());
    let news = |seen, done| News {
        found: std::mem::take(&mut found.lock().unwrap_or_else(|e| e.into_inner())),
        seen,
        skipped: skipped.load(Ordering::Relaxed),
        done,
    };
    let look = |row: usize| {
        let path = listing.entries[row].path(folder);
        match local::guarded(|| local::contents::holds(&path, phrase, || !cancelled(token))) {
            Ok(true) => found.lock().unwrap_or_else(|e| e.into_inner()).push(row),
            Ok(false) => {}
            Err(_) => {
                skipped.fetch_add(1, Ordering::Relaxed);
            }
        }
    };
    each(rows, token, look, |seen| tell(news(seen, false)));
    news(rows.len(), true)
}

/// Reads several files at the same time. `tell` hears now and then how many of
/// them are done.
pub(super) fn each(
    rows: &[usize],
    token: &Token,
    read: impl Fn(usize) + Sync,
    tell: impl Fn(usize) + Sync,
) {
    let next = AtomicUsize::new(0);
    let work = |first: bool| {
        let mut told = Instant::now();
        while !cancelled(token)
            && let Some(&row) = rows.get(next.fetch_add(1, Ordering::Relaxed))
        {
            read(row);
            if first && told.elapsed() > TOLD && !cancelled(token) {
                told = Instant::now();
                tell(next.load(Ordering::Relaxed).min(rows.len()));
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..READERS.min(rows.len()) {
            // Without one of them the others only have more to read.
            let _ = std::thread::Builder::new().spawn_scoped(scope, || work(false));
        }
        work(true);
    });
}

impl Pane {
    /// Words that can be looked for inside files now.
    fn request(&self) -> Option<Request> {
        self.inside.as_ref()?;
        wanted(&self.filter)?;
        Some(Request {
            words: self.filter.trim().to_owned(),
            kind: self.kind,
            hidden: self.hidden,
            system: self.system,
        })
    }

    /// A single letter is looked for only in the names.
    pub(super) fn looks_inside(&self) -> bool {
        let request = |inside: &Inside| inside.request.is_some();
        self.inside.as_deref().is_some_and(request)
    }

    pub(super) fn inside_status(&self, win: &Window) -> Option<String> {
        let inside = self.inside.as_ref()?;
        inside.request.as_ref()?;
        let mut text = if inside.reading() {
            format!(
                "{} {} {} {}",
                win.tr("Looking inside files:", "Шукаю всередині файлів:"),
                inside.seen,
                win.tr("of", "із"),
                inside.all
            )
        } else {
            win.tr("Names and contents of files", "Назви та вміст файлів")
                .to_owned()
        };
        // Files of the words before are not matches of these.
        if !inside.old {
            text += &format!("   ·   {} {}", win.tr("Matches", "Збігів"), self.view.len());
        }
        if inside.skipped > 0 {
            let skipped = win.tr("Could not read", "Не прочитано");
            text += &format!("   ·   {skipped} {}", inside.skipped);
        }
        Some(text + &self.unsearched(win))
    }
}

impl Files {
    pub(super) fn toggle_inside(&mut self, win: &Window) {
        self.finish_filter(win);
        let pane = self.pane();
        if pane.is_page() || self.preview.is_some() || !pane.ready() {
            return;
        }
        let id = self.list();
        let pane = self.pane_mut();
        pane.message.clear();
        pane.inside = match pane.inside {
            Some(_) => None,
            None => Some(Box::default()),
        };
        pane.top = win.first_row(id);
        pane.found_more();
        pane.render_table(win, id);
        self.layout(win);
        self.dispatch_inside(win);
    }

    /// Starts again in every pane on show where the words or the files are
    /// others than before.
    pub(super) fn dispatch_inside(&mut self, win: &Window) {
        for n in 0..self.tab().panes.len() {
            self.dispatch_same(win, n);
            self.dispatch_words(win, n);
        }
    }

    fn dispatch_words(&mut self, win: &Window, n: usize) {
        let pane = &mut self.tab_mut().panes[n];
        if pane.inside.is_none() || !pane.ready() {
            return;
        }
        let request = pane.request();
        let listing = pane.current_listing().clone();
        let folder = pane.location.path.clone();
        let Some(inside) = &mut pane.inside else {
            return;
        };
        if inside.request == request && (request.is_none() || inside.about(&listing)) {
            return;
        }
        let mut next = Inside::default();
        next.listing = Arc::downgrade(&listing);
        next.old = inside.about(&listing) && (inside.old || !inside.found.is_empty());
        if let Some(wanted) = &request
            && let Some((files, phrase)) = self::wanted(&wanted.words)
        {
            // What the name already tells is on the list without reading.
            let named = Wanted::new(&wanted.words);
            let rows: Vec<usize> = (0..listing.entries.len())
                .filter(|&i| {
                    let e = &listing.entries[i];
                    !(e.folder || e.link || e.is_named(&named) || wordless(e))
                        && e.is_named(&files)
                        && (wanted.hidden || !e.hidden)
                        && (wanted.system || !e.system)
                        && wanted.kind.matches(e)
                })
                .collect();
            next.all = rows.len();
            let token = Token::default();
            let task = token.clone();
            let send = self.jobs.sender();
            let started = !rows.is_empty()
                && self.jobs.submit(move || {
                    let tell = |news| send(Reply::Inside(task.clone(), news));
                    let news = read(&listing, &folder, &rows, &phrase, &task, tell);
                    Reply::Inside(task.clone(), news)
                });
            next.reading = started.then_some(token);
        }
        next.request = request;
        let ended = next.old && !next.reading();
        next.old &= !ended;
        let id = LIST + n as u16;
        let pane = &mut self.tab_mut().panes[n];
        pane.inside = Some(Box::new(next));
        if ended {
            pane.top = win.first_row(id);
            pane.found_more();
            pane.render_table(win, id);
            self.layout(win);
        }
        self.detail(win);
    }

    pub(super) fn inside_ready(&mut self, win: &Window, token: &Token, news: News) {
        let (active, shown) = (self.active, self.tab().active);
        let panes = self.tabs.iter_mut().enumerate().flat_map(|(t, tab)| {
            let panes = tab.panes.iter_mut().enumerate();
            panes.map(move |(i, pane)| (t, i, pane))
        });
        let ours = |inside: &Inside| {
            let reading = inside.reading.as_ref();
            reading.is_some_and(|reading| Arc::ptr_eq(reading, token))
        };
        let mut panes = panes.filter(|(.., pane)| pane.inside.as_deref().is_some_and(ours));
        let Some((t, i, pane)) = panes.next() else {
            return;
        };
        let Some(inside) = &mut pane.inside else {
            return;
        };
        // Files with the words before stay a moment, so the list does not blink
        // with every letter that is typed.
        let more = !news.found.is_empty() || std::mem::take(&mut inside.old);
        inside.found.extend(news.found);
        inside.seen = news.seen;
        inside.skipped = news.skipped;
        if news.done {
            inside.reading = None;
        }
        let done = news.done;
        let id = LIST + i as u16;
        let was_empty = pane.view.len() == 0;
        if more {
            if t == active {
                pane.top = win.first_row(id);
            }
            pane.found_more();
            if t == active {
                pane.render_table(win, id);
            }
        }
        let empty = pane.view.len() == 0;
        // At the end it is known that there is nothing.
        if t == active && (empty != was_empty || done && empty) {
            self.layout(win);
        }
        if t == active && i == shown {
            self.detail(win);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::controls;
    use std::fs;

    fn settle(f: &mut Files, win: &Window, done: impl Fn(&Files) -> bool) {
        for _ in 0..200 {
            f.ready(win);
            if done(f) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the files were not read");
    }

    #[test]
    fn files_with_the_words_inside_join_those_with_the_words_in_the_name() -> Result<()> {
        let root = std::env::temp_dir().join(format!("nw-inside-{}", std::process::id()));
        fs::create_dir_all(root.join("договір")).unwrap();
        for (name, text) in [
            ("a.txt", "Це Договір оренди"),
            ("b.md", "нічого такого"),
            ("договір.jpg", ""),
            ("d.jpg", "договір"),
        ] {
            fs::write(root.join(name), text).unwrap();
        }
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1200, 700)?;
        let mut f = Files::new(&mut win, root.clone(), vec![])?;
        f.sync(&win);
        f.initial_read(&win, None, None);
        settle(&mut f, &win, |f| f.pane().ready());
        let names = |f: &Files| {
            let view = &f.pane().view;
            let rows = (0..view.len()).map(|row| view.entry(row).unwrap());
            let mut names: Vec<_> = rows.map(|e| e.name.display().to_string()).collect();
            names.sort();
            names
        };
        let find = |f: &mut Files, words: &str| {
            win.text(FIND, words);
            f.event(&win, Event::Change(FIND)).unwrap();
            f.finish_filter(&win);
        };
        let read = |f: &Files| f.pane().inside.as_ref().is_some_and(|i| !i.reading());
        find(&mut f, "оренди");
        assert!(names(&f).is_empty() && win.tab_stop(EMPTY_INSIDE));
        f.empty_action(&win, EMPTY_INSIDE);
        settle(&mut f, &win, read);
        assert_eq!(names(&f), ["a.txt"]);
        assert!(win.value(STATUS).starts_with("Names and contents of files"));
        // The quick look shows the place.
        win.rows(LIST, f.pane().view.clone(), Some(0), true);
        f.select(&win, LIST);
        f.preview(&win);
        settle(&mut f, &win, |f| f.preview_job.is_none());
        assert_eq!(controls::reader::selected(win.child(PREVIEW)), "оренди");
        f.end_preview(&win);
        // An ending says which files are read. The words are what is left of it.
        find(&mut f, "*.txt оренди");
        settle(&mut f, &win, read);
        assert_eq!(names(&f), ["a.txt"]);
        find(&mut f, "*.md оренди");
        assert_eq!(win.value(STATUS), "Looking inside files: 0 of 1");
        settle(&mut f, &win, read);
        assert!(names(&f).is_empty());
        // A picture is known by its name only.
        find(&mut f, "договір");
        settle(&mut f, &win, read);
        assert_eq!(names(&f), ["a.txt", "договір", "договір.jpg"]);
        // Read again only when it was asked for.
        fs::write(root.join("b.md"), "новий договір").unwrap();
        f.action(&win, REFRESH);
        settle(&mut f, &win, |f| f.pane().ready() && read(f));
        assert_eq!(names(&f), ["a.txt", "b.md", "договір", "договір.jpg"]);
        find(&mut f, "нема такого");
        settle(&mut f, &win, read);
        assert!(names(&f).is_empty());
        assert!(
            win.value(EMPTY_NOTE)
                .contains("neither in the names nor inside")
        );
        // One letter is not looked for, and nothing of the last word stays.
        find(&mut f, "договір");
        settle(&mut f, &win, read);
        find(&mut f, "ю");
        assert!(names(&f).is_empty());
        assert!(win.value(EMPTY_NOTE).starts_with("No names with"));
        f.clear_filter(&win);
        assert!(f.pane().inside.is_none() && names(&f).len() == 5);

        // The files of the subfolders come while another tab is open, and are
        // read when this one is on show again.
        fs::create_dir(root.join("sub")).unwrap();
        fs::write(root.join(r"sub\deep.txt"), "договір").unwrap();
        f.search_store = Some(new_win::start::scope::Store(root.join("none")));
        find(&mut f, "договір");
        f.toggle_inside(&win);
        settle(&mut f, &win, read);
        f.toggle_search(&win);
        f.change(&win, ADD_TAB);
        settle(&mut f, &win, |f| f.search_job.is_none());
        f.change(&win, TAB);
        settle(&mut f, &win, read);
        assert!(names(&f).contains(&r"sub\deep.txt".to_owned()));
        // The same in the second pane, which is not the active one.
        f.change(&win, SPLIT);
        settle(&mut f, &win, |f| f.tab().panes.iter().all(Pane::ready));
        f.activate_pane(&win, 1);
        find(&mut f, "договір");
        if f.pane().inside.is_none() {
            f.toggle_inside(&win);
        }
        settle(&mut f, &win, read);
        f.action(&win, REFRESH);
        f.activate_pane(&win, 0);
        settle(&mut f, &win, |f| {
            let pane = &f.tab().panes[1];
            let inside = pane.inside.as_ref().unwrap();
            pane.ready() && !inside.reading() && inside.about(pane.current_listing())
        });
        drop(f);
        fs::remove_dir_all(root).unwrap();
        Ok(())
    }
}
