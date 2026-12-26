//! Copying and moving in the background: one page for all transfers of this
//! window, their questions and results. A window with unfinished transfers
//! only hides when it is closed and ends together with the last of them.
use super::{model::entry_icon, operations::Finished, *};
use crate::{
    message::{
        self, Mark, Message,
        choice::{self, Choice as Question, Detail, Side, Style},
    },
    theme::size,
    workspace::{
        chrome::{Area, Face, Text},
        controls::{
            self, Button,
            sheet::{
                Sheet,
                transfer::{AMBER, Card, Line, MINT},
            },
        },
    },
};
use new_win::{
    files::{Entry, changes::Unheld},
    native::archive::Chosen,
};
use shell::{
    operations::{Change, Source},
    transfer::{
        self, Answer, Choice, Clash, Conflict, Facts, Obstacle, Pack, Phase, Problem, Status, Task,
        Transfer,
        signal::{self, Detail as Told, Signal},
    },
};
use std::{
    collections::VecDeque,
    rc::Rc,
    thread::JoinHandle,
    time::{Duration, SystemTime},
};
use windows::Win32::{
    Foundation::*,
    UI::WindowsAndMessaging::{
        FlashWindow, GetForegroundWindow, IsWindowVisible, SW_SHOW, SetForegroundWindow, ShowWindow,
    },
};

/// Where the list starts, under the title.
pub(super) const TOP: i32 = 111;
const PERIOD: u32 = 200;
/// Problems shown in a row. The rest is only counted.
const PROBLEMS: usize = 6;
/// The speed is an average of this time.
const RECENT: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Active,
    Problem,
    Done,
}

/// Whoever started a transfer that takes longer has turned to something else.
const LONG: Duration = Duration::from_secs(10);

/// Marks the button on the taskbar while another program is in front.
fn beckon(win: &Window) {
    if unsafe { GetForegroundWindow() } != win.handle {
        let _ = unsafe { FlashWindow(win.handle, true) };
    }
}

struct Job {
    id: u64,
    transfer: Arc<Transfer>,
    status: Status,
    /// The folder that the files come from.
    from: PathBuf,
    /// The folder on screen when it started.
    shown: PathBuf,
    cut: Option<u32>,
    worker: Option<JoinHandle<()>>,
    /// The last question that was on screen.
    asked: u32,
    samples: VecDeque<(Instant, u64)>,
    began: Instant,
    ended: Option<SystemTime>,
    /// Cut off together with its program. It waits for the user to decide.
    interrupted: bool,
}

impl Job {
    fn part(&self) -> Part {
        match self.ended {
            None => Part::Active,
            Some(_) if self.interrupted => Part::Problem,
            Some(_) if self.status.failed.is_empty() && self.status.left.is_empty() => Part::Done,
            Some(_) => Part::Problem,
        }
    }

    /// The user has to choose something before it goes on.
    fn asking(&self) -> bool {
        self.ended.is_none() && matches!(self.status.phase, Phase::Asking(_) | Phase::Blocked(_))
    }

    fn paused(&self) -> bool {
        self.ended.is_none() && (self.status.phase == Phase::Paused || self.status.pausing)
    }

    /// Both the copies and their originals are here. After an incomplete copy
    /// "all of them match" would be said about a part, in the place of what is
    /// missing.
    fn can_check(&self) -> bool {
        let s = &self.status;
        let copied = self.transfer.task == Task::Files && !self.transfer.moving;
        let whole = s.bytes > 0 && s.files == s.count && s.failed.is_empty();
        self.ended.is_some()
            && !self.interrupted
            && (copied && whole || self.transfer.task == Task::Check)
    }

    /// Of ten thousand. Only a finished transfer is complete.
    fn share(&self) -> u16 {
        let s = &self.status;
        let (done, all) = if s.total > 0 {
            (s.bytes, s.total)
        } else {
            (s.files as u64, s.count as u64)
        };
        let share = u128::from(done) * 10_000 / u128::from(all.max(1));
        share.min(if self.ended.is_some() { 10_000 } else { 9_999 }) as u16
    }

