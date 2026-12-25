//! How much space is left, whether the disk is healthy, and what takes the
//! space. The volumes stand beside the processes that read and write.
use super::*;
use crate::{
    theme::{
        sign,
        size::{GAP, SECTION},
    },
    workspace::{
        chrome::Area,
        controls::{
            meter::{self, Meter},
            sheet::beside::Place,
        },
    },
};
use new_win::{
    files::bookmarks::Standard,
    native::{
        hardware,
        storage::{self, Health},
    },
};
use std::sync::Arc;

// Far from the other numbers of the window, so a new one moves nobody.
const TITLE_OF_VOLUMES: u16 = 400;
const TITLE_OF_FOLDERS: u16 = 401;
pub(in crate::workspace::manager) const FOLDER: u16 = 402;
const FOLDERS: u16 = 5;
pub(in crate::workspace::manager) const IDS: std::ops::Range<u16> =
    TITLE_OF_VOLUMES..FOLDER + FOLDERS;
/// The third button of the header.
pub(super) const FREE_UP: u16 = ACTION + 2;
const VOLUMES: Caption = ("Volumes", "Томи");
/// The page of Windows that cleans up.
const CLEAN: &str = "ms-settings:storagesense";
/// Of thousand parts. A volume with less room than this needs attention.
const FULL: u64 = 100;
/// The sizes of the folders stay for this long.
const KEPT: std::time::Duration = std::time::Duration::from_secs(600);
/// The free space and the temperature are asked for this often.
const AGAIN: std::time::Duration = std::time::Duration::from_secs(10);
/// A heading with what follows it closely.
const HEADING: i32 = 40;
/// From one folder to the next.
const STEP: i32 = 34;

/// What the disks say about themselves, beside their names and volumes.
#[derive(Default)]
pub(in crate::workspace::manager) struct More {
    pub health: Vec<(u32, Health)>,
    /// Bytes in the Recycle Bin of a volume.
    pub bins: Vec<(String, u64)>,
}

pub(super) fn read() -> Data {
    let (disks, volumes) = (hardware::disks(), hardware::volumes());
    let health = disks.iter();
    let bins = volumes.iter();
    let more = More {
        health: health
            .filter_map(|d| Some((d.number, storage::health(d.number)?)))
            .collect(),
        bins: bins
            .filter_map(|v| Some((v.letter.clone(), storage::discarded(&v.letter)?)))
            .collect(),
    };
    Data::Storage(disks, volumes, more)
}

/// How a disk is in words, their colour, and the part of its life that is left.
type Condition = (String, u32, f32);

/// One folder of the user with its size, or with the least that it can be.
#[derive(Clone)]
pub(in crate::workspace::manager) struct Folder {
    pub icon: &'static str,
    pub name: Caption,
    pub path: PathBuf,
    pub bytes: u64,
    pub partial: bool,
}

/// The disks of the page and the largest folders of the user.
#[derive(Default)]
pub(in crate::workspace::manager) struct Drives {
    disks: Vec<Disk>,
    health: Vec<(u32, Health)>,
    asked: Option<Instant>,
    folders: Vec<Folder>,
    /// So many of them can be seen.
    room: std::cell::Cell<usize>,
    measured: Option<Instant>,
    /// The worker goes on only while the page holds this.
    measuring: Option<Arc<()>>,
}

impl Drives {
    /// The disk with the name of a counter, such as "0 C: D:".
    pub(super) fn disk(&self, counter: &str) -> Option<&Disk> {
        let number = counter.split(' ').next()?.parse().ok()?;
        self.disks.iter().find(|d| d.number == number)
    }

    /// Whether a volume has to say on which of them it is.
    pub(super) fn several(&self) -> bool {
        self.disks.len() > 1
    }

    pub(super) fn take(&mut self, disks: Vec<Disk>, health: Vec<(u32, Health)>) {
        (self.disks, self.health) = (disks, health);
        self.asked = Some(Instant::now());
    }

    /// The next question for the sizes of the folders gets a new answer.
    pub(super) fn forget_sizes(&mut self) {
        self.measured = None;
    }

