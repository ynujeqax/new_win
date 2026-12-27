//! What a document, a sound, a video, a text or an archive adds to the
//! details of the selected file, and the application that opens it. For a
//! folder it is what is directly inside. One object at a time is read, after
//! the selection rests on it.
use super::*;
use crate::surface::Surface;
use crate::workspace::controls::picture::Fact;
use local::{
    image::{Bitmap, THUMBNAIL_EDGE},
    media, pdf,
};
use new_win::{native::archive, start::paths::Issue};
use std::{
    rc::Rc,
    sync::atomic::Ordering,
    time::{Duration, Instant, SystemTime},
};

const REST: u32 = 200;
/// Some archives have their names between the contents.
pub(super) const NAMES: Duration = Duration::from_secs(2);
/// The first picture of a video comes later than its size and length.
const PICTURE: Duration = Duration::from_secs(3);

/// The most rows of a folder that the details show.
pub(in crate::workspace::files) const FIRST: usize = 6;
/// The most lines of a text there, and the most letters of one line.
const LINES: usize = 12;
const LETTERS: usize = 200;

/// The picture of an album has the small place of the sign, in pixels.
const ART: u32 = 100;

#[derive(Default)]
pub(in crate::workspace::files) struct Read {
    rows: Vec<Fact>,
    /// The first page of a document, a picture of a video or of an album.
    cover: Option<Bitmap>,
    /// The first lines of a text.
    lines: Vec<String>,
    inside: Option<Inside>,
    /// The content is only in the cloud, and stays there.
    away: bool,
}

/// What is directly in a folder.
#[derive(Debug, PartialEq)]
pub(in crate::workspace::files) struct Inside {
    pub folders: usize,
    pub files: usize,
    /// In the order of the list: the sign, the name and the size of a file.
    pub first: Vec<((&'static str, u32), String, Option<u64>)>,
}

/// Whether hidden and protected objects of a folder are shown, when the object
/// was changed and its size. With another answer it is read again.
type Rule = (bool, bool, Option<SystemTime>, Option<u64>);

pub(in crate::workspace::files) enum Found {
    Reading,
    Failed { locked: bool, away: bool },
    Rows(Vec<Fact>),
}

#[derive(Clone, Copy)]
pub(in crate::workspace::files) enum Kind {
    Document,
    Media,
    Archive,
    Text,
}

impl Kind {
    pub fn of(path: &Path) -> Option<Self> {
        Some(if pdf::supported(path) {
            Self::Document
        } else if media::kind(path).is_some() {
            Self::Media
        } else if archive::stem(&path.file_name()?.to_string_lossy()).is_some() {
            Self::Archive
        } else if text::known(path) {
            Self::Text
        } else {
            return None;
        })
    }
}

/// What a file of this kind usually tells, in the order of its answer.
pub(in crate::workspace::files) fn usual(path: &Path, size: Option<u64>) -> &'static [Caption] {
    const TEXT: [Caption; 5] = [
        ("Lines", "Рядків"),
        ("Words", "Слів"),
        ("Characters", "Символів"),
        ("Encoding", "Кодування"),
        ("Line endings", "Кінці рядків"),
    ];
    const LONG: [Caption; 3] = [("Shown", "Показано"), TEXT[3], TEXT[4]];
    const SOUND: [Caption; 7] = [
        ("Duration", "Тривалість"),
        ("Sample rate", "Частота"),
        ("Bit depth", "Розрядність"),
        ("Channels", "Канали"),
        ("Title", "Назва"),
        ("Artist", "Виконавець"),
        ("Album", "Альбом"),
    ];
    // An MP3 has no depth, and Windows tells none.
    const MP3: [Caption; 6] = [SOUND[0], SOUND[1], SOUND[3], SOUND[4], SOUND[5], SOUND[6]];
    let is = |ending: &str| {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ending))
    };
    match Kind::of(path) {
        None => &[],
        Some(Kind::Document) => &[
            ("Pages", "Сторінок"),
            ("Page size", "Розмір сторінки"),
            ("Version", "Версія"),
        ],
        Some(Kind::Archive) => &[("Files", "Файлів"), ("Unpacked size", "Розпаковано")],
        Some(Kind::Text) if local::contents::is_document(path) => &TEXT[1..3],
        Some(Kind::Text) if size.is_some_and(|n| n > new_win::files::PREVIEW as u64) => &LONG,
        Some(Kind::Text) => &TEXT,
        Some(Kind::Media) if media::kind(path) == Some(media::Kind::Video) => &[
            ("Dimensions", "Розміри"),
            ("Duration", "Тривалість"),
            ("Frame rate", "Частота кадрів"),
            ("Codec", "Кодек"),
            ("Sound", "Звук"),
        ],
        // Only a recording has no names.
        Some(Kind::Media) if is("wav") => &SOUND[..4],
        Some(Kind::Media) if is("mp3") => &MP3,
        Some(Kind::Media) => &SOUND,
    }
}