    fn update(&mut self) {
        if self.ended.is_some() {
            return;
        }
        self.status = self.transfer.status();
        let now = Instant::now();
        let bytes = self.status.bytes;
        // A failed file takes its bytes back.
        if self.status.phase != Phase::Running
            || self.samples.back().is_some_and(|&(_, old)| old > bytes)
        {
            self.samples.clear();
        } else {
            self.samples.push_back((now, bytes));
            while self
                .samples
                .front()
                .is_some_and(|&(time, _)| now - time > RECENT)
            {
                self.samples.pop_front();
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Queue {
    jobs: Vec<Job>,
    next: u64,
    /// The first visible row of the page.
    first: usize,
    wheel: i32,
    /// What each slot shows: the transfer and everything drawn for it.
    slots: Vec<(u64, String)>,
    /// The window was closed and waits for the end.
    pub(super) closing: bool,
    /// Unfinished transfers of other Files windows.
    others: usize,
    ticked: Option<Instant>,
    /// The sidebar and the status bar show this.
    said: String,
    /// What other windows can read about the unfinished transfers.
    told: Vec<Told>,
    #[cfg(test)]
    records: Option<PathBuf>,
}

impl Queue {
    pub(super) fn active(&self) -> usize {
        self.count(Part::Active)
    }

    /// Files are being copied now. A paused transfer or a question is not work.
    pub(super) fn working(&self) -> bool {
        let busy = |job: &Job| job.ended.is_none() && !job.paused() && !job.asking();
        self.jobs.iter().any(busy)
    }

    fn count(&self, part: Part) -> usize {
        self.jobs.iter().filter(|job| job.part() == part).count()
    }

    fn interrupted(&self) -> usize {
        self.jobs.iter().filter(|job| job.interrupted).count()
    }

    fn at(&self, id: u64) -> Option<usize> {
        self.jobs.iter().position(|job| job.id == id)
    }

    /// The transfer behind a control of the page.
    fn slot(&self, id: u16) -> Option<usize> {
        let slot = usize::from(id.checked_sub(QUEUE_CHECK)?) % QUEUE_SLOTS;
        self.at(self.slots.get(slot)?.0)
    }

    fn share(&self) -> u16 {
        let active = || self.jobs.iter().filter(|j| j.ended.is_none());
        let sizes = active().map(|j| (j.status.bytes, j.status.total));
        whole_share(sizes).unwrap_or_else(|| {
            // Only empty files or nothing counted yet.
            let whole: u32 = active().map(|j| u32::from(j.share())).sum();
            (whole / active().count().max(1) as u32) as u16
        })
    }

    fn signal(&self) -> Option<Signal> {
        let active = self.active();
        let paused = self.jobs.iter().filter(|j| j.paused()).count();
        (active > 0).then(|| Signal {
            active: active.min(255) as u8,
            share: self.share(),
            paused: paused == active,
            asking: self.jobs.iter().any(Job::asking),
        })
    }
}

/// How much of all the bytes is done, of ten thousand.
fn whole_share(sizes: impl Iterator<Item = (u64, u64)>) -> Option<u16> {
    let (done, all) = sizes.fold((0u128, 0u128), |(done, all), (bytes, total)| {
        (done + u128::from(bytes), all + u128::from(total))
    });
    (all > 0).then(|| (done * 10_000 / all).min(9_999) as u16)
}

/// A window that cannot go on must not wait for an answer nobody can give.
impl Drop for Queue {
    fn drop(&mut self) {
        for job in &mut self.jobs {
            job.transfer.suspend();
            if let Some(worker) = job.worker.take() {
                let _ = worker.join();
            }
        }
    }
}

enum Row {
    Caption(Part),
    Item(usize),
}

pub(super) fn title(win: &Window) -> &'static str {
    win.tr("Transfers", "Операції")
}

pub(super) fn create(win: &mut Window) -> Result<()> {
    for id in [QUEUE_NAV, QUEUE_CLEAR]
        .into_iter()
        .chain(QUEUE_CHECK..QUEUE_ITEM)
    {
        win.button(id, "")?;
    }
    for id in QUEUE_PART..QUEUE_CHECK {
        win.label(id)?;
        win.lettering(id, Text::Section);
    }
    // Under the buttons.
    for id in QUEUE_ITEM..QUEUE_END {
        win.canvas(id)?;
    }
    Ok(())
}

pub(super) fn items(win: &Window, count: usize) -> String {
    let word = win.noun(
        count as u64,
        ["item", "items"],
        ["об’єкт", "об’єкти", "об’єктів"],
    );
    format!("{count} {word}")
}

/// Speed in bytes for a second, and whether it is steady enough to guess the
/// time that is left.
fn pace(samples: &VecDeque<(Instant, u64)>) -> Option<(f64, bool)> {
    let (first, last) = (samples.front()?, samples.back()?);
    let rate = |a: &(Instant, u64), b: &(Instant, u64)| {
        let time = (b.0 - a.0).as_secs_f64();
        (time > 0.0).then(|| (b.1 - a.1) as f64 / time)
    };
    if last.0 - first.0 < Duration::from_secs(2) {
        return None;
    }
    let middle = &samples[samples.len() / 2];
    let (early, late) = (rate(first, middle)?, rate(middle, last)?);
    let steady = early.min(late) * 2.0 >= early.max(late);
    let speed = rate(first, last)?;
    (speed >= 1.0).then_some((speed, steady))
}

fn time_left(win: &Window, seconds: f64) -> String {
    let (n, en, uk) = match seconds {
        s if s < 60.0 => (s.max(1.0), ["second", "seconds"], "с"),
        s if s < 3600.0 => (s / 60.0, ["minute", "minutes"], "хв"),
        s => (s / 3600.0, ["hour", "hours"], "год"),
    };
    let n = n.round() as u64;
    if win.uk() {
        format!("Лишилося близько {n} {uk}")
    } else {
        format!("About {n} {} left", if n == 1 { en[0] } else { en[1] })
    }
}

/// Ukrainian has a space before the sign.
pub(super) fn percent(win: &Window, value: impl std::fmt::Display) -> String {
    format!("{value}{}%", if win.uk() { "\u{a0}" } else { "" })
}

/// "E: / Delivery"
pub(super) fn crumbs(path: &Path) -> String {
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let parts: Vec<_> = text.split('\\').filter(|part| !part.is_empty()).collect();
    parts.join(" / ")
}

/// The folders around both ends. The heading of the card has the names, and
/// the same folder is not told twice.
fn around(job: &Job) -> [String; 2] {
    let folder = |path: &Path| path.parent().map_or_else(String::new, crumbs);
    let (from, mut to) = (folder(&job.from), folder(&job.status.destination));
    if to == from {
        to.clear();
    }
    [from, to]
}

/// Whether the whole title has room beside the time in a row of this width.
fn time_fits(line: &Line, width: i32) -> bool {
    controls::themed(|t, dpi, _| {
        let wide = |font, text: &str| crate::ink::measure(font, text).map_or(0, |(w, _)| w);
        // As they are drawn: after the mark, before the buttons, 16 apart.
        let room = (width - 41 - 8 - line.buttons - 16) * dpi as i32 / 96;
        wide(t.medium, &line.title) + wide(t.small, &line.time) < room
    })
}

fn last_name(path: &Path) -> String {
    match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => path.to_string_lossy().trim_end_matches('\\').to_owned(),
    }
}

fn reason(win: &Window, problem: &Problem) -> String {
    let text = match problem {
        Problem::Changed => win.tr("changed while it was copied", "змінився під час копіювання"),
        Problem::Differs => win.tr("differs from the original", "відрізняється від оригіналу"),
        Problem::Inside => win.tr(
            "a folder cannot go into itself",
            "папку не можна помістити в неї саму",
        ),
        Problem::Streams => win.tr(
            "this disk cannot keep everything the file contains",
            "цей диск не збереже весь вміст файла",
        ),
        p if p.is(&[ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION]) => {
            win.tr("in use by another program", "відкрито в іншій програмі")
        }
        p if p.is(&[ERROR_ACCESS_DENIED]) => win.tr("access denied", "немає доступу"),
        p if p.is(&[ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND]) => {
            win.tr("not found any more", "уже не знайдено")
        }
        p if p.is(&[ERROR_FILE_TOO_LARGE]) => {
            win.tr("too large for this disk", "завеликий для цього диска")
        }
        Problem::Name => win.tr(
            "its name is not allowed in Windows",
            "Windows не дозволяє таке ім’я",
        ),
        Problem::Link => win.tr("links are left out", "посилання пропускаються"),
        Problem::Archive(fault) => return archive::explain(win, fault),
        Problem::Os(code) => return win.why(&io::Error::from_raw_os_error(*code)),
    };
    text.into()
}

impl Files {
    pub(super) fn queue_shown(&self) -> bool {
        matches!(self.preview, Some(Preview::Transfers))
    }

    /// A page of its own covers the folder.
    pub(super) fn own_page(&self) -> bool {
        matches!(
            self.preview,
            Some(Preview::Bin | Preview::Transfers | Preview::Archive | Preview::Phone)
        )
    }

    /// A closed window comes back only from here.
    pub(super) fn open_queue(&mut self, win: &Window) {
        if self.queue.active() == 0
            && let Some(&(window, _)) = self.other_windows(win).first()
        {
            signal::bring_back(window);
            return;
        }
        self.show_queue(win);
    }

    pub(super) fn show_queue(&mut self, win: &Window) {
        if !self.queue_shown() {
            self.finish_filter(win);
            self.stop_size(win);
            win.turn_page();
            self.end_preview(win);
            self.preview = Some(Preview::Transfers);
            self.queue.first = 0;
            self.layout(win);
        }
        let first = if win.tab_stop(QUEUE_ITEM) {
            QUEUE_ITEM
        } else {
            Self::queue_rest(win)
        };
        win.focus(first);
    }

    /// Takes the focus when no transfer can. A narrow window has no sidebar.
    fn queue_rest(win: &Window) -> u16 {
        if win.tab_stop(QUEUE_NAV) {
            QUEUE_NAV
        } else {
            PREVIEW_BUTTON
        }
    }

    pub(super) fn start_transfer(
        &mut self,
        win: &Window,
        paths: Vec<PathBuf>,
        folder: PathBuf,
        moving: bool,
        cut: Option<u32>,
    ) {
        let from = paths.first().and_then(|p| p.parent()).unwrap_or(&folder);
        let from = from.to_owned();
        let sources = paths.into_iter().map(Source::Named).collect();
        self.enqueue(win, Transfer::new(sources, folder, moving), from, cut);
    }

    pub(super) fn start_unpacking(
        &mut self,
        win: &Window,
        path: PathBuf,
        folder: PathBuf,
        secret: Option<String>,
        chosen: Option<Chosen>,
    ) {
        let transfer = Transfer::unpack(path.clone(), folder, secret, chosen);
        self.enqueue(win, transfer, path, None);
    }

    pub(super) fn start_fetching(
        &mut self,
        win: &Window,
        device: shell::phone::Id,
        from: PathBuf,
        items: Vec<shell::phone::Node>,
        folder: PathBuf,
    ) {
        let transfer = Transfer::fetch(device, &from, items, folder);
        self.enqueue(win, transfer, from, None);
    }

    pub(super) fn start_packing(
        &mut self,
        win: &Window,
        sources: Vec<Source>,
        folder: PathBuf,
        pack: Pack,
        secret: Option<String>,
    ) {
        let from = sources.first().and_then(|s| s.path().parent());
        let from = from.unwrap_or(&folder).to_owned();
        let transfer = Transfer::pack(sources, folder, pack, secret);
        self.enqueue(win, transfer, from, None);
    }

    fn records(&self) -> Option<PathBuf> {
        #[cfg(test)]
        return self.queue.records.clone();
        #[cfg(not(test))]
        shell::data_dir().ok().map(|dir| dir.join("transfers"))
    }

    pub(super) fn find_interrupted(&self) {
        if let Some(folder) = self.records() {
            self.jobs
                .submit(move || Reply::Interrupted(transfer::interrupted(&folder)));
        }
    }

    pub(super) fn interrupted_ready(&mut self, win: &Window, found: Vec<Transfer>) {
        for transfer in found {
            let first = &transfer.sources[0];
            let from = match transfer.task {
                Task::Extract => first.clone(),
                _ => first.parent().unwrap_or(first).to_owned(),
            };
            let shown = transfer.status().destination;
            self.add_job(transfer, from, shown, None);
        }
        self.queue_changed(win);
    }

    /// Once for all windows, and only where somebody can see it.
    pub(super) fn tell_interrupted(&mut self, win: &Window) {
        if self.queue_shown()
            || self.queue.interrupted() == 0
            || !self.ready_to_ask(win)
            || unsafe { GetForegroundWindow() } != win.handle && !cfg!(test)
        {
            return;
        }
        let jobs = self.queue.jobs.iter().filter(|job| job.interrupted);
        let new = jobs.filter(|job| job.transfer.announce()).count();
        if new == 0 {
            return;
        }
        let title = match (new, win.uk()) {
            (1, false) => "A transfer was interrupted".into(),
            (1, true) => "Операцію перервано".into(),
            (n, false) => format!("{n} transfers were interrupted"),
            (n, true) => format!("Перервано операцій: {n}"),
        };
        let text = win.tr(
            "Finished files are in their place. You can continue with the rest or remove it from the list.",
            "Готові файли на своєму місці. Решту можна продовжити або прибрати зі списку.",
        );
        self.offer_queue(win, &title, text);
    }

    /// "Cancel" would sound like the end of the transfer itself.
    fn offer_queue(&mut self, win: &Window, title: &str, body: &str) {
        win.finish_page();
        let message = Message {
            title,
            body,
            note: "",
            mark: Mark::Question,
            action: Some(message::Action {
                label: win.tr("Show", "Показати"),
                danger: false,
            }),
            dismiss: win.tr("Later", "Пізніше"),
        };
        if unsafe { IsWindowVisible(win.handle) }.as_bool()
            && message::show(Some(win.handle), &message)
        {
            self.show_queue(win);
        }
    }

    fn add_job(&mut self, transfer: Transfer, from: PathBuf, shown: PathBuf, cut: Option<u32>) {
        let transfer = Arc::new(transfer);
        self.queue.next += 1;
        self.queue.jobs.push(Job {
            id: self.queue.next,
            status: transfer.status(),
            from,
            shown,
            cut,
            worker: None,
            asked: 0,
            samples: VecDeque::new(),
            began: Instant::now(),
            ended: transfer.interrupted,
            interrupted: transfer.interrupted.is_some(),
            transfer,
        });
    }

    fn enqueue(&mut self, win: &Window, transfer: Transfer, from: PathBuf, cut: Option<u32>) {
        let transfer = transfer.recorded(self.records());
        self.add_job(transfer, from, self.pane().location.path.clone(), cut);
        if !self.run_transfer(win, self.queue.jobs.len() - 1) {
            self.queue.jobs.pop();
        }
        self.queue_changed(win);
    }

    fn run_transfer(&mut self, win: &Window, n: usize) -> bool {
        let store = self.label_store();
        let job = &self.queue.jobs[n];
        let (id, cut, folder) = (job.id, job.cut, job.shown.clone());
        let transfer = job.transfer.clone();
        let moving = transfer.moving && transfer.task != Task::Extract;
        // Lists go on changing: a transfer can take hours or wait for an answer.
        let unheld = moving.then(Unheld::begin);
        if moving {
            self.release_folders();
        }
        // Windows would begin with all the files again.
        let first = job.ended.is_none();
        let started = self.jobs.tracked(move || {
            let _unheld = unheld;
            if first && transfer.needs_windows() {
                return Reply::Transferred(id, None);
            }
            let (result, undo) = transfer.run();
            let labels = labels::Update::follow(store.as_ref(), &undo.shifts);
            let place = transfer.status().destination;
            // The new archive is the only thing that was made.
            let made = undo.created_one().filter(|_| transfer.task == Task::Pack);
            let made = made.filter(|p| p.parent() == Some(&folder)).map(last_name);
            let new =
                transfer.task == Task::Extract && place.parent() == Some(&folder) && place.is_dir();
            let reveal = made.or_else(|| new.then(|| last_name(&place)));
            let done = Finished::transfer(folder, cut, (result, undo), labels).revealing(reveal);
            Reply::Transferred(id, Some(Box::new(done)))
        });
        let Ok(worker) = started else {
            win.error(win.tr("Could not start the operation", "Не вдалося розпочати дію"));
            return false;
        };
        let job = &mut self.queue.jobs[n];
        job.worker = Some(worker);
        job.began = Instant::now();
        job.ended = None;
        job.interrupted = false;
        win.timer(QUEUE_TIMER, PERIOD);
        self.yield_size(win);
        true
    }

    pub(super) fn transferred(&mut self, win: &Window, id: u64, done: Option<Box<Finished>>) {
        let Some(n) = self.queue.at(id) else {
            return;
        };
        let job = &mut self.queue.jobs[n];
        if let Some(worker) = job.worker.take() {
            let _ = worker.join();
        }
        let Some(done) = done else {
            // Windows asks for permission and shows its own progress.
            let job = self.queue.jobs.remove(n);
            let folder = job.status.destination.clone();
            let sources = job.transfer.sources.iter().cloned();
            let sources = sources.map(Source::Named).collect();
            let change = if job.transfer.moving {
                Change::Move(folder)
            } else {
                Change::Copy(folder)
            };
            self.submit_change(win, sources, change, None, job.cut);
            self.queue_changed(win);
            return self.end_closing(win);
        };
        job.status = job.transfer.status();
        job.ended = Some(SystemTime::now());
        job.samples.clear();
        let long = job.began.elapsed() >= LONG;
        let (part, failed) = (job.part(), done.failed());
        let unpacks = job.transfer.task == Task::Extract;
        let checks = job.transfer.task == Task::Check;
        let count = job.status.failed.len() + job.status.left.len();
        // The error says that nothing was done.
        if failed || part == Part::Done && job.status.count == 0 && !job.status.cancelled {
            self.queue.jobs.remove(n);
        }
        if self.queue.closing && (failed || part == Part::Problem) {
            self.reappear(win);
        }
        self.changed(win, *done);
        self.queue_changed(win);
        if long {
            beckon(win);
        }
        if part == Part::Problem && !failed && !self.queue_shown() {
            let s = &self.queue.jobs[n].status;
            let (files, all) = (s.files, s.count);
            let text = if unpacks && win.uk() {
                format!("Розпаковано не все\nГотово: {files} із {all}. Архів не змінено.")
            } else if unpacks {
                format!(
                    "Not everything was extracted\nDone: {files} of {all}. The archive has not changed."
                )
            } else if checks && win.uk() {
                format!("Не всі копії збігаються з оригіналами\nФайлів із проблемами: {count}.")
            } else if checks {
                format!("Not every copy matches its original\nFiles with problems: {count}.")
            } else if win.uk() {
                format!("Не все вдалося\nОб’єктів із проблемами: {count}. Решту завершено.")
            } else {
                format!("Not everything worked\nItems with problems: {count}. The rest is done.")
            };
            let (title, text) = text.split_once('\n').unwrap_or_default();
            self.offer_queue(win, title, text);
        }
        self.end_closing(win);
    }

    pub(super) fn discarded(&self, win: &Window, folder: &Path, result: io::Result<()>) {
        if result.is_err() {
            let text = win.tr(
                "Could not delete the unfinished file. If it is still there, its name ends with .partial.",
                "Не вдалося видалити недописаний файл. Якщо він лишився, його ім’я закінчується на .partial.",
            );
            win.error(&format!("{text}\n\n{}", folder.display()));
        }
    }

    /// Another window asked for it.
    pub(super) fn pause_queue(&mut self, win: &Window, pause: bool) {
        for job in &self.queue.jobs {
            if job.ended.is_none() && !job.asking() {
                job.transfer.pause(pause);
            }
        }
        self.queue_changed(win);
    }

    pub(super) fn close_queue(&mut self, win: &Window) -> bool {
        self.queue.closing = self.queue.active() > 0;
        if self.queue.closing {
            win.timer(QUEUE_TIMER, PERIOD);
        }
        !self.queue.closing
    }

    fn end_closing(&mut self, win: &Window) {
        if self.queue.closing && self.queue.active() == 0 {
            win.close();
        }
    }

    /// The hidden window has something to say.
    fn reappear(&mut self, win: &Window) {
        self.queue.closing = false;
        if cfg!(test) {
            return;
        }
        unsafe {
            let _ = ShowWindow(win.handle, SW_SHOW);
            let _ = SetForegroundWindow(win.handle);
        }
        self.show_queue(win);
    }

    fn other_windows(&self, win: &Window) -> Vec<(HWND, Signal)> {
        // Tests must not see the windows of the user.
        if cfg!(test) {
            return Vec::new();
        }
        let mut found = signal::windows();
        found.retain(|&(window, _)| window != win.handle);
        // One that nobody can see any more comes first.
        found.sort_by_key(|&(window, _)| unsafe { IsWindowVisible(window) }.as_bool());
        found
    }

    pub(super) fn watch_transfers(&mut self, win: &Window) {
        // "from|to|move" shows a transfer without the clipboard of the user.
        #[cfg(all(feature = "test-profile", not(test)))]
        {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                let asked = std::env::var("NEW_WIN_TEST_TRANSFER").unwrap_or_default();
                let parts: Vec<_> = asked.split('|').collect();
                if let [from, to, how] = parts[..]
                    && let Ok(all) = std::fs::read_dir(from)
                {
                    let paths = all.flatten().map(|entry| entry.path()).collect();
                    self.start_transfer(win, paths, to.into(), how == "move", None);
                }
            });
        }
        let others = self.other_windows(win);
        let count = others.iter().map(|(_, s)| usize::from(s.active)).sum();
        if self.queue.others != count {
            self.queue.others = count;
            self.queue_changed(win);
        }
    }

