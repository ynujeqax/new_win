//! One image per window. The paint registry only holds a weak reference.
//! Closing or stepping immediately frees the decoded pixels and scratch DIB.
use super::*;
use crate::theme::size;
use crate::workspace::{
    chrome::Face,
    controls::{
        self, Button,
        picture::{Canvas, Fact, Facts, Known, Layout, Map, OPENING, TOP, Version, Zoom, contains},
    },
};
use local::image::{Depth, Picture};
use new_win::files::{Entry, labels::Label};
use std::rc::Rc;
use windows::Win32::{
    Foundation::POINT, Graphics::Gdi::ScreenToClient, UI::WindowsAndMessaging::*,
};

mod actions;
mod input;
mod track;
mod turning;
pub(super) use actions::COPIED;

#[derive(Clone, Copy)]
enum Drag {
    Backdrop,
    Pan(POINT),
    /// The line between two pictures, held so far beside it.
    Line(i32),
    /// The track of a player is held.
    Seek,
    /// Released over the video, it plays or pauses.
    Press,
}

/// A command at the side of the card.
struct Command {
    id: u16,
    glyph: &'static str,
    name: (&'static str, &'static str),
}

/// The first two are the ones that a low window has room for. The last two are
/// for a comparison.
const COMMANDS: [Command; 7] = [
    Command {
        id: PIC_WITH,
        glyph: "\u{e8ad}",
        name: ("Open with…", "Відкрити за допомогою…"),
    },
    Command {
        id: PIC_USAGE,
        glyph: "\u{e9d9}",
        name: ("Who uses this file", "Хто використовує файл"),
    },
    Command {
        id: PIC_COPY,
        glyph: "\u{e8c8}",
        name: ("Copy file", "Копіювати файл"),
    },
    Command {
        id: PIC_ROUTE,
        glyph: "\u{e71b}",
        name: ("Copy path", "Копіювати шлях"),
    },
    Command {
        id: PIC_BIN,
        glyph: "\u{e74d}",
        name: ("To the Recycle Bin", "До Кошика"),
    },
    // With the name of the file after it.
    Command {
        id: PIC_ONE,
        glyph: "\u{e890}",
        name: ("Only", "Лише"),
    },
    Command {
        id: PIC_OTHER,
        glyph: "\u{e890}",
        name: ("Only", "Лише"),
    },
];

pub(in crate::workspace::files) struct State {
    pub(in crate::workspace::files) canvas: Rc<Canvas>,
    /// Nothing for a file that Windows gave no identity.
    pub(super) item: Option<Item>,
    /// Both files of a comparison, which has no other item.
    pub(super) pair: Option<[Item; 2]>,
    /// Until the content is there.
    pub(super) loading: Option<Token>,
    /// The text that the field over the canvas shows.
    pub(super) text: Option<new_win::files::Text>,
    /// The places of what the field looks for, and the one on show.
    pub(super) found: Vec<(i32, i32)>,
    pub(super) current: usize,
    /// How large the letters of the text are, in percent.
    pub(super) letters: i32,
    /// The button that has just put something on the clipboard, or saved it.
    pub(super) copied: Option<u16>,
    /// About the file that was on show before. The reason why there is no
    /// content goes first.
    pub(super) remark: Option<Caption>,
    pending: Option<Token>,
    pub(super) details: bool,
    /// Of a text that can be shown as a page: whether its source is on show.
    pub(super) source: Option<bool>,
    drag: Option<Drag>,
    wheel: i32,
    /// The page that is being drawn and the one that was asked for last.
    turning: Option<Token>,
    wanted: u32,
    /// The bars of a sound that are being read.
    pub(super) wave: Option<Token>,
    /// The picture of a video that is being saved.
    pub(super) shot: Option<Token>,
    pub(super) moved: Option<Instant>,
    pub(super) film: Option<super::film::Film>,
    pointer: Option<(i32, i32)>,
}

impl Drop for State {
    fn drop(&mut self) {
        cancel(&mut self.pending);
        cancel(&mut self.turning);
        cancel(&mut self.wave);
    }
}

impl State {
    pub(super) fn new(canvas: Canvas, item: Option<Item>) -> Self {
        Self {
            wanted: canvas.page.get().map_or(0, |page| page.0),
            canvas: Rc::new(canvas),
            item,
            pair: None,
            loading: None,
            text: None,
            found: Vec::new(),
            current: 0,
            letters: 100,
            copied: None,
            remark: None,
            pending: None,
            details: false,
            source: None,
            drag: None,
            wheel: 0,
            turning: None,
            wave: None,
            shot: None,
            moved: None,
            film: None,
            pointer: None,
        }
    }
}

