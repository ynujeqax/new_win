//! A single details panel follows the active pane. The controls retain full
//! Unicode text even when only a shortened caption fits on the screen.
use super::*;
use crate::workspace::{
    chrome::{Area, Bar, Face, Shown, Text},
    controls::{self, Button, picture::Fact},
};
use gallery::DetailImage;
use new_win::{files, native::local::image::Depth};
use preview::{About, Found, Kind, usual};
use sizes::Amount;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Weak,
};
use windows::Win32::{Graphics::Gdi::ScreenToClient, UI::WindowsAndMessaging::MSG};
mod layout;
mod makeup;
use layout::{End, Fill, LATE_ROWS, Shape};
pub(super) use makeup::{LARGEST, PARTS};

pub(super) const DOCK_WIDTH: i32 = 640 + 318;
/// The fields of a picture. The program of a file is told only below fewer.
const USUAL: usize = 7;
/// A strip along the bottom that is narrower has no place for fields.
const FIELDS_WIDTH: i32 = 770;
/// The open folder has three of them, and all three need a place.
const FOLDER_WIDTH: i32 = 856;

#[derive(Clone, Copy)]
pub(super) struct Side {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub overlay: bool,
}

#[derive(Default)]
pub(super) struct Panel {
    first: Cell<usize>,
    last: Cell<usize>,
    wheel: Cell<i32>,
    language: Cell<Option<bool>>,
    layout: Cell<Option<Shape>>,
    makeup: RefCell<Option<makeup::Kept>>,
    /// The empty places of this choice were on show, so its rows stay there,
    /// and the place of its picture too.
    kept: Cell<bool>,
    pictured: Cell<bool>,
    /// The places whose values are still read, and since when there are some.
    waiting: RefCell<Vec<(u16, Bar)>>,
    since: Cell<Option<Instant>>,
}

/// A value that comes sooner takes its place without a bar before it.
const SOON: Duration = Duration::from_millis(160);
/// The bars become visible in this time and then breathe slowly.
const RISE: Duration = Duration::from_millis(240);
const BREATH: Duration = Duration::from_millis(1800);
const STEP: u32 = 60;

impl Panel {
    pub(super) fn reset(&self) {
        self.first.set(0);
        self.wheel.set(0);
        self.kept.set(false);
        self.pictured.set(false);
    }

    pub(super) fn keep_places(&self, on: bool) {
        self.kept.set(on);
    }

    /// How strong the bars are now.
    fn strength(&self, moves: bool) -> u8 {
        let shown = self.since.get().map_or(Duration::ZERO, |at| at.elapsed());
        let shown = shown.saturating_sub(SOON);
        let share = match moves {
            _ if shown.is_zero() => 0.,
            false => 1.,
            true if shown < RISE => shown.as_secs_f32() / RISE.as_secs_f32(),
            true => {
                let turn = (shown - RISE).as_secs_f32() / BREATH.as_secs_f32();
                0.75 + 0.25 * (turn * std::f32::consts::TAU).cos()
            }
        };
        // Fewer steps than the eye can tell apart need less painting.
        (share * 25.).round() as u8 * 10
    }

    pub(super) fn wake(&self, win: &Window) {
        if !self.waiting.borrow().is_empty() {
            win.timer(WAIT_TIMER, STEP);
        }
    }

    fn waits(&self, win: &Window, waiting: Vec<(u16, Bar)>) {
        if waiting.is_empty() {
            self.since.set(None);
            win.stop_timer(WAIT_TIMER);
        } else if self.since.get().is_none() {
            self.since.set(Some(Instant::now()));
            win.timer(WAIT_TIMER, SOON.as_millis() as u32 + 1);
        }
        self.waiting.replace(waiting);
    }

    pub(super) fn invalidate(&self) {
        self.layout.set(None);
        self.last.set(0);
    }