    pub(super) fn queue_timer(&mut self, win: &Window) {
        // Ticks pile up while a question is open.
        let now = Instant::now();
        if self
            .queue
            .ticked
            .is_some_and(|last| now - last < Duration::from_millis(u64::from(PERIOD) / 2))
        {
            return;
        }
        self.queue_changed(win);
        let visible = unsafe { IsWindowVisible(win.handle) }.as_bool();
        if self.queue.closing && visible {
            self.queue.closing = false;
        }
        let new = |job: &Job| job.asking() && job.asked != job.status.question;
        if let Some(n) = self.queue.jobs.iter().position(new) {
            if self.queue.closing {
                self.reappear(win);
            }
            if unsafe { GetForegroundWindow() } == win.handle && self.ready_to_ask(win) {
                self.ask_transfer(win, n);
            }
        }
        if self.queue.active() == 0 {
            win.stop_timer(QUEUE_TIMER);
        }
        self.queue.ticked = Some(Instant::now());
    }

    /// The user is not in the middle of something with the mouse.
    fn ready_to_ask(&self, win: &Window) -> bool {
        !win.minimized()
            && !held(VK_LBUTTON)
            && !held(VK_RBUTTON)
            && self.tab_drag.is_none()
            && self.marquee.is_none()
    }

    /// Takes the newest state and shows it wherever it is visible.
    pub(super) fn queue_changed(&mut self, win: &Window) {
        let asking = self.queue.jobs.iter().any(Job::asking);
        for job in &mut self.queue.jobs {
            job.update();
        }
        let signal = self.queue.signal();
        let unfinished = self.queue.jobs.iter().filter(|j| j.ended.is_none());
        let told: Vec<_> = unfinished
            .map(|job| Told {
                task: job.transfer.task,
                moving: job.transfer.moving && job.transfer.task != Task::Extract,
                items: job.status.count,
                from: last_name(&job.from),
                to: last_name(&job.status.destination),
            })
            .collect();
        if self.queue.told != told {
            signal::describe(win.handle, &told);
            self.queue.told = told;
        }
        signal::publish(win.handle, signal);
        if !asking && signal.is_some_and(|s| s.asking) {
            beckon(win);
        }
        self.queue_said(win);
        if self.queue_shown() {
            self.queue_rows(win, self.area(win));
            self.queue_detail(win);
            // The strip at the bottom comes and goes with its words.
            if self.drives.strip.is_some() == self.queue_quiet() {
                self.layout(win);
            }
        }
    }