    pub(in crate::workspace::manager) fn leave(&mut self) {
        self.measuring = None;
    }
}

/// "Windows (C:)". A volume without a name is called as Windows calls it.
fn title(win: &Window, volume: &Volume) -> String {
    let name = match volume.label.trim() {
        "" => win.tr("Local Disk", "Локальний диск"),
        label => label,
    };
    format!("{name} ({})", volume.letter)
}

pub(super) fn lines(
    win: &Window,
    disks: &[Disk],
    volumes: Vec<Volume>,
    bins: &[(String, u64)],
) -> Vec<Line> {
    let size = |n: u64| Cell::Number(capacity(win, n), n);
    let mut lines: Vec<_> = volumes
        .iter()
        .map(|v| {
            let used = v.total.saturating_sub(v.free);
            let disk = disks.iter().find(|d| Some(d.number) == v.disk);
            let bin = bins.iter().find(|(letter, _)| *letter == v.letter);
            let bin = bin.map_or(0, |(_, bytes)| *bytes);
            let full = v.total > 0 && v.free < v.total / 1000 * FULL;
            Line {
                key: v.letter.clone(),
                cells: vec![
                    Cell::Text(title(win, v)),
                    size(v.free),
                    size(v.total),
                    size(used),
                    Cell::Text(v.file_system.clone()),
                    Cell::Number(performance::size(win, bin as f64), bin),
                    disk.map_or(Cell::Missing, |d| {
                        let name = win.tr("Disk", "Диск");
                        Cell::Text(format!("{name} {}", d.number))
                    }),
                    Cell::Text(match full {
                        true => win.tr("Almost full", "Майже заповнений").into(),
                        false => String::new(),
                    }),
                ],
                subject: Subject::Other,
            }
        })
        .collect();
    // A disk without letters would otherwise be invisible.
    for disk in disks {
        if volumes.iter().all(|v| v.disk != Some(disk.number)) {
            let mut cells = vec![Cell::Text(String::new()); 8];
            cells[0] = Cell::Text(disk_text(win, disk));
            cells[4] = Cell::Text(win.tr("No drive letters", "Немає літер дисків").into());
            if disk.model.is_some() {
                // Otherwise the number is its name already.
                let name = win.tr("Disk", "Диск");
                cells[6] = Cell::Text(format!("{name} {}", disk.number));
            }
            lines.push(Line {
                key: format!("disk {}", disk.number),
                cells,
                subject: Subject::Other,
            });
        }
    }
    lines
}

/// What the row shows. Every word of it stands in the cells of the line too.
pub(super) fn meter(win: &Window, line: &Line, several: bool) -> Meter {
    let [free, total, used, bin] = [1, 2, 3, 5].map(|n| match &line.cells[n] {
        Cell::Number(text, n) => (text.as_str(), *n),
        _ => ("", 0),
    });
    let mut notes = Vec::new();
    if bin.1 > 0 {
        let name = win.tr("Recycle Bin", "Кошик");
        notes.push(format!("{name} {}", bin.0));
    }
    if several && let Cell::Text(name) = &line.cells[6] {
        notes.push(name.clone());
    }
    notes.push(line.cells[4].shown().to_owned());
    notes.retain(|note| !note.is_empty());
    let known = total.1 > 0;
    let words = |before: &str, size: &str, after: &str| match known {
        true => format!("{before}{size}{after}"),
        false => String::new(),
    };
    Meter {
        icon: "\u{eda2}",
        name: line.cells[0].shown().into(),
        left: match win.uk() {
            true => words("Вільно ", free.0, ""),
            false => words("", free.0, " free"),
        },
        whole: words(win.tr("of ", "з "), total.0, ""),
        notes,
        warning: (!line.cells[7].shown().is_empty())
            .then(|| win.tr("Almost full", "Майже заповнений")),
        used: known.then(|| (used.1 as f64 / total.1 as f64 * 1000.0) as u16),
    }
}