    fn localize(&self, win: &Window) {
        let uk = Some(win.uk());
        if self.language.replace(uk) == uk {
            return;
        }
        win.text(DETAIL_TITLE, win.tr("Details", "Відомості"));
        win.text(DETAIL_PARTS, win.tr("File types", "Склад"));
        win.text(DETAIL_LARGEST, win.tr("Largest", "Найбільші"));
        win.text(DETAIL_INSIDE, win.tr("Inside", "Усередині"));
        win.tool(
            DETAIL_CLOSE,
            Face::SideTool,
            "\u{e8bb}",
            win.tr("Hide details", "Сховати відомості"),
            false,
        );
        win.tool(
            DETAIL_UP,
            Face::SideTool,
            "\u{e74a}",
            win.tr("Previous fields", "Попередні поля"),
            false,
        );
        win.tool(
            DETAIL_DOWN,
            Face::SideTool,
            "\u{e74b}",
            win.tr("Next fields", "Наступні поля"),
            false,
        );
    }
}

pub(super) fn hide(win: &Window) {
    for id in (INFO..TAB).chain(DETAIL_CLOSE..PICTURE) {
        win.hide(id);
    }
}

type Cover = std::rc::Weak<crate::surface::Surface>;

/// Without a title the value is a quiet line of its own.
pub(super) struct Field {
    id: u16,
    pub title: &'static str,
    pub value: String,
    /// The value is still read. Its place is there, so nothing moves later.
    pub waits: bool,
}

impl Field {
    fn new(id: u16, title: &'static str, value: String) -> Self {
        Self {
            id,
            title,
            value,
            waits: false,
        }
    }

    fn late(win: &Window, id: u16, title: &'static str) -> Self {
        Self {
            waits: true,
            ..Self::new(id, title, win.tr("Reading…", "Читаю…").into())
        }
    }
}

/// The value of a row that keeps its place without one.
const NONE: &str = "—";

/// What the content of a file tells, in this order.
const TOLD: [u16; 7] = [
    DETAIL_PIXELS,
    DETAIL_PROFILE,
    DETAIL_DEPTH,
    DETAIL_DENSITY,
    DETAIL_TAGS,
    DETAIL_TAGS + 1,
    DETAIL_TAGS + 2,
];

fn late(win: &Window, titles: &[&'static str]) -> Vec<Field> {
    let ids = TOLD.into_iter();
    ids.zip(titles)
        .map(|(id, title)| Field::late(win, id, title))
        .collect()
}

/// The rows of a file after their empty places were on show: each one stays
/// where it was, also without an answer.
fn in_place(win: &Window, titles: &[&'static str], mut fields: Vec<Field>) -> Vec<Field> {
    let why = fields.pop_if(|f| f.title.is_empty() && !titles.is_empty());
    let mut rows = Vec::new();
    for title in titles {
        let told = fields.iter().position(|f| f.title == *title);
        rows.push(match told {
            Some(n) => fields.remove(n),
            None => Field::new(0, title, NONE.into()),
        });
    }
    if let (Some(why), Some(first)) = (why, rows.first_mut()) {
        // The whole sentence has no room in the column of values.
        first.value = match why.value == unread(win) {
            true => win.tr("Unavailable", "Недоступно").into(),
            false => why.value,
        };
    }
    rows.append(&mut fields);
    for (row, id) in rows.iter_mut().zip(TOLD) {
        row.id = id;
    }
    rows
}

fn common_text(win: &Window, common: labels::Common) -> (&'static str, Option<u32>) {
    match common {
        labels::Common::None => (win.tr("None", "Немає"), None),
        labels::Common::Mixed => (win.tr("Mixed", "Різні"), None),
        labels::Common::One(label) => (labels::name(label, win.uk()), Some(label.color())),
    }
}

/// The title for pixels. In Ukrainian the usual word is too close to the size
/// in bytes, which stands right above.
fn pixels_title(win: &Window) -> &'static str {
    win.tr("Dimensions", "Ширина × висота")
}

fn image_titles(win: &Window) -> [&'static str; 4] {
    [
        pixels_title(win),
        win.tr("Color space", "Простір кольорів"),
        win.tr("Bit depth", "Бітність"),
        win.tr("Resolution", "Роздільність"),
    ]
}

fn image_fields(win: &Window, image: &DetailImage) -> Vec<Field> {
    let mut fields = Vec::new();
    let [pixels, space, bits, density] = image_titles(win);
    match image {
        DetailImage::None => {}
        DetailImage::Reading => fields = late(win, &image_titles(win)),
        DetailImage::Done(Err(kind)) => {
            let message = match kind {
                io::ErrorKind::PermissionDenied => {
                    win.tr("No access to the file", "Немає доступу до файлу")
                }
                _ => unread(win),
            };
            fields.push(Field::new(DETAIL_PIXELS, "", message.into()));
        }
        DetailImage::Done(Ok(tile)) => {
            let (w, h) = tile.dimensions;
            // The size is already that of the turned picture.
            let turned = match tile.encoding.turned {
                3 => win.tr(", rotated 180°", ", повернуто на 180°"),
                6 => win.tr(", rotated 90°", ", повернуто на 90°"),
                8 => win.tr(", rotated 270°", ", повернуто на 270°"),
                2 | 4 | 5 | 7 => win.tr(", mirrored", ", віддзеркалено"),
                _ => "",
            };
            fields.push(Field::new(
                DETAIL_PIXELS,
                pixels,
                format!("{w} × {h} px{turned}"),
            ));
            if tile.encoding.srgb {
                fields.push(Field::new(DETAIL_PROFILE, space, "sRGB".into()));
            }
            if let Some(depth) = tile.encoding.depth {
                let (n, unit) = match depth {
                    Depth::Channel(bits) => (bits, win.tr("bits/channel", "біт/канал")),
                    Depth::Pixel(bits) => (bits, win.tr("bits/pixel", "біт/піксель")),
                    Depth::Index(bits) => (bits, win.tr("bits/index", "біт/індекс")),
                };
                let alpha = if tile.encoding.alpha {
                    win.tr(", alpha", ", альфа-канал")
                } else {
                    ""
                };
                let value = format!("{n} {unit}{alpha}");
                fields.push(Field::new(DETAIL_DEPTH, bits, value));
            }
            if let Some(ppi) = tile.encoding.ppi {
                fields.push(Field::new(DETAIL_DENSITY, density, format!("{ppi} ppi")));
            }
        }
    }
    fields
}

fn unread(win: &Window) -> &'static str {
    win.tr("Could not read the file", "Не вдалося прочитати файл")
}