fn facts(picture: &Picture) -> Facts {
    let (w, h) = picture.bitmap.source;
    let encoding = &picture.encoding;
    let size = || Fact::plain(("Dimensions", "Розміри"), format!("{w} × {h} px"));
    let mut rows = vec![size()];
    if let Some(ppi) = encoding.ppi {
        rows.push(Fact::plain(
            ("Resolution", "Роздільність"),
            format!("{ppi} ppi"),
        ));
    }
    if encoding.srgb {
        rows.push(Fact::plain(
            ("Color space", "Простір кольорів"),
            "sRGB".into(),
        ));
    }
    if let Some(depth) = encoding.depth {
        let (n, units) = match depth {
            Depth::Channel(bits) => (bits, ["bits", "біт"]),
            Depth::Pixel(bits) => (bits, ["bits/pixel", "біт/піксель"]),
            Depth::Index(bits) => (bits, ["bits/index", "біт/індекс"]),
        };
        let value = units.map(|unit| format!("{n} {unit}"));
        rows.push(Fact(("Bit depth", "Бітність"), value));
    }
    let alpha = if encoding.alpha || picture.transparency {
        ["Yes", "Так"]
    } else {
        ["No", "Ні"]
    };
    rows.push(Fact(
        ("Alpha channel", "Альфа-канал"),
        alpha.map(Into::into),
    ));
    if let Some(film) = &picture.film {
        rows.push(Fact::plain(("Frames", "Кадри"), film.count.to_string()));
    }
    Facts {
        brief: size(),
        rows,
        text: false,
    }
}

impl Files {
    /// What the list says about the chosen file, which was not read yet.
    fn known(&self, path: PathBuf, bytes: Option<u64>) -> Known {
        let pane = self.pane();
        let named;
        let entry = match pane.entry() {
            Some(entry) => entry,
            None => {
                let name = path.file_name().unwrap_or_default().to_owned();
                named = Entry::named(name, false, 0, None);
                &named
            }
        };
        let both = [false, true];
        let named = |label: Label| (both.map(|uk| labels::name(label, uk)), label.color());
        Known {
            folder: false,
            icon: entry_icon(entry),
            kind: both.map(|uk| file_kind(entry, uk)),
            size: both.map(|uk| bytes.map_or(String::new(), |n| super::bytes(n, uk))),
            label: pane
                .selected()
                .and_then(|row| pane.view.label(row))
                .map(named),
            created: entry.created,
            place: both.map(|uk| {
                let folder = path.parent().unwrap_or(&path);
                details::place_name(uk, entry, folder)
            }),
            path,
        }
    }

    /// The card of the chosen file before its content is there.
    pub(in crate::workspace::files) fn loading(&self, win: &Window, token: Token) -> Preview {
        let item = self.preview_item();
        let path = item.as_ref().map(|item| item.path().to_owned());
        let path = path.or_else(|| self.pane().path()).unwrap_or_default();
        let entry = self.pane().entry();
        let size = entry.and_then(|entry| entry.size);
        let version = (size.unwrap_or(0), entry.and_then(|entry| entry.modified));
        let layout = Layout::new(win.size(), win.dpi(), false);
        let known = match self.chosen_folder() {
            Some(folder) => self.known_folder(win, folder).0,
            None => self.known(path, size),
        };
        let canvas = Canvas::new(None, None, version, known, layout, win.uk());
        canvas.notice.set(Some(OPENING));
        canvas.speed.set(self.speed);
        let mut state = State::new(canvas, item);
        state.loading = Some(token);
        Preview::Picture(Box::new(state))
    }

    /// Nothing was deleted after all.
    pub(in crate::workspace::files) fn forget_remark(&mut self, win: &Window) {
        if let Some(Preview::Picture(state)) = &mut self.preview
            && let Some(remark) = state.remark.take()
            && state.canvas.notice.get() == Some(remark)
        {
            state.tell(win, None);
        }
    }

    /// The card stays and says why it is empty.
    pub(super) fn refuse(&mut self, win: &Window, why: (&'static str, &'static str)) {
        if let Some(Preview::Picture(state)) = &mut self.preview {
            state.loading = None;
            state.tell(win, Some(why));
            state.name(win);
        }
    }