/// The folders of the user and of programs.
fn places() -> Vec<(&'static str, Caption, PathBuf)> {
    let own = Standard::ALL.into_iter().filter(|s| *s != Standard::User);
    let own = own.filter_map(|s| Some((s.glyph(), s.names(), shell::standard(s)?)));
    let name = ("Temporary files", "Тимчасові файли");
    let mut all: Vec<_> = own.collect();
    all.push(("\u{e823}", name, std::env::temp_dir()));
    if let Some(path) = std::env::var_os("ProgramFiles") {
        let name = ("Program Files", "Program Files");
        all.push(("\u{ecaa}", name, path.into()));
    }
    all
}

/// The largest ones, as long as somebody waits for them. A small folder does
/// not answer the question.
fn measure(wanted: impl Fn() -> bool) -> Vec<Folder> {
    const LEAST: u64 = 10 << 20;
    // The programs of the Store stand in a folder that Windows keeps closed.
    let closed = |path: &Path| {
        let found = std::fs::read_dir(path.join("WindowsApps"));
        found.is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied)
    };
    let sized = places().into_iter().filter_map(|(icon, name, path)| {
        let size = local::size(&path, || !wanted()).ok()?;
        Some(Folder {
            icon,
            name,
            bytes: size.on_disk.unwrap_or(size.bytes),
            partial: size.partial || closed(&path),
            path,
        })
    });
    let mut found: Vec<_> = sized.filter(|folder| folder.bytes >= LEAST).collect();
    found.sort_by_key(|folder| std::cmp::Reverse(folder.bytes));
    found
}

pub(super) fn create(win: &mut Window) -> windows::core::Result<()> {
    for id in IDS {
        win.canvas(id)?;
    }
    win.enable(TITLE_OF_VOLUMES, false);
    win.enable(TITLE_OF_FOLDERS, false);
    win.name_table(Storage.list(), VOLUMES);
    Ok(())
}

impl Manager {
    /// The model of the disk that the chart measures.
    pub(super) fn storage_summary(&self, win: &Window) -> String {
        let drives = &self.sections.drives;
        let main = self.performance.main_device(Resource::Disk);
        let main = main.and_then(|name| drives.disk(&name));
        let disk = main.or_else(|| drives.disks.first());
        let Some(disk) = disk else {
            return String::new();
        };
        let mut text = disk_text(win, disk);
        // A small window has no place for more about the disk.
        if band::shown(Storage, &win.area(640)).is_none()
            && let Some((_, health)) = drives.health.iter().find(|h| h.0 == disk.number)
        {
            let name = win.tr("Health", "Стан");
            let words = health_words(win, health).0.to_lowercase();
            text += &format!("   ·   {name}: {words}");
        }
        text
    }