    /// The count in the sidebar and the line in the status bar.
    fn queue_said(&mut self, win: &Window) {
        let text = self.queue_text(win).map(|(_, text, _)| text);
        let count = self.queue.active() + self.queue.others;
        let left = self.queue.interrupted();
        let said = format!("{count} {left} {}", text.unwrap_or_default());
        if self.queue.said != said {
            self.queue.said = said;
            self.draw_queue_nav(win);
            self.show_free(win);
        }
    }

    pub(super) fn draw_queue_nav(&self, win: &Window) {
        let count = self.queue.active() + self.queue.others;
        let left = self.queue.interrupted();
        let label = title(win);
        let mut name = String::from(label);
        if count > 0 {
            name += &format!(", {} {count}", win.tr("active:", "активних:"));
        }
        if left > 0 {
            name += &format!(", {} {left}", win.tr("interrupted:", "перерваних:"));
        }
        win.draw_button(
            QUEUE_NAV,
            &name,
            Button {
                label: label.into(),
                glyph: "\u{e8ab}".into(),
                active: self.queue_shown(),
                count: count + left,
                frame: Some(Face::Nav),
                ..Default::default()
            },
        );
    }

    /// The right end of the status bar.
    pub(super) fn queue_text(&self, win: &Window) -> Option<(Text, String, i32)> {
        let Some(signal) = self.queue.signal() else {
            let left = self.queue.interrupted() > 0 && !self.queue_shown();
            let text = win.tr("A transfer was interrupted", "Операцію перервано");
            return left.then(|| (Text::StatusTransfer, text.into(), 220));
        };
        if self.queue_shown() {
            let text = if signal.paused {
                win.tr(
                    "Paused transfers can go on after a restart too",
                    "Призупинене можна продовжити й після перезапуску",
                )
            } else {
                win.tr(
                    "Transfers continue after you close this window",
                    "Операції тривають і після закриття вікна",
                )
            };
            return Some((Text::StatusInfo, text.into(), 360));
        }
        let text = if signal.asking {
            win.tr(
                "A transfer needs your choice",
                "Операція чекає на ваш вибір",
            )
            .into()
        } else if signal.paused {
            win.tr("Transfer paused", "Операцію призупинено").into()
        } else {
            let mut active = self.queue.jobs.iter().filter(|j| j.ended.is_none());
            let verb = if active.all(|j| j.transfer.task == Task::Check) {
                win.tr("Comparing files", "Порівняння файлів")
            } else {
                win.tr("Transferring", "Перенесення файлів")
            };
            format!("{verb} {}", percent(win, signal.share / 100))
        };
        Some((Text::StatusTransfer, text, 220))
    }

    /// One transfer needs no count.
    fn queue_counts(&self) -> bool {
        self.queue.jobs.len() > 1 || self.queue.others > 0
    }

    /// The page has nothing to say in the strip at the bottom.
    pub(super) fn queue_quiet(&self) -> bool {
        !self.queue_counts() && self.queue.active() == 0
    }

    pub(super) fn queue_detail(&self, win: &Window) {
        let (active, problems, done) = (
            self.queue.active(),
            self.queue.count(Part::Problem),
            self.queue.count(Part::Done),
        );
        let mut parts = Vec::new();
        for (count, name, uk) in [
            (active, "active", "Активних:"),
            (problems, "with problems", "З проблемами:"),
            (done, "completed", "Завершено:"),
        ] {
            if count > 0 {
                parts.push(match win.uk() {
                    true => format!("{uk} {count}"),
                    false => format!("{count} {name}"),
                });
            }
        }
        if self.queue.others > 0 {
            let name = win.tr("In other windows:", "В інших вікнах:");
            parts.push(format!("{name} {}", self.queue.others));
        }
        if !self.queue_counts() {
            parts.clear();
        }
        let text = parts.join("   ·   ");
        if win.value(STATUS) != text {
            win.text(STATUS, &text);
        }
    }

    pub(super) fn hide_queue(&mut self, win: &Window) {
        for id in QUEUE_CLEAR..QUEUE_END {
            win.hide(id);
        }
        self.queue.slots.clear();
    }

    pub(super) fn queue_layout(&mut self, win: &Window, a: Area) {
        Self::hide_browsing(win);
        Self::page_title(win, a, title(win), a.x + a.width - 16);
        self.queue.slots.clear();
        self.queue_rows(win, a);
    }

    fn queue_list(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for part in [Part::Active, Part::Problem, Part::Done] {
            let mut jobs: Vec<_> = (0..self.queue.jobs.len())
                .filter(|&n| self.queue.jobs[n].part() == part)
                .collect();
            if jobs.is_empty() {
                continue;
            }
            // The latest result is the most interesting one.
            jobs.sort_by_key(|&n| std::cmp::Reverse(self.queue.jobs[n].ended));
            rows.push(Row::Caption(part));
            rows.extend(jobs.into_iter().map(Row::Item));
        }
        rows
    }