fn cloud(win: &Window) -> &'static str {
    win.tr("Only in the cloud", "Лише в хмарі")
}

/// The size of a folder, the number of files at all its levels, which is not
/// the number of files directly inside, the space on the disk and the time of
/// the measurement. All four are there from the first moment.
pub(super) fn folder_size(win: &Window, line: &str, sized: &Amount) -> Vec<Field> {
    let old = matches!(sized, Amount::Known(_, _, true));
    let rows = [
        (INFO + 2, win.tr("Size", "Розмір")),
        (DETAIL_PROFILE, win.tr("All files", "Усіх файлів")),
        (DETAIL_PIXELS, win.tr("Size on disk", "На диску")),
        match old {
            true => (INFO + 4, win.tr("Out of date", "Застаріло")),
            false => (INFO + 4, win.tr("Measured", "Обчислено")),
        },
    ];
    let values = match sized {
        Amount::Never => return Vec::new(),
        Amount::Coming => {
            let late = rows.map(|(id, title)| Field {
                value: line.into(),
                ..Field::late(win, id, title)
            });
            return late.into();
        }
        Amount::Without(why) => [why, NONE, NONE, NONE].map(String::from),
        Amount::Known(size, time, _) => {
            let amount = line.split_once("  ·  ").map_or(line, |(amount, _)| amount);
            let mut files = size.files.to_string();
            if size.skipped > 0 {
                let skipped = win.tr("skipped", "пропущено");
                files = format!("{files}, {skipped} {}", size.skipped);
            }
            let taken = match (size.on_disk, size.exact_bytes()) {
                (None, _) => NONE.into(),
                (Some(taken), Some(_)) => bytes(taken, win.uk()),
                (Some(taken), None) => format!(
                    "{} {}",
                    win.tr("At least", "Щонайменше"),
                    lower_bound(taken, win.uk())
                ),
            };
            let date = local::short_date(*time, win.uk()).unwrap_or_else(|| NONE.into());
            [amount.into(), files, taken, date]
        }
    };
    let rows = rows.into_iter().zip(values);
    rows.map(|((id, title), value)| Field::new(id, title, value))
        .collect()
}

/// The names of what such a file usually tells.
fn usual_titles(win: &Window, entry: &files::Entry) -> Vec<&'static str> {
    let usual = usual(Path::new(&entry.name), entry.size);
    usual.iter().map(|title| told_title(win, title)).collect()
}