    /// The health of the disk with this counter and the facts of its record.
    pub(in crate::workspace::manager) fn disk_facts(
        &self,
        win: &Window,
        counter: Option<String>,
    ) -> (Option<Condition>, Vec<(&'static str, String)>) {
        let drives = &self.sections.drives;
        let Some(disk) = counter.and_then(|name| drives.disk(&name)) else {
            return Default::default();
        };
        let mut facts = Vec::new();
        if let Some(t) = disk.celsius {
            let name = win.tr("Temperature", "Температура");
            facts.push((name, format!("{t}\u{a0}°C")));
        }
        let health = drives.health.iter().find(|h| h.0 == disk.number);
        let state = health.map(|(_, h)| {
            let name = win.tr("Written in total", "Записано за весь час");
            facts.push((name, capacity(win, h.written)));
            let name = win.tr("Powered on", "Час роботи");
            let hours = rows::grouped(h.hours, win.uk());
            facts.push((name, format!("{hours}\u{a0}{}", win.tr("h", "год"))));
            let (words, color) = health_words(win, h);
            (words, color, f32::from(h.left) / 100.0)
        });
        (state, facts)
    }

    /// The processes at the left and the volumes at the right, one below the
    /// other in a narrow window. `top` is the first free line of the page.
    pub(super) fn layout_storage(&self, win: &Window, a: &Area, top: i32) {
        let list = Storage.list();
        let bottom = a.h - 46;
        let rows = self.sections.pages[Storage as usize].lines.len().max(1) as i32;
        let volumes = win.tr(VOLUMES.0, VOLUMES.1);
        foot::draw(win, TITLE_OF_VOLUMES, volumes.into(), Sheet::Title);
        let processes = win.tr("Activity by process", "Активність процесів");
        foot::draw(win, BELOW, processes.into(), Sheet::Title);
        let (left, right) = (a.x + 22, a.x + a.width - 21);
        if a.width < 700 {
            // The space is the first question, so the volumes come first.
            let low = a.h < 600;
            let mut y = top;
            let title = |id, y: &mut i32| {
                if low {
                    return win.hide(id);
                }
                // A heading draws its words two pixels further.
                win.place(id, left - 2, *y, right - left + 2, 32);
                *y += HEADING;
            };
            title(TITLE_OF_VOLUMES, &mut y);
            let room = (bottom - y) / 2 / meter::ROW;
            let height = rows.clamp(1, room.max(1)) * meter::ROW;
            win.place(list, a.x + 8, y, a.width - 16, height);
            win.widths(list, &Storage.widths(a.width - 16));
            y += height + if low { 6 } else { GAP };
            title(BELOW, &mut y);
            self.layout_activity(win, [a.x + 1, y, a.width - 2, bottom - y]);
            win.tab_after(activity::LIST, list);
            self.sections.drives.room.set(0);
            for id in TITLE_OF_FOLDERS..IDS.end {
                win.hide(id);
            }
            return;
        }
        let side = band::side(a);
        let framed = band::shown(Storage, a).is_some();
        // With the band the heading stands there already.
        let head = if framed { top - HEADING } else { top };
        let y = head + HEADING;
        win.place(BELOW, left - 2, head, side - 21 - left, 32);
        self.layout_activity(win, [a.x + 1, y, side - 24 - a.x, bottom - y]);
        // The words have the same edges as the facts above.
        let (x, wide) = (side + 18, right - side - 5);
        let above = if framed { 14 } else { 0 };
        win.rule([side, head - above, 1, bottom - head + above]);
        win.place(TITLE_OF_VOLUMES, x + 12, head, right - x - 12, 32);
        let shown = rows.min((bottom - y) / meter::ROW).max(1);
        win.place(list, x, y, wide, shown * meter::ROW);
        win.tab_after(list, activity::LIST);
        win.widths(list, &Storage.widths(wide));
        self.layout_folders(win, [x, y + shown * meter::ROW, wide, bottom]);
    }

    /// As many of the largest folders as have room below the volumes.
    fn layout_folders(&self, win: &Window, [x, top, wide, bottom]: [i32; 4]) {
        let drives = &self.sections.drives;
        let head = top + SECTION - 6;
        let first = head + HEADING;
        let room = ((bottom - 8 - first) / STEP).clamp(0, i32::from(FOLDERS)) as usize;
        drives.room.set(room);
        let mut rows: Vec<Place> = drives
            .folders
            .iter()
            .take(room)
            .map(|folder| Place {
                icon: folder.icon.chars().next().unwrap_or(' '),
                name: win.tr(folder.name.0, folder.name.1).into(),
                size: {
                    let sign = if folder.partial { "≥\u{a0}" } else { "" };
                    let bytes = performance::size(win, folder.bytes as f64);
                    format!("{sign}{bytes}")
                },
            })
            .collect();
        let known = !rows.is_empty();
        if !known && drives.measuring.is_some() && room > 0 {
            rows.push(Place {
                icon: '\u{e823}',
                name: win.tr("Measuring…", "Вимірювання…").into(),
                size: String::new(),
            });
        }
        if rows.is_empty() {
            win.hide(TITLE_OF_FOLDERS);
        } else {
            let title = win.tr("What takes up space", "Що займає місце");
            foot::draw(win, TITLE_OF_FOLDERS, title.into(), Sheet::Title);
            win.place(TITLE_OF_FOLDERS, x + 12, head, wide - 12, 32);
        }
        let mut rows = rows.into_iter();
        for (n, id) in (0..).zip(FOLDER..FOLDER + FOLDERS) {
            let Some(place) = rows.next() else {
                win.hide(id);
                continue;
            };
            let name = format!("{} {}", place.name, place.size);
            win.enable(id, known);
            foot::draw(win, id, name.trim_end().into(), Sheet::Place(place));
            win.place(id, x, first + STEP * n, wide, STEP - 1);
        }
    }

    /// The space and the temperature change while the page is open. A disk that
    /// has done nothing for a minute may rest, and a question could wake it.
    pub(super) fn read_volumes_again(&mut self, win: &Window) {
        let asked = self.sections.drives.asked;
        if asked.is_some_and(|at| at.elapsed() >= AGAIN) && self.performance.disks_work() {
            self.read_section(win, Storage);
        }
    }

    /// Asks for the sizes when the page has a place to show them.
    pub(super) fn measure_folders(&mut self, win: &Window) {
        let drives = &mut self.sections.drives;
        let fresh = drives.measured.is_some_and(|at| at.elapsed() < KEPT);
        // The place is known when the volumes above it are.
        let ready = self.sections.pages[Storage as usize].read && drives.room.get() > 0;
        if !ready || fresh || drives.measuring.is_some() {
            return;
        }
        if scene::on() {
            return self.folders_read(win, Some(scene::folders()));
        }
        // Tests must not walk through the folders of a real user.
        if cfg!(test) {
            return;
        }
        let holder = Arc::new(());
        let wanted = Arc::downgrade(&holder);
        let started = self.jobs.submit(move || {
            let wanted = || wanted.strong_count() > 0;
            let found = measure(wanted);
            // Without the last sizes the order would be wrong.
            Reply::Folders(wanted().then_some(found))
        });
        drives.measuring = started.then_some(holder);
        self.layout(win);
    }

    /// None comes when the page was left before the end.
    pub(in crate::workspace::manager) fn folders_read(
        &mut self,
        win: &Window,
        found: Option<Vec<Folder>>,
    ) {
        let Some(found) = found else {
            return;
        };
        let drives = &mut self.sections.drives;
        drives.measuring = None;
        (drives.folders, drives.measured) = (found, Some(Instant::now()));
        if self.sections.shown == Some(Storage) {
            self.layout(win);
        }
    }

    pub(in crate::workspace::manager) fn storage_action(&mut self, win: &Window, id: u16) {
        if id == FREE_UP {
            return self.act(win, Storage, || {
                shell::open_uri(CLEAN).map_err(|_| Failure::NoSettings)
            });
        }
        let folder = id.checked_sub(FOLDER).map(usize::from);
        let folder = folder.and_then(|n| self.sections.drives.folders.get(n));
        if let Some(folder) = folder {
            launch(win, "--files", Some(&folder.path));
        }
    }

    /// The keyboard has come to the volumes. They have no header that could
    /// show it before one of them is chosen.
    pub(in crate::workspace::manager) fn choose_first_volume(&mut self, win: &Window) {
        let page = self.page(Storage);
        if page.index().is_none()
            && let Some(first) = page.lines.first()
        {
            page.selected = Some(first.key.clone());
            self.render_section(win, Storage);
        }
    }

    /// Opens the chosen volume in Files. A disk without letters has no folder.
    pub(in crate::workspace::manager) fn open_volume(&self, win: &Window) {
        if let Some(root) = self.chosen_volume() {
            launch(win, "--files", Some(&root));
        }
    }

    fn chosen_volume(&self) -> Option<PathBuf> {
        let page = &self.sections.pages[Storage as usize];
        let key = &page.lines[page.index()?].key;
        key.ends_with(':')
            .then(|| PathBuf::from(format!("{key}\\")))
    }

    pub(in crate::workspace::manager) fn volume_menu(
        &mut self,
        win: &Window,
        point: Option<POINT>,
    ) -> Result<()> {
        const OPEN: u16 = 1;
        const COPY: u16 = 2;
        let list = Storage.list();
        let page = &self.sections.pages[Storage as usize];
        let Some(row) = page.index() else {
            return Ok(());
        };
        if point.is_some_and(|p| win.row_at(list, p) != Some(row)) {
            return Ok(());
        }
        let Some(at) = point.or_else(|| win.row_anchor(list, Some(row))) else {
            return Ok(());
        };
        let mut menu = Menu::default();
        let label = win.tr("Open in Files", "Відкрити у Провіднику");
        menu.option(OPEN, label, false, self.chosen_volume().is_some())
            .mark("\u{e838}");
        let label = win.tr("Copy details\tCtrl+C", "Копіювати відомості\tCtrl+C");
        menu.action(COPY, label).mark("\u{e8c8}");
        match menu.at(win, at)? {
            OPEN => self.open_volume(win),
            COPY => self.copy_volume(win),
            _ => {}
        }
        Ok(())
    }

    pub(super) fn copy_volume(&self, win: &Window) {
        let page = &self.sections.pages[Storage as usize];
        if let Some(row) = page.index() {
            copy_text(win, &details(win, &page.lines[row]));
        }
    }
}

/// What the row says, each value with its name.
fn details(win: &Window, line: &Line) -> String {
    let named = Storage.columns().0.iter().zip(&line.cells).skip(1);
    let some = named.filter(|(_, cell)| **cell != Cell::Missing && !cell.shown().is_empty());
    let some = some.map(|((en, uk), cell)| format!("{}: {}", win.tr(en, uk), cell.shown()));
    let all: Vec<_> = [line.cells[0].shown().to_owned()]
        .into_iter()
        .chain(some)
        .collect();
    all.join("\r\n")
}

/// In a few words, and their colour.
fn health_words(win: &Window, health: &Health) -> (String, u32) {
    let (word, color) = if health.failing {
        // The disk does not say which of its warnings it is.
        (win.tr("Needs attention", "Потребує уваги"), sign::WARNING)
    } else if health.left < 10 {
        (win.tr("Wearing out", "Зношується"), sign::WARNING)
    } else {
        (win.tr("Good", "Добрий"), sign::GOOD)
    };
    (format!("{word}, {}%", health.left), color)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    fn disk(number: u32) -> Disk {
        Disk {
            number,
            model: None,
            size: Some(2_000_398_934_016),
            bus: Some("NVMe"),
            celsius: None,
        }
    }

    fn volume(letter: &str, free: u64, disk: Option<u32>) -> Volume {
        Volume {
            letter: letter.into(),
            label: String::new(),
            file_system: "NTFS".into(),
            total: 32 * GB,
            free,
            disk,
        }
    }

    #[test]
    fn a_disk_without_letters_and_a_volume_without_a_disk_stay_visible() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let volumes = vec![
            volume("C:", 3 * GB / 2, Some(0)),
            volume("E:", 8 * GB, None),
        ];
        let bins = [("E:".into(), 3 * GB)];
        let lines = lines(&win, &[disk(0), disk(1)], volumes, &bins);
        let shown = |n: usize, cell: usize| lines[n].cells[cell].shown();
        assert_eq!(lines.len(), 3);
        assert_eq!(shown(0, 0), "Local Disk (C:)");
        assert_eq!((shown(0, 1), shown(0, 2)), ("1.5 GB", "32 GB"));
        assert_eq!((shown(0, 6), shown(0, 7)), ("Disk 0", "Almost full"));
        assert_eq!((shown(1, 6), shown(1, 7)), ("—", ""));
        assert_eq!(shown(2, 0), "Disk 1   ·   1.82 TB   ·   NVMe");
        assert_eq!(shown(2, 4), "No drive letters");

        let first = meter(&win, &lines[0], true);
        assert_eq!((&*first.left, &*first.whole), ("1.5 GB free", "of 32 GB"));
        assert_eq!(
            (first.warning, first.used),
            (Some("Almost full"), Some(953))
        );
        assert_eq!(first.notes, ["Disk 0", "NTFS"]);
        // With one disk nobody asks which it is.
        assert_eq!(meter(&win, &lines[0], false).notes, ["NTFS"]);
        let second = meter(&win, &lines[1], true);
        assert_eq!((second.warning, second.used), (None, Some(750)));
        assert_eq!(second.notes, ["Recycle Bin 3 GB", "NTFS"]);
        // Nothing is known about how full it is, so it has no strip.
        let third = meter(&win, &lines[2], true);
        assert_eq!((third.used, &*third.left, &*third.whole), (None, "", ""));
        assert_eq!(third.notes, ["No drive letters"]);
        let named = Disk {
            model: Some("Some model".into()),
            ..disk(1)
        };
        let named = super::lines(&win, &[named], Vec::new(), &[]);
        assert_eq!(
            meter(&win, &named[0], true).notes,
            ["Disk 1", "No drive letters"]
        );
        assert_eq!(
            details(&win, &lines[0]),
            "Local Disk (C:)\r\nFree: 1.5 GB\r\nSize: 32 GB\r\nUsed: 30 GB\r\n\
             File system: NTFS\r\nRecycle Bin: 0 B\r\nDisk: Disk 0\r\nWarning: Almost full"
        );
        Ok(())
    }

