//! A single details panel follows the active pane. The controls retain full
//! Unicode text even when only a shortened caption fits on the screen.
use super::*;
use crate::workspace::{
    chrome::{Area, Face, Shown, Text},
    controls::{self, Button},
};
use gallery::DetailImage;
use new_win::{files, native::local::image::Depth};
use preview::{About, Found, Kind};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Weak,
};
use windows::Win32::{Graphics::Gdi::ScreenToClient, UI::WindowsAndMessaging::MSG};
mod layout;
mod makeup;
use layout::{End, Fill, Shape};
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
}

impl Panel {
    pub(super) fn reset(&self) {
        self.first.set(0);
        self.wheel.set(0);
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
}

impl Field {
    fn new(id: u16, title: &'static str, value: String) -> Self {
        Self { id, title, value }
    }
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

fn image_fields(win: &Window, image: &DetailImage) -> Vec<Field> {
    let mut fields = Vec::new();
    let pixels = pixels_title(win);
    match image {
        DetailImage::None => {}
        DetailImage::Reading => fields.push(Field::new(
            DETAIL_PIXELS,
            pixels,
            win.tr("Reading…", "Читаю…").into(),
        )),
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
                fields.push(Field::new(
                    DETAIL_PROFILE,
                    win.tr("Color space", "Простір кольорів"),
                    "sRGB".into(),
                ));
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
                fields.push(Field::new(
                    DETAIL_DEPTH,
                    win.tr("Bit depth", "Бітність"),
                    format!("{n} {unit}{alpha}"),
                ));
            }
            if let Some(ppi) = tile.encoding.ppi {
                fields.push(Field::new(
                    DETAIL_DENSITY,
                    win.tr("Resolution", "Роздільність"),
                    format!("{ppi} ppi"),
                ));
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

/// The size of a folder and the number of files at all its levels, which is
/// not the number of files directly inside.
pub(super) fn folder_size(
    win: &Window,
    line: &str,
    measurement: Option<Measurement>,
) -> Vec<Field> {
    let title = win.tr("Size", "Розмір");
    match measurement {
        Some(Measurement::Unavailable) => {
            let text = win.tr(
                "Could not measure the folder",
                "Не вдалося обчислити розмір",
            );
            vec![Field::new(INFO + 2, "", text.into())]
        }
        Some(Measurement::Ready(size, _) | Measurement::Old(size, _)) => {
            let amount = line.split_once("  ·  ").map_or(line, |(amount, _)| amount);
            vec![
                Field::new(INFO + 2, title, amount.into()),
                Field::new(
                    DETAIL_PROFILE,
                    win.tr("All files", "Усіх файлів"),
                    size.files.to_string(),
                ),
            ]
        }
        _ => vec![Field::new(INFO + 2, title, line.into())],
    }
}

/// The space a measured folder takes, apart from the size of its files.
pub(super) fn disk_field(win: &Window, measurement: Option<Measurement>) -> Option<Field> {
    let (Measurement::Ready(size, _) | Measurement::Old(size, _)) = measurement? else {
        return None;
    };
    let taken = size.on_disk?;
    let value = if size.exact_bytes().is_some() {
        bytes(taken, win.uk())
    } else {
        format!(
            "{} {}",
            win.tr("At least", "Щонайменше"),
            lower_bound(taken, win.uk())
        )
    };
    Some(Field::new(
        DETAIL_PIXELS,
        win.tr("Size on disk", "На диску"),
        value,
    ))
}

/// What a document, a sound or a video says about itself.
fn about_fields(win: &Window, entry: &new_win::files::Entry, about: Option<&About>) -> Vec<Field> {
    const IDS: [u16; 7] = [
        DETAIL_PIXELS,
        DETAIL_PROFILE,
        DETAIL_DEPTH,
        DETAIL_DENSITY,
        DETAIL_TAGS,
        DETAIL_TAGS + 1,
        DETAIL_TAGS + 2,
    ];
    // Its name can end like that of an archive.
    if entry.folder {
        return Vec::new();
    }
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
        None => Vec::new(),
        Some(Found::Reading) => one(win.tr("Reading…", "Читаю…")),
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
        Some(Found::Rows(rows)) => IDS
            .into_iter()
            .zip(rows)
            .map(|(id, row)| {
                let value = &row.1[usize::from(win.uk())];
                let title = match row.0.0 {
                    "Dimensions" => pixels_title(win),
                    _ => win.tr(row.0.0, row.0.1),
                };
                Field::new(id, title, value.clone())
            })
            .collect(),
    }
}

/// What the picture and the content of a file say about it.
fn told_fields(
    win: &Window,
    entry: &files::Entry,
    image: &DetailImage,
    about: Option<&About>,
) -> Vec<Field> {
    // A picture that is only in the cloud could not be read either.
    let mut fields = match about.map(|a| &a.found) {
        Some(Found::Failed { away: true, .. }) => Vec::new(),
        _ => image_fields(win, image),
    };
    fields.extend(about_fields(win, entry, about));
    fields
}

fn app_field(win: &Window, about: Option<&About>) -> Option<Field> {
    let app = about?.app.clone()?;
    Some(Field::new(
        DETAIL_APP,
        win.tr("Application", "Програма"),
        app,
    ))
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
        self.pane().entry().map_or_else(Vec::new, |entry| {
            told_fields(win, entry, &image, self.about(win))
        })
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

    fn fields(&self, win: &Window, lines: &[String; 6], image: &DetailImage) -> Vec<Field> {
        let p = self.pane();
        let row = |n: usize, title| Field::new(INFO + n as u16, title, lines[n].clone());
        // Along the bottom the name of a value has little room.
        let narrow = self.side_panel(win).is_none();
        let mut fields = Vec::new();
        if let Some(entry) = p.entry() {
            let about = self.about(win);
            if entry.folder {
                // The line tells about a new scan, not about the failed one.
                let failed = |m: &Measurement| matches!(m, Measurement::Unavailable);
                let known = p.measurement();
                let known = known.filter(|m| !(p.measuring_selected() && failed(m)));
                fields.extend(folder_size(win, &lines[2], known));
            } else {
                fields.push(row(2, win.tr("Size", "Розмір")));
            }
            fields.extend(told_fields(win, entry, image, about));
            fields.extend(disk_field(win, p.measurement()));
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
            dates.push(row(3, win.tr("Modified", "Змінено")));
            if entry.folder {
                let measured = match p.measurement() {
                    Some(Measurement::Old(..)) => win.tr("Out of date", "Застаріло"),
                    _ => win.tr("Measured", "Обчислено"),
                };
                dates.extend([row(4, measured), row(5, win.tr("Skipped", "Пропущено"))]);
            }
            fields.extend(dates);
            // It comes after the others, so nothing moves when it is known.
            let reading = matches!(image, DetailImage::Reading);
            if !reading && fields.len() < USUAL {
                fields.extend(app_field(win, about));
            }
        } else if let Some(sum) = p.group_summary() {
            let value = |n: usize, title| {
                let line = &lines[n];
                let value = line.split_once(" · ").map_or(line.as_str(), |(_, v)| v);
                Field::new(INFO + n as u16, title, value.into())
            };
            let whole = sum.known == p.selection.rows.len();
            fields.push(match sum.known {
                0 => row(2, ""),
                _ if whole => value(2, win.tr("Total", "Разом")),
                _ => value(2, win.tr("Known size", "Відомий розмір")),
            });
            let kind = win.tr("Type", "Тип");
            if whole {
                fields.push(value(3, kind));
            } else {
                fields.extend([row(3, ""), value(4, kind)]);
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
        fields.retain(|f| !f.value.is_empty() && f.value != "—");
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
        // A wide strip along the bottom has a place for every number.
        if self.side_panel(win).is_none() && self.area(win).width >= FOLDER_WIDTH {
            return win.tr("Folder", "Папка").into();
        }
        self.makeup()
            .map_or_else(String::new, |made| made.line(win))
    }

    /// What a chosen folder has directly inside.
    fn show_inside(&self, win: &Window) -> Fill {
        let Some(about) = self.about(win) else {
            return Fill::None;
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
            _ => (win.tr("Reading…", "Читаю…").into(), 0, 0),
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
        let cover = self.cover(win, &image);
        // Its place is there before the picture, so nothing moves later.
        let pictured = cover.strong_count() > 0
            || matches!(image, DetailImage::Reading)
            || self.awaits_cover(win);
        let (shown, thumbnail) = self.sign(cover, folder || !chosen);
        let (glyph, tint) = p.entry().map_or(("\u{f413}", 0xdfdfdf), model::entry_icon);
        let preview = self.can_preview_selection();
        let name = if preview {
            format!(
                "{} · {}",
                win.tr("Quick preview", "Швидкий перегляд"),
                lines[0]
            )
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
        let (glyph, view) = if picture {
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
        } else if self.offer_strip(win).is_some() {
            End::Offer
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