fn told_title(win: &Window, title: &(&'static str, &'static str)) -> &'static str {
    match title.0 {
        "Dimensions" => pixels_title(win),
        _ => win.tr(title.0, title.1),
    }
}

/// What a document, a sound or a video says about itself.
fn about_fields(win: &Window, entry: &files::Entry, about: Option<&About>) -> Vec<Field> {
    let path = Path::new(&entry.name);
    let title = Kind::of(path).map(|kind| match kind {
        Kind::Document => win.tr("Pages", "Сторінок"),
        Kind::Media => win.tr("Duration", "Тривалість"),
        Kind::Archive => win.tr("Files", "Файлів"),
        Kind::Text if local::contents::is_document(path) => win.tr("Words", "Слів"),
        Kind::Text => win.tr("Encoding", "Кодування"),
    });
    // Nothing is read from other files, so nothing can fail.
    let one = |value: &str| {
        let field = title.map(|title| Field::new(DETAIL_PIXELS, title, value.into()));
        Vec::from_iter(field)
    };
    match about.map(|a| &a.found) {
        None | Some(Found::Reading) => late(win, &usual_titles(win, entry)),
        Some(Found::Failed { away: true, .. }) => {
            vec![Field::new(DETAIL_PIXELS, "", cloud(win).into())]
        }
        Some(Found::Failed { locked: true, .. }) => {
            one(win.tr("Password protected", "Захищено паролем"))
        }
        Some(Found::Failed { .. }) if title.is_some() => {
            vec![Field::new(DETAIL_PIXELS, "", unread(win).into())]
        }
        Some(Found::Failed { .. }) => Vec::new(),
        Some(Found::Rows(rows)) => {
            let value = |row: &Fact| row.1[usize::from(win.uk())].clone();
            let rows = TOLD.into_iter().zip(rows);
            rows.map(|(id, row)| Field::new(id, told_title(win, &row.0), value(row)))
                .collect()
        }
    }
}

/// The name of a folder, or the whole path of a drive.
fn folder_name(folder: &Path) -> String {
    let name = folder.file_name().unwrap_or(folder.as_os_str());
    name.to_string_lossy().into_owned()
}

/// The folder of an item. Two folders make the desktop, so the one that all
/// users share is told by words.
pub(super) fn place_name(uk: bool, entry: &files::Entry, folder: &Path) -> String {
    match (entry.is_common(), uk) {
        (true, true) => "Спільний робочий стіл".into(),
        (true, false) => "Shared desktop".into(),
        _ => folder_name(folder),
    }
}

impl Files {
    /// What the content of the chosen file says about itself.
    pub(super) fn content_fields(&self, win: &Window) -> Vec<Field> {
        let image = self.detail_image(win);
        let entry = self.pane().entry();
        entry.map_or_else(Vec::new, |entry| self.told_fields(win, entry, &image))
    }

    /// The picture of the chosen file or the first page of a document.
    pub(super) fn cover(&self, win: &Window, image: &DetailImage) -> Cover {
        match image {
            DetailImage::Done(Ok(tile)) => Rc::downgrade(&tile.surface),
            _ => self
                .about(win)
                .and_then(|a| a.cover.as_ref())
                .map(Rc::downgrade)
                .unwrap_or_default(),
        }
    }

    /// The same, or the icon of a program that has no picture.
    pub(super) fn sign(&self, cover: Cover, folder: bool) -> (Shown, Cover) {
        let p = self.pane();
        if cover.strong_count() == 0
            && let Some(own) = p.selected().and_then(|row| p.view.sign(row, true))
        {
            return (Shown::Icon, Rc::downgrade(&own));
        }
        match folder {
            true => (Shown::Folder, cover),
            false => (Shown::File, cover),
        }
    }

    pub(super) fn side_panel(&self, win: &Window) -> Option<Side> {
        if self.tab().panes.len() > 1 || !self.metadata_visible(win) {
            return None;
        }
        let a = self.area(win);
        let overlay = a.width < DOCK_WIDTH;
        let margin = if overlay { 8 } else { 0 };
        let w = 318 + (a.width - 1358).clamp(0, 976) * 114 / 976;
        Some(Side {
            x: a.w - 10 - margin - w,
            y: 157 + margin,
            w,
            h: a.h - 167 - 2 * margin,
            overlay,
        })
    }