    pub(super) fn preview_item(&self) -> Option<Item> {
        self.page_link()
            .or_else(|| self.pane().search_item())
            .cloned()
            .or_else(|| self.pane().listed()?.item())
    }

    pub(in crate::workspace::files) fn show_picture(
        &mut self,
        win: &Window,
        token: Token,
        data: io::Result<(Item, local::image::Picture)>,
    ) {
        if !self.finish_preview_job(win, &token) {
            return;
        }
        let foreign = matches!(&data, Err(e) if e.kind() == io::ErrorKind::Unsupported);
        let Some((item, picture)) = data
            .ok()
            .filter(|(item, _)| self.preview_item().as_ref() == Some(item))
        else {
            let why = if foreign {
                (
                    "Files cannot show this picture. Open it in another program.",
                    "Провідник не вміє показати це зображення. Відкрийте його в іншій програмі.",
                )
            } else {
                (
                    "Image unavailable. If the file changed, refresh the list with F5.",
                    "Зображення недоступне. Якщо файл змінився, оновіть список клавішею F5.",
                )
            };
            return self.refuse(win, why);
        };
        let facts = facts(&picture);
        let version = (picture.bytes, picture.modified);
        self.open_card(win, item, Some(picture), facts, version, None);
        self.begin_film(win);
    }

    /// `page` is the number of the first page on show and of all pages.
    pub(super) fn open_card(
        &mut self,
        win: &Window,
        item: Item,
        picture: Option<local::image::Picture>,
        facts: Facts,
        version: Version,
        page: Option<(u32, u32)>,
    ) {
        let layout = Layout::new(win.size(), win.dpi(), false);
        let known = self.known(item.path().to_owned(), Some(version.0));
        let canvas = Canvas::new(picture, Some(facts), version, known, layout, win.uk());
        canvas.page.set(page);
        // The empty card stays on the display until this one is complete.
        win.turn_page();
        let mut state = State::new(canvas, Some(item));
        if let Some(Preview::Picture(old)) = &self.preview {
            state.canvas.program.swap(&old.canvas.program);
            state.details = old.details;
            state.letters = old.letters;
            state.remark = old.remark;
            state.canvas.notice.set(old.remark);
        }
        self.preview = Some(Preview::Picture(Box::new(state)));
        self.number_page(win);
        self.layout(win);
    }

    pub(in crate::workspace::files) fn layout_picture(&mut self, win: &Window) -> bool {
        if !matches!(self.preview, Some(Preview::Picture(_))) {
            return false;
        }
        let (w, h) = win.size();
        let card = Layout::new((w, h), win.dpi(), false).outline();
        self.look_behind(win, false, Some(card));
        let among = self.among();
        let Some(Preview::Picture(s)) = &self.preview else {
            return false;
        };
        let alone = s.pair.is_none();
        s.canvas.among.set(if alone { among } else { (0, 0) });
        let behind = self.behind.as_ref();
        let behind = behind.and_then(|behind| behind.under(card, win.dpi()));
        s.canvas.behind.replace(behind);
        let l = if win.filled() {
            Layout::full((w, h), win.dpi())
        } else {
            Layout::new((w, h), win.dpi(), s.details)
        };
        s.canvas.layout.set(l);
        s.canvas.uk.set(win.uk());
        if let Some(player) = s.canvas.player.get() {
            player.fit(l);
        }
        if l.full {
            win.no_frame();
            win.hide_matching(|id| !(PIC_TRACK..PIC_END).contains(&id) && id != PICTURE);
            s.name(win);
            win.place(PICTURE, 0, 0, w, h);
            self.layout_player(win, l);
            return true;
        }
        let text = l.image_visible() && s.canvas.text();
        if !text && win.focused() == PREVIEW {
            win.focus(PICTURE);
        }
        veil(win, |id| {
            matches!(id, PICTURE..PIC_END | PREVIEW_PREV | PREVIEW_NEXT) || text && id == PREVIEW
        });
        s.name(win);
        win.place(PICTURE, 0, TOP, w, h - TOP);
        let compact = l.width < 800;
        let [before, after] = l.arrows(s.canvas.place_width());
        if !alone {
            // There is no other file to go to.
            for id in [PREVIEW_PREV, PREVIEW_NEXT, PIC_OPEN] {
                win.hide(id);
            }
        }
        for (id, x, glyph, label) in [
            (
                PREVIEW_PREV,
                before,
                "\u{e76b}",
                win.tr("Previous file", "Попередній файл"),
            ),
            (
                PREVIEW_NEXT,
                after,
                "\u{e76c}",
                win.tr("Next file", "Наступний файл"),
            ),
            (
                PREVIEW_BUTTON,
                l.width - 44,
                "\u{e8bb}",
                win.tr("Close preview", "Закрити перегляд"),
            ),
        ] {
            if !alone && id != PREVIEW_BUTTON {
                continue;
            }
            win.tool(id, Face::SideTool, glyph, label, false);
            win.place(id, l.x + x, l.y + 12, 30, 30);
        }
        // The list below it can have a folder chosen, which switches it off.
        win.enable(PREVIEW_BUTTON, true);
        if compact {
            win.tool(
                PIC_DETAILS,
                Face::Tool,
                "",
                win.tr("Details", "Відомості"),
                s.details,
            );
            win.place(
                PIC_DETAILS,
                l.x + l.width - 159,
                l.y + 12,
                104,
                size::BUTTON,
            );
        } else {
            if win.focused() == PIC_DETAILS {
                win.focus(PICTURE);
            }
            win.hide(PIC_DETAILS);
        }
        s.layout_tools(win, l);
        self.layout_player(win, l);
        self.layout_picture_actions(win, l);
        self.layout_tabs(win, w);
        self.refresh_cached_views(win);
        true
    }
}