    /// The space of a row, and the middle of the text of a caption.
    fn row_space(&self, a: Area, rows: &[Row], n: usize) -> (i32, i32) {
        match rows[n] {
            Row::Caption(_) if a.h < 640 => (46, 26),
            Row::Caption(_) => match n.checked_sub(1).map(|n| &rows[n]) {
                None => (61, 40),
                // The space under a card belongs to it.
                Some(&Row::Item(job)) if self.queue.jobs[job].part() == Part::Active => (45, 24),
                Some(_) => (59, 38),
            },
            Row::Item(job) => {
                let job = &self.queue.jobs[job];
                if job.part() == Part::Active {
                    let height = Card::height(&around(job), a.width >= 760);
                    return (height + size::GAP, 0);
                }
                let problems = job.status.failed.len() + job.status.left.len();
                let height = Line::height(problems.min(PROBLEMS), problems > PROBLEMS);
                (height, 0)
            }
        }
    }

    fn queue_rows(&mut self, win: &Window, a: Area) {
        let focused = win.focused();
        let focus = (QUEUE_CHECK..QUEUE_END)
            .contains(&focused)
            .then(|| self.queue.slot(focused).map(|n| self.queue.jobs[n].id))
            .flatten();
        let rows = self.queue_list();
        let spaces: Vec<_> = (0..rows.len())
            .map(|n| self.row_space(a, &rows, n))
            .collect();
        let bottom = a.h - 46;
        let space = bottom - TOP;
        // Never leave free space under the last row while others are hidden.
        let mut last = rows.len();
        let mut used = 0;
        while last > 0 && used + spaces[last - 1].0 <= space {
            last -= 1;
            used += spaces[last].0;
        }
        self.queue.first = self.queue.first.min(last.min(rows.len().saturating_sub(1)));
        let (left, width) = (a.x + size::PAGE, a.width - 2 * size::PAGE);
        let (mut y, mut slot, mut captions) = (TOP, 0, [false; 3]);
        let mut end = self.queue.first;
        for n in self.queue.first..rows.len() {
            let (height, middle) = spaces[n];
            let free = bottom - y;
            // A window that is too low still shows a part of the first one.
            let started = slot > 0 || free < 120;
            if height - size::GAP > free && (started || matches!(rows[n], Row::Caption(_))) {
                break;
            }
            match rows[n] {
                Row::Caption(part) => {
                    let id = QUEUE_PART + part as u16;
                    let name = match part {
                        Part::Active if self.queue.working() => {
                            win.tr("In progress", "Виконується")
                        }
                        Part::Active if self.queue.jobs.iter().any(Job::asking) => {
                            win.tr("Needs your choice", "Потрібен ваш вибір")
                        }
                        Part::Active => win.tr("Paused", "Призупинено"),
                        Part::Problem
                            if self.queue.interrupted() == self.queue.count(Part::Problem) =>
                        {
                            win.tr("Waiting for you", "Чекає на вас")
                        }
                        Part::Problem => win.tr("Not everything worked", "Не все вдалося"),
                        Part::Done => win.tr("Completed", "Завершено"),
                    };
                    if win.value(id) != name {
                        win.text(id, name);
                    }
                    let mut room = width;
                    if part == Part::Done {
                        let name = win.tr("Clear completed", "Прибрати завершені");
                        let wide = controls::command_width(name, true);
                        room -= wide + 16;
                        win.tool(QUEUE_CLEAR, Face::Quiet, "\u{e894}", name, false);
                        let top = y + middle - size::BUTTON / 2;
                        win.place(QUEUE_CLEAR, left + width - wide, top, wide, size::BUTTON);
                    }
                    // Letters stand a little to the right of a frame.
                    win.place(id, left + 1, y + middle - 13, room - 1, 26);
                    captions[part as usize] = true;
                }
                Row::Item(job) if slot < QUEUE_SLOTS => {
                    // A card that is cut keeps off the line of the status.
                    let (gap, foot) = match self.queue.jobs[job].part() {
                        Part::Active => (size::GAP, size::ROWS),
                        _ => (0, 0),
                    };
                    let area = [left, y, width, (height - gap).min(free - foot)];
                    self.draw_transfer(win, slot, job, area, a.width >= 760);
                    slot += 1;
                }
                Row::Item(_) => break,
            }
            y += height;
            end = n + 1;
        }
        for (n, shown) in captions.into_iter().enumerate() {
            if !shown {
                win.hide(QUEUE_PART + n as u16);
            }
        }
        if !captions[Part::Done as usize] {
            win.hide(QUEUE_CLEAR);
        }
        self.queue.slots.truncate(slot);
        for slot in slot..QUEUE_SLOTS {
            for group in [QUEUE_ITEM, QUEUE_CHECK, QUEUE_MAIN, QUEUE_STOP] {
                win.hide(group + slot as u16);
            }
        }
        if end - self.queue.first < rows.len() {
            let part = |n: usize| (n * (space - 16) as usize / rows.len()) as i32;
            let top = TOP + 8 + part(self.queue.first);
            let height = part(end - self.queue.first).max(12);
            win.rule([a.x + a.width - 9, top, 3, height]);
        }
        self.queue_empty(win, a);
        let rest = if slot > 0 {
            QUEUE_ITEM
        } else {
            Self::queue_rest(win)
        };
        if focused == QUEUE_CLEAR && !captions[Part::Done as usize] {
            win.focus(rest);
        }
        // The focus stays with its transfer when the others move.
        if let Some(id) = focus {
            let at = self.queue.slots.iter().position(|(job, _)| *job == id);
            let group = focused - (focused - QUEUE_CHECK) % QUEUE_SLOTS as u16;
            let same = at.map(|slot| group + slot as u16);
            let near = [same, at.map(|slot| QUEUE_ITEM + slot as u16)];
            let next = near.into_iter().flatten().find(|&id| win.tab_stop(id));
            let next = next.unwrap_or(rest);
            if next != focused {
                win.focus(next);
            }
        }
    }

    pub(super) fn queue_empty(&self, win: &Window, a: Area) {
        if self.queue.jobs.is_empty() {
            let title = win.tr("No transfers", "Операцій немає");
            let note = win.tr(
                "Files that you copy or move will appear here",
                "Тут з’являться файли, які ви копіюєте чи переміщуєте",
            );
            let foot = if self.queue_quiet() { size::EDGE } else { 46 };
            let area = [a.x, TOP, a.width, a.h - foot - TOP];
            empty::notice(win, area, "\u{e8ab}", [title, note], false);
        } else {
            win.hide(EMPTY_TITLE);
            win.hide(EMPTY_NOTE);
        }
    }