    /// What the picture and the content of the chosen file say about it.
    fn told_fields(&self, win: &Window, entry: &files::Entry, image: &DetailImage) -> Vec<Field> {
        let about = self.about(win);
        // Its name can end like that of an archive.
        if entry.folder || about.is_none() && !self.reads_about(win) {
            return Vec::new();
        }
        // A picture that is only in the cloud could not be read either.
        let away = matches!(about, Some(a) if matches!(a.found, Found::Failed { away: true, .. }));
        let pictured = !matches!(image, DetailImage::None);
        let fields = match pictured && !away {
            true => image_fields(win, image),
            false => about_fields(win, entry, about),
        };
        match pictured {
            _ if !self.panel.kept.get() => fields,
            true => in_place(win, &image_titles(win), fields),
            false => in_place(win, &usual_titles(win, entry), fields),
        }
    }

    /// The program that opens the chosen file.
    pub(super) fn app_field(&self, win: &Window) -> Option<Field> {
        let title = win.tr("Application", "Програма");
        let value = |app: &str| Field::new(DETAIL_APP, title, app.into());
        // An archive opens here, whatever program Windows has for it.
        let archive = matches!(
            self.pane().entry().map(|e| Kind::of(Path::new(&e.name))),
            Some(Some(Kind::Archive))
        );
        match self.about(win).and_then(|about| about.app.as_deref()) {
            Some(app) => Some(value(app)),
            None if archive => None,
            None if self.reads_about(win) => Some(Field::late(win, DETAIL_APP, title)),
            None => (self.panel.kept.get() && self.about(win).is_some()).then(|| value(NONE)),
        }
    }

    fn fields(&self, win: &Window, lines: &[String; 6], image: &DetailImage) -> Vec<Field> {
        let p = self.pane();
        let row = |n: usize, title| {
            let field = Field::new(INFO + n as u16, title, lines[n].clone());
            Some(field).filter(|f| !f.value.is_empty() && f.value != NONE)
        };
        // Along the bottom the name of a value has little room.
        let narrow = self.side_panel(win).is_none();
        let mut fields = Vec::new();
        if let Some(entry) = p.entry() {
            let mut measured = None;
            if entry.folder {
                fields = folder_size(win, &lines[2], &self.chosen_size(win));
                measured = fields.pop();
            } else {
                fields.extend(row(2, win.tr("Size", "Розмір")));
            }
            fields.extend(self.told_fields(win, entry, image));
            // The address already tells the folder on screen.
            let path = p.path();
            let folder = path.as_deref().and_then(Path::parent);
            if let Some(folder) = folder.filter(|&folder| folder != p.location.path) {
                fields.push(Field::new(
                    DETAIL_PATH,
                    win.tr("Location", "Розташування"),
                    place_name(win.uk(), entry, folder),
                ));
            }
            let mut dates = Vec::new();
            if let Some(created) = entry
                .created
                .and_then(|time| local::short_date(time, win.uk()))
            {
                dates.push(Field::new(
                    DETAIL_CREATED,
                    win.tr("Created", "Створено"),
                    created,
                ));
            }
            dates.extend(row(3, win.tr("Modified", "Змінено")));
            fields.extend(dates.into_iter().chain(measured));
            // It comes after the others, so nothing moves when it is known.
            let reading = matches!(image, DetailImage::Reading);
            if !reading && !entry.folder && fields.len() < USUAL {
                fields.extend(self.app_field(win));
            }
        } else if let Some(sum) = p.group_summary() {
            let value = |n: usize, title| {
                let line = &lines[n];
                let value = line.split_once(" · ").map_or(line.as_str(), |(_, v)| v);
                Field::new(INFO + n as u16, title, value.into())
            };
            let whole = sum.known == p.selection.rows.len();
            fields.push(match sum.known {
                0 if self.measuring_group() => Field::late(win, INFO + 2, win.tr("Total", "Разом")),
                // Without the name beside it one word would say too little.
                0 if narrow => Field::new(INFO + 2, "", lines[2].clone()),
                0 => Field {
                    value: win.tr("Unknown", "Невідомий").into(),
                    ..value(2, win.tr("Size", "Розмір"))
                },
                _ if whole => value(2, win.tr("Total", "Разом")),
                _ => value(2, win.tr("Known size", "Відомий розмір")),
            });
            fields.push(value(3, win.tr("Type", "Тип")));
            // Below a group of files there is nothing to measure.
            if sum.folders > 0 {
                fields.push(value(4, win.tr("Known for", "Відомо для")));
            }
        } else if narrow {
            fields.extend(self.folder_fields(win));
        }
        // What could not be read must not break the column of values. Along the
        // bottom there is no column, and the last fields may have no place.
        if !narrow {
            fields.sort_by_key(|f| f.title.is_empty());
        }
        if let Some(common) = self.common_label() {
            let title = if narrow {
                win.tr("Label", "Мітка")
            } else {
                win.tr("Color label", "Кольорова мітка")
            };
            let (value, _) = common_text(win, common);
            fields.push(Field::new(DETAIL_LABEL, title, value.into()));
        }
        fields
    }