/// What is known about a file even when its contents cannot be read.
#[derive(Default)]
pub(in crate::workspace::files) struct Beside {
    pub app: Option<String>,
    /// The site that it was downloaded from, see `local::origin`.
    pub origin: Option<String>,
}

pub(in crate::workspace::files) struct About {
    pub item: Item,
    /// Without it the object is read again even if it looks the same.
    rule: Option<Rule>,
    pub token: Token,
    /// It waits to be read. What is known stays until the answer.
    due: bool,
    /// A worker reads it.
    busy: bool,
    pub found: Found,
    pub cover: Option<Rc<Surface>>,
    pub app: Option<String>,
    pub origin: Option<String>,
    pub lines: Vec<String>,
    pub inside: Option<Inside>,
}

impl About {
    fn fail(&mut self, locked: bool, away: bool) {
        self.found = Found::Failed { locked, away };
        self.cover = None;
        self.lines.clear();
        self.inside = None;
    }
}

impl Drop for About {
    fn drop(&mut self) {
        self.token.store(true, Ordering::Relaxed);
    }
}

/// Only the counts and the first rows are kept. A listing also watches its
/// folder.
fn folder(item: &Item, rule: Rule, stop: &impl Fn() -> bool) -> io::Result<Inside> {
    let (hidden, system, ..) = rule;
    if item.verify().is_err() {
        return Err(io::ErrorKind::NotFound.into());
    }
    let listing = Listing::read(item.path(), stop)?;
    let mut rows = listing.filtered_view("", KindFilter::All, hidden, Sort::default(), |_| None);
    rows.retain(|&row| system || !listing.entries[row].system);
    let folders = rows.iter().filter(|&&row| listing.entries[row].folder);
    let folders = folders.count();
    let first = rows.iter().take(FIRST).map(|&row| {
        let entry = &listing.entries[row];
        let mut name = entry.name.to_string_lossy().into_owned();
        // The list does not show this ending either.
        if entry.extension() == "lnk" {
            name.truncate(name.len() - ".lnk".len());
        }
        (entry_icon(entry), name, entry.size)
    });
    Ok(Inside {
        folders,
        files: rows.len() - folders,
        first: first.collect(),
    })
}

/// The first lines of a text without the empty ones around them.
fn beginning(text: &str) -> Vec<String> {
    let line = |line: &str| {
        let line = line.trim_end().replace('\t', "    ");
        line.chars().take(LETTERS).collect::<String>()
    };
    let start = text.lines().skip_while(|line| line.trim().is_empty());
    let mut lines: Vec<_> = start.take(LINES).map(line).collect();
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    lines
}

pub(super) fn protection() -> Fact {
    let password = ["Password".into(), "Пароль".into()];
    Fact(("Protection", "Захист"), password)
}

fn packed(item: &Item, stop: &impl Fn() -> bool) -> io::Result<Vec<Fact>> {
    let found = match local::archive_item(item, NAMES, stop)? {
        Ok(found) => found,
        Err(archive::Fault::Password | archive::Fault::Locked) => return Ok(vec![protection()]),
        Err(_) => return Err(io::ErrorKind::InvalidData.into()),
    };
    Ok(counted(&found))
}

/// What an archive tells about its contents.
pub(super) fn counted(found: &archive::Summary) -> Vec<Fact> {
    let more = if found.more { "+" } else { "" };
    let mut rows = vec![Fact::plain(
        ("Files", "Файлів"),
        format!("{}{more}", found.files),
    )];
    // Some kinds do not say the size before they are unpacked.
    if found.size > 0 && !found.more {
        let size = [false, true].map(|uk| bytes(found.size, uk));
        rows.push(Fact(("Unpacked size", "Розпаковано"), size));
    }
    if found.locked {
        rows.push(protection());
    }
    rows
}