    fn draw_transfer(
        &mut self,
        win: &Window,
        slot: usize,
        n: usize,
        [x, y, w, h]: [i32; 4],
        wide: bool,
    ) {
        let job = &self.queue.jobs[n];
        let part = job.part();
        let active = part == Part::Active;
        // Mark and name of the main button and of the other one, and whether
        // the name is written on it.
        // The password of an archive is not kept for another time.
        let main = if job.interrupted {
            let go_on = win.tr("Continue", "Продовжити");
            (job.transfer.task == Task::Files).then_some(("\u{e768}", go_on, true))
        } else if part == Part::Done {
            let show = win.tr("Show in folder", "Показати в папці");
            Some(("\u{e8b7}", show, false))
        } else if !active {
            let again = win.tr("Try again", "Повторити");
            (!job.status.failed.is_empty() && job.transfer.task == Task::Files)
                .then_some(("\u{e72c}", again, true))
        } else if job.asking() {
            Some(("\u{e76c}", win.tr("Choose…", "Вибрати…"), true))
        } else if job.paused() {
            Some(("\u{e768}", win.tr("Resume", "Продовжити"), true))
        } else {
            Some(("\u{e769}", win.tr("Pause", "Пауза"), true))
        };
        let stop = if active {
            win.tr("Cancel", "Скасувати")
        } else if job.interrupted {
            win.tr(
                "Remove with its unfinished file",
                "Прибрати разом із недописаним файлом",
            )
        } else {
            win.tr("Remove from the list", "Прибрати зі списку")
        };
        let compare = win.tr("Compare with the original", "Порівняти з оригіналом");
        let check = job.can_check().then_some(("\u{e928}", compare, false));
        let commands = [check, main, Some(("\u{e711}", stop, active))];
        let width = |name: &str, words: bool| match words {
            true => controls::command_width(name, true),
            false => size::TOOL,
        };
        let widths = commands.iter().flatten();
        let widths = widths.map(|c| width(c.1, c.2) + size::FRAMES);
        let buttons: i32 = widths.sum();
        let (text, sheet, share) = if active {
            let card = self.card(win, job, wide, buttons + 14);
            let names = format!("{} — {}", card.names[0], card.names[1]);
            let state = format!("{}, {}", card.state, card.percent);
            let [from, to] = &card.paths;
            let all = [
                &names,
                &card.note,
                &state,
                &card.amount,
                &card.pace,
                from,
                to,
            ];
            let all = all.into_iter().filter(|part| !part.is_empty());
            let all: Vec<_> = all.map(String::as_str).collect();
            let (text, share) = (all.join(". "), card.share);
            (text, Sheet::Transfer(card), share)
        } else {
            let mut line = self.line(win, job, buttons + 8);
            let facts = line.facts(&line.path);
            let mut text = format!("{}. {facts}. {}", line.title, line.time);
            for (name, reason) in &line.problems {
                text += &format!(". {name}: {reason}");
            }
            if !line.more.is_empty() {
                text += &format!(". {}", line.more);
            }
            if !time_fits(&line, w) {
                line.time.clear();
            }
            (text, Sheet::Ended(line), 0)
        };
        let key = format!("{text} {share} {w} {x} {y} {h}");
        if self
            .queue
            .slots
            .get(slot)
            .is_some_and(|old| *old == (job.id, key.clone()))
        {
            return;
        }
        let at = slot as u16;
        let mut right = x + w - if active { 22 } else { 8 };
        let middle = y + if active { 39 } else { 41 };
        let [check, main, stop] = commands;
        let [main, stop] = [(QUEUE_MAIN + at, main), (QUEUE_STOP + at, stop)];
        // From the right end. The crosses of ended transfers are one column.
        let [first, second] = if active { [main, stop] } else { [stop, main] };
        for (id, command) in [first, second, (QUEUE_CHECK + at, check)] {
            let Some((mark, name, words)) = command.filter(|_| middle + 16 <= y + h) else {
                win.hide(id);
                continue;
            };
            let (wide, high) = (
                width(name, words),
                if words { size::BUTTON } else { size::TOOL },
            );
            right -= wide;
            let face = match (active, words) {
                (true, _) => Face::CardTool,
                (false, true) => Face::Tool,
                (false, false) => Face::Icon,
            };
            // Nothing goes on until the user has chosen.
            let first = job.asking() && id < QUEUE_STOP;
            win.tool(id, face, mark, name, first);
            win.enable(id, !(active && job.status.cancelled));
            win.place(id, right, middle - high / 2, wide, high);
            right -= size::FRAMES;
        }
        win.draw_button(
            QUEUE_ITEM + at,
            &text,
            Button {
                label: text.clone(),
                sheet: Some(Rc::new(sheet)),
                ..Default::default()
            },
        );
        win.place(QUEUE_ITEM + at, x, y, w, h);
        let shown = (job.id, key);
        match self.queue.slots.get_mut(slot) {
            Some(old) => *old = shown,
            None => self.queue.slots.push(shown),
        }
    }

    fn place_title(&self, win: &Window, path: &Path) -> Option<String> {
        let root = path.ancestors().last()?;
        let drive = matches!(root.to_str()?.as_bytes(), [_, b':', b'\\']);
        drive.then(|| self.drives.title(win, root))
    }

    fn card(&self, win: &Window, job: &Job, wide: bool, buttons: i32) -> Card {
        let s = &job.status;
        let of = win.tr("of", "із");
        let note = if s.phase == Phase::Preparing {
            win.tr("Looking through the files…", "Переглядаю файли…")
                .to_owned()
        } else {
            let verb = match (job.transfer.task, job.transfer.moving) {
                (Task::Extract, _) => win.tr("Extracting", "Розпаковую"),
                (Task::Pack, _) => win.tr("Archiving", "Архівую"),
                (Task::Check, _) => win.tr("Comparing", "Порівнюю"),
                (_, true) => win.tr("Moving", "Переміщую"),
                (_, false) => win.tr("Copying", "Копіюю"),
            };
            let place = self
                .place_title(win, &s.destination)
                .filter(|_| job.transfer.task != Task::Check)
                .map_or(String::new(), |p| format!(" {} {p}", win.tr("to", "на")));
            format!("{verb} {}{place}", items(win, s.count))
        };
        let share = job.share();
        let waits = if s.cancelled {
            Some(win.tr("Cancelling…", "Скасовую…").into())
        } else if let Phase::Blocked(obstacle) = &s.phase {
            Some(obstacle_title(win, obstacle, job.transfer.task).into())
        } else if let Phase::Asking(conflict) = &s.phase {
            let there = win.tr("Already there:", "Уже є в папці:");
            Some(format!("{there} {}", last_name(&conflict.existing.path)))
        } else if s.pausing {
            Some(win.tr("Pausing…", "Призупиняю…").into())
        } else if job.paused() {
            Some(win.tr("Paused", "Призупинено").into())
        } else {
            None
        };
        let stopped = waits.is_some();
        let amount = if s.total > 0 {
            format!(
                "{} {of} {}",
                bytes(s.bytes, win.uk()),
                bytes(s.total, win.uk())
            )
        } else if s.count > 0 {
            format!("{} {of} {}", s.files, items(win, s.count))
        } else {
            String::new()
        };
        let mut speed = String::new();
        if !stopped && let Some((rate, steady)) = pace(&job.samples) {
            speed = format!("{}/{}", bytes(rate as u64, win.uk()), win.tr("s", "с"));
            if steady {
                let left = s.total.saturating_sub(s.bytes) as f64 / rate;
                speed += &format!("   ·   {}", time_left(win, left));
            }
        }
        Card {
            names: [last_name(&job.from), last_name(&s.destination)],
            note,
            state: waits.unwrap_or_else(|| s.current.clone()),
            percent: percent(win, share / 100),
            stopped,
            share,
            amount,
            pace: speed,
            paths: around(job),
            wide,
            buttons,
        }
    }