    /// The numbers of the open folder along the bottom, while nothing is chosen.
    fn folder_fields(&self, win: &Window) -> Vec<Field> {
        let Some(made) = self.makeup() else {
            return Vec::new();
        };
        let mut fields = Vec::new();
        let mut add = |n, title, value| fields.push(Field::new(INFO + n, title, value));
        if made.folders > 0 {
            add(2, win.tr("Folders", "Папок"), made.folders.to_string());
        }
        if made.files > 0 {
            add(3, win.tr("Files", "Файлів"), made.files.to_string());
            let title = win.tr("Size of files", "Розмір файлів");
            add(4, title, bytes(made.bytes, win.uk()));
        }
        fields
    }

    /// The line under the name of the open folder.
    pub(super) fn folder_line(&self, win: &Window) -> String {
        if !self.pane().has_items() {
            return win.tr("Empty", "Порожньо").into();
        }
        // A wide strip along the bottom has a place for every number.
        if self.side_panel(win).is_none() && self.area(win).width >= FOLDER_WIDTH {
            return win.tr("Folder", "Папка").into();
        }
        self.makeup()
            .map_or_else(String::new, |made| made.line(win))
    }

    /// What a chosen folder has directly inside.
    fn show_inside(&self, win: &Window) -> Fill {
        let reads = self.reads_about(win);
        let Some(about) = self.about(win).filter(|_| !reads) else {
            for id in DETAIL_ROW..DETAIL_ROW + LATE_ROWS as u16 {
                win.text(id, "");
            }
            win.text(DETAIL_COUNTS, win.tr("Reading…", "Читаю…"));
            return match reads {
                true => Fill::Late,
                false => Fill::None,
            };
        };
        let (counts, rows, all) = match (&about.inside, &about.found) {
            (Some(inside), _) => {
                for (id, ((glyph, tint), name, size)) in (DETAIL_ROW..).zip(&inside.first) {
                    let (glyph, tint) = (*glyph, *tint);
                    let share = None;
                    win.lettering(id, Text::SidePart { glyph, tint, share });
                    let size = size.map(|n| bytes(n, win.uk())).unwrap_or_default();
                    win.text(id, &format!("{name}\n{size}"));
                }
                let counts = match makeup::counts(win, inside.folders, inside.files) {
                    line if line.is_empty() => win.tr("Empty", "Порожньо").into(),
                    line => line,
                };
                (counts, inside.first.len(), inside.folders + inside.files)
            }
            (None, Found::Failed { away, .. }) => {
                let text = match away {
                    true => cloud(win),
                    false => win.tr("Could not read the folder", "Не вдалося прочитати папку"),
                };
                (text.into(), 0, 0)
            }
            _ => (String::new(), 0, 0),
        };
        win.text(DETAIL_COUNTS, &counts);
        Fill::Inside { rows, all }
    }

    /// The first lines of a chosen text.
    fn show_lines(&self, win: &Window) -> Fill {
        let lines = self.about(win).map_or(&[][..], |about| &about.lines);
        win.text(DETAIL_TEXT, &lines.join("\n"));
        match lines.len() {
            0 => Fill::None,
            n => Fill::Lines(n),
        }
    }