impl State {
    /// The strip under the content. What it has depends on the kind.
    pub(super) fn layout_tools(&self, win: &Window, l: Layout) {
        let shown = l.image_visible() && self.canvas.shown();
        let text = l.image_visible() && self.canvas.text();
        let matches = self.canvas.matches.get().filter(|_| text);
        let looking = matches.is_some();
        let [field, [at, _, room, _]] = l.search(matches.map_or(0, |(_, all)| all));
        let page = self.canvas.page.get().filter(|_| shown);
        let pair = self.pair.is_some();
        let image = shown && page.is_none() && !pair;
        // The size of what is on show has the same place for every kind.
        let end = l.stage_width() - 14;
        let middle = if text { 58 } else { 132 };
        let mut right = end - 60 - middle;
        let encoding = win.tr("Encoding…", "Кодування…");
        let wide = controls::button_width(encoding).unwrap_or(70) + 32;
        // 36 pixels from its words to the mark of copying.
        let source = self.source.filter(|_| text);
        let marks = if source.is_some() { 2 } else { 1 };
        let code = right - marks * size::MARKS - 13 - wide;
        // Without room beside the buttons that go from match to match it
        // comes back after the search.
        let guess = self.text.as_ref().filter(|_| text);
        let guess = guess.is_some_and(|text| text.guessed.is_some())
            && (!looking || code >= at + room + 2 * size::MARKS);
        let some = !self.found.is_empty();
        let map = self
            .canvas
            .map
            .get()
            .filter(|_| l.image_visible() && self.canvas.mapped());
        for (ids, here) in [
            (PIC_MINUS..PIC_DETAILS, shown || text),
            (PIC_LEFT..PIC_RIGHT, image || map.is_some()),
            (PIC_RIGHT..PIC_GRAB, image),
            (PIC_GRAB..PIC_SOURCE, shown && !pair || text),
            (PIC_SOURCE..PIC_BEFORE, source.is_some()),
            (PIC_BEFORE..PIC_CODE, looking),
            (PIC_CODE..PIC_FIND, guess),
            (PIC_FIND..PIC_PAGE, text),
            (PIC_PAGE..PIC_TRACK, page.is_some()),
        ] {
            for id in ids.filter(|_| !here) {
                if win.focused() == id {
                    let details = win.tab_stop(PIC_DETAILS);
                    win.focus(if details { PIC_DETAILS } else { PICTURE });
                }
                win.hide(id);
            }
        }
        let y = l.y + l.tools();
        let face = Face::Stage { large: false };
        let tool = |id, x, glyph, name: &str| {
            win.tool(id, face, glyph, name, false);
            win.place(id, l.x + x, y, 30, 30);
        };
        if let Some(map) = map {
            let name = win.tr("Up    Backspace", "Вище    Backspace");
            tool(PIC_LEFT, 14, "\u{e74a}", name);
            win.enable(PIC_LEFT, map.inner());
            return;
        }
        win.enable(PIC_LEFT, true);
        if !shown && !text {
            return;
        }
        let name = win.tr("Zoom out    −", "Зменшити    −");
        tool(PIC_MINUS, end - 60 - middle, "\u{e738}", name);
        let name = win.tr("Zoom in    +", "Збільшити    +");
        tool(PIC_PLUS, end - 30, "\u{e710}", name);
        self.zoom_buttons(win);
        // Four pixels to the plates of both marks.
        win.place(PIC_FIT, l.x + end - 26 - middle, y, middle - 8, 30);
        let copy = match (self.copied == Some(PIC_GRAB), text, page) {
            (true, ..) => win.tr("Copied", "Скопійовано"),
            (_, true, _) if pair => win.tr("Copy the differences", "Копіювати відмінності"),
            (_, true, _) => win.tr("Copy all text", "Копіювати весь текст"),
            (_, _, Some(_)) => win.tr("Copy page as an image", "Копіювати сторінку як зображення"),
            _ => win.tr("Copy image", "Копіювати зображення"),
        };
        let mark = if self.copied == Some(PIC_GRAB) {
            "\u{e73e}"
        } else {
            "\u{e8c8}"
        };
        if text {
            right -= size::MARKS;
            tool(PIC_GRAB, right, mark, copy);
            if let Some(source) = source {
                let (glyph, name) = if source {
                    ("\u{e8a5}", win.tr("Show as a page", "Показати як сторінку"))
                } else {
                    (
                        "\u{e943}",
                        win.tr("Show the source text", "Показати вихідний текст"),
                    )
                };
                tool(PIC_SOURCE, right - size::MARKS, glyph, name);
            }
            let [x, _, w, _] = field;
            controls::small(win.child(PIC_FIND));
            let cue = win.tr("Find in the text", "Знайти в тексті");
            let cue = if w > 200 {
                format!("{cue}    Ctrl F")
            } else {
                cue.into()
            };
            controls::cue(win.child(PIC_FIND), &cue);
            win.place(PIC_FIND, l.x + x + 32, y + 6, w - 40, 18);
            if looking {
                let places = pair && win.value(PIC_FIND).is_empty();
                let name = match places {
                    true => win.tr(
                        "Previous difference    Shift+F3",
                        "Попередня відмінність    Shift+F3",
                    ),
                    false => win.tr("Previous match    Shift+F3", "Попередній збіг    Shift+F3"),
                };
                tool(PIC_BEFORE, at + room, "\u{e70e}", name);
                let name = match places {
                    true => win.tr("Next difference    F3", "Наступна відмінність    F3"),
                    false => win.tr("Next match    F3", "Наступний збіг    F3"),
                };
                tool(PIC_AFTER, at + room + size::MARKS, "\u{e70d}", name);
                win.enable(PIC_BEFORE, some);
                win.enable(PIC_AFTER, some);
            }
            let [x, y, w, h] = l.paper();
            // The reason of a refusal has the line above the text.
            let top = if self.canvas.notice.get().is_some() {
                26
            } else {
                12
            };
            win.place(PREVIEW, l.x + x, l.y + y + top, w - 3, h - top - 4);
            controls::reader::enlarge(win.child(PREVIEW), self.letters);
        } else if !pair {
            if image {
                let name = win.tr("Turn left    Shift+R", "Повернути ліворуч    Shift+R");
                tool(PIC_LEFT, 14, "\u{f006}", name);
                let name = win.tr("Turn right    R", "Повернути праворуч    R");
                tool(PIC_RIGHT, 14 + size::MARKS, "\u{e72c}", name);
            }
            let x = 14 + if image { 2 * size::MARKS } else { 0 };
            tool(PIC_GRAB, x, mark, copy);
        }
        if guess {
            win.tool(PIC_CODE, face, "", encoding, false);
            win.place(PIC_CODE, l.x + code, y, wide, 30);
        }
        if let Some((_, count)) = page {
            let [(x, width), _] = l.pager(count);
            controls::small(win.child(PIC_PAGE));
            win.place(PIC_PAGE, l.x + x + 1, y + 6, width - 2, 17);
        }
    }