    fn line(&self, win: &Window, job: &Job, buttons: i32) -> Line {
        let s = &job.status;
        let what = match job.transfer.sources.as_slice() {
            [one] => last_name(one),
            all => items(win, all.len()),
        };
        let checks = job.transfer.task == Task::Check;
        let verb = match (s.cancelled, job.transfer.moving) {
            _ if job.interrupted => match (job.transfer.task, job.transfer.moving) {
                (Task::Extract, _) => win.tr("Extraction interrupted", "Розпакування перервано"),
                (Task::Pack, _) => win.tr("Archiving interrupted", "Архівацію перервано"),
                (_, true) => win.tr("Moving interrupted", "Переміщення перервано"),
                (_, false) => win.tr("Copying interrupted", "Копіювання перервано"),
            },
            (true, _) if job.transfer.task == Task::Extract => {
                win.tr("Extraction cancelled", "Розпакування скасовано")
            }
            (false, _) if job.transfer.task == Task::Extract => win.tr("Extracted", "Розпаковано"),
            (true, _) if job.transfer.task == Task::Pack => {
                win.tr("Archiving cancelled", "Архівацію скасовано")
            }
            (false, _) if job.transfer.task == Task::Pack => win.tr("Archived", "Додано в архів"),
            (true, _) if checks => win.tr("Comparison cancelled", "Порівняння скасовано"),
            (false, _) if checks => win.tr("Compared", "Порівняно"),
            (true, true) => win.tr("Moving cancelled", "Переміщення скасовано"),
            (true, false) => win.tr("Copying cancelled", "Копіювання скасовано"),
            (false, true) => win.tr("Moved", "Переміщено"),
            (false, false) => win.tr("Copied", "Скопійовано"),
        };
        let mut facts = Vec::new();
        if checks && s.count > 0 && s.files == s.count {
            let one = win.tr(
                "the copy matches its original",
                "копія збігається з оригіналом",
            );
            let all = win.tr(
                "all copies match their originals",
                "усі копії збігаються з оригіналами",
            );
            facts.push(if s.count == 1 { one } else { all }.to_owned());
        }
        if job.interrupted {
            if job.transfer.task != Task::Files {
                let again = win.tr("start it again if you need it", "за потреби почніть знову");
                facts.push(again.to_owned());
            }
        } else if s.files != s.count {
            let all = items(win, s.count);
            facts.push(format!("{} {} {all}", s.files, win.tr("of", "із")));
        } else if job.transfer.task == Task::Extract || job.transfer.sources.len() != s.count {
            // Otherwise the title has the number or the only name.
            facts.push(items(win, s.count));
        }
        // A folder that was moved as it is has not been measured.
        if (!job.transfer.moving || job.transfer.task == Task::Extract) && s.bytes > 0 {
            facts.push(bytes(s.bytes, win.uk()));
        }
        if s.skipped > 0 {
            let skipped = win.tr("skipped:", "пропущено:");
            facts.push(format!("{skipped} {}", s.skipped));
        }
        let kept = win.tr(
            "copied, but the original stays:",
            "скопійовано, але оригінал залишився:",
        );
        let failed = s
            .failed
            .iter()
            .map(|(path, why)| (last_name(path), reason(win, why)));
        let left = s
            .left
            .iter()
            .map(|(path, why)| (last_name(path), format!("{kept} {}", reason(win, why))));
        let total = s.failed.len() + s.left.len();
        let more = match total.saturating_sub(PROBLEMS) {
            0 => String::new(),
            n => format!("{} {n}", win.tr("And more:", "І ще:")),
        };
        let (glyph, color) = if total > 0 || job.interrupted {
            ("\u{e7ba}", AMBER)
        } else if s.cancelled {
            ("\u{ea39}", 0xb7b7b7)
        } else {
            ("\u{e930}", MINT)
        };
        Line {
            glyph,
            color,
            title: format!("{verb}: {what}"),
            note: facts.join("   ·   "),
            path: crumbs(&s.destination),
            time: job
                .ended
                .and_then(|time| local::short_date(time, win.uk()))
                .unwrap_or_default(),
            problems: failed.chain(left).take(PROBLEMS).collect(),
            more,
            buttons,
        }
    }

    pub(super) fn queue_button(&mut self, win: &Window, id: u16) {
        if !self.queue_shown() {
            return;
        }
        if id == QUEUE_CLEAR {
            // Only the records go. Files and unsolved problems stay.
            self.queue.jobs.retain(|job| job.part() != Part::Done);
            self.layout(win);
            if win.focused() == 0 {
                self.show_queue(win);
            }
            return;
        }
        let Some(n) = self.queue.slot(id) else {
            return;
        };
        let job = &self.queue.jobs[n];
        let active = job.part() == Part::Active;
        match id {
            QUEUE_CHECK..QUEUE_MAIN if job.can_check() => {
                let check = Arc::new(job.transfer.check());
                let old = std::mem::replace(&mut self.queue.jobs[n].transfer, check);
                if !self.run_transfer(win, n) {
                    self.queue.jobs[n].transfer = old;
                }
            }
            QUEUE_MAIN..QUEUE_STOP if active => {
                if job.asking() {
                    return self.ask_transfer(win, n);
                }
                job.transfer.pause(!job.paused());
            }
            QUEUE_MAIN..QUEUE_STOP if job.interrupted && job.transfer.task == Task::Files => {
                self.run_transfer(win, n);
            }
            QUEUE_STOP..QUEUE_ITEM if job.interrupted => {
                let transfer = job.transfer.clone();
                let folder = job.status.destination.clone();
                let started = self
                    .jobs
                    .submit(move || Reply::Discarded(folder, transfer.discard()));
                if started {
                    self.queue.jobs.remove(n);
                }
            }
            QUEUE_MAIN..QUEUE_STOP
                if !job.status.failed.is_empty() && job.transfer.task == Task::Files =>
            {
                job.transfer.retry();
                self.run_transfer(win, n);
            }
            QUEUE_STOP..QUEUE_ITEM if active => job.transfer.cancel(),
            QUEUE_STOP..QUEUE_ITEM => {
                self.queue.jobs.remove(n);
            }
            QUEUE_MAIN..QUEUE_STOP | QUEUE_ITEM..QUEUE_END if !active => {
                return self.open_result(win, n);
            }
            _ => return,
        }
        self.queue_changed(win);
        self.layout(win);
        // The button can go away with its transfer or turn off.
        let now = win.focused();
        if now == 0 || now == id && !win.tab_stop(id) {
            self.show_queue(win);
        }
    }

    /// Shows the folder with the result. A single file is selected there, but
    /// not when it can have got another name.
    fn open_result(&mut self, win: &Window, n: usize) {
        let job = &self.queue.jobs[n];
        let s = &job.status;
        let same = job.transfer.task == Task::Files && s.question == 0 && s.files == s.count;
        let name = match &job.transfer.sources[..] {
            [one] if same && one.parent() != Some(&*s.destination) => one.file_name(),
            _ => None,
        };
        let (folder, name) = (s.destination.clone(), name.map(ToOwned::to_owned));
        self.read(win, folder, Move::Open);
        if let Some(read) = self.pane_mut().pending.as_mut().filter(|_| name.is_some()) {
            read.reveal = name;
        }
        win.focus(self.content_focus());
    }

    pub(super) fn queue_wheel(&mut self, win: &Window, delta: i16) {
        self.queue.wheel += i32::from(delta);
        let turns = self.queue.wheel / 120;
        self.queue.wheel %= 120;
        self.scroll_queue(win, -turns as isize);
    }

    fn scroll_queue(&mut self, win: &Window, rows: isize) {
        self.queue.first = self.queue.first.saturating_add_signed(rows);
        self.layout(win);
    }

    pub(super) fn queue_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> Option<bool> {
        let Modifiers { ctrl, alt, .. } = mods;
        match key {
            VK_ESCAPE | VK_BACK => self.leave_page(win),
            VK_LEFT if alt => self.leave_page(win),
            VK_UP | VK_DOWN | VK_HOME | VK_END if mods.plain() => self.step_queue(win, key, id),
            VK_PRIOR | VK_NEXT if mods.plain() => {
                let rows = if key == VK_NEXT { 3 } else { -3 };
                self.scroll_queue(win, rows);
            }
            VK_SPACE | VK_RETURN => return Some(false),
            VK_F | VK_L | VK_A | VK_H | VK_V if ctrl => return Some(true),
            VK_F5 | VK_DELETE => return Some(true),
            _ => return None,
        }
        Some(true)
    }

    /// Arrows go from one transfer to another and scroll to it.
    fn step_queue(&mut self, win: &Window, key: VIRTUAL_KEY, id: u16) {
        let rows = self.queue_list();
        let places: Vec<_> = rows
            .iter()
            .enumerate()
            .filter_map(|(at, row)| match row {
                Row::Item(job) => Some((at, self.queue.jobs[*job].id)),
                Row::Caption(_) => None,
            })
            .collect();
        let now = self.queue.slot(id).map(|n| self.queue.jobs[n].id);
        let now = places.iter().position(|&(_, job)| Some(job) == now);
        let last = places.len().saturating_sub(1);
        let to = match (key, now) {
            (VK_HOME, _) | (_, None) => 0,
            (VK_END, _) => last,
            (VK_UP, Some(n)) => n.saturating_sub(1),
            (_, Some(n)) => (n + 1).min(last),
        };
        let Some(&(row, job)) = places.get(to) else {
            return;
        };
        let shown = |f: &Self| f.queue.slots.iter().position(|(id, _)| *id == job);
        if row < self.queue.first || row == 1 {
            self.queue.first = row.saturating_sub(1);
            self.layout(win);
        }
        while shown(self).is_none() && self.queue.first < row {
            self.queue.first += 1;
            self.layout(win);
        }
        if let Some(slot) = shown(self) {
            win.focus(QUEUE_ITEM + slot as u16);
        }
    }

    /// Closing the question leaves the transfer waiting.
    fn ask_transfer(&mut self, win: &Window, n: usize) {
        let job = &mut self.queue.jobs[n];
        let question = job.status.question;
        job.asked = question;
        let transfer = job.transfer.clone();
        let phase = job.status.phase.clone();
        let answer = match &phase {
            Phase::Asking(conflict) => self.ask_conflict(win, conflict, false),
            Phase::Blocked(obstacle) => self.ask_obstacle(win, n, obstacle),
            _ => None,
        };
        if let Some(answer) = answer {
            transfer.answer(question, answer);
        }
        self.queue_changed(win);
    }