fn read(item: &Item, stop: &impl Fn() -> bool) -> io::Result<Read> {
    let only = |rows| Read {
        rows,
        ..Default::default()
    };
    match Kind::of(item.path()) {
        None => return Ok(Read::default()),
        Some(Kind::Document) => {
            let page = pdf::cover(item, THUMBNAIL_EDGE, stop)?;
            let rows = pages::facts(Some(&page)).rows;
            return Ok(Read {
                cover: Some(page.picture.bitmap),
                ..only(rows)
            });
        }
        Some(Kind::Archive) => return Ok(only(packed(item, stop)?)),
        Some(Kind::Text) => {
            let content = local::preview_item(item)?;
            return Ok(Read {
                lines: beginning(&content.text),
                ..only(text::facts(&content, false).rows)
            });
        }
        Some(Kind::Media) => {}
    }
    let mut media = media::open(item, stop, || {})?;
    let mut rows = player::facts(&media.details).rows;
    let Some(video) = media.details.video.clone() else {
        // The panel has a field for every other row.
        rows.retain(|row| row.0.0 != "Codec");
        return Ok(Read {
            cover: media.art(ART),
            ..only(rows)
        });
    };
    // The same picture as in the gallery. The player only knows the first one.
    match media::cover(item, THUMBNAIL_EDGE, stop) {
        Err(error) if error.kind() == io::ErrorKind::Interrupted => return Err(error),
        Err(_) => {}
        Ok(still) => {
            return Ok(Read {
                cover: Some(still.bitmap),
                ..only(rows)
            });
        }
    }
    let longest = video.width.max(video.height);
    let edge = longest.min(THUMBNAIL_EDGE);
    let side = |n: u32| (n * edge / longest).max(1);
    media.fit(side(video.width), side(video.height), 0, 0);
    let start = Instant::now();
    loop {
        if stop() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let cover = media.with_frame(|b| Bitmap {
            source: b.source,
            width: b.width,
            height: b.height,
            pixels: b.pixels.clone(),
        });
        if cover.is_some() || media.failed() || start.elapsed() > PICTURE {
            return Ok(Read {
                cover,
                ..only(rows)
            });
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

impl Files {
    pub(super) fn about_item(&self, win: &Window) -> Option<(Item, Rule)> {
        let pane = self.pane();
        let entry = pane.entry()?;
        if entry.link || !self.reads_details(win) {
            return None;
        }
        let (hidden, system) = (entry.folder && pane.hidden, entry.folder && pane.system);
        let rule = (hidden, system, entry.modified, entry.size);
        Some((pane.listed()?.item()?, rule))
    }

    fn knows(&self, item: Option<&(Item, Rule)>) -> bool {
        let about = self.about.as_ref().map(|a| (&a.item, a.rule));
        about == item.map(|(item, rule)| (item, Some(*rule)))
    }

    /// The user wants the content to be read again, whatever the list says.
    pub(in crate::workspace::files) fn outdate_about(&mut self) {
        if let Some(about) = &mut self.about {
            about.rule = None;
        }
    }

    /// The details of the selected file. Something new is read later, when
    /// the list has its final selection. Of a changed file the old ones stay.
    pub(in crate::workspace::files) fn about(&self, win: &Window) -> Option<&About> {
        let item = self.about_item(win);
        if !self.knows(item.as_ref()) {
            crate::workspace::window::emit(Event::GalleryViewport);
        }
        let (item, _) = item?;
        self.about.as_ref().filter(|a| a.item == item)
    }

    /// The content of the chosen object is read, or will be in a moment.
    pub(in crate::workspace::files) fn reads_about(&self, win: &Window) -> bool {
        self.about_item(win).is_some()
            && (self.about(win)).is_none_or(|a| matches!(a.found, Found::Reading))
    }

    /// The first page of a document or a picture of a video is still read.
    pub(in crate::workspace::files) fn awaits_cover(&self, win: &Window) -> bool {
        let Some((item, _)) = self.about_item(win) else {
            return false;
        };
        let path = item.path();
        let about = self.about.as_ref().filter(|a| a.item == item);
        !item.is_directory()
            && (pdf::supported(path) || media::kind(path) == Some(media::Kind::Video))
            && about.is_none_or(|a| matches!(a.found, Found::Reading))
    }

    pub(in crate::workspace::files) fn refresh_about(&mut self, win: &Window) {
        let item = self.about_item(win);
        if self.knows(item.as_ref()) {
            return;
        }
        win.stop_timer(ABOUT_TIMER);
        let Some((item, rule)) = item else {
            // Below a card they wait for its end.
            if self.preview.is_none() {
                self.about = None;
            }
            return;
        };
        if let Some(about) = self.about.as_mut().filter(|a| a.item == item) {
            (about.rule, about.due) = (Some(rule), true);
            // A file that grows all the time would never be read to the end,
            // so the next reading waits for this one.
            if !about.busy {
                win.timer(ABOUT_TIMER, REST);
            }
            return;
        }
        self.about = Some(About {
            item,
            rule: Some(rule),
            token: Token::default(),
            due: true,
            busy: false,
            found: Found::Reading,
            cover: None,
            app: None,
            origin: None,
            lines: Vec::new(),
            inside: None,
        });
        win.timer(ABOUT_TIMER, REST);
        self.detail(win);
    }

    pub(in crate::workspace::files) fn read_about(&mut self, win: &Window) {
        win.stop_timer(ABOUT_TIMER);
        let Some(about) = &mut self.about else { return };
        // Without a rule `refresh_about` comes first and starts the timer.
        let (true, false, Some(rule)) = (about.due, about.busy, about.rule) else {
            return;
        };
        about.due = false;
        let (item, token) = (about.item.clone(), about.token.clone());
        about.busy = self.jobs.submit(move || {
            let stop = || cancelled(&token);
            let inside = item.is_directory();
            // An archive opens here, whatever program Windows has for it.
            let archive = matches!(Kind::of(item.path()), Some(Kind::Archive));
            let app = (!inside && !archive).then(|| shell::associated_app(item.path()));
            let origin = (!inside).then(|| local::origin::origin(item.path()));
            let beside = Beside {
                app: app.flatten(),
                origin: origin.flatten(),
            };
            let data = match item.verify() {
                // The open folder is on a disk of this computer, so only the
                // attributes of the object itself can refuse it.
                Err(Issue::Unsupported) => Ok(Read {
                    away: true,
                    ..Default::default()
                }),
                _ if inside => folder(&item, rule, &stop).map(|inside| Read {
                    inside: Some(inside),
                    ..Default::default()
                }),
                _ => read(&item, &stop),
            };
            Reply::About(token, beside, data)
        });
        if !about.busy {
            about.fail(false, false);
        }
        self.detail(win);
    }

    /// A chosen file is shown together with its picture and its facts when
    /// they are read within a moment. Nothing waits in a hidden window.
    pub(in crate::workspace::files) fn await_choice(&mut self, win: &Window) {
        win.stop_timer(CHOICE_TIMER);
        let passed = std::mem::take(&mut self.passing);
        win.turn_page();
        self.refresh_about(win);
        self.read_about(win);
        self.hurry_size(win);
        let reads = |f: &mut Self, win: &Window| {
            f.refresh_thumbnails(win);
            matches!(f.detail_image(win), gallery::DetailImage::Reading)
                || f.about
                    .as_ref()
                    .is_some_and(|a| matches!(a.found, Found::Reading))
        };
        self.settle(win, READING, reads);
        // Most folders are measured by now, or before the next picture of the
        // display.
        self.settle(win, FRAME, |f, _| f.pane().measuring_selected());
        let kept = passed || reads(self, win);
        self.panel.keep_places(kept);
        self.chosen = Some(Instant::now());
    }

    /// The object was chosen before its page or the details came back, so
    /// nobody passes over it on the way to another one.
    pub(in crate::workspace::files) fn read_restored(&mut self, win: &Window, patience: Duration) {
        self.refresh_about(win);
        if self.reads_about(win) && !self.passing {
            self.read_about(win);
            self.settle(win, patience, |f, win| f.reads_about(win));
            self.panel.keep_places(self.reads_about(win));
        }
    }

    pub(in crate::workspace::files) fn show_about(
        &mut self,
        win: &Window,
        token: &Token,
        beside: Beside,
        data: io::Result<Read>,
    ) {
        let Some(about) = &mut self.about else { return };
        if !Arc::ptr_eq(&about.token, token) {
            return;
        }
        about.busy = false;
        (about.app, about.origin) = (beside.app, beside.origin);
        match data {
            Ok(read) if read.away => about.fail(false, true),
            Ok(read) => {
                let cover = read.cover.and_then(|b| Surface::from_image(&b));
                about.cover = cover.map(Rc::new);
                about.found = Found::Rows(read.rows);
                about.lines = read.lines;
                about.inside = read.inside;
            }
            Err(error) => about.fail(pdf::locked(&error), false),
        }
        // It has changed while it was read.
        if about.due {
            win.timer(ABOUT_TIMER, REST);
        }
        win.turn_page();
        self.detail(win);
    }
}