    pub(super) fn show_details(&self, win: &Window, lines: &[String; 6]) {
        let p = self.pane();
        self.panel.localize(win);
        let image = self.detail_image(win);
        let fields = self.fields(win, lines, &image);
        let chosen = p.grouped() || p.entry().is_some();
        let folder = p.entry().is_some_and(|e| e.folder);
        let bottom = self.side_panel(win).is_none();
        // The word for a screen reader would be seen before its bar.
        if fields.iter().any(|f| f.waits) && self.panel.waiting.borrow().is_empty() {
            win.turn_page();
        }
        let cover = self.cover(win, &image);
        // Its place is there before the picture, so nothing moves later. Only
        // some sounds have one, and it takes the place of the sign.
        let pictured = !p.entry().is_some_and(model::is_sound)
            && (cover.strong_count() > 0
                || matches!(image, DetailImage::Reading)
                || self.awaits_cover(win)
                || self.panel.kept.get() && self.panel.pictured.get());
        self.panel.pictured.set(pictured);
        let (shown, thumbnail) = self.sign(cover, folder || !chosen);
        let mark = p.entry().and_then(|_| p.view.icon(p.selected()?));
        let (glyph, tint) = mark.unwrap_or_else(|| match p.location.folder() {
            _ if chosen => ("\u{f413}", 0xdfdfdf),
            Some(here) => model::folder_mark(here),
            None => ("\u{e8b7}", 0xffae38),
        });
        let pair = self.chosen_pair().is_some();
        let preview = self.can_preview_selection() || pair;
        let map = self.maps_selection();
        let name = if preview {
            let look = if pair {
                win.tr("Compare", "Порівняти")
            } else if map {
                win.tr("What takes the room", "Що займає місце")
            } else {
                win.tr("Quick preview", "Швидкий перегляд")
            };
            format!("{look} · {}", lines[0])
        } else {
            lines[0].clone()
        };
        win.draw_button(
            DETAIL_THUMB,
            &name,
            Button {
                glyph: glyph.into(),
                dot: Some(tint),
                thumbnail,
                frame: Some(Face::Thumbnail(shown)),
                ..Default::default()
            },
        );
        win.enable(DETAIL_THUMB, preview);
        let mut label = 0;
        if let Some(common) = self.common_label() {
            let (value, dot) = common_text(win, common);
            label = controls::choice_width(value, dot.is_some(), !bottom);
            win.draw_button(
                DETAIL_LABEL,
                &format!("{}: {value}", win.tr("Color label", "Кольорова мітка")),
                Button {
                    label: value.into(),
                    dot,
                    frame: Some(if bottom { Face::Fact } else { Face::Choice }),
                    ..Default::default()
                },
            );
        }
        let all = win.tr("All details", "Усі відомості");
        if bottom {
            win.tool(DETAIL_ALL, Face::CardTool, "\u{e946}", all, true);
        } else {
            win.tool(DETAIL_ALL, Face::SideTool, "\u{e712}", all, false);
        }
        win.enable(DETAIL_ALL, self.can_show_properties());
        for id in DETAIL_PATH..DETAIL_KEY {
            let text = fields.iter().find(|f| f.id == id).map_or("", |f| &f.value);
            win.text(id, text);
        }
        // The name of a value stands beside it, not in it. Windows draws each
        // new text at once, so a line that has a field is not written first.
        for (id, line) in (INFO..TAB).zip(lines) {
            let text = fields
                .iter()
                .find(|f| f.id == id)
                .map_or(line, |f| &f.value);
            win.text(id, text);
        }
        let picture = p.entry().map(KindFilter::of) == Some(KindFilter::Images);
        let (glyph, view) = if pair {
            (COMPARE_MARK, win.tr("Compare", "Порівняти"))
        } else if map {
            (MAP_MARK, win.tr("What takes the room", "Що займає місце"))
        } else if picture {
            ("\u{eb9f}", win.tr("View image", "Переглянути зображення"))
        } else {
            ("\u{e890}", win.tr("Quick preview", "Швидкий перегляд"))
        };
        win.tool(DETAIL_VIEW, Face::CardTool, glyph, view, true);
        let kept = self.kept_here();
        if let Some(kept) = kept {
            let text = if kept.free {
                win.tr("Not in use", "Файл вільний")
            } else {
                win.tr("Still in use", "Ще зайнятий")
            };
            win.text(DETAIL_STATE, text);
            // Along the bottom the state is only the line under the name.
            let free = kept.free;
            let (face, state) = if bottom {
                (Face::CardTool, Text::SideKey)
            } else {
                (Face::Retry { free }, Text::SideState { free })
            };
            win.lettering(DETAIL_STATE, state);
            let retry = win.tr("Retry deletion", "Повторити видалення");
            win.tool(DETAIL_RETRY, face, "", retry, bottom);
        }
        let end = if kept.is_some() {
            End::Retry
        } else if preview {
            End::View
        } else {
            End::Free
        };
        let fill = match () {
            _ if bottom || p.grouped() => Fill::None,
            _ if !chosen => self.show_makeup(win),
            _ if folder => self.show_inside(win),
            _ => self.show_lines(win),
        };
        let shape = Shape {
            chosen,
            folder,
            pictured,
            end,
            fill,
            view: controls::command_width(view, true),
            all: controls::command_width(all, true),
            label,
            uk: win.uk(),
            ..Shape::of(&fields)
        };
        self.place_details(win, &fields, shape);
    }