    /// Files from the Recycle Bin ask the same, but folders are not merged.
    pub(super) fn ask_conflict(
        &self,
        win: &Window,
        conflict: &Conflict,
        deleted: bool,
    ) -> Option<Answer> {
        let name = last_name(&conflict.existing.path);
        let place = conflict.existing.path.parent().map(last_name);
        let place = place.unwrap_or_default();
        let choose = if win.uk() {
            format!("Виберіть, що зробити з «{name}» у папці «{place}».")
        } else {
            format!("Choose what to do with {name} in {place}.")
        };
        let skip = (win.tr("Skip", "Пропустити"), Style::Plain, Choice::Skip);
        let both = (
            win.tr("Keep both", "Залишити обидва"),
            Style::Main,
            Choice::Both,
        );
        let (title, lines, buttons) = match conflict.clash {
            Clash::Files => (
                win.tr(
                    "A file with this name already exists",
                    "Файл із таким ім’ям уже є",
                ),
                vec![choose],
                vec![
                    skip,
                    (
                        win.tr("Replace", "Замінити"),
                        Style::Danger,
                        Choice::Replace,
                    ),
                    both,
                ],
            ),
            Clash::Folders if deleted => (
                win.tr(
                    "A folder with this name already exists",
                    "Папка з таким ім’ям уже є",
                ),
                vec![choose],
                vec![skip, both],
            ),
            Clash::Folders => (
                win.tr(
                    "A folder with this name already exists",
                    "Папка з таким ім’ям уже є",
                ),
                vec![
                    choose,
                    win.tr(
                        "Merging adds the files. You will be asked about equal names.",
                        "Об’єднання додасть файли. Про однакові імена буде окреме питання.",
                    )
                    .into(),
                ],
                vec![
                    skip,
                    (win.tr("Merge", "Об’єднати"), Style::Plain, Choice::Replace),
                    both,
                ],
            ),
            Clash::Mixed => (
                win.tr(
                    "A file and a folder have the same name",
                    "Файл і папка мають однакове ім’я",
                ),
                vec![choose],
                vec![skip, both],
            ),
        };
        let check = (conflict.following > 0).then(|| {
            let n = conflict.following;
            if win.uk() {
                format!("Так само з наступними збігами: {n}")
            } else if n == 1 {
                "Apply to the next conflict".into()
            } else {
                format!("Apply to the next {n} conflicts")
            }
        });
        let side = |title: &str, facts: &Facts, folder: bool| Side {
            title: title.into(),
            path: facts.path.clone(),
            icon: entry_icon(&Entry::named(
                facts.path.file_name().unwrap_or_default().to_owned(),
                folder,
                facts.size,
                facts.modified,
            )),
            lines: [
                (!folder).then(|| bytes(facts.size, win.uk())),
                facts
                    .modified
                    .and_then(|time| local::short_date(time, win.uk())),
            ]
            .into_iter()
            .flatten()
            .collect(),
        };
        let folder = |path: &Path| path.symlink_metadata().is_ok_and(|m| m.is_dir());
        let sides = [
            (
                if deleted {
                    win.tr("In Recycle Bin", "У Кошику")
                } else {
                    win.tr("Incoming", "Надходить")
                },
                &conflict.incoming,
            ),
            (
                win.tr("In destination", "Уже є в папці"),
                &conflict.existing,
            ),
        ]
        .map(|(title, facts)| side(title, facts, folder(&facts.path)));
        let shown: Vec<_> = buttons.iter().map(|b| (b.0, b.1)).collect();
        win.finish_page();
        let (n, all) = choice::show(
            win.handle,
            &Question {
                title,
                glyph: "\u{f413}",
                lines,
                detail: Detail::Files(sides),
                check,
                leave: if deleted {
                    win.tr("Cancel", "Скасувати")
                } else {
                    win.tr("Decide later", "Вирішити пізніше")
                },
                close: win.tr("Close", "Закрити"),
                buttons: &shown,
                sign: "",
            },
        )?;
        let choice = buttons[n].2;
        Some(Answer::Conflict { choice, all })
    }

    fn ask_obstacle(&self, win: &Window, n: usize, obstacle: &Obstacle) -> Option<Answer> {
        let job = &self.queue.jobs[n];
        let s = &job.status;
        let drive = self
            .place_title(win, &s.destination)
            .unwrap_or_else(|| last_name(&s.destination));
        let safe = if job.transfer.task == Task::Extract {
            win.tr("The archive has not changed.", "Архів не змінено.")
        } else if job.transfer.moving {
            win.tr(
                "Files that have not been moved are still in their old folder.",
                "Файли, які ще не переміщено, лишаються у старій папці.",
            )
        } else {
            win.tr(
                "The original files have not changed.",
                "Оригінали файлів не змінено.",
            )
        };
        let first = match obstacle {
            Obstacle::Space { need, free } if win.uk() => format!(
                "Потрібно ще {}. На {drive} вільно {}.",
                bytes(*need, win.uk()),
                bytes(*free, win.uk())
            ),
            Obstacle::Space { need, free } => format!(
                "The remaining files need {}. {drive} has {} free.",
                bytes(*need, win.uk()),
                bytes(*free, win.uk())
            ),
            Obstacle::DestinationGone if win.uk() => format!(
                "Папка «{}» недоступна. Підключіть диск або виберіть іншу.",
                last_name(&s.destination)
            ),
            Obstacle::DestinationGone => format!(
                "{} is not available. Connect the drive or choose another folder.",
                last_name(&s.destination)
            ),
            Obstacle::SourceGone if job.transfer.task == Task::Phone => win
                .tr(
                    "Connect the phone again and unlock it.",
                    "Підключіть телефон знову та розблокуйте його.",
                )
                .into(),
            Obstacle::SourceGone if win.uk() => {
                format!(
                    "Папка «{}» недоступна. Підключіть диск знову.",
                    last_name(&job.from)
                )
            }
            Obstacle::SourceGone => format!(
                "{} is not available. Connect the drive again.",
                last_name(&job.from)
            ),
        };
        let again = (win.tr("Try again", "Повторити"), Style::Main);
        let change = (win.tr("Change folder", "Інша папка"), Style::Plain);
        let buttons = if *obstacle == Obstacle::SourceGone {
            vec![again]
        } else {
            vec![change, again]
        };
        win.finish_page();
        let (n, _) = choice::show(
            win.handle,
            &Question {
                title: obstacle_title(win, obstacle, job.transfer.task),
                glyph: match obstacle {
                    Obstacle::Space { .. } => "\u{eda2}",
                    _ => "\u{e8cd}",
                },
                lines: vec![first, safe.into()],
                detail: Detail::Progress {
                    done: format!(
                        "{} {} {}",
                        bytes(s.bytes, win.uk()),
                        win.tr("of", "із"),
                        bytes(s.total, win.uk())
                    ),
                    state: format!(
                        "{}   ·   {}",
                        win.tr("Paused", "Призупинено"),
                        percent(win, job.share() / 100)
                    ),
                    share: u32::from(job.share()),
                },
                check: None,
                leave: win.tr("Keep paused", "Залишити на паузі"),
                close: win.tr("Close", "Закрити"),
                buttons: &buttons,
                sign: "\u{e777}",
            },
        )?;
        if buttons[n] == again {
            return Some(Answer::Retry);
        }
        let folder = new_win::native::dialog::search_folder(win.handle, win.uk());
        folder.ok().flatten().map(Answer::Folder)
    }
}

fn obstacle_title(win: &Window, obstacle: &Obstacle, task: Task) -> &'static str {
    match obstacle {
        Obstacle::Space { .. } => win.tr("Not enough space", "Бракує місця"),
        Obstacle::DestinationGone => {
            win.tr("Destination unavailable", "Папка призначення недоступна")
        }
        Obstacle::SourceGone if task == Task::Phone => {
            win.tr("The phone is disconnected", "Телефон від’єднано")
        }
        Obstacle::SourceGone => win.tr("Source unavailable", "Початкова папка недоступна"),
    }
}

#[cfg(test)]
mod tests;