    /// Says why something did not work.
    pub(super) fn tell(&self, win: &Window, notice: Option<(&'static str, &'static str)>) {
        if self.canvas.notice.replace(notice) != notice {
            self.layout_tools(win, self.canvas.layout.get());
        }
        win.repaint(PICTURE);
    }

    /// What a screen reader says about the content.
    pub(super) fn name(&self, win: &Window) {
        let mut parts = vec![self.canvas.title()];
        if let Some(map) = self.canvas.map.get().filter(|_| self.canvas.mapped()) {
            parts = vec![
                map.words(win.uk()),
                win.tr(
                    "Next piece ↓ or ↑, go in Enter, go up Backspace, close Esc",
                    "Наступна частина ↓ або ↑, зайти Enter, вийти Backspace, закрити Esc",
                )
                .into(),
            ];
        } else if let Some((page, count)) = self.canvas.page.get() {
            parts.push(format!(
                "{} {} {} {count}",
                win.tr("Page", "Сторінка"),
                page + 1,
                win.tr("of", "із")
            ));
        } else {
            parts.push(self.canvas.brief());
        }
        if self.canvas.mapped() {
        } else if self.canvas.player.get().is_some() {
            let (en, uk) = self.canvas.notice.get().unwrap_or_default();
            parts.push(win.tr(en, uk).into());
            parts.push(
                win.tr(
                    "Play or pause Space, volume ↑ or ↓, move Ctrl+← or Ctrl+→, close Esc",
                    "Відтворити чи зупинити пробілом, гучність ↑ або ↓, перемотати Ctrl+← або Ctrl+→, закрити Esc",
                )
                .into(),
            );
        } else if self.canvas.text() {
            parts.push(
                win.tr(
                    "The text is in the next field, close Esc",
                    "Текст у наступному полі, закрити Esc",
                )
                .into(),
            );
        } else if !self.canvas.shown() {
            let (en, uk) = self.canvas.notice.get().unwrap_or_default();
            parts.push(win.tr(en, uk).into());
        } else if self.pair.is_some() {
            parts.push(
                win.tr(
                    "Move the line ← or →, zoom + or −, close Esc",
                    "Рухати межу ← або →, масштаб + або −, закрити Esc",
                )
                .into(),
            );
        } else if self.canvas.page.get().is_some() {
            parts.push(
                win.tr(
                    "Page Up and Page Down turn pages, fit Ctrl+0, zoom + or −, close Esc",
                    "Page Up і Page Down гортають, вписати Ctrl+0, масштаб + або −, закрити Esc",
                )
                .into(),
            );
        } else {
            parts.push(
                win.tr(
                    "Fit to window Ctrl+0, 100% Ctrl+1, zoom + or −, close Esc",
                    "Вписати Ctrl+0, 100\u{a0}% Ctrl+1, масштаб + або −, закрити Esc",
                )
                .into(),
            );
        }
        if let Some((en, uk)) = self.remark.filter(|_| self.canvas.alive()) {
            parts.insert(1, win.tr(en, uk).into());
        }
        parts.retain(|part| !part.is_empty());
        win.draw_button(
            PICTURE,
            &parts.join("   ·   "),
            Button {
                picture: Rc::downgrade(&self.canvas),
                ..Default::default()
            },
        );
    }