    /// The bars of the values that are still read.
    pub(super) fn wait_timer(&self, win: &Window) {
        let waiting = self.panel.waiting.borrow();
        if waiting.is_empty() || !self.metadata_visible(win) {
            return win.stop_timer(WAIT_TIMER);
        }
        // Nothing is read while the size waits for its turn, so nothing moves.
        let moves = win.animations() && !self.size_later();
        let strength = self.panel.strength(moves);
        for &(id, bar) in waiting.iter() {
            win.lettering(id, Text::Waits(bar, strength));
        }
        match moves {
            true => win.timer(WAIT_TIMER, STEP),
            false => win.stop_timer(WAIT_TIMER),
        }
    }

    fn scroll_details(&self, win: &Window, by: i32) {
        let start = self.panel.first.get();
        let next = start
            .saturating_add_signed(by as isize)
            .min(self.panel.last.get());
        if start != next {
            self.panel.first.set(next);
            self.detail(win);
        }
    }

    pub(super) fn details_button(&mut self, win: &Window, id: u16) {
        if !self.metadata_visible(win) || !win.tab_stop(id) || self.handoff.is_some() {
            return;
        }
        match id {
            DETAIL_CLOSE => {
                self.toggle_details(win);
                win.focus(self.content_focus());
            }
            DETAIL_ALL => self.properties(win),
            DETAIL_RETRY => self.retry_kept(win),
            DETAIL_THUMB | DETAIL_VIEW => self.preview(win),
            DETAIL_LABEL => {
                if let Err(error) = self.label_menu(win, id, None) {
                    win.error(&win.why(&error.into()));
                }
            }
            DETAIL_UP => self.scroll_details(win, -1),
            DETAIL_DOWN => self.scroll_details(win, 1),
            DETAIL_PART..DETAIL_LARGE => self.choose_part(win, usize::from(id - DETAIL_PART)),
            DETAIL_LARGE..DETAIL_LABEL => self.choose_large(win, usize::from(id - DETAIL_LARGE)),
            _ => {}
        }
    }

    pub(super) fn details_key(&mut self, win: &Window, id: u16, key: VIRTUAL_KEY) -> bool {
        if !self.metadata_visible(win) || !win.tab_stop(id) {
            return false;
        }
        match key {
            VK_RETURN => self.details_button(win, id),
            VK_ESCAPE => win.focus(self.content_focus()),
            VK_DOWN | VK_UP | VK_NEXT | VK_PRIOR | VK_HOME | VK_END
                if self.panel.last.get() != 0 =>
            {
                let by = match key {
                    VK_HOME => -100,
                    VK_END => 100,
                    VK_NEXT => 3,
                    VK_PRIOR => -3,
                    VK_DOWN => 1,
                    _ => -1,
                };
                self.scroll_details(win, by);
            }
            _ => return false,
        }
        true
    }

    pub(super) fn details_wheel(&self, win: &Window, msg: &MSG) -> bool {
        let Some(side) = self.side_panel(win) else {
            return false;
        };
        if self.handoff.is_some() {
            return false;
        }
        let mut point = msg.pt;
        if !unsafe { ScreenToClient(win.handle, &mut point) }.as_bool()
            || !(win.px(side.x)..win.px(side.x + side.w)).contains(&point.x)
            || !(win.px(side.y)..win.px(side.y + side.h)).contains(&point.y)
        {
            return false;
        }
        let delta = self.panel.wheel.get() + i32::from((msg.wParam.0 >> 16) as i16);
        self.panel.wheel.set(delta % 120);
        self.scroll_details(win, -(delta / 120));
        true
    }
}