    #[test]
    fn only_a_volume_with_less_than_a_tenth_is_almost_full() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let full = |total, free| {
            let one = Volume {
                total,
                ..volume("C:", free, None)
            };
            let lines = lines(&win, &[], vec![one], &[]);
            !lines[0].cells[7].shown().is_empty()
        };
        assert_eq!([full(1000, 99), full(1000, 100)], [true, false]);
        assert_eq!([full(0, 0), full(u64::MAX, u64::MAX / 2)], [false, false]);
        Ok(())
    }

    #[test]
    fn the_health_of_a_disk_is_told_beside_the_chart_and_only_if_it_is_known() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Storage);
        let mut read = |health: Option<Health>| {
            let warm = Disk {
                celsius: Some(41),
                ..disk(0)
            };
            let more = More {
                health: health.map(|h| (0, h)).into_iter().collect(),
                bins: Vec::new(),
            };
            let data = Data::Storage(vec![warm], vec![volume("C:", GB, Some(0))], more);
            m.section_read(&win, Storage, Ok(data));
            let (state, facts) = m.disk_facts(&win, Some("0 C:".into()));
            let facts: Vec<_> = facts.into_iter().map(|(name, _)| name).collect();
            (state.map(|(words, color, _)| (words, color)), facts)
        };
        let health = |left, failing| {
            let (written, hours) = (40 << 40, 2075);
            Some(Health {
                left,
                failing,
                written,
                hours,
            })
        };
        let (state, facts) = read(health(99, false));
        assert_eq!(state, Some(("Good, 99%".into(), sign::GOOD)));
        assert_eq!(facts, ["Temperature", "Written in total", "Powered on"]);
        let (state, _) = read(health(9, false));
        assert_eq!(state, Some(("Wearing out, 9%".into(), sign::WARNING)));
        let (state, _) = read(health(99, true));
        assert_eq!(state, Some(("Needs attention, 99%".into(), sign::WARNING)));
        assert_eq!(read(None), (None, vec!["Temperature"]));
        Ok(())
    }

    #[test]
    fn the_keyboard_comes_to_the_first_volume() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.open_section(&win, Storage);
        let volumes = ["C:", "D:"].map(|letter| volume(letter, GB, Some(0)));
        let data = Data::Storage(vec![disk(0)], volumes.into(), More::default());
        m.section_read(&win, Storage, Ok(data));
        assert_eq!(m.page(Storage).index(), None);
        m.event(&win, Event::Focus(Storage.list()))?;
        assert_eq!(m.page(Storage).index(), Some(0));
        assert_eq!(win.selection(Storage.list()), Some(0));
        // The one that was chosen before stays.
        m.page(Storage).selected = Some("D:".into());
        m.event(&win, Event::Focus(Storage.list()))?;
        assert_eq!(m.page(Storage).index(), Some(1));
        Ok(())
    }

    #[test]
    fn folders_stand_below_the_volumes_where_they_have_room() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(win.px(1584), win.px(960))?;
        m.open_section(&win, Storage);
        let data = Data::Storage(
            vec![disk(0)],
            vec![volume("C:", GB, Some(0))],
            More::default(),
        );
        m.section_read(&win, Storage, Ok(data));
        assert!(!win.tab_stop(FOLDER), "nothing is measured yet");
        m.sections.drives.measuring = Some(Arc::new(()));
        m.layout(&win);
        // Something is said meanwhile, but there is nothing to press.
        assert!(win.placed(FOLDER).is_some() && !win.tab_stop(FOLDER));
        assert_eq!(win.value(FOLDER), "Measuring…");
        let folder = |name, bytes, partial| Folder {
            icon: "\u{e823}",
            name: (name, name),
            path: r"C:\nowhere".into(),
            bytes,
            partial,
        };
        let found = vec![folder("Films", 5 * GB, true), folder("Notes", GB, false)];
        m.folders_read(&win, Some(found));
        assert_eq!(win.value(FOLDER), "Films ≥\u{a0}5 GB");
        assert_eq!(win.value(FOLDER + 1), "Notes 1 GB");
        assert!(win.tab_stop(FOLDER + 1) && !win.tab_stop(FOLDER + 2));
        // One below the other in a narrow window, without the folders.
        win.resize_hidden(win.px(700), win.px(700))?;
        m.layout(&win);
        assert!(!win.tab_stop(FOLDER));
        assert!(win.tab_stop(activity::LIST) && win.tab_stop(Storage.list()));
        // An answer of a page that was left does not stop a newer question.
        m.sections.drives.measuring = Some(Arc::new(()));
        m.folders_read(&win, None);
        assert!(m.sections.drives.measuring.is_some());
        assert_eq!(m.sections.drives.folders.len(), 2);
        Ok(())
    }

    #[test]
    fn the_space_is_asked_again_only_while_every_disk_works() -> Result<()> {
        use new_win::native::performance::{Disk as Load, Reading};
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.open_section(&win, Storage);
        let asks = |m: &mut Manager, ago: std::time::Duration| {
            m.page(Storage).reading = false;
            m.sections.drives.asked = Instant::now().checked_sub(ago);
            m.read_volumes_again(&win);
            m.page(Storage).reading
        };
        let load = |name: &str, read| Load {
            name: name.into(),
            read: Some(read),
            write: Some(0.0),
            ..Default::default()
        };
        assert!(!asks(&mut m, AGAIN), "nothing is known about the disks");
        let take = |m: &mut Manager, second| {
            m.performance.take(Reading {
                disks: vec![load("0 C:", 9.0), load("1 E:", second)],
                ..Default::default()
            });
        };
        take(&mut m, 0.0);
        assert!(!asks(&mut m, AGAIN), "the second one may rest");
        take(&mut m, 1.0);
        assert!(asks(&mut m, AGAIN));
        assert!(!asks(&mut m, AGAIN / 2));
        Ok(())
    }

    #[test]
    fn tab_goes_from_the_processes_to_the_volumes_and_the_folders() -> Result<()> {
        use windows::Win32::UI::WindowsAndMessaging::GetNextDlgTabItem;
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(win.px(1584), win.px(960))?;
        m.open_section(&win, Storage);
        let folder = Folder {
            icon: "\u{e823}",
            name: ("Films", "Films"),
            path: r"C:\nowhere".into(),
            bytes: GB,
            partial: false,
        };
        m.folders_read(&win, Some(vec![folder]));
        let order = [performance::FIRST, activity::LIST, Storage.list(), FOLDER];
        for pair in order.windows(2) {
            let from = Some(win.child(pair[0]));
            let next = unsafe { GetNextDlgTabItem(win.handle, from, false) }?;
            assert_eq!(next, win.child(pair[1]), "after {}", pair[0]);
        }
        Ok(())
    }

    #[test]
    fn a_search_on_the_page_leaves_the_volumes_and_looks_for_processes() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        m.open_section(&win, Storage);
        let volumes = vec![volume("C:", GB, Some(0)), volume("E:", GB, None)];
        let data = Data::Storage(vec![disk(0)], volumes, More::default());
        m.section_read(&win, Storage, Ok(data));
        win.text(SEARCH, "nothing has this name");
        m.section_query(&win, Storage);
        assert_eq!(m.page(Storage).lines.len(), 2);
        assert_eq!(m.sections.query(Storage), "nothing has this name");
        assert_eq!(m.chosen_volume(), None);
        m.page(Storage).selected = Some("E:".into());
        assert_eq!(m.chosen_volume(), Some(PathBuf::from(r"E:\")));
        Ok(())
    }
}