    /// The button between the signs says what is on show and changes between
    /// the whole picture and its real size.
    fn zoom_buttons(&self, win: &Window) {
        let fit = win.tr("Fit to window", "За розміром вікна");
        let percent = self.canvas.percent(win.uk());
        let (label, name) = if self.canvas.text() {
            let percent = win.percent(self.letters);
            let name = win.tr("Size of the letters", "Розмір літер");
            let whole = win.percent(100);
            (
                percent.clone(),
                format!("{name} {percent}\n{whole}    Ctrl+0"),
            )
        } else if self.canvas.zoom.get() == Zoom::Fit {
            let name = win.tr("Show at 100%    Ctrl+1", "Показати 100\u{a0}%    Ctrl+1");
            (fit.into(), format!("{fit}, {percent}\n{name}"))
        } else {
            (percent.clone(), format!("{percent}\n{fit}    Ctrl+0"))
        };
        win.draw_button(
            PIC_FIT,
            &name,
            Button {
                frame: Some(Face::Stage { large: false }),
                label,
                ..Default::default()
            },
        );
    }

    fn set_zoom(&self, win: &Window, next: Zoom) {
        let old = self.canvas.zoom.replace(next);
        if old != next {
            let view = self.canvas.view();
            if view.scale(old) != view.scale(next)
                || matches!((old, next), (Zoom::Fit, _) | (_, Zoom::Fit))
            {
                self.zoom_buttons(win);
            }
            win.repaint(PICTURE);
        }
    }
}
